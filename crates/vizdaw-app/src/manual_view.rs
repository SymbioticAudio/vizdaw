//! The VizDAW Manual window's model (Help slice, spec ruling 3): the
//! search field's text and its results, the selected result, and the page
//! and section shown. The window draws it; ↑/↓ move the selection and
//! Return opens the selected result's section.

use core_control::manual::{self, Block, Hit};

/// Most results one search shows.
pub const RESULTS: usize = 20;

/// What the Manual window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualModel {
    /// The search field's text.
    pub query: String,
    /// The search's results, best first (none while the query is blank).
    pub results: Vec<Hit>,
    /// The selected result's index.
    pub selected: usize,
    /// The page shown (its slug).
    pub page: &'static str,
    /// The heading shown (`""`: the page's top).
    pub anchor: String,
}

impl Default for ManualModel {
    fn default() -> Self {
        Self::new()
    }
}

impl ManualModel {
    /// The contents page, no search.
    pub fn new() -> Self {
        ManualModel {
            query: String::new(),
            results: Vec::new(),
            selected: 0,
            page: "index",
            anchor: String::new(),
        }
    }

    /// The field holds `q`: searches again, the first result selected.
    pub fn set_query(&mut self, q: &str) {
        self.query = q.to_owned();
        self.results = manual::search(q, RESULTS);
        self.selected = 0;
    }

    /// Moves the selection by `delta`, kept to the results.
    pub fn move_selection(&mut self, delta: i32) {
        let last = self.results.len().saturating_sub(1) as i64;
        self.selected = (self.selected as i64 + i64::from(delta)).clamp(0, last) as usize;
    }

    /// Opens the selected result's section; false with no result.
    pub fn open_selected(&mut self) -> bool {
        let Some(hit) = self.results.get(self.selected) else {
            return false;
        };
        self.page = hit.page;
        self.anchor = hit.anchor.to_owned();
        true
    }

    /// Opens `page` at section `anchor` (`""`: its top); refuses a page or
    /// section the manual does not have, showing what it showed.
    pub fn open(&mut self, page: &str, anchor: &str) -> Result<(), String> {
        let p = manual::page(page).ok_or_else(|| format!("no manual page \"{page}\""))?;
        let heading = |b: &Block| matches!(b, Block::Heading { anchor: a, .. } if a == anchor);
        let has = p.sections.iter().any(|s| s.blocks.iter().any(heading));
        if !anchor.is_empty() && !has {
            return Err(format!("no section \"{anchor}\" in \"{page}\""));
        }
        self.page = p.slug;
        self.anchor = anchor.to_owned();
        Ok(())
    }
}
