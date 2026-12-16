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
                let value = if matches!(
                    k,
                    "fraction_digits" | "grand_total" | "unit_amount" | "part_total" | "amount"
                ) {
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
                    let mut values = vec![
                        ("order_id", id),
                        ("display_id", "Customer"),
                        ("currency_uom_id", "USD"),
                        ("grand_total", "90"),
                    ];
                    if id == "split" {
                        // a recurring base, which the import splits by seller; bad, which fails, has no cadence
                        values.extend([("recur_cron_expression", "0 0 2 * * ?"), ("recur_auto_invoice", "Y")]);
                    }
                    add(&values);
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
                // through a gateway, in key order: captured in two currencies, not captured, taken with no capture, one
                // capture below zero, captured past its amount, posted once and captured twice, captured short of all of
                // it, captured in two, and voided after a capture
                for (id, status, reconciled) in [
                    ("split_euro", "PmntDelivered", "PmtrNot"),
                    ("split_held", "PmntAuthorized", "PmtrNot"),
                    ("split_missing", "PmntDelivered", "PmtrNot"),
                    ("split_neg", "PmntAuthorized", "PmtrNot"),
                    ("split_over", "PmntAuthorized", "PmtrNot"),
                    ("split_posted", "PmntDelivered", "PmtrRec"),
                    ("split_short", "PmntDelivered", "PmtrNot"),
                    ("split_taken", "PmntDelivered", "PmtrNot"),
                    ("split_void", "PmntVoid", "PmtrNot"),
                ] {
                    add(&[
                        ("payment_id", id),
                        ("order_id", "split"),
                        ("from_party_id", "buyer"),
                        ("to_party_id", "B"),
                        ("amount", "90"),
                        ("amount_uom_id", "USD"),
                        ("payment_gateway_config_id", "gateway"),
                        ("status_id", status),
                        ("reconcile_status_id", reconciled),
                    ]);
                }
            }
            "payment_gateway_response" => {
                for (id, payment, operation, amount, currency, success) in [
                    ("cap1", "split_taken", "PgoCapture", "54", "USD", "Y"),
                    ("cap2", "split_taken", "PgoAuthAndCapture", "36", "USD", "Y"),
                    ("cap3", "split_taken", "PgoCapture", "36", "USD", "N"),
                    ("euro1", "split_euro", "PgoCapture", "54", "USD", "Y"),
                    ("euro2", "split_euro", "PgoCapture", "36", "EUR", "Y"),
                    ("ghost", "gone", "PgoCapture", "1", "USD", "Y"),
                    ("neg1", "split_neg", "PgoCapture", "-10", "USD", "Y"),
                    ("over1", "split_over", "PgoCapture", "60", "USD", "Y"),
                    ("over2", "split_over", "PgoCapture", "40", "USD", "Y"),
                    ("posted1", "split_posted", "PgoCapture", "54", "USD", "Y"),
                    ("posted2", "split_posted", "PgoCapture", "36", "USD", "Y"),
                    ("short1", "split_short", "PgoCapture", "50", "USD", "Y"),
                    ("short2", "split_short", "PgoCapture", "10", "USD", "Y"),
                    ("void1", "split_void", "PgoCapture", "90", "USD", "Y"),
                ] {
                    add(&[
                        ("payment_gateway_response_id", id),
                        ("payment_id", payment),
                        ("payment_gateway_config_id", "gateway"),
                        ("payment_operation_enum_id", operation),
                        ("amount", amount),
                        ("amount_uom_id", currency),
                        ("result_success", success),
                    ]);
                }
            }
            // one row of each child on seller A's part or line and one on B's
            "order_part_contact_mech"
            | "order_part_party"
            | "order_part_term"
            | "order_item_party"
            | "order_item_work_effort" => {
                let item = table.name.starts_with("order_item");
                for seq in ["01", "02"] {
                    let line = if item { format!("00{seq}") } else { seq.to_string() };
                    let mut values = vec![("order_id", "split"), (table.key[1].as_str(), line.as_str())];
                    values.extend(table.key[2..].iter().map(|key| (key.as_str(), table.name.as_str())));
                    add(&values);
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
    // the entity rules fill a child's organizations from its order, and the import runs without them
    let children = set.mappings.iter().filter(|m| {
        let name = m.name.as_str();
        !name.contains("_seller_")
            && !matches!(
                name,
                "order_header" | "shipment_item_source" | "order_content" | "order_recurrence"
            )
    });
    // a header keeps no recurrence: a base's is its OrderRecurrence (K5), on the order that kept the Java id; the other
    // seller's order of a split base is named for review
    assert!(header("split").get("recurCronExpression").is_none());
    assert!(other.get("recurCronExpression").is_none());
    let recurrence = &sink.rows[&format!(
        "mantle.order.OrderRecurrence:{}",
        encode(&[Value::string("split")]).unwrap()
    )];
    assert_eq!(recurrence["recurCronExpression"], Value::string("0 0 2 * * ?"));
    assert_eq!(recurrence["recurAutoInvoice"], Value::string("Y"));
    // exactly the other seller's order of the one split base is held; bad's header failed, but bad has no cadence
    let failed = |mapping: &str| -> Vec<(String, String)> {
        let mut query = j
            .conn
            .prepare("SELECT source_key,reason FROM outcome WHERE mapping=?1 AND state='failed'")
            .unwrap();
        let rows = query.query_map([mapping], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    assert!(failed("order_recurrence").is_empty());
    assert_eq!(
        failed("order_recurrence_seller_2"),
        [(
            encode(&[Value::string("split")]).unwrap(),
            "recurrence_seller_split".to_owned()
        )]
    );
    for mapping in children {
        let of = |order: &Value| {
            let mut rows = sink.rows.values().filter(|row| {
                row["orderId"] == *order
                    && mapping
                        .table
                        .key
                        .iter()
                        .all(|key| row.contains_key(&shared::camel(key)))
            });
            rows.next().cloned().unwrap_or_else(|| panic!("no {}", mapping.name))
        };
        assert_eq!(
            of(&sibling[0])["organizationPartyId"].as_str(),
            Some("A"),
            "{}",
            mapping.name
        );
        if mapping.name != "order_item_billing" {
            let row = of(&Value::string("split"));
            assert_eq!(row["organizationPartyId"].as_str(), Some("B"), "{}", mapping.name);
            assert!(row["buyerOrganizationPartyId"].is_null(), "the buyer is not internal");
        }
    }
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
    let book = |org: &str| {
        let key = [key[0].clone(), Value::string(org), Value::string("receivable")];
        &sink.rows[&encode(&key).unwrap()]
    };
    assert_eq!(book("B")["legRole"].as_str(), Some("incoming"));
    assert!(!book("A").contains_key("legRole"), "the money came to the lead");
    // A capture is a movement of its own: a payment with none has no leg yet, one captured moves once for each capture,
    // with its gateway response kept, and captures that are not all of a taken payment, or in another currency, fail.
    assert_eq!(reason(&j, "leg_in", &["split_held"]), "shared_payment_not_captured");
    assert_eq!(reason(&j, "leg_in", &["split_taken"]), "moves_per_capture");
    assert_eq!(reason(&j, "payment_in", &["split_taken"]), "written");
    let capture = |id: &str| {
        let leg = j.resolve("capture_leg_in", &[Value::string(id)]).unwrap().unwrap();
        sink.rows[&encode(&leg).unwrap()].clone()
    };
    for (id, amount) in [("cap1", 54), ("cap2", 36)] {
        let leg = capture(id);
        assert_eq!(leg["paymentGatewayResponseId"].as_str(), Some(id));
        assert_eq!(leg["amount"].as_decimal().unwrap(), amount.into());
        assert_eq!(leg["organizationPartyId"].as_str(), Some("B"));
        assert_eq!(leg["legRole"].as_str(), Some("incoming"));
        assert!(leg["paymentLegId"].as_str().unwrap().starts_with("JAVA_PL_"));
    }
    assert_ne!(capture("cap1")["paymentLegId"], capture("cap2")["paymentLegId"]);
    assert_eq!(reason(&j, "capture_leg_in", &["cap3"]), "not_a_capture");
    assert_eq!(reason(&j, "capture_leg_out", &["cap1"]), "no_movement");
    // the captures are checked together: one wrong fails them all, and the payment's own leg, never its whole amount
    for (captures, payment, why) in [
        (&["short1", "short2"][..], "split_short", "capture_amount_conflict"),
        (&["euro1", "euro2"], "split_euro", "capture_currency_conflict"),
        (&["neg1"], "split_neg", "capture_amount_invalid"),
        (&["over1", "over2"], "split_over", "capture_exceeds_payment"),
    ] {
        for capture in captures {
            assert_eq!(reason(&j, "capture_leg_in", &[capture]), why, "{capture}");
        }
        assert_eq!(reason(&j, "leg_in", &[payment]), why, "{payment}");
    }
    // posted once and captured twice: which capture the posting was is unknown
    assert_eq!(reason(&j, "capture_leg_in", &["posted1"]), "capture_posting_ambiguous");
    assert_eq!(reason(&j, "leg_in", &["split_posted"]), "capture_posting_ambiguous");
    // taken with no capture to show is not given its whole amount
    assert_eq!(reason(&j, "leg_in", &["split_missing"]), "shared_capture_missing");
    // a voided payment's capture moved nothing, and the payment stays as Java had it
    assert_eq!(reason(&j, "capture_leg_in", &["void1"]), "captures_of_untaken_payment");
    assert_eq!(reason(&j, "leg_in", &["split_void"]), "shared_payment_not_captured");
    // each response is kept, scoped by its payment's parties; one of a payment the source does not hold fails
    let response = &sink.rows[&encode(&[Value::string("cap3")]).unwrap()];
    assert_eq!(response["scopeToPartyId"].as_str(), Some("B"));
    assert_eq!(
        reason(&j, "payment_gateway_response", &["ghost"]),
        "response_payment_unknown"
    );
    assert_eq!(reason(&j, "capture_leg_in", &["ghost"]), "payment_moves_once");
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

/// The tables the order set reads with `rows` in them: `table column=value ...`, a number column's value a decimal.
fn order_source(rows: &[&str]) -> MemorySource {
    let definitions: Vec<_> = orders::definitions().into_iter().map(|(_, t)| t).collect();
    let evidence = orders::evidence();
    let only_evidence = evidence
        .into_iter()
        .filter(|t| definitions.iter().all(|d| d.name != t.name));
    let tables = only_evidence.chain(definitions.iter().cloned()).map(|table| {
        let named = rows
            .iter()
            .filter_map(|row| row.strip_prefix(&format!("{} ", table.name)));
        let full = named.map(|named| {
            let mut row: ValueMap = table.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
            for (column, value) in named.split_whitespace().map(|part| part.split_once('=').unwrap()) {
                let number = matches!(
                    column,
                    "fraction_digits"
                        | "grand_total"
                        | "quantity"
                        | "quantity_cancelled"
                        | "unit_amount"
                        | "amount_already_included"
                        | "amount"
                );
                let value = if number {
                    Value::Decimal(value.parse().unwrap())
                } else {
                    Value::string(value)
                };
                assert!(row.insert(column.into(), value).is_some(), "{column}");
            }
            row
        });
        (table.clone(), full.collect())
    });
    MemorySource::new(tables.collect())
}

/// Each order's outcome: its reason, or the seller that leads it and the total of each seller's order.
fn order_outcomes(rows: &[&str], ids: &[&str]) -> Vec<String> {
    let mut source = order_source(rows);
    let (set, mut mapper) = frozen("java-orders", "outcomes", orders::prepare(&mut source, 8).unwrap());
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 8, |_| Ok(())).unwrap();
    let header = |mapping: &str, id: &str| {
        let key = j.resolve(mapping, &[Value::string(id)]).unwrap()?;
        Some(&sink.rows[&encode(&key).unwrap()])
    };
    ids.iter()
        .map(|id| {
            let Some(lead) = header("order_header", id) else {
                let key = encode(&[Value::string(*id)]).unwrap();
                let sql = "SELECT reason FROM outcome WHERE mapping='order_header' AND source_key=?";
                return j.conn.query_row(sql, [key], |r| r.get(0)).unwrap();
            };
            let other = header("order_header_seller_2", id).unwrap();
            let total = |row: &ValueMap| row["grandTotal"].as_decimal().unwrap().normalize();
            let owner = lead["organizationPartyId"].as_str().unwrap();
            format!("{owner} {} {}", total(lead), total(other))
        })
        .collect()
}

/// An order of sellers A and B in one currency, with a line of 60 from A and one of 40 from B.
fn two_sellers(id: &str) -> Vec<String> {
    let mut rows = vec![format!(
        "order_header order_id={id} currency_uom_id=USD grand_total=100"
    )];
    for (part, seller, amount) in [("01", "A", 60), ("02", "B", 40)] {
        rows.push(format!(
            "order_part order_id={id} order_part_seq_id={part} vendor_party_id={seller} customer_party_id=buyer"
        ));
        rows.push(format!(
            "order_item order_id={id} order_item_seq_id=i{part} order_part_seq_id={part} item_type_enum_id=ItemProduct unit_amount={amount}"
        ));
    }
    rows
}

const SELLERS: [&str; 4] = [
    "party_role party_id=A role_type_id=OrgInternal",
    "party_role party_id=B role_type_id=OrgInternal",
    "uom uom_id=JPY fraction_digits=0",
    "uom uom_id=USD fraction_digits=2",
];

#[test]
fn only_a_payment_that_collected_says_who_leads_an_order() {
    let ids = ["both", "dead", "part", "refunded", "returned", "spent"];
    let mut rows: Vec<String> = SELLERS.map(String::from).into();
    rows.extend(ids.iter().flat_map(|id| two_sellers(id)));
    for (id, payee, status, amount, refund) in [
        // two payments that took money for different sellers leave no one lead
        ("both", "A", "PmntDelivered", 60, 0),
        ("both", "B", "PmntAuthorized", 40, 0),
        // tries that failed went to a party that sells nothing here
        ("dead", "B", "PmntAuthorized", 100, 0),
        ("dead", "C", "PmntCancelled", 100, 0),
        ("dead", "C", "PmntDeclined", 100, 0),
        ("dead", "C", "PmntVoid", 100, 0),
        // a partial refund leaves the rest collected
        ("part", "A", "PmntDelivered", 100, 30),
        ("part", "B", "PmntDelivered", 40, 0),
        // collected by A, given back, then collected by B: by a refund payment, or Java's retired status
        ("refunded", "A", "PmntDelivered", 100, 100),
        ("refunded", "A", "PmntRefunded", 100, 0),
        ("refunded", "B", "PmntDelivered", 100, 0),
        // all given back: B still collected it
        ("returned", "B", "PmntDelivered", 100, 100),
        // a refund that failed gave nothing back
        ("spent", "B", "PmntDelivered", 100, -100),
    ] {
        let payment = format!("{id}-{payee}-{status}");
        rows.push(format!(
            "payment payment_id={payment} order_id={id} to_party_id={payee} from_party_id=buyer amount_uom_id=USD status_id={status} amount={amount}"
        ));
        if refund != 0 {
            let (status, amount) = if refund < 0 {
                ("PmntDeclined", -refund)
            } else {
                ("PmntDelivered", refund)
            };
            rows.push(format!(
                "payment payment_id={payment}-refund order_id={id} refund_for_payment_id={payment} to_party_id=buyer from_party_id={payee} amount_uom_id=USD status_id={status} amount={amount}"
            ));
        }
    }
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    assert_eq!(
        order_outcomes(&rows, &ids),
        [
            "order_scope_conflict",
            "B 40 60",
            "order_scope_conflict",
            "B 40 60",
            "B 40 60",
            "B 40 60"
        ]
    );
}

/// Each line to 2 digits, then each part to its currency, as Java wrote the part and the grand total.
#[test]
fn seller_totals_round_as_java_rounded_the_order() {
    let mut rows: Vec<String> = SELLERS.map(String::from).into();
    let ids = ["fractions", "taxes", "wrong", "yen"];
    for (id, currency, total, lines) in [
        // 3 x 3.335 is 10.005 and -0.125 a discount's half: 10.01 - 0.13, not the raw sum 9.88
        (
            "fractions",
            "USD",
            "14.34",
            vec![
                ("01", "quantity=3 unit_amount=3.335"),
                ("01", "unit_amount=-0.125"),
                ("02", "quantity=4 unit_amount=1.115"),
            ],
        ),
        // a cancelled quantity is already off the quantity, and an included tax stays in its line
        (
            "taxes",
            "USD",
            "35",
            vec![
                ("01", "quantity=2 quantity_cancelled=3 unit_amount=10"),
                ("02", "unit_amount=12"),
                ("02", "unit_amount=3 amount_already_included=3"),
            ],
        ),
        (
            "wrong",
            "USD",
            "14.33",
            vec![("01", "unit_amount=10"), ("02", "unit_amount=4.34")],
        ),
        // 20.8 and 5.5 are 21 and 6 yen
        (
            "yen",
            "JPY",
            "27",
            vec![
                ("01", "unit_amount=10.4"),
                ("01", "unit_amount=10.4"),
                ("02", "unit_amount=5.5"),
            ],
        ),
    ] {
        rows.push(format!(
            "order_header order_id={id} currency_uom_id={currency} grand_total={total}"
        ));
        for (part, seller) in [("01", "A"), ("02", "B")] {
            rows.push(format!(
                "order_part order_id={id} order_part_seq_id={part} vendor_party_id={seller} customer_party_id=buyer"
            ));
        }
        for (n, (part, line)) in lines.into_iter().enumerate() {
            rows.push(format!(
                "order_item order_id={id} order_item_seq_id=i{n} order_part_seq_id={part} item_type_enum_id=ItemProduct {line}"
            ));
        }
    }
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    assert_eq!(
        order_outcomes(&rows, &ids),
        ["A 9.88 4.46", "A 20 15", "order_amount_conflict", "A 21 6"]
    );
}

/// Java's own currency data gives no fraction digits, and Java then rounds to the ISO currency's: none for the yen and
/// the won, two for the dollar, three for the dinar. An order-level charge is shared at the same digits.
#[test]
fn a_currency_with_no_digits_given_rounds_to_its_iso_digits() {
    let mut rows: Vec<String> = ["A", "B"]
        .map(|party| format!("party_role party_id={party} role_type_id=OrgInternal"))
        .into();
    let ids = ["BHD", "JPY", "KRW", "USD"];
    rows.extend(["BHD", "JPY", "USD"].map(|currency| format!("uom uom_id={currency}")));
    for (id, total, lines, charge) in [
        ("BHD", "5.44", ["3.335", "2.105"], "-0.01"),
        ("JPY", "26", ["20.6", "5.5"], "-1"),
        // the won is not among the source's units at all
        ("KRW", "27", ["20.6", "5.5"], "0"),
        ("USD", "99.99", ["60", "40"], "-0.01"),
    ] {
        rows.push(format!(
            "order_header order_id={id} currency_uom_id={id} grand_total={total}"
        ));
        for ((part, seller), amount) in [("01", "A"), ("02", "B")].into_iter().zip(lines) {
            rows.push(format!(
                "order_part order_id={id} order_part_seq_id={part} vendor_party_id={seller} customer_party_id=buyer"
            ));
            rows.push(format!(
                "order_item order_id={id} order_item_seq_id=i{part} order_part_seq_id={part} item_type_enum_id=ItemProduct unit_amount={amount}"
            ));
        }
        rows.push(format!(
            "order_item order_id={id} order_item_seq_id=off item_type_enum_id=ItemDiscount unit_amount={charge}"
        ));
    }
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    assert_eq!(
        order_outcomes(&rows, &ids),
        ["A 3.334 2.106", "A 20 6", "A 21 6", "A 59.99 40"]
    );
}
