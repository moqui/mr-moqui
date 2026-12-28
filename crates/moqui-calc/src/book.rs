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

//! A workbook file opened as a CalcGrid workbook (plans/archive/IronCalc-DB2.md CG1.5, CG5.3): the engine's reader for
//! an xlsx it takes, else calamine's values with the formulas of an xlsb or ods typed over them; a CSV or TSV is read by
//! [`crate::delimited`]. An xls is refused (`moqui_core::service::spreadsheet::check_book`).

use moqui_core::context::Error;
use moqui_core::workbook;
use moqui_core::workbook::ironcalc::base::expressions::parser::Node;

use crate::fill::CellData;

/// A workbook file opened ([`workbook_model`]).
pub struct Opened {
    pub model: workbook::ironcalc::base::Model<'static>,
    /// The sheets that could not be read, by name: they are not in the model.
    pub left_out: Vec<String>,
    /// What the file has that the model does not, so that a copy written from it does not have it either: the parts the
    /// file's own names tell of ([`moqui_core::service::spreadsheet::CheckedBook::lost`]) and the engine's notes on the
    /// drawings it left out, in English. Never the whole of it: print settings, data validation and protection go unsaid.
    pub lost: Vec<String>,
    /// The file was read as its values, with its formulas typed over them and no style: an xlsb, an ods, and an xlsx the
    /// engine's reader does not take. Not so a CSV or TSV, which has nothing else.
    pub as_values: bool,
}

/// A workbook file as a model: the engine's reader for an xlsx it takes, else the cells of each sheet as values
/// (`read#Spreadsheet`'s reader: xlsb, ods, and an xlsx without the parts the engine needs), read from the file
/// once and written a sheet at a time (an xlsx or xlsb sheet is also parsed only then; calamine parses an ods book
/// whole when it opens, after [`check_book`](moqui_core::service::spreadsheet::check_book) held it to what it may
/// make), each value in its own cell: a sheet's rows start at its used area's first column, which
/// is not always A. A sheet that cannot be read, or is over the cell cap, is logged and left out, and its name is in
/// [`Opened::left_out`]; the workbook is refused only when no sheet could be read. The formulas of an xlsb
/// or ods sheet are then typed over its values ([`type_formulas`]), so the engine calculates them; no style is read.
///
/// The file is read in a process of its own where there is one ([`moqui_core::apart`]), and in this one elsewhere.
///
/// # Errors
///
/// The refusal of the file, or the reader's error.
pub fn workbook_model(bytes: &[u8], name: &str) -> Result<Opened, Error> {
    if !moqui_core::apart::on() {
        return workbook_model_here(bytes, name);
    }
    let unread = |err: moqui_lib::error::Error| Error::new(err.message().to_string());
    let _slot = moqui_core::service::spreadsheet::book_slot().map_err(unread)?;
    let args = serde_json::json!({ "name": name });
    let time = moqui_core::service::spreadsheet::APART_TIME;
    let mut reading = moqui_core::apart::read(APART, &args, bytes, time, None).map_err(|err| unread(err.into()))?;
    let answer = reading.answer().map_err(unread)?;
    let model = reading.bytes().map_err(|err| unread(err.into()))?;
    let texts = |key: &str| {
        let list = answer[key].as_array().into_iter().flatten();
        list.filter_map(|text| text.as_str().map(str::to_string)).collect()
    };
    Ok(Opened {
        model: workbook::model_of_bytes(&model)?,
        left_out: texts("leftOut"),
        lost: texts("lost"),
        as_values: answer["asValues"] == true,
    })
}

/// The work's name.
const APART: &str = "calcgrid";

/// Have this executable's `parse` mode open a workbook for CalcGrid ([`moqui_core::apart::register`]).
pub fn offer_apart() {
    moqui_core::apart::register(APART, |args, file, out| {
        match workbook_model_here(file, args["name"].as_str().unwrap_or_default()) {
            Ok(opened) => {
                let head = serde_json::json!({"leftOut": opened.left_out, "lost": opened.lost,
                    "asValues": opened.as_values});
                moqui_core::apart::answer(out, &head)?;
                out.send(&opened.model.to_bytes())
            }
            Err(refused) => moqui_core::apart::refuse(out, refused.message()),
        }
    });
}

fn workbook_model_here(bytes: &[u8], name: &str) -> Result<Opened, Error> {
    if crate::delimited::is_delimited(name, bytes) {
        let _slot = moqui_core::service::spreadsheet::book_slot().map_err(|err| Error::new(err.to_string()))?;
        return Ok(Opened {
            model: crate::delimited::model(bytes, name)?,
            left_out: Vec::new(),
            lost: Vec::new(),
            as_values: false,
        });
    }
    // refused before either reader parses it (a zip past its expansion, SEC-TLS-114; an xls; an ods past its cells; more
    // styles, strings, sheets or cells than the engine is given), checked once, both readers in its one slot
    let checked =
        moqui_core::service::spreadsheet::checked_book(bytes, moqui_core::service::spreadsheet::MAX_SHEET_CELLS, true)
            .map_err(|err| Error::new(err.to_string()))?;
    let mut lost: Vec<String> = checked.lost().iter().map(ToString::to_string).collect();
    match workbook::open_xlsx_checked(&checked, name) {
        Ok((model, notes)) => {
            lost.extend(notes);
            Ok(Opened {
                model,
                left_out: Vec::new(),
                lost,
                as_values: false,
            })
        }
        Err(engine_error) => {
            let mut sheets = moqui_core::service::spreadsheet::read_book_checked(checked).map_err(|_| engine_error)?;
            let mut writer = workbook::WorkbookWriter::new()?;
            let plain = writer.style(&workbook::CellStyle::default());
            let zone = moqui_core::l10n::time_zone();
            let mut left_out = Vec::new();
            let mut first_refusal = None;
            let mut written = 0_usize;
            // each sheet's formulas, typed once the values are a model
            let mut formulas = Vec::new();
            while let Some((sheet_name, read)) = sheets.next() {
                let data = match read {
                    Ok(data) => data,
                    Err(err) => {
                        // one sheet is not the workbook: the others open (AGENTS.md failure tolerance)
                        tracing::error!(workbook = name, sheet = %sheet_name, error = %err, "A sheet of a workbook could not be read; it is left out");
                        first_refusal.get_or_insert_with(|| err.to_string());
                        left_out.push(sheet_name);
                        continue;
                    }
                };
                written += 1;
                let sheet = writer.add_sheet(&data.sheet_name)?;
                let first_column =
                    usize::try_from(data.first_column.max(1)).map_err(|_| Error::new("Too many columns"))?;
                for (row, number) in data.rows.iter().zip(&data.row_numbers) {
                    let row_number = i32::try_from(*number).map_err(|_| Error::new("Too many rows for a sheet"))?;
                    for (column, value) in row.iter().enumerate() {
                        let column =
                            i32::try_from(first_column + column).map_err(|_| Error::new("Too many columns"))?;
                        match crate::service::cell_data(value, &zone) {
                            CellData::Empty => {}
                            CellData::Text(found) => writer.text(sheet, row_number, column, &found, plain)?,
                            CellData::Bool(flag) => {
                                writer.text(sheet, row_number, column, if flag { "TRUE" } else { "FALSE" }, plain)?;
                            }
                            CellData::Number(found)
                            | CellData::Date(found)
                            | CellData::Time(found)
                            | CellData::DateTime(found) => writer.number(sheet, row_number, column, found, plain)?,
                        }
                    }
                }
                writer.fit_columns(sheet)?;
                // a pass of their own; a sheet whose formulas do not read keeps its values (AGENTS.md failure tolerance)
                match sheets.formulas(&data.sheet_name) {
                    Ok(found) if !found.is_empty() => formulas.push((sheet, data.sheet_name.clone(), found)),
                    Ok(_) => {}
                    Err(err) => {
                        tracing::error!(workbook = name, sheet = %data.sheet_name, error = %err, "The formulas of a sheet could not be read; it opens with its values");
                    }
                }
            }
            if written == 0 {
                if let Some(refusal) = first_refusal {
                    return Err(Error::new(refusal));
                }
            }
            let mut model = writer.into_model()?;
            for (sheet, sheet_name, found) in formulas {
                type_formulas(&mut model, sheet, &found, name, &sheet_name);
            }
            Ok(Opened {
                model,
                left_out,
                lost,
                as_values: true,
            })
        }
    }
}

/// Whether the engine takes a parsed formula as the file meant it: no parse error anywhere in it, and no name it does
/// not know, which would calculate to `#NAME?` where the file had a value: an unknown function (an ods's namespaced
/// `ORG.OPENOFFICE.` or `LEGACY.` one, one the engine lacks) or an unknown name (any defined name, which the file's
/// book is read without). Inside a `LET` or a `LAMBDA` a name may be a variable the formula binds (`bound`).
fn takes(node: &Node, bound: bool) -> bool {
    let all = |nodes: &[Node], bound: bool| nodes.iter().all(|node| takes(node, bound));
    match node {
        Node::ParseErrorKind { .. } | Node::NamedFunctionKind { id: None, .. } => false,
        Node::NamedVariableKind { id: None, .. } => bound,
        Node::OpRangeKind { left, right }
        | Node::OpConcatenateKind { left, right }
        | Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right }
        | Node::CompareKind { left, right, .. } => takes(left, bound) && takes(right, bound),
        Node::FunctionKind { kind, args } => {
            let binds = matches!(format!("{kind:?}").as_str(), "Let" | "Lambda");
            all(args, bound || binds)
        }
        Node::NamedFunctionKind { args, .. } => all(args, bound),
        Node::LambdaDefKind { body, .. } => takes(body, true),
        Node::LambdaCallKind { lambda, args } => takes(lambda, bound) && all(args, bound),
        Node::ImplicitIntersection { child, .. } | Node::SpillRangeOperator { child } => takes(child, bound),
        Node::UnaryKind { right, .. } => takes(right, bound),
        _ => true,
    }
}

/// Type each formula of a sheet read as values over its cell (`=` and the text), as a person would; one the engine's
/// parser does not take ([`takes`]: a parse error, an unknown function or name) keeps the value the file gave (an xls
/// formula calamine did not decode is already left out). The ones kept as values are counted in one line of the log.
pub(crate) fn type_formulas(
    model: &mut moqui_core::workbook::ironcalc::base::Model<'static>,
    sheet: usize,
    formulas: &[moqui_core::service::spreadsheet::SheetFormula],
    workbook_name: &str,
    sheet_name: &str,
) {
    use moqui_core::workbook::ironcalc::base::expressions::parser::new_parser_english;
    use moqui_core::workbook::ironcalc::base::expressions::types::CellReferenceRC;
    let Ok(index) = u32::try_from(sheet) else { return };
    let mut parser = new_parser_english(
        model.workbook.get_worksheet_names(),
        model.workbook.get_defined_names_with_scope(),
        model.workbook.tables.clone(),
    );
    let mut kept = 0_usize;
    for formula in formulas {
        let (Ok(row), Ok(column)) = (i32::try_from(formula.row), i32::try_from(formula.column)) else {
            kept += 1;
            continue;
        };
        let context = CellReferenceRC {
            sheet: sheet_name.to_string(),
            row,
            column,
        };
        if !takes(&parser.parse(&formula.text, &context), false) {
            kept += 1;
            continue;
        }
        if model
            .set_user_input(index, row, column, format!("={}", formula.text))
            .is_err()
        {
            kept += 1;
        }
    }
    if kept > 0 {
        tracing::warn!(
            workbook = workbook_name,
            sheet = sheet_name,
            kept,
            "Formulas of a sheet the engine does not take open as their values"
        );
    }
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod tests;
