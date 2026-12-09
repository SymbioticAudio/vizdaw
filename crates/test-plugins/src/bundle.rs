//! Builds `VizDAW Test.clap` and `VizDAW Test.vst3` for tests: runs
//! `cargo build -p test-plugins` into its own target directory (so it never
//! waits on the outer build's lock) and wraps the library in a bundle
//! (macOS, and VST3 everywhere) or copies it (a CLAP elsewhere).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The bundle's file name.
pub const BUNDLE_NAME: &str = "VizDAW Test.clap";
/// The VST3 bundle's file name (the same library).
pub const VST3_BUNDLE_NAME: &str = "VizDAW Test.vst3";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

/// Builds the library once per test process; returns its path.
fn build_lib() -> Result<PathBuf, String> {
    static LIB: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    LIB.get_or_init(|| {
        let root = workspace_root();
        let target = root.join("target").join("test-plugins");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let status = Command::new(cargo)
            .current_dir(&root)
            .args([
                "build",
                "--quiet",
                "-p",
                "test-plugins",
                "--lib",
                "--target-dir",
            ])
            .arg(&target)
            .status()
            .map_err(|e| format!("cannot run cargo: {e}"))?;
        if !status.success() {
            return Err(format!("building test-plugins failed: {status}"));
        }
        Ok(target.join("debug").join(if cfg!(target_os = "macos") {
            "libtest_plugins.dylib"
        } else if cfg!(windows) {
            "test_plugins.dll"
        } else {
            "libtest_plugins.so"
        }))
    })
    .clone()
}

/// Where the library goes inside a bundle named `name`, relative to it
/// (`None`: the bundle is the library itself).
type Layout = fn() -> Option<PathBuf>;

/// A `.clap`: a bundle on macOS, the library itself elsewhere.
fn clap_layout() -> Option<PathBuf> {
    cfg!(target_os = "macos").then(|| Path::new("Contents").join("MacOS").join("VizDAW Test"))
}

/// A `.vst3`: always a bundle folder; `Contents/MacOS/<name>` on macOS,
/// `Contents/<arch>-linux/<name>.so` on Linux and
/// `Contents/<arch>-win/<name>.vst3` on Windows (VST3 module layout).
fn vst3_layout() -> Option<PathBuf> {
    let contents = Path::new("Contents");
    Some(if cfg!(target_os = "macos") {
        contents.join("MacOS").join("VizDAW Test")
    } else if cfg!(windows) {
        contents.join(windows_arch_dir()).join("VizDAW Test.vst3")
    } else {
        contents
            .join(format!("{}-linux", std::env::consts::ARCH))
            .join("VizDAW Test.so")
    })
}

/// The VST3 folder of this machine's Windows binaries (`x86_64-win` on
/// x64; the SDK spells `aarch64` `arm64`).
pub(crate) fn windows_arch_dir() -> String {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        a => a,
    };
    format!("{arch}-win")
}

fn build() -> Result<PathBuf, String> {
    install(BUNDLE_NAME, clap_layout, INFO_PLIST)
}

fn build_vst3() -> Result<PathBuf, String> {
    install(VST3_BUNDLE_NAME, vst3_layout, VST3_INFO_PLIST)
}

/// Builds the library and installs it as bundle `name` beside it.
fn install(name: &str, layout: Layout, plist: &str) -> Result<PathBuf, String> {
    let lib = build_lib()?;
    let target = workspace_root().join("target").join("test-plugins");
    install_from(&lib, &target, name, layout, plist)
}

/// `install`'s body, with the library and the target directory passed in, so
/// that the tests can point both at a temporary folder.
fn install_from(
    lib: &Path,
    target: &Path,
    name: &str,
    layout: Layout,
    plist: &str,
) -> Result<PathBuf, String> {
    // One read of the library: the comparisons and the copy all use these
    // bytes, so cargo re-creating the file mid-install cannot split them.
    let bytes = read_lib(lib)?;
    let bundle = target.join(name);
    let installed = layout().map_or_else(|| bundle.clone(), |rel| bundle.join(rel));
    // An identical bundle is left alone: another process may have just
    // returned it and be about to load it.
    if std::fs::read(&installed).is_ok_and(|b| b == bytes) {
        return Ok(bundle);
    }
    let _lock = Lock::take(&target.join("bundle.lock"))?;
    // Another process may have installed it while we waited for the lock.
    if std::fs::read(&installed).is_ok_and(|b| b == bytes) {
        return Ok(bundle);
    }
    // Build the new bundle beside the old one, then swap it in.
    let tmp = target.join(format!("{name}.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::remove_file(&tmp);
    match layout() {
        Some(rel) => {
            let bin = tmp.join(rel);
            if let Some(dir) = bin.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            write_executable(&bin, &bytes)?;
            if cfg!(target_os = "macos") {
                std::fs::write(tmp.join("Contents").join("Info.plist"), plist)
                    .map_err(|e| e.to_string())?;
            }
        }
        None => {
            write_executable(&tmp, &bytes)?;
        }
    }
    let _ = std::fs::remove_dir_all(&bundle);
    let _ = std::fs::remove_file(&bundle);
    std::fs::rename(&tmp, &bundle).map_err(|e| e.to_string())?;
    Ok(bundle)
}

/// The library's bytes, read once. A missing file is read again every 10 ms,
/// up to 100 times (a cargo run is re-creating it). Any other error, or a file
/// still missing after that, is an Err naming `lib`.
fn read_lib(lib: &Path) -> Result<Vec<u8>, String> {
    let mut tries = 0;
    loop {
        match std::fs::read(lib) {
            Ok(bytes) => return Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && tries < 100 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => return Err(format!("cannot read \"{}\": {e}", lib.display())),
        }
    }
}

/// Writes `bytes` to `path` and, on Unix, makes it executable (the mode that
/// copying the built library used to carry over).
fn write_executable(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// An exclusive lock file shared by every test process (std only). A lock
/// older than a minute is taken to belong to a killed process.
struct Lock(PathBuf);

impl Lock {
    fn take(path: &Path) -> Result<Lock, String> {
        let start = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
            {
                Ok(_) => return Ok(Lock(path.to_path_buf())),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(60));
                    if stale || start.elapsed() > std::time::Duration::from_secs(120) {
                        let _ = std::fs::remove_file(path);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(format!("cannot lock \"{}\": {e}", path.display())),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Copies the test bundle to `to` (test helper; panics on I/O errors).
/// On macOS a `.clap` is a bundle directory; on Linux and Windows it is a
/// single library file, so a copy that only walks directories fails there.
pub fn copy_bundle(to: &Path) {
    copy_tree(&bundle(), to);
}

fn copy_tree(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).unwrap();
        return;
    }
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        copy_tree(&e.path(), &to.join(e.file_name()));
    }
}

/// The path of `VizDAW Test.clap`, built once per test process. Panics
/// (test helper) when the build fails.
pub fn bundle() -> PathBuf {
    static PATH: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    match PATH.get_or_init(build) {
        Ok(p) => p.clone(),
        Err(e) => panic!("{e}"),
    }
}

/// The path of `VizDAW Test.vst3` (the same library as [`bundle`], in a
/// VST3 bundle), built once per test process. Panics (test helper) when
/// the build fails.
pub fn vst3_bundle() -> PathBuf {
    static PATH: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    match PATH.get_or_init(build_vst3) {
        Ok(p) => p.clone(),
        Err(e) => panic!("{e}"),
    }
}

/// Copies the VST3 test bundle to `to` (test helper; panics on I/O errors).
/// On Linux and Windows a bundle's binary is named after the bundle
/// folder, so the copy's `.so` (`.vst3` on Windows) is renamed to `to`'s
/// stem (macOS names it in `Info.plist`).
pub fn copy_vst3_bundle(to: &Path) {
    copy_tree(&vst3_bundle(), to);
    if cfg!(target_os = "macos") {
        return;
    }
    let (dir, ext) = if cfg!(windows) {
        (to.join("Contents").join(windows_arch_dir()), "vst3")
    } else {
        (
            to.join("Contents")
                .join(format!("{}-linux", std::env::consts::ARCH)),
            "so",
        )
    };
    let stem = to.file_stem().unwrap().to_string_lossy().into_owned();
    let new = dir.join(format!("{stem}.{ext}"));
    if !new.exists() {
        std::fs::rename(dir.join(format!("VizDAW Test.{ext}")), new).unwrap();
    }
}

/// The `vizdaw-scan` binary, built once per test process into the same
/// separate target directory (for tests of programs that run it).
pub fn scanner() -> PathBuf {
    static PATH: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let r = PATH.get_or_init(|| {
        let root = workspace_root();
        let target = root.join("target").join("test-plugins");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let status = Command::new(cargo)
            .current_dir(&root)
            .args(["build", "--quiet", "-p", "vizdaw-scan", "--target-dir"])
            .arg(&target)
            .status()
            .map_err(|e| format!("cannot run cargo: {e}"))?;
        if !status.success() {
            return Err(format!("building vizdaw-scan failed: {status}"));
        }
        Ok(target
            .join("debug")
            .join(format!("vizdaw-scan{}", std::env::consts::EXE_SUFFIX)))
    });
    match r {
        Ok(p) => p.clone(),
        Err(e) => panic!("{e}"),
    }
}

const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>VizDAW Test</string>
  <key>CFBundleIdentifier</key><string>org.vizdaw.test-plugins</string>
  <key>CFBundleName</key><string>VizDAW Test</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleShortVersionString</key><string>1.0.0</string>
  <key>CFBundleVersion</key><string>1.0.0</string>
</dict>
</plist>
"#;

const VST3_INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>VizDAW Test</string>
  <key>CFBundleIdentifier</key><string>org.vizdaw.test-plugins.vst3</string>
  <key>CFBundleName</key><string>VizDAW Test</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleShortVersionString</key><string>1.0.0</string>
  <key>CFBundleVersion</key><string>1.0.0</string>
</dict>
</plist>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A scratch folder named after the test and the process, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(test: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("{test}.{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The bundle's binary: the bundle itself when the layout is `None`.
    fn binary(bundle: &Path, layout: Layout) -> PathBuf {
        layout().map_or_else(|| bundle.to_path_buf(), |rel| bundle.join(rel))
    }

    #[cfg(unix)]
    fn assert_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "{path:?}");
    }

    #[cfg(not(unix))]
    fn assert_executable(_: &Path) {}

    #[test]
    fn a_library_missing_for_a_moment_still_installs() {
        for (name, layout) in [
            (BUNDLE_NAME, clap_layout as Layout),
            (VST3_BUNDLE_NAME, vst3_layout as Layout),
        ] {
            let dir = Scratch::new("a_library_missing_for_a_moment_still_installs");
            let lib = dir.0.join("library");
            let target = dir.0.join("target");
            std::fs::create_dir_all(&target).unwrap();
            let writer = {
                let (lib, side) = (lib.clone(), dir.0.join("library.side"));
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(50));
                    std::fs::write(&side, b"library v1").unwrap();
                    std::fs::rename(&side, &lib).unwrap();
                })
            };
            let bundle = install_from(&lib, &target, name, layout, "<plist/>")
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            writer.join().unwrap();
            let bin = binary(&bundle, layout);
            assert_eq!(std::fs::read(&bin).unwrap(), b"library v1", "{name}");
            assert_executable(&bin);
        }
    }

    #[test]
    fn a_library_that_never_appears_is_an_error_naming_it() {
        let dir = Scratch::new("a_library_that_never_appears_is_an_error_naming_it");
        let lib = dir.0.join("never-built-library");
        let target = dir.0.join("target");
        std::fs::create_dir_all(&target).unwrap();
        let start = Instant::now();
        let err = install_from(&lib, &target, BUNDLE_NAME, clap_layout, "<plist/>").unwrap_err();
        assert!(err.contains(&*lib.to_string_lossy()), "{err}");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_identical_bundle_is_left_alone() {
        let dir = Scratch::new("an_identical_bundle_is_left_alone");
        let lib = dir.0.join("library");
        let target = dir.0.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(&lib, b"library v1").unwrap();
        let bundle = install_from(&lib, &target, BUNDLE_NAME, clap_layout, "<plist/>").unwrap();
        let bin = binary(&bundle, clap_layout);
        let before = std::fs::metadata(&bin).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        install_from(&lib, &target, BUNDLE_NAME, clap_layout, "<plist/>").unwrap();
        let after = std::fs::metadata(&bin).unwrap();
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(before.ino(), after.ino());
        }
    }

    #[test]
    fn a_changed_library_replaces_the_bundle() {
        let dir = Scratch::new("a_changed_library_replaces_the_bundle");
        let lib = dir.0.join("library");
        let target = dir.0.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(&lib, b"library v1").unwrap();
        install_from(&lib, &target, BUNDLE_NAME, clap_layout, "<plist/>").unwrap();
        std::fs::write(&lib, b"library v2").unwrap();
        let bundle = install_from(&lib, &target, BUNDLE_NAME, clap_layout, "<plist/>").unwrap();
        let bin = binary(&bundle, clap_layout);
        assert_eq!(std::fs::read(&bin).unwrap(), b"library v2");
        assert_executable(&bin);
    }
}
