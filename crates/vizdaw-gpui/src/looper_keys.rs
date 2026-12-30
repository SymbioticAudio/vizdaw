//! The looper's commands from the computer's keyboard and from a learned
//! MIDI control. A press counts from the moment of its key event or its
//! MIDI message, not from when the app gets to it, and a held key presses
//! once.
//!
//! macOS: AppKit's current event has the time of the key and says whether
//! it repeats. Its age against `NSProcessInfo.systemUptime` is taken from
//! the host clock.
//!
//! Linux gap: GPUI drops the time of a key event and, on X11, does not say
//! that it repeats. A press there counts from when GPUI hands it over, and
//! a key counts as held until it is up, or until no repeat came for
//! [`REPEATS_WITHIN`] (its release was lost).

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Global, KeyUpEvent};
use vizdaw_app::{DocId, looper};

use crate::app_state::AppState;

/// A held key repeats sooner than this, its first repeat too.
const REPEATS_WITHIN: Duration = Duration::from_millis(1_500);

/// What the platform says about the key event being handled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyFacts {
    /// How long ago the key went down.
    pub age: Duration,
    /// Whether it is a held key's repeat; none: it does not say.
    pub repeat: Option<bool>,
}

struct FactsSource(Rc<dyn Fn() -> KeyFacts>);

impl Global for FactsSource {}

/// Answers for the platform (tests).
#[doc(hidden)]
pub fn set_key_facts(facts: impl Fn() -> KeyFacts + 'static, cx: &mut App) {
    cx.set_global(FactsSource(Rc::new(facts)));
}

#[derive(Default)]
struct Keys {
    /// The key that is going down.
    down: Option<String>,
    /// The keys that pressed a looper and are not up yet, and when each
    /// came last.
    held: HashMap<String, Instant>,
}

impl Global for Keys {}

/// Notes each key before it becomes a command.
pub(crate) fn install(cx: &mut App) {
    cx.intercept_keystrokes(|e, _, cx| {
        cx.default_global::<Keys>().down = Some(e.keystroke.key.to_lowercase());
    })
    .detach();
}

/// A key went up in one of the document's windows.
pub(crate) fn up(e: &KeyUpEvent, cx: &mut App) {
    if cx.has_global::<Keys>() {
        let key = e.keystroke.key.to_lowercase();
        cx.global_mut::<Keys>().held.remove(&key);
    }
}

/// A window lost the keyboard: a key let go elsewhere still counts as up.
pub(crate) fn all_up(cx: &mut App) {
    if cx.has_global::<Keys>() {
        cx.global_mut::<Keys>().held.clear();
    }
}

/// Runs looper command `id` on `doc` for the key that is going down, or
/// for a button of the transport bar.
pub(crate) fn down(id: &str, doc: DocId, cx: &mut App) {
    let facts = match cx.try_global::<FactsSource>() {
        Some(f) => (f.0)(),
        None => live(),
    };
    let now = Instant::now();
    let keys = cx.default_global::<Keys>();
    let seen = keys.down.take().and_then(|key| keys.held.insert(key, now));
    let recent = seen.is_some_and(|t| now.duration_since(t) < REPEATS_WITHIN);
    if facts.repeat.unwrap_or(recent) {
        return;
    }
    let pressed = now.checked_sub(facts.age).unwrap_or(now);
    run(id, doc, Some(looper::host_ns(pressed)), cx);
}

/// Runs looper command `id` on `doc`, pressed at `host_time_ns` (none:
/// now); a refusal is the document's status line.
pub(crate) fn run(id: &str, doc: DocId, host_time_ns: Option<u64>, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        s.store.with_document(doc, |d, _| {
            let _ = looper::run_key(id, host_time_ns, d);
        });
    });
}

#[cfg(target_os = "macos")]
fn live() -> KeyFacts {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEventType};
    use objc2_foundation::NSProcessInfo;

    let event = MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent())
        .filter(|e| e.r#type() == NSEventType::KeyDown);
    let Some(event) = event else {
        return KeyFacts::default();
    };
    let age = NSProcessInfo::processInfo().systemUptime() - event.timestamp();
    KeyFacts {
        age: Duration::try_from_secs_f64(age).unwrap_or_default(),
        repeat: Some(event.isARepeat()),
    }
}

#[cfg(not(target_os = "macos"))]
fn live() -> KeyFacts {
    KeyFacts::default()
}
