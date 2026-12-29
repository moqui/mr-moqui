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

//! Which OS account each user's host sessions run as, where `terminal@run-as` is `person` (plans/archive/Terminal-Fancy2.md
//! §4.6): a `moqui.terminal.TerminalOsAccount` row each, kept on System › Terminal Sessions by an administrator (the
//! System app's update) who also holds `TERMINAL_HOST`. The row only names the account: whether the server may start
//! programs as it is the root-owned `/etc/moqui/run-as.conf`'s to say ([`super::runas`]).

use std::collections::BTreeMap;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::{to_plain_string, Value};

use super::access::HOST_PERMISSION;
use super::services::{answer, refuse, text, user_id_of, usernames_of, Out};

const ENTITY: &str = "moqui.terminal.TerminalOsAccount";

pub(super) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, find_terminal_os_accounts)?;
    moqui_core::rust_service!(map, store_terminal_os_account)?;
    moqui_core::rust_service!(map, expire_terminal_os_account)?;
    Ok(())
}

/// An administrator who may keep the accounts: the System app's `action`, and `TERMINAL_HOST`.
fn may_keep(action: &str) -> bool {
    moqui_core::user::authorize_own("AT_XML_SCREEN", "component://tools/screen/System.xml", action).is_ok()
        && moqui_core::user::has_permission(HOST_PERMISSION).unwrap_or(false)
}

fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// `find#TerminalOsAccounts`: the users' accounts in force, each with the username its account has now.
pub fn find_terminal_os_accounts(_parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    if !may_keep("view") {
        return refuse("notAllowed", "Not allowed");
    }
    let rows = facade
        .find(ENTITY)?
        .eq("thruDate", Value::Null)
        .disable_authz()
        .list()?;
    let rows: Vec<BTreeMap<&str, String>> = rows
        .values()
        .iter()
        .map(|row| {
            let text = |key: &str| row.get(key).map(to_plain_string).unwrap_or_default();
            BTreeMap::from([
                ("userId", text("userId")),
                ("osUsername", text("osUsername")),
                ("fromDate", text("fromDate")),
            ])
        })
        .collect();
    let ids: Vec<String> = rows.iter().map(|row| row["userId"].clone()).collect();
    let names = usernames_of(facade, &ids);
    let mut listed: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "userId": row["userId"],
                "username": names.get(&row["userId"]).cloned().unwrap_or_default(),
                "osUsername": row["osUsername"],
                "fromDate": row["fromDate"],
            })
        })
        .collect();
    listed.sort_by(|a, b| a["username"].as_str().cmp(&b["username"].as_str()));
    answer("accounts", &serde_json::Value::Array(listed))
}

/// The id of the account the form names by its username now, or the refusal.
fn named_user(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Result<(String, String), Out> {
    let username = text(parameters, "username");
    match user_id_of(facade, &username) {
        Some(user_id) => Ok((user_id, username)),
        None => Err(refuse("badUser", "No such user")),
    }
}

/// Whether a person's host sessions may run as the OS account of this name: one that reads as a name, and never root.
pub(crate) fn os_account_ok(name: &str) -> bool {
    name_ok(name) && name != "root"
}

/// `store#TerminalOsAccount`: the host sessions of the account `username` names now run as `osUsername` from now on.
/// The row is the account's (by its id), so a later change of the username keeps it and another account given the old
/// username does not get it.
pub fn store_terminal_os_account(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    if !may_keep("update") {
        return refuse("notAllowed", "Not allowed");
    }
    let os_username = text(parameters, "osUsername");
    if text(parameters, "username").is_empty() || !os_account_ok(&os_username) {
        return refuse(
            "badAccount",
            "Name a user and an OS account (letters, digits, . _ -; never root)",
        );
    }
    let (user_id, username) = match named_user(parameters, facade) {
        Ok(named) => named,
        Err(refused) => return refused,
    };
    // the administrator is checked above; the rows are the terminal's own
    let _authz = moqui_core::context::ExecutionContext::with_current(|ec| ec.disable_authz());
    let existing = facade
        .find(ENTITY)?
        .eq("userId", Value::string(&user_id))
        .disable_authz()
        .one()?;
    let creating = existing.is_none();
    let mut row = match existing {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(ENTITY)?;
            row.set("userId", Value::string(&user_id));
            row
        }
    };
    row.set("osUsername", Value::string(&os_username));
    row.set("fromDate", moqui_core::user::now_value());
    row.set("thruDate", Value::Null);
    if creating {
        row.create(facade)?;
    } else {
        row.update(facade)?;
    }
    tracing::info!("terminal: {username}'s ({user_id}) host sessions run as the OS account {os_username} from now on");
    Ok(BTreeMap::new())
}

/// `expire#TerminalOsAccount`: the account `username` names has no OS account from now on, so no host session where
/// run-as is person.
pub fn expire_terminal_os_account(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    if !may_keep("update") {
        return refuse("notAllowed", "Not allowed");
    }
    let (user_id, username) = match named_user(parameters, facade) {
        Ok(named) => named,
        Err(refused) => return refused,
    };
    let _authz = moqui_core::context::ExecutionContext::with_current(|ec| ec.disable_authz());
    if let Some(mut row) = facade
        .find(ENTITY)?
        .eq("userId", Value::string(&user_id))
        .eq("thruDate", Value::Null)
        .disable_authz()
        .one()?
    {
        row.set("thruDate", moqui_core::user::now_value());
        row.update(facade)?;
    }
    tracing::info!("terminal: {username} ({user_id}) has no OS account from now on");
    Ok(BTreeMap::new())
}
