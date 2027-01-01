//! The plug-in browser model, the browser's picks and the instrument menu
//! (Swift `PluginBrowserTests` :16-38; `MixerModelTests` :166-395;
//! `MixerStripTests` `theEqSlotLoadsBypassesAndEmpties` :100,
//! `pickingTheEqAlreadyInTheSlotSendsNothing` :160).

mod support;

use std::sync::Arc;

use support::{FakeSession, dest_row, lane_row, mixer_fake, slot_row, strip_row};
use vizdaw_app::DocumentModel;
use vizdaw_app::alerts::error_message;
use vizdaw_app::commands::perform_from_menu;
use vizdaw_app::mixer::{
    BrowserTarget, InstrumentMenuItem, MixerModel, MixerPlacement, NEW_INSTRUMENT_FAILED,
};
use vizdaw_app::plugin_browser::{NO_MATCH, NO_PLUGINS, PluginBrowserModel, SEARCH};
use vizdaw_app::plugins::AppPlugins;
use vizdaw_app::testing::{FakeCatalog, catalog_row};
use vizdaw_app::view::{PANE_NO_MIXER, PANE_NO_STRIP, pane_insert_plugin, pane_insert_target};
use vizdaw_ffi::mixer::StripKindRow;
use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow};
use vizdaw_ffi::{CatalogRowFfi, PluginKindTag, PluginStatusRow, VizError};

fn row(id: &str, name: &str, vendor: &str, kind: PluginKindTag) -> CatalogRowFfi {
    let mut r = catalog_row(
        name,
        vendor,
        PluginFormatTag::Clap,
        kind,
        PluginStatusRow::Ok,
    );
    r.plugin.id = id.into();
    r
}

fn status_row(id: &str, name: &str, kind: PluginKindTag, status: PluginStatusRow) -> CatalogRowFfi {
    let mut r = catalog_row(name, "A", PluginFormatTag::Clap, kind, status);
    r.plugin.id = id.into();
    r
}

/// Swift `PluginBrowserTests.rows`.
fn rows() -> Vec<CatalogRowFfi> {
    let mut delay = row("aufx/dely/appl", "AUDelay", "Apple", PluginKindTag::Effect);
    delay.plugin.format = PluginFormatTag::Au;
    vec![
        row("m.glide", "Glide", "the maker", PluginKindTag::Instrument),
        row("v.zeta", "zeta", "Vendor", PluginKindTag::Effect),
        row("v.alpha", "Alpha", "Vendor", PluginKindTag::Effect),
        row("x.loose", "Loose", "", PluginKindTag::Effect),
        delay,
    ]
}

fn pref(id: &str, name: &str, vendor: &str) -> PluginRefRow {
    PluginRefRow {
        format: PluginFormatTag::Clap,
        id: id.into(),
        name: name.into(),
        vendor: vendor.into(),
        version: "1".into(),
    }
}

fn make_with(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let mut d = DocumentModel::new(f.clone()).unwrap();
    assert!(d.ensure_mixer());
    (f, d)
}

fn mx<R>(d: &mut DocumentModel, f: impl FnOnce(&mut MixerModel, &mut DocumentModel) -> R) -> R {
    d.with_mixer(f).expect("a mixer")
}

fn model_err(m: &str) -> VizError {
    VizError::Model { message: m.into() }
}

fn none() -> AppPlugins {
    AppPlugins::default()
}

fn names(groups: &[(String, Vec<CatalogRowFfi>)]) -> Vec<String> {
    groups
        .iter()
        .flat_map(|(_, r)| r.iter().map(|x| x.plugin.name.clone()))
        .collect()
}

/// What the browser lists for `search`, every folder open: the makers of
/// each format.
fn listed(m: &PluginBrowserModel, search: &str) -> Vec<(String, Vec<CatalogRowFfi>)> {
    m.folders(search, &[])
        .into_iter()
        .flat_map(|f| f.makers)
        .collect()
}

// PluginBrowserTests.

#[test]
fn groups_by_vendor_with_other_last() {
    let g = PluginBrowserModel::group(&rows(), "");
    let vendors: Vec<&str> = g.iter().map(|(v, _)| v.as_str()).collect();
    assert_eq!(vendors, ["Apple", "the maker", "Vendor", "Other"]);
    assert_eq!(names(&g[2..3]), ["Alpha", "zeta"]);
}

#[test]
fn search_matches_name_vendor_or_id_in_any_case() {
    let vendors = |q: &str| -> Vec<String> {
        PluginBrowserModel::group(&rows(), q)
            .into_iter()
            .map(|(v, _)| v)
            .collect()
    };
    assert_eq!(vendors("GLIDE"), ["the maker"]);
    assert_eq!(
        names(&PluginBrowserModel::group(&rows(), " vendor ")).len(),
        2
    );
    assert_eq!(
        names(&PluginBrowserModel::group(&rows(), "dely"))
            .first()
            .map(String::as_str),
        Some("AUDelay")
    );
    assert!(PluginBrowserModel::group(&rows(), "nothing").is_empty());
}

#[test]
fn the_model_lists_its_kind_only() {
    let cat = Arc::new(FakeCatalog::with_rows(rows()));
    let mut plugins = AppPlugins::new(cat.clone());
    plugins.start(false);
    let m = PluginBrowserModel::new(
        PluginKindTag::Instrument,
        plugins.browser(PluginKindTag::Instrument),
    );
    assert_eq!(m.kind, PluginKindTag::Instrument);
    assert_eq!(names(&listed(&m, "")), ["Glide"]);
    assert!(listed(&m, "zzz").is_empty());
    // Swift's strings (`PluginBrowserView.swift:16,19-22`).
    assert_eq!(SEARCH, "Search");
    assert_eq!(m.empty_text("zzz"), NO_MATCH);
    assert_eq!(m.empty_text(" "), NO_PLUGINS);
    assert_eq!(
        NO_PLUGINS,
        "No plugins found. Scan in Window > Plugin Manager."
    );
    assert_eq!(NO_MATCH, "No match.");
}

#[test]
fn a_vst3_row_reads_vst3() {
    let mut r = row("v.3", "Three", "V", PluginKindTag::Effect);
    r.plugin.format = PluginFormatTag::Vst3;
    assert_eq!(PluginBrowserModel::format(&r), "VST3");
    r.plugin.format = PluginFormatTag::Au;
    assert_eq!(PluginBrowserModel::format(&r), "AU");
    r.plugin.format = PluginFormatTag::Clap;
    assert_eq!(PluginBrowserModel::format(&r), "CLAP");
}

// MixerModelTests.

#[test]
fn the_browser_pick_goes_where_it_was_opened() {
    let (f, mut d) = make_with(mixer_fake());
    let p = pref("m.glide", "Glide", "the maker");
    mx(&mut d, |m, d| {
        m.open_browser(
            BrowserTarget::Insert { strip: 1 },
            MixerPlacement::Window,
            &none(),
        );
        assert_eq!(m.browser_target(), Some(BrowserTarget::Insert { strip: 1 }));
        assert!(m.shows_browser(MixerPlacement::Window));
        assert!(!m.shows_browser(MixerPlacement::Pane));
        m.pick(d, &p);
        m.open_browser(BrowserTarget::Instrument, MixerPlacement::Window, &none());
        assert!(m.browser_target().unwrap().wants_instrument());
        m.pick(d, &p);
        m.open_browser(
            BrowserTarget::Destination(7),
            MixerPlacement::Window,
            &none(),
        );
        m.pick(d, &p);
        assert_eq!(m.browser_target(), None);
        assert!(m.browser().is_none());
    });
    assert_eq!(
        f.calls(),
        [
            "add_insert(1,None,m.glide)",
            "add_plugin_instrument(Glide,m.glide)",
            "set_destination_plugin(7,m.glide)"
        ]
    );
    assert!(!BrowserTarget::Insert { strip: 1 }.wants_instrument());
    assert!(BrowserTarget::Destination(7).wants_instrument());
    assert!(!BrowserTarget::Eq { strip: 1 }.wants_instrument());
    assert!(d.alert.is_none());
    // A pick with no browser open sends nothing.
    mx(&mut d, |m, d| assert_eq!(m.pick(d, &p), None));
    assert_eq!(f.calls().len(), 3);
}

/// "Synth One" by Acme as a VST3, a CLAP and an AU (one id in two of
/// them), and the VST3-only "Keys" by Beta.
fn one_name_in_three_formats(kind: PluginKindTag) -> Vec<CatalogRowFfi> {
    let mut rows = vec![];
    for (format, id) in [
        (PluginFormatTag::Vst3, "acme.one"),
        (PluginFormatTag::Clap, "acme.one"),
        (PluginFormatTag::Au, "aumu/one1/acme"),
    ] {
        let mut r = row(id, "Synth One", "Acme", kind);
        r.plugin.format = format;
        rows.push(r);
    }
    let mut keys = row("beta.keys", "Keys", "Beta", kind);
    keys.plugin.format = PluginFormatTag::Vst3;
    rows.push(keys);
    rows
}

/// The menu's checked plug-ins' ids.
fn checked(menu: &vizdaw_app::mixer::InstrumentMenu) -> Vec<&str> {
    menu.folders
        .iter()
        .flat_map(|f| &f.makers)
        .flat_map(|m| &m.choices)
        .filter(|c| c.checked)
        .map(|c| c.plugin.id.as_str())
        .collect()
}

/// Owner 2026-12-02: one folder per format, AU, CLAP then VST3; the loaded
/// plug-in is checked in its own format's folder only.
#[test]
fn the_instrument_menu_has_a_folder_per_format() {
    let rows = one_name_in_three_formats(PluginKindTag::Instrument);
    let current = rows[1].plugin.clone();
    let menu = MixerModel::instrument_menu(&rows, Some(&current));
    let titles: Vec<String> = menu.items().iter().map(|i| i.title().to_owned()).collect();
    assert_eq!(
        titles,
        [
            "Open Editor",
            "",
            "AU Plug-ins",
            "CLAP Plug-ins",
            "VST3 Plug-ins"
        ]
    );
    let mut makers = vec![];
    for f in &menu.folders {
        for m in &f.makers {
            let [c] = &m.choices[..] else { panic!("{m:?}") };
            makers.push((f.format, m.vendor.as_str(), c.checked));
        }
    }
    use PluginFormatTag::{Au, Clap, Vst3};
    assert_eq!(
        makers,
        [
            (Au, "Acme", false),
            (Clap, "Acme", true),
            (Vst3, "Acme", false),
            (Vst3, "Beta", false),
        ]
    );
    // A format with no instrument has no folder.
    let vst3 = MixerModel::instrument_menu(&rows[..1], None);
    assert_eq!(vst3.folders.len(), 1);
    assert_eq!(vst3.items()[2].title(), "VST3 Plug-ins");
}

/// The browser's sections: the formats' folders, open unless closed; a
/// search shows every match of every format whatever the folders' state.
#[test]
fn the_browser_groups_by_format_and_a_search_opens_every_folder() {
    let m = PluginBrowserModel::new(
        PluginKindTag::Effect,
        one_name_in_three_formats(PluginKindTag::Effect),
    );
    let shown = |search: &str, closed: &[PluginFormatTag]| -> Vec<(&'static str, bool, usize)> {
        m.folders(search, closed)
            .into_iter()
            .map(|f| {
                let rows = f.makers.iter().map(|(_, r)| r.len()).sum();
                (f.title(), f.open, rows)
            })
            .collect()
    };
    assert_eq!(
        shown("", &[]),
        [
            ("AU Plug-ins", true, 1),
            ("CLAP Plug-ins", true, 1),
            ("VST3 Plug-ins", true, 2)
        ]
    );
    let closed = [PluginFormatTag::Au, PluginFormatTag::Vst3];
    assert_eq!(
        shown(" ", &closed),
        [
            ("AU Plug-ins", false, 1),
            ("CLAP Plug-ins", true, 1),
            ("VST3 Plug-ins", false, 2)
        ]
    );
    assert_eq!(
        shown("one", &closed),
        [
            ("AU Plug-ins", true, 1),
            ("CLAP Plug-ins", true, 1),
            ("VST3 Plug-ins", true, 1)
        ]
    );
    assert_eq!(shown("keys", &closed), [("VST3 Plug-ins", true, 1)]);
    assert!(m.folders("nothing", &closed).is_empty());
    // Return's pick: the only plug-in in sight.
    assert_eq!(
        m.only_match("one", &closed),
        None,
        "one name, three formats"
    );
    assert_eq!(m.only_match("keys", &closed).unwrap().name, "Keys");
    assert_eq!(
        m.only_match("", &closed).unwrap().format,
        PluginFormatTag::Clap
    );
    assert_eq!(m.only_match("", &[]), None);
}

#[test]
fn the_instrument_menu_groups_by_maker_and_marks_the_current_plugin() {
    let rows = vec![
        row("b.2", "Zeta", "beta", PluginKindTag::Instrument),
        row("a.1", "Mono", "Alpha", PluginKindTag::Instrument),
        row("b.1", "alpha", "beta", PluginKindTag::Instrument),
        row("n.1", "Loose", "", PluginKindTag::Instrument),
    ];
    let current = rows[2].plugin.clone();
    let menu = MixerModel::instrument_menu(&rows, Some(&current));
    // One format: one folder, the makers inside it.
    let [folder] = &menu.folders[..] else {
        panic!("{:?}", menu.folders)
    };
    assert_eq!(folder.format, PluginFormatTag::Clap);
    let vendors: Vec<&str> = folder.makers.iter().map(|m| m.vendor.as_str()).collect();
    assert_eq!(vendors, ["Alpha", "beta", "Other"]);
    let beta: Vec<&str> = folder.makers[1]
        .choices
        .iter()
        .map(|c| c.plugin.name.as_str())
        .collect();
    assert_eq!(beta, ["alpha", "Zeta"]);
    assert_eq!(checked(&menu), ["b.1"]);
    // "Open Editor" first, enabled with a plug-in loaded, then a separator.
    let items = menu.items();
    assert_eq!(items[0], InstrumentMenuItem::OpenEditor { enabled: true });
    assert_eq!(items[1], InstrumentMenuItem::Separator);
    assert_eq!(items.len(), 2 + 1);
    assert_eq!(items[2].title(), "CLAP Plug-ins");
    assert!(items[2].enabled());
    assert_eq!(
        InstrumentMenuItem::OpenEditor { enabled: true }.title(),
        "Open Editor"
    );
    let plain = MixerModel::instrument_menu(&rows, None);
    assert!(checked(&plain).is_empty());
    assert_eq!(
        plain.items()[0],
        InstrumentMenuItem::OpenEditor { enabled: false }
    );
}

#[test]
fn the_instrument_menu_leaves_out_effects_and_disabled_plugins() {
    let rows = vec![
        status_row("e", "Verb", PluginKindTag::Effect, PluginStatusRow::Ok),
        status_row(
            "d",
            "Off",
            PluginKindTag::Instrument,
            PluginStatusRow::Disabled,
        ),
        status_row(
            "m",
            "Gone",
            PluginKindTag::Instrument,
            PluginStatusRow::Missing,
        ),
        status_row("k", "Keys", PluginKindTag::Instrument, PluginStatusRow::Ok),
    ];
    let mut off_but_ok = status_row("o", "Odd", PluginKindTag::Instrument, PluginStatusRow::Ok);
    off_but_ok.enabled = false;
    let mut all = rows.clone();
    all.push(off_but_ok);
    let menu = MixerModel::instrument_menu(&all, None);
    let makers = &menu.folders[0].makers;
    let vendors: Vec<&str> = makers.iter().map(|m| m.vendor.as_str()).collect();
    assert_eq!((menu.folders.len(), &vendors[..]), (1, &["A"][..]));
    let ids: Vec<&str> = makers[0]
        .choices
        .iter()
        .map(|c| c.plugin.id.as_str())
        .collect();
    assert_eq!(ids, ["k"]);
    let empty = MixerModel::instrument_menu(&[], None);
    assert!(empty.folders.is_empty());
    assert_eq!(
        empty.items(),
        [
            InstrumentMenuItem::OpenEditor { enabled: false },
            InstrumentMenuItem::Separator,
            InstrumentMenuItem::NoInstruments,
        ]
    );
    assert_eq!(
        InstrumentMenuItem::NoInstruments.title(),
        "No Plugin Instruments"
    );
    assert!(!InstrumentMenuItem::NoInstruments.enabled());
    assert!(
        MixerModel::instrument_menu(&rows[..1], None)
            .folders
            .is_empty()
    );
}

#[test]
fn picking_an_instrument_replaces_it_in_that_destination() {
    let (f, mut d) = make_with(mixer_fake());
    let mut strip = strip_row(5, "Keys", StripKindRow::Instrument { dest: 7 });
    strip.instrument = Some(slot_row(50, "Old"));
    let new = pref("m.glide", "Glide", "the maker");
    mx(&mut d, |m, d| m.pick_instrument(d, &new, &strip));
    assert_eq!(f.calls(), ["set_destination_plugin(7,m.glide)"]);
    assert!(d.alert.is_none());
}

#[test]
fn replacing_the_instrument_renames_the_strip_and_the_track_destination_at_once() {
    let f = mixer_fake();
    f.set_destinations(vec![dest_row(4, "Built-in Synth")]);
    let mut l = lane_row(30, "Chords", false);
    l.midi_dest = Some(4);
    l.destination = Some("Built-in Synth".into());
    f.set_lanes(3, vec![l]);
    let (f, mut d) = make_with(f);
    assert_eq!(d.selected_seq(), Some(3));
    assert_eq!(d.lanes()[0].destination.as_deref(), Some("Built-in Synth"));
    let new = pref("u.pend", "Pendulate", "V");
    let slot = mx(&mut d, |m, d| {
        let synth = m.strip(1).cloned().unwrap();
        m.pick_instrument(d, &new, &synth)
    });
    // No refresh call: everything already shows the plug-in's name.
    {
        let m = d.mixer().unwrap();
        let s = m
            .strips()
            .find(|s| s.kind == StripKindRow::Instrument { dest: 4 })
            .unwrap();
        assert_eq!(
            (s.name.as_str(), s.kind_label.as_str()),
            ("Pendulate", "Pendulate")
        );
        assert_eq!(s.instrument.as_ref().unwrap().plugin.name, "Pendulate");
        assert_eq!(slot, s.instrument.as_ref().map(|x| x.id));
        assert_eq!(m.destinations()[0].name, "Pendulate");
    }
    assert_eq!(d.lanes()[0].destination.as_deref(), Some("Pendulate"));
    // A renamed destination keeps the user's name.
    let mut dest = d.mixer().unwrap().destinations()[0].clone();
    dest.name = "Lead".into();
    f.set_destinations(vec![dest]);
    let mut l = d.lanes()[0].clone();
    l.destination = Some("Lead".into());
    f.set_lanes(3, vec![l]);
    let other = pref("u.other", "Other", "V");
    mx(&mut d, |m, d| {
        m.pick_instrument_on_destination(d, &other, 4)
    });
    assert_eq!(d.mixer().unwrap().destinations()[0].name, "Lead");
    assert_eq!(d.lanes()[0].destination.as_deref(), Some("Lead"));
    assert!(d.alert.is_none());
}

#[test]
fn a_pick_returns_the_new_slot_to_open_and_a_failure_returns_none() {
    let f = mixer_fake();
    f.set_destinations(vec![dest_row(4, "Built-in Synth")]);
    let (f, mut d) = make_with(f);
    let new = pref("u.pend", "Pendulate", "V");
    let synth = d.mixer().unwrap().strip(1).cloned().unwrap();
    assert_eq!(
        mx(&mut d, |m, d| m.pick_instrument(d, &new, &synth)),
        Some(904)
    );
    // The same plug-in again: no change, nothing to open.
    assert_eq!(
        mx(&mut d, |m, d| m.pick_instrument_on_destination(d, &new, 4)),
        None
    );
    f.set_call_error("set_destination_plugin", Some(model_err("load failed")));
    let other = pref("u.other", "Other", "V");
    assert_eq!(
        mx(&mut d, |m, d| m
            .pick_instrument_on_destination(d, &other, 4)),
        None
    );
    assert_eq!(d.alert.as_ref().unwrap().title, "Instrument Failed");
}

#[test]
fn picking_the_loaded_instrument_or_on_a_non_instrument_strip_does_nothing() {
    let (f, mut d) = make_with(mixer_fake());
    let mut strip = strip_row(5, "Keys", StripKindRow::Instrument { dest: 7 });
    strip.instrument = Some(slot_row(50, "Old"));
    let loaded = strip.instrument.as_ref().unwrap().plugin.clone();
    let bus = strip_row(6, "Bus", StripKindRow::Bus);
    mx(&mut d, |m, d| {
        assert_eq!(m.pick_instrument(d, &loaded, &strip), None);
        assert_eq!(m.pick_instrument(d, &loaded, &bus), None);
        assert_eq!(m.instrument_destination(&bus), None);
    });
    assert!(f.calls().is_empty());
    assert!(d.alert.is_none());
}

#[test]
fn a_destinations_instrument_is_replaced_unless_it_is_the_loaded_one() {
    let f = mixer_fake();
    let old = pref("u.old", "Old", "V");
    let mut seven = dest_row(7, "Old");
    seven.plugin = Some(old.clone());
    f.set_destinations(vec![seven, dest_row(4, "Built-in Synth")]);
    let (f, mut d) = make_with(f);
    let new = pref("m.glide", "Glide", "the maker");
    mx(&mut d, |m, d| {
        m.pick_instrument_on_destination(d, &old, 7);
        assert!(f.calls().is_empty());
        m.pick_instrument_on_destination(d, &new, 7);
        m.pick_instrument_on_destination(d, &old, 4);
        assert_eq!(m.instrument_plugin_of_destination(7), Some(&new));
        assert_eq!(m.instrument_plugin_of_destination(4), Some(&old));
    });
    assert_eq!(
        f.calls(),
        [
            "set_destination_plugin(7,m.glide)",
            "set_destination_plugin(4,u.old)"
        ]
    );
}

#[test]
fn a_failing_instrument_pick_alerts() {
    let (f, mut d) = make_with(mixer_fake());
    f.set_call_error("set_destination_plugin", Some(model_err("no such plugin")));
    let strip = strip_row(5, "Keys", StripKindRow::Instrument { dest: 7 });
    let got = mx(&mut d, |m, d| {
        m.pick_instrument(d, &pref("x", "X", "V"), &strip)
    });
    assert_eq!(got, None);
    let a = d.alert.as_ref().unwrap();
    assert_eq!(a.title, "Instrument Failed");
    assert_eq!(a.message, "no such plugin");
}

#[test]
fn browser_models_are_reused_while_open_and_reset_on_close() {
    let cat = Arc::new(FakeCatalog::with_rows(rows()));
    let mut plugins = AppPlugins::new(cat.clone());
    plugins.start(false);
    let (_f, mut d) = make_with(mixer_fake());
    mx(&mut d, |m, _| {
        assert!(m.browser().is_none());
        m.open_browser(BrowserTarget::Instrument, MixerPlacement::Window, &plugins);
        let a = m.browser().unwrap() as *const PluginBrowserModel;
        assert_eq!(names(&listed(m.browser().unwrap(), "")), ["Glide"]);
        // A scan adds a plug-in while the browser shows: it keeps its rows.
        cat.state()
            .rows
            .push(row("n.new", "Newer", "N", PluginKindTag::Instrument));
        m.open_browser(
            BrowserTarget::Destination(4),
            MixerPlacement::Window,
            &plugins,
        );
        let b = m.browser().unwrap() as *const PluginBrowserModel;
        assert_eq!(a, b);
        assert_eq!(names(&listed(m.browser().unwrap(), "")), ["Glide"]);
        m.close_browser();
        assert!(m.browser().is_none());
        assert_eq!(m.browser_target(), None);
        m.open_browser(BrowserTarget::Instrument, MixerPlacement::Window, &plugins);
        assert_eq!(names(&listed(m.browser().unwrap(), "")), ["Newer", "Glide"]);
        // Another kind is another model.
        m.open_browser(
            BrowserTarget::Insert { strip: 1 },
            MixerPlacement::Pane,
            &plugins,
        );
        assert_eq!(m.browser().unwrap().kind, PluginKindTag::Effect);
        assert!(m.shows_browser(MixerPlacement::Pane));
    });
}

// MixerStripTests.

#[test]
fn the_eq_slot_loads_bypasses_and_empties() {
    let (f, mut d) = make_with(mixer_fake());
    let eq = pref("x.EQ", "EQ", "V");
    let target = BrowserTarget::Eq { strip: 1 };
    assert!(!target.wants_instrument());
    let slot = mx(&mut d, |m, d| {
        m.open_browser(target, MixerPlacement::Window, &none());
        assert_eq!(m.browser().unwrap().kind, PluginKindTag::Effect);
        m.pick(d, &eq)
    });
    assert_eq!(f.calls(), ["set_eq(1,Some(\"x.EQ\"))"]);
    let id = d.mixer().unwrap().strip(1).unwrap().eq.as_ref().unwrap().id;
    assert_eq!(slot, Some(id));
    // The same plug-in again is no step.
    mx(&mut d, |m, d| {
        m.open_browser(target, MixerPlacement::Window, &none());
        assert_eq!(m.pick(d, &eq), None);
    });
    assert_eq!(f.calls().len(), 1, "the plug-in already in the slot");
    mx(&mut d, |m, d| m.toggle_bypass(d, id));
    assert_eq!(f.calls().last().unwrap(), &format!("set_bypass({id},true)"));
    mx(&mut d, |m, d| m.clear_eq(d, 1));
    assert_eq!(f.calls().last().unwrap(), "set_eq(1,None)");
    f.set_call_error("set_eq", Some(model_err("no")));
    mx(&mut d, |m, d| {
        m.open_browser(target, MixerPlacement::Window, &none());
        assert_eq!(m.pick(d, &eq), None);
    });
    assert_eq!(d.alert.as_ref().unwrap().title, "Load EQ Failed");
}

#[test]
fn picking_the_eq_already_in_the_slot_sends_nothing() {
    let f = mixer_fake();
    let eq = pref("x.EQ", "EQ", "V");
    f.edit_mixer(|m| {
        let mut x = slot_row(77, "EQ");
        x.plugin = eq.clone();
        m.strips[0].eq = Some(x);
    });
    let (f, mut d) = make_with(f);
    mx(&mut d, |m, d| {
        m.open_browser(
            BrowserTarget::Eq { strip: 1 },
            MixerPlacement::Window,
            &none(),
        );
        assert_eq!(m.pick(d, &eq), None);
        assert!(m.browser().is_none());
        assert_eq!(m.browser_target(), None);
    });
    assert!(f.calls().is_empty());
    assert!(d.alert.is_none());
}

// New.

/// Review Focus 1: a scan marks the plug-in Missing while the browser
/// shows; the browser keeps its rows, and the core's refusal of the add is
/// the alert "Add Plugin Failed".
#[test]
fn a_pick_after_the_plugin_went_missing_is_an_alert() {
    let cat = Arc::new(FakeCatalog::with_rows(vec![row(
        "x.Verb",
        "Verb",
        "V",
        PluginKindTag::Effect,
    )]));
    let mut plugins = AppPlugins::new(cat.clone());
    plugins.start(false);
    let (f, mut d) = make_with(mixer_fake());
    mx(&mut d, |m, _| {
        m.open_browser(
            BrowserTarget::Insert { strip: 1 },
            MixerPlacement::Window,
            &plugins,
        )
    });
    cat.state().rows[0].status = PluginStatusRow::Missing;
    plugins.poll();
    let shown = listed(d.mixer().unwrap().browser().unwrap(), "");
    assert_eq!(names(&shown), ["Verb"], "the open browser keeps its rows");
    let verb = shown[0].1[0].plugin.clone();
    let refusal = model_err("plugin x.Verb is missing");
    f.set_call_error("add_insert", Some(refusal.clone()));
    let got = mx(&mut d, |m, d| m.pick(d, &verb));
    assert_eq!(got, None);
    let a = d.alert.as_ref().unwrap();
    assert_eq!(a.title, "Add Plugin Failed");
    assert_eq!(a.message, error_message(&refusal));
    assert!(d.mixer().unwrap().browser().is_none());
    // A reopened browser no longer lists it.
    mx(&mut d, |m, _| {
        m.open_browser(
            BrowserTarget::Insert { strip: 1 },
            MixerPlacement::Window,
            &plugins,
        );
        assert!(listed(m.browser().unwrap(), "").is_empty());
    });
}

#[test]
fn an_insert_pick_returns_the_new_slot_and_a_new_instrument_refusal_alerts() {
    let (f, mut d) = make_with(mixer_fake());
    let p = pref("x.Gain", "Gain", "V");
    let slot = mx(&mut d, |m, d| {
        m.open_browser(
            BrowserTarget::Insert { strip: 1 },
            MixerPlacement::Window,
            &none(),
        );
        m.pick(d, &p)
    });
    let inserted = d.mixer().unwrap().strip(1).unwrap().inserts[0].id;
    assert_eq!(slot, Some(inserted));
    f.set_call_error("add_plugin_instrument", Some(model_err("no")));
    mx(&mut d, |m, d| {
        m.open_browser(BrowserTarget::Instrument, MixerPlacement::Window, &none());
        assert_eq!(m.pick(d, &p), None);
    });
    assert_eq!(d.alert.as_ref().unwrap().title, NEW_INSTRUMENT_FAILED);
    assert_eq!(NEW_INSTRUMENT_FAILED, "New Instrument Failed");
}

/// Audio track 30 plays strip 10 (path 7); Synth (1), Bus 1 (2) and
/// Master (0) as `mixer_fake`.
fn pane_doc() -> (Arc<FakeSession>, DocumentModel) {
    let f = mixer_fake();
    let mut on_path = lane_row(30, "Groove", false);
    on_path.audio_out = Some(7);
    f.set_lanes(3, vec![on_path, lane_row(31, "Chords", false)]);
    f.edit_mixer(|m| {
        m.strips.insert(
            0,
            strip_row(10, "Out 1", StripKindRow::AudioPath { path: 7 }),
        )
    });
    make_with(f)
}

/// Swift `PaneContent.insertPlugin` (`M/PaneContent.swift:233-253`).
#[test]
fn the_pane_target_is_the_selected_strip_else_the_left_pane_strip() {
    let (_f, mut d) = pane_doc();
    // The left pane's strip: track 30's.
    d.select_track(30, false);
    assert_eq!(pane_insert_target(&mut d), Ok(10));
    // In the Arrange view the left pane's strip comes first.
    d.set_selected_strips([2].into());
    assert_eq!(pane_insert_target(&mut d), Ok(10));
    // In the Mix view the one selected strip comes first.
    perform_from_menu("ui.view_mix", &mut d).unwrap();
    assert_eq!(pane_insert_target(&mut d), Ok(2));
    // Master, or two strips, is no selection: the left pane's strip.
    d.set_selected_strips([0].into());
    assert_eq!(pane_insert_target(&mut d), Ok(10));
    d.set_selected_strips([1, 2].into());
    assert_eq!(pane_insert_target(&mut d), Ok(10));
    // With no track focused, the selected strip in either view.
    d.clear_selection();
    d.set_selected_strips([1].into());
    assert_eq!(pane_insert_target(&mut d), Ok(1));
    perform_from_menu("ui.view_arrange", &mut d).unwrap();
    assert_eq!(pane_insert_target(&mut d), Ok(1));
}

#[test]
fn the_pane_pick_without_a_strip_says_select_a_track() {
    let (f, mut d) = pane_doc();
    let p = pref("x.Gain", "Gain", "V");
    pane_insert_plugin(&mut d, &p);
    assert_eq!(d.status(), Some(PANE_NO_STRIP));
    assert_eq!(PANE_NO_STRIP, "Select a track or one mixer strip first.");
    assert!(f.add_inserts().is_empty());
    // With a strip it goes on the end of its inserts, no alert, no status.
    d.set_status(None);
    d.select_track(30, false);
    pane_insert_plugin(&mut d, &p);
    let added = f.add_inserts();
    assert_eq!(added.len(), 1);
    assert_eq!((added[0].0, added[0].1), (10, None));
    assert_eq!(d.status(), None);
    assert!(d.alert.is_none());
    // A mixer that cannot be read says so.
    let g = Arc::new(mixer_fake());
    g.set_call_error("mixer", Some(model_err("unreadable")));
    let mut e = DocumentModel::new(g.clone()).unwrap();
    assert_eq!(pane_insert_target(&mut e), Err(PANE_NO_MIXER));
    pane_insert_plugin(&mut e, &p);
    assert_eq!(e.status(), Some(PANE_NO_MIXER));
    assert_eq!(
        PANE_NO_MIXER,
        "The mixer of this document could not be read."
    );
    assert!(g.add_inserts().is_empty());
}

/// Plugin-suite Task 5: the built-ins' folder, "Built-in", comes before
/// every format's, its one maker VizDAW.
#[test]
fn the_builtin_folder_comes_first_with_maker_vizdaw() {
    let mut rows = rows();
    let mut comp = catalog_row(
        "Compressor",
        "VizDAW",
        PluginFormatTag::Builtin,
        PluginKindTag::Effect,
        PluginStatusRow::Ok,
    );
    comp.plugin.id = "compressor".into();
    comp.path = "builtin:compressor".into();
    let mut delay = comp.clone();
    delay.plugin.id = "delay".into();
    delay.plugin.name = "Delay".into();
    delay.path = "builtin:delay".into();
    // Listed last: the folder order is the format's, not the rows'.
    rows.extend([delay, comp]);
    let m = PluginBrowserModel::new(PluginKindTag::Effect, rows);
    let folders = m.folders("", &[]);
    assert_eq!(folders[0].format, PluginFormatTag::Builtin);
    assert_eq!(folders[0].title(), "Built-in");
    let makers: Vec<&str> = folders[0].makers.iter().map(|(v, _)| v.as_str()).collect();
    assert_eq!(makers, ["VizDAW"]);
    assert_eq!(names(&folders[0].makers), ["Compressor", "Delay"]);
    assert!(
        folders[1..]
            .iter()
            .all(|f| f.format != PluginFormatTag::Builtin)
    );
    // A search reaches into it.
    let hit = m.folders("comp", &[]);
    assert_eq!(hit[0].format, PluginFormatTag::Builtin);
    assert_eq!(names(&hit[0].makers), ["Compressor"]);
}

/// A hidden track selected in its own editor: a pick goes on its strip
/// only while the left pane shows that strip, or the mixer has it.
#[test]
fn a_pick_does_not_land_on_a_hidden_strip_unseen() {
    use vizdaw_app::hidden_tracks::NOT_CHANGED;
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let hide = |d: &mut DocumentModel, hidden| {
        d.edit(EditCommand::Lane {
            edit: LaneEdit::SetHidden {
                seq: 3,
                lanes: vec![30],
                hidden,
            },
        });
    };
    let p = pref("x.Gain", "Gain", "V");
    for main in ["ui.view_arrange", "ui.view_mix"] {
        let (f, mut d) = pane_doc();
        assert!(d.ensure_mixer());
        perform_from_menu(main, &mut d).unwrap();
        // The mixer is not read again before the pick: none is in view.
        hide(&mut d, true);
        d.select_track(30, false);
        assert_eq!(pane_insert_target(&mut d), Err(NOT_CHANGED), "{main}");
        assert_eq!(pane_insert_plugin(&mut d, &p), None);
        assert_eq!(d.status(), Some(NOT_CHANGED));
        assert!(f.add_inserts().is_empty(), "{main}");
        // The left pane shows it.
        d.with_mixer(|m, _| m.appeared(MixerPlacement::Strip));
        assert_eq!(pane_insert_target(&mut d), Ok(10), "{main}");
        d.with_mixer(|m, d| m.disappeared(d, MixerPlacement::Strip, std::time::Instant::now()));
        assert_eq!(pane_insert_target(&mut d), Err(NOT_CHANGED), "{main}");
        // A strip selected in sight is not the hidden one.
        d.set_selected_strips([2].into());
        let mix = main == "ui.view_mix";
        let want = if mix { Ok(2) } else { Err(NOT_CHANGED) };
        assert_eq!(pane_insert_target(&mut d), want, "{main}");
        d.set_selected_strips(Default::default());
        hide(&mut d, false);
        d.select_track(30, false);
        assert_eq!(pane_insert_target(&mut d), Ok(10), "{main}");
    }
    // Shared with a track in sight, the strip is in the mixer.
    let (f, mut d) = pane_doc();
    let mut rows = f.lanes_of(3);
    rows[1].audio_out = Some(7);
    f.set_lanes(3, rows);
    hide(&mut d, true);
    d.select_track(30, false);
    assert_eq!(pane_insert_target(&mut d), Ok(10));
}

/// The mixer cannot be read after track 30 hid: what was hidden before is
/// no answer, so nothing is added, and a later pick asks again.
#[test]
fn a_pick_waits_for_a_mixer_that_can_be_read() {
    use vizdaw_app::view::PANE_NO_MIXER;
    use vizdaw_ffi::VizError;
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let message = String::from("No.");
    let errors = [
        VizError::Model {
            message: message.clone(),
        },
        VizError::Busy { message },
    ];
    for e in errors {
        let (f, mut d) = pane_doc();
        assert!(d.ensure_mixer());
        d.edit(EditCommand::Lane {
            edit: LaneEdit::SetHidden {
                seq: 3,
                lanes: vec![30],
                hidden: true,
            },
        });
        d.select_track(30, false);
        f.set_call_error("mixer", Some(e.clone()));
        // The second finds the refusal already met at this version.
        for _ in 0..2 {
            assert_eq!(pane_insert_target(&mut d), Err(PANE_NO_MIXER), "{e:?}");
        }
        assert_eq!(
            pane_insert_plugin(&mut d, &pref("x.Gain", "Gain", "V")),
            None
        );
        assert_eq!(d.status(), Some(PANE_NO_MIXER));
        assert!(f.add_inserts().is_empty(), "{e:?}");
        f.set_call_error("mixer", None);
        d.with_mixer(|m, _| m.appeared(MixerPlacement::Strip));
        assert_eq!(pane_insert_target(&mut d), Ok(10), "{e:?}");
    }
}
