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

const headers = { get: () => null };
const answers = {
    "/qapps/clientConfig": { userId: "ann", username: "ann", userFullName: "Ann", locale: "en", server: { name: "Test Server", clientApi: 4 },
        calls: { appRoot: "/qapps/BasicComms" }, notificationEndpoint: "/notws" },
    "/shellData": { apps: [], counts: {} }
};
// what was sent to the note, each answered by the test
const captures = [];
moqui.request = (url, options) => {
    const path = String(url).split("?")[0];
    if (path === "/rest/s1/moqui/wiki/capture")
        return new Promise((resolve, reject) => captures.push({ params: options.params, keep: () => resolve({ ok: true, status: 200, headers, json: {}, text: "" }),
            refuse: (json) => reject({ ok: false, status: json ? 403 : 0, headers, json, text: "" }) }));
    moqui.noteAnswer(200, headers);
    return Promise.resolve({ ok: true, status: 200, headers, json: answers[path] || {}, text: "" });
};
moqui.crypto.ensureDevice = () => Promise.reject({ reasonCode: "standIn", errors: "No crypto device in this test" });

const none = () => Promise.resolve([]);
window.moquiDesktop = {
    state: () => Promise.resolve({ accounts: [{ id: "a1", username: "ann", server: "https://s.example.com", deviceMode: "personal" }], current: "a1",
        signedIn: true, keyStore: "os", clientApi: 4, deviceMode: "choose", loadToken: null }),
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

test("a shared text stays in its dialog until the note has it, and a refusal is shown there", async () => {
    const shell = document.createElement("div");
    shell.id = "shell";
    document.body.appendChild(shell);
    await moqui.loadScript("/files/crates/moqui-desktop/shell/js/shell.js");
    const root = await until(() => moqui.webrootVue && moqui.webrootVue.onShared && moqui.webrootVue, "the shell's root");
    const dialog = () => document.querySelector(".m-shell-share");
    const pick = () => dialog().querySelector(".m-shell-share-note").click();

    root.onShared({ id: "s1", text: "Keep this line", subject: "Found" });
    await until(dialog, "the dialog");
    pick();
    await until(() => captures.length === 1, "the request");
    pick();
    await Vue.nextTick();
    assert.equal(captures.length, 1, "sent once while it waits");
    assert.ok(root.shareBox.open && dialog().textContent.includes("Keep this line"), "open while it waits");
    captures[0].refuse({ errorCode: 403, errors: "Your account cannot keep files on this server." });
    const refused = await until(() => document.querySelector(".m-shell-share-refused"), "the refusal");
    assert.equal(refused.textContent, "Your account cannot keep files on this server.");
    assert.ok(root.shareBox.open && dialog().textContent.includes("Keep this line"), "the text is still there");

    // no answer at all, and then it is kept
    pick();
    await until(() => captures.length === 2, "the second try");
    await until(() => !document.querySelector(".m-shell-share-refused"), "the refusal gone while it is tried again");
    captures[1].refuse();
    await until(() => document.querySelector(".m-shell-share-refused"), "said again");
    assert.ok(!dialog().textContent.includes("[object"), dialog().textContent);
    pick();
    await until(() => captures.length === 3, "the third try");
    captures[2].keep();
    await until(() => !dialog(), "the dialog closed");
    await until(() => document.body.textContent.includes("Kept in today's note"), "the notice");

    // closed while it waits: a refusal is still told
    root.onShared({ id: "s2", text: "Another line" });
    await until(dialog, "the second dialog");
    pick();
    await until(() => captures.length === 4, "its request");
    root.shareBox.open = false;
    await until(() => !dialog(), "closed by the person");
    captures[3].refuse({ errors: "Not this one" });
    await until(() => document.body.textContent.includes("Not this one"), "the refusal in a notice");
});
})();
