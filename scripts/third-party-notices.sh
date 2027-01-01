#!/usr/bin/env bash
# Writes THIRD-PARTY.txt: the licence notices of the third-party code a
# VizDAW build carries for one target, apart from Multi-Q's (those are in
# Licences/Multi-Q, written by build-multiq.sh; the Windows build has no Multi-Q). The Mac package and the Linux
# package copy it to their Licences folder, and Help > Licences shows it.
#
# Usage: scripts/third-party-notices.sh [--target <triple>] [out-file]
#   (default target: the host's; default out-file target/third-party/THIRD-PARTY.txt)
#
# The output names copyright holders, as the notices must, so it is build
# output only: it is written under target/ or dist/ (or outside the repo),
# never into repo text the name scans read.
#
# It covers:
#   - the Rust crates in the normal (non-dev, non-build) dependency graph of
#     the binaries a build ships: vizdaw-gpui (the app), vizdaw-scan and
#     vizdaw-mcp, for the target's platform (cargo metadata --filter-platform).
#     Proc-macro crates run in the compiler only, and are left out with their
#     own dependencies;
#   - the licence of every crate must be satisfiable from the allowed list in
#     the script (MIT, Apache-2.0, ... the Global Constraints of the H6 plan):
#     a crate with no licence, or only a licence not on the list, stops the
#     build and is named;
#   - a crate whose package has no licence text (a NOTICE file alone does not
#     count) gets the Apache-2.0 text when its licence offers Apache-2.0
#     ("Used under Apache-2.0"), else its project's own text from
#     scripts/licence-texts/<project>/ (with a SOURCE file naming the
#     repository and commit), else the script fails and names it;
#   - the toolkit's fonts, when a non-test include_bytes! in the gpui crates
#     compiles one into the binary (none does at the pinned revision);
#   - on a Linux target, the sound font's licences (target/soundfont/out/licences,
#     or out/licences under VIZDAW_SOUNDFONT_BASE, as scripts/fetch-soundfont.sh);
#   - the vendored DAWproject XSDs, the AAF MetaDictionary tables, the MIT
#     interface icons (crates/vizdaw-app/assets/icons/LICENSE) and the MIT
#     controls (crates/vizdaw-gpui/src/controls/LICENSE);
#   - the VST 3 SDK, whose interface headers the vst3 crate's bindings are
#     generated from (MIT; the text is kept in scripts/licence-texts/vst3sdk,
#     copied from the SDK tag v3.8.0_build_66, the version those bindings
#     follow);
#   - PipeWire, whose headers platform-linux's declarations are transcribed
#     from, in a build that has platform-linux (MIT; the text is kept in
#     scripts/licence-texts/pipewire, copied from PipeWire's tag 0.3.65, the
#     version those declarations follow).
# Every MPL-2.0 crate gets a line saying where its Source Code Form is (MPL
# section 3.2).
# It reads the registry sources and the vendored crates in vendor/ (cargo
# metadata --offline). VIZDAW_NOTICES_METADATA=<file> reads that metadata
# from a file instead (for tests). VIZDAW_REQUIRE_SOUNDFONT=1 fails a Linux
# target whose sound font licences are missing.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

target=""
while [ $# -gt 0 ]; do
    case "$1" in
        --target)
            [ $# -ge 2 ] || { echo "third-party-notices: --target needs a triple" >&2; exit 2; }
            target="$2"
            shift 2
            ;;
        --target=*)
            target="${1#--target=}"
            shift
            ;;
        -*)
            echo "third-party-notices: unknown option $1" >&2
            exit 2
            ;;
        *) break ;;
    esac
done
if [ $# -gt 1 ]; then
    echo "usage: third-party-notices.sh [--target <triple>] [out-file]" >&2
    exit 2
fi

out="${1:-target/third-party/THIRD-PARTY.txt}"
mkdir -p "$(dirname "$out")"
out_abs="$(cd "$(dirname "$out")" && pwd)/$(basename "$out")"
case "$out_abs" in
    "$root"/target/* | "$root"/dist/*) ;;
    "$root"/*)
        echo "third-party-notices: write under target/ or dist/, not $out" >&2
        exit 2
        ;;
esac

tmp="$(mktemp -d "${TMPDIR:-/tmp}/vizdaw-notices.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
if [ -z "$target" ]; then
    target="$(rustc -vV | sed -n 's/^host: //p')"
fi
if [ -n "${VIZDAW_NOTICES_METADATA:-}" ]; then
    cp "$VIZDAW_NOTICES_METADATA" "$tmp/metadata.json"
else
    cargo metadata --format-version 1 --locked --offline --filter-platform "$target" >"$tmp/metadata.json"
fi

PYTHONUTF8=1 python3 -I - "$tmp/metadata.json" "$root" "$target" "${VIZDAW_REQUIRE_SOUNDFONT:-}" "$tmp/out.txt" \
    "${VIZDAW_SOUNDFONT_BASE:-$root/target/soundfont}" <<'PY'
import hashlib, json, os, re, sys

meta_path, root, target, require_soundfont, out_path, soundfont_base = sys.argv[1:7]
is_linux = "linux" in target

# The binaries a build ships.
ROOTS = ["vizdaw-gpui", "vizdaw-scan", "vizdaw-mcp"]

# What may ship (the H6 plan's Global Constraints). An expression must be
# satisfiable from this set; "+" (or later) is read as the licence itself.
ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC", "Zlib", "BSL-1.0",
    "Unlicense", "CC0-1.0", "Unicode-3.0", "MPL-2.0", "LGPL-2.1",
    "GPL-3.0", "AGPL-3.0", "OFL-1.1",
}
APACHE = {"Apache-2.0", "Apache-2.0 WITH LLVM-exception"}

# Crates whose published package has no licence text, and whose licence does
# not offer Apache-2.0, take their project's own text from
# scripts/licence-texts/<project>/ (a text file plus a SOURCE file with the
# repository url and commit). A new entry needs both there.
MPL_SOURCES = {"uniffi": "https://github.com/mozilla/uniffi-rs"}


def project_of(name):
    if name == "block2" or name == "objc-sys" or name.startswith("objc2"):
        return ("objc2", ["LICENSE-MIT.txt"])  # the MIT-only objc2 family
    if name.startswith("uniffi"):
        return ("uniffi-rs", ["LICENSE"])  # MPL-2.0
    if name in ("xim-ctext", "xim-parser"):
        return ("xim-rs", ["LICENSE"])
    if name in ("seahash", "taffy", "harfrust"):
        return (name, ["LICENSE"])
    return None


VENDORED = os.path.join(root, "scripts/licence-texts")

LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|notice|unlicense|copyright)([-_.].*)?$", re.I)
NOTICE_FILE = re.compile(r"^notice([-_.].*)?$", re.I)
LICENCE_DIR = re.compile(r"^licen[cs]es?$", re.I)


def die(msg):
    sys.exit("third-party-notices: " + msg)


def licence_files(directory, extra=None):
    found = []
    try:
        names = sorted(os.listdir(directory))
    except OSError:
        return found
    for name in names:
        path = os.path.join(directory, name)
        if os.path.isfile(path) and LICENCE_FILE.match(name):
            found.append((name, path))
        elif os.path.isdir(path) and LICENCE_DIR.match(name):
            for sub in sorted(os.listdir(path)):
                p = os.path.join(path, sub)
                if os.path.isfile(p):
                    found.append((name + "/" + sub, p))
    if extra:
        p = os.path.normpath(os.path.join(directory, extra))
        if os.path.isfile(p) and all(p != q for _, q in found):
            found.append((os.path.relpath(p, directory), p))
    return found


def is_notice(label):
    return bool(NOTICE_FILE.match(os.path.basename(label)))


def read(path):
    with open(path, "rb") as f:
        return f.read().decode("utf-8", errors="replace").replace("\r\n", "\n")


def read_pins(directory):
    path = os.path.join(directory, "SOURCE")
    pins = {}
    if os.path.isfile(path):
        with open(path, encoding="utf-8") as f:
            for line in f:
                key, sep, value = line.strip().partition("=")
                if sep and not key.startswith("#"):
                    pins[key] = value
    return pins


# ---- licence expressions -------------------------------------------------

def tokens(expr):
    return re.findall(r"\(|\)|/|[^\s()/]+", expr)


def parse(expr):
    toks = tokens(expr)
    pos = 0

    def peek():
        return toks[pos] if pos < len(toks) else None

    def take():
        nonlocal pos
        t = toks[pos]
        pos += 1
        return t

    def parse_or():
        node = [parse_and()]
        while peek() in ("OR", "/"):
            take()
            node.append(parse_and())
        return node[0] if len(node) == 1 else ("or", node)

    def parse_and():
        node = [parse_atom()]
        while peek() == "AND":
            take()
            node.append(parse_atom())
        return node[0] if len(node) == 1 else ("and", node)

    def parse_atom():
        t = peek()
        if t is None:
            raise ValueError("unexpected end")
        if t == "(":
            take()
            node = parse_or()
            if peek() != ")":
                raise ValueError("missing )")
            take()
            return node
        if t in (")", "OR", "AND", "WITH", "/"):
            raise ValueError("unexpected " + t)
        take()
        ident = t.rstrip("+") if t.endswith("+") else t
        if peek() == "WITH":
            take()
            if peek() is None:
                raise ValueError("WITH without an exception")
            ident = ident + " WITH " + take()
        return ("id", ident)

    node = parse_or()
    if pos != len(toks):
        raise ValueError("unexpected " + toks[pos])
    return node


def choose(node):
    """The set of licences one satisfying choice uses (preferring Apache-2.0
    where it is offered), or None when the list cannot satisfy it."""
    kind = node[0]
    if kind == "id":
        return {node[1]} if node[1] in ALLOWED else None
    options = [choose(n) for n in node[1]]
    if kind == "and":
        if any(o is None for o in options):
            return None
        return set().union(*options)
    good = [o for o in options if o is not None]
    if not good:
        return None
    for o in good:
        if o & APACHE:
            return o
    return good[0]


# ---- output --------------------------------------------------------------

lines = []
seen = {}  # text hash -> the section that printed it first


def rule(ch="-"):
    lines.append(ch * 72)


def texts(section, files):
    for label, path in files:
        text = read(path).strip("\n")
        digest = hashlib.sha256(text.encode()).hexdigest()
        if digest in seen:
            lines.append(f"[{label}: the same text as in {seen[digest]}, above.]")
            lines.append("")
            continue
        seen[digest] = f"{section} ({label})"
        lines.append(f"--- {label} ---")
        lines.append(text)
        lines.append("")


def need(path):
    if not os.path.isfile(path):
        die(f"missing {path}")
    return path


with open(meta_path, encoding="utf-8") as f:
    meta = json.load(f)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
workspace = set(meta["workspace_members"])
version = next(p["version"] for p in meta["packages"] if p["name"] == "vizdaw-gpui" and p["id"] in workspace)


def is_proc_macro(pkg):
    return any("proc-macro" in t["kind"] for t in pkg["targets"])


roots = [p["id"] for p in meta["packages"] if p["name"] in ROOTS and p["id"] in workspace]
missing_roots = set(ROOTS) - {packages[i]["name"] for i in roots}
if missing_roots:
    die(f"no workspace package {sorted(missing_roots)}")
reached, stack = set(), list(roots)
while stack:
    pid = stack.pop()
    if pid in reached:
        continue
    reached.add(pid)
    for dep in nodes[pid]["deps"]:
        if not any(k["kind"] is None for k in dep["dep_kinds"]):
            continue  # dev- or build-only
        if is_proc_macro(packages[dep["pkg"]]):
            continue  # runs in the compiler, not in the binary
        stack.append(dep["pkg"])

crates = sorted((packages[i] for i in reached if i not in workspace), key=lambda p: (p["name"], p["version"]))

# The licence check first: every crate, before anything is printed.
chosen = {}
bad = []
for pkg in crates:
    name = f"{pkg['name']} {pkg['version']}"
    expr = pkg.get("license")
    if not expr:
        bad.append(f"{name} (no licence field)")
        continue
    try:
        used = choose(parse(expr))
    except ValueError as e:
        bad.append(f"{name} (cannot read the licence {expr!r}: {e})")
        continue
    if used is None:
        bad.append(f"{name} (licence {expr!r} is not on the allowed list)")
        continue
    chosen[pkg["id"]] = used
if bad:
    die("refused: " + "; ".join(bad))

lines += [
    f"VizDAW {version}: third-party notices ({target})",
    "",
    "VizDAW is free software under the GNU General Public License, version 3",
    "only (see LICENSE).",
] + ([] if "windows" in str(target) else [
    "VizDAW bundles Dusk Audio Multi-Q, which includes",
    "parts under the GNU AGPLv3 (JUCE); its notices and source offer are in",
    "the Multi-Q folder beside this file.",
]) + [
    "",
    "This file holds the notices of the other third-party code in VizDAW:",
    "the Rust crates compiled into it and data files it carries. A licence",
    "text that repeats one printed earlier is named, not printed again.",
    "",
]

rule("=")
lines.append(f"Rust crates ({len(crates)})")
rule("=")
lines.append("")
failures = []
for pkg in crates:
    section = f"{pkg['name']} {pkg['version']}"
    used = chosen[pkg["id"]]
    mpl = any(u == "MPL-2.0" for u in used)
    manifest_dir = os.path.dirname(pkg["manifest_path"])
    vendored = os.path.normpath(manifest_dir).startswith(os.path.join(root, "vendor") + os.sep)
    rule()
    lines.append(section)
    lines.append(f"Licence: {pkg['license']}")
    if pkg.get("repository"):
        suffix = f" (with VizDAW's changes, {os.path.relpath(manifest_dir, root)})" if vendored else ""
        lines.append(f"Source: {pkg['repository']}{suffix}")
    if mpl:
        source = pkg.get("repository") or MPL_SOURCES.get(pkg["name"])
        if not source:
            die(f"{section} is MPL-2.0 and names no repository")
        lines.append(f"Source Code Form: {source}, version {pkg['version']} (MPL-2.0 section 3.2).")
    files = licence_files(manifest_dir, pkg.get("license_file"))
    licences = [f for f in files if not is_notice(f[0])]
    notices = [f for f in files if is_notice(f[0])]
    if licences:
        rule()
        texts(section, licences + notices)
        continue
    # No licence text in the package (a NOTICE file alone is not one). Every
    # licence the choice uses (AND joins them) needs a text: Apache-2.0 has the
    # shared one; anything else needs its project's text, or the build stops.
    parts = []
    rest = used - APACHE
    if pkg.get("authors"):
        lines.append("Authors: " + ", ".join(a.split("<")[0].strip() for a in pkg["authors"]))
    if used & APACHE:
        lines.append("Used under Apache-2.0 (the package carries no licence text).")
        apache = os.path.join(VENDORED, "apache-2.0")
        if not read_pins(apache).get("url"):
            die(f"{apache}/SOURCE lacks url")
        parts.append(("Apache-2.0 LICENSE", need(os.path.join(apache, "LICENSE"))))
    entry = project_of(pkg["name"]) if (rest or not parts) else None
    if (rest or not parts) and entry is None:
        failures.append(section + (f" (no text for {', '.join(sorted(rest))})" if parts else ""))
        rule()
        continue
    if entry is not None:
        project, names = entry
        pins = read_pins(os.path.join(VENDORED, project))
        if not pins.get("url") or not pins.get("commit"):
            die(f"{section}: scripts/licence-texts/{project}/SOURCE lacks url or commit")
        lines.append(f"Licence text: {pins['url']} (commit {pins['commit']})")
        for n in names:
            if not os.path.isfile(os.path.join(VENDORED, project, n)):
                die(f"{section}: missing its licence text scripts/licence-texts/{project}/{n}")
        parts += [(f"{project} {n}", os.path.join(VENDORED, project, n)) for n in names]
    rule()
    texts(section, parts + notices)
if failures:
    die("no licence text in " + ", ".join(failures)
        + " (add the project's text and SOURCE under scripts/licence-texts and an entry to project_of in scripts/third-party-notices.sh)")

# ---- the toolkit's fonts: only when one is compiled into the binary --------

def strip_test_modules(text):
    """The source with #[cfg(test)] items blanked out (brace matching)."""
    out, i = [], 0
    pat = re.compile(r"#\[cfg\(test\)\]")
    while True:
        m = pat.search(text, i)
        if not m:
            out.append(text[i:])
            break
        out.append(text[i:m.start()])
        j = text.find("{", m.end())
        semi = text.find(";", m.end())
        if j == -1 or (semi != -1 and semi < j):
            i = semi + 1 if semi != -1 else len(text)
            continue
        depth, k = 0, j
        while k < len(text):
            if text[k] == "{":
                depth += 1
            elif text[k] == "}":
                depth -= 1
                if depth == 0:
                    break
            k += 1
        i = k + 1
    return "".join(out)


font_hits = []  # (package, file, folder-or-None, checkout)
gpui_pkgs = [p for p in crates if p["name"].startswith("gpui")]
for pkg in gpui_pkgs:
    src = os.path.join(os.path.dirname(pkg["manifest_path"]), "src")
    for dirpath, dirnames, filenames in os.walk(src):
        dirnames.sort()
        for fn in sorted(filenames):
            if not fn.endswith(".rs"):
                continue
            path = os.path.join(dirpath, fn)
            body = strip_test_modules(read(path))
            for m in re.finditer(r"include_bytes!\(\s*([^)]*)\)", body):
                arg = m.group(1)
                if re.search(r"assets/fonts|/fonts/", arg):
                    fm = re.search(r"fonts/([^/\"]+)/", arg)
                    font_hits.append((pkg, path, fm.group(1) if fm else None))
if font_hits:
    gpui = next((p for p in crates if p["name"] == "gpui"), None)
    if gpui is None:
        die("a gpui crate compiles a font in, but gpui is not in the graph")
    checkout = os.path.dirname(os.path.dirname(os.path.dirname(gpui["manifest_path"])))
    fonts_dir = os.path.join(checkout, "assets", "fonts")
    wanted = sorted({h[2] for h in font_hits if h[2]})
    unnamed = [h for h in font_hits if not h[2]]
    if unnamed:
        die("include_bytes! of a font without a folder in " + ", ".join(sorted({h[1] for h in unnamed})))
    listed = []
    for folder in wanted:
        d = os.path.join(fonts_dir, folder)
        found = licence_files(d)
        if os.path.isdir(d):
            for n in sorted(os.listdir(d)):
                p = os.path.join(d, n)
                if re.match(r"^ofl", n, re.I) and os.path.isfile(p) and all(p != q for _, q in found):
                    found.append((n, p))
        if not found:
            die(f"the font folder {folder} is compiled in but has no licence text under {fonts_dir}")
        listed.append((folder, found))
    rule("=")
    lines.append("Fonts in the interface toolkit")
    rule("=")
    lines.append("")
    for folder, found in listed:
        rule()
        lines.append(f"Font folder {folder} (assets/fonts of the gpui checkout)")
        rule()
        texts(f"the font {folder}", [(f"{folder}/{n}", p) for n, p in found])

# ---- crates' own sections -------------------------------------------------

if any(p["name"] == "vst3" for p in crates):
    rule("=")
    lines.append("VST 3 SDK")
    rule("=")
    lines.append("")
    rule()
    lines.append("VST 3 SDK 3.8.0 (the vst3 crate's bindings are generated from its interface headers)")
    lines.append("Licence: MIT")
    pins = read_pins(os.path.join(VENDORED, "vst3sdk"))
    if not pins.get("url") or not pins.get("tag"):
        die("scripts/licence-texts/vst3sdk/SOURCE lacks url or tag")
    lines.append(f"Source: {pins['url']} (tag {pins['tag']})")
    rule()
    texts("the VST 3 SDK", [("LICENSE.txt", need(os.path.join(VENDORED, "vst3sdk", "LICENSE.txt")))])

if any(packages[i]["name"] == "platform-linux" for i in reached):
    rule("=")
    lines.append("PipeWire")
    rule("=")
    lines.append("")
    rule()
    lines.append("PipeWire 0.3.65 (VizDAW's declarations of its library are transcribed from its headers)")
    lines.append("Licence: MIT")
    lines.append("Source: https://gitlab.freedesktop.org/pipewire/pipewire (tag 0.3.65)")
    rule()
    texts("PipeWire", [("COPYING", need(os.path.join(VENDORED, "pipewire", "COPYING")))])

if is_linux:
    rule("=")
    lines.append("Sounds")
    rule("=")
    lines.append("")
    sf = os.path.join(soundfont_base, "out", "licences")
    sf_files = sorted(os.path.join(sf, n) for n in os.listdir(sf)) if os.path.isdir(sf) else []
    sf_files = [p for p in sf_files if os.path.isfile(p)]
    if sf_files:
        texts("the sound font", [(os.path.basename(p), p) for p in sf_files])
    elif require_soundfont == "1":
        die(f"VIZDAW_REQUIRE_SOUNDFONT=1 and no sound font licences under {sf} (run scripts/fetch-soundfont.sh)")
    else:
        lines.append("The sound font is not in this build.")
        lines.append("")

rule("=")
lines.append("Data files")
rule("=")
lines.append("")
rule()
lines.append("DAWproject XML schemas (used by the DAWproject reader and writer)")
rule()
texts("the DAWproject schemas", [("LICENSE", need(os.path.join(root, "crates/core-io/tests/data/dawproject/LICENSE")))])

rule()
lines.append("Interface icons (crates/vizdaw-app/assets/icons: symbiotic-design 0.2.4, icons/standard and icons/angular; razor.svg and lock.svg from 0.2.5)")
lines.append("Licence: MIT")
lines.append("The branded glyph artwork of that repository is not included.")
rule()
texts("the interface icons", [("LICENSE", need(os.path.join(root, "crates/vizdaw-app/assets/icons/LICENSE")))])

rule()
lines.append("Interface controls (crates/vizdaw-gpui/src/controls: knob, fader, number box and relief, ported from symbiotic-design 0.2.3)")
lines.append("Licence: MIT")
rule()
texts("the interface controls", [("LICENSE", need(os.path.join(root, "crates/vizdaw-gpui/src/controls/LICENSE")))])

rule()
lines.append("Ported DSP code (crates/core-dsp: from the reference Rust DAW and its sister DSP library)")
lines.append("Licence: MIT")
lines.append("Source and changes: scripts/licence-texts/dsp-port-a/SOURCE, dsp-port-b/SOURCE")
rule()
for port in ("dsp-port-a", "dsp-port-b"):
    pins = read_pins(os.path.join(VENDORED, port))
    if not pins.get("commit"):
        die(f"scripts/licence-texts/{port}/SOURCE lacks commit")
    lines.append(f"{port}: commit {pins['commit']}")
lines.append("")
texts("the ported DSP code", [(f"{p}/LICENSE", need(os.path.join(VENDORED, p, "LICENSE"))) for p in ("dsp-port-a", "dsp-port-b")])

aaf = need(os.path.join(root, "crates/core-io/src/aaf/metadict.rs"))
header = []
with open(aaf, encoding="utf-8") as f:
    for line in f:
        if not line.startswith("//") or line.startswith("//!"):
            break
        header.append(line[2:].rstrip("\n").removeprefix(" "))
if not any("Copyright" in h for h in header):
    die(f"no licence header in {aaf}")
rule()
lines.append("AAF MetaDictionary tables (crates/core-io/src/aaf/metadict.rs)")
rule()
lines += header
lines.append("")

with open(out_path, "w", encoding="utf-8", newline="\n") as f:
    f.write("\n".join(lines).rstrip("\n") + "\n")
print(f"{target}: {len(crates)} crates")
PY
mv "$tmp/out.txt" "$out"
echo "wrote $out"
