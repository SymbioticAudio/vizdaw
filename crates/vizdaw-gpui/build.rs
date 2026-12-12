//! On Windows, embeds the app icon when `VIZDAW_WINDOWS_ICON` names an
//! `.ico` file; the icon is never in the repository, and without it
//! Windows shows its default. Nothing happens on other systems.

fn main() {
    println!("cargo:rerun-if-env-changed=VIZDAW_WINDOWS_ICON");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(icon) = std::env::var_os("VIZDAW_WINDOWS_ICON").filter(|v| !v.is_empty()) else {
        return;
    };
    let icon = std::path::PathBuf::from(icon);
    if icon
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
        != Some("ico")
        || !icon.is_file()
    {
        println!("cargo:warning=VIZDAW_WINDOWS_ICON is not an .ico file; no icon embedded");
        return;
    }
    println!("cargo:rerun-if-changed={}", icon.display());
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let rc = out.join("icon.rc");
    let path = icon.to_string_lossy().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).expect("write icon.rc");
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .expect("embed the icon");
}
