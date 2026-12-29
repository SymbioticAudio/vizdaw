//! `core-dsp` takes no locks anywhere, and its real-time functions
//! allocate, print and sleep nowhere (plug-in suite spec §9). A source scan.

use std::path::{Path, PathBuf};

/// Never in `core-dsp`'s source.
const NEVER: &[&str] = &["Mutex", "RwLock", "Condvar", "mpsc", "thread::sleep"];
/// Never inside a real-time function body.
const NOT_RT: &[&str] = &[
    "println!",
    "eprintln!",
    "print!",
    "eprint!",
    "dbg!",
    "Vec::new",
    "Vec::with_capacity",
    "vec!",
    "Box::new",
    "Arc::new",
    "String::",
    "format!",
    ".to_vec(",
    ".to_owned(",
    ".to_string(",
    ".collect",
    ".clone(",
    ".push(",
    ".resize(",
    ".extend",
    "thread::sleep",
];
/// The real-time functions, matched as prefixes (`fn process_sample` too).
const RT_FNS: &[&str] = &[
    "fn process",
    "fn set_param",
    "fn reset",
    "fn gain_reduction_db",
];
/// The looper's functions that may allocate. Every other one in its files
/// must be marked `// RT` in its comment, and is held to [`NOT_RT`].
const LOOPER_ALLOCATES: &[&str] = &["new", "silent", "with_capacity", "from_samples"];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// A line without its `//` comment (string contents are kept).
fn code(line: &str) -> &str {
    let b = line.as_bytes();
    let mut in_str = false;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' if in_str => i += 1,
            b'"' => in_str = !in_str,
            b'/' if !in_str && b.get(i + 1) == Some(&b'/') => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}

/// The name of the function that `line` begins, and where its `fn` is.
fn begins_fn(line: &str) -> Option<(usize, &str)> {
    let at = line.find("fn ")?;
    let before = line[..at].trim_start();
    let words = [
        "",
        "pub ",
        "pub(super) ",
        "const ",
        "pub const ",
        "pub(super) const ",
    ];
    if !words.contains(&before) {
        return None;
    }
    let name = &line[at + 3..];
    let end = name.find(['(', '<'])?;
    Some((at, &name[..end]))
}

/// Whether the comment above line `i` ends with the mark `// RT`.
fn marked(lines: &[&str], i: usize) -> bool {
    let above = lines[..i].iter().rev().map(|l| l.trim_start());
    let mut above = above.skip_while(|l| l.starts_with("#["));
    above
        .next()
        .is_some_and(|l| l.starts_with("///") && l.ends_with("// RT"))
}

/// Violations in one file's text, and the number of RT bodies found. A
/// function is real-time if its name is on [`RT_FNS`], or in a file of the
/// looper if it is marked so; there, one must be marked or allowed.
fn scan(name: &str, text: &str, looper: bool) -> (Vec<String>, usize) {
    let text = if looper {
        text.split("#[cfg(test)]").next().unwrap_or(text)
    } else {
        text
    };
    let raw: Vec<&str> = text.lines().collect();
    let lines: Vec<&str> = text.lines().map(code).collect();
    let mut hits = Vec::new();
    let mut bodies = 0;
    for (i, l) in lines.iter().enumerate() {
        for t in NEVER {
            if l.contains(t) {
                hits.push(format!("{name}:{}: {t}", i + 1));
            }
        }
    }
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let mut found = RT_FNS.iter().filter_map(|f| l.find(f)).min();
        if let Some((at, function)) = begins_fn(l).filter(|_| looper) {
            if marked(&raw, i) {
                found = Some(at);
            } else if !LOOPER_ALLOCATES.contains(&function) {
                hits.push(format!("{name}:{}: fn {function} is not marked", i + 1));
            }
        }
        let Some(at) = found else {
            i += 1;
            continue;
        };
        // Walk from the `fn` to its body's closing brace, or to the `;` of a
        // declaration without a body.
        let (mut depth, mut nest, mut opened, mut end) = (0i32, 0i32, false, None);
        let mut j = i;
        let mut col = at;
        'walk: while j < lines.len() {
            for c in lines[j][col..].chars() {
                match c {
                    '(' | '[' => nest += 1,
                    ')' | ']' => nest -= 1,
                    ';' if !opened && nest == 0 => {
                        end = Some((j, false));
                        break 'walk;
                    }
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => {
                        depth -= 1;
                        if opened && depth == 0 {
                            end = Some((j, true));
                            break 'walk;
                        }
                    }
                    _ => {}
                }
            }
            j += 1;
            col = 0;
        }
        let Some((last, body)) = end else {
            hits.push(format!("{name}:{}: unterminated fn", i + 1));
            break;
        };
        if body {
            bodies += 1;
            for (k, line) in lines.iter().enumerate().take(last + 1).skip(i) {
                for t in NOT_RT {
                    if line.contains(t) {
                        hits.push(format!("{name}:{}: {t} in a real-time fn", k + 1));
                    }
                }
            }
        }
        i = last + 1;
    }
    (hits, bodies)
}

#[test]
fn the_scanner_finds_what_it_should() {
    let bad = "trait T {\n    fn process(&mut self, x: [f32; 2]);\n}\nimpl T for U {\n    fn process(\n        &mut self,\n        x: [f32; 2],\n    ) {\n        if true {\n            let v = vec![1];\n        }\n    }\n    fn prepare(&mut self) {\n        let v = Vec::new();\n    }\n    fn reset(&mut self) { self.v.push(1) } // Mutex\n}\nstatic M: Mutex<u8> = x;\n";
    let (hits, bodies) = scan("t", bad, false);
    assert_eq!(bodies, 2, "{hits:?}");
    assert_eq!(
        hits,
        vec![
            "t:18: Mutex".to_string(),
            "t:10: vec! in a real-time fn".to_string(),
            "t:16: .push( in a real-time fn".to_string(),
        ]
    );
}

#[test]
fn the_scanner_holds_the_looper_to_its_marks() {
    let text = "/// Adds. // RT\n#[inline]\npub fn add(&mut self) { self.v.push(1) }\n\
        /// Allocates.\nfn new() { vec![1]; }\n/// Forgotten.\nfn go() {}\n\
        /// Shared. // RT\nfn one() {\n    Arc::new(1);\n}\n\
        #[cfg(test)]\nmod tests {\n    fn any() {}\n}\n";
    assert_eq!(scan("t", text, false), (Vec::new(), 0));
    let (hits, bodies) = scan("t", text, true);
    assert_eq!(bodies, 2, "{hits:?}");
    assert_eq!(
        hits,
        vec![
            "t:3: .push( in a real-time fn".to_string(),
            "t:7: fn go is not marked".to_string(),
            "t:10: Arc::new in a real-time fn".to_string(),
        ]
    );
}

#[test]
fn core_dsp_source_takes_no_locks() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() >= 8, "the source was found: {files:?}");
    let (mut hits, mut bodies) = (Vec::new(), 0);
    let mut looper_bodies = 0;
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        let looper = f.starts_with(src.join("looper"));
        let (h, b) = scan(&f.display().to_string(), &text, looper);
        hits.extend(h);
        bodies += b;
        if looper {
            looper_bodies += b;
        }
    }
    assert!(bodies >= 6, "only {bodies} real-time bodies found");
    assert!(
        looper_bodies >= 100,
        "only {looper_bodies} real-time bodies found in the looper"
    );
    assert!(
        hits.is_empty(),
        "real-time rule broken:\n{}",
        hits.join("\n")
    );
}
