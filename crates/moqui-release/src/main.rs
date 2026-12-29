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

//! The release tools (docs/Build-Test.md, Releasing; the Governance proposal's Addendum 2), run by moq:
//!
//! - `audit`: `release-audit-<version>.md`, the licenses, advisories, AUTHORS signatures and versions (audit.rs);
//! - `test-report`: `release-test-<version>.md` from a `./moq release-test` results directory (test_report.rs);
//! - `version`: the version set in every place versions.rs knows (set_version.rs);
//! - `tag`: `v<version>` tags and the release branch in each repository of the release (tag.rs);
//! - `known-issues`: the project's open issues in the file a self audit reads (known_issues.rs);
//! - `notices`: the third-party notices of a binary of the workspace, from the crates it links (notices.rs);
//! - `sbom`: the inventory of a release's third-party components, as CycloneDX JSON (sbom.rs);
//! - `advisories`: the security advisories of the crates, and newer releases of the pinned programs, against the
//!   project's patching goals (advisories.rs, programs.rs);
//! - `mirror-sets`: the generated lists of the components' git-mirrors.xml, written from the locks (mirror_sets.rs);
//! - `torrent`: a torrent beside each file of a release, with the release's homes as web seeds (torrent.rs).

mod advisories;
mod audit;
mod authors;
mod cmd;
#[cfg(test)]
mod crypto_inventory_tests;
mod known_issues;
mod licenses;
#[cfg(test)]
mod lock_fields_tests;
mod mirror_sets;
mod notices;
mod programs;
mod report;
mod repos;
mod sbom;
mod set_version;
mod tag;
mod test_report;
#[cfg(test)]
mod testutil;
mod torrent;
mod versions;

use std::path::PathBuf;
use std::process::ExitCode;

use report::Status;

const USAGE: &str = "usage:
  moqui-release audit [--root DIR] [--version X] [--out FILE] [--app DIR=TARGET]... [--moq PATH]
  moqui-release test-report --dir DIR [--root DIR] [--version X] [--out FILE]
  moqui-release version <version> [component...] [--check] [--root DIR]
  moqui-release tag [--version X] [--push] [--sign] [--root DIR]
  moqui-release known-issues [owner/repository] [--root DIR]
  moqui-release notices --package NAME [--features LIST] [--target TRIPLE] [--title TEXT] [--out FILE] [--root DIR]
  moqui-release sbom --build PACKAGE=FEATURES... [--target TRIPLE,...] [--lock FILE]... [--pins FILE]... [--version X] [--out FILE]
                     [--root DIR]
  moqui-release advisories [--release] [--app DIR=TARGET]... [--pins FILE]... [--root DIR]
  moqui-release mirror-sets [component...] [--check] [--check-urls] [--root DIR]
  moqui-release torrent --web-seed URL... <file>...";

#[derive(Default)]
struct Args {
    root: Option<PathBuf>,
    version: Option<String>,
    out: Option<PathBuf>,
    dir: Option<PathBuf>,
    moq: Option<PathBuf>,
    apps: Vec<(String, String)>,
    builds: Vec<(String, String)>,
    locks: Vec<String>,
    pins: Vec<String>,
    package: Option<String>,
    features: Option<String>,
    target: Option<String>,
    title: Option<String>,
    web_seeds: Vec<String>,
    check: bool,
    check_urls: bool,
    push: bool,
    sign: bool,
    release: bool,
    positional: Vec<String>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let mut value = |name: &str| -> Result<String, String> {
            i += 1;
            args.get(i).cloned().ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--root" => parsed.root = Some(PathBuf::from(value("--root")?)),
            "--version" => parsed.version = Some(value("--version")?),
            "--out" => parsed.out = Some(PathBuf::from(value("--out")?)),
            "--dir" => parsed.dir = Some(PathBuf::from(value("--dir")?)),
            "--moq" => parsed.moq = Some(PathBuf::from(value("--moq")?)),
            "--package" => parsed.package = Some(value("--package")?),
            "--features" => parsed.features = Some(value("--features")?),
            "--target" => parsed.target = Some(value("--target")?),
            "--title" => parsed.title = Some(value("--title")?),
            "--web-seed" => parsed.web_seeds.push(value("--web-seed")?),
            "--app" => {
                let spec = value("--app")?;
                let (dir, target) = spec.split_once('=').ok_or("--app takes DIR=TARGET")?;
                parsed.apps.push((dir.to_string(), target.to_string()));
            }
            "--build" => {
                let spec = value("--build")?;
                let (package, features) = spec.split_once('=').ok_or("--build takes PACKAGE=FEATURES")?;
                parsed.builds.push((package.to_string(), features.to_string()));
            }
            "--lock" => parsed.locks.push(value("--lock")?),
            "--pins" => parsed.pins.push(value("--pins")?),
            "--release" => parsed.release = true,
            "--check" => parsed.check = true,
            "--check-urls" => parsed.check_urls = true,
            "--push" => parsed.push = true,
            "--sign" => parsed.sign = true,
            "-h" | "--help" => return Err(USAGE.to_string()),
            other if other.starts_with('-') => return Err(format!("unknown option {other}\n{USAGE}")),
            other => parsed.positional.push(other.to_string()),
        }
        i += 1;
    }
    Ok(parsed)
}

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = all.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let args = match parse(rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let root = match args.root.clone().map(Ok).unwrap_or_else(std::env::current_dir) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("no current directory: {e}");
            return ExitCode::from(2);
        }
    };
    let result = match command.as_str() {
        "audit" => run_audit(root, args),
        "test-report" => run_test_report(root, args),
        "version" => run_version(root, args),
        "notices" => run_notices(root, args),
        "sbom" => run_sbom(root, args),
        "advisories" => advisories::run(&advisories::Options {
            root,
            apps: args.apps,
            release: args.release,
            pins: args.pins,
        }),
        "mirror-sets" => run_mirror_sets(root, args),
        "known-issues" => {
            let repository = args.positional.first().map_or("moqui/mr-moqui", String::as_str);
            known_issues::run(&root, repository).map(|out| print!("{out}"))
        }
        "torrent" => torrent::run(&args.web_seeds, &args.positional).map(|out| print!("{out}")),
        "tag" => tag::run(
            &root,
            &tag::Options {
                version: args.version,
                push: args.push,
                sign: args.sign,
            },
        )
        .map(|out| {
            print!("{out}");
        }),
        other => Err(format!("unknown command {other}\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

fn version_or_workspace(root: &std::path::Path, given: Option<String>) -> Result<String, String> {
    match given {
        Some(v) => Ok(v),
        None => versions::workspace_version(root),
    }
}

/// Writes a report and says where; a failed check makes the exit non-zero after the report is written.
fn write_report(out: PathBuf, text: &str, worst: Status) -> Result<(), String> {
    std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("Wrote {}", out.display());
    match worst {
        Status::Fail => Err("The report has failed checks: see its Summary.".to_string()),
        Status::NotRun => Err("Some checks did not run: see the report's Summary.".to_string()),
        _ => Ok(()),
    }
}

fn run_audit(root: PathBuf, args: Args) -> Result<(), String> {
    let version = version_or_workspace(&root, args.version)?;
    let out = args
        .out
        .unwrap_or_else(|| PathBuf::from(format!("release-audit-{version}.md")));
    let opts = audit::Options {
        root,
        version,
        apps: args.apps,
        moq: args.moq,
    };
    let (text, worst) = audit::run(&opts);
    write_report(out, &text, worst)
}

fn run_test_report(root: PathBuf, args: Args) -> Result<(), String> {
    let dir = args
        .dir
        .ok_or("test-report needs --dir, a ./moq release-test results directory")?;
    let version = version_or_workspace(&root, args.version)?;
    let out = args
        .out
        .unwrap_or_else(|| PathBuf::from(format!("release-test-{version}.md")));
    let (text, worst) = test_report::run(&test_report::Options { root, dir, version });
    write_report(out, &text, worst)
}

fn run_version(root: PathBuf, args: Args) -> Result<(), String> {
    let (version, names) = args
        .positional
        .split_first()
        .ok_or("version needs the version to set")?;
    let changes = set_version::plan(&root, version, names)?;
    if changes.is_empty() {
        println!("Every place is at {version} already.");
        return Ok(());
    }
    print!("{}", set_version::describe(&root, &changes));
    if args.check {
        println!("Not written (--check).");
        return Ok(());
    }
    for note in set_version::apply(&root, &changes)? {
        println!("{note}");
    }
    println!("Written. Read the diffs and commit in each repository: ./moq git diff");
    Ok(())
}

fn run_mirror_sets(root: PathBuf, args: Args) -> Result<(), String> {
    let mode = match (args.check, args.check_urls) {
        (true, true) => return Err("mirror-sets takes --check or --check-urls, not both".to_string()),
        (true, false) => mirror_sets::Mode::Check,
        (false, true) => mirror_sets::Mode::CheckUrls,
        (false, false) => mirror_sets::Mode::Write,
    };
    mirror_sets::run(&mirror_sets::Options {
        root,
        components: args.positional,
        mode,
    })
}

/// The inventory of `--build`'s binaries and the repository's libraries, to `--out` or standard output.
fn run_sbom(root: PathBuf, args: Args) -> Result<(), String> {
    let version = version_or_workspace(&root, args.version)?;
    // every crate of the lock on disk first, for the offline reads (a CI job's new CARGO_HOME)
    let fetch = cmd::run(&root, "cargo", &["fetch", "--locked"])?;
    if !fetch.ok {
        return Err(format!("cargo fetch --locked: {}", fetch.error_text()));
    }
    let text = sbom::run(&sbom::Options {
        root,
        version,
        builds: args.builds,
        target: args.target,
        locks: args.locks,
        pins: args.pins,
    })?;
    write_or_print(args.out, &text)
}

/// The notices of `--package`'s binary for its features and target, to `--out` or standard output.
fn run_notices(root: PathBuf, args: Args) -> Result<(), String> {
    let package = args
        .package
        .ok_or("notices needs --package, the workspace package whose binary they are for")?;
    let text = notices::run(&notices::Options {
        root,
        package,
        features: args.features,
        target: args.target,
        title: args.title,
    })?;
    write_or_print(args.out, &text)
}

fn write_or_print(out: Option<PathBuf>, text: &str) -> Result<(), String> {
    match out {
        Some(out) => std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display())),
        None => {
            print!("{text}");
            Ok(())
        }
    }
}
