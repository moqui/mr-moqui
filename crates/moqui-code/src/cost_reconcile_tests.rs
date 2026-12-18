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

//! CO-RECON (plan 18 §8): a 4% gap against a fake cost API gives an alert and one adjustment row.

use std::cell::Cell;
use std::path::PathBuf;
use std::str::FromStr;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use rust_decimal::Decimal;

use crate::cost::LLM_CALL;
use crate::cost_reconcile::{daily_token_check, reconcile, BillLine, BillingSource, Check, ADJUSTMENT, DAY_MS};
use crate::support::{stamp, text_of};

const DAY: i64 = 1_800_000_000_000 - 1_800_000_000_000 % DAY_MS;

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn add_call(facade: &EntityFacade, id: &str, endpoint: &str, start: i64, cost: Option<&str>) {
    let mut row = facade.make_value(LLM_CALL).unwrap();
    row.set("callId", Value::string(id));
    row.set("llmEndpointId", Value::string(endpoint));
    row.set("startDate", stamp(start));
    row.set("cost", cost.map_or(Value::Null, |c| Value::Decimal(dec(c))));
    row.set("currencyUomId", Value::string("USD"));
    row.create(facade).unwrap();
}

/// A fake cost API: one USD line, or a failure.
struct FakeApi {
    amount: Option<&'static str>,
    revision: &'static str,
    calls: Cell<u32>,
}

impl BillingSource for FakeApi {
    fn lines(&self, scope: &str, from_ms: i64, thru_ms: i64) -> Result<Vec<BillLine>, String> {
        assert_eq!((scope, from_ms, thru_ms), ("ws-1", DAY, DAY + DAY_MS));
        self.calls.set(self.calls.get() + 1);
        let amount = self.amount.ok_or("503")?;
        Ok(vec![BillLine {
            currency: "USD".into(),
            amount: dec(amount),
            revision: self.revision.into(),
        }])
    }
}

fn api(amount: Option<&'static str>, revision: &'static str) -> FakeApi {
    FakeApi {
        amount,
        revision,
        calls: Cell::new(0),
    }
}

fn adjustments(facade: &EntityFacade) -> Vec<moqui_core::entity::EntityValue> {
    facade
        .find(ADJUSTMENT)
        .unwrap()
        .order_by("adjustmentId", false)
        .disable_authz()
        .list()
        .unwrap()
        .iter()
        .cloned()
        .collect()
}

fn alerts(facade: &EntityFacade) -> usize {
    facade
        .find(crate::change::CHANGE)
        .unwrap()
        .eq("changeType", Value::string("cost.recon.alert"))
        .disable_authz()
        .list()
        .unwrap()
        .iter()
        .count()
}

#[test]
fn co_recon_a_four_percent_gap_alerts_and_writes_one_adjustment() {
    let f = facade();
    add_call(&f, "c1", "ws-1", DAY + 1_000, Some("60"));
    add_call(&f, "c2", "ws-1", DAY + 2_000, Some("36"));
    add_call(&f, "c3", "ws-1", DAY + 3_000, None);
    add_call(&f, "c4", "ws-2", DAY + 3_000, Some("500"));
    add_call(&f, "c5", "ws-1", DAY + DAY_MS, Some("500"));

    let source = api(Some("100"), "r1");
    let found = daily_token_check(&f, &source, "ws-1", DAY + 5_000, DAY + DAY_MS + 3_600_000).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].ours, found[0].billed), (dec("96"), dec("100")));
    assert_eq!(found[0].percent, Some(dec("4")));
    assert!(found[0].alert, "4% is over the 3% token threshold");
    assert_eq!(alerts(&f), 1);
    let rows = adjustments(&f);
    assert_eq!(rows.len(), 1, "one adjustment row");
    assert_eq!(crate::cost::decimal_of(&rows[0], "amount"), Some(dec("4")));
    assert_eq!(text_of(&rows[0], "billRevision").as_deref(), Some("r1"));

    // The same revision again updates the row.
    daily_token_check(&f, &source, "ws-1", DAY, DAY + DAY_MS + 7_200_000).unwrap();
    assert_eq!(adjustments(&f).len(), 1, "a rerun of one revision keeps one row");

    // A corrected bill adds a row and supersedes the old one.
    let corrected = api(Some("97"), "r2");
    let found = daily_token_check(&f, &corrected, "ws-1", DAY, DAY + 2 * DAY_MS).unwrap();
    assert!(!found[0].alert, "1.03% is under the threshold");
    let rows = adjustments(&f);
    assert_eq!(rows.len(), 2);
    let current: Vec<_> = rows.iter().filter(|r| text_of(r, "supersededDate").is_none()).collect();
    assert_eq!(current.len(), 1);
    assert_eq!(crate::cost::decimal_of(current[0], "amount"), Some(dec("1")));
}

#[test]
fn co_recon_a_match_writes_nothing_and_a_failed_api_writes_nothing() {
    let f = facade();
    add_call(&f, "c1", "ws-1", DAY + 1_000, Some("100"));
    let found = daily_token_check(&f, &api(Some("100.00"), "r1"), "ws-1", DAY, DAY + DAY_MS).unwrap();
    assert!(found[0].difference.is_zero() && !found[0].alert && found[0].adjustment_id.is_none());
    assert!(daily_token_check(&f, &api(None, "r1"), "ws-1", DAY, DAY + DAY_MS).is_err());
    assert!(adjustments(&f).is_empty());
    assert_eq!(alerts(&f), 0);

    // The cloud check: 5% threshold, a currency only on the bill counts against zero.
    let ours = [("EUR".to_owned(), dec("95.5"))].into_iter().collect();
    let lines = [
        BillLine {
            currency: "EUR".into(),
            amount: dec("100"),
            revision: "b1".into(),
        },
        BillLine {
            currency: "USD".into(),
            amount: dec("2"),
            revision: "b1".into(),
        },
    ];
    let found = reconcile(&f, Check::Cloud, "tag:cell-1", (DAY, DAY + DAY_MS), &ours, &lines, DAY).unwrap();
    assert_eq!(found.len(), 2);
    assert!(!found[0].alert, "4.5% is under the 5% cloud threshold");
    assert!(found[1].alert && found[1].difference == dec("2"));
    assert_eq!(adjustments(&f).len(), 2, "each currency is its own line");
}
