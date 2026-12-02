//! Settings › Co-Producer › Count where my time goes (Swift
//! `CoProducerMetrics.swift`, `MetricsCategory.swift`): off unless the
//! composer turned it on, a preference of this computer, and independent of
//! the Co-Producer switch. While off no recorder exists and
//! `<support>/Metrics` is neither made nor written.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use vizdaw_ffi::VizError;
use vizdaw_ffi::metrics::{
    MetricsCategoryRow, MetricsClockRow, MetricsOverviewRow, MetricsRecorder, MetricsSongRow,
    MetricsSummaryRow, metrics_delete_all, metrics_overview, metrics_summary,
};

use crate::alerts::error_message;
use crate::interchange_commands::{local_offset, merge_date};
use crate::prefs::Prefs;

/// Input older than this, with nothing playing, is idle.
pub const IDLE_SECONDS: f64 = 90.0;

/// The time recorder as the app uses it; tests pass a fake that writes
/// nothing. The core's recorder is shared, so every call takes `&self`.
pub trait MetricsRecording {
    fn problem(&self) -> Option<String>;
    fn sample(
        &self,
        clock: MetricsClockRow,
        category: Option<MetricsCategoryRow>,
        song: Option<MetricsSongRow>,
    );
    fn note_undo(&self, clock: MetricsClockRow, song: Option<MetricsSongRow>);
    fn note_step(&self, clock: MetricsClockRow, song: Option<MetricsSongRow>, label: String);
    fn note_menu(&self, clock: MetricsClockRow, duration_ms: u64, chosen: Option<String>);
    fn flush(&self) -> Result<(), VizError>;
    fn close(&self) -> Result<(), VizError>;
    fn clear(&self);
    /// Delete All Time Records with counting on: clears and deletes
    /// `<support>/Metrics` under the recorder's own lock.
    fn clear_and_delete_all(&self) -> Result<(), VizError>;
}

impl MetricsRecording for MetricsRecorder {
    fn problem(&self) -> Option<String> {
        MetricsRecorder::problem(self)
    }
    fn sample(
        &self,
        clock: MetricsClockRow,
        category: Option<MetricsCategoryRow>,
        song: Option<MetricsSongRow>,
    ) {
        MetricsRecorder::sample(self, clock, category, song)
    }
    fn note_undo(&self, clock: MetricsClockRow, song: Option<MetricsSongRow>) {
        MetricsRecorder::note_undo(self, clock, song)
    }
    fn note_step(&self, clock: MetricsClockRow, song: Option<MetricsSongRow>, label: String) {
        MetricsRecorder::note_step(self, clock, song, label)
    }
    fn note_menu(&self, clock: MetricsClockRow, duration_ms: u64, chosen: Option<String>) {
        MetricsRecorder::note_menu(self, clock, duration_ms, chosen)
    }
    fn flush(&self) -> Result<(), VizError> {
        MetricsRecorder::flush(self)
    }
    fn close(&self) -> Result<(), VizError> {
        MetricsRecorder::close(self)
    }
    fn clear(&self) {
        MetricsRecorder::clear(self)
    }
    fn clear_and_delete_all(&self) -> Result<(), VizError> {
        MetricsRecorder::clear_and_delete_all(self)
    }
}

/// Opens the core's recorder in `support`.
pub fn open_live(
    support: &Path,
    block_ms: u64,
    sample_ms: u64,
) -> Result<Arc<dyn MetricsRecording>, VizError> {
    let r = MetricsRecorder::open(support.display().to_string(), block_ms, sample_ms)?;
    Ok(r)
}

/// The window a sample sees in front (Swift `WindowKindRow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsWindow {
    Document,
    Editor,
    Mixer,
    Plugin,
    MediaPool,
    ModifyPanel,
    Settings,
    PluginManager,
    Other,
}

/// What a time sample sees: only whether anything records or plays, how
/// long ago the last input was, and which window, editor and tool are in
/// use. Nothing of the song itself.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsContext {
    /// Any open document is recording.
    pub recording: bool,
    /// The window's document is playing.
    pub playing: bool,
    /// VizDAW is the active app.
    pub app_active: bool,
    /// Seconds since the last key, mouse press or scroll; None when there
    /// has been none.
    pub seconds_since_input: Option<f64>,
    /// The key window's tag while the app is active, else the last one's.
    pub window: Option<MetricsWindow>,
    /// The detail editor is the piano roll or the drum grid.
    pub notes_editor: bool,
    /// The pencil is the tool.
    pub pencil: bool,
    /// Step entry is on.
    pub step_entry: bool,
}

/// The category a sample counts under; None is idle, which is not counted.
pub fn classify(c: &MetricsContext) -> Option<MetricsCategoryRow> {
    use MetricsCategoryRow as Cat;
    if c.recording {
        return Some(Cat::Recording);
    }
    let recent = c.app_active && c.seconds_since_input.is_some_and(|s| s <= IDLE_SECONDS);
    if !(c.playing || recent) {
        return None;
    }
    Some(match c.window {
        Some(MetricsWindow::Mixer | MetricsWindow::Plugin) => Cat::Mixing,
        Some(MetricsWindow::Document | MetricsWindow::Editor) => {
            if c.notes_editor && (c.pencil || c.step_entry) {
                Cat::Composing
            } else {
                Cat::Editing
            }
        }
        Some(MetricsWindow::MediaPool | MetricsWindow::ModifyPanel) => Cat::Editing,
        Some(MetricsWindow::Settings | MetricsWindow::PluginManager | MetricsWindow::Other)
        | None => Cat::Other,
    })
}

type MakePrivate = Box<dyn Fn(&Path) -> Option<String>>;
type Open = Box<dyn Fn(&Path, u64, u64) -> Result<Arc<dyn MetricsRecording>, VizError>>;

/// The switch, the recorder while counting, and the overview line.
pub struct CoProducerMetrics {
    support_dir: PathBuf,
    env: HashMap<String, String>,
    make_private: MakePrivate,
    open: Open,
    /// The clock, in unix milliseconds; "today" in a read comes from it.
    pub now: Box<dyn Fn() -> u64>,
    on: bool,
    problem: Option<String>,
    overview: Option<MetricsOverviewRow>,
    /// Delete All Time Records asks first (the composer's click only).
    pub confirming_delete: bool,
    recorder: Option<Arc<dyn MetricsRecording>>,
}

impl CoProducerMetrics {
    /// The preference's key.
    pub const KEY: &'static str = "coProducerMetrics";
    pub const LABEL: &'static str = "Count where my time goes";
    pub const CAPTION: &'static str = "Counts, on this computer only, how long you spend composing, recording, editing and mixing, per song and across all songs, in minute blocks. It also notes bursts of undos, tasks repeated many times and long hunts through the menus. It never records your notes, MIDI or any file name but the song's own. Your assistant sees it only when you ask through Co-Producer, and never brings it up by itself. Counting works even when Co-Producer is off.";
    /// A block's length.
    pub const BLOCK_MS: u64 = vizdaw_ffi::metrics::BLOCK_MS;
    /// The sample interval.
    pub const SAMPLE_MS: u64 = vizdaw_ffi::metrics::SAMPLE_MS;

    /// Reads the switch and, when it is on, opens the recorder at once. A
    /// stored `true` that cannot start is stored `false`, so this takes
    /// the store mutably. `make_private` is the support folder check (None:
    /// fine).
    pub fn new(
        prefs: &mut Prefs,
        support_dir: PathBuf,
        env: HashMap<String, String>,
        make_private: MakePrivate,
        open: Open,
    ) -> Self {
        let mut m = Self {
            support_dir,
            env,
            make_private,
            open,
            now: Box::new(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64)
            }),
            on: false,
            problem: None,
            overview: None,
            confirming_delete: false,
            recorder: None,
        };
        if prefs.raw(Self::KEY) == Some(&Value::Bool(true)) {
            m.turn_on(prefs);
        }
        m.refresh_overview();
        m
    }

    /// Counting.
    pub fn on(&self) -> bool {
        self.on
    }

    /// "Time counting could not start: <why>", a failed delete, or the
    /// recorder's own problem (a damaged file set aside).
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// What Settings shows; None when there are no records.
    pub fn overview(&self) -> Option<&MetricsOverviewRow> {
        self.overview.as_ref()
    }

    /// Replaces the overview (what a refresh would read).
    pub fn set_overview(&mut self, row: Option<MetricsOverviewRow>) {
        self.overview = row;
    }

    /// The open recorder, while counting.
    pub fn recorder(&self) -> Option<Arc<dyn MetricsRecording>> {
        self.recorder.clone()
    }

    /// The support folder `Metrics/` lives in.
    pub fn support_dir(&self) -> &Path {
        &self.support_dir
    }

    /// The switch: kept, then opened or closed.
    pub fn set_on(&mut self, want: bool, prefs: &mut Prefs) {
        if want {
            if self.on {
                return;
            }
            self.turn_on(prefs);
        } else {
            self.problem = None;
            self.close_recorder();
            let _ = prefs.set_raw(Self::KEY, Value::Bool(false));
        }
        self.refresh_overview();
    }

    /// Delete All Time Records: with counting on, the recorder clears and
    /// deletes under its own lock and counting goes on into a fresh file;
    /// with it off, the folder goes. False when the delete failed, and
    /// `problem` says why.
    pub fn delete_all(&mut self) -> bool {
        self.confirming_delete = false;
        let result = match &self.recorder {
            Some(r) => r.clear_and_delete_all(),
            None => metrics_delete_all(self.support_dir.display().to_string()),
        };
        let ok = match result {
            Ok(()) => {
                self.problem = self.recorder.as_ref().and_then(|r| r.problem());
                true
            }
            Err(e) => {
                self.problem = Some(error_message(&e));
                false
            }
        };
        self.refresh_overview();
        ok
    }

    /// The app quits: pending counts are written, the open block dropped;
    /// the setting is kept.
    pub fn quit(&mut self) {
        self.close_recorder();
    }

    /// Reads the overview from disk; None when there are no records or
    /// they cannot be read.
    pub fn refresh_overview(&mut self) {
        self.overview = metrics_overview(self.support_dir.display().to_string())
            .ok()
            .filter(|row| row.songs > 0);
    }

    /// "Time records: N songs since D, X in all." or "No time records."
    pub fn overview_line(&self) -> String {
        let Some(o) = &self.overview else {
            return "No time records.".into();
        };
        let songs = if o.songs == 1 {
            "1 song".to_owned()
        } else {
            format!("{} songs", o.songs)
        };
        format!(
            "Time records: {songs} since {}, {} in all.",
            o.since.as_deref().unwrap_or("?"),
            Self::duration(o.total_seconds)
        )
    }

    /// "<h> h <m> min", "<m> min", or "under a minute".
    pub fn duration(seconds: u64) -> String {
        let minutes = seconds / 60;
        if minutes == 0 {
            "under a minute".into()
        } else if minutes < 60 {
            format!("{minutes} min")
        } else {
            format!("{} h {} min", minutes / 60, minutes % 60)
        }
    }

    /// The block and sample lengths; the end-to-end test's fast ones only
    /// when `VIZDAW_METRICS_FAST` is "1" and `VIZDAW_SUPPORT_DIR` is set.
    pub fn timing(env: &HashMap<String, String>) -> (u64, u64) {
        if env.get("VIZDAW_METRICS_FAST").map(String::as_str) == Some("1")
            && env.contains_key("VIZDAW_SUPPORT_DIR")
        {
            (2_000, 200)
        } else {
            (Self::BLOCK_MS, Self::SAMPLE_MS)
        }
    }

    /// The recorder's clock at `unix_ms`: wall-clock milliseconds, so a
    /// sleep shows as a gap, and the local day "yyyy-MM-dd".
    pub fn clock(unix_ms: u64) -> MetricsClockRow {
        let secs = (unix_ms / 1000) as i64;
        MetricsClockRow {
            ms: unix_ms,
            day: merge_date(secs, local_offset(secs)),
        }
    }

    /// `co_producer.metrics`: flushed first when counting, then `days`
    /// days ending today, with `song_id`'s song as "this song".
    pub fn read(
        &self,
        days: Option<u32>,
        song_id: Option<String>,
    ) -> Result<(bool, MetricsSummaryRow), VizError> {
        // A failed flush still answers what is on disk.
        if let Some(r) = &self.recorder {
            let _ = r.flush();
        }
        let today = Self::clock((self.now)()).day;
        let row = metrics_summary(self.support_dir.display().to_string(), today, days, song_id)?;
        Ok((self.on, row))
    }

    fn fail(&mut self, prefs: &mut Prefs, why: &str) {
        self.problem = Some(format!("Time counting could not start: {why}"));
        self.on = false;
        self.recorder = None;
        let _ = prefs.set_raw(Self::KEY, Value::Bool(false));
    }

    fn turn_on(&mut self, prefs: &mut Prefs) {
        if let Some(why) = (self.make_private)(&self.support_dir) {
            return self.fail(prefs, &why);
        }
        let (block, sample) = Self::timing(&self.env);
        match (self.open)(&self.support_dir, block, sample) {
            Ok(r) => {
                self.problem = r.problem();
                self.recorder = Some(r);
                self.on = true;
                let _ = prefs.set_raw(Self::KEY, Value::Bool(true));
            }
            Err(e) => self.fail(prefs, &error_message(&e)),
        }
    }

    /// Writes pending counts and drops the open block; nothing is sampled
    /// from then on.
    fn close_recorder(&mut self) {
        if let Some(r) = self.recorder.take()
            && let Err(e) = r.close()
        {
            self.problem = Some(error_message(&e));
        }
        self.on = false;
    }
}
