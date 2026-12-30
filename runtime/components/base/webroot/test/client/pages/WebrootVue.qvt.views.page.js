/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The form-list views in the page. lv is moqui.listViews from /js/WebrootVue.qvt.js.
// The library starts the app only when #moqui-config, Vue and Quasar are all present.
"use strict";

const lv = moqui.listViews;
const CHICAGO = "America/Chicago";

test("the views offered are those named that have an element, else the list and each element there is", () => {
    assert.deepEqual(lv.views("board,list,calendar", {}, {}), ["board", "list", "calendar"]);
    assert.deepEqual(lv.views("list,calendar,board", {}, null), ["list", "board"], "calendar has no element");
    assert.deepEqual(lv.views(["calendar", "calendar", "list"], null, {}), ["calendar", "list"]);
    assert.deepEqual(lv.views("", {}, {}), ["list", "board", "calendar"]);
    assert.deepEqual(lv.views([], null, {}), ["list", "calendar"]);
    assert.deepEqual(lv.views("pivot", {}, null), ["list", "board"]);
    assert.deepEqual(lv.list(" a, b ,,c"), ["a", "b", "c"]);
    assert.equal(lv.isStatusField("statusId"), true);
    assert.equal(lv.isStatusField("workEffortStatusId"), true);
    assert.equal(lv.isStatusField("stage"), false);
});

test("a board has the known columns in order, then a column for each other value, with counts, sums and the cards moved", () => {
    const rows = [
        { exampleId: "E1", statusId: "EXST_DEFINED", statusId_display: "Defined", size: "3" },
        { exampleId: "E2", statusId: "EXST_IN_DESIGN", size: 2 },
        { exampleId: "E3", statusId: "EXST_DEFINED", size: "1.5" },
        { exampleId: "E4", statusId: "OTHER", statusId_display: "Other one", size: null },
        { exampleId: "E5", statusId: null }
    ];
    const items = rows.map((row, index) => ({ index, row }));
    const known = [{ value: "EXST_IN_DESIGN", label: "In Design", color: "grey-7" }, { value: "EXST_DEFINED", label: "Defined", color: "primary" },
        { value: "EXST_APPROVED", label: "Approved", color: "primary" }];
    const board = { groupField: "statusId", sumField: "size" };
    const columns = lv.boardColumns(items, board, known, {});
    assert.deepEqual(columns.map((column) => column.value), ["EXST_IN_DESIGN", "EXST_DEFINED", "EXST_APPROVED", "OTHER", ""]);
    assert.deepEqual(columns.map((column) => column.count), [1, 2, 0, 1, 1]);
    assert.deepEqual(columns.map((column) => column.sum), [2, 4.5, 0, 0, 0]);
    assert.equal(columns[3].label, "Other one", "a value not known takes the rows' text");
    assert.equal(columns[4].label, "None");
    assert.equal(columns[1].color, "primary");
    // a card moved to Approved, until the list loads again
    const moved = lv.boardColumns(items, board, known, { 1: { group: "EXST_APPROVED" } });
    assert.deepEqual(moved.map((column) => column.items.map((item) => item.row.exampleId)), [[], ["E1", "E3"], ["E2"], ["E4"], ["E5"]]);
    // column-order picks the columns and their order; labels from the known columns, else the rows; a value outside the order
    // takes the label and color the server sent for it (a status's description), not its id
    const ordered = lv.boardColumns(items, { groupField: "statusId", columnOrder: "EXST_DEFINED, OTHER" }, known, {});
    assert.deepEqual(ordered.map((column) => column.value + ":" + column.label), ["EXST_DEFINED:Defined", "OTHER:Other one", "EXST_IN_DESIGN:In Design", ":None"]);
    assert.equal(ordered[2].color, "grey-7");
    // no known columns: the values in the order of the rows
    assert.deepEqual(lv.boardColumns(items, { groupField: "statusId" }, null, {}).map((column) => column.value), ["EXST_DEFINED", "EXST_IN_DESIGN", "OTHER", ""]);
    // column-labels: a column it names takes its title (an empty column too, and a value only the rows have), an empty title
    // keeps the description; as an object, or value:title text (a server-static screen's expression)
    const titled = { groupField: "statusId", columnOrder: "EXST_APPROVED,EXST_DEFINED", columnLabels: { EXST_APPROVED: "Released", EXST_DEFINED: "", OTHER: "Odd" } };
    assert.deepEqual(lv.boardColumns(items, titled, known, {}).map((column) => column.value + ":" + column.label),
        ["EXST_APPROVED:Released", "EXST_DEFINED:Defined", "EXST_IN_DESIGN:In Design", "OTHER:Odd", ":None"]);
    assert.deepEqual(lv.labels("EXST_APPROVED: Released, OTHER:Odd: two,BLANK:"), { EXST_APPROVED: "Released", OTHER: "Odd: two" });
    assert.deepEqual(lv.labels(new Map([["A", "Ay"]])), { A: "Ay" });
    assert.deepEqual(lv.labels(["A:Ay", ["B", "Bee"], ["C", ""]]), { A: "Ay", B: "Bee" });
    assert.deepEqual(lv.labels(null), {});
    // a value that names an Object member is a column of its own, titled only when column-labels names it
    const members = [{ statusId: "constructor" }, { statusId: "toString" }, { statusId: "constructor" }].map((row, index) => ({ index, row }));
    assert.deepEqual(lv.boardColumns(members, { groupField: "statusId", columnLabels: { toString: "Text" } }, null, {})
        .map((column) => column.value + ":" + column.label + ":" + column.count), ["constructor:constructor:2", "toString:Text:1"]);
});

test("a click on a control of a card (a link, a button, a field, an in-place edit) is the control's, not the card's", () => {
    // a minimal element: its tag, classes, attributes and parent, with closest and contains over that chain
    const el = (tag, classes, attrs, parent) => {
        const node = { tagName: tag.toUpperCase(), classList: classes || [], attrs: attrs || {}, parentElement: parent || null };
        const matches = (at, selector) => selector.split(",").map((part) => part.trim()).some((part) => {
            if (/^[a-z]+$/.test(part)) return at.tagName === part.toUpperCase();
            if (part.startsWith(".")) return at.classList.includes(part.slice(1));
            const attr = /^\[([a-z-]+)(?:='([^']*)')?\]$/.exec(part);
            return !!attr && Object.prototype.hasOwnProperty.call(at.attrs, attr[1]) && (attr[2] === undefined || at.attrs[attr[1]] === attr[2]);
        });
        node.closest = (selector) => { for (let at = node; at; at = at.parentElement) if (matches(at, selector)) return at; return null; };
        node.contains = (other) => { for (let at = other; at; at = at.parentElement) if (at === node) return true; return false; };
        return node;
    };
    const board = el("div", ["m-board"]);
    const card = el("div", ["m-board-card"], {}, board);
    const body = el("div", ["m-card-field"], {}, card);
    const editable = el("span", ["editable-label", "cursor-pointer"], {}, body);
    const shown = el("span", [], {}, editable);
    const plain = el("span", ["m-card-value"], {}, body);
    const titleLink = el("a", ["m-link-text"], { href: "/x" }, el("div", ["m-card-title"], {}, card));
    const chip = el("div", ["q-chip", "q-chip--clickable"], {}, body);
    const marked = el("div", [], { "data-card-control": "" }, body);
    assert.equal(lv.onControl(shown, card), true, "the text inside an in-place edit");
    assert.equal(lv.onControl(editable, card), true);
    assert.equal(lv.onControl(titleLink, card), true, "the title link follows itself");
    assert.equal(lv.onControl(chip, card), true);
    assert.equal(lv.onControl(marked, card), true);
    assert.equal(lv.onControl(plain, card), false, "plain text opens the card");
    assert.equal(lv.onControl(card, card), false);
    // a control around the board is not the card's
    board.parentElement = el("label", [], {}, null);
    assert.equal(lv.onControl(plain, card), false);
    assert.equal(lv.onControl(null, card), false);
});

test("range-find: the days each mode shows, the finds of those days, and the rows they answer as the calendar's items", () => {
    const oct19 = lv.dayOf(2026, 10, 19);
    // a Monday; the week from Sunday (0)
    assert.deepEqual(lv.visibleDays("day", oct19, 0), { first: oct19, last: oct19 });
    assert.deepEqual(lv.visibleDays("week", oct19, 0), { first: lv.dayOf(2026, 10, 18), last: lv.dayOf(2026, 10, 24) });
    assert.deepEqual(lv.visibleDays("month", oct19, 0), { first: lv.dayOf(2026, 9, 27), last: lv.dayOf(2026, 10, 31) });
    assert.deepEqual(lv.visibleDays("list", oct19, 0), { first: lv.dayOf(2026, 10, 1), last: lv.dayOf(2026, 10, 31) });
    // a day wider on each side, in the user's zone, as epoch millis; with an end field what overlaps and what starts in the days
    const days = { first: oct19, last: oct19 };
    const from = String(lv.millis(oct19 - 1, 0, CHICAGO));
    const thru = String(lv.millis(oct19 + 2, 0, CHICAGO) - 1);
    assert.equal(from, String(Date.UTC(2026, 9, 18, 5)), "midnight in Chicago (CDT) the day before");
    assert.deepEqual(lv.rangeFinds({ startField: "start", endField: "thru" }, days, CHICAGO), [
        { pageNoLimit: "true", start_thru: thru, thru_from: from },
        { pageNoLimit: "true", start_from: from, start_thru: thru }
    ]);
    assert.deepEqual(lv.rangeFinds({ startField: "start" }, days, CHICAGO), [{ pageNoLimit: "true", start_from: from, start_thru: thru }]);
    // the rows of both finds once each; a row on the list's page is its item (its card slot), another gets an index of its own
    const page = [{ index: 0, row: { taskId: "T1", name: "On the page", start: "1760882400000" } }];
    const lists = [
        [{ taskId: "T1", name: "On the page (as found)", start: 1760882400000 }, { taskId: "T7", name: "Next month", start: 1763560800000 }],
        [{ taskId: "T7", name: "Next month", start: 1763560800000 }, { taskId: "T8", name: "No end" }, { _moquiRowType: "total" }]
    ];
    const items = lv.rangeItems(page, lists, ["taskId"]);
    assert.deepEqual(items.map((item) => item.index + ":" + item.row.name), ["0:On the page", "100000:Next month", "100001:No end"]);
    assert.equal(items[0], page[0]);
    // without key fields a row is known by its values
    assert.equal(lv.rangeItems([], [[{ a: 1 }, { a: 1 }, { a: 2 }]], []).length, 2);
});

test("a row's text is its display text, else its value; numbers read from text; key fields as parameters", () => {
    assert.equal(lv.text({ a: "X", a_display: "Shown" }, "a"), "Shown");
    assert.equal(lv.text({ a: "X", a_display: "" }, "a"), "X");
    assert.equal(lv.text({ a: 0 }, "a"), "0");
    assert.equal(lv.text(null, "a"), "");
    assert.equal(lv.number("1,234.50"), 1234.5);
    assert.equal(lv.number("x"), 0);
    assert.deepEqual(lv.keyParams({ exampleId: "E1", other: 2, none: null }, "exampleId,none"), { exampleId: "E1" });
});

test("a value's color is the map's, else one of the brand palette by its hash, the same every time", () => {
    assert.equal(lv.colorOf("A", { A: "negative" }), "negative");
    const color = lv.colorOf("EXT_MADE_UP", null);
    assert.ok(lv.palette.includes(color));
    assert.equal(lv.colorOf("EXT_MADE_UP", {}), color);
    assert.equal(lv.colorOf("", null), "grey-7");
    assert.equal(lv.lightColor("warning"), true);
    assert.equal(lv.lightColor("primary"), false);
});

test("a time stamp is the wall clock of the user's zone, and a wall clock time is a time stamp again, over daylight saving", () => {
    const millis = Date.UTC(2026, 9, 19, 15, 30);
    assert.deepEqual(lv.wall(millis, CHICAGO), { day: lv.dayOf(2026, 10, 19), minutes: 10 * 60 + 30 });
    assert.deepEqual(lv.wall(millis, "UTC"), { day: lv.dayOf(2026, 10, 19), minutes: 15 * 60 + 30 });
    assert.equal(lv.millis(lv.dayOf(2026, 10, 19), 630, CHICAGO), millis);
    // after the change back to standard time (Nov 1, 2026): six hours behind
    assert.equal(lv.millis(lv.dayOf(2026, 11, 2), 9 * 60, CHICAGO), Date.UTC(2026, 10, 2, 15, 0));
    // a night of the change: midnight before, noon after
    assert.equal(lv.millis(lv.dayOf(2026, 11, 1), 0, CHICAGO), Date.UTC(2026, 10, 1, 5, 0));
    assert.equal(lv.millis(lv.dayOf(2026, 11, 1), 12 * 60, CHICAGO), Date.UTC(2026, 10, 1, 18, 0));
    assert.equal(lv.dayKey(lv.dayOf(2026, 2, 28) + 1), "2026-03-01");
    assert.equal(lv.ymd(lv.dayOf(2026, 10, 19)).dow, 1, "a Monday");
});

test("a row's value as a time: epoch millis, a date only, a wall clock text, or nothing", () => {
    assert.deepEqual(lv.parseTime(String(Date.UTC(2026, 9, 19, 15, 30)), CHICAGO), { day: lv.dayOf(2026, 10, 19), minutes: 630, dateOnly: false });
    assert.deepEqual(lv.parseTime("2026-10-21", CHICAGO), { day: lv.dayOf(2026, 10, 21), minutes: 0, dateOnly: true });
    assert.deepEqual(lv.parseTime("2026-10-21 08:15:00.0", CHICAGO), { day: lv.dayOf(2026, 10, 21), minutes: 495, dateOnly: false });
    assert.deepEqual(lv.parseTime("2026-10-21T08:15", CHICAGO), { day: lv.dayOf(2026, 10, 21), minutes: 495, dateOnly: false });
    assert.equal(lv.parseTime("", CHICAGO), null);
    assert.equal(lv.parseTime(null, CHICAGO), null);
    assert.equal(lv.parseTime("soon", CHICAGO), null);
    assert.equal(lv.timeOut(lv.dayOf(2026, 10, 19) * 1440 + 630, false, CHICAGO), String(Date.UTC(2026, 9, 19, 15, 30)));
    assert.equal(lv.timeOut(lv.dayOf(2026, 10, 19) * 1440 + 630, true, CHICAGO), "2026-10-19");
    assert.equal(lv.timeText(lv.dayOf(2026, 10, 19) * 1440 + 545, false), "2026-10-19 09:05");
    assert.equal(lv.timeText(lv.dayOf(2026, 10, 19) * 1440, true), "2026-10-19");
});

test("the events of a calendar: timed with an end or an hour long, all day by a date or the all-day field, moved and previewed", () => {
    const day = lv.dayOf(2026, 10, 19);
    const at = (h, m) => String(lv.millis(day, h * 60 + (m || 0), CHICAGO));
    const rows = [
        { id: "A", start: at(9), end: at(10, 30), name: "Standup", status: "S1", room: "R1" },
        { id: "B", start: at(13), end: null, name: "Lunch", room: "R2", room_display: "Room two" },
        { id: "C", start: "2026-10-21", end: "2026-10-22", name: "Offsite" },
        { id: "D", start: at(0), end: null, allDay: "Y", name: "Holiday" },
        { id: "E", start: null, name: "No date" },
        { _moquiRowType: "total" }
    ];
    const items = rows.map((row, index) => ({ index, row }));
    const cal = { startField: "start", endField: "end", titleField: "name", colorField: "status", allDayField: "allDay", resourceField: "room", colors: { S1: "warning" } };
    const events = lv.events(items, cal, CHICAGO, {}, null);
    assert.deepEqual(events.map((ev) => ev.row.id), ["D", "A", "B", "C"]);
    const byId = {};
    events.forEach((ev) => { byId[ev.row.id] = ev; });
    assert.deepEqual([byId.A.start, byId.A.end, byId.A.allDay], [day * 1440 + 540, day * 1440 + 630, false]);
    assert.equal(byId.B.end - byId.B.start, 60, "no end: an hour");
    assert.deepEqual([byId.C.allDay, byId.C.start, byId.C.end, byId.C.startDateOnly], [true, (day + 2) * 1440, (day + 4) * 1440, true], "the last day is in");
    assert.deepEqual([byId.D.allDay, byId.D.end - byId.D.start], [true, 1440]);
    assert.equal(byId.A.color, "warning");
    assert.ok(lv.palette.includes(byId.B.color) || byId.B.color === "grey-7");
    assert.equal(byId.A.resource, "R1");
    // moved, then a drag's preview on top
    const moved = lv.events(items, cal, CHICAGO, { 0: { start: day * 1440 + 600, end: day * 1440 + 690, resource: "R2" } }, { index: 1, start: day * 1440 + 900, end: day * 1440 + 930 });
    const movedA = moved.find((ev) => ev.row.id === "A");
    const previewB = moved.find((ev) => ev.row.id === "B");
    assert.deepEqual([movedA.start, movedA.end, movedA.resource], [day * 1440 + 600, day * 1440 + 690, "R2"]);
    assert.deepEqual([previewB.start, previewB.end], [day * 1440 + 900, day * 1440 + 930]);
});

test("overlapping events share a group's lanes; one after them starts a new group", () => {
    const places = lv.layoutDay([
        { id: "a", start: 540, end: 600 }, { id: "b", start: 570, end: 660 }, { id: "c", start: 600, end: 630 }, { id: "d", start: 700, end: 760 }
    ]);
    const of = (id) => places.find((place) => place.ev.id === id);
    assert.deepEqual([of("a").lane, of("a").lanes], [0, 2]);
    assert.deepEqual([of("b").lane, of("b").lanes], [1, 2]);
    assert.deepEqual([of("c").lane, of("c").lanes], [0, 2], "c takes a's lane once a ends");
    assert.deepEqual([of("d").lane, of("d").lanes], [0, 1]);
    assert.deepEqual(lv.layoutDay([]), []);
});

test("a month's weeks from the week of its first day, the first day of the week from the language, and shifts", () => {
    const anchor = lv.dayOf(2026, 10, 19);
    const sunday = lv.monthWeeks(anchor, 0);
    assert.equal(sunday.length, 5);
    assert.equal(lv.dayKey(sunday[0][0]), "2026-09-27");
    assert.equal(lv.dayKey(sunday[4][6]), "2026-10-31");
    const monday = lv.monthWeeks(anchor, 1);
    assert.equal(lv.dayKey(monday[0][0]), "2026-09-28");
    assert.equal(lv.dayKey(lv.weekStart(anchor, 1)), "2026-10-19");
    assert.equal(lv.dayKey(lv.shift(lv.dayOf(2026, 1, 31), "month", 1)), "2026-02-28");
    assert.equal(lv.dayKey(lv.shift(lv.dayOf(2026, 12, 15), "month", 1)), "2027-01-15");
    assert.equal(lv.dayKey(lv.shift(anchor, "week", -1)), "2026-10-12");
    assert.equal(lv.dayKey(lv.shift(anchor, "day", 1)), "2026-10-20");
    assert.equal(lv.snap(37, 15), 30);
    assert.equal(lv.snap(38, 15), 45);
});

test("a move posts the key fields, the transition's parameters and the new start and end as the row had them", () => {
    const day = lv.dayOf(2026, 10, 19);
    const cal = { startField: "fromDate", endField: "thruDate", resourceField: "facilityId", keyFields: ["workEffortId"], parameters: { projectId: "P1" } };
    const timed = { row: { workEffortId: "W1", facilityId: "R1" }, startDateOnly: false, endDateOnly: false, resource: "R1" };
    assert.deepEqual(lv.moveParams(timed, cal, CHICAGO, { start: day * 1440 + 600, end: day * 1440 + 660, resource: "R2" }), {
        projectId: "P1", workEffortId: "W1", fromDate: String(Date.UTC(2026, 9, 19, 15, 0)), thruDate: String(Date.UTC(2026, 9, 19, 16, 0)), facilityId: "R2"
    });
    // the same resource is not posted; a date-only event posts its first and last day
    const dated = { row: { workEffortId: "W2" }, startDateOnly: true, endDateOnly: true, resource: "R1" };
    assert.deepEqual(lv.moveParams(dated, cal, CHICAGO, { start: (day + 1) * 1440, end: (day + 3) * 1440, resource: "R1" }), {
        projectId: "P1", workEffortId: "W2", fromDate: "2026-10-20", thruDate: "2026-10-21"
    });
    // other parameter names
    const named = lv.moveParams(timed, Object.assign({}, cal, { endField: null, startParameter: "estimatedStartDate" }), "UTC", { start: day * 1440, end: day * 1440 + 60 });
    assert.deepEqual(Object.keys(named).sort(), ["estimatedStartDate", "projectId", "workEffortId"]);
});

test("the list views component's template compiles and declares the slots and props the macros write", () => {
    const comp = moqui.qvt.components["m-list-views"];
    assert.ok(comp, "m-list-views is a component");
    const props = Object.keys(comp.props);
    ["views", "rows", "board", "calendar", "formLocation", "reload", "view", "infoUrl"].forEach((name) => assert.ok(props.includes(name), name));
    assert.ok(/card_' \+ item\.index/.test(comp.template) || comp.template.indexOf("'card_' + item.index") >= 0);
    assert.ok(comp.template.indexOf('name="card"') >= 0);
});

test("a board grouped by another of its group-fields takes that field's columns and flow and none of the default's settings", () => {
    const board = { groupField: "statusId", columnOrder: ["A"], statusTypeId: "T", parameterName: "toStatus", columns: [{ value: "A" }], flow: { A: ["B"] },
        groups: [{ field: "statusId", label: "Status" }, { field: "ownerId", label: "Owner" }, { field: "sprintStatusId", label: "Sprint", columns: [{ value: "S1" }], flow: {} }] };
    assert.equal(lv.boardFor(board, ""), board);
    assert.equal(lv.boardFor(board, "statusId"), board);
    assert.equal(lv.boardFor(board, "nope"), board, "a field that is not a group");
    const owner = lv.boardFor(board, "ownerId");
    assert.equal(owner.groupField, "ownerId");
    assert.deepEqual([owner.columns, owner.flow, owner.columnOrder, owner.statusTypeId, owner.parameterName], [null, null, [], null, null]);
    assert.deepEqual(lv.boardFor(board, "sprintStatusId").columns, [{ value: "S1" }]);
    const rows = [{ exampleId: "E1", ownerId: "ann" }, { exampleId: "E2", ownerId: "bo" }, { exampleId: "E3", ownerId: "ann" }];
    const columns = lv.boardColumns(rows.map((row, index) => ({ index, row })), owner, owner.columns || [], {});
    assert.deepEqual(columns.map((column) => column.value + ":" + column.count), ["ann:2", "bo:1"]);
});

test("the find of a views request leaves out the paging, the client's keys and a tree's parent field with its operators", () => {
    const shown = { exampleName: "plan", statusId: "A", pageIndex: "2", pageSize: "20", view: "tree", peekId: "E1", treeLevel: "2", parentId: "X", parentId_op: "empty",
        parentIdent: "kept", moquiSessionToken: "t", empty: null };
    assert.deepEqual(lv.findParams(shown), { exampleName: "plan", statusId: "A", parentId: "X", parentId_op: "empty", parentIdent: "kept" });
    assert.deepEqual(lv.findParams(shown, ["parentId"]), { exampleName: "plan", statusId: "A", parentIdent: "kept" });
    // the rows of an answer: the list's, the first list, the answer itself
    assert.deepEqual(lv.answerRows({ other: [1], itemList: [2] }, "itemList"), [2]);
    assert.deepEqual(lv.answerRows({ count: 3, rows: [{ a: 1 }] }, "missing"), [{ a: 1 }]);
    assert.deepEqual(lv.answerRows([{ a: 1 }], "x"), [{ a: 1 }]);
    assert.deepEqual(lv.answerRows("text", "x"), []);
});

// The tree of the work breakdown of style-guide §3.15: P1 > (P4 > (P9, P11), P5), P2; X's parent is not known
const treeKnown = () => {
    const known = {};
    [["P1", ""], ["P4", "P1"], ["P9", "P4"], ["P11", "P4"], ["P5", "P1"], ["P2", ""], ["X", "GONE"]].forEach(([key, parent], order) => {
        known[key] = { key, row: { id: key, parentId: parent }, index: order, parent, muted: false, order };
    });
    return known;
};

test("a tree places its rows under their parents, depth first, a row whose parent is not known at the top", () => {
    const lt = moqui.listTree;
    const known = treeKnown();
    assert.equal(lt.keyOf({ id: 7, other: 1 }, ["id", "other"]), "7");
    const children = lt.childrenOf(known);
    assert.deepEqual(children[""], ["P1", "P2", "X"]);
    assert.deepEqual(children.P4, ["P9", "P11"]);
    assert.deepEqual(lt.missing(known), ["GONE"]);
    const open = { P1: true, P4: true };
    const shown = lt.visible(known, children, (key) => !!open[key], (key) => (key === "P4" ? ["more"] : []));
    assert.deepEqual(shown.map((entry) => (entry.kind === "row" ? entry.key + "@" + entry.level : entry.kind + ":" + entry.key)),
        ["P1@1", "P4@2", "P9@3", "P11@3", "more:P4", "P5@2", "P2@1", "X@1"]);
    assert.deepEqual([shown[1].posinset, shown[1].setsize, shown[6].posinset, shown[6].setsize], [1, 2, 2, 3]);
    // a loop of parents shows neither row and does not hang
    const loop = { A: { key: "A", parent: "B", order: 0 }, B: { key: "B", parent: "A", order: 1 } };
    assert.deepEqual(lt.visible(loop, lt.childrenOf(loop), () => true), []);
    assert.equal(lt.within(known, "P9", "P1"), true);
    assert.equal(lt.within(known, "P2", "P1"), false);
    // the indent: 20 px a level to the sixth, then the level shows; 12 px to the fourth on a phone
    assert.deepEqual([lt.indent(1).px, lt.indent(3).px, lt.indent(6).px, lt.indent(9).px, lt.indent(9).deep, lt.indent(6).deep], [0, 40, 100, 100, true, false]);
    assert.deepEqual([lt.indent(4, true).px, lt.indent(5, true).px, lt.indent(5, true).deep], [36, 36, true]);
    // Expand to level 2 opens the top rows that have children; all opens every one
    const has = (key) => (children[key] || []).length > 0;
    assert.deepEqual(lt.openTo(children, "1", has), {});
    assert.deepEqual(lt.openTo(children, "2", has), { P1: true });
    assert.deepEqual(lt.openTo(children, "all", has), { P1: true, P4: true });
});

test("a tree's moves are a new parent and a new previous sibling: indent, outdent, up, down and a drop", () => {
    const lt = moqui.listTree;
    const known = treeKnown();
    const children = lt.childrenOf(known);
    // Tab: under the sibling above, as its last child; the first child cannot
    assert.deepEqual(lt.move(known, children, "P5", "indent"), { parent: "P4", previous: "P11" });
    assert.equal(lt.move(known, children, "P4", "indent"), null);
    // Shift+Tab: to the grandparent, after the old parent; a top row cannot
    assert.deepEqual(lt.move(known, children, "P11", "outdent"), { parent: "P1", previous: "P4" });
    assert.deepEqual(lt.move(known, children, "P4", "outdent"), { parent: "", previous: "P1" });
    assert.equal(lt.move(known, children, "P2", "outdent"), null);
    // Alt+Up and Alt+Down among the siblings
    assert.deepEqual(lt.move(known, children, "P11", "up"), { parent: "P4", previous: "" });
    assert.deepEqual(lt.move(known, children, "P2", "up"), { parent: "", previous: "" });
    assert.deepEqual(lt.move(known, children, "P1", "down"), { parent: "", previous: "P2" });
    assert.equal(lt.move(known, children, "P11", "down"), null);
    assert.deepEqual(lt.place(known, children, "P11"), { parent: "P4", previous: "P9" });
    // a drop before, after or into a row; after an open row with children is its first child; not into its own branch
    assert.deepEqual(lt.drop(known, children, "P2", "P9", "before", false), { parent: "P4", previous: "" });
    assert.deepEqual(lt.drop(known, children, "P2", "P11", "before", false), { parent: "P4", previous: "P9" });
    assert.deepEqual(lt.drop(known, children, "P2", "P9", "after", false), { parent: "P4", previous: "P9" });
    assert.deepEqual(lt.drop(known, children, "P2", "P4", "after", true), { parent: "P4", previous: "" });
    assert.deepEqual(lt.drop(known, children, "P2", "P4", "after", false), { parent: "P1", previous: "P4" });
    assert.deepEqual(lt.drop(known, children, "P9", "P5", "into", false), { parent: "P5", previous: "" });
    assert.deepEqual(lt.drop(known, children, "P2", "P4", "into", true), { parent: "P4", previous: "P11" });
    assert.equal(lt.drop(known, children, "P1", "P9", "into", false), null);
    assert.equal(lt.drop(known, children, "P4", "P4", "before", false), null);
    // a row placed at the top for a parent that is not known keeps that parent when it moves among the top rows
    assert.deepEqual(lt.drop(known, children, "P2", "X", "after", false), { parent: "GONE", previous: "X" });
});

test("a tree shows the moves made in it, and each posts its parent and the row before it as they are by its turn", () => {
    const lt = moqui.listTree;
    const known = treeKnown();
    const order = (rows) => lt.visible(rows, lt.childrenOf(rows), () => true).map((entry) => entry.key + entry.level).join(" ");
    const change = (key, target, rows) => Object.assign({ view: "tree", key, parent: target.parent, above: lt.above(rows, lt.childrenOf(rows), key, target) });
    const first = change("P5", { parent: "P4", previous: "P11" }, known);
    assert.deepEqual(first.above, ["P11", "P9"]);
    const once = lt.changed(known, [first]);
    const second = change("P2", { parent: "P4", previous: "P5" }, once);
    const twice = lt.changed(known, [first, second]);
    assert.deepEqual([order(known), order(once), order(twice)], ["P11 P42 P93 P113 P52 P21 X1", "P11 P42 P93 P113 P53 P21 X1", "P11 P42 P93 P113 P53 P23 X1"]);
    // nothing of the tree's, a row that is gone, and a move into its own branch
    assert.equal(lt.changed(known, [{ key: "P5", lane: "x", above: [] }]), known);
    assert.equal(order(lt.changed(known, [{ view: "tree", key: "P7", parent: "", above: [] }, { view: "tree", key: "P1", parent: "P9", above: [] }])), order(known));
    const cfg = { transition: "move", parameters: { hash: "h2" }, keyFields: ["id"], parentField: "parentId" };
    assert.deepEqual(lt.posts(second, once, cfg), { action: "move", params: { hash: "h2", id: "P2", parentId: "P4", previousSiblingId: "P5" } });
    assert.equal(lt.posts(second, known, cfg).params.previousSiblingId, "P11", "the row before it is not there");
    const bare = Object.assign({}, second, { above: ["P7"] });
    assert.deepEqual([lt.posts(bare, once, cfg).params.previousSiblingId, lt.posts(bare, once, cfg, true)], ["", null], "with rows of the parent that are not known it is not put first");
    // two rows named by their place have passed each other
    const named = (...keys) => Object.fromEntries(keys.map((key, order) => [key, { key, parent: "", order }]));
    const passed = lt.changed(named("P1", "@b1", "P2", "@b2"), [{ view: "tree", key: "@b1", parent: "", above: ["@b2"] }]);
    assert.deepEqual(lt.renamed(lt.placeKeys(passed), lt.placeKeys(named("P1", "P2", "@b1", "@b2"))), { "@b2": "@b1", "@b1": "@b2" });
    assert.deepEqual([lt.renamed(["@b1"], ["@b1"]), lt.renamed(["@b1"], [])], [{}, null]);
    const { P4, P2, ...others } = known;
    assert.deepEqual([lt.posts(second, Object.assign({ P2 }, others), cfg), lt.posts(second, Object.assign({ P4 }, others), cfg), lt.posts(second, once, { keyFields: ["id"] })], [null, null, null]);
});

test("the time since a moment is h:mm, past 24 hours as it is, 0:00 for one to come", () => {
    const start = Date.UTC(2026, 9, 21, 9, 0);
    assert.equal(moqui.elapsedText(start, start + 59 * 1000), "0:00");
    assert.equal(moqui.elapsedText(String(start), start + (2 * 60 + 5) * 60000 + 30000), "2:05");
    assert.equal(moqui.elapsedText(new Date(start), start + 26 * 3600000), "26:00");
    assert.equal(moqui.elapsedText(start + 60000, start), "0:00");
    assert.equal(moqui.elapsedText("2026-10-21T09:00:00Z", start + 61 * 60000), "1:01");
    assert.equal(moqui.elapsedText(null, start), "");
    assert.equal(moqui.elapsedText("soon", start), "");
});

test("the tree, its lead and the elapsed time are components, and the list views take a tree and a peek", () => {
    ["m-list-tree", "m-tree-lead", "m-elapsed"].forEach((name) => assert.ok(moqui.qvt.components[name], name));
    const views = moqui.qvt.components["m-list-views"];
    ["tree", "peek"].forEach((name) => assert.ok(Object.keys(views.props).includes(name), name));
    assert.deepEqual(lv.views("tree,list", null, null, {}), ["tree", "list"]);
    assert.deepEqual(lv.views("", null, null, {}), ["list", "tree"]);
    assert.deepEqual(lv.views("tree,list", null, null, null), ["list"]);
    const tree = moqui.qvt.components["m-list-tree"];
    assert.ok(tree.template.indexOf("'tree_' + entry.index") >= 0 && tree.template.indexOf('name="tree"') >= 0);
    assert.ok(tree.template.indexOf('role="treegrid"') >= 0 && tree.template.indexOf(":aria-level") >= 0);
});

test("a branch is as the user left it, open or closed; one the tree has not shown before is open when its rows are there, and asks for none", () => {
    const { methods } = moqui.qvt.components["m-list-tree"];
    const asked = [];
    const treeOf = (branches, openState) => {
        const known = {};
        const children = { "": Object.keys(branches) };
        Object.keys(branches).forEach((key) => { known[key] = { row: { kids: 1 } }; children[key] = branches[key]; branches[key].forEach((kid) => { known[kid] = { row: {} }; }); });
        const vm = { openState, level: "", prefKey: "T", known, placed: known, children, readChildren: children, loaded: {}, loading: {}, failed: {}, tree: { childCountField: "kids", childrenUrl: "/kids" }, fetchLevel(key) { asked.push(key); } };
        ["isOpen", "saveOpen", "setOpen", "fetchOpen", "short", "applyLevel", "hasChildren"].forEach((name) => { vm[name] = methods[name]; });
        return vm;
    };
    const open = (vm) => { vm.fetchOpen(); return Object.keys(vm.children).filter((key) => key && vm.isOpen(key)).join(); };
    const first = treeOf({ a: ["a1"], b: ["b1"], late: [] }, {});
    assert.deepEqual([open(first), asked], ["a,b", []]);
    first.setOpen("a", false);
    assert.deepEqual([open(first), asked], ["b", []]);
    first.setOpen("late", true);
    assert.deepEqual([asked.splice(0)[0], sessionStorage.getItem("moqui.T_tree")], ["late", '{"a":false,"late":true}']);
    // another record in the same list, with a branch of the first
    const second = treeOf({ a: ["a1"], x: ["x1"], more: [] }, first.openState);
    assert.deepEqual([open(second), asked], ["x", []]);
    // a level closes what is under it
    Object.assign(second, { level: "1" }).applyLevel();
    assert.deepEqual([open(second), open(treeOf({ b: ["b1"], x: ["x1"] }, second.openState))], ["", "b"]);
});

test("Tab goes through a tree to the rest of the page, and moves a row only once it is clicked or reached with the arrows", () => {
    const tree = moqui.qvt.components["m-list-tree"];
    const box = document.createElement("div");
    box.innerHTML = '<button>before</button><div class="tree"><div data-tree-key="A" tabindex="0"></div><div data-tree-key="B" tabindex="-1"><button>in</button></div></div>';
    document.body.appendChild(box);
    const at = box.querySelector(".tree");
    const [rowA, rowB] = at.querySelectorAll("[data-tree-key]");
    const moves = [];
    const rows = ["A", "B"].map((key) => ({ kind: "row", key, level: 1, row: { key } }));
    const vm = { rows, canMove: true, inTree: false, moving: [], walk: 0, cursor: {}, $el: at, $emit() {}, $nextTick: (run) => run(), rowEl: (key) => (key === "A" ? rowA : rowB),
        moveBy: (key, how) => moves.push(key + " " + how) };
    ["focusRow", "focusEl", "rowOf", "useKey", "onRowClick", "onFocusIn"].forEach((name) => { vm[name] = tree.methods[name].bind(vm); });
    at.addEventListener("focusin", vm.onFocusIn);
    // whether the key was left to the browser
    const press = (el, key, shiftKey) => {
        const event = new KeyboardEvent("keydown", { key, shiftKey: !!shiftKey, cancelable: true });
        Object.defineProperty(event, "target", { value: el });
        tree.methods.onKey.call(vm, event);
        return !event.defaultPrevented;
    };
    box.querySelector("button").focus();
    rowA.focus();
    assert.ok(press(rowA, "Tab") && press(rowA, "Tab", true));
    assert.deepEqual(moves, []);
    // the arrows are of the tree, so Tab then is too, until Escape
    press(rowA, "ArrowDown");
    assert.equal(document.activeElement, rowB);
    assert.ok(!press(rowB, "Tab") && !press(rowB, "Tab", true));
    assert.deepEqual(moves, ["B indent", "B outdent"]);
    press(rowB, "Escape");
    assert.ok(press(rowB, "Tab"));
    // a click too, until the focus is in a control or elsewhere
    vm.onRowClick({ target: rowB, currentTarget: rowB }, rows[1]);
    assert.ok(!press(rowB, "Tab"));
    at.querySelector("button").focus();
    rowB.focus();
    assert.ok(press(rowB, "Tab"));
    assert.equal(moves.length, 3);
    // Enter that waited for a move opens its row where the user still is
    const { walk } = vm;
    let opened = 0;
    rowB.insertAdjacentHTML("beforeend", '<a href="#B">B</a>');
    rowB.querySelector("a").addEventListener("click", (event) => { event.preventDefault(); opened++; });
    vm.useKey("Enter", "B", walk);
    box.querySelector("button").focus();
    vm.useKey("Enter", "B", walk);
    assert.equal(opened, 1);
    // after a move with a key: the tree made anew has the row in focus that had it, once it shows it; after a drag it has not
    const draw = (shown, byKey) => { const made = Object.assign({}, vm, { rows: shown, $el: at, prefKey: "T", inTree: false, byKey, waits: [] }); made.focusRow = tree.methods.focusRow.bind(made); return made };
    const goes = (byKey) => { rowB.focus(); tree.beforeUnmount.call(draw(rows, byKey)); rowB.blur(); };
    goes(false);
    tree.methods.focusMoved.call(draw(rows));
    assert.equal(document.activeElement, document.body);
    goes(true);
    tree.methods.focusMoved.call(draw([rows[0]]));
    assert.equal(document.activeElement, document.body);
    const later = draw(rows);
    tree.methods.focusMoved.call(later);
    assert.ok(document.activeElement === rowB && later.inTree);
    box.remove();
});

// A taxonomy node may occur under several parents. The first key is the path occurrence; the record and original
// dated edge remain separate move parameters. This uses the existing view-tree protocol, without a second node model.
test('tree occurrence keys keep a shared record under two parents and move just the selected dated edge', () => {
    const lt = moqui.listTree;
    const rows = [
        {occurrenceId: 'A', parentOccurrenceId: '', categoryId: 'A'},
        {occurrenceId: 'B', parentOccurrenceId: '', categoryId: 'B'},
        {occurrenceId: 'A/C', parentOccurrenceId: 'A', categoryId: 'C', originalParentId: 'A', fromDate: '1000'},
        {occurrenceId: 'B/C', parentOccurrenceId: 'B', categoryId: 'C', originalParentId: 'B', fromDate: '2000'},
    ];
    const fields = ['occurrenceId', 'categoryId', 'originalParentId', 'fromDate'];
    const known = {};
    rows.forEach((row, index) => {
        const key = lt.keyOf(row, fields);
        known[key] = {key, row, parent: row.parentOccurrenceId, order: index, index};
    });
    const children = lt.childrenOf(known);
    assert.deepEqual(lt.visible(known, children, () => true).map(row => row.key), ['A', 'A/C', 'B', 'B/C']);
    assert.equal(known['A/C'].row.categoryId, known['B/C'].row.categoryId);
    let posted = null;
    const tree = moqui.qvt.components['m-list-tree'];
    const vm = {placed: known, children, tree: {keyFields: fields, parentField: 'parentOccurrenceId', transition: 'move'},
        setOpen() {}, change(change) {posted = lt.posts(change, known, this.tree)}};
    tree.methods.place.call(vm, 'A/C', {parent: 'B', previous: 'B/C'});
    assert.deepEqual(posted, {action: 'move', params: {occurrenceId: 'A/C', categoryId: 'C', originalParentId: 'A',
        fromDate: '1000', parentOccurrenceId: 'B', previousSiblingId: 'B/C'}});
    assert.equal(known['B/C'].row.originalParentId, 'B');
});

test('a tree move confirmation names the row and both parents, and cancellation changes nothing', async () => {
    const tree = moqui.qvt.components['m-list-tree'];
    const known = {A:{row:{name:'Applications'},parent:'',order:0},B:{row:{name:'Industries'},parent:'',order:1},
        X:{row:{name:'Services',id:'X'},parent:'A',order:2}};
    let message='',posted=0,opened=0;
    const saved=moqui.confirmAction;
    const vm={placed:known,children:moqui.listTree.childrenOf(known),tree:{confirmMove:true,columns:[{fields:['name']}],keyFields:['id'],parentField:'parent',transition:'move'},
        setOpen(){opened++},change(){posted++}};
    try {
        moqui.confirmAction=text=>{message=text;return Promise.resolve(false)};
        await tree.methods.place.call(vm,'X',{parent:'B',previous:''});
        assert.equal(message,'Move "Services" from "Applications" to "Industries"?');
        assert.equal(posted,0);assert.equal(opened,0);
        moqui.confirmAction=()=>Promise.resolve(true);
        await tree.methods.place.call(vm,'X',{parent:'B',previous:''});
        assert.equal(posted,1);assert.equal(opened,1);
    }finally{moqui.confirmAction=saved}
});

// F3 (plans/archive/MR-Upgrade-Framework.md): the row keys of a list, on a focused row only and last of all the keys. The rows are a
// roving tabindex; Up/Down and j/k move, Home/End, Enter opens the row-open-field's link (else the first to another screen),
// e edits (its field, else its dialog), Space selects, f goes to the find; the peek pane follows a row moved.
test("a list's row keys move, open, edit, select and find on a focused row, after every other key and never in a field", () => {
    const keymap = moqui.keymap;
    const lk = moqui.listKeys;
    const press = (key, target, extra) => Object.assign({ key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, target,
        preventDefault() { this.prevented = true; } }, extra);
    const host = document.createElement("div");
    host.className = "m-list-views";
    const row = (i, cells) => '<div class="tr" data-row="' + i + '" tabindex="' + (i ? "-1" : "0") + '">' + cells + "</div>";
    host.innerHTML = '<div class="q-table__container"><div class="form-list-nav-row"><span data-dialog-id="Orders_hdialog"><button>Find Options</button></span></div>' +
        '<div class="table q-table" id="Orders_table"><div class="thead"><div class="tr"><div class="th"><input id="h-find" type="text"></div></div></div>' +
        '<div class="tbody"><div class="tr first"><div class="td"><input id="first-in" type="text"></div></div>' +
        row(0, '<div class="td"><div class="q-checkbox" id="c0" role="checkbox"></div></div><div class="td"><a href="/qapps/app/Orders?statusId=X">filter</a></div>' +
            '<div class="td"><a href="/qapps/app/Party?partyId=P1">P1</a></div><div class="td"><div class="form-group" data-row-open><a href="/qapps/app/Order?orderId=O1">O1</a></div></div>' +
            '<div class="td"><input id="qty0" type="text"></div>') +
        row(1, '<div class="td"><div class="q-checkbox" id="c1" role="checkbox"></div></div><div class="td"><a href="/qapps/app/Orders/setFlag?orderId=O2">flag</a></div>' +
            '<div class="td"><a href="/qapps/app/Party?partyId=P2">P2</a></div><div class="td"><span data-dialog-id="Notes_1"><button>Notes</button></span>' +
            '<span data-dialog-id="Edit_1"><button>Edit</button></span></div>') +
        row(2, '<div class="td"><a href="/qapps/app/Orders?statusId=Z">only a filter</a></div>') +
        '<div class="tr m-total-row"><div class="td">9.00</div></div></div></div></div>';
    document.body.appendChild(host);
    const rows = Array.from(host.querySelectorAll(".tbody .tr[data-row]"));
    const clicked = [];
    host.addEventListener("click", (event) => {
        const el = event.target.closest("a, .q-checkbox, [data-dialog-id]");
        if (!el) return;
        event.preventDefault();
        clicked.push(el.getAttribute("href") || el.id || el.getAttribute("data-dialog-id"));
    });
    const moved = [];
    host.addEventListener("m-row-current", (event) => moved.push(Number(event.target.getAttribute("data-row"))));
    keymap.scopes.length = 0;
    keymap.screenDoc = document;
    const ran = [];
    const off = keymap.registerScope("global", [{ keys: "c", label: "Create", run: () => { ran.push("c"); } }, { keys: "]", label: "Next record", run: () => { ran.push("]"); } }]);
    const saved = moqui.webrootVue;
    moqui.webrootVue = { currentLinkPath: "/qapps/app/Orders" };
    try {
        // the rows with row keys: not the first, total or header row; the page has a list, so ? lists the keys
        assert.deepEqual(lk.rowsOf(rows[0]), rows);
        assert.equal(lk.rowOf(host.querySelector(".tr.first")), null);
        assert.equal(lk.rowOf(host.querySelector(".m-total-row")), null);
        assert.deepEqual(keymap.describe().filter((entry) => entry.scope === "list").map((entry) => entry.keys), ["↑ ↓  k j", "Home End", "Enter", "e", "Space", "f"]);
        // move: the focus, the roving tabindex and m-row-current; never past the ends, never to the total row
        rows[0].focus();
        assert.equal(keymap.handle(press("j", rows[0]), 1000), true);
        assert.equal(document.activeElement, rows[1]);
        assert.deepEqual(rows.map((el) => el.getAttribute("tabindex")), ["-1", "0", "-1"]);
        assert.equal(keymap.handle(press("ArrowDown", rows[1]), 1000), true);
        assert.equal(keymap.handle(press("ArrowDown", rows[2]), 1000), false, "the last row");
        assert.equal(keymap.handle(press("k", rows[2]), 1000), true);
        assert.equal(keymap.handle(press("Home", rows[1]), 1000), true);
        assert.equal(keymap.handle(press("ArrowUp", rows[0]), 1000), false, "the first row");
        assert.equal(keymap.handle(press("End", rows[0]), 1000), true);
        assert.equal(document.activeElement, rows[2]);
        assert.deepEqual(moved, [1, 2, 1, 0, 2]);
        // Enter: the row-open-field's link; else the first link to another screen (a transition of this screen is not one); a row of
        // filters alone, its first link
        keymap.handle(press("Enter", rows[0]), 2000);
        keymap.handle(press("Enter", rows[1]), 2000);
        keymap.handle(press("Enter", rows[2]), 2000);
        assert.deepEqual(clicked.splice(0), ["/qapps/app/Order?orderId=O1", "/qapps/app/Party?partyId=P2", "/qapps/app/Orders?statusId=Z"]);
        // Space selects; e edits: the row's field, else its edit dialog (by its name, before the first dialog); a row with neither, nothing
        assert.equal(keymap.handle(press(" ", rows[1]), 3000), true);
        assert.equal(keymap.handle(press("e", rows[0]), 3000), true);
        assert.equal(document.activeElement, document.getElementById("qty0"));
        assert.equal(keymap.handle(press("e", rows[1]), 3000), true);
        assert.equal(keymap.handle(press("e", rows[2]), 3000), false);
        assert.equal(keymap.handle(press(" ", rows[2]), 3000), false, "no selection on the row");
        assert.deepEqual(clicked.splice(0), ["c1", "Edit_1"]);
        // f: the find field of the head, else the Find Options dialog
        assert.equal(keymap.handle(press("f", rows[1]), 4000), true);
        assert.equal(document.activeElement, document.getElementById("h-find"));
        document.getElementById("h-find").remove();
        assert.equal(keymap.handle(press("f", rows[1]), 4000), true);
        assert.deepEqual(clicked.splice(0), ["Orders_hdialog"]);
        // never in a field of the row, nor from outside the list; a modifier is not a row key
        assert.equal(keymap.handle(press("j", document.getElementById("qty0")), 5000), false);
        assert.equal(keymap.handle(press("Enter", document.getElementById("qty0")), 5000), false);
        assert.equal(keymap.handle(press("j", document.body), 5000), false);
        assert.equal(keymap.handle(press("j", rows[0], { ctrlKey: true }), 5000), false);
        // every other key first: the shell's c and ], and a screen's own key (a lint warns of one on a row key)
        assert.equal(keymap.handle(press("c", rows[0]), 6000), true);
        assert.equal(keymap.handle(press("]", rows[0]), 6000), true);
        const shortcut = document.createElement("button");
        shortcut.setAttribute("data-shortcut", "e");
        shortcut.addEventListener("click", () => ran.push("screen e"));
        document.body.appendChild(shortcut);
        assert.equal(keymap.handle(press("e", rows[0]), 6000), true);
        shortcut.remove();
        assert.deepEqual(ran, ["c", "]", "screen e"]);
        assert.deepEqual(clicked, []);
        // a click or Tab that focuses a row makes it the one Tab comes back to, described by the hidden keys hint
        lk.rove(rows[1]);
        assert.deepEqual(rows.map((el) => el.getAttribute("tabindex")), ["-1", "0", "-1"]);
        const hint = document.getElementById(rows[1].getAttribute("aria-describedby"));
        assert.ok(hint && hint.hidden && /Enter opens/.test(hint.textContent));
        // after a list draws its rows again: exactly one 0, the focused row's, else the first's (a shorter list lost it)
        rows.forEach((el) => el.setAttribute("tabindex", "0"));
        rows[2].focus();
        lk.settle(host);
        assert.deepEqual(rows.map((el) => el.getAttribute("tabindex")), ["-1", "-1", "0"]);
        rows[2].blur();
        rows.forEach((el) => el.setAttribute("tabindex", "-1"));
        lk.settle(host);
        assert.deepEqual(rows.map((el) => el.getAttribute("tabindex")), ["0", "-1", "-1"]);
        // a row-open-field whose link posts (a hidden-form-link's button): Enter presses it
        const posting = document.createElement("div");
        posting.innerHTML = '<div class="table q-table"><div class="tbody"><div class="tr" tabindex="0"><div class="td"><a href="/qapps/app/Party?partyId=P9">P9</a></div>' +
            '<div class="td"><div class="form-group" data-row-open><form class="m-link-form"><button type="submit" id="read-open">Read</button></form></div></div></div></div></div>';
        host.appendChild(posting);
        const button = document.getElementById("read-open");
        button.addEventListener("click", (event) => { event.preventDefault(); clicked.push("read-open"); });
        assert.equal(lk.openLink(posting.querySelector(".tr"), "/qapps/app/Orders"), button);
        keymap.handle(press("Enter", posting.querySelector(".tr")), 7000);
        assert.deepEqual(clicked.splice(0), ["read-open"]);
        // held down (from a Remove whose row went, the focus is on the next row) it is the row's key and opens nothing
        assert.equal(keymap.handle(press("Enter", posting.querySelector(".tr"), { repeat: true }), 7100), true);
        assert.equal(keymap.handle(press("Enter", rows[0], { repeat: true }), 7200), true);
        assert.deepEqual(clicked.splice(0), []);
        // the peek pane follows the row moved (m-list-views), and its own Up and Down leave a focused row to the row keys
        const views = moqui.qvt.components["m-list-views"];
        const peeked = [];
        const vm = { peekShown: true, current: "list", $el: host, rows: [{ orderId: "O1" }, { orderId: "O2" }, { orderId: "O3" }],
            peekKeyOf: (r) => r.orderId, peekSelect: (key) => peeked.push(key) };
        views.methods.onRowCurrent.call(vm, { target: rows[2] });
        assert.deepEqual(peeked, ["O3"]);
        const up = press("ArrowUp", rows[2]);
        views.methods.onPeekKey.call(Object.assign({ peekKey: "O3", peekOrder: () => ["O1", "O2", "O3"] }, vm), up);
        assert.equal(up.prevented, undefined);
        assert.deepEqual(peeked, ["O3"]);
        views.methods.onRowCurrent.call(Object.assign({}, vm, { peekShown: false }), { target: rows[0] });
        assert.deepEqual(peeked, ["O3"], "no pane, nothing peeked");
        // what a form in the pane is answered with: the record peeked stays there, with a dialog to open again in the pane alone
        const done = [];
        const pane = { peekShown: true, peekKey: "O3", peek: { url: "/apps/app/Order", keyField: "orderId" }, reloadRows: () => done.push("list"),
            $refs: { pane: { load: (url) => done.push(url) } }, paneUrl: views.methods.paneUrl, keepPane: () => {}, $root: { getLinkPath: (url) => url.replace("/apps/", "/qapps/") } };
        const stays = (url) => views.methods.peekAnswer.call(pane, url);
        assert.deepEqual([stays("/apps/app/Order?orderId=O4"), stays("/apps/app/Orders?orderId=O3"), done.length], [false, false, 0]);
        assert.deepEqual([stays("/qapps/app/Order?orderId=O3"), stays("/qapps/app/Order?orderId=O3&_openDialog=Edit"), done],
            [true, true, ["list", "/apps/app/Order?orderId=O3&_openDialog=Edit&peek=true"]]);
        // a list that reads its own rows loads the pane too, with the parameters that it has now and no dialog of before; an in-place
        // edit answered without a screen has the rows read again, and nothing does when no pane shows
        done.length = 0;
        Object.assign(pane, { reload: () => {}, peek: { url: "/apps/app/Order", keyField: "orderId", parameters: { tab: "first" } } });
        pane.$refs.pane.curUrl = "/apps/app/Order?orderId=O3&tab=lines&_openDialog=Edit&peek=true";
        assert.deepEqual([stays("/qapps/app/Order?orderId=O3"), stays(""), done], [true, true, ["/apps/app/Order?orderId=O3&tab=lines&peek=true", "list", "list"]]);
        assert.equal(views.methods.peekAnswer.call(Object.assign({}, pane, { peekShown: false }), ""), false);
        // a list whose rows are the page's: the pane made anew by the page's load opens where it was
        const kept = [];
        const vm2 = Object.assign({}, pane, { reload: undefined, keepPane: (url) => kept.push(url) });
        assert.deepEqual([views.methods.peekAnswer.call(vm2, "", "x"), views.methods.peekAnswer.call(vm2, "/qapps/app/Order?orderId=O3")], [true, true]);
        assert.deepEqual(kept, ["/apps/app/Order?orderId=O3&tab=lines&peek=true", "/apps/app/Order?orderId=O3&tab=lines&peek=true"]);
    } finally {
        moqui.webrootVue = saved;
        keymap.screenDoc = null;
        off();
        host.remove();
    }
});

// Round 2 (plans/archive/MR-Upgrade-Framework.md): in a grid (role="grid", as the macros write the lists) the row the keys act on is
// aria-selected and the others are not, as the focus moves and after a list draws its rows again; Enter on a row with nothing to
// open or edit says so.
test("a grid's current row is aria-selected as the focus moves, and Enter on a row with nothing to open says so", () => {
    const keymap = moqui.keymap;
    const lk = moqui.listKeys;
    const host = document.createElement("div");
    const row = (i, cells) => '<div role="row" class="tr" tabindex="' + (i ? "-1" : "0") + '" aria-selected="' + (i ? "false" : "true") + '">' + cells + "</div>";
    host.innerHTML = '<div role="grid" class="table q-table"><div role="rowgroup" class="tbody">' +
        row(0, '<div role="gridcell" class="td"><a href="/qapps/app/Order?orderId=O1">O1</a></div>') +
        row(1, '<div role="gridcell" class="td">nothing here</div>') + "</div></div>";
    document.body.appendChild(host);
    const rows = Array.from(host.querySelectorAll(".tbody .tr"));
    const notes = [];
    const saved = moqui.webrootVue;
    moqui.webrootVue = { currentLinkPath: "/qapps/app/Orders", labels: { listNothingToOpen: "Nothing to open on this row" },
        addNotify(message) { notes.push(message); } };
    const press = (key, target) => ({ key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, target, preventDefault() {} });
    keymap.scopes.length = 0;
    try {
        rows[0].focus();
        assert.equal(keymap.handle(press("j", rows[0]), 1000), true);
        assert.deepEqual(rows.map((el) => el.getAttribute("aria-selected")), ["false", "true"]);
        // a list drawn again with two rows at 0: the focused one keeps it, and its aria-selected
        rows[0].setAttribute("tabindex", "0");
        lk.settle(host);
        assert.deepEqual(rows.map((el) => [el.getAttribute("tabindex"), el.getAttribute("aria-selected")]), [["-1", "false"], ["0", "true"]]);
        assert.equal(keymap.handle(press("Enter", rows[1]), 2000), true);
        assert.deepEqual(notes, ["Nothing to open on this row"]);
    } finally {
        moqui.webrootVue = saved;
        host.remove();
    }
});
