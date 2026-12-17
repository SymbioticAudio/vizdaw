//! The VizDAW Manual window's model (Help slice Task 7): the search field
//! runs the manual's search, ↑/↓ move the selection, Return opens the
//! selected section, and a page link opens only a page the manual has.

use vizdaw_app::manual_view::ManualModel;

#[test]
fn typing_searches_and_return_opens() {
    let mut m = ManualModel::new();
    assert_eq!(m.page, "index");
    assert_eq!(m.anchor, "");
    assert!(m.results.is_empty());
    m.set_query("sends");
    assert_eq!(m.query, "sends");
    assert!(!m.results.is_empty());
    assert_eq!(m.results[0].section, "Sends");
    assert_eq!(m.selected, 0);
    assert!(m.open_selected());
    assert_eq!(m.page, "mixer");
    assert_eq!(m.anchor, "sends");
    // Opening clears nothing: the results stay for the next pick.
    assert_eq!(m.query, "sends");
    assert!(!m.results.is_empty());
    m.move_selection(-5);
    assert_eq!(m.selected, 0);
    m.move_selection(1_000);
    assert_eq!(m.selected, m.results.len() - 1);
    m.move_selection(-1);
    assert_eq!(m.selected, m.results.len().saturating_sub(2));
    // A new query starts at the top.
    m.set_query("mixer");
    assert_eq!(m.selected, 0);
}

#[test]
fn an_empty_query_has_nothing_to_open() {
    let mut m = ManualModel::new();
    m.set_query("   ");
    assert!(m.results.is_empty());
    m.move_selection(1);
    assert_eq!(m.selected, 0);
    assert!(!m.open_selected());
    assert_eq!(m.page, "index");
}

#[test]
fn open_refuses_unknown_pages() {
    let mut m = ManualModel::new();
    assert!(m.open("nope", "").is_err());
    assert!(m.open("mixer", "no-such-section").is_err());
    assert_eq!(m.page, "index");
    assert!(m.open("mixer", "sends").is_ok());
    assert_eq!((m.page, m.anchor.as_str()), ("mixer", "sends"));
    assert!(m.open("tracks", "").is_ok());
    assert_eq!((m.page, m.anchor.as_str()), ("tracks", ""));
}
