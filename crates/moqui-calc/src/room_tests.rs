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

use serde_json::json;

use super::*;
use crate::fill::CellData;

fn rows(count: usize) -> SheetRows {
    SheetRows {
        name: "Orders".to_string(),
        columns: vec!["region".to_string(), "amount".to_string()],
        rows: (1..=count)
            .map(|row| {
                #[allow(clippy::cast_precision_loss)]
                let amount = row as f64 * 10.0;
                vec![CellData::Text(format!("Region {}", row % 3)), CellData::Number(amount)]
            })
            .collect(),
        truncated: count >= 50,
    }
}

fn opening(user: &str, count: usize) -> Opening {
    Opening {
        user_id: user.to_string(),
        kept_from_agents: false,
        shared: None,
        profile_id: None,
        definition_id: None,
        version: None,
        title: "Orders".to_string(),
        data_sheets: vec![DataSheet {
            name: "Orders".to_string(),
            spec: json!({"name": "Orders", "source": {"type": "entity", "entityName": "test.Order"}}),
        }],
        charts: vec![
            json!({"title": "By row", "type": "bar", "categories": "Orders!A2:A4", "series": [{"name": "Amount", "values": "Orders!B2:B4"}]}),
            json!({"title": "Broken", "type": "line", "series": [{"name": "x", "values": "Nowhere!A1:A2"}]}),
        ],
        base: fill::new_model("Orders").unwrap(),
        rows: vec![rows(count)],
    }
}

#[test]
fn a_room_is_its_users_and_answers_blocks_charts_and_its_layout() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let id = lock(&room).id.clone();
    assert!(rooms.get("alice", &id).is_some());
    assert!(rooms.get("bob", &id).is_none(), "another user finds no such room");
    assert!(rooms.get("alice", "r0").is_none());

    let room = lock(&room);
    assert_eq!(room.data_rows, [("Orders".to_string(), 5)]);
    assert!(room.truncated.is_empty());
    let layout = room.layout();
    assert_eq!(layout[0]["name"], "Orders");
    assert_eq!(layout[0]["rows"], 6);
    assert_eq!(layout[0]["data"], true);

    let block: serde_json::Value = serde_json::from_str(&room.block(0, 1, 1, 2, 3).unwrap()).unwrap();
    let texts: Vec<(i64, i64, &str)> = block["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|text| {
            (
                text["row"].as_i64().unwrap(),
                text["column"].as_i64().unwrap(),
                text["text"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        texts,
        [
            (1, 1, "region"),
            (1, 2, "amount"),
            (2, 1, "Region 1"),
            (2, 2, "10"),
            (3, 1, "Region 2"),
            (3, 2, "20")
        ]
    );
    assert_eq!(block["style_indices"].as_array().unwrap().len(), 6);
    assert!(room.block(0, 1, 1, 200, 200).is_err(), "a viewport over the cell limit");
    assert!(room.block(9, 1, 1, 2, 2).is_err(), "a sheet the workbook does not have");

    let charts = room.charts();
    assert_eq!(charts[0]["labels"], json!(["Region 1", "Region 2", "Region 0"]));
    assert_eq!(charts[0]["series"][0]["data"], json!([10.0, 20.0, 30.0]));
    assert_eq!(charts[0]["series"][0]["name"], "Amount");
    assert!(charts[1]["error"].as_str().unwrap().contains("no sheet named Nowhere"));
}

#[test]
fn a_refresh_reads_other_rows_and_the_stored_form_has_none() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    room.refresh(vec![rows(60)]).unwrap();
    assert_eq!(room.data_rows, [("Orders".to_string(), 60)]);
    assert_eq!(room.truncated, ["Orders"]);
    assert_eq!(room.layout()[0]["rows"], 61);
    assert_eq!(room.model().get_formatted_cell_value(0, 61, 2).unwrap(), "600");
    let stored = fill::open_stored(&room.stored_form().unwrap()).unwrap();
    assert_eq!(stored.get_formatted_cell_value(0, 1, 1).unwrap(), "region");
    assert_eq!(stored.get_formatted_cell_value(0, 2, 1).unwrap(), "");
    assert!(stored
        .workbook
        .shared_strings
        .iter()
        .all(|text| !text.starts_with("Region")));
}

/// Documents opened one after another, as an agent may, do not close the sheet that is not saved.
#[test]
fn a_sheet_not_saved_is_dropped_after_the_saved_ones() {
    let rooms = Rooms::default();
    let scratch = lock(&rooms.open(opening("alice", 1)).unwrap()).id.clone();
    for n in 0..MAX_USER_ROOMS {
        let mut saved = opening("alice", 1);
        saved.shared = Some((format!("d{n}"), 0));
        saved.definition_id = Some(format!("doc-{n}"));
        rooms.open(saved).unwrap();
    }
    assert!(rooms.get("alice", &scratch).is_some());
    assert!(rooms.get("alice", "d0").is_none());
}

#[test]
fn a_user_holds_a_limited_number_of_rooms_and_a_closed_one_is_gone() {
    let rooms = Rooms::default();
    let first = lock(&rooms.open(opening("alice", 1)).unwrap()).id.clone();
    let mut last = String::new();
    for _ in 0..MAX_USER_ROOMS {
        last = lock(&rooms.open(opening("alice", 1)).unwrap()).id.clone();
    }
    let other = lock(&rooms.open(opening("bob", 1)).unwrap()).id.clone();
    assert_eq!(rooms.count(), MAX_USER_ROOMS + 1);
    assert!(
        rooms.get("alice", &first).is_none(),
        "the room used longest ago was dropped"
    );
    assert!(rooms.get("alice", &last).is_some());
    assert!(
        rooms.get("bob", &other).is_some(),
        "another user's rooms are not counted"
    );
    rooms.close("alice", &last);
    assert!(rooms.get("alice", &last).is_none());
    rooms.close("alice", &other);
    assert!(rooms.get("bob", &other).is_some(), "a room is closed only by its user");
}

#[test]
fn a_saved_documents_room_is_shared_by_its_scope_and_dropped_when_its_last_member_leaves() {
    let rooms = Rooms::default();
    let id = document_room_id("doc-1", Some("sales"), "scope-a");
    assert_eq!(id, document_room_id("doc-1", Some("sales"), "scope-a"));
    assert_ne!(id, document_room_id("doc-1", Some("sales"), "scope-b"));
    assert_ne!(id, document_room_id("doc-1", None, "scope-a"));
    let shared = |user: &str| Opening {
        shared: Some((id.clone(), 4)),
        definition_id: Some("doc-1".to_string()),
        ..opening(user, 3)
    };
    let first = rooms.open(shared("alice")).unwrap();
    assert!(rooms.get("bob", &id).is_none(), "not a member yet");
    // a second reader of the scope joins the room, or the room built for them is put aside for the open one
    assert!(rooms.join("bob", &id).is_some());
    let again = rooms.open(shared("carol")).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(rooms.count(), 1);
    {
        let room = lock(&first);
        assert!(room.shared);
        assert_eq!(room.seq, 4);
        assert_eq!(room.member_ids(), ["alice", "bob", "carol"]);
    }
    assert_eq!(rooms.document_rooms("doc-1").len(), 1);
    for user in ["alice", "bob"] {
        rooms.close(user, &id);
    }
    assert!(rooms.get("carol", &id).is_some(), "open while one member has it");
    rooms.close("carol", &id);
    assert_eq!(rooms.count(), 0);

    // a scratch room saved becomes the document's room, under its new id
    let scratch = rooms.open(opening("alice", 2)).unwrap();
    let scratch_id = lock(&scratch).id.clone();
    rooms.make_shared(&scratch_id, &id, 0);
    assert!(rooms.get("alice", &scratch_id).is_none());
    assert!(lock(&rooms.get("alice", &id).unwrap()).shared);
}

/// A thread that panics while it has the room: what an edit or a calculation that fails leaves.
fn fail_in(room: &SharedRoom) {
    let room = Arc::clone(room);
    let failed = std::thread::spawn(move || {
        let _held = lock(&room);
        // as a panic does, without its message in the output
        std::panic::resume_unwind(Box::new(()));
    })
    .join();
    assert!(failed.is_err());
}

#[test]
fn a_room_goes_on_after_a_calculation_that_failed() {
    let rooms = Rooms::default();
    // a scratch room's edits are nowhere else: its workbook is loaded again, and calculates
    let scratch = rooms.open(opening("alice", 5)).unwrap();
    let scratch_id = lock(&scratch).id.clone();
    let input = |cell: (i32, i32), value: &str| json!({"op": "input", "sheet": 1, "row": cell.0, "column": cell.1, "value": value});
    let add = [json!({"op": "addSheet"}), input((1, 1), "4"), input((1, 2), "=A1*2")];
    lock(&scratch).edit("alice", &add, true).unwrap();
    fail_in(&scratch);
    let scratch = rooms.get("alice", &scratch_id).unwrap();
    mend(&scratch).unwrap();
    assert!(!scratch.is_poisoned());
    lock(&scratch).edit("alice", &[input((1, 1), "5")], true).unwrap();
    assert_eq!(lock(&scratch).model.get_formatted_cell_value(1, 1, 2).unwrap(), "10");

    // one that fails again right after it is not mended another time: its caller closes it
    fail_in(&scratch);
    assert!(mend(&scratch).is_err());
    assert!(scratch.is_poisoned());
    lock(&scratch).mended = Some((Instant::now().checked_sub(MENDED_FOR).unwrap(), true));
    mend(&scratch).unwrap();
    // nor is one that failed as it was mended
    fail_in(&scratch);
    lock(&scratch).mended = Some((Instant::now().checked_sub(MENDED_FOR).unwrap(), false));
    assert!(mend(&scratch).is_err());

    // a saved document's is closed, and its people open the document anew
    let id = document_room_id("doc-1", None, "scope-a");
    let shared = || Opening {
        shared: Some((id.clone(), 4)),
        definition_id: Some("doc-1".to_string()),
        ..opening("alice", 3)
    };
    let first = rooms.open(shared()).unwrap();
    fail_in(&first);
    assert!(rooms.get("alice", &id).is_none());
    let again = rooms.open(shared()).unwrap();
    assert!(!Arc::ptr_eq(&first, &again));
    assert!(rooms.get("alice", &id).is_some());
}

#[test]
fn edits_are_applied_in_order_evaluated_once_and_undone_and_a_data_sheet_is_not_edited() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    assert_eq!(room.undo_state("alice"), (false, false));
    // a sheet beside the data, a formula over the data sheet's table, a text, a pasted block, a style and a width
    room.edit("alice", &[
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
        json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
        json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "Total above"}),
        json!({"op": "paste", "sheet": 1, "row": 4, "column": 1, "rows": [["1", "2"], ["=A4+B4", "x"]]}),
        json!({"op": "style", "sheet": 1, "row": 1, "column": 1, "width": 1, "height": 1, "path": "font.b", "value": "true"}),
        json!({"op": "style", "sheet": 1, "row": 1, "column": 1, "width": 1, "height": 1, "path": "num_fmt", "value": "#,##0.00"}),
        json!({"op": "width", "sheet": 1, "column": 1, "width": 180}),
        json!({"op": "freeze", "sheet": 1, "rows": 1, "columns": 0}),
    ], false)
    .unwrap();
    let cell = |room: &Room, sheet, row, column| room.model().get_formatted_cell_value(sheet, row, column).unwrap();
    assert_eq!(cell(&room, 1, 1, 1), "150.00");
    assert_eq!(cell(&room, 1, 5, 1), "3");
    // read as the table's column, though the engine keeps it as this room's cells
    assert_eq!(room.cell_content(1, 1, 1).unwrap(), "=SUM(Orders[amount])");
    assert_eq!(
        room.model().get_localized_cell_content(1, 1, 1).unwrap(),
        "=SUM(Orders!$B$2:$B$6)"
    );
    assert_eq!(room.cell_content(1, 2, 1).unwrap(), "Total above");
    let layout = room.layout();
    assert_eq!(layout[1]["name"], "Summary");
    assert_eq!(layout[1]["data"], false);
    assert_eq!(layout[1]["widths"][0], 180.0);
    assert_eq!(layout[1]["frozenRows"], 1);
    let block: serde_json::Value = serde_json::from_str(&room.block(1, 1, 1, 1, 1).unwrap()).unwrap();
    assert_eq!(block["styles"][0]["style"]["font"]["b"], true);
    assert_eq!(room.undo_state("alice"), (true, false));
    assert_eq!(room.undo_state("bob"), (false, false), "undo is each person's own");

    // a data sheet's cells, rows and name are not edited; its widths are
    for op in [
        json!({"op": "input", "sheet": 0, "row": 2, "column": 2, "value": "999"}),
        json!({"op": "clear", "sheet": 0, "row": 2, "column": 1, "width": 2, "height": 2}),
        json!({"op": "deleteRows", "sheet": 0, "row": 2, "count": 1}),
        json!({"op": "renameSheet", "sheet": 0, "name": "Mine"}),
        json!({"op": "deleteSheet", "sheet": 0}),
    ] {
        let err = room
            .edit("alice", std::slice::from_ref(&op), false)
            .expect_err("a data sheet edit");
        assert!(err.message().contains("is a data sheet"), "{op}: {}", err.message());
    }
    assert_eq!(cell(&room, 0, 2, 2), "10");
    room.edit(
        "alice",
        &[json!({"op": "width", "sheet": 0, "column": 1, "width": 200})],
        false,
    )
    .unwrap();

    // the edits before a refused one stay, and an unknown edit is refused
    let err = room
        .edit(
            "alice",
            &[
                json!({"op": "input", "sheet": 1, "row": 9, "column": 1, "value": "kept"}),
                json!({"op": "nonsense"}),
            ],
            false,
        )
        .expect_err("an unknown edit");
    assert!(err.message().contains("is not an edit"), "{}", err.message());
    assert_eq!(cell(&room, 1, 9, 1), "kept");

    // undo and redo, and a clear; another person has nothing to undo
    room.edit("alice", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!(cell(&room, 1, 9, 1), "");
    room.edit("alice", &[json!({"op": "redo"})], false).unwrap();
    assert_eq!(cell(&room, 1, 9, 1), "kept");
    assert!(room.edit("bob", &[json!({"op": "undo"})], false).is_err());
    room.edit(
        "alice",
        &[json!({"op": "clear", "sheet": 1, "row": 9, "column": 1, "width": 1, "height": 1})],
        false,
    )
    .unwrap();
    assert_eq!(cell(&room, 1, 9, 1), "");

    // the engine's autofill carries a formula down
    room.edit(
        "alice",
        &[
            json!({"op": "input", "sheet": 1, "row": 1, "column": 4, "value": "=Orders!B2*2"}),
            json!({"op": "fill", "sheet": 1, "row": 1, "column": 4, "width": 1, "height": 1, "toRow": 3}),
        ],
        false,
    )
    .unwrap();
    assert_eq!(cell(&room, 1, 3, 4), "60");

    // the charts are the document's, replaced as a whole
    room.edit("alice", &[json!({"op": "charts", "charts": [{"title": "Amounts", "type": "bar", "categories": "Orders!A2:A3", "series": [{"name": "Amount", "values": "Orders!B2:B3"}]}]})], false)
        .unwrap();
    assert_eq!(room.charts()[0]["series"][0]["data"], json!([10.0, 20.0]));

    // the stored form keeps the author's sheet and formula, with no row of the data; a refresh keeps them over new rows
    let stored = fill::open_stored(&room.stored_form().unwrap()).unwrap();
    assert_eq!(stored.workbook.get_worksheet_names(), ["Orders", "Summary"]);
    assert_eq!(
        stored.get_cell_formula(1, 1, 1).unwrap().as_deref(),
        Some("=SUM(Orders!$B$2:$B$3)")
    );
    assert_eq!(stored.get_formatted_cell_value(1, 1, 1).unwrap(), "0.00");
    room.refresh(vec![rows(8)]).unwrap();
    assert_eq!(cell(&room, 1, 1, 1), "360.00");
    assert_eq!(
        room.undo_state("alice"),
        (true, false),
        "a refresh keeps each person's edits to undo"
    );
}

/// Each edit applied and taken back leaves the sheet as it was: its cells as typed, their styles, sizes, frozen
/// panes, and the sheets themselves.
#[test]
fn every_edit_is_taken_back_by_what_the_room_took_before_it() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 4)).unwrap();
    let mut room = lock(&room);
    room.edit("alice", &[
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
        json!({"op": "paste", "sheet": 1, "row": 1, "column": 1, "rows": [["a", "1"], ["b", "2"], ["=SUM(Orders[amount])", "=B1+B2"]]}),
        json!({"op": "style", "sheet": 1, "row": 1, "column": 1, "width": 1, "height": 1, "path": "font.b", "value": "true"}),
    ], false)
    .unwrap();
    let state = |room: &Room| {
        let mut cells = Vec::new();
        for sheet in 0..room.model().workbook.worksheets.len() {
            let sheet = u32::try_from(sheet).unwrap();
            for row in 1..=6 {
                for column in 1..=3 {
                    cells.push(format!(
                        "{sheet}:{row}:{column}={}|{}|{}",
                        room.cell_content(sheet, row, column).unwrap(),
                        room.model().get_formatted_cell_value(sheet, row, column).unwrap(),
                        room.model()
                            .get_style_for_cell(sheet, row, column)
                            .map(|style| style.font.b)
                            .unwrap_or(false),
                    ));
                }
                cells.push(format!(
                    "{sheet}:{row}:h={}",
                    room.model.get_row_height(sheet, row).unwrap()
                ));
            }
            cells.push(format!("{sheet}:w={}", room.model.get_column_width(sheet, 1).unwrap()));
            cells.push(format!(
                "{sheet}:f={}",
                room.model.get_frozen_rows_count(sheet).unwrap()
            ));
        }
        (room.model().workbook.get_worksheet_names(), cells, room.charts.clone())
    };
    let before = state(&room);
    for op in [
        json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "changed"}),
        json!({"op": "input", "sheet": 1, "row": 6, "column": 3, "value": "beyond the used area"}),
        json!({"op": "paste", "sheet": 1, "row": 2, "column": 2, "rows": [["9", "9"], ["9", "9"]]}),
        json!({"op": "clear", "sheet": 1, "row": 1, "column": 1, "width": 2, "height": 3}),
        json!({"op": "clearFormatting", "sheet": 1, "row": 1, "column": 1, "width": 2, "height": 2}),
        json!({"op": "style", "sheet": 1, "row": 1, "column": 1, "width": 3, "height": 5, "path": "font.b", "value": "true"}),
        json!({"op": "fill", "sheet": 1, "row": 1, "column": 2, "width": 1, "height": 2, "toRow": 5}),
        json!({"op": "width", "sheet": 1, "column": 1, "columnEnd": 2, "width": 222}),
        json!({"op": "height", "sheet": 1, "row": 1, "rowEnd": 3, "height": 44}),
        json!({"op": "freeze", "sheet": 1, "rows": 2, "columns": 1}),
        json!({"op": "insertRows", "sheet": 1, "row": 2, "count": 2}),
        json!({"op": "deleteRows", "sheet": 1, "row": 1, "count": 2}),
        json!({"op": "insertColumns", "sheet": 1, "column": 1, "count": 1}),
        json!({"op": "deleteColumns", "sheet": 1, "column": 1, "count": 1}),
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Other"}),
        json!({"op": "deleteSheet", "sheet": 1}),
        json!({"op": "charts", "charts": []}),
    ] {
        room.edit("alice", std::slice::from_ref(&op), false)
            .unwrap_or_else(|err| panic!("{op}: {}", err.message()));
        assert_ne!(state(&room), before, "{op} changed nothing");
        room.edit("alice", &[json!({"op": "undo"})], false)
            .unwrap_or_else(|err| panic!("undo of {op}: {}", err.message()));
        assert_eq!(state(&room), before, "{op} was not taken back");
    }
}

fn cell_area(sheet: u32, row: i32, column: i32) -> Area {
    Area {
        sheet,
        row,
        column,
        width: 1,
        height: 1,
    }
}

#[test]
fn an_edit_of_values_says_what_it_changed_and_any_other_edit_says_everything() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    assert!(room.changed().is_none(), "a room just opened");
    assert!(room.memory_bytes() > 0);
    room.edit(
        "alice",
        &[
            json!({"op": "addSheet"}),
            json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders!B2:B6)"}),
            json!({"op": "input", "sheet": 1, "row": 1, "column": 2, "value": "=A1*2"}),
        ],
        false,
    )
    .unwrap();
    assert!(room.changed().is_none(), "a sheet was added");

    // a cell nothing reads
    room.edit(
        "alice",
        &[json!({"op": "input", "sheet": 1, "row": 3, "column": 1, "value": "5"})],
        false,
    )
    .unwrap();
    assert_eq!(room.changed().unwrap(), [cell_area(1, 3, 1)]);
    // a formula, and what reads it
    room.edit(
        "alice",
        &[json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders!B2:B5)"})],
        false,
    )
    .unwrap();
    assert_eq!(room.changed().unwrap(), [cell_area(1, 1, 1), cell_area(1, 1, 2)]);
    assert_eq!(room.model().get_formatted_cell_value(1, 1, 2).unwrap(), "200");
    // a style may change how the cells around it are drawn
    room.edit("alice", &[json!({"op": "style", "sheet": 1, "row": 3, "column": 1, "width": 1, "height": 1, "path": "font.b", "value": "true"})], false)
        .unwrap();
    assert!(room.changed().is_none());
    // a fill writes cells the engine's changes leave out, and styles: the views read everything again
    room.edit(
        "alice",
        &[json!({"op": "fill", "sheet": 1, "row": 3, "column": 1, "width": 1, "height": 1, "toRow": 6})],
        false,
    )
    .unwrap();
    assert!(room.changed().is_none(), "{:?}", room.changed());
    assert_eq!(room.cell_content(1, 6, 1).unwrap(), "5");
}

fn other_rows(count: usize) -> SheetRows {
    let mut sheet = rows(count);
    for (index, row) in sheet.rows.iter_mut().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let amount = (index + 1) as f64;
        *row = vec![CellData::Text(format!("Area {index}")), CellData::Number(amount)];
    }
    sheet.truncated = false;
    sheet
}

#[test]
fn a_refresh_with_rows_of_the_same_shape_replaces_them_in_place() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    room.edit(
        "alice",
        &[
            json!({"op": "addSheet"}),
            json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
            json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "=COUNTIF(Orders[region],\"Area 1\")"}),
        ],
        false,
    )
    .unwrap();
    assert_eq!(room.model().get_formatted_cell_value(1, 1, 1).unwrap(), "150");

    room.refresh(vec![other_rows(5)]).unwrap();
    assert_eq!(room.model().get_formatted_cell_value(1, 1, 1).unwrap(), "15");
    assert_eq!(room.model().get_formatted_cell_value(1, 2, 1).unwrap(), "1");
    assert_eq!(room.model().get_formatted_cell_value(0, 3, 1).unwrap(), "Area 1");
    // in place: what the data and the formulas changed, the person's undo kept, the old texts gone
    let changed = room.changed().expect("in place");
    assert!(changed.contains(&cell_area(1, 1, 1)), "{changed:?}");
    assert!(
        changed
            .iter()
            .any(|area| area.sheet == 0 && area.row == 2 && area.height == 5),
        "{changed:?}"
    );
    assert_eq!(room.undo_state("alice"), (true, false));
    assert!(room
        .model()
        .workbook
        .shared_strings
        .iter()
        .all(|text| !text.starts_with("Region")));
    assert_eq!(room.layout()[0]["rows"], 6);

    // another number of rows: the workbook is made again
    room.refresh(vec![other_rows(7)]).unwrap();
    assert!(room.changed().is_none());
    assert_eq!(room.model().get_formatted_cell_value(1, 1, 1).unwrap(), "28");
    assert_eq!(room.data_rows, [("Orders".to_string(), 7)]);
    // and one row, below the stub's two
    room.refresh(vec![other_rows(1)]).unwrap();
    room.refresh(vec![other_rows(1)]).unwrap();
    assert!(room.changed().is_some());
    assert_eq!(room.model().get_formatted_cell_value(1, 1, 1).unwrap(), "1");
}

/// An edit over an area is held to [`MAX_EDIT_CELLS`] cells and to the sheet, beyond the used cells too, where the engine
/// would walk every cell of it with the room locked; and a room held by a call holds up only its own callers, not the
/// map's sweep (SEC-TLS-93).
#[test]
fn an_area_edit_is_held_to_the_cell_bound_and_a_busy_room_holds_up_no_other() {
    let rooms = Arc::new(Rooms::default());
    let busy = rooms.open(opening("alice", 1)).unwrap();
    let other = lock(&rooms.open(opening("bob", 1)).unwrap()).id.clone();
    {
        let mut room = lock(&busy);
        room.edit("alice", &[json!({"op": "addSheet"})], false).unwrap();
        let started = Instant::now();
        for op in ["clear", "clearFormatting", "style"] {
            let huge = json!({"op": op, "sheet": 1, "row": 1, "column": 1, "width": 400, "height": 400,
                "path": "font.b", "value": "true"});
            let err = room.edit("alice", &[huge], false).expect_err(op);
            assert!(err.message().contains("at most"), "{op}: {}", err.message());
        }
        let outside = json!({"op": "clear", "sheet": 1, "row": 1_048_576, "column": 1, "width": 1, "height": 2});
        let err = room.edit("alice", &[outside], false).expect_err("outside the sheet");
        assert!(err.message().contains("outside the sheet"), "{}", err.message());
        let fill =
            json!({"op": "fill", "sheet": 1, "row": 1, "column": 1, "width": 1, "height": 1, "toRow": 2_000_000});
        assert!(room.edit("alice", &[fill], false).is_err());
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        room.edit(
            "alice",
            &[json!({"op": "clear", "sheet": 1, "row": 1, "column": 1, "width": 300, "height": 300})],
            false,
        )
        .unwrap();
    }

    // alice's saved document's room is held (an edit under way): an open, a join, a find of its document (a report's
    // frame), its document's rooms, another's room and a close each answer without waiting for it
    let mut saved = opening("alice", 1);
    saved.definition_id = Some("doc".to_string());
    saved.shared = Some(("dbusy".to_string(), 0));
    let busy = rooms.open(saved).unwrap();
    let held = lock(&busy);
    let (sender, receiver) = std::sync::mpsc::channel();
    let finder = Arc::clone(&rooms);
    std::thread::spawn(move || {
        let answers = [
            finder.get("bob", &other).is_some(),
            finder.open(opening("bob", 1)).is_ok(),
            finder.join("carol", "dbusy").is_some(),
            finder.find_document("alice", "doc", None).is_some(),
            finder.document_rooms("doc").len() == 1,
        ];
        finder.close("carol", "dbusy");
        let _ = sender.send(answers);
    });
    assert_eq!(receiver.recv_timeout(Duration::from_secs(5)), Ok([true; 5]));
    drop(held);
}

/// One call's edits are held to [`MAX_CALL_CELLS`] in all, each within [`MAX_EDIT_CELLS`] (SEC-TLS-93).
#[test]
fn one_calls_edits_are_held_to_the_call_cell_bound() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 1)).unwrap();
    let mut room = lock(&room);
    room.edit("alice", &[json!({"op": "addSheet"})], false).unwrap();
    let clear = json!({"op": "clear", "sheet": 1, "row": 1, "column": 1, "width": 300, "height": 300});
    let err = room
        .edit("alice", &vec![clear.clone(); 3], false)
        .expect_err("three areas of 90,000 cells");
    assert!(
        err.message().contains("of one call change at most"),
        "{}",
        err.message()
    );
    room.edit("alice", &[clear.clone(), clear], false).unwrap();
}

/// plans/archive/IronCalc-DB2.md CG5.2: a refresh with another number of rows moves the workbook's formulas over the
/// data, and moves the formulas the room took for undo the same way, so an undo after it types back ranges over the
/// data as it is now: a range stretched or shrunk with the rows, a cell of the last row followed, a cell of a deleted
/// row `#REF!` as the workbook's own is.
#[test]
fn an_undo_after_a_refresh_with_other_row_counts_restores_formulas_over_the_data_as_it_is_now() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    // as the engine keeps a formula: the cells of this room's rows
    let content = |room: &Room, row: i32| room.model().get_localized_cell_content(1, row, 1).unwrap();
    room.edit(
        "alice",
        &[
            json!({"op": "addSheet"}),
            json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
            json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
            json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "=SUM(Orders[amount])"}),
            json!({"op": "input", "sheet": 1, "row": 3, "column": 1, "value": "=Orders!B6"}),
            json!({"op": "input", "sheet": 1, "row": 4, "column": 1, "value": "=Orders!B6"}),
            json!({"op": "input", "sheet": 1, "row": 5, "column": 1, "value": "=Orders!B4"}),
            json!({"op": "input", "sheet": 1, "row": 6, "column": 1, "value": "=A1*2"}),
            json!({"op": "input", "sheet": 1, "row": 7, "column": 1, "value": "=Orders!B4"}),
        ],
        false,
    )
    .unwrap();
    assert_eq!(content(&room, 1), "=SUM(Orders!$B$2:$B$6)");
    // overwritten: what the room took for its undo is the formula over five rows
    room.edit(
        "alice",
        &[
            json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "5"}),
            json!({"op": "input", "sheet": 1, "row": 3, "column": 1, "value": "5"}),
            json!({"op": "input", "sheet": 1, "row": 5, "column": 1, "value": "5"}),
        ],
        false,
    )
    .unwrap();
    room.refresh(vec![rows(8)]).unwrap();
    assert_eq!(
        content(&room, 2),
        "=SUM(Orders!$B$2:$B$9)",
        "the workbook's own formula moved"
    );
    assert_eq!(content(&room, 4), "=Orders!B9");
    assert_eq!(content(&room, 6), "=A1*2", "a formula over no data is as it was");
    room.edit("alice", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!(
        content(&room, 1),
        content(&room, 2),
        "an undo types back the range over the rows of now"
    );
    assert_eq!(content(&room, 3), content(&room, 4));
    assert_eq!(
        content(&room, 5),
        content(&room, 7),
        "a deleted row's cell, as the workbook's own is"
    );
    assert_eq!(content(&room, 7), "=#REF!");
    assert_eq!(room.model().get_formatted_cell_value(1, 1, 1).unwrap(), "360");
    // and fewer rows: shrunk with them, through both refreshes
    room.edit("alice", &[json!({"op": "redo"})], false).unwrap();
    room.refresh(vec![rows(3)]).unwrap();
    room.edit("alice", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!(content(&room, 2), "=SUM(Orders!$B$2:$B$4)");
    assert_eq!(content(&room, 1), "=SUM(Orders!$B$2:$B$4)");
    assert_eq!(content(&room, 3), "=Orders!B4");
    assert_eq!(room.model().get_formatted_cell_value(1, 1, 1).unwrap(), "60");
}

/// The rows a deletion takes, with the formulas of every other sheet, are moved too: an undo of a deletion of rows after
/// a refresh with more rows types back the formulas of the rows deleted and those that read them, over the data of now.
#[test]
fn a_deletions_undo_after_a_refresh_types_its_formulas_back_over_the_data_of_now() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    room.edit(
        "alice",
        &[
            json!({"op": "addSheet"}),
            json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
            json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "=MAX(Orders!B2:B6)"}),
            json!({"op": "input", "sheet": 1, "row": 3, "column": 1, "value": "=A1+A2"}),
        ],
        false,
    )
    .unwrap();
    room.edit(
        "alice",
        &[json!({"op": "deleteRows", "sheet": 1, "row": 1, "count": 2})],
        false,
    )
    .unwrap();
    room.refresh(vec![rows(10)]).unwrap();
    room.edit("alice", &[json!({"op": "undo"})], false).unwrap();
    // both over the rows of now: the table's column, and the relative range typed, which stays cells
    assert_eq!(room.cell_content(1, 1, 1).unwrap(), "=SUM(Orders[amount])");
    assert_eq!(room.cell_content(1, 2, 1).unwrap(), "=MAX(Orders!B2:B11)");
    assert_eq!(room.cell_content(1, 3, 1).unwrap(), "=A1+A2");
    assert_eq!(room.model().get_formatted_cell_value(1, 3, 1).unwrap(), "650");
}

/// A deleted sheet's steps move with the data too, though its place now holds the data sheet and no other sheet is
/// left: Report, before Orders, is deleted, the data grows, and its undo types Report's formula back over the rows of
/// now (CG5 review).
#[test]
fn a_deleted_sheets_undo_after_a_refresh_types_its_formulas_over_the_data_of_now() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    room.edit(
        "alice",
        &[
            json!({"op": "addSheet"}),
            json!({"op": "renameSheet", "sheet": 1, "name": "Report"}),
            json!({"op": "moveSheet", "sheet": 1, "to": 0}),
            json!({"op": "input", "sheet": 0, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
        ],
        false,
    )
    .unwrap();
    assert_eq!(room.model().workbook.get_worksheet_names(), ["Report", "Orders"]);
    room.edit("alice", &[json!({"op": "deleteSheet", "sheet": 0})], false)
        .unwrap();
    assert_eq!(room.model().workbook.get_worksheet_names(), ["Orders"]);
    room.refresh(vec![rows(8)]).unwrap();
    room.edit("alice", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!(room.model().workbook.get_worksheet_names(), ["Report", "Orders"]);
    assert_eq!(room.cell_content(0, 1, 1).unwrap(), "=SUM(Orders[amount])");
    assert_eq!(
        room.model().get_localized_cell_content(0, 1, 1).unwrap(),
        "=SUM(Orders!$B$2:$B$9)"
    );
    assert_eq!(room.model().get_formatted_cell_value(0, 1, 1).unwrap(), "360");
}

/// plans/archive/IronCalc-DB2.md CG7.2: a range as a frame keeps each number as the cell holds it, with the texts its
/// number format shows; one plain format for a whole column gives its decimals, and a percent its unit too.
#[test]
fn a_frame_keeps_the_numbers_with_the_texts_of_their_formats() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 2)).unwrap();
    let mut room = lock(&room);
    let style = |column: i32, height: i32, format: &str| json!({"op": "style", "sheet": 1, "row": 2, "column": column, "width": 1, "height": height, "path": "num_fmt", "value": format});
    room.edit(
        "alice",
        &[
            json!({"op": "addSheet"}),
            json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
            json!({"op": "paste", "sheet": 1, "row": 1, "column": 1, "rows": [
                ["name", "share", "amount", "plain", "mixed"],
                ["a", "0.5", "1234.5", "3", "0.25"],
                ["b", "0.125", "2", "4", "7"],
            ]}),
            style(2, 2, "0.0%"),
            style(3, 2, "#,##0.00"),
            style(5, 1, "0%"),
        ],
        false,
    )
    .unwrap();
    let frame = room.frame("Summary!A1:E3", 100).unwrap();
    let field = |name: &str| {
        frame["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["name"] == name)
            .unwrap()
            .clone()
    };
    let share = field("share");
    assert_eq!(share["values"], json!([0.5, 0.125]));
    assert_eq!(
        share["config"],
        json!({"texts": ["50.0%", "12.5%"], "decimals": 1, "unit": "percentunit"})
    );
    assert_eq!(
        field("amount")["config"],
        json!({"texts": ["1,234.50", "2.00"], "decimals": 2})
    );
    // a format on one cell only: its texts, and no decimals for the column
    assert_eq!(field("mixed")["config"], json!({"texts": ["25%", "7"]}));
    assert!(field("plain")["config"].is_null(), "the General format adds nothing");
    assert!(field("name")["config"].is_null());
}

#[test]
fn a_frame_of_a_long_range_has_the_rows_and_columns_that_are_used() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 3)).unwrap();
    let mut room = lock(&room);
    let columns = |room: &Room, reference: &str, rows: usize| -> Vec<(String, Json)> {
        let frame = room.frame(reference, rows).unwrap();
        let fields = frame["fields"].as_array().unwrap().iter();
        fields
            .map(|field| (field["name"].as_str().unwrap().to_string(), field["values"].clone()))
            .collect()
    };
    let whole = [
        ("region".to_string(), json!(["Region 1", "Region 2", "Region 0"])),
        ("amount".to_string(), json!([10.0, 20.0, 30.0])),
    ];
    assert_eq!(columns(&room, "Orders!A1:Z1000", 10_000), whole);
    assert_eq!(columns(&room, "Orders!A1:B2", 10_000)[1].1, json!([10.0]));
    assert_eq!(columns(&room, "Orders!A1:B4", 1)[1].1, json!([10.0]));
    assert_eq!(
        columns(&room, "Orders!F1:H9", 10),
        [("Column 1".to_string(), json!([null, null, null]))]
    );
    // fifty-one columns of ten thousand rows are more than one table holds
    let edits = [
        json!({"op": "addSheet"}),
        json!({"op": "input", "sheet": 1, "row": 10_001, "column": 51, "value": "last"}),
    ];
    room.edit("alice", &edits, true).unwrap();
    let sheet = room.sheet_name(1).unwrap();
    assert_eq!(columns(&room, &format!("{sheet}!A1:J10001"), 10_000).len(), 10);
    let wide = room.frame(&format!("{sheet}!A1:AY10001"), 10_000);
    assert!(wide.unwrap_err().message().contains("at most 500000 cells"));
}

/// A chart's range of `cells` cells in a column of the data sheet.
fn chart_of(id: &str, series: usize, cells: usize) -> Json {
    let one = json!({"name": "Amount", "values": format!("Orders!B2:B{}", cells + 1)});
    json!({"id": id, "title": id, "type": "line", "series": vec![one; series]})
}

#[test]
fn charts_draw_whole_up_to_what_a_documents_charts_read() {
    let mut opening = opening("alice", 2_500);
    opening.charts = (0..4).map(|at| chart_of(&format!("c{at}"), 20, 2_500)).collect();
    opening.charts.push(chart_of("wide", 30, 2_500));
    opening.charts.push(chart_of("small", 1, 3));
    let rooms = Rooms::default();
    let room = rooms.open(opening).unwrap();
    let mut room = lock(&room);
    let charts = room.charts();
    for chart in &charts.as_array().unwrap()[..4] {
        assert!(chart["error"].is_null());
        assert_eq!(chart["series"].as_array().unwrap().len(), 20);
        assert_eq!(chart["series"][19]["data"].as_array().unwrap().len(), MAX_RANGE_POINTS);
    }
    let told = charts[4]["error"].as_str().unwrap();
    assert!(told.contains("at most 200000 points"), "{told}");
    assert_eq!(charts[5]["series"][0]["data"], json!([10.0, 20.0, 30.0]));
    // the charts that stay as they are cost an edit nothing
    let mut kept = room.charts.clone();
    kept.remove(4);
    let edit = json!({"op": "charts", "charts": kept});
    assert_eq!(room.op_cells(&edit), 0);
    room.edit("alice", &[edit], true).unwrap();
    let added = json!({"op": "chart", "chart": {"title": "New", "type": "line",
        "categories": "Orders!A2:A4", "series": [{"name": "x", "values": "Orders!B2:B4"}]}});
    let placed = room.located(&added).unwrap().into_owned();
    assert_eq!(room.op_cells(&placed), 6);
    room.edit("alice", &[added], true).unwrap();
    assert_eq!(room.charts.len(), 6);
    // past what a call's charts read, it is the points that are told of, not cells
    let more = [chart_of("n1", 60, 2_500), chart_of("n2", 60, 2_500)];
    let err = room.edit("alice", &[json!({"op": "charts", "charts": more})], true);
    let told = err.unwrap_err().message().to_string();
    assert!(told.contains("at most 200000 points"), "{told}");
}

#[test]
fn a_document_holds_a_number_of_charts_and_a_chart_a_number_of_series() {
    use crate::charts::{MAX_CHARTS, MAX_CHART_SERIES};
    let charts = |count: usize, series: usize| -> Vec<Json> {
        (0..count).map(|at| chart_of(&format!("c{at}"), series, 1)).collect()
    };
    let mut saved = opening("alice", 2);
    saved.charts = charts(MAX_CHARTS + 1, 1);
    saved.charts[0] = chart_of("c0", MAX_CHART_SERIES + 1, 1);
    let rooms = Rooms::default();
    let room = rooms.open(saved).unwrap();
    let mut room = lock(&room);
    assert_eq!(
        room.charts.len(),
        MAX_CHARTS,
        "a saved document opens with the first ones"
    );
    assert_eq!(room.charts[0]["series"].as_array().unwrap().len(), MAX_CHART_SERIES);
    let told = [
        "the charts after the first 100",
        "the series of the chart \"c0\" after the first 100",
    ];
    assert_eq!(room.left_out, told);
    let mut edit = |charts: Vec<Json>| {
        let edited = room.edit("alice", &[json!({"op": "charts", "charts": charts})], true);
        edited.err().map(|err| err.message().to_string()).unwrap_or_default()
    };
    assert_eq!(edit(charts(MAX_CHARTS, 1)), "");
    assert_eq!(edit(charts(1, MAX_CHART_SERIES)), "");
    assert!(edit(charts(MAX_CHARTS + 1, 1)).contains("at most 100 charts"));
    assert!(edit(charts(1, MAX_CHART_SERIES + 1)).contains("at most 100 series"));
}

/// plans/archive/IronCalc-DB2.md CG7.1 review: an edit's ops are named against the sheets before it, so once one moves
/// a sheet the rest are left: an input on the Summary sheet moved to where the data sheet was keeps its own cells.
#[test]
fn ops_after_a_sheet_moves_in_one_edit_are_not_named_against_the_sheets_before_it() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 5)).unwrap();
    let mut room = lock(&room);
    room.edit(
        "alice",
        &[
            json!({"op": "addSheet"}),
            json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
            json!({"op": "moveSheet", "sheet": 1, "to": 0}),
        ],
        false,
    )
    .unwrap();
    assert_eq!(room.model().workbook.get_worksheet_names(), ["Summary", "Orders"]);
    // sheet 1 is Orders before the edit and Summary after its move
    room.edit(
        "alice",
        &[
            json!({"op": "moveSheet", "sheet": 0, "to": 1}),
            json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM($B$2:$B$6)"}),
        ],
        false,
    )
    .unwrap();
    assert_eq!(room.model().workbook.get_worksheet_names(), ["Orders", "Summary"]);
    assert_eq!(
        room.model().get_localized_cell_content(1, 1, 1).unwrap(),
        "=SUM($B$2:$B$6)"
    );
    assert_eq!(
        room.own_log.last().unwrap().ops[1]["value"],
        "=SUM($B$2:$B$6)",
        "logged as typed"
    );
    // without a sheet op, an input over the data sheet's own cells from another sheet is named
    let named = room.with_table_references(&[
        json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "=SUM(Orders!$B$2:$B$6)"}),
    ]);
    assert_eq!(named[0]["value"], "=SUM(Orders[amount])");
}

/// `calc@max-ms` (here the room's own limit): a slow calculation holds the room no longer than the limit. Another editor of the same room waits for
/// it no longer than that, the formulas done in time keep their values, and only those not done hold `#CALC!`, named
/// by the room; a later edit of other cells calculates none of them again.
#[test]
fn a_slow_calculation_holds_another_editor_no_longer_than_its_limit() {
    let rooms = Rooms::default();
    let room = rooms.open(opening("alice", 20_000)).unwrap();
    // its own limit, as calc@max-ms="300" would be
    lock(&room).hold_to(Duration::from_millis(300));
    lock(&room)
        .edit(
            "alice",
            &[
                json!({"op": "addSheet"}),
                json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=1+1"}),
            ],
            false,
        )
        .unwrap();
    // 20,000 sums of 20,000 rows each: some seconds of work, the engine's optimized build too
    let sums: Vec<Vec<String>> = (0..5000)
        .map(|_| vec!["=SUM(Orders!B2:B20001)".to_string(); 4])
        .collect();
    let slow_room = Arc::clone(&room);
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let slow = std::thread::spawn(move || {
        let mut room = lock(&slow_room);
        locked_tx.send(()).unwrap();
        let started = Instant::now();
        room.edit(
            "alice",
            &[json!({"op": "paste", "sheet": 1, "row": 2, "column": 2, "rows": sums})],
            false,
        )
        .unwrap();
        started.elapsed()
    });
    locked_rx.recv().unwrap();
    // the other editor waits for the room while the slow one calculates
    let asked = Instant::now();
    let mut other = lock(&room);
    let waited = asked.elapsed();
    other
        .edit(
            "bob",
            &[json!({"op": "input", "sheet": 1, "row": 1, "column": 3, "value": "=A1*10"})],
            false,
        )
        .unwrap();
    let took = slow.join().unwrap();
    assert!(took < Duration::from_secs(3), "the slow edit took {took:?}");
    assert!(waited < Duration::from_secs(3), "the other editor waited {waited:?}");
    let cell = |row, column| other.model().get_formatted_cell_value(1, row, column).unwrap();
    assert_eq!(cell(1, 1), "2");
    assert_eq!(cell(1, 3), "20");
    let late = other.late_cells();
    assert!(!late.is_empty() && late.len() < 20_000, "{} late", late.len());
    // a sum done in time has its value, one not done says so
    let sum: i64 = (1..=20_000).map(|row| row * 10).sum();
    assert_eq!(cell(2, 2), format!("{sum}"));
    assert!(!late.iter().any(|name| name.ends_with("!B2")), "{late:?}");
    // the last named is one of the sums, in B to E, and holds the error
    let sheet = other.model().workbook.worksheets[1].name.clone();
    assert!(
        late.iter().all(|name| name.starts_with(&format!("{sheet}!"))),
        "{late:?}"
    );
    let last = late
        .last()
        .unwrap()
        .trim_start_matches(&format!("{sheet}!"))
        .to_string();
    let column = i32::from(last.as_bytes()[0] - b'A' + 1);
    let row: i32 = last[1..].parse().unwrap();
    assert!((2..=5).contains(&column) && (2..=5001).contains(&row), "{last}");
    assert_eq!(cell(row, column), "#CALC!");
}
