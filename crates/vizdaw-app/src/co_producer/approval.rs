//! VizDAW's own approval (slice 10l Task 4; Swift
//! `M/CoProducerApproval.swift` and `M/CoProducerCommands.swift:616-809`;
//! plan 8b Ruling 11, spec §6.8): an apply whose preview needs the
//! composer's yes runs only after a real Allow on VizDAW's sheet, or with
//! a standing approval for the caller. The app layer decides; the GPUI
//! layer shows the sheet and runs the stretch.
//!
//! A wait lives in [`CoProducer::waiting`], one per document. A refused
//! wait stays there with its `outcome` set (always `NOT_ALLOWED`) until
//! the channel answers its caller; it no longer asks, and a new apply on
//! that document replaces it. An allowed wait is taken out by
//! [`Respond::Apply`], and the caller runs it.

use std::path::Path;
use std::time::Duration;

use core_control::co_producer::always_asks;
use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use serde_json::Value;
use vizdaw_ffi::co_producer::{ChangeItemRow, CoProducerApproval, PlannedRow};
use vizdaw_ffi::control::{ControlResult, PeerRow, result_json};

use super::CoProducer;
use super::clients::{ClientIdentity, StandingApproval, standing_approval_for};
use super::commands::ANSWER_HOOK;
use crate::document::DocumentModel;
use crate::store::{DocId, DocumentStore};

/// The answer a refused or expired wait gives its caller (`:651`).
pub const NOT_ALLOWED: &str = "The composer did not allow this in VizDAW.";
/// An apply while the document's sheet is open (`:652`).
pub const ASKING_ALREADY: &str = "VizDAW is already asking the composer about another change.";
/// An answer with no sheet open (`:653`).
pub const NO_APPROVAL_WAITING: &str = "No Co-Producer approval is waiting.";
/// Always allow for an unverified caller before its warning (`:654`).
pub const CONFIRM_FIRST: &str =
    "Confirm the warning first: VizDAW can't check which program this is.";
/// Always allow for a caller VizDAW cannot name (`:655`).
pub const CANNOT_NAME: &str = "Always allow needs a program VizDAW can name.";

/// Space and Return, the keys that press a focused button
/// (`CoProducerApproval.swift:77`).
pub const PRESS_KEYS: [u16; 2] = [49, 36];
/// How old the press's event may be, in seconds: an accessibility action
/// can run while an older click is still the current event (`:81`).
pub const MAX_PRESS_AGE: f64 = 3.0;

/// The composer's answer on the sheet (`:9-12`). `always`: the Always
/// allow box was ticked; `confirmed`: Always Allow Anyway on the warning an
/// unverified caller gets first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Allow { always: bool, confirmed: bool },
    Deny,
}

/// What VizDAW asks the composer about (`:15-29`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingApproval {
    pub doc: DocId,
    pub identity: ClientIdentity,
    /// What the caller calls itself (`client`): shown, never trusted.
    pub label: Option<String>,
    /// The preview's items.
    pub items: Vec<ChangeItemRow>,
}

/// The kind of event that pressed a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressKind {
    LeftMouseUp,
    KeyDown,
    KeyUp,
    /// Any other event.
    Other,
}

/// What the press check reads about the event that pressed Allow
/// (`:49-73`): described, so the decision is a pure function.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PressFacts {
    /// The event's kind; None when there is no event (an accessibility
    /// press).
    pub kind: Option<PressKind>,
    /// A key event's key code.
    pub key_code: Option<u16>,
    /// The event's window is the sheet's own.
    pub in_sheet_window: bool,
    /// The process that posted the event; 0 for the window server's input,
    /// -1 when the event has no source.
    pub source_pid: i64,
    pub own_pid: i64,
    /// Seconds since the event happened.
    pub age: f64,
}

/// Whether the event that pressed Allow is the composer's own (`:91-99`):
/// a left-mouse-up, or a key-down or key-up of Space or Return, in the
/// sheet's own window, from the window server's input (pid 0) or VizDAW
/// itself, and fresh. No event, another process's event, another window's
/// or another key is refused. It fails closed. A backstop only: a program
/// allowed to drive the computer can still press it.
pub fn is_real_press(p: &PressFacts) -> bool {
    let Some(kind) = p.kind else {
        return false;
    };
    if !p.in_sheet_window || !(p.age >= 0.0 && p.age < MAX_PRESS_AGE) {
        return false;
    }
    if !(p.source_pid == 0 || p.source_pid == p.own_pid) {
        return false;
    }
    match kind {
        PressKind::LeftMouseUp => true,
        PressKind::KeyDown | PressKind::KeyUp => {
            p.key_code.is_some_and(|k| PRESS_KEYS.contains(&k))
        }
        PressKind::Other => false,
    }
}

/// The sheet's two steps: the question, then the warning an unverified
/// caller's Always allow shows first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalStep {
    Ask,
    Warning,
}

/// VizDAW's approval sheet (`:117-247`): its text, the Always allow box,
/// and the warning step. Its presses answer with an [`ApprovalAnswer`] for
/// [`respond`], or nothing when the press only changed the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalSheetModel {
    pub pending: PendingApproval,
    /// The song's name.
    pub song: String,
    step: ApprovalStep,
    /// The Always allow box; unticked at first.
    pub always: bool,
    /// Shown after a press the check refused, until the next step.
    refused_press: Option<String>,
    /// The token of the apply this sheet asks about: its answers carry
    /// it ([`respond_to`]), so a press on a sheet whose wait was replaced
    /// answers nothing.
    token: String,
}

impl ApprovalSheetModel {
    /// The sheet's title (`:146`).
    pub const TITLE: &'static str = "Allow Co-Producer to Change Your Song?";
    /// The line for a caller with no Always allow (`:149`).
    pub const UNKNOWN_LINE: &'static str =
        "VizDAW cannot confirm which app is asking, so it asks every time.";
    /// After a press the check refused (`:134`).
    pub const REFUSED_LINE: &'static str =
        "That press didn't come from your mouse or keyboard. Click Allow yourself.";
    /// The most item lines the sheet lists (`:138`).
    pub const MAX_LINES: usize = 40;

    /// The sheet for `pending` on the song `song`, asking about the
    /// apply of `token`, on its first step.
    pub fn new(pending: PendingApproval, song: String, token: String) -> Self {
        Self {
            pending,
            song,
            step: ApprovalStep::Ask,
            always: false,
            refused_press: None,
            token,
        }
    }

    /// The token of the apply this sheet asks about.
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn step(&self) -> ApprovalStep {
        self.step
    }

    pub fn refused_press(&self) -> Option<&str> {
        self.refused_press.as_deref()
    }

    /// The warning an unverified caller's Always allow shows (`:147-148`;
    /// off macOS, "a terminal").
    pub fn warning(&self) -> &'static str {
        if cfg!(target_os = "macos") {
            "VizDAW can't check which program this is. Any program you run from Terminal could use this approval."
        } else {
            "VizDAW can't check which program this is. Any program you run from a terminal could use this approval."
        }
    }

    /// The asking app as the sheet names it.
    pub fn app(&self) -> String {
        Self::app_name(&self.pending)
    }

    /// A known app's name, else the label, else the host path's last part
    /// shown clean (`:157-163`).
    pub fn app_name(p: &PendingApproval) -> String {
        match &p.identity {
            ClientIdentity::Known { name, .. } => name.clone(),
            ClientIdentity::Unverified { path, label, .. } => label.clone().unwrap_or_else(|| {
                let last = Path::new(path)
                    .file_name()
                    .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                Self::shown(&last)
            }),
            ClientIdentity::Unknown => p
                .label
                .clone()
                .unwrap_or_else(|| "An app VizDAW cannot identify".into()),
        }
    }

    /// "<App> asks…", or the unidentified sentence for anyone else
    /// (`:166-172`).
    pub fn message(&self) -> String {
        if let ClientIdentity::Known { name, .. } = &self.pending.identity {
            return format!("{name} asks to make these changes to \"{}\":", self.song);
        }
        let calls = self
            .pending
            .label
            .as_ref()
            .map(|l| format!(" (it calls itself \"{l}\")"))
            .unwrap_or_default();
        format!(
            "An app VizDAW cannot identify{calls} asks to make these changes to \"{}\":",
            self.song
        )
    }

    /// The preview's items, at most 40, then "and N more" (`:175-179`).
    pub fn lines(&self) -> Vec<String> {
        let all: Vec<String> = self.pending.items.iter().map(ChangeItemRow::line).collect();
        if all.len() <= Self::MAX_LINES {
            return all;
        }
        let more = all.len() - Self::MAX_LINES;
        let mut lines: Vec<String> = all.into_iter().take(Self::MAX_LINES).collect();
        lines.push(format!("and {more} more"));
        lines
    }

    /// Whether the sheet offers Always allow: only for a caller with a key.
    pub fn offers_always(&self) -> bool {
        self.pending.identity.key().is_some()
    }

    /// Whether VizDAW verified the caller.
    pub fn verifies(&self) -> bool {
        matches!(self.pending.identity, ClientIdentity::Known { .. })
    }

    pub fn always_label(&self) -> String {
        format!("Always allow {}", self.app())
    }

    pub fn always_line(&self) -> String {
        format!(
            "Anything {} runs can then change your songs without VizDAW asking. You can stop this in Settings › Co-Producer.",
            self.app()
        )
    }

    /// Text a host path or a stored name becomes on screen (`:195-206`).
    pub fn shown(text: &str) -> String {
        super::clients::shown(text)
    }

    /// Allow, if `real_press`; else the refusal line and no answer. With
    /// the box ticked for an unverified caller it shows the warning first
    /// (`:210-223`).
    pub fn allow(&mut self, real_press: bool) -> Option<ApprovalAnswer> {
        if self.step != ApprovalStep::Ask {
            return None;
        }
        if !real_press {
            self.refused_press = Some(Self::REFUSED_LINE.into());
            return None;
        }
        self.refused_press = None;
        let always = self.offers_always() && self.always;
        if always && !self.verifies() {
            self.step = ApprovalStep::Warning;
            return None;
        }
        Some(ApprovalAnswer::Allow {
            always,
            confirmed: false,
        })
    }

    /// Don't Allow (the default button and Esc).
    pub fn deny(&self) -> ApprovalAnswer {
        ApprovalAnswer::Deny
    }

    /// The warning's Cancel (its default and Esc): back to the sheet, the
    /// box unticked, nothing saved.
    pub fn cancel_warning(&mut self) {
        self.step = ApprovalStep::Ask;
        self.always = false;
        self.refused_press = None;
    }

    /// The warning's Always Allow Anyway, if `real_press`; else the
    /// refusal line (`:238-246`).
    pub fn allow_anyway(&mut self, real_press: bool) -> Option<ApprovalAnswer> {
        if self.step != ApprovalStep::Warning {
            return None;
        }
        if !real_press {
            self.refused_press = Some(Self::REFUSED_LINE.into());
            return None;
        }
        self.refused_press = None;
        Some(ApprovalAnswer::Allow {
            always: true,
            confirmed: true,
        })
    }
}

/// One apply waiting for the composer on VizDAW's sheet (`:621-645`).
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalWait {
    /// The apply's call.
    pub token: String,
    pub plan: Vec<PlannedRow>,
    pub doc: DocId,
    pub stamp: String,
    pub pending: PendingApproval,
    /// The document's version when the sheet opened: a change is a no.
    pub version: u64,
    /// When the sheet opened, in unix milliseconds.
    pub started_ms: u64,
    /// How long it waits.
    pub wait: Duration,
    /// The call's answer, once the composer (or the clock) decided.
    pub outcome: Option<Result<Value, ControlError>>,
}

/// What `approve` decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approve {
    /// Run the stretch now with this approval.
    Run(CoProducerApproval),
    /// The sheet is open: the call waits for the composer.
    Wait,
}

/// The wait still asking on `doc`, if any (Swift `approvalWait(for:)`).
pub fn active_wait(co: &CoProducer, doc: DocId) -> Option<&ApprovalWait> {
    co.waiting.get(&doc).filter(|w| w.outcome.is_none())
}

/// Ruling 11's flow for an apply (`:677-703`): one sheet per document; a
/// bad token or a preview that needs no yes runs at once with no approval
/// (the session refuses or takes it); a standing approval for the caller
/// runs it as standing, unless the preview asks every time (it unlocks a
/// track, or changes a locked one) or a command does ([`always_asks`]);
/// otherwise the sheet opens and the call waits. It reads the preview again
/// and never takes the token.
#[allow(clippy::too_many_arguments)]
pub fn approve(
    co: &mut CoProducer,
    doc: &mut DocumentModel,
    doc_id: DocId,
    token: String,
    plan: Vec<PlannedRow>,
    stamp: String,
    client: Option<&str>,
    peer: Option<&PeerRow>,
) -> Result<Approve, ControlError> {
    if active_wait(co, doc_id).is_some() {
        return Err(ControlError::new(ErrorCode::Busy, ASKING_ALREADY));
    }
    let preview = match doc
        .session()
        .co_producer_pending(token.clone(), plan.clone())
    {
        Ok(p) if p.needs_yes => p,
        _ => return Ok(Approve::Run(CoProducerApproval::None)),
    };
    let identity = identify(co, peer, client);
    if !preview.always_asks
        && !plan.iter().any(|p| always_asks(&p.id))
        && identity.key().is_some()
        && standing_approval_for(&identity, &co.settings.approvals.load()).is_some()
    {
        return Ok(Approve::Run(CoProducerApproval::Standing));
    }
    let pending = PendingApproval {
        doc: doc_id,
        identity,
        label: client.map(str::to_owned),
        items: preview.items,
    };
    let wait = ApprovalWait {
        token: token.clone(),
        plan,
        doc: doc_id,
        stamp,
        pending: pending.clone(),
        version: doc.snapshot().version,
        started_ms: (co.now)(),
        wait: co.settings.approval_wait(),
        outcome: None,
    };
    co.waiting.insert(doc_id, wait);
    doc.co_producer_approval = Some(ApprovalSheetModel::new(
        pending,
        doc.snapshot().title.clone(),
        token,
    ));
    Ok(Approve::Wait)
}

/// The caller's identity, worked out once per connection and label
/// (`:706-713`).
pub fn identify(
    co: &mut CoProducer,
    peer: Option<&PeerRow>,
    client: Option<&str>,
) -> ClientIdentity {
    let Some(peer) = peer else {
        return ClientIdentity::Unknown;
    };
    let cache_key = format!("{}\n{}", peer.conn, client.unwrap_or(""));
    if let Some(id) = co.settings.identities.get(&cache_key) {
        return id.clone();
    }
    let id = ClientIdentity::decide(Some(peer), client, co.settings.facts.as_ref());
    co.settings.identities.insert(cache_key, id.clone());
    id
}

/// What became of an answer to the sheet. Short-lived, so `Apply` holds
/// the wait itself, as the plan names it.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Respond {
    /// Allowed: the wait, taken out, to run with
    /// `CoProducerApproval::Sheet`; the caller sets its outcome.
    Apply(ApprovalWait),
    /// Not taken; the sheet stays open.
    Refused(&'static str),
    /// Taken as a no: Don't Allow, or the document is gone. The wait's
    /// outcome is `NOT_ALLOWED`.
    Denied,
}

fn refused_outcome() -> Option<Result<Value, ControlError>> {
    Some(Err(ControlError::new(ErrorCode::Failed, NOT_ALLOWED)))
}

/// The composer's `answer` to `doc_id`'s sheet (`:717-753`). `doc` is the
/// document's model, None when it closed.
pub fn respond(
    co: &mut CoProducer,
    doc_id: DocId,
    answer: ApprovalAnswer,
    doc: Option<&mut DocumentModel>,
) -> Respond {
    let Some(w) = active_wait(co, doc_id) else {
        return Respond::Refused(NO_APPROVAL_WAITING);
    };
    let ApprovalAnswer::Allow { always, confirmed } = answer else {
        refuse(co, doc_id, doc);
        return Respond::Denied;
    };
    if always {
        let now = (co.now)() as f64 / 1000.0;
        let grant = match &w.pending.identity {
            ClientIdentity::Unknown => return Respond::Refused(CANNOT_NAME),
            ClientIdentity::Unverified { key, path, label } if confirmed => StandingApproval {
                key: format!("unverified:{key}"),
                verified: false,
                name: ApprovalSheetModel::app_name(&w.pending),
                team: None,
                identifier: None,
                path: Some(path.clone()),
                label: label.clone(),
                granted: now,
            },
            ClientIdentity::Unverified { .. } => {
                if let Some(sheet) = doc.and_then(|d| d.co_producer_approval.as_mut()) {
                    sheet.step = ApprovalStep::Warning;
                }
                return Respond::Refused(CONFIRM_FIRST);
            }
            ClientIdentity::Known {
                key,
                team,
                identifier,
                name,
            } => StandingApproval {
                key: format!("signed:{key}"),
                verified: true,
                name: name.clone(),
                team: Some(team.clone()),
                identifier: Some(identifier.clone()),
                path: None,
                label: None,
                granted: now,
            },
        };
        co.settings.grant(grant);
    }
    let Some(doc) = doc else {
        if let Some(w) = co.waiting.get_mut(&doc_id) {
            w.outcome = refused_outcome();
        }
        return Respond::Denied;
    };
    doc.co_producer_approval = None;
    match co.waiting.remove(&doc_id) {
        Some(w) => Respond::Apply(w),
        None => Respond::Refused(NO_APPROVAL_WAITING),
    }
}

/// The composer's `answer` on the sheet of the apply `token` (Swift's
/// `waiting[doc] === w` check, `:720`): a sheet whose wait was refused and
/// replaced by a new apply on the same document answers nothing, so a
/// press there never answers the new wait.
pub fn respond_to(
    co: &mut CoProducer,
    doc_id: DocId,
    token: &str,
    answer: ApprovalAnswer,
    doc: Option<&mut DocumentModel>,
) -> Respond {
    if active_wait(co, doc_id).is_none_or(|w| w.token != token) {
        return Respond::Refused(NO_APPROVAL_WAITING);
    }
    respond(co, doc_id, answer, doc)
}

/// `doc_id`'s wait is a no (`:758-767`): answered `NOT_ALLOWED`, its token
/// dropped, its sheet closed. Nothing when no wait asks there.
pub fn refuse(co: &mut CoProducer, doc_id: DocId, doc: Option<&mut DocumentModel>) {
    let Some(w) = co.waiting.get_mut(&doc_id).filter(|w| w.outcome.is_none()) else {
        return;
    };
    w.outcome = refused_outcome();
    if let Some(m) = doc {
        m.session().co_producer_forget(w.token.clone());
        m.co_producer_approval = None;
    }
}

/// Every open sheet is a no: the switch went off, or the app quits
/// (`:770-772`).
pub fn refuse_all(co: &mut CoProducer, docs: &mut DocumentStore) {
    let asking: Vec<DocId> = co
        .waiting
        .iter()
        .filter(|(_, w)| w.outcome.is_none())
        .map(|(d, _)| *d)
        .collect();
    for d in asking {
        refuse(co, d, docs.document_mut(d));
    }
}

/// Each tick (`:777-785`): a sheet whose time is up at `now_ms`, whose song
/// changed, whose caller left (`caller_waiting` false), whose document
/// closed, or with the switch off, is a no.
pub fn check_approvals(
    co: &mut CoProducer,
    docs: &mut DocumentStore,
    now_ms: u64,
    caller_waiting: impl Fn(DocId) -> bool,
) {
    let on = co.settings.on();
    let stale: Vec<DocId> = co
        .waiting
        .iter()
        .filter(|(_, w)| w.outcome.is_none())
        .filter(|(d, w)| {
            let version = docs.document(**d).map(|m| m.snapshot().version);
            let deadline = w.started_ms.saturating_add(w.wait.as_millis() as u64);
            !on || version != Some(w.version) || now_ms >= deadline || !caller_waiting(**d)
        })
        .map(|(d, _)| *d)
        .collect();
    for d in stale {
        refuse(co, d, docs.document_mut(d));
    }
}

fn flag(args: &[(String, ArgValue)], name: &str) -> Option<bool> {
    args.iter().find_map(|(n, v)| match v {
        ArgValue::Flag(f) if n == name => Some(*f),
        _ => None,
    })
}

/// `settings.co_producer_answer` (`:790-808`): answers `doc_id`'s open
/// sheet as a real press would, only with `VIZDAW_TEST_HOOKS=1`. Its
/// answer is what the sheet asked, and the wait to run when it allowed.
pub fn answer_hook(
    co: &mut CoProducer,
    args: &[(String, ArgValue)],
    doc_id: Option<DocId>,
    doc: Option<&mut DocumentModel>,
) -> Result<(Value, Option<ApprovalWait>), ControlError> {
    if !co.settings.test_hooks() {
        return Err(ControlError::not_allowed("test hook"));
    }
    let Some(allow) = flag(args, "allow") else {
        return Err(ControlError::params(
            ANSWER_HOOK,
            "`allow` is true or false",
        ));
    };
    let Some(w) = doc_id.and_then(|d| active_wait(co, d)) else {
        return Err(ControlError::new(ErrorCode::Failed, NO_APPROVAL_WAITING));
    };
    let doc_id = w.doc;
    let p = &w.pending;
    let asked = result_json(&ControlResult::CoProducerApprovalAnswered {
        app: ApprovalSheetModel::app_name(p),
        kind: p.identity.kind().into(),
        label: p.label.clone(),
        path: p.identity.path().map(str::to_owned),
        items: p.items.clone(),
    });
    let answer = if allow {
        ApprovalAnswer::Allow {
            always: flag(args, "always").unwrap_or(false),
            confirmed: flag(args, "confirm").unwrap_or(false),
        }
    } else {
        ApprovalAnswer::Deny
    };
    match respond(co, doc_id, answer, doc) {
        Respond::Refused(why) => Err(ControlError::not_allowed(why)),
        Respond::Apply(w) => Ok((asked, Some(w))),
        Respond::Denied => Ok((asked, None)),
    }
}
