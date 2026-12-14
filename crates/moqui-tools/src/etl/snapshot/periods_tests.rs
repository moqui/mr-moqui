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
    verify_periods(
        periods::facilities("facilities"),
        &["facilityGroupMemberId", "facilityContactMechId", "facilityPartyId"],
    );
}

#[test]
fn catalog_periods_preserve_returning_members_and_both_ends_of_each_link() {
    verify_periods(
        periods::catalog("catalog"),
        &[
            "productCategoryMemberId",
            "productCategoryRollupId",
            "productCategoryFeatGrpApplId",
            "productFeatureGroupApplId",
        ],
    );
}

#[test]
fn store_links_retain_period_keys_after_restart() {
    verify_periods(
        periods::store_links("store_links"),
        &[
            "productStoreFacilityId",
            "productStorePartyId",
            "productStoreGroupMemberId",
            "productStoreGroupPartyId",
            "productFeatureApplId",
            "productPartyId",
            "productSubscriptionResourceId",
        ],
    );
}

#[test]
fn merchandising_retain_period_keys_after_restart() {
    let (mut set, mapper) = periods::merchandising("merchandising");
    set.mappings.retain(|m| m.name != "product_store_product");
    verify_periods((set, mapper), &["productAssocId", "productStoreCategoryId"]);
}

#[test]
fn work_links_retain_period_keys_after_restart() {
    let (mut set, mapper) = periods::work_links("work_links");
    set.mappings.truncate(1);
    verify_periods((set, mapper), &["workEffortAssocId"]);
}

fn verify_periods((set, mut mapper): (Set, impl Mapper), ids: &[&str]) {
    assert_eq!(ids.len(), set.mappings.len());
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
    assert_eq!(sink.rows.len(), ids.len() * 4);
    for (m, &id) in set.mappings.iter().zip(ids) {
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

#[test]
fn rollups_hold_every_edge_of_a_simultaneous_cycle_but_keep_disjoint_ancestry() {
    check_cycles(periods::catalog("ancestry"), "product_category_rollup");
}

#[test]
fn work_dependencies_reject_only_concurrent_cycles() {
    check_cycles(periods::work_links("dependencies"), "work_effort_assoc");
}

fn check_cycles((mut set, mut mapper): (Set, impl Mapper), name: &str) {
    set.mappings.retain(|m| m.name == name);
    let table = &set.mappings[0].table;
    let at = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let rows = [
        ("A", "B", 1, 6),
        ("B", "C", 4, 9),
        ("C", "A", 5, 7),
        ("C", "A", 7, 10),
        ("C", "B", 9, 10),
        ("D", "A", 1, 10),
        ("D", "D", 10, 11),
        ("E", "E", 1, 1),
    ]
    .map(|(child, parent, start, end)| {
        let mut row: ValueMap = table.columns.iter().cloned().map(|name| (name, Value::Null)).collect();
        row.insert(table.key[0].clone(), Value::string(child));
        row.insert(table.key[1].clone(), Value::string(parent));
        if name == "work_effort_assoc" {
            row.insert("work_effort_assoc_type_enum_id".into(), Value::string("WeatDependsOn"));
        }
        row.insert("from_date".into(), at(start));
        row.insert("thru_date".into(), at(end));
        row
    });
    let mut source = MemorySource::new(vec![(table.clone(), rows.clone().into())]);
    let file = File::new();
    let mut j = file.open(&set, "ancestry", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    for (i, row) in rows.iter().enumerate() {
        let resolved = j.resolve(&table.name, &table.key(row).unwrap()).unwrap();
        assert_eq!(resolved.is_some(), matches!(i, 3 | 4 | 5 | 7));
    }
}

#[test]
fn one_publication_per_java_pair_starts_at_the_original_stamp_or_needs_review() {
    let (mut set, mut mapper) = periods::merchandising("publication");
    set.mappings.retain(|m| m.name == "product_store_product");
    let t = &set.mappings[0].table;
    assert_eq!(t.key, ["product_store_id", "product_id"]);
    let stamp = Value::Timestamp(jiff::Timestamp::from_microsecond(1234567).unwrap());
    let rows = ["A", "B"].map(|product| {
        ValueMap::from_iter([
            ("product_store_id".into(), Value::string("store")),
            ("product_id".into(), Value::string(product)),
            ("signature_required_enum_id".into(), Value::string("signature")),
            (
                "last_updated_stamp".into(),
                if product == "A" { stamp.clone() } else { Value::Null },
            ),
        ])
    });
    let source_key = t.key(&rows[0]).unwrap();
    let mut source = MemorySource::new(vec![(t.clone(), rows.into())]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts(&t.name).unwrap()["failed"], 1);
    let key = j.resolve(&t.name, &source_key).unwrap().unwrap();
    let row = &sink.rows[&encode(&key).unwrap()];
    assert_eq!(row["productStoreProductId"], key[0]);
    assert_eq!(row["fromDate"], stamp);
    assert_eq!(row["lastUpdatedStamp"], stamp);
    assert_eq!(row["signatureRequiredEnumId"], Value::string("signature"));
    assert!(!row.contains_key("publicationKindEnumId"));
}

#[test]
fn single_category_roles_and_packaging_are_exclusive_across_targets() {
    for (name, role) in [
        ("product_store_category", "PsctBrowseRoot"),
        ("product_assoc", "PatPackagingFor"),
    ] {
        let (mut set, mut mapper) = periods::merchandising("exclusive");
        set.mappings.retain(|m| m.name == name);
        let t = &set.mappings[0].table;
        let rows = [("A", role), ("A", "other"), ("B", role), ("B", "other")].map(|(target, kind)| {
            let mut row: ValueMap = t.columns.iter().cloned().map(|name| (name, Value::Null)).collect();
            row.insert(t.key[0].clone(), Value::string("owner"));
            row.insert(t.key[1].clone(), Value::string(target));
            row.insert(t.key[2].clone(), Value::string(kind));
            row.insert("from_date".into(), Value::Timestamp(jiff::Timestamp::UNIX_EPOCH));
            row
        });
        let mut source = MemorySource::new(vec![(t.clone(), rows.into())]);
        let file = File::new();
        let mut j = file.open(&set, "target", true);
        let mut sink = Sink::default();
        run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
        assert_eq!(j.counts(&t.name).unwrap()["failed"], 2);
        assert_eq!(sink.rows.len(), 2);
        assert!(sink.rows.values().all(|row| row[if name == "product_assoc" {
            "productAssocTypeEnumId"
        } else {
            "storeCategoryTypeEnumId"
        }]
        .as_str()
            == Some("other")));
    }
}

#[test]
fn work_links_split_instances_hold_conflicts_and_require_release_evidence() {
    let (set, mut mapper) = periods::work_links("split");
    let t = &set.mappings[0].table;
    let at = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let instance = "WeatRecurrenceInstance";
    let rows = [
        ("A", "B", "WeatRoutingComp", 1),
        ("D", "E", "WeatDependsOn", 1),
        ("P", "X", "WeatSprint", 1),
        ("Q", "X", "WeatSprint", 2),
        ("S", "I", instance, 1),
        ("S", "J", instance, 2),
        ("S", "K", instance, 2),
        ("T", "Z", instance, 3),
        ("U", "Z", instance, 4),
    ]
    .map(|(owner, target, kind, start)| {
        let mut row: ValueMap = t.columns.iter().cloned().map(|name| (name, Value::Null)).collect();
        for (field, value) in t.key.iter().zip([owner, target, kind]) {
            row.insert(field.clone(), Value::string(value));
        }
        row.insert("from_date".into(), at(start));
        row
    });
    let mut source = MemorySource::new(vec![(t.clone(), rows.into())]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    assert!(run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "target", false);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(j.counts(&t.name).unwrap()["failed"], 3);
    let name = &set.mappings[1].name;
    assert_eq!(j.counts(name).unwrap()["failed"], 4);
    assert_eq!(sink.rows.len(), 2);
    let key = j
        .resolve(
            name,
            &[Value::string("S"), Value::string("I"), Value::string(instance), at(1)],
        )
        .unwrap()
        .unwrap();
    let row = &sink.rows[&encode(&key).unwrap()];
    assert_eq!(row["workEffortId"], Value::string("I"));
    assert_eq!(row["seriesWorkEffortId"], Value::string("S"));
    assert_eq!(row["recurrenceDate"], at(1));
    assert!(!row.contains_key("fromDate"));
}
