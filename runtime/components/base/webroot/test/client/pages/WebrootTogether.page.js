/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// A form filled in together: two pages of it come to the same values whatever order they type and hear in, what one types is
// never the other's own, and a save is everyone's.
"use strict";
const { watch, together, floats } = moqui;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const settle = () => settled();
const until = async (what, fn) => {
    for (let i = 0; i < 300; i++) { const found = fn(); if (found) return found; await sleep(10); }
    throw new Error("waited for " + what);
};
const $ = (selector) => document.querySelector(selector);

const KEY = "00000000000000aa";
const RECORD = "moqui.Order O1";
const FIELDS = { name: "text", count: "number", kind: "choice", part: "choice", wood: "choice", at: "instant YYYY-MM-DD HH:mm", day: "date YYYY-MM-DD", note: "long" };

// The server's room: one value a field, the last one set, in the order they came (notws/form.rs).
const room = {
    // saved: what each field was saved with; arrived: the last change of each field by who made it; id: which draft it is; old: whether
    // the page is older than the record (undefined: not said)
    // of a longer text: its versions, the last number of each page that is in it, and what the record has as far as is known
    id: 1, clock: 0, draft: {}, saved: {}, members: new Map(), log: [], texts: {}, arrived: {}, numbers: {}, record: {},
    anew() { this.id++; Object.assign(this, { draft: {}, saved: {}, texts: {}, arrived: {}, numbers: {}, record: {} }); },
    reset() { this.anew(); this.clock = 0; this.members.clear(); this.log = []; },
    arrives(mark, field, no) { this.arrived[mark] = Object.assign({}, this.arrived[mark], { [field]: no }); },
    tell(except, message) { this.members.forEach((tell, mark) => { if (mark !== except) tell(message); }); },
    peers() { this.members.forEach((tell, mark) => tell({ form: "peers", peers: Array.from(this.members.keys()).filter((one) => one !== mark).map((one) => [one, this.focus && this.focus[one] || ""]) })); },
    take(mark, tell, message) {
        this.log.push([mark, message]);
        const { form, field, value, no } = message;
        if (form === "join") {
            this.members.set(mark, tell);
            tell({ form: "joined", mark, fields: FIELDS, values: JSON.parse(JSON.stringify(this.draft)), saved: Object.keys(this.saved), kept: JSON.parse(JSON.stringify(this.saved)), peers: [], saving: null,
                arrived: this.arrived[mark] || null, draft: String(this.id), old: this.old });
            this.peers();
        } else if (!this.members.has(mark)) tell({ form: "left", why: "gone" });
        else if (this.deaf) return;
        else if (form === "set" && (message.line || message.base)) this.long(mark, tell, message);
        else if (form === "set") {
            const version = ++this.clock + "-0";
            this.draft[field] = [value, version];
            delete this.saved[field];
            this.arrives(mark, field, no);
            tell({ form: "ack", field, no, version });
            this.tell(mark, { form: "set", field, value, version, by: mark });
        } else if (form === "saving") this.tell(mark, { form: "saving", by: mark });
        else if (form === "saved") {
            Object.entries(message.fields).forEach(([name, version]) => { if (this.draft[name] && parseInt(this.draft[name][1], 10) <= parseInt(version, 10)) { this.saved[name] = this.draft[name]; delete this.draft[name]; } });
            this.tell(mark, { form: "saved", ok: message.ok, by: mark, fields: message.fields });
        } else if (form === "leave") { this.members.delete(mark); this.peers(); }
        else if (form === "focus") { this.focus = Object.assign({}, this.focus, { [mark]: field }); this.peers(); }
    },
    // A longer text: what is new in the page's is put where it belongs now (moqui-collab form/long.rs, whose rules are more).
    long(mark, tell, { field, no, base, edit, line, shows, saved }) {
        const [held, put] = [this.draft[field] || this.saved[field], (text, edits) => edits.reduce((now, [at, out, what]) => now.slice(0, at) + what + now.slice(at + out), text)];
        const answer = (more) => tell(Object.assign({ form: "ack", field, no }, more));
        if (this.refuses || (edit && edit.length > 300)) { answer({ refused: true }); return; }
        if (base && this.texts[base] === undefined) { answer({ again: true }); return; }
        const items = base ? [{ name: base, text: this.texts[base] }, { name: no, text: put(this.texts[base], edit) }] : [];
        (line || []).forEach(([name, what, flags]) => items.push({ name, flags: flags || "", text: typeof what === "string" ? what : put(items[items.length - 1].text, what) }));
        const last = items[items.length - 1].text;
        const record = this.old || shows === undefined ? undefined : typeof shows === "number" ? items[shows].text : shows;
        if (!held && record === undefined && items.length === 1) { answer({ version: "0-0", shown: false }); return; }
        const first = record === undefined ? items[0].text : record;
        const was = this.record[field] === undefined ? first : this.record[field];
        const own = items.some((one) => /p/.test(one.flags) && one.text === record);
        let now = !held ? first : record === undefined || own ? held[0] : together.merge(was, record, held[0]);
        const isKnown = ({ name }) => (typeof name === "number" ? name <= ((this.numbers[mark] || {})[field] || 0) : this.texts[name] !== undefined);
        let at = items.length - 1;
        while (at > 0 && !isKnown(items[at])) at--;
        for (; at < items.length - 1; at++) now = together.merge(items[at].text, items[at + 1].text, now);
        this.numbers[mark] = Object.assign({}, this.numbers[mark], { [field]: no });
        if (record !== undefined) this.record[field] = record;
        else if (saved !== undefined && !this.old) this.record[field] = items.filter((one) => /p/.test(one.flags)).pop().text;
        const [is, before] = [this.record[field] === now, held && held[0]];
        const version = held && now === before && (is || this.draft[field]) ? held[1] : ++this.clock + "-0";
        this.texts[version] = now;
        const wasUnsaved = !!this.draft[field];
        delete this.draft[field];
        delete this.saved[field];
        this[is ? "saved" : "draft"][field] = [now, version];
        answer(Object.assign({ version, shown: record !== undefined }, now === last ? {} : { value: now }));
        if (now !== before) this.tell(mark, { form: "set", field, value: now, version, by: mark });
        if (is && wasUnsaved) this.tell(null, { form: "saved", ok: true, by: mark, own: false, fields: { [field]: version } });
    }
};

// the test's own, before the page gets a stand-in
const script = fetch("/js/WebrootTogether.js").then((found) => found.text());

test("two pages come to the same values, whatever order they type and hear in", async () => {
    const source = await script;
    // a number in sequence that looks like chance, the same each run
    let seed = 7;
    const chance = (below) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % below; };
    const pages = ["a", "b", "c"].map((mark) => {
        const page = { mark, out: [], in: [], listeners: [] };
        const stub = { on: true, tab: "tab-" + mark, now: () => 0, visible: () => true, partOf: () => null, control: () => null, state: { people: [], conflicts: [] }, formNow: (form) => form, textOf: () => "", drawPeople() {}, offered() {},
            typedNames: (form) => Object.keys(form.fields).filter((name) => form.fields[name] !== form.fieldsOriginal[name] && !(form.watchAuto_ && form.watchAuto_[name] === form.fields[name])),
            saved(form, values) { Object.assign(form.fieldsOriginal, values); }, conflict(form, name) { page.asked = name; },
            client: { isOpen: () => true, registerListener(topic, fn) { page.listeners.push(fn); }, onState() {}, send(message) { page.out.push(JSON.parse(JSON.stringify(message))); } } };
        const root = { moqui: { watch: stub, t: (text) => text, thousandSeparator: ",", decimalSeparator: "." }, Vue };
        new Function("globalThis", source)(root);
        page.together = root.moqui.together;
        page.form = { coEdit: KEY + " " + RECORD, fields: { name: "", kind: null, note: "first, last." }, fieldsOriginal: { name: "", kind: null, note: "first, last." } };
        page.together.start();
        page.together.add(page.form);
        page.together.begin(RECORD);
        page.set = (name, value) => { page.form.fields[name] = value; page.together.changed(page.form); };
        page.flush = () => page.together.shares.forEach((share) => page.together.flush(share));
        // one frame to the server, or one from it
        page.step = (way) => {
            if (way && page.out.length) room.take(mark, (message) => page.in.push(message), page.out.shift());
            else if (!way && page.in.length) { const message = page.in.shift(); page.listeners.forEach((fn) => fn(Object.assign({ tab: stub.tab, key: KEY }, message))); page.together.changed(page.form); }
        };
        return page;
    });
    const words = ["first", "last"];
    for (let round = 0; round < 1500; round++) {
        const page = pages[chance(3)];
        const act = chance(10);
        if (act < 2) page.set("name", "text" + chance(5));
        else if (act === 2) {
            // a word at the start of another, or at the end
            const text = page.form.fields.note;
            const starts = Array.from(text.matchAll(/\w+/g), (found) => found.index);
            const [at, word] = [starts[chance(starts.length + 1)], page.mark + round];
            page.set("note", at === undefined ? text + " " + word : text.slice(0, at) + word + " " + text.slice(at));
            words.push(word);
        }
        else if (act === 3) page.set("kind", ["x", "y", null][chance(3)]);
        else if (act < 6) page.flush();
        else page.step(act < 8);
    }
    for (let round = 0; round < 5000 && pages.some((page) => page.in.length || page.out.length || round < 3); round++) pages.forEach((page) => { page.flush(); page.step(true); page.step(false); });
    pages.forEach((page) => page.together.leave(Array.from(page.together.shares.values())[0]));
    const [a, b, c] = pages.map((page) => page.form.fields);
    assert.deepEqual(b, a);
    assert.deepEqual(c, a);
    assert.equal(a.name, room.draft.name[0]);
    assert.equal(a.note, room.draft.note[0]);
    assert.ok(words.length > 100, "words typed: " + words.length);
    assert.deepEqual(a.note.match(/\w+/g).sort(), words.slice().sort(), "every word is there, once");
    assert.ok(room.log.length > 100, "they did type: " + room.log.length);
    assert.ok(pages.every((page) => !page.asked), "nobody is asked about what they typed together");
    room.reset();
});

test("what two made of one text is put together: each change where it belongs, and nothing twice", () => {
    const { merge } = together;
    const base = "The quick brown fox jumps over the lazy dog.";
    [
        ["The very quick brown fox jumps over the lazy dog.", "The quick brown fox jumps over the lazy cat.", "The very quick brown fox jumps over the lazy cat."],
        // both changed the ends, and what lies between is there once
        ["A quick brown fox jumps over the lazy dog!", "The quick red fox jumps over a lazy dog.", "A quick red fox jumps over a lazy dog!"],
        // in one word, and one into what the other took out
        ["The quick brown fox jumped over the lazy dog.", "The quick brown fox jumps over the lazy dogs.", "The quick brown fox jumped over the lazy dogs."],
        ["The quick brown fox really jumps over the lazy dog.", "The quick dog.", "The quick really dog."],
        ["The dog.", "The quick brown fox jumps over the lazy old dog.", "The old dog."],
        ["", base + " More.", "More."],
        [base, base + "x", base + "x"],
        ["The quick brown \u{1F98A} jumps over the lazy dog.", "The quick brown fox jumps over the lazy \u{1F436}.", "The quick brown \u{1F98A} jumps over the lazy \u{1F436}."]
    ].forEach(([mine, theirs, all]) => assert.equal(merge(base, mine, theirs), all));
    // a long text changed at its start and its end by one, in its middle by the other
    const lines = Array.from({ length: 3000 }, (_, at) => "line " + at + " of the text");
    const [mine, theirs, both] = [lines.slice(), lines.slice(), lines.slice()];
    mine[1] = both[1] = "mine"; mine[2998] = both[2998] = "mine too"; theirs[1500] = both[1500] = "theirs";
    const began = performance.now();
    assert.equal(merge(lines.join("\n"), mine.join("\n"), theirs.join("\n")), both.join("\n"));
    assert.ok(performance.now() - began < 1000, "in " + (performance.now() - began) + " ms");
    // both put the same long text, and one much more after it
    const long = lines.join(" ");
    assert.equal(merge("old", long, long + " more".repeat(700)), long + " more".repeat(700));
});

// ---- the page ----

const saves = [];
let answer = null;
// the page when it is looked at, for the tests that have it as a part (asPart)
let screen = null;
// the woods a search offers: a page of two, and the one that is asked for by its key; ebony is not for this user
const woods = { a1: "Alder", b2: "Beech", z9: "Zebrawood" };
const searches = [];
const options = { chair: ["oak", "ash"], table: ["pine"] };
globalThis.fetch = async (url, init) => {
    const path = new URL(url, location.href).pathname;
    const json = (body) => new Response(JSON.stringify(body), { headers: { "Content-Type": "application/json" } });
    if (path === "/watchPeople") return json({ recordList: [{ entity: "moqui.Order", id: "O1", more: 0, people: [{ key: 1, mark: "bob", name: "Bob B", username: "bob", editing: true, chat: false }] }] });
    if (path === "/screen") return screen();
    if (path === "/parts") return json(options[new URLSearchParams(String(init.body)).get("kind")].map((value) => ({ value, label: value })));
    if (path === "/woods") {
        const asked = Object.fromEntries(new URLSearchParams(String(init.body)));
        searches.push(asked);
        return json(Object.keys(woods).filter((key, at) => (asked.term ? woods[key].toLowerCase().includes(asked.term) : at < 2) || key === asked.selected).map((value) => ({ value, label: woods[value] })));
    }
    if (path === "/save") {
        saves.push(Object.fromEntries(init.body));
        return new Promise((resolve) => { answer = (body) => resolve(json(body || {})); });
    }
    return json({});
};
const client = {
    listeners: [], states: [], open: true,
    send(message) { if (message.form) { const sent = JSON.parse(JSON.stringify(message)); room.take("me", (told) => this.listeners.forEach((fn) => fn(Object.assign({ tab: watch.tab, key: KEY }, JSON.parse(JSON.stringify(told))))), sent); } return true; },
    registerListener(topic, fn) { this.listeners.push(fn); },
    onState(fn) { this.states.push(fn); },
    isOpen() { return this.open; },
    hear(message) { this.listeners.forEach((fn) => fn(Object.assign({ tab: watch.tab, key: KEY }, message))); }
};
watch.random = () => 0;
// what comes together is waited for only a little, and dialogs open at once
Object.assign(watch, { SAY: 15, LOOK: 20, HEAR: 20, ASK: 15 });
together.TYPED = 25;
// what the page of these tests shows was loaded once, as no part of a screen (asPart)
const { loadOf } = together;
together.loadOf = (share) => (share.form && !watch.partOf(share.form.vm) ? 1 : loadOf(share));
Quasar.QDialog.props.transitionDuration.default = 0;
// until what is typed by now is sent; a long text goes later by a 32nd of its length
const allSent = (length) => sleep(together.TYPED + 30 + (length || 0) / 32);
const host = document.createElement("div");
document.body.appendChild(host);
const line = (name, label) => `<m-text-line name="${name}" label="${label}" v-model="formProps.fields.${name}" :fields="formProps.fields"></m-text-line>`;
const app = Vue.createApp({
    data: () => ({ screenContexts: [], appRootPath: "", moquiSessionToken: "t", loading: 0, activeContainers: {}, notificationClient: client, labels: {}, shown: true, wooden: true, first: { orderId: "O1", name: "First", count: "1,200.5", kind: "chair", part: "oak", wood: "a1", at: "2026-12-24 09:00", day: "", note: "one two three", own: "" } }),
    methods: { getCsrfToken() {}, addNotify() {}, addContainer() {}, removeContainer() {}, hideContainer() {}, reloadContainer() {}, setUrl() {} },
    template: `<m-form v-if="shown" name="Edit" action="/save" co-edit="${KEY} ${RECORD}" :fields-initial="first" v-slot="formProps">` +
        line("name", "Name") + line("count", "Count") + line("own", "Own note") + line("at", "At") +
        `<m-date-time name="day" type="date" format="YYYY-MM-DD" label="Day" v-model="formProps.fields.day" :fields="formProps.fields"></m-date-time>
        <m-text-area name="note" label="Note" v-model="formProps.fields.note" :fields="formProps.fields"></m-text-area>` +
        `<m-drop-down name="kind" label="Kind" v-model="formProps.fields.kind" :fields="formProps.fields" :options="[{value:'chair',label:'Chair'},{value:'table',label:'Table'}]"></m-drop-down>
        <m-drop-down name="part" label="Part" v-model="formProps.fields.part" :fields="formProps.fields" options-url="/parts" :depends-on="{kind:'kind'}" options-load-init :options="[]"></m-drop-down>
        <m-drop-down v-if="wooden" id="wood" name="wood" label="Wood" v-model="formProps.fields.wood" :fields="formProps.fields" options-url="/woods" server-search allow-empty :server-min-length="0" :options-parameters="{selected:'a1'}" :options="[{value:'a1',label:'Alder'}]"></m-drop-down>
        <q-btn type="submit" id="save">Save</q-btn></m-form><m-float-layer></m-float-layer><m-watch-layer></m-watch-layer>`
});
app.use(Quasar, { plugins: moqui.qvt.quasarPlugins(Quasar) });
app.config.globalProperties.moqui = moqui;
["m-form", "m-text-line", "m-text-area", "m-drop-down", "m-date-time", "m-dialog"].concat(Object.keys(floats.components), Object.keys(watch.components)).forEach((name) => app.component(name, moqui.qvt.components[name]));
moqui.setNumberSeparators("en-US");
watch.begin({ userId: "me", notificationEndpoint: "/notws", timeZone: "America/New_York" });
const vm = moqui.webrootVue = app.mount(host);
watch.start(vm);
const form = () => moqui.screenForms.find((one) => one.coEdit);
const button = (name) => $(`[data-watch=${name}]`);
const press = async (name) => { (await until("the button " + name, () => button(name))).click(); await settle(); };
const type = async (name, value) => {
    const el = $(`input[name=${name}], textarea[name=${name}]`);
    el.focus();
    form().$el.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
};
// the other one in the room, whose frames the test makes
const heard = [];
const bob = (message) => room.take("bob", (told) => heard.push(told), message);
// Bob types in the note: in the text as it is now, or in what he read in the record.
const bobNotes = (edit, read) => {
    const no = 1000 + room.log.length;
    bob(Object.assign({ form: "set", field: "note", no }, read === undefined ? { base: (room.draft.note || room.saved.note)[1], edit } : { line: [["", read], [no, edit]], shows: 0 }));
};
const sets = () => room.log.filter(([mark, message]) => mark === "me" && message.form === "set").map(([, message]) => message);

test("a form others share is offered, and what was typed before is taken along or asked about", async () => {
    await until("the form", () => form() && together.shares.size);
    assert.equal(button("together"), null, "nobody else is there");
    bob({ form: "join" });
    bob({ form: "set", field: "name", value: "Bob's", no: 1 });
    bob({ form: "set", field: "count", value: "7.25", no: 2 });
    await type("name", "Mine");
    await type("own", "for me alone");
    client.hear({ watch: "people", records: [["moqui.Order", "O1"]] });
    client.hear({ form: "open", peers: ["bob"] });
    await until("who is there", () => $(".m-watch-person"));
    assert.match(button("together-told").textContent, /Editing together: Bob B/);
    assert.equal(form().fields.count, "1,200.5", "nothing before the user joins");
    await press("together");
    assert.equal(form().fields.count, "7.25");
    const asked = await until("the question", () => $("[data-conflict=name]"));
    assert.match(asked.textContent, /Mine: Mine.*Theirs: Bob's/);
    asked.querySelectorAll(".q-radio")[0].click();
    await settle();
    await press("resolve");
    await until("mine is sent", () => sets().some((one) => one.field === "name" && one.value === "Mine"));
    assert.ok(!room.log.some(([, message]) => message.field === "own"), "a field the server does not name stays here");
    assert.equal(room.members.size, 2);
    await until("the dialog closed", () => !$("[data-conflict=name]"));
});

test("a value goes as it is the same for all, and what another typed is not the user's own", async () => {
    await type("count", "1,234.5");
    await type("at", "2026-12-24 18:30");
    await until("both", () => sets().filter((one) => ["count", "at"].includes(one.field)).length === 2);
    const last = (name) => sets().filter((one) => one.field === name).pop().value;
    assert.equal(last("count"), "1234.5");
    assert.equal(last("at"), Date.parse("2026-12-24T23:30:00Z"), "the time in New York");
    await type("at", "2026-12-2_ __:__");
    await allSent();
    assert.equal(last("at"), Date.parse("2026-12-24T23:30:00Z"), "half a date is not sent");
    bob({ form: "set", field: "at", value: Date.parse("2026-07-01T12:00:00Z"), no: 3 });
    bob({ form: "set", field: "count", value: "8.5", no: 4 });
    await settle();
    assert.equal(form().fields.at, "2026-07-01 08:00");
    assert.equal(form().fields.count, "8.5");
    assert.ok(!watch.typedNames(form()).includes("count"));
    const before = sets().length;
    await allSent();
    assert.equal(sets().length, before, "what came from them is not sent back");
});

test("two write in one text area at once: both stay, and the user stays where they are in it", async () => {
    const area = () => $("textarea[name=note]");
    bobNotes([[0, 3, "ONE"]], "one two three");
    await until("theirs", () => area().value === "ONE two three");
    await type("note", "ONE two and three");
    area().setSelectionRange(11, 11);
    // before what was typed here is sent
    bobNotes([[0, 0, "Now: "]]);
    await until("both", () => area().value === "Now: ONE two and three");
    assert.deepEqual([area().selectionStart, area().selectionEnd], [16, 16], "after the same word");
    await until("sent", () => room.draft.note[0] === "Now: ONE two and three");
    const sent = sets().filter((one) => one.field === "note");
    assert.ok(sent.every((one) => one.value === undefined), "never as a value");
    assert.deepEqual(typedIn(sent[sent.length - 1]).length, 1, "only what was changed");

    // a character being composed is left alone until it is there
    area().dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    bobNotes([[22, 0, "!"]]);
    await settle();
    assert.equal(area().value, "Now: ONE two and three");
    area().dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
    await until("after it", () => area().value === "Now: ONE two and three!");
    assert.ok(watch.typedNames(form()).includes("note"), "what the user typed in it is theirs until it is saved");
    // not in the way of what the tests after this one look at
    bob({ form: "saved", ok: true, fields: { note: room.draft.note[1] } });
    room.record.note = form().fieldsOriginal.note = form().fields.note;
});

test("a control that depends on another's value waits for theirs", async () => {
    bob({ form: "set", field: "kind", value: "table", no: 5 });
    bob({ form: "set", field: "part", value: "pine", no: 6 });
    await allSent();
    assert.deepEqual([form().fields.kind, form().fields.part], ["table", "pine"]);
    assert.ok(!sets().some((one) => one.field === "part"), "it was not cleared here");
    form().fields.kind = "chair";
    await until("cleared for all", () => sets().some((one) => one.field === "part" && one.value !== "pine"));
});

// what the picker of the woods shows, and the choices of an open one
const wood = () => $("#wood");
const shownWood = () => wood().closest(".q-field__native").textContent.trim();
const items = () => Array.from(document.querySelectorAll(".q-menu .q-item"));
const searchWood = async (term) => {
    wood().focus();
    wood().value = term;
    wood().dispatchEvent(new Event("input", { bubbles: true }));
    await until("the search", () => searches.some((one) => one.term === term) && items().length && items().some((item) => item.textContent.toLowerCase().includes(term)));
    await sleep(30);
};

test("what another chose in a search that offers it on no page of its own stays, with its label, when the user looks at the choices", async () => {
    const before = sets().length;
    bob({ form: "set", field: "wood", value: "z9", no: 11 });
    await until("its label", () => shownWood() === "Zebrawood");
    assert.deepEqual(searches.map((one) => [one.term, one.selected]), [["z9", "z9"]], "asked for once");
    // a field drawn later than the value came
    vm.wooden = false;
    await settle();
    vm.wooden = true;
    await until("its label again", () => wood() && shownWood() === "Zebrawood");
    wood().focus();
    wood().click();
    await until("the first page", () => items().some((item) => item.textContent.trim() === "Beech"));
    await settle();
    assert.deepEqual([form().fields.wood, shownWood()], ["z9", "Zebrawood"]);

    // one this user is not offered at all shows its key, and is no less the choice of who made it
    bob({ form: "set", field: "wood", value: "e5", no: 12 });
    await until("its key", () => shownWood() === "e5" && searches.some((one) => one.selected === "e5"));
    await searchWood("al");
    assert.equal(form().fields.wood, "e5");
    await allSent();
    assert.deepEqual(sets().slice(before).filter((one) => one.field === "wood"), [], "nothing of it is sent as this user's");
    assert.equal(room.draft.wood[0], "e5");

    // the user's own choice goes over it
    items().find((item) => item.textContent.trim() === "Alder").click();
    await until("the user's", () => room.draft.wood[0] === "a1");
    assert.equal(shownWood(), "Alder");
});

test("the field another is in shows their name, in the form and in the window", async () => {
    bob({ form: "focus", field: "count" });
    const box = await until("the mark", () => $("[data-with]"));
    assert.equal(box.getAttribute("data-with"), "Bob B");
    assert.ok(box.querySelector("input[name=count]"));
    assert.match($(".m-watch-person").textContent, /in Count/);
    bob({ form: "focus", field: "" });
    await until("no mark", () => !$("[data-with]"));
    $("input[name=name]").focus();
    await until("where the user is", () => room.log.some(([mark, message]) => mark === "me" && message.form === "focus" && message.field === "name"));
});

test("a save is everyone's, one at a time, and keeps what was typed after it", async () => {
    bob({ form: "saving" });
    await until("told", () => /Bob B is saving/.test(button("together-told").textContent));
    $("#save").click();
    await sleep(50);
    assert.equal(saves.length, 0, "it waits for the other's save");
    bob({ form: "saved", ok: true, fields: Object.fromEntries(Object.entries(room.draft).map(([name, at]) => [name, at[1]])) });
    await settle();
    assert.equal(watch.typedNames(form()).join(), "own", "what they saved is saved here too");

    bob({ form: "set", field: "name", value: "From Bob", no: 7 });
    $("#save").click();
    await until("the save", () => saves.length === 1 && answer);
    assert.equal(saves[0].name, "From Bob");
    bob({ form: "set", field: "name", value: "Later", no: 8 });
    bob({ form: "set", field: "count", value: "9", no: 9 });
    answer({});
    const saved = await until("what was saved", () => room.log.find(([mark, message]) => mark === "me" && message.form === "saved"));
    assert.equal(saved[1].ok, true);
    ["name", "count"].forEach((name) => assert.ok(parseInt(saved[1].fields[name], 10) < parseInt(room.draft[name][1], 10), "not what came after the form was sent"));
    assert.deepEqual(Object.keys(room.draft).sort(), ["count", "name"]);
    assert.equal(form().fields.name, "Later");
});

test("a form made again is still in the room, and one the user leaves keeps what it shows", async () => {
    const joins = () => room.log.filter(([mark, message]) => mark === "me" && message.form === "join").length;
    const before = joins();
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { name: "Saved" });
    vm.shown = true;
    await until("joined again", () => joins() > before && form() && form().fields.name === "Later");
    assert.equal(form().hasFieldsChanged, true);
    assert.equal(watch.typedNames(form()).length, 0);
    await until("their note", () => form().fields.note === room.saved.note[0]);
    await press("together-stop");
    assert.equal(room.members.has("me"), false);
    bob({ form: "set", field: "name", value: "Without me", no: 10 });
    await settle();
    assert.equal(form().fields.name, "Later");
    assert.ok(watch.typedNames(form()).includes("name"), "it is the user's own now");
});

test("a default text both got is there once, with what the other wrote after it", async () => {
    const text = "Steps:\n1. open the box\n";
    room.texts["900-0"] = text;
    room.draft.note = [text, "900-0"];
    room.record.note = "";
    // as a form drawn just now
    Object.assign(together.of(form()), { known: {}, flying: {}, lines: {} });
    form().fieldsOriginal.note = "";
    form().watchAuto_ = Object.assign({}, form().watchAuto_, { note: "Steps:\n" });
    form().fields.note = "Steps:\n";
    await settle();
    const before = sets().length;
    room.old = true;
    await press("together");
    await until("theirs", () => form().fields.note === text);
    await allSent();
    assert.ok(setsOf("note", before).every((one) => !typedIn(one).length), "nothing of it is sent as typed here");

    // the user stops, the other writes on, and the user comes back
    await press("together-stop");
    room.texts["901-0"] = text + "2. close it\n";
    room.clock = 901;
    room.draft.note = [room.texts["901-0"], "901-0"];
    await press("together");
    await until("theirs again", () => form().fields.note === room.texts["901-0"]);
    await allSent();
    assert.ok(setsOf("note", before).every((one) => !typedIn(one).length), "and nothing the second time");
    room.old = undefined;
});

// The socket is a new one: the page joins again.
const again = async () => {
    const joins = () => room.log.filter(([mark, message]) => mark === "me" && message.form === "join").length;
    const before = joins();
    client.states.forEach((fn) => fn("open"));
    await until("joined again", () => joins() > before);
    await settle();
};
// What a set of a longer text says the user changed last; nothing for one that only says what the page has.
const typedIn = ({ line, edit }) => edit || (line.length > 1 ? line[line.length - 1][1] : []);
const setsOf = (name, from) => sets().slice(from).filter((one) => one.field === name);

test("a date goes whole, and one another clears or has half of does not come back", async () => {
    let before = sets().length;
    bob({ form: "set", field: "day", value: "2026-01-05", no: 30 });
    await settle();
    assert.equal(form().fields.day, "2026-01-05");
    bob({ form: "set", field: "day", value: "", no: 31 });
    await allSent();
    assert.equal($("input[name=day]").value, "____-__-__");
    assert.deepEqual(setsOf("day", before), [], "the places of an empty control are nobody's word");
    assert.ok(!watch.typedNames(form()).includes("day"));
    await type("day", "2026-1_-__");
    await allSent();
    assert.deepEqual(setsOf("day", before), [], "nor is half a date");
    await type("day", "2026-10-06");
    await until("the date", () => setsOf("day", before).length);
    await type("day", "____-__-__");
    await until("none", () => setsOf("day", before).length === 2);
    assert.deepEqual(setsOf("day", before).map((one) => one.value), ["2026-10-06", ""]);
    // a date with a time likewise
    before = sets().length;
    await type("at", "____-__-__ __:__");
    await until("cleared", () => setsOf("at", before).length);
    assert.equal(setsOf("at", before)[0].value, null);
});

test("who is back after the others saved sends nothing of theirs, and what was typed meanwhile once", async () => {
    const noted = form().fields.note;
    bobNotes([[0, 0, "Bob's. "]]);
    bob({ form: "set", field: "name", value: "Bob's name", no: 41 });
    await until("theirs", () => form().fields.note === "Bob's. " + noted);
    // they save while the page has no connection, where the user types on
    client.open = false;
    room.members.delete("me");
    await type("note", form().fields.note + "Mine.");
    bob({ form: "saved", ok: true, fields: { note: room.draft.note[1], name: room.draft.name[1] } });
    const before = sets().length;
    client.open = true;
    await again();
    await until("mine", () => setsOf("note", before).length);
    const [mine] = setsOf("note", before);
    const version = room.log.filter(([mark, message]) => mark === "bob" && message.form === "saved").pop()[1].fields.note;
    assert.deepEqual(mine.line, [[version, "Bob's. " + noted], [mine.line[1][0], [[("Bob's. " + noted).length, 0, "Mine."]]]]);
    await allSent();
    assert.deepEqual(setsOf("name", before), [], "theirs is saved, and no word of the user's");
    assert.equal(room.draft.note[0], "Bob's. " + noted + "Mine.");
    assert.ok(!watch.typedNames(form()).includes("name"));
});

test("what does not arrive is sent again, and a draft that is gone gets the user's own", async () => {
    // the socket is open and takes the words, and nobody hears them
    room.deaf = true;
    await type("name", "Mine a");
    await until("sent", () => setsOf("name", 0).some((one) => one.value === "Mine a"));
    await type("name", "Mine ab");
    await until("sent", () => setsOf("name", 0).some((one) => one.value === "Mine ab"));
    room.deaf = false;
    let before = sets().length;
    await again();
    await until("again", () => setsOf("name", before).length);
    assert.equal(form().fields.name, "Mine ab");
    assert.equal(room.draft.name[0], "Mine ab");
    assert.equal($("[data-conflict=name]"), null);
    // a server started anew has no draft
    bob({ form: "set", field: "kind", value: "table", no: 50 });
    await allSent();
    room.anew();
    before = sets().length;
    await again();
    await until("the user's own", () => setsOf("name", before).length && setsOf("note", before).length);
    assert.deepEqual(setsOf("kind", before), [], "the others' is theirs to send");
});

test("a form made again takes nothing out of the draft that others typed", async () => {
    room.record.note = "one two three";
    bobNotes([[0, 0, "Bob again. "]]);
    const all = room.draft.note[0];
    await until("theirs", () => form().fields.note === all);
    const before = sets().length;
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "one two three" });
    vm.shown = true;
    await until("in the draft again", () => form() && form().fields.note === all);
    await allSent();
    assert.ok(setsOf("note", before).every((one) => !typedIn(one).length));
    assert.equal(room.draft.note[0], all);
});

test("a save that is answered before a change of it is said to be saved in full", async () => {
    room.deaf = true;
    let before = room.log.length;
    await type("name", "Saved now");
    answer = null;
    $("#save").click();
    await until("the save", () => answer);
    assert.equal(saves[saves.length - 1].name, "Saved now");
    room.deaf = false;
    // the change comes before the word that it is saved, whose answer comes after that
    const late = sets().filter((one) => one.field === "name").pop();
    assert.equal(late.value, "Saved now");
    answer({});
    await until("said", () => room.log.slice(before).some(([mark, message]) => mark === "me" && message.form === "saved"));
    room.take("me", (told) => client.hear(told), late);
    await until("said of the name", () => room.log.slice(before).some(([mark, message]) => mark === "me" && message.form === "saved" && message.fields.name));
    assert.ok(!("name" in room.draft));
});

test("a text changed in many places goes as one, and one the server does not take stays the user's", async () => {
    const words = (what) => Array.from({ length: 400 }, (_, at) => what + at).join(" ");
    let before = sets().length;
    await type("note", words("old"));
    await until("the old", () => setsOf("note", before).length && room.draft.note[0] === words("old"));
    before = sets().length;
    await type("note", words("new"));
    await until("the new", () => room.draft.note[0] === words("new"));
    assert.equal(typedIn(setsOf("note", before)[0]).length, 1);
    const told = [];
    const notify = moqui.notifyMessages;
    moqui.notifyMessages = (messages, errors) => told.push(...errors);
    room.refuses = true;
    before = sets().length;
    await type("note", words("new") + " more");
    await until("told", () => told.length);
    assert.match(told[0], /^Note is too long to edit together/);
    await allSent(words("new").length);
    // nor as the user goes on in another field
    await type("own", "for me alone, too");
    await allSent(words("new").length);
    assert.ok(setsOf("note", before).length <= 2, "not again and again");
    assert.equal(form().fields.note, words("new") + " more");
    room.refuses = false;
    moqui.notifyMessages = notify;
    before = sets().length;
    await type("note", words("new") + " more!");
    await until("the rest", () => room.draft.note[0] === words("new") + " more!");

    // one the server would not even read is not waited for
    moqui.notifyMessages = (messages, errors) => told.push(...errors);
    before = [sets().length, told.length];
    await type("note", "long ".repeat(40000));
    await until("told again", () => told.length > before[1]);
    await allSent(words("new").length);
    assert.deepEqual([setsOf("note", before[0]).length, told.length - before[1]], [0, 1]);
    moqui.notifyMessages = notify;
    await type("note", "short");
    await until("the next", () => room.draft.note[0] === "short");
    // two words that have the letters of the one in whose place they came are not letters put in that
    before = sets().length;
    await type("note", "shot and port");
    await until("both words", () => setsOf("note", before).length && room.draft.note[0] === "shot and port");
    assert.deepEqual(typedIn(setsOf("note", before)[0]), [[0, 5, "shot and port"]]);
    await type("note", "short");
    await until("the one again", () => room.draft.note[0] === "short");
    assert.deepEqual(typedIn(setsOf("note", before)[1]), [[0, 13, "short"]]);
});

test("what the others saved while the user was out is taken once, and what the user saved without a connection is not undone", async () => {
    // the user stops, takes the page that the others saved, types on, and is back
    await press("together-stop");
    bobNotes([[5, 0, " and four"]]);
    bob({ form: "saved", ok: true, fields: { note: room.draft.note[1] } });
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "short and four", name: "From the record" });
    vm.shown = true;
    await until("the page", () => form() && form().fields.note === "short and four");
    await type("note", "short and four mine");
    let before = sets().length;
    await press("together");
    await until("mine", () => room.draft.note && room.draft.note[0] === "short and four mine");
    assert.equal(form().fields.note, "short and four mine");
    assert.deepEqual(setsOf("name", before), []);

    // a save whose word the others do not get, as there is no connection
    await type("name", "Ab");
    await until("sent", () => room.draft.name && room.draft.name[0] === "Ab");
    client.open = false;
    room.members.delete("me");
    await type("name", "Abc");
    answer = null;
    // the button of the save before this one is off for a while
    form().submitForm();
    await until("the save", () => answer);
    answer({});
    await until("saved", () => !watch.typedNames(form()).includes("name"));
    client.open = true;
    await again();
    await until("said", () => room.saved.name && room.saved.name[0] === "Abc" && !room.draft.name);
    assert.equal(form().fields.name, "Abc");
    assert.equal($("[data-conflict=name]"), null);
});

test("a field written in a way this script does not know is left alone", async () => {
    const own = form().fields.day;
    client.hear({ form: "joined", fields: Object.assign({}, FIELDS, { day: "of tomorrow" }), values: { day: ["2027-01-01", "990-0"] }, saved: [], kept: {}, peers: [], saving: null, arrived: null, draft: String(room.id) });
    await settle();
    assert.equal(form().fields.day, own);
    const joins = room.log.filter(([mark, message]) => mark === "me" && message.form === "join");
    assert.deepEqual(joins.pop()[1].kinds.slice().sort(), ["choice", "choices", "date", "instant", "long", "masked", "number", "plain", "text"]);
});

test("what is typed after a save, and what is chosen when asked, goes in the form that is there by then", async () => {
    const before = form();
    // the save is answered, and the screen it names is still to come
    watch.goesOn(before, Object.assign({}, before.fields));
    await type("own", "typed after it");
    watch.conflict(before, "name", { value: "Mine again", text: "Mine again", label: "Name", typed: true });
    vm.shown = false;
    await settle();
    vm.shown = true;
    await until("the next form", () => form() && form() !== before && form().fields.own === "typed after it");
    const asked = await until("the question", () => $("[data-conflict=name]"));
    asked.querySelectorAll(".q-radio")[0].click();
    await settle();
    await press("resolve");
    assert.equal(form().fields.name, "Mine again");
});

// The user is out of the room, with a page read anew that has these values, and the room is empty.
const readAnew = async (values) => {
    if (button("together-stop")) await press("together-stop");
    room.anew();
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, values);
    const before = form();
    vm.shown = true;
    await until("the page", () => form() && form() !== before);
    await settle();
    assert.deepEqual(Object.keys(values).map((name) => form().fields[name]), Object.values(values));
};

test("a draft is not shown before the room has what the record has", async () => {
    await readAnew({ note: "one two new" });
    room.old = false;
    [room.draft.note, room.texts["950-0"], room.record.note] = [["one two three", "950-0"], "one two three", "one two"];
    const before = sets().length;
    await press("together");
    room.deaf = true;
    assert.equal(form().fields.note, "one two new", "a save pressed now takes nothing out of the record");
    const [asked] = await until("the question to the room", () => setsOf("note", before).length && setsOf("note", before));
    assert.deepEqual([asked.line, asked.shows], [[["", "one two new"]], 0]);
    room.deaf = false;
    room.take("me", (told) => client.hear(told), asked);
    await settle();
    assert.equal(form().fields.note, "one two three new");
    assert.ok(!watch.typedNames(form()).includes("note"), "it is no edit of the user's");
    room.old = undefined;
});

test("a longer text saved again by one who was not in the room is what the next change is made in", async () => {
    await readAnew({ note: "Replace the bearing." });
    // the room has the text that was saved before
    room.record.note = room.texts["960-0"] = "The pump hums. Bring a ladder.";
    [room.saved, room.old] = [{ note: [room.texts["960-0"], "960-0"] }, false];
    await press("together");
    const before = sets().length;
    await until("told", () => room.record.note === "Replace the bearing.");
    assert.equal(form().fields.note, "Replace the bearing.");
    assert.ok(!watch.typedNames(form()).includes("note"));
    await type("note", "Replace the bearing. Call first.");
    await allSent();
    assert.deepEqual(typedIn(setsOf("note", before).pop()), [[20, 0, " Call first."]]);
    assert.deepEqual([form().fields.note, room.draft.note[0]], ["Replace the bearing. Call first.", "Replace the bearing. Call first."]);
    room.old = undefined;
});

test("what somebody saved is put in a text that the server does not take, and one that is short again is shared again", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    await press("together");
    const reads = async (note) => {
        vm.shown = false;
        await settle();
        vm.first = Object.assign({}, vm.first, { note });
        vm.shown = true;
        await until("the page", () => form());
        await settle();
    };
    const told = [];
    const notify = moqui.notifyMessages;
    moqui.notifyMessages = (messages, errors) => told.push(...errors);
    // the server says that both together are too long
    room.refuses = true;
    await type("note", "one two mine");
    await until("refused", () => told.length);
    await reads("one zero two");
    await until("both", () => form().fields.note === "one zero two mine");
    let before = sets().length;
    await allSent();
    await allSent();
    assert.ok(setsOf("note", before).length <= 2, "not again and again");
    // what the user takes out of that stays out
    await type("note", "one two mine");
    await allSent();
    await allSent();
    assert.equal(form().fields.note, "one two mine");

    // one that no message holds is not taken either, and not asked for
    before = sets().length;
    const long = "one two " + "long ".repeat(40000);
    await reads(long);
    await until("both again", () => form().fields.note.length > long.length && form().fields.note.includes("mine"));
    assert.deepEqual([setsOf("note", before).length, watch.state.conflicts.length, told.length], [0, 0, 1]);
    // it is short again, and saved
    moqui.notifyMessages = notify;
    room.refuses = false;
    answer = null;
    await type("note", "short");
    form().submitForm();
    await until("the save", () => answer);
    answer({});
    await until("saved", () => !watch.typedNames(form()).includes("note"));
    await reads("short");
    await until("shared", () => room.record.note === "short");
    await type("note", "short and new");
    await until("the change", () => room.draft.note && room.draft.note[0].includes("and new"));
    room.old = undefined;
});

test("a save answered after the join says which saved value the user had seen", async () => {
    for (const [kept, version] of [["Fence", "970-0"], ["Gate", "971-0"]]) {
        await readAnew({ name: "Fence" });
        room.saved = { name: [kept, version] };
        await type("name", "Wall");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        const before = room.log.length;
        await press("together");
        answer({});
        const said = await until("said", () => room.log.slice(before).find(([mark, message]) => mark === "me" && message.form === "saved" && message.of));
        const [seen, saved] = said[1].of.name;
        assert.deepEqual([seen === version, saved], [kept === "Fence", "Wall"], kept);
        await settle();
        document.querySelectorAll("[data-conflict=name] .q-radio").forEach((radio) => radio.click());
        if (button("resolve")) await press("resolve");
    }
    // one that was answered before is told as the user joins, when it went over a value they never saw
    for (const [kept, version] of [["Fence", "972-0"], ["Gate", "973-0"]]) {
        await readAnew({ name: "Fence" });
        await type("name", "Wall");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        answer({});
        await until("saved", () => !watch.typedNames(form()).includes("name"));
        [room.saved, room.old] = [{ name: [kept, version] }, false];
        const before = room.log.length;
        await press("together");
        await settle();
        const told = room.log.slice(before).filter(([mark, message]) => mark === "me" && message.form === "saved" && message.of && message.of.name);
        assert.equal(told.length, kept === "Gate" ? 1 : 0, kept);
        room.old = undefined;
    }
});

// The form is sent to be saved; the answer is answer(body).
const save = async () => { answer = null; form().submitForm(); await until("the save", () => answer); };
const isSaved = async (name) => { answer({}); await until("saved", () => !watch.typedNames(form()).includes(name)); };

test("what the user saved is told by its name, also when the room was not there", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    await press("together");
    await until("told", () => room.saved.note);
    client.open = false;
    room.members.delete("me");
    await type("note", "one two new");
    await save();
    await isSaved("note");
    await type("note", "one two new, and more");
    // the others began on the text before that
    bobNotes([[7, 0, " three"]]);
    let before = sets().length;
    client.open = true;
    await again();
    const [sent] = await until("mine", () => setsOf("note", before).length && setsOf("note", before));
    assert.deepEqual(sent.line.slice(1).map((one) => one.slice(1)), [[[[7, 0, " new"]], "p"], [[[11, 0, ", and more"]]]]);
    assert.deepEqual([typeof sent.saved, sent.shows], ["number", 1], "it is what the record has");
    await until("both", () => /three/.test(form().fields.note) && /new, and more/.test(form().fields.note));

    // the same of saves from before the user was in the room: the texts others may have read, and not one more with each save
    await readAnew({ note: "one two" });
    for (let times = 0; times < 6; times++) {
        await type("note", "one two " + times);
        await save();
        await isSaved("note");
    }
    before = sets().length;
    await press("together");
    const [next] = await until("told", () => setsOf("note", before).length && setsOf("note", before));
    assert.equal(next.line[0][1], "one two");
    assert.ok(next.line.length > 2 && next.line.length < 6, JSON.stringify(next));
    assert.ok(next.line.slice(1).every((one) => one[2] === "p"));
    await until("saved", () => room.saved.note && room.saved.note[0] === "one two 5");

    // one that is on its way is named, and not said to be saved; one that failed is not
    await type("note", "one two six");
    before = sets().length;
    await save();
    await until("sent", () => setsOf("note", before).length);
    assert.ok(setsOf("note", before).every((one) => one.saved === undefined && one.shows === undefined), "nor what the record had");
    before = sets().length;
    answer({ errors: ["no"] });
    await allSent();
    assert.ok(setsOf("note", before).every((one) => one.saved === undefined));
    room.old = undefined;
});

test("what was not taken, as the server had too much to do, goes again with what was typed since", async () => {
    await readAnew({ note: "one" });
    room.old = false;
    await press("together");
    await until("told", () => room.saved.note);
    let before = sets().length;
    room.deaf = true;
    await type("note", "one two");
    const [first] = await until("sent", () => setsOf("note", before).length && setsOf("note", before));
    await type("note", "one two three");
    await allSent();
    assert.equal(setsOf("note", before).length, 1, "one at a time");
    room.deaf = false;
    before = sets().length;
    const timeout = globalThis.setTimeout;
    globalThis.setTimeout = (fn, wait, ...more) => timeout(fn, wait === 5000 ? 10 : wait, ...more);
    client.hear({ form: "busy", field: "note" });
    globalThis.setTimeout = timeout;
    const [sent] = await until("again", () => setsOf("note", before).length && setsOf("note", before));
    assert.equal(sent.line[1][0], first.no, "by the same name");
    await until("all of it", () => room.draft.note && room.draft.note[0] === "one two three");
    await allSent();
    assert.equal(form().fields.note, "one two three");

    // the version a change is made in is not there any more: the texts it is made of go
    delete room.texts[room.draft.note[1]];
    await type("note", "one two three four");
    await until("all of it", () => room.draft.note[0] === "one two three four");
    room.old = undefined;
});

test("another's value taken back is not sent", async () => {
    room.old = false;
    // a save from before the user was in the room, and the other sets a value while it is on its way, and what it had again
    await readAnew({ note: "", name: "Fence" });
    answer = null;
    form().submitForm();
    await until("the save", () => answer);
    await press("together");
    bob({ form: "set", field: "name", value: "Gate", no: 90 });
    await settle();
    answer({});
    await settle();
    assert.equal(form().fields.name, "Gate");
    client.open = false;
    room.members.delete("me");
    bob({ form: "set", field: "name", value: "Fence", no: 91 });
    client.open = true;
    const before = sets().length;
    await again();
    assert.equal(form().fields.name, "Fence");
    await allSent();
    assert.deepEqual(setsOf("name", before), []);
    room.old = undefined;
});

test("a page read before the user's own save tells the room nothing until it is looked at again", async () => {
    // the user is in the room as the save is answered, or without a connection
    for (const here of [true, false]) {
        await readAnew({ note: "one two" });
        room.old = false;
        await press("together");
        await type("note", "one two mine");
        await until("in the draft", () => room.draft.note && room.draft.note[0] === "one two mine");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        // it comes with what the record had, and what the user typed goes on in it
        const [before, from] = [form(), room.log.length];
        watch.went = { vm: before, until: watch.now() + 60000 };
        vm.shown = false;
        await settle();
        vm.shown = true;
        await until("the next form", () => form() && form() !== before && form().fields.note === "one two mine");
        await settle();
        client.open = here;
        answer({});
        const said = (kind) => room.log.slice(from).filter(([mark, message]) => mark === "me" && message.form === kind).map(([, message]) => message);
        if (here) await until("saved", () => said("saved").length); else await sleep(30);
        await type("note", "one two mine more");
        client.open = true;
        await again();
        await allSent();
        assert.equal(said("saved").length, here ? 1 : 0);
        assert.ok(said("set").every((one) => one.field !== "note" || one.shows === undefined), "whether another saved over it is not known");
        assert.equal(room.draft.note[0], "one two mine more");
        // the page has that still, so another saved it since
        together.looked(watch.partOf(form()));
        const { line, shows } = await until("told", () => said("set").find((one) => one.field === "note" && one.shows !== undefined));
        assert.equal(typeof shows === "number" ? line[shows][1] : shows, "one two");
    }
    room.old = undefined;
});

test("what the user saved is said to be saved when the page that is read after it has it", async () => {
    for (const has of [true, false]) {
        await readAnew({ name: "Fence" });
        room.old = false;
        await press("together");
        await type("name", "Wall");
        await until("in the draft", () => room.draft.name && room.draft.name[0] === "Wall");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        const from = room.log.length;
        const read = async () => { const before = form(); vm.shown = false; await settle(); vm.shown = true; await until("the page", () => form() && form() !== before); await settle(); };
        await read();
        client.open = false;
        answer({});
        await sleep(30);
        client.open = true;
        const said = () => room.log.slice(from).filter(([mark, message]) => mark === "me" && message.form === "saved" && "name" in message.fields).length;
        await again();
        assert.equal(said(), 0, "it is not known yet");
        // with another's save after it the page has that
        if (has) vm.first = Object.assign({}, vm.first, { name: "Wall" });
        await read();
        await again();
        assert.equal(said() > 0, has);
        assert.equal(form().fields.name, "Wall", "the draft has it");
    }
    room.old = undefined;
});

test("what was typed for a draft that is gone goes in what was saved since", async () => {
    // the draft that is gone had it, or not
    for (const arrives of [true, false]) {
        await readAnew({ note: "one two" });
        room.old = false;
        await press("together");
        await until("told", () => room.saved.note);
        room.deaf = !arrives;
        let before = sets().length;
        await type("note", "one two mine");
        await until("sent", () => setsOf("note", before).length);
        const gone = room.id;
        // the page is read again meanwhile
        form().fieldsOriginal.note = "one big two";
        room.anew();
        room.deaf = false;
        before = sets().length;
        await again();
        const [sent] = await until("again", () => setsOf("note", before).length && setsOf("note", before));
        assert.deepEqual([sent.line[0], sent.shows], [["", "one two"], "one big two"], "arrives: " + arrives);
        assert.ok(sent.line.slice(1).some(([name]) => String(name).startsWith(gone + "/")), "by its name there");
        await until("both", () => form().fields.note === "one big two mine");
        assert.equal(room.draft.note[0], "one big two mine");
    }
    room.old = undefined;
});

test("what the user chose when asked is told: what they keep over the record says so, once", async () => {
    await readAnew({ note: "one two three" });
    room.old = false;
    await type("note", "one two three mine");
    // another saved it meanwhile
    const before = form();
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "one three" });
    vm.shown = true;
    await until("the page", () => form() && form() !== before);
    const choose = async (at) => {
        await until("the question", () => $("[data-conflict=note]"));
        document.querySelectorAll("[data-conflict=note] .q-radio")[at].click();
        await settle();
        await press("resolve");
        await until("no question", () => !$("[data-conflict=note]"));
    };
    if (!$("[data-conflict=note]")) watch.conflict(form(), "note", { value: "one two three mine", text: "one two three mine", label: "Note", typed: true });
    await choose(0);
    assert.equal(form().fields.note, "one two three mine");
    const from = sets().length;
    await press("together");
    const [sent] = await until("told", () => setsOf("note", from).length && setsOf("note", from));
    assert.ok(sent.line.some((one) => one[2] === "k"), JSON.stringify(sent));
    await until("in the draft", () => room.draft.note && /mine/.test(room.draft.note[0]));
    const next = sets().length;
    await type("note", form().fields.note + "!");
    await until("the next", () => setsOf("note", next).length);
    assert.ok(!JSON.stringify(setsOf("note", next)).includes('"k"'));
    room.old = undefined;
});

test("what was saved of a draft that is gone says nothing of the next, which may have the same versions", async () => {
    await readAnew({ note: "one" });
    room.old = false;
    room.draft.note = [room.texts["998-0"] = "one two", "998-0"];
    await press("together");
    await until("theirs", () => form().fields.note === "one two");
    answer = null;
    form().submitForm();
    await until("the save", () => answer);
    answer({});
    await until("saved", () => !watch.typedNames(form()).includes("note"));
    room.anew();
    room.draft.note = [room.texts["998-0"] = "one two more", "998-0"];
    // nor when the user comes back to it once more
    const before = room.log.length;
    for (let times = 0; times < 2; times++) {
        await again();
        await until("theirs", () => form().fields.note === "one two more");
    }
    assert.deepEqual(room.log.slice(before).filter(([mark, message]) => mark === "me" && message.form === "saved"), []);
    room.old = undefined;
});

test("a value of one who is gone goes with the draft that is gone", async () => {
    await readAnew({ day: "" });
    await press("together");
    bob({ form: "set", field: "day", value: "2027-03-04", no: 95 });
    await settle();
    assert.equal(form().fields.day, "2027-03-04");
    room.anew();
    const before = sets().length;
    await again();
    assert.ok(!/\d/.test(form().fields.day), form().fields.day);
    await allSent();
    assert.deepEqual(setsOf("day", before), []);
});

// The page as a part, as what loads a screen is: its text has the first values of the form (vm.has, for the record). what(no) is the
// server's answer to that look, or null for the page as it was when that came.
const asPart = async (what, fn) => {
    const looks = [];
    const text = () => "<p>" + JSON.stringify(vm.has) + "</p>";
    const page = watch.part(vm, "screen");
    vm.has = Object.assign({}, vm.first);
    Object.assign(page, { live: true, load: ++watch.loadNo, ask: { url: "/screen", method: "GET", accept: "text/html" }, text: text(), textAt: watch.now(), at: watch.now() });
    vm.watchTake = async (taken) => { vm.first = JSON.parse(taken.text.slice(3, -4)); vm.shown = false; await vm.$nextTick(); vm.shown = true; };
    screen = async () => {
        const found = new Response(text(), { headers: { "Content-Type": "text/html", "X-Moqui-Watch": "1" } });
        looks.push(vm.has);
        return (await what(looks.length)) || found;
    };
    try { await fn(page, looks); } finally { watch.drop(page); delete vm.watchTake; room.old = undefined; }
};

test("a page read before the user's own save that comes after its answer is not shown: it is looked at again", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    let go = null;
    await asPart((no) => (no === 1 ? new Promise((resolve) => { go = resolve; }) : null), async (page, looks) => {
        await press("together");
        await type("note", "one two mine");
        await until("in the draft", () => room.draft.note && room.draft.note[0] === "one two mine");
        // another saved the name
        vm.has = Object.assign({}, vm.has, { name: "Bob's" });
        watch.tell(page, { changed: true }, 0);
        await until("the look", () => looks.length === 1 && go);
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        vm.has = Object.assign({}, vm.has, { note: saves[saves.length - 1].note });
        const from = room.log.length;
        answer({});
        await until("saved", () => !watch.typedNames(form()).includes("note"));
        go();
        await until("the look is over", () => !watch.checking);
        await settle();
        assert.equal(form().fields.note, "one two mine");
        await until("the next", () => looks.length === 2 && form() && form().fields.name === "Bob's");
        assert.equal(form().fields.note, "one two mine");
        assert.ok(!room.log.slice(from).some(([mark, message]) => mark === "me" && message.field === "note" && message.shows !== undefined && (message.line[message.shows] || [])[1] === "one two"), "the room is told of no older text");
    });
});

test("a page that is to be looked at for the user's own save, and is refused, is asked for once", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    await asPart(() => new Response("no", { status: 403 }), async (page, looks) => {
        await press("together");
        page.passed = true;
        // what the record has is still to be told
        Array.from(together.shares.values())[0].tell.add("name");
        for (let times = 0; times < 5; times++) {
            bob({ form: "set", field: "name", value: "Bob " + times, no: 200 + times });
            await sleep(30);
        }
        assert.equal(looks.length, 1);
        // after the next save once more
        page.passed = true;
        bob({ form: "set", field: "name", value: "Bob", no: 210 });
        await until("the next", () => looks.length === 2);
        // and when the page was loaded before that look was answered
        const load = ++watch.loadNo;
        watch.answered({ part: page, load, ask: page.ask }, { text: page.text, headers: new Headers({ "X-Moqui-Watch": "1" }) });
        bob({ form: "set", field: "name", value: "Bob's", no: 211 });
        await until("the next", () => looks.length === 3);
    });
});

test("what another chose stays for the user who goes on alone, also when they are not offered it", async () => {
    bob({ form: "set", field: "wood", value: "e5", no: 80 });
    await until("theirs", () => form().fields.wood === "e5");
    await press("together-stop");
    await searchWood("ee");
    assert.equal(form().fields.wood, "e5");
});

test("lines that the user saved are not another's when the record ends them in its own way", async () => {
    await readAnew({ note: "one" });
    await type("note", "one\ntwo");
    const before = form();
    watch.goesOn(before, Object.assign({}, before.fields));
    await type("note", "one\ntwo three");
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "one\r\ntwo" });
    vm.shown = true;
    await until("the next form", () => form() && form() !== before);
    await settle();
    assert.deepEqual([form().fields.note, watch.state.conflicts.length], ["one\ntwo three", 0]);
});
