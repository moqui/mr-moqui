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
fn a_transfer_has_two_legs_and_an_application_is_not_multiplied() {
    let (set, mut mapper) = frozen("java-payments", "transfer", payments::prepare());
    let mut tables = vec![];
    for t in payments::evidence()
        .into_iter()
        .filter(|t| !matches!(t.name.as_str(), "payment" | "acctg_trans"))
        .chain(
            set.mappings
                .iter()
                .filter(|m| m.role == "primary")
                .map(|m| m.table.clone()),
        )
    {
        let mut rows = vec![];
        let mut add = |pairs: &[(&str, &str)]| {
            let mut row: ValueMap = t.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
            for &(key, v) in pairs {
                row.insert(key.into(), Value::string(v));
            }
            rows.push(row);
        };
        match t.name.as_str() {
            "party_role" => add(&[("party_id", "A"), ("role_type_id", "OrgInternal")]),
            "payment_method" => {
                for bank in ["bank1", "bank2"] {
                    add(&[("payment_method_id", bank), ("owner_party_id", "A")]);
                }
                add(&[("payment_method_id", "card"), ("owner_party_id", "other")]);
            }
            "payment_method_file" => add(&[("payment_method_file_id", "file"), ("payment_method_id", "bank1")]),
            "payment" => {
                for payment in ["bad", "good"] {
                    add(&[
                        ("payment_id", payment),
                        ("from_party_id", "A"),
                        ("to_party_id", "A"),
                        ("payment_method_id", "bank1"),
                        ("to_payment_method_id", "bank2"),
                        ("payment_method_file_id", "file"),
                        (
                            "reconcile_status_id",
                            if payment == "bad" { "PmtrRec" } else { "PmtrNot" },
                        ),
                    ]);
                }
                add(&[
                    ("payment_id", "paid"),
                    ("from_party_id", "other"),
                    ("to_party_id", "A"),
                    ("payment_method_id", "card"),
                ]);
                add(&[
                    ("payment_id", "refund"),
                    ("from_party_id", "A"),
                    ("to_party_id", "other"),
                    ("refund_for_payment_id", "paid"),
                ]);
            }
            "payment_application" => {
                for id in ["bad", "good"] {
                    add(&[
                        ("payment_application_id", &format!("app{id}")),
                        ("payment_id", id),
                        ("amount_applied", "0"),
                        ("amount_originally_applied", "40"),
                    ]);
                }
            }
            "acctg_trans" => add(&[
                ("acctg_trans_id", "out"),
                ("organization_party_id", "A"),
                ("acctg_trans_type_enum_id", "AttIncomingPayment"),
                ("payment_id", "good"),
            ]),
            "payment_method_trans" => {
                add(&[
                    ("payment_method_id", "bank1"),
                    ("fit_id", "bad"),
                    ("payment_id", "good"),
                    ("acctg_trans_id", "out"),
                ]);
                for bank in ["bank1", "bank2"] {
                    add(&[("payment_method_id", bank), ("fit_id", "line"), ("payment_id", "good")]);
                }
            }
            _ => (),
        }
        tables.push((t, rows));
    }
    let mut src = MemorySource::new(tables);
    let file = File::new();
    let mut sink = Sink::default();
    let mut j = file.open(&set, "transfer", true);
    assert!(run(&set, &mut src, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "transfer", false);
    run(&set, &mut src, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts("payment").unwrap()["failed"], 1);
    assert_eq!(j.counts("payment_application").unwrap()["blocked"], 1);
    let get = |key: &[&str]| &sink.rows[&encode(&key.iter().map(|v| Value::string(*v)).collect::<Vec<_>>()).unwrap()];
    for (bank, role, leg_id) in [
        ("bank1", "outgoing", "JAVA_PL_acdd08a0dcafa03b48a052a53438f876"),
        ("bank2", "incoming", "JAVA_PL_ba6825bd33e33acac6d71f94ba8b3509"),
    ] {
        let id = get(&[bank, "line"])["paymentLegId"].as_str().unwrap();
        assert_eq!(id, leg_id);
        let leg = get(&[id]);
        assert_eq!(leg["legRole"].as_str(), Some(role));
        assert_eq!(leg.contains_key("paymentMethodFileId"), role == "outgoing");
        assert_eq!(leg["paymentMethodId"].as_str(), Some(bank));
        assert_eq!(leg["reconcileStatusId"].as_str(), Some("PmtrNot"));
        assert!(leg.contains_key("amount") && leg.contains_key("amountUomId"));
        // the book says the same before its money has moved, so a later delivery posts
        let direction = if role == "outgoing" { "payable" } else { "receivable" };
        let book = get(&["good", "A", direction]);
        assert_eq!(book["legRole"].as_str(), Some(role));
        assert_eq!(book["legPaymentMethodId"].as_str(), Some(bank));
    }
    // a refund goes out of the book that was paid, and the other party's method is not the organization's
    let refund = get(&["refund", "A", "receivable"]);
    assert_eq!(refund["legRole"].as_str(), Some("outgoing"));
    let paid = get(&["paid", "A", "receivable"]);
    assert_eq!(paid["legRole"].as_str(), Some("incoming"));
    assert!(paid["legPaymentMethodId"].is_null());
    assert_eq!(
        get(&["refund", "A", "receivable"])["paymentId"].as_str(),
        Some("refund")
    );
    let app = get(&["appgood"]);
    assert_eq!(app["amountOriginallyApplied"].as_str(), Some("40"));
    assert_eq!(app["scopeToPartyId"].as_str(), Some("A"));
    assert!(!get(&["good"]).contains_key("paymentMethodFileId"));
    assert_eq!(j.counts("payment_method_trans").unwrap()["failed"], 1);
    assert_eq!(sink.rows.len(), 15);
}
