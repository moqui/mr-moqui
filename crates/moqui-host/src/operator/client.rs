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

//! `moqui operator …` (plans/archive/Sealed-Secrets.md §3.3): the client of a server's operator socket, run at the console or
//! through the host's own sshd, and with no server answering, the same commands on the runtime's files in this process
//! (`super::files`), so a seal is made or rekeyed with no server running. Passphrases and shares are read with the
//! terminal's echo off (from standard input, a line each, when it is not a terminal), and the shares `init` issues are
//! printed once. The socket is [`UNIT_SOCKET`] or `--socket`, never one a conf, `runtime/.env` or the environment names,
//! so whoever can write those cannot point root's passphrase at a socket of their own. `moqui operator bind` makes the socket as root for a
//! server that drops to its own user (a container's entrypoint). `moqui operator listeners` and `moqui operator listener
//! <name> on|off` list and switch the server's listeners (plans/archive/Runtime-Config.md §3.6), and with `--service` the
//! services carried on one (§3.8): the way back to a server with no listener open, since the socket needs none.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};

use moqui_lib::error::Error;
use rustix::fs::{Mode, OFlags};
use serde_json::{json, Value};
use zeroize::{Zeroize as _, Zeroizing};

/// The operator socket the socket unit (`systemd/moqui-operator.socket`) and a container's entrypoint make, in a
/// directory of root's.
pub const UNIT_SOCKET: &str = "/run/moqui-operator/moqui.sock";

/// Clear every text in `value`: a request or an answer that carried a passphrase or shares.
pub fn scrub(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => {
            for item in items {
                scrub(item);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                scrub(item);
            }
        }
        _ => {}
    }
}

/// `moqui operator <command>`.
///
/// # Errors
///
/// A usage error, no server on the socket, or a refused command.
pub fn dispatch(args: &[String]) -> Result<(), Error> {
    if let [command, path, rest @ ..] = args {
        if command == "bind" {
            return bind_and_exec(path, rest);
        }
    }
    // it reads passphrases and shares, and with no server holds the root key
    moqui_core::seal::memory::harden_process();
    let mut socket: Option<PathBuf> = None;
    let mut on_files = false;
    let mut rest = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "--socket" {
            socket = Some(
                words
                    .next()
                    .ok_or_else(|| crate::usage::command_usage("operator"))?
                    .into(),
            );
        } else if let Some(path) = arg.strip_prefix("--socket=") {
            socket = Some(path.into());
        } else if arg == "--files" {
            on_files = true;
        } else {
            rest.push(arg.as_str());
        }
    }
    if rest.is_empty() {
        return Err(crate::usage::command_usage("operator"));
    }
    let to = Transport::choose(socket, on_files)?;
    match rest.as_slice() {
        ["status"] => {
            let answer = to.call(json!({"command": "status"}))?;
            print_status(&answer["status"]);
            Ok(())
        }
        ["seal"] => {
            let answer = to.call(json!({"command": "seal"}))?;
            println!("Sealed: the root key is dropped from memory and the listeners close.");
            print_status(&answer["status"]);
            Ok(())
        }
        ["init", options @ ..] => init(&to, options),
        ["unseal", options @ ..] => unseal(&to, options),
        ["rekey", "--method", method, options @ ..] => {
            let by_recovery = match options {
                [] => false,
                ["--recovery"] => true,
                _ => return Err(crate::usage::command_usage("operator")),
            };
            let mut request = json!({"command": "rekey", "method": method});
            // authorized by the current seal: the dev seal has no secret; a passphrase seal's passphrase, unless
            // --recovery; else the recovery shares
            let status = to.call(json!({"command": "status"}))?;
            match status["status"]["method"].as_str().unwrap_or("") {
                "dev" => request["auth"] = json!("dev"),
                "passphrase" if !by_recovery => {
                    request["auth"] = json!("passphrase");
                    request["current_passphrase"] = Value::String(read_secret("Current passphrase: ")?.to_string());
                }
                _ => {
                    request["auth"] = json!("shares");
                    with_recovery_shares(&to, &mut request)?;
                }
            }
            if *method == "passphrase" {
                request["passphrase"] = Value::String(new_passphrase()?.to_string());
            }
            let mut answer = to.call(request)?;
            print_shares(&answer);
            print_status(&answer["status"]);
            scrub(&mut answer);
            if let Some(warning) = answer["warning"].as_str() {
                println!("Warning: {warning}");
            }
            if status["status"]["method"] == "dev" {
                println!("{OFF_DEV}");
                println!("{NEW_ROOT}");
            } else {
                println!("Export the recovery bundle again: moqui operator export-seal <file>");
            }
            Ok(())
        }
        ["rotate-root", options @ ..] => {
            let force = options.contains(&"--force");
            if options.iter().any(|option| *option != "--force") {
                return Err(crate::usage::command_usage("operator"));
            }
            let mut request = json!({"command": "rotate-root", "force": force});
            let status = to.call(json!({"command": "status"}))?;
            if status["status"]["method"] == "passphrase" {
                request["passphrase"] = Value::String(read_secret("Passphrase: ")?.to_string());
            }
            with_recovery_shares(&to, &mut request)?;
            let mut answer = to.call(request)?;
            print_shares(&answer);
            print_status(&answer["status"]);
            scrub(&mut answer);
            if let Some(warning) = answer["warning"].as_str() {
                println!("Warning: {warning}");
            }
            println!("{NEW_ROOT}");
            Ok(())
        }
        ["secret", "put", name, options @ ..] => {
            // before the value is asked for
            moqui_core::seal::secrets::given_name(name).map_err(|err| Error::new(err.message()))?;
            to.needs_server("secret-put")?;
            let force = options.contains(&"--force");
            let options: Vec<&str> = options.iter().copied().filter(|option| *option != "--force").collect();
            let value = match options.as_slice() {
                ["--file", path] => Zeroizing::new(
                    std::fs::read_to_string(path)
                        .map_err(|err| Error::new(format!("could not read {path}")).with_source(err))?,
                ),
                [] => secret_value()?,
                _ => return Err(crate::usage::command_usage("operator")),
            };
            let request = json!({"command": "secret-put", "name": name, "value": value.as_str(), "force": force});
            let answer = to.call(request)?;
            println!(
                "Kept the secret {} (its value is never shown).",
                answer["name"].as_str().unwrap_or(name)
            );
            if let Some(warning) = answer["warning"].as_str() {
                println!("Warning: {warning}");
            }
            Ok(())
        }
        ["secret", "list"] => {
            let answer = to.call(json!({"command": "secret-list"}))?;
            for listed in answer["secrets"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  generation {}",
                    listed["name"].as_str().unwrap_or_default(),
                    listed["kind"].as_str().unwrap_or_default(),
                    listed["generation"]
                );
                if listed["missing"] == Value::Bool(true) {
                    println!(
                        "    missing: seal.json names this generation, and the database has no row of it. Put it again, or \
                         restore the database from a backup"
                    );
                }
                if let Some(recorded) = listed["recorded"].as_u64() {
                    println!(
                        "    not used: seal.json names generation {recorded}. Put it again, or after a restored backup take \
                         this one with `moqui operator secret accept`"
                    );
                }
            }
            Ok(())
        }
        ["secret", "accept", name, options @ ..] => {
            let yes = match options {
                [] => false,
                ["--yes"] => true,
                _ => return Err(crate::usage::command_usage("operator")),
            };
            // on the files, this asks what the answer below asks while it has their database open
            let mut answer = to.call(json!({"command": "secret-accept", "name": name, "yes": yes}))?;
            if answer["waiting"].is_array() {
                let waiting = answer["waiting"].take();
                answer = if accept_agreed(&waiting, yes) {
                    to.call(json!({"command": "secret-accept", "name": name, "listed": waiting}))?
                } else {
                    json!({"declined": true})
                };
            }
            if answer["declined"] == Value::Bool(true) {
                return Err(Error::new(
                    "nothing was taken: the stored secrets listed are not used until one is put again or accepted",
                ));
            }
            let names =
                |field: &str| -> Vec<String> { answer[field].as_array().into_iter().flatten().map(text_of).collect() };
            let (accepted, failed) = (names("accepted"), names("failed"));
            for name in &accepted {
                println!("In use as the database holds it: {name}");
            }
            for failure in &failed {
                eprintln!("Not taken: {failure}");
            }
            if let Some(warning) = answer["warning"].as_str() {
                println!("Warning: {warning}");
            }
            if !failed.is_empty() {
                return Err(Error::new("some stored secrets were not taken"));
            }
            if accepted.is_empty() {
                println!("No stored secret of the database waits to be taken.");
            }
            Ok(())
        }
        ["secret", "rm", name] => {
            let answer = to.call(json!({"command": "secret-rm", "name": name}))?;
            if answer["removed"] == Value::Bool(true) {
                println!("Removed the secret {name}.");
            } else {
                println!("There is no secret {name}.");
            }
            if let Some(warning) = answer["warning"].as_str() {
                println!("Warning: {warning}");
            }
            Ok(())
        }
        ["rotate", purpose, options @ ..] => {
            let emergency = options.contains(&"--emergency");
            let force = options.contains(&"--force");
            if options
                .iter()
                .any(|option| *option != "--emergency" && *option != "--force")
            {
                return Err(crate::usage::command_usage("operator"));
            }
            let answer =
                to.call(json!({"command": "rotate", "name": purpose, "emergency": emergency, "force": force}))?;
            for rotated in answer["rotated"].as_array().into_iter().flatten() {
                let previous: Vec<&str> = rotated["previous"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                if rotated["pending"] == Value::Bool(true) {
                    let waiting: Vec<&str> = rotated["waitingFor"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect();
                    println!(
                        "{}: {} is pending until every live member loaded it (waiting for {}); their heartbeats make \
                         it active",
                        rotated["purpose"].as_str().unwrap_or_default(),
                        rotated["keyId"].as_str().unwrap_or_default(),
                        waiting.join(", ")
                    );
                    continue;
                }
                println!(
                    "{}: {} is active{}{}",
                    rotated["purpose"].as_str().unwrap_or_default(),
                    rotated["keyId"].as_str().unwrap_or_default(),
                    if previous.is_empty() {
                        String::new()
                    } else {
                        format!("; before it: {}", previous.join(", "))
                    },
                    if rotated["rewrapStarted"] == Value::Bool(true) {
                        "; the rewrap started"
                    } else {
                        ""
                    }
                );
            }
            let failed: Vec<&str> = answer["failed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            for failure in &failed {
                eprintln!("Not rotated: {failure}");
            }
            if let Some(ended) = answer["sessionsEnded"].as_u64() {
                println!("Sessions ended: {ended}");
            }
            let not_ended = sessions_not_ended(&answer);
            if let Some(left) = &not_ended {
                eprintln!("{left}");
            }
            let external: Vec<&str> = answer["external"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !external.is_empty() {
                println!("Change these credentials at their providers, then here (moqui operator secret put):");
                for name in external {
                    println!("  {name}");
                }
            }
            if !failed.is_empty() {
                Err(Error::new("some purposes were not rotated"))
            } else if not_ended.is_some() {
                Err(Error::new("not every session was ended"))
            } else {
                Ok(())
            }
        }
        ["ssh-host-key", action] => {
            let answer = to.call(json!({"command": "ssh-host-key", "name": action}))?;
            for (label, field) in [("Host key", "current"), ("Next host key", "next")] {
                match answer[field].as_str() {
                    Some(fingerprint) => println!("{label}: {fingerprint}"),
                    None if *action == "status" && field == "next" => println!("{label}: none"),
                    None => {}
                }
            }
            if *action == "next" {
                println!("Add it to the clients' known_hosts, then switch with `moqui operator ssh-host-key switch`.");
            } else if *action == "switch" {
                println!("The SSH listener takes it at its next bind: `moqui operator listener ssh off`, then `on`.");
            }
            Ok(())
        }
        ["retire", key_id] => {
            to.call(json!({"command": "retire", "name": key_id}))?;
            println!("Destroyed: {key_id}. Backups from before still hold it.");
            Ok(())
        }
        ["keyring-reset", purpose, options @ ..] => {
            let accept = options.contains(&"--accept");
            if options.iter().any(|option| *option != "--accept") {
                return Err(crate::usage::command_usage("operator"));
            }
            let answer = to.call(json!({"command": "keyring-reset", "name": purpose, "force": accept}))?;
            let made = answer["keyId"].as_str().unwrap_or_default();
            if made.is_empty() {
                println!("No key of the keyring was lost: the database is this seal's from now on.");
            } else {
                println!(
                    "Made the keyring's key {made}; values written under the lost keys stay unreadable. No key row was \
                     replaced: the seal they are of, restored from its recovery bundle, still reads them."
                );
            }
            let unopened: Vec<&str> = answer["unopened"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !unopened.is_empty() {
                println!(
                    "These stored secrets are the lost seal's too: {}. The cluster's certificate is made again by itself. \
                     Once the server serves, put each other one again (`moqui operator secret put NAME`), or remove one \
                     that the server makes itself (`moqui operator secret rm NAME`).",
                    unopened.join(", ")
                );
            }
            Ok(())
        }
        ["factor-recovery"] => {
            let answer = to.call(json!({"command": "factor-recovery"}))?;
            for line in recovery_lines(&answer["recoveries"]) {
                println!("{line}");
            }
            Ok(())
        }
        ["factor-recovery", "approve", id] => {
            to.call(json!({"command": "factor-recovery", "name": id}))?;
            println!("Approved: the administrator who asked for it can show its code now.");
            Ok(())
        }
        ["factor-recovery", "start", username, "--verified", method, "--note", note] => {
            let request =
                json!({"command": "factor-recovery-start", "name": username, "method": method, "reason": note});
            let mut answer = to.call(request)?;
            println!(
                "Recovery code for {}: {}",
                text_of(&answer["username"]),
                text_of(&answer["code"])
            );
            println!(
                "Shown this once, good until {}. Hand it over in the conversation in which you verified the person: \
                 they sign in with their password, choose that they lost their second factor and enter it.",
                text_of(&answer["expires"])
            );
            if answer["told"] != Value::Bool(true) {
                eprintln!("Warning: the server cannot mail the account's owner about it: tell them yourself.");
            }
            scrub(&mut answer);
            Ok(())
        }
        ["surface"] => {
            let answer = to.call(json!({"command": "surface"}))?;
            for line in surface_lines(&answer["surface"]) {
                println!("{line}");
            }
            Ok(())
        }
        ["listeners"] => {
            let answer = to.call(json!({"command": "listeners"}))?;
            for line in listener_lines(&answer["listeners"]) {
                println!("{line}");
            }
            Ok(())
        }
        ["listener", name, state, options @ ..] => {
            let answer = to.call(listener_request(name, state, options)?)?;
            for line in answer_lines(&answer["answer"]) {
                println!("{line}");
            }
            Ok(())
        }
        ["git-lfs", action, options @ ..] => {
            let answer = to.call(git_lfs_request(action, options)?)?;
            let (lines, failed) = git_lfs_lines(&answer);
            for line in lines {
                println!("{line}");
            }
            if failed.is_empty() {
                Ok(())
            } else {
                Err(Error::new(format!("Not all is well, or done: {}", failed.join(", "))))
            }
        }
        ["end-links", options @ ..] => {
            let answer = to.call(end_links_request(options)?)?;
            let (lines, failed) = end_links_lines(&answer);
            for line in lines {
                println!("{line}");
            }
            if failed.is_empty() {
                Ok(())
            } else {
                Err(Error::new(format!(
                    "Not done, or not all of it: {}. The log names each; run it again for these once the cause is gone.",
                    failed.join(", ")
                )))
            }
        }
        ["recovery-shares"] => {
            to.needs_server("recovery-shares")?;
            let mut request = json!({"command": "recovery-shares"});
            let status = to.call(json!({"command": "status"}))?;
            match status["status"]["method"].as_str().unwrap_or("") {
                "passphrase" => {
                    request["current_passphrase"] = Value::String(read_secret("Current passphrase: ")?.to_string());
                }
                "shamir" => {
                    println!("Enter the shares that unseal this server, an empty line after the last.");
                    let mut shares = Vec::new();
                    while let Some(share) = secret_line(&format!("Share {}: ", shares.len() + 1))? {
                        shares.push(Value::String(share.to_string()));
                    }
                    if shares.is_empty() {
                        return Err(Error::new(NOTHING_ENTERED));
                    }
                    request["shares"] = Value::Array(shares);
                }
                _ => {}
            }
            let mut answer = to.call(request)?;
            print_shares(&answer);
            let keep = json!({"command": "recovery-shares-keep", "name": answer["keep"]});
            scrub(&mut answer);
            if !agreed(
                "They replace the shares from before only now: with a yes these open the seal, and the old ones do not. \
                 Are all of them written down",
            ) {
                return Err(Error::new(
                    "not kept: the recovery shares from before still open the seal, and the ones shown here open \
                     nothing: throw them away",
                ));
            }
            to.ask(keep).map_err(|failed| match failed {
                Failed::Refused(err) => err,
                Failed::Unanswered(err) => Error::new(format!("{SHARES_UNKNOWN} ({err})")),
            })?;
            println!("{NEW_SHARES}");
            Ok(())
        }
        ["export-seal", path] => {
            let answer = to.call(json!({"command": "export-seal"}))?;
            write_private(Path::new(path), answer["bundle"].as_str().unwrap_or_default())?;
            println!("Wrote the recovery bundle to {path}: keep it with the offline backups, apart from the shares.");
            if let Some(warning) = answer["warning"].as_str() {
                eprintln!("Warning: {warning}");
            }
            Ok(())
        }
        _ => Err(crate::usage::command_usage("operator")),
    }
}

/// The request of `listener <name> on|off [options]`: `--now`, `--port N`, `--host H`, `--access open|login|key`,
/// `--service NAME` (a service carried on the listener, switched in its place), `--service-value V` (what turns it on),
/// `--reason TEXT`, `--confirm-public-http`, `--confirm-dependents` and `--no-persist`. A blank `--service` is refused
/// here (and by the server), since a blank service reads as none and would switch the whole listener. The server
/// refuses what does not go together (a port, address, access or `--now` with a service, an off without a reason).
fn listener_request(name: &str, state: &str, options: &[&str]) -> Result<Value, Error> {
    let usage = || crate::usage::command_usage("operator");
    let enabled = match state {
        "on" => true,
        "off" => false,
        _ => return Err(usage()),
    };
    let mut request = json!({"command": "listener", "name": name, "enabled": enabled});
    let mut words = options.iter();
    while let Some(option) = words.next() {
        let field = match *option {
            "--now" => {
                request["now"] = Value::Bool(true);
                continue;
            }
            "--confirm-public-http" => {
                request["confirm_public_http"] = Value::Bool(true);
                continue;
            }
            "--confirm-dependents" => {
                request["confirm_dependents"] = Value::Bool(true);
                continue;
            }
            "--no-persist" => {
                request["persist"] = Value::Bool(false);
                continue;
            }
            "--port" => "port",
            "--host" => "host",
            "--access" => "access",
            "--service" => "service",
            "--service-value" => "service_value",
            "--reason" => "reason",
            _ => return Err(usage()),
        };
        let given = words.next().ok_or_else(usage)?;
        if field == "service" && given.trim().is_empty() {
            return Err(Error::new("name the service: --service NAME"));
        }
        request[field] = Value::String((*given).to_string());
    }
    Ok(request)
}

/// What `end-links` ends with no option, by the kinds of `revoke#AllAccess`: what was handed out and is no program's or
/// device's key.
const LINK_KINDS: &[&str] = &[
    "sessions",
    "passDelegations",
    "shareLinks",
    "callLinks",
    "factorRecoveries",
    "issuedAccess",
    "portalLinks",
    "otherLinks",
    "mcpTokens",
];

/// What each option of `end-links` adds.
const ADDED_KINDS: &[(&str, &[&str])] = &[
    ("--keys", &["loginKeys", "sshKeys", "ingestKeys", "ciTokens"]),
    ("--apps", &["appPasswords", "fastTokens"]),
    ("--phones", &["sipDevices", "meshRadios", "deviceCredentials"]),
    ("--agents", &["agents"]),
    ("--jobs", &["jobs"]),
];

/// The kinds as a person reads them.
const KIND_NAMES: &[(&str, &str)] = &[
    ("sessions", "Sessions"),
    ("passDelegations", "Sign-ins on PASS sites"),
    ("shareLinks", "File share links and chat invitations"),
    ("callLinks", "Call links and guests"),
    ("factorRecoveries", "Replacements of a lost second factor"),
    ("issuedAccess", "Mailed passwords, codes and invitations"),
    ("portalLinks", "Links to one record (orders, invoices, quotes, cases)"),
    (
        "otherLinks",
        "Location links, published calendars, request forms, forum replies",
    ),
    ("mcpTokens", "Turn tokens and update addresses of outside agents"),
    ("loginKeys", "Login and device keys, and MCP grants"),
    ("sshKeys", "SSH keys"),
    ("ingestKeys", "Monitor ingest keys"),
    ("ciTokens", "CI runner and deployment tokens"),
    ("appPasswords", "App passwords"),
    ("fastTokens", "Fast sign-in tokens"),
    ("sipDevices", "Phones"),
    ("meshRadios", "Mesh radios"),
    ("deviceCredentials", "Shared devices"),
    ("agents", "Agent triggers and runs"),
    ("jobs", "Service jobs (paused)"),
];

/// What `end-links` leaves as it was whatever its options, printed after it and after the kinds not asked for.
const LEFT_AS_IT_WAS: &[&str] = &[
    "passwords, second factors and voicemail PINs",
    "the keys of outside services kept here: change them at their providers",
    "secrets shared with other systems, in both directions: message remotes, bridges, webhooks, PASS clients",
    "the members of a vault, machine access to one, and what a device keeps of an open vault (24 hours at most)",
    "the links of edge nodes, managed instances and cluster members",
    "ticket codes and kiosk badges",
    "unsubscribe links and mail preferences in mail that was sent",
    "addresses that are signed and not kept: they end by themselves within hours, or with `moqui operator rotate`",
    "accounts and access closed after the backup was made: they are open again and are closed by hand",
];

/// What an emergency rotation says of the sessions it did not end, `None` when it ended them all or was to end none.
fn sessions_not_ended(answer: &Value) -> Option<String> {
    let what = if answer["sessionsNotEnded"] == Value::Bool(true) {
        "The sessions were not all ended".to_string()
    } else {
        let accounts = answer["accountsNotEnded"].as_u64().filter(|count| *count > 0)?;
        format!("The sessions of {accounts} account(s) were not all ended")
    };
    Some(format!(
        "{what}: see the log, then end them with `moqui operator end-links --reason TEXT`, which also ends every link, \
         invitation and code that was handed out"
    ))
}

/// The request of `end-links [--keys] [--apps] [--phones] [--agents] [--jobs] [--dry-run] --reason TEXT`.
fn end_links_request(options: &[&str]) -> Result<Value, Error> {
    let usage = || crate::usage::command_usage("operator");
    let mut kinds = LINK_KINDS.to_vec();
    let mut reason = "";
    let mut dry_run = false;
    let mut words = options.iter();
    while let Some(option) = words.next() {
        if *option == "--dry-run" {
            dry_run = true;
        } else if *option == "--reason" {
            reason = words.next().ok_or_else(usage)?.trim();
        } else {
            let (_, added) = ADDED_KINDS.iter().find(|(name, _)| name == option).ok_or_else(usage)?;
            kinds.extend(
                added
                    .iter()
                    .filter(|kind| !kinds.contains(kind))
                    .copied()
                    .collect::<Vec<_>>(),
            );
        }
    }
    if reason.is_empty() {
        return Err(Error::new(
            "give the reason, which is kept with the change: --reason TEXT",
        ));
    }
    Ok(json!({"command": "end-links", "kinds": kinds, "dry_run": dry_run, "reason": reason}))
}

/// The request of `git-lfs check [ID] [--sizes]` and `git-lfs move [ID] [--dry-run]`.
pub(super) fn git_lfs_request(action: &str, options: &[&str]) -> Result<Value, Error> {
    let usage = || crate::usage::command_usage("operator");
    if !matches!(action, "check" | "move") {
        return Err(usage());
    }
    let (mut repository, mut dry_run, mut sizes) = ("", false, false);
    for option in options {
        match *option {
            "--dry-run" if action == "move" => dry_run = true,
            "--sizes" if action == "check" => sizes = true,
            id if !id.starts_with('-') && repository.is_empty() => repository = id,
            _ => return Err(usage()),
        }
    }
    Ok(json!({"command": "git-lfs", "action": action, "repository": repository, "dry_run": dry_run, "sizes": sizes}))
}

/// The answer of `git-lfs` as it is printed, a repository after the other with what a check or a move found; and the
/// repositories with something missing, damaged or not done.
pub(super) fn git_lfs_lines(answer: &Value) -> (Vec<String>, Vec<String>) {
    let (mut lines, mut failed) = (Vec::new(), Vec::new());
    let moved = answer["moved"] == Value::Bool(true);
    let bytes = |value: &Value| match value.as_u64().unwrap_or(0) {
        size if size < 1000 => format!("{size} bytes"),
        size => {
            // the units of a disk's label, one digit after the point
            let (mut tenths, mut unit) = (size / 100, 0);
            while tenths >= 10_000 && unit < 3 {
                (tenths, unit) = (tenths / 1000, unit + 1);
            }
            format!("{}.{} {}", tenths / 10, tenths % 10, ["KB", "MB", "GB", "TB"][unit])
        }
    };
    for result in answer["results"].as_array().into_iter().flatten() {
        let id = text_of(&result["repositoryId"]);
        if !result["error"].is_null() {
            lines.push(format!("{id}: {}", text_of(&result["error"])));
            failed.push(id);
            continue;
        }
        let (what, done) = match (moved, answer["dryRun"] == Value::Bool(true)) {
            (false, _) => ("checked", "checked"),
            (true, false) => ("moved", "moved to the disk"),
            (true, true) => ("moved", "to move to the disk"),
        };
        let count = |name: &str| result[format!("{name}Count")].as_u64().unwrap_or(0);
        lines.push(format!(
            "{id}: {} large files {done}, {}",
            count(what),
            bytes(&result[format!("{what}Bytes")])
        ));
        let mut bad = !result["stopped"].is_null() && !moved;
        for (name, text, wrong) in [
            ("missing", "missing", true),
            ("damaged", "damaged", true),
            ("unreadable", "not read, see the log", true),
            ("failed", "not moved, see the log", true),
            (
                "notRecorded",
                "named by a file, and never uploaded here or lost (git lfs push --all brings them)",
                false,
            ),
            ("notNeeded", "not needed, removed by the next gc#GitRepositories", false),
            (
                "inDatabase",
                "still in the database (moqui operator git-lfs move)",
                false,
            ),
        ] {
            if count(name) == 0 {
                continue;
            }
            bad |= wrong;
            let size = if name == "notRecorded" {
                String::new()
            } else {
                format!(", {}", bytes(&result[format!("{name}Bytes")]))
            };
            lines.push(format!("  {text}: {}{size}", count(name)));
            if name != "inDatabase" {
                let oids = result[format!("{name}OidList")].as_array();
                lines.extend(oids.into_iter().flatten().map(|oid| format!("    {}", text_of(oid))));
            }
        }
        if !result["stopped"].is_null() {
            lines.push(format!("  not all: {}", text_of(&result["stopped"])));
        }
        if bad {
            failed.push(id);
        }
    }
    if lines.is_empty() {
        lines.push("No git repository to look at".to_string());
    }
    lines.push(
        "A backup of the database holds no file of a repository on disk: back up runtime/git (and git-server \
         repository-roots) after the database, each time."
            .to_string(),
    );
    (lines, failed)
}

/// The answer of `end-links` as it is printed: a line for each kind with how many ended (or would), the jobs that were
/// paused, and what stays, the kinds of the options that were not given first; and the kinds that failed, or a part of
/// them, as a person reads them.
fn end_links_lines(answer: &Value) -> (Vec<String>, Vec<String>) {
    let dry_run = answer["dryRun"] == Value::Bool(true);
    let ended = &answer["ended"];
    let named = |kind: &str| {
        KIND_NAMES
            .iter()
            .find(|(name, _)| *name == kind)
            .map_or_else(|| kind.to_string(), |(_, text)| (*text).to_string())
    };
    let texts = |list: &Value| -> Vec<String> { list.as_array().into_iter().flatten().map(text_of).collect() };
    let failed = texts(&ended["failedKinds"]);
    let mut lines = vec![if dry_run {
        "Would end (no record was changed):".to_string()
    } else {
        "Ended:".to_string()
    }];
    let counts = ended["revokedCounts"].as_object();
    for (kind, _) in KIND_NAMES {
        if let Some(count) = counts.and_then(|counts| counts.get(*kind)) {
            let part = if failed.iter().any(|name| name == kind) {
                " (not all)"
            } else {
                ""
            };
            lines.push(format!("  {}: {}{part}", named(kind), text_of(count)));
        }
    }
    let paused = texts(&ended["pausedJobNames"]);
    if !paused.is_empty() {
        lines.push(format!("Paused jobs, to resume after: {}", paused.join(", ")));
    }
    lines.push("Not ended by this command:".to_string());
    // a kind that was asked for has a count or is named as failed
    for (option, kinds) in ADDED_KINDS {
        let left: Vec<String> = kinds
            .iter()
            .filter(|kind| counts.is_none_or(|counts| !counts.contains_key(**kind)))
            .filter(|kind| !failed.iter().any(|name| name == *kind))
            .map(|kind| named(kind).trim_end_matches(" (paused)").to_string())
            .collect();
        if !left.is_empty() {
            lines.push(format!("  not asked for, add {option}: {}", left.join("; ")));
        }
    }
    lines.extend(LEFT_AS_IT_WAS.iter().map(|text| format!("  {text}")));
    if !dry_run {
        lines.push("A copy of the database made before this still holds what it ended here.".to_string());
    }
    (lines, failed.iter().map(|kind| named(kind)).collect())
}

/// The text of `value`, or empty for none, with any control character shown as `?`: a row's cause or error carries
/// text people gave, which must not drive the operator's terminal.
fn text_of(value: &Value) -> String {
    let text = match value {
        Value::Null => return String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// The recoveries `moqui operator factor-recovery` prints: a line each with its id, whose it is and who asked, then how the
/// person was verified, and who approves it.
fn recovery_lines(rows: &Value) -> Vec<String> {
    let rows = rows.as_array().map_or(&[][..], Vec::as_slice);
    if rows.is_empty() {
        return vec!["No recovery waits for an approval".to_string()];
    }
    let mut lines = Vec::new();
    for row in rows {
        let field = |name: &str| text_of(&row[name]);
        lines.push(format!(
            "{}: {}, asked for by {}",
            field("factorRecoveryId"),
            field("username"),
            field("requestedBy")
        ));
        lines.push(format!("    verified: {}: {}", field("verified"), field("note")));
        let approvers: Vec<String> = row["approvers"].as_array().into_iter().flatten().map(text_of).collect();
        lines.push(if approvers.is_empty() {
            "    no second administrator can approve it: factor-recovery approve ID does".to_string()
        } else {
            format!(
                "    a second administrator approves it in Admin: {}",
                approvers.join(", ")
            )
        });
    }
    lines
}

/// The listeners as `moqui operator listeners` prints them: a line each with its name, state and address, then what
/// else its row says (detail, since, cause, connections, what waits for a restart, the last error), indented, then each
/// service carried on it (its `subServiceList`) with whether it is on, and why not where its own switch is on.
fn listener_lines(rows: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for row in rows.as_array().into_iter().flatten() {
        lines.push(
            format!(
                "{:<12} {:<12} {}",
                text_of(&row["name"]),
                text_of(&row["state"]),
                text_of(&row["address"])
            )
            .trim_end()
            .to_string(),
        );
        for (label, field) in [
            ("", "detail"),
            ("since ", "since"),
            ("by ", "cause"),
            ("connections ", "connections"),
            ("waits for a restart: ", "pending"),
            ("last error: ", "lastError"),
        ] {
            let text = text_of(&row[field]);
            if !text.is_empty() {
                lines.push(format!("    {label}{text}"));
            }
        }
        for service in row["subServiceList"].as_array().into_iter().flatten() {
            lines.push(service_line(service));
        }
    }
    lines
}

/// The role report as `moqui operator surface` prints it (plans/archive/Sealed-Secrets.md §3.9 item 6): the build's package
/// and features and what it leaves out, the listeners as `listeners` prints them, the integrations, the key files on
/// disk, the secrets `runtime/.env` sets (names only) and the accounts in privileged groups, each section saying
/// "none" when empty, then any part that could not be read.
fn surface_lines(report: &Value) -> Vec<String> {
    let names = |field: &str| -> Vec<String> {
        report[field]
            .as_array()
            .into_iter()
            .flatten()
            .map(text_of)
            .filter(|name| !name.is_empty())
            .collect()
    };
    let joined = |items: Vec<String>| {
        if items.is_empty() {
            "none".to_string()
        } else {
            items.join(", ")
        }
    };
    let mut lines = vec![
        format!("Build: {}", text_of(&report["package"])),
        format!("Features: {}", joined(names("features"))),
        format!("Not built: {}", joined(names("notBuilt"))),
        String::new(),
        "Listeners:".to_string(),
    ];
    lines.extend(
        listener_lines(&report["listeners"])
            .into_iter()
            .map(|line| format!("  {line}")),
    );
    let mut section = |title: &str, rows: Vec<String>| {
        lines.push(String::new());
        lines.push(format!("{title}:"));
        if rows.is_empty() {
            lines.push("  none".to_string());
        }
        lines.extend(rows.into_iter().map(|row| format!("  {row}")));
    };
    let rows = |field: &str, line: &dyn Fn(&Value) -> String| -> Vec<String> {
        report[field].as_array().into_iter().flatten().map(line).collect()
    };
    section(
        "Integrations",
        rows("integrations", &|row| {
            format!(
                "{:<20} {:<8} {}",
                text_of(&row["name"]),
                text_of(&row["state"]),
                text_of(&row["detail"])
            )
            .trim_end()
            .to_string()
        }),
    );
    section(
        "Key files on disk (a secret belongs in the seal's store: moqui operator secret put)",
        rows("keyFiles", &|row| {
            format!("{}  {}", text_of(&row["path"]), text_of(&row["what"]))
        }),
    );
    section("Secrets set in runtime/.env (names only)", names("envSecrets"));
    section(
        "Accounts in privileged groups",
        rows("privilegedAccounts", &|row| {
            format!(
                "{:<20} {} ({})",
                text_of(&row["userGroupId"]),
                text_of(&row["username"]),
                text_of(&row["userId"])
            )
        }),
    );
    for error in names("errors") {
        lines.push(format!("Not read: {error}"));
    }
    lines
}

/// A service carried on a listener as `moqui operator listeners` prints it under its row: `service NAME on|off`, and
/// "(not in this build)" for one this server's host did not build, or "(off while SWITCH is off)" for one whose own
/// switch is on under a switch that is off (MCP under the LLM facade).
fn service_line(service: &Value) -> String {
    let state = if service["on"] == Value::Bool(true) {
        "on"
    } else {
        "off"
    };
    let why = if service["built"] == Value::Bool(false) {
        " (not in this build)".to_string()
    } else if service["switchOn"] == Value::Bool(true) && service["underOn"] == Value::Bool(false) {
        format!(" (off while {} is off)", text_of(&service["under"]))
    } else {
        String::new()
    };
    format!("    service {} {state}{why}", text_of(&service["name"]))
}

/// A listener change's answer as `moqui operator listener` prints it: its message, each setting kept and where, what
/// the pass did to each listener, and the notes.
fn answer_lines(answer: &Value) -> Vec<String> {
    let mut lines = vec![text_of(&answer["message"])];
    for setting in answer["settingList"].as_array().into_iter().flatten() {
        lines.push(format!(
            "  {} = {}: {}",
            text_of(&setting["selector"]),
            text_of(&setting["value"]),
            text_of(&setting["note"])
        ));
    }
    for outcome in answer["outcomeList"].as_array().into_iter().flatten() {
        let detail = text_of(&outcome["detail"]);
        let detail = if detail.is_empty() {
            String::new()
        } else {
            format!(": {detail}")
        };
        lines.push(format!(
            "  {} {}{detail}",
            text_of(&outcome["name"]),
            text_of(&outcome["action"])
        ));
    }
    for note in answer["noteList"].as_array().into_iter().flatten() {
        lines.push(format!("  {}", text_of(note)));
    }
    lines
}

/// Where a command goes: a server's operator socket, or the runtime's files in this process (`super::files`).
enum Transport {
    Socket(PathBuf),
    Files(super::files::Files),
}

impl Transport {
    /// `--socket PATH` names the socket. Otherwise the default socket ([`socket_path`]) when a server answers there,
    /// since that server holds the seal; else the files of the runtime in the working directory. `--files` asks for
    /// the files, and is refused when a server answers.
    fn choose(named: Option<PathBuf>, on_files: bool) -> Result<Self, Error> {
        if let Some(socket) = named {
            if on_files {
                return Err(Error::new("--files and --socket name different places: give one"));
            }
            return Ok(Self::Socket(socket));
        }
        let socket = socket_path();
        if super::files::answers(&socket) {
            if on_files {
                return Err(Error::new(format!(
                    "a server answers on {}: it holds this runtime's seal, so its files are not changed under it; \
                     drop --files to send the command there",
                    socket.display()
                )));
            }
            return Ok(Self::Socket(socket));
        }
        let files = super::files::Files::open()?;
        if !on_files {
            eprintln!(
                "No server answers on {}: working on {} itself.",
                socket.display(),
                files.seal_path().display()
            );
        }
        Ok(Self::Files(files))
    }

    /// Send `request` and read its answer: the answer when `ok`, else its error.
    fn call(&self, request: Value) -> Result<Value, Error> {
        self.ask(request).map_err(Failed::into_error)
    }

    /// [`Self::call`], with a request whose answer did not come told from one that was refused.
    fn ask(&self, mut request: Value) -> Result<Value, Failed> {
        match self {
            Self::Socket(socket) => {
                let answer = send(socket, &request);
                scrub(&mut request);
                answer
            }
            Self::Files(files) => files.call(request).map_err(Failed::Refused),
        }
    }

    /// Refuse `command` before anything is asked, when only a running server runs it and none answers.
    fn needs_server(&self, command: &str) -> Result<(), Error> {
        match self {
            Self::Socket(_) => Ok(()),
            Self::Files(files) => files.call(json!({"command": command})).map(drop),
        }
    }
}

/// The socket a client reaches with no `--socket`: [`UNIT_SOCKET`], always for root; for another user, when it is
/// not there, `db/operator.sock` in the runtime (a development server that binds its own; no conf is read).
fn socket_path() -> PathBuf {
    let unit = Path::new(UNIT_SOCKET);
    if unit.exists() || rustix::process::geteuid().is_root() {
        return unit.to_path_buf();
    }
    let (runtime, _) = crate::runtime_framework_dirs();
    runtime.join("db").join("operator.sock")
}

/// `moqui operator bind <path> [--group NAME] -- <command> ...`, as root: make the operator socket at `path` (its
/// directory root's, mode 0755; the socket root's, mode 0660 with the group or 0600 with none), then run `command` in
/// this process with the socket open on it, named by `MOQUI_OPERATOR_FD` and this process's id: a container's
/// entrypoint runs it before `setpriv` drops to the server's user, which keeps the process and the descriptor.
fn bind_and_exec(path: &str, rest: &[String]) -> Result<(), Error> {
    let usage = || crate::usage::command_usage("operator");
    let (group, command) = match rest {
        [flag, name, dash, command @ ..] if flag == "--group" && dash == "--" => (Some(name.as_str()), command),
        [dash, command @ ..] if dash == "--" => (None, command),
        _ => return Err(usage()),
    };
    let [program, args @ ..] = command else {
        return Err(usage());
    };
    if !rustix::process::geteuid().is_root() {
        return Err(Error::new(
            "moqui operator bind runs as root, before the server drops to its own user",
        ));
    }
    let path = Path::new(path);
    let Some(dir) = path.parent().filter(|_| path.is_absolute()) else {
        return Err(Error::new("moqui operator bind takes an absolute path"));
    };
    let gid = match group {
        Some(name) => Some(resolve_group(name).ok_or_else(|| Error::new(format!("no group {name} on this host")))?),
        None => None,
    };
    let failed = |what: &str, err: std::io::Error| Error::new(format!("{what} {}", path.display())).with_source(err);
    std::fs::create_dir_all(dir).map_err(|err| failed("could not make the directory of", err))?;
    rustix::fs::chown(dir, Some(rustix::fs::Uid::ROOT), Some(rustix::fs::Gid::ROOT))
        .map_err(|err| failed("could not give root the directory of", err.into()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|err| failed("could not set the mode of the directory of", err))?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_socket() {
            return Err(Error::new(format!("{} is there and is not a socket", path.display())));
        }
        std::fs::remove_file(path).map_err(|err| failed("could not remove", err))?;
    }
    let listener = std::os::unix::net::UnixListener::bind(path).map_err(|err| failed("could not bind", err))?;
    rustix::fs::chown(path, Some(rustix::fs::Uid::ROOT), gid.map(rustix::fs::Gid::from_raw))
        .map_err(|err| failed("could not give root", err.into()))?;
    let mode = if gid.is_some() { 0o660 } else { 0o600 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|err| failed("could not set the mode of", err))?;
    // kept open across the exec, for the server to take
    rustix::io::fcntl_setfd(&listener, rustix::io::FdFlags::empty())
        .map_err(|err| failed("could not keep open", err.into()))?;
    let err = std::process::Command::new(program)
        .args(args)
        .env("MOQUI_OPERATOR_FD", listener.as_raw_fd().to_string())
        .env("MOQUI_OPERATOR_PID", std::process::id().to_string())
        .exec();
    Err(Error::new(format!("could not run {program}")).with_source(err))
}

/// A group's id: a number as given, else the name's line in `/etc/group`.
fn resolve_group(name: &str) -> Option<u32> {
    let name = name.trim();
    if let Ok(gid) = name.parse() {
        return Some(gid);
    }
    let groups = std::fs::read_to_string("/etc/group").ok()?;
    groups.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next() == Some(name))
            .then(|| fields.nth(1).and_then(|gid| gid.parse().ok()))
            .flatten()
    })
}

/// Why a request has no answer to go on with.
#[derive(Debug)]
enum Failed {
    /// Refused, or no server was there to take it: what it asks for was not done.
    Refused(Error),
    /// Sent, and the connection ended before an answer: it may have been done.
    Unanswered(Error),
}

impl Failed {
    fn into_error(self) -> Error {
        match self {
            Self::Refused(err) | Self::Unanswered(err) => err,
        }
    }
}

/// Send one request to the socket at `socket` and read its answer: the answer when `ok`, else its error. The request's
/// texts are cleared once sent.
///
/// # Errors
///
/// No server on the socket, a connection that ends early, or a refused command (its error text).
pub fn call(socket: &Path, mut request: Value) -> Result<Value, Error> {
    let answer = send(socket, &request);
    scrub(&mut request);
    answer.map_err(Failed::into_error)
}

fn send(socket: &Path, request: &Value) -> Result<Value, Failed> {
    let mut stream = std::os::unix::net::UnixStream::connect(socket).map_err(|err| {
        Failed::Refused(
            Error::new(format!(
                "no server answers on the operator socket {} (--socket names another)",
                socket.display()
            ))
            .with_source(err),
        )
    })?;
    let unanswered = |message: &str, err: std::io::Error| Failed::Unanswered(Error::new(message).with_source(err));
    let mut text = Zeroizing::new(request.to_string());
    text.push('\n');
    stream
        .write_all(text.as_bytes())
        .map_err(|err| unanswered("could not send to the operator socket", err))?;
    let mut line = Zeroizing::new(String::new());
    BufReader::new(&stream)
        .read_line(&mut line)
        .map_err(|err| unanswered("could not read the operator socket's answer", err))?;
    if line.is_empty() {
        return Err(Failed::Unanswered(Error::new(
            "the server ended the connection to its operator socket before it answered",
        )));
    }
    let answer: Value = serde_json::from_str(&line)
        .map_err(|err| Failed::Unanswered(Error::new(format!("the operator socket's answer is not JSON: {err}"))))?;
    if answer["ok"] == Value::Bool(true) {
        Ok(answer)
    } else {
        let refused = answer["error"].as_str().unwrap_or("refused");
        Err(Failed::Refused(Error::new(refused.to_string())))
    }
}

fn init(to: &Transport, options: &[&str]) -> Result<(), Error> {
    let mut request = json!({"command": "init"});
    let mut words = options.iter();
    while let Some(option) = words.next() {
        match *option {
            "--take-shares" => request["take_shares"] = Value::Bool(true),
            "--method" => {
                let method = words.next().ok_or_else(|| crate::usage::command_usage("operator"))?;
                request["method"] = Value::String((*method).to_string());
            }
            "--from" => {
                let path = words.next().ok_or_else(|| crate::usage::command_usage("operator"))?;
                let bundle = std::fs::read_to_string(path)
                    .map_err(|err| Error::new(format!("could not read the bundle {path}")).with_source(err))?;
                request["bundle"] = Value::String(bundle);
            }
            _ => return Err(crate::usage::command_usage("operator")),
        }
    }
    let making = request["take_shares"] != Value::Bool(true) && request["bundle"].is_null();
    let before = if making {
        to.call(json!({"command": "status"}))?["status"]["method"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    } else {
        String::new()
    };
    // over a seal other than the dev one, init makes nothing: said before a passphrase is asked for
    if making && !before.is_empty() && before != "dev" {
        return Err(Error::new(format!(
            "this runtime has a seal already (method {before}): `moqui operator rekey --method M` changes its method"
        )));
    }
    if request["method"] == "passphrase" {
        request["passphrase"] = Value::String(new_passphrase()?.to_string());
    }
    let mut answer = to.call(request)?;
    print_shares(&answer);
    print_status(&answer["status"]);
    if let Some(created) = answer["bundle_created"].as_str() {
        println!(
            "The bundle was made {created:?} for the database {:?}.",
            answer["bundle_database"].as_str().unwrap_or_default()
        );
    }
    if answer["other_database"] == Value::Bool(true) {
        println!(
            "Warning: this runtime's conf names another database. Check that it holds the rows of the bundle's: this \
             seal opens no other's."
        );
    }
    scrub(&mut answer);
    if before == "dev" {
        println!("{OFF_DEV}");
        println!("{NEW_ROOT}");
    }
    Ok(())
}

/// Said after a new root key: the database's rows move to its keys at once, or at the server's next start.
const NEW_ROOT: &str = "Export the recovery bundle now: moqui operator export-seal <file>. The bundle from before the \
                        new root key no longer opens this database (keep it for the backups made before), so until \
                        then seal.json is the only copy of its keys.";

/// Said after the rekey off the dev seal, whose file held what wraps the data keys.
const OFF_DEV: &str =
    "The production seal replaces the dev seal. The keyring's keys and the stored secrets predate it \
                       (the dev seal's file held what wraps them): once the server serves, `moqui operator rotate all \
                       --emergency` makes new keys (every session ends).";

fn unseal(to: &Transport, options: &[&str]) -> Result<(), Error> {
    to.needs_server("unseal")?;
    let recovery = match options {
        [] => false,
        ["--recovery"] => true,
        _ => return Err(crate::usage::command_usage("operator")),
    };
    let status = to.call(json!({"command": "status"}))?;
    let method = status["status"]["method"].as_str().unwrap_or_default().to_string();
    let request = if recovery {
        json!({"command": "unseal", "recovery": true, "share": read_secret("Recovery share: ")?.as_str()})
    } else if method == "passphrase" {
        json!({"command": "unseal", "passphrase": read_secret("Passphrase: ")?.as_str()})
    } else if method == "shamir" {
        json!({"command": "unseal", "share": read_secret("Share: ")?.as_str()})
    } else {
        json!({"command": "unseal"})
    };
    let answer = to.call(request)?;
    print_status(&answer["status"]);
    Ok(())
}

/// Read the threshold of recovery shares the server's seal asks for into `request["shares"]`.
fn with_recovery_shares(to: &Transport, request: &mut Value) -> Result<(), Error> {
    let status = to.call(json!({"command": "status"}))?;
    let threshold = status["status"]["recovery"][0].as_u64().unwrap_or(0);
    if threshold == 0 {
        return Err(Error::new("this seal has no recovery shares (the dev seal)"));
    }
    let mut shares = Vec::new();
    for number in 1..=threshold {
        shares.push(Value::String(
            read_secret(&format!("Recovery share {number} of {threshold}: "))?.to_string(),
        ));
    }
    request["shares"] = Value::Array(shares);
    Ok(())
}

/// Write `text` to `path`, readable by its owner only: a new file beside it, renamed over the one there, whose mode and
/// owner it does not take. A link, or anything there that is not a file, is refused.
fn write_private(path: &Path, text: &str) -> Result<(), Error> {
    if std::fs::symlink_metadata(path).is_ok_and(|there| !there.is_file()) {
        return Err(Error::new(format!(
            "{} is a link or no file: name the file itself, or a new one",
            path.display()
        )));
    }
    let failed = |err: std::io::Error| Error::new(format!("could not write {}", path.display())).with_source(err);
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    remove_left_exports(dir);
    // a directory of this user's alone, so nobody else changes what is renamed
    let beside = moqui_lib::private_fs::new_dir_in(dir, EXPORT_DIR).map_err(failed)?;
    let new = beside.join("new");
    let written = moqui_lib::private_fs::file_options()
        .write(true)
        .create_new(true)
        .open(&new)
        .and_then(|mut out| {
            out.write_all(text.as_bytes())?;
            out.write_all(b"\n")?;
            out.sync_all()
        })
        .and_then(|()| std::fs::rename(&new, path));
    let _ = std::fs::remove_dir_all(&beside);
    written.map_err(failed)
}

/// What the operator does once new recovery shares are kept.
const NEW_SHARES: &str = "\
Kept: these recovery shares open the seal from now on. The ones from before do not, but they still open each recovery
bundle made before, and the root key in it is the one in use: export the bundle again (moqui operator export-seal FILE)
and destroy the old ones. Where an old bundle may be in other hands with old shares, only a new root key ends them:
moqui operator rotate-root. A member of a cluster that was restored from another one's bundle has that one's shares: run
this on each member.";

/// What the operator does when the server's answer to the yes did not come.
const SHARES_UNKNOWN: &str = "\
the server did not say whether it kept the new recovery shares: they may open the seal now, or the ones from before may \
still. Keep both sets until you know which: `moqui operator unseal --recovery` with one of them, the next time the server \
is sealed, takes only shares that open it. Or run `moqui operator recovery-shares` again, and with its yes answered only \
the set it shows opens the seal";

/// Show the stored secrets that wait to be taken as the database holds them, and ask whether to (not with `yes`).
pub(super) fn accept_agreed(waiting: &Value, yes: bool) -> bool {
    let lines = waiting_lines(waiting);
    if lines.is_empty() {
        return true;
    }
    println!("{}", lines.join("\n"));
    yes || agreed("Use them as the database holds them")
}

/// What [`accept_agreed`] shows, a line each: nothing when none waits.
fn waiting_lines(waiting: &Value) -> Vec<String> {
    let waiting = waiting.as_array().map_or(&[][..], Vec::as_slice);
    if waiting.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["The database holds these stored secrets from before the ones seal.json names:".to_string()];
    for one in waiting {
        lines.push(format!(
            "  {}  generation {}{}, seal.json names {}{}",
            text_of(&one["name"]),
            one["held"],
            one["written"]
                .as_str()
                .map(|at| format!(" of {at}"))
                .unwrap_or_default(),
            one["recorded"],
            if one["removed"] == Value::Bool(true) {
                ": a removal, taken it is removed again"
            } else {
                ""
            }
        ));
    }
    lines.push(
        "Take them only after you restored this database from a backup. One that was changed since then because it had \
         leaked comes back as it was: change it again after this (moqui operator secret put NAME), at its provider too."
            .to_string(),
    );
    lines
}

/// Whether the operator answers `question` with a yes, at the terminal or by a line of standard input.
fn agreed(question: &str) -> bool {
    eprint!("{question}? (yes/no) ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("yes")
}

/// The name of the directories [`write_private`] writes in, before the `-` and their 16 hex characters.
const EXPORT_DIR: &str = ".moqui-export";

/// Remove from `dir` what an earlier export of this user's left when it was stopped: it may hold a whole bundle. One
/// that was made within the last minute may be an export that runs now, and stays; one that is not removed is named.
/// `dir` and what was left are opened, following no link, and all of it is removed relative to them, so a name that
/// somebody exchanges meanwhile leads nowhere else.
fn remove_left_exports(dir: &Path) {
    use rustix::fs::AtFlags;
    use std::os::unix::fs::MetadataExt as _;
    let open = |at: rustix::fd::BorrowedFd<'_>, name: &Path| {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        rustix::fs::openat(at, name, flags, Mode::empty())
    };
    // the directory a link names, and then that one and no other
    let Some(parent) = std::fs::canonicalize(dir)
        .ok()
        .and_then(|real| open(rustix::fs::CWD, &real).ok())
    else {
        return;
    };
    let me = rustix::process::geteuid().as_raw();
    for entry in rustix::fs::Dir::read_from(&parent).into_iter().flatten().flatten() {
        let Some(name) = entry.file_name().to_str().ok().filter(|name| {
            name.strip_prefix(EXPORT_DIR)
                .and_then(|rest| rest.strip_prefix('-'))
                .is_some_and(|suffix| suffix.len() == 16 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit()))
        }) else {
            continue;
        };
        let Ok(left) = open(parent.as_fd(), Path::new(name)).map(std::fs::File::from) else {
            continue;
        };
        let stopped = left.metadata().is_ok_and(|meta| {
            let old = |at: std::time::SystemTime| at.elapsed().is_ok_and(|age| age.as_secs() >= 60);
            meta.uid() == me && meta.modified().is_ok_and(old)
        });
        if !stopped {
            continue;
        }
        let path = dir.join(name);
        // the one file it can hold, and then the directory, which goes only when it is empty: never a tree
        let _ = rustix::fs::unlinkat(&left, "new", AtFlags::empty());
        match rustix::fs::unlinkat(&parent, name, AtFlags::REMOVEDIR) {
            Ok(()) => eprintln!("Removed {}, which an export that was stopped had left", path.display()),
            Err(err) => eprintln!(
                "An export that was stopped left {}, which could not be removed ({err}): remove it, as it may hold a \
                 recovery bundle",
                path.display()
            ),
        }
    }
}

/// Said when an empty line answers a question for a secret.
const NOTHING_ENTERED: &str = "nothing was entered";

/// A new passphrase, entered twice.
pub(crate) fn new_passphrase() -> Result<Zeroizing<String>, Error> {
    new_passphrase_once(&mut secret_line)?
        .ok_or_else(|| Error::new(NOTHING_ENTERED))?
        .map_err(Error::new)
}

/// One try at a new passphrase, entered twice, each line from `read` ([`secret_line`]): `None` for an empty line, and the
/// reason when what was entered is not taken. An error is the reader's own: asking again does not help it.
pub(crate) fn new_passphrase_once(read: &mut SecretReader<'_>) -> Result<Option<NewPassphrase>, Error> {
    let Some(first) = read("New passphrase: ")? else {
        return Ok(None);
    };
    if first.chars().count() < 12 {
        return Ok(Some(Err("a passphrase of at least 12 characters")));
    }
    let Some(again) = read("Again: ")? else {
        return Ok(None);
    };
    Ok(Some(if first == again {
        Ok(first)
    } else {
        Err("the two passphrases differ")
    }))
}

/// What reads one secret line after its prompt, as [`secret_line`] does.
pub(crate) type SecretReader<'a> = dyn FnMut(&str) -> Result<Option<Zeroizing<String>>, Error> + 'a;

/// The passphrase entered twice, or why it is not taken.
pub(crate) type NewPassphrase = Result<Zeroizing<String>, &'static str>;

/// One secret line that must hold something ([`secret_line`]).
pub(crate) fn read_secret(prompt: &str) -> Result<Zeroizing<String>, Error> {
    secret_line(prompt)?.ok_or_else(|| Error::new(NOTHING_ENTERED))
}

/// One secret line, `None` for an empty one: from the terminal with its echo off (an error where it stays on), else a line
/// of standard input.
pub(crate) fn secret_line(prompt: &str) -> Result<Option<Zeroizing<String>>, Error> {
    let quiet = crate::echo::echo_off()?;
    if quiet.is_some() {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
    }
    let mut line = Zeroizing::new(String::new());
    let read = std::io::stdin().lock().read_line(&mut line);
    drop(quiet);
    read.map_err(|err| Error::new("could not read the secret").with_source(err))?;
    let trimmed = Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_string());
    Ok((!trimmed.is_empty()).then_some(trimmed))
}

/// A secret's value: one line from the terminal with its echo off, else all of standard input (a PEM key piped in).
fn secret_value() -> Result<Zeroizing<String>, Error> {
    let stdin = std::io::stdin();
    if rustix::termios::isatty(&stdin) {
        return read_secret("Value: ");
    }
    let mut text = Zeroizing::new(String::new());
    std::io::Read::read_to_string(&mut stdin.lock(), &mut text)
        .map_err(|err| Error::new("could not read the value").with_source(err))?;
    if text.trim().is_empty() {
        return Err(Error::new(NOTHING_ENTERED));
    }
    Ok(text)
}

fn print_shares(answer: &Value) {
    for (field, title) in [
        ("method_shares", "Unseal shares of the shamir method"),
        ("recovery_shares", "Recovery shares"),
    ] {
        let Some(shares) = answer[field].as_array().filter(|shares| !shares.is_empty()) else {
            continue;
        };
        println!("{title} (shown once; give each to a different holder, and keep none on this server):");
        for share in shares {
            println!("  {}", share.as_str().unwrap_or_default());
        }
    }
}

fn print_status(status: &Value) {
    let text = |name: &str| status[name].as_str().unwrap_or_default().to_string();
    let state = text("state");
    let method = text("method");
    println!(
        "State: {state}{}",
        if method.is_empty() {
            " (no seal yet)".to_string()
        } else {
            format!(", method {method}")
        }
    );
    if state == "unsealing" {
        println!("Shares: {} of {} entered", status["entered"], status["needed"]);
    }
    if let Some(recovery) = status["recovery"].as_array() {
        println!(
            "Recovery: {} of {} shares",
            recovery.first().unwrap_or(&Value::Null),
            recovery.get(1).unwrap_or(&Value::Null)
        );
    }
    let reason = text("reason");
    if !reason.is_empty() {
        println!("Reason: {reason}");
    }
    if status["retry_after_ms"].as_u64().unwrap_or(0) > 0 {
        println!("Next attempt in {} ms", status["retry_after_ms"]);
    }
    if status["shares_waiting"] == Value::Bool(true) {
        println!("Recovery shares are held in memory: run `moqui operator init --take-shares`");
    }
    if status["ephemeral"] == Value::Bool(true) {
        println!("No seal: this process holds a root key in memory only");
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
