//! The plug-ins VizDAW ships with it (plan 6g; on Linux H5): the Multi-Q
//! EQ, and the folder they live in (the app bundle's `Contents/PlugIns` on
//! macOS, `<prefix>/lib/vizdaw/plugins` elsewhere). That folder is
//! searched before the standard CLAP folders, and its copy of a plug-in
//! wins over another copy with the same ID (see [`crate::catalog::Catalog::set_preferred_dir`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The CLAP ID of the EQ VizDAW bundles (Ruling 1, Branch A).
pub const MULTIQ_CLAP_ID: &str = "com.dusk-audio.multi-q";
/// Its AU ID as VizDAW spells AU IDs (`type/subtype/manufacturer`).
pub const MULTIQ_AU_ID: &str = "aufx/MulQ/Dusk";
/// The CLAP plug-in's name inside the folder (a bundle on macOS, one file
/// on Linux).
pub const MULTIQ_CLAP_BUNDLE: &str = "Multi-Q.clap";
/// The AU bundle's name inside the folder.
pub const MULTIQ_AU_BUNDLE: &str = "Multi-Q.component";

/// The environment variable that names the folder (dev runs and tests).
pub const ENV: &str = "VIZDAW_BUNDLED_PLUGINS";

/// The app's own plug-in folder (Ruling 3): `VIZDAW_BUNDLED_PLUGINS` when
/// it names an existing folder, else the folder beside the running
/// executable ([`dir_from`]), else `None`.
pub fn dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    dir_from(
        std::env::var_os(ENV),
        exe.as_deref(),
        cfg!(target_os = "macos"),
    )
}

/// [`dir`] computed from explicit inputs: `env` is the variable's value,
/// `exe` the running executable, `mac` whether the app is laid out as a
/// macOS bundle. An empty `env` or one that is not an existing folder
/// counts as unset. On macOS, `exe` counts only when it sits in
/// `<X>.app/Contents/MacOS/` and `<X>.app/Contents/PlugIns` exists.
/// Elsewhere (H5 Ruling 7), only when it sits in `<prefix>/bin/` and
/// `<prefix>/lib/vizdaw/plugins` exists.
pub fn dir_from(env: Option<OsString>, exe: Option<&Path>, mac: bool) -> Option<PathBuf> {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        if p.is_dir() {
            return Some(p);
        }
    }
    let exe_dir = exe?.parent()?;
    let plugins = if mac {
        app_plugins(exe_dir)?
    } else {
        prefix_plugins(exe_dir)?
    };
    plugins.is_dir().then_some(plugins)
}

/// `<X>.app/Contents/PlugIns` for an executable folder
/// `<X>.app/Contents/MacOS`.
fn app_plugins(macos: &Path) -> Option<PathBuf> {
    if macos.file_name()? != "MacOS" {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name()? != "Contents" {
        return None;
    }
    let app = contents.parent()?;
    if app.extension()? != "app" {
        return None;
    }
    Some(contents.join("PlugIns"))
}

/// `<prefix>/lib/vizdaw/plugins` for an executable folder `<prefix>/bin`.
fn prefix_plugins(bin: &Path) -> Option<PathBuf> {
    if bin.file_name()? != "bin" {
        return None;
    }
    Some(bin.parent()?.join("lib/vizdaw/plugins"))
}
