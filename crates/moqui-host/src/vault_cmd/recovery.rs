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

//! `moqui vault recovery ...` (plans/archive/Vault-Instances.md §3.10; docs/security/Vaults.md, Recovery): the steps of an
//! organization's recovery holder, and a manager's turning recovery on, in the vault crate's own session on this
//! machine. The shares, the combined recovery key and the vault key stay in this process.
//!
//! - `list`: the recovery keys, and the open recoveries this user may seal a share to.
//! - `make --k K [--group G] <username>...`: make a recovery key split K of the holders named (each key checked).
//! - `on <vaultId> [--key ID]`: as a manager, list the recovery key in the vault's member list and wrap its key to it.
//! - `start <vaultId> <username> [--key ID]`: as a holder, recover the vault to the member's new key (checked): start
//!   the session, wait for K − 1 other holders' shares, combine them here and complete.
//! - `share <recoverySessionId>`: as another holder, see what the session recovers and seal this holder's share to it.
//! - `replace <vaultId> --key ID`: as a manager, list a new recovery key in place of a used one, in one rotation.
//!
//! `moqui vault remove <vaultId> <username>` is the same rotation without a person.

use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use serde_json::{json, Value};

use super::client::VaultClient;
use super::remote::Remote;
use super::{ask, new_id, open_key, segment, shown, shown_field, sign_in, text, vault_err};

/// How long `start` waits for the other holders' shares.
const WAIT: Duration = Duration::from_secs(30 * 60);
const POLL: Duration = Duration::from_secs(5);

/// `moqui vault recovery <words>`.
pub(super) fn dispatch(remote: &mut Remote, client: &mut VaultClient, user: &str, words: &[&str]) -> Result<(), Error> {
    let mut positional = Vec::new();
    let mut k = 0_u64;
    let mut group = "";
    let mut key = "";
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .copied()
                .ok_or_else(|| Error::new(format!("{name} needs a value")))
        };
        match *word {
            "--k" => k = value("--k")?.parse().map_err(|_| Error::new("--k is a number"))?,
            "--group" => group = value("--group")?,
            "--key" => key = value("--key")?,
            other => positional.push(other),
        }
    }
    match positional.as_slice() {
        ["list"] => list(remote),
        ["make", holders @ ..] if k > 0 && !holders.is_empty() => {
            let named: Vec<(&str, &str)> = holders.iter().map(|username| ("username", *username)).collect();
            open_key(remote, client)?;
            make(remote, client, k, group, &named).map(|_| ())
        }
        ["replace", vault_id] if !key.is_empty() => replace(remote, client, vault_id, key),
        ["on", vault_id] => turn_on(remote, client, vault_id, key),
        ["start", vault_id, username] => start(remote, client, user, vault_id, username, key),
        ["share", session_id] => share(remote, client, session_id),
        _ => Err(Error::new(super::USAGE)),
    }
}

/// The active recovery keys, as `list#VaultRecoveryKeys` gives them.
fn recovery_keys(remote: &mut Remote) -> Result<Vec<Value>, Error> {
    let keys = remote.get("/recoveryKeys", &[])?;
    Ok(keys["recoveryKeyList"].as_array().cloned().unwrap_or_default())
}

/// The recovery key named, or the only one this user holds a share of.
fn chosen_key(remote: &mut Remote, user_id: &str, key: &str) -> Result<Value, Error> {
    let keys = recovery_keys(remote)?;
    let mine: Vec<Value> = keys
        .into_iter()
        .filter(|row| key.is_empty() || text(row, "recoveryKeyId") == key)
        .filter(|row| !key.is_empty() || holder_of(row, user_id).is_some())
        .collect();
    match mine.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::new("No such recovery key")),
        _ => Err(Error::new("More than one recovery key: name one with --key")),
    }
}

fn holder_of(key: &Value, user_id: &str) -> Option<Value> {
    key["holders"]
        .as_array()?
        .iter()
        .find(|holder| text(holder, "userId") == user_id)
        .cloned()
}

fn recovery_keys_arg(key: &Value) -> Value {
    json!([{ "record": key["record"], "maker_public": key["makerPublic"] }])
}

fn checks(remote: &mut Remote) -> Result<Value, Error> {
    Ok(remote.get("/keyChecks", &[])?["keyCheckList"].clone())
}

/// `list`: the recovery keys and the open recoveries.
fn list(remote: &mut Remote) -> Result<(), Error> {
    for key in recovery_keys(remote)? {
        let holders: Vec<String> = key["holders"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|holder| shown_field(holder, "userId"))
            .collect();
        println!(
            "key  {}  {} of {}  holders {}",
            shown_field(&key, "recoveryKeyId"),
            shown_field(&key["record"], "k"),
            shown_field(&key["record"], "n"),
            holders.join(", ")
        );
    }
    let Ok(sessions) = remote.get("/recoveries", &[]) else {
        return Ok(());
    };
    for session in sessions["sessionList"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        println!(
            "recovery  {}  vault {}  for {}  by {}  new key {}  shares from {}",
            shown_field(session, "recoverySessionId"),
            shown_field(&session["session"], "vault_id"),
            shown_field(&session["session"], "subject_user_id"),
            shown_field(&session["session"], "holder_user_id"),
            shown_field(session, "subjectFingerprint"),
            shown(&session["deliveredBy"].to_string())
        );
    }
    Ok(())
}

/// `make`: a recovery key split `k` of the holders named (each `("username", name)` or `("userId", id)`), each
/// holder's key checked by this user, whose personal key is open. Its id.
fn make(
    remote: &mut Remote,
    client: &mut VaultClient,
    k: u64,
    group: &str,
    holders: &[(&str, &str)],
) -> Result<String, Error> {
    let mut rows = Vec::with_capacity(holders.len());
    for (by, holder) in holders {
        let key = remote.get("/publicKey", &[(by, holder)])?;
        if key["hasKey"] != json!(true) {
            return Err(Error::new(format!("{holder} has no personal vault key")));
        }
        rows.push(json!({ "user_id": key["userId"], "key_id": key["personalKeyId"], "public": key["public"] }));
    }
    let recovery_key_id = new_id("rk");
    let made = client
        .call(
            "recovery_make",
            json!({ "recovery_key_id": recovery_key_id, "k": k, "holders": rows, "key_checks": checks(remote)? }),
        )
        .map_err(vault_err)?;
    remote.post(
        "/recoveryKeys",
        &json!({ "record": made["record"], "shares": made["shares"], "userGroupId": group }),
    )?;
    println!(
        "Recovery key {recovery_key_id}: {k} of {} holders' shares recover a vault.",
        rows.len()
    );
    Ok(recovery_key_id)
}

/// `replace`: as a manager, the vault's used recovery key removed and `key` listed in one rotation (its maker's key
/// checked), so the vault is never without recovery; every item key and member's wrap, the header and an operational
/// vault's deposit key go to the new key version.
fn replace(remote: &mut Remote, client: &mut VaultClient, vault_id: &str, key: &str) -> Result<(), Error> {
    open_key(remote, client)?;
    let state = super::state::State::read(&super::state::state_file()?);
    replace_open(remote, client, &state, vault_id, key)
}

/// [`replace`] with the personal key open in `client`.
fn replace_open(
    remote: &mut Remote,
    client: &mut VaultClient,
    state: &super::state::State,
    vault_id: &str,
    key: &str,
) -> Result<(), Error> {
    let chosen = recovery_keys(remote)?
        .into_iter()
        .find(|row| text(row, "recoveryKeyId") == key)
        .ok_or_else(|| Error::new("No such recovery key"))?;
    let vault = open_vault(remote, client, state, vault_id)?;
    let key_checks = checks(remote)?;
    let member = client
        .call(
            "recovery_member",
            json!({ "record": chosen["record"], "maker_public": chosen["makerPublic"], "key_checks": key_checks }),
        )
        .map_err(vault_err)?;
    let old = listed_members(&vault)
        .iter()
        .map(|m| text(m, "user_id"))
        .find(|user_id| user_id.starts_with("recovery:"))
        .ok_or_else(|| Error::new("This vault has no recovery key to replace: moqui vault recovery on"))?;
    rotate_out(remote, client, vault_id, &vault, &old, Some(member))?;
    println!(
        "Recovery key {} replaces {} in {}; the vault key was rotated.",
        shown(key),
        shown(&old),
        shown(vault_id)
    );
    Ok(())
}

/// `moqui vault remove <vaultId> <username>`: as a manager, a person taken out of a vault, whoever left it with them, by
/// a new vault key; what they knew is named, to change at its source.
pub(super) fn remove(
    remote: &mut Remote,
    client: &mut VaultClient,
    vault_id: &str,
    username: &str,
) -> Result<(), Error> {
    open_key(remote, client)?;
    let state = super::state::State::read(&super::state::state_file()?);
    println!(
        "The vault gets a new key, which {} never receives. A copy they made of an item before stays theirs.",
        shown(username)
    );
    let yes = ask(
        &format!("Remove {} from {}? [y/N]", shown(username), shown(vault_id)),
        false,
    )?;
    if !matches!(yes.trim(), "y" | "Y" | "yes") {
        return Err(Error::new("Nobody was removed"));
    }
    remove_open(remote, client, &state, vault_id, username)
}

/// [`remove`] with the personal key open in `client`, after the person's yes.
fn remove_open(
    remote: &mut Remote,
    client: &mut VaultClient,
    state: &super::state::State,
    vault_id: &str,
    username: &str,
) -> Result<(), Error> {
    let vault = open_vault(remote, client, state, vault_id)?;
    // a user id, which a member list names a person by, or a username
    let named =
        |user_id: &str| !user_id.is_empty() && listed_members(&vault).iter().any(|m| text(m, "user_id") == user_id);
    let user_id = if named(username) {
        username.to_string()
    } else {
        text(&remote.get("/publicKey", &[("username", username)])?, "userId")
    };
    if !named(&user_id) || user_id.starts_with("recovery:") {
        return Err(Error::new(format!(
            "{} is not a member of this vault. A member with no active personal key is found by their user id, not by \
             their username",
            shown(username)
        )));
    }
    let removed = rotate_out(remote, client, vault_id, &vault, &user_id, None)?;
    println!(
        "{} is removed from {}; the vault key was rotated.",
        shown(username),
        shown(vault_id)
    );
    let offered = removed["rotationOffer"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !offered.is_empty() {
        println!("They may have kept what the vault held. Change these at their source:");
    }
    for item in offered {
        let how = if item["rotatable"] == json!(true) {
            "the instance manager can rotate it".to_string()
        } else {
            shown_field(item, "byHand")
        };
        println!(
            "  {}  {}  {how}",
            shown_field(item, "bindingKey"),
            shown_field(item, "itemName")
        );
    }
    Ok(())
}

/// The members of the vault's latest member list.
fn listed_members(vault: &Value) -> Vec<Value> {
    vault["entries"]
        .as_array()
        .and_then(|entries| entries.last())
        .and_then(|latest| latest["members"].as_array())
        .cloned()
        .unwrap_or_default()
}

/// The recovery keys the caller is shown whose maker's key they checked, as the vault crate takes them: they check the
/// member lists that name them.
fn known_recovery_keys(remote: &mut Remote, client: &mut VaultClient, key_checks: &Value) -> Result<Value, Error> {
    let mut known = Vec::new();
    for key in recovery_keys(remote)? {
        let record = json!({ "record": key["record"], "maker_public": key["makerPublic"], "key_checks": key_checks });
        if client.call("recovery_member", record).is_ok() {
            known.push(json!({ "record": key["record"], "maker_public": key["makerPublic"] }));
        }
    }
    Ok(Value::Array(known))
}

/// The vault as the server gives it, its current key opened in `client` through its member list.
fn open_vault(
    remote: &mut Remote,
    client: &mut VaultClient,
    state: &super::state::State,
    vault_id: &str,
) -> Result<Value, Error> {
    let vault = remote.get(&format!("/vaults/{}", segment(vault_id)), &[])?;
    let version = vault["vault"]["keyVersion"].as_u64().unwrap_or(0);
    let wrap = vault["wraps"]
        .as_array()
        .and_then(|wraps| wraps.iter().find(|wrap| wrap["key_version"].as_u64() == Some(version)))
        .cloned()
        .ok_or_else(|| Error::new("You hold no wrap of this vault's current key version"))?;
    let key_checks = checks(remote)?;
    let recovery = known_recovery_keys(remote, client, &key_checks)?;
    client
        .call(
            "vault_key_open",
            json!({ "entries": vault["entries"], "key_checks": key_checks, "recovery_keys": recovery,
                    "remembered": state.remembered(remote.base(), vault_id), "wrap": wrap }),
        )
        .map_err(|err| super::older_err(&err, vault_id))?;
    Ok(vault)
}

/// One rotation of an open vault that takes `old` out of its member list, whoever left it with them, and lists `added`
/// (a recovery key) when given: every item key and member's wrap, the header and an operational vault's deposit key go
/// to the new key version. The server's answer.
fn rotate_out(
    remote: &mut Remote,
    client: &mut VaultClient,
    vault_id: &str,
    vault: &Value,
    old: &str,
    added: Option<Value>,
) -> Result<Value, Error> {
    let gone = |user: &str| {
        user == old
            || vault["leftUserIds"]
                .as_array()
                .is_some_and(|left| left.iter().any(|id| id.as_str() == Some(user)))
    };
    let members: Vec<Value> = listed_members(vault)
        .into_iter()
        .filter(|m| !gone(&text(m, "user_id")))
        .chain(added)
        .collect();
    let items = remote.get(&format!("/vaults/{}/items", segment(vault_id)), &[])?;
    let rows: Vec<Value> = items["itemList"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|item| {
            let label = match text(item, "itemName") {
                name if name.is_empty() => Value::Null,
                name => json!({ "item_type": text(item, "vaultItemTypeId"), "binding": text(item, "bindingKey"), "name": name }),
            };
            json!({ "item_id": item["vaultItemId"], "wrapped_item_key": item["wrappedItemKey"], "label": label,
                    "deposited": text(item, "itemKeyWrapEnumId") == "VwDeposit", "deposit_signature": item["depositSignature"],
                    "revision": item["revision"], "body_hash": item["bodyHash"] })
        })
        .collect();
    let operational = text(&vault["vault"], "vaultKindEnumId") == "VkOperational";
    let lease_key = remote.get("/leaseKey", &[])?;
    let key_checks = checks(remote)?;
    let recovery = known_recovery_keys(remote, client, &key_checks)?;
    let rotated = client
        .call(
            "vault_rotate",
            json!({ "entries": vault["entries"], "members": members, "items": rows, "operational": operational,
                    "key_checks": key_checks, "recovery_keys": recovery, "header_cipher": vault["vault"]["headerCipher"],
                    "deposit_wrapped_private": vault["depositWrappedPrivate"], "lease_key": lease_key["leaseKey"] }),
        )
        .map_err(|err| {
            Error::new(format!(
                "{err}. Everyone who stays, and who made the vault's recovery key, is checked first (moqui vault key check)"
            ))
        })?;
    let answer = remote.post(
        &format!("/vaults/{}/removeMember", segment(vault_id)),
        &json!({ "userId": old, "expectedRevision": vault["vault"]["revision"], "entry": rotated["entry"],
                 "itemKeys": rotated["item_keys"], "memberWraps": rotated["member_wraps"],
                 "headerCipher": rotated["header_cipher"], "deposit": rotated["deposit"]["deposit"],
                 "depositWrappedPrivate": rotated["deposit"]["wrapped_private"] }),
    )?;
    for item in rotated["unproved"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let why = match text(item, "origin").as_str() {
            "refuted" => "the server's lease key did not sign it",
            "otherKey" => "the server's lease key is another than the one you checked",
            _ => "you have not checked the server's lease key",
        };
        println!(
            "Taken in without proof that the server deposited it: item {} ({why}). Check its value at its source before \
             you approve a lease of it.",
            shown(&text(item, "item_id"))
        );
    }
    Ok(answer)
}

/// `on`: as a manager, the recovery key listed in the vault's member list (its maker's key checked) and the vault key
/// wrapped to it.
fn turn_on(remote: &mut Remote, client: &mut VaultClient, vault_id: &str, key: &str) -> Result<(), Error> {
    open_key(remote, client)?;
    let keys = recovery_keys(remote)?;
    let chosen = match key {
        "" => match keys.as_slice() {
            [one] => one.clone(),
            _ => return Err(Error::new("Name the recovery key with --key")),
        },
        _ => keys
            .into_iter()
            .find(|row| text(row, "recoveryKeyId") == key)
            .ok_or_else(|| Error::new("No such recovery key"))?,
    };
    let vault = remote.get(&format!("/vaults/{}", segment(vault_id)), &[])?;
    let key_checks = checks(remote)?;
    let version = vault["vault"]["keyVersion"].as_u64().unwrap_or(0);
    let wrap = vault["wraps"]
        .as_array()
        .and_then(|wraps| wraps.iter().find(|wrap| wrap["key_version"].as_u64() == Some(version)))
        .cloned()
        .ok_or_else(|| Error::new("You hold no wrap of this vault's current key version"))?;
    let path = super::state::state_file()?;
    let mut state = super::state::State::read(&path);
    let opened = client
        .call(
            "vault_key_open",
            json!({ "entries": vault["entries"], "key_checks": key_checks,
                    "remembered": state.remembered(remote.base(), vault_id), "wrap": wrap }),
        )
        .map_err(vault_err)?;
    let recovery = recovery_keys_arg(&chosen);
    let member = client
        .call(
            "recovery_member",
            json!({ "record": chosen["record"], "maker_public": chosen["makerPublic"], "key_checks": key_checks }),
        )
        .map_err(|err| {
            Error::new(format!(
                "{err}: check the key of {}, who made the recovery key, first (moqui vault key check)",
                shown_field(&chosen["record"], "maker_user_id")
            ))
        })?;
    let entries = vault["entries"].as_array().cloned().unwrap_or_default();
    let latest = entries.last().cloned().unwrap_or(Value::Null);
    let mut members = latest["members"].as_array().cloned().unwrap_or_default();
    members.push(member.clone());
    let entry = client
        .call(
            "key_version_next",
            json!({ "entries": entries, "members": members, "version": version,
                    "revision": latest["revision"].as_u64().unwrap_or(0) + 1, "key_checks": key_checks,
                    "recovery_keys": recovery }),
        )
        .map_err(vault_err)?;
    let wrap = client
        .call(
            "vault_key_wrap_member",
            json!({ "vault_id": vault_id, "key_version": version, "member_user_id": member["user_id"],
                    "member_key_id": member["key_id"], "member_public": member["public"], "key_checks": key_checks,
                    "recovery_keys": recovery }),
        )
        .map_err(vault_err)?;
    remote.post(
        &format!("/vaults/{}/members", segment(vault_id)),
        &json!({ "expectedRevision": vault["vault"]["revision"], "entry": entry, "wrap": wrap }),
    )?;
    state.remember(remote.base(), vault_id, &opened["remembered"]);
    state.write(&path)?;
    println!(
        "Recovery is on for {vault_id} with recovery key {}.",
        shown_field(&chosen, "recoveryKeyId")
    );
    Ok(())
}

/// A POST that asks for a new sign-in once when the server wants a recent one (a recovery waits for other holders).
fn post_recent(remote: &mut Remote, user: &str, path: &str, body: &Value) -> Result<Value, Error> {
    match remote.post(path, body) {
        Err(err) if err.to_string().contains("reauthRequired") => {
            eprintln!("Your sign-in is no longer recent: sign in again.");
            sign_in(remote, user)?;
            remote.post(path, body)
        }
        other => other,
    }
}

/// As [`post_recent`], for the session of a recovery: once the shares are in, its wrap needs a recent sign-in.
fn get_recent(remote: &mut Remote, user: &str, path: &str) -> Result<Value, Error> {
    match remote.get(path, &[]) {
        Err(err) if err.to_string().contains("reauthRequired") => {
            eprintln!("The shares are in, and your sign-in is no longer recent: sign in again.");
            sign_in(remote, user)?;
            remote.get(path, &[])
        }
        other => other,
    }
}

/// `start`: as a holder, recover the vault to the member's current personal key, which this user has checked.
fn start(
    remote: &mut Remote,
    client: &mut VaultClient,
    user: &str,
    vault_id: &str,
    username: &str,
    key: &str,
) -> Result<(), Error> {
    open_key(remote, client)?;
    let me = remote.get("/personalKey", &[])?;
    let chosen = chosen_key(remote, &text(&me, "userId"), key)?;
    let held = holder_of(&chosen, &text(&me, "userId"))
        .map(|holder| holder["held"].clone())
        .ok_or_else(|| Error::new("You hold no share of this recovery key"))?;
    let subject = remote.get("/publicKey", &[("username", username)])?;
    if subject["hasKey"] != json!(true) {
        return Err(Error::new(format!(
            "{username} has no personal vault key: they make a new one first"
        )));
    }
    println!(
        "{username}'s new key fingerprint:\n  {}",
        shown_field(&subject, "fingerprint")
    );
    let session_id = new_id("rs");
    let session = client
        .call(
            "recovery_session_start",
            json!({ "session_id": session_id, "record": chosen["record"], "maker_public": chosen["makerPublic"],
                    "held": held, "vault_id": vault_id, "subject_user_id": subject["userId"],
                    "subject_key_id": subject["personalKeyId"], "subject_public": subject["public"],
                    "key_checks": checks(remote)? }),
        )
        .map_err(|err| {
            Error::new(format!(
                "{err} (check {username}'s new key first: moqui vault key check)"
            ))
        })?;
    post_recent(remote, user, "/recoveries", &json!({ "session": session }))?;
    let needed = chosen["record"]["k"].as_u64().unwrap_or(2).saturating_sub(1);
    println!("Recovery {session_id} started: {needed} other holders run  moqui vault recovery share {session_id}");
    println!("Waiting for their shares (keep this running; its key is only in this process)...");
    let path = format!("/recoveries/{}", segment(&session_id));
    let began = Instant::now();
    let mut told = Vec::new();
    let open = loop {
        let open = get_recent(remote, user, &path)?;
        // the server sends the recovery key's wrap once the shares that count are enough
        if open["recoveryWrap"].is_object() {
            break open;
        }
        let not_counted: Vec<String> = open["notCounted"]
            .as_array()
            .map(|ids| ids.iter().filter_map(Value::as_str).map(shown).collect())
            .unwrap_or_default();
        for holder in not_counted.iter().filter(|holder| !told.contains(*holder)) {
            println!(
                "The share of {holder} does not count: they no longer hold VAULT_RECOVERY. Another holder is needed."
            );
        }
        let given = open["deliveries"].as_array().map_or(0, Vec::len);
        let count = given.saturating_sub(not_counted.len());
        told = not_counted;
        if began.elapsed() > WAIT {
            return Err(Error::new(format!(
                "{count} of {needed} shares after 30 minutes: start the recovery again"
            )));
        }
        std::thread::sleep(POLL);
    };
    let key_checks = checks(remote)?;
    client
        .call(
            "recovery_combine",
            json!({ "session_id": session_id, "record": open["record"], "maker_public": open["makerPublic"],
                    "held": open["held"], "deliveries": open["deliveries"], "key_checks": key_checks }),
        )
        .map_err(vault_err)?;
    client
        .call(
            "recovery_open_vault",
            json!({ "entries": open["entries"], "key_checks": key_checks,
                    "session_id": session_id, "wrap": open["recoveryWrap"] }),
        )
        .map_err(vault_err)?;
    let rekeyed = client
        .call(
            "recovery_rekey",
            json!({ "session_id": session_id, "entries": open["entries"], "key_checks": key_checks }),
        )
        .map_err(vault_err)?;
    post_recent(
        remote,
        user,
        &format!("{path}/complete"),
        &json!({ "expectedRevision": open["revision"], "entry": rekeyed["entry"], "wrap": rekeyed["wrap"],
                 "rewraps": rekeyed["rewraps"] }),
    )?;
    println!("Recovered: {username} opens {vault_id} with their new key. Every member was told.");
    // this client held the whole recovery key: offer a new one, split to the same holders, which managers list in place
    // of the used one (moqui vault recovery replace)
    let again = ask(
        "This client held the whole recovery key: make a new one for the same holders now? [y/N]",
        false,
    )?;
    if matches!(again.trim(), "y" | "Y" | "yes") {
        let ids: Vec<String> = chosen["holders"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|holder| text(holder, "userId"))
            .collect();
        let named: Vec<(&str, &str)> = ids.iter().map(|id| ("userId", id.as_str())).collect();
        let k = chosen["record"]["k"].as_u64().unwrap_or(2);
        let new_key = make(remote, client, k, &text(&chosen, "userGroupId"), &named)?;
        println!("Managers of the vaults that list the used key now run  moqui vault recovery replace <vaultId> --key {new_key}");
    }
    Ok(())
}

/// `share`: as another holder, the session shown (vault, member, new key) and, on a yes, this holder's share sealed to
/// it.
fn share(remote: &mut Remote, client: &mut VaultClient, session_id: &str) -> Result<(), Error> {
    let sessions = remote.get("/recoveries", &[])?;
    let row = sessions["sessionList"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| text(row, "recoverySessionId") == session_id))
        .cloned()
        .ok_or_else(|| Error::new(format!("No open recovery {session_id} of a recovery key you hold")))?;
    let session = &row["session"];
    println!(
        "Recovery {session_id}: vault {} for {}, to their new key\n  {}\nstarted by {}.",
        shown_field(session, "vault_id"),
        shown_field(session, "subject_user_id"),
        shown_field(&row, "subjectFingerprint"),
        shown_field(session, "holder_user_id")
    );
    let yes = ask("Seal your share to this recovery? [y/N]", false)?;
    if !matches!(yes.trim(), "y" | "Y" | "yes") {
        return Err(Error::new("No share sealed"));
    }
    open_key(remote, client)?;
    let me = remote.get("/personalKey", &[])?;
    let chosen = chosen_key(remote, &text(&me, "userId"), &text(session, "recovery_key_id"))?;
    let held = holder_of(&chosen, &text(&me, "userId"))
        .map(|holder| holder["held"].clone())
        .ok_or_else(|| Error::new("You hold no share of this recovery key"))?;
    let sealed = client
        .call(
            "recovery_share_deliver",
            json!({ "record": chosen["record"], "maker_public": chosen["makerPublic"], "held": held,
                    "session": session, "session_holder_public": row["holderPublic"], "session_holder": row["holderShare"],
                    "key_checks": checks(remote)? }),
        )
        .map_err(|err| {
            Error::new(format!(
                "{err} (check the keys of {}, of the member recovered and of the recovery key's maker first: moqui vault key check)",
                shown_field(session, "holder_user_id")
            ))
        })?;
    remote.post(
        &format!("/recoveries/{}/shares", segment(session_id)),
        &json!({ "share": sealed }),
    )?;
    println!("Your share is sealed to recovery {session_id}.");
    Ok(())
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
