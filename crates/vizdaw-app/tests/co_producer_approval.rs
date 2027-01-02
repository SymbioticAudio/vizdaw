//! VizDAW's own approval in the app (slice 10l Task 4; Swift
//! `CoProducerApprovalTests`, and the approval parts of
//! `CoProducerClientsTests`): only a real Allow or a standing approval lets
//! a change that needs the composer's yes through, and no sheet opens for
//! anything else. The app layer decides (`Run`, `Wait`, `Apply`); running
//! the stretch is the GPUI layer's, so its effect is tested there. Every
//! outside thing is faked: the client facts, the approval store, the clock
//! and the session.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use serde_json::{Value, json};
use vizdaw_app::co_producer::approval::{
    ASKING_ALREADY, ApprovalAnswer, ApprovalSheetModel, ApprovalStep, ApprovalWait, Approve,
    CANNOT_NAME, CONFIRM_FIRST, MAX_PRESS_AGE, NO_APPROVAL_WAITING, NOT_ALLOWED, PRESS_KEYS,
    PressFacts, PressKind, Respond, active_wait, answer_hook, approve, check_approvals,
    is_real_press, refuse, refuse_all, respond, respond_to,
};
use vizdaw_app::co_producer::metrics::MetricsRecording;
use vizdaw_app::co_producer::settings::APPROVAL_WAIT;
use vizdaw_app::co_producer::{
    ClientIdentity, CoProducer, CoProducerMetrics, CoProducerSettings, CodeFacts,
    MemoryApprovalStore, StandInFolders, StandingApproval, shown,
};
use vizdaw_app::store::{DocId, DocumentStore};
use vizdaw_app::testing::{FakeClientFacts as F, FakeRecorder, FakeSession, FakeSink, demo_fake};
use vizdaw_app::{DocSession, DocumentModel, Prefs};
use vizdaw_ffi::VizError;
use vizdaw_ffi::co_producer::{ChangeItemRow, CoProducerApproval, PlannedRow, PreviewRow};
use vizdaw_ffi::control::{ControlArg, ControlValue, PeerRow};

/// 2026-11-16 12:00 UTC.
const NOW_MS: u64 = 1_794_830_400_000;
const NOW_SECS: f64 = 1_794_830_400.0;
const STAMP: &str = "2026-11-16 12-00";

fn token() -> String {
    "c".repeat(32)
}

fn plan() -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: "track.rename".into(),
        args: vec![
            ControlArg {
                name: "seq".into(),
                value: ControlValue::Int { value: 3 },
            },
            ControlArg {
                name: "lane".into(),
                value: ControlValue::Int { value: 30 },
            },
            ControlArg {
                name: "name".into(),
                value: ControlValue::Text {
                    value: "Lead".into(),
                },
            },
        ],
    }]
}

fn items() -> Vec<ChangeItemRow> {
    vec![ChangeItemRow {
        thing: "Track 1, Groove".into(),
        change: "renamed to \"Lead\"".into(),
        composers_work: true,
    }]
}

/// A demo document with an open request, a preview of a track rename that
/// needs the composer's yes, and the switch on (Swift `ApprovalRig`).
struct Rig {
    co: CoProducer,
    docs: DocumentStore,
    id: DocId,
    f: Arc<FakeSession>,
    prefs: Prefs,
    _dir: tempfile::TempDir,
}

fn rig() -> Rig {
    rig_with(F::good_chain())
}

fn rig_with(facts: F) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::in_memory();
    let settings = CoProducerSettings::new(
        &mut prefs,
        dir.path().to_path_buf(),
        Box::new(FakeSink::new()),
        Box::new(facts),
        Box::new(MemoryApprovalStore::new()),
        HashMap::new(),
    );
    let rec = FakeRecorder::new();
    let metrics = CoProducerMetrics::new(
        &mut prefs,
        dir.path().to_path_buf(),
        HashMap::new(),
        Box::new(|_: &Path| None),
        Box::new(move |_: &Path, _, _| {
            let r: Arc<dyn MetricsRecording> = Arc::new(rec.clone());
            Ok(r)
        }),
    );
    let stand_ins = StandInFolders::new(dir.path().to_path_buf(), Box::new(|| Ok(vec![])));
    let clock = Arc::new(AtomicU64::new(NOW_MS));
    let mut co = CoProducer::new(
        settings,
        metrics,
        stand_ins,
        Box::new(move || clock.load(Ordering::SeqCst)),
    );
    co.settings.set_on(true, &mut prefs);
    assert!(co.settings.on());

    let f = Arc::new(demo_fake());
    let demo = f.clone();
    let mut docs = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])) as Arc<dyn DocSession>)),
        Box::new(move || Ok(demo.clone() as Arc<dyn DocSession>)),
        Box::new(|_| Ok(Arc::new(demo_fake()) as Arc<dyn DocSession>)),
    );
    let id = docs.new_demo().unwrap();
    f.co_producer_begin("tidy".into()).unwrap();
    f.set_pending(Ok(PreviewRow {
        token: token(),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
    f.clear_calls();
    Rig {
        co,
        docs,
        id,
        f,
        prefs,
        _dir: dir,
    }
}

impl Rig {
    fn doc(&mut self) -> &mut DocumentModel {
        self.docs.document_mut(self.id).unwrap()
    }

    /// The song's name as the sheet shows it.
    fn song(&mut self) -> String {
        self.doc().snapshot().title.clone()
    }

    fn apply(
        &mut self,
        peer: Option<PeerRow>,
        client: Option<&str>,
    ) -> Result<Approve, ControlError> {
        let doc = self.docs.document_mut(self.id).unwrap();
        approve(
            &mut self.co,
            doc,
            self.id,
            token(),
            plan(),
            STAMP.into(),
            client,
            peer.as_ref(),
        )
    }

    fn answer(&mut self, answer: ApprovalAnswer) -> Respond {
        let doc = self.docs.document_mut(self.id);
        respond(&mut self.co, self.id, answer, doc)
    }

    /// The wait still asking on this document (Swift `approvalWait(for:)`).
    fn wait(&self) -> Option<&ApprovalWait> {
        active_wait(&self.co, self.id)
    }

    /// The last wait kept for this document, asking or answered.
    fn last(&self) -> &ApprovalWait {
        self.co.waiting.get(&self.id).unwrap()
    }

    fn sheet(&mut self) -> Option<&mut ApprovalSheetModel> {
        self.doc().co_producer_approval.as_mut()
    }

    fn check(&mut self, at: u64) {
        check_approvals(&mut self.co, &mut self.docs, at, |_| true);
    }

    fn store(&mut self, a: StandingApproval) {
        let mut all = self.co.settings.approvals.load();
        all.push(a);
        self.co.settings.approvals.save(&all).unwrap();
    }

    /// Every Co-Producer call the session saw since the last clear.
    fn co_calls(&self) -> Vec<String> {
        self.f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("co_producer"))
            .collect()
    }

    fn forgotten(&self) -> Vec<String> {
        self.f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("co_producer_forget"))
            .collect()
    }

    fn hook(
        &mut self,
        args: &[(String, ArgValue)],
    ) -> Result<(Value, Option<ApprovalWait>), ControlError> {
        let doc = self.docs.document_mut(self.id);
        answer_hook(&mut self.co, args, Some(self.id), doc)
    }
}

fn is_wait(o: &Result<Approve, ControlError>) -> bool {
    matches!(o, Ok(Approve::Wait))
}

fn not_allowed(w: &ApprovalWait) -> bool {
    matches!(&w.outcome, Some(Err(e)) if e.code == ErrorCode::Failed && e.message == NOT_ALLOWED)
}

/// The wait `Apply` hands over is the apply's own call.
fn applies(r: Respond) -> ApprovalWait {
    match r {
        Respond::Apply(w) => {
            assert_eq!(w.token, token());
            assert_eq!(w.plan, plan());
            assert_eq!(w.stamp, STAMP);
            assert!(w.outcome.is_none());
            w
        }
        other => panic!("not applied: {other:?}"),
    }
}

fn forget_line() -> String {
    format!("co_producer_forget({})", token())
}

fn known_approval(granted: f64) -> StandingApproval {
    StandingApproval {
        key: "signed:ABCDE12345:com.example.chat".into(),
        verified: true,
        name: "Helper Chat".into(),
        team: Some(F::TEAM.into()),
        identifier: Some("com.example.chat".into()),
        path: None,
        label: None,
        granted,
    }
}

fn cli_approval(granted: f64) -> StandingApproval {
    StandingApproval {
        key: format!("unverified:{}\nHelper CLI", F::CLI_PATH),
        verified: false,
        name: "Helper CLI".into(),
        team: None,
        identifier: None,
        path: Some(F::CLI_PATH.into()),
        label: Some("Helper CLI".into()),
        granted,
    }
}

fn mcp() -> Option<PeerRow> {
    Some(F::peer_row(F::MCP_PID, 1))
}

fn cli() -> Option<PeerRow> {
    Some(F::peer_row(F::CLI_PID, 2))
}

#[test]
fn strings_are_swifts() {
    assert_eq!(NOT_ALLOWED, "The composer did not allow this in VizDAW.");
    assert_eq!(
        ASKING_ALREADY,
        "VizDAW is already asking the composer about another change."
    );
    assert_eq!(NO_APPROVAL_WAITING, "No Co-Producer approval is waiting.");
    assert_eq!(
        CONFIRM_FIRST,
        "Confirm the warning first: VizDAW can't check which program this is."
    );
    assert_eq!(CANNOT_NAME, "Always allow needs a program VizDAW can name.");
    assert_eq!(PRESS_KEYS, [49, 36]);
    assert_eq!(ApprovalSheetModel::MAX_LINES, 40);
}

#[test]
fn apply_without_the_click_is_refused() {
    // An unknown caller: no peer token.
    let mut rig = rig();
    let o = rig.apply(None, None);
    assert!(is_wait(&o), "{o:?}");
    assert!(
        rig.co_calls().is_empty(),
        "nothing entered: {:?}",
        rig.co_calls()
    );
    let w = rig.wait().unwrap();
    assert_eq!(w.pending.identity, ClientIdentity::Unknown);
    assert_eq!(w.pending.items, items());
    assert_eq!(w.pending.doc, rig.id);
    assert!(rig.sheet().is_some());

    // Don't Allow: VizDAW's no, the token dropped, nothing taken.
    assert!(matches!(rig.answer(ApprovalAnswer::Deny), Respond::Denied));
    assert!(not_allowed(rig.last()));
    assert_eq!(rig.co_calls(), [forget_line()]);
    assert!(rig.sheet().is_none());
    assert!(rig.wait().is_none());

    // Allow, once: the wait is handed over to run with the sheet's yes.
    assert!(is_wait(&rig.apply(None, None)));
    rig.f.clear_calls();
    applies(rig.answer(ApprovalAnswer::Allow {
        always: false,
        confirmed: false,
    }));
    assert!(rig.co_calls().is_empty(), "the app layer never takes");
    assert!(
        rig.co.settings.approvals.load().is_empty(),
        "Allow alone stores nothing"
    );
    assert!(rig.sheet().is_none());
    assert!(rig.wait().is_none());
    // A second answer to a finished sheet does nothing.
    assert!(matches!(
        rig.answer(ApprovalAnswer::Allow {
            always: false,
            confirmed: false
        }),
        Respond::Refused(NO_APPROVAL_WAITING)
    ));

    // No answer: ten minutes is a no.
    assert!(is_wait(&rig.apply(None, None)));
    rig.f.clear_calls();
    rig.check(NOW_MS + 599_999);
    assert!(rig.wait().is_some_and(|w| w.outcome.is_none()));
    rig.check(NOW_MS + 600_000);
    assert!(not_allowed(rig.last()));
    assert!(rig.wait().is_none());
    assert!(rig.sheet().is_none());
    assert_eq!(rig.forgotten(), [forget_line()]);

    // The song changed meanwhile.
    assert!(is_wait(&rig.apply(None, None)));
    let mut snap = rig.doc().snapshot().clone();
    snap.version += 1;
    rig.doc().apply(snap);
    rig.check(NOW_MS);
    assert!(not_allowed(rig.last()));
    assert!(rig.sheet().is_none());

    // The caller went away.
    assert!(is_wait(&rig.apply(None, None)));
    rig.check(NOW_MS);
    assert!(rig.wait().is_some(), "still waiting while the caller waits");
    check_approvals(&mut rig.co, &mut rig.docs, NOW_MS, |_| false);
    assert!(not_allowed(rig.last()));
    assert!(rig.sheet().is_none());

    // The switch went off.
    assert!(is_wait(&rig.apply(None, None)));
    let mut prefs = std::mem::replace(&mut rig.prefs, Prefs::in_memory());
    rig.co.settings.set_on(false, &mut prefs);
    rig.check(NOW_MS);
    assert!(not_allowed(rig.last()));
    assert!(rig.sheet().is_none());
    assert_eq!(rig.forgotten().len(), 4, "every no dropped the token");
    assert!(
        !rig.f
            .calls()
            .iter()
            .any(|c| c.starts_with("co_producer_take")),
        "none of those applied"
    );

    // The document closed.
    let mut closing = rig_with(F::good_chain());
    assert!(is_wait(&closing.apply(None, None)));
    closing.docs.close(closing.id);
    closing.check(NOW_MS);
    assert!(not_allowed(closing.last()));
    assert!(active_wait(&closing.co, closing.id).is_none());
}

#[test]
fn always_allow_needs_the_warning_when_unverified() {
    // A known host: stored as verified, today, and applied.
    let mut rig = rig();
    assert!(is_wait(&rig.apply(mcp(), Some("Helper Chat"))));
    applies(rig.answer(ApprovalAnswer::Allow {
        always: true,
        confirmed: false,
    }));
    assert_eq!(rig.co.settings.approvals.load(), [known_approval(NOW_SECS)]);

    // An unverified host: Always allow without the warning confirmed
    // stores nothing, applies nothing, and shows the warning.
    let mut cli_rig = rig_with(F::good_chain());
    assert!(is_wait(&cli_rig.apply(cli(), Some("Helper CLI"))));
    assert!(matches!(
        cli_rig.answer(ApprovalAnswer::Allow {
            always: true,
            confirmed: false
        }),
        Respond::Refused(CONFIRM_FIRST)
    ));
    assert!(cli_rig.wait().is_some_and(|w| w.outcome.is_none()));
    assert!(cli_rig.co.settings.approvals.load().is_empty());
    let sheet = cli_rig.sheet().unwrap();
    assert_eq!(sheet.step(), ApprovalStep::Warning);
    let warning = if cfg!(target_os = "macos") {
        "VizDAW can't check which program this is. Any program you run from Terminal could use this approval."
    } else {
        "VizDAW can't check which program this is. Any program you run from a terminal could use this approval."
    };
    assert_eq!(sheet.warning(), warning);
    // Cancel goes back to the sheet, the box unticked, nothing saved.
    sheet.cancel_warning();
    assert_eq!(sheet.step(), ApprovalStep::Ask);
    assert!(!sheet.always);
    assert!(cli_rig.co.settings.approvals.load().is_empty());
    assert!(cli_rig.wait().is_some());
    // The sheet itself: ticking the box and Allow shows the warning
    // first; only a real press of Always Allow Anyway saves and applies.
    let sheet = cli_rig.sheet().unwrap();
    sheet.always = true;
    assert_eq!(sheet.allow(true), None);
    assert_eq!(sheet.step(), ApprovalStep::Warning);
    assert_eq!(sheet.allow_anyway(false), None);
    assert!(cli_rig.co.settings.approvals.load().is_empty());
    let answer = cli_rig.sheet().unwrap().allow_anyway(true).unwrap();
    assert_eq!(
        answer,
        ApprovalAnswer::Allow {
            always: true,
            confirmed: true
        }
    );
    applies(cli_rig.answer(answer));
    assert_eq!(
        cli_rig.co.settings.approvals.load(),
        [cli_approval(NOW_SECS)]
    );

    // Through the answer itself: confirmed stores and applies.
    let mut cli2 = rig_with(F::good_chain());
    assert!(is_wait(&cli2.apply(cli(), Some("Helper CLI"))));
    applies(cli2.answer(ApprovalAnswer::Allow {
        always: true,
        confirmed: true,
    }));
    let keys: Vec<_> = cli2
        .co
        .settings
        .approvals
        .load()
        .into_iter()
        .map(|a| a.key)
        .collect();
    assert_eq!(keys, [format!("unverified:{}\nHelper CLI", F::CLI_PATH)]);

    // An unknown caller can never be always allowed.
    let mut unknown = rig_with(F::good_chain());
    assert!(is_wait(&unknown.apply(None, Some("Helper Chat"))));
    let plain = unknown.sheet().unwrap();
    assert!(!plain.offers_always());
    assert_eq!(
        ApprovalSheetModel::UNKNOWN_LINE,
        "VizDAW cannot confirm which app is asking, so it asks every time."
    );
    for confirmed in [false, true] {
        assert!(matches!(
            unknown.answer(ApprovalAnswer::Allow {
                always: true,
                confirmed
            }),
            Respond::Refused(CANNOT_NAME)
        ));
        assert!(unknown.wait().is_some_and(|w| w.outcome.is_none()));
        assert!(unknown.co.settings.approvals.load().is_empty());
        assert_eq!(
            unknown.sheet().unwrap().step(),
            ApprovalStep::Ask,
            "the sheet stays open"
        );
    }
    // A press that is not real allows nothing; a ticked box asks no
    // warning for a caller that is offered no Always.
    let plain = unknown.sheet().unwrap();
    assert_eq!(plain.allow(false), None);
    plain.always = true;
    let answer = plain.allow(true).unwrap();
    assert_eq!(
        answer,
        ApprovalAnswer::Allow {
            always: false,
            confirmed: false
        }
    );
    applies(unknown.answer(answer));
}

#[test]
fn the_sheet_says_who_asks() {
    let mut rig = rig();
    assert!(is_wait(&rig.apply(mcp(), Some("Something Else"))));
    let song = rig.song();
    let known = rig.sheet().unwrap();
    assert_eq!(
        ApprovalSheetModel::TITLE,
        "Allow Co-Producer to Change Your Song?"
    );
    assert_eq!(
        known.message(),
        format!("Helper Chat asks to make these changes to \"{song}\":")
    );
    assert_eq!(known.lines(), ["Track 1, Groove: renamed to \"Lead\""]);
    assert_eq!(known.always_label(), "Always allow Helper Chat");
    assert_eq!(
        known.always_line(),
        "Anything Helper Chat runs can then change your songs without VizDAW asking. You can stop this in Settings › Co-Producer."
    );
    assert!(known.verifies() && known.offers_always());
    rig.answer(ApprovalAnswer::Deny);

    let mut cli_rig = rig_with(F::good_chain());
    assert!(is_wait(&cli_rig.apply(cli(), None)));
    let song = cli_rig.song();
    let sheet = cli_rig.sheet().unwrap();
    assert_eq!(
        sheet.message(),
        format!("An app VizDAW cannot identify asks to make these changes to \"{song}\":")
    );
    assert_eq!(
        sheet.always_label(),
        "Always allow helper-cli",
        "the path's last part without a label"
    );
    assert!(!sheet.verifies() && sheet.offers_always());

    // At most 40 lines, then "and N more".
    let mut many = rig_with(F::good_chain());
    many.f.set_pending(Ok(PreviewRow {
        token: token(),
        needs_yes: true,
        always_asks: false,
        items: (1..=45)
            .map(|n| ChangeItemRow {
                thing: format!("Track {n}"),
                change: "deleted".into(),
                composers_work: true,
            })
            .collect(),
    }));
    assert!(is_wait(&many.apply(None, None)));
    let long = many.sheet().unwrap().lines();
    assert_eq!(long.len(), 41);
    assert_eq!(long.last().unwrap(), "and 5 more");
}

#[test]
fn no_sheet_without_a_waiting_yes() {
    let used = "This preview was already used or replaced.";
    let open_first = "Open a request first (begin_request).";
    let mut rig = rig();

    // A bad, used or stale token, or a changed plan: run at once with no
    // approval (the session's take then refuses it).
    rig.f.set_pending(Err(VizError::Model {
        message: used.into(),
    }));
    assert_eq!(
        rig.apply(mcp(), Some("Helper Chat")).unwrap(),
        Approve::Run(CoProducerApproval::None)
    );
    assert!(rig.sheet().is_none());
    assert!(rig.co.waiting.is_empty());

    // A preview that needs no yes: at once, with no approval.
    rig.f.set_pending(Ok(PreviewRow {
        token: token(),
        needs_yes: false,
        always_asks: false,
        items: vec![],
    }));
    assert_eq!(
        rig.apply(mcp(), Some("Helper Chat")).unwrap(),
        Approve::Run(CoProducerApproval::None)
    );
    assert!(rig.sheet().is_none());

    // No open request: at once, and the session's enter refuses it.
    rig.f.set_pending(Err(VizError::Model {
        message: open_first.into(),
    }));
    assert_eq!(
        rig.apply(mcp(), Some("Helper Chat")).unwrap(),
        Approve::Run(CoProducerApproval::None)
    );
    assert!(rig.sheet().is_none());
    assert!(rig.co.waiting.is_empty());
    assert!(
        !rig.f
            .calls()
            .iter()
            .any(|c| c.starts_with("co_producer_take")),
        "approve never takes the token"
    );

    // One sheet at a time.
    rig.f.set_pending(Ok(PreviewRow {
        token: token(),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
    assert!(is_wait(&rig.apply(mcp(), Some("Helper Chat"))));
    let second = rig.apply(mcp(), Some("Helper Chat")).unwrap_err();
    assert_eq!(second.code, ErrorCode::Busy);
    assert_eq!(
        second.message,
        "VizDAW is already asking the composer about another change."
    );
    assert_eq!(rig.co.waiting.len(), 1);
}

/// The press check's decision table: described events only.
#[test]
fn is_real_press_refuses_synthesized_input() {
    let own: i64 = 777;
    let (space, ret, letter_a): (u16, u16, u16) = (49, 36, 0);
    let press = |kind: Option<PressKind>, key: Option<u16>, in_sheet: bool, pid: i64, age: f64| {
        PressFacts {
            kind,
            key_code: key,
            in_sheet_window: in_sheet,
            source_pid: pid,
            own_pid: own,
            age,
        }
    };
    let p = |kind: PressKind| press(Some(kind), None, true, 0, 0.1);
    let k = |kind: PressKind, key: Option<u16>, pid: i64| press(Some(kind), key, true, pid, 0.1);
    use PressKind::*;
    // Accepted: a mouse-up, or Space or Return down or up, in the sheet's
    // window, from the window server (0) or VizDAW itself.
    assert!(is_real_press(&p(LeftMouseUp)));
    assert!(is_real_press(&press(
        Some(LeftMouseUp),
        None,
        true,
        own,
        0.1
    )));
    for key in [space, ret] {
        assert!(is_real_press(&k(KeyDown, Some(key), 0)), "key {key} down");
        assert!(is_real_press(&k(KeyUp, Some(key), 0)), "key {key} up");
        assert!(is_real_press(&k(KeyDown, Some(key), own)));
    }
    assert!(is_real_press(&press(Some(LeftMouseUp), None, true, 0, 2.9)));
    // Refused.
    assert!(
        !is_real_press(&press(None, None, true, 0, 0.1)),
        "an accessibility press: no event"
    );
    assert!(
        !is_real_press(&press(Some(LeftMouseUp), None, true, 4_242, 0.1)),
        "posted by another process"
    );
    assert!(!is_real_press(&k(KeyDown, Some(space), 4_242)));
    assert!(
        !is_real_press(&press(Some(LeftMouseUp), None, true, -1, 0.1)),
        "no event source"
    );
    assert!(
        !is_real_press(&press(Some(LeftMouseUp), None, false, 0, 0.1)),
        "another window's click"
    );
    assert!(!is_real_press(&press(
        Some(KeyDown),
        Some(space),
        false,
        0,
        0.1
    )));
    assert!(
        !is_real_press(&press(Some(LeftMouseUp), None, true, 0, 3.0)),
        "an old event still current"
    );
    assert!(!is_real_press(&press(
        Some(LeftMouseUp),
        None,
        true,
        0,
        30.0
    )));
    assert!(
        !is_real_press(&press(Some(LeftMouseUp), None, true, 0, -1.0)),
        "an event from the future"
    );
    assert!(
        !is_real_press(&press(Some(LeftMouseUp), None, true, 0, f64::INFINITY)),
        "no event's age"
    );
    assert!(
        !is_real_press(&k(KeyDown, Some(letter_a), 0)),
        "another key"
    );
    assert!(!is_real_press(&k(KeyDown, None, 0)));
    assert!(!is_real_press(&k(KeyUp, None, 0)));
    assert!(!is_real_press(&p(Other)));
    assert!(
        !is_real_press(&k(Other, Some(space), 0)),
        "another event with Space's code"
    );
    assert_eq!(MAX_PRESS_AGE, 3.0);
}

/// A refused press says so on the sheet, and allows nothing.
#[test]
fn a_refused_press_says_so() {
    let refused = "That press didn't come from your mouse or keyboard. Click Allow yourself.";
    assert_eq!(ApprovalSheetModel::REFUSED_LINE, refused);
    let mut rig = rig();
    assert!(is_wait(&rig.apply(None, None)));
    let sheet = rig.sheet().unwrap();
    assert_eq!(sheet.refused_press(), None);
    assert_eq!(sheet.allow(false), None);
    assert_eq!(sheet.refused_press(), Some(refused));
    assert!(rig.wait().is_some_and(|w| w.outcome.is_none()));
    let answer = rig.sheet().unwrap().allow(true).unwrap();
    assert_eq!(rig.sheet().unwrap().refused_press(), None);
    applies(rig.answer(answer));

    let mut cli_rig = rig_with(F::good_chain());
    assert!(is_wait(&cli_rig.apply(cli(), Some("Helper CLI"))));
    let warn = cli_rig.sheet().unwrap();
    warn.always = true;
    assert_eq!(warn.allow(true), None);
    assert_eq!(warn.refused_press(), None);
    assert_eq!(warn.allow_anyway(false), None);
    assert_eq!(warn.refused_press(), Some(refused));
    assert!(cli_rig.co.settings.approvals.load().is_empty());
    // Cancel clears the line.
    let warn = cli_rig.sheet().unwrap();
    warn.cancel_warning();
    assert_eq!(warn.refused_press(), None);
    // Deny is always an answer, and the warning's buttons do nothing on
    // the first step.
    assert_eq!(warn.allow_anyway(true), None);
    assert_eq!(warn.deny(), ApprovalAnswer::Deny);
}

/// Host paths are shown with controls and bidi characters blanked.
#[test]
fn host_paths_are_shown_clean() {
    let tricky = "/tmp/evil\u{202E}txt.app\u{0007}/x\nchat";
    let mut f = F::good_chain();
    f.peers.get_mut(&F::CLI_PID).unwrap().path = Some(tricky.into());
    let mut rig = rig_with(f);
    assert!(is_wait(&rig.apply(cli(), None)));
    let sheet = rig.sheet().unwrap();
    assert_eq!(sheet.app(), "x chat");
    assert_eq!(sheet.always_label(), "Always allow x chat");
    rig.store(StandingApproval {
        key: format!("unverified:{tricky}\n"),
        verified: false,
        name: "x".into(),
        team: None,
        identifier: None,
        path: Some(tricky.into()),
        label: None,
        granted: NOW_SECS,
    });
    rig.store(StandingApproval {
        key: "signed:T:i".into(),
        verified: true,
        name: "Odd\u{2066}Name".into(),
        team: Some("T\u{0000}".into()),
        identifier: Some("i\u{200F}".into()),
        path: None,
        label: None,
        granted: NOW_SECS,
    });
    rig.co.settings.read_approvals();
    let texts: Vec<_> = rig
        .co
        .settings
        .approval_rows()
        .iter()
        .map(|r| r.text.clone())
        .collect();
    assert_eq!(
        texts,
        [
            "/tmp/evil txt.app /x chat — unverified · /tmp/evil txt.app /x chat · since 2026-11-16",
            "Odd Name — team T  · i  · since 2026-11-16",
        ]
    );
    for r in rig.co.settings.approval_rows() {
        assert_eq!(shown(&r.accessibility), r.accessibility);
    }
    assert_eq!(
        ApprovalSheetModel::shown("a\u{202E}b\u{2029}c\u{061C}d\u{0085}e"),
        "a b c d e"
    );
}

fn flag(name: &str, v: bool) -> (String, ArgValue) {
    (name.into(), ArgValue::Flag(v))
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn the_answer_hook_needs_the_launch_flag() {
    let mut rig = rig();
    assert!(is_wait(&rig.apply(cli(), Some("Helper CLI"))));
    // Without the launch flag: not allowed, the sheet untouched.
    let e = rig.hook(&[flag("allow", true)]).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert_eq!(e.message, "test hook");
    rig.co.settings.env = env(&[("VIZDAW_TEST_HOOKS", "0")]);
    assert_eq!(
        rig.hook(&[flag("allow", true)]).unwrap_err().message,
        "test hook"
    );
    assert!(rig.wait().is_some_and(|w| w.outcome.is_none()));

    rig.co.settings.env = env(&[("VIZDAW_TEST_HOOKS", "1")]);
    // Always for an unverified caller needs the warning confirmed.
    let e = rig
        .hook(&[flag("allow", true), flag("always", true)])
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert_eq!(
        e.message,
        "Confirm the warning first: VizDAW can't check which program this is."
    );
    assert!(rig.wait().is_some_and(|w| w.outcome.is_none()));
    assert!(rig.co.settings.approvals.load().is_empty());
    let (asked, w) = rig
        .hook(&[
            flag("allow", true),
            flag("always", true),
            flag("confirm", true),
        ])
        .unwrap();
    assert_eq!(
        asked,
        json!({
            "app": "Helper CLI", "kind": "unverified", "label": "Helper CLI", "path": F::CLI_PATH,
            "items": [{ "thing": "Track 1, Groove", "change": "renamed to \"Lead\"", "composers_work": true }],
        })
    );
    applies(Respond::Apply(w.unwrap()));
    assert_eq!(rig.co.settings.approvals.load().len(), 1);

    // No sheet open.
    let e = rig.hook(&[flag("allow", true)]).unwrap_err();
    assert_eq!(e.message, "No Co-Producer approval is waiting.");
    assert_eq!(e.code, ErrorCode::Failed);
    let e = answer_hook(&mut rig.co, &[flag("allow", true)], None, None).unwrap_err();
    assert_eq!(e.message, NO_APPROVAL_WAITING, "no document");

    // Don't Allow through the hook; an unknown caller cannot be always
    // allowed.
    assert!(is_wait(&rig.apply(None, None)));
    let e = rig
        .hook(&[
            flag("allow", true),
            flag("always", true),
            flag("confirm", true),
        ])
        .unwrap_err();
    assert_eq!(e.message, "Always allow needs a program VizDAW can name.");
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert!(rig.wait().is_some_and(|w| w.outcome.is_none()));
    let (asked, w) = rig.hook(&[flag("allow", false)]).unwrap();
    assert!(w.is_none());
    assert_eq!(asked["kind"], "unknown");
    assert_eq!(asked["label"], Value::Null);
    assert_eq!(asked["path"], Value::Null);
    assert!(not_allowed(rig.last()));
    let e = rig.hook(&[]).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert_eq!(
        e.message,
        "settings.co_producer_answer: `allow` is true or false"
    );

    // The shortened wait, only with the flag, at least a second, never
    // longer.
    let wait_for = |rig: &mut Rig, pairs: &[(&str, &str)]| {
        rig.co.settings.env = env(pairs);
        rig.co.settings.approval_wait().as_secs_f64()
    };
    assert_eq!(
        wait_for(&mut rig, &[("VIZDAW_APPROVAL_WAIT_MS", "2000")]),
        600.0
    );
    let hooks = ("VIZDAW_TEST_HOOKS", "1");
    assert_eq!(
        wait_for(&mut rig, &[hooks, ("VIZDAW_APPROVAL_WAIT_MS", "2000")]),
        2.0
    );
    assert_eq!(
        wait_for(&mut rig, &[hooks, ("VIZDAW_APPROVAL_WAIT_MS", "10")]),
        1.0
    );
    assert_eq!(
        wait_for(&mut rig, &[hooks, ("VIZDAW_APPROVAL_WAIT_MS", "700000")]),
        600.0
    );
    assert_eq!(
        wait_for(&mut rig, &[hooks, ("VIZDAW_APPROVAL_WAIT_MS", "soon")]),
        600.0
    );
    assert_eq!(APPROVAL_WAIT.as_secs(), 600);
    // The shortened wait is the one the sheet keeps.
    rig.co.settings.env = env(&[hooks, ("VIZDAW_APPROVAL_WAIT_MS", "2000")]);
    assert!(is_wait(&rig.apply(None, None)));
    assert_eq!(rig.wait().unwrap().wait.as_millis(), 2000);
    rig.check(NOW_MS + 1_999);
    assert!(rig.wait().is_some());
    rig.check(NOW_MS + 2_000);
    assert!(not_allowed(rig.last()));
}

// The approval parts of Swift's `CoProducerClientsTests` (their identity
// and standing-approval parts are in `co_producer_settings.rs`).

#[test]
fn forged_client_info_is_only_a_label() {
    let mut f = F::good_chain();
    f.processes.get_mut(&F::HELPER_PID).unwrap().team = None;
    let mut rig = rig_with(f);
    rig.store(known_approval(NOW_SECS));
    assert!(is_wait(&rig.apply(mcp(), Some("Helper Chat"))));
    let w = rig.wait().unwrap();
    assert_eq!(
        w.pending.identity,
        ClientIdentity::Unverified {
            key: format!("{}\nHelper Chat", F::HELPER_PATH),
            path: F::HELPER_PATH.into(),
            label: Some("Helper Chat".into()),
        }
    );
    assert_eq!(w.pending.label.as_deref(), Some("Helper Chat"));
    let song = rig.song();
    assert_eq!(
        rig.sheet().unwrap().message(),
        format!(
            "An app VizDAW cannot identify (it calls itself \"Helper Chat\") asks to make these changes to \"{song}\":"
        )
    );
}

#[test]
fn the_kinds_never_cross() {
    // An unverified approval naming exactly the good chain's app.
    let mut rig = rig();
    rig.store(StandingApproval {
        key: format!("unverified:{}\nHelper Chat", F::APP_PATH),
        verified: false,
        name: "Helper Chat".into(),
        team: None,
        identifier: None,
        path: Some(F::APP_PATH.into()),
        label: Some("Helper Chat".into()),
        granted: NOW_SECS,
    });
    assert!(
        is_wait(&rig.apply(mcp(), Some("Helper Chat"))),
        "a verified app never picks up an unverified approval"
    );
    assert!(rig.sheet().is_some());

    // A verified approval for the app, when the same app is started from a
    // shell and so does not verify.
    let mut shell = F::good_chain();
    shell.processes.insert(
        350,
        CodeFacts::fake(
            350,
            1,
            None,
            Some("com.example.zsh"),
            Some("/bin/zsh"),
            &["-zsh"],
        ),
    );
    shell.processes.get_mut(&F::APP_PID).unwrap().parent = 350;
    let mut rig2 = rig_with(shell);
    rig2.store(known_approval(NOW_SECS));
    assert!(is_wait(&rig2.apply(mcp(), Some("Helper Chat"))));
    assert!(rig2.sheet().is_some());
}

#[test]
fn revoked_approval_asks_again() {
    let mut rig = rig();
    rig.store(known_approval(NOW_SECS));
    rig.store(cli_approval(NOW_SECS));
    // Both apply with no sheet, as a standing approval.
    let standing = Approve::Run(CoProducerApproval::Standing);
    assert_eq!(rig.apply(mcp(), Some("Helper Chat")).unwrap(), standing);
    assert_eq!(rig.apply(cli(), Some("Helper CLI")).unwrap(), standing);
    assert!(rig.sheet().is_none());
    assert!(rig.co.waiting.is_empty());

    // Revoke the verified one: it asks; the other still applies.
    rig.co.settings.revoke("signed:ABCDE12345:com.example.chat");
    assert!(is_wait(&rig.apply(mcp(), Some("Helper Chat"))));
    rig.answer(ApprovalAnswer::Deny);
    assert_eq!(rig.apply(cli(), Some("Helper CLI")).unwrap(), standing);

    // Revoke the unverified one too.
    rig.co.settings.revoke(&cli_approval(0.0).key);
    assert!(is_wait(&rig.apply(cli(), Some("Helper CLI"))));
    rig.answer(ApprovalAnswer::Deny);
    assert!(rig.co.settings.approval_rows().is_empty());
}

#[test]
fn an_identity_is_worked_out_once_per_connection_and_label() {
    let mut rig = rig();
    assert!(is_wait(&rig.apply(cli(), Some("Helper CLI"))));
    rig.answer(ApprovalAnswer::Deny);
    // The facts change, but connection 2 with that label is already known.
    rig.co.settings.facts = Box::new(vizdaw_app::co_producer::NoClientFacts);
    assert!(is_wait(&rig.apply(cli(), Some("Helper CLI"))));
    assert_eq!(rig.wait().unwrap().pending.identity.kind(), "unverified");
    rig.answer(ApprovalAnswer::Deny);
    // Another label on the same connection is worked out again.
    assert!(is_wait(&rig.apply(cli(), Some("Other"))));
    assert_eq!(
        rig.wait().unwrap().pending.identity,
        ClientIdentity::Unknown
    );
}

/// A second document: the same fake makes it, so each rig document has
/// its own session.
fn second_doc(rig: &mut Rig) -> (DocId, Arc<FakeSession>) {
    let g = Arc::new(demo_fake());
    g.co_producer_begin("tidy".into()).unwrap();
    g.set_pending(Ok(PreviewRow {
        token: token(),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
    let opened = g.clone();
    let mut docs = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])) as Arc<dyn DocSession>)),
        {
            let first = rig.f.clone();
            let made = std::sync::Mutex::new(0);
            Box::new(move || {
                let mut n = made.lock().unwrap();
                *n += 1;
                Ok(if *n == 1 {
                    first.clone() as Arc<dyn DocSession>
                } else {
                    opened.clone() as Arc<dyn DocSession>
                })
            })
        },
        Box::new(|_| Ok(Arc::new(demo_fake()) as Arc<dyn DocSession>)),
    );
    let a = docs.new_demo().unwrap();
    let b = docs.new_demo().unwrap();
    rig.docs = docs;
    rig.id = a;
    g.clear_calls();
    rig.f.clear_calls();
    (b, g)
}

fn approve_on(rig: &mut Rig, doc: DocId) -> Result<Approve, ControlError> {
    let m = rig.docs.document_mut(doc).unwrap();
    approve(
        &mut rig.co,
        m,
        doc,
        token(),
        plan(),
        STAMP.into(),
        None,
        None,
    )
}

#[test]
fn a_wait_is_per_document() {
    let mut rig = rig();
    let (b, g) = second_doc(&mut rig);
    let a = rig.id;
    assert!(is_wait(&approve_on(&mut rig, a)));
    let busy = approve_on(&mut rig, a).unwrap_err();
    assert_eq!(busy.code, ErrorCode::Busy);
    assert_eq!(busy.message, ASKING_ALREADY);
    assert!(is_wait(&approve_on(&mut rig, b)));
    assert_eq!(rig.co.waiting.len(), 2);

    // A's song changes: A is refused, B still asks.
    let m = rig.docs.document_mut(a).unwrap();
    let mut snap = m.snapshot().clone();
    snap.version += 1;
    m.apply(snap);
    rig.check(NOW_MS);
    assert!(not_allowed(rig.co.waiting.get(&a).unwrap()));
    assert!(rig.docs.document(a).unwrap().co_producer_approval.is_none());
    assert_eq!(rig.forgotten(), [forget_line()]);
    assert!(active_wait(&rig.co, b).is_some());
    assert!(rig.docs.document(b).unwrap().co_producer_approval.is_some());
    assert!(
        !g.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_forget")),
        "B forgot nothing: {:?}",
        g.calls()
    );
}

#[test]
fn the_switch_off_refuses_every_wait() {
    let mut rig = rig();
    let (b, g) = second_doc(&mut rig);
    let a = rig.id;
    assert!(is_wait(&approve_on(&mut rig, a)));
    assert!(is_wait(&approve_on(&mut rig, b)));
    refuse_all(&mut rig.co, &mut rig.docs);
    for id in [a, b] {
        assert!(not_allowed(rig.co.waiting.get(&id).unwrap()));
        assert!(active_wait(&rig.co, id).is_none());
        assert!(
            rig.docs
                .document(id)
                .unwrap()
                .co_producer_approval
                .is_none()
        );
    }
    assert_eq!(rig.forgotten(), [forget_line()]);
    let g_forgot: Vec<_> = g
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("co_producer_forget"))
        .collect();
    assert_eq!(g_forgot, [forget_line()]);
    // A refused wait answers nothing more.
    assert!(matches!(
        rig.answer(ApprovalAnswer::Deny),
        Respond::Refused(NO_APPROVAL_WAITING)
    ));
    // A new apply on a refused document asks again.
    assert!(is_wait(&approve_on(&mut rig, a)));
}

/// Task 4's carry, fixed in Task 6: the sheet answers carry the wait's
/// token. A press from a sheet whose wait was refused and replaced
/// answers nothing; the new wait's own sheet still answers it.
#[test]
fn a_press_from_a_replaced_sheet_answers_nothing() {
    let mut rig = rig();
    assert!(is_wait(&rig.apply(None, None)));
    let old = rig.sheet().unwrap().token().to_owned();
    assert_eq!(old, token());
    let id = rig.id;
    refuse(&mut rig.co, id, rig.docs.document_mut(id));
    // A new apply on the same document, with its own token.
    let new_token = "d".repeat(32);
    let m = rig.docs.document_mut(id).unwrap();
    let asked = approve(
        &mut rig.co,
        m,
        id,
        new_token.clone(),
        plan(),
        STAMP.into(),
        None,
        None,
    );
    assert!(is_wait(&asked));
    assert_eq!(rig.sheet().unwrap().token(), new_token);
    let allow = ApprovalAnswer::Allow {
        always: false,
        confirmed: false,
    };
    // The old sheet's press: nothing.
    let doc = rig.docs.document_mut(id);
    assert_eq!(
        respond_to(&mut rig.co, id, &old, allow, doc),
        Respond::Refused(NO_APPROVAL_WAITING)
    );
    assert!(
        active_wait(&rig.co, id).is_some(),
        "the new wait still asks"
    );
    assert!(rig.sheet().is_some());
    // The new sheet's press answers its own wait.
    let doc = rig.docs.document_mut(id);
    match respond_to(&mut rig.co, id, &new_token, allow, doc) {
        Respond::Apply(w) => assert_eq!(w.token, new_token),
        other => panic!("not applied: {other:?}"),
    }
}

/// Hide and Lock Tracks, Task 7: a standing approval never answers for an
/// unlock, alone or among other changes; the sheet asks.
#[test]
fn a_standing_approval_never_unlocks_a_track() {
    let mut rig = rig();
    rig.store(known_approval(NOW_SECS));
    let row = |change: &str, composers_work| ChangeItemRow {
        thing: "Track 1, Groove".into(),
        change: change.into(),
        composers_work,
    };
    let standing = Approve::Run(CoProducerApproval::Standing);
    // The preview's flag decides, whatever the words say.
    for (items, asks) in [
        (vec![row("locked", true)], false),
        (vec![row("unlocked", true)], true),
        (vec![row("changed, though it is locked", true)], true),
        (vec![row("renamed to \"a, unlocked, b\"", true)], false),
    ] {
        rig.f.set_pending(Ok(PreviewRow {
            token: token(),
            needs_yes: true,
            always_asks: asks,
            items: items.clone(),
        }));
        let r = rig.apply(mcp(), Some("Helper Chat"));
        if asks {
            assert!(is_wait(&r), "{items:?}: {r:?}");
            assert!(rig.sheet().is_some());
            rig.answer(ApprovalAnswer::Deny);
        } else {
            assert_eq!(r.unwrap(), standing, "{items:?}");
        }
    }
}

/// The sheet shows 40 lines: an unlock is among them, whatever else the
/// request does before it.
#[test]
fn the_sheet_shows_every_unlock_of_a_long_list() {
    use vizdaw_app::co_producer::approval::PendingApproval;
    use vizdaw_ffi::co_producer_fixture::{flag, int};
    let s = vizdaw_ffi::Session::new_empty().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    for _ in 0..4 {
        s.new_track(seq, vizdaw_ffi::TrackKindRow::Midi, None)
            .unwrap();
    }
    let lanes: Vec<u64> = s.lanes(seq).unwrap().iter().map(|l| l.id).collect();
    let set = |lane: u64, name: &str, on: bool| PlannedRow {
        id: "track.set_flags".into(),
        args: vec![int("seq", seq), int("lane", lane), flag(name, on)],
    };
    for lane in &lanes[..3] {
        let lock = set(*lane, "locked", true);
        s.run_translated(lock.id, lock.args).unwrap();
    }
    let mut plan: Vec<PlannedRow> = (0..24).map(|i| set(lanes[3], "solo", i % 2 == 0)).collect();
    plan.extend(lanes[..3].iter().map(|l| set(*l, "locked", false)));
    let p = s.co_producer_preview(plan).unwrap();
    assert!(p.items.len() > 40, "{}", p.items.len());
    let pending = PendingApproval {
        doc: rig().id,
        identity: ClientIdentity::Unknown,
        label: None,
        items: p.items,
    };
    let lines = ApprovalSheetModel::new(pending, "Song".into(), token()).lines();
    assert_eq!(lines.len(), 41);
    for (i, line) in lines[..3].iter().enumerate() {
        assert!(line.starts_with(&format!("Track {}, ", i + 1)), "{lines:?}");
        assert!(line.ends_with(": unlocked"), "{lines:?}");
    }
}

/// Undo cannot bring a preset's file back, and it serves every song: a
/// standing approval does not answer for a rename or a delete.
#[test]
fn a_preset_file_is_asked_about_every_time() {
    let mut rig = rig();
    rig.store(known_approval(NOW_SECS));
    let row = |id: &str| PlannedRow {
        id: id.into(),
        args: Vec::new(),
    };
    let mut ask = |plan: Vec<PlannedRow>| {
        let doc = rig.docs.document_mut(rig.id).unwrap();
        let r = approve(
            &mut rig.co,
            doc,
            rig.id,
            token(),
            plan,
            STAMP.into(),
            Some("Helper Chat"),
            mcp().as_ref(),
        );
        let asked = rig.sheet().is_some();
        if asked {
            rig.answer(ApprovalAnswer::Deny);
        }
        (r.unwrap(), asked)
    };
    let standing = Approve::Run(CoProducerApproval::Standing);
    assert_eq!(ask(vec![row("mixer.load_preset")]), (standing, false));
    for file in ["mixer.rename_preset", "mixer.delete_preset"] {
        assert_eq!(ask(vec![row(file)]), (Approve::Wait, true), "{file}");
        let among = vec![row("mixer.set_strip"), row(file)];
        assert_eq!(ask(among), (Approve::Wait, true), "{file}");
    }
}
