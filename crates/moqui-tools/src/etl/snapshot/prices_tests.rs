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

/// A row of `table`: `column=value ...`. A column of `numbers` is a decimal and one ending in `_date` an instant.
fn row(table: &Table, named: &str) -> ValueMap {
    let mut row: ValueMap = table.columns.iter().map(|c| (c.clone(), Value::Null)).collect();
    for (name, text) in named.split_whitespace().map(|part| part.split_once('=').unwrap()) {
        let numbers = ["price", "min_quantity", "tax_percentage", "sequence_num"];
        let value = if numbers.contains(&name) {
            Value::Decimal(text.parse().unwrap())
        } else if name.ends_with("_date") {
            Value::Timestamp(jiff::Timestamp::from_microsecond(text.parse().unwrap()).unwrap())
        } else {
            Value::string(text)
        };
        assert!(row.insert(name.into(), value).is_some(), "{name}");
    }
    row
}

/// Organization OWN sells in store WEB and buys from SUP; OTHER is another organization.
const FACTS: [(&str, &str, &str, &[&str]); 7] = [
    (
        "party_role",
        "party_id role_type_id",
        "",
        &[
            "party_id=BUYER role_type_id=Supplier",
            "party_id=OTHER role_type_id=OrgInternal",
            "party_id=OWN role_type_id=OrgInternal",
            "party_id=SUP role_type_id=Supplier",
        ],
    ),
    (
        "product_store",
        "product_store_id",
        "organization_party_id",
        &[
            "product_store_id=AWAY organization_party_id=OTHER",
            "product_store_id=WEB organization_party_id=OWN",
        ],
    ),
    (
        "agreement",
        "agreement_id",
        "organization_party_id",
        &["agreement_id=AGR organization_party_id=OWN"],
    ),
    (
        "agreement_item",
        "agreement_id agreement_item_seq_id",
        "",
        &["agreement_id=AGR agreement_item_seq_id=01"],
    ),
    (
        "enumeration",
        "enum_id",
        "enum_type_id",
        &[
            "enum_id=PppPurchase enum_type_id=ProductPricePurpose",
            "enum_id=PptCurrent enum_type_id=ProductPriceType",
            "enum_id=PptList enum_type_id=ProductPriceType",
        ],
    ),
    (
        "uom",
        "uom_id",
        "uom_type_enum_id",
        &[
            "uom_id=OTH_cs uom_type_enum_id=UT_OTHER_MEASURE",
            "uom_id=OTH_ea uom_type_enum_id=UT_OTHER_MEASURE",
            "uom_id=USD uom_type_enum_id=UT_CURRENCY_MEASURE",
        ],
    ),
    ("tax_authority", "tax_authority_id", "", &[]),
];

const OWN: &str = "product_id=P vendor_party_id=OWN price_type_enum_id=PptCurrent price_uom_id=USD price=5 from_date=1";

/// A source with these prices (each what differs from [`OWN`] after its id), price rules and parameters.
fn source(set: &Set, prices: &[(&str, &str)], rules: &[&str], parameters: &[&str]) -> MemorySource {
    let mut tables: Vec<_> = FACTS
        .iter()
        .map(|(name, keys, columns, rows)| {
            let table = shared::table(name, keys, columns);
            let rows = rows.iter().map(|named| row(&table, named)).collect();
            (table, rows)
        })
        .collect();
    let [rule, parameter, price] = [0, 1, 2].map(|n| set.mappings[n].table.clone());
    let named = |table: &Table, rows: &[&str]| rows.iter().map(|named| row(table, named)).collect::<Vec<_>>();
    tables.push((rule.clone(), named(&rule, rules)));
    tables.push((parameter.clone(), named(&parameter, parameters)));
    let mut rows = Vec::new();
    for (id, named) in prices {
        let mut full = row(&price, &format!("product_price_id={id} {OWN}"));
        for part in named.split_whitespace() {
            match part.strip_suffix('-') {
                Some(empty) => drop(full.insert(empty.into(), Value::Null)),
                None => {
                    let (name, _) = part.split_once('=').unwrap();
                    full.insert(name.into(), row(&price, part)[name].clone());
                }
            }
        }
        rows.push(full);
    }
    tables.push((price, rows));
    MemorySource::new(tables)
}

fn reason(j: &Journal, mapping: &str, key: &[&str]) -> String {
    let key = encode(&key.iter().map(|part| Value::string(*part)).collect::<Vec<_>>()).unwrap();
    let sql = "SELECT coalesce(reason,state) FROM outcome WHERE mapping=? AND source_key=?";
    j.conn.query_row(sql, [mapping, &key], |r| r.get(0)).unwrap()
}

#[test]
fn a_price_the_rules_refuse_is_reported_and_the_others_keep_their_ids() {
    let (set, mut mapper) = frozen("java-prices", "rules", prices::prepare(&NOTHING));
    let cases = [
        ("bought", "vendor_party_id=SUP customer_party_id=OWN", "written"),
        // the vendor sells but is not a supplier
        (
            "bought2",
            "vendor_party_id=NONE customer_party_id=OWN",
            "review-price-supplier",
        ),
        (
            "customer",
            "vendor_party_id- customer_party_id=OWN",
            "review-price-parties",
        ),
        ("dates", "product_id=Q thru_date=1", "invalid-price-dates"),
        (
            "item",
            "product_id=Q agreement_id=AGR agreement_item_seq_id=02",
            "review-price-organization",
        ),
        ("pack", "product_id=Q quantity_uom_id=OTH_cs", "invalid-price-terms"),
        ("public", "vendor_party_id-", "review-public-price"),
        (
            "sold",
            "product_store_id=WEB agreement_id=AGR agreement_item_seq_id=01 quantity_uom_id=OTH_ea",
            "written",
        ),
        (
            "store",
            "product_id=Q product_store_id=AWAY",
            "review-price-organization",
        ),
        ("tax", "product_id=Q tax_in_price=Y", "invalid-price-terms"),
        (
            "type",
            "product_id=Q price_type_enum_id=PppPurchase",
            "invalid-price-terms",
        ),
    ];
    let prices = cases.map(|(id, named, _)| (id, named));
    let mut source = source(&set, &prices, &[], &[]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 3, |_| Ok(())).unwrap();
    for (id, _, expected) in cases {
        assert_eq!(reason(&j, "product_price", &[id]), expected, "{id}");
    }
    assert_eq!(sink.rows.len(), 2);
    assert_eq!(
        sink.rows[&encode(&[Value::string("sold")]).unwrap()]["productStoreId"],
        Value::string("WEB")
    );
}

/// As `overlaps` of PricePolicy.js: a tier and a precedence, and an empty narrowing that matches any value.
#[test]
fn prices_overlap_at_one_tier_and_precedence_with_each_other_and_with_the_target() {
    const PRICE: &str = "mantle.product.ProductPrice";
    let held = |named: &str| {
        let mut columns = named
            .split_whitespace()
            .map(|part| part.split_once('=').unwrap().0)
            .collect::<Vec<_>>();
        columns.extend(["min_quantity", "thru_date"]);
        let table = shared::table(PRICE, "", &columns.join(" "));
        (PRICE, shared::project_columns(&row(&table, named)))
    };
    let target = Held(vec![
        held(&format!("product_price_id=SEED {}", OWN.replace("=P ", "=HELD "))),
        // the same price in the source, under the same id
        held(&format!("product_price_id=same {}", OWN.replace("=P ", "=SAME "))),
    ]);
    let (set, mut mapper) = frozen("java-prices", "overlaps", prices::prepare(&target));
    let cases = [
        // the same tier: no minimum is a minimum of zero
        ("a1", "product_id=A thru_date=9", "overlapping-prices"),
        ("a2", "product_id=A min_quantity=0.00 from_date=5", "overlapping-prices"),
        ("a3", "product_id=A min_quantity=10 from_date=5", "written"),
        ("a4", "product_id=A thru_date=1 from_date=0", "written"),
        // two narrowings each, of which one price names a store and the other a customer
        ("b1", "product_id=B product_store_id=WEB", "overlapping-prices"),
        ("b2", "product_id=B customer_party_id=C", "overlapping-prices"),
        // a price for one customer is over the general one
        ("c1", "product_id=C", "written"),
        ("c2", "product_id=C customer_party_id=C1", "written"),
        ("c3", "product_id=C customer_party_id=C2", "written"),
        ("h1", "product_id=HELD from_date=4", "overlaps-installed-period"),
        (
            "h2",
            "product_id=HELD price_type_enum_id=PptList from_date=4",
            "written",
        ),
        ("same", "product_id=SAME", "written"),
    ];
    let prices = cases.map(|(id, named, _)| (id, named));
    let mut frozen = source(&set, &prices, &[], &[]);
    let file = File::new();
    let mut j = file.open(&set, "resumed", true);
    let mut sink = Sink::default();
    assert!(run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 1, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "resumed", false);
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    for (id, _, expected) in cases {
        assert_eq!(reason(&j, "product_price", &[id]), expected, "{id}");
    }
    assert!(
        !sink.rows.contains_key(&encode(&[Value::string("same")]).unwrap()),
        "the target holds it"
    );
    drop(j);
    let mut j = file.open(&set, "clean", false);
    let mut clean = Sink::default();
    run(&set, &mut frozen, &mut j, &mut mapper, &mut clean, 20, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, sink.rows);
}

#[test]
fn a_registered_price_rule_is_the_installed_one_or_held_with_its_parameters() {
    const RULE: &str = "mantle.product.ProductPriceModify";
    // the target's number is an integer and the source's a decimal
    let rule = |id: &str, service: &str| {
        let values = [
            ("priceModifyId", Value::string(id)),
            ("serviceRegisterId", Value::string(service)),
            ("sequenceNum", Value::I64(5)),
        ];
        (
            RULE,
            values
                .map(|(name, value)| (name.to_string(), value))
                .into_iter()
                .collect(),
        )
    };
    let target = Held(vec![rule("Same", "S"), rule("Other", "T")]);
    let (set, mut mapper) = frozen("java-prices", "registry", prices::prepare(&target));
    let rules = ["New", "Other", "Same"].map(|id| format!("price_modify_id={id} service_register_id=S sequence_num=5"));
    let parameters =
        ["New", "Other", "Same"].map(|id| format!("price_modify_id={id} parameter_name=p parameter_value=1"));
    let mut source = source(
        &set,
        &[],
        &rules.each_ref().map(String::as_str),
        &parameters.each_ref().map(String::as_str),
    );
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(reason(&j, "product_price_modify", &["Other"]), "installed-row-differs");
    assert!(reason(&j, "product_price_modify_parameter", &["Other", "p"]).contains("product_price_modify"));
    assert_eq!(reason(&j, "product_price_modify_parameter", &["Same", "p"]), "written");
    // the new rule with its parameter, and the parameter of the installed one
    assert_eq!(sink.rows.len(), 3);
}
