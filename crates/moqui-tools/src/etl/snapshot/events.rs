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

use super::{
    journal::encode,
    shared::{id_field, java_id, primary, project_columns, table},
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

struct Events(&'static [Event]);

struct Event {
    table: &'static str,
    entity: &'static str,
    key: &'static str,
    fields: &'static str,
}

const EVENTS: [Event; 3] = [
    Event {
        table: "user_password_history",
        entity: "moqui.security.UserPasswordHistory",
        key: "user_id from_date",
        // The old password verifier and its salt travel only in the write, never in the journal.
        fields: "password password_salt password_hash_type last_updated_stamp",
    },
    Event {
        table: "entity_sync_history",
        entity: "moqui.entity.sync.EntitySyncHistory",
        key: "entity_sync_id start_date",
        fields: "finish_date status_id exclusive_from_time inclusive_thru_time records_stored to_remove_deleted
                 to_remove_already_deleted running_time_millis error_message last_updated_stamp",
    },
    Event {
        table: "system_message_error",
        entity: "moqui.service.message.SystemMessageError",
        key: "system_message_id error_date",
        fields: "attempted_status_id error_text last_updated_stamp",
    },
];

pub(super) fn prepare() -> (Vec<Mapping>, impl Mapper) {
    prepare_rows(&EVENTS)
}

/// Screen aliases keep overlapping periods. Resolution chooses the latest effective start.
pub(super) fn aliases() -> (Vec<Mapping>, impl Mapper) {
    const ALIASES: [Event; 1] = [Event {
        table: "screen_path_alias",
        entity: "moqui.screen.ScreenPathAlias",
        key: "alias_path from_date",
        fields: "thru_date screen_path last_updated_stamp",
    }];
    prepare_rows(&ALIASES)
}

/// Load badge scans after badges, facilities and time entries, and measurements after parties and units.
pub(super) fn party_facts() -> (Vec<Mapping>, impl Mapper) {
    const FACTS: [Event; 2] = [
        Event {
            table: "party_badge_scan",
            entity: "mantle.party.PartyBadgeScan",
            key: "party_badge_id scan_date",
            fields: "scan_value scan_purpose_enum_id scan_result_enum_id facility_id time_entry_id last_updated_stamp",
        },
        Event {
            table: "party_dimension",
            entity: "mantle.party.PartyDimension",
            key: "party_id uom_dimension_type_id dimension_date",
            fields: "value uom_id last_updated_stamp",
        },
    ];
    prepare_rows(&FACTS)
}

fn prepare_rows(rows: &'static [Event]) -> (Vec<Mapping>, Events) {
    let mappings = rows
        .iter()
        .map(|event| primary(event.entity, table(event.table, event.key, event.fields)))
        .collect();
    (mappings, Events(rows))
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
        let id = java_id("EV", &[event.table, &encode(&key)?]);
        let mut row = project_columns(source);
        row.insert(id_field(event.entity), id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
