/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
"use strict";
(function () {
const until = async (check, what, ms) => {
    const end = Date.now() + (ms || 5000);
    await Vue.nextTick();
    for (;;) {
        const value = check();
        if (value) return value;
        if (Date.now() > end) throw new Error("waited for " + what);
        await new Promise((resolve) => setTimeout(resolve, 10));
    }
};
const text = () => document.body.textContent;

// ---- the server, as the host passes it on ----
const room = { chatRoomId: "R1", roomTypeEnumId: "CrtPrivate", roomName: "Ops", displayName: "Ops", lastEventSeq: 1, isMember: true, unreadCount: 0 };
const timeline = { eventList: [{ eventSeq: 1, type: "message", senderUserId: "bob", senderName: "Bob", sentDate: Date.now() - 60000,
    body: "<p>hello</p>", bodyText: "hello", reactions: [], attachments: [] }], hasMoreBefore: false, hasMoreAfter: false };
const answers = {
    "/qapps/clientConfig": () => ({ userId: "ann", username: "ann", userFullName: "Ann", locale: "en", server: { name: "Test Server", clientApi: 4 },
        // a person who may open a second Comms app
        calls: { appRoot: "/qapps/BasicComms", appRoots: [{ path: "/qapps/BasicComms", suite: "" }, { path: "/qapps/HomeComms", suite: "home" }] }, notificationEndpoint: "/notws", darkMode: false }),
    "/shellData": () => ({ apps: [{ name: "Other", path: "/apps/other", label: "Other app" }], counts: {} }),
    "/apps/l10nCatalog": () => ({}),
    "/apps/BasicComms/Chat/chatData": () => ({ me: { userId: "ann" }, prefs: {}, roomList: [room] }),
    "/apps/BasicComms/Chat/roomView": () => ({ room, member: { lastReadEventSeq: 1 }, access: { isMember: true, canPost: true },
        memberList: [{ userId: "ann", name: "Ann" }, { userId: "bob", name: "Bob" }], timeline }),
    "/apps/BasicComms/Chat/timeline": () => timeline,
    "/apps/BasicComms/Inbox/Mail/inboxData": () => ({ accountList: [], mailboxList: [], searchList: [], totals: {}, me: { userId: "ann" }, prefs: {} }),
    "/apps/BasicComms/Inbox/Mail/threads": () => ({ threadList: [], hasMore: false, nextCursor: null, storeList: ["email"], failedStores: [], termList: [] })
};
const plainHeaders = { get: () => null };
moqui.request = (url) => {
    const answer = answers[String(url).split("?")[0]];
    moqui.noteAnswer(200, plainHeaders);
    return Promise.resolve({ ok: true, status: 200, headers: plainHeaders, json: answer ? answer() : {}, text: "" });
};
moqui.crypto.ensureDevice = () => Promise.reject({ reasonCode: "standIn", errors: "No crypto device in this test" });

// ---- the host: a build whose start screen is the bundled Chat; a link it kept for a cold start ----
const host = { pendingOpen: "/qapps/BasicComms/Inbox", remotes: [] };
const shellState = window.Vue.reactive({ accounts: [{ id: "a1", username: "ann", server: "https://s.example.com", deviceMode: "personal" }], current: "a1",
    signedIn: true, keyStore: "os", clientApi: 4, deviceMode: "choose", loadToken: null, startPath: "/qapps/BasicComms/Chat" });
const none = () => Promise.resolve([]);
window.moquiDesktop = {
    state: () => Promise.resolve(shellState),
    takeOpen: () => { const path = host.pendingOpen; host.pendingOpen = null; return Promise.resolve(path); },
    clearScopes: () => Promise.resolve(),
    socket: () => ({ readyState: 0, send() {}, close() {} }),
    outbox: { add: () => Promise.resolve({}), list: none, kinds: () => Promise.resolve({ clientApi: 3, kinds: [], internalSend: false }),
        retry: () => Promise.resolve(true), discard: () => Promise.resolve(true), on: () => () => {}, unsent: () => Promise.resolve({ operations: [], drafts: [] }) },
    drafts: { get: () => Promise.resolve(null), list: none, put: () => Promise.resolve(), remove: () => Promise.resolve(true), saveFile: () => Promise.resolve(null) },
    signOut: () => Promise.resolve(),
    openRemote: (path) => { host.remotes.push(path); return Promise.resolve(); },
    setCounts() {}, setPresence() {}, storageScope: "a1"
};

let root = null;
const mount = async () => {
    if (root) return root;
    const shell = document.createElement("div");
    shell.id = "shell";
    document.body.appendChild(shell);
    await moqui.loadScript("/files/crates/moqui-desktop/shell/js/shell.js");
    root = await until(() => moqui.webrootVue && moqui.webrootVue.commsItems && moqui.webrootVue, "the shell's root");
    return root;
};
const backButton = () => document.querySelector(".q-header button[aria-label='Back']");

test("a link at a cold start has the start screen under it: Back goes to the start screen, and there leaves the app", async () => {
    await mount();
    await until(() => root.view === "mail", "the link the host kept");
    assert.deepEqual(root.backStack, ["/qapps/BasicComms/Chat"], "the start screen under the link");
    assert.ok(!root.atStart);
    assert.ok(moqui.back.pop(), "Back goes to the start screen");
    await until(() => root.view === "chat", "the start screen");
    assert.ok(root.atStart);
    assert.equal(moqui.back.pop(), false, "at the start screen Back does nothing, so the app leaves");
    assert.equal(root.view, "chat", "and never shows the chat panel or a blank page");
    await Vue.nextTick();
    assert.ok(!backButton(), "no Back in the header at the start screen");
    assert.deepEqual(host.remotes, [], "no server page opened");
});

test("a link under another Comms app the person may open shows here, under the shell's own; one to an app that is none does not", async () => {
    await mount();
    const target = root.route("/qapps/HomeComms/Chat?chatRoomId=R1");
    assert.equal(target.view, "chat");
    assert.equal(target.pathList[0], "BasicComms");
    assert.equal(target.parameters.chatRoomId, "R1");
    assert.equal(root.route("/qapps/OtherComms/Chat?chatRoomId=R1"), null);
    assert.equal(moqui.call ? moqui.call.appRoot() : "/qapps/BasicComms", "/qapps/BasicComms");
});

test("the shell is light or dark as the user chose, whatever the system says", async () => {
    await mount();
    assert.equal(window.Quasar.Dark.mode, false, "the user's choice");
    assert.ok(document.body.classList.contains("body--light"));
});

test("the start screen is the home: no list of apps and no chat panel; Back from a place it opened goes back to it", async () => {
    await mount();
    root.goHome();
    await until(() => root.view === "chat" && root.atStart, "the home is the start screen");
    root.drawer = true;
    await Vue.nextTick();
    assert.ok(!text().includes("Applications"), "no list of apps");
    assert.ok(!text().includes("Other app"));
    assert.ok(!document.querySelector(".m-shell-chat"), "no chat panel");
    root.drawer = false;
    root.setUrl("/qapps/BasicComms/Inbox");
    await until(() => root.view === "mail", "another place");
    assert.ok(backButton(), "Back in the header away from the start screen");
    root.setUrl("/qapps/BasicComms/Chat?chatRoomId=R1");
    await until(() => root.currentParameters.chatRoomId === "R1", "a room");
    assert.ok(!root.atStart, "a place in the history is not the start");
    assert.ok(moqui.back.pop());
    await until(() => root.view === "mail", "back one step");
    assert.ok(moqui.back.pop());
    await until(() => root.view === "chat" && root.atStart, "back at the start screen");
    assert.equal(moqui.back.pop(), false);
    assert.equal(moqui.back.pop(), false, "Back again does not loop");
});

test("the Mesh radio dialog says when a message was left out, and what to do about it", async () => {
    await mount();
    const said = (name) => document.querySelector(".m-shell-mesh-" + name);
    root.meshBox.open = true;
    root.meshStatus = { available: true, configured: true, connected: true, linked: true };
    await until(() => document.querySelector(".m-shell-mesh-status"), "the radio's status");
    assert.ok(!said("contacts") && !said("shared"), "nothing to say");
    root.meshStatus = Object.assign({}, root.meshStatus, { contactsError: "no answer in time", sharedPrefixMs: 1700000000000 });
    await until(() => said("contacts") && said("shared"), "both");
    assert.ok(/no answer in time.*connect it again/.test(said("contacts").textContent), said("contacts").textContent);
    assert.ok(said("shared").textContent.includes(root.when(1700000000000)) && /remove the one/.test(said("shared").textContent), said("shared").textContent);
    root.meshBox.open = false;
    root.meshStatus = null;
    await Vue.nextTick();
});

test("a link the host opens while the shell shows the start screen goes on its history", async () => {
    await mount();
    root.goHome();
    await until(() => root.atStart, "the start screen");
    host.pendingOpen = "/qapps/BasicComms/Inbox";
    window.moquiShell.poke();
    await until(() => root.view === "mail", "the link");
    assert.ok(moqui.back.pop());
    await until(() => root.atStart, "back at the start screen");
    // a poke with no link does not move the shell
    window.moquiShell.poke();
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.ok(root.atStart);
});

test("a start screen the shell does not bundle opens as the server's page, as /qapps", async () => {
    await mount();
    shellState.startPath = "/apps/feed";
    try {
        await Vue.nextTick();
        root.goHome();
        assert.deepEqual(host.remotes, ["/qapps/feed"]);
        assert.equal(root.view, null);
        assert.ok(!root.atStart);
        assert.ok(!document.querySelector(".m-shell-chat"), "no chat panel under it");
        // the shell itself showing (offline, the server down, before the page loads): Back leaves the app, and opens nothing
        assert.equal(moqui.back.pop(), false, "Back with the shell showing and no view leaves the app");
        assert.deepEqual(host.remotes, ["/qapps/feed"], "no server page opened again");
        // the inbox opened for a count beside a web tab, then the whole window again: the shell as it was, the page not opened again
        const beside = (column) => root.onBrowse({ detail: column ? { column, tab: "mail" } : { column } });
        beside(true);
        assert.equal(root.view, "mail");
        beside(false);
        assert.equal(root.view, null);
        assert.deepEqual(host.remotes, ["/qapps/feed"]);
        // offline: the server's start page waits on the shell, which says so, and opens once the server answers
        host.remotes.length = 0;
        moqui.connection.offline = true;
        await Vue.nextTick();
        root.goHome();
        await until(() => document.querySelector(".m-shell-start-waiting"), "the notice that the app waits for the server");
        assert.deepEqual(host.remotes, [], "no page that would fail to load");
        assert.equal(moqui.back.pop(), false, "Back on the waiting shell leaves the app");
        moqui.connection.offline = false;
        await until(() => host.remotes.length, "the start page once the server answers");
        assert.deepEqual(host.remotes, ["/qapps/feed"]);
        // the server answers while the inbox shows beside a web tab: the page that waited opens as the shell comes back
        host.remotes.length = 0;
        moqui.connection.offline = true;
        await Vue.nextTick();
        root.goHome();
        beside(true);
        moqui.connection.offline = false;
        await Vue.nextTick();
        assert.deepEqual(host.remotes, []);
        beside(false);
        assert.deepEqual([host.remotes, root.view], [["/qapps/feed"], null]);
        // an offline start (the shell's start answered from the store) with no socket yet: the shell's own request
        // answered by the server opens it, and the socket opening after that opens nothing more (and reloads nothing)
        host.remotes.length = 0;
        root.$.props.offline = true;
        moqui.connection.offline = true;
        await Vue.nextTick();
        root.goHome();
        await until(() => document.querySelector(".m-shell-start-waiting"), "the notice of an offline start");
        moqui.connection.offline = false;
        await until(() => host.remotes.length, "the start page once a request is answered");
        root.socketState = "open";
        await new Promise((resolve) => setTimeout(resolve, 20));
        assert.deepEqual(host.remotes, ["/qapps/feed"], "opened exactly once");
        // and the socket first: once too
        host.remotes.length = 0;
        root.socketState = "closed";
        moqui.connection.offline = true;
        await Vue.nextTick();
        root.goHome();
        await until(() => document.querySelector(".m-shell-start-waiting"), "the notice again");
        root.socketState = "open";
        await until(() => host.remotes.length, "the start page once the socket opens");
        moqui.connection.offline = false;
        await new Promise((resolve) => setTimeout(resolve, 20));
        assert.deepEqual(host.remotes, ["/qapps/feed"], "opened exactly once");
    } finally {
        root.$.props.offline = false;
        root.socketState = null;
        moqui.connection.offline = false;
        shellState.startPath = "/qapps/BasicComms/Chat";
        host.remotes.length = 0;
    }
});

test("a cold start's link to the start screen, as /apps or /qapps, has nothing under it", async () => {
    await mount();
    shellState.startPath = "/apps/BasicComms/Chat";
    try {
        await Vue.nextTick();
        root.goHome();
        await until(() => root.atStart, "the start screen");
        root.view = null;
        root.openPathFromHost("/qapps/BasicComms/Chat");
        await until(() => root.view === "chat", "the link");
        assert.deepEqual(root.backStack, [], "not the start screen under itself");
        assert.ok(root.atStart);
    } finally {
        shellState.startPath = "/qapps/BasicComms/Chat";
    }
});

test("a start screen with a query is the start only with that query, or what took its place", async () => {
    await mount();
    shellState.startPath = "/qapps/BasicComms/Chat?chatRoomId=R1";
    try {
        await Vue.nextTick();
        root.goHome();
        await until(() => root.atStart && root.currentParameters.chatRoomId === "R1", "the start room");
        // the same view with another room and nothing before it (a history cut short) is not the start: Back goes to it
        root.setUrl("/qapps/BasicComms/Chat?chatRoomId=R2", null, null, false);
        await until(() => root.currentParameters.chatRoomId === "R2", "another room");
        assert.ok(!root.atStart, "another room is not the start");
        assert.ok(moqui.back.pop(), "Back goes to the start room");
        await until(() => root.atStart && root.currentParameters.chatRoomId === "R1", "the start room again");
        // the room a dm link of the start resolves to takes its place (replaceUrl), so Back there leaves the app
        root.replaceUrl("/qapps/BasicComms/Chat?chatRoomId=R2");
        assert.ok(root.atStart, "what replaced the start screen is the start");
        assert.equal(moqui.back.pop(), false);
    } finally {
        shellState.startPath = "/qapps/BasicComms/Chat";
    }
});

test("a start screen of Chat's single-room mode: the room alone, as a phone's messages app, and every Chat link keeps the mode", async () => {
    await mount();
    // two runs today, an hour and more apart: the day's line with its time, then a line of the time alone; two of mine in a run
    const day = new Date(); day.setHours(0, 0, 0, 0);
    const at = (minutes) => day.getTime() + minutes * 60000;
    const message = (seq, sender, minutes, text) => ({ eventSeq: seq, type: "message", senderUserId: sender, senderName: sender === "ann" ? "Ann" : "Bob",
        sentDate: at(minutes), body: "<p>" + text + "</p>", bodyText: text, reactions: [], attachments: [] });
    const before = timeline.eventList;
    timeline.eventList = [message(1, "bob", 10, "are you there"), message(2, "ann", 12, "yes"), message(3, "ann", 13, "what is it"), message(4, "bob", 95, "later then")];
    shellState.startPath = "/qapps/BasicComms/Chat?single=true";
    try {
        root.view = null;
        await Vue.nextTick();
        root.goHome();
        // no chatRoomId: the first of the user's rooms, in the start screen's place
        await until(() => root.currentParameters.chatRoomId === "R1", "the first room");
        assert.equal(root.currentParameters.single, "true", "the room's link keeps the mode");
        assert.ok(root.atStart, "the room is the start: Back leaves the app");
        await until(() => document.querySelector(".m-chat-single-room .m-chat-phone .m-chat-msg"), "the room in bubbles");
        // no chrome: the shell's header and drawer are hidden, and the rail of rooms is not shown
        assert.ok(document.body.classList.contains("m-chat-single"));
        assert.equal(getComputedStyle(document.querySelector(".q-header")).display, "none", "no header");
        const search = document.getElementById("ChatRoomSearch");
        assert.ok(!search || !search.offsetParent, "no rail of rooms");
        assert.ok(!document.querySelector(".m-chat-phone button[aria-label='Back to chats']"), "no Back to the rooms");
        // the time lines and the runs
        const lines = Array.from(document.querySelectorAll(".m-chat-phone .m-chat-day")).map((el) => el.textContent.trim());
        assert.equal(lines.length, 2, JSON.stringify(lines));
        assert.ok(lines[0].startsWith("Today • "), lines[0]);
        assert.ok(document.querySelectorAll(".m-chat-phone .m-chat-day-time").length === 1 && !lines[1].includes("•"), lines[1]);
        const mine = Array.from(document.querySelectorAll(".m-chat-phone .m-chat-msg.m-chat-mine"));
        assert.equal(mine.length, 2);
        assert.ok(mine[0].classList.contains("m-chat-join-next") && !mine[1].classList.contains("m-chat-join-next"), "a run's corners");
        assert.ok(mine[1].classList.contains("m-chat-grouped"));
        // Sign out is in the room's menu, and is the shell's (its confirm)
        document.querySelector(".m-chat-phone button[aria-label='Room']").click();
        const signOut = await until(() => document.querySelector(".m-chat-sign-out"), "Sign out in the room's menu");
        assert.ok(!document.body.textContent.includes("Leave the room"), "nothing that leaves the room");
        signOut.click();
        await until(() => root.signOutBox.open, "the shell's sign-out confirm");
        root.signOutBox.open = false;
        // a notification's link to a room keeps the mode
        root.openPathFromHost("/qapps/BasicComms/Chat?chatRoomId=R1&eventSeq=4");
        await until(() => String(root.currentParameters.eventSeq) === "4", "the notification's room");
        assert.equal(root.currentParameters.single, "true");
    } finally {
        timeline.eventList = before;
        shellState.startPath = "/qapps/BasicComms/Chat";
        root.signOutBox.open = false;
        root.goHome();
    }
    // the mode off: the chrome is back
    await until(() => !document.body.classList.contains("m-chat-single"), "the chrome back");
    assert.notEqual(getComputedStyle(document.querySelector(".q-header")).display, "none");
});

test("desktop layouts reuse the home Chat panel while Inbox takes the page and never load server UI into home", async () => {
    await mount();
    shellState.startPath = "";
    root.goHome();
    await until(() => document.querySelector(".m-shell-chat"), "home Chat");
    const panel = document.querySelector(".m-shell-chat");
    assert.ok(root.layoutEnabled);
    assert.ok(root.floatHomeChat());
    await until(() => panel.closest("[data-float-kind=homeChat]"), "Chat in its own window");
    const windowBar = panel.closest("[data-float-kind=homeChat]").querySelector("[data-float-bar]");
    assert.ok(windowBar.querySelector("button[aria-label='Open in Comms']"), "Chat actions share the floating title bar");
    assert.ok(!panel.querySelector("button[aria-label='Open in Comms']"), "no second toolbar");
    const before = host.remotes.length;
    await root.layoutScreen("/apps/BasicComms/Inbox/Mail", false);
    await until(() => root.view === "mail", "the bundled Inbox");
    assert.equal(root.homePanel.url("markAllRead"), "/apps/BasicComms/Chat/markAllRead", "the floating panel still uses Chat transitions");
    const setup = await until(() => document.querySelector(".m-inbox-setup"), "setup card for an empty account");
    setup.style.width = "284px";
    const copy = setup.querySelector(".col").getBoundingClientRect();
    assert.ok(copy.width > 180 && setup.querySelector("button").getBoundingClientRect().top >= copy.bottom,
        "a narrow mail list wraps the action below the explanatory text");
    assert.equal(document.querySelector(".m-shell-chat"), panel);
    moqui.connection.offline = true;
    assert.equal(await root.layoutScreen("/apps/other", true), false);
    assert.equal(host.remotes.length, before);
    moqui.connection.offline = false;
    moqui.floats.dock(moqui.floats.find("homeChat", "").id);
    await until(() => panel.closest(".m-shell-home"), "same panel docked again");
    assert.ok(panel.querySelector("button[aria-label='Open in Comms']"), "docking brings back the panel toolbar");
    assert.equal(root.view, null);
    assert.equal(document.querySelectorAll(".m-shell-chat").length, 1);
    assert.ok(root.floatHomeChat());
    shellState.startPath = "/qapps/BasicComms/Chat";
    await Vue.nextTick();
    assert.equal(moqui.floats.find("homeChat", ""), null);
});
})();
