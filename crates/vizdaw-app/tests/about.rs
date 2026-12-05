//! The About item's text and the `--version` line.

use vizdaw_app::about;
use vizdaw_app::licences::{AGPL_LINE, PRODUCT_LINE};

#[test]
fn about_names_the_version_and_the_licences() {
    assert_eq!(about::MENU_ITEM, "About VizDAW");
    assert_eq!(about::title(), "VizDAW 27.1.0");
    assert_eq!(about::TEXT.as_str(), format!("{PRODUCT_LINE} {AGPL_LINE}"));
}

#[test]
fn version_flag_prints_the_title_and_asks_to_exit() {
    assert_eq!(
        about::version_line(["--version"]).as_deref(),
        Some("VizDAW 27.1.0")
    );
    assert_eq!(
        about::version_line(["--demo", "--version"]).as_deref(),
        Some("VizDAW 27.1.0")
    );
    assert_eq!(about::version_line(["--demo"]), None);
    assert_eq!(about::version_line(Vec::<&str>::new()), None);
}
