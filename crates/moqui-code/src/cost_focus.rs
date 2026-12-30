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

//! FOCUS 1.4 export (plan 18 §3.3, CO-FOCUS).
//!
//! [`export_day`] turns one UTC day of costs into FOCUS rows:
//!
//! - Each closed `AgentRunCost` row updated that day is one origin charge of service category
//!   `AI and Machine Learning`, allocated in full to its run.
//! - Each shared charge (Gateway, load balancer, egress) is one origin charge. It is split across the runs of the
//!   day in its currency, by their token amounts. With no run in its currency, one overhead row takes all of it.
//! - Each current (not superseded) `AgentCostAdjustment` row of the day is one `Adjustment` charge, unallocated.
//!
//! Split rows carry the allocated part in the four cost columns, the ratio in `AllocatedMethodDetails`, and the
//! project and run IDs in `AllocatedTags`. The last part of a split takes the rounding rest, so the parts of one
//! origin charge sum to it exactly. `x_OriginChargeId` names the origin charge of every row.
//!
//! [`validate`] checks the rows: the mandatory columns, the enum values, the date and tag formats, real nulls, one
//! currency per origin charge, and ratios that sum to 1. [`origin_sums`] gives each origin charge once, in its
//! currency, to compare with the bill.

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use rust_decimal::Decimal;
use serde_json::{json, Map, Value as Json};

use crate::cost::{decimal_of, RUN_COST};
use crate::cost_reconcile::{ADJUSTMENT, DAY_MS};
use crate::support::{millis_of, stamp, text_of};

/// The allocation method of split rows.
pub const METHOD_TOKENS: &str = "x_TokenShare";
/// The allocation method of a charge that belongs to one run.
pub const METHOD_DIRECT: &str = "x_Direct";
/// The scale of split parts.
const SCALE: u32 = 6;

/// The columns this export writes, in order.
pub const COLUMNS: &[&str] = &[
    "BilledCost",
    "EffectiveCost",
    "ListCost",
    "ContractedCost",
    "BillingCurrency",
    "BillingAccountId",
    "BillingPeriodStart",
    "BillingPeriodEnd",
    "ChargeCategory",
    "ChargeClass",
    "ChargeDescription",
    "ChargePeriodStart",
    "ChargePeriodEnd",
    "ServiceCategory",
    "ServiceName",
    "ServiceProviderName",
    "InvoiceIssuerName",
    "ResourceId",
    "Tags",
    "AllocatedMethodId",
    "AllocatedMethodDetails",
    "AllocatedResourceId",
    "AllocatedResourceName",
    "AllocatedTags",
    "x_OriginChargeId",
];

const MANDATORY: &[&str] = &[
    "BilledCost",
    "EffectiveCost",
    "ListCost",
    "ContractedCost",
    "BillingCurrency",
    "ChargeCategory",
    "ChargePeriodStart",
    "ChargePeriodEnd",
    "ServiceCategory",
    "x_OriginChargeId",
];

const CHARGE_CATEGORIES: &[&str] = &["Usage", "Purchase", "Tax", "Credit", "Adjustment"];

const SERVICE_CATEGORIES: &[&str] = &[
    "AI and Machine Learning",
    "Analytics",
    "Business Applications",
    "Compute",
    "Databases",
    "Developer Tools",
    "Multicloud",
    "Identity",
    "Integration",
    "Internet of Things",
    "Management and Governance",
    "Media",
    "Migration",
    "Mobile",
    "Networking",
    "Security",
    "Storage",
    "Web",
    "Other",
];

/// One charge from a bill that is not a run's own token cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedCharge {
    pub charge_id: String,
    pub provider: String,
    pub service_name: String,
    /// A FOCUS service category, such as `Networking`.
    pub service_category: String,
    pub description: String,
    pub billing_account: String,
    pub resource_id: Option<String>,
    pub currency: String,
    pub billed: Decimal,
    pub effective: Decimal,
    pub list: Decimal,
    pub contracted: Decimal,
}

/// One run that takes a part of the shared charges.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RunShare {
    run_id: String,
    project_id: Option<String>,
    currency: String,
    amount: Decimal,
}

/// The four cost columns of one row.
#[derive(Debug, Clone, Copy)]
struct Costs {
    billed: Decimal,
    effective: Decimal,
    list: Decimal,
    contracted: Decimal,
}

impl Costs {
    fn same(amount: Decimal) -> Self {
        Self {
            billed: amount,
            effective: amount,
            list: amount,
            contracted: amount,
        }
    }

    fn part(self, ratio: Decimal) -> Self {
        let cut = |value: Decimal| (value * ratio).round_dp(SCALE);
        Self {
            billed: cut(self.billed),
            effective: cut(self.effective),
            list: cut(self.list),
            contracted: cut(self.contracted),
        }
    }

    fn minus(self, other: Self) -> Self {
        Self {
            billed: self.billed - other.billed,
            effective: self.effective - other.effective,
            list: self.list - other.list,
            contracted: self.contracted - other.contracted,
        }
    }
}

/// FOCUS date-time text: `YYYY-MM-DDTHH:mm:ssZ` in UTC.
#[must_use]
pub fn focus_time(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis)
        .map(|stamp| stamp.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

fn number(value: Decimal) -> Json {
    Json::String(value.normalize().to_string())
}

fn opt(value: Option<&str>) -> Json {
    value.map_or(Json::Null, |text| Json::String(text.to_string()))
}

struct Base<'a> {
    origin: &'a str,
    category: &'a str,
    service_category: &'a str,
    service_name: &'a str,
    provider: &'a str,
    description: &'a str,
    account: Option<&'a str>,
    resource: Option<&'a str>,
    currency: &'a str,
    day_ms: i64,
}

fn row(base: &Base<'_>, costs: Costs) -> Map<String, Json> {
    let mut out = Map::new();
    out.insert("BilledCost".into(), number(costs.billed));
    out.insert("EffectiveCost".into(), number(costs.effective));
    out.insert("ListCost".into(), number(costs.list));
    out.insert("ContractedCost".into(), number(costs.contracted));
    out.insert("BillingCurrency".into(), json!(base.currency));
    out.insert("BillingAccountId".into(), opt(base.account));
    out.insert("BillingPeriodStart".into(), json!(focus_time(base.day_ms)));
    out.insert("BillingPeriodEnd".into(), json!(focus_time(base.day_ms + DAY_MS)));
    out.insert("ChargeCategory".into(), json!(base.category));
    out.insert("ChargeClass".into(), Json::Null);
    out.insert("ChargeDescription".into(), json!(base.description));
    out.insert("ChargePeriodStart".into(), json!(focus_time(base.day_ms)));
    out.insert("ChargePeriodEnd".into(), json!(focus_time(base.day_ms + DAY_MS)));
    out.insert("ServiceCategory".into(), json!(base.service_category));
    out.insert("ServiceName".into(), json!(base.service_name));
    out.insert("ServiceProviderName".into(), json!(base.provider));
    out.insert("InvoiceIssuerName".into(), json!(base.provider));
    out.insert("ResourceId".into(), opt(base.resource));
    out.insert("Tags".into(), json!({}));
    for column in [
        "AllocatedMethodId",
        "AllocatedMethodDetails",
        "AllocatedResourceId",
        "AllocatedResourceName",
    ] {
        out.insert(column.into(), Json::Null);
    }
    out.insert("AllocatedTags".into(), Json::Null);
    out.insert("x_OriginChargeId".into(), json!(base.origin));
    out
}

fn allocate(out: &mut Map<String, Json>, method: &str, ratio: Decimal, run: Option<&RunShare>) {
    out.insert("AllocatedMethodId".into(), json!(method));
    out.insert(
        "AllocatedMethodDetails".into(),
        json!({"Elements": [{"AllocatedRatio": number(ratio), "x_Basis": "tokenAmount"}]}),
    );
    let Some(run) = run else {
        out.insert("AllocatedResourceName".into(), json!("overhead"));
        return;
    };
    out.insert("AllocatedResourceId".into(), json!(run.run_id));
    out.insert("AllocatedResourceName".into(), json!(format!("run {}", run.run_id)));
    let mut tags = Map::new();
    tags.insert("x_RunId".into(), json!(run.run_id));
    if let Some(project) = &run.project_id {
        tags.insert("x_ProjectId".into(), json!(project));
    }
    out.insert("AllocatedTags".into(), Json::Object(tags));
}

/// Split one shared charge across `runs` of its currency, or to overhead with no such run.
fn split(base: &Base<'_>, costs: Costs, runs: &[&RunShare]) -> Vec<Map<String, Json>> {
    let total: Decimal = runs.iter().map(|run| run.amount).sum();
    if runs.is_empty() || total <= Decimal::ZERO {
        let mut out = row(base, costs);
        allocate(&mut out, METHOD_TOKENS, Decimal::ONE, None);
        return vec![out];
    }
    let mut rows = Vec::with_capacity(runs.len());
    let mut given = Costs::same(Decimal::ZERO);
    let mut given_ratio = Decimal::ZERO;
    for (index, run) in runs.iter().enumerate() {
        let last = index + 1 == runs.len();
        let ratio = if last {
            Decimal::ONE - given_ratio
        } else {
            (run.amount / total).round_dp(SCALE)
        };
        let part = if last { costs.minus(given) } else { costs.part(ratio) };
        given = Costs {
            billed: given.billed + part.billed,
            effective: given.effective + part.effective,
            list: given.list + part.list,
            contracted: given.contracted + part.contracted,
        };
        given_ratio += ratio;
        let mut out = row(base, part);
        allocate(&mut out, METHOD_TOKENS, ratio, Some(run));
        rows.push(out);
    }
    rows
}

fn run_shares(facade: &EntityFacade, day_ms: i64) -> Result<Vec<RunShare>, Error> {
    let rows = facade
        .find(RUN_COST)?
        .eq("status", moqui_lib::object::Value::string("closed"))
        .condition(Condition::greater_equal("updatedDate", stamp(day_ms)))
        .condition(Condition::less("updatedDate", stamp(day_ms + DAY_MS)))
        .disable_authz()
        .list()?;
    let mut shares: Vec<RunShare> = rows
        .iter()
        .filter_map(|row| {
            Some(RunShare {
                run_id: text_of(row, "runId")?,
                project_id: text_of(row, "projectId"),
                currency: text_of(row, "currencyUomId")?,
                amount: decimal_of(row, "tokenAmount")?,
            })
        })
        .collect();
    shares.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    Ok(shares)
}

/// The FOCUS rows of the UTC day that starts at `day_ms`.
///
/// # Errors
///
/// A database error, or two shared charges with one `charge_id` (a charge is exported once).
pub fn export_day(facade: &EntityFacade, day_ms: i64, shared: &[SharedCharge]) -> Result<Vec<Json>, Error> {
    let runs = run_shares(facade, day_ms)?;
    let mut rows = Vec::new();
    for run in &runs {
        let origin = format!("run:{}", run.run_id);
        let base = Base {
            origin: &origin,
            category: "Usage",
            service_category: "AI and Machine Learning",
            service_name: "LLM tokens",
            provider: "LLM provider",
            description: "Model tokens of one run",
            account: None,
            resource: Some(&run.run_id),
            currency: &run.currency,
            day_ms,
        };
        let mut out = row(&base, Costs::same(run.amount));
        allocate(&mut out, METHOD_DIRECT, Decimal::ONE, Some(run));
        rows.push(out);
    }
    let mut seen = BTreeSet::new();
    for charge in shared {
        if !seen.insert(charge.charge_id.as_str()) {
            return Err(Error::new(format!(
                "charge {} is in the export twice",
                charge.charge_id
            )));
        }
        let base = Base {
            origin: &charge.charge_id,
            category: "Usage",
            service_category: &charge.service_category,
            service_name: &charge.service_name,
            provider: &charge.provider,
            description: &charge.description,
            account: Some(&charge.billing_account),
            resource: charge.resource_id.as_deref(),
            currency: &charge.currency,
            day_ms,
        };
        let costs = Costs {
            billed: charge.billed,
            effective: charge.effective,
            list: charge.list,
            contracted: charge.contracted,
        };
        let mine: Vec<&RunShare> = runs.iter().filter(|run| run.currency == charge.currency).collect();
        rows.extend(split(&base, costs, &mine));
    }
    let adjustments = facade
        .find(ADJUSTMENT)?
        .condition(Condition::greater_equal("fromDate", stamp(day_ms)))
        .condition(Condition::less("fromDate", stamp(day_ms + DAY_MS)))
        .disable_authz()
        .list()?;
    for adjustment in adjustments.iter() {
        if millis_of(adjustment, "supersededDate").is_some() {
            continue;
        }
        let (Some(id), Some(currency), Some(amount)) = (
            text_of(adjustment, "adjustmentId"),
            text_of(adjustment, "currencyUomId"),
            decimal_of(adjustment, "amount"),
        ) else {
            continue;
        };
        let origin = format!("adjustment:{id}");
        let scope = text_of(adjustment, "billingScope");
        let description = format!(
            "{} reconcile adjustment",
            text_of(adjustment, "checkKind").unwrap_or_default()
        );
        let base = Base {
            origin: &origin,
            category: "Adjustment",
            service_category: "Other",
            service_name: "Cost reconcile",
            provider: "Agent Code",
            description: &description,
            account: scope.as_deref(),
            resource: None,
            currency: &currency,
            day_ms,
        };
        rows.push(row(&base, Costs::same(amount)));
    }
    Ok(rows.into_iter().map(Json::Object).collect())
}

fn is_focus_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 20
        && bytes[19] == b'Z'
        && bytes[10] == b'T'
        && crate::support::parse_iso(text).is_some_and(|millis| focus_time(millis) == text)
}

fn is_plain_number(text: &str) -> bool {
    !text.starts_with('+') && !text.contains(',') && !text.contains(['e', 'E']) && text.parse::<Decimal>().is_ok()
}

fn decimal(row: &Map<String, Json>, column: &str) -> Option<Decimal> {
    row.get(column)
        .and_then(Json::as_str)
        .and_then(|text| text.parse().ok())
}

/// The faults of `rows`; empty when they are valid FOCUS 1.4 rows of this export.
#[must_use]
pub fn validate(rows: &[Json]) -> Vec<String> {
    let mut faults = Vec::new();
    // origin -> (currency set, billed sum, ratio sum, row count)
    let mut origins: BTreeMap<String, (BTreeSet<String>, Decimal, Decimal, usize)> = BTreeMap::new();
    for (index, value) in rows.iter().enumerate() {
        let Some(row) = value.as_object() else {
            faults.push(format!("row {index}: not an object"));
            continue;
        };
        let mut fault = |text: String| faults.push(format!("row {index}: {text}"));
        for column in row.keys() {
            if !COLUMNS.contains(&column.as_str()) && !column.starts_with("x_") {
                fault(format!("unknown column {column}"));
            }
        }
        for column in COLUMNS {
            if !row.contains_key(*column) {
                fault(format!("{column} is missing"));
            }
        }
        for column in MANDATORY {
            if row.get(*column).is_none_or(Json::is_null) {
                fault(format!("{column} is null"));
            }
        }
        for (column, value) in row {
            if value.as_str() == Some("") {
                fault(format!("{column} is an empty string, not null"));
            }
        }
        for column in ["BilledCost", "EffectiveCost", "ListCost", "ContractedCost"] {
            if let Some(text) = row.get(column).and_then(Json::as_str) {
                if !is_plain_number(text) {
                    fault(format!("{column} {text} is not a plain decimal"));
                }
            }
        }
        for column in [
            "BillingPeriodStart",
            "BillingPeriodEnd",
            "ChargePeriodStart",
            "ChargePeriodEnd",
        ] {
            match row.get(column) {
                Some(Json::String(text)) if is_focus_time(text) => {}
                Some(Json::Null) | None => {}
                Some(other) => fault(format!("{column} {other} is not YYYY-MM-DDTHH:mm:ssZ")),
            }
        }
        let category = row.get("ChargeCategory").and_then(Json::as_str).unwrap_or_default();
        if !CHARGE_CATEGORIES.contains(&category) {
            fault(format!("ChargeCategory {category} is not a FOCUS value"));
        }
        match row.get("ChargeClass") {
            Some(Json::Null) | None => {}
            Some(Json::String(text)) if text == "Correction" => {}
            Some(other) => fault(format!("ChargeClass {other} is not a FOCUS value")),
        }
        let service = row.get("ServiceCategory").and_then(Json::as_str).unwrap_or_default();
        if !SERVICE_CATEGORIES.contains(&service) {
            fault(format!("ServiceCategory {service} is not a FOCUS value"));
        }
        if !row.get("Tags").is_some_and(Json::is_object) {
            fault("Tags is not a JSON object".into());
        }
        let method = row.get("AllocatedMethodId").filter(|value| !value.is_null());
        let ratio = row
            .get("AllocatedMethodDetails")
            .and_then(|details| details.get("Elements"))
            .and_then(Json::as_array)
            .map(|elements| {
                elements
                    .iter()
                    .filter_map(|element| element.get("AllocatedRatio").and_then(Json::as_str))
                    .filter_map(|text| text.parse::<Decimal>().ok())
                    .sum::<Decimal>()
            });
        match (method, ratio) {
            (Some(_), None) => fault("AllocatedMethodDetails has no Elements".into()),
            (None, Some(_)) => fault("AllocatedMethodDetails is set without AllocatedMethodId".into()),
            _ => {}
        }
        if method.is_none() {
            for column in ["AllocatedResourceId", "AllocatedResourceName", "AllocatedTags"] {
                if row.get(column).is_some_and(|value| !value.is_null()) {
                    fault(format!("{column} is set on a row that is not allocated"));
                }
            }
        }
        if let (Some(Json::Object(tags)), Some(Json::Object(allocated))) = (row.get("Tags"), row.get("AllocatedTags")) {
            for key in allocated.keys().filter(|key| tags.contains_key(*key)) {
                fault(format!("AllocatedTags repeats the tag {key}"));
            }
        }
        let Some(origin) = row.get("x_OriginChargeId").and_then(Json::as_str) else {
            continue;
        };
        let entry = origins.entry(origin.to_string()).or_default();
        if let Some(currency) = row.get("BillingCurrency").and_then(Json::as_str) {
            entry.0.insert(currency.to_string());
        }
        entry.1 += decimal(row, "BilledCost").unwrap_or_default();
        entry.2 += ratio.unwrap_or(Decimal::ONE);
        entry.3 += 1;
    }
    for (origin, (currencies, _, ratio, count)) in &origins {
        if currencies.len() > 1 {
            faults.push(format!("charge {origin}: {} currencies", currencies.len()));
        }
        if *ratio != Decimal::ONE {
            faults.push(format!(
                "charge {origin}: the ratios of its {count} rows sum to {ratio}, not 1"
            ));
        }
    }
    faults
}

/// The billed sum of each origin charge in `rows`, to compare with the bill: each charge once, in its currency.
#[must_use]
pub fn origin_sums(rows: &[Json]) -> BTreeMap<String, (String, Decimal)> {
    let mut sums: BTreeMap<String, (String, Decimal)> = BTreeMap::new();
    for row in rows.iter().filter_map(Json::as_object) {
        let (Some(origin), Some(currency)) = (
            row.get("x_OriginChargeId").and_then(Json::as_str),
            row.get("BillingCurrency").and_then(Json::as_str),
        ) else {
            continue;
        };
        let entry = sums
            .entry(origin.to_string())
            .or_insert_with(|| (currency.to_string(), Decimal::ZERO));
        entry.1 += decimal(row, "BilledCost").unwrap_or_default();
    }
    sums
}
