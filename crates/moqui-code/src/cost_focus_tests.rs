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

//! CO-FOCUS (plan 18 §8): one day exports as valid FOCUS 1.4 rows, with shared charges split across runs and
//! overhead, and each charge reconciles once, in its currency.

use std::path::PathBuf;
use std::str::FromStr;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use rust_decimal::Decimal;
use serde_json::{json, Value as Json};

use crate::cost::RUN_COST;
use crate::cost_focus::{export_day, focus_time, origin_sums, validate, SharedCharge};
use crate::cost_reconcile::{ADJUSTMENT, DAY_MS};
use crate::support::stamp;

const DAY: i64 = 1_800_000_000_000 - 1_800_000_000_000 % DAY_MS;

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn add_run(facade: &EntityFacade, run: &str, project: &str, amount: &str, currency: &str, status: &str, at: i64) {
    let mut row = facade.make_value(RUN_COST).unwrap();
    row.set("runId", Value::string(run));
    row.set("projectId", Value::string(project));
    row.set("tokenAmount", Value::Decimal(dec(amount)));
    row.set("currencyUomId", Value::string(currency));
    row.set("status", Value::string(status));
    row.set("updatedDate", stamp(at));
    row.create(facade).unwrap();
}

fn add_adjustment(facade: &EntityFacade, id: &str, amount: &str, superseded: bool) {
    let mut row = facade.make_value(ADJUSTMENT).unwrap();
    row.set("adjustmentId", Value::string(id));
    row.set("checkKind", Value::string("cloud"));
    row.set("billingScope", Value::string("tag-a"));
    row.set("fromDate", stamp(DAY));
    row.set("thruDate", stamp(DAY + DAY_MS));
    row.set("billRevision", Value::string(id));
    row.set("currencyUomId", Value::string("USD"));
    row.set("amount", Value::Decimal(dec(amount)));
    row.set("supersededDate", if superseded { stamp(DAY + 5) } else { Value::Null });
    row.create(facade).unwrap();
}

fn charge(id: &str, service: &str, category: &str, currency: &str, amount: &str) -> SharedCharge {
    SharedCharge {
        charge_id: id.into(),
        provider: "Cloud".into(),
        service_name: service.into(),
        service_category: category.into(),
        description: format!("{service} for the day"),
        billing_account: "acct-1".into(),
        resource_id: Some(format!("res-{id}")),
        currency: currency.into(),
        billed: dec(amount),
        effective: dec(amount),
        list: dec(amount),
        contracted: dec(amount),
    }
}

fn rows_of<'a>(rows: &'a [Json], origin: &str) -> Vec<&'a Json> {
    rows.iter()
        .filter(|row| row["x_OriginChargeId"] == json!(origin))
        .collect()
}

#[test]
fn focus_time_is_utc_seconds() {
    assert_eq!(focus_time(1_800_000_000_123), "2027-01-15T08:00:00Z");
}

#[test]
fn one_day_exports_valid_split_rows() {
    let facade = facade();
    add_run(&facade, "r1", "p1", "1", "USD", "closed", DAY + 10);
    add_run(&facade, "r2", "p2", "2", "USD", "closed", DAY + 20);
    add_run(&facade, "r3", "p1", "9", "USD", "live", DAY + 30);
    add_run(&facade, "r4", "p1", "9", "USD", "closed", DAY - 1);
    add_run(&facade, "r5", "p3", "4", "EUR", "closed", DAY + 40);
    add_adjustment(&facade, "a-old", "5", true);
    add_adjustment(&facade, "a-new", "-0.25", false);
    let shared = vec![
        charge("gw", "Gateway", "Networking", "USD", "10"),
        charge("lb", "Load balancer", "Networking", "EUR", "3"),
        charge("eg", "Egress", "Networking", "JPY", "7"),
    ];
    let rows = export_day(&facade, DAY, &shared).unwrap();
    assert_eq!(validate(&rows), Vec::<String>::new());

    // Run token charges: r1, r2 and r5 only (r3 is live, r4 is the day before).
    assert_eq!(rows_of(&rows, "run:r1").len(), 1);
    assert!(rows_of(&rows, "run:r3").is_empty() && rows_of(&rows, "run:r4").is_empty());
    let r1 = rows_of(&rows, "run:r1")[0];
    assert_eq!(r1["ServiceCategory"], json!("AI and Machine Learning"));
    assert_eq!(r1["AllocatedTags"], json!({"x_RunId": "r1", "x_ProjectId": "p1"}));

    // Gateway USD 10 splits 1:2 over r1 and r2; the last part takes the rest.
    let gw = rows_of(&rows, "gw");
    assert_eq!(gw.len(), 2);
    assert_eq!(gw[0]["BilledCost"], json!("3.33333"));
    assert_eq!(gw[1]["BilledCost"], json!("6.66667"));
    assert_eq!(
        gw[0]["AllocatedMethodDetails"]["Elements"][0]["AllocatedRatio"],
        json!("0.333333")
    );
    assert_eq!(gw[1]["AllocatedResourceId"], json!("r2"));

    // The EUR load balancer goes to the EUR run only; JPY egress has no run and goes to overhead.
    let lb = rows_of(&rows, "lb");
    assert_eq!((lb.len(), lb[0]["AllocatedResourceId"].clone()), (1, json!("r5")));
    let eg = rows_of(&rows, "eg");
    assert_eq!(eg.len(), 1);
    assert_eq!(eg[0]["AllocatedResourceId"], Json::Null);
    assert_eq!(eg[0]["AllocatedResourceName"], json!("overhead"));

    // The superseded adjustment is left out; the current one is an Adjustment charge.
    assert!(rows_of(&rows, "adjustment:a-old").is_empty());
    let adj = rows_of(&rows, "adjustment:a-new");
    assert_eq!(
        (adj[0]["ChargeCategory"].clone(), adj[0]["BilledCost"].clone()),
        (json!("Adjustment"), json!("-0.25"))
    );

    // Each charge reconciles once, in its currency.
    let sums = origin_sums(&rows);
    assert_eq!(sums["gw"], ("USD".to_string(), dec("10")));
    assert_eq!(sums["lb"], ("EUR".to_string(), dec("3")));
    assert_eq!(sums["eg"], ("JPY".to_string(), dec("7")));
    assert_eq!(sums.len(), 7);
}

#[test]
fn a_charge_is_exported_once() {
    let facade = facade();
    let shared = vec![
        charge("gw", "Gateway", "Networking", "USD", "1"),
        charge("gw", "Gateway", "Networking", "USD", "1"),
    ];
    let err = export_day(&facade, DAY, &shared).unwrap_err();
    assert!(err.to_string().contains("twice"), "{err}");
}

#[test]
fn validate_finds_bad_rows() {
    let facade = facade();
    add_run(&facade, "r1", "p1", "1", "USD", "closed", DAY + 10);
    add_run(&facade, "r2", "p1", "1", "USD", "closed", DAY + 11);
    let mut rows = export_day(&facade, DAY, &[charge("gw", "Gateway", "Networking", "USD", "4")]).unwrap();
    let gw: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i]["x_OriginChargeId"] == json!("gw"))
        .collect();
    rows[gw[0]]["BillingCurrency"] = json!("EUR");
    rows[gw[1]]["AllocatedMethodDetails"]["Elements"][0]["AllocatedRatio"] = json!("0.6");
    rows[0]["ChargeCategory"] = json!("Fee");
    rows[0]["ServiceCategory"] = json!("Robots");
    rows[0]["ChargePeriodStart"] = json!("2027-01-15 00:00:00");
    rows[0]["BilledCost"] = json!("+1");
    rows[0]["ResourceId"] = json!("");
    rows[0]["Tags"] = json!({"x_RunId": "r1"});
    let faults = validate(&rows).join("\n");
    for expected in [
        "charge gw: 2 currencies",
        "charge gw: the ratios of its 2 rows sum to 1.1",
        "ChargeCategory Fee",
        "ServiceCategory Robots",
        "ChargePeriodStart",
        "BilledCost +1",
        "ResourceId is an empty string",
        "AllocatedTags repeats the tag x_RunId",
    ] {
        assert!(faults.contains(expected), "missing {expected} in:\n{faults}");
    }
    let mut missing = rows[1].clone();
    missing.as_object_mut().unwrap().remove("BilledCost");
    missing["AllocatedMethodId"] = Json::Null;
    let faults = validate(&[missing]).join("\n");
    assert!(
        faults.contains("BilledCost is missing") && faults.contains("BilledCost is null"),
        "{faults}"
    );
    assert!(faults.contains("without AllocatedMethodId"), "{faults}");
}
