//! The files VizDAW is asked to open: the file manager's and the Dock's
//! file URLs, and the command line's arguments (Swift `application(_:open:)`
//! and `LaunchArguments`, `S/VizDAWApp.swift:343-347,606-636`). Both are
//! untrusted: these only name a path, and File › Open's own open
//! ([`DocumentStore::open`]) decides what becomes of it.
//!
//! [`DocumentStore::open`]: crate::store::DocumentStore::open

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::store::{is_aaf, is_dawproject, is_midi, project_path};

/// The path a `file:` URL names: "file:///a%20b.mid" is "/a b.mid". `None`
/// for another scheme, another host, or a broken escape (one that is not
/// UTF-8 or holds a NUL too). A query or fragment is not part of it.
pub fn file_url_path(url: &str) -> Option<PathBuf> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let (host, path) = rest.split_at(rest.find('/')?);
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let path = path.split(['?', '#']).next()?;
    let path = unescaped(path)?;
    (!path.contains('\0')).then(|| PathBuf::from(path))
}

/// `text` with its `%XX` escapes decoded, once.
fn unescaped(text: &str) -> Option<String> {
    let digit = |b: Option<u8>| (b? as char).to_digit(16);
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let value = digit(bytes.next())? * 16 + digit(bytes.next())?;
            out.push(u8::try_from(value).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// The file an argument names: a path or file URL whose extension VizDAW
/// opens (`.vizdaw`, the four MIDI ones, `.dawproject`, `.aaf`), or a
/// `project.json` in a `.vizdaw` folder; made absolute against `cwd`.
/// `None` for anything else, and for whatever looks like an option.
pub fn argument_file(arg: &OsStr, cwd: &Path) -> Option<PathBuf> {
    if arg.is_empty() || arg.as_encoded_bytes().starts_with(b"-") {
        return None;
    }
    let path = match arg.to_str() {
        Some(text) if is_url(text) => file_url_path(text)?,
        _ => cwd.join(arg),
    };
    let opens = is_midi(&path)
        || is_dawproject(&path)
        || is_aaf(&path)
        || project_path(&path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("vizdaw"));
    opens.then_some(path)
}

/// `<scheme>://…`: a URL, never a relative path.
fn is_url(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    })
}
