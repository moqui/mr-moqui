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

#[test]
fn facility_periods_check_the_full_role_or_purpose_across_pages() {
    let (set, mut mapper) = periods::facilities("facilities");
    let at = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let mut tables = Vec::new();
    for m in &set.mappings {
        let rows = [
            ("A", 1, 8),
            ("A", 2, 3),
            ("A", 5, 6),
            ("A", 8, 10),
            ("A", 11, 9),
            ("B", 1, 2),
            ("B", 2, 2),
            ("B", 3, 0),
        ]
        .map(|(scope, start, end)| {
            let mut row: ValueMap = m
                .table
                .columns
                .iter()
                .map(|column| (column.clone(), Value::Null))
                .collect();
            for part in &m.table.key {
                row.insert(part.clone(), Value::string("account"));
            }
            row.insert(m.table.key[m.table.key.len() - 2].clone(), Value::string(scope));
            row.insert("from_date".into(), at(start));
            if end > 0 {
                row.insert("thru_date".into(), at(end));
            }
            row.insert("last_updated_stamp".into(), at(55));
            row
        });
        tables.push((m.table.clone(), rows.into()));
    }
    let mut source = MemorySource::new(tables);
    let file = File::new();
    let mut j = file.open(&set, "resumed", true);
    let mut sink = Sink::default();
    assert!(run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "resumed", false);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(sink.rows.len(), 12);
    for (m, id) in set
        .mappings
        .iter()
        .zip(["facilityGroupMemberId", "facilityContactMechId", "facilityPartyId"])
    {
        assert_eq!(j.counts(&m.name).unwrap()["failed"], 4);
        let mut k = vec![Value::string("account"); m.table.key.len() - 2];
        k.extend([Value::string("B"), at(3)]);
        let key = j.resolve(&m.name, &k).unwrap().unwrap();
        let row = &sink.rows[&encode(&key).unwrap()];
        assert_eq!(row[id], key[0]);
        assert_eq!(row["fromDate"], at(3));
        assert_eq!(row["thruDate"], Value::Null);
        assert_eq!(row["lastUpdatedStamp"], at(55));
    }
    drop(j);
    let mut j = file.open(&set, "clean", false);
    let mut clean = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut clean, 8, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, sink.rows);
}

#[test]
fn party_contacts_preserve_distinct_purposes_and_withdrawals_without_importing_ambiguous_grants() {
    let (set, mut mapper) = periods::party_contacts("contacts");
    let at = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let table = &set.mappings[0].table;
    assert_eq!(
        table.key,
        ["party_id", "contact_mech_id", "contact_mech_purpose_id", "from_date"]
    );
    let link = |purpose, start, end, flag| {
        let mut row: ValueMap = table.columns.iter().cloned().map(|name| (name, Value::Null)).collect();
        row.insert("party_id".into(), Value::string("P"));
        row.insert("contact_mech_id".into(), Value::string("C"));
        row.insert("contact_mech_purpose_id".into(), Value::string(purpose));
        row.insert("from_date".into(), at(start));
        row.insert("thru_date".into(), end);
        row.insert("allow_solicitation".into(), flag);
        row.insert("verify_code".into(), Value::string("private-contact-token"));
        row.insert("last_updated_stamp".into(), at(77));
        row
    };
    let rows = vec![
        link("EmailPrimary", 1, at(2), Value::string("N")),
        link("EmailPrimary", 3, Value::Null, Value::string("N")),
        link("EmailWork", 1, Value::Null, Value::Null),
        link("Other", 1, Value::Null, Value::string("Y")),
    ];
    let mut source = MemorySource::new(vec![(table.clone(), rows)]);
    let file = File::new();
    let mut j = file.open(&set, "resumed", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts(&table.name).unwrap()["failed"], 1);
    assert_eq!(sink.rows.len(), 3);
    for (purpose, start) in [("EmailPrimary", 1), ("EmailPrimary", 3), ("EmailWork", 1), ("Other", 1)] {
        let key = [
            Value::string("P"),
            Value::string("C"),
            Value::string(purpose),
            at(start),
        ];
        let target = j.resolve(&table.name, &key).unwrap();
        if purpose == "Other" {
            assert!(target.is_none());
            continue;
        }
        let target = target.unwrap();
        let row = &sink.rows[&encode(&target).unwrap()];
        assert_eq!(row["partyContactMechId"], target[0]);
        assert_eq!(row["contactMechPurposeId"], Value::string(purpose));
        assert_eq!(row["fromDate"], at(start));
        if purpose == "EmailPrimary" {
            assert_eq!(row["allowSolicitation"], Value::string("N"));
        }
    }
    drop(j);
    let raw = std::fs::read(&file.0).unwrap();
    let marker = b"private-contact-token";
    assert!(!raw.windows(marker.len()).any(|bytes| bytes == marker));
}
