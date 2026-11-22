use gpui_spike::plugin_window::require_editor;

#[test]
fn opening_a_plugin_without_an_editor_is_an_error() {
    let err = require_editor(None).err().unwrap();
    assert!(err.contains("no editor"), "{err}");
}
