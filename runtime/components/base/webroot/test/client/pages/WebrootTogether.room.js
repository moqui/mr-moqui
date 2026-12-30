/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The page of the specs of a form filled in together (WebrootTogether, WebrootTogetherSaved): the form, a stand-in for the server's room, and Bob,
// the other one in it, whose frames the test makes.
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
// the script's own text, before the page gets a stand-in for the server
const script = fetch("/js/WebrootTogether.js").then((found) => found.text());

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
// Bob is there, with these values in the room's draft, and the page is told of him.
const bobCame = async (values) => {
    await until("the form", () => form() && together.shares.size);
    bob({ form: "join" });
    Object.entries(values).forEach(([field, value], at) => bob({ form: "set", field, value, no: at + 1 }));
};
const toldOfBob = async () => {
    client.hear({ watch: "people", records: [["moqui.Order", "O1"]] });
    client.hear({ form: "open", peers: ["bob"] });
    await until("who is there", () => $(".m-watch-person"));
};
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
