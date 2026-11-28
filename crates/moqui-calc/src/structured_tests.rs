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
    model.evaluate();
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
fn absolute_ranges_over_a_table_are_named_whatever_their_order_and_case() {
    let model = workbook();
    let tables = tables(&model);
    let named = |formula: &str| table_references(&tables, "Summary", formula).into_owned();
    assert_eq!(named("=SUM(Orders!$B$2:$B$6)"), "=SUM(Orders[amount])");
    assert_eq!(named("=SUM(orders!$B$6:$B$2)"), "=SUM(Orders[amount])");
    assert_eq!(named("=SUM(Orders!$B$6:$A$2)"), "=SUM(Orders[[region]:[amount]])");
    // the spaces around a reference are kept, and text of several bytes a character before it
    assert_eq!(named("=SUM( Orders!$B$2:$B$6 ) + 1"), "=SUM( Orders[amount] ) + 1");
    assert_eq!(
        named("=\"Ärger € 🙂\"&SUM(Orders!$B$2:$B$6)&\"ü\""),
        "=\"Ärger € 🙂\"&SUM(Orders[amount])&\"ü\""
    );
    assert_eq!(
        named("=SUMIF(Orders!$A$2:$A$6,\"x\",Orders!$B$2:$B$6)"),
        "=SUMIF(Orders[region],\"x\",Orders[amount])"
    );
    // a range with no sheet name is on the formula's own sheet
    assert_eq!(
        table_references(&tables, "Orders", "=SUM($B$2:$B$6)"),
        "=SUM(Orders[amount])"
    );
    assert_eq!(
        table_references(&tables, "Summary", "=SUM($B$2:$B$6)"),
        "=SUM($B$2:$B$6)"
    );
}

#[test]
fn what_a_table_reference_does_not_name_exactly_is_left() {
    let model = workbook();
    let tables = tables(&model);
    for formula in [
        // relative or mixed ends, which the author typed and a fill across moves
        "=SUM(Orders!B2:B6)",
        "=SUM(Orders!$B2:$B6)",
        "=SUM(Orders!B$2:B$6)",
        "=SUM(Orders!$B$2:B6)",
        // a single cell, part of the rows, whole columns and rows, more than the table
        "=Orders!$B$2",
        "=SUM(Orders!$B$2:$B$5)",
        "=SUM(Orders!$B$3:$B$6)",
        "=SUM(Orders!$B$1:$B$5)",
        "=SUM(Orders!$B:$B)",
        "=SUM(Orders!$2:$6)",
        "=SUM(Orders!$A$2:$G$6)",
        // a column named twice, or with no name, which the engine would take another of
        "=SUM(Orders!$D$2:$D$6)",
        "=SUM(Orders!$C$2:$D$6)",
        "=SUM(Orders!$F$2:$F$6)",
        // a range in a text, another sheet's range, a text that is not a formula
        "=\"Orders!$B$2:$B$6\"",
        "=SUM(Summary!$B$2:$B$6)",
        "Orders!$B$2:$B$6",
        // and a formula the lexer refuses
        "=SUM(Orders!$B$2:$B$6)+\"open",
    ] {
        let named = table_references(&tables, "Summary", formula);
        assert_eq!(named, formula, "{formula} is left");
        assert!(matches!(named, Cow::Borrowed(_)));
    }
    assert_eq!(
        table_references(&[], "Summary", "=SUM(Orders!$B$2:$B$6)"),
        "=SUM(Orders!$B$2:$B$6)"
    );
    // a table the lexer would read as a cell is never written: the range stays cells, which work
    let cell_named = DataTable {
        name: "Q1".to_string(),
        ..tables[0].clone()
    };
    assert_eq!(
        table_references(&[cell_named], "Summary", "=SUM(Orders!$B$2:$B$6)"),
        "=SUM(Orders!$B$2:$B$6)"
    );
}

/// A data sheet whose name is a cell's (`Q1`, `FY2026`, `R1C1`), a boolean, or starts with a letter other than A to Z
/// gives a table name the engine reads as a table's, `_` before it: a formula typed with it works, a range over it
/// reads back as it, and the layout gives the views the name.
#[test]
fn a_data_sheet_named_like_a_cell_or_a_boolean_has_a_table_name_formulas_read() {
    let names = ["Q1", "FY2026", "TRUE", "false", "R1C1", "Ärger", "2026", "Orders"];
    let sheets: Vec<SheetRows> = names
        .iter()
        .map(|name| SheetRows {
            name: (*name).to_string(),
            columns: vec!["region".to_string(), "amount".to_string()],
            rows: (1..=3)
                .map(|row| vec![CellData::Text(format!("r{row}")), CellData::Number(f64::from(row))])
                .collect(),
            truncated: false,
        })
        .collect();
    let mut model = fill::fill(fill::new_model("Summary").unwrap(), &sheets).unwrap();
    let tables = data_tables(&model, names);
    assert_eq!(tables.len(), names.len());
    let layout = fill::layout(
        &model,
        &names.iter().map(|name| ((*name).to_string(), 3)).collect::<Vec<_>>(),
    );
    for name in names {
        let table = fill::table_name(name);
        assert!(fill::names_a_table(&table), "{table}");
        assert_eq!(table.starts_with('_'), name != "Orders", "{name} gives {table}");
        let typed_text = format!("=SUM({table}[amount])");
        let fixed = typed(&mut model, &typed_text);
        assert!(!fixed.contains('['), "{typed_text} is read as {fixed}");
        assert_eq!(
            model.get_formatted_cell_value(0, 1, 1).unwrap(),
            "6",
            "{typed_text} sums the sheet"
        );
        assert_eq!(table_references(&tables, "Summary", &fixed), typed_text);
        let sheet = layout
            .as_array()
            .unwrap()
            .iter()
            .find(|sheet| sheet["name"] == name)
            .unwrap();
        assert_eq!(sheet["table"], table.as_str());
    }
    assert_eq!(fill::table_name("Q1"), "_Q1");
    assert_eq!(fill::table_name("q1"), "_q1", "a cell's name in any case");
    assert_eq!(fill::table_name("Ärger"), "_Ärger");
    assert_eq!(fill::table_name("Open orders"), "Open_orders");
    assert!(
        fill::layout(&model, &[])[0]["table"].is_null(),
        "a sheet that is not a data sheet has none"
    );
}

/// Two data sheets whose names give one table name (`a b` and `a_b`, `Q1` and `_Q1`) each have a table of their own:
/// the later one's with `_2` after it, in the document's order, the same through the stored form and a fill again.
#[test]
fn data_sheets_whose_names_give_one_table_name_each_have_their_own() {
    let names = ["a b", "a_b", "Q1", "_Q1"];
    let sheets: Vec<SheetRows> = names
        .iter()
        .enumerate()
        .map(|(at, name)| SheetRows {
            name: (*name).to_string(),
            columns: vec!["region".to_string(), "amount".to_string()],
            rows: (1..=3)
                .map(|row| {
                    vec![
                        CellData::Text(format!("r{row}")),
                        CellData::Number(f64::from(row) * 10f64.powi(i32::try_from(at).unwrap())),
                    ]
                })
                .collect(),
            truncated: false,
        })
        .collect();
    assert_eq!(fill::table_names(&names), ["a_b", "a_b_2", "_Q1", "_Q1_2"]);
    let mut model = fill::fill(fill::new_model("Summary").unwrap(), &sheets).unwrap();
    assert_eq!(model.workbook.tables.len(), 4);
    let tables = data_tables(&model, names);
    assert_eq!(
        tables
            .iter()
            .map(|table| (table.name.as_str(), table.sheet.as_str()))
            .collect::<Vec<_>>(),
        [("a_b", "a b"), ("a_b_2", "a_b"), ("_Q1", "Q1"), ("_Q1_2", "_Q1")]
    );
    for (table, sum) in [("a_b", "6"), ("a_b_2", "60"), ("_Q1", "600"), ("_Q1_2", "6000")] {
        let fixed = typed(&mut model, &format!("=SUM({table}[amount])"));
        assert_eq!(model.get_formatted_cell_value(0, 1, 1).unwrap(), sum, "{table}");
        assert_eq!(
            table_references(&tables, "Summary", &fixed),
            format!("=SUM({table}[amount])")
        );
    }
    let data: Vec<(String, usize)> = names.iter().map(|name| ((*name).to_string(), 3)).collect();
    let layout = fill::layout(&model, &data);
    let table_of = |sheet: &str| {
        layout
            .as_array()
            .unwrap()
            .iter()
            .find(|found| found["name"] == sheet)
            .unwrap()["table"]
            .clone()
    };
    assert_eq!(table_of("a_b"), "a_b_2");
    assert_eq!(table_of("_Q1"), "_Q1_2");
    // the stored form keeps each table, and a fill again finds them by the same names
    let stored = fill::stored_form(&model.to_bytes(), &data).unwrap();
    let again = fill::fill(fill::open_stored(&stored).unwrap(), &sheets).unwrap();
    assert_eq!(again.workbook.tables.len(), 4);
    assert_eq!(data_tables(&again, names).len(), 4);
}
