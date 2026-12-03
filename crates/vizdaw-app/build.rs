//! Writes `OUT_DIR/brand.rs`, which `src/app_icon.rs` includes: the owner's
//! brand glyphs from the folder `VIZDAW_BRAND_ICONS` names, or none. No
//! folder is looked for when the variable isn't set.

use std::path::Path;

#[path = "build/brand.rs"]
mod brand;

fn main() {
    println!("cargo:rerun-if-env-changed={}", brand::VARIABLE);
    let dir = std::env::var_os(brand::VARIABLE).filter(|d| !d.is_empty());
    let dir = dir.as_deref().map(Path::new);
    if let Some(dir) = dir {
        for file in brand::FILES {
            println!("cargo:rerun-if-changed={}", dir.join(file).display());
        }
    }
    let text = brand::generate(dir).unwrap_or_else(|e| panic!("{e}"));
    let out = std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    std::fs::write(Path::new(&out).join("brand.rs"), text).expect("OUT_DIR/brand.rs");
}
