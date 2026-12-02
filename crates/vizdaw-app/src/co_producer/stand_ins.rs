//! Settings › Co-Producer's "Notes and copies kept for N unsaved songs"
//! (Swift `StandInFolders.swift`): the stand-in folders
//! `<support>/Co-Producer/Untitled/<id>/` of songs that were never saved.
//! A song open right now is never listed and never deleted. The confirm is
//! the composer's own click; nothing the control channel does reaches it.

use std::collections::HashSet;
use std::path::PathBuf;

use vizdaw_ffi::VizError;
use vizdaw_ffi::stand_ins::StandIn;

use crate::alerts::error_message;

type ListFn = Box<dyn Fn() -> Result<Vec<StandIn>, VizError>>;
type DeleteFn = Box<dyn Fn(Vec<String>) -> Result<u32, VizError>>;
type OpenIdsFn = Box<dyn Fn() -> Result<Vec<String>, VizError>>;

/// The stand-in folders of songs never saved.
pub struct StandInFolders {
    /// The core's list; tests give their own.
    pub list: ListFn,
    /// The core's delete (with the open songs' IDs); tests give their own.
    pub delete: DeleteFn,
    open_ids: OpenIdsFn,
    support_dir: PathBuf,
    rows: Vec<StandIn>,
    /// Delete... was clicked and the confirm shows.
    pub confirming: bool,
    problem: Option<String>,
}

impl StandInFolders {
    /// The folders under `support_dir`; `open_ids` answers the project IDs
    /// of the songs open right now.
    pub fn new(support_dir: PathBuf, open_ids: OpenIdsFn) -> Self {
        Self {
            list: Box::new(vizdaw_ffi::stand_ins::list_stand_ins),
            delete: Box::new(vizdaw_ffi::stand_ins::delete_stand_ins),
            open_ids,
            support_dir,
            rows: Vec::new(),
            confirming: false,
            problem: None,
        }
    }

    /// The folder Show in Finder opens.
    pub fn folder(&self) -> PathBuf {
        self.support_dir.join("Co-Producer").join("Untitled")
    }

    /// What Settings lists: the stand-ins of no open song.
    pub fn rows(&self) -> &[StandIn] {
        &self.rows
    }

    /// "Could ...", after a failure.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Reads the folders again.
    pub fn refresh(&mut self) {
        let read = (self.open_ids)().and_then(|open| {
            let open: HashSet<String> = open.into_iter().collect();
            (self.list)().map(|rows| {
                rows.into_iter()
                    .filter(|r| !open.contains(&r.id))
                    .collect::<Vec<_>>()
            })
        });
        match read {
            Ok(rows) => {
                self.rows = rows;
                self.problem = None;
            }
            Err(e) => {
                self.rows = Vec::new();
                self.problem = Some(format!(
                    "Could not read the notes and copies of unsaved songs: {}",
                    error_message(&e)
                ));
            }
        }
    }

    fn songs(n: usize) -> String {
        if n == 1 {
            "1 unsaved song".into()
        } else {
            format!("{n} unsaved songs")
        }
    }

    /// "Notes and copies kept for N unsaved songs (X MB)"; None, so the
    /// line is hidden, when there are none.
    pub fn line(&self) -> Option<String> {
        if self.rows.is_empty() {
            return None;
        }
        let bytes = self
            .rows
            .iter()
            .fold(0u64, |t, r| t.saturating_add(r.bytes));
        Some(format!(
            "Notes and copies kept for {} ({})",
            Self::songs(self.rows.len()),
            byte_count_file(bytes)
        ))
    }

    /// The confirm's question.
    pub fn confirm_message(&self) -> String {
        let n = self.rows.len();
        let which = if n == 1 {
            "song that was"
        } else {
            "songs that were"
        };
        format!("Delete the notes and copies Co-Producer kept for {n} {which} never saved?")
    }

    /// Delete: the open songs' folders stay.
    pub fn delete_all(&mut self) {
        self.confirming = false;
        // If an open song's ID cannot be read, nothing is deleted.
        let open = match (self.open_ids)() {
            Ok(o) => o,
            Err(_) => {
                self.refresh();
                self.problem =
                    Some("Couldn't check which songs are open, so nothing was deleted.".into());
                return;
            }
        };
        let failure = (self.delete)(open).err().map(|e| {
            format!(
                "Could not delete the notes and copies: {}",
                error_message(&e)
            )
        });
        self.refresh();
        if failure.is_some() {
            self.problem = failure;
        }
    }
}

/// Foundation's `ByteCountFormatter` in the file style (decimal units):
/// "Zero KB", "1 byte", "9 bytes", "12 KB", "1.5 MB", "1.23 GB". Kilobytes
/// show no decimals; larger units show two below 10 and one from 10 up,
/// without trailing zeros.
pub fn byte_count_file(bytes: u64) -> String {
    match bytes {
        0 => return "Zero KB".into(),
        1 => return "1 byte".into(),
        2..=999 => return format!("{bytes} bytes"),
        _ => {}
    }
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    loop {
        let text = if unit == 0 {
            format!("{value:.0}")
        } else {
            let places = if value < 10.0 { 2 } else { 1 };
            let t = format!("{value:.places$}");
            if t.contains('.') {
                t.trim_end_matches('0').trim_end_matches('.').to_owned()
            } else {
                t
            }
        };
        // 999.9 KB rounds up to 1000: it is the next unit's 1.
        if text.parse::<f64>().is_ok_and(|v| v >= 1000.0) && unit + 1 < UNITS.len() {
            value /= 1000.0;
            unit += 1;
            continue;
        }
        return format!("{text} {}", UNITS[unit]);
    }
}
