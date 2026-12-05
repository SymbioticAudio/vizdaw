//! MIDI through the real ALSA sequencer. Only VizDAW's own ports are
//! touched: every listener is `connect_own_only` and hears the test's own
//! virtual sources, nothing is subscribed to or sent to another program's
//! port, and the clients close at the end of each test. One test at a
//! time; skipped without `VIZDAW_LIVE_SEQ=1`, and with it a missing
//! sequencer is a failure.
//!
//! `no_sequencer_is_an_error_not_a_panic` runs in every build.

use core_engine::backend::{MidiBackend, MidiOut};
use core_engine::engine::SinkFactory;
use core_engine::error::BackendError;
use core_engine::input::SourceKey;
use core_engine::render::Sink;
use core_engine::schedule::{TargetIdx, TargetKind};
use platform_linux::midi::{
    MidiSystem, SourceListener, SourceSink, list_destination_refs, list_destinations, list_sources,
    now_ns,
};
use platform_linux::seq::api::{AlsaSeq, PortKind, ReadError, SeqApi, SeqInput, own_clients};
use platform_linux::seq::event::{Body, SeqEvent, kind};
use platform_linux::sinks::{LinuxSinks, VIRTUAL_SOURCE_NAME};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The lock, when the live tests run.
fn live() -> Option<MutexGuard<'static, ()>> {
    if std::env::var("VIZDAW_LIVE_SEQ").as_deref() != Ok("1") {
        println!("skipped: VIZDAW_LIVE_SEQ=1 runs it against the ALSA sequencer");
        return None;
    }
    Some(ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner))
}

const MS: u64 = 1_000_000;

/// The test's own client names and virtual source.
const OUT_CLIENT: &str = "VizDAW Test Out";
const IN_CLIENT: &str = "VizDAW Test In";
const SOURCE: &str = "Test Source";

type Heard = Arc<Mutex<Vec<(SourceKey, u64, Vec<u8>)>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A sink that keeps what it hears.
fn collector() -> (Heard, SourceSink) {
    let heard: Heard = Arc::default();
    let h = Arc::clone(&heard);
    let sink: SourceSink = Box::new(move |key, ns, bytes| lock(&h).push((key, ns, bytes.to_vec())));
    (heard, sink)
}

fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        sleep(Duration::from_millis(2));
    }
    done()
}

fn count(heard: &Heard) -> usize {
    lock(heard).len()
}

fn bytes(heard: &Heard) -> Vec<Vec<u8>> {
    lock(heard).iter().map(|(_, _, b)| b.clone()).collect()
}

/// Our sending client with its virtual source, and a listener that hears
/// it (and only VizDAW's own sources).
fn pair() -> (MidiSystem, Box<dyn MidiOut>, SourceListener, Heard) {
    let mut system = MidiSystem::new(OUT_CLIENT).expect("the sequencer");
    let out = system.open_virtual_source(SOURCE).unwrap();
    let (heard, sink) = collector();
    let listener = SourceListener::connect_own_only(IN_CLIENT, sink).unwrap();
    assert_eq!(listener.sources().len(), 1, "{:?}", listener.sources());
    (system, out, listener, heard)
}

/// The threads of this process named `name`.
fn threads(name: &str) -> usize {
    let tasks = std::fs::read_dir("/proc/self/task").unwrap();
    tasks
        .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("comm")).ok())
        .filter(|comm| comm.trim() == name)
        .count()
}

#[test]
fn no_sequencer_is_an_error_not_a_panic() {
    // A device of a made-up name, never the real one: where the library
    // is missing (the Mac) that is the error, else the device is.
    match AlsaSeq::open_on("vizdaw-no-such-sequencer", "VizDAW Test") {
        Err(BackendError::Unavailable(why)) => {
            assert!(
                why.starts_with("the ALSA sequencer is not available (") && why.ends_with(')'),
                "{why}"
            );
            println!("{why}");
        }
        Err(other) => panic!("not Unavailable: {other:?}"),
        Ok(_) => panic!("a made-up device opened"),
    }
}

#[test]
fn a_note_arrives_with_its_time() {
    let Some(_one) = live() else { return };
    let (_system, mut out, listener, heard) = pair();
    let mut sent = Vec::new();
    for i in 0..5u8 {
        let at = now_ns() + 20 * MS;
        assert!(out.send(at, &[0x90, 60 + i, 100]));
        sent.push(at);
        sleep(Duration::from_millis(30));
    }
    assert!(until(Duration::from_secs(1), || count(&heard) == 5));
    let got = lock(&heard).clone();
    for (i, ((key, ns, b), at)) in got.iter().zip(&sent).enumerate() {
        assert_eq!(*b, [0x90, 60 + i as u8, 100]);
        assert_eq!(Some(key), listener.keys().first());
        let off = ns.abs_diff(*at);
        println!("note {i}: {:.3} ms from its stamp", off as f64 / 1e6);
        assert!(off <= 3 * MS, "note {i} is {off} ns from its stamp");
    }
}

#[test]
fn a_thousand_messages_keep_their_order() {
    let Some(_one) = live() else { return };
    let mut system = MidiSystem::new(OUT_CLIENT).unwrap();
    let mut out = system.open_virtual_source(SOURCE).unwrap();
    // The listener stalls 50 ms at the first message: the whole burst
    // waits in the client's input pool meanwhile (preflight F6).
    let (heard, keep) = collector();
    let stalled = std::sync::atomic::AtomicBool::new(false);
    let sink: SourceSink = Box::new(move |key, ns, bytes| {
        if !stalled.swap(true, std::sync::atomic::Ordering::Relaxed) {
            sleep(Duration::from_millis(50));
        }
        keep(key, ns, bytes);
    });
    let listener = SourceListener::connect_own_only(IN_CLIENT, sink).unwrap();
    assert_eq!(listener.sources().len(), 1);
    // One stamp for all: the kernel keeps equal stamps in the order sent.
    let at = now_ns() + 10 * MS;
    let msg = |i: usize| [0x90, (i % 128) as u8, 1 + (i / 128) as u8];
    for i in 0..1000 {
        assert!(out.send(at, &msg(i)));
    }
    let all = until(Duration::from_secs(3), || count(&heard) >= 1000);
    assert!(
        all,
        "{} heard, {} dropped",
        count(&heard),
        listener.dropped()
    );
    sleep(Duration::from_millis(50));
    let got = bytes(&heard);
    assert_eq!(got.len(), 1000);
    for (i, b) in got.iter().enumerate() {
        assert_eq!(*b, msg(i), "message {i}");
    }
    assert_eq!(listener.dropped(), 0);
}

#[test]
fn equal_stamps_keep_their_order_across_drains() {
    let Some(_one) = live() else { return };
    let (mut system, mut first, _listener, heard) = pair();
    // A second track to the same port.
    let mut second = system.open_virtual_source(SOURCE).unwrap();
    for round in 0..10u8 {
        let at = now_ns() + 30 * MS;
        let note = 60 + round;
        // A note-off of one track and a note-on of the same pitch on the
        // other, at one time, in two drains of the sender.
        assert!(first.send(at, &[0x80, note, 0]));
        sleep(Duration::from_millis(3));
        assert!(second.send(at, &[0x90, note, 100]));
        sleep(Duration::from_millis(40));
    }
    assert!(until(Duration::from_secs(1), || count(&heard) == 20));
    let got = bytes(&heard);
    for round in 0..10u8 {
        let i = usize::from(round) * 2;
        assert_eq!(got[i], [0x80, 60 + round, 0], "round {round}: {got:?}");
        assert_eq!(got[i + 1], [0x90, 60 + round, 100], "round {round}");
    }
}

#[test]
fn a_four_kilobyte_sysex_arrives_whole() {
    let Some(_one) = live() else { return };
    let (_system, mut out, listener, heard) = pair();
    let mut sysex = vec![0xF0];
    sysex.extend((0..4094).map(|i| (i % 128) as u8));
    sysex.push(0xF7);
    assert_eq!(sysex.len(), 4096);
    assert!(out.send(0, &sysex));
    assert!(out.send(0, &[0x90, 60, 1]));
    assert!(until(Duration::from_secs(2), || count(&heard) == 2));
    let got = bytes(&heard);
    assert_eq!(got[0].len(), 4096);
    assert_eq!(got[0], sysex);
    assert_eq!(got[1], [0x90, 60, 1]);
    assert_eq!(listener.dropped(), 0);
}

#[test]
fn a_port_that_comes_later_is_connected_by_a_reconnect() {
    let Some(_one) = live() else { return };
    let (heard, sink) = collector();
    let mut listener = SourceListener::connect_own_only(IN_CLIENT, sink).unwrap();
    assert!(listener.sources().is_empty());
    let mut system = MidiSystem::new(OUT_CLIENT).unwrap();
    let mut out = system.open_virtual_source(SOURCE).unwrap();
    assert_eq!(listener.reconnect(), 1);
    assert_eq!(listener.sources().len(), 1);
    assert!(listener.sources()[0].name.ends_with(SOURCE));
    assert_eq!(listener.reconnect(), 0);
    assert!(out.send(0, &[0x90, 61, 90]));
    assert!(until(Duration::from_secs(1), || count(&heard) == 1));
    assert_eq!(bytes(&heard), [vec![0x90, 61, 90]]);
}

#[test]
fn a_source_unplugged_and_plugged_in_again_is_heard_again() {
    let Some(_one) = live() else { return };
    let (system, out, mut listener, heard) = pair();
    // Its note-ons: a client that closes also sends the silence.
    let notes = || {
        let all = bytes(&heard);
        all.into_iter().filter(|b| b[0] == 0x90).collect::<Vec<_>>()
    };
    let first = listener.sources()[0].clone();
    // Unplugged: its client closes, and the kernel ends the subscription.
    drop(out);
    drop(system);
    let found = listener.reconnect_keeping(false);
    assert_eq!((found.added, found.gone), (0, 1));
    assert!(listener.sources().is_empty());
    // Back, and heard after a reconnect.
    let mut system = MidiSystem::new(OUT_CLIENT).unwrap();
    let mut out = system.open_virtual_source(SOURCE).unwrap();
    assert_eq!(listener.reconnect(), 1);
    assert!(out.send(0, &[0x90, 62, 80]));
    assert!(until(Duration::from_secs(1), || notes().len() == 1));
    // Unplugged and back before any reconnect sees it: as a keyboard
    // replugged under the same client number (preflight F4).
    drop(out);
    drop(system);
    let mut system = MidiSystem::new(OUT_CLIENT).unwrap();
    let mut out = system.open_virtual_source(SOURCE).unwrap();
    let again = listener.reconnect_keeping(false);
    let same = listener.sources().first() == Some(&first);
    println!("replugged under the same number: {same} ({again:?})");
    assert_eq!((again.added, again.gone), (1, 1));
    assert!(out.send(0, &[0x90, 63, 70]));
    assert!(until(Duration::from_secs(1), || notes().len() == 2));
    assert_eq!(notes(), [vec![0x90, 62, 80], vec![0x90, 63, 70]]);
}

#[test]
fn our_own_source_is_not_listed() {
    let Some(_one) = live() else { return };
    let (_system, _out, _listener, _heard) = pair();
    let own = own_clients();
    assert_eq!(own.len(), 2, "{own:?}");
    let ours = |id: Option<i32>| id.is_some_and(|id| own.contains(&(id / 256)));
    let sources = list_sources();
    let destinations = list_destinations();
    println!("sources: {sources:#?}");
    println!("destinations: {destinations:#?}");
    assert!(!sources.iter().any(|p| ours(p.unique_id)), "{sources:?}");
    assert!(!destinations.iter().any(|p| ours(p.unique_id)));
    assert!(sources.iter().all(|p| !p.name.is_empty()));
    let refs = list_destination_refs();
    let infos: Vec<_> = refs.iter().map(|(_, p)| p.clone()).collect();
    assert_eq!(infos, destinations);
    for (r, p) in &refs {
        assert_eq!(Some(*r as i32), p.unique_id);
    }
    // Yet the sequencer has it.
    let all = AlsaSeq::open("VizDAW Test List").unwrap().ports();
    let mine = all
        .iter()
        .find(|p| own.contains(&p.client) && p.port_name == SOURCE);
    assert!(mine.is_some_and(|p| p.source && !p.no_export), "{all:#?}");
}

#[test]
fn drop_ends_the_thread() {
    let Some(_one) = live() else { return };
    let before = threads("vizdaw-midi-in");
    // A thread names itself as it starts: wait for the name too.
    let count_is = |name: &str, n: usize| until(Duration::from_secs(1), || threads(name) == n);
    for i in 0..20 {
        let (_heard, sink) = collector();
        let listener = SourceListener::connect_own_only(IN_CLIENT, sink).unwrap();
        assert!(count_is("vizdaw-midi-in", before + 1), "listener {i}");
        let start = Instant::now();
        drop(listener);
        assert!(start.elapsed() < Duration::from_secs(1), "listener {i}");
        // Joined: the task leaves the list a moment after.
        assert!(count_is("vizdaw-midi-in", before), "listener {i}");
    }
    let system = MidiSystem::new(OUT_CLIENT).unwrap();
    assert!(count_is("vizdaw-midi-out", 1));
    drop(system);
    assert!(count_is("vizdaw-midi-out", 0));
    assert!(own_clients().is_empty(), "{:?}", own_clients());
}

#[test]
fn closing_drops_what_is_queued_and_silences() {
    let Some(_one) = live() else { return };
    let (system, mut out, _listener, heard) = pair();
    let t = now_ns();
    assert!(out.send(t + 2_000 * MS, &[0x90, 64, 100]));
    assert!(out.send(t + 2_100 * MS, &[0x80, 64, 0]));
    sleep(Duration::from_millis(20));
    // The engine's sinks stop first, then the client closes.
    drop(out);
    let start = Instant::now();
    drop(system);
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(490), "{took:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");
    while now_ns() < t + 2_300 * MS {
        sleep(Duration::from_millis(10));
    }
    let got = bytes(&heard);
    assert_eq!(got.len(), 32, "{got:?}");
    for ch in 0..16u8 {
        assert!(got.contains(&vec![0xB0 | ch, 123, 0]), "{got:?}");
        assert!(got.contains(&vec![0xB0 | ch, 64, 0]), "{got:?}");
    }
}

#[test]
fn subscriptions_are_read_from_both_ends() {
    let Some(_one) = live() else { return };
    let mut out = AlsaSeq::open(OUT_CLIENT).unwrap();
    let mut inp = AlsaSeq::open(IN_CLIENT).unwrap();
    let source = out.make_port(SOURCE, PortKind::VirtualSource).unwrap();
    let port = inp.make_port("Test Input", PortKind::Input).unwrap();
    let from = (out.client(), source);
    inp.connect_from(port, from).unwrap();
    // Subscribed already: no error.
    inp.connect_from(port, from).unwrap();
    assert_eq!(inp.subscribed_from(port).unwrap(), [from]);
    assert_eq!(out.subscribed_to(source).unwrap(), [(inp.client(), port)]);
    inp.disconnect_from(port, from);
    assert!(inp.subscribed_from(port).unwrap().is_empty());
    assert!(out.subscribed_to(source).unwrap().is_empty());
    // The queues run on the same clock.
    let (a, b) = (out.queue_ns(), inp.queue_ns());
    sleep(Duration::from_millis(20));
    let (a2, b2) = (out.queue_ns(), inp.queue_ns());
    for passed in [a2 - a, b2 - b] {
        assert!((19 * MS..40 * MS).contains(&passed), "{passed}");
    }
}

/// A note-on read: its source, stamp and pitch.
type Note = ((i32, i32), Option<u64>, u32);

/// The next note-on read.
fn next_note(inp: &mut AlsaSeq) -> Result<Note, ReadError> {
    let e = inp.read()?;
    match e.body {
        Body::Short {
            kind: kind::NOTEON,
            param,
            ..
        } => Ok((e.source, e.time_ns, param)),
        other => panic!("not a note-on: {other:?}"),
    }
}

#[test]
fn what_arrives_is_stamped_and_what_is_dropped_never_arrives() {
    let Some(_one) = live() else { return };
    // The two queues start 50 ms apart: a stamp of the sender's queue
    // would be read as 50 ms older.
    let mut inp = AlsaSeq::open(IN_CLIENT).unwrap();
    sleep(Duration::from_millis(50));
    let mut out = AlsaSeq::open(OUT_CLIENT).unwrap();
    let source = out.make_port(SOURCE, PortKind::VirtualSource).unwrap();
    let port = inp.make_port("Test Input", PortKind::Input).unwrap();
    inp.connect_from(port, (out.client(), source)).unwrap();
    let note = |n: u32| SeqEvent::Short {
        kind: kind::NOTEON,
        channel: 0,
        param: n,
        value: 100,
    };
    // Sent now and read 30 ms later: stamped with our queue's time when
    // it arrived, not when it was read.
    let at = out.queue_ns();
    out.send(source, at, &note(60)).unwrap();
    sleep(Duration::from_millis(30));
    let queue_now = inp.queue_ns();
    let (from, stamp, n) = next_note(&mut inp).unwrap();
    assert_eq!((from, n), ((out.client(), source), 60));
    let waited = queue_now - stamp.expect("a real-time stamp");
    assert!((25 * MS..60 * MS).contains(&waited), "{waited}");
    assert_eq!(next_note(&mut inp), Err(ReadError::Empty));
    // Scheduled ahead and dropped: it never arrives.
    let at = out.queue_ns() + 100 * MS;
    out.send(source, at, &note(61)).unwrap();
    out.drop_output();
    sleep(Duration::from_millis(200));
    assert_eq!(next_note(&mut inp), Err(ReadError::Empty));
    // Scheduled ahead and kept: it arrives at its time.
    let at = out.queue_ns() + 50 * MS;
    out.send(source, at, &note(62)).unwrap();
    sleep(Duration::from_millis(20));
    assert_eq!(next_note(&mut inp), Err(ReadError::Empty));
    sleep(Duration::from_millis(80));
    assert_eq!(next_note(&mut inp).unwrap().2, 62);
}

/// Our sending client with a virtual source, sending one event per call
/// (no 256-byte pieces), and a listener that hears it.
fn raw_pair() -> (AlsaSeq, i32, SourceListener, Heard) {
    let mut out = AlsaSeq::open(OUT_CLIENT).unwrap();
    let source = out.make_port(SOURCE, PortKind::VirtualSource).unwrap();
    let (heard, sink) = collector();
    let listener = SourceListener::connect_own_only(IN_CLIENT, sink).unwrap();
    assert_eq!(listener.sources().len(), 1);
    (out, source, listener, heard)
}

/// A SysEx of `len` bytes, F0 to F7.
fn sysex(len: usize) -> Vec<u8> {
    let mut b = vec![0xF0];
    b.extend((0..len - 2).map(|i| (i % 128) as u8));
    b.push(0xF7);
    b
}

#[test]
fn a_twenty_kilobyte_sysex_in_one_event_and_the_note_after_it_arrive() {
    let Some(_one) = live() else { return };
    let (mut out, source, listener, heard) = raw_pair();
    // One event, more than alsa-lib's default read buffer (500 events,
    // 14 000 bytes) and less than the input pool (2000 cells).
    let big = sysex(20 * 1024);
    let note = SeqEvent::Short {
        kind: kind::NOTEON,
        channel: 0,
        param: 60,
        value: 100,
    };
    let at = out.queue_ns();
    let sent = now_ns();
    out.send(source, at, &SeqEvent::Sysex(big.clone())).unwrap();
    out.send(source, at, &note).unwrap();
    assert!(
        until(Duration::from_secs(1), || count(&heard) == 2),
        "{} heard, {} dropped",
        count(&heard),
        listener.dropped()
    );
    let got = lock(&heard).clone();
    assert_eq!(got[0].2, big);
    assert_eq!(got[1].2, [0x90, 60, 100]);
    let off = got[1].1.abs_diff(sent);
    assert!(off <= 3 * MS, "the note is {off} ns from its stamp");
    assert_eq!(listener.dropped(), 0);
}

#[test]
fn input_that_cannot_be_read_never_deafens_the_listener() {
    let Some(_one) = live() else { return };
    let (mut out, source, listener, heard) = raw_pair();
    // Larger than any read buffer: the input pool refuses it whole, or the
    // listener reads it, or it drops what it cannot read.
    let at = out.queue_ns();
    out.send(source, at, &SeqEvent::Sysex(sysex(20 * 1024)))
        .unwrap();
    sleep(Duration::from_millis(100));
    let later = [0x90, 61, 90];
    let note = SeqEvent::Short {
        kind: kind::NOTEON,
        channel: 0,
        param: 61,
        value: 90,
    };
    let at = out.queue_ns();
    out.send(source, at, &note).unwrap();
    let heard_it = || bytes(&heard).iter().any(|b| *b == later);
    assert!(
        until(Duration::from_secs(1), heard_it),
        "{} heard, {} dropped",
        count(&heard),
        listener.dropped()
    );
}

#[test]
fn the_sinks_play_through_the_virtual_source() {
    let Some(_one) = live() else { return };
    let mut sinks = LinuxSinks::new();
    let sink = sinks.make(TargetIdx(0), &TargetKind::MidiVirtualSource, 48_000.0, 512);
    let Ok(Sink::Midi(mut out)) = sink else {
        panic!("not a MIDI sink: {sink:?}");
    };
    let (heard, collect) = collector();
    let listener = SourceListener::connect_own_only(IN_CLIENT, collect).unwrap();
    assert_eq!(listener.sources().len(), 1);
    assert!(listener.sources()[0].name.ends_with(VIRTUAL_SOURCE_NAME));
    assert!(out.send(now_ns() + 5 * MS, &[0xB3, 7, 99]));
    assert!(until(Duration::from_secs(1), || count(&heard) == 1));
    assert_eq!(bytes(&heard), [vec![0xB3, 7, 99]]);
    // The Built-in Synth is the SoundFont player: an instrument with a
    // font, else the font's problem in words (host track H5).
    let built_in = sinks.make(TargetIdx(1), &TargetKind::BuiltinSynth, 48_000.0, 512);
    match built_in {
        Ok(Sink::Instrument(_)) => assert_eq!(core_synth::font_problem(), None),
        Err(BackendError::Sounds(why)) => {
            assert_eq!(Some(why), core_synth::font_problem());
        }
        other => panic!("not the Built-in Synth: {other:?}"),
    }
}
