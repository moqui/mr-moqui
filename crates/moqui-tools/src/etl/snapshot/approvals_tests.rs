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

fn at(micros: i64) -> Value {
    Value::Timestamp(jiff::Timestamp::from_microsecond(micros).unwrap())
}

/// The frozen source of the set: each table of its mappings and evidence, its rows `column=value ...` in key order.
fn source(set: &Set, rows: &[(&str, &[&str])]) -> MemorySource {
    let mut tables: Vec<Table> = set.mappings.iter().map(|m| m.table.clone()).collect();
    for table in approvals::evidence() {
        if !tables.iter().any(|t| t.name == table.name) {
            tables.push(table);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let data = tables
        .into_iter()
        .filter(|table| seen.insert(table.name.clone()))
        .map(|table| {
            let texts = rows
                .iter()
                .find(|(name, _)| *name == table.name)
                .map_or(&[][..], |(_, texts)| *texts);
            let values = texts.iter().map(|text| named(&table, text)).collect();
            (table, values)
        })
        .collect();
    MemorySource::new(data)
}

/// The journal's reason for a row, or its state when there is none.
fn outcome(j: &Journal, mapping: &str, key: &[Value]) -> String {
    let sql = "SELECT coalesce(reason,state) FROM outcome WHERE target=? AND mapping=? AND source_key=?";
    j.conn
        .query_row(sql, params![j.target, mapping, encode(key).unwrap()], |r| r.get(0))
        .unwrap()
}

fn written<'a>(sink: &'a Sink, id: &Value) -> &'a ValueMap {
    &sink.rows[&encode(std::slice::from_ref(id)).unwrap()]
}

#[test]
fn an_orders_decisions_are_one_imported_approval_in_the_state_of_its_latest() {
    let (set, mut mapper) = frozen("java-approvals", "decisions", approvals::prepare());
    let mut source = source(
        &set,
        &[
            ("party_role", &["party_id=ORG role_type_id=OrgInternal", "party_id=ORG2 role_type_id=OrgInternal"]),
            (
                "order_part",
                &[
                    "order_id=O1 order_part_seq_id=01 vendor_party_id=ORG customer_party_id=CUST",
                    "order_id=O2 order_part_seq_id=01 vendor_party_id=SUPP customer_party_id=ORG",
                    "order_id=O3 order_part_seq_id=01 vendor_party_id=ORG customer_party_id=CUST",
                    "order_id=O3 order_part_seq_id=02 vendor_party_id=ORG2 customer_party_id=CUST",
                    "order_id=O4 order_part_seq_id=01 vendor_party_id=ORG customer_party_id=CUST",
                ],
            ),
            (
                "order_decision",
                &[
                    "order_id=O1 decision_date=100 decision_by_party_id=MGR status_id=OrderRejected",
                    "order_id=O1 decision_date=200 decision_by_party_id=MGR2 status_id=OrderApproved invalidated_date=300",
                    "order_id=O2 decision_date=100 decision_by_party_id=BUYER status_id=OrderApproved",
                    "order_id=O3 decision_date=100 decision_by_party_id=MGR status_id=OrderApproved",
                    "order_id=O4 decision_date=100 decision_by_party_id=MGR status_id=OrderHold",
                ],
            ),
            (
                "order_decision_reason",
                &[
                    "order_id=O1 decision_date=100 decision_reason_enum_id=OdrFraud",
                    "order_id=O1 decision_date=100 decision_reason_enum_id=OdrPayment",
                ],
            ),
            ("enumeration", &["enum_id=OdrFraud description=Fraud"]),
        ],
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();

    let order = |id: &str| [Value::string(id)];
    let o1 = approvals::id("AP", "order_decision", &order("O1")).unwrap();
    let o1_step = approvals::id("AS", "order_decision", &order("O1")).unwrap();
    // the seller's approval, voided: its latest decision approved it and Java invalidated that approval
    let approval = written(&sink, &o1);
    assert_eq!(approval["approvalKindEnumId"], Value::string("SapOrder"));
    assert_eq!(approval["recordEntityName"], Value::string("mantle.order.OrderHeader"));
    assert_eq!(approval["recordId"], Value::string("O1"));
    assert_eq!(approval["organizationPartyId"], Value::string("ORG"));
    assert_eq!(approval["statusId"], Value::string("ApvVoided"));
    assert_eq!(approval["recordRevision"], Value::Null);
    assert_eq!(approval["activeKey"], Value::Null);
    assert_eq!(
        (&approval["requestedDate"], &approval["closedDate"]),
        (&at(100), &at(300))
    );
    let step = written(&sink, &o1_step);
    assert_eq!(
        (&step["approvalId"], &step["ruleRevision"]),
        (&o1, &Value::string("import"))
    );
    // each decision of the order is its own decision of the one step, its reasons in words
    let refused = written(
        &sink,
        &approvals::id("AD", "order_decision", &[Value::string("O1"), at(100)]).unwrap(),
    );
    assert_eq!(refused["decisionEnumId"], Value::string("AdrRefused"));
    assert_eq!(refused["reason"], Value::string("Fraud; OdrPayment"));
    assert_eq!(refused["decidedByPartyId"], Value::string("MGR"));
    assert_eq!(refused["decidedByUserId"], Value::Null);
    assert_eq!(refused["decisionSourceEnumId"], Value::string("AdsImport"));
    assert_eq!(refused["organizationPartyId"], Value::string("ORG"));
    assert_eq!((&refused["approvalId"], &refused["approvalStepId"]), (&o1, &o1_step));
    let approved = written(
        &sink,
        &approvals::id("AD", "order_decision", &[Value::string("O1"), at(200)]).unwrap(),
    );
    assert_eq!(approved["decisionEnumId"], Value::string("AdrApproved"));
    assert_eq!((&approved["expireDate"], &approved["reason"]), (&at(300), &Value::Null));
    // an earlier decision makes no approval of its own
    assert_eq!(
        outcome(&j, "order_decision_approval", &[Value::string("O1"), at(100)]),
        "earlier-decision"
    );
    // a purchase order of an internal buyer is the buyer's purchase approval
    let o2 = written(&sink, &approvals::id("AP", "order_decision", &order("O2")).unwrap());
    assert_eq!(
        (&o2["approvalKindEnumId"], &o2["organizationPartyId"], &o2["statusId"]),
        (
            &Value::string("PasOrder"),
            &Value::string("ORG"),
            &Value::string("ApvApproved")
        )
    );
    // two sellers, or a decision that is not an approval or a refusal, are held for review with what depends on them
    let o3 = [Value::string("O3"), at(100)];
    assert_eq!(outcome(&j, "order_decision_approval", &o3), "owner_conflict");
    assert!(outcome(&j, "order_decision_step", &o3).contains("order_decision_approval"));
    assert!(outcome(&j, "order_decision", &o3).contains("order_decision_step"));
    let o4 = [Value::string("O4"), at(100)];
    assert_eq!(outcome(&j, "order_decision_approval", &o4), "decision-status-unmapped");
    // O1's approval, step and two decisions, and O2's approval, step and decision
    assert_eq!(sink.rows.len(), 7);
}

#[test]
fn a_budget_review_is_an_approval_of_the_budgets_organization_with_its_one_decision() {
    let (set, mut mapper) = frozen("java-approvals", "reviews", approvals::prepare());
    let mut source = source(
        &set,
        &[
            ("party_role", &["party_id=ORG role_type_id=OrgInternal"]),
            ("budget", &["budget_id=B1 time_period_id=FY", "budget_id=B2 time_period_id=FY2"]),
            ("time_period", &["time_period_id=FY party_id=ORG", "time_period_id=FY2 party_id=OUTSIDE"]),
            (
                "budget_review",
                &[
                    "budget_review_id=R1 budget_id=B1 party_id=CFO budget_review_result_enum_id=BrrApproved review_date=100",
                    "budget_review_id=R2 budget_id=B1 party_id=CFO budget_review_result_enum_id=BrrRejected review_date=200",
                    "budget_review_id=R3 budget_id=B2 party_id=CFO budget_review_result_enum_id=BrrApproved review_date=300",
                ],
            ),
        ],
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();

    let r1 = [Value::string("R1")];
    let approval_id = approvals::id("AP", "budget_review", &r1).unwrap();
    let approval = written(&sink, &approval_id);
    assert_eq!(approval["approvalKindEnumId"], Value::string("AakBudget"));
    assert_eq!(
        approval["recordEntityName"],
        Value::string("mantle.other.budget.Budget")
    );
    assert_eq!(approval["recordId"], Value::string("B1"));
    assert_eq!(approval["organizationPartyId"], Value::string("ORG"));
    assert_eq!(approval["statusId"], Value::string("ApvApproved"));
    assert_eq!(approval["recordRevision"], Value::Null);
    let decision = written(&sink, &approvals::id("AD", "budget_review", &r1).unwrap());
    assert_eq!(decision["decisionEnumId"], Value::string("AdrApproved"));
    assert_eq!(decision["decidedByPartyId"], Value::string("CFO"));
    assert_eq!(decision["decidedByUserId"], Value::Null);
    assert_eq!(decision["decisionDate"], at(100));
    assert_eq!(decision["decisionSourceEnumId"], Value::string("AdsImport"));
    assert_eq!(decision["organizationPartyId"], Value::string("ORG"));
    assert_eq!(
        decision["approvalStepId"],
        approvals::id("AS", "budget_review", &r1).unwrap()
    );
    assert_eq!(decision["approvalId"], approval_id);
    // a result that is not an approval, and a budget of no internal organization, are held for review
    assert_eq!(
        outcome(&j, "budget_review", &[Value::string("R2")]),
        "review-result-unmapped"
    );
    assert_eq!(outcome(&j, "budget_review", &[Value::string("R3")]), "owner_unknown");
    assert!(outcome(&j, "budget_review_step", &[Value::string("R3")]).contains("budget_review"));
    assert_eq!(sink.rows.len(), 3);
}

#[test]
fn a_purchase_order_of_an_internal_buyer_is_one_imported_purchase_approval_of_the_buyer() {
    let (set, mut mapper) = frozen("java-approvals", "buyer", approvals::prepare());
    let mut source = source(
        &set,
        &[
            ("party_role", &["party_id=BUY role_type_id=OrgInternal"]),
            (
                "order_part",
                &["order_id=P1 order_part_seq_id=01 vendor_party_id=SUPP customer_party_id=BUY"],
            ),
            (
                "order_decision",
                &["order_id=P1 decision_date=100 decision_by_party_id=BUYER status_id=OrderRejected"],
            ),
        ],
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();

    let record = [Value::string("P1")];
    let approval_id = approvals::id("AP", "order_decision", &record).unwrap();
    let approval = written(&sink, &approval_id);
    // the supplier is not internal: the order is the buyer's purchase order, refused by its latest decision
    assert_eq!(
        (
            &approval["approvalKindEnumId"],
            &approval["organizationPartyId"],
            &approval["statusId"]
        ),
        (
            &Value::string("PasOrder"),
            &Value::string("BUY"),
            &Value::string("ApvRefused")
        )
    );
    let step = written(&sink, &approvals::id("AS", "order_decision", &record).unwrap());
    assert_eq!(step["approvalId"], approval_id);
    let decision = written(
        &sink,
        &approvals::id("AD", "order_decision", &[Value::string("P1"), at(100)]).unwrap(),
    );
    assert_eq!(
        (
            &decision["decisionEnumId"],
            &decision["organizationPartyId"],
            &decision["decidedByPartyId"]
        ),
        (
            &Value::string("AdrRefused"),
            &Value::string("BUY"),
            &Value::string("BUYER")
        )
    );
    assert_eq!(sink.rows.len(), 3);
}
