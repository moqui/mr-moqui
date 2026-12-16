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

/// An order line naming a price `java-prices` held for review imports with the price empty, the Java id kept in the
/// journal; one naming a price the target holds keeps it.
#[test]
fn an_order_line_of_a_price_held_for_review_imports_with_the_price_empty_and_its_java_id_kept() {
    struct Lines;
    impl Mapper for Lines {
        fn project(
            &mut self,
            m: &Mapping,
            source: &ValueMap,
            _: Option<&[Value]>,
            _: &Journal,
        ) -> Result<Outcome, Error> {
            Ok(Outcome::Write {
                key: m.table.key(source)?,
                row: shared::project_columns(source),
            })
        }
    }
    let t = shared::table("order_item", "order_id order_item_seq_id", "product_price_id quantity");
    let m = shared::primary("mantle.order.OrderItem", t.clone());
    let set = Set {
        snapshot: "frozen".into(),
        revision: "java-orders-test".into(),
        mappings: vec![m],
    };
    let installed = Held(vec![(
        "mantle.product.ProductPrice",
        named(&shared::table("t", "productPriceId", ""), "productPriceId=ACCEPTED"),
    )]);
    let mut mapper = held::holding(Lines, &installed);
    let rows = [
        "order_id=O order_item_seq_id=01 product_price_id=ACCEPTED quantity=1",
        "order_id=O order_item_seq_id=02 product_price_id=HELD quantity=2",
        "order_id=O order_item_seq_id=03 quantity=3",
    ];
    let mut source = MemorySource::new(vec![(t.clone(), rows.iter().map(|r| named(&t, r)).collect())]);
    let file = File::new();
    let mut j = file.open(&set, "t", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 8, |_| Ok(())).unwrap();
    let line = |seq: &str| sink.rows[&encode(&[Value::string("O"), Value::string(seq)]).unwrap()].clone();
    assert_eq!(line("01")["productPriceId"].as_str(), Some("ACCEPTED"));
    // the line is written, its price left for the price's review
    assert!(line("02")["productPriceId"].is_null());
    assert_eq!(line("02")["quantity"].as_str(), Some("2"));
    assert!(line("03")["productPriceId"].is_null());
    let key = encode(&[Value::string("O"), Value::string("02")]).unwrap();
    let held: String = j
        .conn
        .query_row(
            "SELECT held FROM held_reference WHERE mapping='order_item' AND source_key=?1 AND field='productPriceId'",
            [key],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(held, "HELD");
    let count: i64 = j
        .conn
        .query_row("SELECT count(*) FROM held_reference", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    let remarks = mapper.remarks().join("\n");
    assert!(
        remarks.contains("1 rows of mantle.order.OrderItem name a row java-prices holds"),
        "{remarks}"
    );
    assert_eq!(reason(&j, "order_item", &["O", "02"]), "written");
}

/// A reference to a row a later set writes is written empty and filled by `java-copy-late` (`copy::tables::FILLED`): a
/// billing's issuance and receipt (java-owners, after java-orders), a return item's refund (java-payments, after
/// java-owners). A receipt naming a source java-orders leaves out (a return's) imports with the source empty.
#[test]
fn a_reference_to_a_row_written_later_or_left_out_is_empty_at_first() {
    struct Rows;
    impl Mapper for Rows {
        fn project(
            &mut self,
            m: &Mapping,
            source: &ValueMap,
            _: Option<&[Value]>,
            _: &Journal,
        ) -> Result<Outcome, Error> {
            Ok(Outcome::Write {
                key: m.table.key(source)?,
                row: shared::project_columns(source),
            })
        }
    }
    let cases = [
        (
            "mantle.order.OrderItemBilling",
            shared::table(
                "order_item_billing",
                "order_item_billing_id",
                "asset_issuance_id asset_receipt_id quantity",
            ),
            "order_item_billing_id=B asset_issuance_id=I asset_receipt_id=R quantity=1",
            &["assetIssuanceId", "assetReceiptId"][..],
        ),
        (
            "mantle.order.return.ReturnItem",
            shared::table(
                "return_item",
                "return_id return_item_seq_id",
                "refund_payment_id quantity",
            ),
            "return_id=R return_item_seq_id=01 refund_payment_id=P quantity=1",
            &["refundPaymentId"][..],
        ),
        (
            "mantle.product.receipt.AssetReceipt",
            shared::table("asset_receipt", "asset_receipt_id", "shipment_item_source_id quantity"),
            "asset_receipt_id=AR shipment_item_source_id=RETURNED quantity=1",
            &["shipmentItemSourceId"][..],
        ),
    ];
    for (entity, t, text, emptied) in cases {
        let set = Set {
            snapshot: "frozen".into(),
            revision: "later-test".into(),
            mappings: vec![shared::primary(entity, t.clone())],
        };
        let mut mapper = held::holding(copy::deferring(Rows), &NOTHING);
        let mut source = MemorySource::new(vec![(t.clone(), vec![named(&t, text)])]);
        let file = File::new();
        let mut j = file.open(&set, "t", true);
        let mut sink = Sink::default();
        run(&set, &mut source, &mut j, &mut mapper, &mut sink, 8, |_| Ok(())).unwrap();
        let row = sink.rows.values().next().unwrap();
        for field in emptied {
            assert!(row[*field].is_null(), "{entity}.{field}");
        }
        assert_eq!(row["quantity"].as_str(), Some("1"));
    }
}
