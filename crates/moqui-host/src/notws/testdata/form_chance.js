/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The pages of people who fill in a form together, for form_chance.rs: MoquiLib.js, WebrootWatch.js and WebrootTogether.js as
// they are, each page with its own, in a browser of nothing but timers on a clock the test sets and a socket the test carries.
// The m-form is here what WebrootVue.qvt.js has of it for these: its fields, its first values, and when it is made and gone.
(function (global) {
    "use strict";

    let clock = 1700000000000;
    let made = 0;
    const pages = new Map();
    const copy = (value) => JSON.parse(JSON.stringify(value));

    // yyyy-mm-dd is all that the test's date field has
    const date = {
        extractDate: (shown) => (/^\d{4}-\d\d-\d\d$/.test(shown) ? new Date(shown + "T00:00:00Z") : new Date(NaN)),
        formatDate: (at) => at.toISOString().slice(0, 10)
    };

    class Page {
        constructor(sources, about, row) {
            this.timers = new Map();
            this.timerNo = 0;
            this.frames = [];
            this.open = true;
            this.states = [];
            this.listeners = [];
            this.about = about;
            const no = ++made;
            const root = {
                Quasar: { date }, TextEncoder: class { encode(text) { return { length: unescape(encodeURIComponent(text)).length }; } },
                crypto: { getRandomValues: (bytes) => bytes.map((byte, at) => (at < 4 ? (no >> (8 * at)) & 255 : 0)) },
                document: { activeElement: null, visibilityState: "visible", addEventListener() {} }, moqui: {}
            };
            const set = (fn, wait, every) => { this.timers.set(++this.timerNo, { fn, at: clock + (wait || 0), every }); return this.timerNo; };
            const scope = { globalThis: root, setTimeout: (fn, wait) => set(fn, wait), clearTimeout: (id) => this.timers.delete(id),
                setInterval: (fn, wait) => set(fn, wait, wait), clearInterval: (id) => this.timers.delete(id), module: undefined };
            sources.forEach((source) => new Function(...Object.keys(scope), source)(...Object.values(scope)));
            const moqui = this.moqui = root.moqui;
            const watch = moqui.watch;
            Object.assign(moqui, { thousandSeparator: ",", decimalSeparator: ".", screenForms: [], notifyMessages() {}, stillHere: () => () => true });
            // the windows, the requests and the names of people are not of this
            Object.assign(watch, { now: () => clock, random: () => 0.5, registerNotice() {}, drawNotice() {}, drawPeople() {}, offered() {}, place: () => null, putBack() {},
                // changes read before a save are read again
                pump: () => { this.looks = this.looks || !!this.part.told; },
                // a page that is to say whether it is of before a save is looked at, also when nothing was told
                look: (part) => { this.looks = this.looks || part.passed; } });
            watch.begin({ userId: "u", notificationEndpoint: "/notws" });
            this.screen = { $parent: null, watchTake: (what) => this.draw(JSON.parse(what.text)) };
            this.part = this.screen.watchPart_ = { id: "s1", kind: "screen", vm: this.screen, owner: this.screen, live: true, load: 1, at: clock, told: null, pending: null, text: "" };
            watch.parts.set("s1", this.part);
            this.draw(row);
            this.part.text = JSON.stringify(row);
            watch.start({ notificationClient: { isOpen: () => this.open, registerListener: (topic, fn) => this.listeners.push(fn), onState: (fn) => this.states.push(fn),
                send: (message) => { if (message.form) this.frames.push(copy(message)); } } });
            this.after();
        }
        // the form is made (again) with these first values; the one before it goes first
        draw(row) {
            const { moqui, form: before } = this;
            if (before) { moqui.screenForms = []; moqui.together.remove(before); }
            const form = this.form = { $parent: this.screen, action: "/update", coEdit: this.about, fields: copy(row), fieldsOriginal: copy(row) };
            this.seen = "";
            moqui.watch.carry(form);
            moqui.screenForms = [form];
            moqui.together.add(form);
            this.part.at = clock;
        }
        // what the component's watcher of its fields does, once what changed them is done
        after() {
            for (let left = 5; left > 0 && this.seen !== JSON.stringify(this.form.fields); left--) {
                this.seen = JSON.stringify(this.form.fields);
                this.moqui.watch.fieldsSet(this.form);
                this.moqui.together.changed(this.form);
            }
        }
        pass() {
            for (;;) {
                let next = null;
                this.timers.forEach((timer, id) => { if (timer.at <= clock && (!next || timer.at < next.at)) next = Object.assign(timer, { id }); });
                if (!next) return;
                if (next.every) next.at = clock + next.every; else this.timers.delete(next.id);
                next.fn();
                this.after();
            }
        }
        ops(op, what) {
            const { moqui, form } = this;
            const { watch, together } = moqui;
            const record = "test.Thing T1";
            if (op === "type") { watch.touch(form); Object.assign(form.fields, what); }
            else if (op === "hear") this.listeners.forEach((fn) => fn(what));
            else if (op === "join") together.begin(record);
            else if (op === "leave") together.end(record);
            else if (op === "down") this.open = false;
            else if (op === "up") { this.open = true; this.states.forEach((fn) => fn("open")); }
            else if (op === "save") {
                if (together.held(form)) return { held: true };
                this.answer = together.saving(form);
                this.posted = { form, fields: copy(form.fields) };
                return { post: this.posted.fields };
            } else if (op === "answered") {
                if (this.answer) this.answer(what.ok);
                // an answer that names no screen leaves the form as it is
                if (what.ok && what.screen) watch.goesOn(this.posted.form, this.posted.fields);
                else if (what.ok) {
                    const { form: sent, fields } = this.posted;
                    // a background submit makes them its first values too (m-form, settle)
                    if (what.stays) { watch.settling(sent, fields); sent.fieldsOriginal = Object.assign({}, sent.fieldsOriginal, copy(fields)); }
                    watch.saved(sent, fields);
                }
                this.answer = this.posted = null;
            } else if (op === "read") { this.looks = false; this.part.load++; Object.assign(this.part, { told: null, due: 0, pending: null }); this.part.text = JSON.stringify(what); this.draw(what); }
            // the page was looked at quietly: what differs is told, or taken at once
            else if (op === "look") {
                const text = JSON.stringify(what);
                this.part.at = clock;
                this.part.load++;
                const is = text === this.part.text && !this.part.passed && !watch.undone(this.part);
                this.part.passed = this.looks = false;
                Object.assign(this.part, { told: null, due: 0 });
                if (is) together.looked(this.part);
                this.part.pending = is ? null : { what: "page", told: { records: [] }, text, textAt: 0, result: { headers: null } };
                if (this.part.pending && together.takes(this.part)) watch.apply({ part: this.part });
            } else if (op === "apply") watch.apply();
            // what the user's own save made of the page
            else if (op === "mine") { if (this.part.passed || this.part.told) return { passed: true }; this.part.text = JSON.stringify(what); watch.has(this.part); }
            else if (op === "choose") { watch.state.conflicts.forEach((item) => { item.choice = what[item.name]; }); watch.resolve(); }
        }
        shown() {
            const { watch } = this.moqui;
            return { fields: this.form.fields, notice: !!this.part.pending, looks: !!this.looks, lost: watch.state.lost.map((item) => item.text),
                asks: watch.state.conflicts.map((item) => ({ name: item.name, mine: item.mine.value, theirs: item.theirs.value })) };
        }
    }

    let sources = [];
    const calls = {
        sources(list) { sources = list; },
        open(no, { about, row }) { pages.set(no, new Page(sources, about, row)); },
        close(no) { pages.delete(no); },
        time(no, at) { clock = at; if (pages.has(no)) pages.get(no).pass(); },
        op(no, { op, what }) {
            const page = pages.get(no);
            const out = page.ops(op, what);
            page.after();
            page.pass();
            return out;
        },
        shown(no, still) {
            const page = pages.get(no);
            if (still) return { tab: page.moqui.watch.tab };
            return Object.assign(page.shown(), { tab: page.moqui.watch.tab, frames: page.frames.splice(0) });
        }
    };
    global.call = (name, no, what) => JSON.stringify(calls[name](no, what) || {});
})(globalThis);
