//! The release version lives in one place: the workspace `Cargo.toml`.

#[test]
fn bundle_and_crate_versions_agree() {
    assert_eq!(env!("CARGO_PKG_VERSION"), "27.1.0");

    let script = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/make-gpui-app.sh"
    ))
    .expect("read scripts/make-gpui-app.sh");
    for line in script
        .lines()
        .filter(|l| l.contains("CFBundleShortVersionString"))
    {
        assert!(
            !line.contains("<string>"),
            "CFBundleShortVersionString must not be a literal: {line}"
        );
    }
    assert!(
        script.contains("CFBundleShortVersionString"),
        "make-gpui-app.sh must write CFBundleShortVersionString"
    );
    assert!(
        script.contains("[workspace.package]") && script.contains("Cargo.toml"),
        "make-gpui-app.sh must read the version from the workspace Cargo.toml"
    );
    assert!(
        script.contains("org.vizdaw.VizDAW"),
        "make-gpui-app.sh must name the packaged bundle org.vizdaw.VizDAW"
    );
    assert!(
        !script.contains("<string>0."),
        "literal 0.x version in make-gpui-app.sh"
    );

    let root = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
        .expect("read Cargo.toml");
    assert!(root.contains("version = \"27.1.0\""));
}

/// The old release's number may stay in comments, never in code.
#[test]
fn old_version_is_only_in_comments() {
    fn walk(dir: &std::path::Path, hits: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, hits);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                for (n, line) in text.lines().enumerate() {
                    if line.contains("26.0.0") && !line.trim_start().starts_with("//") {
                        hits.push(format!("{}:{}: {line}", p.display(), n + 1));
                    }
                }
            }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut hits = Vec::new();
    for c in std::fs::read_dir(crates).unwrap().flatten() {
        let src = c.path().join("src");
        if src.is_dir() {
            walk(&src, &mut hits);
        }
    }
    assert!(hits.is_empty(), "26.0.0 in code: {hits:#?}");
}
