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

const JAN: &str = "transaction_date=1704164645000000";

/// An issuance posting reversed in February, an unbalanced manual entry, an unbalanced draft, postings of another
/// organization and of an issuance the source does not hold, and a payment's posting, which java-payments imports.
fn source(set: &Set) -> MemorySource {
    let trans = |id: &str, rest: &str| format!("acctg_trans_id={id} organization_party_id=ORG is_posted=Y {rest}");
    let posts = [
        trans(
            "dangle",
            &format!("asset_issuance_id=GONE reversed_by_acctg_trans_id=draft {JAN}"),
        ),
        trans("draft", &format!("reverse_of_acctg_trans_id=dangle {JAN}")).replace("is_posted=Y", "is_posted=N"),
        trans("foreign", JAN).replace("=ORG", "=OTHER"),
        trans(
            "inv",
            &format!("asset_issuance_id=ISS1 reversed_by_acctg_trans_id=rev {JAN}"),
        ),
        trans("man", &format!("reverse_of_acctg_trans_id=pay {JAN}")),
        trans("nobody", &format!("other_party_id=NOBODY {JAN}")),
        trans("pay", &format!("invoice_id=I1 reversed_by_acctg_trans_id=man {JAN}")),
        trans("rev", "reverse_of_acctg_trans_id=inv transaction_date=1706745600000000"),
    ];
    let entry = |id: &str, seq: &str, flag: &str, amount: i32, account: &str| {
        (
            format!(
                "acctg_trans_id={id} acctg_trans_entry_seq_id={seq} debit_credit_flag={flag} gl_account_id={account}"
            ),
            amount,
        )
    };
    let entries = [
        entry("dangle", "01", "D", 1, "140"),
        entry("dangle", "02", "C", 1, "500"),
        entry("draft", "01", "D", 3, "140"),
        entry("foreign", "01", "D", 2, "140"),
        entry("foreign", "02", "C", 2, "500"),
        entry("inv", "01", "D", 10, "140"),
        entry("inv", "02", "C", 10, "500"),
        entry("inv", "03", "D", 0, "999"),
        entry("man", "01", "D", 5, "140"),
        entry("man", "02", "C", 4, "500"),
        entry("nobody", "01", "D", 1, "140"),
        entry("nobody", "02", "C", 1, "500"),
        entry("pay", "01", "D", 7, "140"),
        entry("rev", "01", "C", 10, "140"),
        entry("rev", "02", "D", 10, "500"),
    ];
    let texts: Vec<(&str, Vec<String>)> = vec![
        ("party_role", vec!["party_id=ORG role_type_id=OrgInternal".into()]),
        (
            "payment_method",
            vec!["payment_method_id=bank owner_party_id=ORG".into()],
        ),
        (
            "payment_method_trans",
            ["f1 acctg_trans_id=inv", "f2 acctg_trans_id=pay", "f3"]
                .map(|rest| format!("payment_method_id=bank fit_id={rest}"))
                .to_vec(),
        ),
        ("acctg_trans", posts.to_vec()),
        ("asset_issuance", vec!["asset_issuance_id=ISS1".into()]),
        (
            "gl_account",
            vec!["gl_account_id=140".into(), "gl_account_id=500".into()],
        ),
    ];
    let mut tables: Vec<Table> = set.mappings.iter().map(|m| m.table.clone()).collect();
    tables.dedup_by(|a, b| a.name == b.name);
    let others = payments::evidence()
        .into_iter()
        .chain(
            [
                "asset",
                "asset_issuance",
                "asset_receipt",
                "physical_inventory",
                "shipment",
                "work_effort",
                "financial_account_trans",
                "party",
                "gl_journal",
                "gl_account",
                "product",
            ]
            .map(|name| {
                let key = if name == "financial_account_trans" {
                    "fin_account_trans_id".to_string()
                } else {
                    format!("{name}_id")
                };
                shared::table(name, &key, "")
            }),
        )
        .filter(|t| t.name != "acctg_trans");
    let tables = tables
        .into_iter()
        .chain(others)
        .map(|t| {
            let rows = if t.name == "acctg_trans_entry" {
                entries
                    .iter()
                    .map(|(text, amount)| {
                        let mut row = named(&t, text);
                        row.insert("amount".into(), Value::Decimal((*amount).into()));
                        row
                    })
                    .collect()
            } else {
                let texts = texts
                    .iter()
                    .find(|(name, _)| *name == t.name)
                    .map(|(_, rows)| rows.clone());
                texts.unwrap_or_default().iter().map(|text| named(&t, text)).collect()
            };
            (t, rows)
        })
        .collect();
    MemorySource::new(tables)
}

/// A target that fills in the links of a second pass, as the writer does.
#[derive(Default)]
struct Linking(Sink);

impl Target for Linking {
    fn write(&mut self, mapping: &Mapping, rows: &[Write]) -> Result<(), Error> {
        if mapping.name != "acctg_trans_links" {
            return self.0.write(mapping, rows);
        }
        for write in rows {
            let held = self.0.rows.get_mut(&encode(&write.key)?).expect("the original row");
            for field in ["reversedByAcctgTransId", "reverseOfAcctgTransId"] {
                if held.get(field).is_none_or(Value::is_null) {
                    held.insert(field.into(), write.row[field].clone());
                }
            }
        }
        Ok(())
    }
}

#[test]
fn postings_of_no_settlement_keep_their_books_and_each_months_sums_are_reported() {
    // the accounts are the target's: no set imports them
    let account = shared::table("t", "glAccountId", "");
    let accounts = Held(
        ["140", "500"]
            .map(|id| {
                (
                    "mantle.ledger.account.GlAccount",
                    named(&account, &format!("glAccountId={id}")),
                )
            })
            .to_vec(),
    );
    let (set, mut mapper) = frozen("java-ledger", "ledger", ledger::prepare(&accounts));
    let mut src = source(&set);
    let file = File::new();
    let mut sink = Linking::default();
    let mut j = file.open(&set, "ledger", true);
    assert!(run(&set, &mut src, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "ledger", false);
    run(&set, &mut src, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    let sink = sink.0;
    let get = |key: &[&str]| &sink.rows[&encode(&key.iter().map(|v| Value::string(*v)).collect::<Vec<_>>()).unwrap()];
    // the issuance's posting and its reversal, linked once both are written
    let inv = get(&["inv"]);
    assert_eq!(inv["organizationPartyId"].as_str(), Some("ORG"));
    assert_eq!(inv["reversedByAcctgTransId"].as_str(), Some("rev"));
    assert_eq!(get(&["rev"])["reverseOfAcctgTransId"].as_str(), Some("inv"));
    assert_eq!(get(&["inv", "01"])["amount"].as_decimal().unwrap(), 10.into());
    assert!(matches!(inv["transactionDate"], Value::Timestamp(_)));
    // each failure names its reason, and the entries of a failed posting wait with it
    for (mapping, key, why) in [
        ("acctg_trans", &["man"][..], "ledger_unbalanced"),
        ("acctg_trans", &["foreign"], "ledger_organization_unknown"),
        ("acctg_trans", &["dangle"], "ledger_reference_unknown"),
        // a party no set imports and the target does not hold
        ("acctg_trans", &["nobody"], "ledger_reference_unknown"),
        ("acctg_trans", &["pay"], "in_settlement"),
        ("acctg_trans_entry", &["inv", "03"], "ledger_account_unknown"),
        ("acctg_trans_entry", &["pay", "01"], "in_settlement"),
        // a reversal of another set's transaction is never linked here
        ("acctg_trans_links", &["man"], "reversal_outside_set"),
        ("acctg_trans_links", &["foreign"], "no_reversal"),
        ("payment_method_trans", &["bank", "f2"], "in_settlement"),
        ("payment_method_trans", &["bank", "f3"], "in_settlement"),
    ] {
        assert_eq!(reason(&j, mapping, key), why, "{mapping} {key:?}");
    }
    assert!(reason(&j, "acctg_trans_entry", &["man", "01"]).contains("acctg_trans"));
    // the links of a failed transaction wait with it, and so do those of the one it is reversed with
    for key in ["dangle", "draft"] {
        assert!(reason(&j, "acctg_trans_links", &[key]).contains("dangle"), "{key}");
    }
    // an unposted draft is the draft it is
    assert_eq!(reason(&j, "acctg_trans", &["draft"]), "written");
    // a statement line matched to a posting of no settlement is the organization's
    assert_eq!(get(&["bank", "f1"])["organizationPartyId"].as_str(), Some("ORG"));
    let remarks = mapper.remarks();
    for said in [
        "ledger ORG 2024-01: 5 transactions, debits 20, credits 16",
        "ledger ORG 2024-02: 1 transactions, debits 10, credits 10",
        "ledger OTHER 2024-01: 1 transactions, debits 2, credits 2",
        "1 posted transactions whose debits are not their credits fail as ledger_unbalanced",
        "1 unposted transactions whose debits are not their credits are imported as the drafts they are",
    ] {
        assert!(remarks.iter().any(|remark| remark == said), "{said}: {remarks:?}");
    }
}

/// java-payments links only the reversals of its own transactions: one reversed by a manual entry fails, never waits.
#[test]
fn a_reversal_across_the_two_ledger_sets_fails_in_each() {
    let (set, mut mapper) = frozen("java-payments", "ledger", payments::prepare());
    let mut src = source(&set);
    let file = File::new();
    let mut j = file.open(&set, "payments", true);
    run(&set, &mut src, &mut j, &mut mapper, &mut Linking::default(), 4, |_| {
        Ok(())
    })
    .unwrap();
    assert_eq!(reason(&j, "acctg_trans_links", &["pay"]), "reversal_outside_set");
    assert_eq!(reason(&j, "acctg_trans", &["man"]), "outside_settlement");
}
