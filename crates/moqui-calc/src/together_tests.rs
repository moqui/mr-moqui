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
use crate::fill::{self, CellData, SheetRows};
use crate::room::{DataSheet, Opening};

fn orders(amounts: &[f64], region: &str) -> SheetRows {
    SheetRows {
        name: "Orders".to_string(),
        columns: vec!["region".to_string(), "amount".to_string()],
        rows: amounts
            .iter()
            .map(|amount| vec![CellData::Text(format!("{region} customer")), CellData::Number(*amount)])
            .collect(),
        truncated: false,
    }
}

/// A room of the document `doc-1` for a scope, holding `rows`.
fn scope_room(rooms: &Rooms, user: &str, scope: &str, rows: SheetRows) -> SharedRoom {
    rooms
        .open(Opening {
            user_id: user.to_string(),
            kept_from_agents: false,
            shared: Some((crate::room::document_room_id("doc-1", Some("sales"), scope), 0)),
            profile_id: Some("sales".to_string()),
            definition_id: Some("doc-1".to_string()),
            version: Some(1),
            title: "Orders".to_string(),
            data_sheets: vec![DataSheet {
                name: "Orders".to_string(),
                spec: json!({"name": "Orders", "source": {"type": "entity", "entityName": "test.Order"}}),
            }],
            charts: Vec::new(),
            base: fill::new_model("Orders").unwrap(),
            rows: vec![rows],
        })
        .unwrap()
}

/// The rows the log would hold as two people of two scopes edit, applied by each room the way an edit of the log's
/// writer is (its own [`Room::apply_ops`]) or another's is ([`Room::apply_row`]).
#[test]
fn rooms_of_two_scopes_follow_one_log_each_over_its_own_rows_and_undo_with_what_each_took() {
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0, 20.0, 30.0], "West"));
    let east = scope_room(
        &rooms,
        "otto",
        "east",
        orders(&[100.0, 200.0, 300.0, 400.0, 500.0], "East"),
    );
    assert_eq!(rooms.document_rooms("doc-1").len(), 2);
    let mut log: Vec<LogRow> = Vec::new();
    // write a row as the writer's room applies it, and have the other room follow
    let mut write = |writer: &SharedRoom,
                     follower: &SharedRoom,
                     user: &str,
                     kind: &str,
                     ops: Vec<serde_json::Value>,
                     target: Option<i64>| {
        let seq = log.len() as i64 + 1;
        {
            let mut room = lock(writer);
            room.pause();
            if kind == log::UNDO {
                room.undo_row(target.unwrap()).unwrap();
            } else {
                let (applied, inverse, refused) = room.apply_ops(&ops);
                assert!(refused.is_none());
                assert_eq!(applied.len(), ops.len());
                room.record(seq, inverse);
            }
            room.seq = seq;
            room.evaluate();
        }
        let row = LogRow {
            seq,
            user_id: user.to_string(),
            kind: kind.to_string(),
            ops,
            target,
            undone: None,
        };
        let head = log::Head {
            last_seq: seq,
            saved_seq: 0,
            saved_version: Some(1),
        };
        follow(&mut lock(follower), std::slice::from_ref(&row), &head).unwrap();
        log.push(row);
    };
    // Ann (west) adds a summary over the table; each room sums its own rows
    write(
        &west,
        &east,
        "ann",
        log::EDIT,
        vec![
            json!({"op": "addSheet"}),
            json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
            json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
            json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "Total"}),
        ],
        None,
    );
    let cell = |room: &SharedRoom, row, column| lock(room).model().get_formatted_cell_value(1, row, column).unwrap();
    assert_eq!(cell(&west, 1, 1), "60");
    assert_eq!(cell(&east, 1, 1), "1500");
    // Otto (east) overwrites the label; Ann sees it
    write(
        &east,
        &west,
        "otto",
        log::EDIT,
        vec![json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "Sum of orders"})],
        None,
    );
    assert_eq!(cell(&west, 2, 1), "Sum of orders");
    // Otto takes his edit back: each room restores the label from what it took, the same text in both
    write(&east, &west, "otto", log::UNDO, Vec::new(), Some(2));
    assert_eq!(cell(&west, 2, 1), "Total");
    assert_eq!(cell(&east, 2, 1), "Total");
    // and the totals are still each room's own, with none of the other's rows in either
    assert_eq!(cell(&west, 1, 1), "60");
    assert_eq!(cell(&east, 1, 1), "1500");
    for (room, other) in [(&west, "East customer"), (&east, "West customer")] {
        let stored = fill::open_stored(&lock(room).stored_form().unwrap()).unwrap();
        assert!(stored.workbook.shared_strings.iter().all(|text| text != other));
        assert_eq!(lock(room).seq, 3);
    }
    // the log rows hold the edits as typed, and nothing read from a room's data
    let written = serde_json::to_string(&log.iter().map(|row| &row.ops).collect::<Vec<_>>()).unwrap();
    assert!(written.contains("SUM(Orders[amount])"));
    assert!(!written.contains("customer") && !written.contains("1500") && !written.contains("60"));

    // a room behind a row it no longer has, or a revert, cannot follow: it is opened anew
    let head = log::Head {
        last_seq: 9,
        saved_seq: 0,
        saved_version: Some(1),
    };
    let gap = LogRow {
        seq: 9,
        ..log[0].clone()
    };
    assert!(follow(&mut lock(&west), &[gap], &head).is_err());
    let revert = LogRow {
        seq: 4,
        kind: log::REVERT.to_string(),
        ..log[0].clone()
    };
    assert!(follow(&mut lock(&east), &[revert], &head).is_err());
}

/// A test context over the in-memory database, which holds the document's edit log.
fn log_context() -> (moqui_core::context::ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

/// plans/archive/IronCalc-DB2.md CG1.3: under the log's lock the rows a room had not followed, and its own edit, are
/// applied with evaluation paused; the room evaluates them once, after the lock. Every room still ends with the same
/// sheets.
#[test]
fn an_edit_and_a_save_follow_the_log_under_its_lock_and_evaluate_once_after_it() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0, 20.0, 30.0], "West"));
    let east = scope_room(&rooms, "otto", "east", orders(&[100.0, 200.0], "East"));
    let value = |room: &SharedRoom, row| lock(room).model().get_formatted_cell_value(1, row, 1).unwrap();
    // Ann adds a summary: a row of the log the east room has not followed
    let summary = [
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
        json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
        json!({"op": "input", "sheet": 1, "row": 2, "column": 1, "value": "=A1*2"}),
    ];
    assert_eq!(edit(&facade, &mut lock(&west), "ann", &summary, false).unwrap().seq, 1);
    assert_eq!(value(&west, 2), "120");

    // Otto's edit follows Ann's row and applies his own under the lock, then the room evaluates both, once
    let before = lock(&east).evaluations();
    let otto = [json!({"op": "input", "sheet": 1, "row": 3, "column": 1, "value": "=A2+1"})];
    let edited = edit(&facade, &mut lock(&east), "otto", &otto, false).unwrap();
    assert_eq!((edited.seq, edited.kind), (2, log::EDIT));
    assert_eq!(
        lock(&east).evaluations(),
        before + 1,
        "one evaluation for the row followed and the edit"
    );
    // the row followed added a sheet: what the evaluation changed may be anything, and the views read everything again
    assert!(lock(&east).changed().is_none());
    assert_eq!(
        (value(&east, 1), value(&east, 2), value(&east, 3)),
        ("300".into(), "600".into(), "601".into())
    );
    // and his undo takes back his own edit with what the room took before it, the summary kept
    edit(&facade, &mut lock(&east), "otto", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!((value(&east, 2), value(&east, 3)), ("600".into(), String::new()));
    edit(&facade, &mut lock(&east), "otto", &[json!({"op": "redo"})], false).unwrap();

    // a save follows Otto's rows with evaluation paused: no evaluation while the log is locked, one after
    let before = lock(&west).evaluations();
    let mut at_write = None;
    let saved = save(&facade, &mut lock(&west), "ann", |room, version| {
        at_write = Some((room.evaluations(), room.seq));
        Ok(version.map(|saved| saved + 1))
    })
    .unwrap();
    assert_eq!(saved, Some(2));
    assert_eq!(
        at_write,
        Some((before, 4)),
        "the rows followed, not yet evaluated, when the document is written"
    );
    assert_eq!(lock(&west).evaluations(), before + 1);
    assert_eq!(
        (value(&west, 1), value(&west, 2), value(&west, 3)),
        ("60".into(), "120".into(), "121".into())
    );
    // nothing left to follow: a save evaluates nothing
    let before = lock(&west).evaluations();
    save(&facade, &mut lock(&west), "ann", |_, version| Ok(version)).unwrap();
    assert_eq!(lock(&west).evaluations(), before);
    assert_eq!(unsaved(&facade, &lock(&west)), 0);

    // values only, the row followed and the edit: the one evaluation's changed areas hold both
    let input = |row: i32, value: &str| [json!({"op": "input", "sheet": 1, "row": row, "column": 1, "value": value})];
    edit(&facade, &mut lock(&west), "ann", &input(4, "5"), false).unwrap();
    edit(&facade, &mut lock(&east), "otto", &input(5, "6"), false).unwrap();
    let changed: Vec<Area> = lock(&east)
        .changed()
        .expect("value edits say what they changed")
        .to_vec();
    let covers = |row: i32| {
        changed
            .iter()
            .any(|area| area.sheet == 1 && area.column == 1 && area.row <= row && row < area.row + area.height)
    };
    assert!(covers(4) && covers(5), "{changed:?}");
}

/// A document deleted, and made again under its id, on another server: its log begins anew, so a room still open here has
/// the old one's cells. It is opened anew, and an edit made in it is not written into the new document.
#[test]
fn a_room_of_a_document_deleted_elsewhere_is_opened_anew() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0], "West"));
    let east = scope_room(&rooms, "otto", "east", orders(&[100.0], "East"));
    let input = |value: &str| json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": value});
    let begin = |value: &str| [json!({"op": "addSheet"}), input(value)];
    assert!(!catch_up(&facade, &mut lock(&east)).unwrap(), "never edited");
    edit(&facade, &mut lock(&west), "ann", &begin("one"), false).unwrap();
    edit(&facade, &mut lock(&west), "ann", &[input("two")], false).unwrap();
    assert!(catch_up(&facade, &mut lock(&east)).unwrap());
    // as the entity ECA of a definition's delete does
    for name in ["moqui.calc.CalcDocumentEdit", "moqui.calc.CalcDocumentHead"] {
        let rows = facade
            .find(name)
            .unwrap()
            .eq("definitionId", moqui_lib::object::Value::string("doc-1"));
        rows.delete_all().unwrap();
    }
    let refused = catch_up(&facade, &mut lock(&east)).unwrap_err();
    assert!(refused.message().contains(REOPEN), "{}", refused.message());
    // made again, and edited once
    let new = Rooms::default();
    let first = scope_room(&new, "ann", "west", orders(&[10.0], "West"));
    edit(&facade, &mut lock(&first), "ann", &begin("new"), false).unwrap();
    assert!(catch_up(&facade, &mut lock(&east)).is_err());
    let refused = edit(&facade, &mut lock(&east), "otto", &[input("old")], false)
        .err()
        .unwrap();
    assert!(refused.message().contains(REOPEN), "{}", refused.message());
    let kept = log::rows_after(&facade, "doc-1", 0).unwrap();
    assert_eq!(kept.len(), 1, "only the new document's edit");
}

/// plans/archive/IronCalc-DB2.md CG2.4 to CG2.6: a border, a merge and a conditional format are edits of the document's
/// log, written by one room and followed by another scope's over its own rows, and taken back by their writer's undo in
/// both.
#[test]
fn borders_merges_and_rules_go_through_the_log_and_their_undo_reaches_every_room() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0, 20.0, 30.0], "West"));
    let east = scope_room(&rooms, "otto", "east", orders(&[100.0, 200.0], "East"));
    let summary = [
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
        json!({"op": "paste", "sheet": 1, "row": 1, "column": 1, "rows": [["Total", "=SUM(Orders[amount])"], ["Note"]]}),
    ];
    edit(&facade, &mut lock(&west), "ann", &summary, false).unwrap();
    let formats = [
        json!({"op": "border", "sheet": 1, "row": 1, "column": 1, "width": 2, "height": 1, "kind": "outer", "style": "medium"}),
        json!({"op": "merge", "sheet": 1, "row": 2, "column": 1, "width": 2, "height": 1}),
        json!({"op": "addRule", "sheet": 1, "range": "B1", "rule": {"type": "CellIs", "operator": "GreaterThan",
            "formula": "100", "format": {"fill": {"color": "#FFC7CE"}}, "stop_if_true": false}}),
    ];
    let edited = edit(&facade, &mut lock(&west), "ann", &formats, false).unwrap();
    assert!(edited.refused.is_none());
    assert!(catch_up(&facade, &mut lock(&east)).unwrap());
    let fill = |room: &SharedRoom| {
        let block: serde_json::Value = serde_json::from_str(&lock(room).block(1, 1, 2, 1, 1).unwrap()).unwrap();
        block["styles"][0]["style"]["fill"]["color"].clone()
    };
    // each room's rule over its own total: west's 60 is not over 100, east's 300 is
    assert!(fill(&west).is_null());
    assert_eq!(fill(&east), "#FFC7CE");
    for room in [&west, &east] {
        let room = lock(room);
        assert_eq!(room.merges_of(1, 1, 1, 10, 10).len(), 1);
        assert_eq!(room.layout()[1]["rules"].as_array().map(Vec::len), Some(1));
        let style = room.model().get_style_for_cell(1, 1, 1).unwrap();
        assert!(style.border.left.is_some() && style.border.right.is_none());
    }
    // the log holds the edits as sent, nothing of either room's data
    let written = serde_json::to_string(&log::rows_after(&facade, "doc-1", 0).unwrap()[1].ops).unwrap();
    assert!(written.contains("\"merge\"") && !written.contains("300") && !written.contains("customer"));

    // Ann's undo takes all three back, in her room and in Otto's
    edit(&facade, &mut lock(&west), "ann", &[json!({"op": "undo"})], false).unwrap();
    assert!(catch_up(&facade, &mut lock(&east)).unwrap());
    for room in [&west, &east] {
        let room = lock(room);
        assert!(room.merges_of(1, 1, 1, 10, 10).is_empty());
        assert_eq!(room.layout()[1]["rules"], json!([]));
        assert!(room.model().get_style_for_cell(1, 1, 1).unwrap().border.left.is_none());
        assert_eq!(room.cell_content(1, 2, 1).unwrap(), "Note");
    }
    assert!(fill(&east).is_null());
}

/// plans/archive/IronCalc-DB2.md CG7.1: a formula over a data sheet reads back as its table's columns, and one typed or
/// pasted with the absolute range of the writer's rows is logged as the table's columns, so another scope's room, with
/// another row count, reads its own rows; the redo of an undo logs them too. A relative range, or one that is not the
/// writer's rows, is logged as typed, and a room that replays it applies it as logged, though there it is exactly its
/// rows.
#[test]
fn an_edit_of_a_formula_over_a_data_sheet_is_logged_with_its_table_and_read_over_each_rooms_rows() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0, 20.0, 30.0], "West"));
    let east = scope_room(
        &rooms,
        "otto",
        "east",
        orders(&[100.0, 200.0, 300.0, 400.0, 500.0], "East"),
    );
    let value = |room: &SharedRoom, row| lock(room).model().get_formatted_cell_value(1, row, 1).unwrap();
    let summary = [
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
        json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders[amount])"}),
    ];
    edit(&facade, &mut lock(&west), "ann", &summary, false).unwrap();
    // what the formula bar shows, though the engine keeps west's three rows
    assert_eq!(lock(&west).cell_content(1, 1, 1).unwrap(), "=SUM(Orders[amount])");
    // Ann edits it as a client that showed the engine's cells would send it, and pastes one more over west's cells
    let edits = [
        json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "=SUM(Orders!$B$2:$B$4)*2"}),
        json!({"op": "paste", "sheet": 1, "row": 2, "column": 1, "rows": [[
            "=MAX(Orders!$B$2:$B$4)", "=MAX(Orders!B2:B4)", "=SUM(Orders!$B$2:$B$6)", "=Orders!$B$2",
        ]]}),
    ];
    edit(&facade, &mut lock(&west), "ann", &edits, false).unwrap();
    let logged = serde_json::to_string(&log::rows_after(&facade, "doc-1", 1).unwrap()[0].ops).unwrap();
    assert!(
        logged.contains("=SUM(Orders[amount])*2") && logged.contains("=MAX(Orders[amount])"),
        "{logged}"
    );
    assert!(
        logged.contains("=MAX(Orders!B2:B4)")
            && logged.contains("=SUM(Orders!$B$2:$B$6)")
            && logged.contains("=Orders!$B$2"),
        "a relative range, a range past west's rows and a single cell stay cells: {logged}"
    );
    assert!(catch_up(&facade, &mut lock(&east)).unwrap());
    let cell = |room: &SharedRoom, column| lock(room).model().get_formatted_cell_value(1, 2, column).unwrap();
    assert_eq!(value(&west, 1), "120");
    assert_eq!(
        (cell(&west, 1), cell(&west, 2), cell(&west, 3)),
        ("30".into(), "30".into(), "60".into())
    );
    assert_eq!(value(&east, 1), "3000", "east reads its own five rows");
    assert_eq!(
        (cell(&east, 1), cell(&east, 2), cell(&east, 3)),
        ("500".into(), "300".into(), "1500".into())
    );
    assert_eq!(lock(&east).cell_content(1, 1, 1).unwrap(), "=SUM(Orders[amount])*2");
    // replayed as logged, though east's rows are 2 to 6: east's room keeps the range, and nothing of it is named again
    assert_eq!(
        lock(&east).model().get_localized_cell_content(1, 2, 3).unwrap(),
        "=SUM(Orders!$B$2:$B$6)"
    );
    assert_eq!(
        lock(&east).model().get_localized_cell_content(1, 2, 2).unwrap(),
        "=MAX(Orders!B2:B4)"
    );

    // undone and redone: the redo is logged with the table too, and east still reads its own rows
    edit(&facade, &mut lock(&west), "ann", &[json!({"op": "undo"})], false).unwrap();
    edit(&facade, &mut lock(&west), "ann", &[json!({"op": "redo"})], false).unwrap();
    let rows = log::rows_after(&facade, "doc-1", 3).unwrap();
    assert_eq!(rows[0].kind, log::REDO);
    assert!(serde_json::to_string(&rows[0].ops)
        .unwrap()
        .contains("=SUM(Orders[amount])*2"));
    assert!(catch_up(&facade, &mut lock(&east)).unwrap());
    assert_eq!((value(&east, 1), value(&east, 2)), ("3000".into(), "500".into()));
}

/// An undo of a rule another has deleted since passes it by: the undo is written as usual, every room passes the same
/// step by, the person is told, and their next undo goes on.
#[test]
fn an_undo_of_a_rule_deleted_since_passes_it_by_and_the_stack_goes_on() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0, 20.0, 30.0], "West"));
    let east = scope_room(&rooms, "otto", "east", orders(&[100.0, 200.0], "East"));
    let rule = json!({"op": "addRule", "sheet": 1, "range": "A1:A3", "rule": {"type": "CellIs", "operator": "GreaterThan",
        "formula": "1", "format": {"fill": {"color": "#FFC7CE"}}, "stop_if_true": false}});
    edit(&facade, &mut lock(&west), "ann", &[json!({"op": "addSheet"})], false).unwrap();
    edit(&facade, &mut lock(&west), "ann", &[rule], false).unwrap();
    // Otto deletes Ann's rule, named by what his view shows of it
    catch_up(&facade, &mut lock(&east)).unwrap();
    let shown = lock(&east).rules_view(1)[0].clone();
    let expect = json!({"range": shown["range"], "rule": shown["rule"]});
    edit(
        &facade,
        &mut lock(&east),
        "otto",
        &[json!({"op": "deleteRule", "sheet": 1, "index": 0, "expect": expect})],
        false,
    )
    .unwrap();
    let undone = edit(&facade, &mut lock(&west), "ann", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!((undone.seq, undone.kind), (4, log::UNDO), "written as usual");
    assert_eq!(lock(&west).take_rules_passed(), 1);
    catch_up(&facade, &mut lock(&east)).unwrap();
    assert_eq!(
        lock(&east).take_rules_passed(),
        0,
        "another's undo is not told in Otto's room"
    );
    assert_eq!(lock(&east).seq, 4);
    // Ann's next undo takes back her sheet, in both rooms
    edit(&facade, &mut lock(&west), "ann", &[json!({"op": "undo"})], false).unwrap();
    catch_up(&facade, &mut lock(&east)).unwrap();
    for room in [&west, &east] {
        assert_eq!(lock(room).model().workbook.worksheets.len(), 1);
    }
}

/// A room opened after a save numbers the rules of the saved version afresh, and follows another person's rule edit,
/// its undo and a redo from the log as the older rooms do, each by its own ids; a redo leaves out an add its undo
/// passed by, in every room.
#[test]
fn a_room_opened_after_a_save_follows_rule_edits_and_their_undo_by_its_own_ids() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0, 20.0, 30.0], "West"));
    let east = scope_room(&rooms, "otto", "east", orders(&[100.0, 200.0], "East"));
    let rule = |range: &str, fill: &str| {
        json!({"op": "addRule", "sheet": 1, "range": range, "rule": {"type": "CellIs",
        "operator": "GreaterThan", "formula": "1", "format": {"fill": {"color": fill}}, "stop_if_true": false}})
    };
    edit(
        &facade,
        &mut lock(&west),
        "ann",
        &[
            json!({"op": "addSheet"}),
            rule("A1:A3", "#FFC7CE"),
            rule("B1:B3", "#C8E6C9"),
        ],
        false,
    )
    .unwrap();
    save(&facade, &mut lock(&west), "ann", |_, version| {
        Ok(Some(version.unwrap_or(1) + 1))
    })
    .unwrap();
    let saved_seq = lock(&west).seq;
    let stored = lock(&west).stored_form().unwrap();
    let north = rooms
        .open(Opening {
            user_id: "nina".to_string(),
            kept_from_agents: false,
            shared: Some((
                crate::room::document_room_id("doc-1", Some("sales"), "north"),
                saved_seq,
            )),
            profile_id: Some("sales".to_string()),
            definition_id: Some("doc-1".to_string()),
            version: Some(2),
            title: "Orders".to_string(),
            data_sheets: vec![DataSheet {
                name: "Orders".to_string(),
                spec: json!({"name": "Orders", "source": {"type": "entity", "entityName": "test.Order"}}),
            }],
            charts: Vec::new(),
            base: fill::open_stored(&stored).unwrap(),
            rows: vec![orders(&[1.0], "North")],
        })
        .unwrap();
    // Otto changes the second rule and takes it back; Ann adds a rule, Otto changes it, Ann's undo passes it by and her
    // redo does not add it again
    catch_up(&facade, &mut lock(&east)).unwrap();
    let shown = |room: &SharedRoom, at: usize| {
        let views = lock(room).rules_view(1);
        let rule = views.iter().find(|rule| rule["index"] == at).unwrap().clone();
        json!({"range": rule["range"], "rule": rule["rule"]})
    };
    let change = |expect: Json, fill: &str| {
        json!({"op": "changeRule", "sheet": 1, "index": 1, "expect": expect, "range": "B1:B3",
        "rule": {"type": "CellIs", "operator": "GreaterThan", "formula": "1", "format": {"fill": {"color": fill}}, "stop_if_true": false}})
    };
    let blue = change(shown(&east, 1), "#BBDEFB");
    edit(&facade, &mut lock(&east), "otto", &[blue], false).unwrap();
    edit(&facade, &mut lock(&east), "otto", &[json!({"op": "undo"})], false).unwrap();
    edit(&facade, &mut lock(&west), "ann", &[rule("C1:C3", "#FFE0B2")], false).unwrap();
    catch_up(&facade, &mut lock(&east)).unwrap();
    let mut third = change(shown(&east, 2), "#E1BEE7");
    third["index"] = json!(2);
    third["range"] = json!("C1:C3");
    edit(&facade, &mut lock(&east), "otto", &[third], false).unwrap();
    edit(&facade, &mut lock(&west), "ann", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!(lock(&west).take_rules_passed(), 1);
    edit(&facade, &mut lock(&west), "ann", &[json!({"op": "redo"})], false).unwrap();
    for room in [&east, &north] {
        catch_up(&facade, &mut lock(room)).unwrap();
    }
    let rules = |room: &SharedRoom| {
        let mut rules = lock(room).rules_view(1);
        rules.reverse();
        rules
            .iter()
            .map(|rule| {
                format!(
                    "{} {}",
                    rule["range"].as_str().unwrap(),
                    rule["rule"]["format"]["fill"]["color"].as_str().unwrap()
                )
            })
            .collect::<Vec<_>>()
    };
    let expected = ["A1:A3 #FFC7CE", "B1:B3 #C8E6C9", "C1:C3 #E1BEE7"];
    for room in [&west, &east, &north] {
        assert_eq!(rules(room), expected);
    }
}

#[test]
fn the_others_in_a_document_are_seen_by_name_and_place_and_one_who_left_is_not() {
    let presence = Presence::default();
    let of = |client, user_id, name, membership| View {
        client,
        user_id,
        name,
        membership,
    };
    let (ann, otto) = (of("c1", "ann", "Ann", ""), of("c2", "otto", "Otto", "s1"));
    let place = json!({"row": 2, "column": 3, "width": 1, "height": 1});
    assert!(presence.set("doc-1", &ann, Some(1), place));
    assert!(presence.set("doc-1", &otto, Some(0), json!(null)));
    assert!(presence.set("doc-2", &of("c3", "vic", "Vic", ""), None, json!(null)));
    let seen = presence.peers("doc-1", "c1");
    assert_eq!(seen.len(), 1, "not oneself, nor another document's");
    assert_eq!(seen[0]["name"], "Otto");
    assert_eq!(seen[0]["sheet"], 0);
    let ann = &presence.peers("doc-1", "c2")[0];
    assert_eq!(
        (ann["userId"].as_str(), ann["area"]["column"].as_i64()),
        (Some("ann"), Some(3))
    );
    // a client id is its user's in the document, who may take it again; in another document it is free
    assert!(!presence.set("doc-1", &of("c2", "ann", "Ann", ""), None, json!(null)));
    // joined again on another socket, whose mark the end of the one before leaves; a read keeps it that socket's
    let again = of("c2", "otto", "Otto", "s2");
    assert!(presence.set("doc-1", &again, Some(2), json!(null)));
    assert!(presence.set("doc-1", &of("c2", "otto", "Otto", ""), Some(2), json!(null)));
    assert!(!presence.leave("doc-1", &otto));
    assert!(presence.set("doc-2", &of("c2", "ann", "Ann", ""), None, json!(null)));
    assert_eq!(presence.peers("doc-1", "c1")[0]["sheet"], 2);
    assert!(presence.leave("doc-1", &again));
    assert!(presence.peers("doc-1", "c1").is_empty());
}

/// SEC-TLS-113: a view's place is four numbers, whatever else the client sent as its selection.
#[test]
fn a_place_is_four_numbers() {
    let place = super::place_of(&serde_json::json!({"row": 2, "column": 3, "width": 4, "height": 5,
        "label": "<img src=x>", "extra": [1, 2, 3]}));
    assert_eq!(
        place,
        serde_json::json!({"row": 2, "column": 3, "width": 4, "height": 5})
    );
}

/// A sheet's edit is in memory first: an agent's read and a preview change neither a saved document's room nor one not
/// saved yet, and a tool of the document changes that one alone.
#[test]
fn a_fence_refuses_an_edit_before_the_room_is_changed() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let shared = scope_room(&rooms, "ann", "west", orders(&[10.0], "West"));
    let scratch = scope_room(&rooms, "otto", "east", orders(&[10.0], "East"));
    {
        let mut scratch = lock(&scratch);
        scratch.shared = false;
        scratch.definition_id = None;
    }
    let names = |room: &SharedRoom| {
        let room = lock(room);
        room.live_names()
            .into_iter()
            .map(|(field, id)| (field, id.to_string()))
            .collect::<Vec<_>>()
    };
    let (shared_names, scratch_names) = (names(&shared), names(&scratch));
    assert_eq!((shared_names.len(), scratch_names.len()), (2, 1));
    let add = [json!({"op": "addSheet"})];
    let sheets = |room: &SharedRoom| lock(room).model().workbook.worksheets.len();
    for guard in [fence::enter as fn(&'static str) -> fence::FenceGuard, fence::enter_sim] {
        let guard = guard("a test");
        for refused in [
            edit(&facade, &mut lock(&shared), "ann", &add, false).err().unwrap(),
            lock(&scratch).edit("otto", &add, false).unwrap_err(),
        ] {
            assert!(fence::is_fence_error(&moqui_lib::error::Error::new(refused.message())));
        }
        assert_eq!(guard.violations().len(), 2);
    }
    for (field, id) in &shared_names {
        let tool = fence::enter_document("sheet_edit", fence::Document::new(*field, id));
        edit(&facade, &mut lock(&shared), "ann", &add, false).unwrap();
        assert_eq!(tool.violations(), vec![], "its log is written too");
        assert!(lock(&scratch).edit("otto", &add, false).is_err(), "another document");
    }
    assert_eq!((sheets(&shared), sheets(&scratch)), (3, 1));
    let _tool = fence::enter_document(
        "sheet_edit",
        fence::Document::new(scratch_names[0].0, &scratch_names[0].1),
    );
    lock(&scratch).edit("otto", &add, false).unwrap();
    assert_eq!(sheets(&scratch), 2);
}

/// An edit of all or nothing that is refused part way leaves the room and the log as they were, in a saved document's room
/// and a scratch one, and says that nothing live was changed; without it the edits before the refused one stay.
#[test]
fn an_edit_of_all_or_nothing_leaves_nothing_of_a_refused_one() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let shared = scope_room(&rooms, "ann", "west", orders(&[10.0], "West"));
    let scratch = scope_room(&rooms, "otto", "east", orders(&[10.0], "East"));
    {
        let mut scratch = lock(&scratch);
        scratch.shared = false;
        scratch.definition_id = None;
    }
    let first = [
        json!({"op": "addSheet"}),
        json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "kept"}),
    ];
    // the second sheet is there, the ninth is not
    let refused = [
        json!({"op": "input", "sheet": 1, "row": 1, "column": 1, "value": "lost"}),
        json!({"op": "addSheet"}),
        json!({"op": "input", "sheet": 9, "row": 1, "column": 1, "value": "x"}),
    ];
    let state = |room: &SharedRoom| {
        let room = lock(room);
        let text = room.model().get_formatted_cell_value(1, 1, 1).unwrap();
        (room.model().workbook.worksheets.len(), text)
    };
    let kept = (2, "kept".to_string());
    edit(&facade, &mut lock(&shared), "ann", &first, true).unwrap();
    lock(&scratch).edit("otto", &first, true).unwrap();
    let before = (lock(&shared).seq, fence::live_changes());
    let edited = edit(&facade, &mut lock(&shared), "ann", &refused, true).unwrap();
    assert!(edited.refused.is_some());
    assert!(lock(&scratch).edit("otto", &refused, true).is_err());
    assert_eq!((state(&shared), state(&scratch)), (kept.clone(), kept));
    assert_eq!((lock(&shared).seq, fence::live_changes()), before);
    edit(&facade, &mut lock(&shared), "ann", &refused, false).unwrap();
    assert_eq!(state(&shared), (3, "lost".to_string()));
    assert!(fence::live_changes() > before.1);
}

/// The rows a sim reads are its overlay's: they do not come into a room others have open, whatever asked for them
/// (`get#CalcFrame` of old data, a refresh).
#[test]
fn a_sims_rows_do_not_come_into_a_room() {
    use moqui_core::entity::cache::{enter_sim, exit_sim};
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let room = scope_room(&rooms, "ann", "west", orders(&[10.0], "West"));
    let value = |room: &SharedRoom| lock(room).model().get_formatted_cell_value(0, 2, 2).unwrap();
    let before = value(&room);
    facade.set_sim_transactions(Some(moqui_core::testing::open().default_transactions().unwrap()));
    enter_sim(&facade).unwrap();
    {
        let _fence = fence::enter_sim("a preview");
        let refused = lock(&room).refresh(vec![orders(&[99.0], "West")]).unwrap_err();
        assert!(refused.message().contains(fence::FENCE_ERROR), "{refused:?}");
    }
    exit_sim(&facade).unwrap();
    assert_eq!(value(&room), before);
    lock(&room).refresh(vec![orders(&[99.0], "West")]).unwrap();
    assert_ne!(value(&room), before);
}

/// An agent's edit of a saved document is taken back after a save, by one room, and the document's other room follows; what
/// was typed over it since stays.
#[test]
fn an_agents_edit_is_taken_back_after_a_save_in_every_room() {
    let (_ctx, facade) = log_context();
    let rooms = Rooms::default();
    let west = scope_room(&rooms, "ann", "west", orders(&[10.0, 20.0], "West"));
    let east = scope_room(&rooms, "otto", "east", orders(&[100.0], "East"));
    let all = How {
        all_or_none: true,
        ..How::default()
    };
    let start = [
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Summary"}),
        json!({"op": "paste", "ref": "Summary!A1", "rows": [["1"], ["=SUM(Orders[amount])"]]}),
    ];
    let read = edit(&facade, &mut lock(&west), "ann", &start, all.clone()).unwrap().seq;
    let how = How {
        read_at: Some(read),
        keeps_undo: true,
        ..all.clone()
    };
    let fill = [json!({"op": "paste", "ref": "Summary!A1", "rows": [["7"], ["8"], ["9"]]})];
    let kept = edit(&facade, &mut lock(&west), "assist:ann", &fill, how.clone())
        .unwrap()
        .undo
        .unwrap();
    save(&facade, &mut lock(&west), "ann", |_, version| Ok(version)).unwrap();
    catch_up(&facade, &mut lock(&east)).unwrap();
    let typed = [json!({"op": "input", "ref": "Summary!A1", "value": "5"})];
    edit(&facade, &mut lock(&east), "otto", &typed, all.clone()).unwrap();

    let left = take_back(&facade, &mut lock(&west), "assist:ann", &kept).unwrap();
    assert_eq!(left, ["Summary!A1"]);
    catch_up(&facade, &mut lock(&east)).unwrap();
    for (room, total) in [(&west, "30"), (&east, "100")] {
        let read = lock(room).ranges(&["Summary!A1:A3".to_string()]).unwrap();
        assert_eq!(read[0]["contents"], json!([["5"], ["=SUM(Orders[amount])"], [""]]));
        assert_eq!(read[0]["texts"][1][0], total, "over its own rows");
    }
    assert!(take_back(&facade, &mut lock(&west), "ann", &kept).is_err());

    // rows moved since it was read: an edit by place is refused, and changes nothing
    let moved = [json!({"op": "insertRows", "sheet": 1, "row": 1, "count": 1})];
    let at = edit(&facade, &mut lock(&east), "otto", &moved, all.clone())
        .unwrap()
        .seq;
    assert!(edit(&facade, &mut lock(&west), "assist:ann", &fill, how).is_err());
    assert_eq!(
        (lock(&west).seq, log::head(&facade, "doc-1").unwrap().unwrap().last_seq),
        (at, at)
    );
}
