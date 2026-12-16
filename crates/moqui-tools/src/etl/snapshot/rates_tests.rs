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

const ENTITY: &str = "moqui.basic.UomConversion";

fn decimal(text: &str) -> Value {
    Value::Decimal(text.parse().unwrap())
}

/// A Java conversion with its factor as the double Java kept.
fn conversion(table: &Table, id: &str, from: &str, to: &str, factor: Value) -> ValueMap {
    let mut row = named(table, &format!("uom_conversion_id={id} uom_id={from} to_uom_id={to}"));
    row.insert("conversion_factor".into(), factor);
    row
}

#[test]
fn a_rate_is_the_doubles_shortest_decimal_at_twelve_places_rounded_half_up() {
    assert_eq!(rates::rate(&Value::F64(1.1)), Some(decimal("1.1")));
    // 1/60 as a double prints 0.016666666666666666: kept at 12 places, half up
    assert_eq!(rates::rate(&Value::F64(1.0 / 60.0)), Some(decimal("0.016666666667")));
    assert_eq!(
        rates::rate(&Value::F64(0.000_723_456_789_5)),
        Some(decimal("0.00072345679"))
    );
    assert_eq!(
        rates::rate(&Value::F64(2_655_223.737_48)),
        Some(decimal("2655223.73748"))
    );
    assert_eq!(rates::rate(&Value::Null), Some(Value::Null));
    // lost at 12 places, out of range, or not a number
    assert_eq!(rates::rate(&Value::F64(4e-13)), None);
    assert_eq!(rates::rate(&Value::F64(1e17)), None);
    assert_eq!(rates::rate(&Value::F64(f64::NAN)), None);
    assert_eq!(rates::rate(&Value::F64(0.0)), Some(decimal("0")));
}

#[test]
fn rates_keep_their_java_id_take_an_installed_seed_and_refuse_one_that_differs() {
    let held = |id: &str, factor: &str| {
        let mut row = ValueMap::default();
        for (name, value) in [("uomConversionId", id), ("uomId", "LEN_ft"), ("toUomId", "LEN_in")] {
            row.insert(name.into(), Value::string(value));
        }
        row.insert("conversionFactor".into(), decimal(factor));
        (ENTITY, row)
    };
    let target = Held(vec![held("LEN_ft_in", "12"), held("LEN_ft_in_2", "12")]);
    let (set, mut mapper) = frozen("java-rates", "rates", rates::prepare(&target));
    let table = set.mappings[0].table.clone();
    let rows = vec![
        conversion(&table, "FX_CHF_USD", "CHF", "USD", Value::F64(1.123_456_789_012_5)),
        conversion(&table, "FX_TINY", "KRW", "USD", Value::F64(4e-13)),
        conversion(&table, "LEN_ft_in", "LEN_ft", "LEN_in", Value::F64(12.0)),
        conversion(&table, "LEN_ft_in_2", "LEN_ft", "LEN_in", Value::F64(12.5)),
    ];
    let mut source = MemorySource::new(vec![(table, rows)]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(reason(&j, TABLE_NAME, &["LEN_ft_in"]), "written");
    assert_eq!(reason(&j, TABLE_NAME, &["LEN_ft_in_2"]), "installed-rate-differs");
    assert_eq!(reason(&j, TABLE_NAME, &["FX_TINY"]), "invalid-rate");
    assert_eq!(sink.rows.len(), 1);
    let row = &sink.rows[&encode(&[Value::string("FX_CHF_USD")]).unwrap()];
    assert_eq!(row["uomConversionId"], Value::string("FX_CHF_USD"));
    assert_eq!(row["conversionFactor"], decimal("1.123456789013"));
    assert_eq!(row["toUomId"], Value::string("USD"));
}

const TABLE_NAME: &str = "uom_conversion";
