//! Patterns (step sequencer plan Task 1): rows of steps with their own
//! lengths and sizes, and the hits one pass of a region plays.

use StepSize::*;
use core_model::ids::{DestId, StepRowId};
use core_model::pattern::{
    Hit, MAX_HITS, MAX_ROWS, MAX_STEPS, NEW_HIT, Step, StepPattern, StepRow, StepSize, spread,
    swung,
};
use core_model::time::Tick;
use core_model::{ModelError, Result};
use proptest::prelude::*;

const BAR: i64 = 61_440;

/// Steps from `x` (a new hit) and `.` (off).
fn steps(s: &str) -> Vec<Step> {
    s.chars()
        .map(|c| Step {
            velocity: if c == 'x' { NEW_HIT } else { 0 },
            repeats: 1,
        })
        .collect()
}

fn step_row(note: u8, size: StepSize, s: &str) -> StepRow {
    StepRow {
        id: StepRowId(u64::from(note)),
        name: format!("Row {note}"),
        note,
        dest: None,
        mute: false,
        size,
        hit_len: 50,
        steps: steps(s),
    }
}

fn pattern(rows: Vec<StepRow>) -> StepPattern {
    StepPattern {
        phase: Tick(0),
        swing: 50,
        rows,
    }
}

fn row(size: StepSize, s: &str) -> StepPattern {
    pattern(vec![step_row(36, size, s)])
}

fn at(p: &StepPattern, length: i64) -> Vec<i64> {
    p.hits(Tick(length)).iter().map(|h| h.at.0).collect()
}

fn four_and_six_quarters() -> StepPattern {
    pattern(vec![
        step_row(36, Quarter, "x..."),
        step_row(38, Quarter, "x....."),
    ])
}

/// (at, length) of the hits of one step with `repeats`.
fn rolled(size: StepSize, repeats: u8) -> Vec<(i64, i64)> {
    let mut p = row(size, "x");
    p.rows[0].steps[0].repeats = repeats;
    p.hits(Tick(size.ticks()))
        .iter()
        .map(|h| (h.at.0, h.length.0))
        .collect()
}

/// One 1/32T step with 8 repeats.
fn fastest_row() -> StepPattern {
    let mut p = row(ThirtySecondT, "x");
    p.rows[0].steps[0].repeats = 8;
    p
}

/// The words of a refusal, as the app shows them.
fn message(r: Result<()>) -> String {
    match r {
        Err(ModelError::Invalid { reason }) => reason,
        other => panic!("{other:?}"),
    }
}

/// The field a refusal names.
fn field(p: &StepPattern) -> &'static str {
    match p.check(Tick(BAR)) {
        Err(ModelError::OutOfRange { field, .. }) => field,
        other => panic!("{other:?}"),
    }
}

#[test]
fn sizes_are_whole_ticks() {
    assert_eq!(
        StepSize::ALL.map(StepSize::ticks),
        [15_360, 10_240, 7_680, 5_120, 3_840, 2_560, 1_920, 1_280]
    );
    assert_eq!(
        StepSize::ALL.map(StepSize::label),
        [
            "1/4", "1/4T", "1/8", "1/8T", "1/16", "1/16T", "1/32", "1/32T"
        ]
    );
    assert_eq!(
        StepSize::ALL.map(StepSize::is_triplet),
        [false, true, false, true, false, true, false, true]
    );
}

#[test]
fn rows_go_round_on_their_own() {
    assert_eq!(at(&row(Quarter, "x..."), 184_320), [0, 61_440, 122_880]);
    assert_eq!(at(&row(Quarter, "x....."), 184_320), [0, 92_160]);
    assert_eq!(
        at(&row(QuarterT, "xxxxxx"), BAR),
        [0, 10_240, 20_480, 30_720, 40_960, 51_200]
    );
}

#[test]
fn rows_meet_at_their_common_length() {
    let p = four_and_six_quarters();
    assert_eq!(p.meets_every(Tick(64 * BAR)), Some(Tick(184_320)));
    assert_eq!(p.meets_every(Tick(184_320)), Some(Tick(184_320)));
    assert_eq!(p.meets_every(Tick(184_319)), None);
    assert_eq!(row(Quarter, "x...").meets_every(Tick(BAR)), Some(Tick(BAR)));
}

#[test]
fn swing_stretches_time_inside_each_eighth() {
    assert_eq!(
        [0, 1_920, 3_840, 5_760, 7_680].map(|t| swung(t, 75)),
        [0, 2_880, 5_760, 6_720, 7_680]
    );
    assert_eq!(swung(3_840, 56), 4_301);
    assert_eq!(swung(3_840, 50), 3_840);
    assert_eq!(swung(-3_840, 75), -1_920);
}

#[test]
fn time_never_runs_backward_with_swing() {
    for swing in 50..=75 {
        for t in -7_680..7_680 {
            assert!(swung(t, swing) <= swung(t + 1, swing), "{t} at {swing}");
        }
        assert_eq!(swung(7_680, swing), 7_680);
    }
}

#[test]
fn triplet_rows_do_not_swing() {
    for size in StepSize::ALL {
        let mut p = row(size, "x");
        let straight = at(&p, BAR);
        p.swing = 75;
        let same = at(&p, BAR) == straight;
        // Quarters and eighths start where swing changes nothing.
        let expect = size.is_triplet() || matches!(size, Quarter | Eighth);
        assert_eq!(same, expect, "{size:?}");
    }
}

#[test]
fn uneven_rows_swing_by_time() {
    let mut p = row(Sixteenth, "x..");
    p.swing = 75;
    assert_eq!(at(&p, 3 * 15_360), [0, 13_440, 23_040, 36_480]);
}

#[test]
fn repeats_share_their_step() {
    assert_eq!(rolled(Sixteenth, 3), [(0, 640), (1_280, 640), (2_560, 640)]);
    // Swung: the first 1/16 of an 1/8 lasts 5,760 ticks, the second 1,920.
    let mut p = row(Sixteenth, "xx");
    p.swing = 75;
    p.rows[0].steps.iter_mut().for_each(|s| s.repeats = 2);
    let got: Vec<_> = p
        .hits(Tick(7_680))
        .iter()
        .map(|h| (h.step, h.repeat, h.at.0, h.length.0))
        .collect();
    assert_eq!(
        got,
        [
            (0, 0, 0, 1_440),
            (0, 1, 2_880, 1_440),
            (1, 0, 5_760, 480),
            (1, 1, 6_720, 480)
        ]
    );
}

#[test]
fn hits_come_by_time_then_row_muted_rows_too() {
    let mut p = pattern(vec![
        step_row(36, Quarter, ".x"),
        step_row(38, Eighth, "xx"),
        step_row(42, Quarter, "xx"),
    ]);
    p.rows[1].mute = true;
    let got: Vec<_> = p
        .hits(Tick(30_720))
        .iter()
        .map(|h| (h.at.0, h.row, h.step))
        .collect();
    assert_eq!(
        got,
        [
            (0, 1, 0),
            (0, 2, 0),
            (7_680, 1, 1),
            (15_360, 0, 1),
            (15_360, 1, 0),
            (15_360, 2, 1),
            (23_040, 1, 1)
        ]
    );
}

#[test]
fn spreading_is_as_even_as_it_can_be() {
    assert_eq!(
        spread(8, 3),
        [true, false, false, true, false, false, true, false]
    );
    assert_eq!(spread(64, 64), [true; 64]);
    assert_eq!(spread(4, 0), [false; 4]);
    assert_eq!(spread(4, 9), [true; 4]);
    assert!(spread(0, 3).is_empty());
    for n in 1..=MAX_STEPS {
        for k in 0..=n {
            assert_eq!(spread(n, k).iter().filter(|x| **x).count(), k, "{k} in {n}");
        }
    }
}

#[test]
fn a_pass_holds_20_000_hits() {
    let p = fastest_row();
    assert_eq!(p.hit_count(Tick(52 * BAR)), 19_968);
    assert!(p.check(Tick(52 * BAR)).is_ok());
    let words = "This pattern would play more than 20,000 notes. \
                 Shorten the region or use fewer repeats.";
    assert_eq!(message(p.check(Tick(53 * BAR))), words);
    // Exactly the limit is allowed, one more is not. A repeat is 160 ticks.
    let full = Tick(20_000 * 160);
    assert_eq!(p.hit_count(full), MAX_HITS);
    assert!(p.check(full).is_ok());
    assert_eq!(message(p.check(Tick(full.0 + 1))), words);
    // Muted rows count.
    let mut muted = p.clone();
    muted.rows[0].mute = true;
    assert_eq!(message(muted.check(Tick(53 * BAR))), words);
}

/// What identifies a hit apart from its length, `at` moved by `by`.
fn starts(hits: &[Hit], by: i64) -> Vec<(i64, usize, usize, u8, u16)> {
    hits.iter()
        .map(|h| (h.at.0 + by, h.row, h.step, h.repeat, h.velocity))
        .collect()
}

#[test]
fn hits_cut_at_any_tick_add_up() {
    let mut p = pattern(vec![
        step_row(36, Sixteenth, "x.x"),
        step_row(38, ThirtySecond, "xx.x."),
        step_row(42, EighthT, "xx"),
        step_row(46, Quarter, "x.x"),
    ]);
    p.swing = 67;
    p.rows[0].steps[2].repeats = 3;
    p.rows[1].steps[1].repeats = 8;
    p.rows[3].steps[0].repeats = 7;
    let length = 2 * BAR;
    for phase in [0, 1_000, -50_001] {
        p.phase = Tick(phase);
        let whole = starts(&p.hits(Tick(length)), 0);
        for cut in (0..=length).step_by(640) {
            let mut later = p.clone();
            later.phase = Tick(phase + cut);
            let mut parts = starts(&p.hits(Tick(cut)), 0);
            parts.extend(starts(&later.hits(Tick(length - cut)), cut));
            assert_eq!(parts, whole, "phase {phase}, cut at {cut}");
        }
    }
}

#[test]
fn no_hit_is_empty_or_outside() {
    for size in StepSize::ALL {
        for hit_len in [1, 50, 100] {
            for phase in [0, 1, 3_839, -1] {
                for length in [1, 2, 1_279, 3_841] {
                    let mut p = row(size, "x");
                    p.phase = Tick(phase);
                    p.swing = 75;
                    p.rows[0].hit_len = hit_len;
                    p.rows[0].steps[0].repeats = 8;
                    let hits = p.hits(Tick(length));
                    assert!(phase != 0 || !hits.is_empty());
                    for h in hits {
                        assert!(h.at.0 >= 0 && h.length.0 >= 1, "{h:?}");
                        assert!(h.at.0 + h.length.0 <= length, "{h:?} in {length}");
                    }
                }
            }
        }
    }
    for length in [0, -1, i64::MIN] {
        assert_eq!(row(Quarter, "x").hits(Tick(length)), []);
        assert_eq!(row(Quarter, "x").hit_count(Tick(length)), 0);
    }
}

#[test]
fn check_refuses_values_out_of_range() {
    let good = four_and_six_quarters();
    assert!(good.check(Tick(BAR)).is_ok());
    let with = |f: &dyn Fn(&mut StepPattern)| {
        let mut p = good.clone();
        f(&mut p);
        p
    };
    let rows = |n: usize| {
        let row = |i| step_row(u8::try_from(i).unwrap(), Quarter, "x");
        pattern((0..n).map(row).collect())
    };
    assert_eq!(field(&rows(0)), "pattern.rows");
    assert_eq!(field(&rows(MAX_ROWS + 1)), "pattern.rows");
    assert!(rows(1).check(Tick(BAR)).is_ok());
    assert!(rows(MAX_ROWS).check(Tick(BAR)).is_ok());

    let long = |n: usize| with(&|p| p.rows[1].steps = steps(&"x".repeat(n)));
    assert_eq!(field(&long(0)), "pattern.steps");
    assert_eq!(field(&long(MAX_STEPS + 1)), "pattern.steps");
    assert!(long(1).check(Tick(BAR)).is_ok());
    assert!(long(MAX_STEPS).check(Tick(BAR)).is_ok());

    type Set = fn(&mut StepPattern, u8);
    let cases: [(&str, Set, [u8; 2], [u8; 2]); 3] = [
        (
            "pattern.repeats",
            |p, v| p.rows[1].steps[1].repeats = v,
            [0, 9],
            [1, 8],
        ),
        ("pattern.swing", |p, v| p.swing = v, [49, 76], [50, 75]),
        (
            "pattern.hit_length",
            |p, v| p.rows[1].hit_len = v,
            [0, 101],
            [1, 100],
        ),
    ];
    for (name, set, bad, ok) in cases {
        for v in bad {
            assert_eq!(field(&with(&|p| set(p, v))), name, "{v}");
        }
        for v in ok {
            assert!(with(&|p| set(p, v)).check(Tick(BAR)).is_ok(), "{name} {v}");
        }
    }
    assert_eq!(field(&with(&|p| p.rows[1].note = 128)), "pattern.note");
}

#[test]
fn check_refuses_two_rows_alike() {
    let mut p = four_and_six_quarters();
    p.rows[1].note = 36;
    assert_eq!(
        message(p.check(Tick(BAR))),
        "a row for that note and destination exists"
    );
    p.rows[1].dest = Some(DestId(1));
    assert!(p.check(Tick(BAR)).is_ok());
}

/// Swing delays straight rows only, so beside a triplet row they start
/// together on whole 1/8s alone.
#[test]
fn swing_moves_the_meeting_point_of_straight_and_triplet_rows() {
    let straight = step_row(36, Sixteenth, "x");
    let triplet = step_row(38, ThirtySecondT, "x..");
    let mut both = pattern(vec![straight.clone(), triplet.clone()]);
    assert_eq!(both.meets_every(Tick::MAX), Some(Tick(3_840)));
    both.swing = 75;
    let starts = |row| {
        let hits = both.hits(Tick(16_000)).into_iter();
        hits.filter(|h| h.row == row)
            .map(|h| h.at.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(starts(0), [0, 5_760, 7_680, 13_440, 15_360]);
    assert_eq!(starts(1), [0, 3_840, 7_680, 11_520, 15_360]);
    assert_eq!(both.meets_every(Tick::MAX), Some(Tick(7_680)));
    assert_eq!(both.meets_every(Tick(7_680)), Some(Tick(7_680)));
    assert_eq!(both.meets_every(Tick(7_679)), None);
    // Rows of one kind swing together, or not at all.
    for row in [straight, triplet] {
        let mut p = pattern(vec![row]);
        p.swing = 75;
        assert_eq!(p.meets_every(Tick::MAX), Some(Tick(3_840)));
    }
}

/// Song files hold these numbers: none may overflow, and all return soon.
#[test]
fn extreme_values_return_soon() {
    let sparse = format!("x{}", ".".repeat(63));
    let silent = ".".repeat(64);
    let rows = |s: &str, size| pattern((0..32).map(|n| step_row(n, size, s)).collect());
    let ends = [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
    for phase in ends {
        for swing in [0, 50, 75, 255] {
            swung(phase, swing);
        }
    }
    for phase in [i64::MIN, i64::MAX] {
        for size in [Sixteenth, ThirtySecondT] {
            let mut p = rows(&silent, size);
            p.phase = Tick(phase);
            assert_eq!(p.hit_count(Tick::MAX), 0);
            assert_eq!(p.hits(Tick::MAX), []);
            let mut p = rows(&sparse, size);
            p.phase = Tick(phase);
            p.swing = 75;
            assert!(p.hit_count(Tick::MAX) > MAX_HITS);
            assert!(p.check(Tick::MAX).is_err());
            // Far too many: the first ones, as a shorter pass has them.
            let hits = p.hits(Tick::MAX);
            assert_eq!(hits.len() as u64, MAX_HITS);
            let last = hits[hits.len() - 1].at;
            let mut short = p.hits(last);
            short.retain(|h| h.at + h.length < last);
            assert_eq!(hits[..short.len()], short[..]);
        }
    }
    // What `check` would refuse is harmless too.
    let mut p = fastest_row();
    p.swing = 255;
    p.rows[0].steps[0].repeats = 0;
    assert_eq!(p.hit_count(Tick::MAX), 0);
    p.rows[0].steps.clear();
    assert_eq!(p.hits(Tick::MAX), []);
    assert_eq!(p.meets_every(Tick::MAX), None);
    assert_eq!(pattern(vec![]).meets_every(Tick::MAX), None);
    // Row lengths with little in common.
    let n = |n: usize| "x".repeat(n);
    let odd = [64, 63, 61, 59, 57, 55, 53, 51, 49, 47, 43, 41, 37, 31];
    let odd = odd.iter().zip(0..);
    let p = pattern(odd.map(|(k, i)| step_row(i, Quarter, &n(*k))).collect());
    assert_eq!(p.meets_every(Tick::MAX), None);
}

prop_compose! {
    fn any_row()(
        size in 0usize..8,
        hit_len in 1u8..=100,
        mute: bool,
        steps in prop::collection::vec((prop_oneof![Just(0u16), 1u16..], 1u8..=8), 1..=64),
    ) -> StepRow {
        StepRow {
            hit_len,
            mute,
            steps: steps
                .into_iter()
                .map(|(velocity, repeats)| Step { velocity, repeats })
                .collect(),
            ..step_row(0, StepSize::ALL[size], "")
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn hit_count_is_the_number_of_hits(
        rows in prop::collection::vec(any_row(), 1..=6),
        phase: i64,
        swing in 50u8..=75,
        length in 0i64..=8 * BAR,
    ) {
        let p = StepPattern { phase: Tick(phase), swing, rows };
        let hits = p.hits(Tick(length));
        prop_assert!(hits.len() as u64 <= MAX_HITS);
        prop_assert_eq!(p.hit_count(Tick(length)).min(MAX_HITS), hits.len() as u64);
        prop_assert!(hits.windows(2).all(|w| (w[0].at, w[0].row) < (w[1].at, w[1].row)));
    }

    /// A phase moved by whole turns of a row and its swing plays what the
    /// row plays from its start, cut at the phase.
    #[test]
    fn a_far_phase_plays_as_a_near_one(
        row in any_row(),
        swing in 50u8..=75,
        near in 0i64..1_000_000,
        turns in prop_oneof![-3i64..=3, -1_000_000_000_000i64..=1_000_000_000_000],
        length in 1i64..=2 * BAR,
    ) {
        let whole = row.size.ticks() * row.steps.len() as i64;
        let mut turn = whole;
        while turn % 7_680 != 0 {
            turn += whole;
        }
        let near = near % turn;
        let from_start = pattern(vec![row]);
        let from_start = StepPattern { swing, ..from_start };
        let mut want = from_start.hits(Tick(near + length));
        want.retain(|h| h.at.0 >= near);
        for h in &mut want {
            h.at.0 -= near;
        }
        let p = StepPattern { phase: Tick(near + turns * turn), ..from_start };
        prop_assert_eq!(p.hits(Tick(length)), want);
    }
}
