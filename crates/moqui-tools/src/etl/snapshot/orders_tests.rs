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
fn seller_orders_retain_a_payment_lead_and_their_original_item_keys() {
    let payments = payments::prepare();
    let mut tables = vec![];
    for table in orders::evidence()
        .into_iter()
        .filter(|t| {
            !matches!(
                t.name.as_str(),
                "order_item" | "order_header" | "order_part" | "invoice"
            )
        })
        .chain(orders::definitions().into_iter().map(|(_, t)| t))
        .filter(|t| t.name != "payment")
        .chain(
            payments
                .0
                .iter()
                .filter(|m| m.role == "primary")
                .map(|m| m.table.clone()),
        )
        .chain(
            payments::evidence()
                .into_iter()
                .filter(|t| matches!(t.name.as_str(), "payment_method" | "payment_method_file")),
        )
        .chain([
            shared::table(
                "invoice",
                "invoice_id",
                "from_party_id to_party_id override_org_party_id invoice_type_enum_id currency_uom_id",
            ),
            shared::table("invoice_item", "invoice_id invoice_item_seq_id", ""),
        ])
    {
        let mut rows = vec![];
        let mut add = |values: &[(&str, &str)]| {
            let mut row: ValueMap = table.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
            for &(k, v) in values {
                let value = if matches!(k, "fraction_digits" | "grand_total" | "unit_amount" | "part_total") {
                    Value::Decimal(v.parse().unwrap())
                } else {
                    Value::string(v)
                };
                row.insert(k.into(), value);
            }
            rows.push(row)
        };
        match table.name.as_str() {
            "party_role" => {
                for seller in ["A", "B"] {
                    add(&[("party_id", seller), ("role_type_id", "OrgInternal")]);
                }
            }
            "uom" => add(&[("uom_id", "USD"), ("fraction_digits", "2")]),
            "order_header" => {
                for id in ["bad", "split"] {
                    add(&[
                        ("order_id", id),
                        ("display_id", "Customer"),
                        ("currency_uom_id", "USD"),
                        ("grand_total", "90"),
                    ]);
                }
            }
            "order_part" => {
                for id in ["bad", "split"] {
                    // Java's part totals, which leave out the order-level discount
                    for (seq, org, total) in [("01", "A", "60"), ("02", "B", "40")] {
                        add(&[
                            ("order_id", id),
                            ("order_part_seq_id", seq),
                            ("vendor_party_id", org),
                            ("customer_party_id", "buyer"),
                            ("part_total", total),
                        ]);
                    }
                }
            }
            "order_item" => {
                for id in ["bad", "split"] {
                    for (seq, price) in [("01", "60"), ("02", "40")] {
                        add(&[
                            ("order_id", id),
                            ("order_item_seq_id", &format!("00{seq}")),
                            ("order_part_seq_id", seq),
                            ("unit_amount", price),
                            ("item_type_enum_id", "ItemProduct"),
                        ]);
                    }
                    add(&[
                        ("order_id", id),
                        ("order_item_seq_id", "03"),
                        ("unit_amount", "-10"),
                        ("item_type_enum_id", "ItemDiscount"),
                    ]);
                }
            }
            "invoice" => {
                for id in ["bill", "stale", "wrong"] {
                    add(&[
                        ("invoice_id", id),
                        ("invoice_type_enum_id", "InvoiceSales"),
                        ("currency_uom_id", if id == "wrong" { "EUR" } else { "USD" }),
                        ("from_party_id", "A"),
                        ("to_party_id", "buyer"),
                    ]);
                }
            }
            "invoice_item" => {
                for id in ["bill", "wrong"] {
                    add(&[("invoice_id", id), ("invoice_item_seq_id", "01")]);
                }
            }
            "order_item_billing" => {
                // bill_discount: seller A's share of the order's split discount, billed on A's invoice
                for (id, invoice, item) in [
                    ("bill", "bill", "0001"),
                    ("bill_discount", "bill", "03"),
                    ("stale", "stale", "0001"),
                    ("wrong", "wrong", "0001"),
                ] {
                    add(&[
                        ("order_item_billing_id", id),
                        ("invoice_id", invoice),
                        ("invoice_item_seq_id", "01"),
                        ("order_id", "split"),
                        ("order_item_seq_id", item),
                    ]);
                }
            }
            "payment_application" => {
                for id in ["bill", "stale", "wrong"] {
                    add(&[
                        ("payment_application_id", id),
                        ("invoice_id", id),
                        ("payment_id", "split"),
                    ]);
                }
            }
            "payment" => {
                for id in ["bad", "split"] {
                    add(&[
                        ("payment_id", id),
                        ("order_id", id),
                        ("from_party_id", "buyer"),
                        ("to_party_id", if id == "bad" { "C" } else { "B" }),
                        ("amount_uom_id", "USD"),
                    ]);
                }
            }
            _ => (),
        }
        tables.push((table, rows));
    }
    let mut source = MemorySource::new(tables);
    let (set, mut mapper) = frozen("java-orders", "seller", orders::prepare(&mut source, 1).unwrap());
    let file = File::new();
    let mut sink = Sink::default();
    let mut j = file.open(&set, "seller", true);
    assert!(run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "seller", false);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts("order_header").unwrap()["failed"], 1);
    let header = |id: &str| &sink.rows[&encode(&[Value::string(id.to_owned())]).unwrap()];
    let sibling = j
        .resolve("order_header_seller_2", &[Value::string("split")])
        .unwrap()
        .unwrap();
    assert_eq!(sibling[0].as_str(), Some("JAVA_SO_ee23f136449b457e4230fbbecfd40b2e"));
    let other = header(sibling[0].as_str().unwrap());
    assert_eq!(other["leadOrderId"].as_str(), Some("split"));
    assert!(other["displayId"].is_null());
    assert_eq!(other["grandTotal"].as_decimal().unwrap(), 54.into());
    assert_eq!(header("split")["grandTotal"].as_decimal().unwrap(), 36.into());
    assert_eq!(header("split")["organizationPartyId"].as_str(), Some("B"));
    let discount = &sink.rows[&encode(&[Value::string("bill_discount")]).unwrap()];
    assert_eq!(discount["orderId"], sibling[0]);
    let charge = &sink.rows[&encode(&[sibling[0].clone(), Value::string("03")]).unwrap()];
    assert_eq!(charge["unitAmount"].as_decimal().unwrap(), (-6).into());
    // each seller's part carries its share of the discount, as its order's total does
    let part = |order: &Value, seq: &str| {
        sink.rows[&encode(&[order.clone(), Value::string(seq)]).unwrap()]["partTotal"].clone()
    };
    assert_eq!(part(&sibling[0], "01").as_decimal().unwrap(), 54.into());
    assert_eq!(part(&Value::string("split"), "02").as_decimal().unwrap(), 36.into());

    let (set, mut mapper) = frozen(
        "java-payments",
        "seller",
        orders::routed(payments, &mut source, 1).unwrap(),
    );
    let ledger = File::new();
    let mut j = ledger.open(&set, "payment", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts("payment_application").unwrap()["failed"], 2);
    let bill = &sink.rows[&encode(&[Value::string("bill")]).unwrap()];
    assert_eq!(bill["sellerOrderId"], sibling[0]);
    assert_eq!(bill["sellerOrganizationPartyId"].as_str(), Some("A"));
    let key = [Value::string("split")];
    assert_eq!(sink.rows[&encode(&key).unwrap()]["isGroupPayment"].as_str(), Some("Y"));
    assert_eq!(
        j.resolve("payment_seller_2", &key).unwrap().unwrap()[1].as_str(),
        Some("A")
    );
    assert_eq!(j.counts("leg_in").unwrap()["written"], 1);
}

#[test]
fn shipment_sources_use_movement_facilities_and_require_one_part() {
    let mut tables = vec![];
    for table in orders::evidence()
        .into_iter()
        .filter(|t| !matches!(t.name.as_str(), "order_item" | "order_header" | "order_part"))
        .chain(orders::definitions().into_iter().map(|(_, t)| t))
    {
        let mut rows = vec![];
        let mut add = |values: &[(&str, &str)]| {
            let mut row: ValueMap = table.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
            for &(key, value) in values {
                row.insert(key.into(), Value::string(value.to_owned()));
            }
            rows.push(row);
        };
        match table.name.as_str() {
            "party_role" => {
                for org in ["buyer", "seller", "warehouse"] {
                    add(&[("party_id", org), ("role_type_id", "OrgInternal")]);
                }
            }
            "order_header" => add(&[("order_id", "order")]),
            "order_part" => {
                for part in ["01", "02"] {
                    add(&[
                        ("order_id", "order"),
                        ("order_part_seq_id", part),
                        ("vendor_party_id", "seller"),
                        ("customer_party_id", "buyer"),
                    ]);
                }
            }
            "order_item" => add(&[
                ("order_id", "order"),
                ("order_item_seq_id", "line"),
                ("order_part_seq_id", "02"),
            ]),
            "shipment" => add(&[("shipment_id", "box")]),
            "facility" => {
                add(&[("facility_id", "floor"), ("parent_facility_id", "hub")]);
                add(&[("facility_id", "hub"), ("owner_party_id", "warehouse")]);
                add(&[("facility_id", "store"), ("owner_party_id", "buyer")]);
            }
            "shipment_route_segment" => add(&[
                ("shipment_id", "box"),
                ("shipment_route_segment_seq_id", "01"),
                ("origin_facility_id", "floor"),
                ("destination_facility_id", "store"),
            ]),
            "shipment_item_source" => {
                add(&[
                    ("shipment_item_source_id", "ambiguous"),
                    ("shipment_id", "box"),
                    ("order_id", "order"),
                ]);
                for id in ["conflict", "issue", "receipt"] {
                    add(&[
                        ("shipment_item_source_id", id),
                        ("shipment_id", "box"),
                        ("order_id", "order"),
                        ("order_item_seq_id", "line"),
                    ]);
                }
            }
            "asset" => {
                add(&[("asset_id", "other"), ("owner_party_id", "buyer")]);
                add(&[("asset_id", "sold"), ("owner_party_id", "external")]);
            }
            "asset_issuance" => {
                for (id, asset) in [("conflict", "other"), ("issue", "sold")] {
                    add(&[
                        ("asset_issuance_id", id),
                        ("shipment_item_source_id", id),
                        ("shipment_id", "box"),
                        ("asset_id", asset),
                        ("facility_id", "floor"),
                    ]);
                }
            }
            "asset_receipt" => add(&[
                ("asset_receipt_id", "delivery"),
                ("shipment_item_source_id", "receipt"),
                ("shipment_id", "box"),
                ("asset_id", "sold"),
            ]),
            _ => (),
        }
        tables.push((table, rows));
    }
    let mut source = MemorySource::new(tables);
    let (set, mut mapper) = frozen("java-orders", "shipping", orders::prepare(&mut source, 1).unwrap());
    let file = File::new();
    let mut sink = Sink::default();
    let mut j = file.open(&set, "shipping", true);
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts("shipment_item_source").unwrap()["failed"], 2);
    for (id, owner) in [("issue", "warehouse"), ("receipt", "buyer")] {
        let row = &sink.rows[&encode(&[Value::string(id.to_owned())]).unwrap()];
        assert_eq!(row["orderPartSeqId"].as_str(), Some("02"));
        assert_eq!(row["vendorPartyId"].as_str(), Some("seller"));
        assert_eq!(row["stockOwnerPartyId"].as_str(), Some(owner));
        assert_eq!(row["dispatchOrganizationPartyId"].as_str(), Some("warehouse"));
        assert_eq!(row["receiptOrganizationPartyId"].as_str(), Some("buyer"));
    }
}

#[test]
fn charges_reconcile_at_the_currency_scale() {
    let weights = [1.into(), 1.into(), 1.into()];
    let amount = |v: &str| v.parse().unwrap();
    assert_eq!(
        orders::shares(amount("-0.05"), &weights, 2).unwrap(),
        [amount("-0.02"), amount("-0.02"), amount("-0.01")]
    );
    assert_eq!(
        orders::shares(amount("2"), &weights, 0).unwrap(),
        [amount("1"), amount("1"), amount("0")]
    );
    assert!(orders::shares(amount("0.005"), &weights, 2).is_err());
    assert!(orders::shares(amount("79228162514264337593543950335"), &weights, 2).is_err());
}

#[test]
fn a_line_past_the_decimal_range_fails_only_its_own_order() {
    let tables = orders::evidence()
        .into_iter()
        .map(|table| {
            let row = |values: &[(&str, Value)]| {
                let mut row: ValueMap = table.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
                for (k, v) in values {
                    row.insert((*k).into(), v.clone());
                }
                row
            };
            let rows = match table.name.as_str() {
                "party_role" => vec![row(&[
                    ("party_id", Value::string("seller")),
                    ("role_type_id", Value::string("OrgInternal")),
                ])],
                "order_header" => ["huge", "plain"]
                    .map(|id| {
                        row(&[
                            ("order_id", Value::string(id)),
                            ("currency_uom_id", Value::string("USD")),
                        ])
                    })
                    .into(),
                "order_part" => ["huge", "plain"]
                    .map(|id| {
                        row(&[
                            ("order_id", Value::string(id)),
                            ("order_part_seq_id", Value::string("01")),
                            ("vendor_party_id", Value::string("seller")),
                            ("customer_party_id", Value::string("buyer")),
                        ])
                    })
                    .into(),
                "order_item" => [("huge", "79228162514264337593543950335"), ("plain", "10")]
                    .map(|(id, unit)| {
                        row(&[
                            ("order_id", Value::string(id)),
                            ("order_item_seq_id", Value::string("01")),
                            ("order_part_seq_id", Value::string("01")),
                            ("item_type_enum_id", Value::string("ItemProduct")),
                            ("quantity", Value::Decimal(2.into())),
                            ("unit_amount", Value::Decimal(unit.parse().unwrap())),
                        ])
                    })
                    .into(),
                _ => vec![],
            };
            (table, rows)
        })
        .collect();
    let mut source = MemorySource::new(tables);
    let plan = orders::Orders::load(&mut source, 10).unwrap();
    assert_eq!(plan.header_scope("huge").err(), Some("order_amount_overflow"));
    assert_eq!(plan.header_scope("plain").unwrap().0.as_str(), Some("seller"));
}
