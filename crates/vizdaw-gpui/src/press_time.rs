//! When a key that plays in time was pressed: a looper's, or Tap Tempo's. A
//! press counts from the moment of its key event, not from when the app
//! gets to it, and a held key presses once.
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
use vizdaw_app::looper;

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
    /// The keys that pressed a timed command and are not up yet, and when each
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

/// The host clock's time of the press by the key that is going down, or by
/// a menu item or button (now). None for a held key's repeat.
pub(crate) fn down(cx: &mut App) -> Option<u64> {
    let facts = match cx.try_global::<FactsSource>() {
        Some(f) => (f.0)(),
        None => live(),
    };
    let now = Instant::now();
    let keys = cx.default_global::<Keys>();
    let seen = keys.down.take().and_then(|key| keys.held.insert(key, now));
    let recent = seen.is_some_and(|t| now.duration_since(t) < REPEATS_WITHIN);
    if facts.repeat.unwrap_or(recent) {
        return None;
    }
    let pressed = now.checked_sub(facts.age).unwrap_or(now);
    Some(looper::host_ns(pressed))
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
