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

use std::io::Write;

use super::*;
use crate::fill;

/// An xlsx as a minimal writer makes one: a workbook and a sheet, no styles part, which the engine's reader refuses.
fn minimal_xlsx() -> Vec<u8> {
    xlsx_without_styles(&[(
        "Costs",
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>item</t></is></c><c r="B1" t="inlineStr"><is><t>cost</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Truck</t></is></c><c r="B2"><v>120.5</v></c></row>"#,
    )])
}

/// An xlsx of `sheets` (each a name and its `sheetData` rows) with no styles part, which the engine's reader refuses.
fn xlsx_without_styles(sheets: &[(&str, &str)]) -> Vec<u8> {
    let numbered = || sheets.iter().enumerate().map(|(index, sheet)| (index + 1, sheet));
    let overrides: String = numbered()
        .map(|(number, _)| format!(r#"<Override PartName="/xl/worksheets/sheet{number}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#))
        .collect();
    let listed: String = numbered()
        .map(|(number, (name, _))| format!(r#"<sheet name="{name}" sheetId="{number}" r:id="rId{number}"/>"#))
        .collect();
    let relations: String = numbered()
        .map(|(number, _)| format!(r#"<Relationship Id="rId{number}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{number}.xml"/>"#))
        .collect();
    let mut parts: Vec<(String, String)> = vec![
        (
            "[Content_Types].xml".to_string(),
            format!(r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{overrides}</Types>"#),
        ),
        (
            "_rels/.rels".to_string(),
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_string(),
        ),
        (
            "xl/workbook.xml".to_string(),
            format!(r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{listed}</sheets></workbook>"#),
        ),
        (
            "xl/_rels/workbook.xml.rels".to_string(),
            format!(r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relations}</Relationships>"#),
        ),
    ];
    for (number, (_, rows)) in numbered() {
        parts.push((
            format!("xl/worksheets/sheet{number}.xml"),
            format!(r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#),
        ));
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A sheet whose first used cell is not A1 opens with each value in its own cell: calamine's range starts at the first
/// used row and column, and the fallback places the values from there (plans/archive/IronCalc-DB2.md CG1.5).
#[test]
fn a_sheet_the_engine_refuses_keeps_its_cells_where_they_are_when_it_starts_past_a1() {
    let bytes = xlsx_without_styles(&[
        (
            "Costs",
            r#"<row r="3"><c r="C3" t="inlineStr"><is><t>item</t></is></c><c r="D3" t="inlineStr"><is><t>cost</t></is></c></row><row r="4"><c r="C4" t="inlineStr"><is><t>Truck</t></is></c><c r="E4"><v>120.5</v></c></row>"#,
        ),
        (
            "Notes",
            r#"<row r="2"><c r="B2" t="inlineStr"><is><t>first</t></is></c></row><row r="5"><c r="D5"><v>7</v></c></row>"#,
        ),
    ]);
    assert!(
        workbook::open_xlsx(&bytes, "offset").is_err(),
        "the fallback is what reads it"
    );
    let Opened { model, left_out, .. } = workbook_model(&bytes, "offset").unwrap();
    assert!(left_out.is_empty());
    assert_eq!(model.workbook.get_worksheet_names(), ["Costs", "Notes"]);
    let value = |sheet, row, column| model.get_formatted_cell_value(sheet, row, column).unwrap();
    assert_eq!(value(0, 3, 3), "item");
    assert_eq!(value(0, 3, 4), "cost");
    assert_eq!(value(0, 4, 3), "Truck");
    assert_eq!(value(0, 4, 4), "", "an empty cell between stays empty");
    assert_eq!(value(0, 4, 5), "120.5");
    assert_eq!(value(0, 3, 1), "", "nothing moved left to column A");
    assert_eq!(value(1, 2, 2), "first");
    assert_eq!(value(1, 5, 4), "7");
    assert_eq!(value(1, 2, 1), "");
}

/// One sheet that cannot be read (here one whose used area is past the cell cap: a cell at A1 and one at Z500000) is
/// left out and named, and the other sheets open; a workbook whose every sheet is refused is refused, with the reason.
#[test]
fn a_sheet_that_cannot_be_read_is_left_out_and_named_and_the_rest_open() {
    let item = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>item</t></is></c></row>"#;
    let too_large = r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="500000"><c r="Z500000"><v>2</v></c></row>"#;
    let bytes = xlsx_without_styles(&[("Costs", item), ("Huge", too_large), ("Notes", item)]);
    let Opened { model, left_out, .. } = workbook_model(&bytes, "partly").unwrap();
    assert_eq!(left_out, ["Huge"]);
    assert_eq!(model.workbook.get_worksheet_names(), ["Costs", "Notes"]);
    assert_eq!(model.get_formatted_cell_value(1, 1, 1).unwrap(), "item");

    let Err(refused) = workbook_model(&xlsx_without_styles(&[("Huge", too_large)]), "none") else {
        panic!("a workbook with no readable sheet opens");
    };
    assert!(refused.message().contains("Huge"), "{}", refused.message());
}

#[test]
fn a_workbook_the_engine_refuses_opens_as_values_and_one_it_takes_keeps_its_formulas() {
    let bytes = minimal_xlsx();
    assert!(
        workbook::open_xlsx(&bytes, "minimal").is_err(),
        "the engine's reader needs a styles part"
    );
    let opened = workbook_model(&bytes, "minimal").unwrap();
    assert!(opened.as_values, "no style of it was read");
    let model = opened.model;
    assert_eq!(model.workbook.get_worksheet_names(), ["Costs"]);
    assert_eq!(model.get_formatted_cell_value(0, 1, 1).unwrap(), "item");
    assert_eq!(model.get_formatted_cell_value(0, 2, 1).unwrap(), "Truck");
    assert_eq!(model.get_formatted_cell_value(0, 2, 2).unwrap(), "120.5");

    // a workbook the engine writes is one it reads, with the formula
    let mut made = fill::new_model("Sheet1").unwrap();
    made.set_user_input(0, 1, 1, "2".to_string()).unwrap();
    made.set_user_input(0, 2, 1, "=A1*21".to_string()).unwrap();
    made.evaluate();
    let opened = workbook_model(&workbook::model_xlsx(&made).unwrap(), "made").unwrap();
    assert!(
        !opened.as_values && opened.lost.is_empty(),
        "read whole: {:?}",
        opened.lost
    );
    let model = opened.model;
    assert_eq!(model.get_cell_formula(0, 2, 1).unwrap().as_deref(), Some("=A1*21"));
    assert!(workbook_model(b"not a workbook", "bad").is_err());
}

/// What a file has that the workbook opened from it does not is told by its parts, each kind once, and by the engine's
/// notes on its drawings: a workbook saved over the file would be without them.
#[test]
fn an_opened_file_tells_what_it_has_that_the_workbook_does_not() {
    let mut made = fill::new_model("Sheet1").unwrap();
    made.set_user_input(0, 1, 1, "2".to_string()).unwrap();
    let plain = workbook::model_xlsx(&made).unwrap();
    // the workbook with more parts beside its own, the sheet's drawing among them
    let with = |parts: &[(&str, &str)]| {
        let mut zip = zip::ZipWriter::new_append(std::io::Cursor::new(plain.clone())).unwrap();
        for (name, text) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    };
    let more = with(&[
        ("xl/vbaProject.bin", "macro"),
        ("xl/pivotTables/pivotTable1.xml", "<a/>"),
        ("xl/pivotCache/pivotCacheDefinition1.xml", "<a/>"),
        ("xl/comments1.xml", "<comments/>"),
        ("xl/threadedComments/threadedComment1.xml", "<a/>"),
        ("xl/tables/table1.xml", "<a/>"),
        ("xl/externalLinks/externalLink1.xml", "<a/>"),
        ("xl/ctrlProps/ctrlProp1.xml", "<a/>"),
        ("xl/printerSettings/printerSettings1.bin", "x"),
        ("customXml/comments.xml", "<a/>"),
    ]);
    let opened = workbook_model(&more, "more.xlsm").unwrap();
    assert!(!opened.as_values);
    let told = [
        "Macros",
        "Pivot tables",
        "Cell comments",
        "Tables (their cells stay)",
        "Links to other workbooks",
        "Form controls",
    ];
    assert_eq!(opened.lost, told);

    let drawn = with(&[
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#,
        ),
        (
            "xl/drawings/drawing1.xml",
            r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"><xdr:absoluteAnchor/></xdr:wsDr>"#,
        ),
    ]);
    let lost = workbook_model(&drawn, "drawn.xlsx").unwrap().lost;
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert!(
        lost[0].starts_with("Sheet1: ") && lost[0].contains("left out"),
        "{lost:?}"
    );
}

/// The values and the evaluated texts a workbook read as values shows, after its formulas are typed over them.
fn evaluated(bytes: &[u8], name: &str) -> moqui_core::workbook::ironcalc::base::Model<'static> {
    let opened = workbook_model(bytes, name).unwrap();
    assert!(opened.left_out.is_empty(), "{:?}", opened.left_out);
    assert!(opened.as_values, "{name}: no style is read");
    let mut model = opened.model;
    model.evaluate();
    model
}

/// plans/archive/IronCalc-DB2.md CG5.3: an ods (`testdata/formulas.ods`, made from `formulas.fods` by `soffice
/// --headless --convert-to ods`) opens with its formulas, calculated by the engine: over the sheet, from another sheet,
/// with a text; its OpenFormula translated. The same workbook as an xls (`formulas.xls`, `--convert-to xls`) is refused
/// before it is parsed (Big-Reviews1 6.6 review: calamine parses an xls whole, and a few bytes of one can ask it for
/// gigabytes).
#[test]
fn an_ods_opens_with_its_formulas_and_an_xls_is_refused() {
    let refused = workbook_model(include_bytes!("testdata/formulas.xls"), "formulas.xls")
        .err()
        .expect("an xls is refused");
    assert!(refused.to_string().contains("save it as xlsx or ods"), "{refused}");
    {
        let (name, bytes) = ("formulas.ods", &include_bytes!("testdata/formulas.ods")[..]);
        let model = evaluated(bytes, name);
        assert_eq!(model.workbook.get_worksheet_names(), ["Costs", "Totals"], "{name}");
        let value = |sheet, row, column| model.get_formatted_cell_value(sheet, row, column).unwrap();
        let formula = |sheet, row, column| model.get_cell_formula(sheet, row, column).unwrap();
        assert_eq!(value(0, 2, 2), "120.5", "{name}");
        assert!(formula(0, 2, 2).is_none(), "a value is a value: {name}");
        let total = formula(0, 4, 2).unwrap_or_default();
        assert!(
            total.starts_with("=SUM(") && total.contains("B2:") && total.contains("B3)"),
            "{name}: {total}"
        );
        assert_eq!(value(0, 4, 2), "200.5", "{name}");
        assert_eq!(formula(0, 5, 2).as_deref(), Some("=B4*2"), "{name}");
        assert_eq!(value(0, 5, 2), "401", "{name}");
        // another sheet's, translated
        assert_eq!(formula(1, 1, 1).as_deref(), Some("=Costs!B4+1"));
        assert_eq!(value(1, 1, 2), "big");
        assert_eq!(value(1, 1, 1), "201.5", "{name}");
    }
}

/// One record of an xlsb part: its type and size in seven-bit groups, then its body (MS-XLSB 2.1.4).
fn xlsb_record(out: &mut Vec<u8>, kind: u16, body: &[u8]) {
    if kind < 0x80 {
        out.push(u8::try_from(kind).unwrap());
    } else {
        out.push(u8::try_from(kind & 0x7F).unwrap() | 0x80);
        out.push(u8::try_from(kind >> 7).unwrap());
    }
    let mut size = body.len();
    loop {
        let mut byte = u8::try_from(size & 0x7F).unwrap();
        size >>= 7;
        if size > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if size == 0 {
            break;
        }
    }
    out.extend_from_slice(body);
}

fn xlsb_text(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = u32::try_from(units.len()).unwrap().to_le_bytes().to_vec();
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// A minimal xlsb, as LibreOffice cannot write one: one sheet, Costs, with texts and numbers in A1:B3, and in B4 and B5
/// the formulas `SUM($B$2:$B$3)` and `B4*2` as their parsed tokens (PtgArea and PtgFuncVar of SUM; PtgRef, PtgInt and
/// PtgMul), each with the value Excel would have stored, and between them in C4 to CY4 a hundred and one calamine does not
/// decode.
fn minimal_xlsb() -> Vec<u8> {
    let mut workbook = Vec::new();
    let mut sheet = 0_u32.to_le_bytes().to_vec();
    sheet.extend_from_slice(&1_u32.to_le_bytes());
    sheet.extend(xlsb_text("rId1"));
    sheet.extend(xlsb_text("Costs"));
    xlsb_record(&mut workbook, 0x009C, &sheet);
    xlsb_record(&mut workbook, 0x0090, &[]);
    xlsb_record(&mut workbook, 0x0084, &[]);

    let mut data = Vec::new();
    let dimension: Vec<u8> = [0_u32, 4, 0, 1].iter().flat_map(|part| part.to_le_bytes()).collect();
    xlsb_record(&mut data, 0x0094, &dimension);
    xlsb_record(&mut data, 0x0091, &[]);
    let cell = |column: u32| {
        let mut body = column.to_le_bytes().to_vec();
        body.extend_from_slice(&0_u32.to_le_bytes());
        body
    };
    let formula = |body: &mut Vec<u8>, value: f64, tokens: &[u8]| {
        body.extend_from_slice(&value.to_le_bytes());
        body.extend_from_slice(&0_u16.to_le_bytes());
        body.extend_from_slice(&u32::try_from(tokens.len()).unwrap().to_le_bytes());
        body.extend_from_slice(tokens);
        body.extend_from_slice(&0_u32.to_le_bytes());
    };
    let rows: [(&str, Option<f64>); 3] = [("item", None), ("Truck", Some(120.5)), ("Van", Some(80.0))];
    for (row, (text, number)) in (0_u32..).zip(rows) {
        xlsb_record(&mut data, 0x0000, &row.to_le_bytes());
        let mut label = cell(0);
        label.extend(xlsb_text(text));
        xlsb_record(&mut data, 0x0006, &label);
        let mut second = cell(1);
        match number {
            Some(number) => {
                second.extend_from_slice(&number.to_le_bytes());
                xlsb_record(&mut data, 0x0005, &second);
            }
            None => {
                second.extend(xlsb_text("cost"));
                xlsb_record(&mut data, 0x0006, &second);
            }
        }
    }
    // SUM($B$2:$B$3): an area of rows 1 to 2 and column 1 (from 0), and SUM (function 4) of one argument
    let mut sum: Vec<u8> = vec![0x25];
    sum.extend_from_slice(&1_u32.to_le_bytes());
    sum.extend_from_slice(&2_u32.to_le_bytes());
    sum.extend_from_slice(&1_u16.to_le_bytes());
    sum.extend_from_slice(&1_u16.to_le_bytes());
    sum.extend_from_slice(&[0x22, 1, 4, 0]);
    xlsb_record(&mut data, 0x0000, &3_u32.to_le_bytes());
    let mut total = cell(1);
    formula(&mut total, 200.5, &sum);
    xlsb_record(&mut data, 0x0009, &total);
    // in C4 a formula of a token calamine does not decode (PtgMemArea), stored as 55: it keeps its value, and the
    // formulas after it are read
    let mut undecoded = cell(2);
    formula(&mut undecoded, 55.0, &[0x26, 0, 0, 0, 0, 0, 0]);
    xlsb_record(&mut data, 0x0009, &undecoded);
    // and in D4 to CY4 a hundred more of them, as a column filled down with one would be: each keeps its value
    for column in 3..103 {
        let mut more = cell(column);
        formula(&mut more, 66.0, &[0x26, 0, 0, 0, 0, 0, 0]);
        xlsb_record(&mut data, 0x0009, &more);
    }
    // B4*2: a reference to row 3, column 1, relative both ways; the integer 2; times
    let mut twice: Vec<u8> = vec![0x24];
    twice.extend_from_slice(&3_u32.to_le_bytes());
    twice.extend_from_slice(&[1, 0xC0, 0x1E, 2, 0, 0x05]);
    xlsb_record(&mut data, 0x0000, &4_u32.to_le_bytes());
    let mut doubled = cell(1);
    formula(&mut doubled, 401.0, &twice);
    xlsb_record(&mut data, 0x0009, &doubled);
    xlsb_record(&mut data, 0x0092, &[]);

    let relations = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.bin"/></Relationships>"#;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("xl/workbook.bin", workbook),
        ("xl/_rels/workbook.bin.rels", relations.as_bytes().to_vec()),
        ("xl/worksheets/sheet1.bin", data),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// An xlsb opens with its formulas too, calculated by the engine, past one calamine does not decode.
#[test]
fn an_xlsb_opens_with_its_formulas() {
    let model = evaluated(&minimal_xlsb(), "minimal.xlsb");
    assert_eq!(model.workbook.get_worksheet_names(), ["Costs"]);
    let value = |row, column| model.get_formatted_cell_value(0, row, column).unwrap();
    assert_eq!(
        (value(1, 1), value(2, 2), value(3, 2)),
        ("item".into(), "120.5".into(), "80".into())
    );
    assert_eq!(
        model.get_cell_formula(0, 4, 2).unwrap().as_deref(),
        Some("=SUM($B$2:$B$3)")
    );
    assert_eq!(value(4, 2), "200.5");
    assert_eq!(model.get_cell_formula(0, 5, 2).unwrap().as_deref(), Some("=B4*2"));
    assert_eq!(value(5, 2), "401");
    // the formula calamine does not decode keeps its value; the one after it is read (CG5 review)
    assert!(model.get_cell_formula(0, 4, 3).unwrap().is_none());
    assert_eq!(value(4, 3), "55");
    // past more than any run of failures a damaged part would make (CG5 review): every one keeps its value
    assert!(model.get_cell_formula(0, 4, 103).unwrap().is_none());
    assert_eq!(value(4, 103), "66");
}

/// A formula the engine does not take keeps the value the file gave, and the rest are typed: a parse error, an unknown
/// function (an ods's `ORG.OPENOFFICE.` one, one the engine lacks) and an unknown name, each of which the engine would
/// calculate to an error where the file had a value; a name a `LET` or a `LAMBDA` binds is taken (CG5 review).
#[test]
fn a_formula_the_engine_does_not_take_keeps_its_value() {
    use moqui_core::service::spreadsheet::SheetFormula;
    let mut model = fill::new_model("Costs").unwrap();
    let texts = [
        "SUM((",
        "ORG.OPENOFFICE.STYLE(\"x\")",
        "NOSUCHFUNCTION(1)",
        "A1+TaxRate",
        "IF(A1>1,SUM(A1,UNKNOWNNAME),0)",
        "A1+1",
        "LET(x,A1,x*2)",
    ];
    for row in 1..=7 {
        model.set_user_input(0, row, 1, "7".to_string()).unwrap();
    }
    let formulas: Vec<SheetFormula> = (2..)
        .zip(texts)
        .map(|(row, text)| SheetFormula {
            row: 1,
            column: row,
            text: text.to_string(),
        })
        .collect();
    for formula in &formulas {
        model
            .set_user_input(0, 1, i32::try_from(formula.column).unwrap(), "9".to_string())
            .unwrap();
    }
    type_formulas(&mut model, 0, &formulas, "test", "Costs");
    model.evaluate();
    let formula = |column| model.get_cell_formula(0, 1, column).unwrap();
    for column in 2..=6 {
        assert!(formula(column).is_none(), "{:?}", formula(column));
        assert_eq!(model.get_formatted_cell_value(0, 1, column).unwrap(), "9");
    }
    assert_eq!(formula(7).as_deref(), Some("=A1+1"));
    assert_eq!(model.get_formatted_cell_value(0, 1, 7).unwrap(), "8");
    assert!(formula(8).is_some(), "a LET's own name is taken");
    assert_eq!(model.get_formatted_cell_value(0, 1, 8).unwrap(), "14");
}
