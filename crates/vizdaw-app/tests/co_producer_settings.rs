//! Co-Producer in the app (slice 10l Task 1; Swift `CoProducerSettingsTests`,
//! `CoProducerClientsTests`, `StandInFoldersTests`): the switch and what
//! it persists, who is asking, the standing approvals, and the stand-in
//! folders of songs never saved. No socket, no keychain, no real process.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vizdaw_app::Prefs;
use vizdaw_app::co_producer::clients::{MAX_CHAIN, clean_launch};
use vizdaw_app::co_producer::settings::{
    APPROVAL_WAIT, APPROVALS_EMPTY, APPROVALS_TITLE, KEY, OFF_MARKER, OFF_SENTENCE, ON_SENTENCE,
    SOCKET_NAME,
};
use vizdaw_app::co_producer::{
    ApprovalStore, ClientIdentity, CoProducerSettings, CodeFacts, MemoryApprovalStore,
    NoClientFacts, StandInFolders, StandingApproval, byte_count_file, make_private, parse_nul_list,
    parse_proc_args, parse_proc_stat, shown, standing_approval_for, support_path, unsigned_facts,
};
use vizdaw_app::testing::{FakeClientFacts as F, FakeSink};
use vizdaw_ffi::VizError;
use vizdaw_ffi::control::PeerRow;
use vizdaw_ffi::session::CopiesSizeRow;
use vizdaw_ffi::stand_ins::StandIn;

const SUPPORT: &str = "/tmp/vizdaw-co-producer-settings-test";
#[cfg(unix)]
const SOCKET: &str = "/tmp/vizdaw-co-producer-settings-test/co-producer.sock";
/// Windows: the socket is in the local `VizDAW\control` folder
/// (`core_control::co_producer_socket_path`), under this test process's
/// own per-user folders.
#[cfg(windows)]
const SOCKET: WindowsSocket = WindowsSocket;

#[cfg(windows)]
struct WindowsSocket;

#[cfg(windows)]
impl std::fmt::Display for WindowsSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        vizdaw_app::testing::isolate_user_folders();
        let p = core_control::co_producer_socket_path(Path::new(SUPPORT)).unwrap();
        write!(f, "{}", p.display())
    }
}

fn settings(prefs: &mut Prefs, sink: &FakeSink) -> CoProducerSettings {
    // Windows: the socket's folder is under the test's own per-user
    // folders, never the user's profile.
    vizdaw_app::testing::isolate_user_folders();
    CoProducerSettings::new(
        prefs,
        PathBuf::from(SUPPORT),
        Box::new(sink.clone()),
        Box::new(NoClientFacts),
        Box::new(MemoryApprovalStore::new()),
        HashMap::new(),
    )
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn tail(v: &[String], n: usize) -> Vec<&str> {
    v[v.len() - n..].iter().map(String::as_str).collect()
}

#[test]
fn constants_are_swifts() {
    assert_eq!(KEY, "coProducer");
    assert_eq!(SOCKET_NAME, "co-producer.sock");
    assert_eq!(OFF_MARKER, "co-producer.off");
    assert_eq!(APPROVALS_TITLE, "Apps that may change songs without asking");
    assert_eq!(APPROVALS_EMPTY, "None. VizDAW asks before every change.");
    assert_eq!(APPROVAL_WAIT.as_secs(), 600);
    assert_eq!(vizdaw_app::co_producer::settings::IDLE_MS, 300_000);
}

#[test]
fn off_by_default_and_persists() {
    let mut prefs = Prefs::in_memory();
    let sink = FakeSink::new();
    let mut s = settings(&mut prefs, &sink);
    assert!(!s.on());
    assert_eq!(sink.calls(), ["markOff true"]);
    assert_eq!(
        s.status(),
        "Co-Producer is off: your assistant cannot reach VizDAW."
    );
    assert_eq!(s.status(), OFF_SENTENCE);

    assert!(!s.set_on(true, &mut prefs));
    assert!(s.on());
    assert_eq!(prefs.raw(KEY), Some(&serde_json::json!(true)));
    assert_eq!(
        tail(&sink.calls(), 2),
        ["markOff false", &format!("start {SOCKET}")]
    );
    assert_eq!(
        s.status(),
        "Co-Producer is on: your assistant can reach VizDAW through vizdaw-mcp."
    );
    assert_eq!(s.status(), ON_SENTENCE);
    assert_eq!(s.problem(), None);

    let sink2 = FakeSink::new();
    let mut again = settings(&mut prefs, &sink2);
    assert!(again.on());
    assert_eq!(sink2.calls(), ["markOff false", &format!("start {SOCKET}")]);

    assert!(again.set_on(false, &mut prefs), "the caller ends requests");
    assert!(!again.on());
    assert_eq!(prefs.raw(KEY), Some(&serde_json::json!(false)));
    assert_eq!(tail(&sink2.calls(), 2), ["stop", "markOff true"]);
    // Off again: nothing to end.
    assert!(!again.set_on(false, &mut prefs));
}

#[test]
fn quit_stops_and_leaves_the_marker() {
    let mut prefs = Prefs::in_memory();
    prefs.set_raw(KEY, serde_json::json!(true)).unwrap();
    let sink = FakeSink::new();
    let mut s = settings(&mut prefs, &sink);
    assert!(s.on());
    assert!(s.quit(), "requests end");
    assert!(!s.on());
    assert_eq!(sink.calls().last().map(String::as_str), Some("stop"));
    assert_eq!(prefs.raw(KEY), Some(&serde_json::json!(true)), "kept on");
    assert!(!s.quit());
}

#[test]
fn a_failed_start_says_why_and_stays_off() {
    let mut prefs = Prefs::in_memory();
    let sink = FakeSink::new();
    sink.set_start_problem(Some("the folder belongs to another user"));
    let mut s = settings(&mut prefs, &sink);
    s.set_on(true, &mut prefs);
    assert!(!s.on());
    assert_eq!(
        s.problem(),
        Some("Co-Producer could not start: the folder belongs to another user")
    );
    assert_eq!(s.status(), OFF_SENTENCE);
    // The off marker is back, and the next launch does not try again.
    assert_eq!(
        sink.calls().last().map(String::as_str),
        Some("markOff true")
    );
    assert_eq!(prefs.raw(KEY), Some(&serde_json::json!(false)));
    // A later start that works clears the problem.
    sink.set_start_problem(None);
    s.set_on(true, &mut prefs);
    assert!(s.on());
    assert_eq!(s.problem(), None);
}

#[test]
fn a_damaged_setting_reads_as_off() {
    let mut prefs = Prefs::in_memory();
    prefs.set_raw(KEY, serde_json::json!("yes")).unwrap();
    let sink = FakeSink::new();
    let s = settings(&mut prefs, &sink);
    assert!(!s.on());
    assert!(!sink.calls().iter().any(|c| c.starts_with("start")));
}

/// The socket folder is the one vizdaw-mcp derives, or screenshots are
/// refused.
#[test]
#[cfg_attr(
    windows,
    ignore = "macOS and Linux folders under HOME; Windows: tests/user_folders.rs"
)]
fn the_support_folder_is_vizdaw_mcps() {
    let default = if cfg!(target_os = "macos") {
        "/Users/x/Library/Application Support/VizDAW"
    } else {
        "/Users/x/.local/share/vizdaw"
    };
    assert_eq!(
        support_path(&env(&[("HOME", "/Users/x")])),
        Some(PathBuf::from(default))
    );
    assert_eq!(
        support_path(&env(&[
            ("HOME", "/Users/x"),
            ("VIZDAW_SUPPORT_DIR", "/tmp/s")
        ])),
        Some(PathBuf::from("/tmp/s"))
    );
    // vizdaw-mcp refuses both of these, so the app has no folder to match.
    assert_eq!(
        support_path(&env(&[("HOME", "/Users/x"), ("VIZDAW_SUPPORT_DIR", "rel")])),
        None
    );
    assert_eq!(support_path(&env(&[("HOME", "rel")])), None);
    assert_eq!(support_path(&env(&[])), None);
}

#[test]
fn the_copies_line_counts_open_saved_projects() {
    let mut prefs = Prefs::in_memory();
    let mut s = settings(&mut prefs, &FakeSink::new());
    // Two saved projects and one that cannot be read; an untitled song is
    // never asked.
    s.read_copies([
        Ok(CopiesSizeRow {
            count: 2,
            bytes: 1_500_000,
        }),
        Ok(CopiesSizeRow {
            count: 1,
            bytes: 250_000,
        }),
        Err(VizError::Model {
            message: "gone".into(),
        }),
    ]);
    assert_eq!(s.copies_line(), "Saved copies in open projects: 3 (1.8 MB)");
}

#[test]
fn test_hooks_and_the_approval_wait() {
    let mut prefs = Prefs::in_memory();
    let mut s = settings(&mut prefs, &FakeSink::new());
    assert!(!s.test_hooks());
    assert_eq!(s.approval_wait(), APPROVAL_WAIT);
    // The shortened wait works only with the hooks.
    s.env = env(&[("VIZDAW_APPROVAL_WAIT_MS", "2000")]);
    assert_eq!(s.approval_wait(), APPROVAL_WAIT);
    s.env = env(&[
        ("VIZDAW_TEST_HOOKS", "1"),
        ("VIZDAW_APPROVAL_WAIT_MS", "2000"),
    ]);
    assert!(s.test_hooks());
    assert_eq!(s.approval_wait().as_millis(), 2000);
    // Never under a second, never over the full wait, junk is the full wait.
    s.env = env(&[("VIZDAW_TEST_HOOKS", "1"), ("VIZDAW_APPROVAL_WAIT_MS", "5")]);
    assert_eq!(s.approval_wait().as_millis(), 1000);
    s.env = env(&[
        ("VIZDAW_TEST_HOOKS", "1"),
        ("VIZDAW_APPROVAL_WAIT_MS", "600001"),
    ]);
    assert_eq!(s.approval_wait(), APPROVAL_WAIT);
    s.env = env(&[
        ("VIZDAW_TEST_HOOKS", "1"),
        ("VIZDAW_APPROVAL_WAIT_MS", "600000"),
    ]);
    assert_eq!(s.approval_wait(), APPROVAL_WAIT);
    s.env = env(&[
        ("VIZDAW_TEST_HOOKS", "1"),
        ("VIZDAW_APPROVAL_WAIT_MS", "soon"),
    ]);
    assert_eq!(s.approval_wait(), APPROVAL_WAIT);
    s.env = env(&[("VIZDAW_TEST_HOOKS", "yes")]);
    assert!(!s.test_hooks());
}

// --- who is asking ---------------------------------------------------

fn known() -> ClientIdentity {
    ClientIdentity::Known {
        key: "ABCDE12345:com.example.chat".into(),
        team: F::TEAM.into(),
        identifier: "com.example.chat".into(),
        name: "Helper Chat".into(),
    }
}

fn decide(f: &F, peer: Option<PeerRow>, label: Option<&str>) -> ClientIdentity {
    ClientIdentity::decide(peer.as_ref(), label, f)
}

fn decide_mcp(f: &F) -> ClientIdentity {
    decide(f, Some(F::peer_row(F::MCP_PID, 1)), Some("Helper Chat"))
}

fn unverified(path: &str, label: Option<&str>) -> ClientIdentity {
    ClientIdentity::Unverified {
        key: format!("{path}\n{}", label.unwrap_or("")),
        path: path.into(),
        label: label.map(str::to_owned),
    }
}

fn edit(f: &mut F, pid: i32, change: impl FnOnce(&mut CodeFacts)) {
    change(f.processes.get_mut(&pid).unwrap());
}

fn approval(key: &str, verified: bool) -> StandingApproval {
    StandingApproval {
        granted: 1_794_830_400.0,
        identifier: None,
        key: key.into(),
        label: None,
        name: "x".into(),
        path: None,
        team: None,
        verified,
    }
}

fn chat_approval() -> StandingApproval {
    StandingApproval {
        identifier: Some("com.example.chat".into()),
        name: "Helper Chat".into(),
        team: Some(F::TEAM.into()),
        ..approval("signed:ABCDE12345:com.example.chat", true)
    }
}

fn cli_approval() -> StandingApproval {
    StandingApproval {
        label: Some("Helper CLI".into()),
        name: "Helper CLI".into(),
        path: Some(F::CLI_PATH.into()),
        ..approval(&format!("unverified:{}\nHelper CLI", F::CLI_PATH), false)
    }
}

#[test]
fn a_signed_host_is_known() {
    let id = decide_mcp(&F::good_chain());
    assert_eq!(id, known());
    assert_eq!(
        id.key().as_deref(),
        Some("signed:ABCDE12345:com.example.chat")
    );
    assert_eq!(id.kind(), "known");
    // The label never keys or names a known app.
    let g = F::good_chain();
    assert_eq!(
        decide(&g, Some(F::peer_row(F::MCP_PID, 1)), Some("Something Else")),
        known()
    );
    assert_eq!(decide(&g, Some(F::peer_row(F::MCP_PID, 1)), None), known());
    // Without a display name: the bundle's own name.
    let mut f = F::good_chain();
    f.names.clear();
    assert_eq!(decide_mcp(&f), known());
}

#[test]
fn unverified_parents_are_never_known() {
    let helper_path = F::HELPER_PATH;
    let mcp_path = F::mcp(1).path.unwrap();
    let check = |why: &str, host: &str, change: &dyn Fn(&mut F)| {
        let mut f = F::good_chain();
        change(&mut f);
        let id = decide_mcp(&f);
        assert_eq!(id, unverified(host, Some("Helper Chat")), "{why}: {id:?}");
        assert_eq!(
            id.key(),
            Some(format!("unverified:{host}\nHelper Chat")),
            "{why}"
        );
        assert_eq!(id.kind(), "unverified");
        assert_eq!(id.path(), Some(host));
    };
    let helper = |why: &str, change: &dyn Fn(&mut F)| check(why, helper_path, change);
    let other_hash = || Some(F::OTHER_HASH.to_vec());

    // A peer that is not VizDAW's own vizdaw-mcp: the host is the peer.
    check("another cdhash", &mcp_path, &|f| {
        f.peers.insert(
            F::MCP_PID,
            F::mcp(F::HELPER_PID).with(|c| c.cdhash = other_hash()),
        );
    });
    check("a raw client", "/usr/local/bin/raw-client", &|f| {
        f.peers.insert(
            F::MCP_PID,
            CodeFacts::fake(
                F::MCP_PID,
                F::APP_PID,
                Some(F::TEAM),
                Some("com.example.chat"),
                Some("/usr/local/bin/raw-client"),
                &["raw-client"],
            )
            .with(|c| c.cdhash = other_hash()),
        );
    });
    check("no code", &mcp_path, &|f| {
        f.peers.insert(
            F::MCP_PID,
            F::mcp(F::HELPER_PID).with(|c| {
                c.valid = false;
                c.cdhash = None;
            }),
        );
    });
    check("an invalid signature with our hash", &mcp_path, &|f| {
        f.peers
            .insert(F::MCP_PID, F::mcp(F::HELPER_PID).with(|c| c.valid = false));
    });
    check("VizDAW has no hash of its own", &mcp_path, &|f| {
        f.mcp_hash = None
    });

    // The parent chain.
    helper("an unsigned parent", &|f| {
        edit(f, F::HELPER_PID, |c| {
            c.valid = false;
            c.team = None;
            c.cdhash = None;
        })
    });
    helper("an ad-hoc parent", &|f| {
        edit(f, F::HELPER_PID, |c| c.team = None)
    });
    check("a platform shell", "/bin/zsh", &|f| {
        edit(f, F::HELPER_PID, |c| {
            c.team = None;
            c.identifier = Some("com.example.zsh".into());
            c.path = Some("/bin/zsh".into());
        })
    });
    helper("an invalid signature in the chain", &|f| {
        edit(f, F::APP_PID, |c| c.valid = false)
    });
    check("reparented to launchd", "/sbin/launchd", &|f| {
        f.peers.insert(F::MCP_PID, F::mcp(1));
    });
    helper("mixed teams", &|f| {
        // The app, then a shell, then the same team's helper.
        f.processes.insert(
            350,
            CodeFacts::fake(
                350,
                F::APP_PID,
                None,
                Some("com.example.zsh"),
                Some("/bin/zsh"),
                &["-zsh"],
            ),
        );
        edit(f, F::HELPER_PID, |c| c.parent = 350);
    });
    helper("another team in the chain", &|f| {
        edit(f, F::HELPER_PID, |c| c.team = Some("ZZZZZ99999".into()))
    });
    helper("a top that is no app", &|f| {
        edit(f, F::APP_PID, |c| c.app_bundle = None)
    });
    helper("a top whose parent is not 1", &|f| {
        edit(f, F::APP_PID, |c| c.parent = 2)
    });
    helper("a top with no identifier", &|f| {
        edit(f, F::APP_PID, |c| c.identifier = None)
    });
    helper("not hardened", &|f| {
        edit(f, F::APP_PID, |c| c.hardened = false)
    });
    helper("a helper not hardened", &|f| {
        edit(f, F::HELPER_PID, |c| c.hardened = false)
    });
    helper("get-task-allow", &|f| {
        edit(f, F::HELPER_PID, |c| c.get_task_allow = true)
    });
    for bad in [
        "DYLD_INSERT_LIBRARIES=/tmp/x.dylib",
        "ELECTRON_RUN_AS_NODE=1",
        "NODE_OPTIONS=--require /tmp/x.js",
        "--inspect=9229",
        "--remote-debugging-port=1",
        "--inspect-brk",
        "DYLD_LIBRARY_PATH=/tmp",
    ] {
        helper(&format!("launched with {bad}"), &|f| {
            edit(f, F::APP_PID, |c| c.launch.push(bad.into()))
        });
        helper(&format!("a helper launched with {bad}"), &|f| {
            edit(f, F::HELPER_PID, |c| c.launch.push(bad.into()))
        });
    }
    helper("a launch list that cannot be read", &|f| {
        edit(f, F::APP_PID, |c| c.launch.clear())
    });
    helper("the app's pid was reused", &|f| {
        f.later_start.insert(F::APP_PID, 9);
    });
    helper("the helper's pid was reused", &|f| {
        f.later_start.insert(F::HELPER_PID, 9);
    });
    helper("the peer restarted", &|f| {
        f.later_start.insert(F::MCP_PID, 9);
    });
    helper("a chain longer than 32", &|f| {
        // 40 helpers of the same team between vizdaw-mcp and the app.
        let template = f.processes[&F::HELPER_PID].clone();
        let mut parent = F::APP_PID;
        for i in 0..40 {
            let pid = 1_000 + i;
            f.processes.insert(
                pid,
                template.clone().with(|c| {
                    c.pid = pid;
                    c.parent = parent;
                }),
            );
            parent = pid;
        }
        edit(f, F::HELPER_PID, |c| c.parent = parent);
    });
    assert_eq!(MAX_CHAIN, 32);
    helper("a chain that loops", &|f| {
        edit(f, F::APP_PID, |c| c.parent = F::HELPER_PID)
    });
    // The label is half the key.
    let mut soft = F::good_chain();
    edit(&mut soft, F::APP_PID, |c| c.hardened = false);
    let id = decide(&soft, Some(F::peer_row(F::MCP_PID, 1)), None);
    assert_eq!(id, unverified(helper_path, None));
    assert_eq!(id.key(), Some(format!("unverified:{helper_path}\n")));
}

#[test]
fn clean_launch_reads_the_launch_list() {
    assert!(clean_launch(&["x".into(), "HOME=/h".into()]));
    assert!(!clean_launch(&[]));
    assert!(!clean_launch(&["x".into(), "NODE_OPTIONS=1".into()]));
}

#[test]
fn nobody_it_can_name_is_unknown() {
    let g = F::good_chain();
    assert_eq!(
        decide(&g, None, Some("Helper Chat")),
        ClientIdentity::Unknown
    );
    assert_eq!(ClientIdentity::Unknown.key(), None);
    assert_eq!(ClientIdentity::Unknown.kind(), "unknown");
    assert_eq!(ClientIdentity::Unknown.path(), None);
    let short = PeerRow {
        conn: 1,
        audit_token: vec![1, 2, 3],
    };
    assert_eq!(decide(&g, Some(short), None), ClientIdentity::Unknown);
    assert_eq!(
        decide(&g, Some(F::peer_row(4_242, 1)), None),
        ClientIdentity::Unknown,
        "a peer that is gone"
    );
    let mut f = F::good_chain();
    f.peers.insert(
        F::MCP_PID,
        F::mcp(F::HELPER_PID).with(|c| {
            c.cdhash = Some(F::OTHER_HASH.to_vec());
            c.path = None;
        }),
    );
    assert_eq!(
        decide_mcp(&f),
        ClientIdentity::Unknown,
        "a raw client whose path cannot be read"
    );
    let mut g = F::good_chain();
    edit(&mut g, F::HELPER_PID, |c| {
        c.team = None;
        c.path = None;
    });
    assert_eq!(
        decide_mcp(&g),
        ClientIdentity::Unknown,
        "a host whose path cannot be read"
    );
    let mut h = F::good_chain();
    h.processes.remove(&F::HELPER_PID);
    assert_eq!(
        decide_mcp(&h),
        ClientIdentity::Unknown,
        "a parent that is gone"
    );
}

#[test]
fn forged_client_info_is_only_a_label() {
    // The helper's team is gone, so the chain does not verify.
    let mut f = F::good_chain();
    edit(&mut f, F::HELPER_PID, |c| c.team = None);
    let id = decide_mcp(&f);
    assert_eq!(id, unverified(F::HELPER_PATH, Some("Helper Chat")));
    // An approval for the app it claims to be does not apply.
    let all = [chat_approval()];
    assert_eq!(standing_approval_for(&id, &all), None);
    // Nor does one that a forged label of a known app would match.
    assert_eq!(
        id.key(),
        Some(format!("unverified:{}\nHelper Chat", F::HELPER_PATH))
    );
}

#[test]
fn the_kinds_never_cross() {
    // An unverified approval naming exactly the good chain's app.
    let app_approval = StandingApproval {
        path: Some(F::APP_PATH.into()),
        ..approval(&format!("unverified:{}\nHelper Chat", F::APP_PATH), false)
    };
    assert_eq!(
        standing_approval_for(&decide_mcp(&F::good_chain()), &[app_approval]),
        None,
        "a verified app never picks up an unverified approval"
    );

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
    edit(&mut shell, F::APP_PID, |c| c.parent = 350);
    let id = decide_mcp(&shell);
    assert_eq!(id.kind(), "unverified");
    assert_eq!(standing_approval_for(&id, &[chat_approval()]), None);

    // Path and label both match, or nothing does.
    let pa = approval("unverified:/p\nA", false);
    let all = [pa.clone()];
    assert_eq!(
        standing_approval_for(&unverified("/p", Some("A")), &all),
        Some(&pa)
    );
    assert_eq!(
        standing_approval_for(&unverified("/p", Some("B")), &all),
        None
    );
    assert_eq!(
        standing_approval_for(&unverified("/q", Some("A")), &all),
        None
    );
    assert_eq!(standing_approval_for(&unverified("/p", None), &all), None);
    assert_eq!(standing_approval_for(&ClientIdentity::Unknown, &all), None);
    // Hand-made entries whose flag and key disagree match nothing.
    assert_eq!(
        standing_approval_for(
            &unverified("/p", Some("A")),
            &[approval("unverified:/p\nA", true)]
        ),
        None
    );
    assert_eq!(
        standing_approval_for(
            &known(),
            &[approval("signed:ABCDE12345:com.example.chat", false)]
        ),
        None
    );
    assert_eq!(
        standing_approval_for(&known(), &[approval("ABCDE12345:com.example.chat", true)]),
        None
    );
    let good = approval("signed:ABCDE12345:com.example.chat", true);
    assert_eq!(
        standing_approval_for(&known(), &[pa, good.clone()]),
        Some(&good)
    );
    // An unverified identity whose path holds a forged "signed:" text.
    let forged = ClientIdentity::Unverified {
        key: "x".into(),
        path: "x".into(),
        label: None,
    };
    assert_eq!(
        standing_approval_for(&forged, &[approval("signed:x", true)]),
        None
    );
}

fn settings_with(store: MemoryApprovalStore) -> CoProducerSettings {
    vizdaw_app::testing::isolate_user_folders();
    let mut prefs = Prefs::in_memory();
    CoProducerSettings::new(
        &mut prefs,
        PathBuf::from(SUPPORT),
        Box::new(FakeSink::new()),
        Box::new(F::good_chain()),
        Box::new(store),
        HashMap::new(),
    )
}

#[test]
fn revoked_approval_asks_again() {
    let mut s = settings_with(MemoryApprovalStore::new());
    s.grant(chat_approval());
    s.grant(cli_approval());
    // Both apply as a standing approval.
    let chat = decide_mcp(&F::good_chain());
    let cli = decide(
        &F::good_chain(),
        Some(F::peer_row(F::CLI_PID, 2)),
        Some("Helper CLI"),
    );
    assert_eq!(cli, unverified(F::CLI_PATH, Some("Helper CLI")));
    let found = |s: &CoProducerSettings, id: &ClientIdentity| {
        standing_approval_for(id, &s.approvals.load()).is_some()
    };
    assert!(found(&s, &chat) && found(&s, &cli));

    // Settings lists both; only the unverified one says so.
    s.read_approvals();
    let texts: Vec<_> = s.approval_rows().iter().map(|r| r.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Helper Chat — team ABCDE12345 · com.example.chat · since 2026-11-16",
            "Helper CLI — unverified · /usr/local/bin/helper-cli · since 2026-11-16",
        ]
    );
    assert!(!s.approval_rows()[0].accessibility.contains("unverified"));
    assert!(s.approval_rows()[1].accessibility.contains("unverified"));

    // Revoke the verified one: it asks; the other still applies.
    s.revoke("signed:ABCDE12345:com.example.chat");
    assert!(!found(&s, &chat));
    assert!(found(&s, &cli));

    // Revoke the unverified one too.
    s.revoke(&cli_approval().key);
    assert!(!found(&s, &cli));
    assert!(s.approval_rows().is_empty());

    // Revoke All empties the store.
    s.grant(cli_approval());
    s.read_approvals();
    assert_eq!(s.approval_rows().len(), 1);
    s.revoke_all();
    assert!(s.approvals.load().is_empty());
    assert!(s.approval_rows().is_empty());
}

#[test]
fn grant_replaces_the_same_key() {
    let mut s = settings_with(MemoryApprovalStore::new());
    s.grant(cli_approval());
    s.grant(StandingApproval {
        name: "Renamed".into(),
        ..cli_approval()
    });
    let all = s.approvals.load();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].name, "Renamed");
}

#[test]
fn an_unreadable_store_asks() {
    let store = MemoryApprovalStore::new();
    *store.data.lock().unwrap() = Some(b"{not json".to_vec());
    assert!(store.load().is_empty());
    let s = settings_with(store);
    assert_eq!(
        standing_approval_for(&decide_mcp(&F::good_chain()), &s.approvals.load()),
        None
    );
}

#[test]
fn approvals_round_trip_as_json() {
    let a = StandingApproval {
        granted: 1_000.0,
        label: Some("A".into()),
        name: "A".into(),
        path: Some("/p".into()),
        ..approval("unverified:/p\nA", false)
    };
    let store = MemoryApprovalStore::new();
    store.save(std::slice::from_ref(&a)).unwrap();
    assert_eq!(store.load(), std::slice::from_ref(&a));
    assert!(StandingApproval::decode_all(b"").is_empty());
    assert!(StandingApproval::decode_all(br#"[{"key": 1}]"#).is_empty());
    // Sorted keys, and nothing written for what is absent.
    let json = String::from_utf8(StandingApproval::encode_all(&[a]).unwrap()).unwrap();
    assert_eq!(
        json,
        r#"[{"granted":1000.0,"key":"unverified:/p\nA","label":"A","name":"A","path":"/p","verified":false}]"#
    );
}

#[test]
fn the_approval_rows_read_as_swifts() {
    let mut s = settings_with(MemoryApprovalStore::new());
    s.grant(chat_approval());
    s.grant(StandingApproval {
        label: Some("e2e".into()),
        name: "e2e".into(),
        path: Some("/usr/bin/node".into()),
        ..approval("unverified:/usr/bin/node\ne2e", false)
    });
    s.grant(StandingApproval {
        path: Some("/a\u{202E}b".into()),
        ..approval("unverified:/a\u{202E}b\n", false)
    });
    s.read_approvals();
    let rows = s.approval_rows();
    assert_eq!(rows[0].id, "signed:ABCDE12345:com.example.chat");
    assert_eq!(
        rows[0].text,
        "Helper Chat — team ABCDE12345 · com.example.chat · since 2026-11-16"
    );
    assert_eq!(rows[0].accessibility, rows[0].text);
    assert_eq!(
        rows[1].text,
        "e2e — unverified · /usr/bin/node · since 2026-11-16"
    );
    assert_eq!(
        rows[1].accessibility,
        "e2e, unverified, /usr/bin/node, since 2026-11-16"
    );
    // No label: the path names it; the bidi control shows as a space.
    assert_eq!(rows[2].text, "/a b — unverified · /a b · since 2026-11-16");
    assert_eq!(shown("a\u{202E}b\u{7}c\u{2028}d"), "a b c d");
    assert_eq!(shown("plain é"), "plain é");
}

// --- the platform readers' pure parts --------------------------------

#[test]
fn proc_parsers_read_what_the_os_writes() {
    let mut buf = 2i32.to_ne_bytes().to_vec();
    buf.extend(b"/bin/x\0\0\0\0");
    buf.extend(b"x\0--a\0HOME=/h\0");
    assert_eq!(parse_proc_args(&buf), ["x", "--a", "HOME=/h"]);
    assert!(parse_proc_args(&[1, 0, 0]).is_empty());
    // An empty string after the arguments ends the environment.
    let mut ended = 1i32.to_ne_bytes().to_vec();
    ended.extend(b"/bin/x\0\0x\0A=1\0\0B=2\0");
    assert_eq!(parse_proc_args(&ended), ["x", "A=1"]);

    // The name may hold spaces and parentheses: fields count from the last ")".
    let stat = "4242 (a) b) S 17 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10 18446744073709551615";
    assert_eq!(parse_proc_stat(stat), Some((17, 987_654)));
    assert_eq!(parse_proc_stat("4242 (a) S 17"), None);
    assert_eq!(parse_proc_stat("no parenthesis"), None);

    assert_eq!(parse_nul_list(b"a\0b\0\0"), ["a", "b"]);
    assert!(parse_nul_list(b"").is_empty());
}

/// A process with no code signature to check (Linux, Ruling 8): its path,
/// parent, start and launch list, never valid and with no team or cdhash,
/// so `decide` can only make it unverified.
#[test]
fn unsigned_facts_are_never_valid() {
    let stat = "4242 (x y) S 17 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000";
    let f = unsigned_facts(
        4242,
        Some("/usr/bin/x".into()),
        stat,
        b"x\0--a\0",
        b"HOME=/h\0",
    )
    .unwrap();
    assert_eq!((f.pid, f.parent, f.started), (4242, 17, 987_654));
    assert_eq!(f.path.as_deref(), Some("/usr/bin/x"));
    assert_eq!(f.launch, ["x", "--a", "HOME=/h"]);
    assert!(!f.valid && !f.hardened && !f.get_task_allow);
    assert_eq!(
        (f.team, f.identifier, f.cdhash, f.app_bundle),
        (None, None, None, None)
    );
    // An unreadable stat is no process; an unreadable path is no path.
    assert_eq!(unsigned_facts(4242, None, "garbage", b"", b""), None);
    assert_eq!(
        unsigned_facts(4242, None, stat, b"", b"").unwrap().path,
        None
    );
}

/// A store says what it is; memory unless it is the platform's.
#[test]
fn the_memory_store_says_memory() {
    assert_eq!(MemoryApprovalStore::new().kind(), "memory");
}

#[test]
fn make_private_refuses_and_sets_0700() {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("a/b");
    assert_eq!(make_private(&dir), None);
    #[cfg(unix)]
    {
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        // Again, on a folder that is looser: tightened.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(make_private(&dir), None);
        assert_eq!(mode(&dir), 0o700);
    }
    // Windows: a private access list; a folder made with the usual
    // (inherited) one is narrowed to it.
    #[cfg(windows)]
    {
        core_fsafe::verify_private_dir(&dir).unwrap();
        let open = tmp.path().join("open");
        std::fs::create_dir(&open).unwrap();
        assert_eq!(make_private(&open), None);
        core_fsafe::verify_private_dir(&open).unwrap();
    }
    // A file in the way is said, not hidden.
    let file = tmp.path().join("f");
    std::fs::write(&file, b"x").unwrap();
    assert!(make_private(&file.join("sub")).is_some());
}

// --- the stand-in folders --------------------------------------------

fn stand_in(id: &str, bytes: u64) -> StandIn {
    StandIn {
        id: id.into(),
        bytes,
        modified: 1,
    }
}

fn model(rows: Vec<StandIn>, open: &[&str]) -> StandInFolders {
    let open: Vec<String> = open.iter().map(|s| (*s).to_owned()).collect();
    let mut m = StandInFolders::new(
        PathBuf::from("/tmp/vizdaw-stand-ins-test"),
        Box::new(move || Ok(open.clone())),
    );
    m.list = Box::new(move || Ok(rows.clone()));
    m
}

#[test]
fn line_hidden_when_none() {
    let mut m = model(vec![], &[]);
    m.refresh();
    assert_eq!(m.line(), None);
    // Songs open right now do not count either.
    let mut open = model(vec![stand_in("a", 10)], &["a"]);
    open.refresh();
    assert_eq!(open.line(), None);
    assert_eq!(
        m.folder(),
        PathBuf::from("/tmp/vizdaw-stand-ins-test/Co-Producer/Untitled")
    );
}

#[test]
fn line_counts_and_sizes() {
    let mut m = model(
        vec![
            stand_in("a", 1_500_000),
            stand_in("b", 500_000),
            stand_in("c", 9),
        ],
        &["c"],
    );
    m.refresh();
    let size = byte_count_file(2_000_000);
    assert_eq!(size, "2 MB");
    assert_eq!(
        m.line().as_deref(),
        Some("Notes and copies kept for 2 unsaved songs (2 MB)")
    );
    assert_eq!(
        m.confirm_message(),
        "Delete the notes and copies Co-Producer kept for 2 songs that were never saved?"
    );
    let mut one = model(vec![stand_in("a", 1)], &[]);
    one.refresh();
    assert_eq!(
        one.confirm_message(),
        "Delete the notes and copies Co-Producer kept for 1 song that was never saved?"
    );
    assert_eq!(
        one.line().as_deref(),
        Some("Notes and copies kept for 1 unsaved song (1 byte)")
    );
}

#[test]
fn delete_asks_with_the_open_songs_and_reads() {
    use std::sync::{Arc, Mutex};
    let mut m = model(vec![stand_in("a", 1)], &["z"]);
    let asked: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let log = asked.clone();
    m.delete = Box::new(move |open| {
        log.lock().unwrap().push(open);
        Ok(1)
    });
    m.refresh();
    m.confirming = true;
    m.delete_all();
    assert_eq!(*asked.lock().unwrap(), [vec!["z".to_owned()]]);
    assert!(!m.confirming);
}

#[test]
fn a_failed_delete_is_said() {
    let mut m = model(vec![stand_in("a", 1)], &[]);
    m.delete = Box::new(|_| {
        Err(VizError::Model {
            message: "nope".into(),
        })
    });
    m.refresh();
    m.delete_all();
    assert_eq!(
        m.problem(),
        Some("Could not delete the notes and copies: nope")
    );
}

#[test]
fn an_id_read_failure_deletes_nothing() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut m = StandInFolders::new(
        PathBuf::from("/tmp/vizdaw-stand-ins-test"),
        Box::new(|| {
            Err(VizError::Model {
                message: "busy".into(),
            })
        }),
    );
    m.list = Box::new(|| Ok(vec![stand_in("a", 1)]));
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    m.delete = Box::new(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        Ok(1)
    });
    m.delete_all();
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert_eq!(
        m.problem(),
        Some("Couldn't check which songs are open, so nothing was deleted.")
    );
    assert_eq!(m.line(), None);
}

#[test]
fn byte_count_reads_as_foundations() {
    for (bytes, text) in [
        (0, "Zero KB"),
        (1, "1 byte"),
        (9, "9 bytes"),
        (12_345, "12 KB"),
        (1_500_000, "1.5 MB"),
        (2_000_000, "2 MB"),
        (1_234_567_890, "1.23 GB"),
    ] {
        assert_eq!(byte_count_file(bytes), text, "{bytes}");
    }
    // Rounding up into the next unit.
    assert_eq!(byte_count_file(999_900), "1 MB");
}
