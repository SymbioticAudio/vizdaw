//! The Audio Editor's typed grammar: Swift `AudioEditorEntryTests`
//! (`app/Tests/VizDAWAppModelTests/AudioEditorEntryTests.swift`).

use vizdaw_app::audio_editor::{AudioBox, AudioEditorEntry as E, Unit};
use vizdaw_app::transport::format_time;

fn d(text: &str, bare: Unit) -> Option<f64> {
    E::duration(text, bare)
}

#[test]
fn gains_accept_decibels_and_clamp() {
    assert_eq!(E::gain("-4.2"), Some(-4.2));
    assert_eq!(E::gain("+6 dB"), Some(6.0));
    assert_eq!(E::gain("30"), Some(24.0));
    for s in ["-200", "-inf", "\u{2212}\u{221E}"] {
        assert_eq!(E::gain(s), Some(-144.0), "{s}");
    }
    let z = E::gain("-0.04");
    assert_eq!(z, Some(0.0));
    assert!(z.unwrap().is_sign_positive());
    assert_eq!(E::gain_text(-144.0), "\u{2212}\u{221E} dB");
    assert_eq!(E::gain_text(24.0), "+24.0 dB");
    assert_eq!(E::gain_text(-4.2), "\u{2212}4.2 dB");
    assert_eq!(E::gain_text(-0.0), "0.0 dB");
}

#[test]
fn hostile_gains_are_refused() {
    let ones = "1".repeat(33);
    let nines = "9".repeat(300);
    let bad = [
        "",
        "   ",
        "abc",
        "4.2.1",
        "--3",
        "nan",
        "inf",
        "1e3",
        "1,5",
        "-4.2 dBFS",
        "4\u{0}",
        ones.as_str(),
        nines.as_str(),
    ];
    for s in bad {
        assert_eq!(E::gain(s), None, "{s:?}");
    }
}

#[test]
fn times_accept_their_forms() {
    assert_eq!(d("250", Unit::Ms), Some(0.25));
    assert_eq!(d("250 ms", Unit::S), Some(0.25));
    assert_eq!(d("1.5 s", Unit::Ms), Some(1.5));
    assert_eq!(d("1.5", Unit::S), Some(1.5));
    assert_eq!(d("1.5S", Unit::Ms), Some(1.5));
    assert_eq!(d("1:02.5", Unit::S), Some(62.5));
    assert_eq!(d("0:00.250", Unit::Ms), Some(0.25));
    assert_eq!(d(" 2 ms ", Unit::Ms), Some(0.002));
    assert_eq!(d("0", Unit::Ms), Some(0.0));
    assert_eq!(d(".5", Unit::S), Some(0.5));
    assert_eq!(E::frames(0.25, 48_000), 12_000);
    assert_eq!(E::frames(0.0000104, 48_000), 0);
    assert_eq!(E::frames(1.0, 0), 0);
}

#[test]
fn hostile_times_are_refused() {
    let ones = "1".repeat(33);
    let nines = "9".repeat(300);
    let bad = [
        "",
        " ",
        "abc",
        "-5",
        "+5",
        "\u{2212}5",
        "1.2.3",
        "1e3",
        "nan",
        "inf",
        "5 sec",
        "5 mss",
        "5ms5",
        "ms",
        "5  ms",
        "1:75",
        "1:5",
        ":30",
        "1:",
        "1::00",
        "99999:00",
        "1:60",
        "1:00.1234",
        "0:00.",
        "1:02:03",
        "0x10",
        "\u{FF12}\u{FF15}\u{FF10}",
        "\u{663}",
        "5\nms",
        "\u{7}5",
        ones.as_str(),
        nines.as_str(),
    ];
    for s in bad {
        assert_eq!(d(s, Unit::Ms), None, "{s:?}");
        assert_eq!(d(s, Unit::S), None, "{s:?}");
    }
}

#[test]
fn peaks_clamp_and_refuse_minus_infinity() {
    assert_eq!(E::peak("-0.3"), Some(-0.3));
    assert_eq!(E::peak("\u{2212}1 dB"), Some(-1.0));
    assert_eq!(E::peak("+3"), Some(0.0));
    assert_eq!(E::peak("-200"), Some(-96.0));
    for s in ["-inf", "\u{2212}\u{221E}", "abc", ""] {
        assert_eq!(E::peak(s), None, "{s:?}");
    }
    assert_eq!(E::peak_text(-0.3), "\u{2212}0.3 dB");
    assert_eq!(E::peak_text(0.0), "0.0 dB");
}

#[test]
fn the_texts_read_back() {
    assert_eq!(E::fade_text(12_000, 48_000), "250 ms");
    assert_eq!(E::fade_text(72_000, 48_000), "1500 ms");
    assert_eq!(E::fade_text(0, 48_000), "0 ms");
    assert_eq!(E::fade_text(5, 0), "\u{2013}");
    let back = d(&E::fade_text(12_000, 48_000), Unit::Ms).unwrap();
    assert_eq!(E::frames(back, 48_000), 12_000);
    assert_eq!(d(&format_time(1.25), Unit::S), Some(1.25));
    assert_eq!(E::gain(&E::gain_text(-4.2)), Some(-4.2));
}

/// Task 2 review M3: the edges of the grammar, the clamps and the texts.
#[test]
fn the_edges_hold() {
    assert!((d("1:59.999", Unit::S).unwrap_or(0.0) - 119.999).abs() < 1e-9);
    assert_eq!(d("0:00.5", Unit::S), Some(0.5));
    assert_eq!(d("9999:00", Unit::S), Some(599_940.0));
    // Frames: clamped to 0…i64::MAX / 2; NaN, ±∞ and negative give 0.
    assert_eq!(E::frames(1e300, 48_000), i64::MAX / 2);
    assert_eq!(E::frames(i64::MAX as f64, 192_000), i64::MAX / 2);
    for s in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
        assert_eq!(E::frames(s, 48_000), 0, "{s}");
    }
    // Whole ms, half away from zero.
    assert_eq!(E::fade_text(24, 48_000), "1 ms");
    assert_eq!(E::fade_text(23, 48_000), "0 ms");
    assert_eq!(E::fade_text(100, 44_100), "2 ms");
    assert_eq!(E::fade_text(-5, 48_000), "0 ms");
    assert_eq!(E::fade_text(i64::MAX, 1), "9000000000000000000 ms");
    // Gain in tenths.
    assert_eq!(E::gain("-4.26"), Some(-4.3));
    assert_eq!(E::gain_text(-0.63), "\u{2212}0.6 dB");
    assert_eq!(E::gain_text(11.04), "+11.0 dB");
    // The hints, as the status line shows them.
    assert_eq!(E::GAIN_HINT, "Type a gain in dB, like \u{2212}4.2 or +6.");
    assert_eq!(
        E::FADE_HINT,
        "Type a fade like 250 ms, 1.5 s or 480 frames."
    );
    assert_eq!(
        E::TIME_HINT,
        "Type a time like 0:01.250, 1.25 s or 1250 ms."
    );
    assert_eq!(
        E::PEAK_HINT,
        "Type a peak from \u{2212}96 to 0 dB, like \u{2212}0.3."
    );
    assert_eq!(E::NO_MEDIA_HINT, "This region's audio file is unknown.");
    for (b, hint) in [
        (AudioBox::Gain, E::GAIN_HINT),
        (AudioBox::FadeIn, E::FADE_HINT),
        (AudioBox::FadeOut, E::FADE_HINT),
        (AudioBox::Crossfade, E::FADE_HINT),
        (AudioBox::Start, E::TIME_HINT),
        (AudioBox::Length, E::TIME_HINT),
        (AudioBox::Peak, E::PEAK_HINT),
    ] {
        assert_eq!(b.hint(), hint, "{b:?}");
    }
}

/// Plan 6c Task 6: the fade boxes read ms, seconds and whole frames.
#[test]
fn fade_frames_reads_ms_seconds_and_frames() {
    let f = |t: &str| E::fade_frames(t, 48_000);
    assert_eq!(f("250 ms"), Some(12_000));
    assert_eq!(f("1.5 s"), Some(72_000));
    assert_eq!(f("480 frames"), Some(480));
    assert_eq!(f("1 frame"), Some(1));
    assert_eq!(f("10"), Some(480), "a bare number is in ms");
    assert_eq!(f("0 frames"), Some(0));
    assert_eq!(f("4611686018427387903 frames"), Some(i64::MAX / 2));
    for t in [
        "1.5 frames",
        "-3 frames",
        "NaN",
        "inf ms",
        "1e30 frames",
        "",
        "frames",
        "4611686018427387904 frames",
        "99999999999999999999 frames",
        "+3 frames",
        "3 framess",
        "0x10 frames",
    ] {
        assert_eq!(f(t), None, "{t:?}");
    }
    assert_eq!(
        E::CROSSFADE_IN_HINT,
        "This region's fade in is a crossfade: type its length in the Crossfade box."
    );
    assert_eq!(
        E::NO_CROSSFADE_HINT,
        "This region has no crossfade. Use Region \u{203A} Crossfade."
    );
}

/// The boxes: `M/AudioEditorModel.swift:8-41`.
#[test]
fn the_boxes_name_label_and_time() {
    let names: Vec<_> = AudioBox::ALL.iter().map(|b| b.name()).collect();
    assert_eq!(
        names,
        [
            "gain",
            "fade_in",
            "crossfade",
            "fade_out",
            "start",
            "length",
            "peak"
        ]
    );
    let labels: Vec<_> = AudioBox::ALL.iter().map(|b| b.label()).collect();
    assert_eq!(
        labels,
        [
            "Region Gain",
            "Fade In Length",
            "Crossfade Length",
            "Fade Out Length",
            "Region Start",
            "Region Length",
            "Normalize Peak",
        ]
    );
    for b in AudioBox::ALL {
        assert_eq!(
            b.is_time(),
            !matches!(b, AudioBox::Gain | AudioBox::Peak),
            "{b:?}"
        );
    }
    assert_eq!(E::PEAK_FLOOR_DB, -96.0);
}
