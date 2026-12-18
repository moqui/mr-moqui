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
        frozen("java-facility-links", "facilities", periods::facilities(&NOTHING)),
        &["facilityGroupMemberId", "facilityContactMechId", "facilityPartyId"],
    );
}

#[test]
fn catalog_periods_preserve_returning_members_and_both_ends_of_each_link() {
    verify_periods(
        frozen("java-catalog-links", "catalog", periods::catalog(&NOTHING)),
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
        frozen("java-store-links", "store_links", periods::store_links(&NOTHING)),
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
    let (mut set, mapper) = frozen("java-merchandising", "merchandising", periods::merchandising(&NOTHING));
    set.mappings.retain(|m| m.name != "product_store_product");
    verify_periods((set, mapper), &["productAssocId", "productStoreCategoryId"]);
}

#[test]
fn work_links_retain_period_keys_after_restart() {
    let (mut set, mapper) = frozen("java-work-links", "work_links", periods::work_links(&NOTHING));
    set.mappings.truncate(1);
    verify_periods((set, mapper), &["workEffortAssocId"]);
}

#[test]
fn work_assignments_retain_period_keys_after_restart() {
    verify_periods(
        frozen(
            "java-work-assignments",
            "work_assignments",
            periods::work_assignments(&NOTHING),
        ),
        &[
            "workEffortPartyId",
            "workEffortProductId",
            "workEffortAssetAssignId",
            "workEffortContactMechId",
        ],
    );
}

#[test]
fn asset_links_retain_period_keys_after_restart() {
    let (mut set, mapper) = frozen("java-asset-links", "asset_links", periods::asset_links(&NOTHING));
    set.mappings.truncate(1);
    verify_periods((set, mapper), &["assetPartyAssignmentId"]);
}

#[test]
fn people_retain_period_keys_after_restart() {
    verify_periods(
        frozen("java-people", "people", periods::people(&NOTHING)),
        &[
            "emplPositionClassPartyId",
            "emplPositionPartyId",
            "employmentBenefitId",
            "employmentSalaryId",
            "payGradeSalaryId",
            "payrollAdjCalcParameterId",
            "payrollGarnishMinWageId",
        ],
    );
}

#[test]
fn business_roles_retain_period_keys_after_restart() {
    verify_periods(
        frozen(
            "java-business-roles",
            "business_roles",
            periods::business_roles(&NOTHING),
        ),
        &[
            "glAccountCategoryMemberId",
            "taxAuthorityPartyId",
            "requestPartyId",
            "requirementPartyId",
            "salesOpportunityPartyId",
        ],
    );
}

#[test]
fn marketing_retain_period_keys_after_restart() {
    verify_periods(
        frozen("java-marketing", "marketing", periods::marketing(&NOTHING)),
        &["marketingCampaignPartyId", "contactListPartyId"],
    );
}

#[test]
fn store_policies_retain_period_keys_after_restart() {
    verify_periods(
        frozen(
            "java-store-policies",
            "store_policies",
            periods::store_policies(&NOTHING),
        ),
        &["productStoreSettingId", "productStoreEmailId"],
    );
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
        if m.name == "work_effort_asset_assign" {
            tables.push(work_parents(&[("account", "none")]));
        }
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
        if m.name == "product_assoc" {
            assert_eq!(key[0].as_str(), Some("JAVA_PD_72b2a7ad95a0f2379fec2bbc85b8dc26"));
        }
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
    let (set, mut mapper) = frozen("java-party-contacts", "contacts", periods::party_contacts(&NOTHING));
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
    check_cycles(
        frozen("java-catalog-links", "ancestry", periods::catalog(&NOTHING)),
        "product_category_rollup",
    );
}

#[test]
fn work_dependencies_reject_only_concurrent_cycles() {
    check_cycles(
        frozen("java-work-links", "dependencies", periods::work_links(&NOTHING)),
        "work_effort_assoc",
    );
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
    let (mut set, mut mapper) = frozen("java-merchandising", "publication", periods::merchandising(&NOTHING));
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
        let (mut set, mut mapper) = frozen("java-merchandising", "exclusive", periods::merchandising(&NOTHING));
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
    let (set, mut mapper) = frozen("java-work-links", "split", periods::work_links(&NOTHING));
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

pub(super) fn work_parents(items: &[(&str, &str)]) -> (Table, Vec<ValueMap>) {
    let columns = "work_effort_id purpose_enum_id status_id work_effort_type_enum_id actual_start_date actual_completion_date estimated_start_date estimated_completion_date recur_start_cron";
    let t = Table {
        name: "work_effort".into(),
        schema: "public".into(),
        key: vec!["work_effort_id".into()],
        columns: columns.split_whitespace().map(String::from).collect(),
    };
    let rows = items
        .iter()
        .map(|&(id, purpose)| {
            let mut row: ValueMap = t.columns.iter().cloned().map(|name| (name, Value::Null)).collect();
            row.insert("work_effort_id".into(), Value::string(id));
            row.insert("purpose_enum_id".into(), Value::string(purpose));
            row.insert("status_id".into(), Value::string("WeApproved"));
            row
        })
        .collect();
    (t, rows)
}

#[test]
fn assets_keep_undated_qualifications_and_original_meter_keys() {
    let (mut set, mut mapper) = frozen("java-asset-links", "qualifications", periods::asset_links(&NOTHING));
    set.mappings.remove(0);
    let at = Value::Timestamp(jiff::Timestamp::UNIX_EPOCH);
    let mut source = MemorySource::new(
        set.mappings
            .iter()
            .map(|m| {
                let t = &m.table;
                let mut row: ValueMap = t.columns.iter().cloned().map(|name| (name, Value::Null)).collect();
                row.insert(t.key[0].clone(), Value::string("A"));
                row.insert(
                    t.key[1].clone(),
                    if m.name == "asset_meter" {
                        at.clone()
                    } else {
                        Value::string("B")
                    },
                );
                (t.clone(), vec![row])
            })
            .collect(),
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    assert!(run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "target", false);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(sink.rows.len(), 3);
    for id in ["assetPoolPartyId", "assetPoolStoreId", "assetMeterId"] {
        let row = sink.rows.values().find(|r| r.contains_key(id)).unwrap();
        assert!(!row.contains_key("fromDate"));
        if id == "assetMeterId" {
            assert_eq!(row["readingDate"], at);
        }
    }
}

#[test]
fn check_exclusive_equipment_by_job_and_meeting_time_without_combining_product_roles() {
    let (mut set, mut mapper) = frozen("java-work-assignments", "overlaps", periods::work_assignments(&NOTHING));
    set.mappings
        .retain(|m| matches!(m.name.as_str(), "work_effort_product" | "work_effort_asset_assign"));
    let product = &set.mappings[0].table;
    let equipment = &set.mappings[1].table;
    let at = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let (work, mut parents) = work_parents(&[
        ("A", "WepProductionRun"),
        ("B", "WepProductionRun"),
        ("C", "WepShipmentShip"),
        ("D", "meeting"),
        ("E", "meeting"),
        ("F", "meeting"),
        ("G", "WepProductionRun"),
    ]);
    for parent in &mut parents {
        parent.insert("work_effort_type_enum_id".into(), Value::string("WetEvent"));
    }
    for (i, start) in [(3, 10), (4, 12), (5, 17)] {
        parents[i].insert("estimated_start_date".into(), at(start));
        parents[i].insert("estimated_completion_date".into(), at(start + 5));
    }
    let assignment = |table: &Table, work: &str, start| {
        let mut row: ValueMap = table.columns.iter().cloned().map(|name| (name, Value::Null)).collect();
        row.insert(table.key[0].clone(), Value::string(work));
        row.insert(table.key[1].clone(), Value::string("same"));
        row.insert("from_date".into(), at(start));
        row
    };
    let assets = ["A", "B", "C", "D", "E", "F", "G"].map(|id| {
        let mut row = assignment(equipment, id, 1);
        if id == "G" {
            row.insert("status_id".into(), Value::string("WeaaRequestDenied"));
        }
        row
    });
    let products = [(1, "WeptConsume"), (2, "WeptProduce")].map(|(start, kind)| {
        let mut row = assignment(product, "A", start);
        row.insert("type_enum_id".into(), Value::string(kind));
        row
    });
    let mut source = MemorySource::new(vec![
        (work, parents),
        (equipment.clone(), assets.clone().into()),
        (product.clone(), products.into()),
    ]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts(&product.name).unwrap()["written"], 2);
    for (i, row) in assets.iter().enumerate() {
        let resolved = j.resolve(&equipment.name, &equipment.key(row).unwrap()).unwrap();
        assert_eq!(resolved.is_some(), matches!(i, 2 | 5 | 6));
    }
}

#[test]
fn java_pay_details_resolve_the_exact_day_after_interruption_and_block_missing_headers() {
    let (mut set, mut mapper) = frozen("java-people", "pay", people::prepare(&NOTHING));
    set.mappings.retain(|m| {
        matches!(
            m.name.as_str(),
            "employment_pay_history"
                | "employment_pay_history_social"
                | "employment_pay_history_medical"
                | "employment_pay_detail"
                | "empl_position_class_skill"
                | "employment_leave"
        )
    });
    let day = |d| Value::Date(jiff::civil::date(2024, 1, d));
    let emp = Value::string("staff");
    let mut tables = Vec::new();
    for m in set.mappings.iter().filter(|m| m.role == "primary") {
        let mut rows = Vec::new();
        for d in 1..=3 {
            let mut row: ValueMap = m.table.columns.iter().cloned().map(|key| (key, Value::Null)).collect();
            match m.name.as_str() {
                "employment_pay_history" if d == 2 => continue,
                "employment_pay_history" | "employment_pay_detail" => {
                    if m.name == "employment_pay_detail" {
                        row.insert("employment_pay_detail_id".into(), Value::string(format!("D{d}")));
                    }
                    row.insert("party_relationship_id".into(), emp.clone());
                    row.insert("pay_date".into(), day(d));
                    if m.name == "employment_pay_history" && d == 1 {
                        row.insert("social_taxable_pay_amount".into(), Value::I64(700));
                        row.insert("social_taxable_ytd_income".into(), Value::I64(900));
                    }
                }
                "employment_leave" => {
                    row.insert("party_relationship_id".into(), emp.clone());
                    row.insert("from_date".into(), day(d));
                    row.insert("thru_date".into(), day(2));
                }
                _ if d == 1 => {
                    row.insert("empl_position_class_id".into(), Value::string("class"));
                    row.insert("skill_type_enum_id".into(), Value::string("skill"));
                }
                _ => continue,
            }
            rows.push(row);
        }
        tables.push((m.table.clone(), rows));
    }
    let mut source = MemorySource::new(tables);
    let file = File::new();
    let mut j = file.open(&set, "resumed", true);
    let mut sink = Sink::default();
    assert!(run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "resumed", false);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(j.counts("employment_pay_detail").unwrap()["blocked"], 1);
    assert_eq!(j.counts("employment_leave").unwrap()["failed"], 1);
    for d in [1, 3] {
        let key = j
            .resolve("employment_pay_history", &[emp.clone(), day(d)])
            .unwrap()
            .unwrap();
        let row = &sink.rows[&encode(&[Value::string(format!("D{d}"))]).unwrap()];
        assert_eq!(row["employmentPayHistoryId"], key[0]);
        assert!(!row.contains_key("payDate") && !row.contains_key("partyRelationshipId"));
        assert!(!sink.rows[&encode(&key).unwrap()].contains_key("socialTaxablePayAmount"));
        // a tax basis is a row only where Java has an amount of it
        let basis = |id: &str| sink.rows.get(&encode(&[key[0].clone(), Value::string(id)]).unwrap());
        assert_eq!(basis("PrbsSocial").is_some(), d == 1);
        assert!(basis("PrbsMedical").is_none());
        if let Some(row) = basis("PrbsSocial") {
            assert_eq!(row["taxablePayAmount"], Value::I64(700));
            assert_eq!(row["taxableYtdIncome"], Value::I64(900));
        }
    }
    let skill = sink
        .rows
        .values()
        .find(|r| r.contains_key("emplPositionClassSkillId"))
        .unwrap();
    assert!(!skill.contains_key("fromDate"));
}

#[test]
fn java_deal_owners_conflict_across_parties_but_concurrent_contacts_are_valid() {
    let (mut set, mut mapper) = frozen("java-business-roles", "deal", periods::business_roles(&NOTHING));
    set.mappings.retain(|m| m.name == "sales_opportunity_party");
    let table = set.mappings[0].table.clone();
    let mut rows = vec![];
    for party in ["A", "B"] {
        for role in ["Contact", "OrgInternal", "SalesRepresentative", "SalesTeam"] {
            let mut row: ValueMap = table.columns.iter().cloned().map(|key| (key, Value::Null)).collect();
            row.insert("sales_opportunity_id".into(), Value::string("deal"));
            row.insert("party_id".into(), Value::string(party));
            row.insert("role_type_id".into(), Value::string(role));
            row.insert("from_date".into(), Value::Timestamp(jiff::Timestamp::UNIX_EPOCH));
            rows.push(row);
        }
    }
    let mut source = MemorySource::new(vec![(table.clone(), rows.clone())]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    run(&set, &mut source, &mut j, &mut mapper, &mut Sink::default(), 1, |_| {
        Ok(())
    })
    .unwrap();
    for row in rows {
        let found = j.resolve(&table.name, &table.key(&row).unwrap()).unwrap();
        assert_eq!(found.is_some(), row["role_type_id"].as_str() == Some("Contact"));
    }
}

#[test]
fn contact_policies_split_on_every_template_boundary_and_keep_all_references() {
    let (mut set, mut mapper) = frozen("java-marketing", "marketing", marketing::prepare(&NOTHING));
    set.mappings.retain(|m| m.table.name == "contact_list_email");
    let table = set.mappings[0].table.clone();
    let at = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let mut rows = Vec::new();
    for (list, kind, start, end, category) in [
        ("a", "CONT_SUB_NOT", 1, 0, "wiki"),
        ("a", "CONT_UNSUB_VER", 2, 5, "wiki"),
        ("a", "CONT_UNSUB_VER", 7, 8, "wiki"),
        ("b", "CONT_SUB_NOT", 2, 5, "wiki"),
        ("b", "CONT_SUB_NOT", 3, 8, "wiki"),
        ("c", "CONT_UNSUB_NOT", 3, 8, "wiki"),
        ("c", "CONT_UNSUB_VER", 3, 8, "other"),
        ("d", "CONT_EMAIL_TEMPLATE", 1, 4, "wiki"),
        ("d", "CONT_EMAIL_TEMPLATE", 4, 7, "other"),
        ("d", "CONT_UNSUB_NOT", 1, 4, ""),
        ("e", "CONT_SUB_NOT", 1, 0, "wiki"),
        ("e", "CONT_UNSUB_VER", 3, 3, "wiki"),
    ] {
        let mut row: ValueMap = table.columns.iter().cloned().map(|k| (k, Value::Null)).collect();
        for (name, value) in [
            ("contact_list_id", list),
            ("email_type_enum_id", kind),
            ("wiki_page_category_id", category),
            ("email_template_id", kind),
        ] {
            row.insert(name.into(), Value::string(value));
        }
        row.insert("from_date".into(), at(start));
        if end != 0 {
            row.insert("thru_date".into(), at(end));
        }
        row.insert("last_updated_stamp".into(), at(55));
        rows.push(row);
    }
    let mut source = MemorySource::new(vec![(table, rows)]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    assert!(run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "target", false);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(j.counts("contact_list_email").unwrap()["failed"], 4);
    assert_eq!(sink.rows.len(), 8);
    // an empty binding fails nothing: the list keeps its one policy
    let kept = sink
        .rows
        .values()
        .filter(|r| r["contactListId"] == Value::string("e"))
        .collect::<Vec<_>>();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["unsubscribeConfirmationRequired"], Value::string("N"));
    for (start, end, flag) in [(1, 2, "N"), (2, 5, "Y"), (5, 7, "N"), (7, 8, "Y"), (8, 0, "N")] {
        let policy = sink
            .rows
            .values()
            .find(|r| r["contactListId"] == Value::string("a") && r["fromDate"] == at(start))
            .unwrap();
        assert_eq!(policy["thruDate"], if end == 0 { Value::Null } else { at(end) });
        assert_eq!(policy["unsubscribeConfirmationRequired"], Value::string(flag));
        assert_eq!(policy["noticeEmailTemplateId"], Value::string("CONT_SUB_NOT"));
        assert_eq!(policy.contains_key("unsubscribeVerifyEmailTemplateId"), flag == "Y");
    }
    let category = |start| {
        sink.rows
            .values()
            .find(|r| r["contactListId"] == Value::string("d") && r["fromDate"] == at(start))
            .unwrap()
    };
    let joined = category(1);
    assert!(joined.contains_key("unsubscribeNoticeEmailTemplateId") && joined.contains_key("outgoingEmailTemplateId"));
    assert_eq!(joined["wikiPageCategoryId"], Value::string("wiki"));
    assert_eq!(category(4)["wikiPageCategoryId"], Value::string("other"));
    let contributions: i64 = j.conn.query_row(
        "SELECT count(*) FROM contact_policy_source s JOIN etl_key_map k ON k.mapping=s.mapping AND k.source_key=s.owner",
        [], |r| r.get(0),
    ).unwrap();
    assert_eq!(contributions, 11);
}

/// A campaign's organization is the party of its latest MarketingOrganization period (12 #48); an earlier organization's
/// ended period is history, and only periods of two parties that overlap refuse the campaign.
#[test]
fn a_campaign_takes_the_organization_of_its_latest_period_and_refuses_only_overlaps() {
    let (mut set, mut mapper) = frozen("java-marketing", "campaigns", marketing::prepare(&NOTHING));
    set.mappings
        .retain(|m| matches!(m.name.as_str(), "marketing_campaign" | "marketing_campaign_party"));
    let at = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let table = |name: &str| set.mappings.iter().find(|m| m.name == name).unwrap().table.clone();
    let (campaigns, parties) = (table("marketing_campaign"), table("marketing_campaign_party"));
    let blank = |t: &Table| -> ValueMap { t.columns.iter().cloned().map(|k| (k, Value::Null)).collect() };
    let campaign_rows = ["A", "B", "C", "D"]
        .map(|id| {
            let mut row = blank(&campaigns);
            row.insert("marketing_campaign_id".into(), Value::string(id));
            row
        })
        .to_vec();
    let mut party_rows = Vec::new();
    for (campaign, party, start, end) in [
        ("A", "P1", 1, 5),
        ("A", "P2", 5, 0),
        ("B", "P1", 1, 0),
        ("B", "P2", 3, 0),
        ("D", "P1", 1, 3),
    ] {
        let mut row = blank(&parties);
        row.insert("marketing_campaign_id".into(), Value::string(campaign));
        row.insert("party_id".into(), Value::string(party));
        row.insert("role_type_id".into(), Value::string("MarketingOrganization"));
        row.insert("from_date".into(), at(start));
        if end != 0 {
            row.insert("thru_date".into(), at(end));
        }
        party_rows.push(row);
    }
    let mut source = MemorySource::new(vec![(campaigns, campaign_rows), (parties, party_rows)]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(j.counts("marketing_campaign").unwrap()["failed"], 1);
    let owner = |id: &str| sink.rows[&encode(&[Value::string(id)]).unwrap()]["organizationPartyId"].clone();
    assert_eq!(owner("A"), Value::string("P2"));
    assert_eq!(owner("C"), Value::Null);
    assert_eq!(owner("D"), Value::string("P1"));
    assert!(j
        .resolve("marketing_campaign", &[Value::string("B")])
        .unwrap()
        .is_none());
}
