//! The build's reading of the brand icons' folder (`build/brand.rs`), with
//! made-up squares in place of the glyphs, which are never in this repo.

#[path = "../build/brand.rs"]
mod brand;

use std::fs;
use std::path::Path;

use brand::{FILES, VARIABLE, generate};

/// The most a glyph's file may hold.
const MOST: usize = 64 * 1024;

/// A house SVG of one square, `side` wide.
fn square(side: u32) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" \
         stroke=\"currentColor\" stroke-width=\"1.2\">\n\
         <rect x=\"2\" y=\"2\" width=\"{side}\" height=\"{side}\" stroke-width=\"0.9\"/>\n</svg>\n"
    )
}

/// A folder with a square for each glyph, each of another side.
fn squares() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (file, side) in FILES.into_iter().zip([7, 11, 13]) {
        fs::write(dir.path().join(file), square(side)).unwrap();
    }
    dir
}

/// `generate` refuses `dir`, naming the variable and `file`; its reason.
fn refusal(dir: &Path, file: &str) -> String {
    let e = generate(Some(dir)).expect_err(file);
    assert!(e.contains(VARIABLE), "{e}");
    assert!(e.contains(file), "{e}");
    for other in FILES.into_iter().filter(|f| *f != file) {
        assert!(!e.contains(other), "{e}");
    }
    e
}

#[test]
fn no_folder_gives_the_standard_icons() {
    let out = generate(None).unwrap();
    assert!(out.contains("pub const BRANDED: bool = false;"), "{out}");
    for glyph in ["GLYPH_05", "GLYPH_10", "GLYPH_40"] {
        let line = format!("pub const {glyph}: Option<&str> = None;");
        assert!(out.contains(&line), "{out}");
    }
}

#[test]
fn a_folder_gives_each_glyph_its_own_file() {
    assert_eq!(FILES, ["glyph-05.svg", "glyph-10.svg", "glyph-40.svg"]);
    let dir = squares();
    let out = generate(Some(dir.path())).unwrap();
    assert!(out.contains("pub const BRANDED: bool = true;"), "{out}");
    for (glyph, side) in [("GLYPH_05", 7), ("GLYPH_10", 11), ("GLYPH_40", 13)] {
        let text = square(side);
        let line = format!("pub const {glyph}: Option<&str> = Some({text:?});");
        assert!(out.contains(&line), "{out}");
    }
}

#[test]
fn a_relative_folder_is_refused() {
    let e = generate(Some(Path::new("target/brand-icons"))).unwrap_err();
    assert!(e.contains(VARIABLE) && e.contains("absolute"), "{e}");
}

#[test]
fn a_file_that_is_not_a_glyph_is_refused_by_name() {
    for file in FILES {
        let dir = squares();
        let path = dir.path().join(file);

        fs::remove_file(&path).unwrap();
        refusal(dir.path(), file);

        fs::create_dir(&path).unwrap();
        let e = refusal(dir.path(), file);
        assert!(e.contains("not a regular file"), "{e}");
        fs::remove_dir(&path).unwrap();

        let mut big = square(9);
        big.push_str(&" ".repeat(MOST - big.len()));
        fs::write(&path, &big).unwrap();
        generate(Some(dir.path())).expect("64 KB is allowed");
        big.push(' ');
        fs::write(&path, &big).unwrap();
        let e = refusal(dir.path(), file);
        assert!(e.contains("64 KB"), "{e}");

        fs::write(&path, "only words").unwrap();
        refusal(dir.path(), file);
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        refusal(dir.path(), file);
    }
}

#[test]
fn the_root_must_be_the_house_root() {
    let file = FILES[1];
    for (from, to) in [
        ("viewBox=\"0 0 24 24\"", "viewBox=\"0 0 32 32\""),
        ("stroke-width=\"1.2\"", "stroke-width=\"1.5\""),
        ("<svg ", "<!-- a comment --><svg "),
    ] {
        let dir = squares();
        let other = square(11).replace(from, to);
        assert_ne!(other, square(11));
        fs::write(dir.path().join(file), other).unwrap();
        refusal(dir.path(), file);
    }
}

/// `AppIcon::svg` parses every stroke-width as the app draws; the build
/// refuses one it couldn't.
#[test]
fn a_stroke_width_that_is_no_plain_number_is_refused() {
    let file = FILES[2];
    for bad in [
        "stroke-width=\"2px\"",
        "stroke-width=\"\"",
        "stroke-width=\".\"",
        "stroke-width=\"-1\"",
        "stroke-width=\"inf\"",
        "stroke-width=\"1e3\"",
        "stroke-width=\"inherit\"",
        "stroke-width='2'",
        "stroke-width = \"2\"",
        "style=\"stroke-width:2\"",
        "stroke-width=\"2",
    ] {
        let dir = squares();
        let svg = square(13).replace("stroke-width=\"0.9\"", bad);
        fs::write(dir.path().join(file), svg).unwrap();
        let e = refusal(dir.path(), file);
        assert!(e.contains("stroke-width"), "{bad}: {e}");
    }
    let dir = squares();
    let svg = square(13).replace("stroke-width=\"0.9\"", "stroke-width=\"2\"");
    fs::write(dir.path().join(file), svg).unwrap();
    generate(Some(dir.path())).expect("a whole number is allowed");
}
