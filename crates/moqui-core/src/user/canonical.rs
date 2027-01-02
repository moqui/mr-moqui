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

//! Canonical usernames (plans/archive/Sealed-Secrets.md §3.6, S7b): one form of a username for every sign-in path, so `Bob`,
//! `bob ` and `ｂｏｂ` are one account and no two accounts have one form.
//!
//! The form is Unicode NFKC, trimmed, then case folded (Rust's lowercase mapping), and NFKC again, since a lowercase
//! mapping may leave text that is not in NFKC. `UserAccount.canonicalUsername` holds it, unique; the
//! `UserAccountCanonicalUsername` rule (`Security.eecas.xml`) sets it on each write that gives a username and refuses a
//! name whose form another account has; a write of other fields, or of the form alone, leaves the form as it is. Accounts loaded before the rule whose names give one form (data from before S7b, a
//! seed or install load) keep no form: they are found by their exact username, as before, until an administrator
//! renames all but one of them ([`collisions`]); the server starts either way, since a visitor who registers a name
//! must never be able to stop it.

use std::collections::BTreeMap;

use moqui_db::sql::Condition;
use moqui_lib::object::{to_plain_string, Value};
use unicode_normalization::UnicodeNormalization;

use crate::context::{Error, ExecutionContext};
use crate::entity::{EntityFacade, EntityValue};

const USER_ACCOUNT: &str = "moqui.security.UserAccount";
/// The column that holds the canonical form.
pub const CANONICAL: &str = "canonicalUsername";

/// The canonical form of a username: NFKC, trimmed, case folded.
#[must_use]
pub fn canonical_username(raw: &str) -> String {
    let folded = raw.trim().nfkc().collect::<String>().to_lowercase();
    folded.nfkc().collect::<String>().trim().to_string()
}

/// Whether two usernames have one canonical form: the compare of a username a client gave with an account's.
#[must_use]
pub fn same_username(left: &str, right: &str) -> bool {
    canonical_username(left) == canonical_username(right)
}

/// The account of `username`: the one whose canonical form it has, else the one of exactly that username (an account
/// of a colliding name keeps no form, and is found only so). Through the entity cache when `cached`.
///
/// # Errors
///
/// The account cannot be read.
pub fn find_account(facade: &EntityFacade, username: &str, cached: bool) -> Result<Option<EntityValue>, Error> {
    let canonical = canonical_username(username);
    if !canonical.is_empty() {
        let found = facade
            .find(USER_ACCOUNT)?
            .eq(CANONICAL, Value::string(&canonical))
            .use_cache(cached)
            .one()?;
        if found.is_some() {
            return Ok(found);
        }
    }
    let found = facade
        .find(USER_ACCOUNT)?
        .eq("username", Value::string(username))
        .use_cache(cached)
        .one()?;
    if let Some(account) = found.as_ref().filter(|account| text(account, CANONICAL).is_empty()) {
        adopt(facade, account);
    }
    Ok(found)
}

/// Give an account found by its exact username, which has no canonical form yet (data from before the rule), its form
/// when no other account has it: its next sign-in then finds it by the form. One that collides keeps none. Tolerant:
/// what cannot be read or written is logged, and the sign-in goes on.
fn adopt(facade: &EntityFacade, account: &EntityValue) {
    let user_id = text(account, "userId");
    let canonical = canonical_username(&text(account, "username"));
    if canonical.is_empty() {
        return;
    }
    // a fenced (read-only) render or tool signs in without writing: the form waits for a sign-in that may write
    if crate::entity::fence::active() {
        return;
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let adopted = others_with_form(facade, &canonical, &user_id).and_then(|others| {
        if others.is_empty() {
            set_form(facade, &user_id, Some(&canonical)).map(|()| true)
        } else {
            Ok(false)
        }
    });
    match adopted {
        Ok(true) => tracing::debug!("Usernames: account {user_id} was given its canonical form at its sign-in"),
        Ok(false) => {}
        Err(err) => tracing::warn!("Usernames: the canonical form of account {user_id} was not set: {err}"),
    }
}

/// The accounts other than `user_id` whose username gives `canonical`: those that hold the form, and those that hold
/// none (loaded before the rule, or colliding) whose name gives it.
fn others_with_form(facade: &EntityFacade, canonical: &str, user_id: &str) -> Result<Vec<EntityValue>, Error> {
    let mut others: Vec<EntityValue> = facade
        .find(USER_ACCOUNT)?
        .eq(CANONICAL, Value::string(canonical))
        .use_cache(false)
        .list()?
        .iter()
        .filter(|row| text(row, "userId") != user_id)
        .cloned()
        .collect();
    others.extend(
        facade
            .find(USER_ACCOUNT)?
            .condition(Condition::is_null(CANONICAL))
            .use_cache(false)
            .list()?
            .iter()
            .filter(|row| text(row, "userId") != user_id && canonical_username(&text(row, "username")) == canonical)
            .cloned(),
    );
    Ok(others)
}

/// The rule's check of a write of `username` for the account `user_id` (empty on a create whose id is not made yet):
/// the canonical form to store, or none when the name collides with another account's during a seed or install load,
/// which is kept as data from before the rule is: every account of that form then keeps no form, so each is found by
/// its exact username. Outside such a load a name whose form another account has is refused.
///
/// # Errors
///
/// Another account has the name's canonical form, or the accounts cannot be read or written.
pub fn claim(facade: &EntityFacade, user_id: &str, username: &str) -> Result<Option<String>, Error> {
    let canonical = canonical_username(username);
    if canonical.is_empty() {
        return Ok(None);
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    // the account's own username given again (a form that sends every field): its form stays as it is, so an account
    // of a colliding name, which keeps none, is not refused its own name
    if !user_id.is_empty() {
        let stored = facade
            .find(USER_ACCOUNT)?
            .eq("userId", Value::string(user_id))
            .use_cache(false)
            .one()?;
        if let Some(stored) = stored.filter(|row| text(row, "username") == username) {
            let form = text(&stored, CANONICAL);
            return Ok((!form.is_empty()).then_some(form));
        }
    }
    // XMPP reads a localpart beginning with + as a phone number's (plans/archive/JMP-Chat.md D-J3): a new or changed username
    // never begins so, and an account that has one keeps it (its own name, above), which System's readiness names
    if canonical.starts_with('+') {
        return Err(Error::new(format!(
            "The username {username} begins with +, which an XMPP address reads as a phone number's: choose another"
        )));
    }
    // a name that reads like another with a character in it that draws nothing: a new or changed username has none. The
    // form keeps them, so an account that has such a name still signs in; find#UsernameCollisions lists it
    if hidden_in(username) && !crate::entity::load_feed::seed_load_running() {
        let shown: String = moqui_lib::visible::mark(username.trim(), &mut moqui_lib::visible::Hidden::default())
            .chars()
            .map(|ch| match ch {
                _ if blank(ch) => format!("<U+{:04X}>", u32::from(ch)),
                _ => ch.to_string(),
            })
            .collect();
        return Err(Error::new(format!(
            "The username {shown} has characters in it that are not seen: choose one without them"
        )));
    }
    fill_once(facade);
    let others = others_with_form(facade, &canonical, user_id)?;
    if others.is_empty() {
        return Ok(Some(canonical));
    }
    if !crate::entity::load_feed::seed_load_running() {
        return Err(Error::new(format!(
            "The username {username} is taken: another account has it, in another case or form"
        )));
    }
    tracing::warn!(
        "Usernames: {username} gives the form of {} other account(s) ({}): none of them keeps a canonical form, so \
         each signs in by its exact username until all but one are renamed",
        others.len(),
        others
            .iter()
            .map(|row| text(row, "username"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for other in others.iter().filter(|row| !text(row, CANONICAL).is_empty()) {
        clear_form(facade, &text(other, "userId"))?;
    }
    Ok(None)
}

/// Whether `username` has a character in it that its reader does not see. Those that the writing of a language needs
/// between two letters do not count ([`moqui_lib::visible::visible_text`]), nor does white space at its ends, which the
/// form has not.
fn hidden_in(username: &str) -> bool {
    !username.bytes().all(|byte| matches!(byte, b' '..=b'~'))
        && (username.trim().contains(blank) || moqui_lib::visible::visible_text(username).1 > 0)
}

/// What a text may have, and [`moqui_lib::visible::visible_text`] so does not count, but a name not, where it reads as a
/// space or as nothing: a tab, the end of a line, a control character, the blank of Braille.
fn blank(ch: char) -> bool {
    ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}' | '\u{2800}')
}

/// The accounts whose usernames have hidden characters, as the first look of this process found them.
#[derive(Default)]
struct HiddenNames(Option<Vec<String>>);

/// The accounts (id and username) whose username has a character in it that is not seen: from before [`claim`] refused
/// one, or loaded so by a seed or install load. Every account is read once in this process, since no other write makes
/// one; after that only those found then are.
///
/// # Errors
///
/// The accounts cannot be read.
pub fn hidden_usernames(facade: &EntityFacade) -> Result<Vec<(String, String)>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let find = || -> Result<_, Error> {
        Ok(facade
            .find(USER_ACCOUNT)?
            .select_field("userId")
            .select_field("username")
            .order_by("userId", false)
            .use_cache(false))
    };
    let named = |row: &EntityValue| (text(row, "userId"), text(row, "username"));
    if let Some(ids) = facade.with_slot_read(HiddenNames::default, |names| names.0.clone()) {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = find()?
            .condition(Condition::is_in("userId", ids.iter().map(Value::string).collect()))
            .list()?;
        return Ok(rows.iter().map(named).filter(|(_, name)| hidden_in(name)).collect());
    }
    let mut found = Vec::new();
    let mut rows = find()?.iterator()?;
    while let Some(row) = rows.next_value()? {
        let account = named(&row);
        if hidden_in(&account.1) {
            found.push(account);
        }
    }
    rows.close()?;
    let ids = found.iter().map(|(user_id, _)| user_id.clone()).collect();
    facade.with_slot(HiddenNames::default, |names| names.0 = Some(ids));
    Ok(found)
}

/// Fill the forms of the accounts from before the rule once in this process, at the first claim of a name: after it
/// the accounts with no form are only those of colliding names, so a claim's look at them reads a few rows, not every
/// account of an upgraded database. Tolerant, as [`fill`]; what it did not fill is filled at each account's sign-in.
fn fill_once(facade: &EntityFacade) {
    static FILLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !FILLED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        fill(facade);
    }
}

/// What [`fill`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FillReport {
    /// Accounts given their canonical form.
    pub filled: usize,
    /// Accounts left with none: their name gives another account's form.
    pub colliding: usize,
    /// Accounts that could not be read or written (logged).
    pub failed: usize,
}

/// Give each account that has no canonical form its form, where no other account has it: data from before the rule
/// (`IdentityServices.fill#CanonicalUsernames`; an account not filled so gets its form at its next sign-in). An account whose form another has keeps none, and so does the other. Failure tolerant:
/// one account that cannot be written is logged and the rest go on.
pub fn fill(facade: &EntityFacade) -> FillReport {
    let mut report = FillReport::default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let unfilled = match facade
        .find(USER_ACCOUNT)
        .and_then(|find| find.condition(Condition::is_null(CANONICAL)).use_cache(false).list())
    {
        Ok(rows) => rows,
        Err(err) => {
            // a database with no account table yet (a facade opened before its first load) has nothing to fill
            tracing::debug!("Usernames: the accounts with no canonical form were not read: {err}");
            return report;
        }
    };
    // the unfilled accounts by form, to find the ones that collide among themselves
    let mut by_form: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for row in unfilled.iter() {
        let username = text(row, "username");
        let canonical = canonical_username(&username);
        if !canonical.is_empty() {
            by_form
                .entry(canonical)
                .or_default()
                .push((text(row, "userId"), username));
        }
    }
    for (canonical, accounts) in by_form {
        let holders = match facade
            .find(USER_ACCOUNT)
            .and_then(|find| find.eq(CANONICAL, Value::string(&canonical)).use_cache(false).list())
        {
            Ok(rows) => rows,
            Err(err) => {
                tracing::error!("Usernames: the accounts of the form {canonical} were not read: {err}");
                report.failed += accounts.len();
                continue;
            }
        };
        if accounts.len() == 1 && holders.is_empty() {
            match set_form(facade, &accounts[0].0, Some(&canonical)) {
                Ok(()) => report.filled += 1,
                Err(err) => {
                    tracing::error!("Usernames: the canonical form of {} was not set: {err}", accounts[0].1);
                    report.failed += 1;
                }
            }
            continue;
        }
        // a collision: every account of the form keeps none
        report.colliding += accounts.len() + holders.len();
        for holder in holders.iter() {
            if let Err(err) = clear_form(facade, &text(holder, "userId")) {
                tracing::error!(
                    "Usernames: the canonical form of {} was not cleared: {err}",
                    text(holder, "username")
                );
                report.failed += 1;
            }
        }
        tracing::warn!(
            "Usernames: {} accounts give the form {canonical} ({}): each signs in by its exact username until all but \
             one are renamed",
            accounts.len() + holders.len(),
            accounts
                .iter()
                .map(|(_, username)| username.clone())
                .chain(holders.iter().map(|row| text(row, "username")))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if report.filled > 0 || report.colliding > 0 {
        tracing::info!(
            "Usernames: {} accounts given their canonical form, {} left without one (a colliding name)",
            report.filled,
            report.colliding
        );
    }
    report
}

/// The accounts whose usernames give one canonical form, by form: each group signs in by exact username until all but
/// one of its accounts are renamed. Empty when the core's lookup by canonical form serves every account.
///
/// # Errors
///
/// The accounts cannot be read.
pub fn collisions(facade: &EntityFacade) -> Result<BTreeMap<String, Vec<(String, String)>>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut by_form: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for row in facade
        .find(USER_ACCOUNT)?
        .condition(Condition::is_null(CANONICAL))
        .use_cache(false)
        .list()?
        .iter()
    {
        let username = text(row, "username");
        let canonical = canonical_username(&username);
        if !canonical.is_empty() {
            by_form
                .entry(canonical)
                .or_default()
                .push((text(row, "userId"), username));
        }
    }
    let mut groups = BTreeMap::new();
    for (canonical, mut accounts) in by_form {
        for holder in facade
            .find(USER_ACCOUNT)?
            .eq(CANONICAL, Value::string(&canonical))
            .use_cache(false)
            .list()?
            .iter()
        {
            accounts.push((text(holder, "userId"), text(holder, "username")));
        }
        if accounts.len() > 1 {
            groups.insert(canonical, accounts);
        }
    }
    Ok(groups)
}

/// The rule's check of a write that gives `canonicalUsername` without the username: the form given must be the
/// computed form of the account's username, or null (an account of a colliding name keeps none). Only the framework
/// writes the form so; a form that is not its username's would let the account be found by another's name.
///
/// # Errors
///
/// The form given is not the username's.
pub fn assert_form_of(username: &str, given: &str) -> Result<(), Error> {
    if given.is_empty() || given == canonical_username(username) {
        return Ok(());
    }
    Err(Error::new("canonicalUsername is set only from the account's username"))
}

fn set_form(facade: &EntityFacade, user_id: &str, canonical: Option<&str>) -> Result<(), Error> {
    let mut value = facade.make_value(USER_ACCOUNT)?;
    value.set("userId", Value::string(user_id));
    value.set(CANONICAL, canonical.map_or(Value::Null, Value::string));
    value.update(facade)?;
    Ok(())
}

fn clear_form(facade: &EntityFacade, user_id: &str) -> Result<(), Error> {
    set_form(facade, user_id, None)
}

fn text(row: &EntityValue, name: &str) -> String {
    row.get(name).map(to_plain_string).unwrap_or_default()
}

#[cfg(test)]
#[path = "canonical_tests.rs"]
mod tests;
