/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The lanes of a list (view-lanes) and the deepest level of a tree (view-tree max-level): the pure rules. ll is moqui.listLanes.
"use strict";

const ll = moqui.listLanes;
const lt = moqui.listTree;
const story = { keyFields: ["id"], laneField: "actor", titleField: "name", nextField: "next", laneOrder: "Buyer,Seller,Bank" };
const items = (rows) => rows.map((row, index) => ({ index, row }));
const step = (id, actor, next) => ({ id, actor, name: "Step " + id, next });

test("the steps are the rows with a key in the list's order, a divider is a line, and the lanes are the named ones and those the rows have", () => {
    const list = items([step("a", "Seller"), { id: "", name: "add one here" }, { id: "p", period: "The next day" }, step("b", "Carrier"), step("c", "Seller")]);
    const cfg = Object.assign({ dividerField: "period" }, story);
    const rows = ll.rows(list, cfg);
    assert.deepEqual(rows.map((row) => [row.key, row.number || row.divider]), [["a", 1], ["p", "The next day"], ["b", 2], ["c", 3]]);
    assert.deepEqual(ll.lanes(rows, cfg).map((lane) => lane.value + ":" + lane.count), ["Buyer:0", "Seller:2", "Bank:0", "Carrier:1"], "an empty lane that is named still shows");
    assert.deepEqual(ll.lanes(ll.rows(list, { keyFields: ["id"] }), { keyFields: ["id"] }).map((lane) => lane.count), [4], "no lane field: one lane");
    // moved here until the list loads again: its place and lane, and the numbers after it
    const moved = ll.rows(list, cfg, { key: "c", lane: "Bank", previous: "a" });
    assert.deepEqual(moved.map((row) => row.key + row.lane), ["aSeller", "cBank", "p", "bCarrier"]);
    assert.deepEqual(moved.filter((row) => !row.divider).map((row) => row.number), [1, 2, 3]);
    assert.equal(ll.rows(list, cfg, { key: "c", lane: "Bank", previous: "" })[0].key, "c");
});

test("the arrows come from next or previous, as a comma list, keys or maps, one for a pair and only between steps shown", () => {
    assert.deepEqual(ll.links(" b, c,,b"), [{ id: "b", label: "", dotted: false }, { id: "c", label: "", dotted: false }]);
    assert.deepEqual(ll.links([{ id: "b", label: "Reopen", style: "dotted" }, "c"]), [{ id: "b", label: "Reopen", dotted: true }, { id: "c", label: "", dotted: false }]);
    assert.deepEqual(ll.links(null), []);
    const cfg = Object.assign({ previousField: "before" }, story);
    const rows = ll.rows(items([step("a", "Buyer", "b,gone"), Object.assign(step("b", "Seller", "a"), { before: "a" }), Object.assign(step("c", "Seller"), { before: "a,c" })]), cfg);
    const pairs = (edits) => ll.arrows(rows, cfg, edits).map((arrow) => arrow.from + arrow.to + (arrow.up ? " up" : "") + (arrow.label ? " " + arrow.label : ""));
    assert.deepEqual(pairs(), ["ab", "ba up", "ac", "cc up"]);
    assert.deepEqual(pairs([{ from: "a", to: "b", action: "remove" }, { from: "b", to: "c", action: "add", label: "Then" }, { from: "a", to: "c", action: "update", label: "Or" }]),
        ["ba up", "ac Or", "cc up", "bc Then"], "a change made here shows until the list loads again");
});

// every piece of a path as [x1, y1, x2, y2], its corners cut
const pieces = (d) => {
    const points = d.match(/[MLQ][^MLQ]*/g).map((part) => part.slice(1).trim().split(/\s+/).map(Number)).map((numbers) => numbers.slice(-2));
    return points.slice(1).map((point, i) => points[i].concat(point));
};
// a drawing of rows with cards of 50 px, a line each, and what of it goes wrong: an arrow in a card, or two tracks on each other
const drawing = (list, width) => {
    const rows = ll.rows(items(list), story);
    const lanes = ll.lanes(rows, story);
    const plan = ll.plan(rows, lanes, ll.arrows(rows, story));
    const columns = ll.columns(plan, lanes.length, width);
    const boxes = {};
    let y = 20;
    rows.forEach((row) => { const h = Math.max(50, plan.need[row.key]); boxes[row.key] = { y, h }; y += h + 26; });
    return { rows, lanes, plan, columns, boxes, paths: ll.paths(plan, columns, boxes) };
};
const crossed = ({ rows, plan, columns, boxes, paths }) => paths.flatMap((path) => pieces(path.full).flatMap(([x1, y1, x2, y2]) => rows.filter((row) => {
    const lane = columns.lanes[plan.steps[row.key].lane];
    const box = boxes[row.key];
    return Math.max(x1, x2) > lane.x + 1 && Math.min(x1, x2) < lane.x + lane.w - 1 && Math.max(y1, y2) > box.y + 1 && Math.min(y1, y2) < box.y + box.h - 1;
}).map((row) => path.from + ">" + path.to + " in " + row.key)));

test("an arrow turns over the step it goes to when its lane is free there, else in the gutter beside it, and up on the other side", () => {
    const { plan, columns, paths } = drawing([step("a", "Buyer", "b,d"), step("b", "Seller", "c"), step("c", "Seller", "d,b"), step("d", "Seller", "a")], 900);
    const way = Object.fromEntries(plan.routes.map((route) => [route.arrow.from + route.arrow.to, route.out + " " + route.into]));
    assert.deepEqual(way, { ab: "right top", ad: "right left", bc: "bottom top", cd: "bottom top", cb: "left left", da: "left bottom" });
    assert.ok(columns.width <= 900 && columns.width > 896, "the lanes share the width there is");
    assert.ok(ll.columns(plan, 3, 300).width > 300 && ll.columns(plan, 3, 300).lanes.every((lane) => lane.w === ll.SIZE.laneMin), "and never less than their least");
    assert.deepEqual(paths.filter((path) => path.up).map((path) => path.from + path.to), ["cb", "da"]);
});

test("no arrow of a dense story crosses a card, its tracks are apart, and the arrows into one step share the last part", () => {
    // 55 steps in 8 lanes: each leads to the next, every fifth also far down, every seventh back up
    const actors = ["Buyer", "Seller", "Bank", "Carrier", "Broker", "Planner", "Picker", "Clerk"];
    const list = Array.from({ length: 55 }, (none, i) => step("s" + i, actors[(i * i + i) % 8 === 2 ? i % 8 : (i * 3) % 8],
        [i + 1, i % 5 ? 0 : i + 9, i % 7 ? 0 : Math.max(1, i - 11)].filter((to) => to && to < 55).map((to) => "s" + to).join(",")));
    const drawn = drawing(list, 1200);
    assert.equal(drawn.paths.length, drawn.plan.routes.length);
    assert.deepEqual(crossed(drawn), []);
    // of two trunks in one track of a gutter, one ends before the other starts
    const seen = {};
    drawn.plan.routes.forEach(({ trunk }) => { if (trunk.gutter !== null) seen[trunk.id] = trunk; });
    const trunks = Object.values(seen);
    trunks.forEach((one) => trunks.forEach((other) => {
        if (one !== other && one.gutter === other.gutter && one.into === other.into && one.track === other.track) assert.ok(one.high < other.low || other.high < one.low, one.id + " on " + other.id);
    }));
    drawn.plan.gutters.forEach((gutter, g) => assert.ok(drawn.columns.gutters[g].w >= (gutter.left + gutter.right) * ll.SIZE.track, "the gutter holds its tracks"));
    // the way into a step is drawn whole once, by the arrow from farthest away
    const both = drawing([step("a", "Buyer", "d"), step("b", "Buyer", "d"), step("c", "Seller", ""), step("d", "Seller", "")], 900);
    assert.deepEqual(both.paths.map((path) => [path.from, path.first]), [["a", true], ["b", false]]);
    assert.ok(both.paths[1].d.length < both.paths[1].full.length);
});

test("a step picked up goes a lane or a place at a time, its own place once, and is put after the row before it", () => {
    const rows = ll.rows(items([step("a", "Buyer"), step("b", "Seller"), step("c", "Buyer"), step("d", "Bank")]), story);
    const lanes = ll.lanes(rows, story);
    const go = (lift, ...keys) => keys.reduce((at, how) => ll.step(rows, 3, "b", at, how), lift);
    const own = { lane: 1, at: 1 };
    assert.deepEqual(go(own, "down"), { lane: 1, at: 3 });
    assert.deepEqual(go(own, "down", "up"), own);
    assert.deepEqual(go(own, "up", "up", "left", "left"), { lane: 0, at: 0 });
    assert.deepEqual(go(own, "last", "down", "right", "right"), { lane: 2, at: 4 });
    assert.deepEqual([0, 1, 2, 3, 4].map((at) => ll.previous(rows, "b", at)), ["", "a", "a", "c", "d"]);
    // the arrow keys between the steps: in order, and to the nearest in the next lane that has one
    assert.deepEqual(["up", "down", "left", "right"].map((how) => ll.beside(rows, lanes, "b", how)), ["a", "c", "a", "d"]);
    assert.equal(ll.beside(rows, lanes, "d", "down"), "");
    // where a pointer is
    const columns = { lanes: [{ x: 20, w: 100 }, { x: 160, w: 100 }], gutters: [{ x: 0, w: 20 }, { x: 120, w: 40 }, { x: 260, w: 20 }] };
    const boxes = { a: { y: 0, h: 40 }, b: { y: 60, h: 40 }, c: { y: 120, h: 40 }, d: { y: 180, h: 40 } };
    assert.deepEqual([[10, 5], [138, 30], [145, 90], [400, 400]].map(([x, y]) => ll.placeAt(rows, columns, boxes, x, y)), [{ lane: 0, at: 0 }, { lane: 0, at: 1 }, { lane: 1, at: 2 }, { lane: 1, at: 4 }]);
});

test("a tree with a deepest level moves no row, nor what is under it, past it, and with none it moves as before", () => {
    const { known, children } = (() => {
        const rows = [["a"], ["b"], ["b1", "b"], ["c"]].map(([key, parent]) => ({ key, parent: parent || "" }));
        const known = {};
        const children = { "": [] };
        rows.forEach((row) => { known[row.key] = row; (children[row.parent] = children[row.parent] || []).push(row.key); });
        return { known, children };
    })();
    assert.equal(lt.move(known, children, "c", "indent", 1), null);
    assert.deepEqual(lt.move(known, children, "c", "up", 1), { parent: "", previous: "a" });
    assert.deepEqual(lt.move(known, children, "c", "indent", 2), { parent: "b", previous: "b1" });
    assert.equal(lt.move(known, children, "b", "indent", 2), null, "its child would be on the third level");
    assert.deepEqual(lt.move(known, children, "b", "indent"), { parent: "a", previous: "" });
    assert.equal(lt.drop(known, children, "c", "a", "into", false, 1), null);
    assert.deepEqual(lt.drop(known, children, "c", "a", "before", false, 1), { parent: "", previous: "" });
    assert.deepEqual(lt.drop(known, children, "a", "b", "after", true, 1), { parent: "", previous: "b" }, "not as the first child of an open row");
    assert.deepEqual(lt.drop(known, children, "a", "b", "after", true), { parent: "b", previous: "" });
    assert.equal(lt.drop(known, children, "b", "c", "into", false, 2), null);
});
