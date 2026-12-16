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

/// The frozen facts of the tests below.
fn evidence_source() -> MemorySource {
    let data = owners::evidence()
        .into_iter()
        .map(|table| {
            let rows: Vec<Vec<&str>> = match table.name.as_str() {
                "party_role" => vec![vec!["A", "OrgInternal"], vec!["B", "OrgInternal"]],
                "facility" => vec![vec!["ROOM", "", "WH"], vec!["WH", "A", ""]],
                "time_period" => vec![vec!["FY", "B"]],
                "product_store" => vec![vec!["SHOP", "B"]],
                "work_effort" => vec![
                    vec!["bad", "project", "other", "", "", "WetTask", ""],
                    vec!["child", "project", "", "person", "", "WetTask", ""],
                    vec!["other", "", "", "B", "", "WetProject", ""],
                    vec!["production", "", "", "", "ROOM", "WetTask", "WepProductionRun"],
                    vec!["project", "", "", "person", "", "WetProject", ""],
                ],
                "work_effort_party" => vec![
                    vec!["project", "A", "Vendor", "start", "end"],
                    vec!["project", "B", "Vendor", "end", ""],
                ],
                "requirement_party" => vec![
                    vec!["req", "A", "OrgInternal", "date", ""],
                    vec!["req", "B", "OrgInternal", "date", ""],
                ],
                "return_header" => vec![vec!["R", "A", "B"]],
                "physical_inventory" => vec![vec!["PI", "ROOM"]],
                "physical_inventory_count" => vec![vec!["line", "PI", "ROOM"]],
                "asset_issuance" => vec![vec!["move", "SERIAL", "WH"]],
                "asset" => vec![vec!["SERIAL", "customer", "WH"]],
                _ => vec![],
            };
            let values = rows
                .into_iter()
                .map(|row| {
                    assert_eq!(row.len(), table.columns.len());
                    table
                        .columns
                        .iter()
                        .cloned()
                        .zip(row.into_iter().map(|v| match v {
                            "" => Value::Null,
                            "start" | "date" => Value::Timestamp(jiff::Timestamp::from_microsecond(100).unwrap()),
                            "end" => Value::Timestamp(jiff::Timestamp::from_microsecond(101).unwrap()),
                            _ => Value::string(v),
                        }))
                        .collect()
                })
                .collect();
            (table, values)
        })
        .collect();
    MemorySource::new(data)
}

#[test]
fn ownership_is_rebuilt_from_frozen_facts_on_resume_and_ambiguous_rows_are_held() {
    let (set, mut owner) = frozen("java-owners", "org-proof", owners::prepare(100, &NOTHING));
    let file = File::new();
    let mut source = evidence_source();
    for first in [true, false] {
        let mut journal = file.open(&set, "out", first);
        owner.preflight(&set.mappings, &mut source, &mut journal, 1).unwrap();
        let mut project = |name: &str, fields: &[(&str, &str)]| {
            let m = set.mappings.iter().find(|m| m.name == name).unwrap();
            let mut row: ValueMap = m.table.key.iter().map(|k| (k.clone(), Value::string("id"))).collect();
            for (k, v) in fields {
                row.insert((*k).into(), Value::string(*v));
            }
            owner.project(m, &row, None, &journal).unwrap()
        };
        assert!(matches!(
            project("request", &[("product_store_id", "SHOP"), ("facility_id", "WH")]),
            Outcome::Failed("owner_conflict")
        ));
        assert!(matches!(
            project("requirement", &[("requirement_id", "req")]),
            Outcome::Failed("owner_conflict")
        ));
        assert!(matches!(
            project("budget", &[("time_period_id", "missing")]),
            Outcome::Failed("owner_unknown")
        ));
        // a request naming a store of no internal organization, or work missing from the source, is not intake
        assert!(matches!(
            project("request", &[("product_store_id", "NOWHERE")]),
            Outcome::Failed("owner_unknown")
        ));
        assert!(matches!(
            project("request", &[("root_work_effort_id", "gone")]),
            Outcome::Failed("owner_unknown")
        ));
        assert!(matches!(
            project("work_effort", &[("work_effort_id", "bad")]),
            Outcome::Failed("owner_conflict")
        ));
        assert!(matches!(
            project(
                "asset_detail",
                &[
                    ("asset_id", "SERIAL"),
                    ("asset_issuance_id", "move"),
                    ("physical_inventory_count_id", "line")
                ]
            ),
            Outcome::Failed("owner_conflict")
        ));
        for (name, values, want) in [
            ("work_effort", vec![("work_effort_id", "production")], Some("A")),
            ("work_effort", vec![("work_effort_id", "child")], Some("A")),
            ("request", vec![("root_work_effort_id", "project")], Some("A")),
            ("request", vec![], None),
            (
                "request",
                vec![("request_type_enum_id", "RqtHrCase"), ("facility_id", "WH")],
                None,
            ),
            (
                "tax_statement",
                vec![("time_period_id", "FY"), ("party_id", "A")],
                Some("B"),
            ),
            ("asset_detail", vec![("asset_id", "SERIAL")], Some("A")),
            ("return_item", vec![("return_id", "R")], None),
        ] {
            let Outcome::Write { row, .. } = project(name, &values) else {
                panic!("missing {name}")
            };
            assert_eq!(row["organizationPartyId"].as_str(), want);
            if name == "return_item" {
                assert_eq!(row["returnVendorPartyId"].as_str(), Some("A"));
                assert_eq!(row["returnCustomerPartyId"].as_str(), Some("B"));
            }
        }
    }
}

/// A record the target installed, as the holiday calendar Mantle and Java both seed, is taken as the same one, never
/// written over; one that differs is for review.
#[test]
fn an_installed_record_is_the_same_one_or_for_review() {
    let fields = shared::table("t", "workEffortId", "organizationPartyId");
    let installed = Held(vec![
        (
            "mantle.work.effort.WorkEffort",
            named(&fields, "workEffortId=production organizationPartyId=A"),
        ),
        (
            "mantle.work.effort.WorkEffort",
            named(&fields, "workEffortId=child organizationPartyId=B"),
        ),
    ]);
    let (set, mut owner) = frozen("java-owners", "installed", owners::prepare(100, &installed));
    let file = File::new();
    let mut source = evidence_source();
    let mut journal = file.open(&set, "out", true);
    owner.preflight(&set.mappings, &mut source, &mut journal, 1).unwrap();
    let m = set.mappings.iter().find(|m| m.name == "work_effort").unwrap();
    let mut project = |id: &str| {
        let row: ValueMap = [("work_effort_id".to_string(), Value::string(id))]
            .into_iter()
            .collect();
        owner.project(m, &row, None, &journal).unwrap()
    };
    assert!(matches!(project("production"), Outcome::Reconciled(_)));
    assert!(matches!(project("child"), Outcome::Failed("installed-row-differs")));
    assert!(matches!(project("project"), Outcome::Write { .. }));
}
