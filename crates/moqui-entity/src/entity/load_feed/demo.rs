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
//! Demo data on a production instance. The accounts in it have passwords that anyone can read in the program's files, so a
//! load of it says so, naming them, and goes on only when it is confirmed: by the load itself
//! ([`DemoData::Confirmed`]) or by the conf of a server made to be a demo (`tools@demo-data-confirmed`).

use std::cell::Cell;
use std::collections::BTreeSet;

use moqui_lib::error::Error;
use moqui_lib::object::to_plain_string;

use super::check::{survey_with, surveying};
use super::loader::{skip_type, Record};
use super::{DataFileService, LoadOptions};
use crate::entity::sensitive::{is_user_account_entity, USER_ACCOUNT_SECRET_FIELDS};

/// The data type of demo data.
const DEMO: &str = "demo";

/// How many accounts a warning names; the rest it counts.
const NAMED_ACCOUNTS: usize = 25;

/// What a load does with demo data on an instance whose purpose is production. Elsewhere it loads as any other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DemoData {
    /// A file or text of demo data fails with a message that says it is not confirmed.
    #[default]
    Ask,
    /// Whoever asked for the load confirmed it.
    Confirmed,
    /// Left out, and the rest loads: the first start of a server, which nobody can be asked at.
    LeftOut,
}

/// What a load would put into a production instance as demo data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DemoSurvey {
    /// The load has demo data.
    pub found: bool,
    /// The usernames of the accounts that get a password from it.
    pub accounts: BTreeSet<String>,
}

impl DemoSurvey {
    /// The warning to show before the load: what it would do and the accounts by name.
    #[must_use]
    pub fn warning(&self) -> String {
        let mut text = "The purpose of this instance is production, and the load has demo data.".to_string();
        if !self.accounts.is_empty() {
            let named: Vec<&str> = self.accounts.iter().take(NAMED_ACCOUNTS).map(String::as_str).collect();
            let more = self.accounts.len().saturating_sub(named.len());
            text.push_str(" Anyone can sign in with the published passwords of its accounts: ");
            text.push_str(&named.join(", "));
            if more > 0 {
                text.push_str(&format!(" and {more} more"));
            }
            text.push('.');
        }
        text
    }
}

thread_local! {
    static CONFIRMED: Cell<bool> = const { Cell::new(false) };
}

/// While it lives, the demo data that this thread loads is confirmed: for a load whose options its caller does not make
/// (a component's).
pub struct ConfirmedLoads(bool);

impl ConfirmedLoads {
    #[must_use]
    pub fn enter() -> Self {
        Self(CONFIRMED.with(|slot| slot.replace(true)))
    }
}

impl Drop for ConfirmedLoads {
    fn drop(&mut self) {
        CONFIRMED.with(|slot| slot.set(self.0));
    }
}

/// Whether demo data needs a confirmation on this instance.
fn asks() -> bool {
    let setting = crate::hooks::get().conf_setting;
    !CONFIRMED.with(Cell::get)
        && setting("instance", "purpose") == "production"
        && setting("tools", "demo-data-confirmed") != "true"
}

/// Whether data of `file_type` is read: it is of a type the load asks for, and for demo data on a production instance the
/// load is confirmed. In a survey only demo data is read.
pub(super) fn takes_type(location: &str, file_type: Option<&str>, options: &LoadOptions) -> Result<bool, Error> {
    if skip_type(file_type, &options.data_types) {
        return Ok(false);
    }
    let demo = file_type == Some(DEMO);
    if surveying(|survey| survey.found |= demo) {
        return Ok(demo);
    }
    if !demo || options.demo_data == DemoData::Confirmed || super::check::checking() || !asks() {
        return Ok(true);
    }
    if options.demo_data == DemoData::LeftOut {
        return Ok(false);
    }
    Err(Error::new(format!(
        "{location} has demo data, which a production instance loads only when the load is confirmed"
    )))
}

/// What demo data `read`, the load with `options`, would put into this production instance; `None` when nothing has to be
/// confirmed. It reads the files of the load and writes nothing.
///
/// # Errors
///
/// When a text or location of the load cannot be read.
pub fn demo_data_to_confirm<R>(
    options: &LoadOptions,
    read: impl FnOnce() -> Result<R, Error>,
) -> Result<Option<DemoSurvey>, Error> {
    if options.demo_data == DemoData::Confirmed || skip_type(Some(DEMO), &options.data_types) || !asks() {
        return Ok(None);
    }
    let survey = survey_with(read)?;
    Ok(Some(survey).filter(|survey| survey.found))
}

/// Note the accounts that get a password in `record` and the records in it.
pub(super) fn note_accounts(record: &Record, accounts: &mut BTreeSet<String>) {
    let password = |name: &str| USER_ACCOUNT_SECRET_FIELDS.contains(&name);
    if is_user_account_entity(&record.entity) && record.fields.keys().any(|name| password(name)) {
        accounts.extend(record.fields.get("username").map(to_plain_string));
    }
    for child in &record.children {
        note_accounts(child, accounts);
    }
}

/// Note the account that a service element makes with a password.
pub(super) fn note_service(service: &DataFileService, accounts: &mut BTreeSet<String>) {
    if service.parameters.contains_key("newPassword") {
        accounts.extend(service.parameters.get("username").cloned());
    }
}
