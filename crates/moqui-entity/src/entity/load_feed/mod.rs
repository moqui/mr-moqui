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

//! Entity ECA match, the entity data loader, and the `DataFeedPending` insert.
//!
//! Matching ECA rules run their conditions and actions (`service::run_matched_eca`), and data-file
//! service elements are called through `service::run_data_file_service` and also recorded here.
//! Feed receive and delete service names are recorded, and `service::schedule_feed_receive` hands
//! the pending rows to a service worker after commit. Documents are indexed only when search is attached.

mod check;
mod csv;
mod demo;
mod eca;
mod feed;
mod json;
mod loader;
mod locations;
mod pull;
mod restore;
mod rows;
mod xml;
mod zip;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;

use super::facade::EntityFacade;

pub use check::{
    check_entity_data, check_entity_record, check_entity_xml_text, check_info_limited, check_info_with, check_with,
    list_with, CheckResult,
};
pub use demo::{demo_data_to_confirm, ConfirmedLoads, DemoData, DemoSurvey};
#[cfg(any(test, feature = "test-support"))]
pub use eca::add_eca_rules;
pub use eca::{
    eca_rule_count, eca_rules, first_condition, is_kept_under_load, is_security_check, match_rules, reload_eca_rules,
    reload_eca_rules_with, EcaRule,
};
pub(crate) use eca::{match_rules_with, EcaIndex};
pub(super) use feed::clear_frame_touches;
pub use feed::register_feed_insert;
pub(crate) use feed::{feed_reads_rows, feed_wants_old, note_creates, note_touch};
pub use loader::{
    convert_entity_fields, is_restricted_entity, load_entity_data, load_entity_text, load_entity_xml_text,
    location_in_components, seed_load_running, take_kept_accounts,
};
pub use locations::{component_data_locations, data_directory_locations, data_types_of};
pub use rows::{data_rows, DataRow};

/// A data-file service element. It is called as it is read, and kept here for [`data_file_services`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataFileService {
    pub name: String,
    pub location: String,
    pub parameters: BTreeMap<String, String>,
}

/// A real-time feed's receive and delete service names, recorded as feed rows are inserted. A service worker calls them after commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedServiceNames {
    pub data_feed_id: String,
    pub receive_service: String,
    pub delete_service: String,
}

/// Filters and write mode for [`load_entity_data`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadOptions {
    pub data_types: Vec<String>,
    pub components: Vec<String>,
    pub only_create: bool,
    pub dummy_fks: bool,
    pub disable_fk_create: bool,
    /// Transaction timeout for each data file (one transaction per file). `None` uses 600 seconds.
    pub timeout: Option<std::time::Duration>,
    /// Java `restrictSensitiveEntities`: refuse every record, root or nested, whose entity is a
    /// restricted entity ([`is_restricted_entity`]). Here service elements are refused too, a hardening beyond the Java, which ran
    /// them and checked only root and CSV entity names. So is a `UserAccount` record that sets a password field
    /// (plans/archive/Security-Review-Low.md SEC-DAT-08) or empties one that the account has, and one that changes an
    /// identity field (its username, email address, external id, disabled flag and the rest) of an account that is there,
    /// which only the account services change (plans/archive/Security-Review.md SEC-TLS-81); a record of a new account may
    /// set the identity fields.
    pub restrict_sensitive_entities: bool,
    /// With `restrict_sensitive_entities`, take a changed identity field of an account that is there after all: a
    /// replica that follows the accounts of its source. Its password fields stay its own.
    pub take_account_identity: bool,
    /// With `restrict_sensitive_entities`, an account that is there keeps its identity and password fields and the
    /// record's other fields are written, rather than the load refused: a sync whose source signs accounts out and counts
    /// their failed logins goes on. [`take_kept_accounts`] answers which accounts did.
    pub keep_account_identity: bool,
    /// With `restrict_sensitive_entities`, also refuse what a sync partner's data does not write
    /// ([`is_replica_refused`](crate::entity::sensitive::is_replica_refused)), such as a service job (SEC-DAT-08).
    pub from_sync_partner: bool,
    /// Java `csvEntityName`: the entity or service of a CSV text with no entity line.
    pub csv_entity_name: Option<String>,
    /// Java `csvFieldNames`: the fields of a CSV text with no header line.
    pub csv_field_names: Vec<String>,
    /// Java `defaultValues`: fields set on each top-level record (XML, CSV and JSON) and each data-file service
    /// call before its own values, as text.
    pub default_values: Vec<(String, String)>,
    /// Java `csvDelimiter`, `,` when `None`.
    pub csv_delimiter: Option<char>,
    /// Java `csvCommentStart`, `#` when `None`.
    pub csv_comment_start: Option<char>,
    /// Java `csvQuoteChar`, `"` when `None`.
    pub csv_quote_char: Option<char>,
    /// Java `messageNoActionFiles(false)`: a check names only the files that gave messages.
    pub hide_no_action_files: bool,
    /// Each write waits for its result instead of being pipelined, so a record the database refuses (a foreign key
    /// it does not find) fails at that record, which the error names: for a request-sized text (Tools' Data Load),
    /// not a large file (TOOL-UI-005).
    pub wait_each_write: bool,
    /// What to do with demo data on a production instance.
    pub demo_data: DemoData,
    /// The import of a data snapshot (`restore.rs`): it goes on past a record, or a file of the zip, that cannot be
    /// loaded, naming it in the result; writes in transactions of its own as it reads; and skips the entities a snapshot
    /// does not bring ([`crate::entity::sensitive::snapshot_left_out`]).
    pub restore: bool,
}

/// How many entity records were written. Data-file service calls are not included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadResult {
    pub records: u64,
    /// Files of a directory location that failed, were logged and skipped, each with its reason, so a caller can name
    /// them to whoever asked for the load (TOOL-UI-006). Of a [`LoadOptions::restore`], also the records of each entity
    /// that could not be loaded.
    pub failures: Vec<LoadFailure>,
    /// The entities a [`LoadOptions::restore`] did not load by rule.
    pub skipped: Vec<LoadSkipped>,
}

/// An entity whose records a [`LoadOptions::restore`] did not load, by a rule and not by a failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadSkipped {
    pub entity_name: String,
    pub records: u64,
    pub reason: String,
}

/// A file or location that failed to load: where it is and why, as [`error_chain`] gives it. Of a
/// [`LoadOptions::restore`], also the records of one entity in it that did not load, how many, the first of them named
/// in the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadFailure {
    pub location: String,
    pub reason: String,
    /// How many records the reason is about; 0 for a file or location.
    pub records: u64,
}

/// The error and its sources, as Java logs `t` and `t.getCause()`.
pub fn error_chain(err: &Error) -> String {
    let mut text = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

#[derive(Default)]
struct LoadSlot {
    services: Vec<DataFileService>,
    /// By `data_feed_id`, so each read of the feed definitions replaces the names of the feeds it saw.
    feed_services: BTreeMap<String, FeedServiceNames>,
    /// The feed definitions as last read. See `feed::feed_config`.
    feed_config: Option<std::sync::Arc<feed::FeedConfig>>,
}

fn with_load_slot<R>(facade: &EntityFacade, body: impl FnOnce(&mut LoadSlot) -> R) -> R {
    facade.with_slot(LoadSlot::default, body)
}

fn with_load_slot_read<R>(facade: &EntityFacade, body: impl FnOnce(&LoadSlot) -> R) -> R {
    facade.with_slot_read(LoadSlot::default, body)
}

/// The most service elements [`data_file_services`] keeps: the last ones read.
const KEPT_SERVICES: usize = 256;

/// Keep a service element as [`data_file_services`] answers it: the newest [`KEPT_SERVICES`] only, so the list does not
/// grow with every load for the life of the process, without its secrets ([`shown_service`]; SEC-DAT-96).
pub(super) fn keep_service(kept: &mut Vec<DataFileService>, service: &DataFileService) {
    if kept.len() >= KEPT_SERVICES {
        kept.drain(..=kept.len() - KEPT_SERVICES);
    }
    kept.push(shown_service(service));
}

/// A service element as it is kept, logged and told: a parameter named like a secret (a seed call's password) as `***`.
fn shown_service(service: &DataFileService) -> DataFileService {
    let mut service = service.clone();
    for (name, value) in &mut service.parameters {
        let lower = name.to_ascii_lowercase();
        let secret = ["password", "secret", "token", "credential"]
            .iter()
            .any(|word| lower.contains(word))
            || lower.ends_with("key");
        if secret {
            *value = "***".to_string();
        }
    }
    service
}

/// Service elements the loader has read, in order, the newest [`KEPT_SERVICES`]. They were called as they were read.
pub fn data_file_services(facade: &EntityFacade) -> Vec<DataFileService> {
    with_load_slot(facade, |slot| slot.services.clone())
}

/// Receive and delete service names seen while inserting feed rows. A service worker calls them after commit, not the loader.
pub fn feed_service_names(facade: &EntityFacade) -> Vec<FeedServiceNames> {
    with_load_slot(facade, |slot| slot.feed_services.values().cloned().collect())
}

/// `load-data` locations from the conf the model is loaded with (the merged conf, replaced by a conf reload), in merge order: on a server the merged conf, so a
/// component's or the runtime conf's own `load-data` entries are among them. This does not load those files.
pub fn conf_data_locations(facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let conf = MNode::parse_text("conf", &facade.inner.model.conf_text())?;
    let facade = conf
        .first_named("entity-facade")
        .ok_or_else(|| Error::new("conf has no entity-facade"))?;
    let mut locations = Vec::new();
    for node in facade.named_iter("load-data") {
        if let Some(location) = node.attribute("location") {
            locations.push(location);
        }
    }
    Ok(locations)
}

#[cfg(test)]
mod kept_services_tests {
    /// SEC-DAT-96: the service elements kept are the newest few, a secret-named parameter as `***`.
    #[test]
    fn service_elements_are_kept_bounded_and_without_secrets() {
        let mut kept = Vec::new();
        for at in 0..super::KEPT_SERVICES + 10 {
            let service = super::DataFileService {
                name: format!("create#Thing{at}"),
                location: "seed.xml".to_string(),
                parameters: [
                    ("thingId".to_string(), at.to_string()),
                    ("newPassword".to_string(), "hunter2".to_string()),
                ]
                .into_iter()
                .collect(),
            };
            super::keep_service(&mut kept, &service);
        }
        assert_eq!(kept.len(), super::KEPT_SERVICES);
        assert_eq!(
            kept.last().unwrap().name,
            format!("create#Thing{}", super::KEPT_SERVICES + 9)
        );
        assert!(kept.iter().all(|service| service.parameters["newPassword"] == "***"));
        assert_eq!(
            kept.last().unwrap().parameters["thingId"],
            (super::KEPT_SERVICES + 9).to_string()
        );
    }
}
