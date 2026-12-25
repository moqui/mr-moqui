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

//! `moqui vault` (plans/archive/Vault-Instances.md §3.5, §3.6; docs/security/Vaults.md): a vault client on the user's own
//! machine, against a server's vault services over REST. The crypto is the vault crate's own session ([`client`]),
//! the one the browser's worker runs, so the key passphrase, the personal key and every vault key stay in this
//! process. Each run signs in with the password and second factor ([`remote`]), keeps nothing of the sign-in, and
//! remembers each vault's highest accepted key version and member list ([`state`], decision (d)).
//!
//! - `key init`: make the personal key here; prints its recovery code and fingerprint.
//! - `key show`: this user's key fingerprint.
//! - `key check <username>`: compare a user's fingerprint, then store the check signed by this user's key.
//! - `list`: this user's vaults.
//! - `forget-seen <vaultId>`: forget what this client remembers of a vault, once its server was restored from a backup.
//! - `open <vaultId> [--item <id>]`: open a vault through its member-list chain and list its items, or print one.
//! - `recovery ...`: an organization recovery holder's steps, and turning recovery on ([`recovery`]).
//! - `export-open FILE [--item <id>]`: open an encrypted export file of Commons › Vault here, with its password.
//! - `leases [--vault <id>]`: the leases waiting for this user's approval and those they asked for, or a vault's.
//! - `approve <leaseId>`: show what the signed lease names, check the server's lease key once, and approve it here
//!   (§3.7): the item keys unwrapped under the lease's own names and sealed to it, signed by this user's key.
//! - `shares` and `seal-share <appInstanceId> --vault <id>`: a managed instance's recovery holder's steps (§4.5, [`managed`]).

pub(crate) mod client;
mod managed;
mod recovery;
mod remote;
mod state;

use std::io::Write as _;

use moqui_lib::error::Error;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use client::VaultClient;
use remote::{Login, Remote};
use state::State;

const USAGE: &str = "\
Usage: moqui vault --server URL --user USERNAME <command>

  key init                  Make your personal vault key here: a key passphrase (twice), then its recovery code
  key show                  Your personal key's fingerprint
  key check <username>      Compare a user's key fingerprint with them, then store your signed check
  list                      Your vaults
  open <vaultId> [--item ID]  Open a vault through its member list and list its items, or print one item
  codes <vaultId> [--watch] The one-time codes of the vault's items with a seed, made here; --watch shows them live
  recovery list             The organization's recovery keys, and the recoveries you can seal a share to
  recovery make --k K [--group G] <username>...
                            Make a recovery key split K of these holders (each key checked)
  recovery on <vaultId> [--key ID]
                            As a manager: turn recovery on for a vault (the recovery key's maker checked)
  recovery start <vaultId> <username> [--key ID]
                            As a holder: recover the vault to the member's new key (checked); waits for the shares
  recovery share <recoverySessionId>
                            As another holder: seal your share to a recovery
  recovery replace <vaultId> --key ID
                            As a manager: list a new recovery key in place of a used one (rotates the vault key)
  export-open FILE [--item ID]
                            Open an encrypted export file (Commons › Vault) here, with its password: no server
  remove <vaultId> <username>
                            As a manager: take a member out of a vault (rotates the vault key), and who left with them
  leave <vaultId>           Give up your access to a shared vault: its managers are told to remove you
  forget-seen <vaultId>     After the server was restored from a backup: forget what this client has seen of a vault
  leases [--vault ID]       Leases waiting for your approval and those you asked for, or one vault's leases
  approve <leaseId>         Show what a lease names and approve it here, with your personal key
  shares [--vault ID]       As a managed instance's recovery holder: check each share an instance delivered to you,
                            file it into your personal vault ID (else print it once), and confirm it
  seal-share <appInstanceId> --vault ID
                            As a recovery holder: seal the share you filed in vault ID to the key a sealed instance
                            made for this unseal, checked against the link key filed with it

Each run signs in with your password, and your second factor's code when your account has one: the server sends your
wrapped personal key only after such a sign-in. The key passphrase never leaves this process. What this client has
seen of each vault's member list and items is kept in ~/.config/moqui/vault/state.json, and a server that hands back
an older one is refused.";

/// `moqui vault ...`.
pub(crate) fn dispatch(args: &[String]) -> Result<(), Error> {
    // the key passphrase, the personal key and what it opens are in this process
    moqui_core::seal::memory::harden_process();
    let mut server = String::new();
    let mut user = String::new();
    let mut item = String::new();
    let mut vault = String::new();
    let mut watch = false;
    let mut words = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| Error::new(format!("{name} needs a value")))
        };
        match arg.as_str() {
            "--server" => server = value("--server")?,
            "--user" => user = value("--user")?,
            "--item" => item = value("--item")?,
            "--vault" => vault = value("--vault")?,
            "--watch" => watch = true,
            "-h" | "--help" | "help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => words.push(other.to_string()),
        }
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // an export file opens here, with its password: no server, no sign-in
    if let ["export-open", file] = words.as_slice() {
        return export_open(file, &item);
    }
    if server.is_empty() || user.is_empty() || words.is_empty() {
        return Err(Error::new(USAGE));
    }
    let mut remote = Remote::new(&server)?;
    if let ["forget-seen", vault_id] = words.as_slice() {
        return forget_seen(remote.base(), vault_id);
    }
    sign_in(&mut remote, &user)?;
    let mut client = VaultClient::default();
    match words.as_slice() {
        ["key", "init"] => key_init(&mut remote, &mut client, &user),
        ["key", "show"] => {
            let key = remote.get("/personalKey", &[])?;
            if key["hasKey"] != json!(true) {
                return Err(Error::new("You have no personal vault key yet: moqui vault key init"));
            }
            println!(
                "{}  {}",
                shown_field(&key, "personalKeyId"),
                shown_field(&key, "fingerprint")
            );
            Ok(())
        }
        ["key", "check", username] => key_check(&mut remote, &mut client, username),
        ["list"] => list(&mut remote),
        ["open", vault_id] => open(&mut remote, &mut client, vault_id, &item),
        ["codes", vault_id] => codes(&mut remote, &mut client, vault_id, watch),
        ["recovery", rest @ ..] => recovery::dispatch(&mut remote, &mut client, &user, rest),
        ["remove", vault_id, username] => recovery::remove(&mut remote, &mut client, vault_id, username),
        ["leave", vault_id] => leave(&mut remote, vault_id),
        ["leases"] => leases(&mut remote, &vault),
        ["approve", lease_id] => approve(&mut remote, &mut client, lease_id),
        ["shares"] => managed::shares(&mut remote, &mut client, &vault),
        ["seal-share", instance_id] => managed::seal_share(&mut remote, &mut client, instance_id, &vault),
        _ => Err(Error::new(USAGE)),
    }
}

/// Whether `c` could drive the terminal or reorder what is shown around it: a control character (a newline, an escape
/// that moves the cursor or recolors), a bidirectional override or isolate, or a direction mark (U+061C, U+200E, U+200F).
fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// A server's text, or a name another member wrote, for the terminal: what [`is_unsafe`] names is shown escaped, so a
/// name cannot forge a line of the approval prompt.
fn shown(text: &str) -> String {
    text.chars()
        .map(|c| {
            if is_unsafe(c) {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// An item's body as JSON for the terminal: what [`is_unsafe`] names is a JSON escape, and the line ends of the layout
/// stay.
fn shown_json(body: &Value) -> String {
    serde_json::to_string_pretty(body)
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if is_unsafe(c) && c != '\n' {
                format!("\\u{:04x}", u32::from(c))
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// A field of a server's answer as text for the terminal ([`shown`]).
fn shown_field(value: &Value, name: &str) -> String {
    shown(&text(value, name))
}

fn text(value: &Value, name: &str) -> String {
    match &value[name] {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn vault_err(err: String) -> Error {
    Error::new(err)
}

/// Asks for a line on the terminal; a secret is read with the terminal's echo off, and refused where it stays on. The
/// answer is cleared from memory when dropped.
fn ask(label: &str, secret: bool) -> Result<Zeroizing<String>, Error> {
    let quiet = if secret { crate::echo::echo_off()? } else { None };
    eprint!("{label}: ");
    let _ = std::io::stderr().flush();
    let mut line = Zeroizing::new(String::with_capacity(256));
    let read = std::io::stdin().read_line(&mut line);
    drop(quiet);
    read.map_err(|err| Error::new(format!("{label}: {err}")))?;
    let trimmed = line.trim_end_matches(['\r', '\n']).len();
    line.truncate(trimmed);
    Ok(line)
}

/// The REST login with the password, then the second factor's code when the account has one.
fn sign_in(remote: &mut Remote, user: &str) -> Result<(), Error> {
    let password = ask(&format!("Password for {user} at {}", remote.base()), true)?;
    let mut answer = remote.login(user, &password, "")?;
    for _ in 0..3 {
        let Login::CodeNeeded(prompt) = answer else {
            return Ok(());
        };
        let code = ask(&prompt, false)?;
        answer = remote.login(user, &password, &code)?;
    }
    match answer {
        Login::SignedIn => Ok(()),
        Login::CodeNeeded(_) => Err(Error::new("Sign-in refused: the code was not valid")),
    }
}

/// A path segment of a vault REST path: letters, digits, `-`, `_` and `.` as they are, any other byte %-encoded.
fn segment(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

fn new_id(prefix: &str) -> String {
    let mut bytes = [0_u8; 12];
    moqui_vault::rng::Rng::fill(&mut moqui_vault::rng::OsRng, &mut bytes);
    format!("{prefix}-{}", moqui_vault::text::hex(&bytes))
}

/// `key init`: the personal key made here, its public halves and wraps set up on the server. The passphrase keeps the
/// rule of the vault page's.
fn key_init(remote: &mut Remote, client: &mut VaultClient, user: &str) -> Result<(), Error> {
    let key = remote.get("/personalKey", &[])?;
    if key["hasKey"] == json!(true) {
        return Err(Error::new("You have a personal vault key already"));
    }
    let passphrase = ask("New key passphrase (at least 12 characters, not your password)", true)?;
    if let Some(problem) = moqui_vault::personal::passphrase_problem(&passphrase, user) {
        return Err(Error::new(format!("Not a strong key passphrase: {problem}")));
    }
    if *ask("The key passphrase again", true)? != *passphrase {
        return Err(Error::new("The two passphrases differ"));
    }
    let key_id = new_id("pk");
    let made = client
        .call(
            "personal_make",
            json!({ "personal_key_id": key_id, "user_id": text(&key, "userId"), "passphrase": passphrase.as_str() }),
        )
        .map_err(vault_err)?;
    remote.post(
        "/personalKey",
        &json!({ "personalKeyId": key_id, "public": made["public"], "passphraseWrap": made["passphrase_wrap"],
                 "recoveryWrap": made["recovery_wrap"] }),
    )?;
    println!("Your personal vault key is set up.");
    println!("Fingerprint:   {}", text(&made, "fingerprint"));
    println!("Recovery code: {}", text(&made, "recovery_code"));
    println!("Print or save the recovery code outside this server: with it, a lost passphrase is not a lost key.");
    Ok(())
}

/// Opens this user's personal key in `client`: the wrap, fetched after this run's strong sign-in, opened with the key
/// passphrase; a wrap under the Argon2id target is wrapped again and stored.
fn open_key(remote: &mut Remote, client: &mut VaultClient) -> Result<(), Error> {
    let wrapped = remote.get("/personalKey/wrapped", &[])?;
    let passphrase = ask("Key passphrase", true)?;
    let opened = client
        .call(
            "personal_open",
            json!({ "personal_key_id": wrapped["personalKeyId"], "user_id": wrapped["userId"],
                    "public": wrapped["public"], "passphrase_wrap": wrapped["passphraseWrap"], "passphrase": passphrase.as_str() }),
        )
        .map_err(vault_err)?;
    if opened["rewrapped"].is_object() {
        remote.post(
            "/personalKey/rewrap",
            &json!({ "personalKeyId": wrapped["personalKeyId"], "passphraseWrap": opened["rewrapped"] }),
        )?;
    }
    Ok(())
}

/// `key check <username>`: the user's fingerprint shown to compare with them by another channel, and on a yes the
/// check signed by this user's key and stored.
fn key_check(remote: &mut Remote, client: &mut VaultClient, username: &str) -> Result<(), Error> {
    let key = remote.get("/publicKey", &[("username", username)])?;
    if key["hasKey"] != json!(true) {
        return Err(Error::new(format!("{username} has no personal vault key")));
    }
    println!("{username}'s key fingerprint:\n  {}", shown_field(&key, "fingerprint"));
    let same = ask(&format!("Does {username} read you the same words? [y/N]"), false)?;
    if !matches!(same.trim(), "y" | "Y" | "yes") {
        return Err(Error::new("Not checked"));
    }
    open_key(remote, client)?;
    let check = client
        .call(
            "key_check_make",
            json!({ "checked_key_id": key["personalKeyId"], "checked_user_id": key["userId"], "checked_public": key["public"],
                    "fingerprint": key["fingerprint"], "checked_at": now_millis() }),
        )
        .map_err(vault_err)?;
    remote.post("/keyChecks", &json!({ "check": check }))?;
    println!("Checked: {username}'s key {}", shown_field(&key, "personalKeyId"));
    Ok(())
}

/// `list`: this user's vaults.
fn list(remote: &mut Remote) -> Result<(), Error> {
    let vaults = remote.get("/vaults", &[])?;
    for vault in vaults["vaultList"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let name = match shown_field(vault, "vaultName") {
            name if name.is_empty() => "(name sealed)".to_string(),
            name => name,
        };
        println!(
            "{}  {}  {}  {}  {} items  {name}",
            shown_field(vault, "vaultId"),
            shown_field(vault, "vaultKindEnumId"),
            shown_field(vault, "lockEnumId"),
            shown_field(vault, "roleEnumId"),
            shown_field(vault, "itemCount"),
        );
    }
    Ok(())
}

/// A shared-key vault's key of its current version, opened in `client` through the vault's chain (checked against
/// this user's checks and what was remembered); the personal key is open already.
fn open_shared(remote: &mut Remote, client: &mut VaultClient, vault_id: &str, vault: &Value) -> Result<(), Error> {
    let key_version = vault["vault"]["keyVersion"].as_u64().unwrap_or(0);
    let checks = remote.get("/keyChecks", &[])?;
    let path = state::state_file()?;
    let mut state = State::read(&path);
    let wrap = vault["wraps"]
        .as_array()
        .and_then(|wraps| {
            wraps
                .iter()
                .find(|wrap| wrap["key_version"].as_u64() == Some(key_version))
        })
        .cloned()
        .ok_or_else(|| Error::new("You hold no wrap of this vault's current key version"))?;
    let opened = client
        .call(
            "vault_key_open",
            json!({ "entries": vault["entries"], "key_checks": checks["keyCheckList"],
                    "remembered": state.remembered(remote.base(), vault_id), "wrap": wrap }),
        )
        .map_err(|err| older_err(&err, vault_id))?;
    state.remember(remote.base(), vault_id, &opened["remembered"]);
    state.write(&path)?;
    if vault["wraps"].as_array().is_some_and(|wraps| wraps.len() > 1) {
        remote.post(
            &format!("/vaults/{}/ack", segment(vault_id)),
            &json!({ "keyVersion": key_version }),
        )?;
    }
    Ok(())
}

/// The module's refusal, with what the person can do when it is of a vault older than this client has seen: only they
/// can know that the server was restored from a backup.
fn older_err(err: &str, vault_id: &str) -> Error {
    use moqui_vault::keyversion::{OLDER_CHAIN, OTHER_CHAIN};
    if [OLDER_CHAIN, OTHER_CHAIN, moqui_vault::ops::OLDER_ITEM]
        .iter()
        .any(|older| err.contains(older))
    {
        return Error::new(format!(
            "{err}. If the server was restored from a backup, run `moqui vault forget-seen {}` and open it again",
            shown(vault_id)
        ));
    }
    Error::new(err)
}

/// One of the module's calls that open an item (`item_open`, `item_summary`) for an item's current row: an older body
/// than this client opened before is refused, and the highest revision opened is kept in `state`, which the caller
/// writes.
fn open_item(
    client: &mut VaultClient,
    state: &mut State,
    server: &str,
    op: &str,
    mut args: Value,
) -> Result<Value, Error> {
    let (vault_id, item_id) = (text(&args, "vault_id"), text(&args, "item_id"));
    args["seen_revision"] = json!(state.item(server, &vault_id, &item_id));
    let opened = client.call(op, args).map_err(|err| older_err(&err, &vault_id))?;
    if let Some(revision) = opened["revision"].as_u64() {
        state.raise_item(server, &vault_id, &item_id, revision);
    }
    Ok(opened)
}

/// `leave <vaultId>`: on the person's yes, their access to a shared vault given up, and what this client remembers of it.
fn leave(remote: &mut Remote, vault_id: &str) -> Result<(), Error> {
    println!("You can no longer open {} after this, on any device.", shown(vault_id));
    let yes = ask("Leave this vault? [y/N]", false)?;
    if !matches!(yes.trim(), "y" | "Y" | "yes") {
        return Err(Error::new("You did not leave it"));
    }
    remote.post(&format!("/vaults/{}/leave", segment(vault_id)), &json!({}))?;
    let path = state::state_file()?;
    let mut state = state::State::read(&path);
    if state.forget(remote.base(), vault_id) {
        state.write(&path)?;
    }
    println!("You left it. Its managers were told to remove you from its members and to change what you knew.");
    Ok(())
}

/// `forget-seen <vaultId>`: on the person's yes, what this client remembers of the vault goes, so the older copy a
/// restored server has opens and is remembered from then on.
fn forget_seen(server: &str, vault_id: &str) -> Result<(), Error> {
    println!(
        "This client then takes whatever the server has of vault {}, also an old copy. Do this only when you know that \
         the server was restored from a backup: ask its operator.",
        shown(vault_id)
    );
    let yes = ask("Forget what this client has seen of the vault? [y/N]", false)?;
    if !matches!(yes.trim(), "y" | "Y" | "yes") {
        return Err(Error::new("Nothing forgotten"));
    }
    let path = state::state_file()?;
    let mut state = State::read(&path);
    if !state.forget(server, vault_id) {
        println!(
            "Nothing is remembered of vault {} on {}.",
            shown(vault_id),
            shown(server)
        );
        return Ok(());
    }
    state.write(&path)?;
    println!("Forgotten: open the vault again");
    Ok(())
}

/// `leases`: the leases waiting for this user's approval and those they asked for, or one vault's.
fn leases(remote: &mut Remote, vault_id: &str) -> Result<(), Error> {
    let query: Vec<(&str, &str)> = if vault_id.is_empty() {
        Vec::new()
    } else {
        vec![("vaultId", vault_id)]
    };
    let leases = remote.get("/leases", &query)?;
    for lease in leases["leaseList"].as_array().map(Vec::as_slice).unwrap_or_default() {
        println!(
            "{}  {}  {}  {}  {}  asked by {}",
            shown_field(lease, "leaseId"),
            shown_field(lease, "statusId"),
            shown_field(lease, "vaultId"),
            shown_field(lease, "operation"),
            shown_field(lease, "bindings"),
            asked_by(lease),
        );
    }
    Ok(())
}

/// Who asked for a lease, and the environment it gives machine access to, as the server says: neither is signed in it.
fn asked_by(lease: &Value) -> String {
    let user = match shown_field(lease, "requestedByUserId") {
        user if user.is_empty() => "the server".to_string(),
        user => user,
    };
    match shown_field(lease, "environmentId") {
        environment if environment.is_empty() => user,
        environment => format!("{user}, for environment {environment}"),
    }
}

/// The time limit of a lease, as a count of minutes from now.
fn minutes_left(expires_at: i64) -> i64 {
    (expires_at - now_millis()) / 60_000
}

/// `approve <leaseId>`: what the signed lease names (never a column), the lease key checked once by its fingerprint,
/// then on a yes the approval made here and stored. The server needs the approve role and this run's sign-in.
fn approve(remote: &mut Remote, client: &mut VaultClient, lease_id: &str) -> Result<(), Error> {
    let got = remote.get(&format!("/leases/{}", segment(lease_id)), &[])?;
    if text(&got, "statusId") != "VlsRequested" {
        return Err(Error::new(format!("The lease {lease_id} is not waiting for approval")));
    }
    let lease = &got["lease"];
    let vault_id = text(lease, "vault_id");
    println!(
        "Lease {} of vault {}, for: {}",
        shown(lease_id),
        shown(&vault_id),
        shown_field(lease, "operation")
    );
    for item in lease["items"].as_array().map(Vec::as_slice).unwrap_or_default() {
        println!(
            "  {}  ({}, {})",
            shown_field(item, "name"),
            shown_field(item, "binding"),
            shown_field(item, "item_type")
        );
        let why = match text(&got["unprovedItems"], &text(item, "item_id")).as_str() {
            "" => continue,
            "otherKey" => "signed by another lease key than the one checked",
            "refuted" => "not signed by the server's lease key",
            _ => "the server's lease key was not checked",
        };
        println!(
            "    Taken in without proof that this server deposited it ({why}): check its value at its source first."
        );
    }
    let expires_at = lease["expires_at"].as_i64().unwrap_or(0);
    println!(
        "Runs on {} for at most {} minutes more.",
        shown_field(lease, "cluster_member"),
        minutes_left(expires_at)
    );
    println!("Asked by {} (as the server says).", asked_by(&got));
    println!("These names are checked: an item that is not the one named does not unwrap.");
    open_key(remote, client)?;
    let lease_key = text(&got, "leaseKey");
    let checks = remote.get("/keyChecks", &[("checkedKeyId", "lease-key")])?;
    let checked = checks["keyCheckList"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| text(row, "checked_verify") == lease_key));
    if !checked {
        println!(
            "You have not checked this server's lease key. Its fingerprint:
  {}",
            shown_field(&got, "leaseKeyFingerprint")
        );
        let same = ask("Does the server's operator read you the same words? [y/N]", false)?;
        if !matches!(same.trim(), "y" | "Y" | "yes") {
            return Err(Error::new("Not approved: the lease key is not checked"));
        }
        let check = client
            .call(
                "key_check_make",
                json!({ "lease_key": lease_key, "fingerprint": got["leaseKeyFingerprint"], "checked_at": now_millis() }),
            )
            .map_err(vault_err)?;
        remote.post("/keyChecks", &json!({ "check": check }))?;
    }
    let vault = remote.get(&format!("/vaults/{}", segment(&vault_id)), &[])?;
    open_shared(remote, client, &vault_id, &vault)?;
    let yes = ask("Approve this lease? [y/N]", false)?;
    if !matches!(yes.trim(), "y" | "Y" | "yes") {
        return Err(Error::new("Not approved"));
    }
    let checks = remote.get("/keyChecks", &[])?;
    let approval = client
        .call(
            "lease_approve",
            json!({ "lease": lease, "lease_key": lease_key, "key_checks": checks["keyCheckList"],
                    "wrapped_item_keys": got["wrappedItemKeys"], "now": now_millis() }),
        )
        .map_err(vault_err)?;
    remote.post(
        &format!("/leases/{}/approve", segment(lease_id)),
        &json!({ "approval": approval }),
    )?;
    println!("Approved: lease {lease_id}");
    Ok(())
}

/// Every item of a vault, the bodies one answer leaves out asked for by id.
fn all_items(remote: &mut Remote, vault_id: &str) -> Result<Vec<Value>, Error> {
    let path = format!("/vaults/{}/items", segment(vault_id));
    let mut first = remote.get(&path, &[])?;
    moqui_vault::listed::whole_items(&mut first, |ids| remote.get(&path, &[("itemIds", ids)]))
}

/// `open <vaultId>`: the vault key opened through the vault's chain (checked against this user's checks and what was
/// remembered), each item's name and type, or one item's body.
fn open(remote: &mut Remote, client: &mut VaultClient, vault_id: &str, item_id: &str) -> Result<(), Error> {
    open_vault_key(remote, client, vault_id)?;
    let items = all_items(remote, vault_id)?;
    let path = state::state_file()?;
    let mut state = State::read(&path);
    for item in &items {
        let id = text(item, "vaultItemId");
        if !item_id.is_empty() && id != item_id {
            continue;
        }
        let body: Value = match open_item(
            client,
            &mut state,
            remote.base(),
            "item_open",
            item_args(vault_id, item),
        ) {
            Ok(opened) => serde_json::from_str(opened["body"].as_str().unwrap_or("")).unwrap_or(Value::Null),
            Err(err) => {
                eprintln!("{}: {}", shown(&id), shown(&err.to_string()));
                continue;
            }
        };
        if item_id.is_empty() {
            println!(
                "{}  {}  {}",
                shown(&id),
                shown_field(&body, "type"),
                shown_field(&body, "name")
            );
        } else {
            println!("{}", shown_json(&body));
        }
    }
    state.write(&path)
}

/// The module's arguments that name an item row of `vault_id`, as `item_open` and the calls like it take them.
fn item_args(vault_id: &str, item: &Value) -> Value {
    let label = match text(item, "itemName") {
        name if name.is_empty() => Value::Null,
        name => {
            json!({ "item_type": text(item, "vaultItemTypeId"), "binding": text(item, "bindingKey"), "name": name })
        }
    };
    json!({ "vault_id": vault_id, "item_id": text(item, "vaultItemId"), "key_version": item["keyVersion"], "label": label,
            "row_revision": item["revision"], "wrapped_item_key": item["wrappedItemKey"], "sealed_body": item["bodyCipher"] })
}

/// An item with a one-time code seed, as `codes` lists it.
struct CodeRow {
    issuer: String,
    account: String,
    args: Value,
}

/// `codes <vaultId>`: the one-time codes of the vault's items with a seed (a One-time code item, or a login's seed),
/// each made by the module from the item's seed, which is never printed; with `--watch` redrawn each second.
fn codes(remote: &mut Remote, client: &mut VaultClient, vault_id: &str, watch: bool) -> Result<(), Error> {
    open_vault_key(remote, client, vault_id)?;
    let items = all_items(remote, vault_id)?;
    let path = state::state_file()?;
    let mut state = State::read(&path);
    let mut rows = Vec::new();
    for item in &items {
        let id = text(item, "vaultItemId");
        let args = item_args(vault_id, item);
        // one item that does not open, or whose seed does not read, is told and the others still listed
        let summary = match open_item(client, &mut state, remote.base(), "item_summary", args.clone()) {
            Ok(summary) => summary,
            Err(err) => {
                eprintln!("{}: {}", shown(&id), shown(&err.to_string()));
                continue;
            }
        };
        let otp = &summary["otp"];
        if otp.is_null() {
            continue;
        }
        if let Some(error) = otp["error"].as_str() {
            eprintln!("{} {}: {}", shown(&id), shown_field(&summary, "name"), shown(error));
            continue;
        }
        let first = |names: &[(&Value, &str)]| {
            names
                .iter()
                .map(|(value, name)| text(value, name))
                .find(|found| !found.is_empty())
                .unwrap_or_default()
        };
        rows.push(CodeRow {
            issuer: first(&[(&summary["fields"], "issuer"), (otp, "issuer"), (&summary, "name")]),
            account: first(&[
                (&summary["fields"], "account"),
                (otp, "account"),
                (&summary["fields"], "username"),
            ]),
            args,
        });
    }
    state.write(&path)?;
    if rows.is_empty() {
        println!("No item of this vault has a one-time code seed.");
        return Ok(());
    }
    rows.sort_by(|a, b| a.issuer.cmp(&b.issuer).then_with(|| a.account.cmp(&b.account)));
    let color = watch && std::io::IsTerminal::is_terminal(&std::io::stdout());
    loop {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX));
        let mut out = String::new();
        if color {
            // the screen cleared and the cursor home, so each second draws over the last
            out.push_str("\x1b[2J\x1b[H");
        }
        out.push_str(&format!(
            "{:<24}  {:<32}  {:<10}  {:<10}  LEFT\n",
            "ISSUER", "ACCOUNT", "CODE", "NEXT"
        ));
        for row in &rows {
            let mut args = row.args.clone();
            args["now"] = json!(now);
            match client.call("item_otp", args) {
                Ok(made) => {
                    let left = made["remaining_ms"].as_u64().unwrap_or(0).div_ceil(1000);
                    // the seconds left as an authenticator shows them: warning from 10, alarm from 5
                    let (start, end) = match (color, left) {
                        (false, _) => ("", ""),
                        (true, 0..=5) => ("\x1b[31m", "\x1b[0m"),
                        (true, 6..=10) => ("\x1b[33m", "\x1b[0m"),
                        (true, _) => ("", ""),
                    };
                    out.push_str(&format!(
                        "{:<24}  {:<32}  {start}{:<10}{end}  {:<10}  {start}{left:>2}s{end}\n",
                        clipped(&row.issuer, 24),
                        clipped(&row.account, 32),
                        grouped(&text(&made, "code")),
                        grouped(&text(&made, "next")),
                    ));
                }
                Err(err) => out.push_str(&format!(
                    "{:<24}  {:<32}  {}\n",
                    clipped(&row.issuer, 24),
                    clipped(&row.account, 32),
                    shown(&err)
                )),
            }
        }
        print!("{out}");
        if !watch {
            return Ok(());
        }
        std::io::Write::flush(&mut std::io::stdout()).ok();
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// A code in two groups, as authenticators show it: `123 456`, `1234 5678`.
fn grouped(code: &str) -> String {
    let half = code.len().div_ceil(2);
    match (code.get(..half), code.get(half..)) {
        (Some(first), Some(second)) if code.len() > 4 => format!("{first} {second}"),
        _ => code.to_string(),
    }
}

/// `text` for the terminal ([`shown`]), cut to `width` characters.
fn clipped(text: &str, width: usize) -> String {
    shown(text).chars().take(width).collect()
}

/// A vault's key opened in `client`: a single-secret vault's by its password or generated key, asked for here; a shared
/// one's through the vault's chain with the personal key, as `open` does.
fn open_vault_key(remote: &mut Remote, client: &mut VaultClient, vault_id: &str) -> Result<(), Error> {
    let vault = remote.get(&format!("/vaults/{}", segment(vault_id)), &[])?;
    let key_version = vault["vault"]["keyVersion"].as_u64().unwrap_or(0);
    if text(&vault["vault"], "lockEnumId") == "VlSingleSecret" {
        if text(&vault["vault"], "secretKindEnumId") == "VsGenerated" {
            let generated = ask("Generated key", true)?;
            client
                .call(
                    "vault_key_generated_open",
                    json!({ "vault_id": vault_id, "key_version": key_version, "wrap": vault["secretWrap"],
                            "generated": generated.trim() }),
                )
                .map_err(vault_err)?;
        } else {
            let password = ask("Vault password", true)?;
            client
                .call(
                    "vault_key_password_open",
                    json!({ "vault_id": vault_id, "key_version": key_version, "wrap": vault["secretWrap"], "password": password.as_str() }),
                )
                .map_err(vault_err)?;
        }
    } else {
        open_key(remote, client)?;
        open_shared(remote, client, vault_id, &vault)?;
    }
    Ok(())
}

/// `export-open FILE`: an encrypted export file of Commons › Vault (`{"format": "moqui-vault-export", "v": 2,
/// "export_id", "key_version", "wrap", "items"}`: a vault key wrapped by the export's password, each item sealed under
/// it), opened here with its password: each item's type and name, or one item's body.
fn export_open(file: &str, item_id: &str) -> Result<(), Error> {
    let text_of = std::fs::read_to_string(file).map_err(|err| Error::new(format!("{file}: {err}")))?;
    let export: Value = serde_json::from_str(&text_of).map_err(|_| Error::new(format!("{file} is not JSON")))?;
    if export["format"] != json!("moqui-vault-export") || export["v"] != json!(2) {
        return Err(Error::new(format!(
            "{file} is not a vault export (moqui-vault-export, v 2)"
        )));
    }
    let export_id = text(&export, "export_id");
    let key_version = export["key_version"].as_u64().unwrap_or(1);
    let password = ask("Export password", true)?;
    let mut client = VaultClient::default();
    client
        .call(
            "vault_key_password_open",
            json!({ "vault_id": export_id, "key_version": key_version, "wrap": export["wrap"], "password": password.as_str() }),
        )
        .map_err(vault_err)?;
    for row in export["items"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let id = text(row, "item_id");
        if !item_id.is_empty() && id != item_id {
            continue;
        }
        let opened = client.call(
            "item_open",
            json!({ "vault_id": export_id, "item_id": id, "key_version": key_version,
                    "wrapped_item_key": row["wrapped_item_key"], "sealed_body": row["sealed_body"], "current": false }),
        );
        let body: Value = match opened {
            Ok(opened) => serde_json::from_str(opened["body"].as_str().unwrap_or("")).unwrap_or(Value::Null),
            Err(err) => {
                eprintln!("{}: {}", shown(&id), shown(&err));
                continue;
            }
        };
        if item_id.is_empty() {
            println!(
                "{}  {}  {}",
                shown(&id),
                shown_field(&body, "type"),
                shown_field(&body, "name")
            );
        } else {
            println!("{}", shown_json(&body));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
