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
fn invoice_approval_is_local_and_a_conflicting_book_blocks_dependents() {
    let (set, mut mapper) = frozen("java-invoices", "bills", invoices::prepare());
    let mut tables = vec![];
    for table in invoices::evidence().into_iter().filter(|t| t.name != "invoice").chain(
        set.mappings
            .iter()
            .filter(|m| m.role == "primary")
            .map(|m| m.table.clone()),
    ) {
        let mut rows = vec![];
        let mut add = |values: &[(&str, &str)]| {
            let mut row: ValueMap = table.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
            for &(k, v) in values {
                row.insert(k.into(), Value::string(v));
            }
            rows.push(row);
        };
        match table.name.as_str() {
            "party_role" => {
                for party in ["A", "B", "C"] {
                    add(&[("party_id", party), ("role_type_id", "OrgInternal")]);
                }
            }
            "invoice" => {
                add(&[
                    ("invoice_id", "advance"),
                    ("from_party_id", "worker"),
                    ("to_party_id", "B"),
                    ("status_id", "InvoiceBilledThrough"),
                ]);
                for id in ["bad", "good"] {
                    add(&[
                        ("invoice_id", id),
                        ("from_party_id", "A"),
                        ("to_party_id", "B"),
                        ("status_id", "InvoiceApproved"),
                    ])
                }
            }
            "acctg_trans" => add(&[
                ("acctg_trans_id", "post"),
                ("organization_party_id", "C"),
                ("invoice_id", "bad"),
                ("acctg_trans_type_enum_id", "AttCommissionInvoice"),
            ]),
            "entity_audit_log" => add(&[
                ("audit_history_seq_id", "history"),
                ("changed_entity_name", "mantle.account.invoice.Invoice"),
                ("changed_field_name", "statusId"),
                ("pk_primary_value", "good"),
                ("new_value_text", "InvoiceSent"),
            ]),
            "invoice_item" => {
                for id in ["bad", "good"] {
                    add(&[("invoice_id", id), ("invoice_item_seq_id", "01")])
                }
            }
            _ => (),
        }
        if table.name == "invoice" {
            rows[0].insert(
                "paid_date".into(),
                Value::Timestamp(jiff::Timestamp::from_microsecond(12345).unwrap()),
            );
        }
        tables.push((table, rows))
    }
    let mut source = MemorySource::new(tables);
    let file = File::new();
    let mut sink = Sink::default();
    let mut j = file.open(&set, "bills", true);
    assert!(run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "bills", false);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts("invoice").unwrap()["failed"], 1);
    assert_eq!(j.counts("invoice_item").unwrap()["blocked"], 1);
    let get = |key: &[&str]| &sink.rows[&encode(&key.iter().map(|v| Value::string(*v)).collect::<Vec<_>>()).unwrap()];
    assert_eq!(get(&["good"])["statusId"].as_str(), Some("InvoiceSent"));
    assert_eq!(
        get(&["good", "A", "receivable"])["statusId"].as_str(),
        Some("InvoiceSent")
    );
    assert_eq!(
        get(&["good", "B", "payable"])["statusId"].as_str(),
        Some("InvoiceApproved")
    );
    assert!(!get(&["good", "B", "payable"]).contains_key("approvedByUserId"));
    assert_eq!(get(&["good", "01"])["invoiceToPartyId"].as_str(), Some("B"));
    assert_eq!(
        get(&["advance", "B", "payable"])["paidDate"],
        Value::Timestamp(jiff::Timestamp::from_microsecond(12345).unwrap())
    );
    assert_eq!(sink.rows.len(), 6);
}

#[test]
fn a_due_time_becomes_its_day_in_the_sources_zone() {
    let zone = jiff::tz::TimeZone::get("America/Chicago").unwrap();
    let at = |text: &str| Value::Timestamp(text.parse().unwrap());
    let mut row = ValueMap::default();
    row.insert("dueDate".into(), at("2026-12-19T05:59:59Z"));
    super::shared::calendar_day(&mut row, "dueDate", Some(&zone));
    assert_eq!(row["dueDate"], Value::Date(jiff::civil::date(2026, 12, 18)));
    row.insert("dueDate".into(), Value::Null);
    super::shared::calendar_day(&mut row, "dueDate", Some(&zone));
    assert_eq!(row["dueDate"], Value::Null);
}
