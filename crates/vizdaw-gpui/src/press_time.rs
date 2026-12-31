//! When a key that plays in time was pressed: a looper's, or Tap Tempo's. A
//! press counts from the moment of its key event, not from when the app
//! gets to it, and a held key presses once. Tap's button is timed so too
//! ([`clicked`]).
//!
//! macOS: AppKit's current event has the time of the press and says whether
//! a key repeats. Its age against `NSProcessInfo.systemUptime` is taken from
//! the host clock.
//!
//! Linux gap: GPUI drops the time of an event and, on X11, does not say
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

/// A mouse press older than this has no true time: a made-up one can come
/// without any.
const OLDEST_CLICK: Duration = Duration::from_secs(2);

/// What the platform says about the key event being handled (in tests, the
/// mouse press too).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyFacts {
    /// How long ago it went down.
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
    Some(at(facts.age, now))
}

/// The host clock's time of the left mouse press being handled.
pub(crate) fn clicked(cx: &App) -> u64 {
    looper::host_ns(clicked_at(cx))
}

/// When the left mouse press being handled was made.
pub(crate) fn clicked_at(cx: &App) -> Instant {
    let age = match cx.try_global::<FactsSource>() {
        Some(f) => (f.0)().age,
        None => live_click(),
    };
    let now = Instant::now();
    now.checked_sub(click_age(age)).unwrap_or(now)
}

/// How long ago a mouse press said to be `age` old was: one older than
/// [`OLDEST_CLICK`] counts as now.
fn click_age(age: Duration) -> Duration {
    if age > OLDEST_CLICK {
        Duration::ZERO
    } else {
        age
    }
}

/// The host clock's time `age` before `now`.
fn at(age: Duration, now: Instant) -> u64 {
    looper::host_ns(now.checked_sub(age).unwrap_or(now))
}

/// AppKit's current event, if it is a `kind`, and how long ago it was.
#[cfg(target_os = "macos")]
fn current(
    kind: objc2_app_kit::NSEventType,
) -> Option<(objc2::rc::Retained<objc2_app_kit::NSEvent>, Duration)> {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSProcessInfo;

    let mtm = objc2::MainThreadMarker::new()?;
    let event = NSApplication::sharedApplication(mtm)
        .currentEvent()
        .filter(|e| e.r#type() == kind)?;
    let age = NSProcessInfo::processInfo().systemUptime() - event.timestamp();
    Some((event, Duration::try_from_secs_f64(age).unwrap_or_default()))
}

#[cfg(target_os = "macos")]
fn live() -> KeyFacts {
    current(objc2_app_kit::NSEventType::KeyDown).map_or_else(KeyFacts::default, |(e, age)| {
        KeyFacts {
            age,
            repeat: Some(e.isARepeat()),
        }
    })
}

#[cfg(target_os = "macos")]
fn live_click() -> Duration {
    current(objc2_app_kit::NSEventType::LeftMouseDown).map_or(Duration::ZERO, |(_, age)| age)
}

#[cfg(not(target_os = "macos"))]
fn live_click() -> Duration {
    Duration::ZERO
}

#[cfg(not(target_os = "macos"))]
fn live() -> KeyFacts {
    KeyFacts::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_without_a_true_time_counts_as_now() {
        let ms = Duration::from_millis;
        assert_eq!(click_age(ms(16)), ms(16));
        assert_eq!(click_age(OLDEST_CLICK), OLDEST_CLICK);
        assert_eq!(click_age(OLDEST_CLICK + ms(1)), Duration::ZERO);
        // An event at time 0: as old as the machine's uptime.
        assert_eq!(click_age(Duration::from_secs(800_000)), Duration::ZERO);
    }
}
