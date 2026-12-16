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

//! Java's order and budget decisions in the one approval model (plans/archive/Data-Model-Review.md M5, Q4; People.md 3.5). No Java
//! service wrote `OrderDecision` or `BudgetReview`, so their rows were made by hand; each becomes history the engine never
//! acts on: an `Approval` with no revision (so it holds at no action and waits for no one), one imported step and the
//! decisions (`AdsImport`, the decider's party, no user).
//!
//! An order's decisions are one approval of the order: `SapOrder` of its seller, or `PasOrder` of its buyer when only the
//! buyer is an internal organization. Its state is its latest decision's: approved, refused, or voided when that approval
//! was invalidated in Java. A decision meant for an order status that is neither an approval (`OrderApproved`) nor a
//! refusal (`OrderRejected`, `OrderCancelled`) fails for review (`decision-status-unmapped`), and so does an order of no
//! internal organization (`owner_unknown`) or of two sellers (`owner_conflict`). Its reasons (`OrderDecisionReason`) are the
//! decision's reason text; its invalidation is the decision's `expireDate`; `approvedAmount`, never written, is not kept.
//!
//! A budget review is an approval of the budget (`AakBudget`) of the organization of the budget's period, with its one
//! decision: `BrrApproved` is approved, any other result fails for review (`review-result-unmapped`).
use super::{
    db,
    journal::encode,
    owners::{index, Facts},
    shared::{field, is_id, java_id, stamp, table},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};
use jiff::Timestamp;
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;

const APPROVAL: &str = "mantle.approval.Approval";
const STEP: &str = "mantle.approval.ApprovalStep";
const DECISION: &str = "mantle.approval.ApprovalDecision";
const ORDER: &str = "order_decision";
const BUDGET: &str = "budget_review";
/// The mappings of each table: its approval, its step, its decisions. The one named as the table is where its rows
/// went, for the audit log: an order decision is a decision, a budget review an approval.
const ORDER_APPROVAL: &str = "order_decision_approval";
const ORDER_STEP: &str = "order_decision_step";
const BUDGET_STEP: &str = "budget_review_step";
const BUDGET_DECISION: &str = "budget_review_decision";

struct Approvals;

pub(super) fn prepare() -> (Vec<Mapping>, impl Mapper) {
    let order = table(
        ORDER,
        "order_id decision_date",
        "decision_by_party_id status_id invalidated_date last_updated_stamp",
    );
    let budget = table(
        BUDGET,
        "budget_review_id",
        "budget_id party_id budget_review_result_enum_id review_date last_updated_stamp",
    );
    let mappings = [
        (ORDER_APPROVAL, APPROVAL, "approval", order.clone()),
        (ORDER_STEP, STEP, "step", order.clone()),
        (ORDER, DECISION, "decision", order),
        (BUDGET, APPROVAL, "approval", budget.clone()),
        (BUDGET_STEP, STEP, "step", budget.clone()),
        (BUDGET_DECISION, DECISION, "decision", budget),
    ]
    .into_iter()
    .map(|(name, entity, role, table)| Mapping {
        name: name.into(),
        entity: entity.into(),
        role: role.into(),
        table,
    })
    .collect();
    (mappings, Approvals)
}

/// What the rows are read against: the order's parties, its other decisions and their reasons, the budget's period.
pub(super) fn evidence() -> Vec<Table> {
    vec![
        table("party_role", "party_id role_type_id", ""),
        table(
            "order_part",
            "order_id order_part_seq_id",
            "vendor_party_id customer_party_id",
        ),
        table(ORDER, "order_id decision_date", "status_id"),
        table(
            "order_decision_reason",
            "order_id decision_date decision_reason_enum_id",
            "",
        ),
        table("enumeration", "enum_id", "description"),
        table("budget", "budget_id", "time_period_id"),
        table("time_period", "time_period_id", "party_id"),
    ]
}

/// The decision a Java result is: `None` for one that is not an approval or a refusal.
fn order_result(status: Option<&str>) -> Option<&'static str> {
    match status {
        Some("OrderApproved") => Some("AdrApproved"),
        Some("OrderRejected" | "OrderCancelled") => Some("AdrRefused"),
        _ => None,
    }
}

fn budget_result(result: Option<&str>) -> Option<&'static str> {
    (result == Some("BrrApproved")).then_some("AdrApproved")
}

/// The ids of a record's approval, step and decision, from the table and its Java key.
pub(super) fn id(kind: &str, table: &str, key: &[Value]) -> Result<Value, Error> {
    Ok(java_id(kind, &[table, &encode(key)?]))
}

fn text_value(text: Option<&str>) -> Value {
    text.map_or(Value::Null, Value::string)
}

/// The step every imported approval has: no rule, asked of no one (`recorded`, as the engine marks a decision no route
/// decided, so a summary shows the decision alone).
fn step_row(step: &Value, approval: &Value, table: &str, source: &ValueMap) -> ValueMap {
    let mut row = ValueMap::default();
    row.insert("approvalStepId".into(), step.clone());
    row.insert("approvalId".into(), approval.clone());
    row.insert("approvalPolicyId".into(), Value::Null);
    row.insert("sequenceNum".into(), Value::I64(1));
    row.insert("ruleRevision".into(), Value::string("import"));
    row.insert("quorum".into(), Value::I64(1));
    let json = serde_json::json!({"version": 1, "imported": true, "recorded": true, "source": table}).to_string();
    row.insert("requirementsJson".into(), Value::string(json));
    row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
    row
}

/// An imported decision of the step: its approval's organization (the decision's organization filter), the decider's party,
/// no user, no revision.
fn decision_row(
    ids: [&Value; 3],
    organization: Option<&str>,
    (result, party): (&str, Option<&str>),
    at: &Value,
    source: &ValueMap,
) -> ValueMap {
    let [decision, approval, step] = ids;
    let mut row = ValueMap::default();
    row.insert("approvalDecisionId".into(), decision.clone());
    row.insert("approvalId".into(), approval.clone());
    row.insert("approvalStepId".into(), step.clone());
    row.insert("organizationPartyId".into(), text_value(organization));
    row.insert("sequenceNum".into(), Value::I64(1));
    row.insert("decisionEnumId".into(), Value::string(result));
    row.insert("decisionDate".into(), at.clone());
    row.insert("decidedByUserId".into(), Value::Null);
    row.insert("decidedByPartyId".into(), text_value(party));
    row.insert("decisionSourceEnumId".into(), Value::string("AdsImport"));
    row.insert("recordRevision".into(), Value::Null);
    row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
    row
}

/// An approval with no revision and no active key: closed history.
fn approval_row(id: &Value, kind: &str, record: (&str, &Value), organization: &str, status: &str) -> ValueMap {
    let mut row = ValueMap::default();
    row.insert("approvalId".into(), id.clone());
    row.insert("approvalKindEnumId".into(), Value::string(kind));
    row.insert("recordEntityName".into(), Value::string(record.0));
    row.insert("recordId".into(), record.1.clone());
    row.insert("recordRevision".into(), Value::Null);
    row.insert("organizationPartyId".into(), Value::string(organization));
    row.insert("statusId".into(), Value::string(status));
    row.insert("activeKey".into(), Value::Null);
    row
}

impl Approvals {
    /// The order's kind and organization: its one internal seller, else its one internal buyer.
    fn order_owner(facts: &Facts<'_>, order: &str) -> Result<Result<(&'static str, String), &'static str>, Error> {
        for (column, kind) in [("vendor_party_id", "SapOrder"), ("customer_party_id", "PasOrder")] {
            // the column is one of two fixed names, never a source value
            let sql = format!(
                "SELECT DISTINCT p.{column} FROM d1_order_part p JOIN d1_party_role r
                 ON r.party_id=p.{column} AND r.role_type_id='OrgInternal' WHERE p.order_id=? LIMIT 2"
            );
            let mut query = facts.0.prepare(&sql).map_err(db)?;
            let found = query
                .query_map([order], |r| r.get::<_, String>(0))
                .map_err(db)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db)?;
            match found.as_slice() {
                [] => {}
                [one] => return Ok(Ok((kind, one.clone()))),
                _ => return Ok(Err("owner_conflict")),
            }
        }
        Ok(Err("owner_unknown"))
    }

    /// A budget's organization: the internal party of its time period, as `java-owners` reads it.
    fn budget_owner(journal: &Journal, source: &ValueMap) -> Result<Option<String>, Error> {
        let facts = Facts(&journal.conn, 0);
        let period = facts.lookup(
            "SELECT time_period_id FROM d1_budget WHERE budget_id=?",
            field(source, "budget_id"),
        )?;
        let party = facts.lookup(
            "SELECT party_id FROM d1_time_period WHERE time_period_id=?",
            period.as_deref(),
        )?;
        facts.internal(party.as_deref())
    }

    /// The reasons of an order's decision as one text: each reason's description, else its id, in id order.
    fn order_reasons(facts: &Facts<'_>, order: &str, at: i64) -> Result<Option<String>, Error> {
        let mut query = facts
            .0
            .prepare(
                "SELECT coalesce(e.description, r.decision_reason_enum_id) FROM d1_order_decision_reason r
                 LEFT JOIN d1_enumeration e ON e.enum_id=r.decision_reason_enum_id
                 WHERE r.order_id=? AND r.decision_date=? ORDER BY r.decision_reason_enum_id",
            )
            .map_err(db)?;
        let reasons = query
            .query_map(params![order, at], |r| r.get::<_, Option<String>>(0))
            .map_err(db)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db)?;
        let reasons: Vec<_> = reasons.into_iter().flatten().collect();
        Ok((!reasons.is_empty()).then(|| reasons.join("; ")))
    }

    fn order(&self, m: &Mapping, source: &ValueMap, journal: &Journal) -> Result<Outcome, Error> {
        let key = m.table.key(source)?;
        let (Some(order), Some(at)) = (
            field(source, "order_id").filter(|_| is_id(&source["order_id"])),
            stamp(&source["decision_date"]),
        ) else {
            return Ok(Outcome::Failed("invalid-decision-key"));
        };
        let facts = Facts(&journal.conn, 0);
        let dates: (Option<i64>, Option<i64>) = journal
            .conn
            .query_row(
                "SELECT max(decision_date), min(decision_date) FROM d1_order_decision WHERE order_id=?",
                [order],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db)?;
        let (Some(latest), Some(first)) = dates else {
            return Err(Error::new("An order decision is missing from its evidence"));
        };
        let latest_key = vec![
            source["order_id"].clone(),
            Value::Timestamp(Timestamp::from_microsecond(latest).map_err(|_| Error::new("Invalid decision date"))?),
        ];
        let is_latest = at.as_microsecond() == latest;
        let record = [source["order_id"].clone()];
        let approval = id("AP", ORDER, &record)?;
        let step = id("AS", ORDER, &record)?;
        match m.role.as_str() {
            "approval" => {
                if !is_latest {
                    return Ok(Outcome::Excluded("earlier-decision"));
                }
                let Some(result) = order_result(field(source, "status_id")) else {
                    return Ok(Outcome::Failed("decision-status-unmapped"));
                };
                let (kind, organization) = match Self::order_owner(&facts, order)? {
                    Ok(owner) => owner,
                    Err(reason) => return Ok(Outcome::Failed(reason)),
                };
                let invalidated = !matches!(source["invalidated_date"], Value::Null);
                let status = match (result, invalidated) {
                    ("AdrApproved", true) => "ApvVoided",
                    ("AdrApproved", false) => "ApvApproved",
                    _ => "ApvRefused",
                };
                let mut row = approval_row(
                    &approval,
                    kind,
                    ("mantle.order.OrderHeader", &source["order_id"]),
                    &organization,
                    status,
                );
                let first = Timestamp::from_microsecond(first).map_err(|_| Error::new("Invalid decision date"))?;
                row.insert("requestedDate".into(), Value::Timestamp(first));
                let closed = if status == "ApvVoided" {
                    row.insert("closeReason".into(), Value::string("Invalidated in Java"));
                    source["invalidated_date"].clone()
                } else {
                    source["decision_date"].clone()
                };
                row.insert("closedDate".into(), closed);
                row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
                Ok(Outcome::Write {
                    key: vec![approval],
                    row,
                })
            }
            "step" => {
                if !is_latest {
                    return Ok(Outcome::Excluded("earlier-decision"));
                }
                let Some(approval) = journal
                    .resolve(ORDER_APPROVAL, &key)?
                    .and_then(|k| k.into_iter().next())
                else {
                    return Ok(Outcome::Blocked {
                        mapping: ORDER_APPROVAL.into(),
                        key,
                    });
                };
                let row = step_row(&step, &approval, ORDER, source);
                Ok(Outcome::Write { key: vec![step], row })
            }
            _ => {
                let Some(step) = journal
                    .resolve(ORDER_STEP, &latest_key)?
                    .and_then(|k| k.into_iter().next())
                else {
                    return Ok(Outcome::Blocked {
                        mapping: ORDER_STEP.into(),
                        key: latest_key,
                    });
                };
                let Some(result) = order_result(field(source, "status_id")) else {
                    return Ok(Outcome::Failed("decision-status-unmapped"));
                };
                let decision = id("AD", ORDER, &key)?;
                let party = field(source, "decision_by_party_id");
                let organization = Self::order_owner(&facts, order)?
                    .ok()
                    .map(|(_, organization)| organization);
                let mut row = decision_row(
                    [&decision, &approval, &step],
                    organization.as_deref(),
                    (result, party),
                    &source["decision_date"],
                    source,
                );
                let reason = Self::order_reasons(&facts, order, at.as_microsecond())?;
                row.insert("reason".into(), text_value(reason.as_deref()));
                // a decision Java invalidated counts at no action from then
                row.insert("expireDate".into(), source["invalidated_date"].clone());
                Ok(Outcome::Write {
                    key: vec![decision],
                    row,
                })
            }
        }
    }

    fn budget(&self, m: &Mapping, source: &ValueMap, journal: &Journal) -> Result<Outcome, Error> {
        let key = m.table.key(source)?;
        if !key.iter().all(is_id) {
            return Ok(Outcome::Failed("invalid-review-key"));
        }
        let approval = id("AP", BUDGET, &key)?;
        let step = id("AS", BUDGET, &key)?;
        let Some(result) = budget_result(field(source, "budget_review_result_enum_id")) else {
            return Ok(Outcome::Failed("review-result-unmapped"));
        };
        match m.role.as_str() {
            "approval" => {
                if !is_id(&source["budget_id"]) {
                    return Ok(Outcome::Failed("owner_unknown"));
                }
                let Some(organization) = Self::budget_owner(journal, source)? else {
                    return Ok(Outcome::Failed("owner_unknown"));
                };
                let budget = ("mantle.other.budget.Budget", &source["budget_id"]);
                let mut row = approval_row(&approval, "AakBudget", budget, &organization, "ApvApproved");
                row.insert("requestedDate".into(), source["review_date"].clone());
                row.insert("closedDate".into(), source["review_date"].clone());
                row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
                Ok(Outcome::Write {
                    key: vec![approval],
                    row,
                })
            }
            "step" => {
                let Some(approval) = journal.resolve(BUDGET, &key)?.and_then(|k| k.into_iter().next()) else {
                    return Ok(Outcome::Blocked {
                        mapping: BUDGET.into(),
                        key,
                    });
                };
                let row = step_row(&step, &approval, BUDGET, source);
                Ok(Outcome::Write { key: vec![step], row })
            }
            _ => {
                let Some(step) = journal.resolve(BUDGET_STEP, &key)?.and_then(|k| k.into_iter().next()) else {
                    return Ok(Outcome::Blocked {
                        mapping: BUDGET_STEP.into(),
                        key,
                    });
                };
                let decision = id("AD", BUDGET, &key)?;
                let party = field(source, "party_id");
                let organization = Self::budget_owner(journal, source)?;
                let row = decision_row(
                    [&decision, &approval, &step],
                    organization.as_deref(),
                    (result, party),
                    &source["review_date"],
                    source,
                );
                Ok(Outcome::Write {
                    key: vec![decision],
                    row,
                })
            }
        }
    }
}

impl Mapper for Approvals {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        index(evidence(), source, journal, limit)
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        match m.table.name.as_str() {
            ORDER => self.order(m, source, journal),
            BUDGET => self.budget(m, source, journal),
            _ => Err(Error::new("Unknown approval mapping")),
        }
    }
}
