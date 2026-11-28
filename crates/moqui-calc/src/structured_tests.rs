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
use crate::fill::{CellData, SheetRows};

const ODD: &str = "odd [1] #@'s";

/// A Summary sheet beside an Orders data sheet of five rows, whose columns include an odd name, a name twice and an
/// empty one, and an empty data sheet "Open Orders".
fn workbook() -> Model<'static> {
    let columns = ["region", "amount", ODD, "dup", "dup", ""];
    let orders = SheetRows {
        name: "Orders".to_string(),
        columns: columns.iter().map(|name| (*name).to_string()).collect(),
        rows: (1..=5)
            .map(|row| {
                (0..columns.len())
                    .map(|_| CellData::Number(f64::from(row) * 10.0))
                    .collect()
            })
            .collect(),
        truncated: false,
    };
    let open = SheetRows {
        name: "Open Orders".to_string(),
        columns: vec!["region".to_string(), "amount".to_string()],
        rows: Vec::new(),
        truncated: false,
    };
    fill::fill(fill::new_model("Summary").unwrap(), &[orders, open]).unwrap()
}

fn tables(model: &Model<'_>) -> Vec<DataTable> {
    data_tables(model, ["Orders", "Open Orders"])
}

/// What the engine reads back of `formula` typed into a Summary cell.
fn typed(model: &mut Model<'_>, formula: &str) -> String {
    model.set_user_input(0, 1, 1, formula.to_string()).unwrap();
    model.get_localized_cell_content(0, 1, 1).unwrap()
}

#[test]
fn a_data_sheets_table_is_its_columns_and_rows_with_names_that_may_be_referenced() {
    let model = workbook();
    let tables = tables(&model);
    assert_eq!(tables.len(), 2);
    assert_eq!(tables[0].name, "Orders");
    assert_eq!((tables[0].first_column, tables[0].last_column), (1, 6));
    assert_eq!((tables[0].header_row, tables[0].last_row), (1, 6));
    assert_eq!(
        tables[0].columns,
        [
            Some("region".to_string()),
            Some("amount".to_string()),
            Some(ODD.to_string()),
            None,
            None,
            None
        ]
    );
    // the stub rows of an empty data sheet
    assert_eq!(tables[1].name, "Open_Orders");
    assert_eq!((tables[1].header_row, tables[1].last_row), (1, 3));
}

/// Each reference the engine turns into a range is named again, and the engine reads the name back to the same range.
#[test]
fn a_range_of_a_tables_data_or_all_its_rows_is_named_by_the_table_and_reads_back_the_same() {
    let mut model = workbook();
    let tables = tables(&model);
    for reference in [
        "Orders[amount]",
        "Orders[[region]:[amount]]",
        "Orders[[#All],[amount]]",
        "Orders[[#All],[region]:[amount]]",
        "Orders[odd '[1'] '#'@''s]",
        "Orders[[amount]:[odd '[1'] '#'@''s]]",
        "Open_Orders[amount]",
    ] {
        let fixed = typed(&mut model, &format!("=SUM({reference})"));
        assert!(!fixed.contains('['), "the engine keeps {fixed} as a range");
        let named = table_references(&tables, "Summary", &fixed);
        assert_eq!(named, format!("=SUM({reference})"), "{fixed}");
        assert_eq!(typed(&mut model, &named), fixed, "{named} reads back as {fixed}");
    }
    assert_eq!(
        typed(&mut model, "=SUM(Open_Orders[amount])"),
        "=SUM('Open Orders'!$B$2:$B$3)"
    );
}

#[test]
fn ranges_typed_over_a_table_are_named_whatever_their_dollars_order_and_case() {
    let model = workbook();
    let tables = tables(&model);
    let named = |formula: &str| table_references(&tables, "Summary", formula).into_owned();
    assert_eq!(named("=SUM(Orders!B2:B6)"), "=SUM(Orders[amount])");
    assert_eq!(named("=SUM(orders!$B6:B$2)"), "=SUM(Orders[amount])");
    assert_eq!(named("=SUM(Orders!B6:A2)"), "=SUM(Orders[[region]:[amount]])");
    // the spaces around a reference are kept
    assert_eq!(named("=SUM( Orders!B2:B6 ) + 1"), "=SUM( Orders[amount] ) + 1");
    assert_eq!(
        named("=SUMIF(Orders!A2:A6,\"x\",Orders!B2:B6)"),
        "=SUMIF(Orders[region],\"x\",Orders[amount])"
    );
    // a range with no sheet name is on the formula's own sheet
    assert_eq!(
        table_references(&tables, "Orders", "=SUM(B2:B6)"),
        "=SUM(Orders[amount])"
    );
    assert_eq!(table_references(&tables, "Summary", "=SUM(B2:B6)"), "=SUM(B2:B6)");
}

#[test]
fn what_a_table_reference_does_not_name_exactly_is_left() {
    let model = workbook();
    let tables = tables(&model);
    for formula in [
        // a single cell, part of the rows, whole columns and rows, more than the table
        "=Orders!B2",
        "=SUM(Orders!B2:B5)",
        "=SUM(Orders!B3:B6)",
        "=SUM(Orders!B1:B5)",
        "=SUM(Orders!B:B)",
        "=SUM(Orders!2:6)",
        "=SUM(Orders!A2:G6)",
        // a column named twice, or with no name, which the engine would take another of
        "=SUM(Orders!D2:D6)",
        "=SUM(Orders!C2:D6)",
        "=SUM(Orders!F2:F6)",
        // a range in a text, another sheet's range, a text that is not a formula
        "=\"Orders!B2:B6\"",
        "=SUM(Summary!B2:B6)",
        "Orders!B2:B6",
        // and a formula the lexer refuses
        "=SUM(Orders!B2:B6)+\"open",
    ] {
        let named = table_references(&tables, "Summary", formula);
        assert_eq!(named, formula, "{formula} is left");
        assert!(matches!(named, Cow::Borrowed(_)));
    }
    assert_eq!(
        table_references(&[], "Summary", "=SUM(Orders!B2:B6)"),
        "=SUM(Orders!B2:B6)"
    );
}
