//! The typefaces the app names, by platform. The interface face is not
//! here: it stays GPUI's system face (Segoe UI on Windows).

/// A monospaced face for digits and values.
#[cfg(target_os = "macos")]
pub const MONO: &str = "Menlo";
/// A monospaced face for digits and values.
#[cfg(windows)]
pub const MONO: &str = "Consolas";
/// A monospaced face for digits and values.
#[cfg(not(any(target_os = "macos", windows)))]
pub const MONO: &str = "DejaVu Sans Mono";

/// The technical face: macOS ships DIN Alternate; on Linux D-DIN or Barlow;
/// Windows ships Bahnschrift.
#[cfg(not(windows))]
pub const TECHNICAL: &[&str] = &["DIN Alternate", "D-DIN", "Barlow"];
/// The technical face: macOS ships DIN Alternate; on Linux D-DIN or Barlow;
/// Windows ships Bahnschrift.
#[cfg(windows)]
pub const TECHNICAL: &[&str] = &["Bahnschrift"];

/// The condensed face: Avenir Next Condensed ships with macOS; on Linux the
/// first of the others; on Windows Bahnschrift Condensed, else Arial Narrow.
#[cfg(not(windows))]
pub const CONDENSED: &[&str] = &[
    "Avenir Next Condensed",
    "Roboto Condensed",
    "Ubuntu Condensed",
    "Nimbus Sans Narrow",
];
/// The condensed face: Avenir Next Condensed ships with macOS; on Linux the
/// first of the others; on Windows Bahnschrift Condensed, else Arial Narrow.
#[cfg(windows)]
pub const CONDENSED: &[&str] = &["Bahnschrift Condensed", "Arial Narrow"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_faces_are_the_platforms() {
        #[cfg(windows)]
        assert_eq!(
            (MONO, TECHNICAL, CONDENSED),
            (
                "Consolas",
                &["Bahnschrift"][..],
                &["Bahnschrift Condensed", "Arial Narrow"][..]
            )
        );
        #[cfg(target_os = "macos")]
        assert_eq!(MONO, "Menlo");
        #[cfg(target_os = "linux")]
        assert_eq!(MONO, "DejaVu Sans Mono");
        #[cfg(not(windows))]
        assert_eq!(TECHNICAL, &["DIN Alternate", "D-DIN", "Barlow"][..]);
    }
}
