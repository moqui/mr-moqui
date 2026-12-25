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

//! The inventory of the third-party components of a release (`moqui-release sbom`, `./moq sbom`), as CycloneDX 1.6 JSON:
//! the crates each build links (`cargo tree`, from Cargo.lock, with the lock's checksum), the crates that only run while
//! building (scope `excluded`), the libraries of each component's `MANIFEST.json`, the packages of its JavaScript locks
//! that those libraries bundle or are built with, the programs `.cargo/config.toml` pins by version, and what is built
//! outside the workspace: the crates of the apps' and the GPL helper's own locks, the archives a build script pins (the GPL
//! helper's FFmpeg), the desktop app's browser engine, the Chromium `./moq chromium-download` takes, and the libraries the
//! Android builds name themselves (what those bring in turn, Gradle resolves as it builds). It is written here, with no tool to download
//! (docs/security/proofs/V15-Secure-Coding-and-Architecture.md, 15.1.2).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::cmd;
use crate::licenses::{self, Library, Package};
use crate::notices;
use crate::programs;

/// The programs a build embeds or `moq` downloads, by their variable in `.cargo/config.toml`'s `[env]`: name, variable,
/// home page.
const PROGRAMS: [(&str, &str, &str); 3] = [
    ("postgresql", "POSTGRESQL_VERSION", "https://www.postgresql.org/"),
    ("pgvector", "PGVECTOR_VERSION", "https://github.com/pgvector/pgvector"),
    ("opensearch", "MOQUI_OPENSEARCH_VERSION", "https://opensearch.org/"),
];

/// What `sbom` is asked for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub root: PathBuf,
    pub version: String,
    /// The binaries of the release: each workspace package and its cargo features (without the default ones), comma
    /// separated.
    pub builds: Vec<(String, String)>,
    /// The target triples the binaries are built for, comma separated, else the host's.
    pub target: Option<String>,
    /// The Cargo.lock of each program built outside the workspace, from the root: every crate it locks, linked or not.
    pub locks: Vec<String>,
    /// The build scripts that pin the archives they build from ([`pinned`]), from the root.
    pub pins: Vec<String>,
}

/// A crate of Cargo.lock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Locked {
    pub name: String,
    pub version: String,
    /// None for a crate of the repository.
    pub source: Option<String>,
    /// SHA-256 of the crate's archive, for a registry's.
    pub checksum: Option<String>,
}

/// The inventory of `opts.builds`, as JSON text.
///
/// # Errors
///
/// Cargo.lock or `.cargo/config.toml` does not read, cargo tree or cargo metadata fails (both `--locked --offline`), or a
/// crate a build links is not in the lock.
pub fn run(opts: &Options) -> Result<String, String> {
    if opts.builds.is_empty() {
        return Err("sbom needs a --build PACKAGE=FEATURES".to_string());
    }
    let read = |rel: &str| std::fs::read_to_string(opts.root.join(rel)).map_err(|e| format!("{rel}: {e}"));
    let lock = locked(&read("Cargo.lock")?);
    let mut linked = BTreeSet::new();
    let mut all = BTreeSet::new();
    for (package, features) in &opts.builds {
        linked.extend(tree(opts, package, features, "normal,no-proc-macro")?);
        all.extend(tree(opts, package, features, "normal,build")?);
    }
    let packages = licenses::cargo_packages_with(&opts.root, &opts.root.join("Cargo.toml"), &["--all-features"])?;
    let mut components = crates(&lock, &linked, &all, &packages)?;
    let libraries: Vec<Library> = licenses::npm_manifests(&opts.root)
        .into_iter()
        .flat_map(|m| m.libraries)
        .collect();
    components.extend(scripts(&libraries));
    for file in licenses::component_files(&opts.root, "package-lock.json") {
        let rel = file.strip_prefix(&opts.root).unwrap_or(&file).display().to_string();
        let packages = npm_locked(&rel, &read(&rel)?)?;
        let listed: BTreeSet<String> = components.iter().map(reference).collect();
        components.extend(
            scripts(&packages)
                .into_iter()
                .filter(|c| !listed.contains(&reference(c))),
        );
    }
    components.extend(pinned_programs(&read(".cargo/config.toml")?)?);
    components.extend(browsers(
        &read(programs::CEF_PINS)?,
        &programs::snapshots(&read(programs::CHROMIUM_PINS)?)?,
    ));
    for file in gradle_files(&opts.root) {
        let rel = file.strip_prefix(&opts.root).unwrap_or(&file).display().to_string();
        add(&mut components, gradle(&read(&rel)?), &rel);
    }
    for rel in &opts.locks {
        let lock = locked(&read(rel)?);
        let all = lock.iter().map(|l| (l.name.clone(), l.version.clone())).collect();
        add(&mut components, crates(&lock, &all, &all, &packages)?, rel);
    }
    for rel in &opts.pins {
        add(&mut components, pinned(rel, &read(rel)?)?, rel);
    }
    let document = document(&opts.version, components);
    serde_json::to_string_pretty(&document)
        .map(|text| text + "\n")
        .map_err(|e| e.to_string())
}

/// Adds to `components` those of `more` that are not in it, each naming the file `rel` it is from.
fn add(components: &mut Vec<Value>, more: Vec<Value>, rel: &str) {
    let mut listed: BTreeSet<String> = components.iter().map(reference).collect();
    for mut component in more {
        if listed.insert(reference(&component)) {
            component["properties"] = json!([{"name": "moqui:from", "value": rel}]);
            components.push(component);
        }
    }
}

/// A component for each archive the build script `rel` pins: a line `NAME_VERSION=`, one `NAME_URL=`, which may hold
/// `$NAME_VERSION`, and one `NAME_SHA256=`.
fn pinned(rel: &str, script: &str) -> Result<Vec<Value>, String> {
    let set = |variable: String| {
        let value = script
            .lines()
            .find_map(|line| line.strip_prefix(&variable)?.strip_prefix('='))?;
        value.split_whitespace().next()
    };
    let mut found = Vec::new();
    for name in script
        .lines()
        .filter_map(|line| line.split_once("_URL=").map(|(name, _)| name))
    {
        let part = |suffix: &str| set(format!("{name}{suffix}")).ok_or_else(|| format!("{rel} has no {name}{suffix}"));
        let (version, url, sum) = (part("_VERSION")?, part("_URL")?, part("_SHA256")?);
        let name = name.to_lowercase();
        found.push(json!({
            "type": "library",
            "bom-ref": format!("{name}@{version}"),
            "name": name,
            "version": version,
            "scope": "optional",
            "externalReferences": [{
                "type": "distribution",
                "url": url.replace(&format!("${}_VERSION", name.to_uppercase()), version),
            }],
            "hashes": [{"alg": "SHA-256", "content": sum}],
        }));
    }
    if found.is_empty() {
        return Err(format!("{rel} pins no archive"));
    }
    Ok(found)
}

/// The crates of a build of `package` along the `edges` cargo tree follows.
fn tree(opts: &Options, package: &str, features: &str, edges: &str) -> Result<BTreeSet<(String, String)>, String> {
    let mut args = vec![
        "tree",
        "-p",
        package,
        "-e",
        edges,
        "--prefix",
        "none",
        "--format",
        "{p}",
        "--no-default-features",
        "--locked",
        "--offline",
    ];
    if !features.is_empty() {
        args.extend(["--features", features]);
    }
    for target in opts.target.iter().flat_map(|t| t.split(',')) {
        args.extend(["--target", target]);
    }
    let out = cmd::run(&opts.root, "cargo", &args)?;
    let names = notices::tree_names(&out.stdout);
    if !out.ok || names.is_empty() {
        return Err(format!("cargo {}: {}", args.join(" "), out.error_text()));
    }
    Ok(names)
}

/// The crates of a Cargo.lock's text.
pub fn locked(text: &str) -> Vec<Locked> {
    let mut found: Vec<Locked> = Vec::new();
    let mut in_package = false;
    for line in text.lines() {
        if line.starts_with('[') {
            in_package = line == "[[package]]";
            if in_package {
                found.push(Locked::default());
            }
            continue;
        }
        let Some(current) = found.last_mut().filter(|_| in_package) else {
            continue;
        };
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let value = value.trim_matches('"').to_string();
        match key {
            "name" => current.name = value,
            "version" => current.version = value,
            "source" => current.source = Some(value),
            "checksum" => current.checksum = Some(value),
            _ => {}
        }
    }
    found
}

/// A component for each third-party crate of `all`: `required` when a binary links it, `excluded` when it only runs while
/// building (a build script, a proc macro). The repository's own crates are left out.
pub fn crates(
    lock: &[Locked],
    linked: &BTreeSet<(String, String)>,
    all: &BTreeSet<(String, String)>,
    packages: &[Package],
) -> Result<Vec<Value>, String> {
    let licence: BTreeMap<(&str, &str), &str> = packages
        .iter()
        .filter_map(|p| Some(((p.name.as_str(), p.version.as_str()), p.license.as_deref()?)))
        .collect();
    let mut components = Vec::new();
    for (name, version) in all {
        let entries: Vec<&Locked> = lock
            .iter()
            .filter(|l| &l.name == name && &l.version == version)
            .collect();
        if entries.is_empty() {
            return Err(format!(
                "{name} {version}, which cargo tree lists, is not in Cargo.lock"
            ));
        }
        for entry in entries {
            let Some(source) = &entry.source else { continue };
            let mut purl = format!("pkg:cargo/{name}@{}", encoded(version));
            if let Some(git) = source.strip_prefix("git+") {
                // git+https://host/path?rev=<rev>#<commit>
                let (url, commit) = git.split_once('#').unwrap_or((git, ""));
                let url = url.split('?').next().unwrap_or(url);
                purl.push_str(&format!("?vcs_url={}", encoded(&format!("git+{url}@{commit}"))));
            }
            let mut component = json!({
                "type": "library",
                "bom-ref": purl,
                "name": name,
                "version": version,
                "scope": if linked.contains(&(name.clone(), version.clone())) { "required" } else { "excluded" },
                "purl": purl,
                "externalReferences": [{"type": "distribution", "url": source.trim_start_matches("registry+")}],
            });
            if let Some(expression) = licence.get(&(name.as_str(), version.as_str())) {
                // `MIT/Apache-2.0` is the older writing of OR
                component["licenses"] = json!([{"expression": expression.replace('/', " OR ")}]);
            }
            if let Some(sum) = &entry.checksum {
                component["hashes"] = json!([{"alg": "SHA-256", "content": sum}]);
            }
            components.push(component);
        }
    }
    Ok(components)
}

/// The packages of a `package-lock.json`, the file `rel`: a library built here bundles most of them and the others build
/// it, which the lock does not tell apart.
fn npm_locked(rel: &str, text: &str) -> Result<Vec<Library>, String> {
    let lock: Value = serde_json::from_str(text).map_err(|e| format!("{rel}: {e}"))?;
    let packages = lock
        .get("packages")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{rel} has no packages"))?;
    let mut found = Vec::new();
    // "" is the project itself; a package is at node_modules/<name>, or under another's node_modules
    for (path, package) in packages.iter().filter(|(path, _)| !path.is_empty()) {
        let text = |key: &str| package.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let installed_as = path.rsplit("node_modules/").next().unwrap_or(path);
        found.push(Library {
            manifest: rel.to_string(),
            name: Some(text("name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| installed_as.to_string()),
            version: text("version"),
            license: text("license"),
            source: text("resolved"),
            integrity: text("integrity"),
        });
    }
    Ok(found)
}

/// What a component is told from another by: its reference in the document.
fn reference(component: &Value) -> String {
    component["bom-ref"].as_str().unwrap_or_default().to_string()
}

/// A component for each JavaScript library, once for a package several files name.
pub fn scripts(libraries: &[Library]) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut components = Vec::new();
    for library in libraries {
        // a manifest writes `@scope/name@1.2.3` or the name alone
        let name = library
            .name
            .strip_suffix(&format!("@{}", library.version))
            .unwrap_or(&library.name);
        let purl = library
            .source
            .starts_with("https://registry.npmjs.org/")
            .then(|| format!("pkg:npm/{}@{}", name.replace('@', "%40"), encoded(&library.version)));
        let reference = purl.clone().unwrap_or_else(|| format!("{}#{name}", library.manifest));
        if !seen.insert(reference.clone()) {
            continue;
        }
        let mut component = json!({
            "type": "library",
            "bom-ref": reference,
            "name": name,
            "version": library.version,
            "scope": "required",
            "properties": [{"name": "moqui:from", "value": library.manifest}],
        });
        if let Some(purl) = purl {
            component["purl"] = json!(purl);
        }
        if !library.license.is_empty() {
            component["licenses"] = json!([{"expression": library.license}]);
        }
        if !library.source.is_empty() {
            component["externalReferences"] = json!([{"type": "distribution", "url": library.source}]);
        }
        if let Some(sum) = library.integrity.strip_prefix("sha512-").and_then(base64_hex) {
            component["hashes"] = json!([{"alg": "SHA-512", "content": sum}]);
        }
        components.push(component);
    }
    components
}

/// A component for each of [`PROGRAMS`], at the version `.cargo/config.toml`'s text pins. `optional`: a build or an
/// instance may be without it.
pub fn pinned_programs(config: &str) -> Result<Vec<Value>, String> {
    PROGRAMS
        .iter()
        .map(|(name, variable, url)| {
            let version =
                config_version(config, variable).ok_or_else(|| format!(".cargo/config.toml has no {variable}"))?;
            Ok(json!({
                "type": "application",
                "bom-ref": format!("{name}@{version}"),
                "name": name,
                "version": version,
                "scope": "optional",
                "externalReferences": [{"type": "website", "url": url}],
            }))
        })
        .collect()
}

/// The version the variable has in `.cargo/config.toml`'s text.
pub fn config_version(config: &str, variable: &str) -> Option<String> {
    config
        .lines()
        .find_map(|line| line.strip_prefix(variable)?.trim_start().strip_prefix('='))
        .and_then(|value| value.split('"').nth(1))
        .map(|version| version.trim_start_matches('=').to_string())
}

/// A component for each browser engine the repository pins: the CEF archives the desktop app is built from, and the
/// Chromium snapshots an instance or a build may download.
fn browsers(cef: &str, snapshots: &[programs::Snapshot]) -> Vec<Value> {
    let component = |name: &str, version: &str, file: &str, scope: &str, sum: &str, from: &str| {
        json!({
            "type": "application",
            "bom-ref": format!("{name}@{version}#{file}"),
            "name": name,
            "version": version,
            "scope": scope,
            "hashes": [{"alg": "SHA-256", "content": sum}],
            "properties": [{"name": "moqui:from", "value": from}, {"name": "moqui:file", "value": file}],
        })
    };
    let mut found: Vec<Value> = programs::cef_archives(cef)
        .iter()
        .map(|archive| {
            let version = format!("{}+chromium-{}", archive.cef, archive.chromium);
            component(
                "cef",
                &version,
                &archive.file,
                "required",
                &archive.sha256,
                programs::CEF_PINS,
            )
        })
        .collect();
    found.extend(snapshots.iter().map(|snapshot| {
        let version = format!("{}-r{}", snapshot.milestone, snapshot.revision);
        let file = format!("{}/{}", snapshot.platform, snapshot.file);
        component(
            "chromium",
            &version,
            &file,
            "optional",
            &snapshot.sha256,
            programs::CHROMIUM_PINS,
        )
    }));
    found
}

/// The Gradle files of the apps and the plugins: every `build.gradle.kts` under a crate's `android` or `gen/android`.
fn gradle_files(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                // a build's output, and Tauri's copy of its own library
                if depth > 0 && !["build", ".gradle", ".tauri"].iter().any(|name| path.ends_with(name)) {
                    walk(&path, depth - 1, found);
                }
            } else if path.ends_with("build.gradle.kts") {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root.join("crates")).into_iter().flatten().flatten() {
        for part in ["android", "gen/android"] {
            walk(&entry.path().join(part), 3, &mut found);
        }
    }
    found.sort();
    found
}

/// A component for each library a Gradle file's text names: `required` for what is in the app, `excluded` for the build's
/// plugins and the tests'. One with no version takes it from the platform (the BOM) named beside it.
fn gradle(text: &str) -> Vec<Value> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| {
            let (configuration, rest) = line.split_once('(')?;
            let scope = match configuration {
                "implementation" | "api" | "runtimeOnly" | "coreLibraryDesugaring" => "required",
                "classpath" | "testImplementation" | "androidTestImplementation" | "kapt" | "ksp" => "excluded",
                _ => return None,
            };
            let rest = rest.strip_prefix("platform(").unwrap_or(rest);
            let coordinates = rest.strip_prefix('"')?.split('"').next()?;
            let mut parts = coordinates.split(':');
            let (group, name, version) = (parts.next()?, parts.next()?, parts.next());
            let mut component = json!({
                "type": "library",
                "group": group,
                "name": name,
                "scope": scope,
                "purl": format!("pkg:maven/{group}/{name}"),
            });
            if let Some(version) = version {
                component["version"] = json!(version);
                component["purl"] = json!(format!("pkg:maven/{group}/{name}@{version}"));
            }
            component["bom-ref"] = component["purl"].clone();
            Some(component)
        })
        .collect()
}

fn document(version: &str, components: Vec<Value>) -> Value {
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {
            "timestamp": jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
            "tools": {"components": [{"type": "application", "name": "moqui-release", "version": env!("CARGO_PKG_VERSION")}]},
            "component": {
                "type": "application",
                "bom-ref": format!("mr-moqui@{version}"),
                "name": "mr-moqui",
                "version": version,
            },
        },
        "components": components,
    })
}

/// A package URL's text, percent encoded but for what stands for itself there.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' | b'~' | b':' | b'/' => {
                char::from(b).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// Base64 (an npm integrity) as the hexadecimal CycloneDX wants, or None for text that is not base64.
fn base64_hex(text: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
#[path = "sbom_tests.rs"]
mod tests;
