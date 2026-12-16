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
    overlap::{bounds, conflict, disjoint, Installed, Period, Schedule, INSTALLED, INSTALLED_REASON, OVERLAP},
    shared::{
        camel, field, id_field, is_id, period_id, period_row, primary, project_columns, same_value, table, Pages,
    },
    source::SnapshotSource,
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

struct Link {
    entity: &'static str,
    table: &'static str,
    scope: &'static str,
    fields: &'static str,
}

/// The dated links of a set, checked against each other and the rows `target` holds.
pub(super) struct Periods<'a> {
    target: &'a dyn Installed,
}

pub(super) fn party_contacts(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
    prepare(target, &[Link {
        entity: "mantle.party.contact.PartyContactMech",
        table: "party_contact_mech",
        scope: "party_id contact_mech_id contact_mech_purpose_id",
        fields: "extension comments allow_solicitation used_since used_until verify_code verify_code_date verify_code_attempts",
    }])
}

pub(super) fn catalog(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

pub(super) fn facilities(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

pub(super) fn store_links(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

pub(super) fn merchandising(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    let (mut mappings, mapper) = prepare(target, &links);
    // Java had a single configuration row per store/product and no effective dates.
    mappings.push(primary(
        "mantle.product.store.ProductStoreProduct",
        table(
            "product_store_product",
            "product_store_id product_id",
            "signature_required_enum_id last_updated_stamp",
        ),
    ));
    (mappings, mapper)
}

pub(super) fn work_links(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
    let links = [Link {
        entity: "mantle.work.effort.WorkEffortAssoc",
        table: "work_effort_assoc",
        scope: "work_effort_id to_work_effort_id work_effort_assoc_type_enum_id",
        fields: "sequence_num",
    }];
    let (mut mappings, mapper) = prepare(target, &links);
    mappings.push(Mapping {
        name: "work_effort_recurrence_instance".into(),
        entity: "mantle.work.effort.WorkEffortRecurrenceInstance".into(),
        role: "instance".into(),
        table: mappings[0].table.clone(),
    });
    (mappings, mapper)
}

pub(super) fn work_assignments(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

pub(super) fn asset_links(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
    let links = [Link {
        entity: "mantle.product.asset.AssetPartyAssignment",
        table: "asset_party_assignment",
        scope: "asset_id party_id role_type_id",
        fields: "allocated_date status_id comments",
    }];
    let (mut mappings, mapper) = prepare(target, &links);
    // The Java pool links were undated. Preserve both open bounds. A meter reading is an event.
    for (name, entity, keys, fields) in [
        (
            "asset_pool_party",
            "mantle.product.asset.AssetPoolParty",
            "asset_pool_id party_id",
            "role_type_id last_updated_stamp",
        ),
        (
            "asset_pool_store",
            "mantle.product.asset.AssetPoolStore",
            "asset_pool_id product_store_id",
            "last_updated_stamp",
        ),
        (
            "asset_meter",
            "mantle.product.maintenance.AssetMeter",
            "asset_id reading_date",
            "product_meter_type_id product_meter_id meter_value reading_reason_enum_id asset_maintenance_id work_effort_id user_id last_updated_stamp",
        ),
    ] {
        mappings.push(primary(entity, table(name, keys, fields)));
    }
    (mappings, mapper)
}

pub(super) fn people(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

pub(super) fn business_roles(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

pub(super) fn marketing(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

pub(super) fn store_policies(target: &dyn Installed) -> (Vec<Mapping>, Periods<'_>) {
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
    prepare(target, &links)
}

fn prepare<'a>(target: &'a dyn Installed, links: &[Link]) -> (Vec<Mapping>, Periods<'a>) {
    let mappings = links
        .iter()
        .map(|link| {
            let keys = format!("{} from_date", link.scope);
            let columns = format!("thru_date last_updated_stamp {}", link.fields);
            primary(link.entity, table(link.table, &keys, &columns))
        })
        .collect();
    (mappings, Periods { target })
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

/// Java's rows for one meeting moved out of its series. Read with the links of `work_effort_assoc`.
const INSTANCE: &str = "work_effort_recurrence_instance";
const CONTACT: &str = "party_contact_mech";
/// The schedules of shared equipment: one production run, shipment or meeting at a time.
const EQUIPMENT: &str = "exclusive_asset";

/// How the rows of a mapping are dated.
#[derive(Clone, Copy, PartialEq)]
enum Dates {
    /// By `from_date`, the last part of the key, and `thru_date`.
    Period,
    /// Not at all: Java had one row, which was and is in effect.
    Undated,
    /// Not at all, and the row is taken as in effect since its last update.
    Updated,
}

/// `None` for a mapping with no schedule: a meter reading is an event.
fn dates(name: &str) -> Option<Dates> {
    match name {
        "asset_meter" => None,
        "product_store_product" => Some(Dates::Updated),
        "asset_pool_party" | "asset_pool_store" | "empl_position_class_skill" | "market_segment_party" => {
            Some(Dates::Undated)
        }
        _ => Some(Dates::Period),
    }
}

impl Dates {
    /// The source row's period in microseconds, or `None` when its dates are not a period.
    fn of(self, row: &ValueMap) -> Option<(i64, i64)> {
        let start = match self {
            Self::Undated => return Some((i64::MIN, i64::MAX)),
            Self::Updated => &row["last_updated_stamp"],
            Self::Period => &row["from_date"],
        };
        let end = if self == Self::Period {
            &row["thru_date"]
        } else {
            &Value::Null
        };
        bounds(start, end).filter(|(a, b)| !start.is_null() && a <= b)
    }
}

/// What of `scope`, the Java key without its date, holds one period at a time. The original key retains both
/// endpoints, so a role that only one row may have is compared across the others. `kind` is a work effort product's type.
fn exclusive_scope(name: &str, scope: &[Value], kind: Option<&Value>) -> Vec<Value> {
    let role = scope.last().and_then(Value::as_str);
    match (name, role) {
        ("work_effort_product", _) => scope.iter().chain(kind.filter(|k| !k.is_null())).cloned().collect(),
        // a pack has one content product, a store one category in each of these roles
        ("product_assoc", Some("PatPackagingFor"))
        | (
            "product_store_category",
            Some(
                "PsctHomePage" | "PsctBrowseRoot" | "PsctSearch" | "PsctPromotions" | "PsctNewProducts"
                | "PsctFeatured" | "PsctViewAllow" | "PsctPurchaseAllow" | "PsctAdminAllow",
            ),
        )
        | ("asset_party_assignment", Some("Custodian"))
        | ("empl_position_party", Some("Employee"))
        | ("marketing_campaign_party", Some("MarketingOrganization"))
        | ("sales_opportunity_party", Some("OrgInternal" | "SalesRepresentative" | "SalesTeam")) => {
            vec![scope[0].clone(), scope[2].clone()]
        }
        ("work_effort_assoc", Some("WeatMilestone" | "WeatSprint" | "WeatRelease" | "WeatComponent")) => {
            vec![scope[1].clone(), scope[2].clone()]
        }
        _ => scope.to_vec(),
    }
}

/// Child and parent of a link that may not lead back to itself.
fn ancestry<'a>(name: &str, scope: &'a [Value]) -> Option<(&'a str, &'a str)> {
    if name == "product_category_rollup" || (name == "work_effort_assoc" && scope[2].as_str() == Some("WeatDependsOn"))
    {
        scope[0].as_str().zip(scope[1].as_str())
    } else {
        None
    }
}

impl Periods<'_> {
    /// Put one source row in the schedule. `work` is the work effort of an equipment assignment, if the source has it.
    fn add_source(
        schedule: &Schedule<'_>,
        m: &Mapping,
        dates: Dates,
        row: &ValueMap,
        work: Option<Option<ValueMap>>,
    ) -> Result<(), Error> {
        let parts = m.table.key(row)?;
        let key = encode(&parts)?;
        schedule.make(&m.name, &period_id(&m.name, &key))?;
        let scope = if dates == Dates::Period {
            &parts[..parts.len() - 1]
        } else {
            &parts[..]
        };
        let Some((start, finish)) = dates.of(row).filter(|_| scope.iter().all(is_id)) else {
            return Ok(());
        };
        let put = |mapping: &str, scope: &[Value], start: i64, finish: i64, edge: Option<(&str, &str)>| {
            schedule.add(&Period {
                source: Some((mapping, &key)),
                pool: mapping,
                scope,
                start,
                finish,
                edge,
            })
        };
        if let Some(work) = work {
            // A denied request has no reservation and does not block reapplication.
            if field(row, "status_id") == Some("WeaaRequestDenied") {
                return put(&m.name, scope, start, start, None);
            }
            let Some(work) = work else {
                return Ok(());
            };
            match reservation(&work, start, finish) {
                Ok(Some((kind, a, b))) => put(EQUIPMENT, &[Value::string(kind), scope[1].clone()], a, b, None)?,
                Err(()) => put("unverified_asset", scope, start, finish, None)?,
                Ok(None) => {}
            }
        }
        if m.name == "work_effort_assoc" && scope[2].as_str() == Some("WeatRecurrenceInstance") {
            // Recurrence IDs identify exceptions, not intervals. Check uniqueness on
            // both the instance and the original occurrence, across all source pages.
            schedule.make(INSTANCE, &scope[1])?;
            return put(INSTANCE, scope, start, start, scope[1].as_str().zip(scope[0].as_str()));
        }
        let exclusive = exclusive_scope(&m.name, scope, row.get("type_enum_id"));
        put(&m.name, &exclusive, start, finish, ancestry(&m.name, scope))
    }

    /// Put the rows the target holds in the schedule of `m`, but those this set made in an earlier run.
    fn add_installed(&self, schedule: &Schedule<'_>, m: &Mapping, dates: Dates) -> Result<(), Error> {
        let parts = match dates {
            Dates::Period => &m.table.key[..m.table.key.len() - 1],
            _ => &m.table.key[..],
        };
        let id = id_field(&m.entity);
        let booking = m.name == "work_effort_asset_assign";
        let mut fields: Vec<_> = parts.iter().map(|part| camel(part)).collect();
        fields.extend([id.clone(), "fromDate".into(), "thruDate".into()]);
        if booking {
            fields.push("statusId".into());
        } else if m.name == "work_effort_product" {
            fields.push("typeEnumId".into());
        }
        self.target.rows(&m.entity, &fields, None, &mut |row| {
            let scope: Vec<_> = fields[..parts.len()].iter().map(|field| row[field].clone()).collect();
            let Some((start, finish)) = bounds(&row["fromDate"], &row["thruDate"]) else {
                return Ok(());
            };
            if !scope.iter().all(is_id)
                || schedule.made(&m.name, &row[&id])?
                || (booking && field(&row, "statusId") == Some("WeaaRequestDenied"))
            {
                return Ok(());
            }
            let put = |pool: &str, scope: &[Value], start: i64, finish: i64, edge: Option<(&str, &str)>| {
                schedule.add(&Period {
                    source: None,
                    pool,
                    scope,
                    start,
                    finish,
                    edge,
                })
            };
            if booking {
                let work = self.installed_work(&scope[0])?;
                if let Some(Ok(Some((kind, a, b)))) = work.map(|work| reservation(&work, start, finish)) {
                    put(EQUIPMENT, &[Value::string(kind), scope[1].clone()], a, b, None)?;
                }
            }
            let exclusive = exclusive_scope(&m.name, &scope, row.get("typeEnumId"));
            put(&m.name, &exclusive, start, finish, ancestry(&m.name, &scope))
        })
    }

    /// The id of the one installed contact in the way of `row`, when it is the same in every field: its dates, and what it
    /// says. The stamp is the install's own.
    fn same_contact(&self, m: &Mapping, row: &ValueMap) -> Result<Option<Value>, Error> {
        let id = id_field(&m.entity);
        let mut fields: Vec<_> = row.keys().filter(|name| *name != "lastUpdatedStamp").cloned().collect();
        fields.push(id.clone());
        let (mut same, mut others) = (None, false);
        self.target.rows(
            &m.entity,
            &fields,
            Some(("partyId", &row["partyId"])),
            &mut |installed| {
                let scope = ["contactMechId", "contactMechPurposeId"];
                if scope.iter().any(|name| installed[*name] != row[*name])
                    || disjoint(
                        &installed["fromDate"],
                        &installed["thruDate"],
                        &row["fromDate"],
                        &row["thruDate"],
                    )
                {
                    return Ok(());
                }
                if installed
                    .iter()
                    .all(|(name, value)| *name == id || same_value(value, &row[name]))
                {
                    same = Some(installed[&id].clone());
                } else {
                    others = true;
                }
                Ok(())
            },
        )?;
        Ok(same.filter(|_| !others))
    }

    /// A work effort of the target, under the source's column names.
    fn installed_work(&self, id: &Value) -> Result<Option<ValueMap>, Error> {
        let fields = WORK_COLUMNS.map(camel);
        let mut found = None;
        self.target.rows(
            "mantle.work.effort.WorkEffort",
            &fields,
            Some(("workEffortId", id)),
            &mut |row| {
                let columns = WORK_COLUMNS.iter().zip(&fields);
                found = Some(
                    columns
                        .map(|(name, field)| ((*name).into(), row[field].clone()))
                        .collect(),
                );
                Ok(())
            },
        )?;
        Ok(found)
    }

    fn add_installed_instances(&self, schedule: &Schedule<'_>, m: &Mapping) -> Result<(), Error> {
        let fields = ["seriesWorkEffortId", "workEffortId", "recurrenceDate"].map(String::from);
        self.target.rows(&m.entity, &fields, None, &mut |row| {
            let scope = [row["seriesWorkEffortId"].clone(), row["workEffortId"].clone()];
            let Some((at, _)) = bounds(&row["recurrenceDate"], &Value::Null) else {
                return Ok(());
            };
            if !scope.iter().all(is_id) || schedule.made(INSTANCE, &scope[1])? {
                return Ok(());
            }
            schedule.add(&Period {
                source: None,
                pool: INSTANCE,
                scope: &scope,
                start: at,
                finish: at,
                edge: scope[1].as_str().zip(scope[0].as_str()),
            })
        })
    }
}

impl Mapper for Periods<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let tx = journal.conn.transaction().map_err(db)?;
        let schedule = Schedule::open(&tx)?;
        for m in mappings {
            if m.name == INSTANCE {
                self.add_installed_instances(&schedule, m)?;
                continue;
            }
            let Some(dates) = dates(&m.name) else { continue };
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
            let mut pages = Pages::new(&m.table, limit);
            while let Some(page) = pages.next(source)? {
                for row in page {
                    let work = match &work {
                        Some(table) => Some(source.lookup(table, &m.table.key(&row)?[..1])?),
                        None => None,
                    };
                    Self::add_source(&schedule, m, dates, &row, work)?;
                }
            }
            // an installed wage table that is the same as the source's is the seed, which People reconciles itself
            if m.name != super::people::WAGE {
                self.add_installed(&schedule, m, dates)?;
            }
        }
        schedule.mark_overlaps()?;
        tx.execute_batch(&format!(
            "
            UPDATE link_periods SET conflict=4 WHERE mapping='work_effort_asset_assign' AND source_key IN
                (SELECT source_key FROM link_periods WHERE mapping='{EQUIPMENT}' AND conflict IN ({OVERLAP},{INSTALLED}));
            UPDATE link_periods SET conflict=5 WHERE mapping='work_effort_asset_assign'
                AND source_key IN (SELECT source_key FROM link_periods WHERE mapping='unverified_asset');"
        ))
        .map_err(db)?;
        if mappings.iter().any(|m| m.name == "work_effort_assoc") {
            tx.execute_batch(&format!(
                "
                WITH instances AS (
                    SELECT rowid AS ordinal, count(*) OVER (PARTITION BY child) AS uses,
                        count(*) OVER (PARTITION BY parent,start) AS replacements
                    FROM link_periods WHERE pool='{INSTANCE}'
                )
                UPDATE link_periods SET conflict=3 WHERE rowid IN
                    (SELECT ordinal FROM instances WHERE uses > 1 OR replacements > 1);"
            ))
            .map_err(db)?;
        }
        // Historical imports bypass entity ECAs. Walk each source edge with the intersection of
        // dates along its path, through the target's own links too. UNION deduplicates states (including
        // pre-existing cycles) and all bounds come from the input. Hold every edge of a cycle, never just the last one
        // read.
        if mappings
            .iter()
            .any(|m| matches!(m.name.as_str(), "product_category_rollup" | "work_effort_assoc"))
        {
            tx.execute_batch(
                "
                CREATE INDEX link_children ON link_periods(child) WHERE child IS NOT NULL;
                WITH RECURSIVE paths(origin, pool, child, parent, low, high) AS (
                    SELECT rowid, pool, child, parent, start, finish FROM link_periods
                    WHERE mapping IN ('work_effort_assoc','product_category_rollup') AND child IS NOT NULL AND start < finish
                    UNION
                    SELECT p.origin, p.pool, p.child, edge.parent, max(p.low, edge.start), min(p.high, edge.finish)
                    FROM paths p JOIN link_periods edge ON p.pool = edge.pool AND p.parent = edge.child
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
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let parts = mapping.table.key(source)?;
        let key = encode(&parts)?;
        let found = conflict(journal, &mapping.name, &key)?;
        let held = found == Some(INSTALLED);
        match dates(&mapping.name) {
            None => {
                return Ok(if is_id(&parts[0]) && matches!(parts[1], Value::Timestamp(_)) {
                    period_row(mapping, &key, project_columns(source))
                } else {
                    Outcome::Failed("invalid-asset-link")
                });
            }
            Some(Dates::Undated) => {
                return Ok(if !parts.iter().all(is_id) {
                    Outcome::Failed("invalid-asset-link")
                } else if held {
                    Outcome::Failed(INSTALLED_REASON)
                } else {
                    period_row(mapping, &key, project_columns(source))
                });
            }
            Some(Dates::Updated) => {
                if !parts.iter().all(is_id) || !matches!(source["last_updated_stamp"], Value::Timestamp(_)) {
                    return Ok(Outcome::Failed("invalid-publication"));
                }
                if held {
                    return Ok(Outcome::Failed(INSTALLED_REASON));
                }
                let mut row = project_columns(source);
                row.insert("fromDate".into(), source["last_updated_stamp"].clone());
                return Ok(period_row(mapping, &key, row));
            }
            Some(Dates::Period) => {}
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
        // Java and MR both install some contacts (the payroll tax authorities'): the same one is there already.
        if mapping.name == CONTACT && found == Some(INSTALLED) {
            if let Some(id) = self.same_contact(mapping, &project_columns(source))? {
                return Ok(Outcome::Reconciled(vec![id]));
            }
        }
        match found {
            None => return Ok(Outcome::Failed("invalid-period")),
            Some(INSTALLED) => return Ok(Outcome::Failed(INSTALLED_REASON)),
            Some(5) => return Ok(Outcome::Failed("review-event-schedule")),
            Some(4) => return Ok(Outcome::Failed("exclusive-asset-booking")),
            Some(3) => return Ok(Outcome::Failed("duplicate-recurrence-instance")),
            Some(2) if mapping.name == "work_effort_assoc" => return Ok(Outcome::Failed("dependency-cycle")),
            Some(2) => return Ok(Outcome::Failed("category-cycle")),
            Some(0) => {}
            Some(_) => return Ok(Outcome::Failed("overlapping-periods")),
        }
        if mapping.name == INSTANCE {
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
        if mapping.name == CONTACT {
            let flag = &source["allow_solicitation"];
            if !flag.is_null() && !matches!(flag.as_str(), Some("N" | "")) {
                return Ok(Outcome::Failed("review-contact-consent"));
            }
            // bound to an installed row on another target, which this one does not have
            let id = period_id(&mapping.name, &key);
            if assigned.is_some_and(|bound| bound != std::slice::from_ref(&id)) {
                return Ok(Outcome::Failed("missing-installed-contact"));
            }
        }
        Ok(period_row(mapping, &key, project_columns(source)))
    }
}
