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

const PAYMENT: &str = "mantle.ledger.config.PaymentTypeGlAccount";

/// The rows of each table, `column=value ...`.
fn source(set: &Set, rows: &[(&str, &[&str])]) -> MemorySource {
    let tables = set
        .mappings
        .iter()
        .map(|m| {
            let texts = rows
                .iter()
                .find(|(name, _)| *name == m.table.name)
                .map_or(&[][..], |(_, texts)| *texts);
            (
                m.table.clone(),
                texts.iter().map(|text| named(&m.table, text)).collect(),
            )
        })
        .collect();
    MemorySource::new(tables)
}

#[test]
fn ledger_config_rows_get_ids_from_their_java_key_and_keep_it_as_fields() {
    let (set, mut mapper) = frozen("java-ledger-config", "config", ledger_config::prepare(&NOTHING));
    let mut source = source(
        &set,
        &[
            (
                "payment_type_gl_account",
                &[
                    "payment_type_enum_id=PtInvoicePayment organization_party_id=ORG is_payable=Y is_applied=E gl_account_id=212000000",
                    "payment_type_enum_id=PtInvoicePayment organization_party_id=ORG is_payable=Y is_applied=X gl_account_id=212000000",
                ],
            ),
            (
                "invoice_type_trans_type",
                &["invoice_type_enum_id=InvoiceSales organization_party_id=ORG is_payable=N acctg_trans_type_enum_id=AttSalesInvoice gl_account_id=121000000"],
            ),
            (
                "item_type_gl_account",
                &["item_type_enum_id=ItemProduct organization_party_id=ORG direction=O gl_account_id=411000000"],
            ),
            (
                "tax_authority_gl_account",
                &["tax_authority_id=UT organization_party_id=ORG gl_account_id=224000000"],
            ),
        ],
    );
    let file = File::new();
    let mut first = file.open(&set, "first", true);
    let mut rows = Sink::default();
    run(&set, &mut source, &mut first, &mut mapper, &mut rows, 2, |_| Ok(())).unwrap();
    assert_eq!(
        reason(
            &first,
            "payment_type_gl_account",
            &["PtInvoicePayment", "ORG", "Y", "X"]
        ),
        "invalid-mapping-key"
    );
    assert_eq!(rows.rows.len(), 4);
    let key = first
        .resolve(
            "payment_type_gl_account",
            &["PtInvoicePayment", "ORG", "Y", "E"].map(Value::string),
        )
        .unwrap()
        .unwrap();
    assert!(key[0].as_str().unwrap().starts_with("JAVA_LC_"));
    let row = &rows.rows[&encode(&key).unwrap()];
    assert_eq!(row["paymentTypeGlAccountId"], key[0]);
    assert_eq!(row["isApplied"], Value::string("E"));
    assert_eq!(row["glAccountId"], Value::string("212000000"));
    let invoice = rows
        .rows
        .values()
        .find(|row| row.contains_key("invoiceTypeTransTypeId"))
        .unwrap();
    assert_eq!(invoice["acctgTransTypeEnumId"], Value::string("AttSalesInvoice"));
    // a second clean target gives each row the same id
    drop(first);
    let mut second = file.open(&set, "second", false);
    let mut clean = Sink::default();
    run(&set, &mut source, &mut second, &mut mapper, &mut clean, 3, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, rows.rows);
}

#[test]
fn ledger_config_takes_the_installed_row_of_a_combination_and_refuses_one_that_differs() {
    let held = |id: &str, applied: &str, account: &str| {
        let mut row = ValueMap::default();
        for (name, value) in [
            ("paymentTypeGlAccountId", id),
            ("paymentTypeEnumId", "PtInvoicePayment"),
            ("organizationPartyId", "DefaultSettings"),
            ("isPayable", "Y"),
            ("isApplied", applied),
            ("glAccountId", account),
        ] {
            row.insert(name.into(), Value::string(value));
        }
        (PAYMENT, row)
    };
    let target = Held(vec![
        held("DS_PTG_PtInvoicePayment_Y_Y", "Y", "212000000"),
        held("DS_PTG_PtInvoicePayment_Y_N", "N", "216000000"),
    ]);
    let (set, mut mapper) = frozen("java-ledger-config", "installed", ledger_config::prepare(&target));
    let mut source = source(
        &set,
        &[(
            "payment_type_gl_account",
            &[
                "payment_type_enum_id=PtInvoicePayment organization_party_id=DefaultSettings is_payable=Y is_applied=E gl_account_id=212000000",
                "payment_type_enum_id=PtInvoicePayment organization_party_id=DefaultSettings is_payable=Y is_applied=N gl_account_id=217000000",
                "payment_type_enum_id=PtInvoicePayment organization_party_id=DefaultSettings is_payable=Y is_applied=Y gl_account_id=212000000",
            ],
        )],
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 3, |_| Ok(())).unwrap();
    fn key(applied: &str) -> [&str; 4] {
        ["PtInvoicePayment", "DefaultSettings", "Y", applied]
    }
    assert_eq!(reason(&j, "payment_type_gl_account", &key("Y")), "written");
    assert_eq!(
        j.resolve("payment_type_gl_account", &key("Y").map(Value::string))
            .unwrap()
            .unwrap(),
        vec![Value::string("DS_PTG_PtInvoicePayment_Y_Y")]
    );
    assert_eq!(
        reason(&j, "payment_type_gl_account", &key("N")),
        "installed-mapping-differs"
    );
    assert_eq!(reason(&j, "payment_type_gl_account", &key("E")), "written");
    assert_eq!(sink.rows.len(), 1);
}
