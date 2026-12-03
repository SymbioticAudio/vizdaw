//! What `build.rs` writes about the owner's brand glyphs, and the checks of
//! their files. A file of its own so that `tests/brand_build.rs` can call
//! it. No message here quotes a file's text: the glyphs are all rights
//! reserved and must not reach a build log.

use std::fs;
use std::path::Path;

/// The folder of glyph files; unset or empty for the standard icons.
pub const VARIABLE: &str = "VIZDAW_BRAND_ICONS";

/// The glyphs the app draws.
pub const FILES: [&str; 3] = ["glyph-05.svg", "glyph-10.svg", "glyph-40.svg"];

const CONSTS: [&str; 3] = ["GLYPH_05", "GLYPH_10", "GLYPH_40"];

/// The most a glyph's file may hold.
const MOST: u64 = 64 * 1024;

/// The text of `brand.rs`: whether the build is branded, and each glyph's
/// SVG. The error names the variable and the file.
pub fn generate(dir: Option<&Path>) -> Result<String, String> {
    let mut out = format!("pub const BRANDED: bool = {};\n", dir.is_some());
    if let Some(dir) = dir.filter(|d| !d.is_absolute()) {
        // The build runs in the crate's folder, not where cargo was called.
        return Err(format!(
            "{VARIABLE}: {} is not an absolute path",
            dir.display()
        ));
    }
    for (name, file) in CONSTS.into_iter().zip(FILES) {
        let svg = match dir {
            Some(dir) => Some(
                read(&dir.join(file))
                    .map_err(|why| format!("{VARIABLE}: {file} in {}: {why}", dir.display()))?,
            ),
            None => None,
        };
        out.push_str(&format!("pub const {name}: Option<&str> = {svg:?};\n"));
    }
    Ok(out)
}

/// A glyph's text, once it is known to be one `AppIcon::svg` can draw.
fn read(path: &Path) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    if meta.len() > MOST {
        return Err("larger than 64 KB".into());
    }
    let svg = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let root = svg
        .strip_prefix("<svg ")
        .and_then(|rest| rest.split_once('>'))
        .map(|(root, _)| root)
        .ok_or("doesn't start with an <svg> element")?;
    for attribute in [r#"viewBox="0 0 24 24""#, r#"stroke-width="1.2""#] {
        if !root.contains(attribute) {
            return Err(format!("its <svg> element has no {attribute}"));
        }
    }
    if !svg.split("stroke-width").skip(1).all(plain_number) {
        return Err("a stroke-width is not a plain number in double quotes".into());
    }
    Ok(svg)
}

/// Whether `rest`, what follows a "stroke-width", is `="<digits>"` with at
/// most one point: `AppIcon::svg` parses these as it draws.
fn plain_number(rest: &str) -> bool {
    rest.strip_prefix("=\"")
        .and_then(|value| value.split_once('"'))
        .is_some_and(|(value, _)| {
            value.chars().all(|c| c.is_ascii_digit() || c == '.') && value.parse::<f64>().is_ok()
        })
}
