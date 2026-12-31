// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The tools walk (plans/archive/Autofill-Tools.md §3.4, §3.6, §3.8, §3.10; AT4 to AT6): the app, run as `./moq desktop dev` with the node in
// process and its DevTools port, fills a sign-in into a web tab only where the rules allow. It serves its own site
// (site/) on two origins, 127.0.0.1:8621 and localhost:8622 (another site), makes a single-secret vault with one
// sign-in for the first from the node's page (the page's own vault client), unlocks it in the quick viewer, and checks:
// the sign-in fills the form; the frame of the other site gets nothing; the lookalike site gets no match until the
// user adds it to the item; a page that moves between the pick and the fill is not filled; the code fills a
// one-time-code field; a details form fills from an identity, a card is refused over http; the same form fills from the
// user's own details and from a contact of the apps (§3.8, "Fill from a contact": the demo's Mary Doe, john.doe's personal
// contact), and another user's personal contact is refused; a generated password is
// saved as a new sign-in and updates the old one; then the page kept in today's note (its article as markdown, never its HTML), and handed to
// quick create as a task. Then (AT3 to AT8 leftovers): a find counts a word; a site's location request is blocked,
// remembered and forgotten; a kept
// article's image becomes the note page's file; a screenshot and a PDF go to Files; a card frame of another site is
// named with both sites and refused over http; a share opens Chat with the page; Assist takes the page as content from
// the web; a passkey made in the vault for localhost signs in there (the walk verifies the ES256 signature), and
// 127.0.0.1 may not ask for localhost's. An acceptance walk, run alone:
//
//   MOQUI_DESKTOP_DEVTOOLS_PORT=9333 MOQUI_DESKTOP_NODE=in-process ./moq desktop dev
//   node crates/moqui-desktop/acceptance/tools-walk.mjs
//
// With the sidecar (MOQUI_DESKTOP_NODE=sidecar), MOQUI_WALK_NODE names the node page's origin (the log's "Listening on
// 127.0.0.1:<port>"), and the host's vault and REST go over HTTP rather than in process.
//
// It signs in as the demo user (the dev Login page's Test Login, and the viewer with its seed password), and leaves its
// vault behind (named "Fill walk <time>"): run it on a dev database.

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PORT = Number(process.env.MOQUI_DESKTOP_DEVTOOLS_PORT || 9333);
const SITE = path.join(path.dirname(fileURLToPath(import.meta.url)), "site");
const A = "http://127.0.0.1:8621";
const B = "http://localhost:8622";
const DEMO_USER = "john.doe";
const DEMO_PASSWORD = "moqui"; // the demo data's (WebrootSecurityDemoData.xml), a dev database only
const SIGN_IN = { username: "walker", password: "walk-pass-123" };
const SEED = "otpauth://totp/Walk:walker?secret=JBSWY3DPEHPK3PXP&issuer=Walk";

let failures = 0;
const check = (ok, what, detail) => {
    console.log((ok ? "  ok   " : "  FAIL ") + what + (ok || detail === undefined ? "" : ": " + JSON.stringify(detail)));
    if (!ok) failures++;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// the test site, on both origins
// a 1×1 PNG, the picture page's image
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");
const serve = (port) => http.createServer((req, res) => {
    const name = path.basename(new URL(req.url, "http://x").pathname) || "login.html";
    if (name === "dot.png") { res.writeHead(200, { "Content-Type": "image/png" }); res.end(PNG); return; }
    const file = path.join(SITE, name);
    if (!file.startsWith(SITE) || !fs.existsSync(file)) { res.writeHead(404); res.end(); return; }
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
    res.end(fs.readFileSync(file));
}).listen(port, "127.0.0.1");
const servers = [serve(8621), serve(8622)];

// DevTools
const targets = async () => (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
async function attach(match, type) {
    for (let i = 0; i < 40; i++) {
        const target = (await targets()).find((t) => t.type === (type || "page") && match(t.url));
        if (target) {
            const ws = new WebSocket(target.webSocketDebuggerUrl);
            await new Promise((r, e) => { ws.onopen = r; ws.onerror = e; });
            let id = 0;
            const waits = new Map();
            ws.onmessage = (m) => { const d = JSON.parse(m.data); if (waits.has(d.id)) { waits.get(d.id)(d); waits.delete(d.id); } };
            const ev = (expression) => new Promise((r) => {
                const n = ++id;
                const late = setTimeout(() => { waits.delete(n); r({ err: "no answer in 30 s" }); }, 30000);
                waits.set(n, (d) => { clearTimeout(late); r(d.result && d.result.result ? d.result.result.value : { error: d.error || d.result }); });
                ws.send(JSON.stringify({ id: n, method: "Runtime.evaluate", params: { expression, returnByValue: true, awaitPromise: true } }));
            });
            const invoke = (cmd, args) => ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args || {})})
                .then(r => ({ ok: r }), e => ({ err: String(e) }))`);
            return { ws, ev, invoke, close: () => ws.close() };
        }
        await sleep(250);
    }
    throw new Error("no page " + match);
}
// the node's page: in process by default; a sidecar's or a server's origin with MOQUI_WALK_NODE (http://127.0.0.1:<port>)
const NODE = process.env.MOQUI_WALK_NODE || "http://moqui-node.localhost";
const node = () => attach((url) => url.startsWith(NODE + "/"));
const chrome = () => attach((url) => url.endsWith("/chrome.html"));
const viewer = () => attach((url) => url.endsWith("/viewer.html"));
const tab = (prefix) => attach((url) => url.startsWith(prefix));

async function main() {
    // signed in on the node's page
    let page = await node();
    if (String(await page.ev("location.pathname")).startsWith("/Login")) {
        await page.ev(`document.getElementById("TestLoginLink_button").click(), true`);
        page.close();
        await sleep(6000);
        page = await node();
    }
    check(!String(await page.ev("location.pathname")).startsWith("/Login"), "signed in on the node's page");
    // its requests need the session's token, which a page just started has once its app runs
    for (let i = 0; i < 80 && !(await page.ev(`!!(window.moqui && moqui.sessionToken && moqui.webrootVue)`)); i++) await sleep(250);

    // a single-secret vault with one sign-in for site A, made by the page's own vault client
    const vaultPassword = "walk vault password " + Date.now();
    const made = await page.ev(`(async () => {
        if (!window.MoquiVaultClient) await new Promise((resolve, reject) => { const s = document.createElement("script");
            s.src = "/js/vault/VaultClient.js"; s.onload = resolve; s.onerror = reject; document.head.appendChild(s); });
        const c = new MoquiVaultClient({});
        await c.start();
        const api = async (method, path, body) => {
            const r = await fetch("/rest/s1/vault" + path, { method, credentials: "same-origin", headers: { Accept: "application/json",
                "Content-Type": "application/json", "X-CSRF-Token": moqui.sessionToken || "" }, body: JSON.stringify(body) });
            const j = await r.json().catch(() => ({}));
            if (!r.ok || j.errors) throw new Error(String(j.errors || r.status));
            return j;
        };
        const id = "v-walk-" + Date.now().toString(36);
        await c.vaultKeyNew({ vault_id: id, key_version: 1 });
        const secretWrap = await c.vaultKeyPasswordWrap({ vault_id: id, key_version: 1, password: ${JSON.stringify(vaultPassword)} });
        const headerCipher = (await c.headerSeal({ vault_id: id, key_version: 1, header: JSON.stringify({ v: 1, name: "Fill walk " + new Date().toISOString() }) })).header_cipher;
        await api("POST", "/vaults", { vaultId: id, vaultKindEnumId: "VkPersonal", lockEnumId: "VlSingleSecret", secretKindEnumId: "VsPassword", secretWrap, headerCipher });
        const itemId = "i-walk-" + Date.now().toString(36);
        const body = JSON.stringify({ v: 1, type: "login", name: "Walk site", fields: { username: ${JSON.stringify(SIGN_IN.username)},
            password: ${JSON.stringify(SIGN_IN.password)}, totp: ${JSON.stringify(SEED)} }, uris: [{ uri: ${JSON.stringify(A)}, match: "origin" }] });
        const sealed = await c.itemSeal({ vault_id: id, item_id: itemId, key_version: 1, revision: 1, body });
        await api("POST", "/vaults/" + id + "/items", { vaultItemId: itemId, keyVersion: 1, wrappedItemKey: sealed.wrapped_item_key, bodyCipher: sealed.sealed_body });
        // an identity and a card, for a details form and a card form (§3.8)
        const more = { identityId: { v: 1, type: "identity", name: "Me", fields: { fullName: "Walk Er", email: "walker@example.com",
                phone: "+1 555 0100", address1: "1 Walk Way", city: "Springfield", postalCode: "12345", country: "GB" } },
            cardId: { v: 1, type: "card", name: "Walk card", fields: { cardholder: "WALK ER", number: "4111111111111111",
                expMonth: "3", expYear: "2031", code: "123" } } };
        const ids = {};
        for (const [key, body] of Object.entries(more)) {
            const one = "i-walk-" + key + "-" + Date.now().toString(36);
            const s2 = await c.itemSeal({ vault_id: id, item_id: one, key_version: 1, revision: 1, body: JSON.stringify(body) });
            await api("POST", "/vaults/" + id + "/items", { vaultItemId: one, keyVersion: 1, wrappedItemKey: s2.wrapped_item_key, bodyCipher: s2.sealed_body });
            ids[key] = one;
        }
        c.terminate();
        return Object.assign({ vaultId: id, itemId }, ids);
    })().catch(e => ({ error: String(e && e.message || e) }))`);
    check(made && made.vaultId, "a single-secret vault with a sign-in for " + A, made);
    page.close();

    // a web tab on site A, then the fill's scan: locked first
    const c = await chrome();
    // websites in tabs are the user's choice, off until then
    const before = (await c.invoke("browser_state")).ok.settings;
    const chosen = await c.invoke("browser_settings", { settings: Object.assign({}, before, { websites: true }) });
    check(chosen.ok && chosen.ok.websites === true, "websites open in tabs once chosen", chosen);
    check((await c.invoke("browser_open", { address: A + "/login.html", private: false })).ok, "a tab on " + A);
    await sleep(1500);

    // the viewer: the app signs in to its node once, and opens the walk's vault
    await c.invoke("browser_fill_unlock");
    await sleep(1500);
    const v = await viewer();
    const state = (await v.invoke("viewer_state")).ok || {};
    if (state.node && !state.signedIn) {
        const signed = await v.invoke("viewer_sign_in", { username: DEMO_USER, password: DEMO_PASSWORD, code: null });
        check(!signed.err, "the viewer signed in to the node", signed);
    }
    const opened = await v.invoke("viewer_unlock_vault", { vaultId: made.vaultId, secret: vaultPassword });
    check(!opened.err, "the walk's vault opened in the host's session", opened);
    // its window goes with the call, so no answer comes back
    v.invoke("viewer_close");
    await sleep(500);
    v.close();

    // §3.6: the sign-in fills the form, and the other site's frame gets nothing
    let scan = (await c.invoke("browser_fill_scan")).ok || {};
    const mine = (scan.matches || []).find((m) => m.itemId === made.itemId);
    check(scan.found && !scan.locked && mine, "the picker lists the sign-in for " + A, scan);
    check(mine && mine.insecure, "an http origin is marked not secure", mine);
    const filled = await c.invoke("browser_fill", { scan: scan.scan, vaultId: made.vaultId, itemId: made.itemId });
    check(filled.ok && filled.ok.filled, "filled", filled);
    let t = await tab(A + "/login.html");
    const values = await t.ev(`({ user: document.getElementById("user").value, pass: document.getElementById("pass").value })`);
    check(values.user === SIGN_IN.username && values.pass === SIGN_IN.password, "the form holds the sign-in", values);
    t.close();
    // a frame of another site is a target of its own (an out-of-process frame)
    const frame = await attach((url) => url === B + "/frame.html", "iframe").catch(() => null);
    if (frame) {
        const framed = await frame.ev(`document.getElementById("framePass").value`);
        check(framed === "", "the frame of another site got nothing", framed);
        frame.close();
    } else {
        check(false, "the frame of another site is a target of its own to read");
    }

    // the lookalike: another site, no match; added to the item by the user, then it fills
    check((await c.invoke("browser_open", { address: B + "/login.html", private: false })).ok, "a tab on " + B);
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    check(scan.found && !(scan.matches || []).length, "no match on another site", scan.matches);
    const notFor = await c.invoke("browser_fill", { scan: scan.scan, vaultId: made.vaultId, itemId: made.itemId });
    check(notFor.err && notFor.err.includes("not for this site"), "a fill of an item not for the site is refused", notFor);
    const added = await c.invoke("browser_fill_add_site", { scan: scan.scan, vaultId: made.vaultId, itemId: made.itemId });
    check(added.ok && added.ok.filled, "the site added to the item, then filled", added);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    check((scan.matches || []).some((m) => m.itemId === made.itemId), "the item now names " + B);

    // a page that moves between the pick and the fill is not filled
    check((await c.invoke("browser_open", { address: A + "/moving.html", private: false })).ok, "a tab that moves");
    await sleep(800);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    await sleep(3500);
    const moved = await c.invoke("browser_fill", { scan: scan.scan, vaultId: made.vaultId, itemId: made.itemId });
    check(moved.err && moved.err.includes("changed"), "the page moved: nothing filled", moved);
    t = await tab(A + "/login.html?moved=1");
    const after = await t.ev(`document.getElementById("pass").value`);
    check(after === "", "the page it moved to holds nothing", after);
    t.close();

    // the code: a one-time-code field
    check((await c.invoke("browser_open", { address: A + "/code.html", private: false })).ok, "a tab with a code field");
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    const coded = await c.invoke("browser_fill_code", { scan: scan.scan, vaultId: made.vaultId, itemId: made.itemId });
    check(coded.ok && coded.ok.filled, "the code filled", coded);
    t = await tab(A + "/code.html");
    const code = await t.ev(`document.getElementById("code").value`);
    check(/^\d{6}$/.test(code), "the field holds a six-digit code", code);
    t.close();

    // §3.8: a details form filled from the identity by its fields' tokens, a select among them; a card refused over http
    check((await c.invoke("browser_open", { address: A + "/profile.html", private: false })).ok, "a tab with a details form");
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    check((scan.profiles || []).some((p) => p.itemId === made.identityId), "the picker offers the identity", scan.profiles);
    const details = await c.invoke("browser_fill_profile", { scan: scan.scan, vaultId: made.vaultId, itemId: made.identityId });
    check(details.ok && details.ok.filled >= 6, "the details filled", details);
    t = await tab(A + "/profile.html");
    const form = await t.ev(`Object.fromEntries(["name", "email", "tel", "line1", "city", "zip", "country"].map((id) => [id, document.getElementById(id).value]))`);
    check(form.name === "Walk Er" && form.email === "walker@example.com" && form.line1 === "1 Walk Way" && form.zip === "12345"
        && form.country === "GB", "the form holds the identity's details, its country chosen", form);
    t.close();
    check((await c.invoke("browser_open", { address: A + "/card.html", private: false })).ok, "a tab with a card form over http");
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    check((scan.cards || []).length > 0 && scan.cardSecure === false, "the card offered, marked not for an http page", scan.cardSecure);
    const carded = await c.invoke("browser_fill_profile", { scan: scan.scan, vaultId: made.vaultId, itemId: made.cardId });
    check(carded.err && carded.err.includes("secure"), "a card is not filled into an http page", carded);
    t = await tab(A + "/card.html");
    check((await t.ev(`document.getElementById("ccnumber").value`)) === "", "the card field holds nothing");
    t.close();

    // §3.8, "Fill from a contact": the user's own details first, then a contact the search finds, read again by its id
    // at the fill; another user's personal contact (Joe Developer's Sam Secret) is refused
    check((await c.invoke("browser_open", { address: A + "/profile.html?contact=1", private: false })).ok, "a tab with a details form again");
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    const listed = (await c.invoke("browser_fill_contacts", { text: "" })).ok || {};
    const me = (listed.contacts || [])[0] || {};
    check(me.self && me.label, "the contacts start with the user's own details", listed);
    const own = await c.invoke("browser_fill_contact", { scan: scan.scan, partyId: null });
    check(own.ok && own.ok.filled >= 2, "the user's own details filled", own);
    t = await tab(A + "/profile.html?contact=1");
    const ownForm = await t.ev(`({ name: document.getElementById("name").value, email: document.getElementById("email").value })`);
    check(ownForm.name === me.label && ownForm.email && me.detail.startsWith(ownForm.email), "the form holds the user's name and email", { ownForm, me });
    t.close();
    const found = (await c.invoke("browser_fill_contacts", { text: "Mary Doe" })).ok || {};
    const mary = (found.contacts || []).find((contact) => contact.partyId === "BOSS_DEMO_PC_MARY");
    check(mary && !JSON.stringify(found).includes("Elm Street"), "the search finds Mary Doe, a label and a line, not her address", found);
    check((await c.invoke("browser_open", { address: A + "/profile.html?contact=2", private: false })).ok, "a details form for the contact");
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    const theirs = await c.invoke("browser_fill_contact", { scan: scan.scan, partyId: "BOSS_DEMO_PC_MARY" });
    check(theirs.ok && theirs.ok.filled >= 6, "the contact filled", theirs);
    t = await tab(A + "/profile.html?contact=2");
    const hers = await t.ev(`Object.fromEntries(["name", "email", "tel", "line1", "city", "zip", "country"].map((id) => [id, document.getElementById(id).value]))`);
    check(hers.name === "Mary Doe" && hers.email === "mary.doe@example.com" && hers.line1 === "12 Elm Street" && hers.city === "Springfield"
        && hers.zip === "62701" && hers.country === "US", "the form holds the contact's details, her country chosen by its code", hers);
    t.close();
    const secret = await c.invoke("browser_fill_contact", { scan: scan.scan, partyId: "BOSS_DEMO_PC_SAM" });
    check(secret.err && secret.err.includes("not one you may see"), "another user's personal contact is refused", secret);

    // §3.6: a generated password into a sign-up's new password fields, saved as a new sign-in, then the old item's
    // password updated from the form
    check((await c.invoke("browser_open", { address: A + "/signup.html", private: false })).ok, "a tab with a sign-up form");
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    check(scan.fields && scan.fields.fresh === 2, "two new-password fields found", scan.fields);
    const generated = await c.invoke("browser_fill_generate", { scan: scan.scan });
    check(generated.ok && generated.ok.typed === 2, "a password generated into both", generated);
    t = await tab(A + "/signup.html");
    const fresh = await t.ev(`[document.getElementById("pass1").value, document.getElementById("pass2").value]`);
    t.close();
    check(fresh[0].length === 20 && fresh[0] === fresh[1], "the same 20 characters in both", fresh.map((v) => v.length));
    const saved = await c.invoke("browser_fill_save", { scan: scan.scan, vaultId: made.vaultId, itemId: null });
    check(saved.ok && saved.ok.saved && saved.ok.itemId, "saved as a new sign-in", saved);
    const updated = await c.invoke("browser_fill_save", { scan: scan.scan, vaultId: made.vaultId, itemId: made.itemId });
    check(updated.ok && updated.ok.saved, "the old sign-in's password updated from the form", updated);
    check((await c.invoke("browser_open", { address: A + "/login.html?again=1", private: false })).ok, "the sign-in page again");
    await sleep(1500);
    scan = (await c.invoke("browser_fill_scan")).ok || {};
    const both = (scan.matches || []).map((m) => m.itemId);
    check(both.includes(made.itemId) && both.includes(saved.ok && saved.ok.itemId), "both sign-ins are for the site", both);
    await c.invoke("browser_fill", { scan: scan.scan, vaultId: made.vaultId, itemId: made.itemId });
    t = await tab(A + "/login.html?again=1");
    check((await t.ev(`document.getElementById("pass").value`)) === fresh[0], "the updated sign-in fills the new password");
    t.close();

    // §3.10: the article kept in today's note, as markdown; the page handed to quick create as a task
    check((await c.invoke("browser_open", { address: A + "/article.html", private: false })).ok, "a tab on an article");
    await sleep(1500);
    const kept = await c.invoke("browser_keep", { what: "article", to: "" });
    const today = new Date().toISOString().slice(0, 10);
    check(kept.ok && kept.ok.pagePath && kept.ok.wikiSpaceId && kept.ok.wikiSpaceId.startsWith("NOTES_"), "the article kept in today's note", kept);
    if (kept.ok && kept.ok.wikiPageId) {
        // the version the capture made, read as the walk's user (get#PublishedWikiPageText with its versionName)
        const p = await node();
        const at = "/rest/s1/moqui/wiki/pages/" + encodeURIComponent(kept.ok.wikiSpaceId) + "/"
            + String(kept.ok.pagePath).split("/").map(encodeURIComponent).join("/") + "?versionName=" + encodeURIComponent(kept.ok.versionName || "");
        const text = await p.ev(`fetch(${JSON.stringify(at)}, { headers: { Accept: "application/json" } })
            .then(r => r.json()).then(j => j.pageText || JSON.stringify(j))`);
        p.close();
        check(typeof text === "string" && text.includes("# The walk's article") && text.includes("**strong** point")
            && !text.includes("<script") && !text.includes("Site navigation"), "its text is the article's markdown, not the page's HTML", text);
        check(String(kept.ok.pagePath).includes(today.slice(0, 4)), "a page named by the date", kept.ok.pagePath);
    }
    const asked = await c.invoke("browser_quick_create", { kind: "task" });
    check(!asked.err, "the page handed to quick create", asked);
    await sleep(2500);
    const shell = await node();
    const dialog = await shell.ev(`JSON.stringify({ show: moqui.webrootVue.quickCreateShow, url: moqui.webrootVue.quickCreateUrl })`);
    shell.close();
    check(/"show":true/.test(dialog) && dialog.includes("pageTitle=") && dialog.includes("article.html"), "quick create opened with the page", dialog);

    await leftovers(c, made);
    c.close();
}

const browserState = async (c) => (await c.invoke("browser_state")).ok || {};
const frontTab = (state) => (state.tabs || []).find((one) => one.id === state.front) || {};
async function until(read, ok, ms) {
    let last;
    for (let waited = 0; waited < (ms || 8000); waited += 250) {
        last = await read();
        if (ok(last)) return last;
        await sleep(250);
    }
    return last;
}

async function leftovers(c, made) {
    // §3.1: find in the page, its count from Chromium; the find ends
    check((await c.invoke("browser_open", { address: A + "/find.html", private: false })).ok, "a tab to find in");
    await sleep(1500);
    check(!(await c.invoke("browser_find", { text: "needle", forward: true, next: false })).err, "a find started");
    const found = await until(() => browserState(c), (s) => (frontTab(s).find || {}).count === 3);
    check((frontTab(found).find || {}).count === 3, "the find counts the word three times", frontTab(found).find);
    await c.invoke("browser_find_stop");
    check(!frontTab(await browserState(c)).find, "the find ended");

    // §3.1, AT6: a site's request is asked in the chrome with its origin; blocked, it is remembered; forgotten, asked again
    // an answer an earlier run left is forgotten first
    await c.invoke("browser_permission_forget", { origin: A, kind: "location" });
    check((await c.invoke("browser_open", { address: A + "/geo.html", private: false })).ok, "a tab that asks for the location");
    let state = await until(() => browserState(c), (s) => ((s.asks || {}).permissions || []).length > 0);
    const asked = ((state.asks || {}).permissions || [])[0] || {};
    check(asked.origin === A && (asked.kinds || []).includes("location"), "the chrome asks, naming the site", asked);
    check(!(await c.invoke("browser_permission", { id: asked.id, answer: "block" })).err, "blocked on the site");
    // a blocked site is not asked again, its answer kept for it; then forgotten. (CEF 154 does not hand the page's
    // location request the refusal, and keeps the location's own block where Forget cannot reach it: §9 item 16.)
    await c.invoke("browser_go", { id: state.front, action: "reload" });
    await sleep(2000);
    state = await browserState(c);
    check(!((state.asks || {}).permissions || []).length, "a blocked site is not asked again", state.asks);
    const kept = (await c.invoke("browser_permissions")).ok || {};
    check((kept.kept || []).some((e) => e.origin === A && e.kind === "location" && e.answer === "block"), "the answer is kept for the site", kept);
    let t;
    const forgot = (await c.invoke("browser_permission_forget", { origin: A, kind: "location" })).ok || {};
    check(!(forgot.kept || []).some((e) => e.origin === A && e.kind === "location"), "forgotten, the answer is no longer kept", forgot);

    // §3.10: an article's image the page loaded kept as the note page's file; a screenshot and a PDF in Files
    check((await c.invoke("browser_open", { address: A + "/picture.html", private: false })).ok, "a tab on an article with a picture");
    await sleep(1500);
    const pictured = await c.invoke("browser_keep", { what: "article", to: "", newPage: null });
    check(pictured.ok && pictured.ok.imagesKept === 1, "its image is kept as the page's file", pictured);
    const shot = await c.invoke("browser_keep_file", { kind: "screenshot" });
    check(shot.ok && String(shot.ok.path).startsWith("Captures/Walk picture ") && String(shot.ok.path).endsWith(".png"), "a screenshot in Files", shot);
    const pdf = await c.invoke("browser_keep_file", { kind: "pdf" });
    check(pdf.ok && String(pdf.ok.path).endsWith(".pdf"), "a PDF in Files", pdf);
    const places = (await c.invoke("browser_keep_places", { text: "" })).ok || {};
    check((places.places || []).length > 0, "the pages changed last offered as places", places);

    // §3.4, AT6: a card frame of another site, read through its own target, named with both sites; refused over http
    check((await c.invoke("browser_open", { address: A + "/cardframe.html", private: false })).ok, "a checkout with a card frame of another site");
    await sleep(2000);
    const cardScan = (await c.invoke("browser_fill_scan")).ok || {};
    check(cardScan.found && cardScan.cardFrame && cardScan.cardFrame.frame.ascii === "localhost" && cardScan.cardFrame.top.ascii === "127.0.0.1",
        "the card frame is found and both sites named", cardScan.cardFrame || cardScan);
    check(cardScan.cardSecure === false && !(cardScan.fields || {}).pass, "no card over http, no sign-in in the frame", cardScan.fields);
    const framedCard = await c.invoke("browser_fill_profile", { scan: cardScan.scan, vaultId: made.vaultId, itemId: made.cardId });
    check(framedCard.err && framedCard.err.includes("secure"), "the card is refused over http", framedCard);

    // §3.10: Share opens the Comms app's Chat with the page; Assist takes the page as content from the web
    check((await c.invoke("browser_open", { address: A + "/article.html?share=1", private: false })).ok, "a tab to share");
    await sleep(1500);
    check(!(await c.invoke("browser_share")).err, "shared to a chat room");
    await sleep(2500);
    let shell = await node();
    const shared = await shell.ev("location.pathname + location.search");
    shell.close();
    check(String(shared).includes("/Chat") && decodeURIComponent(String(shared)).includes("article.html?share=1"), "Chat opened with the page as its share", shared);
    await c.invoke("browser_select", { id: state.front });
    check((await c.invoke("browser_open", { address: A + "/article.html?assist=1", private: false })).ok, "a tab for Assist");
    await sleep(1500);
    const assisted = await c.invoke("browser_assist");
    check(!assisted.err, "the page handed to Assist", assisted);
    await sleep(1500);
    shell = await node();
    const web = await shell.ev("moqui.assist ? JSON.stringify(moqui.assist.state.webContext) : 'no assist'");
    shell.close();
    check(String(web).includes("article.html?assist=1") && String(web).includes("walk"), "Assist holds the page as a chip for the next message", String(web).slice(0, 200));

    // §3.13, AT8: a passkey for localhost made in the vault, then a sign-in with it, verified here as a relying party would
    check((await c.invoke("browser_open", { address: B + "/passkey.html", private: false })).ok, "a relying party's page");
    await sleep(2500);
    t = await tab(B + "/passkey.html");
    await t.ev("window.makeKey(), true");
    state = await until(() => browserState(c), (s) => ((s.asks || {}).passkeys || []).length > 0);
    const make = ((state.asks || {}).passkeys || [])[0] || {};
    check(make.create && make.rpId === "localhost" && (make.choices || []).some((v) => v.vaultId === made.vaultId), "the chrome asks where to make the passkey", make);
    check(!(await c.invoke("browser_passkey", { id: make.id, vaultId: made.vaultId, itemId: null })).err, "made in the walk's vault");
    const created = await until(() => t.ev("window.__made"), (m) => m);
    check(created && created.id && created.algorithm === -7 && created.isCredential, "the page has an ES256 credential", created);
    const createData = created && created.clientDataJSON ? JSON.parse(Buffer.from(created.clientDataJSON, "base64url").toString()) : {};
    const challenge = await t.ev("window.challenge");
    check(createData.type === "webauthn.create" && createData.origin === B && createData.challenge === challenge, "its client data names the origin Chromium reports", createData);
    await t.ev(`window.useKey(${JSON.stringify(created && created.id)}), true`);
    state = await until(() => browserState(c), (s) => ((s.asks || {}).passkeys || []).length > 0);
    const use = ((state.asks || {}).passkeys || [])[0] || {};
    const pick = (use.choices || [])[0] || {};
    check(!use.create && pick.itemId, "the chrome offers the passkey for the site", use);
    await c.invoke("browser_passkey", { id: use.id, vaultId: pick.vaultId, itemId: pick.itemId });
    const used = await until(() => t.ev("window.__used"), (u) => u);
    check(used && used.id === created.id && used.userHandle === Buffer.from("walker-1").toString("base64url"), "signed in with it", used);
    if (used && used.signature && created && created.publicKey) {
        const { createHash, verify } = await import("node:crypto");
        const authData = Buffer.from(used.authenticatorData, "base64url");
        const clientData = Buffer.from(used.clientDataJSON, "base64url");
        const signed = Buffer.concat([authData, createHash("sha256").update(clientData).digest()]);
        const good = verify("sha256", signed, { key: Buffer.from(created.publicKey, "base64url"), format: "der", type: "spki" },
            Buffer.from(used.signature, "base64url"));
        check(good, "the assertion verifies with the credential's public key");
        check(authData.subarray(0, 32).equals(createHash("sha256").update("localhost").digest()) && (authData[32] & 0x05) === 0x05,
            "its authenticator data names localhost, the user present and verified");
        check(JSON.parse(clientData.toString()).type === "webauthn.get", "a get's client data");
    }
    t.close();
    check((await c.invoke("browser_open", { address: A + "/passkey.html", private: false })).ok, "a lookalike asks for localhost's passkey");
    await sleep(2500);
    t = await tab(A + "/passkey.html");
    await t.ev(`window.makeKey("localhost"), true`);
    const lookalike = await until(() => t.ev("window.__made"), (m) => m);
    check(lookalike && lookalike.error === "SecurityError", "refused: 127.0.0.1 is not localhost", lookalike);
    t.close();
}

try {
    await main();
} catch (err) {
    failures++;
    console.log("  FAIL the walk stopped: " + (err && err.stack || err));
} finally {
    for (const server of servers) server.close();
}
console.log(failures ? `${failures} failed` : "the tools walk passed");
process.exit(failures ? 1 : 0);
