//! The sheet's wording sweep (gap slice Task 20, spec §7): every command
//! of the translator table, on the fixture song, previews in plain words:
//! at least one item, never "other changes", never an internal id. Names
//! the composer or Co-Producer typed show through `shown_name`.
//!
//! `cases` covers only the translator table. The commands that
//! have a preview branch of their own (`OWN_BRANCHES`) are not the diff's
//! words; `co_producer_branches.rs` pins each one's sentence
//! (`branches_say_what_the_apply_will_do`), and the few hand-written plans
//! here check them for the same two rules.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, GAIN, flag, int, text};
use vizdaw_ffi::control::{ControlArg, ControlValue};
use vizdaw_ffi::{Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time; offline; the test plug-ins in the catalog.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_fake_synth(Some(0.0));
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn planned(id: &str, args: Vec<ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

/// The rules every item keeps: it says something, and shows no id.
fn plain(id: &str, p: &PreviewRow) {
    assert!(!p.items.is_empty(), "{id}: the sheet says nothing");
    for i in &p.items {
        assert_ne!(i.change, "other changes", "{id}: {i:?}");
        assert!(!says_id(&i.thing) && !says_id(&i.change), "{id}: {i:?}");
    }
}

/// Whether `words` has "ID" as a word of its own ("MIDI" is not one).
fn says_id(words: &str) -> bool {
    words
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case("id"))
}

#[test]
fn every_table_entry_says_what_it_does() {
    let _g = serial();
    let (s, fx) = fixture();
    for (id, plan) in co_producer_fixture::cases(&fx) {
        let p = s
            .co_producer_preview(plan)
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        plain(id, &p);
        s.co_producer_forget(p.token);
    }
}

#[test]
fn branches_say_something_plain() {
    let _g = serial();
    let (s, fx) = fixture();
    let plans = [
        ("plugins.set_enabled", {
            planned(
                "plugins.set_enabled",
                vec![text("plugin", GAIN), flag("on", false)],
            )
        }),
        (
            "locator.set",
            planned("locator.set", vec![int("index", 3), int("tick", 61_440)]),
        ),
        (
            "transport.set_punch",
            planned(
                "transport.set_punch",
                vec![int("start", 61_440), int("end", 122_880)],
            ),
        ),
        (
            "region.normalize",
            planned(
                "region.normalize",
                vec![
                    text("peak_db", "-1"),
                    text("events", &fx.own_region.to_string()),
                ],
            ),
        ),
        (
            "media.convert",
            planned("media.convert", vec![int("media", fx.own_media)]),
        ),
        (
            "file.project_settings",
            planned("file.project_settings", vec![text("rate", "44100")]),
        ),
    ];
    for (id, plan) in plans {
        let p = s
            .co_producer_preview(plan)
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        plain(id, &p);
        s.co_producer_forget(p.token);
    }
}

/// `plan` with its `name` argument replaced by `name`.
fn renamed(mut plan: Vec<PlannedRow>, name: &str) -> Vec<PlannedRow> {
    for row in &mut plan {
        for a in &mut row.args {
            if a.name == "name" {
                a.value = ControlValue::Text { value: name.into() };
            }
        }
    }
    plan
}

fn preview_of(s: &Session, plan: Vec<PlannedRow>) -> Result<PreviewRow, VizError> {
    s.co_producer_preview(plan)
}

#[test]
fn new_names_show_safely() {
    let _g = serial();
    let (s, fx) = fixture();
    let cases = co_producer_fixture::cases(&fx);
    let long = "x".repeat(500);
    for id in [
        "region.rename",
        "mixer.rename_strip",
        "track.rename_take",
        "sequence.rename",
        "media.rename",
    ] {
        let (_, plan) = cases
            .iter()
            .find(|(c, _)| *c == id)
            .unwrap_or_else(|| panic!("{id} is not a case"));
        for name in ["a\u{7}b", long.as_str()] {
            let p = match preview_of(&s, renamed(plan.clone(), name)) {
                Ok(p) => p,
                // A control character never reaches the song: the
                // translator refuses it, naming the parameter.
                Err(VizError::Model { message }) if name.contains('\u{7}') => {
                    assert!(message.contains("`name`"), "{id}: {message}");
                    continue;
                }
                Err(e) => panic!("{id} {name:?}: {e:?}"),
            };
            let shown = core_model::diff::shown_name(name);
            assert!(shown.chars().count() <= 60);
            // The name shows in `shown_name`'s form, in the item it makes.
            let said: Vec<&str> = p
                .items
                .iter()
                .flat_map(|i| [i.thing.as_str(), i.change.as_str()])
                .collect();
            assert!(
                said.iter().any(|w| w.contains(&shown)),
                "{id} {name:?}: {said:?}"
            );
            for w in said {
                assert!(!w.contains('\u{7}'), "{id}: control character in {w:?}");
                assert!(!w.contains(&"x".repeat(61)), "{id}: not cut: {w:?}");
            }
            s.co_producer_forget(p.token);
        }
    }
}
