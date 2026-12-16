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

//! Whether Java wrote its date and time columns in UTC. They hold no zone, so the reader takes them as UTC, and those
//! of a server in another zone would all move by its offset with no other sign. The audit log tells: it keeps an
//! instant of a key in epoch milliseconds, or as the server's own zone prints it, beside the same instant's column.
//! A source read by a [`super::Converting`] reader is checked the same way, in the zones it names: a wrong zone is told
//! as a UTC source in another zone is.

use std::collections::BTreeMap;

use jiff::{civil::DateTime, tz::TimeZone, Timestamp};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

use super::{
    audit::table_of,
    shared::{field, stamp, table, Pages},
    source::Zones,
    SnapshotSource,
};

/// The audited tables with an instant at the end of their key.
const DATED: [(&str, &str); 10] = [
    ("user_group_member", "user_group_id user_id from_date"),
    ("user_group_permission", "user_group_id user_permission_id from_date"),
    ("contact_list_party", "contact_list_id party_id from_date"),
    ("work_effort_asset_assign", "work_effort_id asset_id from_date"),
    ("work_effort_party", "work_effort_id party_id role_type_id from_date"),
    (
        "party_contact_mech",
        "party_id contact_mech_id contact_mech_purpose_id from_date",
    ),
    ("asset_meter", "asset_id reading_date"),
    ("order_note", "order_id note_date"),
    ("party_note", "party_id note_date"),
    ("work_effort_note", "work_effort_id note_date"),
];

const MINUTE: i64 = 60_000;
/// No zone is further from UTC.
const FARTHEST: i64 = 15 * 60 * MINUTE;
/// The dates looked up for each month and way of writing: enough to see a zone with a summer time, and few in a long log.
const ENOUGH: u32 = 20;

/// One audited key with an instant.
struct Audited<'a> {
    scope: Vec<&'a str>,
    millis: i64,
    /// Printed in the zone of Java's server. Otherwise in epoch milliseconds.
    printed: bool,
}

fn audited<'a>(row: &'a ValueMap, keys: usize, server: &TimeZone) -> Option<Audited<'a>> {
    let first = field(row, "pk_primary_value")?;
    let second = field(row, "pk_secondary_value")?;
    if keys == 2 {
        let at: DateTime = second.parse().ok()?;
        return Some(Audited {
            scope: vec![first],
            millis: server.to_ambiguous_timestamp(at).later().ok()?.as_millisecond(),
            printed: true,
        });
    }
    let rest = field(row, "pk_rest_combined_value")?;
    let (middle, date) = match rest.strip_prefix("fromDate:'") {
        Some(date) => (None, date),
        None => rest
            .rsplit_once(",fromDate:'")
            .map(|(middle, date)| (Some(middle), date))?,
    };
    let mut scope = vec![first, second];
    if let Some(middle) = middle {
        scope.push(middle.split_once(":'")?.1.strip_suffix('\'')?);
    }
    (scope.len() + 1 == keys).then_some(Audited {
        scope,
        millis: date.strip_suffix('\'')?.parse().ok()?,
        printed: false,
    })
}

/// Compare the audited instants of keys with their columns, before a set writes. How many agree; none when the source
/// has no such row to compare.
///
/// # Errors
///
/// Returns an error when they differ by what a zone does, and when the source cannot be read.
pub fn check_time_zone(source: &mut dyn SnapshotSource, limit: usize) -> Result<u32, Error> {
    let log = table(
        "entity_audit_log",
        "audit_history_seq_id",
        "changed_entity_name pk_primary_value pk_secondary_value pk_rest_combined_value",
    );
    // a set can be tried on a source of its own tables alone
    let Ok(log) = source.table("public", &log.name, &log.columns, &log.key) else {
        return Ok(0);
    };
    let mut tables = BTreeMap::new();
    for (name, keys) in DATED {
        let wanted = table(name, keys, "");
        if let Ok(found) = source.table("public", name, &wanted.columns, &wanted.key) {
            tables.insert(name, found);
        }
    }
    let zones = source.zones();
    let mut looked = BTreeMap::<(bool, i64), u32>::new();
    // each way of writing is of one zone, so it is judged by its own rows
    let mut agreed = [0, 0];
    let mut doubtful = [None, None];
    let mut pages = Pages::new(&log, limit);
    while let Some(page) = pages.next(source)? {
        for row in &page {
            let name = table_of(field(row, "changed_entity_name").unwrap_or_default());
            let Some(dated) = tables.get(name.as_str()) else {
                continue;
            };
            let Some(audited) = audited(row, dated.key.len(), &zones.server) else {
                continue;
            };
            let month = audited.millis.div_euclid(30 * 24 * 60 * MINUTE);
            let seen = looked.entry((audited.printed, month)).or_default();
            if *seen >= ENOUGH {
                continue;
            }
            let Ok(from) = Timestamp::from_millisecond(audited.millis - FARTHEST - 1) else {
                continue;
            };
            let mut after: Vec<_> = audited.scope.iter().map(|part| Value::string(*part)).collect();
            after.push(Value::Timestamp(from));
            let mut offsets = Vec::new();
            for near in source.page(dated, Some(&after), limit)? {
                let Some((date, scope)) = dated.key.split_last() else {
                    break;
                };
                let Some(at) = stamp(&near[date]) else { break };
                let offset = at.as_millisecond() - audited.millis;
                let mut same = scope.iter().zip(&audited.scope);
                if offset > FARTHEST || !same.all(|(name, part)| field(&near, name) == Some(part)) {
                    break;
                }
                offsets.push((offset, agrees(&zones, at, audited.millis, audited.printed)));
            }
            if offsets.iter().any(|(_, agreed)| *agreed) {
                agreed[usize::from(audited.printed)] += 1;
                *seen += 1;
            } else if let Some((offset, _)) = offsets.iter().find(|(offset, _)| *offset % (15 * MINUTE) == 0) {
                *seen += 1;
                let error = shifted(&name, *offset, audited.printed);
                // Two starts typed on whole minutes can be hours apart by chance, two recorded ones cannot.
                if audited.millis % MINUTE != 0 {
                    return Err(error);
                }
                doubtful[usize::from(audited.printed)].get_or_insert(error);
            }
        }
    }
    for (count, doubt) in agreed.iter().zip(doubtful) {
        if let Some(error) = doubt.filter(|_| *count == 0) {
            return Err(error);
        }
    }
    Ok(agreed.iter().sum())
}

/// Whether a column's instant is the audited one. In an autumn's repeated hour one text or wall time is two instants:
/// the audit printed or kept the one Java had then, and the column was read as the later.
fn agrees(zones: &Zones, at: Timestamp, millis: i64, printed: bool) -> bool {
    let zone = if printed { &zones.server } else { &zones.database };
    let wall = |ms| Timestamp::from_millisecond(ms).map(|at| zone.to_datetime(at));
    at.as_millisecond() == millis
        || wall(at.as_millisecond()).is_ok_and(|mine| wall(millis).is_ok_and(|other| other == mine))
}

fn shifted(table: &str, offset: i64, printed: bool) -> Error {
    let (sign, minutes) = (if offset < 0 { '-' } else { '+' }, offset.abs() / MINUTE);
    let offset = format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60);
    let cause = if printed {
        "Java's server ran in another zone than its database's"
    } else {
        "Java wrote its date and time columns in another zone than UTC"
    };
    Error::new(format!(
        "A date in the audit log of {table} is {offset} from its column: {cause}. Every date and time would be \
         imported wrong. See \"The source's time zone\" in the import README"
    ))
}
