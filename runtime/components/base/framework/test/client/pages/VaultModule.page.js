/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
"use strict";
// One worker for Alice and one for Bob; each case asks them for what it needs.
const vault = new window.MoquiVaultClient({ idleMinutes: 0 });
const bob = new window.MoquiVaultClient({ idleMinutes: 0 });
// The module is built on demand (scripts/vault-wasm.sh, which the moq test tasks run), not kept in git: a run of
// `moqui test-client` straight after a checkout says so rather than fail on a 404.
const built = fetch("/js/vault/moqui_vault.wasm").then((response) => response.ok, () => false);
async function needModule() {
    if (!(await built)) throw new Error("the vault module is not built: ./moq build or scripts/vault-wasm.sh");
}

async function nativeVectors() {
    return (await fetch("/files/crates/moqui-vault/testdata/vectors.json")).json();
}

async function check(client, keyId, publicKey) {
    const { fingerprint } = await client.fingerprint({ public: publicKey });
    return client.keyCheckMake({ checked_key_id: keyId, checked_user_id: keyId.replace(/^pk-/, ""), checked_public: publicKey, fingerprint, checked_at: 1 });
}

test("the module in its worker makes the native known-answer vectors, the hybrid HPKE vector among them", async () => {
    await needModule();
    const made = await vault.vectors();
    const native = await nativeVectors();
    assert.deepEqual(made, native);
    assert.equal(made.hpke_hybrid.opened, made.hpke_hybrid.pt);
    assert.equal(made.hpke_hybrid.pkRm.length, 2 * 1216);
    assert.equal(made.hpke_hybrid.enc.length, 2 * 1120);
});

test("an item seals and opens in the worker, and a lock forgets every key", async () => {
    await needModule();
    const made = await vault.personalMake({ personal_key_id: "pk-1", user_id: "alice", passphrase: "a long passphrase" });
    assert.equal(made.fingerprint.split("-").length, 6);
    await vault.vaultKeyNew({ vault_id: "v", key_version: 1 });
    const label = { item_type: "login", binding: "b", name: "n" };
    const item = { vault_id: "v", item_id: "i", key_version: 1, label };
    const first = await vault.itemSeal(Object.assign({ revision: 1, body: '{"v":0}' }, item));
    const sealed = await vault.itemSeal(Object.assign({ revision: 2, opened_revision: 1, body: '{"v":1}' }, item));
    const open = Object.assign({ wrapped_item_key: sealed.wrapped_item_key, sealed_body: sealed.sealed_body }, item);
    assert.equal((await vault.itemOpen(open)).body, '{"v":1}');
    // a browser keeps the highest revision it opened, as the body holds it: an older copy is told, unless it is opened as an
    // earlier version, until the user has it forgotten
    assert.deepEqual((await vault.revisionsSeen({ vault_id: "v", items: [{ item_id: "i", revision: 1 }] })).older, ["i"]);
    assert.deepEqual((await vault.revisionsSeen({ vault_id: "v", items: [{ item_id: "i", revision: 3 }] })).older, []);
    // nor is a write sealed at a revision the item had
    await assert.rejects(vault.itemSeal(Object.assign({ revision: 2, opened_revision: 1, body: "{}" }, item)), /older copy/);
    const earlier = Object.assign({}, open, { wrapped_item_key: first.wrapped_item_key, sealed_body: first.sealed_body });
    assert.equal((await vault.itemOpen(earlier)).older, true);
    assert.equal((await vault.itemOpen(Object.assign({ current: false }, earlier))).older, undefined);
    assert.equal((await vault.forgetSeen({ vault_id: "v" })).forgotten, true);
    assert.equal((await vault.itemOpen(earlier)).older, undefined);
    const moved = Object.assign({}, open, { label: Object.assign({}, label, { binding: "other" }) });
    await assert.rejects(vault.itemOpen(moved), /does not open/);

    await vault.lock();
    await assert.rejects(vault.itemOpen(open), /locked/);
    assert.equal((await vault.status()).personal, null);
    const reopened = await vault.personalOpen({
        personal_key_id: "pk-1", user_id: "alice", public: made.public,
        passphrase_wrap: made.passphrase_wrap, passphrase: "a long passphrase",
    });
    assert.equal(reopened.public, made.public);
    await assert.rejects(
        vault.personalOpen({ personal_key_id: "pk-1", user_id: "alice", public: made.public, passphrase_wrap: made.passphrase_wrap, passphrase: "wrong" }),
        /does not open/,
    );
});

test("two tabs of one user keep the highest revision either opened, and forget a vault together", async () => {
    await needModule();
    const tabs = [0, 1].map(() => new window.MoquiVaultClient({ idleMinutes: 0, userId: "tabs-user" }));
    // what each tab's module answers of an open; only what the client keeps of it is of interest here
    for (const tab of tabs) tab.call = async (op, args) => ({ revision: args.revision });
    const open = (tab, itemId, revision) => tab.itemOpen({ vault_id: "v", item_id: itemId, revision });
    const older = async (tab, rows) => (await tab.revisionsSeen({ vault_id: "v", items: rows.map(([item_id, revision]) => ({ item_id, revision })) })).older;
    await open(tabs[0], "a", 1);
    await open(tabs[1], "a", 5);
    await open(tabs[0], "b", 2);
    // the first tab opened only the first revision itself: the list, an older body and a save go by the other tab's
    assert.deepEqual(await older(tabs[0], [["a", 4], ["b", 2]]), ["a"]);
    assert.equal((await open(tabs[0], "a", 4)).older, true);
    tabs[0].call = async (op, args) => args;
    assert.equal((await tabs[0].itemSeal({ vault_id: "v", item_id: "a", revision: 6 })).seen_revision, 5);
    tabs[0].call = async (op, args) => ({ revision: args.revision });
    const loadedAnew = new window.MoquiVaultClient({ idleMinutes: 0, userId: "tabs-user" });
    assert.deepEqual(await older(loadedAnew, [["a", 4], ["b", 1]]), ["a", "b"]);
    await tabs[1].forgetSeen({ vault_id: "v" });
    window.dispatchEvent(new StorageEvent("storage", { key: tabs[0].revisionsKey("v"), newValue: null }));
    await open(tabs[0], "c", 1);
    assert.deepEqual(await older(tabs[0], [["a", 1], ["b", 1]]), []);
    window.localStorage.removeItem(tabs[0].revisionsKey("v"));
});

test("a vault key crosses from one worker to another only through a checked member list", async () => {
    await needModule();
    await vault.lock();
    const alice = await vault.personalMake({ personal_key_id: "pk-alice", user_id: "alice", passphrase: "pass phrase" });
    const b = await bob.personalMake({ personal_key_id: "pk-bob", user_id: "bob", passphrase: "pass phrase" });
    const aliceChecksBob = await check(vault, "pk-bob", b.public);
    const members = [
        { user_id: "alice", role: "manage", key_id: "pk-alice", public: alice.public },
        { user_id: "bob", role: "read", key_id: "pk-bob", public: b.public },
    ];
    const entry = await vault.keyVersionFirst({ vault_id: "w", members, key_checks: [aliceChecksBob] });
    await vault.vaultKeyNew({ vault_id: "w", key_version: 1 });
    const wrap = await vault.vaultKeyWrapMember({
        vault_id: "w", key_version: 1, member_user_id: "bob", member_key_id: "pk-bob", member_public: b.public,
        key_checks: [aliceChecksBob],
    });
    await assert.rejects(bob.vaultKeyOpen({ entries: [entry], key_checks: [], wrap }), /checked/);
    const bobChecksAlice = await check(bob, "pk-alice", alice.public);
    const opened = await bob.vaultKeyOpen({ entries: [entry], key_checks: [bobChecksAlice], wrap });
    assert.equal(opened.vault_id, "w");
    assert.equal(opened.remembered.version, 1);
    bob.terminate();
});

test("in the desktop or mobile app the client calls the app's native vault and loads no module from the server", async () => {
    const calls = [];
    const fetched = [];
    const pageFetch = window.fetch;
    window.fetch = (url, init) => { fetched.push(String(url)); return pageFetch(url, init); };
    window.moquiDesktop = { vault: {
        call: async (op, args) => { calls.push([op, args]); return op === "status" ? { personal: "pk-app", vaults: [] } : { op }; },
        memory: async (action, minutes) => ({ action, minutes }),
    } };
    try {
        const app = new window.MoquiVaultClient({ idleMinutes: 5 });
        assert.equal((await app.status()).personal, "pk-app");
        await app.itemOpen({ vault_id: "v" });
        await app.lock({ forget: true });
        assert.deepEqual(calls.map(([op]) => op), ["configure", "status", "item_open", "lock"]);
        assert.equal(calls[0][1].idle_minutes, 5);
        assert.equal(calls[3][1].forget, true);
        assert.deepEqual(await app.remember(30), { action: "remember", minutes: 30 });
        assert.equal(fetched.filter((url) => /\/js\/vault\//.test(url)).length, 0, "no worker or module fetched");
        // what the app has seen is not forgotten on a page's word; in a browser there is no device memory
        assert.equal((await app.forgetSeen({ vault_id: "v" })).forgotten, false);
        assert.equal((await vault.deviceMemory()).available, false);
    } finally {
        delete window.moquiDesktop;
        window.fetch = pageFetch;
    }
});

test("in the app, the app's refusal after it locked the page's session reaches the page saying the vault was locked", async () => {
    // the Android emulator, 2026-12-03: after the power button the app locked the page's session and the page still showed
    // the key open. The app's refusal then says so (moqui-client vault: LOCKED_BY_APP), and Commons › Vault forgets what
    // it shows on a refusal that says the vault was locked; a refusal for a vault key the page never opened says nothing
    // of the kind, as the page's personal key may still be open
    window.moquiDesktop = { vault: {
        call: async (op, args) => {
            if (op === "configure") return {};
            throw new Error(args.vault_id === "locked" ? "refused: the vault is locked (the vault was locked by the app)" : "refused: the vault is locked");
        },
        memory: async () => ({}),
    } };
    try {
        const app = new window.MoquiVaultClient({});
        await assert.rejects(app.itemOpen({ vault_id: "locked" }), /was locked/);
        await assert.rejects(app.itemOpen({ vault_id: "never-opened" }), /^refused: the vault is locked$/);
    } finally {
        delete window.moquiDesktop;
    }
});

test("in the app, a vault page the app no longer lets call (it left for another screen and came back) loads itself again, once", async () => {
    // a desktop run, 2026-12-03: back on the Vault page by the app's menu, the key's passphrase was answered with the app's
    // refusal and nothing more; the app lets a vault screen call again only as a new document
    const refusal = "Only the vault's own screens may use the vault";
    let refused = true;
    window.moquiDesktop = { vault: {
        call: async (op) => { if (refused) throw new Error(refusal); return { op }; },
        memory: async (action) => { if (refused) throw new Error(refusal); return { action, available: true }; },
    } };
    const reloads = [];
    sessionStorage.removeItem("moqui.vault.reloadedAt");
    try {
        const app = new window.MoquiVaultClient({ reload: () => reloads.push(Date.now()) });
        await assert.rejects(app.deviceMemory(), /vault's own screens/);
        assert.equal(reloads.length, 1, "the page loads itself again");
        await assert.rejects(app.call("status"), /vault's own screens/);
        assert.equal(reloads.length, 1, "not again at once: a page refused as a new document does not loop");
        // another refusal or error is the caller's to show
        refused = false;
        window.moquiDesktop.vault.call = async () => { throw new Error("No account is signed in"); };
        await assert.rejects(app.call("status"), /No account/);
        assert.equal(reloads.length, 1);
    } finally {
        delete window.moquiDesktop;
        sessionStorage.removeItem("moqui.vault.reloadedAt");
    }
});
