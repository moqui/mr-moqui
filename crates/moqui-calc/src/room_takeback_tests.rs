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
        kept_from_agents: false,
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

/// A border's step has the ring around its area: at the sheet's first cell, and around as many cells as an edit changes.
#[test]
fn a_border_is_taken_back_with_the_ring_around_it() {
    let mut room = room();
    // of the first, a middle and the last row of the area, and of the ring beside it, those with a border
    let bordered = |room: &Room, last: i32| -> Vec<(i32, i32)> {
        let cells = [(2, 2), (last / 2, 2), (last, 2), (last / 2, 3), (last + 1, 2)];
        let drawn = |&(row, column): &(i32, i32)| {
            let border = room.model().get_style_for_cell(0, row, column).unwrap().border;
            border.top.is_some() || border.bottom.is_some() || border.left.is_some() || border.right.is_some()
        };
        cells.into_iter().filter(drawn).collect()
    };
    for (reference, last) in [("One!A1:B2", 2), ("One!B2:B50001", 50_001)] {
        let border = json!({"op": "border", "ref": reference, "kind": "all"});
        room.edit("ana", std::slice::from_ref(&border), true).unwrap();
        assert!(bordered(&room, last).len() >= 3, "{reference}");
        for _ in 0..2 {
            room.edit("ana", &[json!({"op": "undo"})], true).unwrap();
            assert_eq!(bordered(&room, last), [], "{reference}, by its person's undo");
            room.edit("ana", &[json!({"op": "redo"})], true).unwrap();
            assert!(bordered(&room, last).len() >= 3, "{reference}, done again");
        }
        room.edit("ana", &[json!({"op": "undo"})], true).unwrap();
        let kept = assist(&mut room, &[border]);
        // another's edit since, so that it goes back by its steps
        room.edit("ana", &[json!({"op": "input", "ref": "Two!A1", "value": "1"})], true)
            .unwrap();
        assert!(bordered(&room, last).len() >= 3, "{reference}");
        assert_eq!(room.take_back_own("assist:ana", &kept).unwrap(), [""; 0]);
        assert_eq!(bordered(&room, last), [], "{reference}, taken back");
    }
    let wide = json!({"op": "width", "sheet": 0, "column": 1, "columnEnd": 16_384, "width": 120});
    let kept = assist(&mut room, &[wide]);
    room.edit("ana", &[json!({"op": "input", "ref": "Two!A1", "value": "2"})], true)
        .unwrap();
    assert_eq!(room.take_back_own("assist:ana", &kept).unwrap(), [""; 0]);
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
    assert_eq!(left, ["the rows put in at One 2 (something else changed since)"]);
    assert_eq!(cells(&joined, "One!A1:B3"), json!([["a", "1"], ["", "9"], ["b", "2"]]));

    let mut saved = room();
    let kept = assist(&mut saved, &ops);
    let seq = saved.seq;
    saved.saved_through(seq);
    let left = saved.take_back_own("assist:ana", &kept).unwrap();
    assert_eq!(left, ["the rows put in at One 2 (the sheet was saved since)"]);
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

/// The charts of an edit are not put back past what a document holds: they are named, and its cells go back.
#[test]
fn charts_that_no_longer_fit_are_named_and_the_cells_go_back() {
    let mut room = room();
    let ops = [
        json!({"op": "input", "ref": "One!C1", "value": "x"}),
        json!({"op": "charts", "charts": []}),
    ];
    let kept = assist(&mut room, &ops);
    let added: Vec<Json> = (0..crate::charts::MAX_CHARTS)
        .map(|at| json!({"id": format!("n{at}"), "title": "New", "type": "bar", "series": []}))
        .collect();
    room.edit("ana", &[json!({"op": "charts", "charts": added})], true)
        .unwrap();
    assert_eq!(
        room.take_back_own("assist:ana", &kept).unwrap(),
        ["the chart \"Old\" (A document has at most 100 charts)"]
    );
    assert_eq!(room.charts, added);
    assert_eq!(cells(&room, "One!C1"), json!([[""]]));
}

/// The steps kept of a call set back up to three times the cells that a call changes.
#[test]
fn the_steps_of_a_whole_call_are_taken_back_and_no_more_cells_than_theirs() {
    let mut room = room();
    let bold = |column: i32| json!({"op": "style", "sheet": 1, "row": 1, "column": column, "width": 100, "height": 1_000, "path": "font.b", "value": "true"});
    let mut kept = assist(&mut room, &[bold(1), bold(101)]);
    room.edit("ana", &[json!({"op": "input", "ref": "One!D1", "value": "1"})], true)
        .unwrap();
    let is_bold = |room: &Room| room.model().get_style_for_cell(1, 1_000, 200).unwrap().font.b;
    assert!(is_bold(&room));
    let clear = json!({"op": "clearFormatting", "sheetId": kept["sheets"][1][0], "row": 1, "column": 101, "width": 100, "height": 1_000});
    let step = |count: usize| json!(vec![clear.clone(); count]);
    kept["steps"] = step(7);
    assert!(room.take_back_own("assist:ana", &kept).is_err(), "700,000 cells");
    assert!(is_bold(&room));
    kept["steps"] = step(6);
    assert_eq!(room.take_back_own("assist:ana", &kept).unwrap(), [""; 0]);
    assert!(!is_bold(&room));
}

/// A sheet that an edit deleted or moved is named where it stays so.
#[test]
fn a_sheet_left_deleted_or_moved_is_named() {
    let mut room = room();
    let ops = [
        json!({"op": "addSheet"}),
        json!({"op": "renameSheet", "sheet": 2, "name": "Three"}),
    ];
    room.edit("ana", &ops, true).unwrap();
    let kept = assist(
        &mut room,
        &[
            json!({"op": "moveSheet", "sheet": 2, "to": 0}),
            json!({"op": "deleteSheet", "sheet": 2}),
        ],
    );
    room.edit("ana", &[json!({"op": "input", "ref": "One!D1", "value": "1"})], true)
        .unwrap();
    assert_eq!(
        room.take_back_own("assist:ana", &kept).unwrap(),
        [
            "the sheet Three moved (something else changed since)",
            "the sheet Two taken out (something else changed since)"
        ]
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
    let mut copy = Room::of_copy(room.copied()).unwrap();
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

/// A formula set back reads sheets by their names, which are as they were or are not.
#[test]
fn a_formula_that_names_a_sheet_renamed_since_is_left_and_told() {
    let read = |edits: &[Json]| {
        let mut room = room();
        let start = [
            json!({"op": "input", "ref": "One!C1", "value": "=Two!A1+1"}),
            json!({"op": "input", "ref": "One!C2", "value": "=B1+1"}),
            json!({"op": "input", "ref": "Two!A1", "value": "41"}),
        ];
        room.edit("ana", &start, true).unwrap();
        let kept = assist(
            &mut room,
            &[json!({"op": "paste", "ref": "One!C1", "rows": [["0"], ["0"]]})],
        );
        for edit in edits {
            room.edit("ana", std::slice::from_ref(edit), true).unwrap();
        }
        let left = room.take_back_own("assist:ana", &kept).unwrap();
        (left, cells(&room, "One!C1:C2"))
    };
    let renamed = json!({"op": "renameSheet", "sheet": 1, "name": "Data"});
    let (left, formulas) = read(std::slice::from_ref(&renamed));
    assert_eq!(left, ["One!C1"]);
    assert_eq!(formulas, json!([["0"], ["=B1+1"]]), "one that names no sheet goes back");
    let (left, formulas) = read(&[renamed, json!({"op": "undo"})]);
    assert_eq!(left, [""; 0]);
    assert_eq!(formulas, json!([["=Two!A1+1"], ["=B1+1"]]));
}

/// A deletion that was undone brings back what the agent wrote there.
#[test]
fn what_was_taken_out_and_put_back_is_taken_back_too() {
    let typed = json!({"op": "paste", "ref": "One!A2", "rows": [["x", "y"], ["z", "w"]]});
    for gone in [
        json!({"op": "deleteRows", "sheet": 0, "row": 2, "count": 1}),
        json!({"op": "deleteColumns", "sheet": 0, "column": 1, "count": 1}),
        json!({"op": "deleteSheet", "sheet": 0}),
    ] {
        let mut room = room();
        let before = cells(&room, "One!A1:C5");
        let kept = assist(&mut room, std::slice::from_ref(&typed));
        room.edit("ana", std::slice::from_ref(&gone), true).unwrap();
        room.edit("ana", &[json!({"op": "undo"})], true).unwrap();
        let saved = room.seq;
        room.saved_through(saved);
        assert_eq!(room.take_back_own("assist:ana", &kept).unwrap(), [""; 0], "{gone}");
        assert_eq!(cells(&room, "One!A1:C5"), before, "{gone}");
    }
}

/// The engine gives a sheet added again the id of one that went.
#[test]
fn another_sheet_with_the_id_of_one_that_went_is_not_written() {
    let mut room = room();
    room.edit("ana", &[json!({"op": "addSheet"})], true).unwrap();
    room.edit(
        "ana",
        &[json!({"op": "input", "sheet": 2, "row": 1, "column": 1, "value": "old"})],
        true,
    )
    .unwrap();
    let kept = assist(
        &mut room,
        &[json!({"op": "input", "sheet": 2, "row": 1, "column": 1, "value": "new"})],
    );
    room.edit("ana", &[json!({"op": "undo"})], true).unwrap();
    room.edit("ana", &[json!({"op": "undo"})], true).unwrap();
    room.edit("ana", &[json!({"op": "redo"})], true).unwrap();
    assert_eq!(
        room.take_back_own("assist:ana", &kept).unwrap(),
        ["a sheet that is no longer there"]
    );
    let name = room.sheet_name(2).unwrap();
    assert_eq!(cells(&room, &format!("{name}!A1")), json!([[""]]));
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

/// What each cell holds, by its sheet's place, row and column.
fn held(room: &Room) -> std::collections::BTreeMap<(usize, usize, usize), String> {
    let mut held = std::collections::BTreeMap::new();
    for (sheet, worksheet) in room.model().workbook.worksheets.iter().enumerate() {
        let read = cells(room, &format!("{}!A1:M30", worksheet.get_name()));
        for (r, row) in read.as_array().unwrap().iter().enumerate() {
            for (c, cell) in row.as_array().unwrap().iter().enumerate() {
                if cell != "" {
                    held.insert((sheet, r, c), cell.as_str().unwrap().to_string());
                }
            }
        }
    }
    held
}

/// Edits of three at random, then each of the agent's taken back: a value of it that stays is told of, another's is never
/// changed, and a room that follows the log comes to the same.
#[test]
fn whatever_came_after_nothing_is_left_without_a_word() {
    for seed in 1..=300_u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut room = room();
        let (mut kept, mut wrote) = (Vec::new(), 0);
        for _ in 0..6 + dice.roll(8) {
            let sheets = room.model().workbook.worksheets.len() as u64;
            let (sheet, row, column) = (dice.roll(sheets), 1 + dice.roll(6), 1 + dice.roll(4));
            let (height, width) = (1 + dice.roll(3), 1 + dice.roll(3));
            let who = ["ana", "otto", "assist:ana"][usize::try_from(dice.roll(3)).unwrap()];
            if who == "assist:ana" {
                let edit = kept.len();
                let rows: Vec<Vec<String>> = (0..height)
                    .map(|_| {
                        let cell = |_| {
                            wrote += 1;
                            format!("k{edit}-{wrote}")
                        };
                        (0..width).map(cell).collect()
                    })
                    .collect();
                let mut ops = vec![json!({"op": "paste", "sheet": sheet, "row": row, "column": column, "rows": rows})];
                if dice.roll(4) == 0 {
                    ops.insert(
                        0,
                        json!({"op": "insertRows", "sheet": sheet, "row": 1 + dice.roll(5), "count": 1}),
                    );
                }
                kept.push((edit, assist(&mut room, &ops)));
                continue;
            }
            let op = match dice.roll(14) {
                0 | 1 => json!({"op": "insertRows", "sheet": sheet, "row": row, "count": height}),
                2 | 3 => json!({"op": "deleteRows", "sheet": sheet, "row": row, "count": 1}),
                4 => json!({"op": "insertColumns", "sheet": sheet, "column": column, "count": 1}),
                5 => json!({"op": "deleteColumns", "sheet": sheet, "column": column, "count": 1}),
                6 => json!({"op": "moveSheet", "sheet": sheet, "to": dice.roll(sheets)}),
                7 => json!({"op": "addSheet"}),
                8 => {
                    json!({"op": "clear", "sheet": sheet, "row": row, "column": column, "width": width, "height": height})
                }
                9 | 10 => json!({"op": "undo"}),
                11 => json!({"op": "redo"}),
                _ => {
                    json!({"op": "input", "sheet": sheet, "row": row, "column": column, "value": format!("{who}{seed}")})
                }
            };
            let _ = room.edit(who, &[op], true);
        }
        if dice.roll(3) == 0 {
            let saved = room.seq;
            room.saved_through(saved);
        }
        while !kept.is_empty() {
            let (edit, kept) = kept.remove(usize::try_from(dice.roll(kept.len() as u64)).unwrap());
            let before = held(&room);
            let Ok(left) = room.take_back_own("assist:ana", &kept) else {
                continue;
            };
            if room.own_log().last().unwrap().kind == log::UNDO {
                continue;
            }
            let (after, own) = (held(&room), format!("k{edit}-"));
            let told = left.iter().any(|text| !text.starts_with("the rows"));
            for (cell, was) in &before {
                if after.get(cell) == Some(was) {
                    assert!(!was.starts_with(&own) || told, "seed {seed}: {was} at {cell:?} is left");
                } else {
                    assert!(
                        was.starts_with(&own),
                        "seed {seed}: {was} at {cell:?} was not the edit's"
                    );
                }
            }
            let filled = after.keys().find(|cell| !before.contains_key(cell));
            assert!(filled.is_none(), "seed {seed}: {filled:?} held nothing");
        }
    }
}
