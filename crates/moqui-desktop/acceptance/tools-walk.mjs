// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The tools walk (plans/Autofill-Tools.md §3.4, §3.6, §3.8, §3.10; AT4 to AT6): the app, run as `./moq desktop dev` with the node in
// process and its DevTools port, fills a sign-in into a web tab only where the rules allow. It serves its own site
// (site/) on two origins, 127.0.0.1:8621 and localhost:8622 (another site), makes a single-secret vault with one
// sign-in for the first from the node's page (the page's own vault client), unlocks it in the quick viewer, and checks:
// the sign-in fills the form; the frame of the other site gets nothing; the lookalike site gets no match until the
// user adds it to the item; a page that moves between the pick and the fill is not filled; the code fills a
// one-time-code field; a details form fills from an identity, a card is refused over http; the same form fills from the
// user's own details and from a contact of the apps (§3.8, "Fill from a contact": the demo's Mary Doe, john.doe's personal
// contact), and another user's personal contact is refused; a generated password is
// saved as a new sign-in and updates the old one; then the page kept in today's note (its article as markdown, never its HTML), and handed to
// quick create as a task. An acceptance walk, run alone:
//
//   MOQUI_DESKTOP_DEVTOOLS_PORT=9333 MOQUI_DESKTOP_NODE=in-process ./moq desktop dev
//   node crates/moqui-desktop/acceptance/tools-walk.mjs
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
const serve = (port) => http.createServer((req, res) => {
    const name = path.basename(new URL(req.url, "http://x").pathname) || "login.html";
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
const node = () => attach((url) => url.startsWith("http://moqui-node.localhost"));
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
        const sealed = await c.itemSeal({ vault_id: id, item_id: itemId, key_version: 1, body });
        await api("POST", "/vaults/" + id + "/items", { vaultItemId: itemId, keyVersion: 1, wrappedItemKey: sealed.wrapped_item_key, bodyCipher: sealed.sealed_body });
        // an identity and a card, for a details form and a card form (§3.8)
        const more = { identityId: { v: 1, type: "identity", name: "Me", fields: { fullName: "Walk Er", email: "walker@example.com",
                phone: "+1 555 0100", address1: "1 Walk Way", city: "Springfield", postalCode: "12345", country: "GB" } },
            cardId: { v: 1, type: "card", name: "Walk card", fields: { cardholder: "WALK ER", number: "4111111111111111",
                expMonth: "3", expYear: "2031", code: "123" } } };
        const ids = {};
        for (const [key, body] of Object.entries(more)) {
            const one = "i-walk-" + key + "-" + Date.now().toString(36);
            const s2 = await c.itemSeal({ vault_id: id, item_id: one, key_version: 1, body: JSON.stringify(body) });
            await api("POST", "/vaults/" + id + "/items", { vaultItemId: one, keyVersion: 1, wrappedItemKey: s2.wrapped_item_key, bodyCipher: s2.sealed_body });
            ids[key] = one;
        }
        c.terminate();
        return Object.assign({ vaultId: id, itemId }, ids);
    })().catch(e => ({ error: String(e && e.message || e) }))`);
    check(made && made.vaultId, "a single-secret vault with a sign-in for " + A, made);
    page.close();

    // a web tab on site A, then the fill's scan: locked first
    let c = await chrome().catch(() => null);
    if (!c) {
        // no chrome yet: the first tab, by a link of the node's page
        const p = await node();
        await p.ev(`location.href = ${JSON.stringify(A + "/login.html")}; true`);
        p.close();
        await sleep(2000);
        c = await chrome();
    } else {
        check((await c.invoke("browser_open", { address: A + "/login.html", private: false })).ok, "a tab on " + A);
    }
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

    c.close();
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
