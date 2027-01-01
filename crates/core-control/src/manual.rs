//! The user manual, embedded: `docs/manual/*.md` read with `include_str!`
//! (no file reads at run time), front matter and a small Markdown subset
//! parsed into blocks and sections. The parsers never panic on odd text;
//! only [`pages`] panics, on a malformed shipped page.
use crate::registry::{self, InSong};
use std::sync::OnceLock;

/// `(file name, text)` of every manual page, alphabetical.
pub const SOURCES: &[(&str, &str)] = &[
    (
        "arrange-window.md",
        include_str!("../../../docs/manual/arrange-window.md"),
    ),
    (
        "audio-regions.md",
        include_str!("../../../docs/manual/audio-regions.md"),
    ),
    (
        "automation.md",
        include_str!("../../../docs/manual/automation.md"),
    ),
    (
        "bounce-in-place.md",
        include_str!("../../../docs/manual/bounce-in-place.md"),
    ),
    (
        "built-in-effects.md",
        include_str!("../../../docs/manual/built-in-effects.md"),
    ),
    (
        "channel-eq.md",
        include_str!("../../../docs/manual/channel-eq.md"),
    ),
    (
        "co-producer.md",
        include_str!("../../../docs/manual/co-producer.md"),
    ),
    (
        "compressor.md",
        include_str!("../../../docs/manual/compressor.md"),
    ),
    ("delay.md", include_str!("../../../docs/manual/delay.md")),
    (
        "drum-grid.md",
        include_str!("../../../docs/manual/drum-grid.md"),
    ),
    (
        "editors.md",
        include_str!("../../../docs/manual/editors.md"),
    ),
    ("gate.md", include_str!("../../../docs/manual/gate.md")),
    (
        "getting-started.md",
        include_str!("../../../docs/manual/getting-started.md"),
    ),
    (
        "groups-and-vcas.md",
        include_str!("../../../docs/manual/groups-and-vcas.md"),
    ),
    ("help.md", include_str!("../../../docs/manual/help.md")),
    (
        "import-and-export.md",
        include_str!("../../../docs/manual/import-and-export.md"),
    ),
    ("index.md", include_str!("../../../docs/manual/index.md")),
    (
        "instruments-and-plug-ins.md",
        include_str!("../../../docs/manual/instruments-and-plug-ins.md"),
    ),
    (
        "limiter.md",
        include_str!("../../../docs/manual/limiter.md"),
    ),
    (
        "list-editor.md",
        include_str!("../../../docs/manual/list-editor.md"),
    ),
    ("looper.md", include_str!("../../../docs/manual/looper.md")),
    (
        "markers-and-tempo.md",
        include_str!("../../../docs/manual/markers-and-tempo.md"),
    ),
    (
        "media-pool.md",
        include_str!("../../../docs/manual/media-pool.md"),
    ),
    (
        "midi-devices.md",
        include_str!("../../../docs/manual/midi-devices.md"),
    ),
    (
        "midi-effects-print.md",
        include_str!("../../../docs/manual/midi-effects-print.md"),
    ),
    (
        "midi-effects.md",
        include_str!("../../../docs/manual/midi-effects.md"),
    ),
    (
        "midi-regions.md",
        include_str!("../../../docs/manual/midi-regions.md"),
    ),
    (
        "mixer-channel-menu.md",
        include_str!("../../../docs/manual/mixer-channel-menu.md"),
    ),
    ("mixer.md", include_str!("../../../docs/manual/mixer.md")),
    ("modify.md", include_str!("../../../docs/manual/modify.md")),
    (
        "modulation.md",
        include_str!("../../../docs/manual/modulation.md"),
    ),
    (
        "presets.md",
        include_str!("../../../docs/manual/presets.md"),
    ),
    (
        "recording.md",
        include_str!("../../../docs/manual/recording.md"),
    ),
    ("reverb.md", include_str!("../../../docs/manual/reverb.md")),
    (
        "saturator.md",
        include_str!("../../../docs/manual/saturator.md"),
    ),
    (
        "sequences.md",
        include_str!("../../../docs/manual/sequences.md"),
    ),
    (
        "settings-and-keys.md",
        include_str!("../../../docs/manual/settings-and-keys.md"),
    ),
    (
        "songs-and-files.md",
        include_str!("../../../docs/manual/songs-and-files.md"),
    ),
    (
        "step-editor.md",
        include_str!("../../../docs/manual/step-editor.md"),
    ),
    (
        "step-entry.md",
        include_str!("../../../docs/manual/step-entry.md"),
    ),
    (
        "strip-chart.md",
        include_str!("../../../docs/manual/strip-chart.md"),
    ),
    ("themes.md", include_str!("../../../docs/manual/themes.md")),
    ("tracks.md", include_str!("../../../docs/manual/tracks.md")),
    (
        "transport-and-click.md",
        include_str!("../../../docs/manual/transport-and-click.md"),
    ),
    (
        "troubleshooting.md",
        include_str!("../../../docs/manual/troubleshooting.md"),
    ),
    (
        "utility.md",
        include_str!("../../../docs/manual/utility.md"),
    ),
];

/// Whether a page describes a shipped feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Shipped.
    Current,
    /// Still being built.
    Upcoming,
}

/// A page's front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatter {
    /// Page title.
    pub title: String,
    /// Topic (the page's slug).
    pub topic: String,
    /// Shipped or upcoming (default shipped).
    pub status: Status,
    /// Registered command ids the page documents.
    pub commands: Vec<String>,
    /// Ids planned but not registered yet.
    pub planned_commands: Vec<String>,
}

fn list(value: &str, key: &str) -> Result<Vec<String>, String> {
    let inner = value
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or_else(|| format!("front matter `{key}` must be a [list]"))?;
    Ok(inner
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

/// Parses the `---` fenced front matter; returns it and the body after
/// the closing fence. Unknown keys are an error naming the key.
pub fn front_matter(text: &str) -> Result<(FrontMatter, &str), String> {
    let mut lines = text.split_inclusive('\n');
    match lines.next() {
        Some(first) if first.trim_end() == "---" => {}
        _ => return Err("page does not start with a `---` front matter fence".into()),
    }
    let mut used = text.split_inclusive('\n').next().map_or(0, str::len);
    let (mut title, mut topic) = (None, None);
    let mut status = Status::Current;
    let (mut commands, mut planned) = (Vec::new(), Vec::new());
    for line in lines {
        used += line.len();
        let t = line.trim();
        if t == "---" {
            let fm = FrontMatter {
                title: title.ok_or("front matter has no `title`")?,
                topic: topic.ok_or("front matter has no `topic`")?,
                status,
                commands,
                planned_commands: planned,
            };
            return Ok((fm, text.get(used..).unwrap_or("")));
        }
        if t.is_empty() {
            continue;
        }
        let (key, value) = t
            .split_once(':')
            .ok_or_else(|| format!("front matter line without a key: {t}"))?;
        let (key, value) = (key.trim(), value.trim());
        match key {
            "title" => title = Some(value.to_string()),
            "topic" => topic = Some(value.to_string()),
            "status" => {
                status = match value {
                    "current" => Status::Current,
                    "upcoming" => Status::Upcoming,
                    other => return Err(format!("unknown status `{other}`")),
                }
            }
            "commands" => commands = list(value, key)?,
            "planned_commands" => planned = list(value, key)?,
            other => return Err(format!("unknown front matter key `{other}`")),
        }
    }
    Err("front matter has no closing `---` fence".into())
}

/// A span of inline markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    /// Plain text.
    Text(String),
    /// `**bold**`.
    Bold(String),
    /// `*italic*`.
    Italic(String),
    /// `` `code` ``.
    Code(String),
    /// `[text](target)`.
    Link {
        /// Link text.
        text: String,
        /// Page file, with an optional `#anchor`, or a URL.
        target: String,
    },
    /// `[[cmd:id]]`, a command reference.
    Cmd(String),
}

/// Reads one span at the start of `s`: the span and the bytes it uses.
fn span(s: &str) -> Option<(Inline, usize)> {
    if let Some(rest) = s.strip_prefix("[[cmd:") {
        let end = rest.find("]]")?;
        let id = rest.get(..end)?;
        let ok = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
        return ok.then(|| (Inline::Cmd(id.to_string()), 6 + end + 2));
    }
    if let Some(rest) = s.strip_prefix("**") {
        let end = rest.find("**").filter(|&e| e > 0)?;
        return Some((Inline::Bold(rest.get(..end)?.to_string()), 2 + end + 2));
    }
    if let Some(rest) = s.strip_prefix('`') {
        let end = rest.find('`').filter(|&e| e > 0)?;
        return Some((Inline::Code(rest.get(..end)?.to_string()), 1 + end + 1));
    }
    if let Some(rest) = s.strip_prefix('[') {
        let close = rest.find(']')?;
        let after = rest.get(close + 1..)?.strip_prefix('(')?;
        let paren = after.find(')')?;
        let (text, target) = (rest.get(..close)?, after.get(..paren)?);
        if text.is_empty() || target.is_empty() {
            return None;
        }
        let used = 1 + close + 1 + 1 + paren + 1;
        let link = Inline::Link {
            text: text.to_string(),
            target: target.to_string(),
        };
        return Some((link, used));
    }
    if let Some(rest) = s.strip_prefix('*') {
        let end = rest.find('*').filter(|&e| e > 0)?;
        let inner = rest.get(..end)?;
        if inner.starts_with(char::is_whitespace) {
            return None;
        }
        return Some((Inline::Italic(inner.to_string()), 1 + end + 1));
    }
    None
}

/// Splits one line into spans; anything unmatched stays text.
pub fn inlines(line: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while let Some(rest) = line.get(i..).filter(|r| !r.is_empty()) {
        if let Some((inline, used)) = span(rest) {
            if !text.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut text)));
            }
            out.push(inline);
            i += used;
            continue;
        }
        let step = if rest.starts_with("**") {
            2
        } else {
            rest.chars().next().map_or(1, char::len_utf8)
        };
        text.push_str(rest.get(..step).unwrap_or(rest));
        i += step;
    }
    if !text.is_empty() {
        out.push(Inline::Text(text));
    }
    out
}

/// Plain text of spans: a command reference becomes its registry title
/// (via `title_of`), else its id.
pub fn plain(inlines: &[Inline], title_of: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) | Inline::Bold(t) | Inline::Italic(t) | Inline::Code(t) => {
                out.push_str(t);
            }
            Inline::Link { text, .. } => out.push_str(text),
            Inline::Cmd(id) => out.push_str(&title_of(id).unwrap_or_else(|| id.clone())),
        }
    }
    out
}

/// A heading's anchor (spec ruling 13): lower-cased, letters, digits and
/// spaces kept, spaces as `-`.
pub fn anchor(heading: &str) -> String {
    heading
        .trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .flat_map(char::to_lowercase)
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// A block of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// `#`..`######`.
    Heading {
        /// 1 to 6.
        level: u8,
        /// Heading text.
        text: String,
        /// Its anchor.
        anchor: String,
    },
    /// A paragraph.
    Para(Vec<Inline>),
    /// A `- ` item.
    Bullet(Vec<Inline>),
    /// An `N. ` item.
    Numbered {
        /// The item's number.
        n: u32,
        /// Its text.
        inlines: Vec<Inline>,
    },
}

fn heading_of(line: &str) -> Option<(u8, &str)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let text = line.get(hashes..)?.strip_prefix(' ')?;
    Some((u8::try_from(hashes).ok()?, text.trim()))
}

fn numbered_of(line: &str) -> Option<(u32, &str)> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let n = line.get(..digits)?.parse().ok()?;
    Some((n, line.get(digits..)?.strip_prefix(". ")?))
}

/// What an open block is collecting lines for.
enum Open {
    Para,
    Bullet,
    Numbered(u32),
}

fn close(open: &mut Option<(Open, String)>, out: &mut Vec<Block>) {
    if let Some((kind, text)) = open.take() {
        let spans = inlines(&text);
        out.push(match kind {
            Open::Para => Block::Para(spans),
            Open::Bullet => Block::Bullet(spans),
            Open::Numbered(n) => Block::Numbered { n, inlines: spans },
        });
    }
}

/// Splits a page body into blocks. Consecutive non-blank lines of one
/// paragraph (or one item's continuation) join with a space.
pub fn blocks(body: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut open: Option<(Open, String)> = None;
    for raw in body.lines() {
        let line = raw.trim();
        if line.is_empty() {
            close(&mut open, &mut out);
        } else if let Some((level, text)) = heading_of(line) {
            close(&mut open, &mut out);
            out.push(Block::Heading {
                level,
                text: text.to_string(),
                anchor: anchor(text),
            });
        } else if let Some(item) = line.strip_prefix("- ") {
            close(&mut open, &mut out);
            open = Some((Open::Bullet, item.trim().to_string()));
        } else if let Some((n, item)) = numbered_of(line) {
            close(&mut open, &mut out);
            open = Some((Open::Numbered(n), item.trim().to_string()));
        } else if let Some((_, text)) = open.as_mut() {
            text.push(' ');
            text.push_str(line);
        } else {
            open = Some((Open::Para, line.to_string()));
        }
    }
    close(&mut open, &mut out);
    out
}

/// One `##` section of a page (or the intro before the first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// Heading (the page title for the intro).
    pub heading: String,
    /// Anchor (`""` for the intro).
    pub anchor: String,
    /// Its blocks, the heading block included.
    pub blocks: Vec<Block>,
    /// Plain text of everything after the heading, command references as
    /// registry titles.
    pub text: String,
    /// Its `[[cmd:]]` ids in order, once each.
    pub commands: Vec<String>,
}

fn spans_of(b: &Block) -> &[Inline] {
    match b {
        Block::Heading { .. } => &[],
        Block::Para(i) | Block::Bullet(i) => i,
        Block::Numbered { inlines, .. } => inlines,
    }
}

fn make_section(heading: String, anchor: String, blocks: Vec<Block>) -> Section {
    let title_of = |id: &str| registry::find(id).map(|c| c.title.to_string());
    let mut commands: Vec<String> = Vec::new();
    let mut lines = Vec::new();
    for b in &blocks {
        match b {
            Block::Heading { .. } => {}
            other => {
                let spans = spans_of(other);
                for s in spans {
                    if let Inline::Cmd(id) = s {
                        if !commands.contains(id) {
                            commands.push(id.clone());
                        }
                    }
                }
                lines.push(plain(spans, title_of));
            }
        }
    }
    Section {
        heading,
        anchor,
        blocks,
        text: lines.join("\n"),
        commands,
    }
}

/// One manual page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// File name without `.md`.
    pub slug: &'static str,
    /// Its front matter.
    pub meta: FrontMatter,
    /// Its sections, the intro first.
    pub sections: Vec<Section>,
}

fn build(slug: &'static str, text: &'static str) -> Result<Page, String> {
    let (mut meta, body) = front_matter(text).map_err(|e| format!("{slug}: {e}"))?;
    let mut sections = Vec::new();
    let mut current = (meta.title.clone(), String::new(), Vec::new());
    for block in blocks(body) {
        if let Block::Heading {
            level: 2,
            text,
            anchor,
        } = &block
        {
            let (h, a, b) = std::mem::replace(&mut current, (text.clone(), anchor.clone(), vec![]));
            sections.push(make_section(h, a, b));
        }
        current.2.push(block);
    }
    sections.push(make_section(current.0, current.1, current.2));
    // Hiding and locking tracks: a section that names one of the commands is
    // left out until the app offers them (`track_flags::OFFERED`).
    let hidden = |id: &String| crate::track_flags::is_hidden(id);
    sections.retain(|s| !s.commands.iter().any(hidden));
    meta.commands.retain(|id| !hidden(id));
    Ok(Page {
        slug,
        meta,
        sections,
    })
}

/// Every page, built once. Panics on a malformed shipped page (the
/// manual's tests make that impossible to ship).
#[allow(clippy::panic)]
pub fn pages() -> &'static [Page] {
    static PAGES: OnceLock<Vec<Page>> = OnceLock::new();
    PAGES.get_or_init(|| {
        SOURCES
            .iter()
            .map(|(name, text)| {
                let slug = name.strip_suffix(".md").unwrap_or(name);
                build(slug, text).unwrap_or_else(|e| panic!("malformed manual page: {e}"))
            })
            .collect()
    })
}

/// The page with this slug.
pub fn page(slug: &str) -> Option<&'static Page> {
    pages().iter().find(|p| p.slug == slug)
}

/// Whether Help leaves `page` out: every command it documents is one the
/// app does not offer, and no song has what they work on.
pub fn is_hidden(page: &Page, in_song: InSong) -> bool {
    let mut commands = page.meta.commands.iter().peekable();
    commands.peek().is_some() && commands.all(|id| in_song.hides(id))
}

/// `index` first, then the order of `index.md`'s links, then any page the
/// index forgot.
pub fn reading_order() -> Vec<&'static Page> {
    let mut out: Vec<&'static Page> = Vec::new();
    let mut push = |p: Option<&'static Page>| {
        if let Some(p) = p {
            if !out.iter().any(|q| q.slug == p.slug) {
                out.push(p);
            }
        }
    };
    push(page("index"));
    if let Some(index) = page("index") {
        for b in index.sections.iter().flat_map(|s| &s.blocks) {
            for s in spans_of(b) {
                if let Inline::Link { target, .. } = s {
                    let file = target.split('#').next().unwrap_or("");
                    push(file.strip_suffix(".md").and_then(page));
                }
            }
        }
    }
    for p in pages() {
        push(Some(p));
    }
    out
}

/// Where a command is explained: the first page in reading order whose
/// `commands` holds it, the first section there that references it, else
/// that page's intro.
pub fn section_for_command(id: &str) -> Option<(&'static Page, &'static Section)> {
    let page = reading_order()
        .into_iter()
        .find(|p| p.meta.commands.iter().any(|c| c == id))?;
    let section = page
        .sections
        .iter()
        .find(|s| s.commands.iter().any(|c| c == id))
        .or_else(|| page.sections.first())?;
    Some((page, section))
}

/// Longest query used, in chars.
pub const QUERY_MAX: usize = 200;
/// Longest excerpt body, in chars (a cut end adds `…`).
pub const EXCERPT_CHARS: usize = 140;
/// Most hits one search returns.
pub const LIMIT_MAX: usize = 50;

/// One search result: a section of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Page slug.
    pub page: &'static str,
    /// Page title.
    pub page_title: &'static str,
    /// Section heading.
    pub section: &'static str,
    /// Section anchor (`""` for the intro).
    pub anchor: &'static str,
    /// Plain-text excerpt around the match.
    pub excerpt: String,
    /// The command to offer (Show ›), if the section has one.
    pub command: Option<&'static str>,
    /// The page describes a feature still being built.
    pub upcoming: bool,
}

fn cached_order() -> &'static [&'static Page] {
    static ORDER: OnceLock<Vec<&'static Page>> = OnceLock::new();
    ORDER.get_or_init(reading_order)
}

/// Lowercased chars of `s`, each with the index of the char it came from.
fn lowered(s: &[char]) -> (Vec<char>, Vec<usize>) {
    let mut lc = Vec::with_capacity(s.len());
    let mut at = Vec::with_capacity(s.len());
    for (i, c) in s.iter().enumerate() {
        for l in c.to_lowercase() {
            lc.push(l);
            at.push(i);
        }
    }
    (lc, at)
}

/// Char index range `(start, end)` in `text` of the first case-insensitive
/// match of `term` (already lowercased).
fn find_in(text: &[char], term: &str) -> Option<(usize, usize)> {
    let t: Vec<char> = term.chars().collect();
    if t.is_empty() {
        return None;
    }
    let (lc, at) = lowered(text);
    let i = lc.windows(t.len()).position(|w| w == t.as_slice())?;
    let first = *at.get(i)?;
    let last = *at.get(i + t.len() - 1)?;
    Some((first, last + 1))
}

fn collapse(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    for w in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(w.chars());
    }
    out
}

/// A window of at most `EXCERPT_CHARS` chars of `text` covering
/// `keep` (when given and it fits), cut on word boundaries, `…` at a cut end.
fn window(text: &[char], keep: Option<(usize, usize)>) -> String {
    let len = text.len();
    let (ks, ke) = keep.map_or((0, 0), |(a, b)| (a.min(len), b.min(len)));
    let is_space = |i: usize| text.get(i) == Some(&' ');
    let mut start = if len <= EXCERPT_CHARS {
        0
    } else {
        ks.saturating_sub(EXCERPT_CHARS / 4)
    };
    let mut end = (start + EXCERPT_CHARS).min(len);
    if end < ke && ke - start <= EXCERPT_CHARS {
        end = ke;
    }
    if start > 0 {
        // Forward to a word start, never past the match.
        let mut s = start;
        while s < ks && !is_space(s - 1) {
            s += 1;
        }
        if is_space(s - 1) {
            start = s;
        }
    }
    if end < len {
        // Back to a word end, never before the match.
        let mut e = end;
        while e > ke.max(start + 1) && !is_space(e) {
            e -= 1;
        }
        if is_space(e) {
            end = e;
        }
    }
    let body: String = text
        .iter()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect();
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(body.trim());
    if end < len {
        out.push('…');
    }
    out
}

fn excerpt(section: &Section, page_title: &str, terms: &[String]) -> String {
    let text = collapse(&section.text);
    for t in terms {
        if let Some(m) = find_in(&text, t) {
            return window(&text, Some(m));
        }
    }
    // Heading-only match: the first sentence.
    let first_end = text
        .windows(2)
        .position(|w| w == ['.', ' '])
        .map_or(text.len(), |i| i + 1);
    let sentence: String = text.iter().take(first_end).collect();
    let shown = |s: &str| terms.iter().any(|t| s.to_lowercase().contains(t.as_str()));
    // The match is in a title: say which, so the excerpt shows it.
    let lead = [section.heading.as_str(), page_title]
        .into_iter()
        .find(|l| shown(l));
    let line = match lead {
        Some(l) if !shown(&sentence) => format!("{l}: {sentence}"),
        _ => sentence,
    };
    window(&collapse(&line), None)
}

/// Searches every section: all whitespace-separated terms must occur
/// (case-insensitively) in the heading, page title, text or a command
/// title/id. Best matches first, then reading order. Pages of what the app
/// does not offer stay out ([`search_beside`]).
pub fn search(query: &str, limit: usize) -> Vec<Hit> {
    search_beside(query, limit, InSong::default())
}

/// [`search`] with the pages about what the song holds (`in_song`).
pub fn search_beside(query: &str, limit: usize, in_song: InSong) -> Vec<Hit> {
    let q: String = query.trim().chars().take(QUERY_MAX).collect();
    let terms: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let limit = limit.clamp(1, LIMIT_MAX);
    let mut found: Vec<(u8, Hit)> = Vec::new();
    for p in cached_order().iter().filter(|p| !is_hidden(p, in_song)) {
        let title = p.meta.title.to_lowercase();
        for s in &p.sections {
            let heading = s.heading.to_lowercase();
            let body = s.text.to_lowercase();
            let cmds: Vec<(String, String)> = s
                .commands
                .iter()
                .map(|id| {
                    let t = registry::find(id).map_or(String::new(), |c| c.title.to_lowercase());
                    (id.to_lowercase(), t)
                })
                .collect();
            // An id matches only when the term looks like one (`region.split`),
            // so `mixer` does not match every `mixer.*` reference.
            let cmd_has = |t: &str, c: &(String, String)| {
                c.1.contains(t) || (t.contains('.') && c.0.contains(t))
            };
            let ok = terms.iter().all(|t| {
                heading.contains(t.as_str())
                    || title.contains(t.as_str())
                    || body.contains(t.as_str())
                    || cmds.iter().any(|c| cmd_has(t, c))
            });
            if !ok {
                continue;
            }
            let score = if terms
                .iter()
                .all(|t| heading.contains(t.as_str()) || title.contains(t.as_str()))
            {
                3
            } else if terms.iter().any(|t| cmds.iter().any(|c| cmd_has(t, c))) {
                2
            } else {
                1
            };
            let command = s
                .commands
                .iter()
                .zip(&cmds)
                .find(|(_, c)| terms.iter().any(|t| cmd_has(t, c)))
                .map(|(id, _)| id.as_str())
                .or_else(|| s.commands.first().map(String::as_str))
                .and_then(|id| registry::find(id).map(|c| c.id));
            found.push((
                score,
                Hit {
                    page: p.slug,
                    page_title: p.meta.title.as_str(),
                    section: s.heading.as_str(),
                    anchor: s.anchor.as_str(),
                    excerpt: excerpt(s, p.meta.title.as_str(), &terms),
                    command,
                    upcoming: p.meta.status == Status::Upcoming,
                },
            ));
        }
    }
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().map(|(_, h)| h).take(limit).collect()
}
