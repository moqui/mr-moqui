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

use serde_json::{json, Value as Json};

use super::super::{check_unmoved, DataSheet, Opening, Room};
use crate::fill::{self, CellData, SheetRows};
use crate::log;

/// A scratch workbook of a data sheet, Orders, and a sheet beside it, Summary.
fn room() -> Room {
    let orders = SheetRows {
        name: "Orders".to_string(),
        columns: vec!["region".to_string(), "amount".to_string()],
        rows: vec![vec![CellData::Text("West".to_string()), CellData::Number(100.0)]],
        truncated: false,
    };
    let mut room = Room::build(Opening {
        user_id: "ana".to_string(),
        kept_from_agents: false,
        shared: None,
        profile_id: None,
        definition_id: None,
        version: None,
        title: "Plan".to_string(),
        data_sheets: vec![DataSheet {
            name: "Orders".to_string(),
            spec: json!({"name": "Orders"}),
        }],
        charts: Vec::new(),
        base: fill::new_model("Orders").unwrap(),
        rows: vec![orders],
    })
    .unwrap();
    let start = [
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 2, "name": "Report"}),
        json!({"op": "paste", "sheet": 1, "row": 1, "column": 1, "rows": [["4"], ["2"], ["=1/0"]]}),
        json!({"op": "paste", "sheet": 2, "row": 1, "column": 1, "rows": [["=Summary!A1/Summary!A2"]]}),
    ];
    room.edit("ana", &start, true).unwrap();
    room
}

fn input(place: &str, value: &str) -> Json {
    json!({"op": "input", "ref": place, "value": value})
}

#[test]
fn an_edit_of_too_many_cells_is_refused_on_the_copy() {
    let refused = |ops: &[Json]| {
        let tried = Room::of_copy(room().copied()).unwrap().try_edit("assist:ana", ops);
        tried.err().map(|err| err.message().to_string()).unwrap_or_default()
    };
    let many = [
        input("Summary!C1", "1"),
        json!({"op": "fill", "ref": "Summary!C1", "toRow": 60_000}),
    ];
    assert!(refused(&many).contains("at most 50000 cells"));
    // forty cells that each double a text come to no more than a cell holds
    let doubled: Vec<Json> = (1..=40)
        .map(|row| match row {
            1 => input("Summary!G1", "=REPT(\"x\",1000)"),
            _ => input(&format!("Summary!G{row}"), &format!("=G{0}&G{0}", row - 1)),
        })
        .collect();
    assert_eq!(refused(&doubled), "");
}

#[test]
fn a_sheet_that_is_slow_by_itself_is_told_so() {
    let mut room = room();
    assert_eq!(room.slow_by_itself(), None);
    room.timed(4_300.0, true);
    // the next edit evaluates a part of it, which says nothing of the whole
    room.timed(3.0, false);
    let told = room.slow_by_itself().unwrap();
    assert!(told.contains("by itself takes 4 seconds"), "{told}");
}

#[test]
fn an_error_that_an_edit_makes_is_told_wherever_it_is() {
    let room = room();
    let tried = |ops: &[Json]| {
        Room::of_copy(room.copied())
            .unwrap()
            .try_edit("assist:ana", ops)
            .unwrap()
            .broken
    };
    assert_eq!(tried(&[input("Summary!A2", "0")]), ["Report!A1 #DIV/0!"]);
    assert_eq!(tried(&[input("Summary!A2", "8")]), [""; 0]);
    // an error that was there is none of the edit's, where it is now
    let rows = json!({"op": "insertRows", "sheet": 1, "row": 3, "count": 2});
    assert_eq!(tried(&[rows]), [""; 0]);
    let taken = json!({"op": "deleteRows", "sheet": 1, "row": 2, "count": 1});
    assert_eq!(tried(&[taken]), ["Report!A1 #REF!"]);
}

#[test]
fn a_cell_changed_after_it_was_read_is_not_written_over() {
    let mut room = room();
    let read = room.seq;
    room.edit("ana", &[input("Summary!B2", "mine")], true).unwrap();
    room.edit("assist:ana", &[input("Summary!B3", "its own")], true)
        .unwrap();
    let check = |ops: &[Json]| {
        let tried = Room::of_copy(room.copied())
            .unwrap()
            .try_edit("assist:ana", ops)
            .unwrap();
        let since = &room.own_log()[1..];
        check_unmoved(since, room.seq, read).unwrap();
        let checked = room.check_unchanged(since, &tried.ops);
        checked.err().map(|err| err.message().to_string()).unwrap_or_default()
    };
    assert!(check(&[input("Summary!B2", "5")]).starts_with("Summary!B2 was changed"));
    assert!(
        check(&[input("Summary!B3", "5")]).starts_with("Summary!B3 was changed"),
        "its user's other conversations have the same editor"
    );
    assert_eq!(check(&[input("Report!B2", "5")]), "", "another sheet's");
    let bold = json!({"op": "style", "ref": "Summary!B2", "path": "font.b", "value": "true"});
    assert_eq!(check(&[bold]), "", "a format writes over nothing");
    let row = |at: i64| json!({"op": "deleteRows", "sheet": 1, "row": at, "count": 1});
    assert!(check(&[row(2)]).starts_with("Summary!B2"));
    let sheet = |at: i64| json!({"op": "deleteSheet", "sheet": at});
    assert!(
        check(&[sheet(1)]).starts_with("Summary!B2"),
        "the sheet goes with what was typed on it"
    );
    assert_eq!(check(&[sheet(2)]), "", "nothing was typed on it since");
    // the cells are named where they are once its own rows are in or out
    let above = json!({"op": "insertRows", "sheet": 1, "row": 1, "count": 1});
    assert!(check(&[above.clone(), input("Summary!B3", "5")]).starts_with("Summary!B2"));
    assert_eq!(check(&[above, input("Summary!B2", "5")]), "");
    assert_eq!(room.own_log().last().unwrap().kind, log::EDIT);
}

#[test]
fn a_formula_reads_the_sheet_it_is_typed_on() {
    let mut room = room();
    room.edit("ana", &[input("Summary!C1", "=SUM(A2:A2)")], true).unwrap();
    let read = room.ranges(&["Summary!C1".to_string()]).unwrap();
    assert_eq!(
        (&read[0]["contents"][0][0], &read[0]["texts"][0][0]),
        (&json!("=SUM(A2:A2)"), &json!("2"))
    );
    room.edit("ana", &[input("Summary!C1", "=SUM(Orders!B2:B2)")], true)
        .unwrap();
    let read = room.ranges(&["Summary!C1".to_string()]).unwrap();
    assert_eq!(read[0]["texts"][0][0], "100");
}

#[test]
fn what_a_cell_is_kept_as_is_read_with_it() {
    let mut room = room();
    let typed =
        json!({"op": "paste", "ref": "Summary!D1", "rows": [["1,5", "1,234", "01/02", "2026-01-02", "TRUE", "1.5"]]});
    room.edit("ana", &[typed], true).unwrap();
    let read = room.ranges(&["Summary!D1:I1".to_string()]).unwrap();
    assert_eq!(
        read[0]["kinds"],
        json!([["text", "number", "text", "number", "boolean", "number"]])
    );
}
