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

//! Java event histories (plans/Data-Model-Review.md K1). Import after the referenced syncs,
//! statuses and messages. Accounts may be external. Deployment history has no Java source.

use super::{journal::encode, proof::project_columns, source::Table, Journal, Mapper, Mapping, Outcome, Set};
use moqui_lib::{
    codec::hex_encode,
    error::Error,
    object::{Value, ValueMap},
};
use sha2::{Digest, Sha256};

struct Events(&'static [Event]);

struct Event {
    table: &'static str,
    entity: &'static str,
    identity: &'static str,
    key: &'static [&'static str],
    fields: &'static str,
}

const EVENTS: [Event; 3] = [
    Event {
        table: "user_password_history",
        entity: "moqui.security.UserPasswordHistory",
        identity: "userPasswordHistoryId",
        key: &["user_id", "from_date"],
        // The old password verifier and its salt travel only in the write, never in the journal.
        fields: "password password_salt password_hash_type last_updated_stamp",
    },
    Event {
        table: "entity_sync_history",
        entity: "moqui.entity.sync.EntitySyncHistory",
        identity: "entitySyncHistoryId",
        key: &["entity_sync_id", "start_date"],
        fields: "finish_date status_id exclusive_from_time inclusive_thru_time records_stored to_remove_deleted
                 to_remove_already_deleted running_time_millis error_message last_updated_stamp",
    },
    Event {
        table: "system_message_error",
        entity: "moqui.service.message.SystemMessageError",
        identity: "systemMessageErrorId",
        key: &["system_message_id", "error_date"],
        fields: "attempted_status_id error_text last_updated_stamp",
    },
];

pub fn prepare(snapshot: &str) -> (Set, impl Mapper) {
    prepare_rows(snapshot, "java-events-1", &EVENTS)
}

/// Screen aliases keep overlapping periods. Resolution chooses the latest effective start.
pub fn aliases(snapshot: &str) -> (Set, impl Mapper) {
    const ALIASES: [Event; 1] = [Event {
        table: "screen_path_alias",
        entity: "moqui.screen.ScreenPathAlias",
        identity: "screenPathAliasId",
        key: &["alias_path", "from_date"],
        fields: "thru_date screen_path last_updated_stamp",
    }];
    prepare_rows(snapshot, "java-aliases-1", &ALIASES)
}

/// Load badge scans after badges, facilities and time entries, and measurements after parties and units.
pub fn party_facts(snapshot: &str) -> (Set, impl Mapper) {
    const FACTS: [Event; 2] = [
        Event {
            table: "party_badge_scan",
            entity: "mantle.party.PartyBadgeScan",
            identity: "partyBadgeScanId",
            key: &["party_badge_id", "scan_date"],
            fields: "scan_value scan_purpose_enum_id scan_result_enum_id facility_id time_entry_id last_updated_stamp",
        },
        Event {
            table: "party_dimension",
            entity: "mantle.party.PartyDimension",
            identity: "partyDimensionId",
            key: &["party_id", "uom_dimension_type_id", "dimension_date"],
            fields: "value uom_id last_updated_stamp",
        },
    ];
    prepare_rows(snapshot, "java-party-facts-1", &FACTS)
}

fn prepare_rows(snapshot: &str, revision: &str, rows: &'static [Event]) -> (Set, Events) {
    let mappings = rows
        .iter()
        .map(|event| Mapping {
            name: event.table.into(),
            entity: event.entity.into(),
            role: "primary".into(),
            table: Table {
                name: event.table.into(),
                schema: "public".into(),
                key: event.key.iter().copied().map(String::from).collect(),
                columns: event
                    .key
                    .iter()
                    .copied()
                    .chain(event.fields.split_whitespace())
                    .map(String::from)
                    .collect(),
            },
        })
        .collect();
    (
        Set {
            snapshot: snapshot.into(),
            revision: revision.into(),
            mappings,
        },
        Events(rows),
    )
}

impl Mapper for Events {
    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        _journal: &Journal,
    ) -> Result<Outcome, Error> {
        let event = self
            .0
            .iter()
            .find(|event| event.entity == mapping.entity)
            .ok_or_else(|| Error::new("Unexpected Java event mapping"))?;
        let key = mapping.table.key(source)?;
        let Some((Value::Timestamp(_), owners)) = key.split_last() else {
            return Ok(Outcome::Failed("invalid-event-key"));
        };
        if !owners.iter().all(|owner| {
            matches!(owner, Value::String(parent)
            if event.table == "screen_path_alias" || !parent.trim().is_empty())
        }) {
            return Ok(Outcome::Failed("invalid-event-key"));
        }
        // Include the table and the exact timestamp, even if the target rounds the date to milliseconds.
        // 128 bits of SHA-256 plus a reserved prefix fit the 40-character id, outside the numeric sequence.
        let digest = Sha256::new()
            .chain_update(event.table)
            .chain_update(encode(&key)?)
            .finalize();
        let id = Value::string(format!("JAVA_EV_{}", hex_encode(&digest[..16])));
        let mut row = project_columns(source);
        row.insert(event.identity.into(), id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
