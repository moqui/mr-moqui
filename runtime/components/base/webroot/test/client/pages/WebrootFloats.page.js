/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// Floats (js/WebrootFloats.js), in the page: a real Vue application with Quasar, the layer, and a kind of test content (a note
// with a draft in its own data) that its component moves into a window by a teleport, as Assist and the tray tabs do.
"use strict";
const floats = moqui.floats;

const compiler = globalThis.VueCompilerDOM;

// a known viewport: 1200 by 850 with a 50 px header, so the area the windows keep to is 1200 by 800 from y 50
const view = { w: 1200, h: 850, top: 50 };
floats.viewport = () => Object.assign({}, view);
try { sessionStorage.removeItem("moqui.floats"); localStorage.removeItem("moqui.floats"); } catch (err) { /* no storage */ }
floats.load(true);
floats.measure();

const docked = [];
const counts = { a: 3 };
floats.register("note", { title: (key) => "Note " + key, icon: "sym_o_note", badge: (key) => counts[key] || "", defaultSize: { w: 400, h: 300 },
    minSize: { w: 200, h: 150 }, place: "right", inReach: true, dock: (shown, key) => docked.push([key, shown]) });

const host = document.createElement("div");
document.body.appendChild(host);
const app = Vue.createApp({
    data() { return { notes: ["a", "b"], handheld: false, labels: {} }; },
    template: '<div id="home"><m-test-note v-for="key in notes" :key="key" :note="key"></m-test-note></div><m-float-layer></m-float-layer><m-float-screens></m-float-screens>'
});
// the shell's container, which loads a screen: here what it was given, and the record panel it was provided
app.component("m-dynamic-container", {
    props: ["id", "url"],
    inject: { panel: { from: "mRecordPanel", default: null } },
    template: '<div :data-dynamic="url" :data-container="id" :data-panel="panel ? panel.recordEntity + \'/\' + panel.recordId : \'\'"></div>'
});
app.use(Quasar);
Object.keys(floats.components).forEach((name) => app.component(name, floats.components[name]));
// the content: its element goes into the window's body while it floats, and its component stays where it is
app.component("m-test-note", {
    props: ["note"],
    data() { return { draft: "" }; },
    computed: { target() { return floats.target("note", this.note); } },
    template: '<teleport :to="target || \'body\'" :disabled="!target"><div class="col m-test-note" :data-note="note"><input :data-input="note" v-model="draft"></div></teleport>'
});
const vm = app.mount(host);

const settle = async () => {
    for (let i = 0; i < 4; i++) { await Vue.nextTick(); await new Promise((resolve) => setTimeout(resolve, 0)); }
};
const $ = (selector) => document.querySelector(selector);
const win = (id) => document.getElementById(floats.domId(id));
const pointer = (el, type, x, y, extra) => el.dispatchEvent(new PointerEvent(type, Object.assign({ pointerId: 7, pointerType: "mouse", button: 0, buttons: 1,
    clientX: x, clientY: y, bubbles: true, cancelable: true }, extra)));
const drag = (el, from, to) => {
    pointer(el, "pointerdown", from[0], from[1]);
    pointer(el, "pointermove", (from[0] + to[0]) / 2, (from[1] + to[1]) / 2);
    pointer(el, "pointermove", to[0], to[1]);
    pointer(el, "pointerup", to[0], to[1]);
};
const rect = (f) => ({ x: f.x, y: f.y, w: f.w, h: f.h });
const reset = async () => {
    floats.dockAll(false);
    docked.length = 0;
    view.w = 1200; view.h = 850;
    floats.measure();
    floats.saved.places = {};
    await settle();
};

test("the components compile, and the handles are available before a window opens", () => {
    Object.keys(floats.components).forEach((name) => {
        const errors = [];
        compiler.compile(floats.components[name].template, { mode: "function", onError: (err) => errors.push(err.message) });
        assert.deepEqual(errors, [], name);
    });
    assert.ok($("[data-layout-edge=top]") && $("[data-layout-edge=bottom]"));
    assert.equal(floats.canFloat(), true);
    assert.equal(floats.target("note", "a"), null);
});

test("a kind for the bottom right corner opens there, clear of what is at the top right, and a second one a step up and in", async () => {
    floats.register("corner", { title: "Corner", icon: "sym_o_note", defaultSize: { w: 320, h: 170 }, place: "bottom-right", opensItself: true, dock: () => {} });
    const ids = ["one", "two"].map((key) => floats.open("corner", key));
    await settle();
    const [one, two] = ids.map((id) => rect(floats.get(id)));
    assert.deepEqual(one, { x: 1200 - 320 - 8, y: 850 - 170 - 8, w: 320, h: 170 });
    assert.ok(two.x < one.x && two.y < one.y);
    // one that opens by itself is no dialog, to a screen reader or to who looks for the page's own
    assert.equal(win(ids[0]).getAttribute("role"), "region");
    assert.equal(win(ids[0]).hasAttribute("aria-modal"), false);
    await reset();
});

test("a kind's content moves into its window and back with its draft; Close docks it closed and Dock shown", async () => {
    const input = $("[data-input=a]");
    input.value = "half typed";
    input.dispatchEvent(new Event("input"));
    const id = floats.open("note", "a");
    assert.equal(id, "note:a");
    await settle();
    const frame = win(id);
    assert.equal(frame.getAttribute("role"), "dialog");
    assert.equal(frame.getAttribute("aria-modal"), "false");
    assert.equal(frame.getAttribute("aria-label"), "Note a");
    assert.equal(frame.querySelector("[data-float-badge]").textContent, "3");
    // at the right below the header, at the kind's size
    assert.deepEqual(rect(floats.get(id)), { x: 1200 - 400 - 8, y: 58, w: 400, h: 300 });
    assert.equal(floats.target("note", "a"), "#m-float-body-note-a");
    const moved = $("[data-input=a]");
    assert.equal(moved, input, "the same element, not made again");
    assert.equal(moved.closest("[data-float-body]").id, "m-float-body-note-a");
    assert.equal(moved.value, "half typed");
    assert.deepEqual(floats.reach(), ["m-float-body-note-a"], "a kind that says inReach");
    // Close: the window goes, the content docks closed, the draft stays
    frame.querySelector("[data-float-action=close]").click();
    await settle();
    assert.deepEqual(docked, [["a", false]]);
    assert.equal(win(id), null);
    assert.equal($("[data-input=a]").closest("#home") !== null, true);
    assert.equal($("[data-input=a]").value, "half typed");
    // opened again it takes the place it had; Dock docks it shown
    floats.get(floats.open("note", "a"));
    await settle();
    assert.deepEqual(rect(floats.find("note", "a")), { x: 792, y: 58, w: 400, h: 300 });
    win(id).querySelector("[data-float-action=dock]").click();
    await settle();
    assert.deepEqual(docked, [["a", false], ["a", true]]);
    assert.equal($("[data-input=a]").closest("#home") !== null, true);
    // whenReady: the body of an open window, null for one that is not
    assert.equal(await floats.whenReady("note", "a"), null);
    const waiting = floats.whenReady("note", "b");
    floats.open("note", "b");
    assert.equal((await floats.whenReady("note", "b")).id, "m-float-body-note-b");
    assert.equal(await waiting, null, "asked before the window opened");
    await reset();
});

test("the title bar drags with pointer events, a click raises, a window stays in the viewport and a grip keeps the minimum", async () => {
    const a = floats.open("note", "a", { rect: { x: 100, y: 100, w: 400, h: 300 } });
    const b = floats.open("note", "b", { rect: { x: 300, y: 200, w: 400, h: 300 } });
    await settle();
    assert.equal(floats.isTop(floats.get(b)), true);
    const bar = win(a).querySelector("[data-float-bar]");
    drag(bar, [200, 110], [260, 150]);
    await settle();
    assert.deepEqual(rect(floats.get(a)), { x: 160, y: 140, w: 400, h: 300 });
    assert.equal(floats.isTop(floats.get(a)), true, "a press raises the window");
    assert.equal(Number(win(a).style.zIndex) > Number(win(b).style.zIndex), true);
    // past the right and the bottom (away from the edges, which snap): kept inside the area, below the header
    drag(bar, [260, 150], [1100, 600]);
    await settle();
    assert.deepEqual([floats.get(a).x, floats.get(a).y], [800, 550]);
    drag(bar, [900, 580], [900, 70]);
    assert.equal(floats.get(a).y, 50);
    assert.equal(floats.state.snap, null);
    // the se grip: wider and taller, then smaller than the kind allows
    Object.assign(floats.get(a), { x: 100, y: 100 });
    const grip = win(a).querySelector("[data-float-grip=se]");
    const at = floats.get(a);
    drag(grip, [at.x + at.w, at.y + at.h], [at.x + at.w + 50, at.y + at.h + 40]);
    assert.deepEqual([floats.get(a).w, floats.get(a).h], [450, 340]);
    drag(grip, [at.x + at.w, at.y + at.h], [0, 0]);
    assert.deepEqual([floats.get(a).w, floats.get(a).h], [200, 150]);
    // the nw grip keeps the opposite corner where it is
    const before = rect(floats.get(a));
    drag(win(a).querySelector("[data-float-grip=nw]"), [before.x, before.y], [before.x - 30, before.y + 400]);
    assert.deepEqual(rect(floats.get(a)), { x: before.x - 30, y: before.y, w: 230, h: 150 });
    // Esc is the content's: the window takes no key but its title bar's arrows
    win(a).querySelector("[data-input=a]").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    bar.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    assert.equal(floats.shown(floats.get(a)), true);
    await reset();
});

test("free windows near the bottom follow a taller viewport with their gap intact", async () => {
    floats.setEdge("bottom", 260);
    const a = floats.open("note", "a", {rect: {x: 10, y: 534, w: 440, h: 300}});
    const b = floats.open("note", "b", {rect: {x: 480, y: 533, w: 300, h: 300}});
    const c = floats.open("note", "c", {rect: {x: 800, y: 550, w: 400, h: 300}});
    view.h = 1050;
    window.dispatchEvent(new Event("resize"));
    await Vue.nextTick();
    assert.equal(win(a).style.top, "734px", "the frame moves during a live resize");
    assert.deepEqual(rect(floats.get(a)), {x: 10, y: 734, w: 440, h: 300}, "16 px stay below it");
    assert.equal(floats.get(b).y, 533, "17 px away is free");
    assert.equal(floats.get(c).y, 750, "flush with the edge");
    window.dispatchEvent(new Event("pagehide"));
    const stored = JSON.parse(sessionStorage.getItem(moqui.scopedKey("moqui.floats")));
    assert.equal(stored.floats.find(f => f.key === "a").y, 734, "a reload during the resize keeps the new position");
    view.top = 40;
    floats.onViewport();
    assert.equal(floats.get(a).y, 734, "a shorter header did not lower the viewport edge");
    view.top = 50;
    view.h = 800;
    floats.onViewport();
    assert.equal(floats.get(a).y, 500, "the window still fits a shorter viewport");
    floats.snapTo(c, "bottom-right");
    view.h = 900;
    floats.onViewport();
    assert.deepEqual(rect(floats.get(c)), {x: 600, y: 640, w: 600, h: 260});
    assert.equal(floats.get(a).y, 600);
    floats.setEdge("bottom", 0);
    await reset();
});

test("pointer grips align to center, thirds and open boundaries without tiling or changing the opposite corner", async () => {
    const a = floats.open("note", "a", {rect: {x: 10, y: 60, w: 300, h: 160}});
    const b = floats.open("note", "b", {rect: {x: 730, y: 520, w: 460, h: 320}});
    await settle();
    const grip = (id, side) => win(id).querySelector("[data-float-grip=" + side + "]");
    drag(grip(b, "w"), [730, 600], [616, 600]);
    assert.deepEqual(rect(floats.get(b)), {x: 600, y: 520, w: 590, h: 320});
    drag(grip(b, "w"), [600, 600], [617, 600]);
    assert.equal(floats.get(b).x, 617, "past 16 px it is free again");
    floats.setEdge("top", 220);
    floats.setEdge("bottom", 220);
    drag(grip(a, "se"), [310, 220], [385, 286]);
    assert.deepEqual(rect(floats.get(a)), {x: 10, y: 60, w: 390, h: 210});
    drag(grip(b, "nw"), [617, 520], [812, 615]);
    assert.deepEqual(rect(floats.get(b)), {x: 800, y: 630, w: 390, h: 210});
    assert.ok(!floats.get(a).snap && !floats.get(b).snap);
    view.w = 1201;
    floats.onViewport();
    drag(grip(b, "w"), [800, 690], [607, 690]);
    assert.equal(floats.get(b).x, floats.edgeRect("bottom-right").x, "both grips share the same seam as the snapped halves");
    floats.keyMove(a, {key: "ArrowRight", shiftKey: true});
    assert.equal(floats.get(a).w, 406, "the keyboard can resize by one step");
    drag(grip(a, "s"), [200, 270], [200, 253]);
    drag(grip(b, "n"), [850, 630], [850, 647]);
    floats.setEdge("top", 0);
    floats.setEdge("bottom", 0);
    assert.ok(floats.shown(floats.get(a)) && floats.shown(floats.get(b)));
    assert.equal(floats.get(b).y, 647, "moving the edges away leaves both windows independent");
    await reset();
});

test("a resize guide outside the permitted size is ignored, and moving stays free", async () => {
    const id = floats.open("note", "a", {rect: {x: 409, y: 60, w: 300, h: 300}});
    floats.setEdge("top", 150);
    await settle();
    drag(win(id).querySelector("[data-float-grip=se]"), [709, 360], [614, 216]);
    assert.deepEqual(rect(floats.get(id)), {x: 409, y: 60, w: 205, h: 156}, "both targets are below the minimum");
    drag(win(id).querySelector("[data-float-bar]"), [509, 70], [694, 220]);
    assert.equal(floats.get(id).x, 594, "a move near the center does not align the side");
    floats.setEdge("top", 0);
    await reset();
});

test("snap: an edge takes its half and a corner its quarter, with the outline before the drop; a drag out takes its size back", async () => {
    const id = floats.open("note", "a", { rect: { x: 300, y: 300, w: 400, h: 300 } });
    await settle();
    const bar = win(id).querySelector("[data-float-bar]");
    pointer(bar, "pointerdown", 400, 310);
    pointer(bar, "pointermove", 200, 400);
    pointer(bar, "pointermove", 5, 400);
    await settle();
    assert.deepEqual(floats.state.snap.rect, { x: 0, y: 50, w: 600, h: 800 });
    assert.equal($("[data-float-snap]").style.width, "600px", "the outline is drawn before the drop");
    pointer(bar, "pointerup", 5, 400);
    await settle();
    assert.deepEqual(rect(floats.get(id)), { x: 0, y: 50, w: 600, h: 800 });
    assert.equal($("[data-float-snap]"), null);
    // out of the half it is its own size again, under the pointer
    drag(bar, [300, 60], [500, 300]);
    assert.deepEqual([floats.get(id).w, floats.get(id).h], [400, 300]);
    // the corners
    assert.equal(floats.snapZone(1195, 120, floats.state.area), "top-right");
    assert.equal(floats.snapZone(1150, 845, floats.state.area), "bottom-right");
    assert.equal(floats.snapZone(600, 55, floats.state.area), "top");
    assert.equal(floats.snapZone(600, 400, floats.state.area), null);
    drag(bar, [600, 310], [1195, 60]);
    assert.deepEqual(rect(floats.get(id)), { x: 600, y: 50, w: 600, h: 400 });
    await reset();
});

test("a drag to the window's home docks it at the drop, with a Dock outline of the home before; a kind with no home snaps there", async () => {
    // a kind whose home is the right edge (as Assist's drawer and the tray), and one whose home is a strip (the Terminal's tabs)
    let away = false;
    floats.register("drawer", { title: "Drawer", defaultSize: { w: 300, h: 300 }, dock: (shown, key) => docked.push(["drawer", shown]),
        home: () => (away ? null : { edge: "right", rect: { x: 820, y: 50, w: 380, h: 800 } }) });
    floats.register("tabs", { title: "Tabs", defaultSize: { w: 300, h: 300 }, dock: (shown, key) => docked.push(["tabs", shown]),
        home: () => ({ rect: { x: 100, y: 60, w: 500, h: 40 } }) });
    const id = floats.open("drawer", "", { rect: { x: 300, y: 300, w: 300, h: 300 } });
    await settle();
    let bar = win(id).querySelector("[data-float-bar]");
    pointer(bar, "pointerdown", 400, 310);
    pointer(bar, "pointermove", 800, 400);
    pointer(bar, "pointermove", 1195, 400);
    await settle();
    assert.deepEqual(floats.state.snap, { id, zone: "home", rect: { x: 820, y: 50, w: 380, h: 800 } });
    assert.equal($("[data-float-snap]").dataset.floatSnapZone, "home");
    assert.equal($("[data-float-snap]").textContent, "Dock", "the outline says what the drop does");
    // back out of the edge before the drop: no dock
    pointer(bar, "pointermove", 700, 400);
    await settle();
    assert.equal(floats.state.snap, null);
    pointer(bar, "pointermove", 1195, 400);
    pointer(bar, "pointerup", 1195, 400);
    await settle();
    assert.equal(floats.get(id), null, "the drop docked it");
    assert.deepEqual(docked, [["drawer", true]], "docked shown, as the Dock button");
    assert.equal(floats.saved.places["drawer|"].x, 300, "the place kept is the one before the drag");
    // the corner still takes its quarter
    const again = floats.open("drawer", "", { rect: { x: 300, y: 300, w: 300, h: 300 } });
    await settle();
    drag(win(again).querySelector("[data-float-bar]"), [400, 310], [1195, 60]);
    assert.deepEqual(rect(floats.get(again)), { x: 600, y: 50, w: 600, h: 400 });
    // with no home now (the kind says null) the right edge snaps to the half
    away = true;
    drag(win(again).querySelector("[data-float-bar]"), [700, 60], [1195, 400]);
    assert.deepEqual(rect(floats.get(again)), { x: 600, y: 50, w: 600, h: 800 });
    // a home with no edge: the pointer over its rect
    const tabs = floats.open("tabs", "", { rect: { x: 300, y: 300, w: 300, h: 300 } });
    await settle();
    bar = win(tabs).querySelector("[data-float-bar]");
    drag(bar, [400, 310], [400, 450]);
    assert.ok(floats.get(tabs), "away from the strip it only moves");
    drag(bar, [400, 460], [300, 80]);
    assert.equal(floats.get(tabs), null);
    assert.deepEqual(docked.slice(-1), [["tabs", true]]);
    // a kind with no home snaps at the right edge, as before
    const note = floats.open("note", "a", { rect: { x: 300, y: 300, w: 400, h: 300 } });
    await settle();
    drag(win(note).querySelector("[data-float-bar]"), [400, 310], [1195, 400]);
    assert.deepEqual(rect(floats.get(note)), { x: 600, y: 50, w: 600, h: 800 });
    await reset();
});

test("a double click maximizes and restores; the title bar's arrows move and Shift resizes", async () => {
    const id = floats.open("note", "a", { rect: { x: 300, y: 300, w: 400, h: 300 } });
    await settle();
    const bar = win(id).querySelector("[data-float-bar]");
    bar.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await settle();
    assert.equal(floats.get(id).maximized, true);
    assert.deepEqual([win(id).style.left, win(id).style.top, win(id).style.width, win(id).style.height], ["0px", "50px", "1200px", "800px"]);
    win(id).querySelector("[data-float-action=maximize]").click();
    await settle();
    assert.equal(floats.get(id).maximized, false);
    assert.equal(win(id).style.width, "400px");
    bar.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true, cancelable: true }));
    bar.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
    bar.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", shiftKey: true, bubbles: true, cancelable: true }));
    assert.deepEqual(rect(floats.get(id)), { x: 284, y: 316, w: 416, h: 300 });
    await reset();
});

test("tile, cascade, column at the right and minimize all; a chip shows its window again; toggle shows, raises and hides", async () => {
    const a = floats.open("note", "a"), b = floats.open("note", "b");
    floats.register("other", { title: "Other", dock() {} });
    const c = floats.open("other", "");
    await settle();
    floats.arrange("tile");
    // three: two in the first row, one across the second
    assert.deepEqual(rect(floats.get(a)), { x: 8, y: 58, w: 588, h: 388 });
    assert.deepEqual(rect(floats.get(b)), { x: 604, y: 58, w: 588, h: 388 });
    assert.deepEqual(rect(floats.get(c)), { x: 8, y: 454, w: 1184, h: 388 });
    floats.arrange("column");
    assert.deepEqual([a, b, c].map((id) => floats.get(id).x), [712, 712, 712]);
    assert.deepEqual([a, b, c].map((id) => floats.get(id).w), [480, 480, 480]);
    assert.equal(floats.get(c).y + floats.get(c).h <= 850, true);
    floats.arrange("cascade");
    assert.deepEqual([a, b, c].map((id) => [floats.get(id).x, floats.get(id).y]), [[8, 58], [40, 90], [72, 122]]);
    assert.equal(floats.isTop(floats.get(c)), true, "the last on top");
    floats.arrange("minimizeAll");
    await settle();
    // not drawn, but laid out still, so what it holds keeps its scroll
    assert.equal(getComputedStyle(win(a)).visibility, "hidden");
    assert.equal(win(a).getAttribute("aria-hidden"), "true");
    const chips = Array.from(document.querySelectorAll("[data-float-chip]"));
    assert.deepEqual(chips.map((chip) => chip.getAttribute("data-float-chip")), [a, b, c]);
    chips[1].click();
    await settle();
    assert.equal(floats.shown(floats.get(b)), true);
    assert.equal(floats.isTop(floats.get(b)), true);
    assert.equal(document.querySelectorAll("[data-float-chip]").length, 2);
    // toggle: the top one hides (still a float), a hidden one shows
    floats.toggle("note", "b");
    assert.equal(floats.get(b).hidden, true);
    assert.equal(floats.target("note", "b") !== null, true, "a hidden window keeps its body");
    floats.toggle("note", "b");
    assert.equal(floats.shown(floats.get(b)), true);
    // the Arrange menu is a button in the strip
    assert.equal($("#m-float-arrange").getAttribute("aria-label"), floats.labels.arrange);
    await reset();
});

test("places, sizes, order and minimized are kept in sessionStorage; a kind that asks at the next load floats again as it was", async () => {
    const a = floats.open("note", "a", { rect: { x: 100, y: 120, w: 420, h: 320 } });
    const b = floats.open("note", "b", { rect: { x: 500, y: 200, w: 300, h: 260 } });
    floats.minimize(b);
    floats.raise(a);
    const kept = JSON.parse(sessionStorage.getItem(moqui.scopedKey("moqui.floats")));
    assert.deepEqual(kept.floats.map((f) => [f.kind, f.key, f.x, f.y, f.w, f.h, f.minimized]),
        [["note", "a", 100, 120, 420, 320, false], ["note", "b", 500, 200, 300, 260, true]]);
    const za = floats.get(a).z, zb = floats.get(b).z;
    // a load: the windows are not open yet, the kind asks and opens them
    floats.state.floats.splice(0);
    await settle();
    floats.load(true);
    assert.equal(floats.wasFloated("note", "a"), true);
    assert.equal(floats.wasFloated("note", "c"), false);
    floats.open("note", "b", { restore: true });
    floats.open("note", "a", { restore: true });
    assert.deepEqual(rect(floats.get(a)), { x: 100, y: 120, w: 420, h: 320 });
    assert.equal(floats.get(b).minimized, true);
    assert.deepEqual([floats.get(a).z, floats.get(b).z], [za, zb], "the order kept");
    assert.equal(floats.wasFloated("note", "a"), false, "asked once: opened since");
    // a viewport smaller than the place kept: the window stays inside it
    floats.close(a);
    view.w = 700; view.h = 500;
    floats.onViewport();
    floats.open("note", "a");
    const f = floats.get(a);
    assert.equal(f.x + f.w <= 700 && f.y + f.h <= 500, true);
    // storage that throws changes nothing
    const setItem = Storage.prototype.setItem;
    Storage.prototype.setItem = () => { throw new Error("quota"); };
    try { floats.raise(b); } finally { Storage.prototype.setItem = setItem; }
    await reset();
});

test("top and bottom keep free windows independent, resize their snaps, and restore only what collapse minimized", async () => {
    const top = $("[data-layout-edge=top]"), bottom = $("[data-layout-edge=bottom]");
    drag(bottom, [600, 846], [600, 586]);
    top.dispatchEvent(new KeyboardEvent("keydown", {key: "ArrowDown"}));
    assert.deepEqual(floats.state.reserved, {top: 16, bottom: 260});
    assert.ok(document.body.classList.contains("m-layout-open"));
    assert.equal(document.body.style.getPropertyValue("--m-layout-height"), "524px");
    const a = floats.open("note", "a"), b = floats.open("note", "b"), free = floats.open("note", "free");
    const own = rect(floats.get(free));
    await settle();
    const bar = win(a).querySelector("[data-float-bar]");
    pointer(bar, "pointerdown", 400, 310);
    pointer(bar, "pointermove", 300, 720);
    assert.deepEqual(floats.state.snap.rect, {x: 0, y: 590, w: 600, h: 260});
    pointer(bar, "pointerup", 300, 720);
    assert.equal(floats.snapTo(b, "bottom-right"), true);
    assert.equal(floats.snapTo(free, "top"), false);
    floats.setEdge("bottom", 280);
    assert.deepEqual(rect(floats.get(b)), {x: 600, y: 570, w: 600, h: 280});
    assert.deepEqual(rect(floats.get(free)), own);
    floats.minimize(b);
    bottom.dispatchEvent(new MouseEvent("dblclick"));
    assert.equal(floats.get(a).collapsed, true);
    assert.equal(floats.get(b).collapsed, false);
    assert.equal(floats.state.reserved.top, 16);
    bottom.dispatchEvent(new KeyboardEvent("keydown", {key: "Enter"}));
    assert.equal(floats.state.reserved.bottom, 280);
    assert.ok(floats.shown(floats.get(a)));
    assert.equal(floats.get(b).minimized, true);
    const saved = floats.snapshot();
    drag(bar, [305, 580], [600, 310]);
    assert.equal(floats.get(a).snap, null);
    floats.applyGeometry(saved);
    assert.equal(floats.get(a).snap, "bottom-left");
    view.h = 500;
    floats.onViewport();
    assert.equal(floats.get(a).collapsed, true);
    view.h = 850;
    floats.onViewport();
    assert.ok(floats.shown(floats.get(a)));
    assert.equal(floats.get(a).h, 280);
    floats.maximize(a);
    floats.setEdge("bottom", 320);
    floats.maximize(a);
    assert.equal(floats.get(a).h, 320);
    floats.setEdge("top", 0);
    floats.setEdge("bottom", 0);
    assert.ok(!document.body.classList.contains("m-layout-open"));
    await reset();
});

test("an open strip tiles a half around the middle of each side and the full width around its center; elsewhere a window stays free", async () => {
    const id = floats.open("note", "a", {rect: {x: 400, y: 320, w: 400, h: 230}});
    await settle();
    const bar = win(id).querySelector("[data-float-bar]");
    const own = {x: 400, y: 320, w: 400, h: 230};
    // where a drag of the title bar from (600, 330) to (x, y) leaves the window
    const drop = (x, y) => {
        Object.assign(floats.get(id), own, {snap: null, restoreRect: null});
        drag(bar, [600, 330], [x, y]);
        return rect(floats.get(id));
    };
    // each strip: the top of a tile, and a height in the strip clear of its edges where the window does not rest on one
    for (const [side, y, mid] of [["top", 50, 200], ["bottom", 590, 660]]) {
        floats.setEdge(side === "top" ? "bottom" : "top", 0);
        floats.setEdge(side, 260);
        const half = {x: 0, y, w: 600, h: 260}, right = {...half, x: 600}, full = {...half, w: 1200};
        // each landing zone is 150 of the 1200 px wide, around 300, 600 and 900
        for (const [x, tile, snap] of [[226, half, side + "-left"], [374, half, side + "-left"], [526, full, side], [674, full, side],
                [826, right, side + "-right"], [974, right, side + "-right"]]) {
            assert.deepEqual(drop(x, mid), tile, side + " at " + x);
            assert.equal(floats.get(id).snap, snap);
        }
        // between them and at both ends it keeps its size, where it was dragged
        for (const x of [224, 376, 524, 676, 824, 976]) {
            assert.deepEqual(drop(x, mid), {x: Math.min(800, x - 200), y: Math.min(620, mid - 10), w: 400, h: 230}, side + " free at " + x);
            assert.equal(floats.get(id).snap, null);
        }
        // all the way to the outer edge and into the corners, also past them, in line with a landing zone or not
        const at = side === "top" ? 50 : 620, past = side === "top" ? 40 : 860;
        for (const [x, left] of [[300, 100], [600, 400], [900, 700], [3, 0], [1197, 800]]) {
            assert.deepEqual(drop(x, past), {x: left, y: at, w: 400, h: 230}, side + " edge at " + x);
        }
    }
    // a window lower than the strip rests on the bottom edge with its bar at a landing zone's height: it stays free there, and
    // tiles once the pointer is pushed on
    assert.deepEqual(drop(300, 640), {x: 100, y: 620, w: 400, h: 230});
    assert.deepEqual(drop(300, 700), {x: 0, y: 590, w: 600, h: 260});
    // a drag out of the tile takes its own size back, also along the edge it was tiled at
    drag(bar, [300, 600], [320, 600]);
    assert.deepEqual([floats.get(id).w, floats.get(id).h, floats.get(id).snap], [400, 230, null]);
    // beside the page the left and right edges snap as ever
    assert.deepEqual(drop(3, 450), {x: 0, y: 50, w: 600, h: 800});
    // the closed strip keeps its edge and corners
    assert.deepEqual(drop(600, 52), {x: 0, y: 50, w: 1200, h: 400});
    assert.deepEqual(drop(3, 60), {x: 0, y: 50, w: 600, h: 400});
    floats.setEdge("bottom", 0);
    await reset();
});

test("a window dragged from one tile into another keeps its own place inside the screen", async () => {
    const id = floats.open("note", "a", {rect: {x: 200, y: 200, w: 760, h: 440}});
    await settle();
    const bar = win(id).querySelector("[data-float-bar]");
    drag(bar, [500, 210], [3, 450]);
    assert.deepEqual([rect(floats.get(id)), rect(floats.get(id).restoreRect)], [{x: 0, y: 50, w: 600, h: 800}, {x: 200, y: 200, w: 760, h: 440}]);
    // held at the middle of the narrower tile's bar
    drag(bar, [300, 60], [1195, 450]);
    assert.deepEqual([rect(floats.get(id)), rect(floats.get(id).restoreRect)], [{x: 600, y: 50, w: 600, h: 800}, {x: 0, y: 50, w: 760, h: 440}]);
    await reset();
});

test("a home at the top or bottom edge is at that edge while its strip is closed; an open strip tiles in its middle", async () => {
    floats.register("foot", {title: "Foot", defaultSize: {w: 400, h: 230}, dock: (shown) => docked.push(["foot", shown]),
        home: () => ({edge: "top", rect: {x: 0, y: 50, w: 1200, h: 200}})});
    const id = floats.open("foot", "", {rect: {x: 400, y: 320, w: 400, h: 230}});
    await settle();
    const bar = win(id).querySelector("[data-float-bar]");
    floats.setEdge("top", 260);
    drag(bar, [600, 330], [600, 200]);
    assert.deepEqual([rect(floats.get(id)), floats.get(id).snap, docked], [{x: 0, y: 50, w: 1200, h: 260}, "top", []]);
    floats.setEdge("top", 0);
    await settle();
    Object.assign(floats.get(id), {x: 400, y: 320, w: 400, h: 230, snap: null, restoreRect: null});
    drag(bar, [600, 330], [600, 52]);
    assert.deepEqual([floats.get(id), docked], [null, [["foot", true]]]);
    await reset();
});

test("a thumb resizes only the windows at its starting boundary and keeps custom widths through collapse", async () => {
    const bottom = $("[data-layout-edge=bottom]");
    floats.setEdge("bottom", 300);
    const note = (key, x, y) => floats.get(floats.open("note", key, {rect: {x, y, w: 365, h: 850 - y}}));
    const a = note("a", 0, 550), b = note("b", 400, 566), other = note("other", 800, 567);
    const manual = note("manual", 0, 550);
    floats.minimize(manual.id);
    await settle();
    pointer(bottom, "pointerdown", 600, 544);
    pointer(bottom, "pointermove", 600, 561);
    pointer(bottom, "pointermove", 600, 627);
    assert.equal(a.h, 217);
    pointer(bottom, "pointermove", 600, 628);
    assert.deepEqual(rect(a), {x: 0, y: 650, w: 365, h: 200});
    assert.deepEqual(rect(b), {x: 400, y: 650, w: 365, h: 200});
    assert.ok(floats.shown(a) && floats.shown(b));
    assert.equal(other.y, 567, "passing another edge does not pick it up");
    pointer(bottom, "pointermove", 600, 660);
    assert.ok(floats.shown(a) && floats.shown(b));
    assert.equal(floats.state.reserved.bottom, 200, "the thumb resists through 16 pixels below the minimum");
    pointer(bottom, "pointermove", 600, 661);
    assert.ok(a.collapsed && b.minimized);
    assert.equal(floats.state.reserved.bottom, 0, "the next pixel closes the area completely");
    pointer(bottom, "pointermove", 600, 504);
    assert.ok(floats.shown(a) && floats.shown(b));
    assert.equal(a.h, 340);
    pointer(bottom, "pointerup", 600, 661);
    assert.ok(a.minimized && b.minimized && !other.minimized);
    const saved = floats.snapshot();
    floats.show(b.id);
    assert.ok(floats.shown(b) && !b.snap);
    drag(bottom, [600, 844], [600, 584]);
    assert.deepEqual(rect(a), {x: 0, y: 590, w: 365, h: 260});
    assert.ok(floats.shown(a) && !a.snap);
    assert.equal(b.h, 340, "restoring a chip releases the window");
    assert.ok(manual.minimized && !manual.collapsed && manual.h === 300);
    view.h = 1920;
    floats.onViewport();
    floats.applyGeometry(saved);
    drag(bottom, [600, 1914], [600, 1714]);
    assert.ok(floats.shown(a) && floats.shown(b));
    assert.deepEqual(rect(b), {x: 400, y: 1720, w: 365, h: 200});
    bottom.dispatchEvent(new KeyboardEvent("keydown", {key: "ArrowDown"}));
    assert.equal(floats.state.reserved.bottom, 0);
    view.h = 850;
    floats.onViewport();
    assert.ok(a.collapsed && b.collapsed, "a shorter viewport does not reopen an undersized area");
    bottom.dispatchEvent(new KeyboardEvent("keydown", {key: "ArrowUp"}));
    assert.ok(floats.shown(a) && floats.shown(b));
    assert.equal(a.y, 650);
    floats.setEdge("bottom", 0);
    await reset();
});

test("the upper thumb holds the outer edge and rolls back canceled drags", async () => {
    const top = $("[data-layout-edge=top]");
    floats.setEdge("top", 300);
    const a = floats.get(floats.open("note", "a", {rect: {x: 38, y: 60, w: 370, h: 290}}));
    const before = rect(a);
    const b = floats.get(floats.open("note", "b"));
    floats.snapTo(b.id, "top-right");
    await settle();
    pointer(top, "pointerdown", 600, 356);
    pointer(top, "pointermove", 600, 406);
    assert.deepEqual(rect(a), {...before, h: 340});
    pointer(top, "pointermove", 600, 250);
    assert.equal(floats.state.reserved.top, 210, "the upper window keeps its ten-pixel margin");
    assert.ok(floats.shown(a) && floats.shown(b));
    pointer(top, "pointermove", 600, 249);
    assert.ok(a.minimized && b.minimized);
    assert.equal(floats.state.reserved.top, 0);
    pointer(top, "pointercancel", 600, 255);
    assert.deepEqual(rect(a), before);
    assert.ok(floats.shown(a) && !a.snap && floats.shown(b));
    assert.equal(floats.state.reserved.top, 300);
    drag(top, [600, 356], [600, 249]);
    assert.ok(a.minimized && b.minimized);
    drag(top, [600, 56], [600, 386]);
    assert.deepEqual(rect(a), {...before, h: 320});
    assert.ok(floats.shown(a));
    floats.setEdge("top", 0);
    await reset();
});

test("double-click toggles the row together at the largest tool minimum and preserves gaps across a reload", async () => {
    const bottom = $("[data-layout-edge=bottom]");
    floats.register("tall", {minSize: {w: 320, h: 320}});
    floats.setEdge("bottom", 350);
    const a = floats.get(floats.open("tall", "a", {rect: {x: 0, y: 500, w: 450, h: 350}}));
    const b = floats.get(floats.open("note", "b", {rect: {x: 450, y: 500, w: 390, h: 340}}));
    drag(bottom, [600, 494], [600, 525]);
    assert.ok(floats.shown(a) && floats.shown(b));
    assert.equal(b.h, 310);
    bottom.dispatchEvent(new MouseEvent("dblclick"));
    assert.ok(a.collapsed && b.collapsed);
    floats.state.floats.splice(0);
    floats.load(true);
    const restored = floats.get(floats.open("note", "b", {restore: true}));
    const tall = floats.get(floats.open("tall", "a", {restore: true}));
    bottom.dispatchEvent(new MouseEvent("dblclick"));
    assert.deepEqual(rect(restored), {x: 450, y: 530, w: 390, h: 310});
    assert.ok(floats.shown(restored) && floats.shown(tall));
    assert.equal(tall.h, 320);
    drag(bottom, [600, 524], [600, 541]);
    assert.equal(floats.state.reserved.bottom, 0);
    assert.ok(tall.minimized && restored.minimized);
    bottom.dispatchEvent(new MouseEvent("dblclick"));
    assert.ok(floats.snapTo(tall.id, "bottom-left"));
    view.h = 670;
    floats.onViewport();
    assert.equal(floats.state.reserved.bottom, 260);
    drag(bottom, [600, 404], [600, 394]);
    assert.equal(floats.state.edges.bottom.height, 320, "pulling outward against the viewport limit never closes the row");
    view.h = 850;
    floats.onViewport();
    assert.ok(floats.shown(tall));
    floats.setEdge("bottom", 0);
    await reset();
});

test("resizing one of two constrained edges never reverses a key or moves the opposite boundary", async () => {
    view.h = 1100;
    floats.onViewport();
    floats.setEdge("top", 300);
    floats.setEdge("bottom", 300);
    view.h = 810;
    floats.onViewport();
    assert.deepEqual(floats.state.reserved, {top: 200, bottom: 200});
    floats.edgeKey("top", {key: "ArrowDown", preventDefault() {}});
    assert.equal(floats.state.edges.top.height, 300);
    assert.deepEqual(floats.state.reserved, {top: 200, bottom: 200});
    floats.edgeKey("top", {key: "ArrowUp", preventDefault() {}});
    assert.deepEqual(floats.state.reserved, {top: 184, bottom: 200});
    floats.setEdge("top", 0);
    floats.setEdge("bottom", 0);
    await reset();
});

test("a collapsed snap survives a reload of this tab, scoped to the active account", async () => {
    floats.bindAccount("one");
    floats.setEdge("top", 300);
    const a = floats.open("note", "a");
    floats.snapTo(a, "top");
    floats.toggleEdge("top");
    window.dispatchEvent(new Event("resize"));
    floats.bindAccount("two");
    window.dispatchEvent(new Event("pagehide"));
    assert.equal(sessionStorage.getItem(moqui.scopedKey("moqui.floats.two")), null, "the first account cannot write the second");
    assert.ok(!floats.wasFloated("note", "a"));
    assert.equal(floats.state.edges.top.height, 0);
    floats.bindAccount("one");
    assert.ok(floats.wasFloated("note", "a"));
    floats.open("note", "a", {restore: true});
    assert.ok(floats.get(a).collapsed);
    floats.toggleEdge("top");
    assert.deepEqual(rect(floats.get(a)), {x: 0, y: 50, w: 1200, h: 300});
    assert.ok(floats.shown(floats.get(a)));
    floats.toggleEdge("top");
    floats.focus(a);
    assert.ok(floats.shown(floats.get(a)) && !floats.get(a).snap);
    await reset();
    floats.bindAccount("");
});

test("nothing floats below 600 px or on a handheld screen: open refuses, and what floats docks closed", async () => {
    floats.open("note", "a");
    await settle();
    view.w = 500;
    floats.onViewport();
    await settle();
    assert.equal(floats.canFloat(), false);
    assert.deepEqual(docked, [["a", false]]);
    assert.equal(floats.open("note", "a"), false);
    assert.equal(floats.state.floats.length, 0);
    view.w = 1200;
    floats.onViewport();
    assert.equal(floats.canFloat(), true);
    floats.open("note", "b");
    await settle();
    vm.handheld = true;
    await settle();
    assert.equal(floats.canFloat(), false);
    assert.deepEqual(docked, [["a", false], ["b", false]]);
    assert.equal(floats.open("note", "b"), false);
    vm.handheld = false;
    await settle();
    assert.equal(floats.canFloat(), true);
    await reset();
});

test("a screen floats by its URL in a container of its own, comes back after a load with its title and data, and docks into the page", async () => {
    const url = "/apps/test/Screen?x=1";
    const id = floats.openScreen(url, "My screen", { recordPanel: { kind: "chatter", recordEntity: "OrderHeader", recordId: "O1" } });
    assert.ok(id, "it floats");
    await settle();
    const inner = document.getElementById(floats.bodyId(id)).querySelector("[data-dynamic]");
    assert.equal(inner.getAttribute("data-dynamic"), url);
    assert.ok(inner.getAttribute("data-container").startsWith("m-float-screen-"), "a container id of its own");
    assert.equal(inner.getAttribute("data-panel"), "OrderHeader/O1", "the record panel's provide");
    assert.equal(win(id).getAttribute("aria-label"), "My screen");
    assert.deepEqual(floats.reach(), [floats.bodyId(id)], "a screen is in Assist's reach");
    // the page is left and loaded again: the window comes back, titled, with its data
    floats.save();
    floats.state.floats.splice(0);
    await settle();
    floats.load(true);
    floats.restoreScreens();
    await settle();
    const back = floats.find("screen", url);
    assert.equal(back.title, "My screen");
    assert.equal(back.data.recordPanel.recordId, "O1");
    // Dock opens it in the page
    const opened = [];
    moqui.webrootVue = { setUrl: (to) => opened.push(to) };
    floats.dock(back.id);
    await settle();
    assert.deepEqual(opened, [url]);
    assert.equal(floats.find("screen", url), null);
    delete moqui.webrootVue;
    await reset();
});

test("a kind's close hook keeps its window, minimized, as a call's does", async () => {
    const closed = [];
    floats.register("keeper", { title: "Keeper", close: (key) => { closed.push(key); return true; }, dock: () => {} });
    const id = floats.open("keeper", "k1");
    await settle();
    floats.close(id);
    await settle();
    assert.deepEqual(closed, ["k1"]);
    assert.ok(floats.get(id) && floats.get(id).minimized, "still a window, minimized");
    floats.end(id, false);
    await reset();
});
