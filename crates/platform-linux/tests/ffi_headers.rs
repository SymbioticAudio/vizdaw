//! Our declarations of libpipewire and libasound against the installed
//! headers. Both libraries are opened at run time, so no compiler ever
//! compared the two: a struct or a signature that differs is memory
//! corruption.
//!
//! The test writes a C program from the declarations (`cabi::Interface`).
//! Compiling it checks every function, callback and method signature;
//! running it prints the sizes, offsets and numbers to compare.
//!
//! It is skipped off Linux, and on a Linux without the headers unless
//! `VIZDAW_REQUIRE_LINUX_HEADERS=1` is set (CI and the Linux test machine).
#![cfg(unix)]

use platform_linux::cabi::{Function, Interface, Rule};
use platform_linux::{pipewire, seq};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::process::Command;

const INTERFACES: [&Interface; 2] = [&pipewire::ffi::INTERFACE, &seq::ffi::INTERFACE];

const INCLUDES: &str = "\
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <poll.h>
#include <time.h>
#include <pipewire/pipewire.h>
#include <pipewire/filter.h>
#include <pipewire/extensions/metadata.h>
#include <spa/param/latency-utils.h>
#include <alsa/asoundlib.h>
";

/// Functions whose argument of this number points to a `const` target in
/// newer headers. It is the same call, so either form is right.
const CONST_IN_NEWER: &[(&str, usize)] = &[("pw_thread_loop_timed_wait_full", 1)];

/// One number of ours, and how the header's may differ from it.
#[derive(Debug, Clone)]
struct Row {
    name: String,
    value: i64,
    rule: Rule,
}

/// A Rust type as the declarations write it, in C: `*mut *const c_char` is
/// `char const * *`.
fn c_type(rust: &str, enums: &[&str]) -> String {
    let rust = rust.trim();
    if let Some(rest) = rust.strip_prefix('*') {
        let rest = rest.trim_start();
        return match rest.strip_prefix("const ") {
            Some(to) => format!("{} const *", c_type(to, enums)),
            None => {
                let to = rest
                    .strip_prefix("mut ")
                    .expect("a pointer is const or mut");
                format!("{} *", c_type(to, enums))
            }
        };
    }
    match rust {
        "" => "void".into(),
        "c_void" => "void".into(),
        "c_char" => "char".into(),
        "c_short" => "short".into(),
        "c_int" => "int".into(),
        "c_uint" => "unsigned int".into(),
        "u8" => "uint8_t".into(),
        "u32" => "uint32_t".into(),
        "i32" => "int32_t".into(),
        "u64" => "uint64_t".into(),
        "i64" => "int64_t".into(),
        "usize" => "size_t".into(),
        "bool" => "bool".into(),
        // ALSA's names are typedefs; PipeWire's and the system's are tags.
        name if name.starts_with("snd_") => name.into(),
        name if enums.contains(&name) => format!("enum {name}"),
        name if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
            format!("struct {name}")
        }
        other => panic!("no C for the Rust type {other:?}"),
    }
}

fn enum_names(i: &Interface) -> Vec<&'static str> {
    i.enums.iter().map(|e| e.name).collect()
}

/// `ret name(args)` in C; `name` may be a declarator like `(*f)`.
fn c_prototype(f: &Function, name: &str, enums: &[&str]) -> String {
    let args = if f.args.is_empty() {
        "void".to_string()
    } else {
        let args: Vec<String> = f.args.iter().map(|a| c_type(a, enums)).collect();
        args.join(", ")
    };
    format!("{} {name}({args})", c_type(f.ret, enums))
}

/// The part of the program that only has to compile: each function declared
/// again (a different declaration is an error) after a use of the header's
/// own (a missing one is an error), and a function of each callback's and
/// method's type assigned to its member.
fn signature_checks(i: &Interface) -> String {
    let enums = enum_names(i);
    let mut c = String::new();
    for f in i.functions {
        let name = f.name;
        writeln!(c, "typedef __typeof__({name}) header_{name};").unwrap();
        let Some((_, changed)) = CONST_IN_NEWER.iter().find(|n| n.0 == name) else {
            writeln!(c, "extern {};", c_prototype(f, name, &enums)).unwrap();
            continue;
        };
        // Made from ours, so that a mistake in ours is in both.
        let mut args = f.args.to_vec();
        let newer = args[*changed].replacen("*mut ", "*const ", 1);
        args[*changed] = &newer;
        let newer = Function { args: &args, ..*f };
        writeln!(
            c,
            "typedef {};\ntypedef {};\n\
             _Static_assert(__builtin_types_compatible_p(header_{name}, ours_{name})\n  \
             || __builtin_types_compatible_p(header_{name}, newer_{name}), \"{name}\");",
            c_prototype(f, &format!("ours_{name}"), &enums),
            c_prototype(&newer, &format!("newer_{name}"), &enums),
        )
        .unwrap();
    }
    for t in i.tables {
        for (f, _) in t.members {
            writeln!(
                c,
                "void check_{table}_{member}(struct {table} *t, {f});\n\
                 void check_{table}_{member}(struct {table} *t, {f}) {{ t->{member} = f; }}",
                table = t.name,
                member = f.name,
                f = c_prototype(f, "(*f)", &enums),
            )
            .unwrap();
        }
    }
    c
}

/// The program's `main`: one printed `name value` line for each of `rows`.
fn printed_rows(i: &Interface) -> String {
    let enums = enum_names(i);
    let mut c = String::new();
    let mut print = |name: &str, value: &str| {
        writeln!(
            c,
            "  printf(\"%s %lld\\n\", \"{name}\", (long long)({value}));"
        )
        .unwrap();
    };
    for l in i.layouts {
        let ty = c_type(l.name, &enums);
        print(&format!("{}.size", l.name), &format!("sizeof({ty})"));
        for m in l.members {
            let member = m.name.trim_start_matches("r#");
            let at = format!("{}.{member}", l.name);
            print(
                &format!("{at}.offset"),
                &format!("offsetof({ty}, {member})"),
            );
            print(
                &format!("{at}.size"),
                &format!("sizeof((({ty} *)0)->{member})"),
            );
        }
    }
    for t in i.tables {
        let ty = format!("struct {}", t.name);
        print(&format!("{}.size", t.name), &format!("sizeof({ty})"));
        print(t.version_name, t.version_name);
        for (f, _) in t.members {
            print(
                &format!("{}.{}.offset", t.name, f.name),
                &format!("offsetof({ty}, {})", f.name),
            );
        }
    }
    for k in i.constants {
        print(k.name, k.name);
    }
    for e in i.enums {
        let ty = c_type(e.name, &enums);
        print(&format!("{}.size", e.name), &format!("sizeof({ty})"));
        print(&format!("{}.signed", e.name), &format!("(({ty})-1) < 0"));
    }
    for t in i.texts {
        let text = t.value.to_str().unwrap();
        print(t.name, &format!("strcmp({}, \"{text}\") == 0", t.name));
    }
    c
}

fn program(interfaces: &[&Interface]) -> String {
    let mut c = String::from(INCLUDES);
    for i in interfaces {
        c += &signature_checks(i);
    }
    c += "int main(void) {\n";
    for i in interfaces {
        c += &printed_rows(i);
    }
    c + "  return 0;\n}\n"
}

/// Our side of what the program prints.
fn rows(interfaces: &[&Interface]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut row = |name: String, value: i64, rule: Rule| rows.push(Row { name, value, rule });
    for i in interfaces {
        for l in i.layouts {
            row(format!("{}.size", l.name), l.size as i64, l.rule);
            for m in l.members {
                let at = format!("{}.{}", l.name, m.name.trim_start_matches("r#"));
                row(format!("{at}.offset"), m.offset as i64, Rule::Same);
                // As its type: only a member that is itself declared in part
                // may be shorter.
                let of_type = i.layouts.iter().find(|l| l.name == m.ty);
                let rule = of_type.map_or(Rule::Same, |l| l.rule);
                row(format!("{at}.size"), m.size as i64, rule);
            }
        }
        for t in i.tables {
            row(format!("{}.size", t.name), t.size as i64, t.rule);
            row(t.version_name.into(), t.version.into(), Rule::AtMost);
            for (f, offset) in t.members {
                let at = format!("{}.{}.offset", t.name, f.name);
                row(at, *offset as i64, Rule::Same);
            }
        }
        for k in i.constants {
            row(k.name.into(), k.value, k.rule);
        }
        for e in i.enums {
            row(format!("{}.size", e.name), e.size as i64, Rule::Same);
            row(format!("{}.signed", e.name), e.signed.into(), Rule::Same);
        }
        for t in i.texts {
            row(t.name.into(), 1, Rule::Same);
        }
    }
    rows
}

/// What is wrong between our rows and the program's output, one line each.
fn differences(ours: &[Row], printed: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut header = BTreeMap::new();
    for line in printed.lines() {
        match line.split_once(' ').map(|(n, v)| (n, v.parse::<i64>())) {
            Some((name, Ok(value))) if header.insert(name, value).is_none() => {}
            _ => wrong.push(format!("not one `name value` line: {line:?}")),
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in ours {
        let name = row.name.as_str();
        if !seen.insert(name) {
            wrong.push(format!("{name}: twice in our table"));
        }
        let Some(&theirs) = header.get(name) else {
            wrong.push(format!("{name}: only in our table"));
            continue;
        };
        let value = row.value;
        let fits = match row.rule {
            Rule::Same => value == theirs,
            Rule::AtMost => value <= theirs,
            // The library reads what the version promises: a table shorter
            // than the header's must also say an older version.
            Rule::AtMostIfOlder(version) => {
                let ours_at = ours.iter().find(|r| r.name == version).map(|r| r.value);
                let older = ours_at
                    .zip(header.get(version))
                    .is_some_and(|(o, t)| o < *t);
                value == theirs || (value < theirs && older)
            }
        };
        if !fits {
            wrong.push(format!(
                "{name}: {value} here, {theirs} in the header ({:?})",
                row.rule
            ));
        }
    }
    for name in header.keys().filter(|n| !seen.contains(*n)) {
        wrong.push(format!("{name}: only in the header's output"));
    }
    wrong
}

fn required() -> bool {
    std::env::var_os("VIZDAW_REQUIRE_LINUX_HEADERS").is_some_and(|v| v == "1")
}

/// The compiler flags for the headers, or why there are none.
fn header_flags() -> Result<Vec<String>, String> {
    let run = |cmd: &mut Command| match cmd.output() {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).into_owned()),
        Err(e) => Err(format!("{cmd:?}: {e}")),
    };
    run(Command::new("cc").arg("--version"))?;
    let flags = run(Command::new("pkg-config").args(["--cflags", "libpipewire-0.3", "alsa"]))?;
    Ok(flags.split_whitespace().map(str::to_string).collect())
}

/// `None`: skipped, with the reason printed. A panic where the headers are
/// required.
fn flags_or_skip() -> Option<Vec<String>> {
    if !cfg!(target_os = "linux") {
        eprintln!("skipped: the headers are Linux's");
        return None;
    }
    match header_flags() {
        Ok(flags) => Some(flags),
        Err(why) if required() => {
            panic!("the header check needs cc and the PipeWire and ALSA headers: {why}")
        }
        Err(why) => {
            eprintln!("skipped: no cc or no PipeWire or ALSA headers: {why}");
            None
        }
    }
}

/// Compiles and runs `source`: its output, or the compiler's messages.
fn compile_and_run(source: &str, flags: &[String]) -> Result<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let (c, exe) = (dir.path().join("check.c"), dir.path().join("check"));
    std::fs::write(&c, source).unwrap();
    let built = Command::new("cc")
        .args(["-std=gnu11", "-O0"])
        .args([
            "-Werror=incompatible-pointer-types",
            "-Werror=int-conversion",
        ])
        .args(flags)
        .arg(&c)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    if !built.status.success() {
        return Err(String::from_utf8_lossy(&built.stderr).into_owned());
    }
    let ran = Command::new(&exe).output().unwrap();
    assert!(ran.status.success(), "the check program failed: {ran:?}");
    Ok(String::from_utf8(ran.stdout).unwrap())
}

#[test]
fn the_declarations_match_the_headers() {
    let Some(flags) = flags_or_skip() else { return };
    let printed = compile_and_run(&program(&INTERFACES), &flags)
        .unwrap_or_else(|e| panic!("a signature differs from the header's:\n{e}"));
    let ours = rows(&INTERFACES);
    assert!(ours.len() > 250, "only {} rows", ours.len());
    let wrong = differences(&ours, &printed);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    println!(
        "{} rows, {} functions and {} table members match",
        ours.len(),
        INTERFACES.iter().map(|i| i.functions.len()).sum::<usize>(),
        INTERFACES
            .iter()
            .flat_map(|i| i.tables)
            .map(|t| t.members.len())
            .sum::<usize>(),
    );
}

/// The compiler half of the check can fail: with one argument of one
/// function, or of one callback, of another type.
#[test]
fn a_wrong_signature_is_found() {
    let Some(flags) = flags_or_skip() else { return };
    let check = |one: &Interface| {
        let source = format!(
            "{INCLUDES}{}int main(void) {{ return 0; }}\n",
            signature_checks(one)
        );
        compile_and_run(&source, &flags)
    };
    let base = &pipewire::ffi::INTERFACE;
    assert_eq!(check(base).err(), None);
    let (no_functions, no_tables) = (&[][..], &[][..]);
    for wrong in [
        Function {
            name: "pw_proxy_destroy",
            ret: "",
            args: &["*mut pw_filter"],
        },
        Function {
            name: "pw_filter_get_node_id",
            ret: "i64",
            args: &["*mut pw_filter"],
        },
        Function {
            name: "pw_no_such_function",
            ret: "",
            args: &[],
        },
        // One that may have either of two forms, and has neither.
        Function {
            name: "pw_thread_loop_timed_wait_full",
            ret: "c_int",
            args: &["*mut pw_thread_loop", "i64"],
        },
    ] {
        let functions = [wrong];
        let one = Interface {
            functions: &functions,
            tables: no_tables,
            ..*base
        };
        let e = check(&one).expect_err(wrong.name);
        assert!(e.contains(wrong.name), "{e}");
    }
    // `done` is (data, id, seq): as if it were (data, seq).
    const DONE: &[(Function, usize)] = &[(
        Function {
            name: "done",
            ret: "",
            args: &["*mut c_void", "c_int"],
        },
        0,
    )];
    let mut table = base.tables[0];
    assert_eq!(table.name, "pw_core_events");
    table.members = DONE;
    let tables = [table];
    let one = Interface {
        functions: no_functions,
        tables: &tables,
        ..*base
    };
    let e = check(&one).expect_err("a wrong callback");
    assert!(e.contains("check_pw_core_events_done"), "{e}");
}

/// What a program that agrees with `rows` would print.
fn agreeing(rows: &[Row]) -> String {
    rows.iter()
        .map(|r| format!("{} {}\n", r.name, r.value))
        .collect()
}

fn set(printed: &str, name: &str, by: i64) -> String {
    let line = |l: &str| match l.split_once(' ') {
        Some((n, v)) if n == name => format!("{n} {}\n", v.parse::<i64>().unwrap() + by),
        _ => format!("{l}\n"),
    };
    let changed: String = printed.lines().map(line).collect();
    assert_ne!(changed, printed, "no row {name}");
    changed
}

#[test]
fn a_wrong_row_is_found() {
    let ours = rows(&INTERFACES);
    let printed = agreeing(&ours);
    assert_eq!(differences(&ours, &printed), [""; 0]);

    // Any one row of ours, 4 too large.
    for i in 0..ours.len() {
        let mut wrong = ours.clone();
        wrong[i].value += 4;
        let found = differences(&wrong, &printed);
        assert!(
            found
                .iter()
                .any(|f| f.starts_with(&format!("{}: ", ours[i].name))),
            "{}: {found:?}",
            ours[i].name
        );
    }
    // Whole structs and member offsets may not be smaller either.
    for name in [
        "spa_hook.size",
        "spa_io_clock.rate.size",
        "snd_seq_event_t.size",
        "pw_core_events.error.offset",
    ] {
        let found = differences(&ours, &set(&printed, name, 4));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with(name), "{found:?}");
    }
    // A name on one side only.
    let found = differences(&ours[1..], &printed);
    assert_eq!(
        found,
        [format!("{}: only in the header's output", ours[0].name)]
    );
    let found = differences(&ours, printed.split_once('\n').unwrap().1);
    assert_eq!(found, [format!("{}: only in our table", ours[0].name)]);
}

#[test]
fn a_newer_header_may_have_a_longer_table_of_a_newer_version() {
    let ours = rows(&INTERFACES);
    let printed = agreeing(&ours);
    // Events: the library calls what our version promises.
    let longer = set(&printed, "pw_core_events.size", 8);
    let found = differences(&ours, &longer);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("pw_core_events.size"), "{found:?}");
    let newer = set(&longer, "PW_VERSION_CORE_EVENTS", 1);
    assert_eq!(differences(&ours, &newer), [""; 0]);
    // Methods: we call only what we declare.
    let longer = set(&printed, "pw_core_methods.size", 8);
    assert_eq!(differences(&ours, &longer), [""; 0]);
}

#[test]
fn rust_types_in_c() {
    let enums = ["pw_direction"];
    for (rust, c) in [
        ("", "void"),
        ("*mut c_void", "void *"),
        ("*const c_char", "char const *"),
        ("*mut *const spa_pod", "struct spa_pod const * *"),
        ("pw_direction", "enum pw_direction"),
        ("*mut *mut snd_seq_t", "snd_seq_t * *"),
        ("usize", "size_t"),
    ] {
        assert_eq!(c_type(rust, &enums), c);
    }
}

/// The installed libraries have every symbol we load. Only starts the
/// libraries: no connection, no sequencer client.
#[test]
fn the_installed_libraries_load() {
    if !cfg!(target_os = "linux") || !required() {
        eprintln!("skipped: only where the Linux packages are required");
        return;
    }
    assert_eq!(pipewire::ffi::lib().err(), None);
    assert_eq!(seq::ffi::lib().err(), None);
}
