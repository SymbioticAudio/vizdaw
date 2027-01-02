//! The looper's button rules: what each press means in each state.

use core_dsp::looper::{Act, LoopId, LoopState, Options, Press, Rules, StopAt};

use Act::*;
use LoopId::{One, Two};
use LoopState::*;

const RATE: f64 = 48_000.0;
/// 40 ms at [`RATE`].
const BOUNCE: u64 = 1_920;
/// 150 ms at [`RATE`].
const ENDED: u64 = 7_200;

fn options() -> Options {
    Options {
        take_turns: false,
        stop_at: StopAt::LoopEnd,
        with_song: true,
    }
}

fn turns() -> Options {
    Options {
        take_turns: true,
        ..options()
    }
}

/// Rules with a clock that moves a second before each press, so that no
/// press is taken for a bounce.
struct Rig {
    rules: Rules,
    run: u64,
}

impl Rig {
    fn new(options: Options) -> Rig {
        Rig {
            rules: Rules::new(options, RATE),
            run: 0,
        }
    }

    fn press(&mut self, p: Press) -> Vec<Act> {
        self.run += 48_000;
        self.rules.press(p, self.run).into_iter().collect()
    }

    fn state(&self, id: LoopId) -> LoopState {
        self.rules.state(id)
    }

    fn on(&self, id: LoopId) -> bool {
        self.rules.is_on(id)
    }

    /// Takes an empty loop to `state` by presses and arrivals.
    fn to(&mut self, id: LoopId, state: LoopState) {
        if state == Empty {
            return;
        }
        self.press(Press::Loop(id));
        if state != Waiting {
            self.rules.arrived(id, Recording);
        }
        if !matches!(state, Waiting | Recording) {
            self.press(Press::Loop(id));
        }
        if !matches!(state, Waiting | Recording | Finishing) {
            self.rules.arrived(id, Playing);
        }
        match state {
            Overdubbing => {
                self.press(Press::Loop(id));
            }
            // Stop and Song Stop reach both loops: ask for these two
            // states only while the other loop is empty.
            Ending => {
                self.press(Press::Stop);
            }
            Stopped => {
                self.press(Press::SongStop);
            }
            _ => {}
        }
        assert_eq!(self.state(id), state);
    }
}

fn other(id: LoopId) -> LoopId {
    if id == One { Two } else { One }
}

/// `act` for the other loop.
fn mirrored(act: Act) -> Act {
    match act {
        StartRecording(id) => StartRecording(other(id)),
        EndRecording { id, then_play } => EndRecording {
            id: other(id),
            then_play,
        },
        PlayFromTop(id) => PlayFromTop(other(id)),
        OpenOverdub(id) => OpenOverdub(other(id)),
        KeepOverdub(id) => KeepOverdub(other(id)),
        DropRound(id) => DropRound(other(id)),
        Silence(id, at) => Silence(other(id), at),
        PlayOn(id) => PlayOn(other(id)),
        Erase(id) => Erase(other(id)),
        StartWithSong(id) => StartWithSong(other(id)),
    }
}

/// A rig with loop one in `state`.
fn at(state: LoopState) -> Rig {
    let mut rig = Rig::new(options());
    rig.to(One, state);
    rig
}

#[test]
fn every_state_answers_every_press() {
    let lp = Press::Loop(One);
    let stop = Press::Stop;
    let clear = Press::Clear(One);
    let all = Press::ClearAll;
    let play = Press::SongPlay;
    let halt = Press::SongStop;
    let end = |then_play| EndRecording { id: One, then_play };
    let now = Silence(One, StopAt::Now);
    let erase = vec![Erase(One)];
    // state, press, acts, next state, on
    type Row = (LoopState, Press, Vec<Act>, LoopState, bool);
    let mut rows: Vec<Row> = vec![
        (Empty, lp, vec![StartRecording(One)], Waiting, false),
        (Empty, stop, vec![], Empty, false),
        (Empty, clear, vec![], Empty, false),
        (Empty, all, vec![], Empty, false),
        (Empty, play, vec![], Empty, false),
        (Empty, halt, vec![], Empty, false),
        (Waiting, lp, erase.clone(), Empty, false),
        (Waiting, stop, erase.clone(), Empty, false),
        (Waiting, play, vec![], Waiting, false),
        (Waiting, halt, erase.clone(), Empty, false),
        (Recording, lp, vec![end(true)], Finishing, true),
        (Recording, stop, vec![end(false)], Finishing, false),
        (Recording, play, vec![], Recording, false),
        (Recording, halt, vec![end(false)], Finishing, false),
        (Finishing, lp, vec![], Finishing, true),
        (Finishing, stop, vec![end(false)], Finishing, false),
        (Finishing, play, vec![], Finishing, true),
        (Finishing, halt, vec![end(false)], Finishing, true),
        (Playing, lp, vec![OpenOverdub(One)], Overdubbing, true),
        (
            Playing,
            stop,
            vec![Silence(One, StopAt::LoopEnd)],
            Ending,
            false,
        ),
        (Playing, play, vec![StartWithSong(One)], Playing, true),
        (Playing, halt, vec![now], Stopped, true),
        (Overdubbing, lp, vec![KeepOverdub(One)], Playing, true),
        (
            Overdubbing,
            stop,
            vec![DropRound(One), Silence(One, StopAt::LoopEnd)],
            Ending,
            false,
        ),
        (
            Overdubbing,
            play,
            vec![KeepOverdub(One), StartWithSong(One)],
            Playing,
            true,
        ),
        (
            Overdubbing,
            halt,
            vec![KeepOverdub(One), now],
            Stopped,
            true,
        ),
        (Ending, lp, vec![PlayOn(One)], Playing, true),
        (Ending, stop, vec![now], Stopped, false),
        (Ending, play, vec![], Ending, false),
        (Ending, halt, vec![now], Stopped, false),
        (Stopped, lp, vec![PlayFromTop(One)], Playing, true),
        (Stopped, stop, vec![], Stopped, false),
        (Stopped, play, vec![StartWithSong(One)], Playing, true),
        (Stopped, halt, vec![], Stopped, true),
    ];
    for state in [
        Waiting,
        Recording,
        Finishing,
        Playing,
        Overdubbing,
        Ending,
        Stopped,
    ] {
        rows.push((state, clear, erase.clone(), Empty, false));
        rows.push((state, all, erase.clone(), Empty, false));
    }
    assert_eq!(rows.len(), 8 * 6);
    for (state, press, acts, next, on) in rows {
        for id in [One, Two] {
            let mut rig = Rig::new(options());
            rig.to(id, state);
            let (press, acts) = match (id, press) {
                (One, press) => (press, acts.clone()),
                (Two, press) => {
                    let press = match press {
                        Press::Loop(id) => Press::Loop(other(id)),
                        Press::Clear(id) => Press::Clear(other(id)),
                        both => both,
                    };
                    (press, acts.iter().copied().map(mirrored).collect())
                }
            };
            let case = format!("{id:?} {state:?} {press:?}");
            assert_eq!(rig.press(press), acts, "{case}");
            assert_eq!(rig.state(id), next, "{case}");
            assert_eq!(rig.on(id), on, "{case}");
            assert_eq!(rig.state(other(id)), Empty, "{case}");
        }
    }
}

#[test]
fn a_loop_stopped_by_the_looper_is_off_for_the_song() {
    let mut rig = at(Ending);
    rig.press(Press::Stop);
    assert_eq!(rig.press(Press::SongPlay), []);
    assert_eq!(rig.state(One), Stopped);
}

#[test]
fn stop_at_now_stops_at_once() {
    let mut rig = Rig::new(Options {
        stop_at: StopAt::Now,
        ..options()
    });
    rig.to(One, Playing);
    assert_eq!(rig.press(Press::Stop), [Silence(One, StopAt::Now)]);
    assert_eq!(rig.state(One), Stopped);
    assert!(!rig.on(One));
}

#[test]
fn arrived_takes_only_the_waited_for_states() {
    let all = [
        Empty,
        Waiting,
        Recording,
        Finishing,
        Playing,
        Overdubbing,
        Ending,
        Stopped,
    ];
    for from in all {
        for to in all {
            let mut rig = at(from);
            rig.rules.arrived(One, to);
            let taken = matches!(
                (from, to),
                (Waiting, Recording) | (Finishing, Playing) | (Ending, Stopped)
            );
            let want = if taken { to } else { from };
            assert_eq!(rig.state(One), want, "{from:?} -> {to:?}");
        }
    }
}

#[test]
fn a_finishing_loop_arrives_as_the_last_end_said() {
    let mut rig = at(Finishing);
    rig.press(Press::SongStop);
    rig.rules.arrived(One, Playing);
    assert_eq!(rig.state(One), Finishing);
    rig.rules.arrived(One, Stopped);
    assert_eq!(rig.state(One), Stopped);
    assert!(rig.on(One));
}

#[test]
fn loop_two_can_go_first() {
    let mut rig = Rig::new(options());
    assert_eq!(rig.press(Press::Loop(Two)), [StartRecording(Two)]);
    assert_eq!(rig.state(Two), Waiting);
    assert_eq!(rig.state(One), Empty);
    rig.rules.arrived(Two, Recording);
    assert_eq!(
        rig.press(Press::Loop(One)),
        [
            EndRecording {
                id: Two,
                then_play: true
            },
            StartRecording(One)
        ]
    );
}

#[test]
fn pressing_two_ends_one_and_starts_two() {
    for (options, then_play) in [(options(), true), (turns(), false)] {
        let mut rig = Rig::new(options);
        rig.to(One, Recording);
        assert_eq!(
            rig.press(Press::Loop(Two)),
            [EndRecording { id: One, then_play }, StartRecording(Two)]
        );
        assert_eq!(rig.state(One), Finishing);
        assert_eq!(rig.on(One), then_play);
        assert_eq!(rig.state(Two), Waiting);
    }
}

#[test]
fn a_press_on_one_loop_erases_the_other_while_it_waits() {
    for options in [options(), turns()] {
        let mut rig = Rig::new(options);
        rig.to(One, Waiting);
        assert_eq!(
            rig.press(Press::Loop(Two)),
            [Erase(One), StartRecording(Two)]
        );
        assert_eq!(rig.state(One), Empty);
        assert_eq!(rig.state(Two), Waiting);
    }
}

#[test]
fn a_finishing_loop_pressed_while_the_other_records_does_nothing() {
    for options in [options(), turns()] {
        let mut rig = Rig::new(options);
        rig.to(One, Finishing);
        rig.press(Press::Loop(Two));
        rig.rules.arrived(Two, Recording);
        assert_eq!(rig.press(Press::Loop(One)), []);
        assert_eq!(rig.state(One), Finishing);
        assert_eq!(rig.state(Two), Recording);
    }
}

#[test]
fn clear_never_ends_the_other_recording() {
    for options in [options(), turns()] {
        let mut rig = Rig::new(options);
        rig.to(One, Playing);
        rig.press(Press::Loop(Two));
        rig.rules.arrived(Two, Recording);
        assert_eq!(rig.press(Press::Clear(One)), [Erase(One)]);
        assert_eq!(rig.state(Two), Recording);
    }
}

#[test]
fn together_leaves_a_finishing_or_overdubbing_loop_alone() {
    for state in [Finishing, Overdubbing] {
        let mut rig = at(state);
        assert_eq!(rig.press(Press::Loop(Two)), [StartRecording(Two)]);
        assert_eq!(rig.state(One), state);
        assert!(rig.on(One));
    }
}

#[test]
fn take_turns_silences_the_other_with_stop_at() {
    for stop_at in [StopAt::Now, StopAt::LoopEnd, StopAt::Fade] {
        let after = if stop_at == StopAt::Now {
            Stopped
        } else {
            Ending
        };
        let mut rig = Rig::new(Options { stop_at, ..turns() });
        rig.to(One, Playing);
        assert_eq!(
            rig.press(Press::Loop(Two)),
            [Silence(One, stop_at), StartRecording(Two)]
        );
        assert_eq!(rig.state(One), after);
        assert!(!rig.on(One));
    }
}

#[test]
fn take_turns_stops_the_other_when_a_loop_resumes() {
    // Loop two stopped, loop one playing: resuming two stops one.
    let mut rig = Rig::new(turns());
    rig.to(Two, Playing);
    rig.press(Press::Loop(One));
    rig.rules.arrived(Two, Stopped);
    rig.rules.arrived(One, Recording);
    rig.press(Press::Loop(One));
    rig.rules.arrived(One, Playing);
    assert_eq!(
        rig.press(Press::Loop(Two)),
        [Silence(One, StopAt::LoopEnd), PlayFromTop(Two)]
    );
    assert!(rig.on(Two) && !rig.on(One));
    // PlayOn resumes too.
    rig.press(Press::Stop);
    rig.rules.arrived(One, Stopped);
    assert_eq!(rig.press(Press::Loop(Two)), [PlayOn(Two)]);
}

#[test]
fn take_turns_keeps_an_overdub_before_silencing_it() {
    let mut rig = Rig::new(turns());
    rig.to(One, Overdubbing);
    assert_eq!(
        rig.press(Press::Loop(Two)),
        [
            KeepOverdub(One),
            Silence(One, StopAt::LoopEnd),
            StartRecording(Two)
        ]
    );
    assert_eq!(rig.state(One), Ending);
    assert!(!rig.on(One));
}

#[test]
fn take_turns_ends_a_finishing_loop_without_play() {
    let mut rig = Rig::new(turns());
    rig.to(One, Finishing);
    assert_eq!(
        rig.press(Press::Loop(Two)),
        [
            EndRecording {
                id: One,
                then_play: false
            },
            StartRecording(Two)
        ]
    );
    assert!(!rig.on(One));
}

#[test]
fn take_turns_leaves_an_ending_loop_to_run_out() {
    let mut rig = Rig::new(turns());
    rig.to(One, Ending);
    assert_eq!(rig.press(Press::Loop(Two)), [StartRecording(Two)]);
    assert_eq!(rig.state(One), Ending);
}

#[test]
fn take_turns_turns_a_stopped_loop_off() {
    let mut rig = Rig::new(turns());
    rig.to(One, Stopped);
    assert!(rig.on(One));
    assert_eq!(rig.press(Press::Loop(Two)), [StartRecording(Two)]);
    assert!(!rig.on(One));
}

/// Both loops on and playing, loop two started last, then Take Turns.
fn both_playing_then_turns() -> Rig {
    let mut rig = Rig::new(options());
    rig.to(One, Playing);
    rig.to(Two, Playing);
    rig.rules.set_options(turns());
    rig
}

#[test]
fn take_turns_song_play_silences_a_playing_loser() {
    let mut rig = both_playing_then_turns();
    assert_eq!(
        rig.press(Press::SongPlay),
        [Silence(One, StopAt::Now), StartWithSong(Two)]
    );
    assert_eq!((rig.state(One), rig.on(One)), (Stopped, false));
    assert_eq!((rig.state(Two), rig.on(Two)), (Playing, true));
}

#[test]
fn take_turns_song_play_starts_only_the_loop_last_resumed() {
    let mut rig = Rig::new(options());
    rig.to(One, Playing);
    rig.to(Two, Playing);
    rig.press(Press::Stop);
    rig.press(Press::Loop(Two));
    rig.press(Press::Loop(One)); // resumed last
    rig.press(Press::SongStop);
    rig.rules.set_options(turns());
    assert_eq!(rig.press(Press::SongPlay), [StartWithSong(One)]);
    assert!(rig.on(One) && !rig.on(Two));
    assert_eq!(rig.state(Two), Stopped);
}

#[test]
fn take_turns_song_play_keeps_a_losing_overdub() {
    let mut rig = both_playing_then_turns();
    rig.press(Press::Loop(One)); // overdubbing is not a start
    assert_eq!(
        rig.press(Press::SongPlay),
        [
            KeepOverdub(One),
            Silence(One, StopAt::Now),
            StartWithSong(Two)
        ]
    );
}

#[test]
fn a_second_stop_is_at_once() {
    let mut rig = at(Playing);
    rig.press(Press::Stop);
    assert_eq!(rig.press(Press::Stop), [Silence(One, StopAt::Now)]);
    assert_eq!(rig.state(One), Stopped);
}

#[test]
fn stop_drops_the_round_and_song_stop_keeps_it() {
    let mut rig = at(Overdubbing);
    assert_eq!(
        rig.press(Press::Stop),
        [DropRound(One), Silence(One, StopAt::LoopEnd)]
    );
    let mut rig = at(Overdubbing);
    assert_eq!(
        rig.press(Press::SongStop),
        [KeepOverdub(One), Silence(One, StopAt::Now)]
    );
}

#[test]
fn song_stop_leaves_loops_on_and_looper_stop_turns_them_off() {
    let mut rig = Rig::new(options());
    rig.to(One, Playing);
    rig.to(Two, Playing);
    rig.press(Press::SongStop);
    assert!(rig.on(One) && rig.on(Two));
    assert_eq!(
        rig.press(Press::SongPlay),
        [StartWithSong(One), StartWithSong(Two)]
    );
    rig.press(Press::Stop);
    assert!(!rig.on(One) && !rig.on(Two));
}

#[test]
fn with_song_off_ignores_song_presses() {
    for state in [Waiting, Recording, Finishing, Playing, Overdubbing, Stopped] {
        let mut rig = at(state);
        rig.rules.set_options(Options {
            with_song: false,
            ..options()
        });
        assert_eq!(rig.press(Press::SongPlay), [], "{state:?}");
        assert_eq!(rig.press(Press::SongStop), [], "{state:?}");
        assert_eq!(rig.state(One), state);
    }
}

#[test]
fn a_bouncing_pedal_is_one_press() {
    let mut r = Rules::new(options(), RATE);
    let mut press = |p, run| r.press(p, run).into_iter().collect::<Vec<_>>();
    let lp = Press::Loop(One);
    assert_eq!(press(lp, 100_000), [StartRecording(One)]);
    assert_eq!(press(lp, 100_000 + BOUNCE), []);
    // Out of order.
    assert_eq!(press(lp, 100_000 - BOUNCE), []);
    // Timed from the accepted press, not from the ignored ones.
    assert_eq!(press(lp, 100_000 + BOUNCE + 1), [Erase(One)]);
    // Another button is not held back.
    assert_eq!(press(Press::Loop(Two), 102_000), [StartRecording(Two)]);
    assert_eq!(press(Press::Clear(Two), 102_000), [Erase(Two)]);

    // A bouncing Stop must not turn Loop end into Now.
    let mut rig = at(Playing);
    let run = rig.run + 48_000;
    let first: Vec<_> = rig.rules.press(Press::Stop, run).into_iter().collect();
    assert_eq!(first, [Silence(One, StopAt::LoopEnd)]);
    assert_eq!(rig.rules.press(Press::Stop, run + 5).into_iter().count(), 0);
    assert_eq!(rig.state(One), Ending);

    // The song's presses are never ignored.
    let mut rig = at(Playing);
    let run = rig.run + 48_000;
    for _ in 0..2 {
        let acts = rig.rules.press(Press::SongPlay, run);
        assert_eq!(acts.into_iter().count(), 1);
    }
    assert_eq!(rig.rules.press(Press::SongStop, run).into_iter().count(), 1);
    assert_eq!(rig.rules.press(Press::SongPlay, run).into_iter().count(), 1);
}

#[test]
fn a_finishing_loop_press_leaves_a_waiting_loop_to_start() {
    for options in [options(), turns()] {
        let mut rig = Rig::new(options);
        rig.to(One, Recording);
        rig.press(Press::Loop(Two));
        assert_eq!(rig.press(Press::Loop(One)), []);
        assert_eq!(rig.state(One), Finishing);
        assert_eq!(rig.state(Two), Waiting);
    }
}

/// Loop one in `state` while loop two records its first layer.
fn while_two_records(options: Options, state: LoopState) -> Rig {
    let mut rig = Rig::new(Options {
        take_turns: false,
        ..options
    });
    rig.to(One, state);
    rig.press(Press::Loop(Two));
    rig.rules.arrived(Two, Recording);
    rig.rules.set_options(options);
    assert_eq!((rig.state(One), rig.state(Two)), (state, Recording));
    rig
}

#[test]
fn a_press_on_one_loop_ends_the_others_recording() {
    let rows = [
        (Playing, OpenOverdub(One), Overdubbing),
        (Overdubbing, KeepOverdub(One), Playing),
        (Stopped, PlayFromTop(One), Playing),
        (Ending, PlayOn(One), Playing),
    ];
    for (options, then_play) in [(options(), true), (turns(), false)] {
        for (state, act, next) in rows {
            let mut rig = while_two_records(options, state);
            let end = EndRecording { id: Two, then_play };
            assert_eq!(rig.press(Press::Loop(One)), [end, act], "{state:?}");
            assert_eq!(rig.state(One), next);
            assert!(rig.on(One));
            assert_eq!(rig.state(Two), Finishing);
            assert_eq!(rig.on(Two), then_play);
        }
    }
}

#[test]
fn the_shared_presses_reach_both_loops() {
    let end = EndRecording {
        id: Two,
        then_play: false,
    };
    let mut rig = while_two_records(options(), Overdubbing);
    assert_eq!(
        rig.press(Press::Stop),
        [DropRound(One), Silence(One, StopAt::LoopEnd), end]
    );
    assert_eq!((rig.state(One), rig.state(Two)), (Ending, Finishing));
    assert!(!rig.on(One) && !rig.on(Two));

    let mut rig = while_two_records(options(), Overdubbing);
    assert_eq!(
        rig.press(Press::SongStop),
        [KeepOverdub(One), Silence(One, StopAt::Now), end]
    );
    assert_eq!((rig.state(One), rig.state(Two)), (Stopped, Finishing));
    assert!(rig.on(One) && !rig.on(Two));

    let mut rig = while_two_records(options(), Overdubbing);
    assert_eq!(rig.press(Press::ClearAll), [Erase(One), Erase(Two)]);
    assert_eq!((rig.state(One), rig.state(Two)), (Empty, Empty));
}

#[test]
fn take_turns_song_play_ends_a_losing_finishing_loop() {
    let mut rig = Rig::new(options());
    rig.to(One, Finishing);
    rig.to(Two, Playing);
    rig.rules.set_options(turns());
    let end = EndRecording {
        id: One,
        then_play: false,
    };
    assert_eq!(rig.press(Press::SongPlay), [end, StartWithSong(Two)]);
    assert_eq!((rig.state(One), rig.on(One)), (Finishing, false));
}

#[test]
fn an_ending_loop_runs_out_with_song_off() {
    let mut rig = at(Ending);
    rig.rules.set_options(Options {
        with_song: false,
        ..options()
    });
    assert_eq!(rig.press(Press::SongStop), []);
    assert_eq!(rig.press(Press::SongPlay), []);
    assert_eq!(rig.state(One), Ending);
}

#[test]
fn a_late_press_does_not_shorten_the_bounce_time() {
    let mut r = Rules::new(options(), RATE);
    let mut press = |run| r.press(Press::Loop(One), run).into_iter().count();
    assert_eq!(press(100_000), 1);
    // From before it, and far enough to count.
    assert_eq!(press(100_000 - BOUNCE - 1), 1);
    // Still the bounce of the first one.
    assert_eq!(press(100_000 + BOUNCE), 0);
    assert_eq!(press(100_000 + BOUNCE + 1), 1);
}

#[test]
fn a_recording_that_ends_by_itself_ends_as_if_pressed() {
    let ended =
        |rig: &mut Rig, id, run| -> Vec<Act> { rig.rules.ended(id, run).into_iter().collect() };
    let end = EndRecording {
        id: One,
        then_play: true,
    };
    for (state, acts, next, on) in [
        (Empty, vec![], Empty, false),
        (Waiting, vec![Erase(One)], Empty, false),
        (Recording, vec![end], Finishing, true),
        (Finishing, vec![], Finishing, true),
        (Playing, vec![], Playing, true),
        (Overdubbing, vec![KeepOverdub(One)], Playing, true),
        (Ending, vec![], Ending, false),
        (Stopped, vec![], Stopped, true),
    ] {
        let mut rig = at(state);
        let run = rig.run + 48_000;
        assert_eq!(ended(&mut rig, One, run), acts, "{state:?}");
        assert_eq!((rig.state(One), rig.on(One)), (next, on), "{state:?}");
        assert_eq!(rig.state(Two), Empty);
    }
}

#[test]
fn a_press_just_after_the_automatic_end_means_that_end() {
    // Presses at `offset` from the end; how many acts each gives.
    let after_end = |offsets: &[i64]| -> Vec<usize> {
        let mut rig = at(Recording);
        let run = rig.run + 480_000;
        rig.rules.ended(One, run);
        rig.rules.arrived(One, Playing);
        let mut press = |by: i64| {
            let run = run.checked_add_signed(by).expect("in range");
            rig.rules.press(Press::Loop(One), run).into_iter().count()
        };
        offsets.iter().map(|by| press(*by)).collect()
    };
    let window = ENDED as i64;
    assert_eq!(after_end(&[window]), [0]);
    assert_eq!(after_end(&[-window]), [0], "pressed before, heard after");
    assert_eq!(after_end(&[window + 1]), [1]);
    // Only one press meant it: the next opens an overdub.
    assert_eq!(after_end(&[100, 100 + BOUNCE as i64 + 1]), [0, 1]);

    // It holds for that loop's button only.
    let mut rig = at(Recording);
    let run = rig.run + 480_000;
    rig.rules.ended(One, run);
    rig.rules.arrived(One, Playing);
    let acts = |rig: &mut Rig, p| rig.rules.press(p, run + 10).into_iter().count();
    assert_eq!(acts(&mut rig, Press::Loop(Two)), 1);
    assert_eq!(acts(&mut rig, Press::Stop), 2);
    // A new loop knows nothing of the old one's end.
    assert_eq!(acts(&mut rig, Press::Clear(One)), 1);
    assert_eq!(acts(&mut rig, Press::Loop(One)), 1);
}

#[test]
fn a_loaded_loop_is_stopped_or_plays_on() {
    for state in [
        Empty,
        Waiting,
        Recording,
        Finishing,
        Playing,
        Overdubbing,
        Ending,
        Stopped,
    ] {
        for on in [false, true] {
            let mut rig = at(state);
            let was_on = rig.on(One);
            rig.rules.loaded(One, true, on);
            let want = match state {
                Playing | Overdubbing => (Playing, was_on),
                Ending => (Ending, was_on),
                _ => (Stopped, on),
            };
            assert_eq!((rig.state(One), rig.on(One)), want, "{state:?}");

            let mut rig = at(state);
            rig.rules.loaded(One, false, on);
            assert_eq!((rig.state(One), rig.on(One)), (Empty, false));
        }
    }
}

#[test]
fn a_press_from_before_the_beat_finds_the_loop_waiting() {
    let mut rig = at(Recording);
    rig.rules.waits_again(One);
    assert_eq!(rig.state(One), Waiting);
    assert_eq!(rig.press(Press::Loop(One)), [Erase(One)]);
    let mut rig = at(Playing);
    rig.rules.waits_again(One);
    assert_eq!(rig.state(One), Playing);
}

#[test]
fn one_loop_is_stopped_at_once_and_the_other_goes_on() {
    for id in [One, Two] {
        // Whatever the looper's own Stop does.
        for stop_at in [StopAt::Now, StopAt::LoopEnd, StopAt::Fade] {
            for take_turns in [false, true] {
                let o = Options {
                    stop_at,
                    take_turns,
                    ..options()
                };
                for state in [Playing, Ending] {
                    if state == Ending && stop_at == StopAt::Now {
                        continue;
                    }
                    let mut rig = Rig::new(o);
                    rig.to(id, state);
                    let acts = rig.press(Press::StopLoop(id));
                    assert_eq!(acts, [Silence(id, StopAt::Now)]);
                    assert_eq!((rig.state(id), rig.on(id)), (Stopped, false));
                }
            }
        }
        let mut rig = Rig::new(options());
        rig.to(One, Playing);
        rig.to(Two, Playing);
        rig.press(Press::StopLoop(id));
        assert_eq!(rig.state(other(id)), Playing);
        assert!(rig.on(other(id)));
        // One that waits for the song's Play no longer does.
        let mut rig = Rig::new(options());
        rig.to(id, Stopped);
        assert!(rig.on(id));
        assert_eq!(rig.press(Press::StopLoop(id)), []);
        assert!(!rig.on(id));
        assert_eq!(rig.press(Press::SongPlay), []);
        // One that records goes on.
        for state in [Empty, Waiting, Recording, Finishing, Overdubbing] {
            let mut rig = Rig::new(options());
            rig.to(id, state);
            let on = rig.on(id);
            assert_eq!(rig.press(Press::StopLoop(id)), []);
            assert_eq!((rig.state(id), rig.on(id)), (state, on));
        }
    }
}
