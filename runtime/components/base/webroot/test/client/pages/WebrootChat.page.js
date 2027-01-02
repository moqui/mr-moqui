// The chat store, in the page. Was js/WebrootChat.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
const chat = moqui.chat;
const compiler = globalThis.VueCompilerDOM;

const freshState = () => ({ me: null, presence: {}, unread: {}, typing: {}, reads: {}, openRooms: {}, statusDialog: false, outbox: [], sending: {},
    online: true, connected: null });
const push = (topic, message) => ({ topic, message });
const event = (fields) => Object.assign({ chatRoomId: "R1", type: "message", senderUserId: "bob", sentDate: 1000, mentions: [], content: {} }, fields);

test("presence and status from the userStatus topic, the user's own with the status chosen", () => {
    const state = freshState();
    assert.deepEqual(chat.reduce(state, push("userStatus", { userId: "bob", presence: "away", statusText: "Lunch", emoji: "🍜" }), "ann", 5),
        { kind: "presence", userId: "bob", presence: "away" });
    assert.equal(state.presence.bob.presence, "away");
    assert.equal(state.presence.bob.statusText, "Lunch");
    chat.reduce(state, push("userStatus", JSON.stringify({ userId: "ann", presence: "offline", self: true, status: "invisible" })), "ann", 6);
    assert.equal(state.me.status, "invisible");
    assert.equal(state.presence.ann.presence, "offline");
    assert.equal(chat.reduce(state, push("userStatus", { presence: "online" }), "ann", 7), null, "no user, nothing");
    assert.equal(chat.reduce(state, { topic: "userStatus" }, "ann", 7), null);
    assert.equal(chat.reduce(state, null, "ann", 7), null);
});

test("who types in two tabs is said with both, and the user's own typing in another tab only there", () => {
    const state = freshState(), was = moqui.tab;
    moqui.tab = { id: "0f1e2d3c4b5a", label: "0f1e" };
    const types = (more, now) => chat.reduce(state, push("chatRoom:R1", Object.assign({ kind: "typing", chatRoomId: "R1", userId: "bob", typing: true }, more)), "ann", now || 1000);
    const said = (ids) => chat.typingNames(state, "R1", ids || chat.typingUsers(state, "R1", 2000), (id) => ({ bob: "Bob", cat: "Cat" })[id]);
    try {
        types({ tabs: ["9b7e", "a3f2"] });
        assert.deepEqual(chat.typingUsers(state, "R1", 2000), ["bob"], "one person");
        assert.deepEqual(said(), ["Bob · 9b7e", "Bob · a3f2"]);
        types({ userId: "cat" });
        assert.deepEqual(said(), ["Bob", "Cat"], "with somebody else, people");
        types({});
        assert.deepEqual(said(["bob"]), ["Bob"], "one tab again");
        types({ userId: "ann", own: true, tab: "0f1e" });
        assert.deepEqual(chat.typingOwnTabs(state, "R1", 2000), [], "this tab's own");
        types({ userId: "ann", own: true, tab: "a3f2" });
        assert.deepEqual(chat.typingOwnTabs(state, "R1", 2000), ["a3f2"]);
        assert.ok(!chat.typingUsers(state, "R1", 2000).includes("ann"));
        assert.deepEqual(chat.typingOwnTabs(state, "R1", 8000), []);
        types({ userId: "ann", own: true, tab: "a3f2", typing: false });
        assert.deepEqual(chat.typingOwnTabs(state, "R1", 2000), []);
    } finally {
        moqui.tab = was;
    }
});

test("typing comes and goes, a message ends it; read markers are kept by room and user", () => {
    const state = freshState();
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "bob", typing: true }), "ann", 1000);
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "cat", typing: true }), "ann", 1000);
    assert.deepEqual(chat.typingUsers(state, "R1", 2000), ["bob", "cat"]);
    assert.deepEqual(chat.typingUsers(state, "R1", 8000), [], "a typing signal lasts a few seconds");
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "cat", typing: false }), "ann", 1500);
    assert.deepEqual(chat.typingUsers(state, "R1", 2000), ["bob"]);
    chat.reduce(state, push("chatRoom:R1", { kind: "event", chatRoomId: "R1", eventSeq: 4, event: event({ eventSeq: 4 }) }), "ann", 1600);
    assert.deepEqual(chat.typingUsers(state, "R1", 2000), []);
    const read = chat.reduce(state, push("chatRoom:R1", { kind: "read", chatRoomId: "R1", userId: "bob", lastReadEventSeq: 4 }), "ann", 1700);
    assert.deepEqual(read, { kind: "read", chatRoomId: "R1", userId: "bob", lastReadEventSeq: 4 });
    assert.deepEqual(state.reads.R1, { bob: 4 });
});

test("unread and mention counts: others' messages in rooms not shown, cleared by a read marker of this user", () => {
    const state = freshState();
    const send = (room, fields) => chat.reduce(state, push("chatRoom:" + room, { kind: "event", chatRoomId: room, event: event(Object.assign({ chatRoomId: room }, fields)) }), "ann", 1);
    send("R1", { eventSeq: 2 });
    send("R1", { eventSeq: 3, mentions: ["ann"] });
    send("R1", { eventSeq: 4, senderUserId: "ann" });
    send("R1", { eventSeq: 5, type: "reaction" });
    send("R2", { eventSeq: 7 });
    assert.deepEqual(chat.unreadOf(state, "R1"), { unread: 2, mentions: 1 });
    assert.equal(chat.unreadTotal(state), 3);
    state.openRooms.R2 = 1;
    send("R2", { eventSeq: 8 });
    assert.deepEqual(chat.unreadOf(state, "R2"), { unread: 1, mentions: 0 }, "a room shown now does not count");
    assert.deepEqual(chat.reduce(state, push("chatUser:ann", { kind: "read", chatRoomId: "R1", lastReadEventSeq: 5 }), "ann", 2),
        { kind: "read", chatRoomId: "R1", userId: "ann", all: false, lastReadEventSeq: 5 });
    assert.deepEqual(chat.unreadOf(state, "R1"), { unread: 0, mentions: 0 });
    chat.reduce(state, push("chatUser:ann", { kind: "read", all: true }), "ann", 3);
    assert.equal(chat.unreadTotal(state), 0);
    send("R3", { eventSeq: 2 });
    assert.deepEqual(chat.reduce(state, push("chatUser:ann", { kind: "room", action: "left", chatRoomId: "R3" }), "ann", 4),
        { kind: "room", chatRoomId: "R3", action: "left" });
    assert.equal(state.unread.R3, undefined);
    assert.equal(chat.reduce(state, push("chatUser:ann", { kind: "other" }), "ann", 5), null);
});

test("Spam & blocked (Comms-Messaging §18.3 phase 11): a filtered room is level none and counts nothing; the server's counts reset a room they no longer name; hidden messages fold into one line", () => {
    const state = Object.assign(freshState(), { levels: { R1: "all" } });
    assert.equal(chat.levelOf("CnlAll", false, "spam"), "none");
    assert.equal(chat.levelOf("CnlAll", false, null), "all");
    state.unread.R1 = { unread: 3, mentions: 1 };
    chat.reduce(state, push("chatUser:ann", { kind: "room", action: "settings", chatRoomId: "R1", notificationLevelEnumId: "CnlAll", filtered: "spam" }), "ann", 1);
    assert.equal(state.levels.R1, "none");
    assert.deepEqual(chat.unreadOf(state, "R1"), { unread: 0, mentions: 0 });
    chat.reduce(state, push("chatUser:ann", { kind: "room", action: "settings", chatRoomId: "R1", notificationLevelEnumId: "CnlAll", filtered: null }), "ann", 2);
    assert.equal(state.levels.R1, "all");
    state.unread = { R1: { unread: 2, mentions: 0 }, R2: { unread: 4, mentions: 1 } };
    chat.applyCounts(state, { R2: { unread: 1, mentions: 0, counted: 1 }, R3: { unread: 5, mentions: 2 } });
    assert.deepEqual(state.unread, { R1: { unread: 0, mentions: 0 }, R2: { unread: 1, mentions: 0 }, R3: { unread: 5, mentions: 2 } });
    const out = [];
    const rows = [event({ eventSeq: 1 }), event({ eventSeq: 2, hidden: "blocked" }), event({ eventSeq: 3, hidden: "blocked" }), event({ eventSeq: 4 }), event({ eventSeq: 5, hidden: "blocked" })];
    const kinds = rows.map((row) => chat.hiddenLine(out, row) ? "h" : (out.push({ kind: "message", eventSeq: row.eventSeq }), "m"));
    assert.deepEqual(kinds, ["m", "h", "h", "m", "h"]);
    assert.deepEqual(out.map((row) => row.kind), ["message", "hidden", "message", "hidden"]);
    assert.equal(out[1].eventSeq, 2);
});

test("a pushed event merged into a timeline: messages in order, edits, reactions, redactions, pins and threads", () => {
    const list = [event({ eventSeq: 2, bodyText: "one", reactions: [], threadReplyCount: 0 }), event({ eventSeq: 5, bodyText: "three" })];
    chat.applyEvent(list, event({ eventSeq: 3, bodyText: "two" }), "ann");
    chat.applyEvent(list, event({ eventSeq: 3, bodyText: "two again" }), "ann");
    assert.deepEqual(list.map((item) => item.bodyText), ["one", "two", "three"], "in order, once");
    assert.equal(list[1].redacted, false);
    chat.applyEvent(list, event({ eventSeq: 6, type: "edit", editsEventSeq: 3, body: "<p>two, edited</p>", bodyText: "two, edited", sentDate: 2000 }), "ann");
    assert.equal(list[1].body, "<p>two, edited</p>");
    assert.equal(list[1].edited, true);
    assert.equal(list.length, 3, "an edit is not a row");
    chat.applyEvent(list, event({ eventSeq: 7, type: "reaction", relatesToEventSeq: 2, senderUserId: "ann", content: { key: "👍" } }), "ann");
    chat.applyEvent(list, event({ eventSeq: 8, type: "reaction", relatesToEventSeq: 2, senderUserId: "bob", content: { key: "👍" } }), "ann");
    chat.applyEvent(list, event({ eventSeq: 9, type: "reaction", relatesToEventSeq: 2, senderUserId: "bob", content: { key: "🎉" } }), "ann");
    assert.deepEqual(list[0].reactions, [{ key: "👍", count: 2, userIds: ["ann", "bob"], mine: true }, { key: "🎉", count: 1, userIds: ["bob"], mine: false }]);
    chat.applyEvent(list, event({ eventSeq: 10, type: "redaction", relatesToEventSeq: 7, senderUserId: "ann", content: { target: "reaction", messageSeq: 2, key: "👍" } }), "ann");
    chat.applyEvent(list, event({ eventSeq: 11, type: "redaction", relatesToEventSeq: 9, senderUserId: "bob", content: { target: "reaction", messageSeq: 2, key: "🎉" } }), "ann");
    assert.deepEqual(list[0].reactions, [{ key: "👍", count: 1, userIds: ["bob"], mine: false }]);
    // a thread reply counts on its root in the main timeline, and is a row of that thread
    chat.applyEvent(list, event({ eventSeq: 12, threadRootEventSeq: 2, bodyText: "reply", sentDate: 3000 }), "ann");
    assert.equal(list.length, 3);
    assert.equal(list[0].threadReplyCount, 1);
    assert.equal(list[0].threadLastDate, 3000);
    const thread = [event({ eventSeq: 2, bodyText: "one" })];
    chat.applyEvent(thread, event({ eventSeq: 12, threadRootEventSeq: 2, bodyText: "reply" }), "ann", 2);
    chat.applyEvent(thread, event({ eventSeq: 13, bodyText: "main timeline" }), "ann", 2);
    assert.deepEqual(thread.map((item) => item.bodyText), ["one", "reply"]);
    // a pin marks its message and is a row too; a redaction removes the content
    chat.applyEvent(list, event({ eventSeq: 14, type: "pin", relatesToEventSeq: 5, senderUserId: "ann", content: { pinned: true } }), "ann");
    assert.equal(list[2].pinned, true);
    assert.equal(list[3].type, "pin");
    chat.applyEvent(list, event({ eventSeq: 15, type: "redaction", relatesToEventSeq: 5, content: { target: "message" } }), "ann");
    assert.equal(list[2].redacted, true);
    assert.equal(list[2].body, null);
    assert.equal(list[2].pinned, false);
    assert.equal(list.length, 4, "a redaction is not a row");
    assert.equal(chat.applyEvent(null, event({ eventSeq: 1 })), null);
});

test("an external actor of a bridged room reacts and takes it back; a delivery update keeps the message's own fields", () => {
    const list = [event({ eventSeq: 2, bodyText: "one", reactions: [] })];
    chat.applyEvent(list, event({ eventSeq: 3, type: "reaction", relatesToEventSeq: 2, senderUserId: null, senderActorId: "XA100000", content: { key: "👍" } }), "ann");
    chat.applyEvent(list, event({ eventSeq: 4, type: "reaction", relatesToEventSeq: 2, senderUserId: null, senderActorId: "XA100001", content: { key: "👍" } }), "ann");
    assert.deepEqual(list[0].reactions, [{ key: "👍", count: 2, userIds: ["XA100000", "XA100001"], mine: false }]);
    chat.applyEvent(list, event({ eventSeq: 5, type: "redaction", relatesToEventSeq: 3, senderUserId: null, senderActorId: "XA100000",
        content: { target: "reaction", messageSeq: 2, key: "👍" } }), "ann");
    assert.deepEqual(list[0].reactions, [{ key: "👍", count: 1, userIds: ["XA100001"], mine: false }]);
    chat.applyUpdate(list, { eventSeq: 2, fields: { delivery: { state: "failed", retryable: true, destinations: [{ state: "failed", networkName: "SMS" }] } } }, "ann");
    assert.equal(list[0].delivery.state, "failed");
    assert.equal(list[0].bodyText, "one");
});

test("the user's own dot and do not disturb: no toasts, the notifications still come", () => {
    const saved = { state: chat.state, vm: chat.vm, me: chat.me };
    chat.state = freshState();
    let display = true;
    chat.vm = { notificationClient: { disableDisplay: () => { display = false; }, enableDisplay: () => { display = true; } } };
    chat.me = "ann";
    assert.equal(chat.myPresence(), "");
    chat.setMe({ status: "online", presence: "online", autoAwayMinutes: 15 });
    assert.equal(chat.myPresence(), "online");
    assert.equal(chat.autoAwayMinutes, 15);
    assert.equal(chat.presenceOf("ann"), "online");
    chat.setMe({ status: "dnd", presence: "dnd" });
    assert.equal(chat.myPresence(), "dnd");
    assert.equal(chat.quiet(), true);
    assert.equal(display, false, "toasts are off");
    chat.receive(push("userStatus", { userId: "ann", presence: "online", self: true, status: "online" }));
    assert.equal(chat.quiet(), false);
    assert.equal(display, true);
    chat.setMe({ status: "invisible", presence: "offline" });
    assert.equal(chat.myPresence(), "offline", "invisible is a grey dot");
    chat.setMe({ status: "online", presence: "away" });
    assert.equal(chat.myPresence(), "away", "idle: away");
    chat.state.presence.bob = { presence: "dnd" };
    assert.equal(chat.presenceOf("bob"), "dnd");
    assert.equal(chat.presenceOf("cat"), "", "not known yet");
    assert.equal(chat.presenceOf(""), "");
    Object.assign(chat, saved);
});

test("the clear-at choices and the idle time", () => {
    const now = new Date(2026, 9, 21, 10, 30, 0).getTime(); // a Wednesday
    assert.equal(chat.clearAt(0, now), null);
    assert.equal(chat.clearAt(30, now), now + 30 * 60000);
    assert.equal(chat.clearAt("240", now), now + 240 * 60000);
    const today = new Date(chat.clearAt("today", now));
    assert.deepEqual([today.getDate(), today.getHours(), today.getMinutes()], [21, 23, 59]);
    const week = new Date(chat.clearAt("week", now));
    assert.deepEqual([week.getDay(), week.getDate(), week.getHours()], [0, 25, 23]);
    assert.deepEqual(chat.clearOptions().map((option) => option.value), [0, 30, 60, 240, "today", "week"]);
    assert.equal(chat.clearOptions({ today: "Hoy" })[4].label, "Hoy");
    assert.equal(chat.idleSeconds(1000, 62500), 61);
    assert.equal(chat.idleSeconds(5000, 1000), 0);
    assert.equal(chat.backFromIdle(600, 10), true);
    assert.equal(chat.backFromIdle(599, 10), false);
    assert.equal(chat.backFromIdle(700, 30), false);
    assert.equal(chat.dot("invisible"), "offline");
    assert.equal(chat.dot("nope"), "");
});

test("the status dialog's presets: the user's CHAT_STATUS_PRESETS, else the defaults localized; a preset fills the dialog", () => {
    const defaults = chat.statusPresets({}, (text) => "~" + text);
    assert.equal(defaults.length, 5);
    assert.deepEqual(defaults[0], { emoji: "📅", text: "~In a meeting", clearAfter: 60 });
    assert.deepEqual(defaults.map((preset) => preset.clearAfter), [60, 30, "today", "today", 0]);
    const kept = JSON.stringify([{ emoji: "🚀", text: "Shipping", clearAfter: "240" }, { text: "Lunch", clearAfter: "45" }, { emoji: "" , text: "" },
        { emoji: "🌙", clearAfter: "week" }]);
    // the user's own are as they wrote them (not localized); a clear-after that is not a choice of the dialog is never
    assert.deepEqual(chat.statusPresets({ CHAT_STATUS_PRESETS: kept }, (text) => "~" + text), [
        { emoji: "🚀", text: "Shipping", clearAfter: 240 }, { emoji: "", text: "Lunch", clearAfter: 0 }, { emoji: "🌙", text: "", clearAfter: "week" }]);
    // an empty list is the user's choice; text that is not JSON is the defaults
    assert.deepEqual(chat.statusPresets({ CHAT_STATUS_PRESETS: "[]" }), []);
    assert.equal(chat.statusPresets({ CHAT_STATUS_PRESETS: "not json" }).length, 5);
    assert.equal(chat.statusPresets({ CHAT_STATUS_PRESETS: JSON.stringify(new Array(20).fill({ text: "x" })) }).length, 12);
    const dialog = moqui.qvtComponents["m-user-status-dialog"];
    const self = Object.assign(dialog.data(), { clearOptions: chat.clearOptions({}) });
    dialog.methods.usePreset.call(self, { emoji: "🚀", text: "Shipping", clearAfter: 240 });
    assert.deepEqual([self.emoji, self.text, self.clear], ["🚀", "Shipping", 240]);
    assert.equal(dialog.methods.clearLabel.call(self, 240), "4 hours");
    assert.equal(dialog.methods.clearLabel.call(self, 0), "");
});

test("a typing signal with forSeconds lasts that long, at most 180 seconds; typing false or a message ends it", () => {
    const state = freshState();
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "bob", typing: true, forSeconds: 60 }), "ann", 1000);
    assert.deepEqual(chat.typingUsers(state, "R1", 40000), ["bob"], "shown for its forSeconds");
    assert.deepEqual(chat.typingUsers(state, "R1", 62000), [], "gone after its forSeconds");
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "bob", typing: true, forSeconds: 9999 }), "ann", 1000);
    assert.deepEqual(chat.typingUsers(state, "R1", 182000), [], "never more than 180 seconds");
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "bob", typing: true, forSeconds: 60 }), "ann", 1000);
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "bob", typing: false }), "ann", 2000);
    assert.deepEqual(chat.typingUsers(state, "R1", 3000), [], "typing false ends it");
});

test("the tray's Chat tab reloads for an event no screen listens to, never for typing or a read marker", () => {
    assert.equal(chat.trayReloads(push("chatRoom:R1", { kind: "typing" })), false);
    assert.equal(chat.trayReloads(push("chatRoom:R1", { kind: "read" })), false);
    assert.equal(chat.trayReloads(push("chatRoom:R1", { kind: "event" })), true);
    assert.equal(chat.trayReloads({ topic: "chatRoom:R1" }), true);
    const off = chat.on("event", () => {});
    assert.equal(chat.trayReloads(push("chatRoom:R1", { kind: "event" })), false, "a live room list or room");
    off();
    assert.equal(chat.trayReloads(push("chatRoom:R1", { kind: "event" })), true);
});

test("listeners hear the reduced messages; one that throws does not stop the others", () => {
    const saved = { state: chat.state, me: chat.me };
    chat.state = freshState();
    chat.me = "ann";
    const heard = [];
    const offs = [chat.on("event", () => { throw new Error("broken listener"); }), chat.on("event", (payload) => heard.push(payload.event.eventSeq)),
        chat.on("typing", (payload) => heard.push("typing " + payload.userId))];
    const errors = console.error;
    console.error = () => {};
    chat.receive(push("chatRoom:R1", { kind: "event", chatRoomId: "R1", event: event({ eventSeq: 9 }) }));
    chat.receive(push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "bob", typing: true }));
    chat.receive(push("shellCounts", { chat: 1 }));
    console.error = errors;
    assert.deepEqual(heard, [9, "typing bob"]);
    offs.forEach((off) => off());
    Object.assign(chat, saved);
});

test("the store starts once: its topics, the user's status, the counts and a heartbeat; presence asks go as one request", async () => {
    const requests = [];
    const listeners = [];
    const original = moqui.request;
    moqui.request = (url, options) => {
        requests.push({ url, method: (options && options.method) || "GET", params: options && options.params });
        let json = {};
        if (url.endsWith("/userStatus") || url.endsWith("/userStatusHeartbeat")) json = { myStatus: { status: "online", presence: "online", autoAwayMinutes: 10 } };
        if (url.endsWith("/chatUnread")) json = { roomCounts: { R1: { unread: 2, mentions: 1 } } };
        if (url.endsWith("/userStatuses")) json = { statusMap: { bob: { presence: "away" }, cat: { presence: "online" } } };
        return Promise.resolve({ json });
    };
    const client = { registerListener: (topic, fn) => listeners.push(topic), disableDisplay() {}, enableDisplay() {} };
    chat.state = freshState();
    chat.start({ userId: "ann", appRootPath: "", notificationClient: client });
    chat.start({ userId: "ann", appRootPath: "", notificationClient: client });
    clearInterval(chat.beatTimer);
    clearInterval(chat.flushTimer);
    assert.deepEqual(listeners, ["ALL", "chatUser:ann", "userStatus"]);
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert.deepEqual(requests.map((request) => request.method + " " + request.url), ["GET /userStatus", "GET /chatUnread", "POST /userStatusHeartbeat"]);
    assert.equal(typeof requests[2].params.idleSeconds, "number");
    assert.deepEqual(chat.unreadOf(chat.state, "R1"), { unread: 2, mentions: 1 });
    assert.equal(chat.myPresence(), "online");
    // the avatars of a page ask at once: one request, and not again soon
    chat.watchUsers(["bob", "ann"]);
    chat.watchUsers(["cat", "bob"]);
    await new Promise((resolve) => setTimeout(resolve, 80));
    const asked = requests.filter((request) => request.url.endsWith("/userStatuses"));
    assert.equal(asked.length, 1);
    assert.equal(asked[0].params.userIds, "bob,cat");
    assert.equal(chat.presenceOf("bob"), "away");
    chat.watchUsers(["bob"]);
    await new Promise((resolve) => setTimeout(resolve, 80));
    assert.equal(requests.filter((request) => request.url.endsWith("/userStatuses")).length, 1);
    // a room shown: its topic, and its count read
    chat.openRoom("R1");
    assert.deepEqual(chat.unreadOf(chat.state, "R1"), { unread: 0, mentions: 0 });
    assert.equal(listeners[listeners.length - 1], "chatRoom:R1");
    chat.closeRoom("R1");
    assert.equal(chat.state.openRooms.R1, undefined);
    // typing goes at most every 3 seconds, and once when it stops
    chat.typing("R1");
    chat.typing("R1");
    chat.typing("R1", false);
    chat.typing("R1", false);
    const typed = requests.filter((request) => request.url.endsWith("/chatTyping"));
    assert.deepEqual(typed.map((request) => request.params.typing), [true, false]);
    assert.ok(typed.every((request) => request.method === "POST" && request.params.tab === moqui.tab.id && !request.url.includes(moqui.tab.id)), "the tab in the body");
    // the status of the account menu, with a clear-at time
    await chat.setStatus({ status: "dnd", statusText: "Focus", clearAt: 30 });
    const set = requests.filter((request) => request.url.endsWith("/setUserStatus"))[0];
    assert.equal(set.method, "POST");
    assert.equal(set.params.status, "dnd");
    assert.ok(set.params.clearAtDate > Date.now(), "clear-at as epoch millis");
    assert.equal(set.params.clearAt, undefined);
    moqui.request = original;
});

test("the account menu's components compile, and WebrootVue.qvt.js registers them before the shell", () => {
    ["m-user-status-menu", "m-user-status-dialog", "m-chat-assist-card"].forEach((name) => {
        const comp = moqui.qvt.components[name];
        assert.ok(comp && comp.template, name);
        const errors = [];
        compiler.compile(comp.template, { mode: "function", onError: (err) => errors.push(err.message) });
        assert.deepEqual(errors, [], name);
    });
    const shell = moqui.qvt.components["m-qapps-root"].template;
    assert.match(shell, /<m-user-status-menu v-if="chatStatus"><\/m-user-status-menu>/);
    assert.match(shell, /<m-user-status-dialog v-if="chatStatus"><\/m-user-status-dialog>/);
    assert.match(shell, /<m-avatar :name="userFullName \|\| username" :user-id="userId"/);
    const avatar = moqui.qvt.components["m-avatar"];
    assert.ok(avatar.props.userId);
    // an avatar's dot: its presence, else the store's for its user
    const saved = { state: chat.state, me: chat.me };
    chat.state = freshState();
    chat.state.presence.bob = { presence: "away" };
    assert.equal(avatar.computed.shownPresence.call({ presence: "", userId: "bob" }), "away");
    assert.equal(avatar.computed.shownPresence.call({ presence: "dnd", userId: "bob" }), "dnd");
    assert.equal(avatar.computed.shownPresence.call({ presence: "" }), "");
    Object.assign(chat, saved);
    const menu = moqui.qvt.components["m-user-status-menu"];
    assert.deepEqual(menu.computed.options.call({ labels: chat.labels }).map((option) => option.value + ":" + option.dot),
        ["online:online", "away:away", "dnd:dnd", "invisible:offline"]);
});

test("a thread reply names its root's last reply; a pushed update changes a message and keeps what is mine", () => {
    const list = [event({ eventSeq: 2, bodyText: "root", threadReplyCount: 0 }),
        event({ eventSeq: 3, bodyText: "poll", poll: { question: "Lunch?", mine: [1], options: [{ id: 1, text: "Pizza", voteCount: 1, mine: true },
            { id: 2, text: "Sushi", voteCount: 0, mine: false }] } })];
    chat.applyEvent(list, event({ eventSeq: 4, threadRootEventSeq: 2, senderUserId: "bob", sentDate: 4000 }), "ann");
    assert.equal(list[0].threadLastEventSeq, 4);
    assert.equal(list[0].threadLastUserId, "bob");
    const state = freshState();
    const update = chat.reduce(state, push("chatRoom:R1", { kind: "update", chatRoomId: "R1", eventSeq: 3, threadRootEventSeq: null,
        fields: { poll: { question: "Lunch?", options: [{ id: 2, text: "Sushi", voteCount: 1 }, { id: 1, text: "Pizza", voteCount: 1 }] } } }), "ann", 1);
    assert.equal(update.kind, "update");
    assert.equal(update.eventSeq, 3);
    assert.equal(chat.reduce(state, push("chatRoom:R1", { kind: "update", eventSeq: 3 }), "ann", 1), null, "no fields, nothing");
    assert.equal(chat.trayReloads(push("chatRoom:R1", { kind: "update" })), false);
    chat.applyUpdate(list, update, "ann");
    const poll = list[1].poll;
    assert.deepEqual(poll.mine, [1], "my votes stay: the push has none");
    assert.deepEqual(poll.options.map((option) => [option.id, option.voteCount, option.mine]), [[2, 1, false], [1, 1, true]]);
    chat.applyUpdate(list, { eventSeq: 2, fields: { linkPreviews: [{ url: "https://example.com/", title: "Example" }] } }, "ann");
    assert.equal(list[0].linkPreviews[0].title, "Example");
    chat.applyUpdate(list, { eventSeq: 9, fields: { linkPreviews: [] } }, "ann");
    assert.equal(list.length, 2, "a message not in the list is left");
});

test("the outbox: at most 50 items of 64 KB, by room and thread, files that wait too long, and what a failed send does next", () => {
    let list = [];
    for (let n = 0; n < 50; n++) list = chat.outboxAdd(list, { clientRef: "c" + n, chatRoomId: "R1" });
    assert.equal(list.length, 50);
    assert.equal(chat.outboxAdd(list, { clientRef: "c50", chatRoomId: "R1" }), null, "full");
    assert.equal(chat.outboxAdd([], { clientRef: "big", chatRoomId: "R1", params: { body: "x".repeat(70 * 1024) } }), null, "too large");
    assert.equal(chat.outboxAdd([], { chatRoomId: "R1" }), null, "no clientRef");
    assert.equal(chat.outboxRemove(list, "c3").length, 49);
    const now = 100 * 3600 * 1000;
    const items = [{ clientRef: "a", chatRoomId: "R1", createdDate: now }, { clientRef: "b", chatRoomId: "R1", threadRootEventSeq: 7, createdDate: now },
        { clientRef: "c", chatRoomId: "R2", createdDate: now }, { clientRef: "d", chatRoomId: "R1", hasFiles: true, createdDate: now - 21 * 3600 * 1000, status: "waiting" }];
    assert.deepEqual(chat.outboxFor(items, "R1", null, now).map((item) => item.clientRef), ["a", "d"]);
    assert.deepEqual(chat.outboxFor(items, "R1", 7, now).map((item) => item.clientRef), ["b"]);
    assert.equal(chat.outboxFor(items, "R1", null, now)[1].status, "failed", "its files are about to go");
    assert.equal(chat.outboxFor(items, "R1", null, now)[1].expired, true);
    assert.deepEqual([0, 408, 429, 500, 503].map(chat.classify), ["retry", "retry", "retry", "retry", "retry"]);
    assert.deepEqual([401, 403].map(chat.classify), ["hold", "hold"]);
    // a 403 with the application's reason is a permission refusal: a sign-in does not change it (MD5-5)
    assert.equal(chat.classify(403, { errors: "You may not post in this room" }), "fail");
    assert.equal(chat.classify(403, {}), "hold");
    assert.equal(chat.classify(403, { errors: "  " }), "hold", "an empty reason is none");
    assert.equal(chat.classify(403, { errors: ["", " "] }), "hold");
    assert.deepEqual([400, 404, 200].map(chat.classify), ["fail", "fail", "fail"]);
    assert.deepEqual([1, 2, 3, 4, 9].map(chat.backoff), [2000, 5000, 15000, 60000, 60000]);
});

const until = async (check, what) => {
    for (let i = 0; i < 200; i++) { const found = await check(); if (found) return found; await new Promise((resolve) => setTimeout(resolve, 10)); }
    throw new Error("not in time: " + what);
};
// what a test kept under a storage scope, and its key
const dropScope = async (scope) => {
    moqui.storageScope = scope;
    moqui.removeUnsent();
    await moqui.draftSeal.forget();
    ["moqui.drafts.turn", "moqui.unsent.user"].forEach((key) => localStorage.removeItem(moqui.scopedKey(key)));
    chat.outboxKept.clear();
    chat.outboxUnkept = {};
};

// The composer (Chat.qvue send) in its order: the draft of a message is held, the composer cleared, the message sent. A tab
// closed at any moment of it leaves the text in the drafts or in the outbox. Of the composer itself it proves only what it calls.
test("a sent message's stored draft stays until the outbox has the message, and what is typed after it is kept with it", async () => {
    const original = { request: moqui.request, seal: moqui.sealUnsent };
    const drafts = {};
    const store = (key, html) => { if (html) drafts[key] = html; else delete drafts[key]; };
    const stored = (clientRef) => localStorage.getItem("moqui.chat.outbox.ann/" + clientRef) !== null;
    const item = (clientRef) => ({ clientRef, chatRoomId: "R1", url: "/apps/chat/send", params: { body: "<p>one</p>" }, text: "one" });
    let open = null;
    moqui.sealUnsent = (text) => new Promise((resolve) => { open = resolve; }).then(() => original.seal(text));
    chat.state = freshState();
    chat.state.online = false;
    chat.me = "ann";
    moqui.claimUnsent("ann");
    try {
        chat.storeDraft("d.R1", "<p>on</p>", store);
        // Enter before the last letters were stored: the whole text is held
        const safe = chat.holdDraft("d.R1", "<p>one</p>", store);
        chat.storeDraft("d.R1", null, store);
        const sending = chat.send(item("d1"), safe);
        assert.deepEqual([drafts["d.R1"], stored("d1"), chat.ownDraft("d.R1", drafts["d.R1"])], ["<p>one</p>", false, null], "being sealed");
        // typed on, and a text moved here from another room
        chat.storeDraft("d.R1", "<p>two</p>", store);
        chat.addToDraft("d.R1", "<p>three</p>", { get: (key) => drafts[key], set: store });
        assert.ok(drafts["d.R1"].startsWith("<p>one</p>") && drafts["d.R1"].endsWith("<p>three</p>"), drafts["d.R1"]);
        await until(() => open, "the seal asked for");
        open();
        await sending;
        assert.ok(stored("d1"));
        assert.equal(drafts["d.R1"], "<p>two</p><p><br></p><p>three</p>", "kept: its text goes from the draft, the rest stays");
        assert.deepEqual(chat.draftsSent, {});
        // a storage that refuses the message: the draft stays until the server has answered
        store("d.R1", null);
        moqui.sealUnsent = () => Promise.reject(new Error("no key"));
        await chat.send(item("d2"), chat.holdDraft("d.R1", "<p>one</p>", store));
        assert.deepEqual([drafts["d.R1"], stored("d2")], ["<p>one</p>", false]);
        moqui.request = () => Promise.resolve({ json: { eventSeq: 9, event: { eventSeq: 9 } } });
        chat.state.online = true;
        await chat.sendItem(chat.state.outbox.find((one) => one.clientRef === "d2"));
        assert.deepEqual([drafts, chat.whenSafe], [{}, {}]);
        // one the outbox cannot take: the composer has its text back, and lets go of it itself
        const back = chat.holdDraft("d.R1", "<p>one</p>", store);
        await assert.rejects(chat.send({ ...item("d3"), params: { body: "x".repeat(70 * 1024) } }, back), (err) => err.outbox === true);
        assert.equal(drafts["d.R1"], "<p>one</p>");
        back();
        back();
        assert.deepEqual(drafts, {});
    } finally {
        moqui.request = original.request;
        moqui.sealUnsent = original.seal;
        chat.draftsSent = {};
        chat.whenSafe = {};
        await dropScope("");
    }
});

test("a send goes through the outbox: answered now, waiting to try again, held, failed, offline, and dropped by its push", async () => {
    const original = moqui.request;
    const answers = [];
    const requests = [];
    moqui.request = (url, options) => {
        requests.push({ url, params: options.params });
        const answer = answers.shift() || { json: { eventSeq: 9, event: { eventSeq: 9 } } };
        return answer.status != null ? Promise.reject(answer) : Promise.resolve(answer);
    };
    const sent = [];
    const off = chat.on("sent", (payload) => sent.push(payload.clientRef));
    chat.state = freshState();
    chat.me = "ann";
    moqui.claimUnsent("ann");
    chat.started = true;
    const item = (clientRef, more) => Object.assign({ clientRef, chatRoomId: "R1", url: "/apps/chat/send", params: { body: "<p>hi</p>" }, text: "hi" }, more);
    try {
        // answered now: gone from the outbox, and told
        const now = await chat.send(item("c1"));
        assert.equal(now.sent, true);
        assert.equal(requests[0].params.clientRef, "c1");
        assert.equal(requests[0].params.chatRoomId, "R1");
        assert.deepEqual(sent, ["c1"]);
        assert.equal(localStorage.getItem("moqui.chat.outbox.ann/c1"), null);
        // no answer: it waits, kept in the page's storage, sealed (v5.0.0-14.3.3), and is not due at once
        answers.push({ status: 0 });
        const waiting = await chat.send(item("c2"));
        assert.equal(waiting.queued, true);
        await until(() => !chat.outboxUnkept.c2, "the second try's time kept");
        const sealed = localStorage.getItem("moqui.chat.outbox.ann/c2");
        assert.ok(moqui.draftSeal.isSealed(sealed) && !/hi|R1/.test(atob(JSON.parse(sealed).data)), sealed);
        const kept = JSON.parse(await moqui.openUnsent(sealed));
        assert.equal(kept.params.body, "<p>hi</p>");
        assert.equal(kept.attempts, 1);
        assert.ok(kept.nextDate > Date.now() + 1000, "the next try in 2 seconds");
        assert.equal(chat.pendingIn("R1", null)[0].status, "waiting");
        await chat.flush(false);
        assert.equal(requests.length, 2, "not due yet");
        await chat.flush(true);
        assert.equal(requests.length, 3);
        assert.deepEqual(chat.state.outbox, []);
        // what the page was opened for stays with a message that waits, though the page that sends it is of another place
        const names = [moqui.pageParameters, moqui.pageParameterNames];
        try {
            moqui.pageParameterNames = { chat: ["placeId"] };
            moqui.pageParameters = { placeId: "P1" };
            answers.push({ status: 0 });
            await chat.send(item("c2b"));
            moqui.pageParameters = { placeId: "P2" };
            await chat.flush(true);
            assert.deepEqual([requests.at(-1).params.placeId, requests.at(-1).params.body], ["P1", "<p>hi</p>"]);
            requests.length = 3;
        } finally { [moqui.pageParameters, moqui.pageParameterNames] = names; }
        sent.pop();
        // signed out: held until the next flush that sends all
        answers.push({ status: 403 });
        await chat.send(item("c3"));
        assert.equal(chat.state.outbox[0].status, "held");
        await chat.flush(false);
        assert.equal(requests.length, 4);
        answers.push({ status: 400, json: { errors: ["Join the room to post in it"] } });
        await chat.flush(true);
        assert.equal(chat.state.outbox[0].status, "failed");
        assert.equal(chat.state.outbox[0].error, "Join the room to post in it");
        await chat.flush(true);
        assert.equal(requests.length, 5, "a failed one waits for Retry");
        await chat.retry("c3");
        assert.deepEqual(chat.state.outbox, []);
        // offline: kept, not asked; back online it goes; a thread's item is the thread's
        chat.state.online = false;
        const offline = await chat.send(item("c4", { threadRootEventSeq: 7 }));
        assert.equal(offline.queued, true);
        assert.equal(requests.length, 6);
        assert.equal(chat.pendingIn("R1", 7).length, 1);
        assert.equal(chat.pendingIn("R1", null).length, 0);
        await chat.flush(true);
        assert.equal(requests.length, 6, "not while offline");
        // its push came first (another tab sent it): it waits no more
        chat.receive(push("chatRoom:R1", { kind: "event", chatRoomId: "R1", event: event({ eventSeq: 11, senderUserId: "ann", clientRef: "c4" }) }));
        assert.deepEqual(chat.state.outbox, []);
        // v5.0.0-14.3.1: another user signed in from another tab: this page alone has what is written here, its storage nothing
        localStorage.setItem("moqui.unsent.user", "bob");
        await chat.send(item("c6"));
        assert.equal(chat.pendingIn("R1", null).length, 1);
        assert.equal(localStorage.getItem("moqui.chat.outbox.ann/c6"), null);
        chat.dropOutbox("c6");
        localStorage.setItem("moqui.unsent.user", "ann");
        chat.state.online = true;
        // too large for the outbox: refused
        await assert.rejects(chat.send(item("c5", { params: { body: "x".repeat(70 * 1024) } })), (err) => err.outbox === true);
    } finally {
        off();
        moqui.request = original;
        chat.started = false;
        await dropScope("");
    }
});

// v5.0.0-14.3.3
test("the outbox is sealed in the browser's storage, and read back before anything is sent: after a reload, from another tab, and with the key out of reach for a while", async () => {
    const savedScope = moqui.storageScope, original = moqui.request, key = moqui.draftSeal.key;
    const requests = [];
    moqui.request = (url, options) => { requests.push(options.params.clientRef); return Promise.resolve({ json: { eventSeq: 9, event: { eventSeq: 9 } } }); };
    const text = "somebody's unsent words";
    const item = (clientRef, createdDate) => ({ clientRef, createdDate, chatRoomId: "R1", url: "/apps/chat/send", params: { body: "<p>" + text + "</p>" }, text });
    const reload = () => { chat.state = freshState(); chat.outboxKept.clear(); chat.outboxUnkept = {}; moqui.draftSeal.making = null; };
    const entry = (clientRef) => localStorage.getItem("c3:moqui.chat.outbox.ann/" + clientRef);
    try {
        moqui.storageScope = "c3";
        chat.me = "ann";
        moqui.claimUnsent("ann");
        reload();
        chat.started = true;
        chat.state.online = false;
        // resolved once it is kept, so a page closed after that loses nothing
        assert.equal((await chat.send(item("c1", 1))).queued, true);
        assert.equal((await chat.send(item("c2", 2))).queued, true);
        const all = JSON.stringify(Object.assign({}, localStorage));
        assert.ok(entry("c1") && entry("c2") && !all.includes(text), "both are there, and neither in the clear");
        assert.equal(moqui.unsentCount(), 2, "a sign-out asks about them");
        // the page read again with the key out of reach: nothing is sent, nothing is lost
        reload();
        moqui.draftSeal.key = () => Promise.reject(new Error("indexedDB.open failed"));
        await chat.flush(true);
        assert.deepEqual([requests, chat.state.outbox.length, entry("c1") !== null], [[], 0, true]);
        // a message written then is not in the storage, waits in the page, and is kept once the key is back
        chat.state.online = false;
        await chat.send(item("c3", 3));
        assert.equal(entry("c3"), null);
        assert.deepEqual(chat.unkeptOutbox().map((one) => one.clientRef), ["c3"], "the page asks before it is left");
        assert.equal(moqui.unsentCount(), 3);
        moqui.draftSeal.key = key;
        await chat.flush(false);
        await until(() => entry("c3"), "the third message kept");
        assert.equal(chat.unkeptOutbox().length, 0);
        assert.deepEqual(chat.state.outbox.map((one) => [one.clientRef, one.text]), [["c1", text], ["c2", text], ["c3", text]], "read back, oldest first");
        // another tab sent the second: it is not sent again, though this page has it
        localStorage.removeItem("c3:moqui.chat.outbox.ann/c2");
        // and another tab keeps a fourth, which shows here
        localStorage.setItem("c3:moqui.chat.outbox.ann/c4", await moqui.sealUnsent(JSON.stringify(item("c4", 4))));
        await chat.outboxChanged("c3:moqui.chat.outbox.ann/c4", entry("c4"));
        assert.deepEqual(chat.pendingIn("R1", null).map((one) => one.clientRef).includes("c4"), true);
        // one sealed for another user, whatever left it, is neither shown nor sent, and goes
        moqui.unsentOwner = "bob";
        const bobs = await moqui.sealUnsent(JSON.stringify(item("c5", 5)));
        moqui.unsentOwner = "ann";
        localStorage.setItem("c3:moqui.chat.outbox.ann/c5", bobs);
        chat.state.online = true;
        await chat.flush(true);
        assert.deepEqual(requests, ["c1", "c3", "c4"]);
        assert.deepEqual(["c1", "c2", "c3", "c4", "c5"].map(entry), [null, null, null, null, null]);
        assert.deepEqual(chat.state.outbox, []);
    } finally {
        moqui.draftSeal.key = key;
        moqui.request = original;
        chat.started = false;
        await dropScope("c3");
        moqui.storageScope = savedScope;
    }
});

test("over plain http, with no Web Crypto, an unsent message outlives its page all the same, for its user alone", async () => {
    const savedScope = moqui.storageScope, able = moqui.draftSeal.able;
    try {
        moqui.storageScope = "c4";
        moqui.draftSeal.able = () => false;
        chat.me = "ann";
        moqui.claimUnsent("ann");
        chat.state = freshState();
        chat.state.online = false;
        await chat.send({ clientRef: "h1", chatRoomId: "R1", url: "/apps/chat/send", params: { body: "hi" }, text: "hi" });
        assert.ok(localStorage.getItem("c4:moqui.chat.outbox.ann/h1"), "not in the tab's own storage");
        chat.state = freshState();
        chat.outboxKept.clear();
        await chat.loadOutbox();
        assert.deepEqual(chat.state.outbox.map((one) => one.text), ["hi"]);
        // another user's page neither shows nor keeps it
        chat.me = "bob";
        moqui.claimUnsent("bob");
        assert.equal(localStorage.getItem("c4:moqui.chat.outbox.ann/h1"), null);
    } finally {
        moqui.draftSeal.able = able;
        await dropScope("c4");
        moqui.storageScope = savedScope;
    }
});

test("an agent's room card: any member decides an approval, only the requester answers or opens the run", () => {
    const approval = event({ eventSeq: 9, senderUserId: "_AGENT_ASSIST_", assist: { kind: "approval", runId: "R9", conversationId: "C9", itemId: "A1",
        requesterUserId: "ann", requesterName: "Ann", title: "Approval needed", summary: "Status: Approved → Held",
        rows: [{ field: "statusId", label: "Status", current: "Approved", proposed: "Held" }], state: "pending" } });
    const forBob = chat.assistCard(approval, "bob");
    assert.equal(forBob.kind, "approval");
    assert.ok(forBob.canDecide, "another member may decide (answered question 12)");
    assert.ok(!forBob.canViewRun, "the run is the requester's");
    assert.equal(forBob.askedBy, "Asked by Ann");
    assert.deepEqual(forBob.rows, [{ label: "Status", current: "Approved", proposed: "Held" }]);
    assert.ok(chat.assistCard(approval, "ann").canViewRun);
    assert.equal(forBob.moderatorsDecide, "", "a chat agent's card is any member's to decide");
    const outside = event({ assist: Object.assign({}, approval.assist, { moderatorsDecide: true }) });
    assert.equal(chat.assistCard(outside, "bob").moderatorsDecide, "A moderator of the room decides this",
        "a remote member's card says who decides it");
    // a landing's card has not the whole of it: the requester approves it in Assist, and a failure stands out
    const landing = event({ assist: Object.assign({}, approval.assist, { inAssist: true, rows: [{ label: "Specs", proposed: "1 failed", origin: "failed" }] }) });
    assert.equal(chat.assistCard(landing, "ann").inAssist, "The whole of it, and Approve, are in Assist.");
    assert.equal(chat.assistCard(landing, "bob").inAssist, "Ann approves this in Assist");
    const hides = Object.assign({}, landing, { assist: Object.assign({}, landing.assist, { hidden: { count: 2, names: "U+200B zero width space (2)" } }) });
    assert.deepEqual([chat.assistCard(landing, "bob").hidden, chat.assistCard(hides, "bob").hidden], ["", "2 hidden characters in this: U+200B zero width space (2)"]);
    assert.ok(chat.assistCard(landing, "ann").rows[0].failed && !forBob.inAssist);
    // what an agent's worker waits with: the person who asked opens it in Assist, and nobody decides it here
    const waits = event({ assist: { kind: "waiting", conversationId: "C1", itemId: "T1-1", requesterUserId: "ann", requesterName: "Ann", title: "Decision needed", summary: "A worker waits for Ann", state: "pending" } });
    const [annWaits, bobWaits] = [chat.assistCard(waits, "ann"), chat.assistCard(waits, "bob")];
    assert.ok(annWaits.openInAssist && !annWaits.waiting && !annWaits.canDecide && !annWaits.canAnswer);
    assert.deepEqual([bobWaits.openInAssist, bobWaits.canDecide, bobWaits.waiting], [false, false, "Waiting for Ann"]);
    const decided = event({ assist: Object.assign({}, approval.assist, { state: "executed", decidedBy: { userId: "bob", name: "Bob" } }) });
    const shown = chat.assistCard(decided, "ann");
    assert.ok(!shown.canDecide && !shown.pending);
    assert.equal(shown.decided, "Done by Bob");
    const question = event({ assist: { kind: "question", itemId: "Q1", requesterUserId: "ann", requesterName: "Ann", summary: "Which one?",
        options: [{ label: "First", recommended: true }, { label: "Second" }], state: "pending" } });
    assert.deepEqual(chat.assistCard(question, "ann").options, ["First", "Second"]);
    assert.ok(chat.assistCard(question, "ann").canAnswer);
    assert.ok(!chat.assistCard(question, "bob").canAnswer);
    assert.equal(chat.assistCard(question, "bob").waiting, "Waiting for Ann");
    assert.equal(chat.assistCard(event({}), "ann"), null, "a message with no card");
    const reply = chat.assistCard(event({ assist: { kind: "reply", runId: "R9", conversationId: "C9", requesterUserId: "ann" } }), "ann");
    assert.equal(reply.state, "done");
    assert.ok(reply.canViewRun);
    const seen = chat.assistCard(event({ assist: { kind: "reply", requesterUserId: "ann", pictures: [{ name: "plan.png", chatAttachmentId: "1" }, { name: "Bob", screen: true }] } }), "bob");
    assert.equal(seen.pictures, "Pictures it was given: plan.png, Bob's shared screen", "for everyone in the room");
});

test("a form question is answered in the room by the person who asked, unless a field picks a record", () => {
    const form = event({ assist: { kind: "question", itemId: "Q2", requesterUserId: "ann", requesterName: "Ann", summary: "How many boxes?",
        hasFields: true, fields: [{ name: "count", label: "How many", type: "integer", required: true }, { name: "note" }], state: "pending" } });
    const forAnn = chat.assistCard(form, "ann");
    assert.ok(forAnn.canAnswerForm && !forAnn.canAnswer && !forAnn.answerInAssist);
    assert.deepEqual(forAnn.fields.map((field) => [field.name, field.label, field.type, field.required]),
        [["count", "How many", "integer", true], ["note", "note", "text", false]]);
    // another member sees whom it waits for, no form
    const forBob = chat.assistCard(form, "bob");
    assert.ok(!forBob.canAnswerForm && !forBob.answerInAssist);
    assert.equal(forBob.waiting, "Waiting for Ann");
    // a record field needs Assist's search: the asker is sent there
    const record = event({ assist: Object.assign({}, form.assist, { fields: [{ name: "customer", type: "record", search: "acme" }] }) });
    const recordCard = chat.assistCard(record, "ann");
    assert.ok(!recordCard.canAnswerForm && recordCard.answerInAssist && recordCard.fields.length === 0);
    // answered, it is a form no more
    const answered = chat.assistCard(event({ assist: Object.assign({}, form.assist, { state: "answered" }) }), "ann");
    assert.ok(!answered.canAnswerForm && !answered.answerInAssist);
});

test("a card's button posts to chatAssistCard; an agent's typing carries its status text", async () => {
    const original = moqui.request;
    const sent = [];
    moqui.request = (url, options) => { sent.push({ url, options }); return Promise.resolve({ json: { status: "approved" } }); };
    const saved = chat.vm;
    chat.vm = { appRootPath: "/qapps" };
    const answer = await chat.decideCard("R1", 9, { decision: "approve" });
    assert.deepEqual(answer, { status: "approved" });
    assert.equal(sent[0].url, "/qapps/chatAssistCard");
    assert.deepEqual(sent[0].options, { method: "POST", reauth: true, params: { chatRoomId: "R1", eventSeq: 9, decision: "approve" } });
    moqui.request = () => Promise.reject({ status: 409, json: { errors: "this approval was decided already" } });
    assert.deepEqual(await chat.decideCard("R1", 9, { decision: "reject" }), { error: "this approval was decided already" });
    moqui.request = original;
    chat.vm = saved;
    const state = freshState();
    const typed = chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "_AGENT_ASSIST_", typing: true,
        statusText: "Searching…" }), "ann", 1000);
    assert.equal(typed.statusText, "Searching…");
    assert.equal(state.typingText.R1._AGENT_ASSIST_, "Searching…");
    chat.reduce(state, push("chatRoom:R1", { kind: "typing", chatRoomId: "R1", userId: "_AGENT_ASSIST_", typing: false }), "ann", 1100);
    assert.equal(state.typingText.R1._AGENT_ASSIST_, undefined);
});

test("an encrypted message's edit keeps its files: their names, types and keys go in the edit's ciphertext, and read back from it", async () => {
    await chat.loadPurify();
    const encryptRoom = moqui.crypto.encryptRoom;
    let sealedContent = null;
    moqui.crypto.encryptRoom = (roomId, memberIds, type, content) => { sealedContent = content; return Promise.resolve({ algorithm: "m.megolm.v1.aes-sha2" }); };
    try {
        // the message as the timeline has it once decrypted: a voice note with its key (sealed), and a file never decrypted
        const attachments = [{ chatAttachmentId: "A1", attachmentSeq: 1, fileName: "Voice note.webm", contentType: "audio/webm", fileSize: 900, sealed: { key: "k1" } },
            { chatAttachmentId: "A2", attachmentSeq: 2, fileName: null, contentType: null, fileSize: 5, sealed: null }];
        assert.deepEqual(chat.keptFiles(attachments).map((one) => one.chatAttachmentId), ["A1"], "only what this device can read is kept");
        await chat.sealMessage("R1", ["ann"], "<p>Now with text</p>", chat.keptFiles(attachments));
        assert.deepEqual(sealedContent["io.moqui.files"], [{ chatAttachmentId: "A1", name: "Voice note.webm", type: "audio/webm", size: 900, file: { key: "k1" } }]);
        // read back as the timeline reads an edited message: the server's attachments (no names) and the edit's content
        const item = { attachments: [{ chatAttachmentId: "A1", attachmentSeq: 1, fileName: null, contentType: null, fileSize: 900 }] };
        await chat.applyOpened(item, { content: sealedContent });
        assert.deepEqual([item.attachments[0].fileName, item.attachments[0].contentType, item.attachments[0].sealed.key], ["Voice note.webm", "audio/webm", "k1"]);
    } finally {
        moqui.crypto.encryptRoom = encryptRoom;
    }
});

test("an encrypted room's decrypted HTML keeps what a plain room's message may have, and a decrypted file opens as an image or bytes", async () => {
    await chat.loadPurify();
    const kept = '<p>Hi <span data-mention-id="bob">@Bob</span> <a href="https://example.com/x" hreflang="en">link</a> <b>bold</b></p>'
        + '<table><tbody><tr><td colspan="2">cell</td></tr></tbody></table><img src="/richTextImage/100123" alt="a" width="10">';
    assert.equal(chat.clean(kept), kept, "the markup a plain room keeps stays");
    const cleaned = chat.clean('<p class="fixed-full z-max" id="moqui" style="color:red" onclick="alert(1)">x</p>'
        + '<a href="javascript:alert(1)" target="_blank">y</a><svg><circle onload="alert(1)"></circle></svg><script>alert(1)</script>'
        + '<img src="x" onerror="alert(1)"><iframe src="https://example.com"></iframe><form><input name="a"></form>'
        + '<video src="https://example.com/v.mp4"></video><span data-other="1" aria-label="z">z</span>');
    for (const bad of ["class", "id=", "style", "onclick", "javascript:", "target", "<svg", "<circle", "<script", "onerror", "<iframe", "<form",
        "<input", "<video", "data-other", "aria-label"]) {
        assert.ok(cleaned.indexOf(bad) < 0, "no " + bad + " in " + cleaned);
    }
    assert.ok(cleaned.indexOf("<p>x</p>") >= 0, cleaned);
    // an image only of this server (SEC-COM-02): another host's, or another path of this one, loses its src, in an encrypted
    // room's HTML and in a plain room's stored one
    for (const src of ["https://host.example/x.png?u=1", "//host.example/x.png", "/apps/report/export", "/richTextImage/1?x=2"]) {
        assert.ok(chat.clean('<p>a<img src="' + src + '" alt="b"></p>').indexOf("src=") < 0, src);
        assert.ok(chat.ownImages('<p>a<img src="' + src + '" alt="b"></p>').indexOf("src=") < 0, src);
    }
    assert.equal(chat.ownImages('<p><img src="/richTextImage/9"></p>'), '<p><img src="/richTextImage/9"></p>');
    assert.equal(chat.blobType("image/PNG"), "image/png");
    assert.equal(chat.blobType("image/jpeg"), "image/jpeg");
    // a voice note plays from its blob: a sound or video keeps its type, without its codecs
    assert.equal(chat.blobType("audio/webm;codecs=opus"), "audio/webm");
    assert.equal(chat.blobType("video/mp4"), "video/mp4");
    for (const type of ["text/html", "image/svg+xml", "application/xhtml+xml", "application/pdf", "audio/x-unknown", "", null]) {
        assert.equal(chat.blobType(type), "application/octet-stream", String(type));
    }
});

test("an encrypted room's decrypted files are let go when the room closes: their blob URLs revoked, decrypted again when opened", async () => {
    const realFetch = window.fetch;
    const realDecrypt = window.moqui.crypto;
    const revoked = [];
    const realRevoke = URL.revokeObjectURL;
    let decrypted = 0;
    window.fetch = () => Promise.resolve(new Response(new Uint8Array([1, 2, 3])));
    window.moqui.crypto = { decryptFile: () => { decrypted++; return Promise.resolve(new Uint8Array([4, 5])); } };
    URL.revokeObjectURL = (url) => { revoked.push(url); realRevoke.call(URL, url); };
    try {
        chat.openRoom("R1");
        chat.openRoom("R2");
        const first = await chat.openFile("/a", { chatAttachmentId: "F1", contentType: "image/png", sealed: {} }, "R1");
        const again = await chat.openFile("/a", { chatAttachmentId: "F1", contentType: "image/png", sealed: {} }, "R1");
        const other = await chat.openFile("/b", { chatAttachmentId: "F2", contentType: "image/png", sealed: {} }, "R2");
        assert.equal(again, first, "opened once while the room is open");
        assert.equal(decrypted, 2);
        chat.closeRoom("R1");
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.deepEqual(revoked, [first], "the closed room's file only");
        assert.ok(!chat.fileUrls.F1 && !!chat.fileUrls.F2);
        const reopened = await chat.openFile("/a", { chatAttachmentId: "F1", contentType: "image/png", sealed: {} }, "R1");
        assert.ok(reopened !== first && decrypted === 3, "decrypted again");
        chat.releaseFiles("R2", ["F2"]);
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.ok(revoked.includes(other), "a message that left the page lets its file go");
        chat.closeRoom("R2");
        chat.releaseFiles("R1");
    } finally {
        window.fetch = realFetch;
        window.moqui.crypto = realDecrypt;
        URL.revokeObjectURL = realRevoke;
    }
});

test("the outbox is kept under the storage scope of a desktop client's account", () => {
    const savedMe = chat.me;
    const savedScope = moqui.storageScope;
    try {
        chat.me = "U1";
        moqui.storageScope = "";
        assert.equal(chat.outboxKey("c1"), "moqui.chat.outbox.U1/c1");
        moqui.storageScope = "erp.example.com-0123abcd";
        assert.equal(chat.outboxKey("c1"), "erp.example.com-0123abcd:moqui.chat.outbox.U1/c1");
    } finally {
        chat.me = savedMe;
        moqui.storageScope = savedScope;
    }
});

// A host outbox as the desktop client's bridge gives it (moquiDesktop.outbox), kept in memory.
const fakeHostOutbox = () => {
    const host = { ops: [], listeners: [], calls: [], failAdd: false };
    Object.assign(host, {
        add(kind, payload, files) {
            host.calls.push(["add", kind]);
            if (host.failAdd) return Promise.reject(new Error(host.failAdd === true ? "The outbox is full" : host.failAdd));
            const id = payload.clientRef || "h" + host.ops.length;
            const kept = host.ops.find((op) => op.id === id);
            if (kept) return Promise.resolve(kept);
            const clean = Object.assign({}, payload);
            ["status", "attempts", "nextDate", "error"].forEach((name) => delete clean[name]);
            const op = { id, kind, target: payload.chatRoomId || "", state: "queued", attempts: 0, nextMs: 0, createdMs: payload.createdDate || Date.now(),
                error: null, payload: clean, files: files || [] };
            host.ops.push(op);
            return Promise.resolve(op);
        },
        list() { return Promise.resolve(host.ops.map((op) => Object.assign({}, op))); },
        retry(id) { host.calls.push(["retry", id]); host.ops.filter((op) => op.id === id).forEach((op) => { op.state = "retry"; op.error = null; }); return Promise.resolve(true); },
        discard(id) { host.calls.push(["discard", id]); host.ops = host.ops.filter((op) => op.id !== id); return Promise.resolve(true); },
        on(fn) { host.listeners.push(fn); return () => {}; },
        tell(event) { host.listeners.forEach((fn) => fn(event)); }
    });
    return host;
};

test("with the desktop client's host the outbox is the host's: this browser's dropped, sent by it, shown here", async () => {
    const original = moqui.request;
    const requests = [];
    moqui.request = (url, options) => { requests.push(url); return Promise.resolve({ json: { eventSeq: 20, event: { eventSeq: 20 } } }); };
    const savedScope = moqui.storageScope;
    const host = fakeHostOutbox();
    const sent = [];
    const off = chat.on("sent", (payload) => sent.push(payload));
    const older = [
        { clientRef: "c1", chatRoomId: "R1", url: "/apps/chat/send", params: { body: "<p>one</p>" }, text: "one", createdDate: 1000, attempts: 3, status: "failed" },
        { clientRef: "c2", chatRoomId: "R1", url: "/apps/chat/send", params: { encryptedJson: "{\"ct\":\"x\"}" }, text: "", sealed: true, createdDate: 2000,
            status: "waiting" }
    ];
    try {
        moqui.storageScope = null;
        globalThis.moquiDesktop = { storageScope: "acct1", outbox: host };
        chat.state = freshState();
        chat.me = "ann";
        chat.started = true;
        // SEC-CLI-81: on the apps' one origin another server's page may have written this account's outbox key, so what
        // this browser kept is dropped, never moved into the host to be sent as the user
        const planted = { clientRef: "planted", chatRoomId: "R1", url: "/apps/chat/send", params: { body: "<p>not mine</p>" }, text: "" };
        localStorage.setItem("acct1:moqui.chat.outbox.ann/planted", JSON.stringify({ v: 1, user: "ann", text: JSON.stringify(planted) }));
        const warn = console.warn;
        const warned = [];
        console.warn = (...args) => warned.push(String(args[0]));
        try { await chat.startHost(host); } finally { console.warn = warn; }
        assert.equal(host.ops.length, 0);
        assert.equal(Object.keys(localStorage).some((key) => key.includes("moqui.chat.outbox.ann")), false);
        assert.equal(warned.length, 1, "the drop is told");
        // the host's own outbox is the one shown: its items with their refs, dates and ciphertext
        for (const item of older) await host.add("chat-send", item);
        await chat.refreshHost();
        assert.deepEqual(chat.state.outbox.map((item) => [item.clientRef, item.status, item.createdDate]), [["c1", "waiting", 1000], ["c2", "waiting", 2000]]);
        assert.equal(chat.state.outbox[1].sealed, true);
        assert.equal(chat.state.outbox[1].params.encryptedJson, "{\"ct\":\"x\"}");

        // a send is kept by the host, which sends it: the page asks nothing itself
        const outcome = await chat.send({ clientRef: "c3", chatRoomId: "R1", url: "/apps/chat/send", params: { body: "<p>three</p>" }, text: "three" });
        assert.deepEqual(outcome, { queued: true, clientRef: "c3" });
        assert.equal(host.ops[2].kind, "chat-send");
        assert.equal(chat.pendingIn("R1", null).length, 3);
        await chat.flush(true);
        assert.deepEqual(requests, [], "the page's own flush is off");
        // the host's answer comes as the page's sent; its echo takes it off here too
        host.tell({ kind: "sent", op: "chat-send", clientRef: "c3", chatRoomId: "R1", threadRootEventSeq: null, json: { eventSeq: 9, event: { eventSeq: 9 } } });
        assert.equal(sent[0].clientRef, "c3");
        assert.equal(sent[0].json.eventSeq, 9);
        chat.receive(push("chatRoom:R1", { kind: "event", chatRoomId: "R1", event: event({ eventSeq: 9, senderUserId: "ann", clientRef: "c3" }) }));
        assert.equal(chat.state.outbox.some((item) => item.clientRef === "c3"), false);
        // a refusal shows with its message; retry and discard are the host's
        host.ops[0].state = "failed";
        host.ops[0].error = "Join the room to post in it";
        await chat.refreshHost();
        assert.equal(chat.pendingIn("R1", null)[0].status, "failed");
        assert.equal(chat.pendingIn("R1", null)[0].error, "Join the room to post in it");
        await chat.retry("c1");
        assert.equal(chat.pendingIn("R1", null)[0].status, "waiting");
        await chat.discard("c2");
        assert.equal(host.ops.some((op) => op.id === "c2"), false);
        assert.equal(chat.state.outbox.some((item) => item.clientRef === "c2"), false);
        // a mark-read waits in the host's outbox with its absolute seq
        assert.deepEqual(await chat.queueRead("R1", 12), { lastReadEventSeq: 12 });
        const read = host.ops.find((op) => op.kind === "chat-read");
        assert.deepEqual(read.payload, { chatRoomId: "R1", lastReadEventSeq: 12 });
        assert.equal(chat.queueRead("R1", null), null, "no seq: the screen asks the server");
        // one the host will not keep for another reason goes now while online, as on the web
        host.failAdd = "Not the comms app's send";
        const direct = await chat.send({ clientRef: "c5", chatRoomId: "R1", url: "/qapps/x/Chat/send", params: { body: "five" }, text: "five" });
        assert.equal(direct.sent, true);
        assert.deepEqual(requests, ["/qapps/x/Chat/send"]);
        requests.length = 0;
        // and one the server then refuses is nowhere: its composer is told to take it back, and lets go of its draft itself
        const answer = moqui.request;
        moqui.request = () => Promise.reject({ json: { errors: ["Join the room to post in it"] } });
        const refused = await chat.send({ clientRef: "c6", chatRoomId: "R1", url: "/qapps/x/Chat/send", params: { body: "six" }, text: "six" }, () => assert.fail("not safe"));
        moqui.request = answer;
        assert.deepEqual(refused, { failed: true, unkept: true, clientRef: "c6", error: "Join the room to post in it" });
        assert.deepEqual([chat.whenSafe, chat.state.outbox.some((item) => item.clientRef === "c6")], [{}, false]);
        // its outbox full: refused, and not shown
        host.failAdd = true;
        await assert.rejects(chat.send({ clientRef: "c4", chatRoomId: "R1", url: "/apps/chat/send", params: {}, text: "four" }), (err) => err.outbox === true);
        assert.equal(chat.state.outbox.some((item) => item.clientRef === "c4"), false);
        assert.deepEqual(requests, []);
        // on the web: no host, the screen asks the server itself
        delete globalThis.moquiDesktop;
        assert.equal(chat.queueRead("R1", 12), null);
        assert.equal(chat.host(), null);
    } finally {
        off();
        delete globalThis.moquiDesktop;
        moqui.storageScope = savedScope;
        moqui.request = original;
        chat.started = false;
        chat.state = freshState();
    }
});

test("an operation of the host's outbox as an item of the page's", () => {
    const item = chat.itemOfOp({ id: "c1", kind: "chat-send", state: "retry", attempts: 2, nextMs: 50, createdMs: 10, error: null,
        payload: { chatRoomId: "R1", text: "hi", threadRootEventSeq: 4 } });
    assert.deepEqual(item, { chatRoomId: "R1", text: "hi", threadRootEventSeq: 4, clientRef: "c1", createdDate: 10, attempts: 2, nextDate: 50,
        status: "waiting", error: null });
    assert.deepEqual(["queued", "sending", "held", "failed", "acked"].map((state) => chat.itemOfOp({ id: "x", state, payload: {} }).status),
        ["waiting", "sending", "held", "failed", "waiting"]);
});

test("the shared list helpers: times in the user's zone by calendar day, the room's icon, counts, archive and snippet", () => {
    const l10n = moqui.l10n, priorZone = l10n.timeZone, priorLocale = l10n.locale, priorNow = Date.now;
    const plain = (text) => String(text).replace(/[  ]/g, " ");
    try {
        l10n.setLocale("en_US");
        l10n.setTimeZone("America/Los_Angeles");
        Date.now = () => Date.parse("2026-11-09T08:05:00Z");
        const late = Date.parse("2026-11-09T07:55:00Z"), early = Date.parse("2026-11-09T08:01:00Z");
        // the user's day, not the browser's: 11:55 PM is yesterday in Los Angeles
        assert.equal(chat.dayLabel(late), "Yesterday");
        assert.equal(chat.dayLabel(early), "Today");
        assert.equal(chat.shortWhen(late), "Sun");
        assert.equal(plain(chat.shortWhen(early)), "12:01 AM");
        assert.equal(chat.shortWhen(Date.parse("2026-10-01T18:00:00Z")), "Oct 1");
        assert.equal(chat.shortWhen(Date.parse("2025-10-01T18:00:00Z")), "Oct 1, 2025", "another year says so");
        assert.ok(plain(chat.dateTime(early)).includes("Nov 9, 2026") && plain(chat.dateTime(early)).includes("12:01 AM"), chat.dateTime(early));
        assert.equal(chat.shortWhen(null), "");
        l10n.setTimeZone("Europe/Berlin");
        assert.equal(plain(chat.shortWhen(early)), "9:01 AM", "the same instant in the zone set");
    } finally {
        Date.now = priorNow;
        l10n.setLocale(priorLocale);
        l10n.setTimeZone(priorZone);
    }
    assert.equal(chat.roomIcon({ roomTypeEnumId: "CrtExternal" }), "sym_o_sms", "a phone number's room has its icon");
    assert.equal(chat.roomIcon({ roomTypeEnumId: "CrtRecord", record: { icon: "sym_o_work" } }), "sym_o_work");
    assert.equal(chat.roomIcon(null), "sym_o_chat");
    const last = { eventSeq: 7, senderUserId: "bob", senderName: "Bob Smith", snippet: "hello" };
    assert.ok(chat.isArchived({ isMember: true, archivedEventSeq: 7, lastMessage: last }));
    assert.ok(!chat.isArchived({ isMember: true, archivedEventSeq: 6, lastMessage: last }), "a newer message brings it back");
    assert.equal(chat.roomSnippet({ isMember: true, roomTypeEnumId: "CrtPrivate", lastMessage: last }, "ann"), "Bob: hello");
    assert.equal(chat.roomSnippet({ isMember: true, roomTypeEnumId: "CrtDirect", otherUserId: "bob", lastMessage: last }, "ann"), "hello");
    assert.equal(chat.roomSnippet({ isMember: true, roomTypeEnumId: "CrtDirect", otherUserId: "bob", lastMessage: Object.assign({}, last, { senderUserId: "ann" }) }, "ann"), "You: hello");
    assert.equal(chat.roomSnippet({ isMember: true, roomTypeEnumId: "CrtPrivate", messageTimerSeconds: 3600, lastMessage: Object.assign({}, last, { snippet: null }) }, "ann"), "Bob: Disappearing message", "as the apps keep it offline");
    assert.equal(chat.roomSnippet({ isMember: false }, "ann"), "Public room: not joined");
    assert.deepEqual(chat.countsOf({ isMember: false, unreadCount: 3 }), { unread: 0, mentions: 0 });
    assert.deepEqual(chat.countsOf({ isMember: true, chatRoomId: "NONE", unreadCount: 3, mentionCount: 1 }), { unread: 3, mentions: 1 });
});

test("the new-chat pickers: one person is a direct chat, several a group (with a name, a private room), a phone number its room, and a number with others is refused", async () => {
    assert.equal(chat.pickKind(null), "none");
    assert.equal(chat.pickKind(["bob"]), "direct");
    assert.equal(chat.pickKind(["bob", "cy"]), "group");
    assert.equal(chat.pickKind(["tel:+15552224000"]), "number");
    assert.equal(chat.pickKind(["tel:+15552224000", "bob"]), "mixed");
    // several numbers: a group text (plans/archive/Comms-Messaging.md §9)
    assert.equal(chat.pickKind(["tel:+15552224000", "tel:+15552225000"]), "numbers");
    const posts = [];
    const post = (name, params) => { posts.push({ name, params }); return Promise.resolve({ chatRoomId: "R" + posts.length }); };
    assert.equal((await chat.startChat(post, { values: ["bob"] })).chatRoomId, "R1");
    await chat.startChat(post, { values: ["bob", "cy"], name: "  " });
    await chat.startChat(post, { values: ["bob", "cy"], name: " Ops " });
    await chat.startChat(post, { values: ["tel:(555) 222-4000"], fromNumber: "+15550004000" });
    await chat.startChat(post, { values: ["tel:5552224000"] });
    assert.deepEqual(posts, [
        { name: "createDirect", params: { userIds: "bob" } },
        { name: "createDirect", params: { userIds: "bob,cy" } },
        // no encrypted: the server decides, encrypted when everyone in it has a crypto device (Comms-Messaging §6.5)
        { name: "createRoom", params: { roomTypeEnumId: "private", roomName: "Ops", memberUserIds: "bob,cy" } },
        { name: "textRoom", params: { textTo: "(555) 222-4000", textFrom: "+15550004000" } },
        { name: "textRoom", params: { textTo: "5552224000", textFrom: "" } }]);
    // a number with someone else, or nothing picked, posts nothing
    await assert.rejects(chat.startChat(post, { values: ["tel:5552224000", "bob"] }), (err) => err.refused === "mixed");
    await assert.rejects(chat.startChat(post, { values: [] }), (err) => err.refused === "none");
    assert.equal(posts.length, 5);
    // several numbers: one group text's room
    await chat.startChat(post, { values: ["tel:5552224000", "tel:+15552225000"], fromNumber: "+15550004000" });
    assert.deepEqual(posts[5], { name: "textRoom", params: { textTo: "5552224000,+15552225000", textFrom: "+15550004000" } });
    assert.deepEqual(chat.numberOptions([{ phoneNumber: "+15550004000", description: "Office" }, { phoneNumber: "+15550004001" }]),
        [{ value: "+15550004000", label: "+15550004000 · Office" }, { value: "+15550004001", label: "+15550004001" }]);
});

// plans/archive/Comms-Messaging.md §9, Phone book: a phone room's numbers by their names, the phone's contacts first, then the
// apps' call-context; the pickers' extra options from the phone's contacts
test("a phone room is named by its numbers' names, the phone's contacts first; the picker offers the phone's contacts", async () => {
    const host = window.moquiDesktop;
    const request = moqui.request;
    const asked = [];
    const photosAsked = [];
    window.moquiDesktop = {
        contactNames: (numbers) => { asked.push(["phone", numbers]); return Promise.resolve({ "+15552224000": "Ann Phone" }); },
        // a room of one number gets its contact's photo, only as data (plans/archive/Comms-Messaging2.md §4)
        contactPhotos: (numbers) => { photosAsked.push(numbers); return Promise.resolve({ "+15552224000": "data:image/jpeg;base64,AAAA", "+15552225000": "https://example.com/x.jpg" }); },
        contactsSearch: (term) => Promise.resolve(term === "ann" ? [{ name: "Ann Phone", number: "+15552224000" }, { name: "No number" }] : [])
    };
    moqui.request = (url, opts) => {
        asked.push(["server", url, opts.params.numbers]);
        return Promise.resolve({ json: { nameMap: { "+15552225000": "Bo Server", "+15552224000": "Ann Server" } } });
    };
    try {
        chat.phoneNames = {};
        chat.contactNamesOf = {};
        chat.contactPhotosOf = {};
        chat.serverNamesOf = {};
        const rooms = [
            { chatRoomId: "P1", roomTypeEnumId: "CrtExternal", roomName: "+15552224000", displayName: "+15552224000" },
            { chatRoomId: "P2", roomTypeEnumId: "CrtExternal", roomName: "+15552224000, +15552225000, +15552226000", displayName: "x" },
            { chatRoomId: "D1", roomTypeEnumId: "CrtDirect", roomName: "+15559990000", displayName: "Bob" },
            { chatRoomId: "B1", roomTypeEnumId: "CrtExternal", roomName: "Team on Slack", displayName: "Team on Slack" }
        ];
        await chat.nameRooms(rooms);
        assert.equal(rooms[0].displayName, "Ann Phone", "the phone's contact before the server's name");
        assert.equal(rooms[1].displayName, "Ann Phone, Bo Server, +15552226000", "a group text; a number no one knows stays");
        assert.equal(rooms[2].displayName, "Bob", "not a phone room");
        assert.equal(rooms[3].displayName, "Team on Slack", "a bridged room named otherwise");
        assert.deepEqual(photosAsked, [["+15552224000"]], "the photos of the rooms of one number");
        assert.equal(rooms[0].phonePhoto, "data:image/jpeg;base64,AAAA");
        assert.equal(rooms[1].phonePhoto, undefined, "a group text has none");
        assert.deepEqual(asked[0], ["phone", ["+15552224000", "+15552225000", "+15552226000"]]);
        assert.deepEqual(asked[1].slice(2), ["+15552224000,+15552225000,+15552226000"],
            "the server is asked for every number, so it cannot tell which the phone's contacts have");
        const count = asked.length;
        await chat.nameRooms(rooms);
        assert.equal(asked.length, count, "never asked twice for a number");
        // the contacts allowed later: the phone is asked again for the rooms last named, no reload
        window.moquiDesktop.contactNames = (numbers) => { asked.push(["phone", numbers]); return Promise.resolve({ "+15552226000": "Cy Phone" }); };
        await chat.contactsChanged();
        assert.deepEqual(asked.slice(count).map((one) => one[0]), ["phone"], "only the phone asked again");
        assert.equal(rooms[1].displayName, "Ann Server, Bo Server, Cy Phone");
        assert.deepEqual(await chat.contactOptions("ann"), [{ value: "tel:+15552224000", label: "Ann Phone · +15552224000" }]);
        assert.deepEqual(await chat.contactOptions("a"), [], "two letters at least");
        delete window.moquiDesktop.contactsSearch;
        assert.deepEqual(await chat.contactOptions("ann"), [], "no phone: nothing");
    } finally {
        window.moquiDesktop = host;
        moqui.request = request;
        chat.phoneNames = {};
        chat.contactNamesOf = {};
        chat.contactPhotosOf = {};
        chat.serverNamesOf = {};
        chat.namedRooms = [];
    }
});

// plans/archive/Comms-Messaging.md §7.5: the app's notification of a socket event follows the rules of the server's pushes
test("the app notifies a message by the room's level, not its own, not on do not disturb or while shown, and no text sealed", () => {
    const message = event({ eventSeq: 9, senderName: "Bob", bodyText: "Lunch\n at noon?", mentions: [] });
    const base = { me: "ann", levels: { R1: "all" }, appRoot: "/qapps/Comms" };
    assert.deepEqual(chat.notification(message, "R1", base),
        { title: "Bob", body: "Lunch at noon?", tag: "chat-R1", link: "/qapps/Comms/Chat?chatRoomId=R1&eventSeq=9" });
    assert.equal(chat.notification(event({ senderUserId: "ann" }), "R1", base), null, "my own message");
    assert.equal(chat.notification(message, "R1", Object.assign({}, base, { quiet: true })), null, "do not disturb");
    assert.equal(chat.notification(message, "R1", Object.assign({}, base, { seen: true })), null, "the room shows");
    assert.equal(chat.notification(message, "R1", Object.assign({}, base, { levels: { R1: "none" } })), null, "nothing");
    assert.equal(chat.notification(event({ backfill: true, late: true }), "R1", base), null, "a bridge's old message");
    assert.ok(chat.notification(event({ late: true }), "R1", base), "one that came some minutes late");
    const mentionsOnly = Object.assign({}, base, { levels: { R1: "mentions" } });
    assert.equal(chat.notification(message, "R1", mentionsOnly), null, "mentions only, not mentioned");
    assert.ok(chat.notification(event({ mentions: ["ann"] }), "R1", mentionsOnly));
    // review gaps: a reply to me and a reply in my thread count as mentions, as the server's activity does
    assert.ok(chat.notification(event({ replyTo: { eventSeq: 3, senderUserId: "ann" } }), "R1", mentionsOnly), "a reply to me");
    assert.ok(chat.notification(event({ threadRootEventSeq: 3, threadRootSenderUserId: "ann" }), "R1", mentionsOnly), "in my thread");
    assert.ok(chat.notification(event({ replyForViewer: true, threadRootEventSeq: 3 }), "R1", mentionsOnly), "in a thread I wrote in");
    assert.equal(chat.notification(event({ threadRootEventSeq: 3 }), "R1", mentionsOnly), null, "another member's thread");
    assert.equal(chat.notification(message, "R1", Object.assign({}, base, { preview: false })).body, null, "previews off");
    assert.equal(chat.notification(event({ encrypted: true, bodyText: "x" }), "R1", base).body, "New message", "encrypted: no text");
    assert.equal(chat.notification(event({ type: "reaction" }), "R1", base), null, "only messages");
    // a room joined since the levels were read: the user's default level
    assert.equal(chat.notification(message, "R9", Object.assign({}, base, { defaultLevel: "none" })), null);
    assert.ok(chat.notification(message, "R9", base), "no default: all");
    // a group room's name is the title, the sender before the text
    assert.deepEqual(chat.notification(message, "R1", Object.assign({}, base, { roomNames: { R1: "Team" } })),
        { title: "Team", body: "Bob: Lunch at noon?", tag: "chat-R1", link: "/qapps/Comms/Chat?chatRoomId=R1&eventSeq=9" });
    // a missed call to me and a voicemail notify unless the level is none (rule 6); a call I made, or missed by others, not
    const call = (content, fields) => event(Object.assign({ type: "call", content }, fields || {}));
    assert.equal(chat.notification(call({ action: "ended", missedUserIdList: ["ann"] }), "R1", mentionsOnly).body, "Missed call");
    assert.equal(chat.notification(call({ action: "voicemail" }), "R1", base).body, "Voicemail");
    assert.equal(chat.notification(call({ action: "ended", missedUserIdList: ["cy"] }), "R1", base), null);
    assert.equal(chat.notification(call({ action: "ended", missedUserIdList: ["ann"] }), "R1", Object.assign({}, base, { levels: { R1: "none" } })), null);
    // the room's settings: a muted room is mentions, none stays none
    assert.equal(chat.levelOf("CnlAll", true), "mentions");
    assert.equal(chat.levelOf("CnlNone", true), "none");
    assert.equal(chat.levelOf("mentions", false), "mentions");
    assert.equal(chat.levelOf(null, false), "all");
    // what was missed while closed: each room whose count went up since it was shown, the most first
    assert.deepEqual(chat.missed({ R1: { counted: 2 }, R2: { counted: 0 }, R3: { counted: 1 }, R4: { counted: 5 } }, { R3: 1, R4: 7 }),
        [{ chatRoomId: "R1", count: 2 }]);
    assert.deepEqual(chat.missed({ R1: { counted: 2 }, R3: { counted: 4 } }, { R3: 1 }),
        [{ chatRoomId: "R3", count: 4 }, { chatRoomId: "R1", count: 2 }]);
    // the user's settings change on another device: the room's level follows
    const state = Object.assign(freshState(), { levels: { R1: "all" } });
    chat.reduce(state, push("chatUser:ann", { kind: "room", action: "settings", chatRoomId: "R1", notificationLevelEnumId: "CnlAll", isMuted: true }), "ann", 1);
    assert.equal(state.levels.R1, "mentions");
    // the app's host: a socket message notifies with the room's tag, a read of the room clears it; a phone's host
    // (pushDelivers) leaves its notifications to its pushes; the catch-up then counts what was shown
    const calls = [];
    const before = { me: chat.me, host: window.moquiDesktop };
    chat.me = "ann";
    window.moquiDesktop = { storageScope: "acct1", notify: (shown) => { calls.push(["notify", shown.tag]); return Promise.resolve(); },
        notifyClear: (tag, upTo) => { calls.push(upTo === undefined ? ["clear", tag] : ["clear", tag, upTo]); return Promise.resolve(); } };
    try {
        try { localStorage.removeItem(chat.shownKey(window.moquiDesktop)); } catch (err) { /* no storage */ }
        chat.notifyApp({ kind: "event", chatRoomId: "R7", event: event({ chatRoomId: "R7", senderName: "Bob", bodyText: "hi" }) });
        assert.equal(chat.readShown(window.moquiDesktop).R7, 1, "a live notification counts as shown");
        chat.notifyMissed({ R7: { counted: 1 } });
        assert.equal(calls.length, 1, "not shown again by the catch-up");
        chat.notifyApp({ kind: "read", chatRoomId: null, userId: "ann", all: true });
        assert.deepEqual(chat.readShown(window.moquiDesktop), {});
        // more than five rooms missed: one summary
        chat.notifyMissed({ A: { counted: 1 }, B: { counted: 2 }, C: { counted: 1 }, D: { counted: 1 }, E: { counted: 1 }, F: { counted: 3 } });
        window.moquiDesktop.pushDelivers = true;
        chat.notifyApp({ kind: "event", chatRoomId: "R8", event: event({ chatRoomId: "R8", bodyText: "hi" }) });
        // Mark all read: every room's notification of the account (chat-*), then the rooms this page showed
        assert.deepEqual(calls, [["notify", "chat-R7"], ["clear", "chat-*"], ["clear", "chat-R7"], ["notify", "chat-missed"]]);
        // a room read here or on another device up to a message: the app hears how far, so a phone keeps a newer
        // message's notification (and shows none at or below it again); marked unread: nothing is cleared
        calls.length = 0;
        const read = chat.reduce(freshState(), push("chatUser:ann", { kind: "read", chatRoomId: "R9", lastReadEventSeq: 12 }), "ann", 1);
        chat.notifyApp(read);
        const unread = chat.reduce(freshState(), push("chatUser:ann", { kind: "read", chatRoomId: "R9", lastReadEventSeq: 8, markUnread: true }), "ann", 1);
        assert.ok(unread.unread, "a mark unread says so");
        chat.notifyApp(unread);
        assert.deepEqual(calls, [["clear", "chat-R9", 12]]);
    } finally {
        try { localStorage.removeItem(chat.shownKey(window.moquiDesktop)); } catch (err) { /* no storage */ }
        chat.me = before.me;
        window.moquiDesktop = before.host;
    }
});

test("the E2EE label (Comms-Messaging §6.2): a lock only for end to end, the open lock and its banner for the rest, the composer's hint for a text and a bridge", () => {
    const label = (room, trust) => chat.e2eeLabel(room, trust);
    // a private room's type icon is people, not a lock (COM-UI-001)
    assert.equal(chat.roomIcon({ roomTypeEnumId: "CrtPrivate" }), "sym_o_groups");
    const verified = label({ roomTypeEnumId: "CrtPrivate", encrypted: true }, { allVerified: true });
    assert.deepEqual([verified.state, verified.lock, verified.verified, verified.icon, verified.verify], ["verified", true, true, "sym_o_lock", false]);
    assert.ok(verified.banner.startsWith("Messages and calls are end-to-end encrypted"));
    const sealed = label({ roomTypeEnumId: "CrtDirect", encrypted: true }, { allVerified: false });
    assert.deepEqual([sealed.state, sealed.lock, sealed.verified, sealed.verify], ["encrypted", true, false, true], "not all verified: Verify");
    assert.equal(label({ encrypted: true }).state, "encrypted", "trust not known is not verified");
    for (const room of [{ roomTypeEnumId: "CrtPrivate", visibilityEnumId: "CrvMembers" }, { roomTypeEnumId: "CrtDirect" }]) {
        const plain = label(room, { allVerified: true });
        assert.deepEqual([plain.state, plain.lock, plain.icon, plain.hint], ["plain", false, "sym_o_lock_open", ""]);
        assert.equal(plain.banner, "Not end-to-end encrypted. The server can read these messages.");
    }
    const channel = label({ roomTypeEnumId: "CrtPublic", visibilityEnumId: "CrvUsers" });
    assert.deepEqual([channel.state, channel.lock, channel.banner], ["public", false, ""], "a public channel: the open lock, no banner");
    assert.ok(channel.text, "but a line of text");
    assert.equal(label({ roomTypeEnumId: "CrtRecord", visibilityEnumId: "CrvRecord" }).state, "public");
    // a text: its pair room, or a room bridged to SMS (the adapter's encryption None)
    for (const room of [{ roomTypeEnumId: "CrtExternal" }, { roomTypeEnumId: "CrtPrivate", bridges: [{ network: "sms", networkName: "SMS", encryption: "None" }] }]) {
        const text = label(room);
        assert.deepEqual([text.state, text.lock, text.hint], ["sms", false, "Text message"]);
        assert.equal(text.banner, "Not end-to-end encrypted. Texts go through the phone network and the SMS provider.");
    }
    // a bridge, as get#Room gives it and as find#Rooms does: the network's name in the composer
    const bridged = label({ roomTypeEnumId: "CrtPrivate", bridges: [{ network: "whatsapp", networkName: "WhatsApp", encryption: "Transport" }] });
    assert.deepEqual([bridged.state, bridged.lock, bridged.hint], ["bridged", false, "WhatsApp message"]);
    assert.equal(bridged.banner, "Not end-to-end encrypted on this server. The bridge reads messages to pass them on.");
    assert.equal(label({ roomTypeEnumId: "CrtPublic", bridgeNetworks: [{ network: "xmpp", networkName: "XMPP", encryption: "Transport" }] }).hint, "XMPP message");
    assert.equal(label({ roomTypeEnumId: "CrtPublic", bridged: true, bridgeNetworkNames: ["Matrix"] }).state, "bridged", "a cached row with names only");
    // calls and mail
    assert.deepEqual([label({ call: { e2ee: true } }).state, label({ call: { e2ee: true } }).lock], ["call-encrypted", true]);
    assert.deepEqual([label({ call: { phone: true, e2ee: true } }).state, label({ call: { phone: true } }).lock], ["call-phone", false]);
    assert.equal(label({ call: { phone: true } }).banner, "Phone calls are not end-to-end encrypted.");
    assert.equal(label({ call: {} }).lock, false);
    const mail = label({ mail: true });
    assert.deepEqual([mail.state, mail.lock, mail.icon, mail.text], ["mail", false, null, "Email is not end-to-end encrypted"], "mail never has a lock");
    assert.equal(label(null).state, "plain");
});

test("an encrypted room's trust: every other member's devices verified, else Verify; under only verified devices who cannot read, and why the reader cannot (COM-UI-013)", () => {
    const device = (deviceId, verified) => ({ deviceId, displayName: deviceId + " phone", verified });
    const all = chat.trustOf({ verifiedOnly: false, users: [{ userId: "ann", devices: [] }, { userId: "bob", devices: [device("B1", true)] }] }, "ann");
    assert.deepEqual([all.known, all.allVerified, all.leftOut.length], [true, true, 0], "my only device is this one");
    const some = chat.trustOf({ verifiedOnly: true, users: [{ userId: "ann", devices: [device("A2", false)] }, { userId: "bob", devices: [device("B1", true), device("B2", false)] }] }, "ann");
    assert.equal(some.allVerified, false);
    assert.deepEqual(some.leftOut.map((one) => one.userId + "/" + one.deviceId), ["ann/A2", "bob/B2"]);
    assert.equal(chat.trustOf({ verifiedOnly: false, users: [{ userId: "bob", devices: [device("B2", false)] }] }, "ann").leftOut.length, 0, "shared with all: no one left out");
    assert.equal(chat.trustOf({ users: [{ userId: "ann", devices: [] }, { userId: "bob", devices: [] }] }, "ann").allVerified, false, "a member with no known device is not verified");
    assert.equal(chat.trustOf(null, "ann").known, false);
    assert.equal(chat.leftOutText(some.leftOut, "ann", (id) => (id === "bob" ? "Bob Baker" : id)), "Not readable by Bob Baker, your other devices: their devices are not verified");
    assert.equal(chat.leftOutText([], "ann"), "");
    assert.ok(chat.undecryptableText("m.unverified", "Bob").startsWith("Bob has not verified this device"), "the sender withheld it from this device");
    assert.ok(chat.undecryptableText(null, "Bob").includes("Restore your key backup"), "else the key backup");
    // a new device not set up yet (Comms-Messaging §6.5): sent before it, Set up; the withheld text stays
    assert.equal(chat.undecryptableText(null, "Bob", true), "Sent before this device was set up. Set up this device to read it.");
    assert.ok(chat.undecryptableText("m.unverified", "Bob", true).startsWith("Bob has not verified this device"));
    // a withheld key's reason reaches the message
    const item = {};
    chat.applyOpened(item, { error: "unreadable", withheld: "m.unverified" });
    assert.deepEqual([item.undecryptable, item.withheld], [true, "m.unverified"]);
});

test("the E2EE label's edges: a members-only record room is plain, a text with another bridge says both, an inbound-only bridge names nothing in the composer", () => {
    const label = (room) => chat.e2eeLabel(room);
    assert.equal(label({ roomTypeEnumId: "CrtRecord", visibilityEnumId: "CrvMembers" }).state, "plain", "a record room kept to its members");
    assert.equal(label({ roomTypeEnumId: "CrtRecord" }).state, "public", "a record's room for those who see the record");
    const both = label({ roomTypeEnumId: "CrtPrivate", bridges: [{ network: "sms", networkName: "SMS", outbound: true }, { network: "whatsapp", networkName: "WhatsApp", outbound: true }] });
    assert.equal(both.state, "sms");
    assert.ok(both.banner.includes("SMS provider") && both.banner.includes("the bridge reads messages"), both.banner);
    assert.equal(both.hint, "Text message · WhatsApp message");
    const inbound = label({ roomTypeEnumId: "CrtPrivate", bridges: [{ network: "xmpp", networkName: "XMPP", outbound: false }] });
    assert.deepEqual([inbound.state, inbound.hint], ["bridged", ""], "nothing goes out through it");
    assert.equal(label({ roomTypeEnumId: "CrtPrivate", bridges: [{ network: "sms", networkName: "SMS", outbound: false }] }).hint, "", "a text room that sends nothing out");
    // a network its adapter says has no E2EE (GroupMe, Comms-Messaging phase 14), as get#RoomBridges gives it, says so
    const groupme = label({ roomTypeEnumId: "CrtPrivate", bridges: [{ chatBridgeId: "GM1", name: "GroupMe of Ann", network: "groupme",
        networkName: "GroupMe", statusId: "CbsConnected", connected: true, directionEnumId: "CrbBoth", outbound: true, encryption: "NoneByNetwork" }] });
    assert.deepEqual([groupme.state, groupme.lock, groupme.hint], ["bridged", false, "GroupMe message"]);
    assert.equal(groupme.banner, "Not end-to-end encrypted. GroupMe has no end-to-end encryption, and the bridge reads messages to pass them on.");
    // None alone (an adapter that said nothing, or none in this build) is the plain bridged label
    const unknown = label({ roomTypeEnumId: "CrtPrivate", bridges: [{ network: "telegram", networkName: "Telegram", outbound: true, encryption: "None" }] });
    assert.equal(unknown.banner, "Not end-to-end encrypted on this server. The bridge reads messages to pass them on.");
});

test("people's checks (§6.1 rule 3): a verified identity or every device verified; a new identity is not verified; Verify asks another person first", () => {
    const trust = chat.trustOf({ users: [{ userId: "ann", devices: [{ deviceId: "A2", verified: false }] },
        { userId: "bob", identity: { verified: true }, devices: [{ deviceId: "B1", verified: true }] },
        { userId: "cy", identity: { verified: false }, devices: [{ deviceId: "C1", verified: true }] },
        { userId: "dee", identity: { verified: true, changed: true }, devices: [{ deviceId: "D1", verified: false }] },
        { userId: "eve", devices: [] }] }, "ann");
    assert.deepEqual(["bob", "cy", "dee", "eve"].map((id) => trust.people[id].verified), [true, true, false, false]);
    assert.equal(trust.people.dee.changed, true);
    assert.equal(chat.verifyTarget(trust, "ann"), "dee", "the first other person with a device not verified");
    assert.equal(chat.verifyTarget(chat.trustOf({ users: [{ userId: "ann", devices: [{ deviceId: "A2", verified: false }] }] }, "ann"), "ann"), null, "only my own: My devices");
    assert.deepEqual(chat.problemsText([{ userId: "bob", deviceId: "B9", displayName: "Bob's tablet", kind: "newDevice" }, { userId: "dee", kind: "changedIdentity" }],
        (id) => ({ bob: "Bob", dee: "Dee" })[id]), ["Bob has a new device that is not verified: Bob's tablet", "Dee has a new identity: verify them again"]);
    assert.ok(chat.undecryptableText("m.unverified", "Bob").includes("Members, Verify"), "the route there is");
});

test("who could not read my message is kept per account in this browser: from its clientRef to its eventSeq, for a reload or another tab", () => {
    const priorMe = chat.me, priorScope = moqui.storageScope;
    try {
        chat.me = "ann";
        moqui.storageScope = "acct-1";
        localStorage.removeItem(chat.leftOutKey());
        chat.noteLeftOut("c-77", "R9", "Not readable by Bob: their devices are not verified");
        assert.deepEqual(chat.leftOutOf("R9"), {}, "not before it is sent");
        chat.emit("sent", { clientRef: "c-77", chatRoomId: "R9", json: { event: { eventSeq: 41 } } });
        assert.equal(chat.leftOutOf("R9")[41], "Not readable by Bob: their devices are not verified");
        assert.equal(chat.readLeftOut().refs["c-77"], undefined);
        // another account in the same browser keeps its own, and so do the banners
        moqui.storageScope = "acct-2";
        assert.deepEqual(chat.leftOutOf("R9"), {});
        chat.closeBanner("R9", "plain");
        assert.equal(chat.bannerClosed("R9", "plain"), true);
        moqui.storageScope = "acct-1";
        assert.equal(chat.bannerClosed("R9", "plain"), false, "a room id of another account is not this one's");
        assert.equal(chat.leftOutOf("R9")[41], "Not readable by Bob: their devices are not verified");
    } finally {
        localStorage.removeItem(chat.leftOutKey());
        chat.me = priorMe;
        moqui.storageScope = priorScope;
    }
});

test("Info (Comms-Messaging §4, COM-UI-008): Sent, a bridged message's delivery per network, Read by from read markers; receipts off on either side; a thread", () => {
    const members = [{ userId: "ann", name: "Ann", lastReadEventSeq: 3 }, { userId: "bob", name: "Bob", lastReadEventSeq: 9 },
        { userId: "cy", name: "Cy", lastReadEventSeq: 5 }, { userId: "dee", name: "Dee", lastReadEventSeq: 4 },
        // receipts off: the server blanks the marker for others
        { userId: "eve", name: "Eve", lastReadEventSeq: null }, { userId: "agent", name: "Helper", isAgent: true, lastReadEventSeq: 9 }];
    const message = event({ eventSeq: 5, sentDate: 1000, senderUserId: "ann" });
    const when = (millis) => "at " + millis;
    const texts = (lines) => lines.map((line) => line.text).join(" | ");
    // read up to here or later; not me, not the sender, not an agent, not one whose receipts are off
    const info = chat.messageInfo(message, members, { me: "ann" });
    assert.deepEqual(info.readBy.people.map((person) => person.userId), ["bob", "cy"]);
    assert.equal(info.delivered, null, "a message that went out on no bridge has no delivery line");
    assert.equal(info.sent, 1000);
    let lines = chat.messageInfoLines(info, when);
    assert.deepEqual(lines.map((line) => line.key), ["sent", "read", "note"]);
    assert.equal(lines[0].text, "at 1000");
    assert.equal(lines[1].text, "Bob, Cy");
    assert.ok(lines[2].text.includes("read receipts off are not listed") && lines[2].text.includes("devices is not known"));
    // one who joined after the message has a marker past it (a join reads to the latest) but did not read it
    const joined = members.concat([{ userId: "fay", name: "Fay", lastReadEventSeq: 9, joinedDate: 1500 }, { userId: "gus", name: "Gus", lastReadEventSeq: 9, joinedDate: 1000 }]);
    assert.deepEqual(chat.messageInfo(message, joined, { me: "ann" }).readBy.people.map((person) => person.userId), ["bob", "cy", "gus"]);
    // and N more
    const many = Array.from({ length: 11 }, (unused, n) => ({ userId: "u" + n, name: "User " + n, lastReadEventSeq: 6 }));
    const more = chat.messageInfo(message, many, { me: "ann", limit: 8 });
    assert.equal(more.readBy.people.length, 8);
    assert.equal(more.readBy.more, 3);
    assert.ok(chat.messageInfoLines(more, when)[1].text.endsWith("User 7 and 3 more"));
    // no one has read up to it: said so, never "not read"
    const none = chat.messageInfoLines(chat.messageInfo(event({ eventSeq: 99, senderUserId: "ann" }), members, { me: "ann" }), when);
    assert.equal(none[1].text, "No one yet, of those with read receipts on");
    // the viewer's receipts off: no names, and it says why
    const off = chat.messageInfo(message, members, { me: "ann", receipts: false });
    assert.deepEqual(off.readBy, { off: true });
    lines = chat.messageInfoLines(off, when);
    assert.equal(lines[1].text, "Your read receipts are off, so you do not see who has read it");
    assert.ok(!/not read\b/i.test(texts(lines)) && !texts(lines).includes("Bob"));
    // a bridged message: each network's delivery, from its delivery row
    const bridged = event({ eventSeq: 5, sentDate: 1000, senderUserId: "ann", delivery: { state: "failed", destinations: [
        { networkName: "SMS", state: "accepted", receipt: "delivered" }, { bridgeName: "Ops Slack", state: "failed", error: "Channel archived" },
        { networkName: "Telegram", state: "uncertain" }, { networkName: "Matrix", state: "accepted" }, { networkName: "XMPP", state: "pending" }] } });
    lines = chat.messageInfoLines(chat.messageInfo(bridged, members, { me: "ann" }), when).filter((line) => line.key === "delivered");
    assert.deepEqual(lines.map((line) => line.label + ": " + line.text), ["SMS: Delivered: the network's receipt says so", "Ops Slack: Not delivered: Channel archived",
        "Telegram: May not have arrived", "Matrix: Taken by the network", "XMPP: Sending"]);
    // two bridges of one network: each with its own name
    const twice = event({ eventSeq: 5, sentDate: 1000, senderUserId: "ann", delivery: { state: "accepted", destinations: [
        { networkName: "SMS", bridgeName: "Office line", state: "accepted" }, { networkName: "SMS", bridgeName: "Shop line", state: "pending" },
        { networkName: "Matrix", bridgeName: "Matrix bridge", state: "accepted" }] } });
    assert.deepEqual(chat.messageInfo(twice, members, { me: "ann" }).delivered.map((one) => one.name), ["SMS · Office line", "SMS · Shop line", "Matrix"]);
    // a group text (plans/archive/Comms-Messaging.md §9): each recipient's receipt, one failed while the other got it
    const group = event({ eventSeq: 5, sentDate: 1000, senderUserId: "ann", delivery: { state: "accepted", destinations: [
        { networkName: "SMS", state: "accepted", receipt: "delivered", recipients: { "+15552220002": "failed", "+15552220001": "delivered" } }] } });
    lines = chat.messageInfoLines(chat.messageInfo(group, members, { me: "ann" }), when).filter((line) => line.key === "delivered" || line.key === "recipient");
    assert.deepEqual(lines.map((line) => line.label + ": " + line.text), ["SMS: Delivered: the network's receipt says so",
        "+15552220001: Delivered: the network's receipt says so", "+15552220002: Not delivered"]);
    // an RCS bridge's message (plans/archive/Comms-Messaging.md §16): the way it went; "as SMS" on the bubble only for the fallback
    const rcs = (path) => event({ eventSeq: 5, sentDate: 1000, senderUserId: "ann", delivery: { state: "accepted", destinations: [
        { networkName: "RCS", state: "accepted", receipt: "delivered", path }] } });
    const sentAs = (path) => chat.messageInfoLines(chat.messageInfo(rcs(path), members, { me: "ann" }), when).filter((line) => line.key === "path").map((line) => line.text);
    assert.deepEqual(sentAs("rcs"), ["RCS"]);
    assert.deepEqual(sentAs("sms"), ["SMS: the phone did not take RCS"]);
    assert.deepEqual(sentAs("mms"), ["MMS: the phone did not take RCS"]);
    assert.deepEqual(sentAs(null), [], "not known yet, or an SMS bridge's");
    assert.deepEqual(["rcs", "sms", "mms", null].map((path) => chat.pathName({ path })), ["", "SMS", "MMS", ""]);
    // and what can read it, by the way it went (§16.5), the provider named; read past delivered (§18.3 phase 13)
    const viaTwilio = (path, receipt) => event({ eventSeq: 5, sentDate: 1000, senderUserId: "ann", delivery: { state: "accepted", destinations: [
        { networkName: "RCS", state: "accepted", receipt: receipt || "delivered", path, adapterName: "rcs-twilio" }] } });
    const lineOf = (item, key) => chat.messageInfoLines(chat.messageInfo(item, members, { me: "ann" }), when).filter((line) => line.key === key).map((line) => line.text);
    assert.deepEqual(lineOf(viaTwilio("rcs"), "encryption"), ["Encrypted in transit only. Twilio, Google, carriers and this server can read it."]);
    assert.deepEqual(lineOf(viaTwilio(null), "encryption"), ["Encrypted in transit only. Twilio, Google, carriers and this server can read it."], "not known yet: RCS's");
    assert.deepEqual(lineOf(viaTwilio("sms"), "encryption"), ["The phone did not support RCS. This message went as SMS."]);
    assert.deepEqual(lineOf(viaTwilio("rcs", "read"), "delivered"), ["Read: the network's receipt says so"]);
    assert.deepEqual(lineOf(rcs("rcs"), "encryption").length, 1, "an RCS path with no adapter named: the provider");
    assert.deepEqual(["rcs-twilio", "sms-sinch", "sms", "rcs-telnyx", "xmpp", null].map((name) => chat.providerName(name)), ["Twilio", "Sinch", "Telnyx", "Telnyx", "", ""]);
    // a thread: Sent and Delivered only, it has no read markers
    const reply = event({ eventSeq: 7, sentDate: 2000, senderUserId: "ann", threadRootEventSeq: 5, delivery: bridged.delivery });
    const thread = chat.messageInfo(reply, members, { me: "ann" });
    assert.equal(thread.readBy, null);
    assert.equal(thread.thread, true);
    lines = chat.messageInfoLines(thread, when);
    assert.deepEqual(Array.from(new Set(lines.map((line) => line.key))), ["sent", "delivered", "note"]);
    assert.ok(lines[lines.length - 1].text.includes("A thread has no read receipts."));
    assert.equal(chat.messageInfo(message, members, { me: "ann", inThread: true }).readBy, null, "the root shown in its thread too");
    // a message that came in from a network says where from
    const inbound = chat.messageInfo(event({ eventSeq: 5, senderUserId: null, senderExternal: { network: "sms", networkName: "SMS" } }), members, { me: "ann" });
    assert.equal(chat.messageInfoLines(inbound, when).find((line) => line.key === "from").text, "SMS");
});

test("an RCS room's label (§16.5): in transit only from the brand's verified agent, its provider named, never a lock, in place of the SMS banner", () => {
    const rcs = chat.e2eeLabel({ roomTypeEnumId: "CrtExternal", bridges: [{ network: "rcs", networkName: "RCS", adapterName: "rcs-sinch", encryption: "Transport" }] });
    assert.deepEqual([rcs.state, rcs.lock, rcs.icon, rcs.badge, rcs.hint], ["rcs", false, "sym_o_lock_open", "sym_o_verified", "RCS message"]);
    assert.equal(rcs.text, "RCS Business - not end-to-end encrypted");
    assert.equal(rcs.banner, "Encrypted in transit only. Sinch, Google, carriers and this server can read it.");
    assert.ok(chat.e2eeLabel({ bridgeNetworks: [{ network: "rcs" }] }).banner.startsWith("Encrypted in transit only. The provider,"), "a row with no adapter named");
    assert.equal(chat.e2eeLabel({ roomTypeEnumId: "CrtExternal" }).state, "sms", "an SMS room keeps its banner");
    // only an RCS bridge that sends out; another bridge of the room is said too
    assert.equal(chat.e2eeLabel({ roomTypeEnumId: "CrtExternal", bridges: [{ network: "rcs", outbound: false }] }).state, "sms", "an inbound-only RCS bridge");
    const both = chat.e2eeLabel({ roomTypeEnumId: "CrtPrivate", bridges: [{ network: "rcs", adapterName: "rcs-twilio" }, { network: "matrix", networkName: "Matrix" }] });
    assert.equal(both.state, "rcs");
    assert.ok(both.banner.startsWith("Encrypted in transit only. Twilio,") && both.banner.endsWith("The bridge reads messages to pass them on."), both.banner);
    // a card the provider refused went as its text, and Info says so
    const refused = chat.messageInfoLines(chat.messageInfo({ eventSeq: 5, sentDate: 1000, senderUserId: "ann", delivery: { state: "accepted", destinations: [
        { networkName: "RCS", state: "accepted", receipt: "delivered", path: "rcs", adapterName: "rcs-twilio", note: "richRefused" }] } }, [], { me: "ann" }), String);
    assert.deepEqual(refused.filter((line) => line.key === "deliveryNote").map((line) => line.text), ["The provider refused the card; its text went instead."]);
    // an RCS only message (plans/archive/Comms-Messaging2.md §1) says so, and its failure says why to a reader who sees no error
    const only = chat.messageInfoLines(chat.messageInfo({ eventSeq: 6, sentDate: 1000, senderUserId: "ann", delivery: { state: "failed", destinations: [
        { networkName: "RCS", state: "failed", reasonCode: "rcsOnlyFailed", path: "rcs", adapterName: "rcs-sinch", note: "rcsOnly" }] } }, [], { me: "ann" }), String);
    assert.deepEqual(only.filter((line) => line.key === "deliveryNote").map((line) => line.label), ["RCS only"]);
    assert.equal(only.find((line) => line.key === "delivered").text,
        "Not delivered: RCS did not reach the phone, and the message was RCS only, so it did not go as SMS");
});

test("a rich message's text form (§18.3 phase 13) is the server's (ChatRich.js): words, each card, links and calls, then the replies", () => {
    assert.equal(chat.richFallback({ kind: "text", text: "Table for two?", suggestions: [{ type: "reply", text: "Yes" }, { type: "reply", text: "No" }] }),
        "Table for two?\n\nReply: Yes, No");
    assert.equal(chat.richFallback({ kind: "card", cards: [{ title: "Your order shipped", description: "Arrives Tuesday", suggestions: [
        { type: "reply", text: "Thanks" }, { type: "url", text: "Track", url: "https://example.test/track/7" }, { type: "dial", text: "Call us", phone: "+15550109999" }] }] }),
        "Your order shipped\nArrives Tuesday\nTrack: https://example.test/track/7\nCall us: +15550109999\nReply: Thanks");
    assert.equal(chat.richFallback({ kind: "carousel", cards: [{ title: "Jacket", description: "Light", suggestions: [{ type: "reply", text: "Save" }] },
        { description: "Roomy", suggestions: [{ type: "reply", text: "Save" }] }] }), "1. Jacket\nLight\nReply: Save\n\n2. Roomy\nReply: Save");
    assert.equal(chat.richFallback({ kind: "card", cards: [{ description: "Words only", suggestions: [] }] }), "Words only");
});

test("before a send (§6.1 rule 3): a verified person's device not verified is a problem unless let through for the room by its key; one verified by emoji passes; a changed identity until let through by its master key", async () => {
    const problemsOf = moqui.crypto.problemsOf;
    const device = (deviceId, more) => Object.assign({ deviceId, displayName: deviceId + " phone", key: "key-" + deviceId, verified: false, locallyTrusted: false }, more || {});
    // bob's identity is verified: his new device B2 (signed by nobody I trust) is a problem; B1, signed by him, is not
    const bob = { userId: "bob", identity: { verified: true }, devices: [device("B1", { verified: true }), device("B2")] };
    assert.deepEqual(problemsOf([bob], []).map((p) => p.kind + ":" + p.deviceId), ["newDevice:B2"]);
    // verified here by emoji (local trust, not signed by bob): it passes, the same rule the send then shares by
    assert.deepEqual(problemsOf([{ userId: "bob", identity: { verified: true }, devices: [device("B1", { verified: true }), device("B2", { locallyTrusted: true })] }], []), []);
    // let through for this room with its key; the same device id with another key is asked again
    assert.deepEqual(problemsOf([bob], [{ userId: "bob", deviceId: "B2", key: "key-B2" }]), []);
    assert.equal(problemsOf([bob], [{ userId: "bob", deviceId: "B2", key: "another" }]).length, 1);
    // a person verified by emoji only (no verified identity) is a verified person too: their new device is asked
    const cy = { userId: "cy", identity: { verified: false }, devices: [device("C1", { verified: true, locallyTrusted: true }), device("C2")] };
    assert.deepEqual(problemsOf([cy], []).map((p) => p.deviceId), ["C2"]);
    // nobody verified dee: no question
    assert.deepEqual(problemsOf([{ userId: "dee", identity: null, devices: [device("D1")] }], []), []);
    // a changed identity, until let through by this master key
    const eve = { userId: "eve", identity: { verified: false, changed: true, masterKey: "mk-2" }, devices: [device("E1")] };
    assert.deepEqual(problemsOf([eve], []).map((p) => p.kind + ":" + p.masterKey), ["changedIdentity:mk-2"]);
    assert.deepEqual(problemsOf([eve], [{ userId: "eve", masterKey: "mk-2" }]), []);
    assert.equal(problemsOf([eve], [{ userId: "eve", masterKey: "mk-1" }]).length, 1, "an identity let through before is not this one");
});

test("a dm link opens the direct room of exactly those people, the encrypted one first, else none (an unsaved message: no room until the first send)", () => {
    const rooms = [{ chatRoomId: "D1", roomTypeEnumId: "CrtDirect", isMember: true, otherUserIdList: ["bob"] },
        { chatRoomId: "D2", roomTypeEnumId: "CrtDirect", isMember: true, otherUserIdList: ["cy", "bob"] },
        { chatRoomId: "E1", roomTypeEnumId: "CrtDirect", isMember: true, encrypted: true, otherUserIdList: ["dee"] },
        { chatRoomId: "P1", roomTypeEnumId: "CrtPrivate", isMember: true, otherUserIdList: ["eve"] },
        { chatRoomId: "L1", roomTypeEnumId: "CrtDirect", isMember: false, otherUserIdList: ["fay"] }];
    assert.equal(chat.directRoomFor(rooms, ["bob"], "ann"), "D1");
    assert.equal(chat.directRoomFor(rooms, ["bob", "cy", "ann"], "ann"), "D2", "a group's, in any order, me left out");
    assert.equal(chat.directRoomFor(rooms, ["dee"], "ann"), "E1", "an encrypted direct room with no plain one");
    // both: the encrypted one first (Comms-Messaging §6.5), the plain one when asked for it (the link back to the earlier chat)
    const both = rooms.concat([{ chatRoomId: "E2", roomTypeEnumId: "CrtDirect", isMember: true, encrypted: true, otherUserIdList: ["bob"] }]);
    assert.equal(chat.directRoomFor(both, ["bob"], "ann"), "E2");
    assert.equal(chat.directRoomFor(both, ["bob"], "ann", true), "D1");
    assert.equal(chat.directRoomFor(rooms, ["dee"], "ann", true), null, "no plain one");
    // two of a kind (made at once): the oldest, as the server answers it
    const twins = [{ chatRoomId: "100012", roomTypeEnumId: "CrtDirect", isMember: true, encrypted: true, otherUserIdList: ["hal"] },
        { chatRoomId: "100009", roomTypeEnumId: "CrtDirect", isMember: true, encrypted: true, otherUserIdList: ["hal"] }];
    assert.equal(chat.directRoomFor(twins, ["hal"], "ann"), "100009");
    assert.equal(chat.directRoomFor(rooms, ["eve"], "ann"), null, "a private room is no direct chat");
    assert.equal(chat.directRoomFor(rooms, ["fay"], "ann"), null, "one I am not in");
    assert.equal(chat.directRoomFor(rooms, ["gus"], "ann"), null);
    assert.equal(chat.directRoomFor(rooms, ["ann"], "ann"), null, "myself alone is nobody");
});

test("a new device needs setting up only while it holds neither the backup's key nor a verification, and has a backup or another device to set it up from", () => {
    const status = (fields) => Object.assign({ deviceId: "N1", backup: null, restored: false, verified: false, otherDevices: [] }, fields);
    assert.equal(chat.setupNeeded(null), false);
    assert.equal(chat.setupNeeded(status({})), false, "a first device: nothing to set it up from");
    assert.equal(chat.setupNeeded(status({ backup: "2" })), true, "a key backup to restore");
    assert.equal(chat.setupNeeded(status({ otherDevices: [{ deviceId: "O1" }] })), true, "another device to verify with");
    assert.equal(chat.setupNeeded(status({ backup: "2", restored: true })), false, "restored");
    assert.equal(chat.setupNeeded(status({ otherDevices: [{ deviceId: "O1" }], verified: true })), false, "verified, with no backup to receive");
    // verified with a key backup on the server: not set up until its key came and the backup was restored
    assert.equal(chat.setupNeeded(status({ backup: "2", otherDevices: [{ deviceId: "O1" }], verified: true })), true, "verified, the backup key not here yet");
    assert.equal(chat.setupWaiting(status({ backup: "2", verified: true })), true, "getting the keys");
    assert.equal(chat.setupWaiting(status({ backup: "2", verified: true, restored: true })), false);
    assert.equal(chat.setupWaiting(status({ backup: "2" })), false, "not verified: nothing to wait for");
    // the key backup hint of a first device: once, closed per account
    chat.me = "ann";
    try { localStorage.removeItem(chat.setupHintKey()); } catch (err) { /* none */ }
    assert.equal(chat.backupHinted(status({})), true);
    chat.closeSetupHint();
    assert.equal(chat.backupHinted(status({})), false);
    assert.equal(chat.backupHinted(status({ backup: "1" })), false);
    // Not now, per account and device
    assert.equal(chat.setupLater("N9"), false);
    chat.putSetupLater("N9");
    assert.equal(chat.setupLater("N9"), true);
    assert.equal(chat.setupLater("N8"), false);
});

test("the mail lines are asked once for the page within five minutes, by room; a failure keeps nothing", async () => {
    chat.mailCache = null;
    let asked = 0;
    let fail = false;
    const request = () => {
        asked++;
        return fail ? Promise.reject({ status: 0 })
            : Promise.resolve({ json: { mailList: [{ chatRoomId: "D1", url: "/qapps/BasicComms/Inbox?thread=email%3AM1", subject: "Q3" }, { chatRoomId: "D2" }] } });
    };
    const url = "/apps/BasicComms/Chat/mailLines";
    const first = await chat.mailLines(url, request);
    const again = await chat.mailLines(url, request);
    assert.deepEqual(Object.keys(first), ["D1"], "a line with no link is left out");
    assert.equal(again.D1.subject, "Q3");
    assert.equal(asked, 1, "the Chat screen and the panel share one request");
    chat.mailCache.at -= 300001;
    fail = true;
    assert.deepEqual(await chat.mailLines(url, request), {});
    assert.equal(asked, 2);
    assert.equal(chat.mailCache, null, "the failure is not kept");
    fail = false;
    await chat.mailLines(url, request);
    assert.equal(asked, 3);
    chat.mailCache = null;
});

// ---- one person across networks (plans/archive/Comms-Messaging.md §11.1, phase 22) ----
const personState = () => ({
    personList: [
        { personKey: "p:9", name: "Jane", nameFrom: "mine", userId: null, addresses: [{ addressKey: "tel:+15550001", kind: "tel", label: "+15550001" }],
            rooms: [{ chatRoomId: "S1", network: "sms" }],
            ways: [{ kind: "room", network: "sms", chatRoomId: "S1", number: "+15550001", fromNumber: "+15559999", best: true },
                { kind: "text", network: "sms", number: "+15550002", fromNumber: "+15559999", blocked: true },
                { kind: "room", network: "rcs", chatRoomId: "R1", number: "+15550001", fromNumber: "+15558888", reasonCode: "optedOut" },
                { kind: "mail", network: "mail", address: "jane@example.org", url: "/qapps/BasicComms/Inbox/Compose?to=jane%40example.org" }] },
        { personKey: "a:user:bob", name: "Bob Builder", nameFrom: "user", userId: "bob", addresses: [],
            rooms: [{ chatRoomId: "D1", network: "moqui", encrypted: true }, { chatRoomId: "S2", network: "sms" }],
            ways: [{ kind: "room", network: "moqui", chatRoomId: "D1", encrypted: true, best: true }, { kind: "room", network: "sms", chatRoomId: "S2", number: "+15550003" }] },
        { personKey: "a:tel:+15550004", name: "Pat Contact", nameFrom: "contact", userId: null, rooms: [{ chatRoomId: "S3", network: "sms" }], ways: [] },
    ],
    roomPersonMap: { S1: "p:9", D1: "a:user:bob", S2: "a:user:bob", S3: "a:tel:+15550004" },
});

test("a person's ways: the server's order, the best first, each with its network and label; a blocked or opted-out way not usable", async () => {
    const ways = chat.waysOf(personState().personList[0], "S1", null);
    assert.deepEqual(ways.map((way) => way.network + ":" + way.kind), ["sms:room", "sms:text", "rcs:room", "mail:mail"]);
    assert.ok(ways[0].best && ways[0].current, "the room open now");
    assert.equal(ways[0].label.state, "sms");
    assert.match(ways[0].detail, /\+15550001 · from \+15559999/);
    assert.equal(ways[1].usable, false);
    assert.equal(ways[1].reason, "Blocked");
    assert.equal(ways[2].usable, false);
    assert.equal(ways[2].label.state, "rcs");
    assert.equal(ways[3].label.state, "mail");
    // a new direct chat's label: encrypted only when the server said so
    assert.equal(chat.wayLabel({ kind: "direct", network: "moqui" }, true).lock, true);
    assert.equal(chat.wayLabel({ kind: "direct", network: "moqui" }, null).lock, false);
    assert.equal(chat.wayLabel({ kind: "room", network: "groupme" }).lock, false);
    // the mesh (plans/archive/Chat-Mesh.md §4.13): the direct room, current there only once their radio follows it; a radio's name
    // and fingerprint where its user allows them, else only "Their radio"; XMPP and the mesh are not end to end
    const mesh = chat.waysOf({ ways: [{ kind: "room", network: "moqui", chatRoomId: "D1", best: true },
        { kind: "mesh", network: "mesh", chatRoomId: "D2", followed: true, radioName: "Ann's radio", fingerprint: "a1b2 c3d4 e5f6 0000" },
        { kind: "room", network: "xmpp", chatRoomId: "X1" }] }, "D1", null);
    assert.deepEqual(mesh.map((way) => way.current), [true, false, false]);
    assert.equal(mesh[1].detail, "Ann's radio a1b2 c3d4 e5f6 0000");
    assert.equal(mesh[1].usable, true);
    assert.equal(mesh[1].label.lock, false);
    assert.equal(mesh[2].name, "XMPP");
    assert.equal(mesh[2].label.lock, false);
    // not followed: shown with its reason; choosing a mesh way asks the server again (meshWay), which opens the room or
    // says why not (how they can follow it), and never makes a follow
    const hidden = chat.waysOf({ ways: [{ kind: "mesh", network: "mesh", chatRoomId: "D1", followed: true },
        { kind: "mesh", network: "mesh", chatRoomId: "D2", followed: false, reasonCode: "notFollowed" }] }, "D1", null);
    assert.equal(hidden[0].current, true);
    assert.equal(hidden[0].detail, "Their radio");
    assert.equal(hidden[1].current, false);
    assert.equal(hidden[1].reason, "Not followed on their radio");
    assert.equal(hidden[1].usable, true, "chosen, it explains");
    const posted = [];
    const said = [];
    const notify = moqui.notifyMessages;
    moqui.notifyMessages = (list) => said.push(...list);
    const refused = await chat.openWay(hidden[1], (name, params) => { posted.push(name + ":" + params.chatRoomId); return Promise.resolve({ reasonCode: "notFollowed" }); })
        .then(() => null, (err) => err);
    const quiet = await chat.openWay(hidden[0], () => Promise.resolve({ reasonCode: "quiet" })).then(() => null, (err) => err);
    moqui.notifyMessages = notify;
    assert.equal(refused.refused, "notFollowed");
    assert.deepEqual(posted, ["meshWay:D2"]);
    assert.match(said[0].message, /does not follow this chat/);
    assert.equal(quiet.refused, "quiet");
    assert.match(said[1].message, /quiet/);
    assert.deepEqual(await chat.openWay(hidden[0], () => Promise.resolve({ chatRoomId: "D1", followed: true })), { chatRoomId: "D1", encrypted: false });
});

test("a person's name over a room's: mine and a user's name where they apply, the app's contact only where the phone has none", () => {
    const state = personState();
    const saved = chat.contactNamesOf;
    chat.contactNamesOf = { "+15550004": "Pat (phone)" };
    const rooms = [{ chatRoomId: "S1", roomTypeEnumId: "CrtExternal", roomName: "+15550001", displayName: "+15550001" },
        { chatRoomId: "D1", roomTypeEnumId: "CrtDirect", displayName: "Bob B." }, { chatRoomId: "S2", roomTypeEnumId: "CrtExternal", roomName: "+15550003", displayName: "+15550003" },
        { chatRoomId: "S3", roomTypeEnumId: "CrtExternal", roomName: "+15550004", displayName: "Pat (phone)" }];
    chat.applyPeople(rooms, state);
    assert.deepEqual(rooms.map((room) => room.displayName), ["Jane", "Bob B.", "Bob Builder", "Pat (phone)"]);
    chat.contactNamesOf = saved;
    assert.equal(chat.personOf("S2", state).personKey, "a:user:bob");
    assert.equal(chat.personOf("X", state), null);
});

test("a way opens its room, makes a direct chat or a text, or goes to the Inbox; a move out of an encrypted room is said; the nudge", async () => {
    const posted = [];
    const post = (name, params) => { posted.push(name + ":" + JSON.stringify(params)); return Promise.resolve({ chatRoomId: "NEW", encrypted: true }); };
    assert.deepEqual(await chat.openWay({ kind: "room", chatRoomId: "S1" }, post), { chatRoomId: "S1", encrypted: false });
    // a made direct chat's encryption is the server's answer, not a guess
    assert.deepEqual(await chat.openWay({ kind: "direct", network: "moqui", userId: "bob" }, post), { chatRoomId: "NEW", encrypted: true });
    assert.deepEqual(await chat.openWay({ kind: "text", network: "sms", number: "+15550002", fromNumber: "+15559999" }, post), { chatRoomId: "NEW", encrypted: false });
    assert.deepEqual(posted, ['createDirect:{"userIds":"bob"}', 'textRoom:{"textTo":"+15550002","textFrom":"+15559999"}'], "no encrypted flag: the server decides");
    assert.deepEqual(await chat.openWay({ kind: "mail", url: "/qapps/BasicComms/Inbox/Compose?to=x" }, post), { url: "/qapps/BasicComms/Inbox/Compose?to=x" });
    let refused = false;
    await chat.openWay({ kind: "text" }, post).catch(() => { refused = true; });
    assert.ok(refused, "a way with nothing to open is refused");
    assert.match(chat.moveNote(true, false, "sms"), /Moved to SMS: not end-to-end encrypted/);
    assert.equal(chat.moveNote(true, true, "moqui"), null);
    assert.equal(chat.moveNote(false, false, "sms"), null);
    // a moved draft never overwrites the room's own: both, the room's first, a blank line between
    assert.equal(chat.joinDrafts("<p>theirs</p>", "<p>mine</p>"), "<p>theirs</p><p><br></p><p>mine</p>");
    assert.equal(chat.joinDrafts("", "<p>mine</p>"), "<p>mine</p>");
    assert.equal(chat.joinDrafts("<p>theirs</p>", "<p></p>"), "<p>theirs</p>");
    const state = personState();
    const bob = state.personList[1];
    assert.equal(chat.nudgeWay(Object.assign({}, bob, { reachable: false }), { chatRoomId: "S2" }, false), null, "no nudge to a user I may not reach");
    assert.equal(chat.nudgeWay(bob, { chatRoomId: "S2" }, false).chatRoomId, "D1", "Bob's SMS room offers his Moqui chat");
    assert.equal(chat.nudgeWay(bob, { chatRoomId: "D1" }, false), null, "not in the Moqui chat itself");
    assert.equal(chat.nudgeWay(bob, { chatRoomId: "S2" }, true), null, "closed for the room");
    assert.equal(chat.nudgeWay(state.personList[0], { chatRoomId: "S1" }, false), null, "an outside person has none");
});

test("the people are asked once for the page and shared; a change asks again; the person components compile", async () => {
    chat.peopleCache = null;
    let asked = 0;
    const request = () => { asked++; return Promise.resolve({ json: personState() }); };
    const url = "/apps/BasicComms/Chat/people";
    await chat.people(url, request);
    await chat.people(url, request);
    assert.equal(asked, 1);
    chat.peopleChanged();
    const state = await chat.people(url, request);
    assert.equal(asked, 2);
    assert.equal(state.personList.length, 3);
    // the contacts away (the hook skipped or failed): kept 30 seconds, not five minutes
    chat.peopleChanged();
    const away = () => { asked++; return Promise.resolve({ json: Object.assign(personState(), { contactsSkipped: true }) }); };
    assert.equal((await chat.people(url, away)).contactsAway, true);
    assert.equal(chat.peopleCache.maxAge, 30000);
    chat.peopleCache.at -= 30001;
    await chat.people(url, request);
    assert.equal(asked, 4, "asked again after 30 seconds");
    chat.peopleCache = null;
    chat.peopleState = null;
    ["m-chat-networks", "m-chat-person"].forEach((name) => {
        const comp = moqui.qvt.components[name];
        assert.ok(comp && comp.template, name);
        const errors = [];
        compiler.compile(comp.template, { mode: "function", onError: (err) => errors.push(err.message) });
        assert.deepEqual(errors, [], name);
    });
    const card = moqui.qvt.components["m-chat-person"];
    assert.equal(card.computed.typed.call({ addText: "jane@example.org" }), "email:jane@example.org");
    assert.equal(card.computed.typed.call({ addText: "+1 555 000 1234" }), "tel:+1 555 000 1234");
    assert.equal(card.computed.typed.call({ addText: "Jane" }), null);
});

// Disappearing messages (plans/archive/Comms-Messaging.md §18.3 phase 16; WebrootChatExpiry.js)
test("disappearing messages: the timer in words, the server's clock, what is due, and the page's own expired signal", async () => {
    const expiry = chat.expiry;
    assert.deepEqual(expiry.options().map((option) => option.value), [0, 30, 300, 3600, 28800, 86400, 604800, 2419200]);
    assert.equal(expiry.label(0), "Off");
    assert.equal(expiry.label(28800), "8 hours");
    assert.equal(expiry.label(172800), "2 days", "a value the dialog does not offer, by its largest unit");
    assert.equal(expiry.short(30), "30s");
    assert.equal(expiry.short(604800), "1w");
    assert.equal(expiry.short(0), "");
    assert.equal(expiry.left(61000, 0), "2m", "rounded up");
    assert.equal(expiry.left(5 * 3600000, 0), "5h");
    assert.equal(expiry.left(0, 5000), "0s");
    // localized through t, the units as keys
    const t = (key) => ({ "8 hours": "8 Stunden", "{count}m": "{count} Min.", "{count} days": "{count} Tage" })[key] || key;
    assert.equal(expiry.label(28800, t), "8 Stunden");
    assert.equal(expiry.label(172800, t), "2 Tage");
    assert.equal(expiry.short(300, t), "5 Min.");
    assert.equal(expiry.left(61000, 0, t), "2 Min.");
    assert.equal(expiry.options(t)[4].label, "8 Stunden");
    // a device 10 minutes slow goes by the server's clock; a late or kept answer does not move it back
    expiry.resetClock();
    const local = Date.now();
    expiry.learn(local + 600000, local);
    assert.ok(Math.abs(expiry.now(local) - (local + 600000)) < 5);
    expiry.learn(local - 3600000, local);
    assert.ok(Math.abs(expiry.now(local) - (local + 600000)) < 5, "the largest of the last offsets");
    expiry.seen({ serverNow: local - 7200000, offline: { gapBefore: false } }, "RY");
    assert.ok(Math.abs(expiry.now(local) - (local + 600000)) < 5, "an answer kept on the device is no clock");
    const events = [{ eventSeq: 1, expireDate: 100 }, { eventSeq: 2, expireDate: 300 }, { eventSeq: 3 }];
    assert.deepEqual(expiry.due(events, 200), [1]);
    assert.equal(expiry.nextDue(events, 200), 300);
    assert.equal(expiry.nextDue(events, 400), null);
    // the page's timer: a due event is signalled as the server's push is, and its decrypted copy goes
    expiry.resetClock();
    chat.opened["RX:7"] = { content: { body: "secret" } };
    const signals = [];
    const off = chat.on("expired", (done) => signals.push(done));
    expiry.seen({ room: { chatRoomId: "RX", messageTimerSeconds: 60 }, serverNow: Date.now(),
        eventList: [{ eventSeq: 7, expireDate: Date.now() + 20 }, { eventSeq: 8, expireDate: Date.now() + 600000 }] }, "RX");
    assert.equal(expiry.timerOf("RX"), 60);
    await new Promise((resolve) => setTimeout(resolve, 80));
    off();
    assert.equal(signals.length, 1);
    assert.deepEqual(signals[0].eventSeqList, [7]);
    assert.equal(chat.opened["RX:7"], undefined, "the decrypted copy left the page");
    assert.deepEqual(Object.keys(expiry.held.RX), ["8"]);
    // the server's push: what it names and what is due by its time leave the page's timer
    const pushed = chat.reduce({ typing: {}, unread: {}, reads: {}, openRooms: {}, presence: {} },
        { topic: "chatRoom:RX", message: { kind: "expired", chatRoomId: "RX", before: Date.now() + 700000, eventSeqList: [8] } }, "ann", 1);
    assert.deepEqual(pushed, { kind: "expired", chatRoomId: "RX", eventSeqList: [8], before: pushed.before });
    chat.emit("expired", pushed);
    assert.equal(expiry.held.RX, undefined);
    // no app host: screenshots cannot be stopped here
    assert.equal(expiry.canSecure(), false);
    assert.equal(await expiry.secureScreen("viewOnce", true), false);
    expiry.resetClock();
});

// ---- scheduled sends and reminders (plans/archive/Comms-Messaging.md phase 15) ----

test("the times offered: Remind me in 20 minutes, an hour and tomorrow at 9; Send later's Monday morning only from a Friday or Saturday", () => {
    // a Friday 15:30:20 and a Wednesday 15:30, in the user's zone (UTC here)
    moqui.l10n.setTimeZone("UTC");
    try {
    const friday = Date.UTC(2026, 10, 20, 15, 30, 20);
    const wednesday = Date.UTC(2026, 10, 18, 15, 30);
    const remind = chat.whenChoices("remind", friday);
    assert.deepEqual(remind.map((choice) => choice.key), ["minutes20", "hour", "tomorrow"]);
    assert.equal(remind[0].at, Date.UTC(2026, 10, 20, 15, 51), "a whole minute, never before the 20 minutes");
    assert.equal(remind[1].at, Date.UTC(2026, 10, 20, 16, 31));
    assert.equal(remind[2].at, Date.UTC(2026, 10, 21, 9, 0));
    const later = chat.whenChoices("send", friday);
    assert.deepEqual(later.map((choice) => choice.key), ["hour", "tomorrowMorning", "tomorrowAfternoon", "monday"]);
    assert.equal(later[3].at, Date.UTC(2026, 10, 23, 8, 0));
    assert.deepEqual(chat.whenChoices("send", wednesday).map((choice) => choice.key), ["hour", "tomorrowMorning", "tomorrowAfternoon"]);
    assert.equal(chat.whenChoices("send", Date.UTC(2026, 10, 21, 10, 0)).slice(-1)[0].at, Date.UTC(2026, 10, 23, 8, 0), "from a Saturday");
    assert.ok(remind.concat(later).every((choice) => chat.timeAllowed(choice.at, friday)));
    assert.equal(chat.timeAllowed(friday + 30000, friday), false, "less than a minute ahead");
    assert.equal(chat.timeAllowed(friday - 60000, friday), false);
    assert.equal(chat.timeAllowed(friday + 367 * 86400000, friday), false, "more than a year ahead");
    assert.equal(chat.timeAllowed(NaN, friday), false);
    } finally {
        moqui.l10n.setTimeZone(null);
    }
});

test("a room's scheduled line, a message's reminder and this device's held messages due", () => {
    const list = [{ chatScheduledMessageId: "S1", chatRoomId: "R1", status: "scheduled", sendDate: 5000 },
        { chatScheduledMessageId: "S2", chatRoomId: "R1", status: "scheduled", sendDate: 3000, held: true, heldByDeviceId: "DEV1" },
        { chatScheduledMessageId: "S3", chatRoomId: "R1", status: "failed", sendDate: 1000, reasonCode: "notMember" },
        { chatScheduledMessageId: "S4", chatRoomId: "R1", status: "scheduled", sendDate: 2000, held: true, heldByDeviceId: "DEV2", deviceGone: true },
        { chatScheduledMessageId: "S5", chatRoomId: "R1", status: "sent", sentLate: true, held: true, heldByDeviceId: "DEV1" },
        { chatScheduledMessageId: "S6", chatRoomId: "R2", status: "scheduled", sendDate: 1000, held: true, heldByDeviceId: "DEV1" }];
    assert.deepEqual(chat.scheduledLine(list, "R1"), { waiting: 2, failed: 2, late: 1, next: 3000, total: 5 });
    assert.deepEqual(chat.scheduledLine(list, "R3"), { waiting: 0, failed: 0, late: 0, next: null, total: 0 });
    assert.deepEqual(chat.dueHeld(list, "DEV1", 3000).map((row) => row.chatScheduledMessageId), ["S2", "S6"]);
    assert.deepEqual(chat.dueHeld(list, "DEV1", 2999).map((row) => row.chatScheduledMessageId), ["S6"]);
    assert.deepEqual(chat.dueHeld(list, "DEV2", 9000), [], "a device gone sends nothing");
    assert.deepEqual(chat.dueHeld(list, null, 9000), []);
    const reminders = [{ chatMessageReminderId: "M1", chatRoomId: "R1", eventSeq: 4, remindDate: 9000 }];
    assert.equal(chat.reminderOf(reminders, "R1", "4").chatMessageReminderId, "M1");
    assert.equal(chat.reminderOf(reminders, "R1", 5), null);
    assert.equal(chat.reminderOf(reminders, "R2", 4), null);
});

test("a held draft is stored sealed, never as its text, opened again by its device, and dropped", async () => {
    const seal = (text) => Promise.resolve({ v: 1, iv: "aXY", data: btoa(text.split("").reverse().join("")) });
    const open = (sealed) => Promise.resolve(atob(sealed.data).split("").reverse().join(""));
    const draft = { body: "<p>The secret plan</p>", replyToEventSeq: 7, threadRootEventSeq: null };
    await chat.keepHeld("S9", draft, seal);
    const stored = localStorage.getItem(chat.heldKey());
    assert.ok(stored && !stored.includes("secret"), "only the sealed draft is stored");
    assert.equal(chat.hasHeld("S9"), true);
    assert.deepEqual(await chat.openHeld("S9", open), draft);
    assert.equal(await chat.openHeld("S8", open), null, "none of another device's");
    chat.dropHeld("S9");
    assert.equal(chat.hasHeld("S9"), false);
    assert.equal(localStorage.getItem(chat.heldKey()), null);
    let refused = false;
    try { await chat.keepHeld("S7", draft, () => Promise.reject(new Error("no key"))); } catch (err) { refused = true; }
    assert.ok(refused, "a draft that cannot be sealed is not kept");
    assert.equal(chat.hasHeld("S7"), false);
});

test("a schedule push to the user is answered so Chat reads the lists again", () => {
    const state = freshState();
    assert.deepEqual(chat.reduce(state, push("chatUser:ann", { kind: "schedule", chatRoomId: "R1", what: "reminder" }), "ann", 1),
        { kind: "schedule", chatRoomId: "R1", what: "reminder" });
});

test("the times offered follow the user's zone, not the device's: tomorrow and Monday are the user's", () => {
    moqui.l10n.setTimeZone("Pacific/Auckland");
    try {
        // Friday 2026-11-20 at 20:00 in Auckland (UTC+13) is 07:00 UTC that day
        const now = Date.UTC(2026, 10, 20, 7, 0);
        const later = chat.whenChoices("send", now);
        assert.deepEqual(later.map((choice) => choice.key), ["hour", "tomorrowMorning", "tomorrowAfternoon", "monday"], "a Friday there");
        assert.equal(later[1].at, Date.UTC(2026, 10, 20, 19, 0), "Saturday 08:00 in Auckland");
        assert.equal(later[3].at, Date.UTC(2026, 10, 22, 19, 0), "Monday 08:00 in Auckland");
        assert.equal(chat.whenChoices("remind", now)[2].at, Date.UTC(2026, 10, 20, 20, 0), "tomorrow at 9:00 there");
        assert.equal(chat.wallTime("2026-11-21T08:30"), Date.UTC(2026, 10, 20, 19, 30), "a picked time is read in the user's zone");
        assert.equal(chat.wallTime("2026-11-21 08:30"), Date.UTC(2026, 10, 20, 19, 30), "m-date-time's text is read the same");
        assert.ok(Number.isNaN(chat.wallTime("tomorrow")));
    } finally {
        moqui.l10n.setTimeZone(null);
    }
});

test("the drafts this device no longer holds waiting are dropped on a read of the schedule", () => {
    chat.writeHeld({ S1: { v: 1 }, S2: { v: 1 }, S3: { v: 1 }, S4: { v: 1 } });
    const dropped = chat.pruneHeld([{ chatScheduledMessageId: "S1", held: true, status: "scheduled", heldByDeviceId: "DEV1" },
        { chatScheduledMessageId: "S2", held: true, status: "cancelled", heldByDeviceId: "DEV1" },
        { chatScheduledMessageId: "S3", held: true, status: "scheduled", heldByDeviceId: "DEV2" }], "DEV1");
    assert.deepEqual(dropped.sort(), ["S2", "S3", "S4"]);
    assert.deepEqual(Object.keys(chat.readHeld()), ["S1"]);
    chat.dropHeld("S1");
});

test("a draft sealed under this device's store key opens again here only, and a changed one does not open", async () => {
    if (!(globalThis.crypto && globalThis.crypto.subtle)) return;
    const was = { vue: moqui.webrootVue, fetch: globalThis.fetch };
    const asked = [];
    const pointer = moqui.scopedKey("moqui.crypto.device.sealer");
    moqui.webrootVue = { userId: "sealer" };
    localStorage.setItem(pointer, JSON.stringify({ deviceId: "SD1", user_id: "@sealer:example" }));
    globalThis.fetch = (to, init) => {
        asked.push(to);
        const body = JSON.parse((init && init.body) || "{}");
        return Promise.resolve({ ok: true, status: 200, headers: { get: () => null },
            text: () => Promise.resolve(JSON.stringify({ storeKey: "store-key-of-" + body.deviceId })) });
    };
    try {
        const sealed = await moqui.crypto.sealLocal("<p>The plan</p>");
        assert.ok(sealed.v === 1 && sealed.iv && sealed.data && !JSON.stringify(sealed).includes("plan"));
        assert.equal(await moqui.crypto.openLocal(sealed), "<p>The plan</p>");
        assert.ok(asked.length && asked.every((to) => /\/ChatKeys\/storeKey$/.test(to)));
        let changed = false;
        try { await moqui.crypto.openLocal(Object.assign({}, sealed, { data: "AAAA" + sealed.data.slice(4) })); } catch (err) { changed = true; }
        assert.ok(changed, "a changed draft does not open");
        localStorage.setItem(pointer, JSON.stringify({ deviceId: "SD2", user_id: "@sealer:example" }));
        let other = false;
        try { await moqui.crypto.openLocal(sealed); } catch (err) { other = true; }
        assert.ok(other, "another device's key does not open it");
    } finally {
        localStorage.removeItem(pointer);
        moqui.webrootVue = was.vue;
        globalThis.fetch = was.fetch;
    }
});

test("a browser with a device listens for its wakes before the store opens, and a to-device wake opens it; with no device, none is made", async () => {
    // a fresh copy of the module, loaded while the page has a user, a notification client and this browser's device pointer
    // (the desktop shell loads the crypto module on demand: a request to verify came while no store was open and was lost)
    const was = { vue: moqui.webrootVue, crypto: moqui.crypto, fetch: globalThis.fetch };
    const pointer = moqui.scopedKey("moqui.crypto.device.waker");
    const heard = {};
    moqui.webrootVue = { userId: "waker", notificationClient: { registerListener: (topic, fn) => { heard[topic] = fn; return () => null; } } };
    localStorage.setItem(pointer, JSON.stringify({ deviceId: "WD1", user_id: "@waker:example" }));
    globalThis.fetch = () => Promise.reject(new Error("no server here"));
    try {
        await new Promise((ok, fail) => {
            const script = document.createElement("script");
            script.src = "/js/WebrootCrypto.js?wake";
            script.onload = ok;
            script.onerror = fail;
            document.head.appendChild(script);
        });
        const fresh = moqui.crypto;
        assert.ok(fresh !== was.crypto);
        assert.deepEqual(Object.keys(heard), ["chatUser:waker"], "it listens before any store opens");
        const wake = heard["chatUser:waker"];
        wake({ message: JSON.stringify({ kind: "devices", action: "added" }) });
        assert.equal(fresh.state.status, "idle", "only a to-device message opens the store");
        localStorage.removeItem(pointer);
        wake({ message: JSON.stringify({ kind: "toDevice" }) });
        assert.equal(fresh.state.status, "idle", "a browser with no device of its own makes none");
        localStorage.setItem(pointer, JSON.stringify({ deviceId: "WD1", user_id: "@waker:example" }));
        wake({ message: JSON.stringify({ kind: "toDevice" }) });
        assert.equal(fresh.state.status, "loading", "a to-device wake opens this browser's device");
        await fresh.ensureDevice().catch(() => null);
    } finally {
        if (moqui.crypto !== was.crypto) await moqui.crypto.close().catch(() => null);
        localStorage.removeItem(pointer);
        moqui.crypto = was.crypto;
        moqui.webrootVue = was.vue;
        globalThis.fetch = was.fetch;
    }
});

test("a held message's send: claimed, sealed and sent with its claim checked; a lost report, a lost draft, a refusal counted, a review, a cancel meanwhile", async () => {
    const was = { request: moqui.request, crypto: moqui.crypto, seal: chat.sealMessage };
    const url = (name) => "/apps/BasicComms/Chat/" + name;
    let answers = {};
    let asked = [];
    moqui.request = (to, options) => {
        const name = to.split("/").pop();
        asked.push({ name, params: (options && options.params) || {} });
        const answer = answers[name];
        return answer && answer.reject ? Promise.reject(answer.reject) : Promise.resolve({ json: answer || {} });
    };
    moqui.crypto = { thisDeviceId: () => "DEV1", openLocal: (sealed) => Promise.resolve(atob(sealed.data)) };
    let sealError = null;
    chat.sealMessage = (roomId, members, html) => (sealError ? Promise.reject(sealError)
        : Promise.resolve({ encryptedJson: JSON.stringify({ sealed: html, to: members }), mentionUserIds: "" }));
    const row = { chatScheduledMessageId: "H1", chatRoomId: "R9", held: true, heldByDeviceId: "DEV1", status: "scheduled", sendDate: 1 };
    const keep = () => chat.keepHeld("H1", { body: "<p>Later</p>", replyToEventSeq: null, threadRootEventSeq: null },
        (text) => Promise.resolve({ v: 1, iv: "x", data: btoa(text) }));
    const names = () => asked.map((call) => call.name);
    try {
        await keep();
        answers = { claimHeld: { claimed: true, clientRef: "sched:H1" }, room: { memberList: [{ userId: "ann" }, { userId: "bob" }] }, sendHeld: { eventSeq: 12 } };
        assert.deepEqual(await chat.sendHeld(row, url, false), { sent: true, sentLate: false });
        assert.deepEqual(names(), ["claimHeld", "room", "sendHeld"]);
        assert.equal(asked[2].params.deviceId, "DEV1");
        assert.deepEqual(JSON.parse(asked[2].params.encryptedJson).to, ["ann", "bob"]);
        assert.equal(chat.hasHeld("H1"), false, "the draft goes once it is sent");
        // the report was lost: the claim finds it sent
        await keep();
        answers = { claimHeld: { sent: true } };
        assert.deepEqual(await chat.sendHeld(row, url, false), { sent: true });
        assert.equal(chat.hasHeld("H1"), false);
        // no draft here: reported lost
        asked = [];
        answers = { completeHeld: {} };
        assert.deepEqual(await chat.sendHeld(row, url, false), { lost: true });
        assert.equal(asked[0].params.draftLost, true);
        // a refusal of the send: one try, reported with its reason; the fifth fails it
        await keep();
        asked = [];
        answers = { claimHeld: { claimed: true, clientRef: "sched:H1" }, room: { memberList: [] },
            sendHeld: { reject: { status: 400, json: { reasonCode: "sendRefused", errors: "No" } } }, reportHeld: { failed: false } };
        assert.deepEqual(await chat.sendHeld(row, url, false), { retry: true });
        assert.equal(asked.find((call) => call.name === "reportHeld").params.reasonCode, "sendRefused");
        answers.reportHeld = { failed: true };
        assert.deepEqual(await chat.sendHeld(row, url, false), { failed: true });
        assert.equal(chat.hasHeld("H1"), true, "the draft stays until the list drops it");
        // a verified person's new device: a review, not a try
        asked = [];
        sealError = { reasonCode: "verifiedUserProblem", problems: [{ userId: "bob" }] };
        answers.reportHeld = {};
        const review = await chat.sendHeld(row, url, false);
        assert.equal(review.review, true);
        assert.equal(review.error.reasonCode, "verifiedUserProblem");
        assert.equal(asked.find((call) => call.name === "reportHeld").params.review, "true");
        sealError = null;
        // cancelled meanwhile: nothing went from here
        answers.sendHeld = { reject: { status: 400, json: { reasonCode: "notClaimed" } } };
        assert.deepEqual(await chat.sendHeld(row, url, false), { waiting: true, reasonCode: "notClaimed" });
        // no answer: rejects, the row and the draft stay
        answers.claimHeld = { reject: { status: 0 } };
        let rejected = false;
        try { await chat.sendHeld(row, url, false); } catch (err) { rejected = true; }
        assert.ok(rejected);
        assert.equal(chat.hasHeld("H1"), true);
        // another device's row: nothing asked
        asked = [];
        assert.deepEqual(await chat.sendHeld(Object.assign({}, row, { heldByDeviceId: "DEV2" }), url, false), { waiting: true });
        assert.equal(asked.length, 0);
    } finally {
        chat.dropHeld("H1");
        moqui.request = was.request;
        moqui.crypto = was.crypto;
        chat.sealMessage = was.seal;
    }
});

// ---- invite links and text members (Comms-Messaging §18.3 phases 17 and 18; js/WebrootChatJoin.js) ----

test("an invite link's expiry and uses read as words, its state follows them, and its URL is on this origin", () => {
    const invites = chat.invites;
    const now = 1000000000;
    assert.equal(invites.expiryText(null, now), "No end");
    assert.equal(invites.expiryText(now - 1, now), "Expired");
    assert.equal(invites.expiryText(now + 10 * 60000, now), "Ends in 10 min");
    assert.equal(invites.expiryText(now + 5 * 3600000, now), "Ends in 5 h");
    assert.equal(invites.expiryText(now + 7 * 86400000, now), "Ends in 7 days");
    assert.equal(invites.usesText(3, null), "3 used");
    assert.equal(invites.usesText(3, 10), "3 of 10 used");
    assert.equal(invites.linkState({ expireDate: now - 1 }, now), "expired");
    assert.equal(invites.linkState({ maxUses: 5, useCount: 5 }, now), "usedUp");
    assert.equal(invites.linkState({ maxUses: 5, useCount: 4, expireDate: null }, now), "ok");
    assert.equal(invites.urlOf("/join/abc", "https://chat.example.com/"), "https://chat.example.com/join/abc");
    assert.deepEqual(invites.EXPIRY_CHOICES.map((choice) => choice.value), [1, 24, 168, 720, 0]);
});

test("the membership lines of a join by link, an add by text and a leave by STOP; others are left to the room", () => {
    const invites = chat.invites;
    assert.equal(invites.membershipLine({ action: "join", via: "link" }, "Ann", "Bo"), "Ann joined by an invite link");
    assert.equal(invites.membershipLine({ action: "add", via: "text" }, "Dee", "Bo"), "Bo added Dee by text");
    assert.equal(invites.membershipLine({ action: "leave", via: "stop" }, "Dee", null), "Dee left by replying STOP");
    assert.equal(invites.membershipLine({ action: "join" }, "Ann", null), null);
    assert.equal(invites.membershipLine(null, "Ann", null), null);
});

test("a room's text members: the composer's cost line, the add dialog's note, the one-room limit and a member's state", () => {
    const texts = chat.texts;
    assert.equal(texts.costLine(0), "");
    assert.equal(texts.costLine(1), "Also sent as a text to 1 number");
    assert.equal(texts.costLine(3), "Also sent as a text to 3 numbers");
    assert.ok(texts.costNote(3).includes("With 3 text members, one message is 3 texts"));
    assert.equal(texts.takenText("Choir"), "This person is already a text member of Choir on this number; another number is needed.");
    assert.ok(texts.takenText("Choir", true).includes("Choir, which is archived"));
    assert.ok(texts.pairWarning().includes("comes to this room instead of that conversation"));
    assert.equal(texts.stateText({}), "");
    assert.equal(texts.stateText({ optedOut: true, lastFailure: "x" }), "Replied STOP: gets no texts");
    assert.equal(texts.stateText({ roomTextsOff: true }), "Texts off: the number no longer carries room texts");
    assert.equal(texts.stateText({ lastFailure: "dailyLimit" }), "The last text was not sent (dailyLimit)");
    assert.equal(texts.stateText({ welcomeReasonCode: "retry" }), "The welcome text was not sent (retry)");
    assert.equal(texts.stateText({ welcomeReasonCode: "uncertain", welcomeDate: 5 }), "");
});

test("a joinRequests push to a room's moderators passes through the store with its count", () => {
    const state = freshState();
    assert.deepEqual(chat.reduce(state, push("chatRoom:R1", { kind: "joinRequests", chatRoomId: "R1", pendingCount: 3 }), "ann", 1),
        { kind: "joinRequests", chatRoomId: "R1", pendingCount: 3 });
});

test("an invite link that came without its address is asked for it, with who the user is, before it is copied", async () => {
    const { address, urlOf } = moqui.qvt.components["m-chat-invites"].methods;
    const dialog = { base: "/chat", urlOf };
    const original = moqui.request;
    const asked = [];
    moqui.request = (url, options) => {
        asked.push([url, options.params.chatInviteLinkId, options.reauth]);
        return Promise.resolve({ json: { url: "https://home.example.com/join/abc" } });
    };
    try {
        assert.ok((await address.call(dialog, { chatInviteLinkId: "L1", path: "/join/xyz" })).endsWith("/join/xyz"));
        assert.deepEqual(asked, []);
        // on the page's own address, as every link of the dialog
        assert.equal(await address.call(dialog, { chatInviteLinkId: "L2", path: null, pathWaits: true }), urlOf({ path: "/join/abc" }));
        assert.deepEqual(asked, [["/chat/inviteQr", "L2", true]]);
    } finally {
        moqui.request = original;
    }
});

test("the join components compile, and WebrootVue.qvt.js registers them", () => {
    for (const name of ["m-chat-invites", "m-chat-join-requests", "m-chat-text-members"]) {
        const comp = moqui.qvt.components[name];
        assert.ok(comp && comp.template, name);
        const errors = [];
        compiler.compile(comp.template, { mode: "function", onError: (err) => errors.push(err.message) });
        assert.deepEqual(errors, [], name);
    }
});

test("an event's times: a wall clock in its zone, the box's start and end, the viewer's zone note, the reminders still ahead, the counts", () => {
    const cal = chat.cal;
    const start = Date.UTC(2030, 10, 23, 21, 0);
    const event = { title: "Picnic", start, end: start + 7200000, timeZone: "America/Denver", allDay: false, going: 2, maybe: 0, no: 1 };
    try {
        moqui.l10n.setTimeZone("America/New_York");
        assert.equal(cal.wallIn("2030-11-23", "14:00", "America/Denver"), start);
        assert.equal(cal.wallIn("2030-07-04", "14:00", "America/Denver"), Date.UTC(2030, 6, 4, 20, 0), "summer time");
        assert.equal(cal.zoneNote(event), "14:00 in America/Denver");
        moqui.l10n.setTimeZone("America/Denver");
        assert.equal(cal.zoneNote(event), "", "the same wall clock: no note");
        assert.deepEqual(cal.boxFields(event), { startDay: "2030-11-23", startTime: "14:00", endDay: "2030-11-23", endTime: "16:00" });
        assert.deepEqual(cal.boxTimes({ timeZone: "America/Denver", allDay: false, startDay: "2030-11-23", startTime: "14:00", endDay: "2030-11-23", endTime: "16:00" }),
            { start, end: start + 7200000 });
        assert.deepEqual(cal.boxTimes({ timeZone: "America/Denver", allDay: true, startDay: "2030-11-24", endDay: "2030-11-24" }),
            { start: Date.UTC(2030, 10, 24, 7), end: Date.UTC(2030, 10, 25, 7) }, "a whole day: midnight to midnight there");
        assert.equal(cal.boxTimes({ timeZone: "America/Denver", allDay: false, startDay: "2030-11-23", startTime: "14:00", endDay: "2030-11-23", endTime: "13:00" }), null);
        assert.deepEqual(cal.remindChoices(event, start - 30 * 60000).map((one) => one.minutes), [0, 15], "only those still ahead");
        assert.deepEqual(cal.remindChoices(event, start - 3 * 86400000).map((one) => one.minutes), [0, 15, 60, 1440]);
        assert.equal(cal.countLine(event), "2 going · 1 can't go");
        assert.equal(cal.countLine({ going: 0, maybe: 0, no: 0 }), "No answers yet");
        assert.equal(cal.canAnswer(event, start), true);
        assert.equal(cal.canAnswer(event, start + 7200000), false, "over");
        assert.equal(cal.canAnswer(Object.assign({}, event, { cancelled: true }), start), false);
        assert.equal(cal.myAnswer(Object.assign({}, event, { mine: { answer: "maybe" } })), "maybe");
        assert.ok(cal.when(event).length > 0);
    } finally {
        moqui.l10n.setTimeZone(null);
    }
});

test("live location (plans/archive/Location-Sharing.md §3.5): a push moves a card's view, ends it or takes a viewer out; the page's sender sends at most one fix an interval, waits on 429, stops on 410, another device, an audience it cannot read again and a lost sign-in (said), notes the chip, and stops once no chat view holds it", async () => {
    const live = chat.live;
    const view = live.view({ state: "live", owner: false, share: { shareId: "S1", thruDate: 5000 }, latest: { latitude: 1, longitude: 2, ageSeconds: 30 } }, 100000);
    assert.equal(view.seenAt, 70000);
    assert.equal(live.ageText(live.ageSeconds(view, 100000)), "just now");
    assert.equal(live.ageText(live.ageSeconds(view, 250000)), "3 min ago");
    assert.equal(live.view({ state: "bogus" }).state, "failed");
    assert.equal(live.apply(view, { shareId: "S2", event: "ended" }, 1), null, "another share's push changes nothing");
    const moved = live.apply(view, { shareId: "S1", event: "position", latitude: 3, longitude: 4, accuracy: 7.4 }, 200000);
    assert.deepEqual(moved.latest, { latitude: 3, longitude: 4, accuracy: 7, observedDate: null });
    assert.equal(moved.seenAt, 200000);
    assert.equal(live.stale(moved, 200000 + 301000), true);
    assert.equal(live.stale(moved, 200000 + 299000), false);
    assert.equal(live.apply(view, { shareId: "S1", event: "position", latitude: 95, longitude: 4 }, 1), null, "a position out of range");
    assert.equal(live.apply(view, { shareId: "S1", event: "changed", thruDate: 9000 }).share.thruDate, 9000);
    assert.equal(live.apply(view, { shareId: "S1", event: "ended" }).state, "ended");
    assert.equal(live.apply(view, { shareId: "S1", event: "revoked" }).state, "notShared", "a viewer taken out");
    assert.equal(live.apply(Object.assign({}, view, { owner: true }), { shareId: "S1", event: "revoked" }), null, "the owner is told of an entry revoked, not the share");
    assert.equal(live.message({ message: JSON.stringify({ shareId: "S1", event: "ended" }) }).event, "ended");
    assert.equal(live.message({ message: { event: "ended" } }), null);

    // the sender, with a stand-in browser location, clock and server
    let clock = 1000;
    const posts = [];
    const replies = [];
    const watch = { fn: null, cleared: 0 };
    const timers = { pump: null, release: null };
    const sender = live.makeSender({
        geolocation: { watchPosition: (fn) => { watch.fn = fn; return 7; }, clearWatch: () => { watch.cleared += 1; }, getCurrentPosition: () => {} },
        now: () => clock,
        post: (url, params) => {
            posts.push({ url, params });
            const reply = replies.shift() || { statusCode: 200 };
            return reply.rejected ? Promise.reject(reply.rejected) : Promise.resolve(reply);
        },
        setInterval: (fn) => { timers.pump = fn; return 1; }, clearInterval: () => { timers.pump = null; },
        setTimeout: (fn) => { timers.release = fn; return 2; }, clearTimeout: () => { timers.release = null; },
        notify: (words) => notes.push(words)
    });
    const notes = [];
    const hooksBefore = new Set(moqui.beforeLogoutHooks || []);
    const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
    const fix = async (at, latitude) => { clock = at; watch.fn({ coords: { latitude, longitude: 2, accuracy: 10 }, timestamp: at }); await settle(); };
    assert.equal(sender.start("S1", { url: "/r", intervalSeconds: 5 }), false, "nothing is sent while no chat view holds the sender");
    const release = sender.hold();
    const told = [];
    sender.on((change) => told.push(change.kind));
    assert.equal(sender.start("S1", { url: "/r", intervalSeconds: 5, thruDate: 999999, fresh: true }), true);
    await fix(1500, 10);
    assert.equal(posts.length, 1);
    assert.equal(posts[0].url, "/r");
    assert.equal(posts[0].params.latitude, "10");
    assert.equal(posts[0].params.observedDate, "1500");
    await fix(3000, 11);
    assert.equal(posts.length, 1, "at most one a share's interval");
    replies.push({ statusCode: 429, retryAfterSeconds: 9 });
    await fix(7000, 12);
    assert.equal(posts.length, 2);
    await fix(8000, 13);
    assert.equal(posts.length, 2, "429 waits retryAfterSeconds");
    replies.push({ statusCode: 410, reasonCode: "SHARE_ENDED" });
    await fix(16500, 14);
    assert.equal(posts.length, 3);
    assert.equal(sender.sending("S1"), false, "410 stops it");
    assert.equal(watch.cleared, 1, "the watch let go");
    assert.ok(told.includes("reported") && told.includes("stopped"));
    // the app bar's chip says "sending here" while it sends, beside what Maps says, and takes only its own words off
    const chip = () => moqui.shellIndicators.state.notes.locationSharing || "";
    moqui.shellIndicators.noteFrom("locationSharing", "maps", "sending from this phone");
    sender.start("S3", { url: "/r", intervalSeconds: 5, thruDate: 999999 });
    assert.equal(chip(), "sending from this phone, sending here");
    // another device sends it now: stopped, and said
    replies.push({ statusCode: 409, reasonCode: "OTHER_DEVICE" });
    await fix(30000, 15);
    assert.equal(sender.sending("S3"), false);
    assert.equal(chip(), "sending from this phone");
    moqui.shellIndicators.noteFrom("locationSharing", "maps", null);
    assert.equal(chip(), "");
    assert.ok(notes.pop().includes("Another device"), "said");
    // the audience changed: its version read again and sending goes on with it; a reread that finds no change stops it, said
    sender.start("S4", { url: "/r", intervalSeconds: 5, thruDate: 999999, audienceVersion: 1, reread: () => Promise.resolve(2) });
    replies.push({ statusCode: 409, reasonCode: "AUDIENCE_CHANGED" });
    await fix(40000, 16);
    await settle();
    assert.equal(sender.sending("S4"), true);
    await fix(41000, 17);
    assert.equal(posts[posts.length - 1].params.audienceVersion, "2", "sent with the version read again");
    sender.stop("S4");
    sender.start("S5", { url: "/r", intervalSeconds: 5, thruDate: 999999, audienceVersion: 1 });
    replies.push({ statusCode: 409, reasonCode: "AUDIENCE_CHANGED" });
    await fix(50000, 18);
    assert.equal(sender.sending("S5"), false);
    assert.ok(notes.pop().includes("Who sees your live location changed"));
    // a sign-in lost (401 or 403 from the transition): every share stops, and the page says so; no more posts
    sender.start("S6", { url: "/r", intervalSeconds: 5, thruDate: 999999 });
    sender.start("S7", { url: "/r", intervalSeconds: 5, thruDate: 999999 });
    replies.push({ rejected: { status: 401 } }, { rejected: { status: 403 } });
    await fix(60000, 19);
    assert.equal(sender.sending("S6") || sender.sending("S7"), false);
    assert.ok(sender.error.includes("sign in again"));
    assert.ok(notes.pop().includes("sign in again"));
    const count = posts.length;
    await fix(70000, 20);
    assert.equal(posts.length, count, "nothing posted after a lost sign-in");
    // a 403 alone (the sign-in refused) stops it as a lost sign-in does
    sender.start("S9", { url: "/r", intervalSeconds: 5, thruDate: 999999 });
    replies.push({ rejected: { status: 403 } });
    await fix(72000, 23);
    assert.equal(sender.sending("S9"), false, "403 stops it");
    assert.ok(notes.pop().includes("sign in again"));
    // a sign-out (the shell's beforeLogoutHooks, which the sender added at its first start) stops what it sends
    const hook = Array.from(moqui.beforeLogoutHooks).find((one) => !hooksBefore.has(one));
    assert.equal(typeof hook, "function", "a before-logout hook added");
    sender.start("S10", { url: "/r", intervalSeconds: 5, thruDate: 999999 });
    hook();
    assert.equal(sender.sending("S10"), false, "a sign-out stops it");
    const counted = posts.length;
    await fix(74000, 24);
    assert.equal(posts.length, counted);
    // a network failure is tried again at the next interval
    sender.start("S8", { url: "/r", intervalSeconds: 5, thruDate: 999999 });
    replies.push({ rejected: { status: 0 } });
    await fix(80000, 21);
    assert.equal(sender.sending("S8"), true);
    await fix(85500, 22);
    assert.equal(posts.length, counted + 2, "tried again");
    sender.stop("S8");
    // the last chat view let go: after a moment (not a room changed for another) the page sends nothing more
    sender.start("S2", { url: "/r", intervalSeconds: 5, thruDate: 999999 });
    release();
    assert.equal(sender.sending("S2"), true);
    timers.release();
    assert.equal(sender.sending("S2"), false);
    assert.deepEqual(sender.list(), []);
});

test("a place typed or pasted: coordinates, degrees, a geo: URI, three maps links, an address; its words as the server's, its links, out of range refused", () => {
    const place = chat.place;
    assert.deepEqual(place.parse("40.7452, -111.875"), { latitude: 40.7452, longitude: -111.875 });
    assert.deepEqual(place.parse("40°44'42.8\"N 111°52'30.0\"W"), { latitude: 40.745222, longitude: -111.875 });
    assert.deepEqual(place.parse("geo:45.5,-122.6?q=45.5,-122.6(The shop)"), { latitude: 45.5, longitude: -122.6 });
    assert.deepEqual(place.parse("geo:0,0?q=1+Main+St"), { address: "1 Main St" });
    assert.deepEqual(place.parse("https://www.openstreetmap.org/?mlat=45.5&mlon=-122.6#map=17/45.5/-122.6"), { latitude: 45.5, longitude: -122.6 });
    assert.deepEqual(place.parse("https://www.google.com/maps/place/Cafe/@45.5231,-122.6765,17z"), { latitude: 45.5231, longitude: -122.6765 });
    assert.deepEqual(place.parse("https://maps.apple.com/?ll=45.5,-122.6&q=Cafe"), { latitude: 45.5, longitude: -122.6 });
    assert.equal(place.parse("https://example.com/somewhere"), null, "a link with no coordinates is no place");
    assert.deepEqual(place.parse("  600 E 900 S,  Salt Lake City "), { address: "600 E 900 S, Salt Lake City" });
    assert.equal(place.parse("91, 10"), null, "coordinates out of range: no place");
    assert.equal(place.parse(""), null);
    // the words the server makes for the same place (ChatLocation.js fallbackText, the ChatLocation spec)
    assert.equal(place.fallback({ latitude: 40.74521, longitude: -111.875, label: "Liberty Park", address: "600 E 900 S, Salt Lake City" }),
        "Location: Liberty Park, 600 E 900 S, Salt Lake City\nhttps://www.openstreetmap.org/?mlat=40.745210&mlon=-111.875000#map=17/40.745210/-111.875000");
    assert.equal(place.fallback({ address: "10 Downing St, London" }),
        "Location: 10 Downing St, London\nhttps://www.openstreetmap.org/search?query=10%20Downing%20St%2C%20London");
    assert.equal(place.geoUri({ latitude: 45.5, longitude: -122.6, label: "Joe's & Co" }), "geo:45.500000,-122.600000?q=45.500000,-122.600000(Joe's%20%26%20Co)");
    assert.equal(place.geoUri({ address: "1 Main St" }), "geo:0,0?q=1%20Main%20St");
    assert.equal(place.coordinatesText({ latitude: 45.5, longitude: -122.6, accuracy: 12.4 }), "45.5, -122.6 ± 12 m");
    assert.equal(place.clean({ latitude: 200, longitude: 0 }), null, "a decrypted place out of range is dropped");
    assert.deepEqual(place.clean({ latitude: "1.5", longitude: 2, source: "x" }), { latitude: 1.5, longitude: 2, source: "typed" });
});

test("stickers found by emoji or words across packs, and the ones sent last kept newest first", () => {
    const packs = [{ chatStickerPackId: "P1", stickers: [{ chatStickerId: "S1", emoji: "👍", altText: "thumbs up" }, { chatStickerId: "S2", emoji: "🎉", altText: "party" }] },
        { chatStickerPackId: "P2", stickers: [{ chatStickerId: "S3", emoji: "👍", altText: "Okay" }] }];
    assert.deepEqual(chat.stickers.search(packs, "👍").map((one) => one.chatStickerId), ["S1", "S3"]);
    assert.deepEqual(chat.stickers.search(packs, "PARTY").map((one) => one.chatStickerId), ["S2"]);
    assert.equal(chat.stickers.search(packs, "").length, 3);
    chat.stickers.remember("ann", "S2");
    chat.stickers.remember("ann", "S1");
    assert.deepEqual(chat.stickers.remember("ann", "S2"), ["S2", "S1"]);
    assert.deepEqual(chat.stickers.recent("ann").slice(0, 2), ["S2", "S1"]);
    assert.equal(chat.stickers.clean({ chatStickerId: "S1", width: 9000, emoji: "👍" }).width, 512);
});

test("screen security: the whole app, an encrypted room by the setting, any room by the member's own switch; a code's line", () => {
    const screen = chat.screen;
    assert.equal(screen.wanted("app", { encrypted: false }, null), true);
    assert.equal(screen.wanted("encrypted", { encrypted: true }, null), true);
    assert.equal(screen.wanted("encrypted", { encrypted: false }, null), false);
    assert.equal(screen.wanted("off", { encrypted: true }, null), false);
    assert.equal(screen.wanted("off", { encrypted: true }, { screenSecure: "Y" }), true);
    assert.equal(chat.otp.line({ otp: { code: "482913" } }), "Code 482913");
    assert.equal(chat.otp.line({}), "");
});

test("a photo goes smaller: 2048 px as a JPEG from 4000 x 3000, stepped under a limit; a small PNG, a GIF and a video as they are", async () => {
    const photos = chat.photos;
    const canvas = document.createElement("canvas");
    canvas.width = 4000;
    canvas.height = 3000;
    const context = canvas.getContext("2d");
    // noise, so the JPEG has something to make smaller
    const image = context.createImageData(4000, 3000);
    for (let i = 0; i < image.data.length; i += 4) {
        image.data[i] = (i * 7919) % 256; image.data[i + 1] = (i * 104729) % 256; image.data[i + 2] = (i * 31) % 256; image.data[i + 3] = 255;
    }
    context.putImageData(image, 0, 0);
    const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.95));
    const photo = new File([blob], "IMG_0001.JPG", { type: "image/jpeg" });
    const small = await photos.compress(photo, {});
    assert.equal(small.type, "image/jpeg");
    assert.equal(small.name, "IMG_0001.jpg");
    assert.ok(small.size < photo.size, small.size + " < " + photo.size);
    const bitmap = await createImageBitmap(small);
    assert.equal(Math.max(bitmap.width, bitmap.height), 2048);
    const limit = Math.floor(small.size / 2);
    const fitted = await photos.compress(photo, { maxBytes: limit });
    assert.ok(fitted.size <= limit || fitted.size < small.size, fitted.size + " under " + limit);
    // a small JPEG drawn again comes out no smaller, and is still the one sent: its metadata goes
    const tiny = document.createElement("canvas");
    tiny.width = 40; tiny.height = 30;
    const jpeg = new File([await new Promise((resolve) => tiny.toBlob(resolve, "image/jpeg", 0.3))], "small.jpg", { type: "image/jpeg" });
    const redrawn = await photos.compress(jpeg, {});
    assert.notEqual(redrawn, jpeg, "drawn again, though no smaller");
    assert.equal(redrawn.type, "image/jpeg");
    // a small PNG with a text chunk (a GPS note) stays a PNG, drawn again without the chunk
    const bytes = new Uint8Array(await (await new Promise((resolve) => tiny.toBlob(resolve, "image/png"))).arrayBuffer());
    const crcTable = Array.from({ length: 256 }, (n, c) => { c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
    const crc = (data) => { let c = 0xffffffff; for (const b of data) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
    const text = new TextEncoder().encode("tEXtGPS\u000040.7452,-111.875");
    const chunk = new Uint8Array(12 + text.length - 4);
    new DataView(chunk.buffer).setUint32(0, text.length - 4);
    chunk.set(text, 4);
    new DataView(chunk.buffer).setUint32(4 + text.length, crc(text));
    const iend = bytes.length - 12;
    const tagged = new Uint8Array(bytes.length + chunk.length);
    tagged.set(bytes.subarray(0, iend), 0);
    tagged.set(chunk, iend);
    tagged.set(bytes.subarray(iend), iend + chunk.length);
    const png = new File([tagged], "shot.png", { type: "image/png" });
    const has = (array, word) => new TextDecoder("latin1").decode(array).includes(word);
    assert.ok(has(tagged, "tEXtGPS"), "the test's PNG has its chunk");
    const stripped = await photos.compress(png, {});
    assert.equal(stripped.type, "image/png");
    assert.ok(!has(new Uint8Array(await stripped.arrayBuffer()), "GPS"), "the chunk is gone");
    assert.equal(photos.budget(1048576, 4), 262144);
    assert.equal(photos.budget(0, 4), 0);
    assert.equal(photos.compressible(new File(["x"], "a.gif", { type: "image/gif" })), false);
    assert.equal(photos.compressible(new File(["x"], "a.mp4", { type: "video/mp4" })), false);
    // a file the browser cannot read goes as it is
    const broken = new File(["not a picture"], "x.jpg", { type: "image/jpeg" });
    assert.equal(await photos.compress(broken, {}), broken);
    assert.deepEqual(photos.steps(0).length, 1);
});

test("the whole app's screen security applies at once both ways, as this account's own reason", async () => {
    const calls = [];
    const was = { desktop: globalThis.moquiDesktop, scope: moqui.storageScope };
    globalThis.moquiDesktop = { secureScreen: (reason, on) => { calls.push([reason, on]); return Promise.resolve(on); } };
    moqui.storageScope = "acct-1";
    try {
        moqui.applyPreference("CHAT_SCREEN_SECURITY", "app");
        moqui.applyPreference("CHAT_SCREEN_SECURITY", "encrypted");
        moqui.applyPreference("CHAT_SCREEN_SECURITY", "");
        await Promise.resolve();
        assert.deepEqual(calls, [["app:acct-1", true], ["app:acct-1", false], ["app:acct-1", false]]);
    } finally {
        globalThis.moquiDesktop = was.desktop;
        moqui.storageScope = was.scope;
    }
});

test("the phone's SIM texts (plans/archive/Comms-Messaging2.md §2): their label and network, a synced room's waiting line and texts, and the threads listed only from a phone that has them, but for those a synced room shows", async () => {
    const sim = chat.sim;
    // the label: SMS and MMS through the carrier, never end to end; a thread on the phone stays there
    const synced = chat.e2eeLabel({ roomTypeEnumId: "CrtExternal", bridges: [{ network: "sim", networkName: "SIM texts", encryption: "NoneByNetwork", outbound: true }] });
    assert.equal(synced.state, "sim");
    assert.equal(synced.lock, false);
    assert.ok(/not end-to-end encrypted/i.test(synced.banner) && synced.banner.includes("SMS and MMS") && synced.banner.includes("keeps a copy"));
    assert.equal(synced.hint, "Text from your phone's SIM");
    assert.ok(chat.e2eeLabel({ roomTypeEnumId: "CrtExternal", simThreadId: "7" }).banner.includes("stay on this phone"));
    assert.equal(chat.wayLabel({ kind: "room", network: "sim" }).state, "sim");
    assert.equal(chat.networkName("sim"), "SIM");
    assert.equal(chat.NETWORK_ICONS.sim, "sym_o_sim_card");
    assert.equal(chat.roomIcon({ roomTypeEnumId: "CrtExternal", bridgeNetworks: [{ network: "sim" }] }), "sym_o_sim_card");
    assert.equal(chat.roomIcon({ roomTypeEnumId: "CrtExternal", bridgeNetworks: [{ network: "sms" }] }), "sym_o_sms");
    // a synced room's line: nothing while connected; waiting with when its phone was last seen; signed out
    const seen = new Date(2026, 11, 2, 10, 42).getTime();
    assert.equal(sim.line([{ network: "sim", connected: true, statusId: "CbsConnected" }]), null);
    const waiting = sim.line([{ network: "sim", connected: false, statusId: "CbsNotConnected", phone: { lastSeenDate: seen, signedOut: false } }]);
    assert.equal(waiting.text, "Waiting for your phone");
    assert.ok(waiting.full.startsWith("Waiting for your phone · last seen ") && waiting.full.includes(chat.timeText(seen)));
    const out = sim.line([{ network: "sim", connected: false, statusId: "CbsNotConnected", phone: { lastSeenDate: null, signedOut: true } }]);
    assert.equal(out.full, "Your phone is signed out of this account");
    assert.equal(sim.line([{ network: "sim", connected: false, statusId: "CbsDisabled" }]), null, "a sync turned off waits for nothing");
    // a phone with no push service checks every 15 minutes: said while connected, and after the wait
    const unpushed = sim.line([{ network: "sim", connected: true, statusId: "CbsConnected", phone: { lastSeenDate: seen, pushService: false } }]);
    assert.deepEqual([unpushed.full, unpushed.waiting], ["Your phone checks every 15 minutes", false]);
    const slow = sim.line([{ network: "sim", connected: false, statusId: "CbsNotConnected", phone: { lastSeenDate: null, signedOut: false, pushService: false } }]);
    assert.deepEqual([slow.full, slow.waiting], ["Waiting for your phone · Your phone checks every 15 minutes", true]);
    assert.equal(waiting.waiting, true);
    // its texts: waiting, signed out, not sent in time, not sent; another network's say nothing here
    const to = (fields) => Object.assign({ adapterName: "sim", networkName: "SIM texts" }, fields);
    assert.equal(sim.deliveryText(to({ state: "pending" }), false), "Waiting for your phone");
    assert.equal(sim.deliveryText(to({ state: "pending" }), true), "Your phone is signed out of this account");
    assert.equal(sim.deliveryText(to({ state: "failed", reasonCode: "phoneUnreachable" })), "Your phone did not send it");
    assert.equal(sim.deliveryText(to({ state: "failed", reasonCode: "simFailed" })), "Your phone could not send it");
    assert.equal(sim.deliveryText(to({ state: "accepted" })), null);
    assert.equal(sim.deliveryText({ adapterName: "sms", state: "pending" }), null);
    // the threads: none without the host, none from a build without SIM texts or a phone that is not the texting app
    const host = window.moquiDesktop;
    const threads = [
        { threadId: "11", key: "+15553331001", numbers: ["+15553331001"], snippet: "See you", date: 3000, unreadCount: 2, subId: 1 },
        { threadId: "12", key: "x:amazon", numbers: ["x:amazon"], snippet: "Your order", date: 2000 },
        { threadId: "13", key: "g:0123456789abcdef0123456789abcdef", numbers: ["+15553331003", "+15553331002"], snippet: "Hi all", date: 1000, outgoing: true },
        { threadId: "14", key: "+15553331004", numbers: ["+15553331004"], snippet: "Synced", date: 4000 }
    ];
    const asked = [];
    try {
        window.moquiDesktop = undefined;
        assert.deepEqual(await sim.loadRooms([], "ann"), []);
        window.moquiDesktop = { sim: { state: () => Promise.resolve({ unavailable: true }), threads: () => Promise.resolve({ unavailable: true }) } };
        assert.deepEqual(await sim.loadRooms([], "ann"), []);
        // the app's stubs: the state built and held, the threads not yet
        window.moquiDesktop = { sim: { state: () => Promise.resolve({ sms: { built: true, held: true } }), threads: () => Promise.resolve({ unavailable: true }) } };
        assert.deepEqual(await sim.loadRooms([], "ann"), []);
        window.moquiDesktop = { sim: { state: () => Promise.resolve({ sms: { built: true, held: false } }), threads: () => Promise.resolve({ threads }) } };
        assert.deepEqual(await sim.loadRooms([], "ann"), [], "not the default texting app");
        window.moquiDesktop = { sim: {
            state: () => Promise.resolve({ sms: { built: true, held: true, syncAccount: null, lost: false }, dialer: { built: true, held: false } }),
            threads: (args) => { asked.push(["threads", args]); return Promise.resolve({ threads }); },
            send: (args) => { asked.push(["send", args]); return Promise.resolve({ id: "s:99:5000" }); }
        } };
        // a synced room of thread 14's number (a CrtExternal room whose bridge is the SIM) leaves that thread out
        const server = [{ chatRoomId: "S1", roomTypeEnumId: "CrtExternal", roomName: "+15553331004", bridgeNetworks: [{ network: "sim" }] },
            { chatRoomId: "S2", roomTypeEnumId: "CrtExternal", roomName: "+15553331001", bridgeNetworks: [{ network: "sms" }] }];
        const rows = await sim.loadRooms(server, "ann");
        assert.deepEqual(rows.map((room) => room.chatRoomId), ["sim:11", "sim:12", "sim:13"], "by their last message; an SMS room of the same number stays a row of its own");
        assert.deepEqual(rows.map((room) => room.roomName), ["+15553331001", "amazon", "+15553331002, +15553331003"], "named as a synced room would be");
        assert.equal(rows[0].unreadCount, 2);
        assert.equal(rows[0].roomTypeEnumId, "CrtExternal");
        assert.ok(sim.isRoomId(rows[0].chatRoomId) && sim.isSimRoom(rows[0]) && !sim.isRoomId("R1"));
        assert.equal(chat.e2eeLabel(rows[0]).state, "sim");
        assert.equal(rows[2].lastMessage.senderUserId, "ann", "my own last text");
        assert.equal(chat.roomSnippet(rows[2], "ann"), "You: Hi all");
        assert.equal(sim.thread({ key: "+15553331001" }), null, "a thread with no id is none");
        // a text goes on the thread's SIM, to its numbers
        assert.deepEqual(await sim.send(rows[0], "  On my way "), { sent: true, id: "s:99:5000", threadId: null });
        assert.deepEqual(asked.find((call) => call[0] === "send")[1], { threadId: "11", numbers: ["+15553331001"], text: "On my way", subId: 1 });
        assert.deepEqual(await sim.send(rows[0], " "), { reasonCode: "empty" });
        // pictures kept in the app's store go with it, as an MMS, on the SIM the composer picked
        const files = [{ file: "f-1", name: "dog.jpg", contentType: "image/jpeg" }];
        assert.deepEqual(await sim.send(rows[0], "", { files, subId: 2 }), { sent: true, id: "s:99:5000", threadId: null });
        assert.deepEqual(asked.filter((call) => call[0] === "send")[1][1], { threadId: "11", numbers: ["+15553331001"], text: "", subId: 2, files });
        // a picture shared into a compose: its preview from the app, a thumbnail only as data
        window.moquiDesktop.sim.thread = (args) => Promise.resolve(args.shared ? { shared: [
            { id: "0123456789abcdef0123456789abcdef", name: "cat.jpg", contentType: "image/jpeg", thumb: "data:image/jpeg;base64,AAAA" },
            { id: "fedcba9876543210fedcba9876543210", name: "a.mp4", contentType: "video/mp4", thumb: "https://example.com/x.jpg" }] } : {});
        assert.deepEqual((await sim.sharedPreviews(["0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210", "../x"])).map((one) => [one.name, one.thumb]),
            [["cat.jpg", "data:image/jpeg;base64,AAAA"], ["a.mp4", null]]);
        assert.deepEqual(await sim.sharedPreviews(["../x"]), []);
        // a blocked number's thread: a row of Spam & blocked, not the rail
        const split = sim.splitRooms(sim.threadRooms([{ threadId: "15", key: "+15553331005", numbers: ["+15553331005"], date: 500, blocked: true }].concat(threads), [], "ann"));
        assert.deepEqual(split.spamRooms.map((room) => [room.chatRoomId, room.filtered]), [["sim:15", "blocked"]]);
        assert.ok(!split.rooms.some((room) => room.chatRoomId === "sim:15") && split.rooms.length === 4);
        // a person's card on the phone: their thread from this phone's SIM, or a new one; none with a synced SIM room
        const person = { ways: [{ kind: "room", network: "sms", chatRoomId: "S2", number: "+15553331001" }] };
        const ways = chat.waysOf(person, "S2", null);
        const simWay = ways.find((way) => way.kind === "sim");
        assert.deepEqual([simWay.network, simWay.number, simWay.simThreadId, simWay.usable], ["sim", "+15553331001", "11", true]);
        assert.ok(simWay.detail.includes("Text from this phone's SIM"));
        assert.deepEqual(await chat.openWay(simWay, () => Promise.reject(new Error("no post"))), { simTo: "+15553331001", encrypted: false });
        assert.equal(chat.waysOf({ ways: [{ kind: "text", network: "sms", number: "+15553331009" }] }, null, null).find((way) => way.kind === "sim").simThreadId, null);
        assert.ok(!chat.waysOf({ ways: person.ways.concat([{ kind: "room", network: "sim", chatRoomId: "S1", number: "+15553331001" }]) }, null, null).some((way) => way.kind === "sim"));
        // a message names its SIM; a picture message not fetched says so
        assert.equal(sim.message({ id: "m:3", subId: 2, status: "downloadFailed" }).subId, 2);
        assert.equal(sim.statusText({ status: "downloadFailed" }), "Did not download");
        assert.equal(sim.statusText({ status: "notDownloaded" }), "Not downloaded");
        // a message: a picture only as data, never an address
        const message = sim.message({ id: 5, date: 10, text: "Look", outgoing: false, files: [{ contentType: "image/jpeg", dataUrl: "data:image/jpeg;base64,AAAA" },
            { contentType: "image/png", dataUrl: "https://example.com/x.png" }] });
        assert.deepEqual(message.files.map((file) => file.dataUrl), ["data:image/jpeg;base64,AAAA", null]);
        assert.equal(message.status, "received");
        // a compose from the phone (Chat?simTo=): the synced room of its number, the thread on the phone of a group's, else a new thread
        const all = server.concat(rows);
        assert.equal(sim.roomFor(all, ["+15553331004"]).chatRoomId, "S1");
        assert.equal(sim.roomFor(all, [" +15553331003", "+15553331002"]).chatRoomId, "sim:13");
        assert.equal(sim.roomFor(all, ["+15553331009"]), null);
        const fresh = sim.newRoom(["+15553331009"]);
        assert.deepEqual([fresh.chatRoomId, fresh.simThreadId, fresh.simNew, fresh.simNumbers], ["sim:new", null, true, ["+15553331009"]]);
        assert.ok(chat.e2eeLabel(fresh).banner.includes("stay on this phone"));
        // the app's words: a thread's change reads the threads again; a word nothing knows is left
        const heard = [];
        const off = chat.on("simChanged", (json) => heard.push(json));
        const call = [];
        const stop = moqui.sim.on("simCall", (json) => call.push(json));
        moqui.sim.told("thread", { threadId: "11" });
        moqui.sim.told("threads", {});
        moqui.sim.told("simCall", { state: "active" });
        moqui.sim.told("other", {});
        off();
        stop();
        assert.deepEqual(heard, [{ threadId: "11" }, {}]);
        assert.deepEqual(call, [{ state: "active" }]);
    } finally {
        window.moquiDesktop = host;
        sim.shownThreads = null;
    }
    // off the phone (no threads shown): a person's card has no SIM way
    assert.ok(!chat.waysOf({ ways: [{ kind: "text", network: "sms", number: "+15553331009" }] }, null, null).some((way) => way.kind === "sim"));
});

test("a voice note's WebM gets its duration in the Segment Info, added or written over, its sizes made larger", () => {
    const header = [0x1a, 0x45, 0xdf, 0xa3, 0x84, 0x42, 0x86, 0x81, 0x01];
    const info = (extra) => {
        // TimecodeScale 1 ms, MuxingApp "Ch", and what the test adds
        const data = [0x2a, 0xd7, 0xb1, 0x83, 0x0f, 0x42, 0x40, 0x4d, 0x80, 0x82, 0x43, 0x68].concat(extra || []);
        return [0x15, 0x49, 0xa9, 0x66, 0x80 | data.length].concat(data);
    };
    const cluster = [0x1f, 0x43, 0xb6, 0x75, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xe7, 0x81, 0x00];
    const unknownSegment = [0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
    const durationOf = (bytes, at) => new DataView(bytes.buffer, bytes.byteOffset + at, 8).getFloat64(0);

    // MediaRecorder's: a Segment of unknown size, an Info with no Duration
    const recorded = new Uint8Array(header.concat(unknownSegment, info(), cluster));
    const fixed = chat.webmWithDuration(recorded, 2500);
    assert.equal(fixed.length, recorded.length + 11);
    const infoAt = header.length + unknownSegment.length;
    assert.equal(fixed[infoAt + 4], 0x80 | (12 + 11), "the Info's size has the Duration");
    const durationAt = infoAt + 5 + 12;
    assert.deepEqual(Array.from(fixed.subarray(durationAt, durationAt + 3)), [0x44, 0x89, 0x88]);
    assert.equal(durationOf(fixed, durationAt + 3), 2500);
    assert.deepEqual(Array.from(fixed.subarray(durationAt + 11)), cluster, "the clusters as they were");

    // a Segment of known size grows with it
    const knownData = info().concat([0xec, 0x81, 0x00]);
    const known = new Uint8Array(header.concat([0x18, 0x53, 0x80, 0x67, 0x40, knownData.length], knownData));
    const grown = chat.webmWithDuration(known, 1000);
    assert.equal(grown[header.length + 5], knownData.length + 11);
    assert.equal(durationOf(grown, header.length + 6 + 5 + 12 + 3), 1000);

    // a Duration already there is written over in place
    const had = new Uint8Array(header.concat(unknownSegment, info([0x44, 0x89, 0x88, 0, 0, 0, 0, 0, 0, 0, 0]), cluster));
    const over = chat.webmWithDuration(had, 750);
    assert.equal(over.length, had.length);
    assert.equal(durationOf(over, infoAt + 5 + 12 + 3), 750);

    // not a WebM: as it was
    const ogg = new Uint8Array([0x4f, 0x67, 0x67, 0x53, 0, 2]);
    assert.equal(chat.webmWithDuration(ogg, 1000), ogg);
});

test("the plain text of a message's HTML loads and runs nothing of it (SEC-CLI-201)", async () => {
    window.plainTextRan = 0;
    const text = chat.plainText('<p>Hello <b>Ann</b></p><p>two<br>three</p><img src="data:image/png;base64,no" onerror="window.plainTextRan++">');
    assert.equal(text, "Hello Ann\ntwo\nthree");
    // an image of a div made in the page would have loaded, and failed, by now
    await new Promise((resolve) => setTimeout(resolve, 100));
    assert.equal(window.plainTextRan, 0);
    delete window.plainTextRan;
});
