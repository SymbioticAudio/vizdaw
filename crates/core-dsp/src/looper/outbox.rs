//! What waits to leave the audio thread: layers let go of, which must not
//! be freed here, and the news about them.

use std::sync::Arc;

use super::memory::{CHUNK_FRAMES, LayerAudio};
use super::port::{LayerFacts, MAX_LAYERS, Out, Port};
use super::rules::LoopId;

/// The most layers the two loops can hold: their lists, and one each being
/// recorded.
const MOST_HELD: usize = 2 * (MAX_LAYERS + 1);

/// How far the sending of a layer's chunks has come.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Sending {
    /// The next chunk to look at.
    next: usize,
    /// Whether the host has been sent any.
    any: bool,
}

impl Sending {
    /// Sends the chunks that lie before frame `limit`; the one it cuts goes
    /// too if `cut`. False if the host would not take one. // RT
    pub fn send(
        &mut self,
        audio: &LayerAudio,
        layer: u32,
        limit: i64,
        cut: bool,
        port: &mut dyn Port,
    ) -> bool {
        let limit = usize::try_from(limit).unwrap_or(0);
        let whole = limit / CHUNK_FRAMES;
        let cut = cut && limit % CHUNK_FRAMES > 0;
        let end = audio.places().min(whole + usize::from(cut));
        while self.next < end {
            if let Some(chunk) = audio.chunk(self.next) {
                let out = Out::LayerChunk {
                    layer,
                    index: self.next as u32,
                    chunk: Arc::clone(chunk),
                };
                // What comes back is one more holder of a chunk that the
                // layer holds: dropping it frees nothing.
                if port.send(out).is_err() {
                    return false;
                }
                self.any = true;
            }
            self.next += 1;
        }
        true
    }
}

/// A finished layer the host has still to be told of.
#[derive(Debug, Clone, Copy)]
pub(super) struct Finished {
    pub layer: u32,
    pub id: LoopId,
    pub frames: i64,
    pub facts: LayerFacts,
    pub sending: Sending,
}

impl Finished {
    /// Sends what is left of the layer, then that it is done. False if the
    /// host would not take all of it: call again. // RT
    pub fn send(&mut self, audio: &LayerAudio, port: &mut dyn Port) -> bool {
        let done = Out::LayerDone {
            layer: self.layer,
            id: self.id,
            frames: self.frames.unsigned_abs(),
            facts: self.facts,
        };
        self.sending
            .send(audio, self.layer, self.frames, true, port)
            && port.send(done).is_ok()
    }
}

/// What the host must hear about a layer before it gets the audio back.
#[derive(Debug, Clone, Copy)]
pub(super) enum News {
    /// Nothing.
    None,
    /// It is finished.
    Finished(Finished),
    /// It will not be.
    Dropped(u32),
}

impl News {
    /// That a layer is given up, if the host knows of it. // RT
    pub fn dropped(layer: u32, sending: Sending) -> News {
        if sending.any {
            News::Dropped(layer)
        } else {
            News::None
        }
    }
}

/// Layers on their way out: first in, first out, but the finished layers of
/// a loop in the order they were made.
pub(super) struct Outbox {
    /// A ring.
    places: Box<[Option<(News, LayerAudio)>]>,
    /// The place of the oldest.
    first: usize,
    /// How many there are.
    len: usize,
}

impl Outbox {
    /// An empty one. Allocates.
    pub fn new() -> Outbox {
        Outbox {
            places: std::iter::repeat_with(|| None)
                .take(2 * MOST_HELD)
                .collect(),
            first: 0,
            len: 0,
        }
    }

    /// Whether every layer the loops can hold would fit. Only while it does
    /// may they take another, so [`Outbox::put`] always has room. // RT
    pub fn has_room(&self) -> bool {
        self.places.len() - self.len >= MOST_HELD
    }

    /// Whether a finished layer of loop `id` that the host has not been told
    /// of is here. // RT
    pub fn unannounced(&self, id: LoopId) -> bool {
        let size = self.places.len().max(1);
        let mut held = (0..self.len).map(|i| self.places.get((self.first + i) % size));
        held.any(|place| match place {
            Some(Some((News::Finished(finished), _))) => finished.id == id,
            _ => false,
        })
    }

    /// Lets go of a layer. // RT
    pub fn put(&mut self, news: News, audio: LayerAudio) {
        let place = (self.first + self.len) % self.places.len().max(1);
        match self.places.get_mut(place) {
            Some(place) if place.is_none() => {
                *place = Some((news, audio));
                self.len += 1;
            }
            // Not reached; a leak would be better than freeing here.
            _ => std::mem::forget(audio),
        }
        if let News::Finished(finished) = news {
            self.put_in_order(&finished);
        }
    }

    /// Moves the newest, which is `finished`, before the layers of its loop
    /// that were made later: one undone goes before the loop is
    /// cleared. // RT
    fn put_in_order(&mut self, finished: &Finished) {
        let size = self.places.len().max(1);
        let made_later = |place: &Option<(News, LayerAudio)>| match place {
            Some((News::Finished(f), _)) => f.id == finished.id && f.layer > finished.layer,
            _ => false,
        };
        let first = self.first;
        let mut held = (0..self.len).map(|i| self.places.get((first + i) % size));
        let Some(to) = held.position(|place| place.is_some_and(made_later)) else {
            return;
        };
        for i in (to + 1..self.len).rev() {
            self.places.swap((first + i) % size, (first + i - 1) % size);
        }
    }

    /// Sends as much as the host takes. True if all of it went. `earlier`
    /// sends what must go before a finished layer. // RT
    pub fn send(
        &mut self,
        port: &mut dyn Port,
        mut earlier: impl FnMut(&Finished, &mut dyn Port) -> bool,
    ) -> bool {
        while self.len > 0 {
            let Some(place) = self.places.get_mut(self.first) else {
                return false;
            };
            if let Some((news, audio)) = place {
                let told = match news {
                    News::None => true,
                    News::Finished(finished) => {
                        earlier(finished, port) && finished.send(audio, port)
                    }
                    News::Dropped(layer) => port.send(Out::LayerDropped { layer: *layer }).is_ok(),
                };
                if !told {
                    return false;
                }
                *news = News::None;
            }
            if let Some((news, audio)) = place.take() {
                match port.send(Out::Retired(audio)) {
                    Ok(()) => {}
                    Err(Out::Retired(audio)) => {
                        *place = Some((news, audio));
                        return false;
                    }
                    // A host that gives back something else.
                    Err(other) => std::mem::forget(other),
                }
            }
            self.first = (self.first + 1) % self.places.len();
            self.len -= 1;
        }
        true
    }
}
