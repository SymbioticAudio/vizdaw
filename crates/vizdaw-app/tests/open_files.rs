//! The files VizDAW is asked to open: file URLs and arguments (slice 10q
//! Task 9; Swift `application(_:open:)` and `LaunchArguments`,
//! `S/VizDAWApp.swift:343-347,606-636`). Both are untrusted.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use vizdaw_app::open_files::{argument_file, file_url_path};

#[test]
fn file_urls_become_paths() {
    let p = |u: &str| file_url_path(u).map(|p| p.to_str().unwrap().to_owned());
    assert_eq!(
        p("file:///Users/a/My%20Song.vizdaw/").as_deref(),
        Some("/Users/a/My Song.vizdaw/")
    );
    assert_eq!(
        p("file:///tmp/50%25%20%C3%A9.mid").as_deref(),
        Some("/tmp/50% é.mid")
    );
    assert_eq!(p("file://localhost/a.aaf").as_deref(), Some("/a.aaf"));
    assert_eq!(p("file:///a%2").as_deref(), None);
    assert_eq!(p("file://other/a.mid"), None);
    assert_eq!(p("https://example.org/a.mid"), None);
}

#[test]
fn hostile_urls_are_no_path() {
    for url in [
        "",
        "file:",
        "file://",
        "file://localhost",
        "/a.mid",
        // Broken escapes: not hexadecimal, a sign, half a character.
        "file:///a%zz.mid",
        "file:///a%+1.mid",
        "file:///a%é.mid",
        "file:///a%",
        // Not UTF-8, and a NUL.
        "file:///a%FF.mid",
        "file:///a%00.mid",
        "file://user@localhost/a.mid",
        "javascript:alert(1).mid",
    ] {
        assert_eq!(file_url_path(url), None, "{url}");
    }
    // Decoded once, so an escaped escape stays text; a query or fragment
    // is not the file's name.
    assert_eq!(
        file_url_path("file:///a%252e.mid"),
        Some(PathBuf::from("/a%2e.mid"))
    );
    assert_eq!(
        file_url_path("FILE:///a.mid?x=b.vizdaw#c"),
        Some(PathBuf::from("/a.mid"))
    );
    assert_eq!(
        file_url_path("file:///a%3Fb%23.mid"),
        Some(PathBuf::from("/a?b#.mid"))
    );
}

#[test]
fn arguments_that_name_files_are_kept() {
    let f = |a: &str| argument_file(OsStr::new(a), Path::new("/home/me"));
    assert_eq!(f("Song.vizdaw"), Some("/home/me/Song.vizdaw".into()));
    assert_eq!(f("/x/a.MID"), Some("/x/a.MID".into()));
    assert_eq!(
        f("/x/S.vizdaw/project.json"),
        Some("/x/S.vizdaw/project.json".into())
    );
    assert_eq!(
        f("file:///x/a%20b.dawproject"),
        Some("/x/a b.dawproject".into())
    );
    for other in [
        "-psn_0_123",
        "--demo",
        "YES",
        "notes.txt",
        "/x/project.json",
        "",
    ] {
        assert_eq!(f(other), None, "{other}");
    }
}

#[test]
fn every_extension_open_takes_is_an_argument() {
    let f = |a: &str| argument_file(OsStr::new(a), Path::new("/home/me"));
    for name in [
        "a.vizdaw",
        "a.mid",
        "a.midi",
        "a.smf",
        "a.midi2",
        "a.dawproject",
        "a.aaf",
    ] {
        assert_eq!(f(name), Some(Path::new("/home/me").join(name)), "{name}");
    }
    // From inside the project's folder.
    assert_eq!(
        argument_file(OsStr::new("project.json"), Path::new("/x/S.vizdaw")),
        Some("/x/S.vizdaw/project.json".into())
    );
    // `%` in a plain path is not an escape.
    assert_eq!(f("50%25 é.mid"), Some("/home/me/50%25 é.mid".into()));
}

#[test]
fn options_and_other_urls_are_never_files() {
    let f = |a: &str| argument_file(OsStr::new(a), Path::new("/x/S.vizdaw"));
    for other in [
        "-a.mid",
        "--control=/tmp/a.mid",
        "--open=Song.vizdaw",
        "-",
        // Nothing stands for the working directory's project.
        "",
        "https://example.org/a.mid",
        "file://other/a.mid",
        "file:///a%00.mid",
    ] {
        assert_eq!(f(other), None, "{other}");
    }
    // A path may hold "://" after its first folder.
    assert_eq!(f("/y/b://c.mid"), Some("/y/b://c.mid".into()));
}
