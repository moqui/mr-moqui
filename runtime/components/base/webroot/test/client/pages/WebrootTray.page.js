/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The tray's tabs undocked (plans/archive/Terminal-Fancy.md §10.6, §10.7, §10.9), in the page: Vue and Quasar, the
// shell's root options, m-shell-tray in a q-layout and the float layer. A tab's screen is a stand-in
// m-dynamic-container with a draft of its own, so what is checked is the tray's: the same instance in the strip and in
// a float, its count, its reloads, Esc and the reach.
"use strict";
const floats = moqui.floats;
const qvt = moqui.qvt;

floats.viewport = () => ({ w: 1440, h: 1000, top: 50 });
try { localStorage.removeItem("moqui.floats"); sessionStorage.clear(); } catch (err) { /* no storage */ }
floats.load(true);
floats.measure();

// menus and dialogs open at once, the drawers beside have their width at once, and a width moved by keys is saved after 200 ms
[Quasar.QDialog, Quasar.QMenu].forEach((one) => { one.props.transitionDuration.default = 0; });
document.head.appendChild(document.createElement("style")).textContent = ".q-drawer, .q-header, .q-page-container { transition: none !important; }";
moqui.sizeSaveWait = 200;
const reloads = [];
const options = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" });
const host = document.createElement("div");
document.body.appendChild(host);
// the drawers docked beside the page, as the menu's and Assist's: their widths, 0 for one that is shut
const beside = Vue.reactive({ left: 0, right: 0 });
const app = Vue.createApp({ data: options.data, computed: options.computed, watch: {trayTabs: options.watch.trayTabs, shellSuite: options.watch.shellSuite}, methods: options.methods, provide: options.provide,
    template: '<q-layout view="hHh LpR fFf"><q-header id="top"><div style="height:50px"></div></q-header>' +
        '<q-drawer v-for="side in [\'left\', \'right\']" :key="side" :side="side" :model-value="beside[side] > 0" :width="beside[side] || 100" :breakpoint="0"></q-drawer>' +
        '<q-page-container id="m-canvas"><q-page><m-shell-tray v-if="trayScreens.length"></m-shell-tray></q-page></q-page-container></q-layout><m-float-layer></m-float-layer>' });
app.use(Quasar);
Object.keys(qvt.components).forEach((name) => app.component(name, qvt.components[name]));
// a tab's screen: a draft in its own data and a list long enough to scroll; shellRefresh is how the tray reloads it
app.component("m-dynamic-container", {
    props: ["url", "id"],
    data() { return { draft: "" }; },
    methods: { shellRefresh() { reloads.push(this.id); } },
    template: '<div :id="id"><input class="m-test-draft" v-model="draft"><div v-for="n in 60" :key="n" style="height:24px">Row {{n}}</div></div>'
});
app.config.globalProperties.moqui = moqui;
app.config.globalProperties.beside = beside;
const vm = app.mount(host);
vm.shellData = { apps: [], shell: { trayToday: "/qapps/Hub/Panel/Today", trayChat: "/qapps/Mail/Panel/Chat", trayNotifications: "/qapps/Hub/Panel/Notifications" }, counts: {} };
vm.shellCounts = { chat: 2 };

const settle = () => settled();
const $ = (selector) => document.querySelector(selector);
const tabs = () => Array.from(document.querySelectorAll("#m-tray .q-tab .q-tab__label")).map((label) => label.textContent.trim());
const body = (key) => $("[data-tray-tab=" + key + "]");

test("docked, the tray is as it was, with Undock in its strip; Undock floats the current tab with its label and count", async () => {
    vm.openTray("chat");
    await settle();
    assert.deepEqual(tabs(), ["Today", "Alerts", "Chat"]);
    assert.equal($("#m-tray-undock") !== null, true);
    const input = body("chat").querySelector(".m-test-draft");
    input.value = "half a message";
    input.dispatchEvent(new Event("input"));
    body("chat").scrollTop = 200;
    body("chat").dispatchEvent(new Event("scroll"));
    assert.equal(vm.trayScroll.chat, 200);
    $("#m-tray-undock").click();
    await settle();
    const float = floats.find("tray", "chat");
    assert.deepEqual([float.x, float.y, float.w, float.h], [1440 - 400 - 8, 58, 400, 560]);
    assert.equal($("#m-float-tray-chat").getAttribute("aria-label"), "Chat");
    assert.equal($("#m-float-tray-chat [data-float-badge]").textContent, "2");
    // it left the strip, and the tray (open on it) closed
    assert.equal(vm.trayOpen, false);
    assert.deepEqual(vm.trayDockedTabs.map((tab) => tab.key), ["today", "notifications"]);
    assert.equal(body("chat").closest("#m-float-body-tray-chat") !== null, true);
    assert.equal(body("chat").querySelector(".m-test-draft"), input, "the same screen, not loaded again");
    assert.equal(input.value, "half a message");
    assert.equal(body("chat").scrollTop, 200, "its scroll put back");
    vm.openTray("today");
    await settle();
    assert.deepEqual(tabs(), ["Today", "Alerts"]);
    assert.equal(body("chat").style.display, "", "a floated tab shows whatever the tray's tab");
});

test("its left border is dragged or moved by the arrow keys for its width, kept as the user's preference; a window of its own has none", async () => {
    const saved = [];
    const request = moqui.request;
    moqui.request = (url, options) => { saved.push([options.params.preferenceKey, options.params.preferenceValue]); return Promise.resolve({}); };
    const view = vm.$q.screen.width;
    const max = Math.min(720, Math.floor(view * 2 / 3));
    const border = () => $("#m-tray .m-tray-resize");
    const width = () => Math.round($("#m-tray").getBoundingClientRect().width);
    const pointer = (type, x, extra) => border().dispatchEvent(new PointerEvent(type, Object.assign({ pointerId: 5, pointerType: "mouse", button: 0,
        clientX: x, clientY: 300, bubbles: true, cancelable: true }, extra)));
    try {
        assert.ok(view >= 1000, "a wide page");
        assert.equal(width(), 400);
        const separator = ["role", "aria-orientation", "tabindex", "aria-label", "aria-valuemin", "aria-valuemax", "aria-valuenow"];
        assert.deepEqual(separator.map((name) => border().getAttribute(name)), ["separator", "vertical", "0", "Resize the drawer", "360", String(max), "400"]);
        const right = $("#m-tray").getBoundingClientRect().right;
        // the other mouse button does not drag
        pointer("pointerdown", right - 400, { button: 2 });
        pointer("pointermove", right - 600);
        assert.equal(vm.trayWidth, 400);
        pointer("pointerdown", right - 400);
        pointer("pointermove", right - 500);
        await settle();
        assert.deepEqual([width(), vm.trayResizing, saved.length], [500, true, 0], "it follows the pointer, and is saved once it is let go");
        pointer("pointerup", right - 500);
        await settle();
        assert.deepEqual([vm.trayResizing, document.body.classList.contains("m-drawer-resizing")], [false, false]);
        assert.deepEqual(saved, [["QUASAR_TRAY_WIDTH", "500"]]);
        // its limits
        for (const [x, limit] of [[-200, max], [right - 40, 360], [right + 40, 360]]) {
            pointer("pointerdown", right - width());
            pointer("pointermove", x);
            pointer("pointerup", x);
            await settle();
            assert.equal(width(), limit);
        }
        // a floated tab dragged home is outlined as wide as the tray is
        assert.equal(floats.kinds.tray.home("chat").rect.w, 360);
        // left widens it, right narrows it, saved once the keys stop
        saved.length = 0;
        for (const key of ["ArrowLeft", "ArrowLeft", "ArrowLeft", "ArrowRight", "ArrowUp"]) border().dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
        await settle();
        assert.deepEqual([width(), border().getAttribute("aria-valuenow"), saved.length], [392, "392", 0]);
        for (let i = 0; i < 200 && !saved.length; i++) await new Promise((resolve) => setTimeout(resolve, 10));
        assert.deepEqual(saved, [["QUASAR_TRAY_WIDTH", "392"]]);
        // as a window it is as wide as the window, with nothing to drag, and docked again it has its width
        vm.undockTrayGroup();
        await settle();
        assert.equal(border(), null);
        assert.equal(width(), 418);
        floats.dock(vm.trayGroup.id);
        await settle();
        assert.equal(width(), 392);
    } finally {
        moqui.request = request;
        vm.trayWidth = 400;
        vm.closeTray();
        await settle();
    }
});

test("beside docked drawers it is as wide as the page's space lets it, its border in reach, and the user's width comes back", async () => {
    const saved = [];
    const request = moqui.request;
    moqui.request = (url, options) => { saved.push(options.params.preferenceValue); return Promise.resolve({}); };
    const view = document.documentElement.clientWidth;
    const border = () => $("#m-tray .m-tray-resize");
    const box = () => { const rect = $("#m-tray").getBoundingClientRect(); return { left: Math.round(rect.left), width: Math.round(rect.width) }; };
    // drawers of these widths, once the page's space has followed them
    const dock = async (left, right) => {
        Object.assign(beside, { left, right });
        for (let i = 0; i < 200 && !(vm.trayRoom && vm.trayRoom.right === view - right && vm.trayRoom.width === view - right - left); i++) {
            await new Promise((resolve) => setTimeout(resolve, 10));
        }
        await settle();
        assert.deepEqual(Object.assign({}, vm.trayRoom), { width: view - right - left, right: view - right });
    };
    const drag = async (by) => {
        const x = box().left;
        for (const [type, at] of [["pointerdown", x], ["pointermove", x + by], ["pointerup", x + by]]) {
            border().dispatchEvent(new PointerEvent(type, { pointerId: 6, pointerType: "mouse", button: 0, clientX: at, clientY: 300, bubbles: true, cancelable: true }));
        }
        await settle();
    };
    try {
        vm.trayWidth = 640;
        vm.openTray("today");
        await dock(0, 0);
        assert.deepEqual(box(), { left: view - 640, width: 640 });
        // a drawer at the right that leaves 600: two thirds of that
        await dock(0, view - 600);
        assert.deepEqual(box(), { left: 200, width: 400 });
        assert.deepEqual(["aria-valuemin", "aria-valuemax", "aria-valuenow"].map((name) => border().getAttribute(name)), ["360", "400", "400"]);
        // the outline of a floated tab dragged home is where it docks: beside the drawer at the right, not over it
        const home = floats.kinds.tray.home("chat").rect;
        assert.deepEqual([home.x, home.w], [200, 400]);
        // dragged wider than there is room for, the user's width stays; dragged narrower, that is the user's
        await drag(-150);
        assert.deepEqual([box().width, vm.trayWidth, saved.length], [400, 640, 0]);
        await dock(0, 0);
        assert.equal(box().width, 640, "the room is back, and so is the width");
        // the menu's drawer takes of the page's space too; with less than its least width there it lies over that drawer
        await dock(300, view - 600);
        assert.deepEqual(box(), { left: 240, width: 360 });
        assert.ok($("#m-tray").contains(document.elementFromPoint(270, 300)), "over the menu's drawer, not under it");
        // no room in the window for its least width: narrower, its border still in the window
        await dock(0, view - 300);
        assert.deepEqual(box(), { left: 8, width: 292 });
        assert.deepEqual(["aria-valuemin", "aria-valuemax", "aria-valuenow"].map((name) => border().getAttribute(name)), ["292", "292", "292"]);
        const at = border().getBoundingClientRect();
        assert.equal(document.elementFromPoint(at.left + at.width / 2, 300), border());
        assert.deepEqual([vm.trayWidth, saved.length], [640, 0]);
        await dock(0, view - 600);
        await drag(20);
        assert.deepEqual([box().width, vm.trayWidth, saved], [380, 380, ["380"]]);
    } finally {
        moqui.request = request;
        await dock(0, 0);
        vm.trayWidth = 400;
        vm.closeTray();
        await settle();
    }
});

test("a floated tab refreshes as a docked one: shellCounts, its own topic and reloadTrayTab; its count follows", async () => {
    reloads.length = 0;
    vm.closeTray();
    vm.onShellNotification({ topic: "shellCounts", message: { chat: 5, today: 1 } });
    await settle();
    assert.deepEqual(reloads, ["m-tray-chat"], "the floated tab, though the tray is shut");
    assert.equal($("#m-float-tray-chat [data-float-badge]").textContent, "5");
    vm.onShellNotification({ topic: "chatRoom:R1" });
    vm.reloadTrayTab("chat");
    assert.deepEqual(reloads, ["m-tray-chat", "m-tray-chat", "m-tray-chat"]);
    vm.openTray("today");
    vm.onShellNotification({ topic: "shellCounts", message: { chat: 5 } });
    assert.deepEqual(reloads.slice(3), ["m-tray-today", "m-tray-chat"], "the open tab and the floated one");
});

test("the header's buttons show, raise or hide a floated tab's window; Esc closes the tray and leaves the float", async () => {
    const id = floats.find("tray", "chat").id;
    floats.open("tray", "notifications");
    await settle();
    assert.equal(floats.isTop(floats.get(id)), false);
    vm.toggleTray("chat");
    assert.equal(floats.isTop(floats.get(id)), true, "raised");
    assert.equal(vm.trayTab, "today", "the tray is not opened on it");
    vm.toggleTray("chat");
    assert.equal(floats.get(id).hidden, true, "the top one hides");
    assert.equal(vm.trayFloatShown("chat"), false);
    assert.deepEqual(vm.assistReach.filter((one) => one.indexOf("chat") >= 0), [], "a hidden float is not in reach");
    vm.toggleTray("chat");
    assert.equal(vm.trayFloatShown("chat"), true);
    // Esc: the tray closes, the floats stay
    vm.openTray("today");
    assert.equal(vm.closeTopmost(), true);
    assert.equal(vm.trayOpen, false);
    assert.equal(vm.closeTopmost(), false);
    assert.equal(floats.shown(floats.get(id)), true);
    // the reach: a floated tray tab's body is in it, the tray only while it is open
    assert.deepEqual(vm.assistReach, ["m-canvas", "m-float-body-tray-chat", "m-float-body-tray-notifications"]);
    // with every tab floated the tray has nothing to open
    floats.open("tray", "today");
    await settle();
    vm.toggleTray(null);
    assert.equal(vm.trayOpen, false);
    vm.trayTab = "";
    floats.close(floats.find("tray", "today").id);
    floats.close(floats.find("tray", "notifications").id);
    await settle();
});

test("Dock puts a tab back and opens the tray on it; Close puts it back in the strip and leaves the tray as it was", async () => {
    const input = body("chat").querySelector(".m-test-draft");
    // hidden, shown and raised, given the keys: its scroll is where it was (a hidden window is not display:none, and its content
    // takes focus without scrolling)
    assert.deepEqual([vm.trayScroll.chat, body("chat").scrollTop], [200, 200]);
    floats.dock(floats.find("tray", "chat").id);
    await settle();
    assert.equal(vm.trayOpen, true);
    assert.equal(vm.trayTab, "chat");
    assert.deepEqual(tabs(), ["Today", "Alerts", "Chat"]);
    assert.equal(body("chat").closest("#m-tray") !== null, true);
    assert.equal(body("chat").querySelector(".m-test-draft"), input);
    assert.equal(input.value, "half a message");
    assert.equal(body("chat").scrollTop, 200);
    vm.undockTrayTab("chat");
    vm.openTray("today");
    await settle();
    floats.close(floats.find("tray", "chat").id);
    await settle();
    assert.equal(vm.trayOpen, true);
    assert.equal(vm.trayTab, "today", "as it was");
    assert.deepEqual(tabs(), ["Today", "Alerts", "Chat"]);
    vm.closeTray();
    floats.close(floats.find("tray", "chat") ? floats.find("tray", "chat").id : "");
});

test("the drawer and Chat move independently, preserving one input, its draft, scroll, badge and focus", async () => {
    vm.openTray("chat");
    await settle();
    const input = body("chat").querySelector("input");
    const draft = input.value;
    assert.equal(draft, "half a message");
    body("chat").scrollTop = 180;
    body("chat").dispatchEvent(new Event("scroll"));
    $("#m-tray-undock").click();
    await settle();
    vm.openTray("today");
    await settle();
    $("#m-tray-undock-group").click();
    await settle();
    const group = vm.trayGroup, chat = floats.find("tray", "chat");
    assert.ok($("#m-float-trayGroup #m-tray"));
    assert.ok(body("chat").closest("#m-float-tray-chat"));
    assert.equal(vm.trayOpen, false);
    assert.deepEqual(tabs(), ["Today", "Alerts"]);
    floats.minimize(group.id);
    vm.toggleTray("today");
    assert.ok(floats.shown(group));
    floats.minimize(chat.id);
    vm.toggleTray("notifications");
    assert.ok(chat.minimized);
    floats.dock(chat.id);
    await settle();
    assert.equal(vm.trayTab, "chat");
    assert.equal(body("chat").closest(".m-float").id, "m-float-trayGroup");
    assert.equal(body("chat").scrollTop, 180);
    assert.equal(body("chat").querySelector("input"), input);
    assert.equal(input.value, draft);
    vm.shellCounts.chat = 8;
    await settle();
    assert.equal($("#m-float-trayGroup [data-float-badge]").textContent, "8");
    assert.equal(document.querySelectorAll("[data-tray-tab=chat]").length, 1);
    floats.dock(group.id);
    await settle();
    assert.ok(vm.trayOpen);
    assert.equal(body("chat").closest(".m-float"), null);
    assert.equal(body("chat").querySelector("input"), input);
    assert.equal(body("chat").scrollTop, 180);
    assert.equal(input.value, draft);
});

test("the last tab leaving hides the empty group, Dock revives it, a changed theme removes unavailable tabs", async () => {
    const shell = vm.shellData.shell;
    vm.undockTrayGroup();
    await settle();
    for (const tab of vm.trayTabs) vm.undockTrayTab(tab.key);
    await settle();
    assert.ok(vm.trayGroup.hidden);
    const chat = floats.find("tray", "chat");
    floats.dock(chat.id);
    await settle();
    assert.ok(floats.shown(vm.trayGroup));
    assert.deepEqual(tabs(), ["Chat"]);
    vm.shellData.shell = {trayChat: shell.trayChat, trayToday: shell.trayToday};
    await settle();
    assert.equal(floats.find("tray", "notifications"), null);
    assert.ok(floats.find("tray", "today"));
    floats.close(vm.trayGroup.id);
    await settle();
    assert.equal(vm.trayOpen, false);
    assert.equal(vm.trayGroup, null);
    assert.ok(floats.find("tray", "today"));
    floats.close(floats.find("tray", "today").id);
    vm.shellData.shell = shell;
    await settle();
});

test("the Call tab counts the missed calls and links to them while there are some", async () => {
    const shell = vm.shellData.shell, counts = vm.shellCounts;
    vm.shellData.shell = Object.assign({}, shell, { trayDialer: "/qapps/Mail/Panel/Dialer", callsScreen: "/qapps/Mail/Calls?outcome=missed" });
    vm.shellCounts = { calls: 3 };
    vm.openTray("dialer");
    await settle();
    assert.deepEqual(tabs(), ["Today", "Alerts", "Chat", "Call"]);
    assert.equal($("#m-tray .q-tab--active .q-badge").textContent, "3");
    assert.equal(body("dialer").querySelector("#m-tray-missed-calls .q-badge").textContent, "3");
    vm.onShellNotification({ topic: "shellCounts", message: { calls: 0 } });
    await settle();
    assert.equal($("#m-tray-missed-calls"), null);
    vm.closeTray();
    vm.shellData.shell = shell;
    vm.shellCounts = counts;
    await settle();
});

test("in an app of another suite the tray and its windows are that suite's, and back the ones before are as they were left", async () => {
    const type = (key, text) => {
        const input = body(key).querySelector(".m-test-draft");
        input.value = text;
        input.dispatchEvent(new Event("input"));
        return input;
    };
    vm.openTray("today");
    await settle();
    const first = body("today").querySelector("#m-tray-today");
    type("today", "typed in the drawer");
    vm.undockTrayTab("chat");
    vm.undockTrayTab("notifications");
    await settle();
    const alerts = type("notifications", "typed in a window");
    floats.minimize(floats.find("tray", "chat").id);
    vm.openTray("today");
    await settle();
    reloads.length = 0;
    vm.shellData.suites = { home: { shell: { trayToday: "/qapps/House/Panel/Today", trayChat: "/qapps/House/Panel/Chat" }, counts: { today: 4 } } };
    vm.shellData.apps = [{ name: "House", title: "House", suite: "home", path: "/qapps/House", menu: [] }];
    vm.lastSuite = "home";
    await settle();
    assert.deepEqual(tabs(), ["Today"]);
    assert.equal(vm.trayTabs[0].loadUrl, "/apps/House/Panel/Today");
    assert.notEqual(body("today").querySelector("#m-tray-today"), first, "another screen, loaded anew");
    assert.equal(body("today").querySelector(".m-test-draft").value, "");
    // a window both have shows this suite's screen, one it has not is out of sight
    assert.equal(body("chat").closest("#m-float-body-tray-chat") !== null, true);
    assert.deepEqual(["chat", "notifications"].map((key) => [floats.find("tray", key).minimized, floats.find("tray", key).hidden]), [[true, false], [false, true]]);
    assert.equal(body("notifications"), null);
    // told of here, not to the screens left
    vm.onShellNotification({ topic: "todayItems" });
    vm.onShellNotification({ topic: "notifications" });
    assert.deepEqual(reloads.splice(0), ["m-tray-today"]);
    const suites = vm.shellData.suites;
    vm.lastSuite = "";
    vm.shellData.apps = [];
    await settle();
    assert.deepEqual(tabs(), ["Today"]);
    assert.equal(vm.trayTabs.length, 3);
    assert.equal(body("today").querySelector("#m-tray-today"), first, "the same screen");
    assert.equal(first.querySelector(".m-test-draft").value, "typed in the drawer");
    assert.equal(body("notifications").querySelector(".m-test-draft"), alerts);
    assert.deepEqual([alerts.value, floats.find("tray", "notifications").hidden], ["typed in a window", false]);
    assert.deepEqual(reloads.splice(0).sort(), ["m-tray-chat", "m-tray-notifications", "m-tray-today"], "what they missed");
    // a suite with no tray closes it, and it is open again after
    suites.home.shell = {};
    vm.shellData.apps = [{ name: "House", title: "House", suite: "home", path: "/qapps/House", menu: [] }];
    vm.lastSuite = "home";
    await settle();
    assert.deepEqual([vm.trayTabs.length, vm.trayOpen, floats.state.floats.every((float) => float.hidden)], [0, false, true]);
    vm.lastSuite = "";
    vm.shellData.apps = [];
    await settle();
    assert.deepEqual([vm.trayOpen, vm.trayTab, first.querySelector(".m-test-draft").value], [true, "today", "typed in the drawer"]);
    // a shell the user no longer has takes what was kept of it along
    vm.shellData.suites = {};
    await settle();
    assert.equal(vm.trayKept.length, 0);
    ["chat", "notifications"].forEach((key) => floats.close(floats.find("tray", key).id));
    vm.closeTray();
    await settle();
    assert.deepEqual(tabs(), ["Today", "Alerts", "Chat"]);
});

test("restored at a load: a floated tab floats again; the tray's own open state stays in sessionStorage", async () => {
    vm.undockTrayTab("notifications");
    vm.openTray("today");
    await settle();
    // a load: no windows yet, the kept state read again, then the tray restores
    floats.state.floats.splice(0);
    vm.trayOpen = false;
    vm.trayTab = "";
    await settle();
    floats.load(true);
    vm.restoreTray();
    await settle();
    assert.equal(floats.find("tray", "notifications") !== null, true);
    assert.equal(vm.trayOpen, true);
    assert.equal(vm.trayTab, "today");
    assert.equal(body("notifications").closest("#m-float-body-tray-notifications") !== null, true);
    // below 600 px nothing floats: no Undock in the strip, and the floated tab is docked
    floats.viewport = () => ({ w: 500, h: 900, top: 50 });
    floats.onViewport();
    await settle();
    assert.equal($("#m-tray-undock"), null);
    assert.equal(floats.find("tray", "notifications"), null);
    assert.deepEqual(tabs(), ["Today", "Alerts", "Chat"]);
    assert.equal(vm.undockTrayTab("chat"), false);
});
