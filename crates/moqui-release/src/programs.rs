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

//! What the crates' advisory check cannot see, for `moqui-release advisories`: the programs a build carries or downloads, and
//! the crates taken from git (docs/security/proofs/V15-Secure-Coding-and-Architecture.md, 15.2.1).
//!
//! No one advisory list covers Postgres, OpenSearch, the browser engine and FFmpeg, but each publishes its security fixes as
//! the newest release of a line. So a pinned program has the goal of a high advisory, counted from the day the newest release of
//! its line came out, or its line ended: `endoflife.date` has both for them, but no day of the releases before the newest, so
//! one that comes within the goal puts it off (CEF's index has them all). Not every such release fixes a vulnerability;
//! the check asks for it all the same. pgvector is in no such list and is not checked.
//!
//! CEF is judged by its own index and by Chromium's releases: CEF follows Chromium's Extended Stable line too, which gets
//! fixes for eight weeks, and `endoflife.date` has that milestone as ended after four.
//!
//! A crate of a git fork keeps the version of the crate it is a fork of, so OSV (`api.osv.dev`), which carries RustSec, is asked
//! for that name and version. A fix the fork took early is still reported, for a person to read.

use std::collections::BTreeSet;
use std::path::Path;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Unit};
use serde_json::{json, Value};

use crate::cmd;
use crate::licenses::Diagnostic;
use crate::sbom::{self, Locked};

/// The pinned browser snapshots `./moq chromium-download` takes: `MILESTONE PLATFORM REVISION FILE SHA256`, `#` a comment.
pub const CHROMIUM_PINS: &str = "scripts/moq/chromium-snapshots.txt";
/// The CEF archives of the desktop app, each named with the Chromium version in it.
pub const CEF_PINS: &str = "crates/moqui-desktop/cef-archives.sha256";

/// A program at a version, by the name `endoflife.date` has it under; `cef` for the Chromium Embedded Framework.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Program {
    pub product: &'static str,
    pub version: String,
    /// The file that pins it.
    pub from: String,
}

/// The programs pinned in the repository at `root`, and in the build scripts `pins`.
///
/// # Errors
///
/// A file that pins one is not there, or names no version: what was not found is not passed.
pub fn pinned(root: &Path, pins: &[String]) -> Result<Vec<Program>, String> {
    let read = |rel: &str| std::fs::read_to_string(root.join(rel)).map_err(|e| format!("{rel}: {e}"));
    let program = |product, version: &str, from: &str| Program {
        product,
        version: version.to_string(),
        from: from.to_string(),
    };
    let mut found = BTreeSet::new();
    let config = ".cargo/config.toml";
    let text = read(config)?;
    for (product, variable) in [
        ("postgresql", "POSTGRESQL_VERSION"),
        ("opensearch", "MOQUI_OPENSEARCH_VERSION"),
    ] {
        let version = sbom::config_version(&text, variable).ok_or_else(|| format!("{config} has no {variable}"))?;
        found.insert(program(product, &version, config));
    }
    // 156.0.35 of 156.0.35+gee5e2fa
    let cef = cef_archives(&read(CEF_PINS)?)
        .into_iter()
        .map(|a| a.cef.split('+').next().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    let snapshots = snapshots(&read(CHROMIUM_PINS)?)?;
    for (product, versions, from) in [
        ("cef", cef, CEF_PINS),
        (
            "chrome",
            snapshots.into_iter().map(|s| s.milestone).collect(),
            CHROMIUM_PINS,
        ),
    ] {
        if versions.is_empty() {
            return Err(format!("{from} names no version"));
        }
        found.extend(versions.iter().map(|version| program(product, version, from)));
    }
    for rel in pins {
        let version = read(rel)?
            .lines()
            .find_map(|line| {
                Some(
                    line.strip_prefix("FFMPEG_VERSION=")?
                        .split_whitespace()
                        .next()?
                        .to_string(),
                )
            })
            .ok_or_else(|| format!("{rel} has no FFMPEG_VERSION"))?;
        found.insert(program("ffmpeg", &version, rel));
    }
    Ok(found.into_iter().collect())
}

/// A CEF archive of the desktop app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CefArchive {
    pub file: String,
    pub cef: String,
    pub chromium: String,
    pub sha256: String,
}

/// The archives of `cef-archives.sha256`: `SHA256  cef_binary_<cef>+chromium-<chromium>_<platform>.tar.bz2`.
pub fn cef_archives(text: &str) -> Vec<CefArchive> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let (sha256, file) = line.split_once("  ")?;
            let (cef, rest) = file.strip_prefix("cef_binary_")?.split_once("+chromium-")?;
            Some(CefArchive {
                file: file.to_string(),
                cef: cef.to_string(),
                chromium: rest.split('_').next()?.to_string(),
                sha256: sha256.to_string(),
            })
        })
        .collect()
}

/// A pinned Chromium snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub milestone: String,
    pub platform: String,
    pub revision: String,
    pub file: String,
    pub sha256: String,
}

/// The snapshots of [`CHROMIUM_PINS`]' text.
pub fn snapshots(text: &str) -> Result<Vec<Snapshot>, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| match line.split_whitespace().collect::<Vec<_>>()[..] {
            [milestone, platform, revision, file, sha256] => Ok(Snapshot {
                milestone: milestone.to_string(),
                platform: platform.to_string(),
                revision: revision.to_string(),
                file: file.to_string(),
                sha256: sha256.to_string(),
            }),
            _ => Err(format!("{CHROMIUM_PINS} has a line of another form: {line}")),
        })
        .collect()
}

/// What `product`, the answer of `endoflife.date` for the program, says of it: None when it is the newest of a line that is
/// kept up, else a finding of the day it was not any more.
///
/// # Errors
///
/// The answer has no line the version is of: what is not known is not passed.
pub fn outdated(program: &Program, product: &Value) -> Result<Option<Diagnostic>, String> {
    let unknown = || format!("endoflife.date knows no {} {}", program.product, program.version);
    let releases = product["result"]["releases"].as_array().ok_or_else(unknown)?;
    // the longest name the version begins with: 8.1 of 8.1.4, 18 of 18.6.0
    let line = releases
        .iter()
        .filter(|release| {
            release["name"].as_str().is_some_and(|name| {
                program
                    .version
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
        })
        .max_by_key(|release| release["name"].as_str().map_or(0, str::len))
        .ok_or_else(unknown)?;
    let name = line["name"].as_str().unwrap_or_default();
    let latest = line["latest"]["name"].as_str();
    let ended = line["isEol"] == true;
    let (message, date) = match latest {
        _ if ended => (format!("line {name} gets no fixes any more"), line["eolFrom"].as_str()),
        Some(latest) if numbers(latest) > numbers(&program.version) => {
            (format!("{latest} is out"), line["latest"]["date"].as_str())
        }
        _ => return Ok(None),
    };
    Ok(Some(behind(program, message, date.map(str::to_string))))
}

/// The finding that `program` is behind since `date`.
fn behind(program: &Program, message: String, date: Option<String>) -> Diagnostic {
    Diagnostic {
        severity: "error".to_string(),
        // the goal of a high advisory: which of its fixes are worse, the list does not tell
        code: "vulnerability".to_string(),
        message,
        subject: format!("{} {}", program.product, program.version),
        advisory: None,
        date,
        cvss: None,
        description: "severity: high".to_string(),
    }
}

/// The days without a release after which a Chromium line has ended: a kept line gets one every week or two.
const CHROMIUM_LINE_DAYS: i32 = 28;

/// What CEF's `index` of its builds and Chromium's `releases` of its Stable and Extended Stable channels say of a CEF
/// version: None when it is the newest stable build of a line that Chromium still fixes. A line with a newer build is behind
/// since the first of them, so builds that go on coming do not put the goal off.
///
/// # Errors
///
/// The index has no such build, or no releases are given.
pub fn cef_outdated(
    program: &Program,
    index: &Value,
    releases: &[Value],
    today: Date,
) -> Result<Option<Diagnostic>, String> {
    let milestone = program.version.split('.').next().unwrap_or_default();
    let of_line = format!("{milestone}.");
    // (the version, the day), of any platform: they are built together
    let builds: BTreeSet<(Vec<u64>, String, String)> = index
        .as_object()
        .into_iter()
        .flat_map(|platforms| platforms.values())
        .flat_map(|platform| platform["versions"].as_array().into_iter().flatten())
        .filter(|build| build["channel"] == "stable")
        .filter_map(|build| {
            let version = build["cef_version"].as_str()?.split('+').next()?;
            let day = build["files"][0]["last_modified"].as_str()?.get(..10)?;
            version
                .starts_with(&of_line)
                .then(|| (numbers(version), version.to_string(), day.to_string()))
        })
        .collect();
    let ours = numbers(&program.version);
    if !builds.iter().any(|(version, ..)| *version == ours) {
        return Err(format!("CEF's index has no stable build {}", program.version));
    }
    if let (Some((.., since)), Some((_, newest, _))) =
        (builds.iter().find(|(version, ..)| *version > ours), builds.last())
    {
        return Ok(Some(behind(
            program,
            format!("{newest} is out"),
            Some(since.to_string()),
        )));
    }
    let days: Vec<(bool, Date)> = releases
        .iter()
        .filter_map(|release| {
            let at = Timestamp::from_millisecond(release["time"].as_i64()?).ok()?;
            Some((
                release["milestone"].as_u64()?.to_string() == milestone,
                at.to_zoned_datetime(TimeZone::UTC).date(),
            ))
        })
        .collect();
    let oldest = days
        .iter()
        .map(|(_, day)| *day)
        .min()
        .ok_or("Chromium's releases were not given")?;
    // the line's last release, or a day it was already without one
    let last = days
        .iter()
        .filter(|(of_line, _)| *of_line)
        .map(|(_, day)| *day)
        .max()
        .unwrap_or(oldest);
    let kept = today.since((Unit::Day, last)).map_err(|e| e.to_string())?.get_days() <= CHROMIUM_LINE_DAYS;
    Ok((!kept).then(|| {
        behind(
            program,
            format!("line {milestone} gets no fixes any more"),
            Some(last.to_string()),
        )
    }))
}

/// A version's numbers without the zeros at its end, so 18.6.0 is 18.6.
fn numbers(version: &str) -> Vec<u64> {
    let mut parts: Vec<u64> = version.split('.').map(|part| part.parse().unwrap_or(0)).collect();
    while parts.last() == Some(&0) {
        parts.pop();
    }
    parts
}

/// The crates of the locks' texts that are taken from a git repository, each name and version once.
pub fn from_git(locks: &[String]) -> BTreeSet<(String, String)> {
    locks
        .iter()
        .flat_map(|text| sbom::locked(text))
        .filter(|Locked { source, .. }| source.as_deref().is_some_and(|source| source.starts_with("git+")))
        .map(|locked| (locked.name, locked.version))
        .collect()
}

/// What OSV's `answer` for a crate says: a finding for each advisory that is not withdrawn.
pub fn advisories_of(name: &str, version: &str, answer: &Value) -> Vec<Diagnostic> {
    let text = |value: &Value| value.as_str().map(str::to_string);
    answer["vulns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|found| found["withdrawn"].is_null())
        .map(|found| {
            let informational = found["affected"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|affected| affected["database_specific"]["informational"].as_str());
            Diagnostic {
                severity: "error".to_string(),
                code: informational.unwrap_or("vulnerability").to_string(),
                message: text(&found["summary"]).unwrap_or_default(),
                subject: format!("{name} {version} (a git fork)"),
                advisory: text(&found["id"]),
                // 2026-12-01T12:00:00Z
                date: text(&found["published"]).and_then(|at| at.get(..10).map(str::to_string)),
                cvss: found["severity"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find_map(|severity| text(&severity["score"])),
                description: text(&found["details"]).unwrap_or_default(),
            }
        })
        .collect()
}

/// What is found for the pinned programs and the crates from git, each with where it is, and what could not be asked.
pub fn check(root: &Path, apps: &[String], pins: &[String], today: Date) -> (Vec<(String, Diagnostic)>, Vec<String>) {
    let (mut found, mut not_run) = (Vec::new(), Vec::new());
    match pinned(root, pins) {
        Err(e) => not_run.push(e),
        Ok(programs) => {
            for program in programs {
                let answer = if program.product == "cef" {
                    check_cef(root, &program, today)
                } else {
                    let url = format!("https://endoflife.date/api/v1/products/{}/", program.product);
                    fetch(root, &[&url]).and_then(|answer| outdated(&program, &answer))
                };
                match answer {
                    Err(e) => not_run.push(e),
                    Ok(Some(diagnostic)) => found.push((program.from, diagnostic)),
                    Ok(None) => {}
                }
            }
        }
    }
    let mut locks = Vec::new();
    for rel in std::iter::once("Cargo.lock".to_string()).chain(apps.iter().map(|dir| format!("{dir}/Cargo.lock"))) {
        match std::fs::read_to_string(root.join(&rel)) {
            Ok(text) => locks.push(text),
            Err(e) => not_run.push(format!("{rel}: {e}")),
        }
    }
    for (name, version) in from_git(&locks) {
        let query = json!({"package": {"name": name, "ecosystem": "crates.io"}, "version": version}).to_string();
        match fetch(root, &["--data", &query, "https://api.osv.dev/v1/query"]) {
            Err(e) => not_run.push(format!("{name} {version}: {e}")),
            Ok(answer) => found.extend(
                advisories_of(&name, &version, &answer)
                    .into_iter()
                    .map(|diagnostic| ("the locks".to_string(), diagnostic)),
            ),
        }
    }
    (found, not_run)
}

/// [`cef_outdated`] of a CEF version, with what CEF and Chromium publish.
fn check_cef(root: &Path, program: &Program, today: Date) -> Result<Option<Diagnostic>, String> {
    let index = fetch(root, &["https://cef-builds.spotifycdn.com/index.json"])?;
    let mut releases = Vec::new();
    for channel in ["Stable", "Extended"] {
        let url = format!("https://chromiumdash.appspot.com/fetch_releases?channel={channel}&platform=Mac&num=20");
        match fetch(root, &[&url])? {
            Value::Array(found) => releases.extend(found),
            _ => return Err(format!("{url}: no list of releases")),
        }
    }
    cef_outdated(program, &index, &releases, today)
}

/// The JSON curl gets with `args`.
fn fetch(root: &Path, args: &[&str]) -> Result<Value, String> {
    let mut all = vec!["-fsS", "--proto", "=https", "--retry", "2", "--max-time", "60"];
    all.extend_from_slice(args);
    let out = cmd::run(root, "curl", &all)?;
    if !out.ok {
        return Err(format!("{}: {}", args[args.len() - 1], out.error_text()));
    }
    serde_json::from_str(&out.stdout).map_err(|e| format!("{}: {e}", args[args.len() - 1]))
}

#[cfg(test)]
#[path = "programs_tests.rs"]
mod tests;
