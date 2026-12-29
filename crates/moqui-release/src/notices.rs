/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The third-party notices of one binary of the workspace (`moqui-release notices`): the crates `cargo tree` says that
//! package links for its features and target, and each one's licence and notice files, with a git crate's workspace's
//! own (candle's crates carry candle's licences at its root, and candle-vulkan-kernels ggml's MIT notice for the
//! shaders it ports). Each text is written once, with the crates it covers. MIT, BSD, Apache-2.0 and the rest ask for
//! their notices to travel with the binary (plans/archive/License-Review.md, Result); `./moq archive
//! --ml-helper-downloads` puts the ML helpers' in their downloads (plans/archive/Candle-Vulkan.md §6, RH5).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::cmd;
use crate::licenses::{self, Package};

/// What `notices` is asked for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub root: PathBuf,
    /// The workspace package whose binary the notices are for.
    pub package: String,
    /// Its cargo features for the build, comma separated.
    pub features: Option<String>,
    /// The target triple, else the host's.
    pub target: Option<String>,
    /// The first line, else "Third-party notices of <package>".
    pub title: Option<String>,
}

/// A third-party crate linked, with its licence and notice texts (each a file label and the text).
#[derive(Debug, Clone)]
pub struct Linked {
    pub package: Package,
    pub texts: Vec<(String, String)>,
}

/// The notices of `opts.package`'s build, as text.
///
/// # Errors
///
/// cargo fetch, cargo tree or cargo metadata fails (tree and metadata run `--locked --offline` after the fetch), or a
/// crate linked is not in the metadata.
pub fn run(opts: &Options) -> Result<String, String> {
    // every crate of the lock on disk first, so the offline reads find each one's files (a fresh CARGO_HOME, a CI job)
    let fetch = cmd::run(&opts.root, "cargo", &["fetch", "--locked"])?;
    if !fetch.ok {
        return Err(format!("cargo fetch --locked: {}", fetch.error_text()));
    }
    let linked = linked_names(opts)?;
    // every feature, so the optional crates a build's features link are among them
    let packages = licenses::cargo_packages_with(&opts.root, &opts.root.join("Cargo.toml"), &["--all-features"])?;
    let mut ours = Vec::new();
    let mut crates = Vec::new();
    for (name, version) in &linked {
        let found: Vec<&Package> = packages
            .iter()
            .filter(|p| &p.name == name && &p.version == version)
            .collect();
        if found.is_empty() {
            return Err(format!(
                "{name} {version}, which cargo tree lists, is not in cargo metadata's packages"
            ));
        }
        for package in found {
            if package.source.is_none() {
                ours.push(package.name.clone());
            } else {
                let mut texts = texts_of(package);
                texts.extend(ported_notices(&package.name, &texts));
                crates.push(Linked {
                    package: package.clone(),
                    texts,
                });
            }
        }
    }
    let title = opts
        .title
        .clone()
        .unwrap_or_else(|| format!("Third-party notices of {}", opts.package));
    Ok(render(&title, &command_of(opts).join(" "), &ours, &crates))
}

/// The cargo tree command for `opts`: the crates built into the package's binary (normal dependencies, so no build
/// scripts', tests' or proc macros', which run at build time and ship nothing), for its features and target.
fn command_of(opts: &Options) -> Vec<String> {
    let mut args: Vec<String> = [
        "tree",
        "-p",
        &opts.package,
        "-e",
        "normal,no-proc-macro",
        "--prefix",
        "none",
        "--format",
        "{p}",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(features) = opts.features.as_deref().filter(|f| !f.is_empty()) {
        args.extend(["--features".to_string(), features.to_string()]);
    }
    if let Some(target) = &opts.target {
        args.extend(["--target".to_string(), target.clone()]);
    }
    args.extend(["--locked".to_string(), "--offline".to_string()]);
    args
}

fn linked_names(opts: &Options) -> Result<BTreeSet<(String, String)>, String> {
    let args = command_of(opts);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = cmd::run(&opts.root, "cargo", &refs)?;
    if !out.ok {
        return Err(format!("cargo {}: {}", args.join(" "), out.error_text()));
    }
    let names = tree_names(&out.stdout);
    if names.is_empty() {
        return Err(format!("cargo {} listed no crates", args.join(" ")));
    }
    Ok(names)
}

/// The crates of cargo tree's `--prefix none --format {p}` lines: each name and version once (a repeat's ` (*)`, a
/// source in parentheses and `(proc-macro)` after them).
pub fn tree_names(stdout: &str) -> BTreeSet<(String, String)> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next()?;
            let version = words.next()?.strip_prefix('v')?;
            Some((name.to_string(), version.to_string()))
        })
        .collect()
}

/// Whether a file's name says it is a licence or notice (`LICENSE`, `LICENSE-MIT`, `COPYING`, `NOTICE.md`, ...), and
/// not code that happens to be named so.
pub fn is_licence_name(name: &str) -> bool {
    const STEMS: [&str; 6] = ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"];
    const CODE: [&str; 9] = ["rs", "toml", "json", "py", "c", "h", "sh", "yml", "yaml"];
    let upper = name.to_ascii_uppercase();
    if !STEMS.iter().any(|stem| upper.starts_with(stem)) {
        return false;
    }
    match name.rsplit_once('.') {
        Some((_, ext)) => !CODE.contains(&ext.to_ascii_lowercase().as_str()),
        None => true,
    }
}

/// The licence and notice files at the top of `dir` and in its `LICENSES/` (or `licenses/`) directory, sorted.
pub fn licence_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_file() && is_licence_name(&name) {
            files.push(path);
        } else if path.is_dir() && name.eq_ignore_ascii_case("licenses") {
            if let Ok(inner) = std::fs::read_dir(&path) {
                files.extend(inner.flatten().map(|e| e.path()).filter(|p| p.is_file()));
            }
        }
    }
    files.sort();
    files
}

/// The root of the cargo workspace `dir` is a member of, when that is above it: the nearest of its parents (three at
/// most, inside a git checkout) whose Cargo.toml has a `[workspace]`.
pub fn workspace_above(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().skip(1).take(3).find_map(|up| {
        let text = std::fs::read_to_string(up.join("Cargo.toml")).ok()?;
        text.lines()
            .any(|line| line.trim() == "[workspace]")
            .then(|| up.to_path_buf())
    })
}

/// Licence files deeper in a crate than [`licence_files`] looks, by crate: the notices of code a crate vendors or
/// derives from another project (Unicode's tables, aws-lc's C and its Fiat code, a vendored crate).
const EXTRA_FILES: &[(&str, &str)] = &[
    ("regex-syntax", "src/unicode_tables/LICENSE-UNICODE"),
    ("aws-lc-sys", "aws-lc/LICENSE"),
    ("aws-lc-sys", "aws-lc/third_party/fiat/LICENSE"),
    ("aws-lc-fips-sys", "aws-lc/LICENSE"),
    ("minijinja", "src/vendor/self_cell/LICENSE"),
    ("tracing-core", "src/spin/LICENSE"),
];

/// The files of [`EXTRA_FILES`] for the crate `name` in `dir`, those that are there.
pub fn extra_files(name: &str, dir: &Path) -> Vec<PathBuf> {
    EXTRA_FILES
        .iter()
        .filter(|(crate_name, _)| *crate_name == name)
        .map(|(_, file)| dir.join(file))
        .filter(|path| path.is_file())
        .collect()
}

/// A package's licence and notice texts, labelled by their files: its own, the one its `license-file` names, the
/// deeper ones [`EXTRA_FILES`] names, and for a crate from git its workspace root's, which cargo packages for crates.io
/// but a git checkout does not.
fn texts_of(package: &Package) -> Vec<(String, String)> {
    let Some(dir) = package.manifest.parent() else {
        return Vec::new();
    };
    let mut files = licence_files(dir);
    let named = package.license_file.iter().map(|file| dir.join(file));
    for path in named.chain(extra_files(&package.name, dir)) {
        if path.is_file() && !files.contains(&path) {
            files.push(path);
        }
    }
    let mut labels: Vec<(PathBuf, String)> = files
        .into_iter()
        .map(|path| {
            let label = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
            (path, label)
        })
        .collect();
    if package.source.as_deref().is_some_and(|s| s.starts_with("git+")) {
        if let Some(root) = workspace_above(dir) {
            for path in licence_files(&root) {
                let label = format!(
                    "{} (its workspace's)",
                    path.strip_prefix(&root).unwrap_or(&path).display()
                );
                labels.push((path, label));
            }
        }
    }
    labels
        .into_iter()
        .filter_map(|(path, label)| {
            let bytes = std::fs::read(&path).ok()?;
            let text = normalize(&String::from_utf8_lossy(&bytes));
            (!text.is_empty()).then_some((label, text))
        })
        .collect()
}

/// ggml's MIT licence, as candle-vulkan-kernels carries it (`LICENSE-ggml`).
const GGML_MIT: &str = "MIT License

Copyright (c) 2023-2026 The ggml authors

Permission is hereby granted, free of charge, to any person obtaining a copy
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

/// The crates whose code ports another project's without carrying its notice, and that notice: candle-core's quantized
/// CPU code and candle's CUDA and Metal kernels adapt ggml's and llama.cpp's (MIT, the ggml authors), where
/// candle-vulkan-kernels has `LICENSE-ggml`.
const PORTED: &[(&str, &str, &str)] = &[
    (
        "candle-core",
        "ggml's MIT licence (its quantized types and CPU kernels port ggml's)",
        GGML_MIT,
    ),
    (
        "candle-kernels",
        "ggml's MIT licence (its CUDA kernels adapt ggml's and llama.cpp's)",
        GGML_MIT,
    ),
    (
        "candle-metal-kernels",
        "ggml's MIT licence (its Metal kernels adapt ggml's)",
        GGML_MIT,
    ),
];

/// The notices [`PORTED`] adds to the crate `name` whose own `texts` do not have them already.
pub fn ported_notices(name: &str, texts: &[(String, String)]) -> Vec<(String, String)> {
    PORTED
        .iter()
        .filter(|(crate_name, _, text)| *crate_name == name && !texts.iter().any(|(_, have)| have == text))
        .map(|(_, label, text)| (label.to_string(), text.to_string()))
        .collect()
}

/// The third-party data compiled into our own crates that asks for its notice: the crate, what it is, and the notice.
const EMBEDDED_DATA: &[(&str, &str, &str)] = &[(
    "moqui-core",
    "the common and breached passwords a new password may not be (data/common_passwords.bin): shortened hashes of \
     100k-most-used-passwords-NCSC.txt of github.com/danielmiessler/SecLists, from the UK NCSC's list of Have I Been \
     Pwned",
    include_str!("../../moqui-core/data/common_passwords.LICENSE"),
)];

/// A text with LF line ends, no trailing spaces and no blank lines at either end, so copies differing only there are
/// one text.
pub fn normalize(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let start = lines.iter().position(|l| !l.is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !l.is_empty()).map_or(start, |i| i + 1);
    lines[start..end].join("\n")
}

/// The MIT licence's terms, for a crate under MIT that carries no file: its copyright is its authors'.
const MIT_TERMS: &str =
    "Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the \"Software\"), to deal in the Software without restriction, including without
limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software,
and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.";

/// The Apache License 2.0's standard text, for a crate under it that carries no file.
const APACHE_2_0: &str = include_str!("Apache-2.0.txt");

/// Whether the package's licence expression names `id` (`MIT/Apache-2.0` and `(MIT OR Zlib)` as well as `MIT`).
pub fn names_licence(package: &Package, id: &str) -> bool {
    package.license.as_deref().is_some_and(|expression| {
        expression
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '+'))
            .any(|word| word == id)
    })
}

const RULE: &str = "========================================================================";

/// The notices: what the binary is and what it links, the crates with the texts that cover each, then each text once.
pub fn render(title: &str, command: &str, ours: &[String], crates: &[Linked]) -> String {
    // each distinct text once, numbered in the order the crates (sorted by name) first name it
    let mut texts: Vec<(&str, Vec<String>)> = Vec::new();
    let mut index: BTreeMap<&str, usize> = BTreeMap::new();
    let mut refs: Vec<Vec<usize>> = Vec::new();
    for linked in crates {
        let mut mine = Vec::new();
        for (label, text) in &linked.texts {
            let n = *index.entry(text.as_str()).or_insert_with(|| {
                texts.push((text.as_str(), Vec::new()));
                texts.len() - 1
            });
            texts[n]
                .1
                .push(format!("{} {} {label}", linked.package.name, linked.package.version));
            if !mine.contains(&n) {
                mine.push(n);
            }
        }
        mine.sort_unstable();
        refs.push(mine);
    }
    let mut ours: Vec<&str> = ours.iter().map(String::as_str).collect();
    ours.sort_unstable();
    ours.dedup();
    let mut out = format!("{title}\n\n");
    out.push_str(&format!(
        "Its own code is MR Moqui's, in the public domain under CC0 1.0 Universal plus a Grant of Patent License\n\
         (LICENSE.md), from the workspace's crates\n  {}.\n\
         It links the {} third-party crates below, each under its own licence. Their licence and notice files follow,\n\
         each text once, numbered, with the crates and files it is in; a crate from git also has its workspace's.\n\
         The crates are the ones `cargo {command}` lists.\n\n",
        ours.join(", "),
        crates.len()
    ));
    out.push_str(&format!("Crates ({})\n", crates.len()));
    let width = crates
        .iter()
        .map(|c| c.package.name.len() + c.package.version.len() + 1)
        .max()
        .unwrap_or(0);
    let mut bare = Vec::new();
    for (linked, mine) in crates.iter().zip(&refs) {
        let package = &linked.package;
        let id = format!("{} {}", package.name, package.version);
        let texts = if mine.is_empty() {
            bare.push(linked);
            "no licence file: see the end".to_string()
        } else {
            mine.iter()
                .map(|n| format!("[{}]", n + 1))
                .collect::<Vec<_>>()
                .join(" ")
        };
        out.push_str(&format!("  {id:<width$}  {}  {texts}\n", package.license_text()));
    }
    for (n, (text, covers)) in texts.iter().enumerate() {
        out.push_str(&format!(
            "\n{RULE}\n[{}] {}\n{RULE}\n\n{text}\n",
            n + 1,
            covers.join("; ")
        ));
    }
    for (name, what, text) in EMBEDDED_DATA {
        if ours.contains(name) {
            out.push_str(&format!("\n{RULE}\nData in {name}: {what}\n{RULE}\n\n{}\n", normalize(text)));
        }
    }
    if !bare.is_empty() {
        out.push_str(&format!(
            "\n{RULE}\nCrates that carry no licence file: each is under the licence it names, by its authors\n{RULE}\n\n"
        ));
        for linked in &bare {
            let package = &linked.package;
            let authors = if package.authors.is_empty() {
                "its authors".to_string()
            } else {
                package.authors.join(", ")
            };
            out.push_str(&format!(
                "{} {} ({}): Copyright (c) {authors}\n",
                package.name,
                package.version,
                package.license_text()
            ));
        }
        if bare.iter().any(|l| names_licence(&l.package, "MIT")) {
            out.push_str(&format!(
                "\nThe MIT licence's terms, for those under MIT:\n\n{MIT_TERMS}\n"
            ));
        }
        if bare.iter().any(|l| names_licence(&l.package, "Apache-2.0")) {
            let apache = normalize(APACHE_2_0);
            match texts.iter().position(|(text, _)| *text == apache) {
                Some(n) => out.push_str(&format!(
                    "\nThe Apache License 2.0, for those under it, is [{}] above.\n",
                    n + 1
                )),
                None => out.push_str(&format!("\nThe Apache License 2.0, for those under it:\n\n{apache}\n")),
            }
        }
        out.push_str("\nAny other licence named is the standard text at https://spdx.org/licenses/.\n");
    }
    out
}

#[cfg(test)]
#[path = "notices_tests.rs"]
mod tests;
