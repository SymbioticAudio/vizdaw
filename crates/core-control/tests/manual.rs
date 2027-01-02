//! The embedded manual model: sources, front matter, inline markup,
//! anchors, sections, reading order.
use core_control::manual::{
    Inline, SOURCES, Status, anchor, front_matter, inlines, page, reading_order,
    section_for_command,
};

fn manual_text(file: &str) -> String {
    let path = format!("{}/../../docs/manual/{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("manual page")
}

#[test]
fn sources_match_the_manual_folder() {
    let dir = format!("{}/../../docs/manual", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("manual dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".md") && n != "COVERAGE.md")
        .collect();
    names.sort();
    let have: Vec<String> = SOURCES.iter().map(|(n, _)| (*n).to_string()).collect();
    assert_eq!(names, have);
}

#[test]
fn front_matter_reads_lists_and_status() {
    let text = manual_text("midi-effects-print.md");
    let (fm, body) = front_matter(&text).expect("front matter");
    assert_eq!(fm.title, "Print MIDI Effects");
    assert_eq!(fm.status, Status::Upcoming);
    assert_eq!(fm.planned_commands, ["track.print_midi_fx"]);
    assert!(body.trim_start().starts_with("# Print MIDI Effects"));
    let text = manual_text("themes.md");
    let (fm, _) = front_matter(&text).expect("front matter");
    assert_eq!(fm.commands, ["ui.theme"]);
    assert_eq!(fm.status, Status::Current);
}

#[test]
fn front_matter_refuses_unknown_keys_and_missing_fence() {
    let err = front_matter("---\ntitle: X\nfoo: y\n---\n").expect_err("unknown key");
    assert!(err.contains("foo"), "{err}");
    assert!(front_matter("title: X\n").is_err());
    assert!(front_matter("---\ntitle: X\n").is_err());
}

#[test]
fn inlines_split_markup() {
    let got = inlines("**Add Bus** adds a [bus](mixer.md) with [[cmd:mixer.new_bus]] and `x`");
    assert_eq!(
        got,
        [
            Inline::Bold("Add Bus".into()),
            Inline::Text(" adds a ".into()),
            Inline::Link {
                text: "bus".into(),
                target: "mixer.md".into()
            },
            Inline::Text(" with ".into()),
            Inline::Cmd("mixer.new_bus".into()),
            Inline::Text(" and ".into()),
            Inline::Code("x".into()),
        ]
    );
}

#[test]
fn inlines_never_panic_on_odd_text() {
    for s in [
        "",
        "**",
        "*",
        "`",
        "[",
        "[[cmd:",
        "[[cmd:]]",
        "[a](",
        "[a]",
        "**é→",
        "é**→**▸",
        "*—*",
        "[[cmd:a b]]",
        "a ** b",
        "[→](›)",
    ] {
        let _ = inlines(s);
    }
}

#[test]
fn anchors_follow_ruling_13() {
    assert_eq!(
        anchor("Faders, knobs and level boxes"),
        "faders-knobs-and-level-boxes"
    );
    assert_eq!(anchor("M S R I"), "m-s-r-i");
}

#[test]
fn mixer_page_has_its_sections() {
    let p = page("mixer").expect("mixer");
    let heads = p.sections.iter().map(|s| s.heading.as_str());
    // Shown only once hiding is offered.
    let heads: Vec<&str> = heads
        .filter(|h| *h != "Channels of hidden tracks")
        .collect();
    assert_eq!(
        &heads[..3],
        ["The Mixer", "Where the mixer is", "The mixer bar"]
    );
    let s = &p.sections[1];
    assert_eq!(s.commands, ["window.mixer"]);
    assert!(s.text.contains("Mixer"));
    // The section's own heading is searched through `heading`, not `text`.
    assert!(!s.text.contains("Where the mixer is"));
    assert!(!s.text.contains("[[cmd:"));
    assert_eq!(p.sections[0].anchor, "");
}

#[test]
fn reading_order_follows_the_index() {
    let order = reading_order();
    let slugs: Vec<&str> = order.iter().take(3).map(|p| p.slug).collect();
    assert_eq!(slugs, ["index", "getting-started", "songs-and-files"]);
    assert_eq!(order.len(), SOURCES.len());
}

#[test]
fn section_for_command_finds_the_mixer() {
    let (p, s) = section_for_command("window.mixer").expect("found");
    assert_eq!(p.slug, "mixer");
    assert_eq!(s.anchor, "where-the-mixer-is");
    assert!(section_for_command("no.such.command").is_none());
}

#[test]
fn bounce_in_place_has_a_page() {
    let coverage = manual_text("COVERAGE.md");
    for id in ["track.bounce_in_place", "region.bounce_in_place"] {
        let (p, _) = section_for_command(id).expect(id);
        assert_eq!(p.slug, "bounce-in-place");
        let row = coverage.lines().find(|l| l.contains(&format!("`{id}`")));
        let row = row.expect(id);
        assert!(row.contains("(bounce-in-place.md)"), "{row}");
    }
}

/// The manual has hiding and locking; Help shows the sections only once the
/// app offers them (`track_flags::OFFERED`).
#[test]
fn help_leaves_out_hiding_and_locking_until_they_are_offered() {
    use core_control::manual::{LIMIT_MAX, search};
    use core_control::track_flags::{IDS, OFFERED};
    for (slug, heading) in [
        ("tracks", "Hide a track"),
        ("tracks", "Lock a track"),
        ("automation", "Automation on a locked track"),
        ("recording", "Recording and locked tracks"),
        ("import-and-export", "Merging into locked tracks"),
        ("mixer", "Channels of hidden tracks"),
        ("co-producer", "Locked and hidden tracks"),
        ("bounce-in-place", "Locked and hidden tracks"),
    ] {
        let text = manual_text(&format!("{slug}.md"));
        assert!(text.contains(&format!("\n## {heading}\n")), "{heading}");
        let sections = &page(slug).unwrap().sections;
        let shown = sections.iter().any(|s| s.heading == heading);
        assert_eq!(shown, OFFERED, "{heading}");
    }
    let (written, _) = front_matter(&manual_text("tracks.md")).unwrap();
    for id in IDS {
        assert!(written.commands.iter().any(|c| c == id), "{id}");
        assert_eq!(section_for_command(id).is_some(), OFFERED, "{id}");
        assert_eq!(!search(id, LIMIT_MAX).is_empty(), OFFERED, "{id}");
    }
    // The sections beside them stay.
    assert!(section_for_command("track.set_flags").is_some());
    let tracks = page("tracks").unwrap();
    assert!(tracks.sections.iter().any(|s| s.heading == "Takes"));
}
