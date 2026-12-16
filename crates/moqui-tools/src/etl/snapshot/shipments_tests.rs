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

/// A sold box with an outgoing label refunded and a return tracking code typed by hand, a transfer between two of one
/// organization's warehouses with a return label, a shipment between two organizations, and a package route segment of
/// no package.
fn source() -> MemorySource {
    let rows: &[(&str, &[&str])] = &[
        ("party_role", &["party_id=S role_type_id=OrgInternal", "party_id=W role_type_id=OrgInternal"]),
        ("order_header", &["order_id=o1 currency_uom_id=USD"]),
        ("order_part", &["order_id=o1 order_part_seq_id=01 vendor_party_id=S customer_party_id=C"]),
        ("order_item", &["order_id=o1 order_item_seq_id=01 order_part_seq_id=01 item_type_enum_id=ItemProduct"]),
        (
            "shipment",
            &[
                "shipment_id=box from_party_id=S to_party_id=C cost_uom_id=EUR ship_work_effort_id=WE1",
                "shipment_id=move from_party_id=W to_party_id=W",
                "shipment_id=orphan from_party_id=S to_party_id=C",
                "shipment_id=shared from_party_id=S to_party_id=W",
            ],
        ),
        (
            "shipment_item_source",
            &[
                "shipment_item_source_id=cancelled shipment_id=shared order_id=o1 order_item_seq_id=01 status_id=SisCancelled",
                "shipment_item_source_id=line shipment_id=box order_id=o1 order_item_seq_id=01 status_id=SisPacked",
            ],
        ),
        ("shipment_item", &["shipment_id=box product_id=P"]),
        (
            "shipment_route_segment",
            &[
                "shipment_id=box shipment_route_segment_seq_id=01 carrier_party_id=UPS shipment_method_enum_id=Ground shipping_gateway_config_id=shippo cost_uom_id=USD",
                "shipment_id=move shipment_route_segment_seq_id=01",
                "shipment_id=shared shipment_route_segment_seq_id=01",
            ],
        ),
        (
            "shipment_package",
            &[
                "shipment_id=box shipment_package_seq_id=01",
                "shipment_id=move shipment_package_seq_id=01",
                "shipment_id=shared shipment_package_seq_id=01",
            ],
        ),
        ("shipment_package_content", &["shipment_id=box shipment_package_seq_id=01 product_id=P"]),
        (
            "shipment_package_route_seg",
            &[
                "shipment_id=box shipment_package_seq_id=01 shipment_route_segment_seq_id=01 tracking_code=T1 \
                 gateway_label_id=L1 label_url=https://label label_date=1704164645000000 gateway_refund_id=R1 \
                 gateway_refund_status=SUCCESS return_tracking_code=RT1 last_updated_stamp=1704164646000000",
                "shipment_id=move shipment_package_seq_id=01 shipment_route_segment_seq_id=01 \
                 return_gateway_label_id=RL return_tracking_code=RT2 return_label_date=1704164647000000 \
                 return_gateway_refund_status=PENDING",
                "shipment_id=orphan shipment_package_seq_id=01 shipment_route_segment_seq_id=01",
                "shipment_id=shared shipment_package_seq_id=01 shipment_route_segment_seq_id=01 gateway_label_id=L3",
            ],
        ),
    ];
    let mut tables: Vec<(Table, Vec<ValueMap>)> = Vec::new();
    let evidence = orders::evidence()
        .into_iter()
        .filter(|t| !matches!(t.name.as_str(), "shipment" | "shipment_route_segment"));
    let mut shipped = shipments::definitions()
        .into_iter()
        .map(|m| m.table)
        .collect::<Vec<_>>();
    shipped.dedup_by(|a, b| a.name == b.name);
    let lines = orders::definitions()
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| t.name == "shipment_item_source");
    for t in evidence.chain(shipped).chain(lines) {
        let texts = rows
            .iter()
            .find(|(name, _)| *name == t.name)
            .map_or(&[][..], |(_, texts)| *texts);
        let mut parsed: Vec<ValueMap> = texts.iter().map(|text| named(&t, text)).collect();
        if t.name == "shipment_package_route_seg" {
            parsed[0].insert("base_amount".into(), Value::Decimal("7.50".parse().unwrap()));
            parsed[0].insert("label_image".into(), Value::Bytes("%PDF".into()));
        }
        tables.push((t, parsed));
    }
    MemorySource::new(tables)
}

#[test]
fn a_package_keeps_its_labels_as_issuances_of_the_one_organization_of_its_shipment() {
    let mut src = source();
    let (set, mut mapper) = frozen("java-shipments", "shipped", shipments::prepare(&mut src, 2).unwrap());
    let file = File::new();
    let mut sink = Sink::default();
    let mut j = file.open(&set, "shipped", true);
    assert!(run(&set, &mut src, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "shipped", false);
    run(&set, &mut src, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    let get = |key: &[&str]| &sink.rows[&encode(&key.iter().map(|v| Value::string(*v)).collect::<Vec<_>>()).unwrap()];
    // the header leaves its work efforts to java-shipment-work, after java-owners has them
    assert!(!get(&["box"]).contains_key("shipWorkEffortId"));
    let label = |mapping: &str, key: [&str; 3]| {
        let id = j.resolve(mapping, &key.map(Value::string)).unwrap().unwrap();
        sink.rows[&encode(&id).unwrap()].clone()
    };
    let out = label("shipment_label_out", ["box", "01", "01"]);
    assert_eq!(
        out["shipmentPackageLabelId"].as_str(),
        Some("JAVA_SL_2dba5b018b5dbadb50263d9960445070")
    );
    assert_eq!(out["isReturnLabel"].as_str(), Some("N"));
    assert_eq!(out["statusId"].as_str(), Some("SplRefunded"));
    assert_eq!(out["gatewayRefundId"].as_str(), Some("R1"));
    assert_eq!(out["trackingCode"].as_str(), Some("T1"));
    assert_eq!(out["carrierPartyId"].as_str(), Some("UPS"));
    assert_eq!(out["shippingGatewayConfigId"].as_str(), Some("shippo"));
    // the segment's currency before the shipment's
    assert_eq!(out["labelAmount"].as_decimal().unwrap(), "7.50".parse().unwrap());
    assert_eq!(out["labelAmountUomId"].as_str(), Some("USD"));
    assert!(!out["issuedDate"].is_null());
    assert_eq!(out["organizationPartyId"].as_str(), Some("S"));
    // a tracking code alone was typed by hand: no label was issued
    assert_eq!(
        reason(&j, "shipment_label_return", &["box", "01", "01"]),
        "tracking_by_hand"
    );
    let segment = get(&["box", "01", "01"]);
    assert_eq!(segment["organizationPartyId"].as_str(), Some("S"));
    assert_eq!(segment["labelUrl"].as_str(), Some("https://label"));
    assert!(matches!(segment["labelImage"], Value::Bytes(_)));
    // a transfer is its warehouses' one organization; its return label has no refund id
    let back = label("shipment_label_return", ["move", "01", "01"]);
    assert_eq!(back["isReturnLabel"].as_str(), Some("Y"));
    // a refund asked for and not done leaves the label issued, and the run says how many
    assert_eq!(back["statusId"].as_str(), Some("SplIssued"));
    assert!(mapper.remarks()[0].starts_with("1 labels have a refund asked for"));
    assert_eq!(back["trackingCode"].as_str(), Some("RT2"));
    assert_eq!(back["organizationPartyId"].as_str(), Some("W"));
    assert!(back["gatewayRefundId"].is_null() && back["labelAmountUomId"].is_null());
    assert_eq!(reason(&j, "shipment_label_out", &["move", "01", "01"]), "no_label");
    // a cancelled line does not count, and two organizations make none
    assert!(label("shipment_label_out", ["shared", "01", "01"])["organizationPartyId"].is_null());
    // a route segment of no package waits for it
    assert_eq!(j.counts("shipment_package_route_seg").unwrap()["blocked"], 1);
    assert_eq!(get(&["box", "01", "P"])["quantity"], Value::Null);

    // the work efforts follow, into the same rows
    let (work, mut mapper) = frozen("java-shipment-work", "shipped", shipments::work());
    let file = File::new();
    let mut j = file.open(&work, "shipped", true);
    let mut links = Sink::default();
    run(&work, &mut src, &mut j, &mut mapper, &mut links, 4, |_| Ok(())).unwrap();
    let key = encode(&[Value::string("box")]).unwrap();
    assert_eq!(links.rows[&key]["shipWorkEffortId"].as_str(), Some("WE1"));
    assert_eq!(reason(&j, "shipment_links", &["move"]), "no_work_effort");
}
