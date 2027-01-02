/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// Entity Watch in the page: what a tab says it shows, when it looks again, what the user is told, and what Apply keeps.
"use strict";
const watch = moqui.watch;
const floats = moqui.floats;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const settle = () => settled();
const until = async (what, fn) => {
    for (let i = 0; i < 300; i++) { const found = fn(); if (found) return found; await sleep(10); }
    throw new Error("waited for " + what);
};
const $ = (selector) => document.querySelector(selector);

// ---- the server: the records, and the screens that show them ----
const order = { name: "First", note: "", stamp: "1", lines: [["L1", "5"], ["L2", "7"]], status: "Open", key: 0, open: 3, due: "Dec 30", jobs: null, about: "", entries: [] };
const q = (text) => "'" + String(text).replace(/[\\']/g, "\\$&") + "'";
const line = (name, label) => `<m-text-line name="${name}" label="${label}" v-model="formProps.fields.${name}" :fields="formProps.fields"></m-text-line>`;
const pages = {
    "/apps/Order.qvt": () => `<h1 id="title">${order.name}</h1><span>Updated ${order.key} min ago</span><i data-volatile>${Math.random()}</i><p id="open" title="Open ${order.open}">Open · ${order.open}, due ${order.due}</p>` +
        `<m-form name="EditOrder" id="EditOrder" action="/save" :fields-initial="{'orderId':'O1','name':${q(order.name)},'note':${q(order.note)},'stamp':'${order.stamp}','operationKey':'k${++order.key}'}" v-slot="formProps">` +
        line("name", "Name") + line("note", "Note") + "</m-form>" +
        `<div class="q-table__container" data-key-fields="lineId"><m-form name="Lines" id="Lines" action="/lines" :fields-initial="{'_isMulti':'true',${order.lines.map(([id, count], at) => `'lineId_${at}':'${id}','expectedRevision_${at}':'${order.key}','count_${at}':'${count}'`).join(",")}}" v-slot="formProps">` +
        order.lines.map((one, at) => line("count_" + at, "Count")).join("") + `<b data-find="{'operationKey':'k${order.key}','of':'O1'}"></b><a href="#?operationKey=k${order.key}&amp;of=O1"></a></m-form></div><textarea id="loose"></textarea>` +
        // a list whose rows the keyboard goes to, each with a button that does something at once, and what the page says of it
        (order.jobs ? `<div class="q-table__container" id="Jobs"><div class="tbody">` + order.jobs.map((id, at) => `<div class="tr" tabindex="${at ? -1 : 0}"><b>${id}</b><m-form name="Approve_${at}" id="Approve_${at}" action="/approve"><input type="hidden" name="jobId" value="${id}"><button type="submit">Approve</button></m-form><m-container-dialog id="Job_${at}" button-text="Job" title="${id}"><b class="job">${id}</b><m-form name="JobForm_${at}" id="JobForm_${at}" action="/job" :fields-initial="{'jobId':'${id}','say':''}" v-slot="formProps">${line("say", "Say")}</m-form></m-container-dialog></div>`).join("") + "</div></div>" + order.about : "") +
        // the entries of a section-iterate, which are in no list
        order.entries.map((id, at) => `<p>${id}</p><m-container-dialog id="Note_${at}" button-text="Note" title="Note"><b class="job">${id}</b></m-container-dialog>`).join("") +
        `<m-container-dialog id="EditDialog" button-text="Edit" title="Edit"><m-form name="InDialog" id="InDialog" action="/edit" :fields-initial="{'name':${q(order.name)},'next':''}" v-slot="formProps">` +
        line("name", "Name") + line("next", "Next step") + "</m-form></m-container-dialog>",
    "/apps/Dialog.qvt": () => `<b id="status">${order.status}</b>`,
    "/apps/Once.qvt": () => `<b id="once">${order.name}</b>`,
    "/apps/Data/rows": () => JSON.stringify({ rows: order.lines })
};
const asked = [];
// who has a record open too, and who changed it, as /watchPeople answers
let here = {};
let changedBy = null;
// how many of the next checks find no network; and a promise that a check waits for after its page is read
let down = 0;
let hold = null;
const marks = { "/apps/Once.qvt": "once" };
// the status and the words with which the server refuses a path
const refusals = {};
globalThis.fetch = async (url, init) => {
    const path = new URL(url, location.href).pathname;
    const headers = new Headers(init.headers);
    const one = { path, tab: headers.get("X-Moqui-Tab"), check: headers.get("X-Moqui-Watch-Check"), method: init.method };
    asked.push(one);
    if (path === "/watchPeople") {
        one.records = JSON.parse(new URL(url, location.href).searchParams.get("records"));
        return new Response(JSON.stringify({ recordList: one.records.map(([entity, id]) => Object.assign({ entity, id, people: [], more: 0, changedBy }, here[id])) }), { headers: { "Content-Type": "application/json" } });
    }
    if (path === "/watchChat") {
        one.params = Object.fromEntries(new URLSearchParams(String(init.body)));
        return new Response(JSON.stringify({ chatRoomId: "R1" }), { headers: { "Content-Type": "application/json" } });
    }
    if (one.check && down) { down--; throw new TypeError("no network"); }
    if (path === "/save") order.note = init.body.get("note");
    if (refusals[path]) return new Response(`<div class="m-screen-errors"><div>${refusals[path][1]}</div></div>`, { status: refusals[path][0], headers: { "Content-Type": "text/html" } });
    const text = pages[path] ? pages[path]() : "{}";
    if (one.check && hold) await hold;
    const found = new Response(text, { headers: { "Content-Type": path.endsWith(".qvt") ? "text/html" : "application/json" } });
    if (pages[path]) found.headers.set("X-Moqui-Watch", marks[path] || "1");
    return found;
};
const checks = () => asked.filter((one) => one.check).length;
const scopeOf = (one) => one.tab.split(";")[2];

// ---- the socket ----
const client = {
    sent: [], listeners: [], states: [], open: true,
    send(message) { this.sent.push(JSON.parse(JSON.stringify(message))); return true; },
    registerListener(topic, fn) { this.listeners.push(fn); },
    onState(fn) { this.states.push(fn); },
    isOpen() { return this.open; },
    wake() { this.woken = (this.woken || 0) + 1; },
    hear(message) { this.listeners.forEach((fn) => fn(Object.assign({ tab: watch.tab }, message))); },
    last() { return this.sent[this.sent.length - 1]; }
};
let number = 0;
const news = (part, extra) => client.hear({ watch: "news", number: ++number, scopes: [Object.assign({ scope: part.id, load: part.load, changed: true, own: false, lapsed: false, documents: [], records: [] }, extra)] });

// no waiting between checks, none spread, and a short one for what comes together; dialogs open at once
watch.random = () => 0;
const { HEAR } = watch;
Object.assign(watch, { SAY: 15, LOOK: 20, HEAR: 20, ASK: 15 });
Quasar.QDialog.props.transitionDuration.default = 0;
let shift = 0;
watch.now = () => Date.now() + shift;
const later = (ms) => { shift += ms; };

const host = document.createElement("div");
document.body.appendChild(host);
const qvt = moqui.qvt;
const app = Vue.createApp({
    data: () => ({ screenContexts: [{ key: "c1", value: { recordEntity: "moqui.Order", recordId: "O1", title: "Chairs for Ada" } }], appRootPath: "", moquiSessionToken: "t", loading: 0, activeContainers: {}, notificationClient: client, labels: {}, order: true, data: false, once: false, twins: [], currentPath: "/apps", currentParameters: {} }),
    methods: { getCsrfToken() {}, addNotify() {}, addContainer(id, vm) { this.activeContainers[id] = vm; }, removeContainer(id) { delete this.activeContainers[id]; },
        hideContainer() {}, reloadContainer() {}, setUrl() {} },
    template: `<m-dynamic-container v-if="order" id="page" url="/apps/Order"></m-dynamic-container><m-dynamic-container v-if="once" id="oncePage" url="/apps/Once"></m-dynamic-container>
        <m-dynamic-dialog id="dialog" url="/apps/Dialog" button-text="Open" title="Dialog"></m-dynamic-dialog><m-test-data v-if="data === true"></m-test-data><m-test-package v-if="data === 'package'"></m-test-package>
        <m-test-twin v-for="twin in twins" :key="twin.key" :of="twin.of"></m-test-twin>
        <m-float-layer></m-float-layer><m-watch-layer></m-watch-layer>`
});
app.use(Quasar, { plugins: qvt.quasarPlugins(Quasar) });
app.config.globalProperties.moqui = moqui;
["m-form", "m-text-line", "m-dialog", "m-container-dialog", "m-dynamic-container", "m-dynamic-dialog"].concat(Object.keys(floats.components), Object.keys(watch.components)).forEach((name) => app.component(name, qvt.components[name]));
const taken = [];
let screen = null;
app.component("m-test-data", {
    data: () => ({ rows: [] }),
    created() { screen = this; watch.follow(this, "/apps/Data", (info) => { taken.push(info.paths); this.load(); }); this.load(); },
    methods: { load() { return moqui.request("/apps/Data/rows").then((result) => { watch.taking(this, () => true); this.rows = result.json.rows; }); } },
    template: `<div><p id="data">{{rows.length}}</p><m-form name="Memo" action="/memo" :fields-initial="{memo:'',lines:String(rows.length)}" v-slot="formProps">` + line("memo", "Memo") + "</m-form></div>"
});
// a screen, or a list of one, that the server sends as its data (server-static)
app.component("m-test-package", {
    data: () => ({ pkg: null }),
    created() { screen = this; moqui.request("/apps/Data/rows", { watch: watch.part(this, "package") }).then((result) => { this.pkg = result.json; }); },
    methods: { watchTake(json) { this.pkg = json; }, watchReload() {} },
    template: `<p id="data">{{pkg ? pkg.rows.length : ""}}</p>`
});
const twinsTook = [];
app.component("m-test-twin", {
    props: { of: String },
    created() { watch.follow(this, "/apps/Twins", ({ paths }) => { twinsTook.push([this.of, paths]); this.load(); }, ["rows"]); this.load(); },
    methods: { load() { moqui.request("/apps/Twins/rows", { params: { of: this.of } }); } },
    template: "<i></i>"
});
watch.begin({ userId: "u", notificationEndpoint: "/notws" });
const vm = moqui.webrootVue = app.mount(host);
watch.start(vm);
const part = () => vm.activeContainers.page.watchPart_;
const input = (name) => $(`input[name=${name}]`);
const type = async (name, value) => {
    const el = input(name);
    el.focus();
    el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
};
const button = (name) => $(`[data-watch=${name}]`);
const press = async (name) => { (await until("the button " + name, () => button(name))).click(); await settle(); };
// a check of what the part was told of, whether or not something is shown for it
const checked = async (fn) => { later(3 * 60000); const before = checks(); fn(); await until("a check", () => checks() > before && !watch.checking); await settle(); };

test("a tab says which part a load is of, and over the socket what it shows", async () => {
    await until("the page", () => $("#title") && part() && part().live);
    const [first] = asked;
    assert.match(watch.tab, /^[0-9a-f]{24}$/);
    assert.equal(first.tab, watch.tab + ";;" + part().id + ";1");
    const live = await until("live", () => client.sent.find((message) => message.scopes.length));
    assert.deepEqual(live, { watch: "live", tab: watch.tab, visible: true, editing: false, scopes: [[part().id, 1]], upTo: 1 });
    client.hear({ watch: "hold", member: "m2", expire: 15, missing: [] });
    await moqui.request("/apps/options", { params: { a: 1 } });
    assert.equal(asked[asked.length - 1].tab, watch.tab + ";m2;;", "a request that loads no part names the tab alone");
});

test("a change nobody can see is not told, and the stamp a form sends is the new one", async () => {
    order.stamp = "2";
    await checked(() => news(part()));
    assert.equal(watch.state.notice, null);
    const form = moqui.screenForms.find((one) => one.$attrs.name === "EditOrder");
    assert.equal(form.fields.stamp, "2");
    assert.equal(form.hasFieldsChanged, false);
    assert.equal(asked[asked.length - 1].tab, watch.tab + ";m2;" + part().id + ";" + part().load, "the check is the part's newest load");
    // a page that others go on changing is not looked at again before five seconds have passed, and then more
    news(part());
    assert.ok(part().due - part().checkedAt >= 5000, "not at once: " + (part().due - part().checkedAt));
});

test("a button that has the focus has it again on the page drawn anew", async () => {
    const edit = () => $("[data-dialog-id=EditDialog] button");
    const before = edit();
    before.focus();
    assert.equal(document.activeElement, before);
    order.name = "First again";
    await checked(() => news(part()));
    await press("apply");
    await until("the page anew", () => edit() && edit() !== before);
    await until("the button's focus", () => document.activeElement === edit());
});

test("what is another at each load is not a change", () => {
    const page = (at, key) => `<p>Updated ${at} min ago</p><p class="m-volatile">as of 7:0${at}</p><a href="/apps/X?asOfDate=179811734731${at}">Check</a>` +
        `<m-panel :frame="{&quot;range&quot;:{&quot;from&quot;:&quot;2026-11-24T13:02:0${at}.876Z&quot;,&quot;thru&quot;:&quot;2026-12-24T13:02:0${at}.8Z&quot;}}"></m-panel>` +
        `<m-form name="A" :fields-initial="{'operationKey':'k${at}'}"><input type="hidden" name="operationKey" value="${at}"></m-form><b>${key}</b>`;
    assert.equal(watch.read(page(1, "a")).all, watch.read(page(2, "a")).all);
    assert.notEqual(watch.read(page(1, "a")).all, watch.read(page(1, "b")).all);
    const data = (at, date) => JSON.stringify({ operationKey: "pay-" + at, range: { from: `2026-12-24T13:02:0${at}Z` }, fromDate: date });
    assert.equal(watch.timeless(data(1, "2026-12-01T00:00:00Z")), watch.timeless(data(2, "2026-12-01T00:00:00Z")));
    assert.notEqual(watch.timeless(data(1, "2026-12-01T00:00:00Z")), watch.timeless(data(1, "2026-12-02T00:00:00Z")));
    // as a transition sends it (sendJsonResponse)
    const spaced = (text) => JSON.stringify(JSON.parse(text), null, 2).replace(/": /g, '" : ');
    assert.equal(watch.timeless(spaced(data(1, "2026-12-01T00:00:00Z"))), watch.timeless(spaced(data(2, "2026-12-01T00:00:00Z"))));
    const fetched = (date, text, name) => spaced(JSON.stringify({ drive: { lastFetchDate: date, lastFetchError: null, name }, calendar: { lastFetchText: text } }));
    assert.equal(watch.timeless(fetched(1798390000000, "Dec 27, 10:04", "a")), watch.timeless(fetched(null, "Dec 27, 10:34", "a")));
    assert.notEqual(watch.timeless(fetched(1798390000000, null, "a")), watch.timeless(fetched(1798390000000, null, "b")));
});

test("the rows of a list are no part of the page around it, in its table and in its views", () => {
    const list = (label, title) => watch.read(`<h1>${title}</h1><m-list-views id="V" :rows="[{label:'${label}'}]" :board="{columns:[{label:'${label}'}]}" shown="list">` +
        `<div class="q-table__container">${label}</div><template v-slot:card_0><b>${label}</b></template></m-list-views>`);
    assert.notEqual(list("one", "A").all, list("two", "A").all);
    assert.equal(list("one", "A").page, list("two", "A").page);
    assert.notEqual(list("one", "A").page, list("one", "B").page);
    // nor is what it says when it has none, or what a link in a row of it posts
    const rows = (count) => watch.read('<h1>A</h1><m-list-views id="V" shown="list">' + (count ? "" : "<p>Nothing here</p>") + "</m-list-views>" +
        Array.from({ length: count }, (_, at) => `<m-form name="Lines_remove_${at}_delete" class="m-link-form" action="/x"></m-form>`).join(""));
    assert.equal(rows(0).page, rows(2).page);
});

test("what a page says beside a list that has no rows goes with the first one that comes and the last one that goes", () => {
    const [none, one] = ["", '<div role="row" class="tr">L1</div>'].map((row) => '<div class="q-table__container"><div class="tbody">\n' + row + "</div></div>");
    const say = '<div class="q-pa-sm"><p class="m-muted">Nothing is open</p> <m-link href="?all=Y">Clear filters</m-link>\n</div>\n';
    const alike = (was, now) => watch.isOfLists(watch.read(was), watch.read(now), (a, b) => a === b);
    const view = (rows) => `<m-list-views id="V" :rows="${rows}" shown="board"></m-list-views>`;
    for (const [was, now, is] of [["<b>A</b>" + none + say, "<b>A</b>" + one, true], ["<div>" + none + "<!-- none --><p>None yet</p></div>", "<div>" + one + "</div>", true], [view("[]") + say, view("[{id:'1'}]"), true],
        // nothing came, or something else of the page is another too
        [one + say, one, false], [none + say, none, false], ["<b>A</b>" + none + say, "<b>B</b>" + one, false],
        // one that is another now is not one that went
        [none + "<p>Open</p>", one + "<p>Cancelled, do not ship</p>", false], [none + say + "<p>Open</p>", one + "<p>Cancelled, do not ship</p>", false], [none + say + "<p>4 open</p>", one + "<p>5 open</p>", true]]) {
        assert.equal(alike(was, now), is, was);
        assert.equal(alike(now, was), is, now);
    }
});

test("a check asks for the lists of the page at the views they were written at", () => {
    const list = (form, view) => `<m-list-views id="${form}_views" :rows="[{a:1&gt;0}]" shown="${view}" rows-url="/apps/x" rows-form="${form}">`;
    assert.equal(watch.viewsIn("<p>" + list("Items", "board") + "</m-list-views>" + list("Two_1", "tree")), "Items=board&Two_1=tree");
    assert.equal(watch.viewsIn('<m-list-views shown="list">') + watch.viewsIn(null), "");
});

test("a page that says when it was made is the same page a minute later", () => {
    watch.timeZone = "America/Chicago";
    const at = (time) => Date.parse(`2026-12-24T${time}:20Z`);
    const alike = (one, oneAt, two, twoAt) => watch.alike(one, at(oneAt), two, at(twoAt));
    assert.equal(alike("As of 2026-12-24 07:04, open", "13:04", "As of 2026-12-24 07:31, open", "13:31"), true);
    assert.equal(alike("Checked 7:04:02 PM", "01:04", "Checked 8:00:59 PM", "02:01"), true, "a slow render is a minute off");
    assert.equal(alike("As of 07:04, open", "13:04", "As of 07:31, closed", "13:31"), false);
    // a time that was not that of the load is the record's own
    assert.equal(alike("Due 09:00", "13:04", "Due 07:31", "13:31"), false);
    assert.equal(alike("Noted 07:04", "13:04", "Noted 07:04", "13:31"), true);
    assert.equal(alike("at=2026-12-24%2007%3A04&on=2026-12-24T07:04:20", "13:04", "at=2026-12-24%2007%3A31&on=2026-12-24T07:31:20", "13:31"), true);
    watch.timeZone = undefined;
});

test("a change is told without taking the focus, and Apply keeps what was typed", async () => {
    await type("note", "my note");
    order.name = "Second";
    await checked(() => news(part(), { records: [{ entity: "Order", id: "O1", by: "user" }] }));
    const notice = await until("the notice", () => $(".m-watch-notice"));
    assert.ok(notice.closest("[data-float-body]"), "in a window that moves");
    assert.match(notice.textContent, /Someone else changed what this page shows/);
    assert.equal(document.activeElement, input("note"));
    assert.equal($("#title").textContent, "First again", "nothing changes before the user says so");
    await press("apply");
    await until("the new page", () => $("#title").textContent === "Second");
    assert.deepEqual([input("name").value, input("note").value], ["Second", "my note"]);
    assert.equal($(".m-watch-notice"), null);
    await until("the focus", () => document.activeElement === input("note"));
    assert.equal(watch.state.conflictShow, false);
});

test("a field both changed is asked about: mine, theirs or another text", async () => {
    const both = async (mine, theirs) => {
        await type("name", mine);
        order.name = theirs;
        await checked(() => news(part()));
        await press("apply");
        // not the one before it, which is still on its way out
        await until("the question", () => watch.state.conflictShow && $("[data-conflict=name]"));
    };
    await both("Mine", "Third");
    const text = $("[data-conflict=name]").textContent;
    assert.ok(text.includes("Mine: Mine") && text.includes("Theirs: Third"), text);
    assert.equal(button("resolve").disabled, true, "nothing is chosen for the user");
    const choose = async (at) => { document.querySelectorAll("[data-conflict=name] .q-radio")[at].click(); await settle(); };
    await choose(1);
    await press("resolve");
    assert.equal(input("name").value, "Third");
    await both("Mine again", "Fourth");
    await choose(2);
    watch.state.conflicts[0].edited = "Both";
    await press("resolve");
    assert.equal(input("name").value, "Both");
    // closed without a choice: what the user typed is there
    await both("Kept", "Fifth");
    watch.state.conflictShow = false;
    await until("the answer", () => !watch.state.conflicts.length);
    assert.equal(input("name").value, "Kept");
    assert.equal(input("note").value, "my note");
});

test("a row's text goes with its record, and one whose record is gone is shown", async () => {
    await type("count_1", "70");
    order.lines.unshift(["L0", "1"]);
    await checked(() => news(part()));
    assert.equal(watch.state.notice, null, "a list alone has a chip");
    await press("lists");
    await until("the new row", () => input("count_2"));
    assert.deepEqual([0, 1, 2].map((at) => input("count_" + at).value), ["1", "5", "70"]);
    await type("count_1", "50");
    order.lines.splice(1, 1);
    await checked(() => news(part()));
    await press("lists");
    later(5000);
    watch.settle();
    assert.deepEqual(watch.state.lost.map((item) => item.text), ["50"]);
    assert.deepEqual([0, 1].map((at) => input("count_" + at).value), ["1", "70"]);
    await press("resolve");
});

test("text outside the forms is not lost without a word", async () => {
    const loose = $("#loose");
    loose.value = "half a comment";
    loose.dispatchEvent(new Event("input", { bubbles: true }));
    order.name = "Sixth";
    await checked(() => news(part(), { records: [{ entity: "Order", id: "O1", by: "you" }] }));
    assert.match((await until("the notice", () => $(".m-watch-notice"))).textContent, /You changed what this page shows in another tab/);
    await press("apply");
    assert.equal(loose.isConnected, true);
    assert.ok($(".m-watch-blocked").textContent.includes("half a comment"));
    await press("later");
    assert.equal($(".m-watch-notice"), null);
    await press("again");
    await press("apply");
    await press("anyway");
    assert.equal($("#title").textContent, "Sixth");
});

test("the user's own save in this tab shows nothing, and a check that is refused offers to load again", async () => {
    order.name = "Seventh";
    await checked(() => news(part(), { changed: false, own: true }));
    assert.equal(watch.state.notice, null);
    // nor does the save of a document edited here together
    moqui.coedit.open.set("WikiPage:1", 1);
    order.name = "Seventh, saved";
    await checked(() => news(part(), { changed: false, documents: ["WikiPage:1"] }));
    assert.equal(watch.state.notice, null);
    // of one that was closed just now, the version made of it is shown without asking; what others save later is asked about
    moqui.coedit.open.delete("WikiPage:1");
    order.name = "Their last words";
    await checked(() => { watch.leftDocument("WikiPage:1"); news(part(), { changed: false, documents: ["WikiPage:1"] }); });
    await until("the version", () => $("#title").textContent === "Their last words");
    assert.equal(watch.state.notice, null);
    later(10000);
    order.name = "Another's";
    await checked(() => news(part(), { changed: false, documents: ["WikiPage:1"] }));
    await until("the notice", () => watch.state.notice);
    order.name = "Seventh";
    await press("apply");
    marks["/apps/Order.qvt"] = "refused";
    await checked(() => news(part()));
    assert.equal((await until("the notice", () => watch.state.notice)).reload, true);
    marks["/apps/Order.qvt"] = "1";
    await press("apply");
    await until("the page", () => $("#title").textContent === "Seventh" && part().live);
    // of a page that showed something once nothing is said where nothing is another, else it is loaded again by the user alone
    vm.once = true;
    await until("the page", () => $("#once") && vm.activeContainers.oncePage.watchPart_.live);
    const oncePart = vm.activeContainers.oncePage.watchPart_;
    await checked(() => news(oncePart));
    assert.deepEqual([watch.state.notice, oncePart.once], [null, true]);
    order.name = "Eighth";
    await checked(() => news(oncePart));
    assert.equal((await until("the notice", () => watch.state.notice)).reload, true);
    assert.equal($("#once").textContent, "Seventh");
    order.name = "Seventh";
    await press("later");
    marks["/apps/Once.qvt"] = "1";
    await checked(() => news(oncePart));
    assert.deepEqual([watch.state.notice, oncePart.once], [null, false], "it showed nothing once after all");
    marks["/apps/Once.qvt"] = "once";
    order.name = "Eighth";
    await checked(() => news(oncePart));
    assert.equal((await until("the notice", () => watch.state.notice)).reload, true);
    order.name = "Seventh";
    vm.once = false;
    await settle();
    assert.equal(watch.state.notice, null, "gone with its part");
});

test("a page shown once keeps a hidden value that came once, and is looked at with the view of its list", async () => {
    const before = pages["/apps/Once.qvt"];
    let importId = "I7";
    pages["/apps/Once.qvt"] = () => `<b id="once">Rows</b><m-form name="Kept" id="Kept" action="/kept" :fields-initial="{'importId':'${importId}','say':''}" v-slot="formProps">` + line("say", "Say") +
        '</m-form><i hidden data-view=\'<m-list-views shown="board" rows-form="Items">\'></i>';
    try {
        vm.once = true;
        await until("the page", () => $("#Kept") && vm.activeContainers.oncePage.watchPart_.live);
        const once = vm.activeContainers.oncePage.watchPart_;
        const form = moqui.screenForms.find((one) => one.$attrs.name === "Kept");
        importId = "";
        marks["/apps/Once.qvt"] = "1";
        await checked(() => news(once));
        assert.deepEqual([form.fields.importId, once.once, watch.state.notice], ["I7", true, null]);
        assert.equal(asked.filter((one) => one.check).pop().check, "Items=board");
        // and again
        await checked(() => news(once));
        assert.deepEqual([form.fields.importId, watch.state.notice], ["I7", null]);
    } finally {
        pages["/apps/Once.qvt"] = before;
        marks["/apps/Once.qvt"] = "once";
        vm.once = false;
        await settle();
    }
    assert.equal(watch.state.notice, null);
});

test("what was read before the user's own save is not shown after it", async () => {
    const save = async (note) => {
        await type("note", note);
        moqui.screenForms.find((one) => one.$attrs.name === "EditOrder").submitForm();
        await until("saved", () => order.note === note && !watch.typedNames(moqui.screenForms.find((one) => one.$attrs.name === "EditOrder")).length);
    };
    const applied = async (name, note) => {
        later(3 * 60000);
        watch.pump();
        await until("the change of " + name, () => watch.state.notice && part().pending.text.includes(name));
        await press("apply");
        await until("the new page", () => $("#title").textContent === name);
        assert.equal(input("note").value, note);
        assert.equal(watch.state.notice, null);
    };
    // the answer comes after the one to the save
    order.name = "Before the save";
    let answer = null;
    hold = new Promise((resolve) => { answer = resolve; });
    const before = checks();
    later(3 * 60000);
    news(part());
    await until("the look", () => checks() > before);
    await save("saved");
    answer();
    hold = null;
    await until("the end of the look", () => !watch.checking);
    assert.equal(watch.state.notice, null, "it is read again first");
    news(part(), { changed: false, own: true });
    await applied("Before the save", "saved");
    // it came before the save, and waits to be taken
    order.name = "Before the next save";
    await checked(() => news(part()));
    await until("the notice", () => watch.state.notice);
    await save("saved again");
    news(part(), { changed: false, own: true });
    await applied("Before the next save", "saved again");
    // as the tests after this one have it
    Object.assign(order, { name: "Seventh", note: "" });
    news(part());
    await applied("Seventh", "");
});

test("a change in an open dialog is applied there, and the page behind waits", async () => {
    vm.activeContainers.dialog.isShown = true;
    const dialog = await until("the dialog", () => { const at = vm.activeContainers.dialog.watchPart_; return at && at.live && at; });
    order.name = "Eighth";
    order.status = "Approved";
    await checked(() => { news(part()); news(dialog); });
    await until("both", () => part().pending && dialog.pending);
    assert.equal(watch.state.overDialog, true);
    await press("apply");
    assert.equal($("#status").textContent, "Approved");
    assert.equal($("#title").textContent, "Seventh");
    assert.equal(watch.state.notice, null);
    vm.activeContainers.dialog.isShown = false;
    await settle();
    await press("apply");
    assert.equal($("#title").textContent, "Eighth");
});

test("a dialog of the page itself is told over it, and is open again after Apply with what was typed", async () => {
    vm.activeContainers.EditDialog.show();
    const dialog = await until("the dialog", () => $(".q-dialog input[name=next]"));
    dialog.focus();
    dialog.value = "Call on Monday";
    dialog.dispatchEvent(new Event("input", { bubbles: true }));
    order.name = "Eighth and a half";
    await checked(() => news(part()));
    assert.deepEqual([watch.state.overDialog, watch.state.notice.dialog, watch.state.lists], [true, false, 0]);
    await press("apply");
    const next = await until("the dialog again", () => { const el = $(".q-dialog input[name=next]"); return el && el !== dialog && el; });
    await until("what was typed", () => next.value === "Call on Monday");
    assert.equal($(".q-dialog input[name=name]").value, "Eighth and a half");
    await until("the focus", () => document.activeElement === next);
    const edit = () => $("[data-dialog-id=EditDialog] button");
    assert.equal(vm.activeContainers.EditDialog.$refs.dialog.openerNow(), edit(), "where a save in it takes the keyboard");
    vm.activeContainers.EditDialog.hide();
    await until("the page alone", () => !$(".q-dialog input[name=next]"));
});

test("a screen that loads its own data takes the changes itself", async () => {
    vm.data = true;
    const data = await until("its data", () => Array.from(watch.parts.values()).find((one) => one.path === "/apps/Data/rows" && one.live));
    order.lines.push(["L9", "9"]);
    await checked(() => { news(data); });
    await press("lists");
    assert.deepEqual(taken, [["/apps/Data/rows"]]);
    await until("the rows", () => $("#data").textContent === String(order.lines.length));
    // what is typed stays, also when it is drawn once more with the same data
    await type("memo", "ask Ada");
    order.lines.push(["L10", "10"]);
    await screen.load();
    await settle();
    screen.$forceUpdate();
    await settle();
    assert.deepEqual([$("#data").textContent, input("memo").value], [String(order.lines.length), "ask Ada"]);
    vm.data = false;
    await settle();
    assert.equal(watch.parts.has(data.id), false);
});

test("a screen that names what is to be watched is told of that alone, and of no list it shows no more", async () => {
    const one = {};
    const told = [];
    pages["/apps/Named/rows"] = pages["/apps/Named/more"] = pages["/apps/Data/rows"];
    watch.follow(one, "/apps/Named/", (info) => told.push(info.paths), ["rows", "more"]);
    const at = (name) => Array.from(watch.parts.values()).find((found) => found.path === "/apps/Named/" + name);
    await moqui.request("/apps/Named/opened");
    assert.deepEqual([asked[asked.length - 1].tab, at("opened")], [watch.tab + ";" + watch.member + ";;", undefined], "a GET that is not named is of no part");
    await moqui.request("/apps/Named/rows/sub");
    assert.equal(at("rows/sub"), undefined);
    await moqui.request("/apps/Named/rows");
    await moqui.request("/apps/Named/more");
    order.lines.push(["L11", "11"]);
    await checked(() => news(at("rows")));
    assert.equal(watch.state.lists, 1);
    // another list takes the place of the rows: their chip goes with them
    watch.unshown(one, ["rows", "never"]);
    assert.deepEqual([at("rows"), watch.state.lists, !!at("more")], [undefined, 0, true]);
    await settle();
    assert.deepEqual(told, []);
    watch.unshown(one, ["more"]);
    watch.follows = watch.follows.filter((follow) => follow.vm !== one);
});

test("changes whose load gets no answer are offered again, and not when the load is refused", async () => {
    const one = {};
    let shown = 0;
    pages["/apps/Late/rows"] = pages["/apps/Data/rows"];
    const load = () => moqui.request("/apps/Late/rows").then((result) => { shown = result.json.rows.length; }, () => {});
    watch.follow(one, "/apps/Late", load, ["rows"]);
    await load();
    const late = Array.from(watch.parts.values()).find((found) => found.path === "/apps/Late/rows");
    const before = shown;
    order.lines.push(["L14", "14"]);
    await checked(() => news(late));
    const answer = globalThis.fetch;
    // the server's answer to the loads of an Apply, not to a check
    const applied = async (respond) => {
        globalThis.fetch = async (url, init) => (new Headers(init.headers).get("X-Moqui-Watch-Check") ? answer(url, init) : respond());
        try { await press("lists"); await until("the load", () => !watch.flying.size); } finally { globalThis.fetch = answer; }
        return [shown, watch.state.lists];
    };
    assert.deepEqual(await applied(() => new Response("", { status: 503 })), [before, 1]);
    assert.deepEqual(await applied(() => { throw new TypeError("no network"); }), [before, 1]);
    // told of once more, it is still another than what is shown
    await checked(() => news(late));
    assert.equal(watch.state.lists, 1);
    await press("lists");
    await until("the rows", () => shown === order.lines.length);
    assert.deepEqual([watch.state.lists, late.taking], [0, null]);
    // a load of the page's own that fails later brings nothing back
    globalThis.fetch = async () => new Response("", { status: 503 });
    try { await load(); } finally { globalThis.fetch = answer; }
    assert.equal(watch.state.lists, 0);
    // a refusal is the screen's to say
    order.lines.push(["L15", "15"]);
    await checked(() => news(late));
    assert.deepEqual(await applied(() => new Response("", { status: 403 })), [before + 1, 0]);
    watch.follows = watch.follows.filter((follow) => follow.vm !== one);
    watch.drop(late);
});

test("a screen shown twice takes the changes in both places, also in the dialog that is open over the page", async () => {
    vm.activeContainers.dialog.isShown = true;
    const dialog = await until("the dialog", () => { const at = vm.activeContainers.dialog.watchPart_; return at && at.live && vm.activeContainers.dialog; });
    const told = [];
    const [behind, over, other] = [{ $parent: vm }, { $parent: dialog }, { $parent: dialog }];
    pages["/apps/Twice/rows"] = pages["/apps/Data/rows"];
    // each loads as Apply asks it to, the last one last
    const follow = (one, name, names) => watch.follow(one, "/apps/Twice", ({ paths }) => { told.push([name, paths]); moqui.request("/apps/Twice/rows", { params: { of: name } }); }, names);
    follow(behind, "behind", ["rows"]);
    follow(over, "over", ["rows"]);
    follow(other, "other", ["files"]);
    await moqui.request("/apps/Twice/rows", { params: { of: "over" } });
    const part = Array.from(watch.parts.values()).find((one) => one.path === "/apps/Twice/rows");
    order.lines.push(["L12", "12"]);
    await checked(() => news(part));
    await press("lists");
    assert.deepEqual(told, [["behind", ["/apps/Twice/rows"]], ["over", ["/apps/Twice/rows"]]]);
    await until("the loads", () => /of=over/.test(part.ask.url) || (part.ask.body || {}).of === "over");
    assert.equal(Array.from(watch.parts.values()).filter((one) => one.path === "/apps/Twice/rows").length, 1);
    watch.follows = watch.follows.filter((one) => one.path !== "/apps/Twice/");
    watch.drop(part);
    vm.activeContainers.dialog.isShown = false;
    await settle();
});

test("of two that show the same path, the one that stays is watched with what it shows, whichever asked last", async () => {
    pages["/apps/Twins/rows"] = pages["/apps/Data/rows"];
    const parts = () => Array.from(watch.parts.values()).filter((one) => one.path === "/apps/Twins/rows");
    const loads = () => asked.filter((one) => one.path === "/apps/Twins/rows" && !one.check).length;
    const show = async (twins, count) => { vm.twins = twins; await until("the loads", () => loads() === count && !watch.flying.size); await settle(); };
    const [page, same, other] = [{ key: 1, of: "A" }, { key: 2, of: "A" }, { key: 3, of: "B" }];
    // both of one record: the first goes with a change that waits, and the other has both the part and the change
    await show([page], 1);
    await show([page, same], 2);
    const [part] = parts();
    order.lines.push(["L13", "13"]);
    await checked(() => news(part));
    await show([same], 2);
    assert.deepEqual([parts(), watch.ownerOf(part).of, watch.state.lists, twinsTook], [[part], "A", 1, []]);
    await press("lists");
    await until("the load", () => loads() === 3 && !watch.flying.size);
    assert.deepEqual(twinsTook.splice(0), [["A", ["/apps/Twins/rows"]]]);
    // one of another record goes, with the query of the last load: the page's own is asked for again
    await show([same, other], 4);
    assert.match(parts()[0].ask.url, /of=B/);
    await show([same], 5);
    assert.deepEqual([parts().length, twinsTook.splice(0)], [1, [["A", ["/apps/Twins/rows"]]]]);
    assert.match(parts()[0].ask.url, /of=A/);
    // both go with their page
    await show([same, other], 6);
    await show([], 6);
    await sleep(20);
    assert.deepEqual([parts(), loads(), twinsTook], [[], 6, []]);
});

test("a part the server holds nothing for is read again, and one shown long before it runs out", async () => {
    await checked(() => client.hear({ watch: "hold", member: "m3", expire: 15, missing: [part().id] }));
    assert.equal(watch.member, "m3");
    assert.equal(watch.state.notice === null || !!part().pending, true);
    const before = part().load;
    watch.used();
    later(14 * 60000);
    watch.usedAt = watch.now();
    watch.renew();
    await until("the renewal", () => part().load > before && !watch.checking);
    // a new socket: what is shown, and the last news heard
    const from = client.sent.length;
    client.states.forEach((fn) => fn("open"));
    const said = await until("live", () => client.sent[from]);
    assert.equal(said.heard, number);
    assert.deepEqual(said.scopes, [[part().id, part().load]]);
    // the socket gave up: tried again when the page is used
    client.open = false;
    watch.wokeAt = 0;
    watch.used();
    assert.equal(client.woken, 1);
    client.open = true;
});

test("a check without an answer is made again, and a part that ran out does not hold up one that changed", async () => {
    vm.data = true;
    const data = await until("its data", () => Array.from(watch.parts.values()).find((one) => one.path === "/apps/Data/rows" && one.live));
    watch.checking || await settle();
    if (watch.state.notice) await press("apply");
    order.name = "Ninth";
    down = 1;
    await checked(() => news(part()));
    assert.equal(watch.state.notice, null);
    assert.ok(part().due, "still to be looked at");
    // the page is not used for a while: what only ran out waits, what changed does not
    watch.usedAt = watch.now() - 10 * 60000;
    news(data, { changed: false, lapsed: true });
    data.due = 1;
    later(60000);
    watch.pump();
    await until("the notice", () => watch.state.notice);
    assert.equal(data.due, 1);
    // loaded again it has not run out any more
    await moqui.request("/apps/Data/rows");
    assert.deepEqual([data.lapsed, data.due], [false, 0]);
    watch.used();
    await press("apply");
    // what a screen that loads its own data shows is loaded again without asking, when a right ended
    order.lines.push(["L14", "14"]);
    const now = () => Array.from(watch.parts.values()).find((one) => one.path === "/apps/Data/rows");
    const before = taken.length;
    await checked(() => { watch.used(); news(now(), { changed: false, lapsed: true }); });
    assert.equal(watch.state.lists, 0);
    await until("the callback", () => taken.length > before);
    assert.deepEqual(taken.at(-1), ["/apps/Data/rows"]);
    vm.data = false;
    await settle();
});

test("people who have the record open too are shown, with who edits, and a chat with one or all", async () => {
    const person = (key, more) => Object.assign({ key, name: "Person " + key, username: "person." + key, outside: false, editing: false, chat: true, userId: key }, more);
    const others = (...people) => { here = { O1: { people, more: 0 } }; client.hear({ watch: "people", records: [["moqui.Order", "O1"]] }); };
    const shown = () => Array.from(document.querySelectorAll(".m-watch-person")).map((el) => Array.from(el.querySelectorAll(":scope > div > span, :scope > span")).map((one) => one.textContent).join(" "));
    const rooms = [];
    // who is there is a chip: no window comes by itself over what the user is about to press. An agent is not someone who has it open
    const agent = (key, more) => person(key, Object.assign({ agent: "Dev", section: "Tasks", username: null, chat: false, userId: null }, more));
    others(agent("a1", { name: null, own: true }));
    await until("the chip", () => button("people") && /1 agent here/.test(button("people").textContent));
    assert.equal(floats.find("watchPeople", ""), null);
    others(agent("a1", { name: null, own: true }), agent("a2"));
    await until("the other's", () => button("people") && /2 agents here/.test(button("people").textContent));
    assert.equal(floats.find("watchPeople", ""), null);
    await press("people");
    await until("the window", () => floats.find("watchPeople", "") && shown().length === 2);
    assert.match($(".m-watch-notice").textContent, /2 agents work on "Chairs for Ada"/);
    others();
    await until("nobody", () => !floats.find("watchPeople", ""));
    moqui.chat = { canShowRoom: () => true, showRoom: (id) => rooms.push(id) };
    input("name").focus();
    await settle();
    const had = document.activeElement;
    others(person("B", { editing: true }));
    await until("B's chip", () => button("people") && /1 other here/.test(button("people").textContent));
    assert.equal(floats.find("watchPeople", ""), null);
    assert.equal(document.activeElement, had, "the keys stay where they were");
    await press("people");
    await until("the window", () => floats.find("watchPeople", "") && shown().length);
    assert.deepEqual(shown(), ["Person B person.B editing"]);
    assert.match($(".m-watch-notice").textContent, /Someone else has "Chairs for Ada" open/);
    assert.equal(document.activeElement, had, "the keys stay where they were");
    assert.equal(button("chat-all"), null);
    await press("chat");
    await until("the room", () => rooms.length);
    assert.deepEqual(asked.find((one) => one.path === "/watchChat").params.userId, "B");
    // the chat is in the tray, where the window would lie: its chip stays
    assert.equal(floats.find("watchPeople", ""), null);
    await press("people");
    others(person("B"), person("C", { name: null, username: null, outside: true, chat: false, userId: null }), person("D"));
    await until("three", () => shown().length === 3);
    assert.equal(shown()[1], "Someone in another organization");
    assert.match($(".m-watch-notice").textContent, /3 others have "Chairs for Ada" open/);
    await press("chat-all");
    await until("the second room", () => rooms.length === 2);
    assert.equal(asked.filter((one) => one.path === "/watchChat")[1].params.userId, "");
    delete moqui.chat;

    // closed, it is a chip for that record, whoever comes
    await press("people");
    floats.close(floats.find("watchPeople", "").id);
    await settle();
    assert.equal(floats.find("watchPeople", ""), null);
    assert.match(button("people").textContent, /3 others here/);
    others(person("B"));
    await until("one", () => button("people") && /1 other here/.test(button("people").textContent));
    assert.equal(floats.find("watchPeople", ""), null);
    await press("people");
    assert.ok(floats.find("watchPeople", ""));
    client.hear({ watch: "people", records: [] });
    await settle();
    assert.equal(floats.find("watchPeople", ""), null);
    assert.equal(button("people"), null);
});

test("a page not in use asks who is there when it is used again", async () => {
    const count = () => asked.filter((one) => one.path === "/watchPeople").length;
    const before = count();
    watch.usedAt = watch.now() - 10 * 60000;
    client.hear({ watch: "people", records: [["moqui.Order", "O2"]] });
    await sleep(watch.LOOK + 80);
    assert.equal(count(), before);
    watch.used();
    await until("the question", () => count() === before + 1);
    client.hear({ watch: "people", records: [] });
});

test("the notice says who made the change", async () => {
    if (watch.state.notice) await press("apply");
    changedBy = { name: "Person B", username: "person.B", outside: false };
    order.name = "Tenth";
    await checked(() => news(part(), { records: [{ entity: "moqui.Order", id: "O1", by: "user" }] }));
    await until("the name", () => /Person B changed what this page shows/.test($(".m-watch-notice") ? $(".m-watch-notice").textContent : ""));
    await press("apply");
    assert.equal(watch.state.changer, "");
});

test("a number outside the lists is what they say too, but not one in a date, an address or a field that can be typed in", () => {
    const alike = (one, two) => watch.read(one).countless() === watch.read(two).countless();
    for (const [one, two] of [["<b>Open · 7</b>", "<b>Open · 12</b>"], ['<m-box title="Sub-items · 1 of 2 done">1,234.50 USD</m-box>', '<m-box title="Sub-items · 2 of 3 done">987.00 USD</m-box>'],
        ['<m-checkbox-set :checkbox-count="0" :checkbox-values="[]"></m-checkbox-set>', '<m-checkbox-set :checkbox-count="1" :checkbox-values="[\'A1\']"></m-checkbox-set>'],
        ['<q-tab label="Lines (3)"></q-tab><q-badge>3</q-badge>', '<q-tab label="Lines (4)"></q-tab><q-badge>4</q-badge>'],
        ['<m-number-card title="Open items" value="0"></m-number-card>', '<m-number-card title="Open items" value="1"></m-number-card>']]) assert.equal(alike(one, two), true, one);
    for (const [one, two] of [["<b>Open</b>", "<b>Closed</b>"], ["Due Dec 30", "Due Dec 31"], ["Due 30 December 2026", "Due 31 December 2026"], ["Due 2026-12-30", "Due 2026-12-31"], ["12/30", "12/31"], ["at 9:30", "at 9:45"],
        ["am 30.12.", "am 31.12."], ['<a href="/apps/Order?orderId=100">Next</a>', '<a href="/apps/Order?orderId=101">Next</a>'], ["-5", "5"],
        ...[["3", "4"]].map((pair) => pair.map((count) => `<m-form name="A" :fields-initial="{'count':'${count}'}"><m-text-line v-model="formProps.fields.count"></m-text-line></m-form>`))]) assert.equal(alike(one, two), false, one);
});

test("a row that comes in is the chip's with the counts beside its list, and the window's where a record of the page was changed", async () => {
    // a screen reader says what comes into a region that it knows
    const region = $(".m-watch-chips[role=status]");
    assert.deepEqual([region.childElementCount, region.getClientRects().length && region.getBoundingClientRect().height], [0, 0]);
    order.lines.push(["L9", "9"]);
    order.open = 4;
    await checked(() => news(part()));
    assert.deepEqual([watch.state.notice, watch.state.lists, region.isConnected && region.textContent.includes("Something changed")], [null, 1, true]);
    await press("lists");
    await until("the row", () => /Open · 4,/.test($("#open").textContent) && input("count_" + (order.lines.length - 1)));
    // of the record, or when it is not known what was changed
    for (const tell of [() => news(part(), { records: [{ entity: "Order", id: "O1", by: "user" }] }), () => client.hear({ watch: "hold", member: "m2", expire: 15, missing: [part().id] })]) {
        order.open++;
        await checked(tell);
        assert.equal(!!watch.state.notice, true);
        await press("apply");
    }
    order.due = "Dec 31";
    await checked(() => news(part()));
    assert.equal(!!watch.state.notice, true, "a date is no count");
    await press("apply");
});

test("a row that the user made in this tab is drawn in a list that has not shown it, and is not offered", async () => {
    await type("note", "typed beside it");
    order.lines.push(["L10", "10"]);
    order.open++;
    await checked(() => news(part(), { changed: false, own: true }));
    await until("the row", () => input("count_" + (order.lines.length - 1)));
    assert.deepEqual([watch.state.notice, watch.state.lists, input("note").value], [null, 0, "typed beside it"]);
    // it takes nothing with it that cannot be put back, and is then shown with what others change
    const loose = $("#loose");
    loose.value = "half a line";
    loose.dispatchEvent(new Event("input", { bubbles: true }));
    order.lines.push(["L11", "11"]);
    await checked(() => news(part(), { changed: false, own: true }));
    await sleep(30);
    assert.deepEqual([loose.isConnected, loose.value, watch.state.notice, watch.state.lists, part().pending], [true, "half a line", null, 0, null]);
    loose.value = "";
    await checked(() => news(part()));
    assert.equal(watch.state.lists, 1);
    await press("lists");
    await until("both rows", () => input("count_" + (order.lines.length - 1)));
});

test("another's change that comes with the user's own save is offered as any other; without one the page is drawn as it is now", async () => {
    const own = () => news(part(), { changed: false, own: true });
    const theirs = (load) => news(part(), { load, records: [{ entity: "moqui.Order", id: "O1", by: "user" }] });
    const [was, title] = [watch.HEAR, $("#title").textContent];
    assert.ok(HEAR >= 500 && HEAR <= 1000, "news of others come up to a second later");
    watch.HEAR = 60000;
    order.name = "Cancelled, do not ship";
    const { load, text } = part();
    await checked(own);
    await sleep(30);
    assert.deepEqual([$("#title").textContent, watch.state.notice, part().text === text, part().load > load], [title, null, true, true], "not shown, and not taken for seen");
    // the news of it are of the load that was shown
    theirs(load);
    assert.equal((await until("the notice", () => watch.state.notice)).by, "user", "and who it was");
    assert.equal($("#title").textContent, title);
    await press("apply");
    assert.equal($("#title").textContent, order.name);
    // told while the page is read again for the user's own
    order.name = "Cancelled twice";
    let go = null;
    hold = new Promise((resolve) => { go = resolve; });
    later(3 * 60000);
    const [before, at] = [checks(), part().load];
    own();
    await until("the check", () => checks() > before);
    theirs(at);
    hold = null;
    go();
    await until("the notice", () => watch.state.notice);
    await press("apply");
    assert.equal($("#title").textContent, "Cancelled twice");
    // nobody else's: drawn, though it is more than a list
    watch.HEAR = was;
    order.name = "My own words";
    await checked(own);
    await until("the page", () => $("#title").textContent === "My own words");
    assert.deepEqual([watch.state.notice, watch.state.lists], [null, 0]);
    // and in a screen that loads its data, or is sent as such
    for (const kind of [true, "package"]) {
        vm.data = kind;
        const data = await until("its data", () => Array.from(watch.parts.values()).find((one) => (kind === true ? one.path === "/apps/Data/rows" : one.kind === kind) && one.live));
        order.lines.push(["L12", "12"]);
        await checked(() => news(data, { changed: false, own: true }));
        await until("the rows", () => $("#data").textContent === String(order.lines.length));
        assert.deepEqual([watch.state.notice, watch.state.lists], [null, 0]);
        vm.data = false;
        order.lines.pop();
        await settle();
        taken.length = 0;
    }
});

test("the first row of a list is the chip's with what the page said without it, and the window's where another word of the page is another", async () => {
    const change = async (jobs, about) => { Object.assign(order, { jobs, about }); await checked(() => news(part())); };
    const said = () => [!!watch.state.notice, watch.state.lists];
    await change([], "<p>No jobs yet</p><p>Open</p>");
    await press("apply");
    await change(["J1"], "<p>Open</p>");
    assert.deepEqual(said(), [false, 1]);
    await press("lists");
    await change([], "<p>No jobs yet</p><p>Open</p>");
    assert.deepEqual(said(), [false, 1], "the last one goes");
    await press("lists");
    await change(["J1"], "<p>Cancelled, do not ship</p>");
    assert.equal(said()[0], true);
    await press("apply");
    // the rows that are in view stay where they are, as rows come above them
    await change(Array.from({ length: 90 }, (one, at) => "J" + (at + 1)), "");
    await press(watch.state.notice ? "apply" : "lists");
    // as in a browser that does not do so itself
    document.documentElement.style.overflowAnchor = "none";
    const row = (id) => Array.from(document.querySelectorAll("#Jobs .tr")).find((el) => el.querySelector("b").textContent === id);
    row("J40").scrollIntoView();
    const top = row("J40").getBoundingClientRect().top;
    await change(["J01", "J02", "J03"].concat(order.jobs), "");
    await press("lists");
    await until("the rows", () => row("J01"));
    await sleep(50);
    assert.ok(Math.abs(row("J40").getBoundingClientRect().top - top) < 2, row("J40").getBoundingClientRect().top + " was " + top);
    scrollTo(0, 0);
    document.documentElement.style.overflowAnchor = "";
});

// as the tests before left what was typed in the page
const nothingTyped = async () => {
    if (watch.state.conflictShow) { watch.choose("theirs"); await press("resolve"); }
    const lines = moqui.screenForms.find((one) => one.$attrs.name === "Lines");
    for (const name of watch.typedNames(lines)) await type(name, lines.fieldsOriginal[name]);
    await until("no question", () => !$(".q-dialog"));
};
test("after the chip was pressed by key the focus is in the row or the field it was in, else on the list, and never on a button", async () => {
    const jobs = async (...all) => { order.jobs = all; await checked(() => news(part())); };
    const approve = (id) => Array.from(document.querySelectorAll("#Jobs .tr")).find((el) => el.querySelector("b").textContent === id).querySelector("button");
    // the browser gives the click of a key that is down to the button with the focus
    const byKey = async (from) => {
        from.focus();
        button("lists").focus();
        await press("lists");
        await until("no chip", () => !button("lists"));
        await sleep(40);
        const at = document.activeElement;
        return at.matches(".tr") ? at.querySelector("b").textContent : at.name || at.id || at.tagName;
    };
    await nothingTyped();
    await jobs("J1", "J2");
    await press(watch.state.notice ? "apply" : "lists");
    await jobs("J0", "J1", "J2");
    assert.equal(await byKey(approve("J2")), "J2");
    await jobs("J0", "J1");
    assert.equal(await byKey(approve("J2")), "Jobs", "its row is gone");
    await jobs("J1");
    assert.equal(await byKey(input("note")), "note");
    assert.equal(asked.filter((one) => one.path === "/approve").length, 0);
    order.jobs = null;
    order.about = "";
    await checked(() => news(part()));
    await press(watch.state.notice ? "apply" : "lists");
});

test("a dialog of a row that is open is open again on the page made anew where its record is, and one of an entry that only its number tells is closed", async () => {
    await nothingTyped();
    const jobs = async (...all) => { order.jobs = order.entries = all; await checked(() => news(part())); await press(watch.state.notice ? "apply" : "lists"); };
    const open = () => Array.from(document.querySelectorAll(".q-dialog .job"), (el) => el.textContent).join();
    await jobs("J1", "J2");
    const after = [];
    for (const of of ["Job_1", "Note_1"]) {
        vm.activeContainers[of].show();
        await until("the dialog", () => open() === "J2");
        await jobs("J0", "J1", "J2");
        await sleep(80);
        after.push(open());
        Object.values(vm.activeContainers).forEach((one) => { if (/^(Job|Note)_/.test(one.id)) one.isShown = false; });
        await until("the page alone", () => !$(".q-dialog"));
        await jobs("J1", "J2");
    }
    assert.deepEqual(after, ["J2", ""]);
    // the user's own row, which nobody is in a hurry for, waits until it is closed
    vm.activeContainers.Job_1.show();
    const own = await until("the dialog", () => $(".q-dialog .job"));
    order.jobs = ["J0", "J1", "J2"];
    await checked(() => news(part(), { changed: false, own: true }));
    await sleep(300);
    assert.deepEqual([own.isConnected, $("#Jobs b").textContent, watch.state.lists], [true, "J1", 0]);
    vm.activeContainers.Job_1.isShown = false;
    await until("the row", () => $("#Jobs b").textContent === "J0");
    [order.jobs, order.entries] = [null, []];
    await checked(() => news(part()));
    await press(watch.state.notice ? "apply" : "lists");
});

test("Apply takes also what the same change made of another part, which is looked at a little later", async () => {
    vm.data = true;
    const data = await until("its data", () => Array.from(watch.parts.values()).find((one) => one.path === "/apps/Data/rows" && one.live));
    const both = async (then) => {
        order.name += "!";
        order.lines.push(["L" + (20 + order.lines.length), "1"]);
        later(3 * 60000);
        const scope = (one) => ({ scope: one.id, load: one.load, changed: true, own: false, lapsed: false, documents: [], records: [{ entity: "moqui.Order", id: "O1", by: "user" }] });
        client.hear({ watch: "news", number: ++number, scopes: [scope(part()), scope(data)] });
        data.due = watch.now() + 60000;
        await until("the notice", () => watch.state.notice);
        assert.equal(!!data.told, true);
        await then();
        await press("apply");
        await sleep(80);
    };
    const shows = () => [$("#title").textContent === order.name, $("#data").textContent === String(order.lines.length), !!watch.state.notice, watch.state.lists];
    await both(() => {});
    assert.deepEqual(shows(), [true, true, false, 0]);
    // what another change made of it too is said as ever
    await both(() => { news(data); data.due = watch.now() + 60000; });
    assert.deepEqual(shows(), [true, false, true, 0]);
    await press("apply");
    vm.data = false;
    await settle();
});

test("what ran out is read again without a word, and drawn when it is another", async () => {
    const lapse = (extra) => { watch.used(); news(part(), Object.assign({ changed: false, lapsed: true }, extra)); };
    const quiet = (why) => assert.deepEqual([watch.state.notice, watch.state.lists, watch.state.conflictShow, !!$(".m-watch-notice")], [null, 0, false, false], why);
    await nothingTyped();
    const title = $("#title");
    await checked(lapse);
    quiet("nothing is another");
    assert.equal($("#title"), title, "nor drawn");
    // with a change of another's in one, and with one that was offered before
    await type("note", "still here");
    order.name = "Without a word";
    await checked(() => lapse({ changed: true, records: [{ entity: "Order", id: "O1", by: "user" }] }));
    await until("the page", () => $("#title").textContent === "Without a word");
    quiet("drawn at once");
    assert.equal(input("note").value, "still here");
    order.name = "Offered";
    await checked(() => news(part()));
    assert.equal(!!watch.state.notice, true);
    await checked(lapse);
    await until("the page", () => $("#title").textContent === "Offered");
    quiet("offered no more");
    // while the user moves something it waits; what has no form to go to is offered to be copied
    const loose = $("#loose");
    loose.value = "a loose end";
    loose.dispatchEvent(new Event("input", { bubbles: true }));
    order.name = "After the drag";
    // the browser gives the pointer up when it drags for the page
    await checked(() => {
        lapse();
        [new PointerEvent("pointerdown", { bubbles: true }), new Event("dragstart", { bubbles: true }), new PointerEvent("pointercancel", { bubbles: true })].forEach((event) => document.body.dispatchEvent(event));
    });
    await sleep(150);
    assert.equal($("#title").textContent, "Offered");
    quiet("not said either");
    // its end may not be told of: the browser has no other event of the pointer while it drags
    later(2 * 60000);
    assert.equal(watch.isBusy(), true);
    document.body.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, screenX: 1, screenY: 1 }));
    assert.equal(watch.isBusy(), false);
    await until("the page", () => $("#title").textContent === "After the drag");
    await until("the text", () => watch.state.lost.length);
    assert.deepEqual([watch.state.lost.map((item) => item.text), watch.state.notice], [["a loose end"], null]);
    await press("resolve");
});

test("what ran out in a page not in use waits until it is used, also when the server names it as missing", async () => {
    const before = checks();
    watch.usedAt = watch.now() - 10 * 60000;
    order.name = "Nobody looked";
    news(part(), { changed: false, lapsed: true });
    client.hear({ watch: "hold", member: "m2", expire: 15, missing: [part().id] });
    part().due = watch.now();
    watch.pump();
    await sleep(60);
    assert.equal(checks(), before);
    watch.used();
    await until("the page", () => $("#title").textContent === "Nobody looked");
    assert.equal(watch.state.notice, null);
});

test("what the user may not see any more goes, and is not asked for again", async () => {
    await type("note", "what I had typed");
    refusals["/apps/Order.qvt"] = [403, "Error: SCREEN_REFUSED: You may not see this order"];
    await checked(() => { watch.used(); news(part(), { changed: false, lapsed: true }); });
    await until("the words of the server", () => /You may not see this order/.test($("[role=alert]") ? $("[role=alert]").textContent : ""));
    assert.deepEqual([!!$("#title"), watch.state.notice], [false, null]);
    // it waits to be shown, also when something else is drawn meanwhile
    vm.activeContainers.dialog.isShown = true;
    const dialog = await until("the dialog", () => { const at = vm.activeContainers.dialog.watchPart_; return at && at.live && at; });
    order.status = "Drawn meanwhile";
    news(dialog);
    await until("the change", () => watch.state.notice);
    await press("apply");
    vm.activeContainers.dialog.isShown = false;
    await until("the page alone", () => !$(".q-dialog"));
    later(5000);
    watch.settle();
    assert.deepEqual(watch.state.lost.map((item) => item.text), ["what I had typed"]);
    await press("resolve");
    await until("the last word", () => !client.last().scopes.length);
    const before = checks();
    if (part()) { client.hear({ watch: "hold", member: "m2", expire: 15, missing: [part().id] }); later(60000); watch.pump(); }
    await sleep(40);
    assert.equal(checks(), before);
    // as a page opened now
    delete refusals["/apps/Order.qvt"];
    vm.activeContainers.page.reload();
    await until("the page", () => $("#title") && part().live && !part().refused);
    order.note = "";
});

// ---- looks by the clock: what the server says it cannot tell of (hold's look) ----

const clocked = (seconds) => client.hear({ watch: "hold", member: "m2", expire: 15, missing: [], look: seconds ? { [part().id]: seconds } : undefined });
// the time of the next look has come, or of the second one that a difference asks for
const glanced = async (ms) => {
    const before = checks();
    later(ms || 90000);
    watch.used();
    watch.pump();
    await until("a look", () => checks() > before && !watch.checking);
    await settle();
};
const quiet = async (why) => { const before = checks(); watch.pump(); await sleep(40); assert.equal(checks(), before, why); };
const shows = () => [watch.state.notice, watch.state.lists, !!part().pending];

test("a list the server cannot tell of is looked at by the clock, which leaves no trace when nothing is another", async () => {
    clocked(120);
    assert.equal(part().lookAt - part().at, 90000, "from three quarters of the time on, by chance");
    await type("note", "half a sen");
    input("note").setSelectionRange(2, 4);
    const [title, field, y] = [$("#title"), input("note"), scrollY];
    const seen = new MutationObserver(() => null);
    seen.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
    later(80000);
    await quiet("not before its time");
    // a stamp that a form sends is left to the news of it
    order.stamp = "clock";
    await glanced(10000);
    assert.deepEqual(seen.takeRecords().map((one) => one.type + " " + one.target.nodeName), []);
    seen.disconnect();
    assert.deepEqual([$("#title") === title, document.activeElement === field, field.value, field.selectionStart, field.selectionEnd, scrollY], [true, true, "half a sen", 2, 4, y]);
    assert.deepEqual(shows(), [null, 0, false]);
    assert.equal(part().lookAt - part().at, 90000);
});

test("what the clock finds beside the lists is not told, and is there for the news of it that come later", async () => {
    const shown = part().from;
    order.name = "Named elsewhere";
    await glanced();
    assert.deepEqual(shows(), [null, 0, false]);
    assert.ok(part().load > shown);
    // the server had it for the load before
    await checked(() => client.hear({ watch: "news", number: ++number, scopes: [{ scope: part().id, load: shown, changed: true, own: false, lapsed: false, documents: [], records: [] }] }));
    assert.equal(!!watch.state.notice, true);
    await press("apply");
    await until("the name", () => $("#title").textContent === "Named elsewhere");
    assert.equal(input("note").value, "half a sen");
});

test("a row that the clock finds is the chip's once it is seen twice, and goes with it", async () => {
    const row = () => input("count_" + (order.lines.length - 1));
    order.lines.push(["L30", "30"]);
    await glanced();
    assert.deepEqual(shows(), [null, 0, false], "seen once");
    await glanced(1000);
    assert.deepEqual([shows(), !!row()], [[null, 1, true], false], "nothing is drawn unasked");
    // someone took it back
    order.lines.pop();
    await glanced();
    assert.deepEqual(shows(), [null, 0, false]);
    // with a value beside it, of which the chip says nothing: the news of that do
    order.lines.push(["L31", "31"]);
    order.name = "And named again";
    await glanced();
    await glanced(1000);
    assert.deepEqual(shows(), [null, 1, true]);
    await checked(() => news(part(), { records: [{ entity: "Order", id: "O1", by: "user" }] }));
    assert.equal(!!watch.state.notice, true);
    await press("apply");
    await until("the row", row);
    assert.deepEqual([$("#title").textContent, input("note").value], ["And named again", "half a sen"]);
    // what waits is taken as it is by then
    order.lines.push(["L32", "32"]);
    await glanced();
    await glanced(1000);
    order.lines.push(["L33", "33"]);
    await glanced();
    await press("lists");
    await until("both rows", row);
    assert.deepEqual(shows(), [null, 0, false]);
});

test("the clock's looks raise no wait, and are of a page that is used and seen, while nothing is saved", async () => {
    const { step, checkedAt } = part();
    for (let at = 0; at < 10; at++) await glanced();
    assert.deepEqual([part().step, part().checkedAt], [step, checkedAt]);
    news(part());
    assert.ok(part().due <= watch.now() + watch.LOOK, "at once");
    await until("the check", () => !part().due && !watch.checking);
    // not in use, and then out of sight
    later(90000);
    watch.usedAt = watch.now() - 6 * 60000;
    await quiet("nobody uses it");
    const { visible } = watch;
    watch.usedAt = watch.now();
    watch.visible = () => false;
    await quiet("nobody sees it");
    watch.visible = visible;
    // a card that is dragged, or dropped and waiting to be saved
    const { underWay } = moqui.inPlace;
    moqui.inPlace.underWay = () => true;
    await quiet("a row is moved");
    moqui.inPlace.underWay = underWay;
    // a save on its way, which the answer may lack
    const answer = globalThis.fetch;
    let done;
    globalThis.fetch = (url, init) => (init.method === "POST" ? new Promise((resolve) => { done = () => resolve(new Response("{}")); }) : answer(url, init));
    try {
        const saved = moqui.request("/apps/slow", { method: "POST" });
        await quiet("a save is on its way");
        done();
        await saved;
    } finally { globalThis.fetch = answer; }
    await glanced(1000);
    assert.deepEqual(shows(), [null, 0, false]);
    // one that came and went during the look, whose answer may be of before it
    order.lines.push(["L40", "40"]);
    await glanced();
    let go;
    hold = new Promise((resolve) => { go = resolve; });
    const before = checks();
    later(1000);
    watch.pump();
    await until("the look", () => checks() > before);
    await moqui.request("/apps/slow", { method: "POST" });
    hold = null;
    go();
    await until("its answer", () => !watch.checking);
    assert.deepEqual(shows(), [null, 0, false], "not by that look");
    await glanced(15000);
    assert.deepEqual(shows(), [null, 1, true]);
    order.lines.pop();
    await glanced();
    assert.deepEqual(shows(), [null, 0, false]);
});

test("a list that is another each time is not told, and the clock lets it be", async () => {
    const [page, lines] = [pages["/apps/Order.qvt"], order.lines];
    let count = 0;
    pages["/apps/Order.qvt"] = () => { order.lines = lines.concat([["L99", String(++count)]]); return page(); };
    for (let at = 0; at < 3; at++) {
        await glanced();
        await glanced(1000);
        assert.deepEqual(shows(), [null, 0, false]);
    }
    later(200000);
    await quiet("looked at no more");
    Object.assign(pages, { "/apps/Order.qvt": page });
    order.lines = lines;
    vm.activeContainers.page.reload();
    await until("the page anew", () => part() && part().live && part().restless === 0);
    clocked(120);
    assert.ok(part().lookAt, "loaded again it is looked at again");
});

test("a page that writes as it is made keeps the load that the server holds, and no change is told", async () => {
    const { load } = part();
    marks["/apps/Order.qvt"] = "refused";
    await glanced();
    assert.deepEqual([part().load, part().refused, part().lookAt], [load, false, 0]);
    await sleep(40);
    assert.deepEqual(client.last().scopes.find(([id]) => id === part().id), [part().id, load]);
    // nor can it be registered again before it runs out: it is named no more, as the server would take it for one that it has nothing for
    later(14 * 60000);
    watch.usedAt = watch.now();
    watch.renew();
    await until("the renewal", () => part().refused && !watch.checking);
    await until("the last word", () => !client.last().scopes.some(([id]) => id === part().id));
    assert.deepEqual(shows(), [null, 0, false]);
    delete marks["/apps/Order.qvt"];
    vm.activeContainers.page.reload();
    await until("the page anew", () => part().live && !part().refused);
    clocked(0);
    assert.equal(part().lookAt, 0);
});

test("what counts as another list", () => {
    // which has none is not looked at: the data of a frame around other screens, not a list with nothing in it, nor a page that may show one later
    const isLookedAt = (kind, text) => !!watch.glanceAt({ kind, text, lookAt: 1, pending: null });
    assert.deepEqual([isLookedAt("package", "{}"), isLookedAt("package", '{"rows":[]}'), isLookedAt("data", '{"count":3}'), isLookedAt("list", "[]"), isLookedAt("screen", "<p>None</p>")], [false, true, false, true, true]);
    const differ = (kind, one, two) => watch.listsDiffer({ kind }, one, 0, two, 0);
    const list = (title, ...rows) => `<h1>${title}</h1><div class="q-table__container">${rows.map((row) => "<p>" + row + "</p>").join("")}</div>`;
    assert.deepEqual([differ("screen", list("A", 1), list("A", 1)), differ("screen", list("A", 1), list("A", 1, 2)), differ("screen", list("A", 1), list("B", 1, 2)), differ("screen", list("A", 1), list("B", 1))],
        ["", "list", "page", ""]);
    // the entries of a section-iterate, one of which came or went, and a value that is another
    const entries = (...all) => "<h1>Notes</h1>" + all.map((one) => `<div><b>${one}</b><p>said</p></div>`).join("");
    assert.deepEqual([differ("screen", entries("a", "b"), entries("a", "c", "b")), differ("screen", entries("a", "b"), entries("b")), differ("screen", entries("a", "b"), entries("a", "c"))], ["list", "list", ""]);
    const data = (rows, name) => JSON.stringify({ rows, name, days: [1, 2] });
    for (const kind of ["data", "package"])
        assert.deepEqual([differ(kind, data([{ id: 1 }], "a"), data([{ id: 1 }, { id: 2 }], "a")), differ(kind, data([], "a"), data([{ id: 1 }], "b")), differ(kind, data([{ id: 1 }], "a"), data([{ id: 1 }], "b"))], ["list", "page", ""]);
});

test("a load given up as its answer comes is on its way no more", async () => {
    const answer = globalThis.fetch;
    const broken = { ok: true, status: 200, headers: new Headers(), text: async () => { throw new DOMException("given up", "AbortError"); } };
    globalThis.fetch = async () => broken;
    try { await assert.rejects(moqui.request("/apps/Order.qvt", { watch: watch.part({ watchPart_: null }, "screen", vm) }), (err) => err.aborted === true && err.status === 0); }
    finally { globalThis.fetch = answer; }
    assert.equal(watch.flying.size, 0);
});

test("turned off, no request names the tab and nothing is said", async () => {
    watch.stop();
    assert.deepEqual(client.last().scopes, []);
    await moqui.request("/apps/options");
    assert.equal(asked[asked.length - 1].tab, null);
    assert.deepEqual(moqui.tabHeaders(), {});
});
