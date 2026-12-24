/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * A form filled in by several people together in the /qapps page (docs/logic/Entity-Watch.md, Editing a form together).
 *
 *   - The server says of a form which record it is about and by which key all who have it open know it (co-edit of m-form). The
 *     window that says who else has the record open (WebrootWatch.js) offers to edit it together, and says when others do.
 *   - Over the notification socket the page joins the form (join), sends what its user types (set, each answered with the
 *     version the value has: ack), which field they are in (focus) and their saves (saving, saved), and takes what the others
 *     send. One value stands in each field, the last one set; the server's order is everyone's.
 *   - A value is sent as it is the same for all (kinds): a date and time as the instant, a number without separators.
 *   - What the others typed is not the user's own: it is never kept, asked about or put back as such. A save saves all of it,
 *     as the user who saves; the others' forms then stand on what was saved, and take the changed page by themselves.
 *
 * Loaded after WebrootWatch.js, whose tab, checks and window it uses. Its tests are test/client/WebrootTogether.spec.js.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const watch = moqui.watch;
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);
    const raw = (obj) => (root.Vue && root.Vue.markRaw ? root.Vue.markRaw(obj) : obj);

    const SECOND = 1000;
    // what is typed is sent this long after, once for keys that come together
    const TYPED = 200;
    // the server takes a page's word on what its user may edit for a little over three minutes
    const RENEW = 110 * SECOND;
    // a form made again (after a save, an applied change) is the same one to the others
    const GONE = 5 * SECOND;
    // the waits before a join is tried again
    const RETRIES = [1.5 * SECOND, 3 * SECOND, 6 * SECOND, 15 * SECOND, 30 * SECOND];
    const SAVING = 20 * SECOND;
    const own = (obj, key) => Object.prototype.hasOwnProperty.call(obj, key);
    const copy = (value) => (Array.isArray(value) ? value.slice() : value);
    const alike = (a, b) => JSON.stringify(a === undefined ? null : a) === JSON.stringify(b === undefined ? null : b);

    // The values as they are sent: out gives undefined for one that is not finished (half a date), which is not sent.
    const text = { out: (value) => (value === null || value === undefined ? "" : typeof value === "object" ? undefined : String(value)), into: (value) => value };
    const kinds = {
        text,
        // a number input's own value, which no locale changes
        plain: text,
        number: {
            out(value) {
                const shown = String(value === null || value === undefined ? "" : value).trim();
                if (!shown) return "";
                const plain = shown.split(moqui.thousandSeparator).join("").replace(moqui.decimalSeparator, ".");
                return /^-?(\d+\.?\d*|\.\d+)$/.test(plain) ? plain : undefined;
            },
            into: (value) => String(value).replace(".", () => moqui.decimalSeparator)
        },
        choice: { out: (value) => (value === undefined || value === "" ? null : value !== null && typeof value === "object" ? undefined : value), into: (value) => value },
        choices: { out: (value) => (Array.isArray(value) ? value.map(String) : value === null || value === undefined || value === "" ? [] : typeof value === "object" ? undefined : [String(value)]), into: (value) => value },
        // a date and time in the format of its field (a Quasar mask), where the user is
        instant: {
            out(value, mask) {
                if (value === null || value === undefined || value === "") return null;
                const shown = String(value);
                const date = root.Quasar.date;
                if (shown.includes("_")) return undefined;
                const at = date.extractDate(shown, mask);
                if (Number.isNaN(at.getTime()) || date.formatDate(at, mask) !== shown) return undefined;
                return instantOf(at);
            },
            into(value, mask) {
                if (value === null) return "";
                return root.Quasar.date.formatDate(shownAt(value), mask);
            }
        }
    };
    // The parts of an instant where the user is, as a Date whose own parts (where the browser is) they are.
    const shownAt = (instant) => {
        const parts = {};
        new Intl.DateTimeFormat("en-US", { year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric", hourCycle: "h23",
            timeZone: watch.timeZone }).formatToParts(new Date(instant)).forEach((one) => { parts[one.type] = Number(one.value); });
        return new Date(parts.year, parts.month - 1, parts.day, parts.hour, parts.minute, parts.second);
    };
    const instantOf = (shown) => {
        const wanted = shown.getTime();
        // twice: the first guess may lie on the other side of a change of the clocks
        let instant = wanted;
        for (let at = 0; at < 2; at++) instant += wanted - shownAt(instant).getTime();
        return instant;
    };
    const kindOf = (kind) => {
        const at = String(kind).indexOf(" ");
        const name = at < 0 ? kind : kind.slice(0, at);
        return own(kinds, name) ? { of: kinds[name], mask: at < 0 ? "" : kind.slice(at + 1) } : null;
    };
    const later = (a, b) => {
        const [one, two] = [a, b].map((version) => String(version).split("-").map(Number));
        return one[0] !== two[0] ? one[0] > two[0] : one[1] > two[1];
    };

    const together = {
        // the forms of the page that may be shared, by key
        shares: new Map(),
        // the records the user edits together, "entity id", for as long as the page is about them
        records: new Set(),
        no: 0,
        // by record (recordOf): can (the page has a form of it), on, peers ({mark, label}), offers (the marks of those who share it), saving
        state: reactive({ rooms: {} }),

        // ---- the forms ----

        // m-form is there: when it may be shared it is known, and joined when the user edits its record together.
        add(form) {
            const [key, entity, ...id] = String(form.coEdit || "").split(" ");
            if (!watch || !watch.on || !entity || form.disable) return;
            let share = together.shares.get(key);
            if (!share) {
                share = raw({ key, entity, id: id.join(" "), at: { entity, id: id.join(" ") }, form: null, joined: false, fields: {}, known: {}, versions: {}, flying: {}, dirty: new Set(),
                    put: {}, peers: [], offers: [], saving: "", tries: 0, savedAt: 0, focus: "" });
                together.shares.set(key, share);
            }
            clearTimeout(share.goneTimer);
            share.form = raw({ vm: form });
            Object.assign(share, { put: {}, flying: {}, joined: false });
            share.dirty.clear();
            const el = form.$el;
            if (el && el.addEventListener) {
                el.addEventListener("focusin", (event) => together.focused(share, form, event.target));
                el.addEventListener("focusout", () => together.focused(share, form, null));
            }
            if (together.wanted(share)) together.join(share);
            // the page may say which record it is about after its forms are there
            else setTimeout(() => { if (!share.joined && together.wanted(share)) together.join(share); together.draw(); }, 0);
            together.draw();
        },
        // The record a form is edited together with: its own when the page is about it, or names none, else the one the page is
        // about (the form of an order's line, on the order's page).
        recordOf(share) {
            if (share.form) {
                const about = ((moqui.webrootVue && moqui.webrootVue.screenContexts) || []).map((one) => one.value).filter((one) => one && one.recordEntity && one.recordId)
                    .map((one) => ({ entity: one.recordEntity, id: String(one.recordId) }));
                share.at = about.find((one) => one.entity === share.entity && one.id === share.id) || about[about.length - 1] || { entity: share.entity, id: share.id };
            }
            return share.at.entity + " " + share.at.id;
        },
        wanted: (share) => together.records.has(together.recordOf(share)),
        remove(form) {
            const share = together.of(form);
            if (!share) return;
            share.form = null;
            share.goneTimer = setTimeout(() => {
                together.leave(share);
                together.shares.delete(share.key);
                const record = together.recordOf(share);
                if (!Array.from(together.shares.values()).some((one) => together.recordOf(one) === record)) together.records.delete(record);
                together.draw();
            }, GONE);
            together.draw();
        },
        of(form) {
            for (const share of together.shares.values()) if (share.form && share.form.vm === form) return share;
            return null;
        },
        // The page has its socket (watch.start).
        start() {
            if (together.started || !watch.client) return;
            together.started = true;
            watch.client.registerListener("ALL", together.hear);
            watch.client.onState((state) => {
                if (state === "open") together.shares.forEach((share) => { share.joined = false; if (together.wanted(share)) together.join(share, 300); });
            });
        },

        // The user turned it off.
        stop() {
            together.records.clear();
            together.shares.forEach((share) => { together.leave(share); clearTimeout(share.goneTimer); });
            together.shares.clear();
            together.draw();
        },

        // ---- the socket ----

        send(share, kind, more) {
            const client = watch.client;
            if (!client || !client.isOpen()) return false;
            // the server knows a frame by its first name
            client.send(Object.assign({ form: kind, tab: watch.tab, key: share.key }, more));
            return true;
        },
        // The user edits the record together from now on, and no more.
        begin(record) {
            together.records.add(record);
            together.shares.forEach((share) => { if (share.form && together.recordOf(share) === record) { share.tries = 0; together.join(share); } });
            together.draw();
        },
        end(record) {
            together.records.delete(record);
            together.shares.forEach((share) => { if (together.recordOf(share) === record) together.leave(share); });
            together.draw();
        },
        join(share, wait) {
            clearTimeout(share.joinTimer);
            const go = () => {
                if (!share.form || share.joined || !together.wanted(share)) return;
                // a page out of view asks when it is looked at again
                if (!watch.visible()) { share.joinTimer = setTimeout(go, 5 * SECOND); return; }
                const part = watch.partOf(share.form.vm);
                if (part && watch.now() - part.at > RENEW) watch.look(part);
                together.send(share, "join");
            };
            if (wait) share.joinTimer = setTimeout(go, wait); else go();
        },
        again(share) {
            const wait = RETRIES[Math.min(share.tries, RETRIES.length - 1)];
            share.tries++;
            together.join(share, wait);
        },
        leave(share) {
            clearTimeout(share.joinTimer);
            clearTimeout(share.sendTimer);
            if (share.joined) { together.flush(share); together.send(share, "leave"); }
            // what the others typed stays in the form, as the user's own from now on
            if (share.form) Object.keys(share.put).forEach((name) => { if (share.form.vm.watchAuto_) delete share.form.vm.watchAuto_[name]; });
            Object.assign(share, { joined: false, peers: [], saving: "", known: {}, versions: {}, flying: {}, put: {} });
            share.dirty.clear();
            together.mark(share);
        },
        hear(message) {
            if (!watch.on || !message || typeof message.form !== "string" || message.tab !== watch.tab) return;
            const share = together.shares.get(message.key);
            if (!share) return;
            const { form } = message;
            if (form === "joined") together.joined(share, message);
            else if (form === "open") share.offers = message.peers || [];
            else if (form === "left") {
                share.joined = false;
                share.peers = [];
                if (["unknown", "lapsed", "gone"].includes(message.why)) { if (together.wanted(share)) together.again(share); }
                else together.end(together.recordOf(share));
            } else if (!share.joined) return;
            else if (form === "set") together.take(share, message.field, message.value, message.version);
            else if (form === "ack") together.acked(share, message);
            else if (form === "peers") share.peers = message.peers || [];
            else if (form === "saving") {
                share.saving = message.by;
                clearTimeout(share.savingTimer);
                share.savingTimer = setTimeout(() => { share.saving = ""; together.draw(); }, SAVING);
            } else if (form === "saved") together.savedBy(share, message);
            else if (form === "busy" && message.field) setTimeout(() => together.typed(share, message.field), 5 * SECOND);
            together.mark(share);
            together.draw();
        },

        // ---- values ----

        // The value of a field as it is sent; undefined for one that is not finished, or not shared.
        value(share, name) {
            const kind = kindOf(share.fields[name]);
            return kind && share.form ? kind.of.out(share.form.vm.fields[name], kind.mask) : undefined;
        },
        // The draft is here: what the others typed goes in, what only the user typed goes out, and a field both typed another
        // value in is asked about.
        joined(share, message) {
            if (!share.form) return;
            const form = share.form.vm;
            const before = share.known;
            Object.assign(share, { joined: true, tries: 0, fields: message.fields || {}, versions: {}, flying: {}, known: {}, peers: message.peers || [], offers: [], saving: message.saving || "" });
            share.dirty.clear();
            const typed = new Set(watch.typedNames(form));
            const values = message.values || {};
            Object.keys(share.fields).forEach((name) => {
                const mine = together.value(share, name);
                const changed = typed.has(name) && !(own(before, name) && alike(before[name], mine));
                if (!own(values, name)) {
                    share.known[name] = mine;
                    if (typed.has(name) && mine !== undefined) { share.known[name] = null; together.typed(share, name); }
                    return;
                }
                const [theirs, version] = values[name];
                Object.assign(share.versions, { [name]: { version, value: theirs } });
                share.known[name] = theirs;
                if (alike(mine, theirs)) return;
                if (changed && own(before, name) && alike(before[name], theirs)) { together.typed(share, name); return; }
                const kept = changed ? { value: copy(form.fields[name]), text: watch.textOf(form, name) } : null;
                together.put(share, name, theirs);
                if (kept) watch.conflict(form, name, kept);
            });
        },
        take(share, name, value, version) {
            if (!own(share.fields, name) || !share.form) return;
            // the user's own value is on its way: it is the later one
            if (share.flying[name] || share.dirty.has(name)) return;
            share.versions[name] = { version, value };
            share.known[name] = value;
            if (!alike(together.value(share, name), value)) together.put(share, name, value);
        },
        // Put another's value in the form. It is not what the user typed (watch.typedNames).
        put(share, name, value) {
            const form = share.form.vm;
            const kind = kindOf(share.fields[name]);
            const shown = kind.of.into(value, kind.mask);
            share.put[name] = shown;
            form.watchAuto_ = Object.assign({}, form.watchAuto_, { [name]: copy(shown) });
            form.fields[name] = copy(shown);
        },
        // Whether the value of a field of a form's fields is one that another put there: a control that depends on it leaves its
        // own value alone, as theirs comes too.
        others(fields, name) {
            for (const share of together.shares.values())
                if (share.joined && share.form && share.form.vm.fields === fields) return own(share.put, name) && alike(share.put[name], fields[name]);
            return false;
        },
        // m-form: its fields changed.
        changed(form) {
            const share = together.of(form);
            if (!share || !share.joined) return;
            Object.keys(share.fields).forEach((name) => {
                if (own(share.put, name) && !alike(share.put[name], form.fields[name])) delete share.put[name];
                const value = together.value(share, name);
                if (value !== undefined && !alike(value, share.known[name])) together.typed(share, name);
            });
        },
        typed(share, name) {
            share.dirty.add(name);
            if (!share.sendTimer) share.sendTimer = setTimeout(() => together.flush(share), TYPED);
        },
        flush(share) {
            clearTimeout(share.sendTimer);
            share.sendTimer = null;
            const names = Array.from(share.dirty);
            share.dirty.clear();
            if (!share.joined || !share.form) return;
            names.forEach((name) => {
                const value = together.value(share, name);
                if (value === undefined || alike(value, share.known[name])) return;
                const no = ++together.no;
                const before = share.known[name];
                share.known[name] = value;
                share.flying[name] = { no, value };
                // no socket now: it is told apart from the draft when the page is back in the room
                if (!together.send(share, "set", { field: name, value, no })) { share.known[name] = before; delete share.flying[name]; }
            });
        },
        acked(share, message) {
            const flying = share.flying[message.field];
            if (!flying || flying.no !== message.no) return;
            delete share.flying[message.field];
            if (!message.refused) share.versions[message.field] = { version: message.version, value: flying.value };
        },

        // ---- saves ----

        // Someone else is saving the form: it is not sent now.
        held(form) {
            const share = together.of(form);
            return !!share && share.joined && !!share.saving;
        },
        // The form is sent. The answer takes whether it was saved.
        saving(form) {
            const share = together.of(form);
            if (!share || !share.joined) return null;
            together.flush(share);
            const sent = {};
            Object.keys(share.fields).forEach((name) => { sent[name] = together.value(share, name); });
            together.send(share, "saving");
            return (ok) => {
                const fields = {};
                // a value set by another since the form was sent is not saved
                Object.keys(sent).forEach((name) => { const at = share.versions[name]; if (ok && at && alike(at.value, sent[name])) fields[name] = at.version; });
                together.send(share, "saved", { ok: !!ok, fields });
            };
        },
        // Another's save is over: what it saved is what the form stands on, and the page it changed is taken by itself.
        savedBy(share, message) {
            share.saving = "";
            clearTimeout(share.savingTimer);
            if (!message.ok || !share.form) return;
            const form = share.form.vm;
            const saved = {};
            Object.keys(message.fields || {}).forEach((name) => {
                const at = share.versions[name];
                if (!at || later(at.version, message.fields[name]) || !alike(together.value(share, name), at.value)) return;
                saved[name] = form.fields[name];
            });
            watch.saved(form, saved);
            share.savedAt = watch.now();
        },
        // Whether a changed part of the page is what a save of the form in it made of it.
        takes(part) {
            const now = watch.now();
            return Array.from(together.shares.values()).some((share) => share.joined && share.form && now - share.savedAt < 20 * SECOND && watch.within(share.form.vm, watch.ownerOf(part)));
        },
        // The parts with a form that is shared, which are read again so the server knows the user still may.
        due(now) {
            const parts = new Set();
            together.shares.forEach((share) => {
                const part = share.joined && share.form ? watch.partOf(share.form.vm) : null;
                if (part && now - part.at > RENEW) parts.add(part);
            });
            return parts;
        },

        // ---- who is where ----

        focused(share, form, target) {
            if (!share.form || share.form.vm !== form) return;
            const name = target ? Object.keys(share.fields).find((one) => { const box = together.boxOf(form, one); return !!box && box.contains(target); }) || "" : "";
            clearTimeout(share.focusTimer);
            // from one field to the next is one step
            share.focusTimer = setTimeout(() => {
                if (!share.joined || share.focus === name) return;
                share.focus = name;
                together.send(share, "focus", { field: name });
            }, name ? 50 : 250);
        },
        boxOf(form, name) {
            const control = watch.control(form, name);
            return control ? control.closest(".q-field, .q-checkbox, .q-toggle, .q-option-group, .m-check, .m-radio") || control.parentElement : null;
        },
        // The name of someone in the room, when this user may see it.
        nameOf(mark) {
            for (const record of watch.state.people) {
                const person = record.people.find((one) => one.mark === mark);
                if (person) return watch.personName(person);
            }
            return moqui.t("Someone");
        },
        // The fields others are in show their names.
        mark(share) {
            const form = share.form && share.form.vm;
            if (!form || !form.$el || !form.$el.querySelectorAll) return;
            const at = new Map();
            share.peers.forEach(([mark, field]) => {
                const box = field ? together.boxOf(form, field) : null;
                if (box) at.set(box, (at.get(box) || []).concat(together.nameOf(mark)));
            });
            form.$el.querySelectorAll("[data-with]").forEach((box) => { if (!at.has(box)) box.removeAttribute("data-with"); });
            at.forEach((names, box) => { const text = names.join(", "); if (box.getAttribute("data-with") !== text) box.setAttribute("data-with", text); });
        },
        // What the window says of each record.
        draw() {
            const rooms = {};
            together.shares.forEach((share) => {
                const record = together.recordOf(share);
                const room = rooms[record] = rooms[record] || { entity: share.at.entity, id: share.at.id, can: false, on: together.records.has(record), joined: false, peers: [], offers: [], saving: "" };
                room.can = room.can || !!share.form;
                room.joined = room.joined || share.joined;
                room.saving = room.saving || share.saving;
                share.peers.forEach(([mark, field]) => {
                    const known = room.peers.find((one) => one.mark === mark);
                    const label = field && share.form ? watch.labelOf(share.form.vm, field) : "";
                    if (!known) room.peers.push({ mark, label }); else known.label = known.label || label;
                });
                if (!room.on) share.offers.forEach((mark) => { if (!room.offers.includes(mark)) room.offers.push(mark); });
            });
            const before = together.state.rooms;
            if (alike(before, rooms)) return;
            together.state.rooms = rooms;
            const came = (is) => Object.keys(rooms).some((record) => is(rooms[record]) && !(before[record] && is(before[record])));
            // others share a form of the page; or a dialog opened with a form that may be, and lies over the window that says so
            if (came((room) => room.offers.length > 0) || (watch.state.peopleOpen && watch.anyDialog() && came((room) => room.can))) watch.offered();
            watch.drawPeople();
        }
    };
    moqui.together = together;
})(globalThis);
