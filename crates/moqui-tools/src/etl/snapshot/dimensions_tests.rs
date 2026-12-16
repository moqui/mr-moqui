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

/// A row of `table`, its `value` a decimal.
fn measured(table: &Table, text: &str) -> ValueMap {
    let mut row = named(table, text);
    if let Some(value) = row.get("value").and_then(Value::as_str).map(String::from) {
        row.insert("value".into(), Value::Decimal(value.parse().unwrap()));
    }
    row
}

fn held(entity: &'static str, fields: &[(&str, Value)]) -> (&'static str, ValueMap) {
    let row = fields
        .iter()
        .map(|(name, value)| ((*name).to_string(), value.clone()))
        .collect();
    (entity, row)
}

#[test]
fn a_legacy_dimension_is_a_unit_dimension_unless_java_or_the_target_has_one_already() {
    let mut rows: Vec<_> = ["Height", "ShippingWeight", "Weight", "Width", "Depth"]
        .into_iter()
        .map(|kind| {
            held(
                "moqui.basic.UomDimensionType",
                &[("uomDimensionTypeId", Value::string(kind))],
            )
        })
        .collect();
    rows.push(held(
        "mantle.product.ProductUomDimension",
        &[
            ("productUomDimensionId", Value::string("200")),
            ("productId", Value::string("P3")),
            ("uomDimensionTypeId", Value::string("Width")),
            ("value", Value::Decimal(4.into())),
            ("uomId", Value::string("LEN_cm")),
        ],
    ));
    let target = Held(rows);
    let (set, mut mapper) = frozen("java-product-dimensions", "dimensions", dimensions::prepare(&target));
    let table = set.mappings[0].table.clone();
    let java = dimensions::evidence();
    let legacy = [
        "product_id=P1 dimension_type_id=Height value=2 value_uom_id=LEN_in last_updated_stamp=100",
        "product_id=P1 dimension_type_id=ShippingWeight value=1.5 value_uom_id=WT_lb",
        "product_id=P1 dimension_type_id=Weight value=1 value_uom_id=WT_lb",
        "product_id=P2 dimension_type_id=Custom value=3",
        "product_id=P2 dimension_type_id=Depth",
        "product_id=P3 dimension_type_id=Width value=4 value_uom_id=LEN_in",
    ]
    .map(|text| measured(&table, text));
    // Java's own: the same shipping weight, another weight, and a height of a market segment, which is not the same row
    let own = [
        "product_uom_dimension_id=100 product_id=P1 uom_dimension_type_id=ShippingWeight value=1.50 uom_id=WT_lb",
        "product_uom_dimension_id=101 product_id=P1 uom_dimension_type_id=Weight value=2 uom_id=WT_lb",
        "product_uom_dimension_id=102 product_id=P1 uom_dimension_type_id=Height market_segment_id=SEG value=9 uom_id=LEN_in",
    ]
    .map(|text| measured(&java, text));
    let mut source = MemorySource::new(vec![(table, legacy.into()), (java, own.into())]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();

    assert_eq!(reason(&j, "product_dimension", &["P1", "Height"]), "written");
    assert_eq!(
        reason(&j, "product_dimension", &["P1", "ShippingWeight"]),
        "same-as-uom-dimension"
    );
    assert_eq!(reason(&j, "product_dimension", &["P1", "Weight"]), "dimension-conflict");
    assert_eq!(
        reason(&j, "product_dimension", &["P2", "Custom"]),
        "dimension-type-unmapped"
    );
    assert_eq!(reason(&j, "product_dimension", &["P2", "Depth"]), "empty-dimension");
    // the target's width of the product is in another unit
    assert_eq!(reason(&j, "product_dimension", &["P3", "Width"]), "dimension-conflict");
    assert_eq!(sink.rows.len(), 1);
    let id = dimensions::id(&[Value::string("P1"), Value::string("Height")]).unwrap();
    let row = &sink.rows[&encode(std::slice::from_ref(&id)).unwrap()];
    assert_eq!(row["productUomDimensionId"], id);
    assert_eq!(row["productId"], Value::string("P1"));
    assert_eq!(row["uomDimensionTypeId"], Value::string("Height"));
    assert_eq!(row["marketSegmentId"], Value::Null);
    assert_eq!(row["value"], Value::Decimal(2.into()));
    assert_eq!(row["uomId"], Value::string("LEN_in"));
    assert_eq!(
        row["lastUpdatedStamp"],
        Value::Timestamp(jiff::Timestamp::from_microsecond(100).unwrap())
    );
}
