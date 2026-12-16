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

/// A source row of a mapping's table: its columns in order, with the values given and null for the rest.
fn source_row(mapping: &Mapping, values: &[(&str, Value)]) -> ValueMap {
    mapping
        .table
        .columns
        .iter()
        .map(|column| {
            let value = values
                .iter()
                .find(|(name, _)| *name == column.as_str())
                .map(|(_, value)| value.clone())
                .unwrap_or(Value::Null);
            (column.clone(), value)
        })
        .collect()
}

#[test]
fn identifications_get_ids_of_their_own_and_other_ones_join_the_product_entity() {
    let (set, mut mapper) = frozen(
        "java-identifications",
        "identifications",
        identifications::prepare(None),
    );
    let stamp = Value::Timestamp(jiff::Timestamp::from_millisecond(9001).unwrap());
    let mapping = |name: &str| set.mappings.iter().find(|m| m.name == name).unwrap().clone();
    let product = mapping("product_identification");
    let other = mapping("product_other_identification");
    let asset = mapping("asset_identification");
    assert_eq!(product.table.key, ["product_id", "product_id_type_enum_id"]);
    assert_eq!(other.table.key, ["product_other_ident_id"]);
    assert_eq!(other.entity, product.entity);
    // source rows in each table's key order
    let product_rows = vec![
        source_row(
            &product,
            &[
                ("product_id", Value::string("P1")),
                ("product_id_type_enum_id", Value::string("PidtSku")),
                ("id_value", Value::string("SKU-1")),
                ("last_updated_stamp", stamp.clone()),
            ],
        ),
        source_row(
            &product,
            &[
                ("product_id", Value::string("P1")),
                ("product_id_type_enum_id", Value::string("PidtUpca")),
                ("id_value", Value::string("012345678905")),
                ("last_updated_stamp", stamp.clone()),
            ],
        ),
    ];
    let other_rows = vec![
        source_row(
            &other,
            &[
                ("product_other_ident_id", Value::string("100000")),
                ("product_id", Value::string("P1")),
                ("product_store_id", Value::string("STORE")),
                ("product_id_type_enum_id", Value::string("PidtSku")),
                ("id_value", Value::string("STORE-SKU-1")),
                ("last_updated_stamp", stamp.clone()),
            ],
        ),
        // no product: not an identification of one
        source_row(
            &other,
            &[
                ("product_other_ident_id", Value::string("100001")),
                ("product_id_type_enum_id", Value::string("PidtSku")),
                ("id_value", Value::string("NOBODY")),
            ],
        ),
    ];
    let asset_rows = vec![source_row(
        &asset,
        &[
            ("asset_id", Value::string("A1")),
            ("identification_type_enum_id", Value::string("AitMfgSerial")),
            ("id_value", Value::string("SN-1")),
        ],
    )];
    let party = mapping("party_identification");
    let party_rows = vec![source_row(
        &party,
        &[
            ("party_id", Value::string("PARTY")),
            ("party_id_type_enum_id", Value::string("PtidPassport")),
            ("id_value", Value::string("sealed-by-java")),
        ],
    )];
    let mut source = MemorySource::new(vec![
        (party.table.clone(), party_rows),
        (asset.table.clone(), asset_rows),
        (product.table.clone(), product_rows),
        (other.table.clone(), other_rows),
    ]);
    let file = File::new();
    let mut journal = file.open(&set, "identifications", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    // two of the product's own, one other, the asset's; the party's waits for Java's key and the other with no product fails
    assert_eq!(sink.rows.len(), 4);
    let row = |mapping: &str, key: &[Value]| {
        let id = journal.resolve(mapping, key).unwrap().unwrap();
        assert!(id[0].as_str().unwrap().starts_with("JAVA_") && id[0].as_str().unwrap().len() <= 40);
        sink.rows[&encode(&id).unwrap()].clone()
    };
    let sku = row(
        "product_identification",
        &[Value::string("P1"), Value::string("PidtSku")],
    );
    assert_eq!(sku["productIdTypeEnumId"], Value::string("PidtSku"));
    assert_eq!(sku["idValue"], Value::string("SKU-1"));
    assert!(sku.get("isOther").is_none());
    let scoped = row("product_other_identification", &[Value::string("100000")]);
    assert_eq!(scoped["isOther"], Value::string("Y"));
    assert_eq!(scoped["productStoreId"], Value::string("STORE"));
    assert!(scoped.get("productOtherIdentId").is_none());
    assert_ne!(scoped["productIdentificationId"], sku["productIdentificationId"]);
    let serial = row(
        "asset_identification",
        &[Value::string("A1"), Value::string("AitMfgSerial")],
    );
    assert_eq!(serial["idValue"], Value::string("SN-1"));
    assert!(journal
        .resolve(
            "party_identification",
            &[Value::string("PARTY"), Value::string("PtidPassport")]
        )
        .unwrap()
        .is_none());
    // a second target gives every row the same id
    drop(journal);
    let mut second = file.open(&set, "again", false);
    let mut again = Sink::default();
    run(&set, &mut source, &mut second, &mut mapper, &mut again, 2, |_| Ok(())).unwrap();
    assert_eq!(again.rows, sink.rows);
}
