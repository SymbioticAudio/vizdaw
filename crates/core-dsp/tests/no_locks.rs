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

/// Violations in one file's text, and the number of RT bodies found.
fn scan(name: &str, text: &str) -> (Vec<String>, usize) {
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
        let Some(at) = RT_FNS.iter().filter_map(|f| l.find(f)).min() else {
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
    let (hits, bodies) = scan("t", bad);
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
fn core_dsp_source_takes_no_locks() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() >= 8, "the source was found: {files:?}");
    let (mut hits, mut bodies) = (Vec::new(), 0);
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        let (h, b) = scan(&f.display().to_string(), &text);
        hits.extend(h);
        bodies += b;
    }
    assert!(bodies >= 6, "only {bodies} real-time bodies found");
    assert!(
        hits.is_empty(),
        "real-time rule broken:\n{}",
        hits.join("\n")
    );
}
