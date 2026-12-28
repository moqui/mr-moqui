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

//! `moqui check` and `moqui refs` (plans/archive/design-dev-aide.md 13.6, F13): the checks of `moqui_devkit::check` and
//! the references of `moqui_devkit::refs` from the command line, on a model-only boot as `moqui types` boots,
//! for a developer, a git hook or a coding agent outside the server.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::context::{layout, ExecutionContextFactory};
use moqui_devkit::autodoc::source::MemorySource;
use moqui_devkit::hemp::pin_files::{self, PinPlan};
use moqui_devkit::hemp::trace::{trace_from, Toward, Trace, DEFAULT_LIMIT};
use moqui_devkit::index::{Direction, MemoryIndex};
use moqui_devkit::{check, Problem, Severity};
use moqui_lib::error::Error;

/// `--project DIR` (a Moqui project, its layout found from marker paths, [`moqui_devkit::project::detect`]) or
/// `--java DIR` (the same, read as a Java Moqui checkout whatever its sources).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectArg {
    pub dir: PathBuf,
    pub java: bool,
}

impl ProjectArg {
    /// The flag `arg` when it is `--project` or `--java` (taking its value from `rest` when not after `=`): `None` for
    /// another argument, `Some(None)` for a flag with no value.
    pub(crate) fn parse<'a>(arg: &str, rest: &mut impl Iterator<Item = &'a String>) -> Option<Option<Self>> {
        let (java, value) = match arg {
            "--project" => (false, rest.next().cloned()),
            "--java" => (true, rest.next().cloned()),
            other if let Some(dir) = other.strip_prefix("--project=") => (false, Some(dir.to_string())),
            other if let Some(dir) = other.strip_prefix("--java=") => (true, Some(dir.to_string())),
            _ => return None,
        };
        Some(value.filter(|dir| !dir.is_empty()).map(|dir| Self {
            dir: PathBuf::from(dir),
            java,
        }))
    }

    /// The project here.
    ///
    /// # Errors
    ///
    /// Returns why the directory is not one.
    pub(crate) fn detect(&self) -> Result<moqui_devkit::project::Project, Error> {
        if self.java {
            moqui_devkit::project::detect_java(&self.dir)
        } else {
            moqui_devkit::project::detect(&self.dir)
        }
    }
}

/// A `--server` connection, naming the project when one is given.
#[cfg(feature = "tui")]
pub(crate) fn remote(url: &str, project: Option<&ProjectArg>) -> Result<crate::devtools_remote::Remote, Error> {
    let remote = crate::devtools_remote::Remote::connect(url)?;
    Ok(match project {
        Some(project) => remote.with_project(&project.dir, project.java),
        None => remote,
    })
}

struct CheckArgs {
    paths: Vec<PathBuf>,
    json: bool,
    extensions: bool,
    hemp: bool,
    /// `--hemp --pin`: write the pins that are missing in place of checking.
    pin: bool,
    /// `--hemp --repin REF`: confirm the changed links of each reference in place of checking.
    repin: Vec<String>,
    agreement: bool,
    server: Option<String>,
    project: Option<ProjectArg>,
}

fn parse_check(args: &[String]) -> Result<CheckArgs, Error> {
    let mut parsed = CheckArgs {
        paths: Vec::new(),
        json: false,
        extensions: false,
        hemp: false,
        pin: false,
        repin: Vec::new(),
        agreement: false,
        server: None,
        project: None,
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => parsed.json = true,
            "--extensions" => parsed.extensions = true,
            "--hemp" => parsed.hemp = true,
            "--pin" => parsed.pin = true,
            "--repin" => parsed.repin.push(
                rest.next()
                    .filter(|reference| !reference.starts_with('-'))
                    .cloned()
                    .ok_or_else(|| crate::usage::command_usage("check"))?,
            ),
            other if let Some(reference) = other.strip_prefix("--repin=") => parsed.repin.push(reference.to_string()),
            "--agreement" => parsed.agreement = true,
            "--server" => {
                parsed.server = Some(
                    rest.next()
                        .cloned()
                        .ok_or_else(|| crate::usage::command_usage("check"))?,
                );
            }
            other if let Some(url) = other.strip_prefix("--server=") => parsed.server = Some(url.to_string()),
            other if let Some(project) = ProjectArg::parse(other, &mut rest) => {
                parsed.project = Some(project.ok_or_else(|| crate::usage::command_usage("check"))?);
            }
            other if other.starts_with('-') => return Err(crate::usage::command_usage("check")),
            other => parsed.paths.push(PathBuf::from(other)),
        }
    }
    let pins = parsed.pin || !parsed.repin.is_empty();
    if pins && (!parsed.hemp || parsed.extensions || (parsed.pin && !parsed.repin.is_empty())) {
        return Err(Error::new(
            "moqui check: --pin and --repin REF are for --hemp, one of them at a time and without --extensions",
        ));
    }
    if !parsed.repin.is_empty() && !parsed.paths.is_empty() {
        return Err(Error::new(
            "moqui check --hemp --repin: give each item after a --repin of its own, and no path",
        ));
    }
    Ok(parsed)
}

/// `moqui check [paths] [--extensions] [--hemp] [--json]`: the problems of each file, as `path:line:col: severity:
/// message [rule, skill#section]` or one JSON object per line; with no paths, the XML files git shows as changed under
/// the current directory. With `--hemp`, the HEMP checks instead ([`check_hemp`]). Exit status 1 when there is an error,
/// 0 otherwise (warnings do not fail it).
pub(crate) fn dispatch_check(args: &[String]) -> Result<(), Error> {
    let args = parse_check(args)?;
    crate::logging::install_with_console(Some(tracing::Level::ERROR));
    if args.agreement {
        return check_agreement();
    }
    if args.hemp {
        if args.server.is_some() {
            return Err(Error::new("moqui check --hemp runs here, not with --server"));
        }
        return if args.repin.is_empty() {
            check_hemp(&args)
        } else {
            repin_hemp(&args)
        };
    }
    let paths = if args.paths.is_empty() && !args.extensions {
        changed_files(&["xml"])?
    } else {
        args.paths.clone()
    };
    let mut files = Vec::new();
    for path in &paths {
        if path.is_dir() {
            files.extend(xml_files(path)?);
        } else {
            files.push(path.clone());
        }
    }
    let mut problems: Vec<Problem> = Vec::new();
    match &args.server {
        // a running dev instance's checks, file by file; one that fails is reported and the others go on
        Some(url) => {
            #[cfg(feature = "tui")]
            {
                if args.extensions {
                    return Err(Error::new("moqui check --extensions runs here, not with --server"));
                }
                let remote = remote(url, args.project.as_ref())?;
                for file in &files {
                    let text = std::fs::read_to_string(file)
                        .map_err(|err| Error::new(format!("{}: {err}", file.display())))?;
                    match remote.check(file, &text) {
                        Ok(found) => problems.extend(found),
                        Err(err) => eprintln!("{}: not checked: {err}", file.display()),
                    }
                }
            }
            #[cfg(not(feature = "tui"))]
            return Err(Error::new(format!(
                "moqui check --server {url} needs the tui feature's client"
            )));
        }
        None => {
            let factory = model_only(args.project.as_ref())?;
            problems.extend(check::check_files(&factory, &files));
            if args.extensions {
                problems.extend(check::check_extensions(&factory));
            }
        }
    }
    let files = if args.paths.is_empty() && !args.extensions {
        format!(
            "{} changed file{}",
            paths.len(),
            if paths.len() == 1 { "" } else { "s" }
        )
    } else {
        format!("{} path{}", paths.len(), if paths.len() == 1 { "" } else { "s" })
    };
    report_problems(&problems, args.json, &files)
}

/// Print `problems`, one a line (or as JSON), and a summary of what was checked (`what`) on stderr; an error when any is
/// one.
fn report_problems(problems: &[Problem], json: bool, what: &str) -> Result<(), Error> {
    let cwd = std::env::current_dir().unwrap_or_default();
    for problem in problems {
        if json {
            println!("{}", serde_json::to_string(problem).unwrap_or_default());
        } else {
            println!("{}", line_of(problem, &cwd));
        }
    }
    let errors = problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .count();
    if !json {
        eprintln!(
            "moqui check: {what}, {errors} error{}, {} warning{}",
            if errors == 1 { "" } else { "s" },
            problems.len() - errors,
            if problems.len() - errors == 1 { "" } else { "s" }
        );
    }
    if errors > 0 {
        return Err(Error::new(format!(
            "moqui check found {errors} error{}",
            if errors == 1 { "" } else { "s" }
        )));
    }
    Ok(())
}

/// The files git shows as changed that a HEMP check looks at: a HEMP file, a board, and the files that carry tags.
const HEMP_CHANGED: &[&str] = &["xml", "excalidraw", "rs", "qvue", "js"];

/// `moqui check --hemp [paths]` (plans/archive/Dev-HEMP.md §3.5, "The check"): the components of the paths (each
/// component a path is in or holds), or with none every component with a `hemp/` set and those of the files git shows
/// as changed; their HEMP XML files' XML checks (the schema among them), and the HEMP rules of
/// `moqui_devkit::hemp::check` over the memory index of every loaded component. In the framework's checkout, with no
/// paths or a path at or in `crates/`, the tags in the framework's Rust too. The writable components (a built-for
/// link's target there needs its tag) are Dev AIDE's as the conf sets them
/// (`moqui_devkit::hemp::check::writable_components`). A path that does not exist or is in no loaded component is an
/// error. With `--extensions`, the extension checks too. With `--pin`, no check: the pins that the components' links
/// lack are written ([`moqui_devkit::hemp::pin_files::missing`]).
fn check_hemp(args: &CheckArgs) -> Result<(), Error> {
    if let Some(missing) = args.paths.iter().find(|path| !path.exists()) {
        return Err(Error::new(format!(
            "moqui check --hemp: {} does not exist",
            missing.display()
        )));
    }
    let factory = model_only(args.project.as_ref())?;
    let changed = if args.paths.is_empty() {
        changed_files(HEMP_CHANGED)?
    } else {
        Vec::new()
    };
    let asked: Vec<PathBuf> = args.paths.iter().map(|path| canonical(path)).collect();
    let mut components: Vec<String> = Vec::new();
    for component in factory.components().iter() {
        let location = canonical(&component.location);
        let named = if asked.is_empty() {
            location.join(moqui_devkit::hemp::HEMP_DIR).is_dir()
                || changed.iter().any(|path| canonical(path).starts_with(&location))
        } else {
            asked
                .iter()
                .any(|path| path.starts_with(&location) || location.starts_with(path))
        };
        if named && !components.contains(&component.name) {
            components.push(component.name.clone());
        }
    }
    let crates = moqui_devkit::index::crates_dir(&factory).filter(|crates| {
        asked.is_empty()
            || asked
                .iter()
                .any(|path| path.starts_with(crates) || crates.starts_with(path))
    });
    // a path that names no loaded component (nor the framework's crates/) is a mistake, not a clean check
    let loaded: Vec<PathBuf> = factory
        .components()
        .iter()
        .map(|component| canonical(&component.location))
        .collect();
    if let Some(stray) = asked.iter().find(|path| {
        !loaded
            .iter()
            .any(|location| path.starts_with(location) || location.starts_with(path))
            && !crates
                .as_ref()
                .is_some_and(|crates| path.starts_with(crates) || crates.starts_with(path))
    }) {
        return Err(Error::new(format!(
            "moqui check --hemp: {} is in no loaded component",
            stray.display()
        )));
    }
    if args.pin {
        let plan = pin_files::missing(&MemoryIndex::build(&factory), &components);
        return write_pins(&factory, &plan, args.json, "pinned");
    }
    let files: Vec<PathBuf> = moqui_devkit::index::component_files(&factory)
        .into_iter()
        .filter(|file| file.kind == moqui_devkit::ArtifactKind::Hemp && components.contains(&file.component))
        .map(|file| file.path)
        .collect();
    let mut problems = check::check_files(&factory, &files);
    problems.extend(moqui_devkit::hemp::check::check_components(
        &factory,
        &components,
        crates.is_some(),
    ));
    if args.extensions {
        problems.extend(check::check_extensions(&factory));
    }
    let what = format!(
        "--hemp, {} component{}{}",
        components.len(),
        if components.len() == 1 { "" } else { "s" },
        if crates.is_some() { " and crates/" } else { "" }
    );
    report_problems(&problems, args.json, &what)
}

/// `moqui check --hemp --repin REF`: the links that changed since and that each reference confirms
/// ([`pin_files::changed_of`]) get the pin of what their activity says now.
fn repin_hemp(args: &CheckArgs) -> Result<(), Error> {
    let factory = model_only(args.project.as_ref())?;
    let index = MemoryIndex::build(&factory);
    let mut plan = PinPlan::default();
    for reference in &args.repin {
        plan.merge(pin_files::changed_of(&index, reference)?);
    }
    write_pins(&factory, &plan, args.json, "confirmed")
}

/// Write `plan` where the conf does not lock the upstream components, and print what was written by file: its path, its
/// links that were `done` ("pinned", "confirmed") and each of them when they were confirmed; as JSON one object a file.
/// An error when a file was not written.
fn write_pins(factory: &ExecutionContextFactory, plan: &PinPlan, json: bool, done: &str) -> Result<(), Error> {
    let writable = moqui_devkit::hemp::check::unlocked_components(factory);
    let report = pin_files::write_plan(plan, &|component| writable.contains(component));
    let cwd = std::env::current_dir().unwrap_or_default();
    let shown = |path: &str| {
        let path = Path::new(path);
        path.strip_prefix(&cwd).unwrap_or(path).display().to_string()
    };
    let links = |count: usize| format!("{count} link{}", if count == 1 { "" } else { "s" });
    let mut count = 0;
    for (path, file) in &report.written {
        count += file.pins.len();
        if json {
            let pins: Vec<serde_json::Value> = file
                .pins
                .iter()
                .map(|pin| serde_json::json!({"line": pin.line, "from": pin.from, "to": pin.to, "pin": pin.pin}))
                .collect();
            println!(
                "{}",
                serde_json::json!({"path": path, "component": file.component, "pins": pins})
            );
            continue;
        }
        println!("{}: {} {done}", shown(path), links(file.pins.len()));
        if done == "confirmed" {
            for pin in &file.pins {
                println!("  {}: {} to {}", pin.line, pin.from, pin.to);
            }
        }
    }
    for (component, count) in &report.read_only {
        eprintln!(
            "moqui check --hemp: {component} is read only (the upstream lock): {} not {done}",
            links(*count)
        );
    }
    for (path, why) in &report.failed {
        eprintln!("moqui check --hemp: {} was not written: {why}", shown(path));
    }
    if !json {
        let files = report.written.len();
        let no_activity = if plan.no_activity == 0 {
            String::new()
        } else {
            format!(
                "; {} that name{} no activity got no pin (see moqui check --hemp)",
                links(plan.no_activity),
                if plan.no_activity == 1 { "s" } else { "" }
            )
        };
        eprintln!(
            "moqui check --hemp: {} {done} in {files} file{}{no_activity}",
            links(count),
            if files == 1 { "" } else { "s" }
        );
    }
    if report.failed.is_empty() {
        Ok(())
    } else {
        Err(Error::new(format!(
            "moqui check --hemp: {} file{} not written",
            report.failed.len(),
            if report.failed.len() == 1 { " was" } else { "s were" }
        )))
    }
}

/// `path` made canonical, or as it is when it cannot be (a path gone).
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `moqui check --agreement` (F19, plans/archive/design-dev-aide.md 21.7): whether the next commit's author (git's
/// `user.email`) has signed the contributor agreement of the repository at `origin`, as its group server says
/// (`hosting/repository` for the remote, then `hosting/agreement`). The server is `MOQUI_GROUP_SERVER`, else the
/// origin of an https remote; the key is `MOQUI_GROUP_TOKEN` (a login key or access token of that server), else none
/// (a public repository). An unsigned author fails the hook (exit 1) unless the commit stages only `AUTHORS.md`, the
/// signature itself; a server that cannot be asked, or that does not decide the agreement, is a warning.
fn check_agreement() -> Result<(), Error> {
    use moqui_devkit::check::AgreementVerdict;
    let remote = git(&["remote", "get-url", "origin"]).map(|out| out.trim().to_string())?;
    let email = git(&["config", "--get", "user.email"])
        .map(|out| out.trim().to_string())
        .unwrap_or_default();
    let staged: Vec<String> = git(&["diff", "--cached", "--name-only"])
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .filter(|line| !line.is_empty())
        .collect();
    let warn = |text: &str| {
        eprintln!("moqui check --agreement: warning: {text}");
        Ok(())
    };
    let parsed = reqwest::Url::parse(&remote).ok();
    // the remote's user part (a token in a URL) is never sent
    let asked = match parsed {
        Some(mut url) => {
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.to_string()
        }
        None => remote.clone(),
    };
    let configured = std::env::var("MOQUI_GROUP_SERVER").ok();
    let target = match agreement_server(configured.as_deref(), &remote) {
        Ok(target) => target,
        Err(why) => return warn(&why),
    };
    let server = target.base.clone();
    // no redirect is followed: the key goes to the server named and nowhere it points
    // no outbound address guard (moqui_lib::http): the operator's own command, to the group server they name
    let client = moqui_lib::dev_ca::builder(false)?
        .timeout(std::time::Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("moqui-check/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|err| Error::new(format!("HTTP client: {err}")))?;
    let token = if target.send_token {
        std::env::var("MOQUI_GROUP_TOKEN").unwrap_or_default()
    } else {
        String::new()
    };
    let get = |path: &str, query: &[(&str, &str)]| -> Result<serde_json::Value, String> {
        let mut url = reqwest::Url::parse(&format!("{server}{path}")).map_err(|err| err.to_string())?;
        url.query_pairs_mut().extend_pairs(query);
        let mut request = client.get(url).header("accept", "application/json");
        if !token.is_empty() {
            request = request.header("api_key", token.as_str());
        }
        let response = request.send().map_err(|err| err.to_string())?;
        let status = response.status();
        let body = response.text().map_err(|err| err.to_string())?;
        if !status.is_success() {
            return Err(format!("{server} answered {status}"));
        }
        serde_json::from_str(&body).map_err(|err| format!("{server} answered no JSON: {err}"))
    };
    let repository = match get("/rest/s1/moqui/hosting/repository", &[("url", asked.as_str())]) {
        Ok(answer) if answer["found"].as_bool() == Some(true) => answer["repository"]["repositoryId"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        Ok(_) => return warn(&format!("{server} has no repository at {asked} you may see")),
        Err(err) => return warn(&err),
    };
    let answer = match get(
        "/rest/s1/moqui/hosting/agreement",
        &[("repositoryId", repository.as_str()), ("authorEmail", email.as_str())],
    ) {
        Ok(answer) => answer,
        Err(err) => return warn(&err),
    };
    match moqui_devkit::check::agreement_verdict(&answer, &email, &staged) {
        AgreementVerdict::Fine => {
            eprintln!("moqui check --agreement: {repository}: signed");
            Ok(())
        }
        AgreementVerdict::Signing => {
            eprintln!("moqui check --agreement: {repository}: a commit of the signature");
            Ok(())
        }
        AgreementVerdict::Unknown(text) => warn(&text),
        AgreementVerdict::Unsigned(text) => {
            eprintln!("moqui check --agreement: {repository}: {text}");
            Err(Error::new("moqui check --agreement: the author has not signed"))
        }
    }
}

/// Where `moqui check --agreement` asks, and whether `MOQUI_GROUP_TOKEN` goes with it.
#[derive(Debug, PartialEq, Eq)]
struct AgreementServer {
    base: String,
    send_token: bool,
}

/// Whether `url` is https, or http to a loopback IP literal (never a name), with no user part.
fn safe_server(url: &reqwest::Url) -> bool {
    // the parser keeps a name a name (`127.0.0.1.evil.example`), so only an IP literal parses as an address
    let loopback = url
        .host_str()
        .and_then(|host| host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok())
        .is_some_and(|ip| ip.is_loopback());
    url.username().is_empty()
        && url.password().is_none()
        && (url.scheme() == "https" || (url.scheme() == "http" && loopback))
}

/// The server of `moqui check --agreement`: `configured` (`MOQUI_GROUP_SERVER`) when set, else the origin of an https
/// `remote`. The token is sent only to a configured server that the remote is on (the same origin, or for an SSH remote
/// the same host): a server read from the remote alone could be anyone's, so it is asked with no token. An address
/// that is not https, or http to a loopback IP literal, is refused.
fn agreement_server(configured: Option<&str>, remote: &str) -> Result<AgreementServer, String> {
    let remote_url = reqwest::Url::parse(remote.trim()).ok();
    // an scp-like SSH remote (user@host:path) has no scheme the parser takes: its host
    let remote_host = remote_url
        .as_ref()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .or_else(|| {
            let (authority, _) = remote.trim().split_once(':')?;
            (!authority.contains('/')).then(|| authority.rsplit('@').next().unwrap_or("").to_ascii_lowercase())
        });
    let configured = configured.map(str::trim).filter(|base| !base.is_empty());
    let (base, send_token) = match configured {
        Some(configured) => {
            let url =
                reqwest::Url::parse(configured).map_err(|err| format!("MOQUI_GROUP_SERVER {configured}: {err}"))?;
            let on_it = match &remote_url {
                Some(remote) if matches!(remote.scheme(), "https" | "http") => remote.origin() == url.origin(),
                _ => remote_host.is_some() && remote_host.as_deref() == url.host_str(),
            };
            (configured.trim_end_matches('/').to_string(), on_it)
        }
        None => {
            let origin = remote_url
                .filter(|url| url.scheme() == "https")
                .map(|url| url.origin().ascii_serialization())
                .ok_or_else(|| {
                    "no group server: set MOQUI_GROUP_SERVER to the server's address (the origin remote is not https)"
                        .to_string()
                })?;
            (origin, false)
        }
    };
    let url = reqwest::Url::parse(&base).map_err(|err| format!("{base}: {err}"))?;
    if !safe_server(&url) {
        return Err(format!(
            "{base} is not an https address: nothing is sent over plain http"
        ));
    }
    Ok(AgreementServer { base, send_token })
}

fn line_of(problem: &Problem, cwd: &Path) -> String {
    let path = Path::new(&problem.path);
    let shown = path.strip_prefix(cwd).unwrap_or(path).display();
    let severity = match problem.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    };
    let skill = problem
        .skill
        .as_deref()
        .map(|skill| format!(", {skill}"))
        .unwrap_or_default();
    format!(
        "{shown}:{}:{}: {severity}: {} [{}{skill}]",
        problem.line, problem.column, problem.message, problem.rule
    )
}

/// The files of `extensions` git shows as changed (modified, added, renamed, untracked) under the current directory.
fn changed_files(extensions: &[&str]) -> Result<Vec<PathBuf>, Error> {
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(top.trim());
    let status = git(&["status", "--porcelain=v1", "-z", "--untracked-files=all", "--", "."])?;
    let mut paths = Vec::new();
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let (code, path) = entry.split_at(3);
        // A rename lists the old path next; it is gone.
        if code.starts_with('R') || code.starts_with('C') {
            entries.next();
        }
        if code.contains('D') {
            continue;
        }
        let path = top.join(path);
        let wanted = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| extensions.contains(&ext));
        if wanted && path.is_file() {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// Run `git` with `args` for its output, as the dev tools run it: argv, no prompt, no optional locks, a read that runs
/// nothing the repository's config names (`moqui_lib::git_read::harden`; a hook's `GIT_INDEX_FILE` is kept, as `moqui
/// check` runs as a pre-commit hook).
fn git(args: &[&str]) -> Result<String, Error> {
    let mut command = std::process::Command::new("git");
    command.args(["-c", "core.quotepath=off", "-c", "color.ui=false"]);
    let output = moqui_lib::git_read::harden(&mut command, Path::new("."), args)
        .map(|()| &mut command)
        .map_err(|err| {
            Error::new("moqui check with no paths runs git, which did not read its config").with_source(err)
        })?
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .map_err(|err| Error::new("moqui check with no paths runs git, which could not start").with_source(err))?;
    if !output.status.success() {
        return Err(Error::new(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The XML files under `dir` that `moqui check` reads.
fn xml_files(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    // the XSDs' own catalog is not a Moqui file
    let enters = |name: &str| !name.starts_with('.') && !matches!(name, "target" | "node_modules" | "xsd");
    let takes = |path: &Path| {
        path.extension().is_some_and(|ext| ext == "xml")
            && !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
    };
    moqui_devkit::walk::project_files(std::slice::from_ref(&dir.to_path_buf()), &enters, &takes)
}

pub(crate) use moqui_devkit::project::ModelDirs;

/// The directories of a model-only boot. `project` names a Moqui project (`--project`, or `--java` for a Java Moqui
/// checkout); with none, a Java checkout is found from `MOQUI_RUNTIME` (its `runtime`) or the working directory (the
/// checkout or a directory in it) when there is no MR Moqui runtime there; else the MR Moqui runtime as every command
/// finds it.
pub(crate) fn model_dirs(project: Option<&ProjectArg>) -> Result<ModelDirs, Error> {
    let found = match project {
        Some(project) => Some(project.detect()?),
        None => detected_java_checkout(),
    };
    let Some(found) = found else {
        let (runtime, framework) = crate::runtime_framework_dirs();
        return Ok(ModelDirs {
            runtime,
            framework,
            framework_component: None,
        });
    };
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).ok();
    let dirs = found
        .model_dirs(|| mr_framework_for(std::env::var_os("MOQUI_FRAMEWORK").map(PathBuf::from), exe.as_deref()))?;
    tracing::info!(
        "Reading the {} Moqui project {} with the framework conf of {}",
        if found.layout == moqui_devkit::project::Layout::Java {
            "Java"
        } else {
            "MR"
        },
        found.root.display(),
        dirs.framework.display()
    );
    Ok(dirs)
}

/// `dir` when it is a Java Moqui checkout (or its runtime), by [`moqui_devkit::project::detect`]'s markers.
fn java_checkout(dir: &Path) -> Option<moqui_devkit::project::Project> {
    moqui_devkit::project::detect(dir)
        .ok()
        .filter(|project| project.layout == moqui_devkit::project::Layout::Java)
}

/// The Java Moqui checkout `MOQUI_RUNTIME` is the runtime of, or else the one the working directory is in, when the
/// working directory has no MR Moqui runtime.
fn detected_java_checkout() -> Option<moqui_devkit::project::Project> {
    if moqui_lib::env::get_property("MOQUI_INSTALLED_RUNTIME").is_some() {
        return None;
    }
    if let Some(runtime) = std::env::var_os("MOQUI_RUNTIME").filter(|dir| !dir.is_empty()) {
        return java_checkout(Path::new(&runtime));
    }
    let cwd = std::env::current_dir().ok()?;
    if cwd.join(layout::REPO_FRAMEWORK).join("component.xml").is_file() {
        return None;
    }
    cwd.ancestors().find_map(java_checkout)
}

/// MR Moqui's framework directory for reading a Java checkout: `MOQUI_FRAMEWORK`, else the one of the runtime beside
/// the executable (an installed runtime, `runtime/` beside it, or a source checkout above a `target` build).
fn mr_framework_for(configured: Option<PathBuf>, exe: Option<&Path>) -> Option<PathBuf> {
    let is_framework =
        |dir: &Path| dir.join("component.xml").is_file() && dir.join("conf/MoquiDefaultConf.xml").is_file();
    if let Some(dir) = configured.filter(|dir| !dir.as_os_str().is_empty()) {
        // One that is not a framework directory is passed over, so the error says what was not found.
        if is_framework(&dir) {
            return Some(dir);
        }
        tracing::warn!(
            "MOQUI_FRAMEWORK {} has no component.xml and conf/MoquiDefaultConf.xml, so it is not an MR Moqui framework",
            dir.display()
        );
        return None;
    }
    let exe_dir = exe?.parent()?;
    exe_dir
        .ancestors()
        .flat_map(|dir| [layout::framework_dir(dir), dir.join(layout::REPO_FRAMEWORK)])
        .find(|dir| is_framework(dir))
}

/// A factory of the runtime, or of the Moqui project that `project` names ([`model_dirs`]), for a command that reads its
/// files ([`model_only_in`]).
pub(crate) fn model_only(project: Option<&ProjectArg>) -> Result<Arc<ExecutionContextFactory>, Error> {
    model_only_in(&model_dirs(project)?)
}

/// A factory of `dirs` booted for its artifacts only, with the entity model over no database
/// ([`moqui_devkit::project::boot`]), as a server reads another project. The conf of what is read chooses nothing that
/// runs: no seal is opened or made, no secret, tool factory, datasource, scheduled work or hook of an extension starts.
/// The runtime this process stands in is booted no further: it is as often a checkout somebody else wrote (a clone, a
/// build server's), and the definitions, the native implementations linked into this binary among them, are all that
/// reading its files asks for.
pub(crate) fn model_only_in(dirs: &ModelDirs) -> Result<Arc<ExecutionContextFactory>, Error> {
    let factory = moqui_devkit::project::boot(dirs)?;
    factory.resolve_locations();
    Ok(factory)
}

/// Lint and compatibility are separate operations. Recording known lint findings cannot waive a release check.
pub(crate) fn dispatch_entity_lint(args: &[String]) -> Result<(), Error> {
    use moqui_devkit::entity_lint::{run, Mode};
    let mode = match args {
        [] => Mode::Lint(None),
        [flag, file] if !file.starts_with("--") && !file.is_empty() => match flag.as_str() {
            "--baseline" => Mode::Lint(Some(Path::new(file))),
            "--write-baseline" => Mode::WriteBaseline(Path::new(file)),
            "--snapshot" => Mode::Snapshot(Path::new(file), None),
            "--compare" => Mode::Compare(Path::new(file)),
            _ => return Err(crate::usage::command_usage("lint")),
        },
        [flag, file, base_flag, base]
            if flag == "--snapshot"
                && base_flag == "--base"
                && ![file, base].iter().any(|f| f.is_empty() || f.starts_with("--")) =>
        {
            Mode::Snapshot(Path::new(file), Some(Path::new(base)))
        }
        _ => return Err(crate::usage::command_usage("lint")),
    };
    let factory = model_only(None)?;
    let report = run(&factory, mode)?;
    for finding in &report.review {
        println!("review {finding}");
    }
    for finding in &report.errors {
        println!("error {finding}");
    }
    println!(
        "Entity lint: {} errors, {} for review, {} known, {} retired",
        report.errors.len(),
        report.review.len(),
        report.known,
        report.retired
    );
    if report.errors.is_empty() {
        Ok(())
    } else {
        Err(Error::new("entity lint failed"))
    }
}

/// `moqui lint --scripts [--baseline FILE | --write-baseline FILE]`: the script rules over every component's JavaScript,
/// with the merged entity definitions of the loaded component set (`moqui_devkit::script_lint`).
pub(crate) fn dispatch_script_lint(args: &[String]) -> Result<(), Error> {
    let (baseline, write) = match args {
        [] => (None, None),
        [flag, file] if flag == "--baseline" && !file.is_empty() => (Some(Path::new(file)), None),
        [flag, file] if flag == "--write-baseline" && !file.is_empty() => (None, Some(Path::new(file))),
        _ => return Err(crate::usage::command_usage("lint")),
    };
    let factory = model_only(None)?;
    let (runtime, framework) = crate::runtime_framework_dirs();
    let roots = crate::qvt_report::component_roots(&runtime, &framework);
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let mut report =
        facade.with_model(|model| moqui_devkit::script_lint::lint_tree(&runtime.join("components"), &roots, model))?;
    if let Some(file) = write {
        moqui_devkit::script_lint::write_baseline(file, &report)?;
        println!("Wrote {} entries to {}", report.error_keys().len(), file.display());
        return Ok(());
    }
    if let Some(file) = baseline {
        report.apply_baseline(&moqui_devkit::script_lint::read_baseline(file)?);
    }
    print!("{}", report.render());
    if report.errors() == 0 {
        Ok(())
    } else {
        Err(Error::new("script lint failed"))
    }
}

/// The flags of `moqui autodoc`.
#[derive(Debug, Default, PartialEq, Eq)]
struct AutodocArgs {
    out: Option<PathBuf>,
    kinds: Vec<moqui_devkit::autodoc::DocKind>,
    components: Vec<String>,
    packages: Vec<String>,
    templates: Vec<PathBuf>,
    include_source: bool,
    clean: bool,
    project: Option<ProjectArg>,
}

/// A comma list's items, trimmed, the empty ones left out.
fn comma_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_autodoc_args(args: &[String]) -> Result<AutodocArgs, Error> {
    let usage = || crate::usage::command_usage("autodoc");
    let mut parsed = AutodocArgs::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || inline.clone().or_else(|| rest.next().cloned()).ok_or_else(usage);
        match flag {
            "--out" => parsed.out = Some(PathBuf::from(value()?)),
            "--kinds" | "--kind" => {
                for kind in comma_list(&value()?) {
                    let found = moqui_devkit::autodoc::DocKind::parse(&kind).ok_or_else(|| {
                        Error::new(format!(
                            "moqui autodoc: no kind {kind}; the kinds are entity, service, screen, eca and rest"
                        ))
                    })?;
                    parsed.kinds.push(found);
                }
            }
            "--components" | "--component" => parsed.components.extend(comma_list(&value()?)),
            "--packages" | "--package" => parsed.packages.extend(comma_list(&value()?)),
            "--templates" => parsed.templates.push(PathBuf::from(value()?)),
            "--include-source" => parsed.include_source = true,
            "--clean" => parsed.clean = true,
            _ => {
                if let Some(found) = ProjectArg::parse(arg, &mut rest) {
                    parsed.project = Some(found.ok_or_else(usage)?);
                } else {
                    return Err(usage());
                }
            }
        }
    }
    Ok(parsed)
}

/// `moqui autodoc [--out DIR] [--kinds k,...] [--components c,...] [--packages p,...] [--include-source]
/// [--templates DIR] [--clean] [--project DIR | --java DIR]`: the Markdown docs of the loaded artifacts written into a
/// directory (plans/archive/Autodoc.md), from the artifact index read into memory and a model-only boot: no database. Only the
/// files whose text changed are written, beside the manifest of what it wrote; `--clean` removes the files it wrote
/// before whose artifacts are gone. A doc that does not build is reported and the others are written.
pub(crate) fn dispatch_autodoc(args: &[String]) -> Result<(), Error> {
    use moqui_devkit::autodoc::{self, write};
    let parsed = parse_autodoc_args(args)?;
    crate::logging::install_with_console(Some(tracing::Level::ERROR));
    let started = std::time::Instant::now();
    let factory = model_only(parsed.project.as_ref())?;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    moqui_core::service::load_definitions()?;
    let index = MemoryIndex::build(&factory);
    let source = autodoc::MemorySource::new(&index);
    let plan = autodoc::build_plan(&factory, &source)?;
    let out = parsed.out.unwrap_or_else(|| PathBuf::from("autodoc"));
    let previous = write::Manifest::read(&out);
    let mut template_dirs = Vec::new();
    for dir in &parsed.templates {
        let absolute =
            std::fs::canonicalize(dir).map_err(|err| Error::new(format!("--templates {}: {err}", dir.display())))?;
        template_dirs.push(format!("file:{}", absolute.display()));
    }
    let options = autodoc::Options {
        kinds: parsed.kinds,
        components: parsed.components,
        packages: parsed.packages,
        include_source: parsed.include_source,
        template_dirs,
        previous: previous.paths(),
    };
    let generated = autodoc::generate(&factory, &source, &plan, &options);
    let writes = write::plan_writes(&out, &generated, &previous, &plan, parsed.clean);
    let report = write::write_plan(&out, &writes);
    println!(
        "autodoc: {} docs in {} ({} written, {} unchanged, {} removed) in {} ms",
        generated.files.len(),
        out.display(),
        report.written,
        report.unchanged,
        report.removed,
        started.elapsed().as_millis()
    );
    for failure in &generated.failures {
        eprintln!("autodoc: {} not made: {}", failure.path, failure.message);
    }
    for (path, message) in &report.failures {
        eprintln!("autodoc: {path} not written: {message}");
    }
    let failed = generated.failures.len() + report.failures.len();
    if failed > 0 {
        return Err(Error::new(format!(
            "moqui autodoc: {failed} docs were not made or written"
        )));
    }
    Ok(())
}

/// The flags of `moqui surface`.
#[derive(Debug, Default, PartialEq, Eq)]
struct SurfaceArgs {
    component: String,
    out: Option<PathBuf>,
    check: bool,
    write: bool,
    grade: Option<PathBuf>,
    project: Option<ProjectArg>,
}

fn parse_surface_args(args: &[String]) -> Result<SurfaceArgs, Error> {
    let usage = || crate::usage::command_usage("surface");
    let mut parsed = SurfaceArgs::default();
    let mut component = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--out" => parsed.out = Some(PathBuf::from(rest.next().ok_or_else(usage)?)),
            "--check" => parsed.check = true,
            "--write" => parsed.write = true,
            "--grade" => parsed.grade = Some(PathBuf::from(rest.next().ok_or_else(usage)?)),
            other if let Some(found) = ProjectArg::parse(other, &mut rest) => {
                parsed.project = Some(found.ok_or_else(usage)?);
            }
            other if other.starts_with('-') => return Err(usage()),
            other if component.is_none() => component = Some(other.to_string()),
            _ => return Err(usage()),
        }
    }
    parsed.component = component.ok_or_else(usage)?;
    if usize::from(parsed.check) + usize::from(parsed.write) + usize::from(parsed.grade.is_some()) > 1 {
        return Err(Error::new(
            "moqui surface: --check, --write and --grade are separate runs",
        ));
    }
    Ok(parsed)
}

/// `moqui surface <component> [--out DIR] [--check | --write | --grade DIR] [--project DIR | --java DIR]`: what a
/// component offers its callers as six sorted files of one fact a line (`moqui_devkit::surface`), from the artifact
/// index read into memory and a model-only boot: no database. It compares them with the files in DIR (the component's
/// `test/surface/`), writes nothing and fails when one differs, with `--check` or no flag; `--write` alone writes them
/// there, only the files whose text changed; `--grade DIR` lists each fact that differs from the files in DIR with its
/// grade and fails on a significant one.
pub(crate) fn dispatch_surface(args: &[String]) -> Result<(), Error> {
    use moqui_devkit::surface::{self, grade::Grade};
    let parsed = parse_surface_args(args)?;
    crate::logging::install_with_console(Some(tracing::Level::ERROR));
    let factory = model_only(parsed.project.as_ref())?;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    moqui_core::service::load_definitions()?;
    let index = MemoryIndex::build(&factory);
    let made = surface::generate(&factory, &index, &parsed.component)?;
    for note in &made.notes {
        eprintln!("surface: {note}");
    }
    let out = match parsed.out {
        Some(out) => out,
        None => factory
            .components()
            .iter()
            .find(|loaded| loaded.name == parsed.component)
            .map(|loaded| loaded.location.join("test/surface"))
            .ok_or_else(|| Error::new(format!("no component {} is loaded", parsed.component)))?,
    };
    if let Some(old) = parsed.grade {
        let graded = made.graded_against(&old);
        for fact in &graded {
            println!("{}", fact.line());
        }
        let overall = surface::grade::overall(&graded);
        println!(
            "surface: {} facts changed from {}: {}",
            graded.len(),
            old.display(),
            overall.name()
        );
        if overall == Grade::Significant {
            return Err(Error::new(
                "moqui surface: a significant change needs the owner's approval",
            ));
        }
        return Ok(());
    }
    if !parsed.write {
        let stale = made.stale_in(&out);
        if !stale.is_empty() {
            return Err(Error::new(format!(
                "moqui surface: {} in {} differ from the code: {}",
                stale.join(", "),
                out.display(),
                "nothing was written (--write updates them, with the owner's approval of the difference)"
            )));
        }
        println!("surface: {} matches the code", out.display());
        return Ok(());
    }
    let written = made.write(&out)?;
    println!(
        "surface: {} files in {} ({} written)",
        made.files.len(),
        out.display(),
        written.len()
    );
    Ok(())
}

/// The flags of `moqui refs`.
#[derive(Debug, Default, PartialEq, Eq)]
struct RefsArgs {
    name: String,
    outgoing: bool,
    json: bool,
    kinds: Vec<String>,
    ref_type: String,
    server: Option<String>,
    project: Option<ProjectArg>,
    /// `--hemp`: the trace in place of one step's references.
    hemp: bool,
    /// `--toward`: the trace's way, when given.
    toward: Option<Toward>,
    /// `--limit`: the most artifacts the trace holds.
    limit: usize,
}

/// The most artifacts the artifact tool's `trace` holds, which `--server` asks.
const SERVER_TRACE_LIMIT: usize = 2000;

fn parse_refs(args: &[String]) -> Result<RefsArgs, Error> {
    let usage = || crate::usage::command_usage("refs");
    let mut parsed = RefsArgs {
        limit: DEFAULT_LIMIT,
        ..RefsArgs::default()
    };
    let mut name = None;
    let toward = |text: &str| {
        Toward::parse(text)
            .ok_or_else(|| Error::new(format!("moqui refs: --toward {text}: requirements or implementation")))
    };
    let limit = |text: &str| {
        text.parse::<usize>()
            .ok()
            .filter(|limit| *limit > 0)
            .ok_or_else(|| Error::new(format!("moqui refs: --limit {text}: a number of artifacts")))
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--in" => parsed.outgoing = false,
            "--out" => parsed.outgoing = true,
            "--json" => parsed.json = true,
            "--hemp" => parsed.hemp = true,
            "--server" => parsed.server = Some(rest.next().ok_or_else(usage)?.clone()),
            other if let Some(url) = other.strip_prefix("--server=") => parsed.server = Some(url.to_string()),
            other if let Some(found) = ProjectArg::parse(other, &mut rest) => {
                parsed.project = Some(found.ok_or_else(usage)?);
            }
            "--kind" => parsed.kinds.extend(rest.next().cloned()),
            other if let Some(kind) = other.strip_prefix("--kind=") => parsed.kinds.push(kind.to_string()),
            "--type" => parsed.ref_type = rest.next().ok_or_else(usage)?.clone(),
            other if let Some(found) = other.strip_prefix("--type=") => parsed.ref_type = found.to_string(),
            "--toward" => parsed.toward = Some(toward(rest.next().ok_or_else(usage)?)?),
            other if let Some(found) = other.strip_prefix("--toward=") => parsed.toward = Some(toward(found)?),
            "--limit" => parsed.limit = limit(rest.next().ok_or_else(usage)?)?,
            other if let Some(found) = other.strip_prefix("--limit=") => parsed.limit = limit(found)?,
            other if other.starts_with('-') => return Err(usage()),
            other if name.is_none() => name = Some(other.to_string()),
            _ => return Err(usage()),
        }
    }
    parsed.name = name.ok_or_else(usage)?;
    if let Some(problem) = moqui_devkit::index::type_filter_problem(&parsed.ref_type) {
        return Err(Error::new(format!("moqui refs: {problem}")));
    }
    if parsed.hemp && (!parsed.kinds.is_empty() || !parsed.ref_type.is_empty() || parsed.outgoing) {
        return Err(Error::new(
            "moqui refs: --hemp follows the HEMP links itself; --kind, --type and --out are for one step",
        ));
    }
    if !parsed.hemp && (parsed.toward.is_some() || parsed.limit != DEFAULT_LIMIT) {
        return Err(Error::new("moqui refs: --toward and --limit are for --hemp"));
    }
    if parsed.server.is_some() && parsed.limit > SERVER_TRACE_LIMIT {
        return Err(Error::new(format!(
            "moqui refs: --limit {} is over the {SERVER_TRACE_LIMIT} artifacts a server's trace holds at most",
            parsed.limit
        )));
    }
    Ok(parsed)
}

/// `moqui refs <name> [--in | --out] [--kind k] [--type t] [--json]`: what uses an artifact (`--in`, the default) or
/// what it uses (`--out`), from the artifact index read into memory (plans/archive/design-dev-aide.md 7.1, 13.6). The
/// name is an index id (`entity:moqui.example.Example`), a full or short name (`OrderHeader`, `place#Order`), or a
/// file; `--kind` keeps the references whose other side is of that kind (entity, field, service, screen, transition,
/// form, seca, ...), and `--type` those of a reference type or a prefix ending in `-` (`hemp-`,
/// plans/archive/Dev-HEMP.md §3.5). With `--hemp`, the trace of plans/archive/Dev-HEMP.md §3.5 in place of one step
/// ([`local_trace`]).
pub(crate) fn dispatch_refs(args: &[String]) -> Result<(), Error> {
    let parsed = parse_refs(args)?;
    crate::logging::install_with_console(Some(tracing::Level::ERROR));
    let RefsArgs {
        name,
        outgoing,
        json,
        kinds,
        ref_type,
        server,
        project,
        hemp,
        toward,
        limit,
    } = parsed;
    if hemp {
        return match server {
            Some(url) => remote_trace(&url, project.as_ref(), &name, toward, limit, json),
            None => local_trace(project.as_ref(), &name, toward, limit, json),
        };
    }
    if let Some(url) = server {
        return remote_refs(&url, project.as_ref(), &name, outgoing, json, &kinds, &ref_type);
    }
    let factory = model_only(project.as_ref())?;
    let index = MemoryIndex::build(&factory);
    // a file: every artifact it defines
    let targets: Vec<String> = match Path::new(&name)
        .exists()
        .then(|| std::fs::canonicalize(&name).ok())
        .flatten()
    {
        Some(path) => {
            let path = path.display().to_string();
            index
                .artifacts
                .iter()
                .filter(|artifact| artifact.path == path && artifact.parent.is_none())
                .map(|artifact| artifact.id.clone())
                .collect()
        }
        None => {
            let location = name.strip_prefix("component://").map(|_| format!("screen:{name}"));
            location
                .and_then(|id| index.describe(&id))
                .or_else(|| index.named(&name))
                .map(|artifact| vec![artifact.id])
                .unwrap_or_default()
        }
    };
    if targets.is_empty() {
        return Err(Error::new(format!("moqui refs: no artifact is named {name}")));
    }
    let direction = if outgoing { Direction::Out } else { Direction::In };
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut count = 0;
    for target in &targets {
        for found in index.refs_of_type(target, direction, &ref_type) {
            if !kinds.is_empty() {
                let kind = found
                    .other
                    .as_ref()
                    .map_or_else(|| found.to_kind.clone(), |other| other.kind.clone());
                if !kinds.contains(&kind) {
                    continue;
                }
            }
            count += 1;
            if json {
                println!("{}", serde_json::to_string(&found).unwrap_or_default());
                continue;
            }
            let path = Path::new(&found.path);
            let other = match direction {
                Direction::In => found.from.clone(),
                Direction::Out => found
                    .to_id
                    .clone()
                    .unwrap_or_else(|| format!("{}:{} (unresolved)", found.to_kind, found.to_name)),
            };
            println!(
                "{}:{}: {} {other}",
                path.strip_prefix(&cwd).unwrap_or(path).display(),
                found.line,
                found.ref_type,
            );
        }
    }
    eprintln!(
        "moqui refs: {count} reference{} {} {}",
        if count == 1 { "" } else { "s" },
        if outgoing { "from" } else { "to" },
        targets.join(", ")
    );
    Ok(())
}

/// `moqui refs <name> --hemp`: the trace of plans/archive/Dev-HEMP.md §3.5 over a memory index of every loaded
/// component's files. The name is looked up exactly (a miss prints the candidates and fails); a file, or a
/// `component://` location of one, starts from every artifact it defines. Toward implementation from a HEMP item or
/// file, toward requirements from anything else, unless `toward` says. Printed grouped by the step of the process
/// ([`moqui_devkit::hemp::trace_text`]), or with `json` as the trace's JSON.
fn local_trace(
    project: Option<&ProjectArg>,
    name: &str,
    toward: Option<Toward>,
    limit: usize,
    json: bool,
) -> Result<(), Error> {
    let factory = model_only(project)?;
    let index = MemoryIndex::build(&factory);
    let file = if Path::new(name).is_file() {
        std::fs::canonicalize(name).ok()
    } else {
        moqui_devkit::index::location_file(&factory, name)
    };
    let mut starts = file
        .map(|path| index.in_file(&path.display().to_string()))
        .unwrap_or_default();
    if starts.is_empty() {
        match index.lookup(name) {
            moqui_devkit::index::Lookup::Found { artifact } => starts.push(*artifact),
            moqui_devkit::index::Lookup::Missing { candidates } => return Err(no_such_artifact(name, &candidates)),
        }
    }
    let toward = toward.unwrap_or_else(|| Toward::from_kind(&starts[0].kind));
    let ids: Vec<&str> = starts.iter().map(|artifact| artifact.id.as_str()).collect();
    let found = trace_from(&MemorySource::new(&index), &ids, toward, limit)?
        .ok_or_else(|| Error::new(format!("moqui refs: no artifact is named {name}")))?;
    let cwd = std::env::current_dir().unwrap_or_default();
    print_trace(&found, json, &|path: &str| {
        let path = Path::new(path);
        path.strip_prefix(&cwd).unwrap_or(path).display().to_string()
    });
    Ok(())
}

/// The error for a name no artifact has as its id, with the candidates printed first.
fn no_such_artifact(name: &str, candidates: &[moqui_devkit::index::ArtifactRow]) -> Error {
    if !candidates.is_empty() {
        eprintln!("moqui refs: {name} is no artifact's id; did you mean:");
        for candidate in candidates {
            eprintln!("  {}", candidate.id);
        }
    }
    Error::new(format!(
        "moqui refs: no artifact is named {name} (a trace starts only from an exact id, a HEMP reference or a file)"
    ))
}

/// A trace on standard output (its JSON, or its text) and its counts on standard error.
fn print_trace(found: &Trace, json: bool, path: &dyn Fn(&str) -> String) {
    if json {
        println!("{}", serde_json::to_string(found).unwrap_or_default());
    } else {
        print!("{}", moqui_devkit::hemp::trace_text::render(found, path));
    }
    let starts = if found.starts.is_empty() {
        found.start.clone()
    } else {
        found.starts.join(", ")
    };
    eprintln!(
        "moqui refs: the trace of {starts} toward {}: {} artifact{}, {} broken, {} not verifiable{}",
        found.toward.as_str(),
        found.nodes.len(),
        if found.nodes.len() == 1 { "" } else { "s" },
        found.broken.len(),
        found.unverifiable.len(),
        if found.truncated {
            " (truncated: raise --limit)"
        } else {
            ""
        }
    );
}

/// `moqui refs <name> --hemp --server URL`: the trace from a running dev instance's artifact index (its MCP artifact
/// tool's `trace`), its locations shown as the files here.
fn remote_trace(
    url: &str,
    project: Option<&ProjectArg>,
    name: &str,
    toward: Option<Toward>,
    limit: usize,
    json: bool,
) -> Result<(), Error> {
    #[cfg(feature = "tui")]
    {
        let remote = remote(url, project)?;
        let answer = if Path::new(name).is_file() {
            remote.file_trace(Path::new(name), toward.map(Toward::as_str), limit)?
        } else {
            remote.trace(name, toward.map(Toward::as_str), limit)?
        };
        let mut found: Trace = serde_json::from_value(answer)
            .map_err(|err| Error::new(format!("moqui refs --server {url}: the answer is no trace: {err}")))?;
        let cwd = std::env::current_dir().unwrap_or_default();
        if !json {
            found.map_paths(|location| {
                let path = remote.local(location);
                path.strip_prefix(&cwd).unwrap_or(&path).display().to_string()
            });
        }
        print_trace(&found, json, &|path: &str| path.to_string());
        Ok(())
    }
    #[cfg(not(feature = "tui"))]
    {
        let _ = (project, name, toward, limit, json);
        Err(Error::new(format!(
            "moqui refs --server {url} needs the tui feature's client"
        )))
    }
}

/// `moqui refs --server URL`: the references from a running dev instance's artifact index.
fn remote_refs(
    url: &str,
    project: Option<&ProjectArg>,
    name: &str,
    outgoing: bool,
    json: bool,
    kinds: &[String],
    ref_type: &str,
) -> Result<(), Error> {
    #[cfg(feature = "tui")]
    {
        let remote = remote(url, project)?;
        let direction = if outgoing { "out" } else { "in" };
        // a file: every artifact it defines
        let answer = if Path::new(name).is_file() {
            remote.file_refs(Path::new(name), direction, ref_type)?
        } else {
            remote.refs(name, direction, ref_type)?
        };
        let mut count = 0;
        for row in answer["refs"].as_array().into_iter().flatten() {
            let kind = row["artifact"]["kind"].as_str().unwrap_or_default();
            if !kinds.is_empty() && !kinds.iter().any(|wanted| wanted == kind) {
                continue;
            }
            // here too: a server from before refType lists every type
            if !moqui_devkit::index::type_matches(ref_type, row["how"].as_str().unwrap_or_default()) {
                continue;
            }
            count += 1;
            if json {
                println!("{row}");
                continue;
            }
            let other = row["artifact"]["id"]
                .as_str()
                .or_else(|| row["name"].as_str())
                .unwrap_or_default();
            println!(
                "{}:{}: {} {other}",
                row["file"].as_str().unwrap_or_default(),
                row["line"],
                row["how"].as_str().unwrap_or_default()
            );
        }
        eprintln!(
            "moqui refs: {count} reference{} {} {}{}",
            if count == 1 { "" } else { "s" },
            if outgoing { "from" } else { "to" },
            answer["artifact"].as_str().unwrap_or(name),
            if answer["truncated"].as_bool() == Some(true) {
                format!(" (the server listed the first of {})", answer["count"])
            } else {
                String::new()
            }
        );
        Ok(())
    }
    #[cfg(not(feature = "tui"))]
    {
        let _ = (project, name, outgoing, json, kinds, ref_type);
        Err(Error::new(format!(
            "moqui refs --server {url} needs the tui feature's client"
        )))
    }
}

#[cfg(test)]
#[path = "devtools_cmd_tests.rs"]
mod tests;
