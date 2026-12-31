//! Carrying out the acts of the button rules on the loops.

use super::{LoopEngine, Take, of, on_a_beat};
use crate::looper::clock::{Unit, rounded_beats};
use crate::looper::place::{FAR, Rounds};
use crate::looper::playback::{Ending, Voice, Which};
use crate::looper::port::Port;
use crate::looper::rules::{Act, Acts, LoopId, LoopState, StopAt};
use crate::looper::tape::{Made, Tape};

impl LoopEngine {
    /// Carries out the acts of a press made at run frame `run`. // RT
    pub(super) fn carry_out(&mut self, acts: Acts, run: i64, port: &mut dyn Port) {
        for act in acts {
            match act {
                Act::StartRecording(id) => self.start_recording(id, run, port),
                Act::EndRecording { id, then_play } => {
                    let open = self.tape(id).open_since(self.now);
                    self.end_recording(id, then_play, run.max(open));
                }
                Act::PlayFromTop(id) => self.play_from_top(id, run),
                Act::OpenOverdub(id) => {
                    let shift = self.shift;
                    self.limited |= self.cut;
                    let (tape, _) = self.parts(id);
                    tape.open_overdub(run.max(tape.began), shift);
                }
                Act::KeepOverdub(id) => {
                    let (tape, mut w) = self.parts(id);
                    let close = tape.meant_close(run.max(tape.open_since(w.now)));
                    tape.close_overdub(close, &mut w);
                }
                Act::DropRound(id) => {
                    let (tape, mut w) = self.parts(id);
                    tape.drop_round(run.max(tape.open_since(w.now)), &mut w);
                }
                Act::Silence(id, at) => self.silence(id, at, run),
                Act::PlayOn(id) => {
                    let (tape, mut w) = self.parts(id);
                    tape.play_on(&mut w);
                }
                Act::Erase(id) => {
                    let (tape, mut w) = self.parts(id);
                    tape.erase(&mut w);
                    *of(&mut self.takes, id) = None;
                }
                Act::StartWithSong(id) => self.start_with_song(id),
            }
        }
    }

    /// Where a loop pressed at run frame `run` starts: its first run frame,
    /// and its distance from the origin. On the nearest beat if it is
    /// `synced`. If nothing else sounds, the origin moves to it; and while
    /// the song is stopped it then starts at once and sets the beat. // RT
    fn place_start(&mut self, id: LoopId, run: i64, synced: bool) -> (i64, f64) {
        let here = self.clock.at(run);
        let alone = matches!(
            self.rules.state(id.other()),
            LoopState::Empty | LoopState::Waiting | LoopState::Stopped
        );
        if alone && !here.playing {
            // If the song plays by now, the beat is its own already.
            if !self.clock.played_since(run) {
                self.clock.restart(run, self.now);
            }
            self.origin = run as f64;
            return (run, 0.0);
        }
        let (beats, start) = if synced {
            let beats = here.nearest_beat(run);
            (beats, here.run_at(beats))
        } else {
            (here.beats_at(run as f64), run as f64)
        };
        if alone {
            let bar = here.bar_before(beats);
            self.origin = here.run_at(bar);
            return (start.round() as i64, beats - bar);
        }
        let distance = here.quarters(start - self.origin);
        let distance = on_a_beat(distance, synced, &here.grid);
        (start.round() as i64, distance)
    }

    /// Records the first layer. // RT
    pub(super) fn start_recording(&mut self, id: LoopId, run: i64, port: &mut dyn Port) {
        let spec = *of(&mut self.specs, id);
        let here = self.clock.at(run);
        let synced = spec.unit != Unit::Free && here.beat() >= self.shortest as f64;
        let room = self.out.has_room();
        let (tape, _) = self.parts(id);
        let audio = if room && tape.capture.keep_spare(port) {
            port.layer()
        } else {
            None
        };
        let Some(audio) = audio else {
            *of(&mut self.full, id) = true;
            let acts = self.rules.ended(id, run.unsigned_abs());
            // Erases it: nothing is started here again.
            for act in acts {
                if let Act::Erase(id) = act {
                    let (tape, mut w) = self.parts(id);
                    tape.erase(&mut w);
                }
            }
            return;
        };
        let (start, offset_beats) = self.place_start(id, run, synced);
        let beat = if synced { here.beat() } else { 0.0 };
        let unit = match spec.unit {
            Unit::Bars => u32::from(here.grid.beats_per_bar),
            _ => 1,
        };
        let set = synced && spec.count > 0;
        let set_frames = f64::from(spec.count) * f64::from(unit) * beat;
        let set_end = start + (set_frames.round() as i64).min(FAR);
        *of(&mut self.takes, id) = Some(Take {
            start,
            set_end: set.then_some(set_end),
            end: None,
            then_play: true,
            spec,
            grid: here.grid,
            beat,
            unit,
            offset_beats,
            jumped: false,
            late: 0,
        });
        let shift = self.shift;
        self.limited |= self.cut;
        let (tape, _) = self.parts(id);
        tape.unit = f64::from(unit) * beat;
        tape.record_first(start, shift, audio);
    }

    /// Ends the first layer as pressed at run frame `run`; if its end is
    /// known, only what it does then may change. // RT
    fn end_recording(&mut self, id: LoopId, then_play: bool, run: i64) {
        let Some(take) = of(&mut self.takes, id) else {
            return;
        };
        take.then_play = then_play;
        if !then_play {
            self.hold_back(id);
        }
        let Some(take) = of(&mut self.takes, id) else {
            return;
        };
        if take.end.is_some() {
            return;
        }
        let elapsed = (run - take.start).max(0);
        let beats = if take.beat > 0.0 {
            rounded_beats(take.spec, elapsed.unsigned_abs(), &take.grid)
        } else {
            None
        };
        let free = elapsed.max(self.shortest);
        self.set_first_length(id, beats, free);
    }

    /// Makes the first layer this many beats long, or `free` frames. // RT
    fn set_first_length(&mut self, id: LoopId, beats: Option<u32>, free: i64) {
        let Some(take) = of(&mut self.takes, id) else {
            return;
        };
        let exact = beats.map_or(free as f64, |b| f64::from(b) * take.beat);
        let frames = (exact.round() as i64).min(FAR);
        take.end = Some(take.start + frames);
        let take = *take;
        self.hold_back(id);
        let (tape, w) = self.parts(id);
        let at_half = tape.capture.first().is_some_and(|s| s.is_half());
        let made = Made {
            spec: take.spec,
            half_beats: beats.map(|b| if at_half { b } else { b.saturating_mul(2) }),
            beat: take.beat,
            bpm: take.grid.bpm,
            beats_per_bar: take.grid.beats_per_bar,
            offset_beats: take.offset_beats,
        };
        tape.end_first(frames, exact, made, w.scratch);
    }

    /// Plays a stopped loop from its top. // RT
    pub(super) fn play_from_top(&mut self, id: LoopId, run: i64) {
        let synced = self.tape(id).made.beat > 0.0;
        let (start, offset_beats) = self.place_start(id, run, synced);
        self.parts(id).0.made.offset_beats = offset_beats;
        self.play_as_from(id, start);
    }

    /// Plays a stopped loop on as if its round had begun at run frame
    /// `start`, to the frame, so that two loops lie as they did. It keeps its
    /// distance from the origin: for the `first` one the origin moves to
    /// where that says, and the beat with it if the song is stopped. // RT
    pub(super) fn go_on(&mut self, id: LoopId, start: i64, first: bool) {
        if first {
            let synced = self.tape(id).made.beat > 0.0;
            self.place_start(id, start, synced);
            let here = self.clock.now();
            let distance = self.tape(id).made.offset_beats;
            self.origin = here.run_at(here.beats_at(start as f64) - distance);
        }
        self.play_as_from(id, start);
    }

    /// Plays a loop whose round begins, or began, at run frame `start`. // RT
    fn play_as_from(&mut self, id: LoopId, start: i64) {
        let (tape, mut w) = self.parts(id);
        let rounds = Rounds {
            start,
            base: 0,
            half: tape.half,
            ..tape.rounds
        };
        tape.turn(rounds, tape.reverse, &mut w);
        tape.start(start.max(w.now), &mut w);
        tape.began = start;
    }

    /// Plays a loop from now on, in its place against the bar. // RT
    fn start_with_song(&mut self, id: LoopId) {
        let here = self.from.map_or_else(|| self.clock.now(), |(_, from)| from);
        let origin = self.origin;
        let (tape, mut w) = self.parts(id);
        let bar_beats = here.beats_at(origin);
        let start = here.run_at(bar_beats + tape.made.offset_beats);
        let rounds = Rounds {
            start: start.round() as i64,
            base: 0,
            half: tape.half,
            ..tape.rounds
        };
        let plays = tape.voice.is_some_and(|v| v.ending == Ending::Never);
        if plays && tape.rounds == rounds {
            // It is in its place.
            return;
        }
        tape.turn(rounds, tape.reverse, &mut w);
        tape.start(w.now, &mut w);
    }

    /// Stops the loop's sound as pressed at run frame `run`. // RT
    fn silence(&mut self, id: LoopId, at: StopAt, run: i64) {
        let (tape, mut w) = self.parts(id);
        let Some(voice) = tape.voice else {
            return;
        };
        if at == StopAt::Now {
            tape.stop(&mut w);
            return;
        }
        let end = tape.rounds.round_at(run.max(tape.began)).end();
        // Its last frames are already blended into its start, so it has
        // faded by the end.
        let last = end - tape.fade;
        if run < voice.from.min(tape.began) || last <= w.now {
            tape.voice = Some(Voice {
                ending: Ending::At(w.now),
                ..voice
            });
        } else if at == StopAt::LoopEnd {
            tape.voice = Some(Voice {
                ending: Ending::At(last),
                ..voice
            });
        } else {
            let mut voice = voice;
            if run < w.now {
                // Part of the fade is missed: go on from where it is.
                tape.fade_out(Which::All, w.now, w.scratch);
                if voice.from <= w.now {
                    voice.from = w.now;
                    voice.soft = true;
                }
            }
            tape.voice = Some(Voice {
                ending: Ending::Fade(run, end),
                ..voice
            });
        }
    }

    /// The memory ran out: ends the recording at run frame `close`. // RT
    pub(super) fn run_out(&mut self, id: LoopId, close: i64, port: &mut dyn Port) {
        *of(&mut self.full, id) = true;
        if self.tape(id).capture.writes_closed() {
            // Its button was pressed before; only the end of its input is
            // still coming in.
            let first = self.tape(id).capture.first().copied();
            if first.is_some_and(|first| close <= first.open) {
                self.no_loop(id);
                return;
            }
            let (tape, mut w) = self.parts(id);
            if first.is_some() {
                tape.cut_first(close);
            } else {
                tape.cut_short(close, &mut w);
            }
            return;
        }
        let acts = self.rules.ended(id, close.unsigned_abs());
        self.carry_out(acts, close, port);
        let Some(first) = self.tape(id).capture.first().copied() else {
            // Should the rules know of no overdub, it still ends.
            let (tape, mut w) = self.parts(id);
            tape.close_overdub(close, &mut w);
            return;
        };
        let written = close - first.open;
        if written <= 0 {
            self.no_loop(id);
            return;
        }
        if first_length(self.tape(id)).is_some_and(|frames| written >= frames) {
            return;
        }
        // Rounded up, it would end in silence. Cut it to the bars or beats
        // that are there, if it does not play yet.
        if let Some(take) = *of(&mut self.takes, id) {
            let unit = f64::from(take.unit) * take.beat;
            let units = (written as f64 / unit).floor();
            if unit <= 0.0 && written >= self.shortest {
                self.set_first_length(id, None, written);
                return;
            }
            if unit > 0.0 && units >= 1.0 {
                self.set_first_length(id, Some(units as u32 * take.unit), 0);
                return;
            }
        }
        let fade = self.fade;
        self.parts(id).0.cut_first((close - fade).max(first.open));
    }

    /// Not a frame of the first layer could be written: the loop is
    /// empty. // RT
    fn no_loop(&mut self, id: LoopId) {
        self.rules.loaded(id, false, false);
        *of(&mut self.takes, id) = None;
        let (tape, mut w) = self.parts(id);
        tape.erase(&mut w);
    }
}

/// The length of the first layer being recorded, once known. // RT
fn first_length(tape: &Tape) -> Option<i64> {
    tape.capture.first().and_then(|s| s.frames)
}
