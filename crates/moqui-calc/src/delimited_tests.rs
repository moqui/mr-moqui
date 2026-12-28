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
use crate::book::workbook_model;

fn open(name: &str, text: impl AsRef<[u8]>) -> Model<'static> {
    model(text.as_ref(), name).unwrap()
}

/// The cells of the first sheet as shown, by row.
fn shown(model: &Model<'_>, rows: i32, columns: i32) -> Vec<Vec<String>> {
    let cell = |row, column| model.get_formatted_cell_value(0, row, column).unwrap();
    (1..=rows)
        .map(|row| (1..=columns).map(|column| cell(row, column)).collect())
        .collect()
}

/// Whether a formula takes the cell as a number.
fn is_number(model: &mut Model<'static>, cell: &str) -> bool {
    model.set_user_input(0, 1, 30, format!("=ISNUMBER({cell})")).unwrap();
    model.evaluate();
    model.get_formatted_cell_value(0, 1, 30).unwrap() == "TRUE"
}

fn refusal(name: &str, bytes: &[u8]) -> String {
    workbook_model(bytes, name).err().expect("refused").to_string()
}

#[test]
fn the_delimiter_is_named_by_the_file_or_the_one_its_records_agree_on() {
    let table = vec![vec!["a", "b"], vec!["1", "2"]];
    for (name, text) in [
        ("a.csv", "a,b\n1,2\n"),
        ("a.CSV", "a;b\r\n1;2"),
        ("a.csv", "a\tb\n1\t2"),
        ("a.csv", "a|b\n1|2"),
        ("a.csv", "sep=;\r\na;b\r\n1;2"),
        ("a.csv", "SEP=#\na#b\n1#2"),
        ("a.tsv", "a\tb\n1\t2"),
    ] {
        assert_eq!(shown(&open(name, text), 2, 2), table, "{name} {text:?}");
    }
    // a decimal comma in each record is no delimiter where the header has none
    assert_eq!(shown(&open("a.csv", "item;cost\nx;1,5\ny;2,5"), 2, 2)[1], ["x", "1,5"]);
    // a comma on a tie, and in a TSV a comma is text
    assert_eq!(shown(&open("a.csv", "a,b;c\nd,e;f"), 1, 2)[0], ["a", "b;c"]);
    assert_eq!(shown(&open("a.tab", "a,b\tc"), 1, 2)[0], ["a,b", "c"]);
}

#[test]
fn a_file_is_read_in_its_character_set() {
    let utf16: Vec<u8> = "\u{feff}naïve;€\r\n1;2"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let utf16be: Vec<u8> = "\u{feff}naïve;€\r\n1;2"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    for bytes in [
        "\u{feff}naïve;€\r\n1;2".as_bytes(),
        "naïve;€".as_bytes(),
        b"na\xefve;\x80",
        &utf16,
        &utf16be,
    ] {
        assert_eq!(shown(&open("a.csv", bytes), 1, 2)[0], ["naïve", "€"]);
    }
}

/// Nothing of the text is lost to a number's shape: only a plain number is one, shown with the digits the file has.
#[test]
fn only_a_plain_number_is_a_number_and_shows_as_the_file_has_it() {
    let numbers = [
        "0",
        "7",
        "-12.50",
        "1.50",
        "0.05",
        "123456789012",
        "123456789012345",
        "0.10000000000000",
    ];
    let texts = [
        "1,234",
        "12%",
        "2026-12-28",
        "TRUE",
        "=1+1",
        "+5",
        "-",
        ".5",
        "5.",
        "1e5",
        " 7",
        "-0.00",
        "$5",
        "١",
    ];
    for (text, number) in numbers
        .iter()
        .map(|text| (*text, true))
        .chain(texts.iter().map(|text| (*text, false)))
    {
        let mut model = open("a.tsv", format!("amount\n{text}"));
        assert_eq!(model.get_formatted_cell_value(0, 2, 1).unwrap(), text);
        assert!(model.get_cell_formula(0, 2, 1).unwrap().is_none(), "{text}");
        assert_eq!(is_number(&mut model, "A2"), number, "{text}");
    }
}

#[test]
fn a_column_with_a_leading_zero_or_a_long_id_is_text_and_the_others_are_not() {
    let mut model = open(
        "a.csv",
        "zip,card,qty\n12345,1234567890123456,1\n00501,42,2\n90210,43,3",
    );
    assert_eq!(shown(&model, 3, 3)[2], ["00501", "42", "2"]);
    assert_eq!(model.get_formatted_cell_value(0, 2, 2).unwrap(), "1234567890123456");
    for (cell, number) in [("A2", false), ("A4", false), ("B3", false), ("C2", true)] {
        assert_eq!(is_number(&mut model, cell), number, "{cell}");
    }
}

/// An amount written with all the digits of its computation is a number among the others of its column, shown in the
/// general format, as in Excel; as a text it would be left out of a sum without a word.
#[test]
fn a_decimal_longer_than_a_number_keeps_is_a_number_and_so_is_its_column() {
    let mut model = open("a.csv", "item,cost\na,0.30000000000000004\nb,2.5\nc,4");
    model.set_user_input(0, 5, 2, "=SUM(B2:B4)".to_string()).unwrap();
    model.evaluate();
    assert_eq!(model.get_formatted_cell_value(0, 5, 2).unwrap(), "6.8");
    for (text, shows) in [
        ("0.30000000000000004", "0.3"),
        ("-1234.5678901234567", "-1234.567890123"),
        ("2.50000000000000000000", "2.5"),
        ("123456789012345.67", "123456789012346"),
        ("0.00012345678901234", "0.00012345678901234"),
    ] {
        let mut model = open("a.tsv", format!("amount\n{text}"));
        assert_eq!(model.get_formatted_cell_value(0, 2, 1).unwrap(), shows, "{text}");
        assert!(is_number(&mut model, "A2"), "{text}");
    }
    // with a leading zero, or more digits before the point than a number keeps, it is an id with a point in it
    for text in ["007.5", "1234567890123456.5"] {
        let mut model = open("a.tsv", format!("id\n{text}\n1"));
        assert_eq!(model.get_formatted_cell_value(0, 2, 1).unwrap(), text);
        assert!(!is_number(&mut model, "A3"), "{text}");
    }
}

#[test]
fn quoted_fields_blank_lines_and_uneven_records_keep_their_places() {
    for end in ["\n", "\r\n", "\r"] {
        let text = ["", "a,\"b \"\"c\"\"\"", "", "", "\"two\nlines, one cell\",,x", "y", ""].join(end);
        let model = open("My [orders].csv", &text);
        let rows = shown(&model, 6, 3);
        assert_eq!(rows[1], ["a", "b \"c\"", ""], "{end:?}");
        assert_eq!(rows[4], ["two\nlines, one cell", "", "x"], "{end:?}");
        assert_eq!(rows[5], ["y", "", ""], "{end:?}");
        assert_eq!(model.workbook.get_worksheet_names(), ["My _orders_"]);
    }
    // nothing in it is an empty sheet, and the engine's own first name is a file's too
    assert_eq!(open("Sheet1.csv", "").workbook.get_worksheet_names(), ["Sheet1"]);
}

/// Refused, and never cut: past what a sheet or a cell holds, and what is no text. A zip or an Excel 97 file named
/// `.csv` goes to the workbook readers, which know it.
#[test]
fn a_file_past_a_limit_or_that_is_no_text_is_refused() {
    let wide = format!("{}x", ",".repeat(MAX_COLUMNS));
    assert!(refusal("a.csv", wide.as_bytes()).contains("16,384 columns"));
    assert!(
        workbook_model(&wide.as_bytes()[1..], "a.csv").is_ok(),
        "the last column of a sheet"
    );
    let long = format!("a\n{}", "é".repeat(MAX_CELL_CHARS));
    assert!(
        workbook_model(long.as_bytes(), "a.csv").is_ok(),
        "the longest text of a cell"
    );
    assert!(refusal("a.csv", format!("{long}é").as_bytes()).starts_with("Row 2 has a cell"));
    // blank lines at the end are no rows
    let tall = "\n".repeat(MAX_ROWS);
    assert!(workbook_model(format!("a{tall}").as_bytes(), "a.csv").is_ok());
    assert!(refusal("a.csv", format!("a{tall}b").as_bytes()).contains("1,048,576 rows"));
    let cells = usize::try_from(MAX_SHEET_CELLS).unwrap();
    let many = format!("{}1\n", "1,".repeat(9_999)).repeat(cells / 10_000 + 1);
    assert!(refusal("a.csv", many.as_bytes()).contains("2,000,000 cells"));

    assert!(refusal("a.csv", b"a,b\0c").contains("not text"));
    assert!(
        refusal("a.csv", b"PK\x03\x04junk").contains("read"),
        "not opened as text"
    );
    assert!(refusal("a.csv", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1").contains("xlsx or ods"));
    assert!(is_delimited("keys.csv", b"PK,name"), "a header is no zip");
    assert!(!is_delimited("a.txt", b"a,b") && !is_delimited("csv", b"a,b"));
}

/// A CSV opens where a workbook does, and is read whole.
#[test]
fn a_csv_opens_as_a_workbook_that_loses_nothing() {
    let opened = workbook_model(b"a,b\n1,2", "costs.csv").unwrap();
    assert!(!opened.as_values && opened.lost.is_empty() && opened.left_out.is_empty());
    assert_eq!(opened.model.workbook.get_worksheet_names(), ["costs"]);
}
