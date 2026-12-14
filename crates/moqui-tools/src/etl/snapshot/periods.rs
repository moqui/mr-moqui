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

//! Legacy periods whose business match is the original key without from_date.
//! Check the complete schedule before writing. A collision holds both rows for review.

use super::{
    journal::{db, encode},
    proof::project_columns,
    source::{SnapshotSource, Table},
    Journal, Mapper, Mapping, Outcome, Set,
};
use moqui_lib::{
    codec::hex_encode,
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;
use sha2::{Digest, Sha256};

struct Link {
    entity: &'static str,
    table: &'static str,
    scope: &'static str,
    fields: &'static str,
}

struct Periods;

pub fn party_contacts(snapshot: &str) -> (Set, impl Mapper) {
    prepare(snapshot, "java-party-contacts-1", &[Link {
        entity: "mantle.party.contact.PartyContactMech",
        table: "party_contact_mech",
        scope: "party_id contact_mech_id contact_mech_purpose_id",
        fields: "extension comments allow_solicitation used_since used_until verify_code verify_code_date verify_code_attempts",
    }])
}

pub fn catalog(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.product.category.ProductCategoryMember",
            table: "product_category_member",
            scope: "product_category_id product_id",
            fields: "comments sequence_num quantity",
        },
        Link {
            entity: "mantle.product.category.ProductCategoryRollup",
            table: "product_category_rollup",
            scope: "product_category_id parent_product_category_id",
            fields: "sequence_num",
        },
        Link {
            entity: "mantle.product.feature.ProductCategoryFeatGrpAppl",
            table: "product_category_feat_grp_appl",
            scope: "product_category_id product_feature_group_id",
            fields: "appl_type_enum_id",
        },
        Link {
            entity: "mantle.product.feature.ProductFeatureGroupAppl",
            table: "product_feature_group_appl",
            scope: "product_feature_group_id product_feature_id",
            fields: "sequence_num",
        },
    ];
    prepare(snapshot, "java-catalog-links-1", &links)
}

pub fn facilities(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.facility.FacilityGroupMember",
            table: "facility_group_member",
            scope: "facility_id facility_group_id",
            fields: "sequence_num",
        },
        Link {
            entity: "mantle.facility.FacilityContactMech",
            table: "facility_contact_mech",
            scope: "facility_id contact_mech_id contact_mech_purpose_id",
            fields: "extension comments",
        },
        Link {
            entity: "mantle.facility.FacilityParty",
            table: "facility_party",
            scope: "facility_id party_id role_type_id",
            fields: "",
        },
    ];
    prepare(snapshot, "java-facility-links-1", &links)
}

pub fn store_links(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.product.store.ProductStoreFacility",
            table: "product_store_facility",
            scope: "product_store_id facility_id",
            fields: "sequence_num",
        },
        Link {
            entity: "mantle.product.store.ProductStoreParty",
            table: "product_store_party",
            scope: "product_store_id party_id role_type_id",
            fields: "sequence_num",
        },
        Link {
            entity: "mantle.product.store.ProductStoreGroupMember",
            table: "product_store_group_member",
            scope: "product_store_group_id product_store_id",
            fields: "sequence_num",
        },
        Link {
            entity: "mantle.product.store.ProductStoreGroupParty",
            table: "product_store_group_party",
            scope: "product_store_group_id party_id role_type_id",
            fields: "",
        },
        Link {
            entity: "mantle.product.feature.ProductFeatureAppl",
            table: "product_feature_appl",
            scope: "product_id product_feature_id",
            fields: "appl_type_enum_id sequence_num amount recurring_amount feature_product_id",
        },
        Link {
            entity: "mantle.product.ProductParty",
            table: "product_party",
            scope: "product_id party_id role_type_id",
            fields: "sequence_num comments other_party_item_name other_party_item_id",
        },
        Link {
            entity: "mantle.product.subscription.ProductSubscriptionResource",
            table: "product_subscription_resource",
            scope: "product_id subscription_resource_id",
            fields: "purchase_from_date purchase_thru_date available_time available_time_uom_id use_count_limit use_time use_time_uom_id use_role_type_id",
        },
    ];
    prepare(snapshot, "java-store-links-1", &links)
}

pub fn merchandising(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.product.ProductAssoc",
            table: "product_assoc",
            scope: "product_id to_product_id product_assoc_type_enum_id",
            fields: "sequence_num reason quantity scrap_factor instruction routing_work_effort_id",
        },
        Link {
            entity: "mantle.product.store.ProductStoreCategory",
            table: "product_store_category",
            scope: "product_store_id product_category_id store_category_type_enum_id",
            fields: "sequence_num",
        },
    ];
    let (mut set, mapper) = prepare(snapshot, "java-merchandising-1", &links);
    // Java had a single configuration row per store/product and no effective dates.
    let key = vec![String::from("product_store_id"), String::from("product_id")];
    let mut columns = key.clone();
    columns.extend(["signature_required_enum_id", "last_updated_stamp"].map(String::from));
    set.mappings.push(Mapping {
        name: "product_store_product".into(),
        entity: "mantle.product.store.ProductStoreProduct".into(),
        role: "primary".into(),
        table: Table {
            name: "product_store_product".into(),
            schema: "public".into(),
            key,
            columns,
        },
    });
    (set, mapper)
}

pub fn work_links(snapshot: &str) -> (Set, impl Mapper) {
    let links = [Link {
        entity: "mantle.work.effort.WorkEffortAssoc",
        table: "work_effort_assoc",
        scope: "work_effort_id to_work_effort_id work_effort_assoc_type_enum_id",
        fields: "sequence_num",
    }];
    let (mut set, mapper) = prepare(snapshot, "java-work-links-1", &links);
    set.mappings.push(Mapping {
        name: "work_effort_recurrence_instance".into(),
        entity: "mantle.work.effort.WorkEffortRecurrenceInstance".into(),
        role: "instance".into(),
        table: set.mappings[0].table.clone(),
    });
    (set, mapper)
}

pub fn work_assignments(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.work.effort.WorkEffortParty",
            table: "work_effort_party",
            scope: "work_effort_id party_id role_type_id",
            fields: "status_id availability_enum_id delegate_reason_enum_id expectation_enum_id work_type_enum_id empl_position_class_id empl_position_id comments must_rsvp receive_notifications",
        },
        Link {
            entity: "mantle.work.effort.WorkEffortProduct",
            table: "work_effort_product",
            scope: "work_effort_id product_id",
            fields: "type_enum_id status_id estimated_quantity estimated_cost",
        },
        Link {
            entity: "mantle.work.effort.WorkEffortAssetAssign",
            table: "work_effort_asset_assign",
            scope: "work_effort_id asset_id",
            fields: "status_id allocated_cost comments",
        },
        Link {
            entity: "mantle.work.effort.WorkEffortContactMech",
            table: "work_effort_contact_mech",
            scope: "work_effort_id contact_mech_id contact_mech_purpose_id",
            fields: "extension comments",
        },
    ];
    prepare(snapshot, "java-work-assignments-1", &links)
}

pub fn asset_links(snapshot: &str) -> (Set, impl Mapper) {
    let links = [Link {
        entity: "mantle.product.asset.AssetPartyAssignment",
        table: "asset_party_assignment",
        scope: "asset_id party_id role_type_id",
        fields: "allocated_date status_id comments",
    }];
    let (mut set, mapper) = prepare(snapshot, "java-asset-links-1", &links);
    // The Java pool links were undated. Preserve both open bounds. A meter reading is an event.
    for (table, entity, keys, fields) in [
        ("asset_pool_party", "mantle.product.asset.AssetPoolParty", "asset_pool_id party_id", "role_type_id"),
        ("asset_pool_store", "mantle.product.asset.AssetPoolStore", "asset_pool_id product_store_id", ""),
        ("asset_meter", "mantle.product.maintenance.AssetMeter", "asset_id reading_date",
            "product_meter_type_id product_meter_id meter_value reading_reason_enum_id asset_maintenance_id work_effort_id user_id")
    ] {
        let key:Vec<_>=keys.split_whitespace().map(String::from).collect();
        let mut columns=key.clone();
        columns.extend(fields.split_whitespace().chain(["last_updated_stamp"]).map(String::from));
        set.mappings.push(Mapping {
            name:table.into(), entity:entity.into(), role:"primary".into(),
            table:Table{name:table.into(),schema:"public".into(),key,columns}
        });
    }
    (set, mapper)
}

pub(super) fn people(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.humanres.position.EmplPositionClassParty",
            table: "empl_position_class_party",
            scope: "empl_position_class_id party_id",
            fields: "comments",
        },
        Link {
            entity: "mantle.humanres.position.EmplPositionParty",
            table: "empl_position_party",
            scope: "empl_position_id party_id role_type_id",
            fields: "comments",
        },
        Link {
            entity: "mantle.humanres.employment.EmploymentBenefit",
            table: "employment_benefit",
            scope: "party_relationship_id benefit_type_id",
            fields: "cost actual_employer_paid_percent available_time",
        },
        Link {
            entity: "mantle.humanres.employment.EmploymentSalary",
            table: "employment_salary",
            scope: "party_relationship_id",
            fields: "pay_grade_id comments amount currency_uom_id time_period_type_id",
        },
        Link {
            entity: "mantle.humanres.rate.PayGradeSalary",
            table: "pay_grade_salary",
            scope: "pay_grade_id",
            fields: "amount min_amount max_amount currency_uom_id time_period_type_id",
        },
        Link {
            entity: "mantle.humanres.employment.PayrollAdjCalcParameter",
            table: "payroll_adj_calc_parameter",
            scope: "adj_calc_service_id parameter_name",
            fields: "parameter_value",
        },
        Link {
            entity: "mantle.humanres.employment.PayrollGarnishMinWage",
            table: "payroll_garnish_min_wage",
            scope: "state_or_country_geo_id time_period_type_id",
            fields: "minimum_wage range_low range_high",
        },
    ];
    prepare(snapshot, "java-people-1", &links)
}

pub fn business_roles(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.ledger.account.GlAccountCategoryMember",
            table: "gl_account_category_member",
            scope: "gl_account_id gl_account_category_id",
            fields: "amount_percentage",
        },
        Link {
            entity: "mantle.other.tax.TaxAuthorityParty",
            table: "tax_authority_party",
            scope: "party_id tax_authority_id",
            fields: "party_tax_id is_exempt is_nexus",
        },
        Link {
            entity: "mantle.request.RequestParty",
            table: "request_party",
            scope: "request_id party_id role_type_id",
            fields: "receive_notifications",
        },
        Link {
            entity: "mantle.request.requirement.RequirementParty",
            table: "requirement_party",
            scope: "requirement_id party_id role_type_id",
            fields: "",
        },
        Link {
            entity: "mantle.sales.opportunity.SalesOpportunityParty",
            table: "sales_opportunity_party",
            scope: "sales_opportunity_id party_id role_type_id",
            fields: "",
        },
    ];
    prepare(snapshot, "java-business-roles-1", &links)
}

pub(super) fn marketing(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.marketing.campaign.MarketingCampaignParty",
            table: "marketing_campaign_party",
            scope: "marketing_campaign_id party_id role_type_id",
            fields: "",
        },
        Link {
            entity: "mantle.marketing.contact.ContactListParty",
            table: "contact_list_party",
            scope: "contact_list_id party_id",
            fields: "status_id preferred_contact_mech_id opt_in_verify_code",
        },
    ];
    prepare(snapshot, "java-marketing-1", &links)
}

pub fn store_policies(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.product.store.ProductStoreSetting",
            table: "product_store_setting",
            scope: "product_store_id setting_type_enum_id",
            fields: "setting_value",
        },
        Link {
            entity: "mantle.product.store.ProductStoreEmail",
            table: "product_store_email",
            scope: "product_store_id email_type_enum_id",
            fields: "email_template_id header_image_path detail_link_path web_order_bcc",
        },
    ];
    prepare(snapshot, "java-store-policies-1", &links)
}

fn prepare(snapshot: &str, revision: &str, links: &[Link]) -> (Set, Periods) {
    let mappings = links
        .iter()
        .map(|link| {
            let key: Vec<_> = link
                .scope
                .split_whitespace()
                .chain(["from_date"])
                .map(String::from)
                .collect();
            let columns = key
                .iter()
                .cloned()
                .chain(
                    ["thru_date", "last_updated_stamp"]
                        .into_iter()
                        .chain(link.fields.split_whitespace())
                        .map(String::from),
                )
                .collect();
            Mapping {
                name: link.table.into(),
                entity: link.entity.into(),
                role: "primary".into(),
                table: Table {
                    name: link.table.into(),
                    schema: "public".into(),
                    key,
                    columns,
                },
            }
        })
        .collect();
    (
        Set {
            snapshot: snapshot.into(),
            revision: revision.into(),
            mappings,
        },
        Periods,
    )
}

const WORK_COLUMNS: [&str; 9] = [
    "work_effort_id",
    "purpose_enum_id",
    "status_id",
    "work_effort_type_enum_id",
    "actual_start_date",
    "actual_completion_date",
    "estimated_start_date",
    "estimated_completion_date",
    "recur_start_cron",
];

/// The reservation interval of an event is its meeting time. Other assignments use the
/// link's dates. Production runs and shipments are independent resource schedules.
fn reservation(work: &ValueMap, start: i64, end: i64) -> Result<Option<(&'static str, i64, i64)>, ()> {
    let status = work["status_id"].as_str();
    if status == Some("WeCancelled") || start == end {
        return Ok(None);
    }
    // Both purposes also use WetEvent. They book against link dates even when the
    // planned start and finish of the work effort are not yet known.
    match work["purpose_enum_id"].as_str() {
        Some("WepProductionRun") => {
            return Ok(matches!(
                status,
                Some("WeInPlanning" | "WeApproved" | "WeInProgress" | "WeOnHold")
            )
            .then_some(("run", start, end)))
        }
        Some("WepShipmentShip") => {
            return Ok((!matches!(status, Some("WeComplete" | "WeClosed"))).then_some(("shipment", start, end)))
        }
        _ => {}
    }
    if work["work_effort_type_enum_id"].as_str() == Some("WetEvent") {
        let time = |actual: &str, estimate: &str| match &work[actual] {
            Value::Timestamp(t) => Some(t.as_microsecond()),
            Value::Null => match &work[estimate] {
                Value::Timestamp(t) => Some(t.as_microsecond()),
                _ => None,
            },
            _ => None,
        };
        let a = time("actual_start_date", "estimated_start_date").ok_or(())?;
        if end <= a {
            return Ok(None);
        }
        let b = time("actual_completion_date", "estimated_completion_date").ok_or(())?;
        if b <= a || work["recur_start_cron"].as_str().is_some_and(|s| !s.trim().is_empty()) {
            return Err(());
        }
        return Ok(Some(("meeting", a, b)));
    }
    Ok(None)
}

impl Mapper for Periods {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let tx = journal.conn.transaction().map_err(db)?;
        tx.execute_batch(
            "
            DROP TABLE IF EXISTS temp.link_periods;
            CREATE TEMP TABLE link_periods (
                mapping TEXT, source_key TEXT, scope TEXT, start INTEGER, finish INTEGER,
                child TEXT, parent TEXT, conflict INTEGER DEFAULT 0, PRIMARY KEY (mapping,source_key)
            );",
        )
        .map_err(db)?;
        for m in mappings {
            if matches!(
                m.name.as_str(),
                "product_store_product"
                    | "work_effort_recurrence_instance"
                    | "asset_pool_party"
                    | "asset_pool_store"
                    | "asset_meter"
            ) {
                continue;
            }
            let work = if m.name == "work_effort_asset_assign" {
                Some(source.table(
                    "public",
                    "work_effort",
                    &WORK_COLUMNS.map(String::from),
                    &["work_effort_id".to_owned()],
                )?)
            } else {
                None
            };
            let mut insert = tx
                .prepare("INSERT INTO link_periods(mapping, source_key, scope, start, finish, child, parent) VALUES (?,?,?,?,?,?,?)")
                .map_err(db)?;
            let mut cursor = None;
            loop {
                let page = source.page(&m.table, cursor.as_deref(), limit)?;
                let Some(last) = page.last() else { break };
                cursor = Some(m.table.key(last)?);
                for row in page {
                    let key = m.table.key(&row)?;
                    let (start, end) = match (&row["from_date"], &row["thru_date"]) {
                        (Value::Timestamp(a), Value::Timestamp(b)) if a <= b => {
                            (a.as_microsecond(), b.as_microsecond())
                        }
                        (Value::Timestamp(a), Value::Null) => (a.as_microsecond(), i64::MAX),
                        _ => continue,
                    };
                    let scope = &key[..key.len() - 1];
                    if !scope.iter().all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty())) {
                        continue;
                    }
                    // The original key retains both endpoints. A pack can have only one
                    // content product and a store can have only one category in certain roles,
                    // so compare those schedules across targets.
                    let exclusive = (m.name == "product_assoc" && scope[2].as_str() == Some("PatPackagingFor"))
                        || (m.name == "product_store_category"
                            && matches!(
                                scope[2].as_str(),
                                Some(
                                    "PsctHomePage"
                                        | "PsctBrowseRoot"
                                        | "PsctSearch"
                                        | "PsctPromotions"
                                        | "PsctNewProducts"
                                        | "PsctFeatured"
                                        | "PsctViewAllow"
                                        | "PsctPurchaseAllow"
                                        | "PsctAdminAllow"
                                )
                            ));
                    if let Some(table) = &work {
                        // A denied request has no reservation and does not block reapplication.
                        if row["status_id"].as_str() == Some("WeaaRequestDenied") {
                            insert
                                .execute(params![
                                    m.name,
                                    encode(&key)?,
                                    encode(scope)?,
                                    start,
                                    start,
                                    None::<String>,
                                    None::<String>
                                ])
                                .map_err(db)?;
                            continue;
                        }
                        let Some(parent) = source.lookup(table, &key[..1])? else {
                            continue;
                        };
                        match reservation(&parent, start, end) {
                            Ok(Some((kind, a, b))) => {
                                insert
                                    .execute(params![
                                        "exclusive_asset",
                                        encode(&key)?,
                                        encode(&[Value::string(kind), scope[1].clone()])?,
                                        a,
                                        b,
                                        None::<String>,
                                        None::<String>
                                    ])
                                    .map_err(db)?;
                            }
                            Err(()) => {
                                insert
                                    .execute(params![
                                        "unverified_asset",
                                        encode(&key)?,
                                        encode(scope)?,
                                        start,
                                        end,
                                        None::<String>,
                                        None::<String>
                                    ])
                                    .map_err(db)?;
                            }
                            Ok(None) => {}
                        }
                    }
                    let scope = if m.name == "work_effort_product" && !row["type_enum_id"].is_null() {
                        &[scope[0].clone(), scope[1].clone(), row["type_enum_id"].clone()][..]
                    } else if (m.name == "asset_party_assignment" && scope[2].as_str() == Some("Custodian"))
                        || (m.name == "empl_position_party" && scope[2].as_str() == Some("Employee"))
                        || (m.name == "marketing_campaign_party" && scope[2].as_str() == Some("MarketingOrganization"))
                        || (m.name == "sales_opportunity_party"
                            && matches!(
                                scope[2].as_str(),
                                Some("OrgInternal" | "SalesRepresentative" | "SalesTeam")
                            ))
                    {
                        &[scope[0].clone(), scope[2].clone()][..]
                    } else if m.name == "work_effort_assoc"
                        && matches!(
                            scope[2].as_str(),
                            Some("WeatMilestone" | "WeatSprint" | "WeatRelease" | "WeatComponent")
                        )
                    {
                        &[scope[1].clone(), scope[2].clone()][..]
                    } else if exclusive {
                        &[scope[0].clone(), scope[2].clone()][..]
                    } else {
                        scope
                    };
                    let (child, parent) =
                        if m.name == "work_effort_assoc" && key[2].as_str() == Some("WeatRecurrenceInstance") {
                            // Recurrence IDs identify exceptions, not intervals. Check uniqueness on
                            // both the instance and the original occurrence, across all source pages.
                            insert
                                .execute(params![
                                    "work_effort_recurrence_instance",
                                    encode(&key)?,
                                    encode(scope)?,
                                    start,
                                    start,
                                    scope[1].as_str(),
                                    scope[0].as_str()
                                ])
                                .map_err(db)?;
                            continue;
                        } else if m.name == "product_category_rollup"
                            || (m.name == "work_effort_assoc" && key[2].as_str() == Some("WeatDependsOn"))
                        {
                            (scope[0].as_str(), scope[1].as_str())
                        } else {
                            (None, None)
                        };
                    insert
                        .execute(params![
                            m.name,
                            encode(&key)?,
                            encode(scope)?,
                            start,
                            end,
                            child,
                            parent
                        ])
                        .map_err(db)?;
                }
            }
        }
        // An interval intersects an earlier one iff any earlier end exceeds its start.
        // The next start is sufficient in the opposite direction. Skip empty cancellations.
        tx.execute_batch(
            "
            WITH schedule AS (
                SELECT rowid AS ordinal, start, finish,
                       max(finish) OVER (w ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS prior_end,
                       lead(start) OVER w AS next_start
                FROM link_periods WHERE start < finish
                WINDOW w AS (PARTITION BY mapping,scope ORDER BY start,rowid)
            )
            UPDATE link_periods SET conflict=1
            WHERE rowid IN (SELECT ordinal FROM schedule WHERE start < prior_end OR next_start < finish);
            UPDATE link_periods SET conflict=4 WHERE mapping='work_effort_asset_assign'
                AND source_key IN (SELECT source_key FROM link_periods WHERE mapping='exclusive_asset' AND conflict=1);
            UPDATE link_periods SET conflict=5 WHERE mapping='work_effort_asset_assign'
                AND source_key IN (SELECT source_key FROM link_periods WHERE mapping='unverified_asset');
        ",
        )
        .map_err(db)?;
        if mappings.iter().any(|m| m.name == "work_effort_assoc") {
            tx.execute_batch(
                "
                WITH instances AS (
                    SELECT rowid AS ordinal, count(*) OVER (PARTITION BY child) AS uses,
                        count(*) OVER (PARTITION BY parent,start) AS replacements
                    FROM link_periods WHERE mapping='work_effort_recurrence_instance'
                )
                UPDATE link_periods SET conflict=3 WHERE rowid IN
                    (SELECT ordinal FROM instances WHERE uses > 1 OR replacements > 1);
                ",
            )
            .map_err(db)?;
        }
        // Historical imports bypass entity ECAs. Walk each source edge with the intersection of
        // dates along its path. UNION deduplicates states (including pre-existing cycles) and
        // all bounds come from the input. Hold every edge of a cycle, never just the last one read.
        if mappings
            .iter()
            .any(|m| matches!(m.name.as_str(), "product_category_rollup" | "work_effort_assoc"))
        {
            tx.execute_batch(
                "
                CREATE INDEX link_children ON link_periods(child) WHERE child IS NOT NULL;
                WITH RECURSIVE paths(origin, mapping, child, parent, low, high) AS (
                    SELECT rowid, mapping, child, parent, start, finish FROM link_periods
                    WHERE mapping IN ('work_effort_assoc','product_category_rollup') AND child IS NOT NULL AND start < finish
                    UNION
                    SELECT p.origin, p.mapping, p.child, edge.parent, max(p.low, edge.start), min(p.high, edge.finish)
                    FROM paths p JOIN link_periods edge ON p.mapping = edge.mapping AND p.parent = edge.child
                    WHERE p.child <> p.parent AND edge.start < edge.finish
                      AND p.low < edge.finish AND edge.start < p.high
                )
                UPDATE link_periods SET conflict=2 WHERE rowid IN
                    (SELECT origin FROM paths WHERE child=parent);
                ",
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)
    }

    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        use rusqlite::OptionalExtension;
        let parts = mapping.table.key(source)?;
        let key = encode(&parts)?;
        if matches!(
            mapping.name.as_str(),
            "asset_meter" | "asset_pool_party" | "asset_pool_store"
        ) {
            let valid = parts[0].as_str().is_some_and(|s| !s.trim().is_empty())
                && if mapping.name == "asset_meter" {
                    matches!(parts[1], Value::Timestamp(_))
                } else {
                    parts[1].as_str().is_some_and(|s| !s.trim().is_empty())
                };
            return Ok(if valid {
                period_row(mapping, key, project_columns(source))
            } else {
                Outcome::Failed("invalid-asset-link")
            });
        }
        if mapping.name == "product_store_product" {
            if !parts.iter().all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                || !matches!(source["last_updated_stamp"], Value::Timestamp(_))
            {
                return Ok(Outcome::Failed("invalid-publication"));
            }
            let mut row = project_columns(source);
            row.insert("fromDate".into(), source["last_updated_stamp"].clone());
            return Ok(period_row(mapping, key, row));
        }
        if mapping.table.name == "work_effort_assoc" {
            let instance = parts[2].as_str() == Some("WeatRecurrenceInstance");
            if instance != (mapping.role == "instance") {
                return Ok(Outcome::Excluded("other-work-link-role"));
            }
            if parts[2].as_str() == Some("WeatRoutingComp") {
                // Java has neither a release decision nor the operation standards of that decision.
                return Ok(Outcome::Failed("review-routing-release"));
            }
        }
        let conflict: Option<i64> = journal
            .conn
            .prepare_cached("SELECT conflict FROM link_periods WHERE mapping=?1 AND source_key=?2")
            .map_err(db)?
            .query_row(params![mapping.name, key], |r| r.get(0))
            .optional()
            .map_err(db)?;
        match conflict {
            None => return Ok(Outcome::Failed("invalid-period")),
            Some(4) => return Ok(Outcome::Failed("exclusive-asset-booking")),
            Some(5) => return Ok(Outcome::Failed("review-event-schedule")),
            Some(3) => return Ok(Outcome::Failed("duplicate-recurrence-instance")),
            Some(2) if mapping.name == "work_effort_assoc" => return Ok(Outcome::Failed("dependency-cycle")),
            Some(2) => return Ok(Outcome::Failed("category-cycle")),
            Some(0) => {}
            Some(_) => return Ok(Outcome::Failed("overlapping-periods")),
        }
        if mapping.name == "work_effort_recurrence_instance" {
            if !source["thru_date"].is_null() || !source["sequence_num"].is_null() || parts[0] == parts[1] {
                return Ok(Outcome::Failed("review-recurrence-instance"));
            }
            let row: ValueMap = [
                ("workEffortId".into(), parts[1].clone()),
                ("seriesWorkEffortId".into(), parts[0].clone()),
                ("recurrenceDate".into(), parts[3].clone()),
                ("lastUpdatedStamp".into(), source["last_updated_stamp"].clone()),
            ]
            .into_iter()
            .collect();
            return Ok(Outcome::Write {
                key: vec![parts[1].clone()],
                row,
            });
        }
        // A Java address flag has no organization, marketing purpose, actor or grant time.
        // Retain refusals. Never turn an unverified grant into a permission for all organizations.
        if mapping.name == "party_contact_mech" {
            let flag = &source["allow_solicitation"];
            if !flag.is_null() && !matches!(flag.as_str(), Some("N" | "")) {
                return Ok(Outcome::Failed("review-contact-consent"));
            }
        }
        Ok(period_row(mapping, key, project_columns(source)))
    }
}

pub(super) fn period_row(mapping: &Mapping, key: String, mut row: ValueMap) -> Outcome {
    let digest = Sha256::new().chain_update(&mapping.name).chain_update(key).finalize();
    let id = Value::string(format!("JAVA_PD_{}", hex_encode(&digest[..16])));
    let short = mapping.entity.rsplit('.').next().unwrap_or_default();
    let field = format!("{}{}Id", short[..1].to_ascii_lowercase(), &short[1..]);
    row.insert(field, id.clone());
    Outcome::Write { key: vec![id], row }
}
