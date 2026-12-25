/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
"use strict";
(function () {
const until = async (check, what, ms) => {
    const end = Date.now() + (ms || 8000);
    await Vue.nextTick();
    for (;;) {
        const value = check();
        if (value) return value;
        if (Date.now() > end) throw new Error("waited for " + what);
        await new Promise((resolve) => setTimeout(resolve, 20));
    }
};

// ---- the server, as the host passes it on: down answers each settings request with that status ----
const server = { down: 0, asks: 0 };
const config = () => ({ userId: "ann", username: "ann", userFullName: "Ann", locale: "en", server: { name: "Test Server", clientApi: 4 },
    calls: { appRoot: "/qapps/BasicComms" }, notificationEndpoint: "/notws" });
const answers = {
    "/qapps/clientConfig": () => { server.asks++; return config(); },
    "/shellData": () => ({ apps: [{ name: "Kept", path: "/apps/kept", label: "Kept app" }], counts: {} }),
    "/apps/l10nCatalog": () => ({})
};
const plainHeaders = { get: () => null };
// the shell's first retry after 20 ms (1 s in the app), then 40, 80, ...
window.moquiShellRetryMs = 20;
moqui.request = (url) => {
    const path = String(url).split("?")[0];
    if (server.down && (path === "/qapps/clientConfig" || path === "/shellData")) {
        if (path === "/qapps/clientConfig") server.asks++;
        return Promise.reject({ status: server.down, text: "" });
    }
    const answer = answers[path];
    moqui.noteAnswer(200, plainHeaders);
    return Promise.resolve({ ok: true, status: 200, headers: plainHeaders, json: answer ? answer() : {}, text: "" });
};
moqui.crypto.ensureDevice = () => Promise.reject({ reasonCode: "standIn", errors: "No crypto device in this test" });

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
    setCounts() {}, setPresence() {}, storageScope: "a1"
};

// Each start loads the shell again (a new page of the app), on a new #shell.
let loads = 0;
const start = async () => {
    const old = document.getElementById("shell");
    if (old) old.remove();
    moqui.webrootVue = null;
    const shell = document.createElement("div");
    shell.id = "shell";
    document.body.appendChild(shell);
    await moqui.loadScript("/files/crates/moqui-desktop/shell/js/shell.js?load=" + (++loads));
};
const signInShown = () => !!document.querySelector("#shell .m-shell-sign-in");
const connectingShown = () => !!document.querySelector("#shell .m-shell-connecting");
const rootShown = () => moqui.webrootVue && document.getElementById("shell").contains(moqui.webrootVue.$el) && moqui.webrootVue;
const keptKey = "a1:moqui.shell.clientConfig";

test("a cold start with nothing kept and a server that restarts (503): Connecting, no sign-in; the shell opens when the server answers", async () => {
    localStorage.removeItem(keptKey);
    localStorage.removeItem("a1:moqui.shell.shellData");
    server.down = 503;
    server.asks = 0;
    await start();
    await until(connectingShown, "Connecting");
    assert.ok(!signInShown(), "no sign-in for a saved account");
    assert.ok(document.querySelector("#shell .m-shell-sign-in-again"), "Sign in again is there");
    await until(() => server.asks >= 2, "a second ask", 2000);
    assert.ok(connectingShown() && !signInShown(), "still Connecting while the server does not answer");
    server.down = 0;
    const root = await until(rootShown, "the shell, when the server answers", 3000);
    assert.equal(root.offline, false);
    assert.ok(localStorage.getItem(keptKey), "the settings are kept for the next start");
});

test("a server that does not answer (502) with settings kept: the shell opens offline with the kept apps, then asks again", async () => {
    assert.ok(localStorage.getItem(keptKey), "kept by the start before");
    server.down = 502;
    server.asks = 0;
    await start();
    const root = await until(rootShown, "the shell from the kept settings");
    assert.ok(!signInShown());
    assert.equal(root.offline, true, "offline");
    assert.equal(moqui.config.userId, "ann");
    assert.deepEqual(root.shellData.apps.map((app) => app.name), ["Kept"], "the kept apps");
    // a screen is open: the shell stays as it is when the server answers again
    root.view = "mail";
    await until(() => server.asks >= 2, "asks again", 2000);
    server.down = 0;
    await until(() => server.asks >= 3, "asks once more", 3000);
    assert.equal(rootShown(), root, "the same shell: the open screen is not lost");
});

test("a shell left open asks for the settings again, as its socket opens after a break and each day", async () => {
    server.down = 0;
    window.moquiShellSettingsAgeMs = 400;
    try {
        await start();
        const root = await until(rootShown, "the shell");
        server.asks = 0;
        root.socketState = "open";
        await Vue.nextTick();
        assert.equal(server.asks, 0, "the socket's first opening");
        root.socketState = "closed";
        await Vue.nextTick();
        root.socketState = "open";
        await Vue.nextTick();
        assert.equal(server.asks, 1, "after a break");
        await until(() => server.asks >= 2, "asked by its age", 3000);
        assert.equal(rootShown(), root, "the same shell");
    } finally { delete window.moquiShellSettingsAgeMs; }
});

test("the server refuses the key (401 or 403): the sign-in, with why", async () => {
    for (const status of [401, 403]) {
        server.down = status;
        await start();
        await until(signInShown, "the sign-in for " + status);
        assert.ok(/sign in again/i.test(document.getElementById("shell").textContent), "why: " + status);
    }
});

test("Sign in again on Connecting opens the sign-in, and the shell stops asking", async () => {
    localStorage.removeItem(keptKey);
    server.down = 504;
    server.asks = 0;
    await start();
    await until(connectingShown, "Connecting");
    document.querySelector("#shell .m-shell-sign-in-again").click();
    await until(signInShown, "the sign-in");
    const asked = server.asks;
    await new Promise((resolve) => setTimeout(resolve, 300));
    assert.equal(server.asks, asked, "no more asks");
    assert.ok(signInShown(), "the sign-in stays");
    server.down = 0;
});
})();
