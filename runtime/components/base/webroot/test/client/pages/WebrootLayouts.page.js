/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
"use strict";
const { layouts, floats } = moqui;
const edges = { top: {height: 0, last: 260}, bottom: {height: 360, last: 360} };
const rect = { x: 10, y: 50, w: 420, h: 240, z: 5, hidden: false, minimized: false };
const first = { edges, floats: [
    { ...rect, kind: "terminal", key: "private", title: "private", data: { session: "private" }, snap: "top-free", edgeGap: 10, minimized: true, collapsed: true },
    { ...rect, kind: "assist", key: "", data: { draft: "private" }, snap: "bottom-right" },
    { ...rect, kind: "screen", key: "/qapps/Tools?sessionId=private&partyId=DEMO" }
] };
const second = { edges, floats: [] };
const shell = { trayTab: "chat", currentLinkUrl: "/qapps/AppList?token=private", terminalUrl: "/apps/Terminal" };
let geometry, changed;
const saved = (include) => {
    floats.snapshot = () => first;
    const definition = JSON.stringify(layouts.capture(shell, include));
    floats.snapshot = () => second;
    return { definition };
};
floats.applyGeometry = snapshot => { geometry = snapshot; };
shell.setUrl = url => { changed = url; };
const answer = value => ({dialog() { return {onOk(cb) { if (value) cb(value); return this; }, onDismiss(cb) { cb(); }}; }});
test("presets carry tool roles and record IDs, never private tool state, and only explicitly include a main screen", () => {
    const one = saved(false);
    assert.equal(one.definition.includes("private"), false);
    assert.equal(JSON.parse(one.definition).floats[0].edgeGap, 10);
    assert.equal(JSON.parse(one.definition).main, undefined);
    assert.equal(JSON.parse(one.definition).activeTab, undefined);
    shell.trayOpen = true;
    assert.equal(JSON.parse(saved(false).definition).activeTab, "chat");
    shell.trayOpen = false;
    assert.equal(JSON.parse(one.definition).floats[2].key, "/apps/Tools?partyId=DEMO");
    assert.equal(JSON.parse(saved(true).definition).main, "/apps/AppList");
    assert.equal(layouts.capture(shell, false).floats.length, 0);
});
test("a busy terminal stays in its window and a missing screen does not prevent restoration of other tools", async () => {
    let floated = 0;
    moqui.terminal = { refresh() {}, state: { order: ["busy"], sessions: { busy: {attached: true} } }, float() { floated++; } };
    moqui.assist = {state: {available: true}, undock: () => true};
    const row = saved(false);
    row.unavailable = ["/apps/Tools?partyId=DEMO"];
    const skipped = await layouts.apply(shell, row);
    assert.deepEqual(skipped, ["terminal", "/apps/Tools?partyId=DEMO"]);
    assert.equal(floated, 0);
    assert.equal(geometry.floats.length, 1);
    assert.equal(geometry.floats[0].snap, "bottom-right");
    assert.equal(changed, undefined);
});
test("the main screen can be declined, then restored, and applying a fitted layout does not rewrite it", async () => {
    const row = saved(true);
    const before = row.definition;
    shell.currentLinkUrl = "/qapps/BasicComms/Inbox/Mail";
    shell.$q = answer(false);
    await layouts.apply(shell, row);
    assert.equal(changed, undefined);
    shell.$q = answer(true);
    await layouts.apply(shell, row);
    assert.equal(changed, "/apps/AppList");
    geometry.edges.bottom.height = 55;
    assert.equal(row.definition, before);
    assert.equal(first.edges.bottom.height, 360);
});
test("the Arrange action opens a dialog and saves a named layout only on request", async () => {
    const host = document.body.appendChild(document.createElement("div"));
    const app = Vue.createApp({template: "<q-list><m-layout-actions/></q-list>"});
    app.use(Quasar);
    Object.entries(moqui.qvtComponents).forEach(([name, def]) => app.component(name, def));
    const rows = [];
    layouts.online.list = async () => rows.slice();
    layouts.online.write = async params => { rows.push(params); return {}; };
    app.mount(host);
    host.querySelector("[data-layout-actions]").click();
    const settle = async () => { await Vue.nextTick(); await new Promise(resolve => setTimeout(resolve, 60)); };
    await settle();
    const dialog = document.querySelector("[data-layout-dialog]");
    assert.ok(dialog);
    const input = dialog.querySelector("input[type=text]");
    input.value = "Development";
    input.dispatchEvent(new Event("input"));
    await settle();
    assert.equal(rows.length, 0);
    dialog.querySelector("button.full-width").click();
    await settle();
    assert.equal(rows[0].layoutName, "Development");
    assert.equal(rows[0].layoutId, rows[0].clientRef);
    assert.equal(JSON.parse(rows[0].definition).main, undefined);
    assert.ok(dialog.textContent.includes("Development"));
    app.unmount();
});
