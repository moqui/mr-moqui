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

//! Host sessions (plans/archive/Terminal-Fancy.md §7): a program on the server's operating system, on a pty
//! ([`super::exec`]), run as the server's OS user (D10). A profile names the program: `shell`, the server user's own
//! shell as a login shell (D9); the conf's `terminal` `host-profile` elements, offered only when their command is on
//! the `PATH`; and the user's own (the `TERMINAL_PROFILES` preference), which grant nothing a user who may open a shell
//! could not type. The program gets the server's environment less every variable that names a property of the Moqui
//! conf, with the terminal's own set (§7.3), and starts in the profile's directory, else `host-directory`, else the
//! checkout above the runtime. In a Flatpak that may start programs outside its sandbox (the desktop app's with Developer
//! tools on, [`moqui_lib::flatpak`]) they run there: the person's shell and the programs found on their `PATH`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::flatpak;
use moqui_lib::node::MNode;
use rustix::process::Signal;

use super::exec;
use super::session::Program;
use super::Ended;

/// The user's own profiles: a preference, a JSON list of objects as the conf's elements.
pub(crate) const PROFILES_PREFERENCE: &str = "TERMINAL_PROFILES";
/// The profile of the server user's own shell.
pub(crate) const SHELL_PROFILE: &str = "shell";

/// A program a host session runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Profile {
    pub name: String,
    pub title: String,
    /// The program; none is the server user's shell.
    pub command: Option<String>,
    pub args: Vec<String>,
    /// The arguments in place of `args` when a session the server ended is started again (an agent's `--resume`).
    pub resume_args: Option<Vec<String>>,
    pub directory: Option<String>,
    /// As a login shell: `arg0` starts with `-`.
    pub login: bool,
    /// Start bash or zsh with the shell integration script (§11.2).
    pub integration: bool,
    /// A coding agent: quiet output reads as done (§11.1).
    pub agent: bool,
    /// Its sessions start recorded (plans/archive/Terminal-Fancy2.md §4.5), where the conf offers recording.
    pub record: bool,
    pub env: Vec<(String, String)>,
    /// The user's own, not the conf's.
    pub own: bool,
}

/// Arguments: a JSON list of strings, or words separated by spaces.
fn parse_args(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.starts_with('[') {
        if let Ok(list) = serde_json::from_str::<Vec<String>>(text) {
            return list;
        }
    }
    text.split_whitespace().map(str::to_string).collect()
}

fn truthy(text: Option<String>) -> bool {
    text.is_some_and(|text| text.trim() == "true")
}

/// The conf's profiles, `terminal` `host-profile`, in order.
pub(crate) fn conf_profiles(conf_text: &str) -> Vec<Profile> {
    let Ok(conf) = MNode::parse_text("moqui-conf", conf_text) else {
        return Vec::new();
    };
    let mut profiles = Vec::new();
    for terminal in conf.named_iter("terminal") {
        for node in terminal.named_iter("host-profile") {
            let Some(name) = node.attribute("name").filter(|name| !name.trim().is_empty()) else {
                continue;
            };
            let env = node
                .named_iter("env")
                .filter_map(|env| Some((env.attribute("name")?, env.attribute("value").unwrap_or_default())))
                .collect();
            profiles.push(Profile {
                title: node
                    .attribute("title")
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| name.clone()),
                name,
                command: node.attribute("command").filter(|command| !command.trim().is_empty()),
                args: node.attribute("args").map(|args| parse_args(&args)).unwrap_or_default(),
                resume_args: node.attribute("resume-args").map(|args| parse_args(&args)),
                directory: node
                    .attribute("directory")
                    .filter(|directory| !directory.trim().is_empty()),
                login: truthy(node.attribute("login")),
                integration: truthy(node.attribute("integration")),
                agent: truthy(node.attribute("agent")),
                record: truthy(node.attribute("record")),
                env,
                own: false,
            });
        }
    }
    profiles
}

/// The user's own profiles, from the `TERMINAL_PROFILES` preference's JSON.
pub(crate) fn own_profiles(json: &str) -> Vec<Profile> {
    let Ok(serde_json::Value::Array(list)) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let args = |value: &serde_json::Value, key: &str| match value.get(key) {
        Some(serde_json::Value::Array(items)) => Some(
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect(),
        ),
        Some(serde_json::Value::String(text)) => Some(parse_args(text)),
        _ => None,
    };
    list.iter()
        .filter_map(|item| {
            let name = text(item, "name")?;
            Some(Profile {
                title: text(item, "title").unwrap_or_else(|| name.clone()),
                name,
                command: text(item, "command"),
                args: args(item, "args").unwrap_or_default(),
                resume_args: args(item, "resumeArgs"),
                directory: text(item, "directory"),
                login: item.get("login").and_then(serde_json::Value::as_bool).unwrap_or(false),
                integration: item
                    .get("integration")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                agent: item.get("agent").and_then(serde_json::Value::as_bool).unwrap_or(false),
                record: item.get("record").and_then(serde_json::Value::as_bool).unwrap_or(false),
                env: item
                    .get("env")
                    .and_then(serde_json::Value::as_object)
                    .map(|env| {
                        env.iter()
                            .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
                            .collect()
                    })
                    .unwrap_or_default(),
                own: true,
            })
        })
        .collect()
}

/// The server user's shell: `SHELL`, else `/bin/bash`, else `/bin/sh`. Outside a Flatpak's sandbox it is the person's there;
/// the one in it is the runtime's.
fn server_shell() -> String {
    if flatpak::host_commands() {
        return flatpak::host_output("printenv", &["SHELL"]).unwrap_or_else(|| "/bin/sh".to_string());
    }
    std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty() && Path::new(shell).is_file())
        .or_else(|| Path::new("/bin/bash").is_file().then(|| "/bin/bash".to_string()))
        .unwrap_or_else(|| "/bin/sh".to_string())
}

/// `command` as a file to run: a path that is a file, or a name found on the `PATH`.
pub(crate) fn resolve(command: &str) -> Option<PathBuf> {
    if flatpak::host_commands() {
        return flatpak::host_output("sh", &["-c", "command -v -- \"$0\"", command])
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
    }
    if command.contains('/') {
        let path = PathBuf::from(command);
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(command))
        .find(|candidate| candidate.is_file())
}

/// The profiles that resolve to a program, the shell first: the conf's, then the user's own (a name of the conf's is
/// the conf's).
pub(crate) fn available(conf_text: &str, own_json: Option<&str>) -> Vec<Profile> {
    let mut profiles = vec![Profile {
        name: SHELL_PROFILE.to_string(),
        title: "Shell".to_string(),
        login: true,
        ..Profile::default()
    }];
    let mut seen: BTreeSet<String> = BTreeSet::from([SHELL_PROFILE.to_string()]);
    let own = own_json.map(own_profiles).unwrap_or_default();
    for profile in conf_profiles(conf_text).into_iter().chain(own) {
        if profile.name == SHELL_PROFILE {
            // the conf may title or set up the shell, never name another program for it
            if let Some(shell) = profiles.first_mut() {
                shell.title.clone_from(&profile.title);
                shell.integration = profile.integration;
                shell.record = profile.record;
                shell.env.clone_from(&profile.env);
                shell.directory = profile.directory.clone().or(shell.directory.take());
            }
            continue;
        }
        if !seen.insert(profile.name.clone()) {
            continue;
        }
        if profile.command.as_deref().and_then(resolve).is_some() {
            profiles.push(profile);
        }
    }
    profiles
}

/// The argv and `arg0` of `profile`, its `resume-args` in place of its args when started again.
pub(crate) fn argv(profile: &Profile, resume: bool) -> (Vec<String>, Option<String>) {
    let program = profile.command.clone().unwrap_or_else(server_shell);
    let program = resolve(&program).map_or(program, |path| path.to_string_lossy().into_owned());
    let args = match (&profile.resume_args, resume) {
        (Some(resume_args), true) => resume_args.clone(),
        _ => profile.args.clone(),
    };
    let arg0 = profile.login.then(|| {
        let base = Path::new(&program)
            .file_name()
            .map_or_else(|| program.clone(), |name| name.to_string_lossy().into_owned());
        format!("-{base}")
    });
    let mut argv = vec![program];
    argv.extend(args);
    (argv, arg0)
}

/// Where a host session starts: the given directory, else the profile's, else `host-directory`, else the directory
/// above the runtime (the checkout that holds `moq`), else the runtime.
/// A directory as a profile or an opening names it: `~/...` in the home, a relative one in the checkout.
fn directory_of(text: &str, runtime: &Path) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    let checkout = runtime.parent().unwrap_or(runtime);
    match text.strip_prefix("~/") {
        Some(rest) if !home.is_empty() => PathBuf::from(&home).join(rest),
        _ if text == "~" && !home.is_empty() => PathBuf::from(&home),
        _ => checkout.join(text),
    }
}

pub(crate) fn directory(requested: Option<&str>, profile: &Profile, host_directory: &str, runtime: &Path) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    // a relative directory is the checkout's (the directory above the runtime), as the Dev AIDE names its roots
    let checkout = runtime.parent().unwrap_or(runtime);
    let expand = |text: &str| match text.strip_prefix("~/") {
        Some(rest) if !home.is_empty() => PathBuf::from(&home).join(rest),
        _ if text == "~" && !home.is_empty() => PathBuf::from(&home),
        _ => checkout.join(text),
    };
    [requested, profile.directory.as_deref(), Some(host_directory)]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(expand)
        .find(|dir| dir.is_dir())
        .or_else(|| runtime.parent().filter(|parent| parent.is_dir()).map(Path::to_path_buf))
        .unwrap_or_else(|| runtime.to_path_buf())
}

/// What a host session's program runs with (§7.3): the server's environment less the conf's names, with the
/// terminal's own set and the profile's. The server's runtime is not named to it: `moq` and `moqui` read `MOQUI_RUNTIME`
/// before the checkout they are run in, so in another checkout than the server's (any, in the desktop app's terminal)
/// they would list, load and clean the server's runtime in place of its own.
pub(crate) struct EnvFor<'a> {
    pub server: Vec<(String, String)>,
    pub session_id: &'a str,
    pub username: &'a str,
    pub profile: &'a Profile,
    /// What `moqui term` inside it reaches the server with (plans/archive/Terminal-Fancy2.md §4.3); none while the conf
    /// has no token key, or there is no way to the server.
    pub drive: Option<Drive>,
}

/// A session's token, and the ways to the server on this machine: the terminal's own socket ([`super::socket`]), and the
/// server's web address while a web listener runs. One of the two at least.
pub(crate) struct Drive {
    pub token: String,
    pub socket: Option<String>,
    pub url: Option<String>,
}

impl Drive {
    /// Session `session_id`'s. A program of another account (`other_account`) cannot open the socket, which is the server's
    /// OS user's, so it is given the address alone.
    fn of(factory: &ExecutionContextFactory, session_id: &str, other_account: bool) -> Option<Self> {
        let token = super::token::token(session_id)?;
        let socket = if other_account { None } else { local_socket(factory) };
        let url = local_url(factory);
        (socket.is_some() || url.is_some()).then_some(Self { token, socket, url })
    }
}

pub(crate) fn environment(of: &EnvFor<'_>) -> Vec<(String, String)> {
    let mut env: BTreeMap<String, String> = of
        .server
        .iter()
        // MOQUI_ in any case: the conf's own (MOQUI_CONF) and every conf attribute's environment name
        // (moqui_conf__entity_facade__crypt_pass), which may hold a secret
        .filter(|(name, _)| !name.to_ascii_uppercase().starts_with("MOQUI_") && name != exec::EXEC_ENV)
        .cloned()
        .collect();
    env.insert("TERM".to_string(), "xterm-256color".to_string());
    env.insert("COLORTERM".to_string(), "truecolor".to_string());
    if !["LANG", "LC_ALL", "LC_CTYPE"]
        .iter()
        .any(|name| env.contains_key(*name))
    {
        env.insert("LANG".to_string(), "C.UTF-8".to_string());
    }
    env.insert("TERM_PROGRAM".to_string(), "mr-moqui".to_string());
    env.insert(
        "TERM_PROGRAM_VERSION".to_string(),
        env!("CARGO_PKG_VERSION").to_string(),
    );
    env.insert(super::token::SESSION_ENV.to_string(), of.session_id.to_string());
    env.insert("MOQUI_USER".to_string(), of.username.to_string());
    if let Some(drive) = &of.drive {
        env.insert(super::token::TOKEN_ENV.to_string(), drive.token.clone());
        for (name, way) in [
            (super::token::SOCKET_ENV, &drive.socket),
            (super::token::URL_ENV, &drive.url),
        ] {
            if let Some(way) = way {
                env.insert(name.to_string(), way.clone());
            }
        }
    }
    for (name, value) in &of.profile.env {
        env.insert(name.clone(), value.clone());
    }
    env.into_iter().collect()
}

/// The shell integration scripts (§11.2), written under the runtime's `tmp` when a session uses them.
const BASH_INTEGRATION: &str = include_str!("integration/moqui.bash");
const ZSH_INTEGRATION: &str = include_str!("integration/zshenv");

/// Which shell `program` is, for its integration: bash or zsh, else none. macOS's own `/bin/bash` (3.2) is left alone,
/// as Ghostty leaves it.
fn integrated_shell(program: &str) -> Option<&'static str> {
    let name = Path::new(program).file_name()?.to_string_lossy();
    match name.as_ref() {
        "bash" if !(cfg!(target_os = "macos") && program == "/bin/bash") => Some("bash"),
        "zsh" => Some("zsh"),
        _ => None,
    }
}

/// Start the shell of `launch` with its integration: bash in POSIX mode with `ENV` naming the script (which reads the
/// user's startup files as a login shell would, when it is one), zsh with `ZDOTDIR` naming the script's directory (the
/// user's own `ZDOTDIR` kept in `MOQUI_ZDOTDIR`). A script that cannot be written leaves the shell as it was.
fn integrate(launch: &mut Launch, runtime: &Path) {
    let Some(shell) = launch.argv.first().and_then(|program| integrated_shell(program)) else {
        return;
    };
    let dir = runtime.join("tmp").join("term-integration");
    let (file, text) = match shell {
        "bash" => (dir.join("moqui.bash"), BASH_INTEGRATION),
        _ => (dir.join("zsh").join(".zshenv"), ZSH_INTEGRATION),
    };
    // readable by all, as another account's shell reads it (plans/archive/Terminal-Fancy2.md §4.6): it holds nothing secret
    let readable = |path: &Path, mode: u32| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    };
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&file, text))
        .and_then(|()| readable(&file, 0o644))
        .and_then(|()| file.parent().map_or(Ok(()), |parent| readable(parent, 0o755)))
        .and_then(|()| readable(&dir, 0o755));
    if let Err(err) = written {
        tracing::warn!(
            "the terminal's shell integration was not written to {}: {err}",
            file.display()
        );
        return;
    }
    let mut set = |name: &str, value: String| {
        launch.env.retain(|(key, _)| key != name);
        launch.env.push((name.to_string(), value));
    };
    if shell == "bash" {
        set("ENV", file.to_string_lossy().into_owned());
        if launch.arg0.take().is_some() {
            // a login shell in POSIX mode would read the profile itself, then ENV: the script reads it instead
            set("MOQUI_SHELL_LOGIN", "1".to_string());
        }
        launch.argv.insert(1, "--posix".to_string());
    } else {
        if let Some(own) = std::env::var_os("ZDOTDIR") {
            set("MOQUI_ZDOTDIR", own.to_string_lossy().into_owned());
        }
        set("ZDOTDIR", dir.join("zsh").to_string_lossy().into_owned());
    }
}

/// The path of the terminal's socket, made when it is not there; none where the server has none.
fn local_socket(factory: &ExecutionContextFactory) -> Option<String> {
    #[cfg(feature = "axum")]
    {
        super::socket::path(factory)?.to_str().map(str::to_string)
    }
    #[cfg(not(feature = "axum"))]
    {
        let _ = factory;
        None
    }
}

/// The server's own address on this machine for a program in one of its sessions: plain HTTP while it runs, else
/// HTTPS by `localhost` (the name a development certificate is for).
fn local_url(factory: &ExecutionContextFactory) -> Option<String> {
    #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
    {
        let addresses = factory.extension_if_present::<crate::listeners::Addresses>()?;
        if let Some(http) = addresses.get("HTTP") {
            return Some(format!("http://127.0.0.1:{}", http.port()));
        }
        addresses
            .get("HTTPS")
            .map(|https| format!("https://localhost:{}", https.port()))
    }
    #[cfg(not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))))]
    {
        let _ = factory;
        None
    }
}

/// The account `username`'s host programs run as (plans/archive/Terminal-Fancy2.md §4.6): none (the server's own) when
/// `terminal@run-as` is `server`, the default; with `person`, their `moqui.terminal.TerminalOsAccount`, and `Err` with
/// `noOsAccount` when they have none. The row is found by the id of the account `username` names now, never by the
/// username, which may have been another account's (plans/archive/Data-Model-Review.md, fault S1). Read with authorization off.
pub(crate) fn run_as_for(factory: &ExecutionContextFactory, username: &str) -> Result<Option<RunAs>, &'static str> {
    match factory.conf_setting("terminal", "run-as").trim() {
        "" | "server" => return Ok(None),
        "person" => {}
        other => {
            tracing::error!("terminal@run-as {other:?} is not server or person: host sessions are refused");
            return Err("noOsAccount");
        }
    }
    let account = factory.entity().and_then(|facade| {
        let user_id = super::services::user_id_of(&facade, username)?;
        facade
            .find("moqui.terminal.TerminalOsAccount")
            .ok()?
            .eq("userId", moqui_lib::object::Value::string(user_id))
            .eq("thruDate", moqui_lib::object::Value::Null)
            .disable_authz()
            .list()
            .ok()?
            .values()
            .first()
            .and_then(|row| row.get("osUsername").map(moqui_lib::object::to_plain_string))
            .filter(|account| {
                // the rule of the service that writes the row, asked of the row too
                let good = super::accounts::os_account_ok(account);
                if !good {
                    tracing::error!("terminal: the OS account of {username} is not one a host session may run as");
                }
                good
            })
    });
    account
        .map(|account| Some(RunAs::of(factory, account)))
        .ok_or("noOsAccount")
}

/// Another OS account a host program runs as (plans/archive/Terminal-Fancy2.md §4.6): started through `sudo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunAs {
    /// The sudo program (`terminal@run-as-sudo`).
    pub sudo: String,
    /// The binary sudo runs as root (`terminal@run-as-exec`, a copy only root can change); `None` is this one.
    pub exec: Option<String>,
    pub account: String,
    /// Where the program's spec is written for it ([`super::runas::RunSpec::write`]).
    pub specs: PathBuf,
}

impl RunAs {
    /// `account`, started through the conf's sudo and binary.
    pub fn of(factory: &ExecutionContextFactory, account: String) -> Self {
        let setting = |name: &str| {
            Some(factory.conf_setting("terminal", name).trim().to_string()).filter(|value| !value.is_empty())
        };
        Self {
            sudo: setting("run-as-sudo").unwrap_or_else(|| "sudo".to_string()),
            exec: setting("run-as-exec"),
            account,
            specs: factory.runtime_dir().join("tmp").join("term-run-as"),
        }
    }
}

/// What a host program is started with.
#[derive(Clone)]
pub(crate) struct Launch {
    pub argv: Vec<String>,
    pub arg0: Option<String>,
    pub directory: PathBuf,
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
    /// As another account, by `sudo` and `term-exec --run-as`: the program, its environment and its directory then go
    /// in a file the helper's arguments name, and the account's own shell stands for the shell profile's.
    pub run_as: Option<RunAs>,
    /// The directory the profile or the opening asked for, for another account (whose home it is otherwise).
    pub asked_directory: Option<PathBuf>,
    /// The profile names no program: the shell of the account it runs as.
    pub account_shell: bool,
}

impl Launch {
    /// The launch of `profile` for `username`'s session `session_id` on `factory`'s server, as `run_as` when given.
    #[allow(clippy::too_many_arguments)]
    pub fn of(
        factory: &ExecutionContextFactory,
        profile: &Profile,
        session_id: &str,
        username: &str,
        requested_directory: Option<&str>,
        resume: bool,
        size: (u16, u16),
        run_as: Option<RunAs>,
    ) -> Self {
        let runtime = factory.runtime_dir();
        let (argv, arg0) = argv(profile, resume);
        let directory = directory(
            requested_directory,
            profile,
            &factory.conf_setting("terminal", "host-directory"),
            runtime,
        );
        let asked_directory = [requested_directory, profile.directory.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|text| !text.is_empty())
            .map(|text| directory_of(text, runtime));
        let env = environment(&EnvFor {
            // another account's program gets nothing of the server's own environment (§4.6)
            server: if run_as.is_some() {
                Vec::new()
            } else if flatpak::host_commands() {
                // the sandbox's paths are nothing outside it, where the program has the person's environment; the language is
                std::env::vars()
                    .filter(|(name, _)| name == "LANG" || name == "LANGUAGE" || name.starts_with("LC_"))
                    .collect()
            } else {
                std::env::vars().collect()
            },
            session_id,
            username,
            profile,
            drive: Drive::of(factory, session_id, run_as.is_some()),
        });
        let mut launch = Self {
            argv,
            arg0,
            directory,
            env,
            cols: size.0,
            rows: size.1,
            account_shell: run_as.is_some() && profile.command.is_none(),
            run_as,
            asked_directory,
        };
        if profile.integration {
            integrate(&mut launch, runtime);
        }
        launch
    }

    /// The command line for the audit and the log.
    pub fn command_line(&self) -> String {
        self.argv.join(" ")
    }

    /// The environment the helper is started with: the program's own, or for another account the one `sudo` has (the
    /// program's is in the spec, [`super::runas`]).
    pub fn helper_env(&self) -> Vec<(String, String)> {
        match &self.run_as {
            None => self.env.clone(),
            Some(_) => super::runas::sudo_environment(),
        }
    }

    /// Where the helper is started: the program's directory, or for another account `/`, as the account enters its own.
    pub fn helper_directory(&self) -> &Path {
        match &self.run_as {
            None => &self.directory,
            Some(_) => Path::new("/"),
        }
    }

    /// The helper that starts the program: `term-exec` itself, or `sudo` and `term-exec --run-as` for another account,
    /// with the program's spec written to a file for that one start.
    pub fn helper(&self) -> std::io::Result<(String, Vec<String>)> {
        match &self.run_as {
            None => exec::helper("term-exec"),
            Some(run_as) => {
                let spec = super::runas::RunSpec {
                    argv: self.argv.clone(),
                    arg0: self.arg0.clone(),
                    env: self.env.clone(),
                    directory: self
                        .asked_directory
                        .as_ref()
                        .map(|dir| dir.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    account_shell: self.account_shell,
                };
                let file = spec.write(&run_as.specs)?;
                let helper = super::runas::helper(&run_as.sudo, run_as.exec.as_deref(), &run_as.account, &file)?;
                crate::edge::handle().spawn(async move {
                    tokio::time::sleep(super::runas::SPEC_KEPT).await;
                    let _ = tokio::fs::remove_file(file).await;
                });
                Ok(helper)
            }
        }
    }

    /// Start it on a pty, as a session's program.
    pub fn start(&self) -> std::io::Result<Program> {
        let _runtime = crate::edge::handle().enter();
        let helper = self.helper()?;
        let started = exec::start(
            &helper,
            &self.argv,
            self.arg0.as_deref(),
            self.helper_directory(),
            &self.helper_env(),
            self.cols,
            self.rows,
        )?;
        let exec::Started {
            reader,
            writer,
            master,
            pid,
            mut child,
        } = started;
        let (done, ended) = tokio::sync::oneshot::channel();
        let (exited, exit) = tokio::sync::oneshot::channel();
        // the program is waited for, so nothing is left a zombie, and its output ends with it
        let _ = std::thread::Builder::new()
            .name("term-host-wait".to_string())
            .spawn(move || {
                let status = child.wait();
                let _ = exited.send(());
                let _ = done.send(status);
            });
        Ok(Program {
            output: Box::pin(exec::UntilExit::new(reader, exit)),
            input: Box::pin(writer),
            resize: Box::new(move |cols, rows| exec::resize(&master, cols, rows)),
            redraw: None,
            window: None,
            hang_up: Some(Box::new(move || exec::signal(pid, Signal::HUP))),
            kill: Some(Box::new(move || exec::signal(pid, Signal::KILL))),
            ended: Box::pin(async move {
                match ended.await {
                    Ok(Ok(status)) => Ended {
                        status: exit_status(status),
                        note: None,
                    },
                    _ => Ended {
                        status: 1,
                        note: Some("the program could not be waited for".to_string()),
                    },
                }
            }),
        })
    }
}

/// A process's exit status as a shell gives it: its code, or 128 and the signal that ended it.
fn exit_status(status: std::process::ExitStatus) -> u32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .map(|code| u32::try_from(code).unwrap_or(1))
        .or_else(|| status.signal().map(|signal| 128 + u32::try_from(signal).unwrap_or(0)))
        .unwrap_or(1)
}

/// The limits of host sessions, apart from the apps' and command lines' (§5.6).
pub(crate) struct HostSessions(pub Arc<super::Sessions>);

impl HostSessions {
    pub fn of(factory: &ExecutionContextFactory) -> Arc<super::Sessions> {
        let held = factory.extension(|factory| {
            Self(Arc::new(super::Sessions::for_hosts(
                super::terminal_number(factory, "host-max-sessions", 32),
                super::terminal_number(factory, "host-max-sessions-per-user", 16),
            )))
        });
        Arc::clone(&held.0)
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
