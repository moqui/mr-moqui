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

//! `./moq release-audit`: the report a Board member reads to check a release against the Contribution Policy and
//! its version numbers (the Governance proposal's Addendum 2), `release-audit-<version>.md`. Each check that cannot
//! run is a line of the report with its reason; the report is always written, and the exit is non-zero when a check
//! failed or could not run.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::authors::{self, AuthorsFile, How, Resolved};
use crate::cmd;
use crate::licenses::{self, Class, Package};
use crate::mirror_sets;
use crate::report::{cell, fenced, table, Report, Status};
use crate::repos::{self, Repo};
use crate::versions;

pub struct Options {
    pub root: PathBuf,
    /// The version the report is named for.
    pub version: String,
    /// The app crates outside the workspace and the target each is checked for: (directory, target).
    pub apps: Vec<(String, String)>,
    /// moq, to run its audit-js; without it that audit is not run.
    pub moq: Option<PathBuf>,
}

/// The report's Markdown and its worst status.
pub fn run(opts: &Options) -> (String, Status) {
    let mut report = Report::default();
    let root = &opts.root;
    let repos = repos::discover(root);

    let (licenses_md, advisories_md) = licenses_section(opts, &repos, &mut report);
    report.section("Security advisories", advisories_md);
    let repos_md = repos_section(opts, &repos, &mut report);
    report.section("Repositories", repos_md);
    let authors_md = authors_sections(root, &repos, &mut report);
    report.section("AUTHORS signatures", authors_md);
    let versions_md = versions::audit(root, &mut report);
    report.section("Versions", versions_md);
    report.section("Licenses", licenses_md);
    let notes_md = release_notes_section(root, &repos, &mut report);
    report.section("Release notes", notes_md);
    let mirrors_md = mirror_sets::audit(root, &mut report);
    report.section("Mirror sets", mirrors_md);
    report.section("About this report", ABOUT.to_string());

    // the summary lists the checks by area in the order of the sections
    let order = [
        "Advisories",
        "Repositories",
        "AUTHORS",
        "Versions",
        "Licenses",
        "Build",
        "Release notes",
        "Mirror sets",
    ];
    report
        .checks
        .sort_by_key(|c| order.iter().position(|a| *a == c.area).unwrap_or(order.len()));

    let mut header = vec![
        ("Version".to_string(), opts.version.clone()),
        (
            "Date".to_string(),
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M %Z").to_string(),
        ),
    ];
    if let Some(root_repo) = repos.iter().find(|r| r.rel == ".") {
        if let Ok(st) = repos::state(&root_repo.path) {
            header.push(("Root commit".to_string(), format!("{} {}", root_repo.name, st.head)));
        }
    }
    header.push(("Toolchain".to_string(), toolchain(root)));
    let worst = report.worst();
    (
        report.render(&format!("Release audit {}", opts.version), &header),
        worst,
    )
}

const ABOUT: &str = "Made by `./moq release-audit` (crates/moqui-release). The rules: the Governance proposal's \
Contribution Policy (Addendum 1) and Release Process (Addendum 2), and docs/dev/Contributions.md. Git authors are \
joined to signatures by the `## Git History Authors` block at the bottom of each AUTHORS.md, then by a noreply \
address, then by legal name (to confirm with a mapping line). Ahead and behind are as of the last fetch: nothing here \
reaches a network except cargo deny's advisory database and npm audit.\n";

fn toolchain(root: &Path) -> String {
    let tools: [(&str, &[&str]); 6] = [
        ("rustc", &["--version"]),
        ("cargo", &["--version"]),
        ("cargo", &["deny", "--version"]),
        ("node", &["--version"]),
        ("npm", &["--version"]),
        ("git", &["--version"]),
    ];
    tools
        .iter()
        .map(|(program, args)| {
            let label = if args.len() > 1 { "cargo-deny" } else { program };
            match cmd::tool_version(root, program, args) {
                Some(v) => format!(
                    "{label} `{}`",
                    v.trim_start_matches("cargo-deny ")
                        .trim_start_matches(&format!("{label} "))
                ),
                None => format!("{label} missing"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn repos_section(opts: &Options, repos: &[Repo], report: &mut Report) -> String {
    const AREA: &str = "Repositories";
    let tag = format!("v{}", opts.version);
    let mut rows = Vec::new();
    for repo in repos {
        let st = match repos::state(&repo.path) {
            Ok(st) => st,
            Err(e) => {
                report.check(AREA, &repo.rel, Status::NotRun, e);
                continue;
            }
        };
        let mut notes = Vec::new();
        let mut status = Status::Pass;
        if !st.clean() {
            status = status.max(Status::Warn);
            notes.push(format!("{} uncommitted changes", st.changes.len()));
        }
        if st.ahead > 0 {
            status = status.max(Status::Warn);
            notes.push(format!("{} unpushed", st.ahead));
        }
        if st.behind > 0 {
            status = status.max(Status::Warn);
            notes.push(format!(
                "{} behind {}",
                st.behind,
                st.upstream.as_deref().unwrap_or("upstream")
            ));
        }
        if st.upstream.is_none() {
            notes.push("no upstream".to_string());
        }
        if st.branch.is_some() && st.default_branch.is_some() && st.branch != st.default_branch {
            status = status.max(Status::Warn);
            notes.push(format!("not on {}", st.default_branch.as_deref().unwrap_or_default()));
        }
        if repos::tag_exists(&repo.path, &tag) {
            status = status.max(Status::Warn);
            notes.push(format!("{tag} exists"));
        }
        if status != Status::Pass {
            report.check(AREA, &repo.rel, status, notes.join(", "));
        }
        rows.push(vec![
            format!("`{}` ({})", repo.rel, repo.name),
            st.remote.clone().unwrap_or_else(|| "none".to_string()),
            st.branch.clone().unwrap_or_else(|| "detached".to_string()),
            st.head.clone(),
            st.last_tag.clone().unwrap_or_else(|| "none".to_string()),
            st.since_tag.to_string(),
            if notes.is_empty() {
                "clean, even with its upstream".to_string()
            } else {
                notes.join(", ")
            },
        ]);
    }
    if report.checks.iter().all(|c| c.area != AREA) {
        report.check(
            AREA,
            "all repositories",
            Status::Pass,
            format!("{} clean and pushed", repos.len()),
        );
    }
    table(
        &[
            "Repository",
            "Origin",
            "Branch",
            "HEAD",
            "Last v tag",
            "Commits since",
            "State",
        ],
        &rows,
    )
}

fn authors_sections(root: &Path, repos: &[Repo], report: &mut Report) -> String {
    let root_file = std::fs::read_to_string(root.join(authors::AUTHORS_FILE))
        .ok()
        .map(|t| authors::parse(&t));
    let mut out = String::new();
    for repo in repos {
        let fallback = if repo.rel == "." { None } else { root_file.as_ref() };
        out.push_str(&authors_section(repo, fallback, report));
        out.push('\n');
    }
    out
}

fn authors_section(repo: &Repo, root_file: Option<&AuthorsFile>, report: &mut Report) -> String {
    const AREA: &str = "AUTHORS";
    let mut out = format!("### `{}` ({})\n\n", repo.rel, repo.name);
    let Ok(text) = std::fs::read_to_string(repo.path.join(authors::AUTHORS_FILE)) else {
        if license_text(&repo.path).is_some_and(|t| t.contains("GNU GENERAL PUBLIC LICENSE")) {
            report.check(
                AREA,
                &repo.rel,
                Status::Info,
                "a GPL program of its own, outside the Contribution Policy",
            );
            out.push_str("No AUTHORS.md: a GPL-licensed program of its own, run beside moqui and never linked, outside the Contribution Policy.\n");
        } else {
            report.check(AREA, &repo.rel, Status::Fail, "no AUTHORS.md");
            out.push_str("**No AUTHORS.md.**\n");
        }
        return out;
    };
    let file = authors::parse(&text);
    let mut status = Status::Pass;
    let mut notes: Vec<String> = Vec::new();
    if !file.has_waiver || !file.has_patent {
        status = Status::Fail;
        notes.push(
            "a list is missing: both the Copyright Waiver and the Grant of Patent License are needed".to_string(),
        );
    }
    if !file.problems.is_empty() {
        status = status.max(Status::Warn);
        notes.extend(file.problems.iter().cloned());
    }
    if !file.has_map {
        notes.push(format!("no `## {}` section", authors::MAP_HEADING));
    }

    // the two lists, by username without case
    let key = |u: &str| u.to_lowercase();
    let waiver: HashMap<String, &authors::Signature> = file.waiver.iter().map(|s| (key(&s.username), s)).collect();
    let patent: HashMap<String, &authors::Signature> = file.patent.iter().map(|s| (key(&s.username), s)).collect();
    let mut differences = Vec::new();
    for (user, line) in &waiver {
        match patent.get(user) {
            None => differences.push(format!(
                "{} ({}) is in the Copyright Waiver only",
                line.username, line.name
            )),
            Some(p) if p.years != line.years => differences.push(format!(
                "{}: {} in the Copyright Waiver, {} in the Patent License",
                line.username, line.years, p.years
            )),
            Some(_) => {}
        }
    }
    for (user, line) in &patent {
        if !waiver.contains_key(user) {
            differences.push(format!(
                "{} ({}) is in the Grant of Patent License only",
                line.username, line.name
            ));
        }
    }
    differences.sort();
    let irregular: Vec<String> = file
        .waiver
        .iter()
        .chain(&file.patent)
        .filter_map(|s| {
            s.irregular
                .as_ref()
                .map(|i| format!("line {}: {} ({i})", s.line, s.username))
        })
        .collect();

    let signed_names: HashMap<String, String> = file
        .waiver
        .iter()
        .chain(&file.patent)
        .map(|s| (authors::normalize_name(&s.name), s.username.clone()))
        .collect();
    let mut maps: Vec<&[authors::Mapping]> = vec![&file.mappings];
    if let Some(root_file) = root_file {
        maps.push(&root_file.mappings);
    }
    let signed_where =
        |user: &str| -> (bool, bool) { (waiver.contains_key(&key(user)), patent.contains_key(&key(user))) };

    let contributors = match authors::contributors(&repo.path) {
        Ok(c) => c,
        Err(e) => {
            report.check(AREA, &repo.rel, Status::NotRun, e);
            return out;
        }
    };
    let mut rows = Vec::new();
    let (mut not_signed, mut unmapped, mut by_name) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut resolved_users: HashMap<String, String> = HashMap::new();
    for c in &contributors {
        let mut names: Vec<&str> = vec![&c.name];
        names.extend(c.other_names.iter().map(String::as_str));
        let resolved = authors::resolve(&names, &c.email, &maps, &signed_names);
        let (user, how, row_status, note) = match &resolved {
            Resolved::User(user, how) => {
                resolved_users.insert(c.email.to_lowercase(), user.clone());
                let how_text = match how {
                    How::Map => "mapping",
                    How::Noreply => "noreply address",
                    How::Name => "legal name",
                };
                let (row_status, note) = signature_state(signed_where(user));
                if row_status == Status::Fail {
                    not_signed.insert(format!("{user} ({})", c.name));
                }
                let (row_status, note) = if *how == How::Name && row_status == Status::Pass {
                    by_name.insert(format!("{} <{}> as {user}", c.name, c.email));
                    (
                        Status::Warn,
                        "signed; matched by legal name, add a mapping line to confirm".to_string(),
                    )
                } else {
                    (row_status, note)
                };
                (user.clone(), how_text, row_status, note)
            }
            Resolved::Bot(operator) => {
                let (row_status, note) = signature_state(signed_where(operator));
                if row_status == Status::Fail {
                    not_signed.insert(format!("{operator} (operator of {})", c.name));
                }
                (
                    operator.clone(),
                    "bot",
                    row_status,
                    format!("run by {operator}: {note}"),
                )
            }
            Resolved::Ai => (
                String::new(),
                "AI tool",
                Status::Info,
                "an AI tool: its operator's commit".to_string(),
            ),
            Resolved::Unresolved => {
                unmapped.insert(format!("{} <{}>", c.name, c.email));
                (
                    String::new(),
                    "",
                    Status::Fail,
                    "no mapping: add a line to the Git History Authors block".to_string(),
                )
            }
        };
        status = status.max(match row_status {
            Status::Info => Status::Pass,
            s => s,
        });
        let commits = if c.co_authored > 0 {
            format!("{} (+{} co-authored)", c.commits, c.co_authored)
        } else {
            c.commits.to_string()
        };
        let years = if c.first == c.last {
            c.first.to_string()
        } else {
            format!("{}-{}", c.first, c.last)
        };
        let mut author = format!("{} <{}>", c.name, c.email);
        if !c.other_names.is_empty() {
            let _ = write!(author, " (also {})", c.other_names.join(", "));
        }
        rows.push(vec![
            author,
            commits,
            years,
            user,
            how.to_string(),
            row_status.label().to_string(),
            note,
        ]);
    }

    let mut detail = vec![format!("{} commit authors", contributors.len())];
    if !not_signed.is_empty() {
        detail.push(format!(
            "not signed: {}",
            not_signed.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !unmapped.is_empty() {
        detail.push(format!(
            "no mapping: {}",
            unmapped.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !by_name.is_empty() {
        detail.push(format!(
            "by legal name: {}",
            by_name.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !differences.is_empty() {
        status = status.max(Status::Warn);
        detail.push(format!("{} differences between the lists", differences.len()));
    }
    report.check(AREA, &repo.rel, status, detail.join("; "));

    let _ = writeln!(
        out,
        "{} signatures in the Copyright Waiver, {} in the Grant of Patent License; {} commit authors.\n",
        file.waiver.len(),
        file.patent.len(),
        contributors.len()
    );
    out.push_str(&table(
        &["Commit author", "Commits", "Years", "Username", "By", "Result", "Note"],
        &rows,
    ));
    for (title, items) in [
        ("Notes", &notes),
        ("The lists differ", &differences),
        ("Irregular signature lines", &irregular),
    ] {
        if !items.is_empty() {
            let _ = writeln!(out, "\n{title}:\n");
            for item in items {
                let _ = writeln!(out, "- {}", cell(item));
            }
        }
    }

    // who added each signature: a line its own account did not commit is listed, for the carried-over lists too
    if let Ok(adders) = authors::signature_adders(&repo.path) {
        let mut others = Vec::new();
        let mut users: Vec<&String> = waiver
            .keys()
            .chain(patent.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        users.sort();
        for user in users {
            let line = waiver
                .get(user)
                .or_else(|| patent.get(user))
                .expect("a username of the lists");
            let Some((name, email)) = adders.get(&line.username) else {
                continue;
            };
            let adder = resolved_users.get(&email.to_lowercase()).cloned().or_else(|| {
                match authors::resolve(&[name], email, &maps, &signed_names) {
                    Resolved::User(u, _) => Some(u),
                    _ => None,
                }
            });
            if adder.as_deref().map(key) != Some(key(&line.username)) {
                others.push(vec![
                    line.username.clone(),
                    format!("{name} <{email}>"),
                    adder.unwrap_or_default(),
                ]);
            }
        }
        if !others.is_empty() {
            let _ = writeln!(
                out,
                "\nSignatures first committed by another account (expected for lists carried over from an earlier repository):\n"
            );
            out.push_str(&table(&["Signature", "Committed by", "As"], &others));
        }
    }
    out
}

/// A username's signatures: both lists pass, one is a warning, none fails.
fn signature_state((waiver, patent): (bool, bool)) -> (Status, String) {
    match (waiver, patent) {
        (true, true) => (Status::Pass, "signed".to_string()),
        (true, false) => (Status::Warn, "in the Copyright Waiver only".to_string()),
        (false, true) => (Status::Warn, "in the Grant of Patent License only".to_string()),
        (false, false) => (Status::Fail, "not signed".to_string()),
    }
}

fn license_text(dir: &Path) -> Option<String> {
    ["LICENSE.md", "LICENSE", "LICENSE.txt", "COPYING"]
        .iter()
        .find_map(|f| std::fs::read_to_string(dir.join(f)).ok())
}

/// The license sections: (licenses, advisories).
fn licenses_section(opts: &Options, repos: &[Repo], report: &mut Report) -> (String, String) {
    let root = &opts.root;
    let mut out = String::new();
    let mut advisories = String::new();

    // each repository's LICENSE
    let root_license = license_text(root);
    let mut rows = Vec::new();
    for repo in repos {
        let text = license_text(&repo.path);
        let (status, note) = match &text {
            None => (Status::Fail, "no LICENSE file".to_string()),
            Some(t) if t.contains("GNU GENERAL PUBLIC LICENSE") => {
                (Status::Info, "GPL-3.0: a separate program".to_string())
            }
            Some(t) if Some(t) == root_license.as_ref() => (
                Status::Pass,
                "the root's: CC0 1.0 and the Grant of Patent License".to_string(),
            ),
            Some(t) if t.contains("CC0") => (Status::Warn, "CC0, but not the same text as the root's".to_string()),
            Some(_) => (Status::Warn, "not the root's license".to_string()),
        };
        if status != Status::Pass && status != Status::Info {
            report.check("Licenses", format!("{} LICENSE", repo.rel), status, note.clone());
        }
        rows.push(vec![format!("`{}`", repo.rel), status.label().to_string(), note]);
    }
    out.push_str("### Each repository's license\n\n");
    out.push_str(&table(&["Repository", "Result", "License"], &rows));

    // cargo deny: the repository's own policy (deny.toml) and the advisories
    let deny_version = cmd::tool_version(root, "cargo", &["deny", "--version"]);
    let mut advisory_rows = Vec::new();
    let mut deny_rows = Vec::new();
    let checks: [(&str, &str); 4] = [
        ("licenses", "Licenses"),
        ("bans", "Licenses"),
        ("sources", "Licenses"),
        ("advisories", "Advisories"),
    ];
    for (check, area) in checks {
        let name = format!("cargo deny check {check} (workspace)");
        if deny_version.is_none() {
            report.check(
                area,
                name,
                Status::NotRun,
                "no cargo-deny: cargo install --locked cargo-deny",
            );
            continue;
        }
        match licenses::cargo_deny(root, None, None, &[check]) {
            Err(e) => report.check(area, name, Status::NotRun, e),
            Ok(result) => {
                let errors = result.errors().count();
                let warnings = result.warnings().count();
                let status = if errors > 0 || !result.ok {
                    Status::Fail
                } else {
                    Status::Pass
                };
                report.check(area, name, status, format!("{errors} errors, {warnings} warnings"));
                for d in &result.diagnostics {
                    if check == "advisories" {
                        advisory_rows.push(advisory_row("workspace", d));
                    } else {
                        deny_rows.push(vec![
                            check.to_string(),
                            d.severity.clone(),
                            d.code.clone(),
                            d.subject.clone(),
                            d.message.clone(),
                        ]);
                    }
                }
            }
        }
    }
    for (dir, target) in &opts.apps {
        let name = format!("cargo deny check advisories sources ({dir}, {target})");
        if deny_version.is_none() {
            report.check("Advisories", name, Status::NotRun, "no cargo-deny");
            continue;
        }
        let manifest = root.join(dir).join("Cargo.toml");
        match licenses::cargo_deny(root, Some(&manifest), Some(target), &["advisories", "sources"]) {
            Err(e) => report.check("Advisories", name, Status::NotRun, e),
            Ok(result) => {
                let errors = result.errors().count();
                let status = if errors > 0 || !result.ok {
                    Status::Fail
                } else {
                    Status::Pass
                };
                report.check(
                    "Advisories",
                    name,
                    status,
                    format!("{errors} errors, {} warnings", result.warnings().count()),
                );
                for d in &result.diagnostics {
                    advisory_rows.push(advisory_row(&format!("{dir} ({target})"), d));
                }
            }
        }
    }
    advisory_rows.sort();
    advisory_rows.dedup();
    advisories.push_str("### Rust crates (cargo deny check advisories)\n\n");
    advisories.push_str(&table(
        &["Where", "Severity", "Kind", "Crate", "Advisory", "Message"],
        &advisory_rows,
    ));
    advisories.push_str("\n### JavaScript (./moq audit-js)\n\n");
    advisories.push_str(&npm_audit(opts, report));

    out.push_str("\n### cargo deny: deny.toml's licenses, bans and sources (workspace)\n\n");
    out.push_str(&table(&["Check", "Severity", "Code", "Subject", "Message"], &deny_rows));
    if let Ok(text) = std::fs::read_to_string(root.join("deny.toml")) {
        let (allow, exceptions) = licenses::deny_policy(&text);
        let _ = writeln!(out, "\ndeny.toml allows {}; and by name:\n", allow.join(", "));
        let rows: Vec<Vec<String>> = exceptions.into_iter().map(|(c, l)| vec![c, l.join(", ")]).collect();
        out.push_str(&table(&["Crate", "Also allowed"], &rows));
    }

    // the crates of the locks, classed by the Contribution Policy
    out.push_str("\n### Rust crates by license (Cargo.lock)\n\n");
    let workspace = licenses::cargo_packages(root, &root.join("Cargo.toml"));
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    match &workspace {
        Err(e) => {
            report.check(
                "Build",
                "Cargo.lock is current (cargo metadata --locked --offline)",
                Status::Fail,
                e.clone(),
            );
            out.push_str("Not listed: cargo metadata failed.\n");
        }
        Ok(packages) => {
            report.check(
                "Build",
                "Cargo.lock is current (cargo metadata --locked --offline)",
                Status::Pass,
                "",
            );
            out.push_str(&inventory(root, "workspace", packages, &mut seen, report));
        }
    }
    let mut app_dirs: Vec<&String> = opts.apps.iter().map(|(d, _)| d).collect();
    app_dirs.sort();
    app_dirs.dedup();
    for dir in app_dirs {
        let _ = writeln!(out, "\n#### `{dir}`: the crates the workspace does not have\n");
        match licenses::cargo_packages(root, &root.join(dir).join("Cargo.toml")) {
            Err(e) => {
                report.check("Licenses", format!("{dir} crates"), Status::NotRun, e);
                out.push_str("Not listed: cargo metadata failed.\n");
            }
            Ok(packages) => {
                let added: Vec<Package> = packages
                    .into_iter()
                    .filter(|p| !seen.contains(&(p.name.clone(), p.version.clone())))
                    .collect();
                out.push_str(&inventory(root, dir, &added, &mut seen, report));
            }
        }
    }

    // the components' JavaScript libraries
    out.push_str("\n### JavaScript libraries (each component's MANIFEST.json)\n\n");
    out.push_str(&npm_section(root, report));
    (out, advisories)
}

fn advisory_row(place: &str, d: &licenses::Diagnostic) -> Vec<String> {
    vec![
        place.to_string(),
        d.severity.clone(),
        d.code.clone(),
        d.subject.clone(),
        d.advisory.clone().unwrap_or_default(),
        d.message.clone(),
    ]
}

/// The packages of a lock by license, and those not plainly permissive listed one by one.
fn inventory(
    root: &Path,
    place: &str,
    packages: &[Package],
    seen: &mut BTreeSet<(String, String)>,
    report: &mut Report,
) -> String {
    let mut out = String::new();
    let mut third_party = Vec::new();
    let mut listed = Vec::new();
    let mut git_sourced = Vec::new();
    let mut linked_helpers = Vec::new();
    let helpers = root.join("helpers");
    for p in packages {
        seen.insert((p.name.clone(), p.version.clone()));
        if p.manifest.starts_with(&helpers) {
            linked_helpers.push(format!("{} {}", p.name, p.version));
        }
        let ours = p.source.is_none()
            && p.manifest.starts_with(root)
            && !p
                .manifest
                .components()
                .any(|c| c.as_os_str() == "patches" || c.as_os_str() == "vendor");
        if ours {
            continue;
        }
        if p.source.as_deref().is_some_and(|s| s.starts_with("git+")) {
            git_sourced.push(vec![
                p.name.clone(),
                p.version.clone(),
                p.source.clone().unwrap_or_default(),
            ]);
        }
        let class = p.class();
        if class != Class::Permissive {
            let source = match &p.source {
                None => format!(
                    "path: {}",
                    p.manifest.strip_prefix(root).unwrap_or(&p.manifest).display()
                ),
                Some(s) if s.starts_with("git+") => s.clone(),
                Some(_) => "crates.io".to_string(),
            };
            listed.push(vec![
                p.name.clone(),
                p.version.clone(),
                p.license_text(),
                class.label().to_string(),
                source,
            ]);
        }
        third_party.push(p.clone());
    }
    let worst = third_party
        .iter()
        .map(Package::class)
        .max()
        .unwrap_or(Class::Permissive);
    let (status, detail) = match worst {
        Class::StrongCopyleft => (Status::Fail, "a strong copyleft license (GPL or AGPL)".to_string()),
        Class::Unknown => (Status::Warn, "licenses to read: listed under Licenses".to_string()),
        _ => (
            Status::Pass,
            format!("{} third-party crates, permissive or weak copyleft", third_party.len()),
        ),
    };
    report.check(
        "Licenses",
        format!("Contribution Policy: Rust crates ({place})"),
        status,
        detail,
    );
    if !linked_helpers.is_empty() {
        report.check(
            "Licenses",
            format!("no GPL helper linked ({place})"),
            Status::Fail,
            linked_helpers.join(", "),
        );
    } else if place == "workspace" {
        report.check("Licenses", "no GPL helper linked (workspace)", Status::Pass, "");
    }

    let counts: Vec<Vec<String>> = licenses::by_license(&third_party)
        .into_iter()
        .map(|(l, n, c)| vec![l, n.to_string(), c.label().to_string()])
        .collect();
    let _ = writeln!(out, "{} third-party crates.\n", third_party.len());
    out.push_str(&table(&["License", "Crates", "Class"], &counts));
    if !listed.is_empty() {
        out.push_str("\nNot plainly permissive (an OR with a permissive choice counts as permissive):\n\n");
        out.push_str(&table(&["Crate", "Version", "License", "Class", "Source"], &listed));
    }
    if !git_sourced.is_empty() {
        out.push_str("\nFrom git (deny.toml's allow-git), not crates.io:\n\n");
        out.push_str(&table(&["Crate", "Version", "Source"], &git_sourced));
    }
    out
}

fn npm_section(root: &Path, report: &mut Report) -> String {
    let manifests = licenses::npm_manifests(root);
    if manifests.is_empty() {
        report.check(
            "Licenses",
            "Contribution Policy: JavaScript libraries",
            Status::NotRun,
            "no MANIFEST.json under runtime/components",
        );
        return "No MANIFEST.json under runtime/components.\n".to_string();
    }
    let mut out = String::new();
    let mut worst = Class::Permissive;
    let mut count = 0;
    let mut rows = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for m in &manifests {
        if let Some(problem) = &m.notices_problem {
            report.check("Licenses", format!("{} notices", m.file), Status::Fail, problem.clone());
        }
        for lib in &m.libraries {
            count += 1;
            let class = licenses::classify(&lib.license);
            worst = worst.max(class);
            *counts.entry(lib.license.clone()).or_default() += 1;
            if class != Class::Permissive {
                rows.push(vec![
                    lib.name.clone(),
                    lib.version.clone(),
                    lib.license.clone(),
                    class.label().to_string(),
                    lib.manifest.clone(),
                ]);
            }
        }
    }
    let (status, detail) = match worst {
        Class::StrongCopyleft => (Status::Fail, "a strong copyleft license (GPL or AGPL)".to_string()),
        Class::Unknown => (Status::Warn, "licenses to read: listed under Licenses".to_string()),
        _ => (Status::Pass, format!("{count} libraries, permissive or weak copyleft")),
    };
    report.check("Licenses", "Contribution Policy: JavaScript libraries", status, detail);
    let mut by_license: Vec<(String, usize)> = counts.into_iter().collect();
    by_license.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let _ = writeln!(out, "{count} libraries in {} manifests.\n", manifests.len());
    let count_rows: Vec<Vec<String>> = by_license
        .into_iter()
        .map(|(l, n)| {
            let class = licenses::classify(&l).label().to_string();
            vec![l, n.to_string(), class]
        })
        .collect();
    out.push_str(&table(&["License", "Libraries", "Class"], &count_rows));
    if !rows.is_empty() {
        out.push_str("\nNot plainly permissive:\n\n");
        out.push_str(&table(&["Library", "Version", "License", "Class", "Manifest"], &rows));
    }
    out
}

fn npm_audit(opts: &Options, report: &mut Report) -> String {
    let Some(moq) = &opts.moq else {
        report.check(
            "Advisories",
            "./moq audit-js",
            Status::NotRun,
            "run by ./moq release-audit",
        );
        return "Not run.\n".to_string();
    };
    let moq_text = moq.to_string_lossy();
    match cmd::run(&opts.root, "bash", &[&moq_text, "audit-js"]) {
        Err(e) => {
            report.check("Advisories", "./moq audit-js", Status::NotRun, e);
            "Not run.\n".to_string()
        }
        Ok(out) => {
            let status = if out.ok { Status::Pass } else { Status::Fail };
            report.check(
                "Advisories",
                "./moq audit-js",
                status,
                if out.ok { String::new() } else { out.error_text() },
            );
            fenced(&format!("{}{}", out.stdout, out.stderr), 120)
        }
    }
}

fn release_notes_section(root: &Path, repos: &[Repo], report: &mut Report) -> String {
    let framework = versions::workspace_version(root).unwrap_or_default();
    let (components, _) = versions::components(root);
    let listed = versions::listed_addons(root);
    let helpers = versions::helper_crates(root);
    let mut out = String::from(
        "Each repository's ReleaseNotes.md needs a `## Release <version>` section (written by its Moderators). \
         The newest commits since its last tag are listed to help write it.\n",
    );
    for repo in repos {
        let version = if repo.rel == "." {
            Some(framework.clone())
        } else if let Some(c) = components.iter().find(|c| c.dir == repo.path) {
            if !versions::in_release(c, listed.as_deref()) {
                continue;
            }
            c.version.clone()
        } else {
            helpers
                .iter()
                .find(|h| repo.path.join("Cargo.toml").ends_with(&h.file))
                .map(|h| h.version.clone())
        };
        let Some(version) = version else { continue };
        let (status, note) = match versions::release_notes_have(&repo.path, &version) {
            Some(true) => (Status::Pass, format!("has Release {version}")),
            Some(false) => (
                Status::Warn,
                format!("ReleaseNotes.md has no Release {version} section"),
            ),
            None => (Status::Warn, "no ReleaseNotes.md".to_string()),
        };
        report.check("Release notes", &repo.rel, status, note.clone());
        let st = repos::state(&repo.path).ok();
        let last_tag = st.as_ref().and_then(|s| s.last_tag.clone());
        let since = st.as_ref().map(|s| s.since_tag).unwrap_or(0);
        let _ = writeln!(
            out,
            "\n### `{}` {version}\n\n{note}. {since} commits since {}; the newest:\n",
            repo.rel,
            last_tag.as_deref().unwrap_or("the start")
        );
        out.push_str(&fenced(
            &repos::commits_since(&repo.path, last_tag.as_deref(), 15).join("\n"),
            15,
        ));
    }
    out
}
