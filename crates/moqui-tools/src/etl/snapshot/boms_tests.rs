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

fn at(micros: i64) -> Value {
    Value::Timestamp(jiff::Timestamp::from_microsecond(micros).unwrap())
}

/// The key of a product association.
fn assoc(product: &str, component: &str, kind: &str, from: i64) -> Vec<Value> {
    vec![
        Value::string(product),
        Value::string(component),
        Value::string(kind),
        at(from),
    ]
}

/// A row of `table`, its quantities decimals.
fn row(table: &Table, text: &str) -> ValueMap {
    let mut row = named(table, text);
    for name in ["quantity", "scrap_factor"] {
        if let Some(value) = row.get(name).and_then(Value::as_str).map(String::from) {
            row.insert(name.into(), Value::Decimal(value.parse().unwrap()));
        }
    }
    row
}

fn outcome(j: &Journal, mapping: &str, key: &[Value]) -> String {
    let sql = "SELECT coalesce(reason,state) FROM outcome WHERE target=? AND mapping=? AND source_key=?";
    j.conn
        .query_row(sql, params![j.target, mapping, encode(key).unwrap()], |r| r.get(0))
        .unwrap()
}

#[test]
fn the_clean_manufacturing_lines_of_a_product_are_its_draft_bom_and_the_rest_are_held_for_its_action() {
    let mut existing = ValueMap::default();
    for (name, value) in [
        ("productBomId", "EXISTING"),
        ("productId", "FG3"),
        ("organizationPartyId", "ORG"),
        ("methodCode", "MAIN"),
    ] {
        existing.insert(name.into(), Value::string(value));
    }
    // java-merchandising reads the same table, with more of its columns, and runs first
    let (mut merchandising, mut periods) = frozen("java-merchandising", "boms", periods::merchandising(&NOTHING));
    merchandising.mappings.retain(|m| m.name == "product_assoc");
    let assocs = merchandising.mappings[0].table.clone();
    let [roles, products] = <[Table; 2]>::try_from(boms::evidence()).ok().unwrap();
    let lines = [
        "product_id=CMP1 to_product_id=FG1 product_assoc_type_enum_id=PatVariant from_date=100",
        "product_id=FG1 to_product_id=CMP1 product_assoc_type_enum_id=PatMfgBom from_date=100 quantity=2 sequence_num=20 \
         instruction=Mix last_updated_stamp=150",
        "product_id=FG1 to_product_id=CMP2 product_assoc_type_enum_id=PatMfgBom from_date=100 thru_date=500",
        "product_id=FG1 to_product_id=CMP2 product_assoc_type_enum_id=PatMfgBom from_date=600",
        "product_id=FG1 to_product_id=CMP3 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG1 to_product_id=CMP4 product_assoc_type_enum_id=PatMfgBom from_date=100 quantity=0",
        "product_id=FG1 to_product_id=CMP5 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG1 to_product_id=CMP6 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG1 to_product_id=CMP7 product_assoc_type_enum_id=PatMfgBom from_date=100 sequence_num=0",
        "product_id=FG1 to_product_id=CMP8 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG1 to_product_id=CMP9 product_assoc_type_enum_id=PatMfgBom from_date=2000",
        "product_id=FG1 to_product_id=FG1 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG2 to_product_id=CMP1 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG3 to_product_id=CMP1 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG5 to_product_id=CMP1 product_assoc_type_enum_id=PatMfgBom from_date=100",
        "product_id=FG5 to_product_id=CMP1 product_assoc_type_enum_id=PatMfgBom from_date=200",
        "product_id=KIT to_product_id=CMP1 product_assoc_type_enum_id=PatMfgBom from_date=100",
    ]
    .map(|text| row(&assocs, text));
    // a start that is not an instant: not quietly out of effect, a row for review
    let mut lines = lines;
    let garbled = lines
        .iter()
        .position(|r| r["to_product_id"].as_str() == Some("CMP6"))
        .unwrap();
    lines[garbled].insert("from_date".into(), Value::string("not a date"));
    let party_roles = ["party_id=ORG role_type_id=OrgInternal"].map(|text| named(&roles, text));
    let catalog = [
        "product_id=CMP1 owner_party_id=_NA_ amount_uom_id=OTH_ea",
        "product_id=CMP2 owner_party_id=ORG",
        "product_id=CMP3 owner_party_id=OTHER amount_uom_id=OTH_ea",
        "product_id=CMP4 owner_party_id=ORG amount_uom_id=OTH_ea",
        "product_id=CMP6 owner_party_id=ORG amount_uom_id=OTH_ea",
        "product_id=CMP7 owner_party_id=ORG amount_uom_id=OTH_ea",
        "product_id=CMP8 owner_party_id=ORG amount_uom_id=OTH_ea",
        "product_id=FG1 product_type_enum_id=PtAsset owner_party_id=ORG amount_uom_id=OTH_box product_name=Widget",
        "product_id=FG2 owner_party_id=OUTSIDE amount_uom_id=OTH_ea",
        "product_id=FG3 owner_party_id=ORG amount_uom_id=OTH_ea",
        "product_id=FG5 owner_party_id=ORG amount_uom_id=OTH_ea",
        "product_id=KIT product_type_enum_id=PtPickAssembly owner_party_id=ORG amount_uom_id=OTH_ea",
    ]
    .map(|text| named(&products, text));
    let mut source = MemorySource::new(vec![
        (assocs, lines.into()),
        (roles, party_roles.into()),
        (products, catalog.into()),
    ]);
    let other = File::new();
    let mut kept = other.open(&merchandising, "target", true);
    let mut assoc_rows = Sink::default();
    run(
        &merchandising,
        &mut source,
        &mut kept,
        &mut periods,
        &mut assoc_rows,
        2,
        |_| Ok(()),
    )
    .unwrap();
    // the target holds what java-merchandising wrote, but for CMP8's row, which it failed there
    let dropped = boms::assoc_id(&assoc("FG1", "CMP8", "PatMfgBom", 100)).unwrap();
    let mut held = vec![("mantle.product.bom.ProductBom", existing)];
    for row in assoc_rows.rows.values() {
        if row["productAssocId"] != dropped {
            held.push(("mantle.product.ProductAssoc", row.clone()));
        }
    }
    let target = Held(held);
    let (set, mut mapper) = frozen("java-boms", "boms", boms::prepare(&target, 1000));
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();

    let (header, line) = ("product_assoc_bom", "product_assoc_bom_item");
    let mixed = assoc("FG1", "CMP1", "PatMfgBom", 100);
    let later = assoc("FG1", "CMP2", "PatMfgBom", 600);
    // the BOM is made from the first clean line, the other clean line is its line too
    assert_eq!(outcome(&j, header, &mixed), "written");
    assert_eq!(outcome(&j, header, &later), "same-bom");
    assert_eq!(outcome(&j, line, &mixed), "written");
    assert_eq!(outcome(&j, line, &later), "written");
    let zero = assoc("FG1", "CMP7", "PatMfgBom", 100);
    assert_eq!(outcome(&j, line, &zero), "written");
    let mut garbled_key = assoc("FG1", "CMP6", "PatMfgBom", 100);
    garbled_key[3] = Value::string("not a date");
    for (key, why) in [
        (assoc("CMP1", "FG1", "PatVariant", 100), "not-a-bom"),
        (assoc("FG1", "CMP2", "PatMfgBom", 100), "not-in-effect"),
        (assoc("FG1", "CMP9", "PatMfgBom", 2000), "not-in-effect"),
        (assoc("FG1", "CMP3", "PatMfgBom", 100), "component-not-available"),
        (assoc("FG1", "CMP4", "PatMfgBom", 100), "invalid-quantity"),
        (assoc("FG1", "CMP5", "PatMfgBom", 100), "component-missing"),
        (garbled_key, "invalid-bom-row"),
        (assoc("FG1", "CMP8", "PatMfgBom", 100), "assoc-not-imported"),
        (assoc("FG1", "FG1", "PatMfgBom", 100), "self-component"),
        (assoc("FG2", "CMP1", "PatMfgBom", 100), "bom-owner-unknown"),
        (assoc("FG3", "CMP1", "PatMfgBom", 100), "bom-exists"),
        (assoc("FG5", "CMP1", "PatMfgBom", 100), "duplicate-component"),
        (assoc("FG5", "CMP1", "PatMfgBom", 200), "duplicate-component"),
        (assoc("KIT", "CMP1", "PatMfgBom", 100), "kit-component"),
    ] {
        assert_eq!(outcome(&j, header, &key), why, "{key:?}");
        assert_eq!(outcome(&j, line, &key), why, "{key:?}");
    }
    assert_eq!(sink.rows.len(), 4);

    let bom_id = boms::bom_id("FG1");
    let bom = &sink.rows[&encode(std::slice::from_ref(&bom_id)).unwrap()];
    assert_eq!(bom["productId"], Value::string("FG1"));
    assert_eq!(bom["organizationPartyId"], Value::string("ORG"));
    assert_eq!(bom["methodCode"], Value::string("MAIN"));
    assert_eq!(bom["quantityUomId"], Value::string("OTH_box"));
    assert_eq!(bom["bomName"], Value::string("Widget"));
    assert_eq!(bom["lastUpdatedStamp"], at(150));
    // not complete: the lines that did not convert are the action's findings, and keep the BOM from release
    assert_eq!(bom["legacyImportComplete"], Value::string("N"));
    let issues: serde_json::Value = serde_json::from_str(bom["legacyImportIssuesJson"].as_str().unwrap()).unwrap();
    let mut components: Vec<_> = issues
        .as_array()
        .unwrap()
        .iter()
        .map(|issue| issue["recordId"].as_str().unwrap().to_string())
        .collect();
    components.sort();
    assert_eq!(components, ["CMP3", "CMP4", "CMP5", "CMP6", "CMP8", "FG1"]);
    assert!(issues[0]["message"].is_string());

    let first = &sink.rows[&encode(&[boms::line_id(&mixed).unwrap()]).unwrap()];
    // the line's key is named for its entity (K3)
    assert_eq!(first["productBomItemId"], boms::line_id(&mixed).unwrap());
    assert_eq!(first["productBomId"], bom_id);
    assert_eq!(first["productId"], Value::string("CMP1"));
    assert_eq!(first["roleEnumId"], Value::string("BmirConsume"));
    assert_eq!(first["statusId"], Value::string("PbiDraft"));
    assert_eq!(first["quantity"], Value::Decimal(2.into()));
    assert_eq!(first["sequenceNum"], Value::Decimal(20.into()));
    assert_eq!(first["instruction"], Value::string("Mix"));
    // in the component's own unit; a component of none takes the product's, with the action's defaults
    assert_eq!(first["quantityUomId"], Value::string("OTH_ea"));
    let second = &sink.rows[&encode(&[boms::line_id(&later).unwrap()]).unwrap()];
    assert_eq!(second["quantityUomId"], Value::string("OTH_box"));
    assert_eq!(second["quantity"], Value::Decimal(1.into()));
    assert_eq!(second["scrapFactor"], Value::Decimal(0.into()));
    assert_eq!(second["sequenceNum"], Value::I64(10));
    // 0 is no sequence, as importLegacy's `sequenceNum || 10`
    let third = &sink.rows[&encode(&[boms::line_id(&zero).unwrap()]).unwrap()];
    assert_eq!(third["sequenceNum"], Value::I64(10));

    // a line names the ProductAssoc row java-merchandising makes of it, so the per-product action passes over it
    let product_assoc = kept.resolve("product_assoc", &mixed).unwrap().unwrap();
    assert_eq!(first["legacyAssocKey"], product_assoc[0]);
}
