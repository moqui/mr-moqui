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

//! Source rows against the rows the target already holds.

use super::*;

fn at(us: i64) -> Value {
    Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap())
}

/// A row of `names`, each `name=value`; a value that is a number is an instant, and `-` is null.
fn row(names: &str) -> ValueMap {
    names
        .split_whitespace()
        .map(|part| {
            let (name, value) = part.split_once('=').unwrap();
            let value = match value.parse() {
                Ok(us) => at(us),
                Err(_) if value == "-" => Value::Null,
                Err(_) => Value::string(value),
            };
            (name.to_string(), value)
        })
        .collect()
}

/// The rows of `m`'s table, with each column a row does not name null.
fn rows(m: &Mapping, named: &[&str]) -> (Table, Vec<ValueMap>) {
    let full = named.iter().map(|names| {
        let named = row(names);
        assert!(named.keys().all(|name| m.table.columns.contains(name)), "{names}");
        let value = |column: &String| named.get(column).cloned().unwrap_or(Value::Null);
        m.table
            .columns
            .iter()
            .map(|column| (column.clone(), value(column)))
            .collect()
    });
    (m.table.clone(), full.collect())
}

/// Run `name` over `tables` and give each source row's outcome in key order: its reason, or `written`.
fn outcomes(
    name: &str,
    prepared: (Vec<Mapping>, impl Mapper),
    keep: &[&str],
    tables: impl Fn(&[Mapping]) -> Vec<(Table, Vec<ValueMap>)>,
) -> Vec<String> {
    let (mut set, mut mapper) = super::frozen(name, "held", prepared);
    set.mappings.retain(|m| keep.contains(&m.name.as_str()));
    let mut source = MemorySource::new(tables(&set.mappings));
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    run(&set, &mut source, &mut j, &mut mapper, &mut Sink::default(), 2, |_| {
        Ok(())
    })
    .unwrap();
    reasons(&j)
}

fn reasons(j: &Journal) -> Vec<String> {
    let mut query = j
        .conn
        .prepare("SELECT coalesce(reason,state) FROM outcome WHERE state<>'excluded' ORDER BY mapping,source_key")
        .unwrap();
    let rows = query.query_map([], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

const HELD: &str = overlap::INSTALLED_REASON;

#[test]
fn a_period_over_an_installed_one_fails_alone_and_a_resume_does_not_meet_its_own_rows() {
    const MEMBER: &str = "mantle.product.category.ProductCategoryMember";
    let seed = row("productCategoryMemberId=SEED productCategoryId=C productId=P fromDate=5 thruDate=9");
    let source = |m: &[Mapping]| {
        vec![rows(
            &m[0],
            &[
                "product_category_id=C product_id=P from_date=1 thru_date=5",
                "product_category_id=C product_id=P from_date=6 thru_date=7",
                "product_category_id=C product_id=P from_date=9",
                "product_category_id=C product_id=Q from_date=6",
            ],
        )]
    };
    let mut target = Held(vec![(MEMBER, seed)]);
    let file = File::new();
    let mut sink = Sink::default();
    let mut set = {
        let (mut set, mut mapper) = super::frozen("java-catalog-links", "resume", periods::catalog(&target));
        set.mappings.truncate(1);
        let mut j = file.open(&set, "target", true);
        let mut source = MemorySource::new(source(&set.mappings));
        // the first page commits, the second stops before its checkpoint
        let mut pages = 0;
        let stopped = run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| {
            pages += 1;
            if pages == 2 {
                return Err(Error::new("fixture interruption"));
            }
            Ok(())
        });
        assert!(stopped.is_err());
        set
    };
    assert_eq!(sink.rows.len(), 2);
    target.0.extend(sink.rows.values().map(|row| (MEMBER, row.clone())));
    let (mappings, mut mapper) = periods::catalog(&target);
    set.mappings = mappings;
    set.mappings.truncate(1);
    let mut j = file.open(&set, "target", false);
    let mut frozen = MemorySource::new(source(&set.mappings));
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(reasons(&j), ["written", HELD, "written", "written"]);
    assert_eq!(sink.rows.len(), 3);
}

#[test]
fn each_set_compares_its_own_exclusive_scope_with_the_target() {
    // one store has one category to browse from, whichever it is
    let target = Held(vec![(
        "mantle.product.store.ProductStoreCategory",
        row("productStoreCategoryId=S productStoreId=store productCategoryId=A storeCategoryTypeEnumId=PsctBrowseRoot fromDate=1"),
    )]);
    let found = outcomes(
        "java-merchandising",
        periods::merchandising(&target),
        &["product_store_category"],
        |m| {
            vec![rows(
                &m[0],
                &[
                    "product_store_id=store product_category_id=B store_category_type_enum_id=PsctBrowseRoot from_date=4",
                    "product_store_id=store product_category_id=B store_category_type_enum_id=PsctOther from_date=4",
                ],
            )]
        },
    );
    assert_eq!(found, [HELD, "written"]);

    // a Java publication is in effect since its last update, and a pool link always
    let target = Held(vec![
        (
            "mantle.product.store.ProductStoreProduct",
            row("productStoreProductId=S productStoreId=store productId=A fromDate=1 thruDate=4"),
        ),
        (
            "mantle.product.store.ProductStoreProduct",
            row("productStoreProductId=T productStoreId=store productId=B fromDate=1 thruDate=6"),
        ),
        (
            "mantle.product.asset.AssetPoolStore",
            row("assetPoolStoreId=S assetPoolId=pool productStoreId=A fromDate=1 thruDate=2"),
        ),
    ]);
    let found = outcomes(
        "java-merchandising",
        periods::merchandising(&target),
        &["product_store_product"],
        |m| {
            vec![rows(
                &m[0],
                &[
                    "product_store_id=store product_id=A last_updated_stamp=5",
                    "product_store_id=store product_id=B last_updated_stamp=5",
                ],
            )]
        },
    );
    assert_eq!(found, ["written", HELD]);
    let found = outcomes(
        "java-asset-links",
        periods::asset_links(&target),
        &["asset_pool_store"],
        |m| {
            vec![rows(
                &m[0],
                &[
                    "asset_pool_id=pool product_store_id=A",
                    "asset_pool_id=pool product_store_id=B",
                ],
            )]
        },
    );
    assert_eq!(found, [HELD, "written"]);
}

#[test]
fn installed_work_links_and_bookings_are_in_the_way_of_imported_ones() {
    const ASSOC: &str = "mantle.work.effort.WorkEffortAssoc";
    const BOOKING: &str = "mantle.work.effort.WorkEffortAssetAssign";
    const WORK: &str = "mantle.work.effort.WorkEffort";
    // the installed link B to C closes a loop for A to B to C to A, and a series has one exception for an occurrence
    let target = Held(vec![
        (
            ASSOC,
            row("workEffortAssocId=S workEffortId=B toWorkEffortId=C workEffortAssocTypeEnumId=WeatDependsOn fromDate=1"),
        ),
        (
            "mantle.work.effort.WorkEffortRecurrenceInstance",
            row("workEffortId=moved seriesWorkEffortId=series recurrenceDate=3"),
        ),
    ]);
    let found = outcomes(
        "java-work-links",
        periods::work_links(&target),
        &["work_effort_assoc", "work_effort_recurrence_instance"],
        |m| {
            let kind = "work_effort_assoc_type_enum_id";
            vec![rows(
                &m[0],
                &[
                    &format!("work_effort_id=A to_work_effort_id=B {kind}=WeatDependsOn from_date=1"),
                    &format!("work_effort_id=C to_work_effort_id=A {kind}=WeatDependsOn from_date=1 thru_date=2"),
                    &format!("work_effort_id=D to_work_effort_id=A {kind}=WeatDependsOn from_date=1"),
                    &format!("work_effort_id=series to_work_effort_id=I {kind}=WeatRecurrenceInstance from_date=3"),
                    &format!("work_effort_id=series to_work_effort_id=J {kind}=WeatRecurrenceInstance from_date=4"),
                ],
            )]
        },
    );
    assert_eq!(
        found,
        [
            "dependency-cycle",
            "dependency-cycle",
            "written",
            "duplicate-recurrence-instance",
            "written"
        ]
    );

    // a press booked by an installed run is taken from another run, and not from a shipment
    let target = Held(vec![
        (WORK, row("workEffortId=run purposeEnumId=WepProductionRun statusId=WeApproved")),
        (
            BOOKING,
            row("workEffortAssetAssignId=S workEffortId=run assetId=press fromDate=1 thruDate=5"),
        ),
        (
            BOOKING,
            row("workEffortAssetAssignId=T workEffortId=run assetId=mill statusId=WeaaRequestDenied fromDate=1 thruDate=5"),
        ),
    ]);
    let found = outcomes(
        "java-work-assignments",
        periods::work_assignments(&target),
        &["work_effort_asset_assign"],
        |m| {
            let work = periods_tests::work_parents(&[("later", "WepProductionRun"), ("ship", "WepShipmentShip")]);
            let booked = rows(
                &m[0],
                &[
                    "work_effort_id=later asset_id=mill from_date=4",
                    "work_effort_id=later asset_id=press from_date=4",
                    "work_effort_id=ship asset_id=press from_date=4",
                ],
            );
            vec![work, booked]
        },
    );
    assert_eq!(found, ["written", "exclusive-asset-booking", "written"]);
}

#[test]
fn installed_classifications_and_list_policies_are_compared_by_type_and_list() {
    let target = Held(vec![
        (
            "mantle.party.PartyClassification",
            row("partyClassificationId=Large classificationTypeEnumId=Size"),
        ),
        (
            "mantle.party.PartyClassificationAppl",
            row("partyClassificationApplId=S partyId=P partyClassificationId=Large fromDate=3"),
        ),
    ]);
    let found = outcomes(
        "java-classifications",
        classifications::prepare(&target),
        &["party_classification_appl"],
        |m| {
            let classes = shared::table(
                "party_classification",
                "party_classification_id",
                "classification_type_enum_id",
            );
            let class = |id: &str, kind: &str| {
                row(&format!(
                    "party_classification_id={id} classification_type_enum_id={kind}"
                ))
            };
            let links = rows(
                &m[0],
                &[
                    "party_id=P party_classification_id=Other from_date=4",
                    "party_id=P party_classification_id=Small from_date=1 thru_date=3",
                    "party_id=P party_classification_id=Small from_date=3",
                ],
            );
            vec![(classes, vec![class("Other", "Trade"), class("Small", "Size")]), links]
        },
    );
    assert_eq!(found, ["written", "written", HELD]);

    let target = Held(vec![(
        "mantle.marketing.contact.ContactListPolicy",
        row("contactListPolicyId=S contactListId=a fromDate=3"),
    )]);
    let found = outcomes(
        "java-marketing",
        marketing::prepare(&target),
        &["contact_list_email"],
        |m| {
            vec![rows(
                &m[0],
                &[
                    "contact_list_id=a email_type_enum_id=CONT_SUB_NOT from_date=1 thru_date=3 email_template_id=T",
                    "contact_list_id=a email_type_enum_id=CONT_SUB_NOT from_date=4 email_template_id=T",
                    "contact_list_id=b email_type_enum_id=CONT_SUB_NOT from_date=4 email_template_id=T",
                ],
            )]
        },
    );
    assert_eq!(found, ["written", HELD, "written"]);
}

/// A contact Java and MR both install is the same row. One with other dates, or that says something else, is in the way,
/// and a target without the row another target had fails it for review.
#[test]
fn an_installed_contact_that_is_the_sources_is_taken_as_the_same_one() {
    const CONTACT: &str = "mantle.party.contact.PartyContactMech";
    let web = "contactMechPurposeId=WebUrlPayment fromDate=5000";
    let target = Held(vec![
        (
            CONTACT,
            row(&format!("partyContactMechId=PCM_A partyId=IRS contactMechId=A {web}")),
        ),
        (
            CONTACT,
            row(&format!(
                "partyContactMechId=PCM_B partyId=IRS contactMechId=B {web} comments=changed"
            )),
        ),
        (
            CONTACT,
            row(
                "partyContactMechId=PCM_C partyId=IRS contactMechId=C contactMechPurposeId=WebUrlPayment fromDate=6000",
            ),
        ),
    ]);
    let named = ["A", "B", "C", "D"].map(|contact| {
        format!(
            "party_id=IRS contact_mech_id={contact} contact_mech_purpose_id=WebUrlPayment from_date=5000 last_updated_stamp=9000"
        )
    });
    let source = |m: &[Mapping]| {
        let named = named.iter().map(String::as_str).collect::<Vec<_>>();
        MemorySource::new(vec![rows(&m[0], &named)])
    };
    let (set, mut mapper) = super::frozen("java-party-contacts", "contacts", periods::party_contacts(&target));
    let file = File::new();
    let mut j = file.open(&set, "installed", true);
    let mut sink = Sink::default();
    run(
        &set,
        &mut source(&set.mappings),
        &mut j,
        &mut mapper,
        &mut sink,
        2,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(reasons(&j), ["written", HELD, HELD, "written"]);
    assert_eq!(sink.rows.len(), 1);
    let key = set.mappings[0].table.key(&row(&named[0])).unwrap();
    assert_eq!(
        j.resolve("party_contact_mech", &key).unwrap(),
        Some(vec![Value::string("PCM_A")])
    );
    drop(j);
    let (_, mut mapper) = super::frozen("java-party-contacts", "contacts", periods::party_contacts(&NOTHING));
    let mut j = file.open(&set, "bare", false);
    let mut sink = Sink::default();
    run(
        &set,
        &mut source(&set.mappings),
        &mut j,
        &mut mapper,
        &mut sink,
        2,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(j.counts("party_contact_mech").unwrap()["failed"], 1);
    assert_eq!(sink.rows.len(), 3);
}

/// An installed wage table that is the source's is taken as the same one, and another over it is a conflict.
#[test]
fn an_installed_wage_table_is_the_seed_or_in_the_way() {
    const WAGE: &str = "mantle.humanres.employment.PayrollGarnishMinWage";
    let wage = |id: &str, place: &str, amount: &str| {
        let mut saved = row(&format!(
            "payrollGarnishMinWageId={id} stateOrCountryGeoId={place} timePeriodTypeId=week fromDate=1"
        ));
        saved.insert("minimumWage".into(), Value::Decimal(amount.parse().unwrap()));
        (WAGE, saved)
    };
    let target = Held(vec![wage("S", "AZ", "7.25"), wage("T", "CA", "9")]);
    let found = outcomes("java-people", people::prepare(&target), &[people::WAGE], |m| {
        let (table, mut source) = rows(
            &m[0],
            &["AZ", "CA", "NV"]
                .map(|place| format!("state_or_country_geo_id={place} time_period_type_id=week from_date=1"))
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        for row in &mut source {
            row.insert("minimum_wage".into(), Value::Decimal("7.250000".parse().unwrap()));
        }
        vec![(table, source)]
    });
    assert_eq!(found, ["written", "conflicting-wage-table", "written"]);
}

/// The rows of a target come from its database by field, whatever the operator may view.
#[test]
fn the_facade_gives_the_rows_of_an_entity_by_field() {
    const MEMBER: &str = "moqui.security.UserGroupMember";
    let facade = moqui_core::testing::open();
    for (id, user) in [("1", "a"), ("2", "b")] {
        let mut member = facade.make_value(MEMBER).unwrap();
        for (name, value) in row(&format!(
            "userGroupMemberId=M{id} userGroupId=group userId={user} fromDate=7000"
        )) {
            member.set(&name, value);
        }
        member.create(&facade).unwrap();
    }
    let read = |by: Option<(&str, &Value)>| {
        let mut found = Vec::new();
        let fields = ["userGroupMemberId", "fromDate", "thruDate"].map(String::from);
        facade
            .rows(MEMBER, &fields, by, &mut |row| {
                found.push(row);
                Ok(())
            })
            .unwrap();
        found
    };
    assert_eq!(read(None).len(), 2);
    assert_eq!(
        read(Some(("userId", &Value::string("b")))),
        [row("userGroupMemberId=M2 fromDate=7000 thruDate=-")]
    );
    // a set looks up a row of another entity for each row it reads, beside the cursor of the first
    let fields = ["userId".to_string()];
    let mut beside = 0;
    facade
        .rows(MEMBER, &fields, None, &mut |row| {
            facade.rows(MEMBER, &fields, Some(("userId", &row["userId"])), &mut |_| {
                beside += 1;
                Ok(())
            })
        })
        .unwrap();
    assert_eq!(beside, 2);
}
