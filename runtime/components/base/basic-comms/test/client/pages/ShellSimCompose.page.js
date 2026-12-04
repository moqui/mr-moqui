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

// ---- the server, as the host passes it on: no rooms of its own ----
const answers = {
    "/qapps/clientConfig": () => ({ userId: "ann", username: "ann", userFullName: "Ann", locale: "en", server: { name: "Test Server", clientApi: 4 },
        calls: { appRoot: "/qapps/BasicComms" }, notificationEndpoint: "/notws" }),
    "/shellData": () => ({ apps: [], counts: {} }),
    "/apps/l10nCatalog": () => ({}),
    "/apps/BasicComms/Chat/chatData": () => ({ me: { userId: "ann" }, prefs: {}, roomList: [] })
};
const plainHeaders = { get: () => null };
moqui.request = (url) => {
    const answer = answers[String(url).split("?")[0]];
    moqui.noteAnswer(200, plainHeaders);
    return Promise.resolve({ ok: true, status: 200, headers: plainHeaders, json: answer ? answer() : {}, text: "" });
};
moqui.crypto.ensureDevice = () => Promise.reject({ reasonCode: "standIn", errors: "No crypto device in this test" });

// ---- the host: the phone APK, the default texting app, with one SIM thread ----
const sent = Date.now() - 60000;
const sim = {
    state: () => Promise.resolve({ sms: { built: true, held: true, lost: false, syncAccount: null }, dialer: { built: true, held: true, missing: [] } }),
    threads: () => Promise.resolve({ threads: [{ threadId: 1, key: "+16505551212", numbers: ["+16505551212"], snippet: "Hello from the network", date: sent,
        unreadCount: 0, subId: 1, outgoing: false }] }),
    thread: (args) => Promise.resolve(String(args.threadId) === "1"
        ? { messages: [{ id: "s:1", date: sent, text: "Hello from the network", outgoing: false, status: "received", sender: "+16505551212", files: [] }], more: false }
        : { messages: [], more: false }),
    read: () => Promise.resolve({ read: true }),
    send: () => Promise.resolve({ reasonCode: "standIn" }),
    remove: () => Promise.resolve({ deleted: true }),
    lines: () => Promise.resolve({ lines: [] }),
    callLog: () => Promise.resolve({ calls: [] })
};
const shellState = window.Vue.reactive({ accounts: [{ id: "a1", username: "ann", server: "https://s.example.com", deviceMode: "personal" }], current: "a1",
    signedIn: true, keyStore: "os", clientApi: 4, deviceMode: "choose", loadToken: null });
const none = () => Promise.resolve([]);
window.moquiDesktop = {
    state: () => Promise.resolve(shellState),
    takeOpen: () => Promise.resolve(null),
    clearScopes: () => Promise.resolve(),
    socket: () => ({ readyState: 0, send() {}, close() {} }),
    outbox: { add: () => Promise.resolve({}), list: none, kinds: () => Promise.resolve({ clientApi: 3, kinds: [], internalSend: false }),
        retry: () => Promise.resolve(true), discard: () => Promise.resolve(true), on: () => () => {}, unsent: () => Promise.resolve({ operations: [], drafts: [] }) },
    drafts: { get: () => Promise.resolve(null), list: none, put: () => Promise.resolve(), remove: () => Promise.resolve(true), saveFile: () => Promise.resolve(null) },
    signOut: () => Promise.resolve(),
    openRemote: () => Promise.resolve(),
    setCounts() {}, setPresence() {}, storageScope: "a1",
    sim: Object.freeze(sim)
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
const composer = () => document.querySelector(".q-page-container textarea");
const compose = async (number, body) => {
    root.setUrl("/qapps/BasicComms/Chat?" + moqui.objToSearch({ simTo: number, simText: body }));
    return until(() => composer() && composer().value === body && composer(), "the composer with " + JSON.stringify(body)
        + " (it has " + JSON.stringify(composer() ? composer().value : null) + ")");
};

test("a compose to a thread's number opens that thread, with its messages and the compose's text", async () => {
    await mount();
    await compose("+16505551212", "From a smsto link");
    await until(() => text().includes("Hello from the network"), "the thread's message");
    assert.ok(!text().includes("No messages yet"), "the thread, not a new one");
});

test("two composes in a row to numbers with no thread: each puts its own text in the new thread's composer", async () => {
    await mount();
    await compose("+16505559001", "The first link's text");
    await until(() => text().includes("No messages yet"), "a new thread");
    await compose("+16505559002", "The second link's text");
    assert.ok(text().includes("6505559002"), "the new thread is to the second number");
});
})();
