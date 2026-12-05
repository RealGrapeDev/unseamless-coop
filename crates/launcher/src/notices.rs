//! `THIRD-PARTY-NOTICES.txt`: the licence texts the two shipped files must be accompanied by
//! (docs/plans/2026-12-04/05-build-identity-licence-publish.md).
//!
//! Built by `unseamless_release pack`, never committed: from `Cargo.lock` (which packages are linked
//! into `unseamless_coop.dll` and `unseamless_launcher.exe`), the cargo cache on this PC (each
//! package's own licence files) and a few fixed entries no crate manifest declares (MinHook and Dear
//! ImGui inside their `-sys` crates, the menu font, the Rust standard library, this mod's own
//! licence). The game library comes from a pinned git revision: its licence texts are taken from that
//! revision's checkout, so the text always belongs to the code that was built.
//!
//! The builder fails closed: a package whose source is not in the cache, a package without a licence
//! file that does not offer MIT, a missing fixed entry or a failed self-check is an error, and `pack`
//! writes nothing. In the game library's checkout only directory names and licence files are read:
//! no manifest and no source.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const FILE: &str = "THIRD-PARTY-NOTICES.txt";
/// The workspace packages whose builds are shipped.
const SHIPPED: [&str; 2] = ["unseamless-coop", "launcher"];
/// Packages that must be among the dependencies and found, or the lists here went stale.
const REQUIRED: [&str; 7] = ["hudhook", "imgui-sys", "ilhook", "pelite", "windows", "eldenring", "fromsoftware-shared"];
/// The game library's packages (both are in [`REQUIRED`]). Whatever repository the lock takes them from, its
/// section is titled as the game library; the library's two licence titles are required in every build.
const GAME_LIBRARY: [&str; 2] = ["eldenring", "fromsoftware-shared"];
/// The first lines of the game library's two licence texts.
const GAME_LIBRARY_TITLES: [&str; 2] = ["MIT NON-AI License", "Apache NON-AI License"];
/// Dependencies in `Cargo.lock` that are never built for this target, so cargo never extracts them here.
/// Each is still an error when a compiled library of that name lies in `target/`.
const NEVER_BUILT_HERE: [&str; 9] = [
    "libc",
    "regex",
    "windows_aarch64_gnullvm",
    "windows_aarch64_msvc",
    "windows_i686_gnu",
    "windows_i686_gnullvm",
    "windows_i686_msvc",
    "windows_x86_64_gnu",
    "windows_x86_64_gnullvm",
];
const MAX_LICENCE_FILE: u64 = 64 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
/// How a licence file's name starts (lower case).
const LICENCE_NAMES: [&str; 6] = ["license", "licence", "copying", "notice", "copyright", "unlicense"];
/// Folders of a git checkout that are not entered.
const NOT_ENTERED: [&str; 6] = ["src", "tests", "examples", "tools", "target", ".git"];
const NOTHING: &str = "nothing was written";
/// Above each section's title. Not a row of `=`: licence texts use those themselves (MinHook's does).
const RULE: &str = "################################################################################";
const THIN: &str = "--------------------------------------------------------------------------------";

/// The MIT permission notice and disclaimer, for the packages that ship no licence file of their own
/// (the list printed above it names their copyright holders).
const MIT_TEXT: &str = "Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.";

#[derive(serde::Deserialize)]
struct Lock {
    #[serde(default)]
    package: Vec<LockPackage>,
}

#[derive(serde::Deserialize, Clone, Debug)]
struct LockPackage {
    name: String,
    version: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

fn parse_lock(text: &str) -> Result<Vec<LockPackage>, String> {
    toml::from_str::<Lock>(text).map(|l| l.package).map_err(|e| format!("Cargo.lock does not parse: {e}; {NOTHING}"))
}

/// The packages reachable from `roots` over every dependency edge of the lock (build and proc-macro
/// dependencies included: listing too much is harmless, listing too little is not), as indices into
/// `packages`. A dependency reads `name`, `name version` or `name version (source)`.
fn closure(packages: &[LockPackage], roots: &[&str]) -> Result<BTreeSet<usize>, String> {
    let find = |name: &str, version: Option<&str>| -> Result<usize, String> {
        let hits: Vec<usize> = packages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.name == name && version.is_none_or(|v| p.version == v))
            .map(|(i, _)| i)
            .collect();
        match hits.as_slice() {
            [one] => Ok(*one),
            [] => Err(format!("Cargo.lock names {name} {} but has no such package; {NOTHING}", version.unwrap_or(""))),
            _ => Err(format!("Cargo.lock has more than one {name} and a dependency on it without a version; {NOTHING}")),
        }
    };
    let mut seen = BTreeSet::new();
    let mut todo = Vec::new();
    for root in roots {
        todo.push(find(root, None)?);
    }
    while let Some(i) = todo.pop() {
        if !seen.insert(i) {
            continue;
        }
        for dep in &packages[i].dependencies {
            let mut parts = dep.split(' ');
            let name = parts.next().unwrap_or("");
            todo.push(find(name, parts.next())?);
        }
    }
    Ok(seen)
}

fn is_licence_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    LICENCE_NAMES.iter().any(|start| lower.starts_with(start)) && !lower.ends_with(".rs")
}

/// A licence text as it is printed: UTF-8 (lossy), no byte-order mark, LF only, no trailing blank lines.
fn normalise(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.replace("\r\n", "\n").replace('\r', "\n").trim_end().to_string()
}

/// The names of a folder's entries, sorted: (name, is a folder). Links are passed over.
fn entries(dir: &Path, shown: &str) -> Result<Vec<(String, bool)>, String> {
    let failed = |e: std::io::Error| format!("{shown} cannot be listed ({}); {NOTHING}", e.kind());
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let kind = entry.file_type().map_err(failed)?;
        if kind.is_dir() || kind.is_file() {
            out.push((entry.file_name().to_string_lossy().into_owned(), kind.is_dir()));
        }
    }
    out.sort();
    Ok(out)
}

/// One licence file, normalised. `shown` names it in an error (never an absolute path).
fn read_licence(file: &Path, shown: &str) -> Result<String, String> {
    let size = std::fs::metadata(file).map_err(|e| format!("{shown} cannot be read ({}); {NOTHING}", e.kind()))?.len();
    if size > MAX_LICENCE_FILE {
        return Err(format!("{shown} is {size} bytes, more than a licence file may have ({MAX_LICENCE_FILE}); {NOTHING}"));
    }
    let bytes = std::fs::read(file).map_err(|e| format!("{shown} cannot be read ({}); {NOTHING}", e.kind()))?;
    Ok(normalise(&bytes))
}

/// The licence-named files at the top level of a package folder: (file name, text), sorted by name.
fn licence_files(dir: &Path, shown: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (name, is_dir) in entries(dir, shown)? {
        if !is_dir && is_licence_name(&name) {
            let text = read_licence(&dir.join(&name), &format!("{shown}/{name}"))?;
            out.push((name, text));
        }
    }
    Ok(out)
}

/// The licence-named files of a git checkout, to depth 4, not entering source folders:
/// (path inside the checkout, text). Only directory names and licence files are read.
fn checkout_licences(dir: &Path, shown: &str, inside: &str, depth: u32, out: &mut Vec<(String, String)>) -> Result<(), String> {
    for (name, is_dir) in entries(dir, shown)? {
        let rel = if inside.is_empty() { name.clone() } else { format!("{inside}/{name}") };
        if is_dir {
            if depth < 4 && !NOT_ENTERED.contains(&name.as_str()) {
                checkout_licences(&dir.join(&name), &format!("{shown}/{name}"), &rel, depth + 1, out)?;
            }
        } else if is_licence_name(&name) {
            out.push((rel, read_licence(&dir.join(&name), &format!("{shown}/{name}"))?));
        }
    }
    Ok(())
}

/// A registry package's extracted folder, with how it is named in messages.
fn registry_dir(cargo_home: &Path, name: &str, version: &str) -> Option<(PathBuf, String)> {
    let src = cargo_home.join("registry").join("src");
    let folder = format!("{name}-{version}");
    entries(&src, "registry/src").ok()?.into_iter().filter(|(_, is_dir)| *is_dir).find_map(|(index, _)| {
        let dir = src.join(&index).join(&folder);
        dir.is_dir().then(|| (dir, format!("registry/src/{index}/{folder}")))
    })
}

/// Whether a compiled library of this package lies in the release build's `deps` folders: the plain
/// build's, and the publish build's own target folder (`target\publish`, see scripts/win/publish.ps1).
fn was_built(root: &Path, name: &str) -> bool {
    let start = format!("lib{}-", name.replace('-', "_"));
    let target = root.join("target");
    [
        target.join("x86_64-pc-windows-msvc").join("release").join("deps"),
        target.join("release").join("deps"),
        target.join("publish").join("x86_64-pc-windows-msvc").join("release").join("deps"),
    ]
    .iter()
    .any(|deps| {
        entries(deps, "target")
            .unwrap_or_default()
            .iter()
            .any(|(file, is_dir)| !is_dir && file.starts_with(&start) && (file.ends_with(".rlib") || file.ends_with(".rmeta")))
    })
}

/// A git source line of the lock: (repository name, commit).
fn git_source(source: &str) -> Option<(String, String)> {
    let rest = source.strip_prefix("git+")?;
    let (url, commit) = rest.split_once('#')?;
    let url = url.split('?').next().unwrap_or(url).trim_end_matches('/');
    let name = url.rsplit('/').next()?.trim_end_matches(".git");
    (!name.is_empty() && !commit.is_empty()).then(|| (name.to_string(), commit.to_string()))
}

/// The checkout of a git source: the one folder `git/checkouts/<repository>-<hash>/<dir>` whose `<dir>`
/// name starts the lock's commit. Looked up by repository name, so another repository's checkout of a
/// like-named revision is never taken. Letter case is not compared: cargo names the folder of a GitHub
/// repository in lower case, whatever case the URL in the lock is written in.
fn git_checkout(cargo_home: &Path, repo: &str, commit: &str) -> Result<(PathBuf, String), String> {
    let checkouts = cargo_home.join("git").join("checkouts");
    let repo_lower = repo.to_ascii_lowercase();
    let mut hits = Vec::new();
    for (folder, is_dir) in entries(&checkouts, "git/checkouts").unwrap_or_default() {
        let is_repo = folder
            .to_ascii_lowercase()
            .strip_prefix(repo_lower.as_str())
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|hash| !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()));
        if !is_dir || !is_repo {
            continue;
        }
        let shown = format!("git/checkouts/{folder}");
        for (dir, is_dir) in entries(&checkouts.join(&folder), &shown).unwrap_or_default() {
            if is_dir && !dir.is_empty() && commit.starts_with(&dir) {
                hits.push((checkouts.join(&folder).join(&dir), format!("{shown}/{dir}")));
            }
        }
    }
    if hits.len() == 1 {
        return Ok(hits.remove(0));
    }
    Err(format!(
        "{repo} at commit {commit} has {} checkouts in the cargo cache (git/checkouts/{repo}-*), not exactly one: build once \
         (cargo build --offline --release) and pack again; {NOTHING}",
        hits.len()
    ))
}

/// What a registry package without a licence file says about itself: (licence expression, authors, repository).
fn manifest_licence(dir: &Path, shown: &str) -> Result<(String, String, String), String> {
    let text = std::fs::read_to_string(dir.join("Cargo.toml"))
        .map_err(|e| format!("{shown}/Cargo.toml cannot be read ({}); {NOTHING}", e.kind()))?;
    let table: toml::Table = toml::from_str(&text).map_err(|e| format!("{shown}/Cargo.toml does not parse: {e}; {NOTHING}"))?;
    let package = table.get("package");
    let text_of = |key: &str| package.and_then(|p| p.get(key)).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let authors = package
        .and_then(|p| p.get("authors"))
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    Ok((text_of("license"), authors, text_of("repository")))
}

/// Whether a licence expression offers MIT (`MIT`, `MIT OR Apache-2.0`, `MIT/Apache-2.0`, ...).
fn offers_mit(expression: &str) -> bool {
    expression.split([' ', '/', '(', ')']).any(|token| token == "MIT")
}

/// Texts that are identical are printed once: (the labels of everything that carries the text, the text).
/// Labels are sorted inside a group, groups by their first label.
fn grouped(mut items: Vec<(String, String)>) -> Vec<(Vec<String>, String)> {
    items.sort();
    let mut by_text: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (label, text) in items {
        by_text.entry(text).or_default().push(label);
    }
    let mut groups: Vec<(Vec<String>, String)> = by_text.into_iter().map(|(text, labels)| (labels, text)).collect();
    groups.sort();
    groups
}

fn section(out: &mut String, title: &str, lines: &[String]) {
    out.push_str(&format!("\n{RULE}\n{title}\n"));
    for line in lines {
        out.push_str(&format!("{line}\n"));
    }
}

fn texts(out: &mut String, groups: &[(Vec<String>, String)]) {
    for (labels, text) in groups {
        out.push_str(&format!("{THIN}\n"));
        for label in labels {
            out.push_str(&format!("  {label}\n"));
        }
        out.push_str(&format!("{THIN}\n{text}\n"));
    }
}

/// A fixed entry of the repo or of a package folder; missing is an error.
fn fixed(file: &Path, shown: &str) -> Result<String, String> {
    if !file.is_file() {
        return Err(format!("{shown} is missing (a licence text every build must carry); {NOTHING}"));
    }
    read_licence(file, shown)
}

/// Build the notices text. `root` is the repo, `cargo_home` the cargo home whose cache built the release.
/// Returns the text, the number of components it names, and the number of lock packages passed over
/// because they are never built for this target.
pub fn build(root: &Path, cargo_home: &Path) -> Result<(String, usize, usize), String> {
    let lock_text = std::fs::read_to_string(root.join("Cargo.lock"))
        .map_err(|e| format!("Cargo.lock cannot be read ({}); {NOTHING}", e.kind()))?;
    let packages = parse_lock(&lock_text)?;
    let wanted = closure(&packages, &SHIPPED)?;

    let mut found: BTreeSet<String> = BTreeSet::new();
    let mut skipped = 0usize;
    let mut components = 0usize;
    // Registry packages: every licence text with what carries it, and the packages without a file.
    let mut registry_texts: Vec<(String, String)> = Vec::new();
    let mut no_file: Vec<String> = Vec::new();
    // Git packages, by source line: (repository, commit, packages).
    let mut git: BTreeMap<String, (String, String, Vec<String>)> = BTreeMap::new();
    let mut folders: BTreeMap<String, PathBuf> = BTreeMap::new();

    let mut order: Vec<&LockPackage> = wanted.iter().map(|i| &packages[*i]).collect();
    order.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    for package in order {
        let (name, version) = (&package.name, &package.version);
        let Some(source) = &package.source else { continue }; // a workspace member: the repo's own LICENSE
        if source.starts_with("registry+") {
            let Some((dir, shown)) = registry_dir(cargo_home, name, version) else {
                if NEVER_BUILT_HERE.contains(&name.as_str()) && !was_built(root, name) {
                    skipped += 1;
                    continue;
                }
                return Err(format!(
                    "{name}-{version} is in Cargo.lock but its source is not in the cargo cache: build once (cargo build \
                     --offline --release) and pack again, or, if it is never built for this target, add it to \
                     NEVER_BUILT_HERE in notices.rs; {NOTHING}"
                ));
            };
            let files = licence_files(&dir, &shown)?;
            if files.is_empty() {
                let (expression, authors, repository) = manifest_licence(&dir, &shown)?;
                if !offers_mit(&expression) {
                    return Err(format!(
                        "{name}-{version} ships no licence file and is not offered under MIT ({expression}): add its licence \
                         text by hand in notices.rs; {NOTHING}"
                    ));
                }
                let authors = if authors.is_empty() { "none named in its manifest".to_string() } else { authors };
                no_file.push(format!("{name} {version} ({expression}) - authors: {authors} - {repository}"));
            }
            for (file, text) in files {
                registry_texts.push((format!("{name} {version}: {file}"), text));
            }
            found.insert(name.clone());
            folders.insert(name.clone(), dir);
            components += 1;
        } else if source.starts_with("git+") {
            let (repo, commit) = git_source(source)
                .ok_or_else(|| format!("{name}-{version} has a git source Cargo.lock does not pin to a commit; {NOTHING}"))?;
            git.entry(source.clone()).or_insert_with(|| (repo, commit, Vec::new())).2.push(format!("{name} {version}"));
            found.insert(name.clone());
            components += 1;
        } else {
            return Err(format!("{name}-{version} comes from a source this tool does not know ({source}); {NOTHING}"));
        }
    }
    for name in REQUIRED {
        if !found.contains(name) {
            return Err(format!(
                "{name} is not among the shipped files' dependencies in Cargo.lock: the lists in notices.rs are out of date; {NOTHING}"
            ));
        }
    }

    let mut out = String::new();
    out.push_str("Unseamless Co-op: third-party notices\n");
    out.push_str("This build ships two files: unseamless_coop.dll and unseamless_launcher.exe.\n");
    out.push_str("They contain the open-source software listed below, under the licences reproduced here.\n");
    out.push_str("A text that several components share is printed once, with every component that carries it.\n");

    // This mod.
    section(&mut out, "Unseamless Co-op (this mod: both shipped files)", &[]);
    texts(&mut out, &[(vec!["LICENSE".to_string()], fixed(&root.join("LICENSE"), "LICENSE")?)]);
    components += 1;

    // The game library (and any other git dependency), from the checkout the lock pins.
    for (source, (repo, commit, names)) in &git {
        let (dir, shown) = git_checkout(cargo_home, repo, commit)?;
        let mut files = Vec::new();
        checkout_licences(&dir, &shown, "", 0, &mut files)?;
        if files.is_empty() {
            return Err(format!("{shown} holds no licence file ({}); {NOTHING}", names.join(", ")));
        }
        // By its packages, not by the repository's name: a fork or mirror of the library is still the library.
        let library = names.iter().any(|n| GAME_LIBRARY.contains(&n.split(' ').next().unwrap_or("")));
        let title = if library { format!("The game library: {repo}") } else { format!("{repo} (git)") };
        let lines = [format!("source: {source}"), format!("commit: {commit}"), format!("packages: {}", names.join(", "))];
        section(&mut out, &title, &lines);
        texts(&mut out, &grouped(files));
    }

    // Binary-form notices no crate manifest declares.
    let hudhook = folders.get("hudhook").ok_or_else(|| format!("hudhook was not found; {NOTHING}"))?;
    let minhook = "hudhook: vendor/minhook/LICENSE.txt";
    section(&mut out, "MinHook (compiled into unseamless_coop.dll by hudhook)", &[]);
    texts(&mut out, &[(vec![minhook.to_string()], fixed(&hudhook.join("vendor").join("minhook").join("LICENSE.txt"), minhook)?)]);
    components += 1;

    let imgui = folders.get("imgui-sys").ok_or_else(|| format!("imgui-sys was not found; {NOTHING}"))?;
    let third_party = imgui.join("third-party");
    let mut imgui_texts = Vec::new();
    for (name, is_dir) in entries(&third_party, "imgui-sys: third-party")? {
        let file = third_party.join(&name).join("imgui").join("LICENSE.txt");
        if is_dir && file.is_file() {
            let shown = format!("imgui-sys: third-party/{name}/imgui/LICENSE.txt");
            imgui_texts.push((shown.clone(), read_licence(&file, &shown)?));
        }
    }
    if imgui_texts.is_empty() {
        return Err(format!("imgui-sys: no third-party/<folder>/imgui/LICENSE.txt was found (Dear ImGui's licence); {NOTHING}"));
    }
    section(&mut out, "Dear ImGui (compiled into unseamless_coop.dll by imgui-sys)", &[]);
    texts(&mut out, &grouped(imgui_texts));
    components += 1;

    let font = "crates/unseamless-coop/assets/menu-font.LICENSE.txt";
    section(&mut out, "The menu font (embedded in unseamless_coop.dll)", &[]);
    texts(&mut out, &[(vec![font.to_string()], fixed(&root.join(font), font)?)]);
    components += 1;

    let toolchain = std::fs::read_to_string(root.join("rust-toolchain.toml"))
        .ok()
        .and_then(|t| toml::from_str::<toml::Table>(&t).ok())
        .and_then(|t| t.get("toolchain").and_then(|t| t.get("channel")).and_then(|c| c.as_str()).map(str::to_string))
        .ok_or_else(|| format!("rust-toolchain.toml does not name the toolchain (toolchain.channel); {NOTHING}"))?;
    section(
        &mut out,
        "The Rust standard library (linked into both shipped files)",
        &[
            format!("Rust {toolchain}. Copyright (c) The Rust Project Contributors."),
            "Licensed under either of the MIT license or the Apache-2.0 license, at your option.".to_string(),
            "The MIT permission notice is printed at the end of this file; the Apache-2.0 text is printed".to_string(),
            "below with the packages that carry it.".to_string(),
        ],
    );
    components += 1;

    // The registry packages, each distinct text once.
    section(&mut out, "Rust packages (crates.io) built into the shipped files", &[]);
    texts(&mut out, &grouped(registry_texts));

    section(
        &mut out,
        "Packages that ship no licence file of their own",
        &["Each is offered under the MIT license by its authors (name, version, licence, authors, repository):".to_string()],
    );
    no_file.sort();
    for line in &no_file {
        out.push_str(&format!("  {line}\n"));
    }
    out.push_str(&format!("{THIN}\n  The MIT license: permission notice and disclaimer\n{THIN}\n{MIT_TEXT}\n"));

    // The file must hold what it is for, or nothing ships. The game library's two titles are asked for
    // whatever the lock says about where the library comes from (its packages are in `REQUIRED`).
    let mut must = vec!["Apache License".to_string(), "Permission is hereby granted".to_string()];
    must.extend(GAME_LIBRARY_TITLES.iter().map(|title| title.to_string()));
    for (_, commit, _) in git.values() {
        must.push(commit.clone());
    }
    for needle in &must {
        if !out.contains(needle.as_str()) {
            return Err(format!("the notices text does not contain {needle:?}, which every build must carry; {NOTHING}"));
        }
    }
    if out.contains('\r') {
        return Err(format!("the notices text holds a carriage return (it must be LF only); {NOTHING}"));
    }
    if out.len() > MAX_TOTAL {
        return Err(format!("the notices text is {} bytes, more than {MAX_TOTAL}; {NOTHING}", out.len()));
    }
    Ok((out, components, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "57023153d786c4b13fe95d9170e6dcd9d35093ea";
    const INDEX: &str = "registry/src/index.example-0123";
    const CHECKOUT: &str = "git/checkouts/fromsoftware-rs-0123456789abcdef/5702315";

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn lock_text() -> String {
        lock_text_from("fromsoftware-rs")
    }

    /// The made-up lock, with the game library taken from the repository `repo`.
    fn lock_text_from(repo: &str) -> String {
        let git = format!("git+https://github.com/someone/{repo}?rev={COMMIT}#{COMMIT}");
        let registry = "registry+https://github.com/rust-lang/crates.io-index";
        let windows_with_source = format!("windows 0.62.2 ({registry})");
        let mut text = String::from("version = 4\n");
        let mut package = |name: &str, version: &str, source: Option<&str>, deps: &[&str]| {
            text.push_str(&format!("\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n"));
            if let Some(source) = source {
                text.push_str(&format!("source = \"{source}\"\n"));
            }
            if !deps.is_empty() {
                let lines: String = deps.iter().map(|d| format!(" \"{d}\",\n")).collect();
                text.push_str(&format!("dependencies = [\n{lines}]\n"));
            }
        };
        let coop = ["eldenring", "fromsoftware-shared", "hudhook", "ilhook", "pelite", "unseamless-core", "windows 0.62.2"];
        package("unseamless-coop", "0.1.0", None, &coop);
        package("launcher", "0.1.0", None, &["unseamless-core", &windows_with_source]);
        package("unseamless-core", "0.1.0", None, &["bare"]);
        package("harness", "0.1.0", None, &["windows 0.61.3"]);
        package("eldenring", "0.14.0", Some(&git), &["fromsoftware-shared"]);
        package("fromsoftware-shared", "0.14.0", Some(&git), &[]);
        package("hudhook", "0.9.1", Some(registry), &["imgui-sys", "libc"]);
        package("imgui-sys", "0.12.0", Some(registry), &[]);
        package("ilhook", "2.2.0", Some(registry), &[]);
        package("pelite", "0.10.0", Some(registry), &[]);
        package("bare", "1.0.0", Some(registry), &[]);
        package("libc", "0.2.0", Some(registry), &[]);
        package("windows", "0.61.3", Some(registry), &["never-reached"]);
        package("windows", "0.62.2", Some(registry), &[]);
        package("never-reached", "9.9.9", Some(registry), &[]);
        text
    }

    /// A made-up repo and cargo home that `build` accepts. Every text is invented for the test.
    fn fixture(tag: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("usc-notices-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, home) = (base.join("repo"), base.join("cargo"));
        write(root.join("Cargo.lock"), &lock_text());
        write(root.join("LICENSE"), "MIT License\n\nthe mod's own text\n");
        write(root.join("crates/unseamless-coop/assets/menu-font.LICENSE.txt"), "font text\n");
        write(root.join("rust-toolchain.toml"), "[toolchain]\nchannel = \"1.2.3\"\n");
        let reg = home.join(INDEX);
        write(reg.join("hudhook-0.9.1/LICENSE"), "shared mit text\n");
        write(reg.join("hudhook-0.9.1/vendor/minhook/LICENSE.txt"), "minhook text\n");
        write(reg.join("imgui-sys-0.12.0/LICENSE-MIT"), "shared mit text\r\n");
        write(reg.join("imgui-sys-0.12.0/LICENSE-APACHE"), "Apache License\nmade-up body\n");
        write(reg.join("imgui-sys-0.12.0/third-party/imgui-a/imgui/LICENSE.txt"), "imgui text\n");
        write(reg.join("imgui-sys-0.12.0/third-party/imgui-b/imgui/LICENSE.txt"), "imgui text\n\n");
        write(reg.join("imgui-sys-0.12.0/third-party/imgui-c/readme.txt"), "no licence here\n");
        write(reg.join("imgui-sys-0.12.0/third-party/plain-file"), "not a folder\n");
        write(reg.join("ilhook-2.2.0/license.md"), "ilhook text\n");
        write(reg.join("ilhook-2.2.0/license.rs"), "fn not_a_licence() {}\n");
        write(reg.join("ilhook-2.2.0/src/LICENSE"), "below the top level\n");
        write(reg.join("ilhook-2.2.0/README.md"), "a readme\n");
        write(reg.join("pelite-0.10.0/COPYING"), "\u{feff}pelite text\r\nsecond line\r\n\r\n");
        write(reg.join("windows-0.62.2/license-mit"), "shared mit text\n");
        write(reg.join("windows-0.62.2/NOTICE.txt"), "windows notice\rold mac line\n");
        write(
            reg.join("bare-1.0.0/Cargo.toml"),
            "[package]\nname = \"bare\"\nversion = \"1.0.0\"\nlicense = \"Apache-2.0 OR MIT\"\nauthors = [\"A Person\", \"B Person\"]\n\
             repository = \"https://example.invalid/bare\"\n",
        );
        let checkout = home.join(CHECKOUT);
        write(checkout.join("LICENSE-MIT-NON-AI"), "MIT NON-AI License\n\nmade-up test body one\n");
        write(checkout.join("LICENSE-ASL2-NON-AI"), "Apache NON-AI License, Version 2.0\n\nmade-up test body two\n");
        write(checkout.join("crates/eldenring/src/LICENSE"), "inside a source folder\n");
        write(checkout.join("crates/eldenring/Cargo.toml"), "this manifest is never read\n");
        (root, home)
    }

    fn done(root: &Path) {
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn the_closure_follows_lock_dependencies_with_and_without_versions() {
        let packages = parse_lock(&lock_text()).unwrap();
        let names = |roots: &[&str]| -> Vec<String> {
            let found = closure(&packages, roots).unwrap();
            let mut v: Vec<String> = found.iter().map(|i| format!("{} {}", packages[*i].name, packages[*i].version)).collect();
            v.sort();
            v
        };
        // `name`, `name version` and `name version (source)` all resolve; the other `windows` is not taken.
        assert_eq!(names(&["launcher"]), ["bare 1.0.0", "launcher 0.1.0", "unseamless-core 0.1.0", "windows 0.62.2"]);
        let both = names(&SHIPPED);
        let wanted = ["eldenring 0.14.0", "fromsoftware-shared 0.14.0", "hudhook 0.9.1", "imgui-sys 0.12.0", "libc 0.2.0", "bare 1.0.0"];
        for want in wanted {
            assert!(both.contains(&want.to_string()), "{want} in {both:?}");
        }
        for not in ["windows 0.61.3", "never-reached 9.9.9", "harness 0.1.0"] {
            assert!(!both.contains(&not.to_string()), "{not} in {both:?}");
        }
        // A dependency the lock does not hold is an error, not a silent gap.
        let broken = parse_lock("[[package]]\nname = \"launcher\"\nversion = \"1\"\ndependencies = [\n \"gone\",\n]\n").unwrap();
        assert!(closure(&broken, &["launcher"]).unwrap_err().ends_with(NOTHING));
        assert!(closure(&packages, &["windows"]).is_err(), "two versions and no version given");
    }

    #[test]
    fn only_licence_named_files_are_taken_and_never_rs_files() {
        let named = ["LICENSE", "license.md", "LICENCE-MIT", "License-Apache.txt", "COPYING", "copying.lesser", "NOTICE", "Copyright.txt"];
        for yes in named.iter().chain(&["UNLICENSE", "license-mit"]) {
            assert!(is_licence_name(yes), "{yes}");
        }
        for no in ["license.rs", "LICENSE.RS", "README.md", "Cargo.toml", "my-license", "lib.rs", "build.rs", ""] {
            assert!(!is_licence_name(no), "{no}");
        }
        let (root, home) = fixture("names");
        let (dir, shown) = registry_dir(&home, "ilhook", "2.2.0").unwrap();
        assert_eq!(shown, format!("{INDEX}/ilhook-2.2.0"));
        let files = licence_files(&dir, &shown).unwrap();
        assert_eq!(files, [("license.md".to_string(), "ilhook text".to_string())], "top level only, no .rs, no readme");
        let (text, _, _) = build(&root, &home).unwrap();
        assert!(text.contains("ilhook text"));
        let never = ["not_a_licence", "below the top level", "a readme", "inside a source folder", "never read", "no licence here"];
        for not in never.iter().chain(&["not a folder"]) {
            assert!(!text.contains(not), "{not}");
        }
        // A file too large to be a licence is an error that names it without the PC's path.
        write(dir.join("LICENSE-HUGE"), &"x".repeat(MAX_LICENCE_FILE as usize + 1));
        let err = build(&root, &home).unwrap_err();
        assert!(err.contains(&format!("{INDEX}/ilhook-2.2.0/LICENSE-HUGE")) && err.ends_with(NOTHING), "{err}");
        assert!(!err.contains(&*std::env::temp_dir().to_string_lossy()), "{err}");
        done(&root);
    }

    #[test]
    fn texts_come_out_lf_only_without_a_bom() {
        assert_eq!(normalise(b"\xef\xbb\xbfone\r\ntwo\rthree\n\n\r\n"), "one\ntwo\nthree");
        assert_eq!(normalise(b"bad \xff byte\n"), "bad \u{fffd} byte");
        let (root, home) = fixture("lf");
        let (text, _, _) = build(&root, &home).unwrap();
        assert!(!text.contains('\r') && !text.contains('\u{feff}'));
        assert!(text.contains("pelite text\nsecond line\n"));
        assert!(text.contains("windows notice\nold mac line\n"));
        assert!(text.ends_with("SOFTWARE.\n"));
        done(&root);
    }

    #[test]
    fn identical_texts_are_printed_once_with_every_component() {
        let groups = grouped(vec![
            ("b 1: LICENSE".into(), "same".into()),
            ("c 1: LICENSE".into(), "other".into()),
            ("a 1: LICENSE".into(), "same".into()),
        ]);
        let same = (vec!["a 1: LICENSE".to_string(), "b 1: LICENSE".to_string()], "same".to_string());
        assert_eq!(groups, [same, (vec!["c 1: LICENSE".to_string()], "other".to_string())]);
        let (root, home) = fixture("once");
        let (text, components, skipped) = build(&root, &home).unwrap();
        // Three packages carry the same text (one of them with CRLF): printed once, under all three.
        assert_eq!(text.matches("shared mit text").count(), 1);
        let labels = "  hudhook 0.9.1: LICENSE\n  imgui-sys 0.12.0: LICENSE-MIT\n  windows 0.62.2: license-mit\n";
        assert!(text.contains(&format!("{THIN}\n{labels}{THIN}\nshared mit text\n")), "{text}");
        // Dear ImGui's two copies likewise.
        assert_eq!(text.matches("imgui text").count(), 1);
        let copies = "  imgui-sys: third-party/imgui-a/imgui/LICENSE.txt\n  imgui-sys: third-party/imgui-b/imgui/LICENSE.txt\n";
        assert!(text.contains(copies));
        // 6 registry packages found, 2 git packages, and the mod, MinHook, Dear ImGui, the font, the standard library.
        assert_eq!((components, skipped), (13, 1));
        let head = "Unseamless Co-op: third-party notices\nThis build ships two files: unseamless_coop.dll and unseamless_launcher.exe.\n";
        assert!(text.starts_with(head));
        assert!(text.contains("Rust 1.2.3."));
        done(&root);
    }

    #[test]
    fn a_package_missing_from_the_cache_is_an_error_unless_it_is_never_built_here() {
        let (root, home) = fixture("missing");
        // `libc` is in the lock, not in the cache and on the list: passed over and counted.
        let (text, _, skipped) = build(&root, &home).unwrap();
        assert_eq!(skipped, 1);
        assert!(!text.contains("libc"));
        // But not when a compiled library of that name lies in the release build's folder.
        let deps = root.join("target/x86_64-pc-windows-msvc/release/deps");
        write(deps.join("liblibc_extra-0123.rlib"), "another package");
        assert!(build(&root, &home).is_ok());
        write(deps.join("liblibc-0123456789abcdef.rmeta"), "built");
        let err = build(&root, &home).unwrap_err();
        let start = "libc-0.2.0 is in Cargo.lock but its source is not in the cargo cache";
        assert!(err.starts_with(start) && err.ends_with(NOTHING), "{err}");
        std::fs::remove_dir_all(root.join("target")).unwrap();
        // Any other package missing from the cache is an error at once.
        std::fs::remove_dir_all(home.join(INDEX).join("pelite-0.10.0")).unwrap();
        let err = build(&root, &home).unwrap_err();
        let start = "pelite-0.10.0 is in Cargo.lock but its source is not in the cargo cache";
        assert!(err.starts_with(start) && err.contains("NEVER_BUILT_HERE") && err.ends_with(NOTHING), "{err}");
        done(&root);
    }

    #[test]
    fn a_package_without_a_licence_file_must_offer_mit() {
        let offers = [("MIT", true), ("MIT OR Apache-2.0", true), ("Apache-2.0/MIT", true), ("(MIT OR Zlib) AND BSD-3-Clause", true)];
        for (expression, yes) in offers.iter().chain(&[("Apache-2.0", false), ("MIT-0", false), ("", false)]) {
            assert_eq!(offers_mit(expression), *yes, "{expression:?}");
        }
        let (root, home) = fixture("nofile");
        let (text, _, _) = build(&root, &home).unwrap();
        let line = "  bare 1.0.0 (Apache-2.0 OR MIT) - authors: A Person, B Person - https://example.invalid/bare\n";
        assert!(text.contains(line), "{text}");
        assert!(text.contains("Permission is hereby granted, free of charge"));
        // Eight sections: the mod, the game library, MinHook, Dear ImGui, the font, the standard library, the
        // registry packages, the packages without a file.
        assert_eq!(text.lines().filter(|l| *l == RULE).count(), 8, "{text}");
        let manifest = home.join(INDEX).join("bare-1.0.0/Cargo.toml");
        write(manifest.clone(), "[package]\nname = \"bare\"\nversion = \"1.0.0\"\nlicense = \"Apache-2.0\"\n");
        let err = build(&root, &home).unwrap_err();
        let want = "bare-1.0.0 ships no licence file and is not offered under MIT (Apache-2.0): add its licence text by hand in notices.rs";
        assert_eq!(err, format!("{want}; {NOTHING}"));
        // With a licence file of its own the manifest no longer matters.
        write(manifest.with_file_name("LICENSE-APACHE"), "bare's own text\n");
        let (text, _, _) = build(&root, &home).unwrap();
        assert!(text.contains("  bare 1.0.0: LICENSE-APACHE\n") && !text.contains("bare 1.0.0 ("));
        done(&root);
    }

    #[test]
    fn a_git_package_takes_the_licence_files_of_the_checkout_named_by_the_lock() {
        let source = format!("git+https://github.com/someone/fromsoftware-rs?rev={COMMIT}#{COMMIT}");
        assert_eq!(git_source(&source), Some(("fromsoftware-rs".to_string(), COMMIT.to_string())));
        assert_eq!(git_source("git+https://example.invalid/a/b.git#abc"), Some(("b".to_string(), "abc".to_string())));
        assert_eq!(git_source("git+https://example.invalid/a/b"), None);
        let (root, home) = fixture("git");
        // Another repository with a checkout folder of the same name, another revision of ours, and a
        // repository whose name merely starts like ours: none of them is used.
        write(home.join("git/checkouts/some-other-tool-0123456789abcdef/5702315/LICENSE"), "the wrong repository\n");
        write(home.join("git/checkouts/fromsoftware-rs-0123456789abcdef/6933967/LICENSE"), "the wrong revision\n");
        write(home.join("git/checkouts/fromsoftware-rs-extras-0123456789abcdef/5702315/LICENSE"), "a like-named repository\n");
        let (text, _, _) = build(&root, &home).unwrap();
        assert!(text.contains("The game library: fromsoftware-rs\n"));
        assert!(text.contains(&format!("commit: {COMMIT}\npackages: eldenring 0.14.0, fromsoftware-shared 0.14.0\n")));
        assert!(text.contains("  LICENSE-ASL2-NON-AI\n") && text.contains("  LICENSE-MIT-NON-AI\n"));
        assert!(text.contains("MIT NON-AI License\n\nmade-up test body one\n") && text.contains("made-up test body two\n"));
        for not in ["the wrong repository", "the wrong revision", "a like-named repository"] {
            assert!(!text.contains(not), "{not}");
        }
        // The game library's own two titles must be there, or nothing ships.
        std::fs::remove_file(home.join(CHECKOUT).join("LICENSE-MIT-NON-AI")).unwrap();
        let err = build(&root, &home).unwrap_err();
        assert!(err.contains("MIT NON-AI License") && err.ends_with(NOTHING), "{err}");
        // Two checkouts of the pinned commit, or none: an error that names the commit.
        write(home.join("git/checkouts/fromsoftware-rs-fedcba9876543210/57023153/LICENSE"), "a second copy\n");
        let err = build(&root, &home).unwrap_err();
        assert!(err.contains(COMMIT) && err.contains("2 checkouts") && err.ends_with(NOTHING), "{err}");
        std::fs::remove_dir_all(home.join("git")).unwrap();
        let err = build(&root, &home).unwrap_err();
        assert!(err.contains(COMMIT) && err.contains("0 checkouts") && err.ends_with(NOTHING), "{err}");
        done(&root);
    }

    #[test]
    fn the_game_library_keeps_its_two_titles_whatever_its_repository_is_called() {
        // The library taken from a fork or mirror under another name, or from a URL written in another
        // letter case (the checkout folder is then the lower-case one cargo makes).
        let fork = "git/checkouts/fromsoftware-rs-2720-0123456789abcdef/5702315";
        for (tag, repo, folder) in [("fork", "fromsoftware-rs-2720", fork), ("case", "FromSoftware-RS", CHECKOUT)] {
            let (root, home) = fixture(tag);
            write(root.join("Cargo.lock"), &lock_text_from(repo));
            let checkout = home.join(folder);
            write(checkout.join("LICENSE-MIT-NON-AI"), "MIT NON-AI License

made-up test body one
");
            write(checkout.join("LICENSE-ASL2-NON-AI"), "Apache NON-AI License, Version 2.0

made-up test body two
");
            // Another licence-named file, so the checkout never counts as "holds no licence file".
            write(checkout.join("COPYING"), "some other text of the fork
");
            let (text, _, _) = build(&root, &home).unwrap();
            assert!(text.contains(&format!("The game library: {repo}
")), "{text}");
            assert!(text.contains("made-up test body one
") && text.contains("made-up test body two
"));
            // Either title missing: nothing ships, and the message names the title.
            for (file, title) in [("LICENSE-MIT-NON-AI", "MIT NON-AI License"), ("LICENSE-ASL2-NON-AI", "Apache NON-AI License")] {
                let kept = std::fs::read(checkout.join(file)).unwrap();
                std::fs::remove_file(checkout.join(file)).unwrap();
                let err = build(&root, &home).unwrap_err();
                assert!(err.contains(&format!("does not contain {title:?}")) && err.ends_with(NOTHING), "{repo}: {err}");
                // The same when the file is there under a name that is not a licence name.
                std::fs::write(checkout.join(format!("the-{file}")), &kept).unwrap();
                let err = build(&root, &home).unwrap_err();
                assert!(err.contains(&format!("does not contain {title:?}")) && err.ends_with(NOTHING), "{repo}: {err}");
                std::fs::remove_file(checkout.join(format!("the-{file}"))).unwrap();
                std::fs::write(checkout.join(file), &kept).unwrap();
            }
            assert!(build(&root, &home).is_ok());
            done(&root);
        }
    }

    #[test]
    fn the_same_input_gives_the_same_bytes() {
        let (root, home) = fixture("same");
        let first = build(&root, &home).unwrap();
        assert_eq!(build(&root, &home).unwrap(), first);
        // Nothing of this PC or this moment is in it: no path, and a copy elsewhere gives the same text.
        let base = root.parent().unwrap().to_string_lossy().into_owned();
        assert!(!first.0.contains(&base) && !first.0.contains(&base.replace('\\', "/")));
        let (root2, home2) = fixture("same-again");
        assert_eq!(build(&root2, &home2).unwrap(), first);
        // A required fixed entry that is missing is an error.
        std::fs::remove_file(root2.join("crates/unseamless-coop/assets/menu-font.LICENSE.txt")).unwrap();
        assert!(build(&root2, &home2).unwrap_err().ends_with(NOTHING));
        done(&root);
        done(&root2);
    }

    /// The real tree and this PC's cargo cache (reads licence files only; writes nothing). Run by hand:
    /// `cargo test --offline -p launcher --bin unseamless_release -- --ignored the_real_tree --nocapture`.
    #[test]
    #[ignore = "reads this PC's cargo cache"]
    fn the_real_tree_builds_its_notices() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let home = std::env::var_os("CARGO_HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".cargo")))
            .unwrap();
        let (text, components, skipped) = build(&root, &home).unwrap();
        let (bytes, lines) = (text.len(), text.lines().count());
        println!("notices: {components} components ({skipped} never built for this target, skipped), {bytes} bytes, {lines} lines");
    }
}
