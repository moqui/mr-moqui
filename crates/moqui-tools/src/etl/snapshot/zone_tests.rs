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

use super::*;

const PACIFIC: i64 = -8 * 3600 * 1_000_000;
/// A start Java recorded, so not on a whole minute, in microseconds.
const START: i64 = 1_704_164_645_601_234;

/// An audit log over contacts and meters. `columns` is how far a column is from the instant, as the zone of Java's
/// database makes it, and `server` how far the text of its server's zone is.
fn source(starts: &[i64], columns: i64, server: i64) -> MemorySource {
    let contacts = shared::table(
        "party_contact_mech",
        "party_id contact_mech_id contact_mech_purpose_id from_date",
        "",
    );
    let meters = shared::table("asset_meter", "asset_id reading_date", "");
    let log = shared::table(
        "entity_audit_log",
        "audit_history_seq_id",
        "changed_entity_name pk_primary_value pk_secondary_value pk_rest_combined_value",
    );
    let mut rows = Vec::new();
    let mut add = |entity: &str, key: [&str; 3]| {
        let mut row = named(
            &log,
            &format!("audit_history_seq_id={:03} changed_entity_name={entity}", rows.len()),
        );
        for (column, text) in log.columns[2..].iter().zip(key).filter(|(_, text)| !text.is_empty()) {
            row.insert(column.clone(), Value::string(text));
        }
        rows.push(row);
    };
    // a period Java deleted has no column to compare
    add(
        "x.PartyContactMech",
        ["GONE", "C", "contactMechPurposeId:'Email',fromDate:'1704164645601'"],
    );
    add("mantle.product.Product", ["P", "", ""]);
    for start in starts {
        let rest = format!("contactMechPurposeId:'Email',fromDate:'{}'", start.div_euclid(1000));
        add("x.PartyContactMech", ["P", "C", &rest]);
        let text = jiff::Timestamp::from_microsecond(start + server).unwrap().to_string();
        add("AssetMeter", ["A", &text.trim_end_matches('Z').replace('T', " "), ""]);
    }
    let at = |start: &i64| start + columns;
    let contact = |start| {
        let key = "party_id=P contact_mech_id=C contact_mech_purpose_id=Email from_date=";
        named(&contacts, &format!("{key}{}", at(start)))
    };
    let meter = |start| named(&meters, &format!("asset_id=A reading_date={}", at(start)));
    MemorySource::new(vec![
        (log, rows),
        (contacts.clone(), starts.iter().map(contact).collect()),
        (meters.clone(), starts.iter().map(meter).collect()),
    ])
}

fn refused(mut source: MemorySource) -> String {
    let err = check_time_zone(&mut source, 3).unwrap_err();
    err.message().to_string()
}

#[test]
fn a_source_whose_audit_log_disagrees_with_its_columns_is_refused_before_a_write() {
    assert_eq!(
        check_time_zone(&mut source(&[START, START + 9_000_000], 0, 0), 2).unwrap(),
        4
    );
    // the columns in the database's zone, the second key part in the server's
    let said = refused(source(&[START], PACIFIC, PACIFIC));
    assert!(
        said.contains("party_contact_mech is -08:00") && said.contains("columns in another zone"),
        "{said}"
    );
    let said = refused(source(&[START], 0, PACIFIC));
    assert!(
        said.contains("asset_meter is +08:00") && said.contains("server ran in another zone"),
        "{said}"
    );
    // a zone that is UTC in winter: one summer start is enough
    let mut summer = source(&[START], 0, 0);
    assert_eq!(check_time_zone(&mut summer, 10).unwrap(), 2);
    assert!(refused(source(&[START], 3600 * 1_000_000, 3600 * 1_000_000)).contains("+01:00"));
}

/// Starts typed on whole minutes say less: two periods can begin hours apart.
#[test]
fn starts_on_whole_minutes_refuse_a_source_only_when_none_agrees() {
    const NOON: i64 = 1_704_196_800_000_000;
    assert!(refused(source(&[NOON], PACIFIC, PACIFIC)).contains("-08:00"));
    let mut deleted = source(&[NOON, NOON + 7_200_000_000], 0, 0);
    // the first start's own row is gone and the one two hours later is there
    for (table, rows) in &mut deleted.data {
        if table.name != "entity_audit_log" {
            rows.remove(0);
        }
    }
    assert_eq!(check_time_zone(&mut deleted, 5).unwrap(), 2);
    // nothing to compare: the settings alone say it
    assert_eq!(check_time_zone(&mut source(&[], 0, 0), 5).unwrap(), 0);
    assert_eq!(check_time_zone(&mut MemorySource::new(vec![]), 5).unwrap(), 0);
}
