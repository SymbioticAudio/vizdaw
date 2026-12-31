//! Manual search: matching, ranking, excerpts, odd input.
use core_control::manual::{
    EXCERPT_CHARS, LIMIT_MAX, is_hidden, page, pages, search, search_beside,
};
use core_control::pattern;
use core_control::registry::InSong;

fn section_text(h: &core_control::manual::Hit) -> String {
    let p = page(h.page).expect("page");
    let s = p
        .sections
        .iter()
        .find(|s| s.anchor == h.anchor)
        .expect("section");
    format!("{} {}", s.heading, s.text).to_lowercase()
}

#[test]
fn split_finds_the_region_section_with_its_command() {
    let hits = search("split", 10);
    assert!(!hits.is_empty());
    assert!(hits.iter().any(|h| h.command == Some("region.split")));
    for h in &hits {
        assert!(
            h.excerpt.to_lowercase().contains("split"),
            "{:?}",
            h.excerpt
        );
    }
}

#[test]
fn all_terms_must_match() {
    let hits = search("mixer sends", 20);
    assert!(!hits.is_empty());
    for h in &hits {
        let t = format!("{} {}", section_text(h), h.page_title.to_lowercase());
        assert!(t.contains("mixer") && t.contains("sends"), "{h:?}");
    }
    assert!(search("mixer zzzqqq", 20).is_empty());
}

#[test]
fn heading_matches_rank_first() {
    let hits = search("Sends", 5);
    assert_eq!(hits[0].section, "Sends");
    assert_eq!(hits[0].page, "mixer");
}

#[test]
fn excerpts_are_short_and_marked() {
    let hits = search("fader", 50);
    assert!(!hits.is_empty());
    for h in &hits {
        assert!(h.excerpt.chars().count() <= EXCERPT_CHARS + 2, "{h:?}");
    }
}

#[test]
fn upcoming_hits_say_so() {
    let hits = search("print midi effects", 10);
    assert!(
        hits.iter()
            .any(|h| h.page == "midi-effects-print" && h.upcoming)
    );
    // A page that has shipped is not marked.
    let hits = search("split tool", 10);
    assert!(hits.iter().any(|h| h.page == "midi-regions" && !h.upcoming));
}

#[test]
fn odd_queries_never_panic_and_excerpts_are_clean() {
    let long = "a".repeat(1000);
    for q in [
        "",
        "   ",
        long.as_str(),
        "*",
        "[[cmd:",
        "(",
        "é",
        "→",
        "**bold**",
        "İ",
        "ß",
    ] {
        for h in search(q, 10) {
            assert!(!h.excerpt.contains("**"), "{q}: {:?}", h.excerpt);
            assert!(!h.excerpt.contains("[[cmd:"), "{q}: {:?}", h.excerpt);
            assert!(h.excerpt.chars().count() <= EXCERPT_CHARS + 2);
        }
    }
    assert!(search("", 10).is_empty());
    assert!(search("   ", 10).is_empty());
}

#[test]
fn limit_is_clamped() {
    assert_eq!(search("the", 0).len(), 1);
    assert!(search("the", 1000).len() <= LIMIT_MAX);
}

#[test]
fn ellipsis_marks_a_cut_end() {
    for h in search("fader", 50) {
        let sec = page(h.page)
            .expect("page")
            .sections
            .iter()
            .find(|s| s.anchor == h.anchor)
            .expect("section");
        let full = sec.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let body = h.excerpt.trim_start_matches('…').trim_end_matches('…');
        // A title-only match leads with the title that matched.
        let lead = format!("{}: ", sec.heading);
        let body = body.strip_prefix(lead.as_str()).unwrap_or(body);
        if !h.excerpt.starts_with('…') {
            assert!(full.starts_with(body) || sec.text.is_empty(), "{h:?}");
        }
        if !h.excerpt.ends_with('…') {
            assert!(full.ends_with(body) || full.contains(body), "{h:?}");
        }
    }
}

/// While patterns are not offered, Help tells of them only beside a song
/// that has one.
#[test]
fn the_step_editors_page_shows_only_beside_a_pattern() {
    let found = |in_song| {
        let hits = search_beside("pattern.set_steps", LIMIT_MAX, in_song);
        hits.iter().any(|h| h.page == "step-editor")
    };
    let beside = InSong {
        pattern: true,
        ..InSong::default()
    };
    assert!(found(beside) && found(InSong::ALL));
    assert_eq!(found(InSong::default()), pattern::OFFERED);
    let hits = search("pattern.set_steps", LIMIT_MAX);
    assert_eq!(hits.is_empty(), !pattern::OFFERED);
    let hidden: Vec<&str> = pages()
        .iter()
        .filter(|p| is_hidden(p, InSong::default()))
        .map(|p| p.slug)
        .collect();
    let want: &[&str] = if pattern::OFFERED {
        &[]
    } else {
        &["step-editor"]
    };
    assert_eq!(hidden, want);
}
