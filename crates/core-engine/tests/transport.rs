use core_engine::midi1::Midi1Msg;
use core_engine::notes::ActiveNotes;
use core_engine::schedule::TargetIdx;
use core_engine::transport::{PlayEnd, PlayState, Step, Transport};

/// Runs one block through the transport and returns its steps.
fn block(t: &mut Transport, length: u64, frames: u32) -> Vec<Step> {
    let mut steps = vec![];
    let mut offset = 0;
    while offset < frames {
        let s = t.next(length, offset, frames - offset);
        offset += s.frames();
        steps.push(s);
    }
    steps
}

#[test]
fn stopped_is_one_idle_step() {
    let mut t = Transport::new(100);
    assert_eq!(block(&mut t, 1000, 64), vec![Step::Idle { len: 64 }]);
}

#[test]
fn block_splits_exactly_at_loop_end() {
    let mut t = Transport::new(100);
    t.loop_range = Some((10, 50));
    t.locate(40);
    t.play(1000);
    assert_eq!(
        block(&mut t, 1000, 30),
        vec![
            Step::Play {
                from: 40,
                to: 50,
                offset: 0
            },
            Step::Wrap { offset: 10, to: 10 },
            Step::Play {
                from: 10,
                to: 30,
                offset: 10
            },
        ]
    );
    // A loop shorter than the block wraps several times.
    t.locate(10);
    let steps = block(&mut t, 1000, 100);
    assert_eq!(
        steps
            .iter()
            .filter(|s| matches!(s, Step::Wrap { .. }))
            .count(),
        2
    );
    assert_eq!(t.pos, 30);
}

#[test]
fn loop_end_on_a_block_boundary_wraps_in_the_next_block() {
    let mut t = Transport::new(100);
    t.loop_range = Some((0, 64));
    t.play(1000);
    assert_eq!(
        block(&mut t, 1000, 64),
        vec![Step::Play {
            from: 0,
            to: 64,
            offset: 0
        }]
    );
    assert_eq!(
        block(&mut t, 1000, 64),
        vec![
            Step::Wrap { offset: 0, to: 0 },
            Step::Play {
                from: 0,
                to: 64,
                offset: 0
            }
        ]
    );
}

#[test]
fn end_plays_the_tail_then_stops_once() {
    let mut t = Transport::new(100);
    t.play(150);
    assert_eq!(
        block(&mut t, 150, 128),
        vec![Step::Play {
            from: 0,
            to: 128,
            offset: 0
        }]
    );
    assert_eq!(
        block(&mut t, 150, 128),
        vec![
            Step::Play {
                from: 128,
                to: 150,
                offset: 0
            },
            Step::End { offset: 22 },
            Step::Idle { len: 100 },
            Step::Idle { len: 6 },
        ]
    );
    assert_eq!(t.state, PlayState::Stopped);
    assert!(t.take_ended());
    assert!(!t.take_ended());
    // Play at the end starts over.
    t.play(150);
    assert_eq!(t.pos, 0);
}

#[test]
fn loop_past_its_end_plays_to_the_sequence_end() {
    let mut t = Transport::new(0);
    t.loop_range = Some((0, 50));
    t.locate(60);
    t.play(100);
    assert_eq!(
        block(&mut t, 100, 64),
        vec![
            Step::Play {
                from: 60,
                to: 100,
                offset: 0
            },
            Step::End { offset: 40 },
            Step::Idle { len: 24 }
        ]
    );
}

#[test]
fn empty_or_inverted_loops_are_ignored() {
    let mut t = Transport::new(0);
    t.loop_range = Some((50, 50));
    t.play(60);
    let steps = block(&mut t, 60, 64);
    assert!(!steps.iter().any(|s| matches!(s, Step::Wrap { .. })));
}

#[test]
fn notes_and_pedals_are_released() {
    let mut n = ActiveNotes::default();
    let t = TargetIdx(2);
    n.observe(t, &[0x90, 60, 100]);
    n.observe(t, &[0x91, 61, 100]);
    n.observe(t, &[0x90, 62, 100]);
    n.observe(t, &[0x80, 62, 0]);
    n.observe(t, &[0x90, 63, 0]); // velocity 0 = off
    n.observe(t, &[0xB1, 64, 127]);
    assert!(n.any());
    let mut sent = vec![];
    n.release(t, |m: Midi1Msg| sent.push(m.as_slice().to_vec()));
    assert_eq!(
        sent,
        vec![vec![0x80, 60, 0], vec![0x81, 61, 0], vec![0xB1, 64, 0]]
    );
    assert!(!n.any());
    let mut again = 0;
    n.release(t, |_| again += 1);
    assert_eq!(again, 0);
}

#[test]
fn play_pos_and_boundary_follow_the_loop_and_the_end() {
    let mut t = Transport::new(100);
    // Stopped: nothing plays.
    assert_eq!((t.play_pos(1000), t.boundary(1000)), (None, None));
    t.play(1000);
    t.locate(100);
    // No loop: the sequence end.
    assert_eq!(
        (t.play_pos(1000), t.boundary(1000)),
        (Some(100), Some(1000))
    );
    // An empty loop is ignored.
    t.loop_range = Some((50, 50));
    assert_eq!(
        (t.play_pos(1000), t.boundary(1000)),
        (Some(100), Some(1000))
    );
    t.loop_range = Some((10, 50));
    // Inside the loop: the loop end.
    t.locate(30);
    assert_eq!((t.play_pos(1000), t.boundary(1000)), (Some(30), Some(50)));
    // At the loop end: the wrap that is due, then the loop end again.
    t.locate(50);
    assert_eq!((t.play_pos(1000), t.boundary(1000)), (Some(10), Some(50)));
    // Past the loop end: the sequence end.
    t.locate(60);
    assert_eq!((t.play_pos(1000), t.boundary(1000)), (Some(60), Some(1000)));
    // At or past the end: nothing more plays.
    t.loop_range = None;
    t.locate(1000);
    assert_eq!((t.play_pos(1000), t.boundary(1000)), (None, None));
    t.state = PlayState::Tail;
    t.locate(10);
    t.state = PlayState::Tail;
    assert_eq!((t.play_pos(1000), t.boundary(1000)), (None, None));
    // What `next` plays agrees with `play_pos` after a wrap.
    let mut t = Transport::new(100);
    t.loop_range = Some((10, 50));
    t.locate(40);
    t.play(1000);
    block(&mut t, 1000, 10);
    assert_eq!(t.play_pos(1000), Some(10));
    assert_eq!(
        block(&mut t, 1000, 5),
        vec![
            Step::Wrap { offset: 0, to: 10 },
            Step::Play {
                from: 10,
                to: 15,
                offset: 0
            }
        ]
    );
}

/// Play Selection (plan 4f Ruling 9): an end before the sequence end
/// stops there, the loop ignored; the next Play without one goes on.
#[test]
fn an_end_stops_playing_there_and_ignores_the_loop() {
    let mut t = Transport::new(0);
    t.loop_range = Some((0, 50));
    t.end = PlayEnd::At(40);
    t.locate(10);
    t.play(1000);
    assert_eq!(t.play_pos(1000), Some(10));
    assert_eq!(t.boundary(1000), Some(40), "the end, not the loop end");
    assert_eq!(
        block(&mut t, 1000, 64),
        vec![
            Step::Play {
                from: 10,
                to: 40,
                offset: 0
            },
            Step::End { offset: 30 },
            Step::Idle { len: 34 },
        ]
    );
    assert_eq!(t.state, PlayState::Stopped);
    assert!(t.take_ended());
    assert_eq!(t.pos, 40, "it stays at the end");
    // An end past the sequence end is the sequence end.
    t.end = PlayEnd::At(5000);
    t.locate(990);
    t.play(1000);
    assert_eq!(t.boundary(1000), Some(1000));
    // Without an end the loop is back.
    t.stop();
    t.end = PlayEnd::Sequence;
    t.locate(45);
    t.play(1000);
    assert_eq!(t.boundary(1000), Some(50));
}

/// A Play Selection range wholly past the sequence end ends at once; it
/// does not play the song from bar 1 (final review, Task 3 M1).
#[test]
fn an_end_past_the_sequence_end_ends_at_once() {
    let mut t = Transport::new(0);
    t.end = PlayEnd::At(3000);
    t.locate(2000);
    t.play(1000);
    assert_eq!(t.pos, 2000, "the start is kept, not reset to bar 1");
    assert_eq!(t.play_pos(1000), None);
    assert_eq!(
        block(&mut t, 1000, 16),
        vec![Step::End { offset: 0 }, Step::Idle { len: 16 }]
    );
    assert_eq!(t.state, PlayState::Stopped);
    assert!(t.take_ended());
    // Without an end, a start past the end is still bar 1.
    t.end = PlayEnd::Sequence;
    t.play(1000);
    assert_eq!(t.pos, 0);
}

/// An open end (a record pass over a derived length): the sequence end is
/// no end, the loop is ignored, and a start at or past the end stays.
#[test]
fn an_open_end_plays_past_the_sequence_end() {
    for from in [0, 990, 1000, 2000] {
        let mut t = Transport::new(0);
        t.loop_range = Some((0, 1000));
        t.end = PlayEnd::Open;
        t.locate(from);
        t.play(1000);
        assert_eq!(t.play_pos(1000), Some(from));
        assert_eq!(t.boundary(1000), Some(u64::MAX), "nothing ahead");
        assert_eq!(
            block(&mut t, 1000, 64),
            vec![Step::Play {
                from,
                to: from + 64,
                offset: 0
            }]
        );
        assert_eq!(t.state, PlayState::Playing);
        assert!(!t.take_ended());
    }
    // The next Play's end counts again: past the sequence end is bar 1.
    let mut t = Transport::new(0);
    t.end = PlayEnd::Open;
    t.locate(2000);
    t.play(1000);
    block(&mut t, 1000, 64);
    t.stop();
    t.end = PlayEnd::Sequence;
    t.play(1000);
    assert_eq!(t.pos, 0);
    assert_eq!(t.boundary(1000), Some(1000));
}

/// The frame count's end is no overflow: playing ends there.
#[test]
fn an_open_end_does_not_overflow() {
    let mut t = Transport::new(0);
    t.end = PlayEnd::Open;
    t.locate(u64::MAX - 10);
    t.play(1000);
    assert_eq!(
        block(&mut t, 1000, 64),
        vec![
            Step::Play {
                from: u64::MAX - 10,
                to: u64::MAX,
                offset: 0
            },
            Step::End { offset: 10 },
            Step::Idle { len: 54 },
        ]
    );
}

/// A Play inside the active loop but past the sequence's end starts there
/// (slice s88 Task 9: a loop range may run past the end); outside it, or
/// with no loop, a start past the end is bar 1 as before.
#[test]
fn play_inside_a_loop_past_the_end_starts_there() {
    let mut t = Transport::new(0);
    t.loop_range = Some((100, 200));
    t.locate(150);
    t.play(120);
    assert_eq!(t.pos, 150);
    assert_eq!(
        block(&mut t, 120, 64),
        vec![
            Step::Play {
                from: 150,
                to: 200,
                offset: 0
            },
            Step::Wrap {
                offset: 50,
                to: 100
            },
            Step::Play {
                from: 100,
                to: 114,
                offset: 50
            },
        ]
    );
    // At the loop's end (a Stop where the wrap was due, or a locate to
    // the Loop End field) the wrap is due: Play starts at the loop's start
    // (Task 9 review Minor 2). Past it: bar 1.
    let mut t = Transport::new(0);
    t.loop_range = Some((100, 200));
    t.locate(200);
    t.play(120);
    assert_eq!(t.pos, 100, "at the loop's end: its start");
    assert_eq!(
        block(&mut t, 120, 8),
        vec![Step::Play {
            from: 100,
            to: 108,
            offset: 0
        }]
    );
    let mut t = Transport::new(0);
    t.loop_range = Some((100, 200));
    t.locate(250);
    t.play(120);
    assert_eq!(t.pos, 0, "past the loop: bar 1");
    // Inside the song too: at the loop's end is its start, with Loop on.
    let mut t = Transport::new(0);
    t.loop_range = Some((10, 50));
    t.locate(50);
    t.play(1000);
    assert_eq!(t.pos, 10);
    let mut t = Transport::new(0);
    t.locate(150);
    t.play(120);
    assert_eq!(t.pos, 0, "no loop: bar 1");
    // A loop the Play ignores (Play Selection) keeps the old rule too.
    let mut t = Transport::new(0);
    t.loop_range = Some((100, 200));
    t.end = PlayEnd::At(300);
    t.locate(150);
    t.play(120);
    assert_eq!(t.pos, 150, "an end of its own keeps the start");
}

fn playing_at(pos: u64, range: (u64, u64)) -> Transport {
    let mut t = Transport::new(0);
    t.loop_range = Some(range);
    t.locate(pos);
    t.play(10_000);
    t
}

#[test]
fn a_loop_shortened_behind_the_playhead_jumps_to_its_start() {
    let mut t = playing_at(3000, (0, 4000));
    assert!(t.set_loop_range(Some((0, 2000))));
    assert_eq!(t.pos, 0);
    assert_eq!(
        block(&mut t, 10_000, 64),
        vec![Step::Play {
            from: 0,
            to: 64,
            offset: 0
        }]
    );
}

#[test]
fn a_loop_set_ahead_of_the_playhead_is_played_into() {
    let mut t = playing_at(100, (0, 4000));
    assert!(!t.set_loop_range(Some((500, 900))));
    assert_eq!(t.pos, 100);
}

#[test]
fn a_loop_edit_while_stopped_moves_nothing() {
    let mut t = Transport::new(0);
    t.locate(3000);
    assert!(!t.set_loop_range(Some((0, 2000))));
    assert_eq!(t.pos, 3000);
    assert_eq!(t.loop_range, Some((0, 2000)));
}

#[test]
fn turning_the_loop_off_past_its_end_plays_on() {
    let mut t = playing_at(1500, (0, 2000));
    t.locate(3000);
    assert!(!t.set_loop_range(None));
    assert_eq!(t.pos, 3000);
}

/// Review I1: a reload re-sends the unchanged loop. A Play started past
/// the loop's end plays on.
#[test]
fn the_same_loop_re_sent_past_its_end_plays_on() {
    let mut t = Transport::new(0);
    t.loop_range = Some((0, 2000));
    t.locate(3000);
    t.play(10_000);
    assert_eq!(t.pos, 3000);
    assert!(!t.set_loop_range(Some((0, 2000))));
    assert_eq!(t.pos, 3000);
}

/// Review I1: at the loop's end the wrap is due; the unchanged loop
/// re-sent leaves it to the wrap.
#[test]
fn the_same_loop_re_sent_at_its_end_still_wraps() {
    let mut t = playing_at(1000, (0, 2000));
    block(&mut t, 10_000, 1000);
    assert_eq!(t.pos, 2000);
    assert!(!t.set_loop_range(Some((0, 2000))));
    assert_eq!(t.pos, 2000);
    assert_eq!(
        block(&mut t, 10_000, 64)[0],
        Step::Wrap { offset: 0, to: 0 }
    );
}
