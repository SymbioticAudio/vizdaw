//! The bars above a document's editors (Swift `ProjectBanner`,
//! `ProjectBanners`): running jobs, media in another format, a device at
//! another rate, disk underruns and a finished job's problems. The model
//! gives each bar's text and button; the UI draws them.

use std::sync::atomic::{AtomicBool, Ordering};

use vizdaw_ffi::JobKindRow;
use vizdaw_ffi::snapshot::TransportState;

use crate::document::DocumentModel;

/// The transport fault of a stream that read audio too late.
pub const UNDERRUN: &str = "stream-underrun";

/// One bar, top first.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectBanner {
    /// A job running, with its progress (0–1).
    Job {
        id: u64,
        kind: JobKindRow,
        progress: f32,
        /// [`DocumentModel::running_job_text`].
        text: String,
    },
    /// Plug-ins loading: the `at`th of `total` now. It has no button.
    Plugins { at: u32, total: u32 },
    /// Media not in the project format: Convert.
    Mismatched { count: u32, label: String },
    /// The device would not switch to the project rate: regions are muted.
    RateMismatch { device: f64, project: u32 },
    /// Audio was not read from disk in time.
    DiskTooSlow,
    /// Files a finished job could not handle.
    Problems(Vec<String>),
}

/// What a bar's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerAction {
    CancelJob(u64),
    Convert,
    ChangeRateToDevice,
    DismissDiskWarning,
    DismissProblems,
}

/// `44 kHz`-style rate text: whole kHz bare, else one decimal.
pub fn khz(hz: f64) -> String {
    let k = hz / 1000.0;
    if k.round() == k {
        format!("{} kHz", k as i64)
    } else {
        format!("{k:.1} kHz")
    }
}

impl ProjectBanner {
    /// The bar's text (a job's is also its progress bar's label; the
    /// problems' lines are joined by newlines, shown at most 3 lines).
    pub fn text(&self) -> String {
        match self {
            Self::Job { text, .. } => text.clone(),
            Self::Plugins { at, total } => format!("Loading plug-ins, {at} of {total}\u{2026}"),
            Self::Mismatched { count, label } => format!(
                "{count} media file{} not in the project format ({label}) and stay silent.",
                if *count == 1 { " is" } else { "s are" }
            ),
            Self::RateMismatch { device, project } => format!(
                "The audio device runs at {}; this project is {}. Audio regions are muted.",
                khz(*device),
                khz(f64::from(*project))
            ),
            Self::DiskTooSlow => "Disk too slow: some audio played as silence.".into(),
            Self::Problems(lines) => lines.join("\n"),
        }
    }

    /// The button's title, for a bar with one.
    pub fn button(&self) -> Option<String> {
        Some(match self {
            Self::Plugins { .. } => return None,
            Self::Job { .. } => "Cancel".into(),
            Self::Mismatched { count, .. } => {
                format!("Convert {count} File{}", if *count == 1 { "" } else { "s" })
            }
            Self::RateMismatch { device, .. } => {
                format!("Change Project Rate to {}", khz(*device))
            }
            Self::DiskTooSlow | Self::Problems(_) => "Dismiss".into(),
        })
    }

    /// A held merge holds this button back (Convert, the rate change:
    /// the core refuses a format job beside it; Swift
    /// `ProjectBanners`, help `MergeModel.heldHelp`).
    pub fn waits_for_merge(&self) -> bool {
        matches!(self, Self::Mismatched { .. } | Self::RateMismatch { .. })
    }

    /// What the button does, for a bar with one.
    pub fn action(&self) -> Option<BannerAction> {
        Some(match self {
            Self::Plugins { .. } => return None,
            Self::Job { id, .. } => BannerAction::CancelJob(*id),
            Self::Mismatched { .. } => BannerAction::Convert,
            Self::RateMismatch { .. } => BannerAction::ChangeRateToDevice,
            Self::DiskTooSlow => BannerAction::DismissDiskWarning,
            Self::Problems(_) => BannerAction::DismissProblems,
        })
    }
}

/// A transport read: the disk warning shows again at the next underrun
/// once a read has none (Swift `poll`).
pub(crate) fn note_transport(dismissed: &AtomicBool, t: &TransportState) {
    if !t.faults.iter().any(|f| f == UNDERRUN) {
        dismissed.store(false, Ordering::Relaxed);
    }
}

impl DocumentModel {
    /// What the bars above the editors show, top first.
    pub fn banners(&self) -> Vec<ProjectBanner> {
        let mut out: Vec<ProjectBanner> = self
            .jobs
            .iter()
            .map(|j| ProjectBanner::Job {
                id: j.id,
                kind: j.kind,
                progress: j.progress,
                text: self.running_job_text(j),
            })
            .collect();
        out.extend(
            self.plugin_loading
                .shown()
                .map(|(at, total)| ProjectBanner::Plugins { at, total }),
        );
        if let Some(i) = &self.project_info {
            if i.rate_mismatch {
                out.push(ProjectBanner::RateMismatch {
                    device: i.device_rate,
                    project: i.format.sample_rate,
                });
            }
            let converting = self
                .jobs
                .iter()
                .any(|j| matches!(j.kind, JobKindRow::Convert | JobKindRow::Format));
            if i.mismatched > 0 && !converting {
                out.push(ProjectBanner::Mismatched {
                    count: i.mismatched,
                    label: vizdaw_ffi::format_label(i.format),
                });
            }
        }
        let underrun = self.last_transport().faults.iter().any(|f| f == UNDERRUN);
        if underrun && !self.disk_warning_dismissed.load(Ordering::Relaxed) {
            out.push(ProjectBanner::DiskTooSlow);
        }
        if !self.job_problems.is_empty() {
            out.push(ProjectBanner::Problems(self.job_problems.clone()));
        }
        out
    }

    /// Whether bar `b`'s button is enabled: Convert and the rate change
    /// are off while a merge is held.
    pub fn banner_enabled(&self, b: &ProjectBanner) -> bool {
        !(self.merge_held && b.waits_for_merge())
    }

    /// Bar `b`'s button help: [`crate::merge::HELD_HELP`] while it waits
    /// for a held merge.
    pub fn banner_help(&self, b: &ProjectBanner) -> Option<&'static str> {
        (!self.banner_enabled(b)).then_some(crate::merge::HELD_HELP)
    }

    /// Runs a bar's button (Convert and the rate change do nothing while
    /// a merge is held).
    pub fn run_banner(&mut self, action: BannerAction) {
        if self.merge_held
            && matches!(
                action,
                BannerAction::Convert | BannerAction::ChangeRateToDevice
            )
        {
            return;
        }
        match action {
            BannerAction::CancelJob(id) => self.cancel_job(id),
            BannerAction::Convert => self.convert_media(),
            BannerAction::ChangeRateToDevice => self.change_rate_to_device(),
            BannerAction::DismissDiskWarning => self.dismiss_disk_warning(),
            BannerAction::DismissProblems => self.dismiss_problems(),
        }
    }

    pub fn dismiss_disk_warning(&mut self) {
        self.disk_warning_dismissed.store(true, Ordering::Relaxed);
    }

    pub fn dismiss_problems(&mut self) {
        self.job_problems.clear();
    }
}
