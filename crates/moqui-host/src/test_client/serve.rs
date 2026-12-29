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

//! `moqui test-client --serve` (plans/archive/ClientTestHarness.md 6): the selected components grouped by the server
//! their `test/client/suite.js` (with `--acceptance`, `test/acceptance/client/suite.js`) declares
//! (`suite([...], { server: { components, specs, conf, properties, scanner } })`), and for each group this binary started as `moqui test <components>
//! --spec <specs> --db snapshot --serve 127.0.0.1:0 --ready-file <file>`, with `MOQUI_CONF` set to the declared conf
//! and the declared properties in its environment. Its standard input is a pipe this process holds, so the child also
//! stops when the client dies without cleaning up. With `scanner: true` a stand-in for clamd answers in this process, and
//! the child scans with it. Once the ready file names the URL the group's specs run against it,
//! then the pipe closes and the child stops and removes its scratch runtime.
//!
//! The client still opens no database and binds no port: the child does. A child that does not start fails its
//! group's specs with the last lines of its output, and the other groups still run (D14). The child gets
//! `--acceptance` when the client has it, so its specs resolve across `test/` and `test/acceptance/`, and renders PDF
//! with the browser the client drives when nothing names one for PDF.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use moqui_core::resource::malware::stand_in::StandIn;
use moqui_devkit::testkit::results::Keeper;
use moqui_devkit::testkit::{spec_offline, suite_server, Failure, SpecResult, SuiteServer};
use moqui_lib::error::Error;

use super::{run_against, ClientArgs, Server, SshTarget};
use crate::test_cmd::{report, TestComponent};

/// How long a child has to load or restore its database and start listening. A first load of Mantle's data is minutes.
const START_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// How long a child has to stop once its standard input closes.
const STOP_TIMEOUT: Duration = Duration::from_secs(120);

/// The lines of a child's output a failure shows.
const TAIL_LINES: usize = 30;

/// One declared server and the components whose client specs run against it.
struct Group {
    server: SuiteServer,
    components: Vec<TestComponent>,
}

/// Run every group against its own server, in the order of their first components. `missing` gets each data file a server
/// runs without, with its reason: its specs still run, and the run does not pass.
pub(super) fn run_served(
    args: &ClientArgs,
    components: &[TestComponent],
    out_dir: &Path,
    missing: &mut Vec<String>,
    print: &mut dyn FnMut(&str),
) -> Vec<report::ComponentSpec> {
    let mut results = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    for component in components {
        // Offline specs have no server to declare. --offline runs them; --serve leaves them out.
        if !component.specs.is_empty() && component.specs.iter().all(|spec| spec_offline(&spec.source)) {
            print(&format!(
                "Skipping {}: its specs set server: false and run with --offline",
                component.name
            ));
            continue;
        }
        match declared_server(component, args.tree()) {
            Ok(server) => match groups.iter_mut().find(|group| shares_server(&group.server, &server)) {
                Some(group) => {
                    merge_server(&mut group.server, server);
                    group.components.push(component.clone());
                }
                None => groups.push(Group {
                    server,
                    components: vec![component.clone()],
                }),
            },
            Err(err) => results.extend(failed_specs(std::slice::from_ref(component), &err.to_string(), print)),
        }
    }
    for (index, group) in groups.iter().enumerate() {
        let names = group.server.components.join(", ");
        let log = out_dir.join(format!("server-{}.log", index + 1));
        print(&format!(
            "Starting the server for {names}: moqui {}",
            child_args(&group.server, Path::new("<ready-file>"), args.acceptance).join(" ")
        ));
        let mut child = match start(&group.server, &log, index, args) {
            Ok(child) => child,
            Err(err) => {
                results.extend(failed_specs(&group.components, &err.to_string(), print));
                continue;
            }
        };
        match child.ready() {
            Ok(Ready {
                url,
                ssh,
                missing: files,
            }) => {
                print(&format!(
                    "Server for {names}: {url} (pid {}, log {})",
                    child.process.id(),
                    log.display()
                ));
                for file in files {
                    print(&format!("Data file that did not load on it: {file}"));
                    if !missing.contains(&file) {
                        missing.push(file);
                    }
                }
                let ran = Server::parse(&url, true)
                    .and_then(|server| {
                        let ssh = ssh
                            .map(|ssh| SshTarget::parse(&ssh, &server.host).map_err(Error::new))
                            .transpose()?;
                        Ok(server.with_ssh(ssh))
                    })
                    .and_then(|server| run_against(args, server, Some(30.0), &group.components, out_dir, print));
                match ran {
                    Ok(ran) => results.extend(ran),
                    Err(err) => results.extend(failed_specs(&group.components, &err.to_string(), print)),
                }
            }
            Err(err) => results.extend(failed_specs(&group.components, &err.to_string(), print)),
        }
        child.stop();
    }
    results
}

/// Whether two declarations can be one server: the same one, or the same conf and properties with named specs on both
/// (an empty specs list runs every spec of its components, which a merge would widen). One server for the run's
/// suites saves a server start each (plans/archive/Test-Reduction.md, "Cheaper machinery"). A scanner is no difference:
/// the merged server has one.
pub(super) fn shares_server(have: &SuiteServer, other: &SuiteServer) -> bool {
    have == other
        || (have.conf == other.conf
            && have.properties == other.properties
            && !have.specs.is_empty()
            && !other.specs.is_empty())
}

/// `other`'s components and specs added to `have`'s, each once, in order, and its scanner.
pub(super) fn merge_server(have: &mut SuiteServer, other: SuiteServer) {
    have.scanner |= other.scanner;
    for component in other.components {
        if !have.components.contains(&component) {
            have.components.push(component);
        }
    }
    for spec in other.specs {
        if !have.specs.contains(&spec) {
            have.specs.push(spec);
        }
    }
}

/// The server a component's client `suite.js` in `tree` declares (`test/client`, `test/acceptance/client` with
/// `--acceptance`, `test/proofs` with `--proofs`), its own component when it names none.
pub(super) fn declared_server(component: &TestComponent, tree: &str) -> Result<SuiteServer, Error> {
    server_in(component, tree)?.ok_or_else(|| {
        Error::new(format!(
            "{} declares no server for --serve: add one to its {tree}/suite.js, suite([...], {{ server: {{ components: [\"{}\"], specs: [...] }} }}), or run against a server with --server",
            component.name, component.name
        ))
    })
}

/// As [`declared_server`], `None` when the tree has no `suite.js` or it declares none.
pub(super) fn server_in(component: &TestComponent, tree: &str) -> Result<Option<SuiteServer>, Error> {
    let suite = component.dir.join(tree).join("suite.js");
    let declared = if suite.is_file() {
        let text = std::fs::read_to_string(&suite)
            .map_err(|err| Error::new(format!("could not read {}", suite.display())).with_source(err))?;
        suite_server(&text).map_err(|err| Error::new(format!("{}/{tree}/suite.js: {err}", component.name)))?
    } else {
        None
    };
    let mut server = declared;
    if let Some(server) = server.as_mut().filter(|server| server.components.is_empty()) {
        server.components.push(component.name.clone());
    }
    Ok(server)
}

/// The arguments of the child: `test`, the components, the specs, `--acceptance` when the client has it, and the serve
/// options.
fn child_args(server: &SuiteServer, ready_file: &Path, acceptance: bool) -> Vec<String> {
    let mut args = vec!["test".to_string()];
    args.extend(server.components.iter().cloned());
    if !server.specs.is_empty() {
        args.push("--spec".to_string());
        args.push(server.specs.join(","));
    }
    if acceptance {
        args.push("--acceptance".to_string());
    }
    for arg in ["--db", "snapshot", "--serve", "127.0.0.1:0", "--ready-file"] {
        args.push(arg.to_string());
    }
    args.push(ready_file.display().to_string());
    args
}

/// What a child wrote to its ready file.
pub(super) struct Ready {
    pub(super) url: String,
    /// The address of its SSH listener, when it has one.
    pub(super) ssh: Option<String>,
    /// The data files its database is missing, each `location: reason`.
    pub(super) missing: Vec<String>,
}

impl Ready {
    /// The URL, then a line `ssh <address>` and a line `missing <file>` for each data file. `None` with no URL yet.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
        let mut ready = Self {
            url: lines.next()?.to_string(),
            ssh: None,
            missing: Vec::new(),
        };
        for line in lines {
            if let Some(address) = line.strip_prefix("ssh ") {
                ready.ssh = Some(address.to_string());
            } else if let Some(file) = line.strip_prefix("missing ") {
                ready.missing.push(file.to_string());
            }
        }
        Some(ready)
    }
}

/// A started child, the pipe on its standard input, and the files it writes.
pub(super) struct ServeChild {
    pub(super) process: Child,
    stdin: Option<std::process::ChildStdin>,
    ready_file: PathBuf,
    log: PathBuf,
    names: String,
}

/// The browser the child renders PDF with: the one `--chromium` names, when nothing names one for PDF
/// (`screen-facade/pdf@chromium-path` as a property, in the environment or in `runtime/.env`). Otherwise the child's own search
/// finds the one this client drives.
fn pdf_browser(args: &ClientArgs) -> Option<PathBuf> {
    if !crate::chromium::configured_chromium().is_empty() {
        return None;
    }
    let configured = args.chromium.as_deref().filter(|text| !text.trim().is_empty())?;
    crate::chromium::find_test_browser(Some(&crate::runtime_framework_dirs().0), configured).ok()
}

/// The directories of the ready files of this run, for an end with no drop.
static READY_DIRS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Remove the ready files' directories: a run ended by a signal does not come to [`ServeChild::stop`].
pub(super) fn remove_ready_dirs() {
    for dir in std::mem::take(&mut *moqui_lib::sync::lock(&READY_DIRS)) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

pub(super) fn start(server: &SuiteServer, log: &Path, index: usize, args: &ClientArgs) -> Result<ServeChild, Error> {
    let names = server.components.join(", ");
    // in a new directory of this user, so no file another local user planted is taken for the server's address
    // (SEC-DEV-84)
    let ready_dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-serve")
        .map_err(|err| Error::new("could not make the server's ready directory").with_source(err))?;
    moqui_lib::sync::lock(&READY_DIRS).push(ready_dir.clone());
    let ready_file = ready_dir.join(format!("{}.url", index + 1));
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|err| Error::new(format!("could not create {}", dir.display())).with_source(err))?;
    }
    let out = std::fs::File::create(log)
        .map_err(|err| Error::new(format!("could not create {}", log.display())).with_source(err))?;
    let err_out = out
        .try_clone()
        .map_err(|err| Error::new(format!("could not open {}", log.display())).with_source(err))?;
    let exe = std::env::current_exe()
        .map_err(|err| Error::new("could not find this binary to start the server").with_source(err))?;
    let mut command = Command::new(exe);
    command.env("MOQUI_SHARED_RUNTIME", "off");
    if let Some(runtime) = moqui_lib::env::get_property("MOQUI_INSTALLED_RUNTIME") {
        command.env("MOQUI_RUNTIME", runtime);
    }
    command
        .args(child_args(server, &ready_file, args.acceptance))
        .stdin(Stdio::piped())
        .stdout(out)
        .stderr(err_out);
    if let Some(conf) = &server.conf {
        command.env("MOQUI_CONF", conf);
    }
    for (name, value) in &server.properties {
        command.env(name, value);
    }
    if let Some(browser) = pdf_browser(args) {
        command.env(crate::chromium::CHROMIUM_PATH_ENV, browser);
    }
    if server.scanner {
        // it answers until this process ends
        let scanner =
            StandIn::start().map_err(|err| Error::new("the stand-in for a scanner did not start").with_source(err))?;
        let name = moqui_core::context::conf_env::env_name_of("resource-facade/malware-scan@address");
        command.env(name, scanner.address());
    }
    let mut process = command
        .spawn()
        .map_err(|err| Error::new(format!("the server for {names} did not start")).with_source(err))?;
    let stdin = process.stdin.take();
    Ok(ServeChild {
        process,
        stdin,
        ready_file,
        log: log.to_path_buf(),
        names,
    })
}

/// Start a server on `scratch_runtime`'s existing database without running any specs (for `moqui journey upgrade`).
pub(super) fn start_existing_db(
    scratch_runtime: &Path,
    serve_component: &str,
    log: &Path,
    args: &ClientArgs,
) -> Result<ServeChild, Error> {
    let ready_dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-upgrade-serve")
        .map_err(|err| Error::new("could not make the upgrade server's ready directory").with_source(err))?;
    moqui_lib::sync::lock(&READY_DIRS).push(ready_dir.clone());
    let ready_file = ready_dir.join("upgrade.url");
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|err| Error::new(format!("could not create {}", dir.display())).with_source(err))?;
    }
    let out = std::fs::File::create(log)
        .map_err(|err| Error::new(format!("could not create {}", log.display())).with_source(err))?;
    let err_out = out
        .try_clone()
        .map_err(|err| Error::new(format!("could not open {}", log.display())).with_source(err))?;
    let exe = std::env::current_exe()
        .map_err(|err| Error::new("could not find this binary to start the upgrade server").with_source(err))?;
    let mut command = Command::new(exe);
    command
        .env("MOQUI_SHARED_RUNTIME", "off")
        .env("MOQUI_RUNTIME", scratch_runtime)
        .args([
            "test",
            serve_component,
            "--db",
            "existing",
            "--serve",
            "127.0.0.1:0",
            "--ready-file",
        ])
        .arg(&ready_file)
        .stdin(Stdio::piped())
        .stdout(out)
        .stderr(err_out);
    if let Some(browser) = pdf_browser(args) {
        command.env(crate::chromium::CHROMIUM_PATH_ENV, browser);
    }
    let mut process = command
        .spawn()
        .map_err(|err| Error::new("the upgrade server did not start").with_source(err))?;
    let stdin = process.stdin.take();
    Ok(ServeChild {
        process,
        stdin,
        ready_file,
        log: log.to_path_buf(),
        names: format!("upgrade ({serve_component})"),
    })
}

impl ServeChild {
    /// What the child wrote to its ready file, once it serves. An error with the end of its output when it exits first or
    /// does not start in time.
    pub(super) fn ready(&mut self) -> Result<Ready, Error> {
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if let Ok(text) = std::fs::read_to_string(&self.ready_file) {
                if let Some(ready) = Ready::parse(&text) {
                    return Ok(ready);
                }
            }
            match self.process.try_wait() {
                Ok(Some(status)) => {
                    return Err(Error::new(format!(
                        "the server for {} exited before it served ({status}); the end of {}:\n{}",
                        self.names,
                        self.log.display(),
                        tail(&self.log)
                    )))
                }
                Ok(None) => {}
                Err(err) => {
                    return Err(
                        Error::new(format!("the server for {} could not be watched", self.names)).with_source(err),
                    )
                }
            }
            if Instant::now() >= deadline {
                return Err(Error::new(format!(
                    "the server for {} did not start in {} minutes; the end of {}:\n{}",
                    self.names,
                    START_TIMEOUT.as_secs() / 60,
                    self.log.display(),
                    tail(&self.log)
                )));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Close the pipe and wait for the child to stop; kill it when it does not in time.
    pub(super) fn stop(mut self) {
        // the child's watcher reads end of file
        drop(self.stdin.take());
        let deadline = Instant::now() + STOP_TIMEOUT;
        loop {
            match self.process.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        tracing::warn!(
                            "The server for {} exited with {status}; see {}",
                            self.names,
                            self.log.display()
                        );
                    }
                    break;
                }
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
                Ok(None) | Err(_) => {
                    tracing::warn!(
                        "The server for {} did not stop in {}s, killing it; its scratch runtime may remain until the next test run",
                        self.names,
                        STOP_TIMEOUT.as_secs()
                    );
                    let _ = self.process.kill();
                    let _ = self.process.wait();
                    break;
                }
            }
        }
        // the ready file's own directory goes with it
        if let Some(dir) = self.ready_file.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The last lines of a log file.
fn tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(TAIL_LINES);
    lines[start..]
        .iter()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Each spec of `components` failed in setup with `message`, as when its server does not start, which is kept as its last result:
/// it did not run, and why.
fn failed_specs(
    components: &[TestComponent],
    message: &str,
    print: &mut dyn FnMut(&str),
) -> Vec<report::ComponentSpec> {
    let mut results = Vec::new();
    let keeper = Keeper::of(&crate::runtime_framework_dirs().0);
    for component in components {
        for spec in &component.specs {
            print(&format!(
                "{} setup FAILED: {}",
                spec.name,
                message.lines().next().unwrap_or("")
            ));
            let result = SpecResult {
                name: spec.name.clone(),
                display: spec.display.clone(),
                cases: Vec::new(),
                setup_failure: Some(Failure {
                    kind: "error".to_string(),
                    block: "server".to_string(),
                    message: message.to_string(),
                    location: None,
                    stack: String::new(),
                    details: Vec::new(),
                    attachments: Vec::new(),
                }),
                cleanup_failure: None,
                duration: Duration::ZERO,
            };
            keeper.keep(&component.dir, spec, &result, None);
            results.push(report::ComponentSpec {
                component: component.name.clone(),
                result,
            });
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suites_on_one_conf_share_a_server() {
        let server = |components: &[&str], specs: &[&str], conf: Option<&str>| SuiteServer {
            components: components.iter().map(|name| name.to_string()).collect(),
            specs: specs.iter().map(|name| name.to_string()).collect(),
            conf: conf.map(str::to_string),
            ..SuiteServer::default()
        };
        let load = Some("conf/MoquiLoadTestConf.xml");
        let mut framework = server(&["framework"], &["ClientFixtures"], load);
        let tools = server(&["framework", "tools"], &["ClientFixtures"], load);
        assert!(shares_server(&framework, &tools));
        merge_server(&mut framework, tools);
        assert_eq!(framework, server(&["framework", "tools"], &["ClientFixtures"], load));
        // one that wants a scanner gives it to the server they share
        let scans = SuiteServer {
            scanner: true,
            ..framework.clone()
        };
        assert!(shares_server(&framework, &scans));
        merge_server(&mut framework, scans);
        assert!(framework.scanner);
        // another conf, or an empty specs list (every spec of the components), stays apart
        assert!(!shares_server(
            &framework,
            &server(&["mr-pass"], &["ClientFixtures"], None)
        ));
        assert!(!shares_server(
            &server(&["example"], &[], None),
            &server(&["basic-comms"], &["A"], None)
        ));
    }

    #[test]
    fn the_ready_file_gives_the_address_and_the_data_files_left_out() {
        assert!(Ready::parse("\n").is_none());
        let plain = Ready::parse("http://127.0.0.1:8\n").unwrap();
        assert!(plain.url == "http://127.0.0.1:8" && plain.ssh.is_none() && plain.missing.is_empty());
        let text = "http://h:8\nssh h:9\nmissing a/A.xml: no entity named X\nmissing b.xml: bad\n";
        let ready = Ready::parse(text).unwrap();
        assert_eq!(ready.ssh.as_deref(), Some("h:9"));
        assert_eq!(ready.missing, ["a/A.xml: no entity named X", "b.xml: bad"]);
    }

    #[test]
    fn the_child_runs_the_declared_specs_on_a_snapshot() {
        let server = SuiteServer {
            components: vec!["mr-mantle".to_string(), "mr-marble".to_string()],
            specs: vec!["A".to_string(), "B".to_string()],
            ..SuiteServer::default()
        };
        assert_eq!(
            child_args(&server, Path::new("/tmp/r.url"), false).join(" "),
            "test mr-mantle mr-marble --spec A,B --db snapshot --serve 127.0.0.1:0 --ready-file /tmp/r.url"
        );
        // --acceptance goes on, so the server's specs resolve across test/ and test/acceptance/
        assert_eq!(
            child_args(&server, Path::new("/tmp/r.url"), true).join(" "),
            "test mr-mantle mr-marble --spec A,B --acceptance --db snapshot --serve 127.0.0.1:0 --ready-file /tmp/r.url"
        );
        let all = SuiteServer {
            components: vec!["c".to_string()],
            ..SuiteServer::default()
        };
        assert_eq!(
            child_args(&all, Path::new("r"), false).join(" "),
            "test c --db snapshot --serve 127.0.0.1:0 --ready-file r"
        );
    }
}
