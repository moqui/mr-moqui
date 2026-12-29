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
// oldest: the oldest version of the app it takes, once this one is older, as the host says it beside the settings
const server = { down: 0, asks: 0, lan: false, oldest: "", wrongKey: false };
const config = () => ({ userId: "ann", username: "ann", userFullName: "Ann", locale: "en", server: { name: "Test Server", clientApi: 4 },
    calls: { appRoot: "/qapps/BasicComms" }, notificationEndpoint: "/notws" });
const answers = {
    "/qapps/clientConfig": () => { server.asks++; return config(); },
    "/shellData": () => ({ apps: [{ name: "Kept", path: "/apps/kept", label: "Kept app" }], counts: {} }),
    "/apps/l10nCatalog": () => ({})
};
const plainHeaders = { get: (name) => (name === "X-Moqui-Path" && server.lan ? "lan" : name === "X-Moqui-Outdated" && server.oldest ? server.oldest
    : name === "X-Moqui-Wrong-Key" && server.wrongKey ? "1" : null) };
// the shell's first retry after 20 ms (1 s in the app), then 40, 80, ...
window.moquiShellRetryMs = 20;
moqui.request = (url) => {
    const path = String(url).split("?")[0];
    if (server.down && (path === "/qapps/clientConfig" || path === "/shellData")) {
        if (path === "/qapps/clientConfig") server.asks++;
        return Promise.reject({ status: server.down, text: "", headers: plainHeaders });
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

test("a shell left open asks for the settings again once, a while after its socket opens after breaks", async () => {
    server.down = 0;
    window.moquiShellSettingsWaitMs = 200;
    const random = Math.random;
    try {
        await start();
        const root = await until(rootShown, "the shell");
        server.asks = 0;
        Math.random = () => 0.5;
        const socket = async (state) => { root.socketState = state; await Vue.nextTick(); };
        await socket("open");
        for (let i = 0; i < 3; i++) { await socket("closed"); await socket("open"); }
        assert.equal(server.asks, 0, "not at once");
        await new Promise((resolve) => setTimeout(resolve, 300));
        assert.equal(server.asks, 1, "one ask for the three breaks, none for the socket's first opening");
        assert.equal(rootShown(), root, "the same shell");
    } finally { delete window.moquiShellSettingsWaitMs; Math.random = random; }
});

test("a shell left open asks for the settings a day after the server's name answered them, sooner while only a local address does", async () => {
    window.moquiShellSettingsAgeMs = 300;
    const now = Date.now;
    let clock = 0;
    // the timers of this shell, which ends with the test
    const timers = [];
    const setTimer = window.setInterval;
    window.setInterval = (...given) => { const id = setTimer(...given); timers.push(id); return id; };
    try {
        // the time stands still here, so by it no day goes by
        const at = now();
        Date.now = () => at + clock;
        await start();
        const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
        for (let i = 0; i < 200 && !rootShown(); i++) await wait(20);
        const root = rootShown();
        assert.ok(root, "the shell");
        server.asks = 0;
        await wait(700);
        assert.equal(server.asks, 0, "answered less than a day ago");
        clock = 300;
        await wait(700);
        assert.equal(server.asks, 1, "a day later, once");
        server.lan = true;
        clock = 600;
        await wait(1000);
        assert.ok(server.asks >= 3, "asked again until the server's name answers: " + server.asks);
        server.lan = false;
        await wait(400);
        server.asks = 0;
        await wait(700);
        assert.equal(server.asks, 0, "and then no more");
        assert.equal(rootShown(), root, "the same shell");
    } finally {
        window.setInterval = setTimer;
        timers.forEach((id) => clearInterval(id));
        delete window.moquiShellSettingsAgeMs;
        Date.now = now;
        server.lan = false;
    }
});

test("the server refuses the key (401 or 403): the sign-in, with why", async () => {
    for (const status of [401, 403]) {
        server.down = status;
        await start();
        await until(signInShown, "the sign-in for " + status);
        assert.ok(/sign in again/i.test(document.getElementById("shell").textContent), "why: " + status);
    }
});

// The security proof of OWASP MASVS v2.1.0 MASVS-CODE-2 (docs/security/proofs/clients/README.md), what the person sees.
test("a server that takes no app this old: the page to update, whether it refuses or answers; an open shell stays, and says so", async () => {
    server.down = 0;
    window.moquiShellSettingsWaitMs = 0;
    try {
        await start();
        const root = await until(rootShown, "the shell");
        // while the shell is open: what is typed in it is not lost
        server.oldest = "9.0.0";
        for (const state of ["open", "closed", "open"]) { root.socketState = state; await Vue.nextTick(); }
        await until(() => document.querySelector("#shell .m-shell-outdated-chip"), "the chip", 2000);
        assert.equal(rootShown(), root, "the same shell");
        const settings = localStorage.getItem(keptKey);
        assert.ok(settings, "settings are kept");
        for (const down of [502, 0]) {
            server.down = down;
            await start();
            const page = await until(() => document.querySelector("#shell .m-shell-outdated"), "the page to update, server " + down, 2000);
            assert.ok(/9\.0\.0/.test(page.textContent) && /Update/.test(page.textContent), page.textContent);
            assert.ok(!signInShown() && !connectingShown(), "neither the sign-in nor Connecting");
            assert.equal(localStorage.getItem(keptKey), settings, "what is kept stays");
        }
        // another account's server may take this app
        document.querySelector("#shell .m-shell-other-account").click();
        await until(signInShown, "the accounts", 2000);
        await start();
        await until(() => document.querySelector("#shell .m-shell-check-again"), "Check again", 2000);
        server.oldest = "";
        document.querySelector("#shell .m-shell-check-again").click();
        await until(rootShown, "the shell, once the server takes this app again", 2000);
    } finally { delete window.moquiShellSettingsWaitMs; server.oldest = ""; server.down = 0; }
});

// The security proof of OWASP MASVS v2.1.0 MASVS-NETWORK-2 (docs/security/proofs/clients/README.md), what the person sees.
test("a server whose key the app was not built for: the shell opens with what it keeps and says why it does not connect", async () => {
    server.down = 502;
    server.wrongKey = true;
    try {
        await start();
        const root = await until(rootShown, "the shell from the kept settings", 2000);
        await until(() => document.querySelector("#shell .m-shell-wrong-key"), "the chip", 2000);
        assert.equal(root.offline, true, "offline");
        server.wrongKey = false;
        server.down = 0;
        await until(() => !document.querySelector("#shell .m-shell-wrong-key"), "no chip, once the server has the right key", 4000);
    } finally { server.wrongKey = false; server.down = 0; }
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

test("a sign-in that a page asked for shows in the shell's place, names the server, and a link from the host shows the shell again", async () => {
    let closed = 0;
    const given = { state: window.moquiDesktop.state, takeOpen: window.moquiDesktop.takeOpen };
    window.moquiDesktop.signInClosed = () => { closed++; return Promise.resolve(); };
    shellState.signInAsked = { account: "a1", server: "s.example.com", reason: "session_expired" };
    shellState.accounts[0].signedIn = true;
    try {
        await start();
        await until(signInShown, "the sign-in, though the account is signed in");
        const said = document.querySelector("#shell .m-shell-sign-in-reason").textContent;
        assert.ok(said.includes("s.example.com asks you to sign in.") && said.includes("Your session expired."), said);
        assert.deepEqual(Array.from(document.querySelectorAll("#shell .m-shell-sign-in input")).slice(0, 3).map((el) => el.value),
            ["https://s.example.com", "ann", ""], "the account's own fields");
        Array.from(document.querySelectorAll("#shell .m-shell-sign-in button")).find((el) => el.textContent.trim() === "Cancel").click();
        assert.ok(moqui.back.pop(), "Android's Back closes it too");
        assert.equal(closed, 2, "the host is told, and goes back to the page");
        window.moquiShell.poke();
        await until(rootShown, "the shell, which takes the host's link");
        assert.ok(!signInShown());
        // a call answered while the shell still loads: the host's poke comes before anything shows
        let answer;
        window.moquiDesktop.state = () => new Promise((resolve) => { answer = resolve; });
        let taken = 0;
        window.moquiDesktop.takeOpen = () => { taken++; return Promise.resolve(null); };
        await start();
        window.moquiShell.poke();
        answer(shellState);
        await until(rootShown, "the shell, not the sign-in");
        assert.ok(!signInShown());
        assert.equal(taken, 1, "it takes the host's link");
    } finally {
        window.moquiDesktop.state = given.state;
        window.moquiDesktop.takeOpen = given.takeOpen;
        shellState.signInAsked = null;
        delete shellState.accounts[0].signedIn;
        delete window.moquiDesktop.signInClosed;
    }
});
})();
