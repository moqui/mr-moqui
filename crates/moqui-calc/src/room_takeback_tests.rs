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

use super::super::{Opening, Room};
use crate::fill;
use crate::log;

/// A scratch workbook of two sheets, One and Two.
fn room() -> Room {
    let mut room = Room::build(Opening {
        user_id: "ana".to_string(),
        shared: None,
        profile_id: None,
        definition_id: None,
        version: None,
        title: "Plan".to_string(),
        data_sheets: Vec::new(),
        charts: vec![json!({"id": "c1", "title": "Old", "type": "bar", "series": []})],
        base: fill::new_model("One").unwrap(),
        rows: Vec::new(),
    })
    .unwrap();
    let start = [
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 1, "name": "Two"}),
        json!({"op": "paste", "ref": "One!A1", "rows": [["a", "1"], ["b", "2"], ["c", "3"], ["d", "4"]]}),
        json!({"op": "style", "ref": "One!B2", "path": "font.b", "value": "true"}),
    ];
    room.edit("ana", &start, true).unwrap();
    room
}

/// An edit of Ana's agent, and what is kept to take it back.
fn assist(room: &mut Room, ops: &[Json]) -> Json {
    let charts = room.charts.clone();
    room.edit("assist:ana", ops, true).unwrap();
    let applied = room.own_log().last().unwrap().ops.clone();
    room.kept_undo(room.seq, &applied, &charts).unwrap()
}

fn cells(room: &Room, range: &str) -> Json {
    room.ranges(&[range.to_string()]).unwrap()[0]["contents"].clone()
}

#[test]
fn an_agents_edit_is_taken_back_alone_after_the_users_own_and_neither_undo_crosses() {
    let mut room = room();
    let kept = assist(
        &mut room,
        &[json!({"op": "paste", "ref": "One!C1", "rows": [["=B1*2"], ["=B2*2"], ["=B3*2"]]})],
    );
    assert_eq!(
        room.undo_state("ana"),
        (true, false),
        "the user's undo is of their own edits"
    );
    room.edit("ana", &[json!({"op": "input", "ref": "One!C2", "value": "mine"})], true)
        .unwrap();
    room.edit(
        "ana",
        &[json!({"op": "input", "ref": "One!D1", "value": "beside"})],
        true,
    )
    .unwrap();
    let left = room.take_back_own("assist:ana", &kept).unwrap();
    assert_eq!(left, ["One!C2"], "what the user typed since stays, and is named");
    assert_eq!(
        cells(&room, "One!A1:D3"),
        json!([["a", "1", "", "beside"], ["b", "2", "mine", ""], ["c", "3", "", ""]])
    );
    // the user's undo goes back over their two edits, and no further than the agent's had them
    room.edit("ana", &[json!({"op": "undo"})], false).unwrap();
    room.edit("ana", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!(cells(&room, "One!D1"), json!([[""]]));
    assert!(room.take_back_own("ana", &kept).is_err(), "it is the agent's");
}

#[test]
fn what_is_taken_back_is_found_where_rows_and_sheets_moved_it() {
    let mut room = room();
    let kept = assist(
        &mut room,
        &[
            json!({"op": "paste", "ref": "One!A2", "rows": [["B", "20"], ["C", "=1+2"]]}),
            json!({"op": "style", "ref": "One!A2:B2", "path": "font.b", "value": "false"}),
        ],
    );
    let moves = [
        json!({"op": "insertRows", "sheet": 0, "row": 1, "count": 2}),
        json!({"op": "insertColumns", "sheet": 0, "column": 2, "count": 1}),
        json!({"op": "moveSheet", "sheet": 1, "to": 0}),
        json!({"op": "input", "ref": "One!A5", "value": "theirs"}),
    ];
    room.edit("ana", &moves, true).unwrap();
    let left = room.take_back_own("assist:ana", &kept).unwrap();
    assert_eq!(left, ["One!A5"]);
    assert_eq!(
        cells(&room, "One!A3:C6"),
        json!([["a", "", "1"], ["b", "", "2"], ["theirs", "", "3"], ["d", "", "4"]])
    );
    let bold = room.model().get_style_for_cell(1, 4, 3).unwrap().font.b;
    assert!(bold, "its style is set back where the cell is now");
    assert!(
        room.take_back_own("assist:ana", &kept).is_ok(),
        "a part that is left may be tried again"
    );
}

#[test]
fn a_formula_is_not_set_back_where_what_it_reads_moved() {
    let mut room = room();
    room.edit(
        "ana",
        &[json!({"op": "input", "ref": "Two!A1", "value": "=One!B4"})],
        true,
    )
    .unwrap();
    let kept = assist(&mut room, &[json!({"op": "input", "ref": "Two!A1", "value": "0"})]);
    room.edit(
        "ana",
        &[json!({"op": "insertRows", "sheet": 0, "row": 1, "count": 1})],
        true,
    )
    .unwrap();
    assert_eq!(room.take_back_own("assist:ana", &kept).unwrap(), ["Two!A1"]);
    assert_eq!(cells(&room, "Two!A1"), json!([["0"]]));
}

/// What an edit wrote and then styled is no formula that was there before it.
#[test]
fn a_filled_and_styled_column_goes_back_where_its_rows_are_now() {
    let mut room = room();
    let kept = assist(
        &mut room,
        &[
            json!({"op": "input", "ref": "One!C1", "value": "=B1*2"}),
            json!({"op": "fill", "ref": "One!C1", "toRow": 4}),
            json!({"op": "style", "ref": "One!C1:C4", "path": "num_fmt", "value": "0.00"}),
        ],
    );
    let theirs = [
        json!({"op": "insertRows", "sheet": 0, "row": 1, "count": 1}),
        json!({"op": "input", "ref": "One!C3", "value": "9"}),
    ];
    room.edit("ana", &theirs, true).unwrap();
    assert_eq!(room.take_back_own("assist:ana", &kept).unwrap(), ["One!C3"]);
    assert_eq!(cells(&room, "One!C1:C5"), json!([[""], [""], ["9"], [""], [""]]));
}

#[test]
fn rows_put_in_are_taken_out_only_while_nothing_else_changed() {
    let ops = [
        json!({"op": "insertRows", "sheet": 0, "row": 2, "count": 1}),
        json!({"op": "input", "ref": "One!A2", "value": "new"}),
    ];
    let mut alone = room();
    let before = cells(&alone, "One!A1:B5");
    let kept = assist(&mut alone, &ops);
    // an edit of the user's that they took back leaves nothing
    alone
        .edit("ana", &[json!({"op": "input", "ref": "One!A2", "value": "x"})], true)
        .unwrap();
    alone.edit("ana", &[json!({"op": "undo"})], false).unwrap();
    assert_eq!(alone.take_back_own("assist:ana", &kept).unwrap(), Vec::<String>::new());
    assert_eq!(cells(&alone, "One!A1:B5"), before);
    assert!(alone
        .take_back_own("assist:ana", &kept)
        .unwrap_err()
        .message()
        .contains("already"));

    let mut joined = room();
    let kept = assist(&mut joined, &ops);
    joined
        .edit("ana", &[json!({"op": "input", "ref": "One!B2", "value": "9"})], true)
        .unwrap();
    let left = joined.take_back_own("assist:ana", &kept).unwrap();
    assert_eq!(left, ["the rows put in at One 2"]);
    assert_eq!(cells(&joined, "One!A1:B3"), json!([["a", "1"], ["", "9"], ["b", "2"]]));
}

#[test]
fn a_chart_changed_since_stays() {
    let mut room = room();
    let chart = |id: &str, title: &str| json!({"id": id, "title": title, "type": "bar", "series": []});
    let kept = assist(
        &mut room,
        &[json!({"op": "charts", "charts": [chart("c1", "Renamed"), chart("c2", "Added"), chart("c3", "Also")]})],
    );
    let theirs = [
        chart("c1", "Renamed"),
        chart("c2", "Theirs now"),
        chart("c3", "Also"),
        chart("c4", "Their own"),
    ];
    room.edit("ana", &[json!({"op": "charts", "charts": theirs})], true)
        .unwrap();
    assert_eq!(
        room.take_back_own("assist:ana", &kept).unwrap(),
        ["the chart \"Added\""]
    );
    assert_eq!(
        room.charts,
        [chart("c1", "Old"), chart("c2", "Theirs now"), chart("c4", "Their own")]
    );
}

#[test]
fn an_edit_by_place_is_refused_when_rows_moved_since_it_was_read() {
    let room = room();
    let rows = |ops: &[Json]| {
        vec![log::LogRow {
            seq: 2,
            user_id: "ana".into(),
            kind: log::EDIT.into(),
            ops: ops.to_vec(),
            target: None,
            undone: None,
        }]
    };
    let typed = rows(&[json!({"op": "input", "sheet": 0, "row": 1, "column": 1, "value": "1"})]);
    let moved = rows(&[json!({"op": "deleteRows", "sheet": 0, "row": 1, "count": 1})]);
    assert!(super::check_unmoved(&typed, 2, 1).is_ok());
    assert!(super::check_unmoved(&[], room.seq, room.seq).is_ok());
    assert!(super::check_unmoved(&moved, 2, 1).is_err());
    assert!(
        super::check_unmoved(&typed, 2, 0).is_err(),
        "a row it cannot see may have moved them"
    );
    assert!(super::check_unmoved(&[], 2, 7).is_err(), "no such edit");
}

#[test]
fn edits_are_tried_on_a_copy() {
    let room = room();
    let before = cells(&room, "One!A1:C4");
    let mut copy = room.trial().unwrap();
    copy.edit(
        "assist:ana",
        &[json!({"op": "input", "ref": "One!C1", "value": "=B1+B2"})],
        true,
    )
    .unwrap();
    assert_eq!(
        copy.ranges(&["One!C1".to_string()]).unwrap()[0]["texts"],
        json!([["3"]])
    );
    assert_eq!((cells(&room, "One!A1:C4"), room.seq), (before, 1));
}
