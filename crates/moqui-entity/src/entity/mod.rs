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

//! Entity facade. Field encryption stays in [`crypto`] and is not called from this spine.

pub mod audit_identity;
pub mod cache;
pub mod crypto;
pub mod custom_fields;
pub mod datasource;
pub mod decrypt_log;
pub mod document;
pub mod fence;
pub mod field_rw;
pub mod load_feed;
pub mod query_rest;
pub mod query_stats;
pub mod sensitive;
pub mod vector;
pub mod vector_field;
pub mod watch;

mod data_writer;
mod dbresource;
pub mod derived;
pub mod direct;
mod etl;
pub mod exec;
mod facade;
mod find;
mod fk;
pub mod info;
mod json_index;
mod meta;
mod meta_compare;
mod params;
mod relink;
pub mod rewrap;
mod schema;
mod search_form;
mod sequence;
mod share;
pub mod sim_step;
mod sim_view;
mod sql_cache;
pub mod sql_read_only;
mod value;

pub use cache::screen_config_generation;
pub use data_writer::{DataFileType, EntityDataWriter};
pub use dbresource::{forget_resource_reads, DbResourceChild, DbResourceInfo, DbResourceStat, DbResourceVersion};
pub use derived::{generation as definition_generation, ByDefinition};
pub use etl::{EtlLoader, EtlTransactions, EtlWriter};
// for the tests in moqui-core that run these with a context entered
pub use exec::{is_transaction_conflict, statement_stats};
pub use facade::{
    EntityFacade, EntityFlags, EntityGroup, FieldKeySource, FieldKeysError, SimStarter, WeakEntityFacade,
    WriteSwitchScope, WriteSwitches,
};
pub use find::{
    EntityFind, EntityListIterator, Purged, QueryTexts, BULK_CHUNK, TYPE_FORWARD_ONLY, TYPE_SCROLL_INSENSITIVE,
    TYPE_SCROLL_SENSITIVE,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use fk::fk_scope;
pub use fk::{missing_related, MissingRelated};
pub use meta::{DdlConf, EntityDbMeta, ForcedCheck, TableCheck};
pub use meta_compare::{
    CatalogForeignKey, CatalogIndex, ColumnTypeDiff, ForeignKeyDiff, IndexChange, IndexDiff, IndexKind, SchemaDiff,
    TableDiff,
};
pub use moqui_db::model::entity_definition_paths;
/// The condition tree `EntityFind::condition` takes, so callers need not depend on `moqui-db`.
pub use moqui_db::sql::{CompareOp, Condition};
pub use relink::{RelinkPreview, RelinkReport};
pub use schema::{document as schema_document, FieldEnums};
pub use search_form::SearchFormResult;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use sequence::expand_prefix;
pub use sequence::is_sequence_form;
pub use sequence::sequenced_id_primary;
pub use sequence::uuid_v4;
pub use sequence::{fill_bank, stagger_step, take_id, SequenceBank};
pub use value::{field_map, string_map, EntityList, EntityValue, FieldMap, IntoFieldName, RustOnlyEntityHits};

/// Forget what the entity layer keeps on this thread once a unit of work is over. With `sim`, ends every sim
/// session still open and clears the sim flag, so a missed `exit_sim` does not send the thread's later writes to a
/// throwaway schema, and drops a read fence left on the thread ([`fence`]). With no transaction frame left on the thread, also drops the per-frame held rows, written
/// entities and data-feed touches. The request and service pools call this after rolling back what the work left.
pub fn clear_thread_state(facade: &EntityFacade, sim: bool) {
    if sim {
        cache::clear_sim(facade);
        fence::clear();
    }
    if !crate::transaction::thread_in_transaction() {
        cache::clear_frame_state();
        load_feed::clear_frame_touches();
    }
}

#[cfg(test)]
mod tests;
