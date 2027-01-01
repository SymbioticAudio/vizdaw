//! The manual and the command registry stay in step: every command is
//! documented, every id and link resolves, upcoming pages say so.
use core_control::manual::{Block, Inline, Page, Status, is_hidden, pages};
use core_control::registry::{COMMANDS, InSong, find};
use std::collections::BTreeSet;

fn spans(b: &Block) -> &[Inline] {
    match b {
        Block::Heading { .. } => &[],
        Block::Para(i) | Block::Bullet(i) => i,
        Block::Numbered { inlines, .. } => inlines,
    }
}

fn all_inlines(p: &Page) -> impl Iterator<Item = &Inline> {
    p.sections
        .iter()
        .flat_map(|s| s.blocks.iter())
        .flat_map(|b| spans(b).iter())
}

fn check(hits: Vec<String>, what: &str) {
    assert!(hits.is_empty(), "{what}:\n{}", hits.join("\n"));
}

#[test]
fn every_registry_command_has_a_manual_entry() {
    let documented: BTreeSet<&str> = pages()
        .iter()
        .flat_map(|p| p.meta.commands.iter().map(String::as_str))
        .collect();
    let hits = COMMANDS
        .iter()
        .filter(|c| !documented.contains(c.id))
        // Registered only with the feature, deliberately not in front matter.
        .filter(|c| !(cfg!(feature = "multiq-install") && c.id == "plugins.install_multiq"))
        // Not offered yet: the manual says nothing of it.
        .filter(|c| !core_control::track_flags::is_hidden(c.id))
        .map(|c| c.id.to_string())
        .collect();
    check(hits, "commands with no manual entry");
}

#[test]
fn manual_command_ids_are_registered() {
    let mut hits = Vec::new();
    for p in pages() {
        for id in &p.meta.commands {
            if find(id).is_none() {
                hits.push(format!("{}.md: front matter {id}", p.slug));
            }
        }
        for i in all_inlines(p) {
            if let Inline::Cmd(id) = i {
                if find(id).is_none() {
                    hits.push(format!("{}.md: [[cmd:{id}]]", p.slug));
                }
            }
        }
    }
    check(hits, "unregistered command ids");
}

#[test]
fn planned_ids_are_not_registered_yet() {
    let mut hits = Vec::new();
    for p in pages() {
        for id in &p.meta.planned_commands {
            if find(id).is_some() {
                hits.push(format!(
                    "{id} is registered now: move it from planned_commands to commands in {}.md",
                    p.slug
                ));
            }
        }
    }
    check(hits, "planned ids now registered");
}

#[test]
fn listed_commands_are_referenced_in_the_body() {
    let mut hits = Vec::new();
    for p in pages() {
        let used: BTreeSet<&str> = all_inlines(p)
            .filter_map(|i| match i {
                Inline::Cmd(id) => Some(id.as_str()),
                _ => None,
            })
            .collect();
        for id in &p.meta.commands {
            if !used.contains(id.as_str()) {
                hits.push(format!("{}.md: {id}", p.slug));
            }
        }
    }
    check(hits, "listed commands never referenced in the body");
}

#[test]
fn relative_links_resolve() {
    let mut hits = Vec::new();
    for p in pages() {
        for i in all_inlines(p) {
            let Inline::Link { target, .. } = i else {
                continue;
            };
            if target.starts_with("http") {
                continue;
            }
            let (file, frag) = match target.split_once('#') {
                Some((f, a)) => (f, Some(a)),
                None => (target.as_str(), None),
            };
            let page = file
                .strip_suffix(".md")
                .and_then(|slug| pages().iter().find(|q| q.slug == slug));
            match (page, frag) {
                (None, _) => hits.push(format!("{}.md: {target} names no page", p.slug)),
                (Some(q), Some(a)) if !q.sections.iter().any(|s| s.anchor == a) => {
                    hits.push(format!("{}.md: {target} has no such section", p.slug));
                }
                _ => {}
            }
        }
    }
    check(hits, "broken relative links");
}

#[test]
fn upcoming_pages_say_so_in_the_index() {
    let index = pages()
        .iter()
        .find(|p| p.slug == "index")
        .expect("index page");
    let text = core_control::manual::SOURCES
        .iter()
        .find(|(n, _)| *n == "index.md")
        .expect("index source")
        .1;
    let _ = index;
    let mut hits = Vec::new();
    for p in pages().iter().filter(|p| p.slug != "index") {
        let link = format!("]({}.md)", p.slug);
        let upcoming = text.lines().any(|l| {
            l.find(&link)
                .is_some_and(|at| l[at + link.len()..].trim() == "*(upcoming)*")
        });
        let listed = text.lines().any(|l| l.contains(&link));
        // The index is always there, so a page Help hides is not in it.
        if is_hidden(p, InSong::default()) {
            if listed {
                hits.push(format!("{}.md is hidden but in the index", p.slug));
            }
            continue;
        }
        match (p.meta.status, upcoming) {
            (Status::Upcoming, false) => {
                hits.push(format!(
                    "{}.md is upcoming but the index does not say so",
                    p.slug
                ));
            }
            (Status::Current, true) => {
                hits.push(format!(
                    "{}.md is current but the index marks it upcoming",
                    p.slug
                ));
            }
            _ => {}
        }
        if !listed {
            hits.push(format!("{}.md is not linked from the index", p.slug));
        }
    }
    check(hits, "index status marks");
}

#[test]
fn section_anchors_are_unique_per_page() {
    let mut hits = Vec::new();
    for p in pages() {
        let mut seen = BTreeSet::new();
        for s in &p.sections {
            if !seen.insert(s.anchor.as_str()) {
                hits.push(format!(
                    "{}.md: anchor {:?} ({})",
                    p.slug, s.anchor, s.heading
                ));
            }
        }
    }
    check(hits, "duplicate section anchors");
}

#[test]
fn no_page_mentions_the_removed_mixer_menu() {
    let mut hits = Vec::new();
    for (file, text) in core_control::manual::SOURCES {
        if *file == "mixer-channel-menu.md" {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            if line.contains("Mixer ▸") || line.contains("Mixer menu") {
                hits.push(format!("{file}:{}: {line}", n + 1));
            }
        }
    }
    check(hits, "pages naming the removed Mixer menu");
}

#[test]
fn section_text_has_no_raw_markup() {
    let mut hits = Vec::new();
    for p in pages() {
        for s in &p.sections {
            for raw in ["**", "[[cmd:"] {
                if s.text.contains(raw) {
                    hits.push(format!("{}.md#{}: {raw}", p.slug, s.anchor));
                }
            }
        }
    }
    check(hits, "section text with raw markup");
}

/// The coverage page counts what its table lists, which is every command.
#[test]
fn the_coverage_page_counts_every_command() {
    let text = include_str!("../../../docs/manual/COVERAGE.md");
    let rows: Vec<Vec<&str>> = text
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|l| l.split('|').map(str::trim).collect())
        .filter(|cells: &Vec<&str>| cells.len() == 7)
        .collect();
    let listed: BTreeSet<&str> = rows.iter().map(|r| r[1].trim_matches('`')).collect();
    let hits = COMMANDS
        .iter()
        .filter(|c| !listed.contains(c.id))
        .map(|c| c.id.to_string())
        .collect();
    check(hits, "commands the coverage page leaves out");
    let covered = rows.iter().filter(|r| !r[4].is_empty()).count();
    let flagged = rows.iter().filter(|r| !r[5].is_empty()).count();
    let counts = format!(
        "Commands: {}. Covered: {covered}. Flagged: {flagged}.",
        rows.len()
    );
    assert!(text.lines().any(|l| l == counts), "not there: {counts}");
}
