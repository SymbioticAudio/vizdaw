//! What the MIDI code needs of a sequencer client: the seam it is tested
//! through. The real client (alsa-lib's) implements it in Task 7;
//! [`fake::FakeSeq`] stands in for it in the tests.
//!
//! Time on the sequencer is the client's queue's real time, in
//! nanoseconds: a queue the client started, which counts from its start.

use crate::seq::event::{RawEvent, SeqEvent};
use core_engine::BackendError;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A port's address: client and port number.
pub type Addr = (i32, i32);

/// A port as the sequencer lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqPort {
    /// Its client's number.
    pub client: i32,
    /// Its number in the client.
    pub port: i32,
    /// Its client's name.
    pub client_name: String,
    /// Its own name.
    pub port_name: String,
    /// Others may read it and subscribe to it (`CAP_READ` and
    /// `CAP_SUBS_READ`): a source.
    pub source: bool,
    /// Others may write it and subscribe to it (`CAP_WRITE` and
    /// `CAP_SUBS_WRITE`): a destination.
    pub destination: bool,
    /// Its owner keeps it to itself (`CAP_NO_EXPORT`).
    pub no_export: bool,
}

impl SeqPort {
    /// Its address.
    pub fn addr(&self) -> Addr {
        (self.client, self.port)
    }
}

/// The ports VizDAW makes on its clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    /// A source others may subscribe to ("VizDAW Out"): readable,
    /// subscribable, a MIDI application port.
    VirtualSource,
    /// What VizDAW sends to one destination through: readable, kept to
    /// itself (`NO_EXPORT`; its own subscription is allowed).
    Output,
    /// What VizDAW listens on: writable, kept to itself, its events
    /// stamped with the queue's real time.
    Input,
}

/// Why an event was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// The client's output pool is full (`-EAGAIN`, or `-EINTR`): try the
    /// same event again later.
    Again,
    /// Any other error (a negative errno): the event cannot go.
    Failed(i32),
}

impl SendError {
    /// The error of a negative errno that sending answered.
    pub fn from_errno(e: i32) -> SendError {
        match -e {
            libc::EAGAIN | libc::EINTR => SendError::Again,
            _ => SendError::Failed(e),
        }
    }
}

/// Why no event was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// Nothing waits (`-EAGAIN`), or the read was interrupted (`-EINTR`):
    /// wait for the next wake-up.
    Empty,
    /// The client's input pool overflowed (`-ENOSPC`, said once): events
    /// were lost. Reading goes on.
    Overflow,
    /// Any other error (a negative errno: `-ENODEV`, the sequencer went):
    /// the listener's thread ends.
    Failed(i32),
}

impl ReadError {
    /// The error of a negative errno that reading answered.
    pub fn from_errno(e: i32) -> ReadError {
        match -e {
            libc::EAGAIN | libc::EINTR => ReadError::Empty,
            libc::ENOSPC => ReadError::Overflow,
            _ => ReadError::Failed(e),
        }
    }
}

/// One sequencer client: its ports, subscriptions, sending and its queue.
pub trait SeqApi: Send {
    /// The client's number.
    fn client(&self) -> i32;
    /// Every port of every client, ours too.
    fn ports(&self) -> Vec<SeqPort>;
    /// Makes a port of ours; its number.
    fn make_port(&mut self, name: &str, kind: PortKind) -> Result<i32, BackendError>;
    /// Subscribes destination `to` to our port `own`. `Ok` too when it is
    /// subscribed already (`-EBUSY`).
    fn connect_to(&mut self, own: i32, to: Addr) -> Result<(), BackendError>;
    /// Subscribes our port `own` to source `from`. `Ok` too when it is
    /// subscribed already (`-EBUSY`).
    fn connect_from(&mut self, own: i32, from: Addr) -> Result<(), BackendError>;
    /// Ends that subscription; a source that went has none to end.
    fn disconnect_from(&mut self, own: i32, from: Addr);
    /// The sources our port `own` is subscribed to now
    /// (`snd_seq_query_port_subscribers`, `SND_SEQ_QUERY_SUBS_WRITE`). The
    /// kernel ends a subscription when its port goes, also when a port
    /// comes back under the same address.
    fn subscribed_from(&self, own: i32) -> Result<Vec<Addr>, BackendError>;
    /// The destinations subscribed to our port `own` now
    /// (`SND_SEQ_QUERY_SUBS_READ`).
    fn subscribed_to(&self, own: i32) -> Result<Vec<Addr>, BackendError>;
    /// Sends `e` from our port `own` to its subscribers through the
    /// client's queue, at the queue's real time `at_queue_ns` (absolute:
    /// `SND_SEQ_TIME_STAMP_REAL | SND_SEQ_TIME_MODE_ABS`). A time already
    /// past goes at the queue's next tick, after what is due before it;
    /// equal times keep the order they were sent in.
    fn send(&mut self, own: i32, at_queue_ns: u64, e: &SeqEvent) -> Result<(), SendError>;
    /// The client's queue's real time now (the adjusted reading of
    /// `snd_seq_get_queue_status`), ns.
    fn queue_ns(&mut self) -> u64;
    /// Removes every event of ours not yet played from the queue and the
    /// output pool (`snd_seq_drop_output`: `SND_SEQ_REMOVE_OUTPUT`).
    fn drop_output(&mut self);
}

/// Where a listener reads its client's events (`snd_seq_event_input` on a
/// client opened non-blocking).
pub trait SeqInput: Send {
    /// The next event that waits. A SysEx's bytes borrow the library's
    /// buffer until the next read.
    fn read(&mut self) -> Result<RawEvent<'_>, ReadError>;
}

/// The sequencer clients this process opened, so that VizDAW never lists
/// or listens to its own ports (a feedback loop).
static OWN_CLIENTS: Mutex<Vec<i32>> = Mutex::new(Vec::new());

fn own_clients_lock() -> MutexGuard<'static, Vec<i32>> {
    OWN_CLIENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The numbers of the clients this process has open.
pub fn own_clients() -> Vec<i32> {
    own_clients_lock().clone()
}

/// A client of this process in [`own_clients`] while it lives: made when
/// the client opens, dropped when it closes.
#[derive(Debug)]
pub struct OwnClient(i32);

impl OwnClient {
    /// Adds client `client`.
    pub fn register(client: i32) -> OwnClient {
        own_clients_lock().push(client);
        OwnClient(client)
    }
}

impl Drop for OwnClient {
    fn drop(&mut self) {
        let mut own = own_clients_lock();
        if let Some(i) = own.iter().position(|c| *c == self.0) {
            own.remove(i);
        }
    }
}

/// A sequencer in memory, for the tests.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use crate::seq::event::Body;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// One sent event: our port, its queue time, the event.
    pub(crate) type Sent = (i32, u64, SeqEvent);

    /// The host clock the tests move, shared with the fake's queue.
    #[derive(Debug, Clone, Default)]
    pub(crate) struct Clock(Arc<AtomicU64>);

    impl Clock {
        pub(crate) fn at(ns: u64) -> Clock {
            Clock(Arc::new(AtomicU64::new(ns)))
        }
        pub(crate) fn now(&self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
        pub(crate) fn set(&self, ns: u64) {
            self.0.store(ns, Ordering::Relaxed);
        }
        pub(crate) fn advance(&self, ns: u64) {
            self.0.fetch_add(ns, Ordering::Relaxed);
        }
    }

    /// The sequencer: its ports, subscriptions and what was sent.
    #[derive(Debug)]
    pub(crate) struct FakeSeq {
        pub(crate) client: i32,
        pub(crate) ports: Vec<SeqPort>,
        /// (our port, the other port): we read from it.
        pub(crate) from: Vec<(i32, Addr)>,
        /// (our port, the other port): it reads from us.
        pub(crate) to: Vec<(i32, Addr)>,
        pub(crate) sent: Vec<Sent>,
        /// The events `drop_output` removed.
        pub(crate) dropped: Vec<Sent>,
        /// Every subscribe and unsubscribe, in order.
        pub(crate) calls: Vec<String>,
        /// Sends from these ports answer `Again`, as many times as said.
        pub(crate) busy: Vec<(i32, usize)>,
        /// Queries of the subscriptions fail.
        pub(crate) queries_fail: bool,
        pub(crate) clock: Clock,
        /// The queue started at this host time.
        pub(crate) queue_start: u64,
        /// Added to every queue reading (the two clocks drift apart a
        /// little between readings).
        pub(crate) skew: i64,
    }

    impl FakeSeq {
        /// Client 128 with a clock at 1 s whose queue started at 0.5 s.
        pub(crate) fn new() -> FakeSeq {
            FakeSeq {
                client: 128,
                ports: Vec::new(),
                from: Vec::new(),
                to: Vec::new(),
                sent: Vec::new(),
                dropped: Vec::new(),
                calls: Vec::new(),
                busy: Vec::new(),
                queries_fail: false,
                clock: Clock::at(1_000_000_000),
                queue_start: 500_000_000,
                skew: 0,
            }
        }

        /// The queue time of host time `ns`.
        pub(crate) fn queue_at(&self, ns: u64) -> u64 {
            (ns - self.queue_start).saturating_add_signed(self.skew)
        }

        /// Adds another client's port.
        pub(crate) fn plug(&mut self, client: i32, port: i32, names: (&str, &str), way: &str) {
            self.ports.push(SeqPort {
                client,
                port,
                client_name: names.0.to_string(),
                port_name: names.1.to_string(),
                source: way.contains('r'),
                destination: way.contains('w'),
                no_export: way.contains('x'),
            });
        }

        /// Removes a port, and its subscriptions with it, as the kernel
        /// does.
        pub(crate) fn unplug(&mut self, addr: Addr) {
            self.ports.retain(|p| p.addr() != addr);
            self.from.retain(|(_, a)| *a != addr);
            self.to.retain(|(_, a)| *a != addr);
        }

        /// What was sent from our port `own`.
        pub(crate) fn sent_from(&self, own: i32) -> Vec<(u64, SeqEvent)> {
            self.sent
                .iter()
                .filter(|(o, _, _)| *o == own)
                .map(|(_, at, e)| (*at, e.clone()))
                .collect()
        }

        fn present(&self, a: Addr) -> Result<(), BackendError> {
            match self.ports.iter().any(|p| p.addr() == a) {
                true => Ok(()),
                false => Err(BackendError::Os {
                    call: "snd_seq_subscribe_port",
                    status: -libc::ENOENT,
                }),
            }
        }
    }

    impl SeqApi for FakeSeq {
        fn client(&self) -> i32 {
            self.client
        }

        fn ports(&self) -> Vec<SeqPort> {
            self.ports.clone()
        }

        fn make_port(&mut self, name: &str, kind: PortKind) -> Result<i32, BackendError> {
            let port = self
                .ports
                .iter()
                .filter(|p| p.client == self.client)
                .count() as i32;
            self.ports.push(SeqPort {
                client: self.client,
                port,
                client_name: "VizDAW".into(),
                port_name: name.into(),
                source: kind != PortKind::Input,
                destination: kind == PortKind::Input,
                no_export: kind != PortKind::VirtualSource,
            });
            Ok(port)
        }

        fn connect_to(&mut self, own: i32, to: Addr) -> Result<(), BackendError> {
            self.present(to)?;
            self.calls.push(format!("to {own} {to:?}"));
            if !self.to.contains(&(own, to)) {
                self.to.push((own, to));
            }
            Ok(())
        }

        fn connect_from(&mut self, own: i32, from: Addr) -> Result<(), BackendError> {
            self.present(from)?;
            self.calls.push(format!("from {own} {from:?}"));
            if !self.from.contains(&(own, from)) {
                self.from.push((own, from));
            }
            Ok(())
        }

        fn disconnect_from(&mut self, own: i32, from: Addr) {
            self.calls.push(format!("off {own} {from:?}"));
            self.from.retain(|s| *s != (own, from));
        }

        fn subscribed_from(&self, own: i32) -> Result<Vec<Addr>, BackendError> {
            if self.queries_fail {
                return Err(BackendError::Os {
                    call: "snd_seq_query_port_subscribers",
                    status: -libc::EIO,
                });
            }
            let mine = self.from.iter().filter(|(o, _)| *o == own);
            Ok(mine.map(|(_, a)| *a).collect())
        }

        fn subscribed_to(&self, own: i32) -> Result<Vec<Addr>, BackendError> {
            let mine = self.to.iter().filter(|(o, _)| *o == own);
            Ok(mine.map(|(_, a)| *a).collect())
        }

        fn send(&mut self, own: i32, at_queue_ns: u64, e: &SeqEvent) -> Result<(), SendError> {
            if let Some((_, n)) = self.busy.iter_mut().find(|(o, n)| *o == own && *n > 0) {
                *n -= 1;
                return Err(SendError::Again);
            }
            self.sent.push((own, at_queue_ns, e.clone()));
            Ok(())
        }

        fn queue_ns(&mut self) -> u64 {
            self.queue_at(self.clock.now())
        }

        /// What the queue has not played (stamped now or later) goes, and
        /// the pool is empty.
        fn drop_output(&mut self) {
            let now = self.queue_ns();
            let (gone, kept) = std::mem::take(&mut self.sent)
                .into_iter()
                .partition(|(_, at, _)| *at >= now);
            self.sent = kept;
            self.dropped.extend::<Vec<Sent>>(gone);
            self.busy.clear();
        }
    }

    /// An event read: its source, queue time and what it is.
    type Event = (Addr, Option<u64>, SeqEvent);

    /// Events as the listener's client reads them.
    #[derive(Debug, Default)]
    pub(crate) struct FakeInput {
        /// What the next reads answer: (source, queue time, event), or an
        /// error.
        next: VecDeque<Result<Event, ReadError>>,
        current: Option<Event>,
    }

    impl FakeInput {
        pub(crate) fn push(&mut self, from: Addr, time_ns: u64, e: SeqEvent) {
            self.next.push_back(Ok((from, Some(time_ns), e)));
        }
        pub(crate) fn fail(&mut self, e: ReadError) {
            self.next.push_back(Err(e));
        }
    }

    impl SeqInput for FakeInput {
        fn read(&mut self) -> Result<RawEvent<'_>, ReadError> {
            match self.next.pop_front() {
                None => Err(ReadError::Empty),
                Some(Err(e)) => Err(e),
                Some(Ok(c)) => {
                    let (source, time_ns, e) = &*self.current.insert(c);
                    let body = match e {
                        SeqEvent::Short {
                            kind,
                            channel,
                            param,
                            value,
                        } => Body::Short {
                            kind: *kind,
                            channel: *channel,
                            param: *param,
                            value: *value,
                        },
                        SeqEvent::Sysex(b) => Body::Sysex(b),
                    };
                    Ok(RawEvent {
                        source: *source,
                        time_ns: *time_ns,
                        body,
                    })
                }
            }
        }
    }

    #[test]
    fn errors_by_their_numbers() {
        assert_eq!(SendError::from_errno(-libc::EAGAIN), SendError::Again);
        assert_eq!(SendError::from_errno(-libc::EINTR), SendError::Again);
        assert_eq!(
            SendError::from_errno(-libc::ENOMEM),
            SendError::Failed(-libc::ENOMEM)
        );
        assert_eq!(ReadError::from_errno(-libc::EAGAIN), ReadError::Empty);
        assert_eq!(ReadError::from_errno(-libc::EINTR), ReadError::Empty);
        assert_eq!(ReadError::from_errno(-libc::ENOSPC), ReadError::Overflow);
        assert_eq!(
            ReadError::from_errno(-libc::ENODEV),
            ReadError::Failed(-libc::ENODEV)
        );
    }

    #[test]
    fn own_clients_are_listed_while_they_live() {
        let a = OwnClient::register(9001);
        let b = OwnClient::register(9002);
        assert!(own_clients().contains(&9001) && own_clients().contains(&9002));
        drop(a);
        assert!(!own_clients().contains(&9001));
        assert!(own_clients().contains(&9002));
        drop(b);
        assert!(!own_clients().contains(&9002));
    }
}
