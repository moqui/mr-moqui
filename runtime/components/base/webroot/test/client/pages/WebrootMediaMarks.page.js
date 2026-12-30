/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The marks and notes of moqui.mediaMarks, with a server made here.
"use strict";

const { mediaMarks, drafts } = moqui;
Object.assign(mediaMarks.TIMES, { retryMs: 40, draftMs: 5 });
moqui.claimUnsent("BOB");

const until = async (check, what) => {
    for (let n = 0; n < 600; n++) { if (await check()) return; await new Promise((resolve) => setTimeout(resolve, 5)); }
    assert.fail("waited for " + what);
};
// by the rule of save#MediaBookmark. next: what happens to the posts that come: "lost" (taken, its answer lost), "offline" (never came)
const server = () => {
    const rows = [], next = [];
    const send = async (action, id, fields) => {
        const way = next.shift(), broken = { status: 0 };
        if (way === "offline") throw broken;
        let row = rows.find((one) => (id ? one.id === id : one.ref === fields.ref)), out;
        if (action !== "save") { if (row) row.isRemoved = action === "remove"; out = { id: id || fields.ref }; } else if (!row) {
            row = { id: "S" + (rows.length + 1), ref: fields.ref, at: fields.at, note: fields.note || "", isRemoved: false };
            rows.push(row);
            out = { id: row.id, note: row.note, isRemoved: false, isChangedElsewhere: false };
        } else {
            const known = fields.wasList.map((was) => was.note), isOther = fields.note !== row.note && !known.includes(row.note);
            const isChangedElsewhere = !row.isRemoved && isOther && fields.note !== known[0];
            if (!row.isRemoved && !isOther) row.note = fields.note;
            out = { id: row.id, note: row.note, isRemoved: row.isRemoved, isChangedElsewhere };
        }
        if (way === "lost") throw broken;
        return out;
    };
    return { rows, next, send, notes: () => rows.filter((row) => !row.isRemoved).map((row) => row.note).join(" | ") };
};
// a page of one edition; again: as it is loaded anew, with nothing read of the drafts
const pageOf = (its, editionId) => {
    const page = { marks: its.rows.filter((row) => !row.isRemoved).map(({ id, at, note }) => ({ id, at, note })), told: [] };
    page.own = mediaMarks.open({ editionId, title: "The Bay", lists: ["marks"], read: () => page.marks, write: (name, list) => { page.marks = list; }, placeOf: ({ at }) => ({ at }), send: its.send, tell: ({ message }) => page.told.push(message), mayUndo: () => false });
    page.save = (act, one) => { let taken = null; const going = page.own[act](one, (promise) => { taken = promise; }); return taken || going; };
    return page;
};
const again = (its, editionId) => { drafts.cache = null; drafts.loading = null; return pageOf(its, editionId); };
const kept = (editionId) => drafts.localKeys("home.book.note." + editionId + ".").length;

test("an answer that is lost, and another text: the server has the last one, once", async () => {
    const its = server(), page = pageOf(its, "E1");
    its.next.push("lost");
    await assert.rejects(page.save("add", { key: "k1", at: 5, note: "One" }));
    assert.equal(its.notes() + " " + page.marks[0].isUnsent + " " + kept("E1"), "One true 1");
    page.own.type({ key: "k1", at: 5, note: "One two" });
    await page.save("add", { key: "k1", at: 5, note: "One two" });
    assert.deepEqual([its.notes(), page.marks.map((one) => one.note + one.isUnsent), kept("E1"), page.told], ["One two", ["One twofalse"], 0, []]);
    page.own.close();
});

test("without a connection it is kept over a reload, and goes by itself; what was only typed is offered", async () => {
    const its = server(), page = pageOf(its, "E2");
    its.next.push("offline");
    await assert.rejects(page.save("add", { key: "k2", at: 5, note: "Rain" }));
    page.own.type({ key: "k3", at: 9, note: "Half a tho" });
    page.own.close();
    await until(() => kept("E2") === 2, "both drafts");
    const next = again(its, "E2"), typed = await next.own.restore();
    assert.deepEqual(typed.map((one) => [one.key, one.note, one.was, one.base.at]), [["k3", "Half a tho", "", 9]]);
    await until(() => its.notes() === "Rain", "the first to go");
    await until(() => kept("E2") === 1, "its draft to go");
    await next.save("change", { id: "k3", note: "Half a thought" });
    assert.equal(its.notes() + " " + kept("E2"), "Rain | Half a thought 0");
    next.own.close();
});

test("one that was changed or taken away elsewhere stays so, and what is typed is one of its own beside it", async () => {
    const its = server(), first = pageOf(its, "E3");
    for (const [key, note] of [["a", "Boat"], ["b", "Lamp"], ["c", "Gate"]]) await first.save("add", { key, at: 1, note });
    first.own.close();
    const page = pageOf(its, "E3"), [boat, lamp, gate] = its.rows;
    boat.note = "Ship";
    lamp.isRemoved = true;
    await page.save("change", { id: boat.id, note: "Boats", was: { note: "Boat" } });
    await page.save("change", { id: lamp.id, note: "Lamps", was: { note: "Lamp" } });
    assert.equal(its.notes(), "Ship | Gate | Boats | Lamps");
    assert.equal(page.told.length + " " + kept("E3"), "2 0");
    // the page read its list anew, without the one to which the person begins to write
    page.own.redraw();
    gate.isRemoved = true;
    page.marks = page.marks.filter((one) => one.id !== gate.id);
    page.own.type({ id: gate.id, note: "Gates", was: { note: "Gate" } });
    await page.save("change", { id: gate.id, note: "Gates", was: { note: "Gate" } });
    assert.equal(its.notes(), "Ship | Boats | Lamps | Gates");
    page.own.close();
});

test("two tabs with one draft: each text is there, and neither takes the draft of the other", async () => {
    const its = server(), page = pageOf(its, "E4");
    its.next.push("lost");
    await assert.rejects(page.save("add", { key: "k4", at: 5, note: "One" }));
    page.own.close();
    const one = pageOf(its, "E4"), other = pageOf(its, "E4");
    its.next.push("offline", "offline");
    await Promise.all([one.own.restore(), other.own.restore()]);
    await until(() => !its.next.length, "both to try");
    its.next.push("offline");
    await assert.rejects(one.save("change", { id: "k4", note: "One two" }));
    await other.save("change", { id: "k4", note: "One" });
    assert.equal(kept("E4"), 1);
    await until(() => its.notes() === "One two" && !kept("E4"), "the text of the first tab");
    await other.save("change", { id: "k4", note: "One three", was: { note: "One" } });
    assert.equal(its.notes(), "One two | One three");
    one.own.close();
    other.own.close();
});
