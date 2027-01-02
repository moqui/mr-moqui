/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Entity Watch in the /qapps page (docs/logic/Entity-Watch.md): the user is told when what the page
 * shows was changed elsewhere, and may take the changes in without losing what they typed.
 *
 *   - The page is a tab with a random id. Each request says which tab it is of (X-Moqui-Tab), and the load of a part of the
 *     page says which part, so the server knows the records the part shows. The parts are the levels of the screen, the
 *     containers and dialogs that load a screen, the data and the lists of a server-static screen, and what a .qvue that
 *     asked to be told (follow) loads of its own.
 *   - Over the notification socket the page says what it shows (live), and is told which parts to look at again (hold, news).
 *   - A part told of is checked: the same request again, marked as a check. Only when its answer differs from what is shown
 *     is anything said: a window that moves and never takes the focus (notice), or a chip when only rows of a list changed.
 *   - A part with a list of which the server cannot tell is looked at by the clock too (glance), while the page is used and seen.
 *   - Apply puts the checked answer in the part's place. What was typed stays: a field only the user changed keeps the typed
 *     value, one that both changed is asked about (conflicts), and a list's row is found by its record, never by its place.
 *   - What was typed stays too when the client itself loads the page or its data again (keepWhile, taking), and that also when
 *     the user has turned Entity Watch off.
 *   - People who have a record of the page open too are shown in a window of their own, with a chat: the server says only that
 *     they changed, and the page asks who they are (/watchPeople), so it is answered as its user.
 *
 * Loaded after MoquiLib.js and before WebrootVue.qvt.js (qapps.xml), which registers its components and calls begin and start.
 * Its tests are test/client/WebrootWatch.spec.js.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);
    const raw = (obj) => (root.Vue && root.Vue.markRaw ? root.Vue.markRaw(obj) : obj);

    const TAB = "X-Moqui-Tab";
    const CHECK = "X-Moqui-Watch-Check";
    const WATCHED = "X-Moqui-Watch";
    // the mark of a check whose page writes as it is made: the answer is not the page, and nothing is held for its load
    const REFUSED = "refused";
    const KIND = "watch";
    const PEOPLE = "watchPeople";
    const SECOND = 1000;
    const MINUTE = 60 * SECOND;
    // the parts the server takes from one tab
    const MAX_PARTS = 64;
    // the wait before a part is looked at again while changes to it go on
    const WAITS = [0, 5 * SECOND, 15 * SECOND, MINUTE];
    // how often in a row a list may be another at each of two looks before the clock lets it be
    const RESTLESS = 3;
    // what was typed and has not found its field by now has none
    const KEPT_FOR = 4 * SECOND;

    const own = (obj, key) => Object.prototype.hasOwnProperty.call(obj, key);
    const nameOf = (form) => String((form.$attrs && (form.$attrs.name || form.$attrs.id)) || form.action || "");
    const same = (a, b) => !moqui.fieldChanged({ v: a }, { v: b }, "v");
    // a text area ends its lines with \n, and the record may have \r\n
    const even = (value) => (typeof value === "string" ? value.replace(/\r\n?/g, "\n") : value);
    const copy = (value) => (Array.isArray(value) ? value.slice() : value);
    // what a part was told of (told.changed, own, records and the like): nothing yet
    const nothingTold = () => ({ changed: false, own: false, records: [], numbers: [] });
    // Why the changes of a part are drawn without asking the user (pending.unasked): what the server told of it ran out, as with the rights the
    // user had, or the row is one that they made or changed in this tab.
    const [LAPSED, OWN] = ["lapsed", "own"];
    // the parts of the page that tell of changes, which go as they are pressed
    const TELLS = ".m-watch-chips, .m-watch-notice";
    const isFile = (value) => !!root.File && value instanceof root.File;
    // no answer came (no network, a busy server), unlike a refusal and a request that was given up
    const unanswered = (err) => !err.aborted && err.name !== "AbortError" && (!err.status || err.status === 429 || err.status >= 500);
    const looseText = (el) => String(el.value !== undefined ? el.value : el.textContent || "").trim();
    // what a form made again can be given back: not what was typed in a row that cannot be told from another, or in no form
    const keepable = (item) => !!item.form && (!(item.row || item.inRow) || !!item.key);
    // whether no form that is still to come can take it
    const isPlaceless = (item) => !keepable(item) || !!item.out;
    // The name of a row's form, and the id of its dialog, end in the number of the row, which another row may have in the page made again:
    // Name_3 in the list, Name_t3 in a tree, Name_c3 on a card or a step. rowless is the name of all of them, those of a view apart.
    const inRow = (name) => /_[tc]?\d+$/.test(name || "");
    // It ends in two where a list is in an entry of a section-iterate, or an entry in a row of a list: the key fields of that list do not tell one then.
    const inBoth = (name) => /_[tc]?\d+_\d+$/.test(name || "");
    const rowless = (name) => name.replace(/\d+$/, "");
    // The name of a value that is another after a save of the same record: a version of it, what a save expects it to be still, when it
    // was changed last.
    const VERSION = /(?:stamp|version|revision|hash|fingerprint)$|operationKey|^expected|^last\w*(?:date|time)$/i;
    // a version that a form is sent for, also of a row (version_2): not an operation key, which says nothing of what is stored
    const isVersion = (name) => VERSION.test(String(name).replace(/_\d+$/, "")) && !moqui.isOneTime(name);
    // a value named as an ID, of the record or of what it belongs to: not the kind or the status it has
    const isId = (name) => /id$/i.test(name) && !/(?:status|type|enum)id$/i.test(name);
    // the attributes that a page writes what it says in, as the title of a box and the word on a tab
    const TITLED = ["title", "label", "button-text", "tooltip", "aria-label"];
    const isField = (el) => el.matches("textarea, select, [contenteditable=true]") || (el.tagName === "INPUT" && !["button", "submit", "reset", "image", "file"].includes(el.type));
    // two names in what tells a record (tells) that no value has: where a form is sent, and whether it is known by its key fields
    const [ACTION, KNOWN, LINKS] = [" action", " known", "links"];
    // What stays the same in a record when another value of it is saved (its status, whether it is paused), as {name: value}, where an ID is among it:
    // its IDs, what is named like a key (item 2 of an order is not item 1), where it is sent and where its first link goes. As in the terminal
    // (is_like_a_key, crates/moqui-tui/src/session/rows.rs).
    const LIKE_A_KEY = /code|date|enum|file|index|item|key|line|name|num|part|path|pos|row|seq|type/i;
    const lastingOf = (is) => {
        // the name of the form or link comes first
        const named = Object.entries(is || {}).filter(([, value]) => value).map(([name, value]) => ({ name, value, bare: name.slice(name.lastIndexOf(" ") + 1) }));
        if (!named.some(({ bare }) => isId(bare))) return null;
        return Object.fromEntries(named.filter(({ name, bare }) => isId(bare) || LIKE_A_KEY.test(bare) || name === "link" || name.endsWith(ACTION)).map(({ name, value }) => [name, value]));
    };
    const sameRecord = (a, b) => !!a && !!b && Object.keys(a).length === Object.keys(b).length && Object.keys(a).every((name) => a[name] === b[name]);
    // the hidden values of a form that has them only as inputs (a link that posts), which it is sent with
    const hiddenIn = (form) => (Object.keys(form.fields).length || !form.$el || !form.$el.querySelectorAll ? [] : Array.from(form.$el.querySelectorAll('input[type="hidden"][name]')));
    // the name of a row's form, link or dialog without the number of its row: List_3, or List_actions_3_remove of a link that posts
    const unnumbered = (name) => String(name || "").replace(/_[tc]?\d+(?=_|$)/g, "_");
    // The names of the key fields of the list that a component is in a row of: those of its view, else those the server names.
    const keyNames = (vm) => {
        for (let at = vm; at; at = at.$parent) {
            const table = at.$el && at.$el.closest && at.$el.closest("[data-key-fields]");
            if (table) return table.getAttribute("data-key-fields").split(" ");
            const { tree, lanes } = (at.$options.name === "mListViews" && at.conf) || {};
            const names = moqui.listViews ? moqui.listViews.list((tree || lanes || {}).keyFields) : [];
            if (names.length) return names;
        }
        return [];
    };
    // A dialog, as it is known in the page made again: by its id. A row's dialog that loads a screen goes by its address, and by that without
    // the versions in it, which a change makes new, only where the key fields of its list are all in it: else it may be of another record.
    const isRowDialog = (vm) => vm.$options.name === "mDynamicDialog" && inRow(vm.id) && !!vm.url;
    // So does one whose content is the page's, by the record of its row; one of an entry that only its number tells from the others has none.
    const isRowsOwn = (vm) => vm.$options.name === "mContainerDialog" && inRow(vm.id);
    const dialogKey = (vm) => {
        if (isRowsOwn(vm)) {
            const [row, keys] = [watch.rowOf(vm), keyNames(vm)];
            return row && watch.rowTells(vm, keys) ? rowless(vm.id) + " " + JSON.stringify(Object.entries(watch.rowRecord(watch.formsByRow(), row, keys)).sort()) : null;
        }
        if (!isRowDialog(vm)) return vm.id;
        const [path, search] = vm.url.split("?");
        const params = Array.from(new URLSearchParams(search || ""));
        const keys = keyNames(vm);
        const known = keys.length > 0 && keys.every((name) => params.some(([one, value]) => one === name && value));
        return rowless(vm.id) + " " + path + "?" + params.filter(([name]) => !known || keys.includes(name) || !VERSION.test(name)).map((pair) => pair.join("=")).sort().join("&");
    };
    // Whether another row of the page has a dialog like it, so that which one it was cannot be told; and of the dialogs a form is in.
    const hasTwin = (vm) => isRowDialog(vm) && Array.from(watch.dialogs).some((one) => one !== vm && isRowDialog(one) && dialogKey(one) === dialogKey(vm));
    const inTwin = (form) => { for (let at = form; at; at = at.$parent) if (at.$options && hasTwin(at)) return true; return false; };
    // Where a form is: the level of the page, or the container or the dialog that loaded its screen. Two screens of a page may each have
    // a form of one name. A list's own containers are numbered as it is made, so they go by the list's id.
    const boxOf = (form) => {
        let part = "";
        for (let at = form; at; at = at.$parent) {
            const name = at.$options && at.$options.name;
            if (part && name === "mListViews") return "#" + at.id + part;
            if (part) continue;
            if (name === "mSubscreensActive") return "/" + at.pathIndex;
            if (name === "mDynamicContainer" || name === "mDynamicDialog") {
                if (!/^ml[vl]\d+_/.test(at.id)) return "#" + dialogKey(at);
                part = at.id.replace(/^ml[vl]\d+/, "");
            }
        }
        return part;
    };
    // A rich text is typed in an element with no name: the hidden input beside it has the field's. Its caret is the way to the node it is
    // in and how far in that, since a caret counted in characters would leave an empty line.
    const editorField = (el) => { const box = el.isContentEditable && el.closest(".m-text-area-editor, .m-rich-text"); return box ? box.querySelector("input[type=hidden][name]") : null; };
    const caretIn = (el) => {
        const { focusNode, focusOffset } = root.getSelection();
        const way = [];
        if (!el.contains(focusNode)) return { way, at: 0 };
        for (let node = focusNode; node !== el; node = node.parentNode) way.unshift(Array.from(node.parentNode.childNodes).indexOf(node));
        return { way, at: focusOffset };
    };
    const caretTo = (el, { way, at }) => {
        let node = el;
        way.every((step) => { const next = node.childNodes[step]; node = next || node; return !!next; });
        root.getSelection().collapse(node, Math.min(at, node.nodeType === 3 ? node.length : node.childNodes.length));
    };
    // the same form of the same place, maybe made again
    const sameForm = (a, b) => a === b || (nameOf(a) === nameOf(b) && a.coEdit === b.coEdit && boxOf(a) === boxOf(b));
    // The containers a form is in, with what they show. Two of them are the same when they show the same, or are both where the page has
    // them, whose address may have a version in it: one that was sent to another record is not.
    const shownIn = (form) => {
        const all = [];
        for (let at = form; at; at = at.$parent) if (at.$options && at.$options.name === "mDynamicContainer") all.push({ url: at.shownUrl, sent: !!at.sent_ });
        return all;
    };
    const sameShown = (a, b) => a.length === b.length && a.every((one, at) => one.url === b[at].url || !(one.sent || b[at].sent));

    const watch = {
        on: false,
        tab: "",
        // the cluster member that holds the tab's socket, as it said
        member: "",
        // how long the server keeps what a load registered
        expireMs: 15 * MINUTE,
        parts: new Map(),
        follows: [],
        titles: new Map(),
        // the documents the user wrote in lately, each with the timer that ends it
        written: new Map(),
        // the dialogs on the page
        // reactive, so what lies over an open dialog goes back under when it closes
        dialogs: root.Vue && root.Vue.shallowReactive ? root.Vue.shallowReactive(new Set()) : new Set(),
        // the documents edited together that were closed here, each with when
        leftAt: new Map(),
        // what was typed in forms that are being made again (keep); the load of the client's own that makes them again (keepWhile), what
        // is drawn anew now (draws), and where the cursor was in a form that went by it
        kept: [],
        errors: [],
        loads: null,
        drawn: null,
        cursor: null,
        typedAt: 0,
        loadNo: 0,
        flying: new Set(),
        // how many saves were answered: what was read before one of them may lack what it saved
        saves: 0,
        // the requests that may write something and have no answer yet, and how many were sent
        posts: new Set(),
        posted: 0,
        partNo: 0,
        heard: null,
        client: null,
        usedAt: Date.now(),
        loose: new Set(),
        // where the focus was before it went to what tells of changes
        cameFrom: null,
        // the news that an Apply took changes of, whose other parts it takes too: {numbers, lists, until}
        takes: null,
        // the records others have open too, as the server last said, and those whose window the user closed
        peopleAt: [],
        // tests set these. How long more is waited for: before the server is told what the page shows, before a change (or who came
        // to a record) is looked at, for news of others' changes that came with the user's own save (the server tells within half a second), and
        // before the user is asked about the fields that others changed too
        SAY: 150,
        LOOK: 200,
        HEAR: SECOND,
        ASK: 150,
        now: () => Date.now(),
        random: () => Math.random(),
        state: reactive({ on: false, notice: null, postponed: false, lists: 0, conflicts: [], lost: [], once: [], conflictShow: false, overDialog: false,
            people: [], peopleOpen: false, peopleOver: false, changer: "" }),

        // ---- the tab ----

        // The page begins: before its first request, for a signed-in user with the socket, unless the user turned it off.
        begin(config) {
            if (!config || !config.userId || !config.notificationEndpoint || config.entityWatch === false || moqui.previewToken) return;
            watch.timeZone = config.timeZone || undefined;
            const bytes = root.crypto.getRandomValues(new Uint8Array(12));
            watch.tab = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
            watch.on = true;
            watch.state.on = true;
        },
        // The page is there and has its socket.
        start(vm) {
            if (root.document && !watch.noted) { watch.noted = true; root.document.addEventListener("input", watch.note, true); }
            watch.client = vm.notificationClient || watch.client;
            if (!watch.on || !watch.client || watch.started) return;
            watch.started = true;
            watch.client.registerListener("ALL", watch.hear);
            watch.client.onState((state) => {
                if (state !== "open") return;
                // it may be another session now, which may see what was refused
                watch.parts.forEach((part) => { part.refused = false; });
                watch.say(true);
            });
            const doc = root.document;
            doc.addEventListener("visibilitychange", watch.used);
            doc.addEventListener("input", watch.typed, true);
            ["pointerdown", "keydown"].forEach((name) => doc.addEventListener(name, watch.used, { capture: true, passive: true }));
            doc.addEventListener("focusin", watch.entered, { capture: true, passive: true });
            watch.renewTimer = setInterval(watch.renew, MINUTE / 2);
            watch.registerNotice();
            if (moqui.together) moqui.together.start();
            watch.say(true);
        },
        // The preference turned off or on. On takes a page made anew, as what is shown was not registered.
        stop() {
            if (!watch.on) return;
            if (moqui.together) moqui.together.stop();
            watch.parts.clear();
            watch.sendLive();
            watch.on = false;
            watch.state.on = false;
            watch.showNotice();
            watch.peopleTold([]);
        },
        visible: () => !root.document || root.document.visibilityState !== "hidden",

        // The page is used: what lapsed meanwhile is read again, and a socket that gave up is tried again.
        used() {
            const now = watch.now();
            const back = watch.wasVisible === false || now - watch.usedAt > 5 * MINUTE;
            if (watch.wasVisible !== watch.visible()) { watch.wasVisible = watch.visible(); watch.say(); }
            if (!watch.visible()) return;
            watch.usedAt = now;
            if (watch.client && !watch.client.isOpen() && watch.client.wake && now - (watch.wokeAt || 0) > 10 * SECOND) {
                watch.wokeAt = now;
                watch.client.wake();
            }
            if (back) watch.pump();
            if (watch.peopleDue) watch.askPeople();
        },
        // The focus went to a chip or the notice, which goes as it is pressed: where it was, and in a row of which record.
        entered({ target, relatedTarget: from }) {
            if (!target.closest || !target.closest(TELLS) || (from && from.closest && from.closest(TELLS))) return;
            const row = from && from.closest ? from.closest(".tbody .tr") : null;
            watch.cameFrom = from ? { el: from, row, is: row ? watch.recordsOf()(row) : "", list: from.closest ? from.closest(".q-table__container, .m-list-views") : null } : null;
        },
        // Nothing is drawn that the user did not ask for while they press, point at or move something, or its save is on its way.
        isBusy: () => !!moqui.inPlace && moqui.inPlace.isBusy(),
        // what is typed outside the forms has no name to be put back by
        note(event) {
            watch.typedAt = watch.now();
            const el = event && event.target;
            if (!el || !el.closest || watch.formOf(el)) return;
            watch.loose.forEach((one) => { if (!one.isConnected) watch.loose.delete(one); });
            watch.loose.add(el);
        },
        typed() {
            watch.used();
            clearTimeout(watch.editTimer);
            watch.editTimer = setTimeout(() => {
                const editing = watch.editing();
                if (editing !== watch.wasEditing) { watch.wasEditing = editing; watch.say(); }
            }, SECOND);
        },
        formOf(el) {
            const at = el.closest("form");
            return at ? watch.forms().find((form) => form.$el === at) || null : null;
        },
        forms: () => (moqui.screenForms || []).filter((form) => form.fields && form.fieldsOriginal),
        editing: () => watch.written.size > 0 || watch.forms().some((form) => watch.typedNames(form).length > 0),
        // The user wrote in a document edited together (its key), or left it (false): they are one who edits for a while.
        wrote(key, still) {
            clearTimeout(watch.written.get(key));
            if (still === false) { if (!watch.written.delete(key)) return; } else watch.written.set(key, setTimeout(() => watch.wrote(key, false), 2 * MINUTE));
            const editing = watch.editing();
            if (editing !== watch.wasEditing) { watch.wasEditing = editing; watch.say(); }
        },
        // The user closed a document edited together: the page shows the version made of it when it is there.
        leftDocument(key) {
            watch.leftAt.forEach((at, one) => { if (watch.now() - at > MINUTE) watch.leftAt.delete(one); });
            watch.leftAt.set(key, watch.now());
            watch.wrote(key, false);
        },

        // ---- requests ----

        // The header every request to the server's own address has; of a part's load with the part and the load's number.
        header(part, load) { return watch.tab + ";" + watch.member + ";" + (part ? part.id : "") + ";" + (part ? load : ""); },
        headers() { return watch.on ? { [TAB]: watch.header() } : {}; },

        // The part a component that loads a piece of the page is (vm: kept with it, and gone with it). kind: screen (a merged
        // screen), package or list (the data of a server-static screen or list), data (a .qvue's own). owner: the component the
        // part is of, when vm is only what takes its changes: it drops the part (clear) as it goes.
        part(vm, kind, owner) {
            if (!watch.on || !vm) return null;
            const had = vm.watchPart_;
            if (had && watch.parts.get(had.id) === had) return had;
            const part = raw({ id: "p" + (++watch.partNo), vm, owner: owner || vm, kind, load: 0, live: false, once: false, text: null, ask: null, told: null, pending: null,
                // what a follower is loading after an Apply, until the load is answered: {pending, text, textAt} as they were, and the last load before it
                taking: null,
                // the last load before the user's own changes or those of a lapse were taken, by a load of the part: that draws the rows, unasked too
                quiet: 0, due: 0, checkedAt: 0, step: 0, at: 0,
                // the first load that news may still be of
                from: 0,
                // looked at by the clock: how often (0: not), when next (0: not in this load), what a list had that is to be seen once more before it
                // is told, and how often in a row it was another then
                look: 0, lookAt: 0, doubt: null, restless: 0,
                // it may show what the record had before the user's own save; "asked": and is to be looked at for that
                passed: false,
                // it could not be looked at: nothing the server would tell of, until it is loaded again
                refused: false });
            vm.watchPart_ = part;
            watch.parts.set(part.id, part);
            if (vm.$ && !vm.watchHooked_ && root.Vue && root.Vue.onBeforeUnmount) {
                vm.watchHooked_ = true;
                root.Vue.onBeforeUnmount(() => watch.drop(vm.watchPart_), vm.$);
            }
            return part;
        },
        drop(part) {
            if (!part || !watch.parts.delete(part.id)) return;
            if (part.vm.watchPart_ === part) part.vm.watchPart_ = null;
            watch.showNotice();
            watch.say();
        },
        // The part shows something no request answered, or nothing.
        clear(vm) { watch.drop(vm && vm.watchPart_); },

        // A .qvue that is told of changes: what it loads by GET from its own path (moqui.request) is watched, and changed(info)
        // is called to take the changes in. info: {paths} of the requests whose answer is another now. names: only these GETs below
        // the path are; a check asks them again, so one that writes something is not to be among them.
        //     created() { if (moqui.watch) moqui.watch.follow(this, this.mScreen.path, () => this.load(), ["rows"]); }
        follow(vm, path, changed, names) {
            if (!watch.on || !vm || !path) return;
            const follow = { vm, path: String(path).replace(/\/+$/, "") + "/", changed, names: names ? new Set(names) : null, parts: new Map() };
            watch.follows.push(follow);
            if (vm.$ && root.Vue && root.Vue.onBeforeUnmount) root.Vue.onBeforeUnmount(() => watch.unfollow(follow), vm.$);
        },
        // The follower goes. The part of a path is of all who follow it, with the request of the last load: one that stays keeps it
        // when all of them asked for the same, and else loads again, as what it shows may not be what is watched.
        unfollow(follow) {
            const shared = Array.from(watch.parts.values()).filter((part) => part.follow).map((part) => ({ part, by: watch.followersOf(part.path) }))
                .filter(({ part, by }) => part.follow === follow || by.includes(follow));
            watch.follows.splice(watch.follows.indexOf(follow), 1);
            const again = new Map();
            shared.forEach(({ part, by }) => {
                const left = by.filter((one) => one !== follow).pop();
                if (left && !part.varied) { part.follow = left; left.parts.set(part.path, part); return; }
                if (left) again.set(left, (again.get(left) || []).concat(part.path));
                watch.drop(part);
            });
            watch.showNotice();
            if (!again.size) return;
            // not when it goes with the same page, nor what it asked for meanwhile
            Promise.resolve().then(() => again.forEach((paths, one) => {
                const unasked = paths.filter((path) => !watch.followersOf(path).some((other) => watch.partAt(other, path)));
                if (watch.on && watch.follows.includes(one) && unasked.length) watch.take(one, unasked);
            }));
        },
        // The follower reads these again.
        take(follow, paths) {
            try { follow.changed({ paths }); } catch (err) { console.error("Entity Watch: a screen did not take the changes", err); }
        },
        // Those who follow the GET, of the nearest path: a screen shown twice, as in the page and in a dialog, follows it twice.
        followersOf(path) {
            let near = "";
            watch.follows.forEach((follow) => { if (path.startsWith(follow.path) && follow.path.length > near.length) near = follow.path; });
            const name = path.slice(near.length);
            return watch.follows.filter((follow) => follow.path === near && (!follow.names || follow.names.has(name)));
        },
        followed(path) {
            const followers = watch.followersOf(path);
            // the part is one, kept with who asked first
            const found = followers.find((follow) => watch.partAt(follow, path)) || followers[0];
            if (!found) return null;
            let part = watch.partAt(found, path);
            if (!part) {
                part = watch.part({ watchPart_: null }, "data");
                part.follow = found;
                part.path = path;
                found.parts.set(path, part);
            }
            return part;
        },
        partAt(follow, path) {
            const part = follow.parts.get(path);
            return part && watch.parts.get(part.id) === part ? part : null;
        },
        // The .qvue vm shows something else now than the GETs of these names answered: they are watched no more.
        unshown(vm, names) {
            watch.follows.filter((follow) => follow.vm === vm).forEach((follow) => names.forEach((name) => watch.drop(watch.partAt(follow, follow.path + name))));
        },

        // moqui.request is about to ask: the headers are added, and what is answered to (answered, failed). opts.watch: the part
        // the request loads; false for one that says itself.
        asks(target, method, opts, headers) {
            if (!watch.on || opts.watch === false) return null;
            let url;
            try { url = new URL(target, root.location.href); } catch (_) { return null; }
            if (url.origin !== root.location.origin) return null;
            const part = opts.watch || (method === "GET" ? watch.followed(url.pathname) : null);
            if (!part) {
                headers[TAB] = watch.header();
                if (method === "GET") return null;
                const post = { post: true, at: watch.now() };
                watch.posts.add(post);
                watch.posted++;
                return post;
            }
            // more than one thing was asked for at the path
            part.varied = part.varied || (!!part.asked && part.asked !== target);
            part.asked = target;
            const load = ++watch.loadNo;
            watch.flying.add(load);
            headers[TAB] = watch.header(part, load);
            const kept = Object.assign({}, opts.headers);
            return { part, load, ask: { url: target, method, body: method === "GET" ? undefined : opts.params, accept: headers.Accept, headers: kept } };
        },
        answered(asked, result) {
            if (asked.post) { watch.posts.delete(asked); return; }
            const { part, load } = asked;
            watch.flying.delete(load);
            if (watch.parts.get(part.id) !== part) return;
            if (part.quiet && load > part.quiet) { part.quiet = 0; if (moqui.inPlace) moqui.inPlace.aimed(); }
            if (part.taking && load > part.taking.after) part.taking = null;
            if (load < part.load) return;
            const mark = result.headers.get(WATCHED);
            Object.assign(part, { load, live: mark === "1" || mark === "once", once: mark === "once", ask: asked.ask, told: null, pending: null, due: 0, lapsed: false,
                refused: false, at: watch.now(), passed: !!part.passed, from: load, doubt: null, restless: 0 });
            watch.lookLater(part);
            part.text = part.live && !part.once ? result.text : null;
            // what no look would find again is not what the part is drawn by, only what it is compared with
            part.onceText = part.once ? result.text : null;
            part.textAt = watch.madeAt(result);
            watch.showNotice();
            watch.say();
        },
        // err: the refusal, or the error of a request with no answer
        failed(asked, err) {
            if (asked.post) { watch.posts.delete(asked); return; }
            const { part, load } = asked;
            watch.flying.delete(load);
            const { taking } = part;
            if (!taking || load <= taking.after || watch.parts.get(part.id) !== part || !unanswered(err)) return;
            // the changes that were applied did not come, so the page shows what it did: they are offered again, or those since
            Object.assign(part, { taking: null, text: taking.text, textAt: taking.textAt, pending: part.pending || taking.pending });
            watch.showNotice();
        },

        // ---- the socket ----

        // Say what the page shows, soon and once for changes that come together.
        say(force) {
            if (!watch.on) return;
            watch.force = watch.force || !!force;
            clearTimeout(watch.sayTimer);
            watch.sayTimer = setTimeout(watch.sendLive, force ? 0 : watch.SAY);
        },
        sendLive() {
            const client = watch.client;
            if (!watch.on || !client || !client.isOpen()) return;
            const live = Array.from(watch.parts.values()).filter((part) => part.live && !part.refused).sort((a, b) => b.load - a.load).slice(0, MAX_PARTS);
            const message = { watch: "live", tab: watch.tab, visible: watch.visible(), editing: watch.editing(), scopes: live.map((part) => [part.id, part.load]),
                // a load still on its way is not to be taken for one that was given up
                upTo: watch.flying.size ? Math.min(...watch.flying) - 1 : watch.loadNo };
            if (watch.heard !== null) message.heard = watch.heard;
            const text = JSON.stringify(message);
            if (text === watch.lastLive && !watch.force) return;
            watch.force = false;
            watch.lastLive = text;
            client.send(message);
        },
        hear(message) {
            if (!watch.on || !message || typeof message.watch !== "string") return;
            if (message.watch === "off") { watch.stop(); return; }
            if (message.tab !== watch.tab) return;
            if (message.watch === "hold") {
                watch.member = String(message.member || "");
                if (message.expire > 0) watch.expireMs = message.expire * MINUTE;
                watch.looksAt(message.look || {});
                // What the server has nothing for: after its restart every tab asks, so not all at once. One that ran out is looked at
                // anyway, by an idle page when it is used again.
                (message.missing || []).map((id) => watch.parts.get(id)).filter((part) => part && !part.lapsed)
                    .forEach((part) => watch.tell(part, { changed: true, named: true }, 5 * SECOND));
            } else if (message.watch === "news") {
                watch.heard = message.number;
                (message.scopes || []).forEach((news) => {
                    const part = watch.parts.get(news.scope);
                    if (!part) return;
                    const { pending } = part;
                    // It was looked at for the user's own save, and what others changed meanwhile is in that: the news of it are of the load that
                    // the page showed then. It is offered with it, as any other.
                    const isOthers = (!!news.changed || (news.documents || []).length > 0) && !!pending && pending.unasked === OWN && news.load >= pending.from;
                    if (isOthers) part.pending = null;
                    if (isOthers || news.load >= part.from) watch.tell(part, news, 1.5 * SECOND, message.number);
                    if (isOthers) watch.look(part, true);
                });
            } else if (message.watch === "people") watch.peopleTold(message.records);
        },

        // ---- who else is here ----

        idle: () => watch.now() - watch.usedAt > 5 * MINUTE,
        askServer: (name, options) => moqui.request(((moqui.webrootVue && moqui.webrootVue.appRootPath) || "") + "/" + name, options).then((result) => result.json || {}),
        // Others came to a record of the page, started to type, or left: who is there is asked soon, and by a page in use.
        peopleTold(records) {
            watch.peopleAt = (records || []).map((record) => [String(record[0]), String(record[1])]);
            watch.peopleDue = watch.peopleAt.length > 0;
            clearTimeout(watch.peopleTimer);
            if (watch.peopleDue) watch.peopleTimer = setTimeout(watch.askPeople, watch.LOOK + Math.round(watch.random() * SECOND));
            else watch.setPeople([]);
        },
        async askPeople() {
            clearTimeout(watch.peopleTimer);
            if (!watch.on || !watch.peopleDue || !watch.visible() || watch.idle()) return;
            watch.peopleDue = false;
            const at = watch.peopleAt;
            try {
                const json = await watch.askServer("watchPeople", { params: { records: JSON.stringify(at) } });
                if (watch.peopleAt === at) watch.setPeople(json.recordList || []);
            } catch (err) {
                // no answer now: again with the next use of the page
                if (watch.peopleAt === at && !(err && err.status >= 400 && err.status < 500 && err.status !== 429))
                    watch.peopleTimer = setTimeout(() => { watch.peopleDue = true; watch.askPeople(); }, 15 * SECOND);
            }
        },
        // Who is there is a chip until the user presses it, so that no window comes over what they are about to press.
        setPeople(list) {
            watch.state.people = list.filter((record) => record.people.length);
            // the fields others are in show their names
            if (moqui.together) moqui.together.shares.forEach(moqui.together.mark);
            watch.drawPeople();
        },
        // The records the window is about: those others have open, and those they edit together with nobody the user may see there.
        shownRecords() {
            const { people } = watch.state;
            const rooms = moqui.together ? Object.values(moqui.together.state.rooms) : [];
            return people.concat(rooms.filter((room) => (room.offers.length || room.peers.length) && !people.some((record) => record.entity === room.entity && record.id === room.id))
                .map((room) => ({ entity: room.entity, id: room.id, people: [], more: 0 })));
        },
        // Others edit a form of the page together: that alone opens the window by itself, also when it was folded to its chip.
        offered() {
            const state = watch.state;
            if (watch.floating() && watch.shownRecords().length) { state.peopleOver = watch.anyDialog(); state.peopleOpen = true; }
        },
        showPeople(open) {
            const state = watch.state;
            state.peopleOpen = open;
            // pressed on its chip over a dialog, it opens over that
            state.peopleOver = open && watch.anyDialog();
            watch.drawPeople();
        },
        drawPeople() {
            const state = watch.state;
            if (state.peopleOpen && !watch.shownRecords().length) state.peopleOpen = false;
            watch.draw(PEOPLE, state.peopleOpen);
        },
        // How many people a record has, at least one but where only agents are at work on it, and how many agents.
        countOf(record) {
            const agents = record.people.filter((person) => person.agent).length;
            const people = record.people.length - agents + (record.more || 0);
            return { agents, people: people || agents ? people : 1 };
        },
        // How a person is called: by a name this user may see, or not at all.
        personName: (person) => person.agent ? moqui.agentLabel(person.agent, person.name, person.own) : person.name || person.username || (person.outside ? moqui.t("Someone in another organization") : moqui.t("Someone")),
        // The record as the page calls it (m-screen-context, or titles by "entity id"), else by its id.
        titleOf(record) {
            const shown = ((moqui.webrootVue && moqui.webrootVue.screenContexts) || []).map((one) => one.value).find((one) => one.recordEntity === record.entity && String(one.recordId) === record.id);
            return (shown && shown.title) || watch.titles.get(record.entity + " " + record.id) || record.id;
        },
        // A chat with a person at the record, or with all of them, in the tray where it has one.
        async chat(record, person) {
            const json = await watch.askServer("watchChat", { method: "POST", params: { recordEntityName: record.entity, recordId: record.id, userId: person ? person.userId : "" } });
            if (!json.chatRoomId) return;
            // the window would lie over the tray; its chip stays
            watch.showPeople(false);
            moqui.chat.showRoom(json.chatRoomId);
        },
        // Who made the change that is told of, once for the records it was made to.
        async nameChanger(records) {
            const at = JSON.stringify(records);
            if (at === watch.changerAt) return;
            watch.changerAt = at;
            watch.state.changer = "";
            try {
                const json = await watch.askServer("watchPeople", { params: { records: at, lastChange: true } });
                const found = (json.recordList || []).find((record) => record.changedBy);
                if (watch.changerAt === at && found) watch.state.changer = watch.personName(found.changedBy);
            } catch (_) { /* it is someone */ }
        },

        // ---- checks ----

        // A part was told of: it is looked at within spread, later when changes to it go on. number: of the news, which tell all parts of a change.
        tell(part, news, spread, number) {
            if (!part || !part.live || part.refused) return;
            const told = part.told || nothingTold();
            // the saves of a document edited here together are of what the user sees as it is written
            const documents = (news.documents || []).filter((document) => !(moqui.coedit && moqui.coedit.open && moqui.coedit.open.has(document)));
            // one the user left just now: the version made of what they wrote, which the page is to show without asking
            const left = documents.filter((document) => watch.now() - (watch.leftAt.has(document) ? watch.leftAt.get(document) : -Infinity) < MINUTE);
            const elsewhere = documents.length > left.length;
            if (left.length) {
                told.left = true;
                Object.assign(part, { step: 0, checkedAt: 0 });
                // a save may be told of in two parts; what others save after it is asked about
                left.forEach((document) => watch.leftAt.set(document, Math.min(watch.leftAt.get(document), watch.now() - MINUTE + 5 * SECOND)));
            }
            told.changed = told.changed || !!news.changed || elsewhere;
            told.own = told.own || (!elsewhere && !left.length && (news.documents || []).length > 0);
            told.own = told.own || !!news.own;
            told.records = told.records.concat(news.records || []).slice(-20);
            told.named = told.named || !!news.named || elsewhere || told.records.length > 0;
            told.lapsed = told.lapsed || !!news.lapsed;
            told.numbers = (told.numbers || []).concat(number === undefined ? [] : number);
            part.lapsed = part.lapsed || told.lapsed;
            part.told = told;
            const now = watch.now();
            if (now - part.checkedAt > 2 * MINUTE) part.step = 0;
            const due = Math.max(now, part.checkedAt + WAITS[part.step]) + watch.LOOK + Math.round(watch.random() * (spread || 0));
            part.due = part.due ? Math.min(part.due, due) : due;
            watch.pump();
        },
        // What vm shows is drawn again for a save, a link or an Apply of the user's own: changes to all in it are looked at as soon again as in a page
        // made anew. A part that is loaded again is a new one; the rows that a list read on its own, and what an Apply takes, stay the same part.
        afresh(vm) { watch.parts.forEach((part) => { if (watch.ownersOf(part).some((one) => watch.within(one, vm))) part.step = 0; }); },
        // What is shown by a page in use is registered again before the server lets it go.
        renew() {
            const now = watch.now();
            // a form that is shared is followed by who only looks on too
            if (moqui.together && watch.visible() && now - watch.usedAt < 30 * MINUTE) moqui.together.due(now).forEach(watch.look);
            if (!watch.visible() || now - watch.usedAt > 5 * MINUTE) return;
            watch.parts.forEach((part) => {
                if (part.live && !part.refused && !part.due && now - part.at > watch.expireMs - 2 * MINUTE) part.due = now;
            });
            watch.pump();
        },
        // What a part was told of (told) is still to be looked at, after wait.
        still(part, told, wait) {
            const { told: since } = part;
            part.told = since ? Object.assign(Object.fromEntries(["changed", "own", "left", "named", "lapsed"].map((name) => [name, since[name] || told[name]])),
                { records: told.records.concat(since.records).slice(-20), numbers: (told.numbers || []).concat(since.numbers || []) }) : told;
            part.lapsed = !!part.told.lapsed;
            part.due = watch.now() + wait;
        },
        // A part is looked at again now; isSoon: also one that is to wait.
        look(part, isSoon) {
            if (!part.due || isSoon) part.due = watch.now();
            watch.pump();
        },
        // One check at a time, of a page that is looked at.
        pump() {
            clearTimeout(watch.pumpTimer);
            if (!watch.on || watch.checking || !watch.visible()) return;
            // an idle page does not ask for what only ran out, nor by the clock; it does when it is used again
            const idle = watch.now() - watch.usedAt > 5 * MINUTE;
            let next = null;
            let at = 0;
            watch.parts.forEach((part) => {
                if (!part.live || (idle && (!part.due || (part.lapsed && !(part.told && part.told.changed))))) return;
                const due = part.due || watch.glanceAt(part);
                if (due && (!next || due < at)) [next, at] = [part, due];
            });
            if (!next) return;
            const wait = at - watch.now();
            if (wait > 0) { watch.pumpTimer = setTimeout(watch.pump, Math.min(wait, MINUTE)); return; }
            watch.checking = (next.due ? watch.check(next) : watch.glance(next)).catch((err) => console.error("Entity Watch: a check failed", err)).then(() => { watch.checking = null; watch.pump(); });
        },
        async check(part) {
            const told = part.told || nothingTold();
            const { from: shown, text, textAt } = part;
            // The next is looked at later, but not for a save of the user's own: that comes of what they do in the page, else it may be of what
            // the page asks for itself as it is drawn.
            const isOwn = !!told.own && !told.changed && watch.usedAt >= part.checkedAt;
            Object.assign(part, { told: null, due: 0, lapsed: false, checkedAt: watch.now(), step: isOwn ? part.step : Math.min(part.step + 1, WAITS.length - 1) });
            // what the user does not look at now is read again when they do
            if (part.vm.watchUnseen && part.vm.watchUnseen()) { part.vm.watchTake(); return; }
            // a page of live readings reads itself again (m-page-refresh)
            if (told.changed && !told.lapsed && text && text.includes("<m-page-refresh")) return;
            // what is shown only once is not in another answer
            if (part.once && !told.lapsed && !told.changed) return;
            const { saves } = watch;
            const found = await watch.readAgain(part, told);
            if (!found) return;
            const { load, result, failed } = found;
            // no answer now (no network, a busy server): what was told is still to be looked at
            if (failed && unanswered(failed)) {
                watch.still(part, told, Math.max(WAITS[part.step], 15 * SECOND));
                watch.say();
                return;
            }
            if (failed) { watch.turnedAway(part, told, failed); return; }
            const mark = watch.markOf(result);
            // The server holds nothing for it now, and is not asked again and again: when it is loaded again, or the socket opens again.
            part.refused = !mark;
            // one that sends the user elsewhere, or has nothing for them
            const isShown = result.status === 200 && (part.kind !== "screen" || /^\s*</.test(result.text || ""));
            if (told.lapsed && (!isShown || mark === REFUSED)) { watch.pend(part, { told, reload: true, unasked: LAPSED }); watch.say(); return; }
            if (part.once || (mark !== "1" && !told.lapsed)) {
                watch.isHeld(part, load, mark);
                if (watch.isSame(part, result)) {
                    if (part.pending) { part.pending = null; watch.showNotice(); }
                    // it showed nothing that is shown only once after all
                    if (part.once && mark === "1" && !watch.hidesOnce(part, result)) Object.assign(part, { once: false, onceText: null, text: result.text, textAt: watch.madeAt(result) });
                    return;
                }
                // a page that cannot be looked at quietly: the user loads it again or not
                if (told.changed) watch.pend(part, { told, reload: true });
                return;
            }
            watch.isHeld(part, load, mark);
            // a form was saved while this was on its way: it may show what the record had before that
            if (watch.saves !== saves) { watch.still(part, told, SECOND); return; }
            // what waits to be drawn without asking gives way to this
            const waits = part.pending && part.pending.unasked ? part.pending : null;
            part.doubt = null;
            const isLapsed = !!told.lapsed || (!!waits && waits.unasked === LAPSED);
            const before = waits ? null : part.pending;
            // what ran out goes by what the user sees, else by what they were told of last; so does what the clock's look found, as that told of lists alone
            const isOfClock = !!before && !!before.clock;
            const [base, baseAt] = before && !isLapsed && !isOfClock ? [before.text, before.textAt] : [text, textAt];
            const madeAt = watch.madeAt(result);
            const alike = (one, two) => watch.alike(one, baseAt, two, madeAt);
            // the rows of a view read on their own are a list, and a page's text as a screen is
            const html = part.kind === "screen" || /^\s*</.test(result.text || "");
            const was = html ? watch.read(base) : null;
            const now = html ? watch.read(result.text) : null;
            // a new row makes the numbers beside its list others too, which is no more than the list says, but where a record of the page was changed
            const ofList = () => part.kind === "list" || alike(was.page, now.page) || (!told.named && watch.isOfLists(was, now, alike));
            let what = html ? (alike(was.all, now.all) ? "" : ofList() ? "list" : "page")
                : alike(watch.timeless(base), watch.timeless(result.text)) ? "" : part.kind === "list" || (part.kind === "data" && !told.records.length) ? "list" : "page";
            const { passed } = part;
            part.passed = false;
            if (!what && (passed || (told.changed && watch.undone(part)))) what = "page";
            if (!what && part.pending && (waits || isLapsed || isOfClock)) { part.pending = null; watch.showNotice(); }
            if (!what) {
                if (part.pending) Object.assign(part.pending, { text: result.text, textAt: madeAt });
                else {
                    if (now) watch.takeHidden(part, was, now);
                    Object.assign(part, { text: result.text, textAt: madeAt });
                    if (moqui.together) moqui.together.looked(part);
                }
                // a dialog of a card is made of the rows as it opens, and would send the stamp they had
                if (part.vm.watchRows && JSON.stringify(was.hidden) !== JSON.stringify(now.hidden)) part.vm.watchTake();
                return;
            }
            if (isLapsed) { watch.pend(part, { told, what, text: result.text, textAt: madeAt, result, unasked: LAPSED }); return; }
            // The user's own save in this tab, which is drawn as it is. It is not taken for seen before that, as a change of another's may be with
            // it: the news of that come a little later (hear), or came as this was asked for.
            if (told.own && !told.changed && !before && !passed) {
                if (part.told && part.told.changed) { watch.look(part, true); return; }
                const from = waits && waits.unasked === OWN ? Math.min(waits.from, shown) : shown;
                watch.pend(part, { told, what, text: result.text, textAt: madeAt, result, unasked: OWN, from, until: watch.now() + watch.HEAR });
                return;
            }
            const change = { told: before ? { records: before.told.records.concat(told.records), numbers: (before.told.numbers || []).concat(told.numbers || []) } : told,
                what: before && before.what === "page" ? "page" : what, text: result.text, textAt: madeAt, result };
            // What one of those who edit the form together saved: they all saw it as it was typed. And another part of a change that the user took
            // with Apply: all its parts were told of at once, and are looked at one after the other.
            const { takes } = watch;
            const isTaken = !!takes && !before && watch.now() < takes.until && (told.numbers || []).length > 0 && told.numbers.every((number) => takes.numbers.has(number)) && (what === "list" || !takes.lists);
            if (isTaken || (told.left && !told.changed && !before) || (moqui.together && moqui.together.takes(part))) {
                part.pending = change;
                if (watch.apply({ part })) return;
                part.pending = before;
            }
            watch.pend(part, change);
        },

        // The part is read again as a check: {load, result, failed}, or null when it was loaded again or went meanwhile.
        async readAgain(part, told) {
            const { load: shown, ask, text } = part;
            const load = ++watch.loadNo;
            watch.flying.add(load);
            let result = null;
            let failed = null;
            try {
                result = await moqui.request(ask.url, { method: ask.method, params: ask.body, accept: ask.accept, watch: false,
                    headers: Object.assign({}, ask.headers, { [TAB]: watch.header(part, load), [CHECK]: watch.viewsIn(part.once ? part.onceText : text) || "1" }) });
            } catch (err) { failed = err || {}; }
            watch.flying.delete(load);
            if (watch.parts.get(part.id) === part && part.load === shown) return { load, result, failed };
            // the server knows the later request of the two: once more
            if (watch.parts.get(part.id) === part && load > part.load) watch.tell(part, told, SECOND);
            watch.say();
            return null;
        },
        // Whether a value that no control shows is another in the answer: it may have come only once, so it stays in its form.
        hidesOnce: (part, result) => part.kind === "screen" && JSON.stringify(watch.read(part.onceText).hidden) !== JSON.stringify(watch.read(result.text).hidden),
        // Whether the answer is what the part shows.
        isSame(part, result) {
            const shown = part.once ? part.onceText : part.text;
            if (result.status !== 200 || typeof shown !== "string" || typeof result.text !== "string") return false;
            const seen = (text) => (part.kind === "screen" || /^\s*</.test(result.text) ? watch.read(text).all : watch.timeless(text));
            return watch.alike(seen(shown), part.textAt, seen(result.text), watch.madeAt(result));
        },
        markOf: (result) => (result.status === 200 ? result.headers.get(WATCHED) : null),
        // The check was refused.
        turnedAway(part, told, failed) {
            part.refused = true;
            // The page may not be seen any more, or is gone. Any other refusal is the session's (signed out), which the next use of the page says.
            if (failed.status === 403 || (told.lapsed && failed.status === 404)) watch.pend(part, { told, reload: true, unasked: LAPSED });
            watch.say();
        },
        // What the server holds for the part is of this load now. Of a page that writes as it is made it is of the one before still, until that runs
        // out: named with this load the part would be one that the server has nothing for, which passes for a change.
        isHeld(part, load, mark) {
            if (mark === REFUSED) {
                part.lookAt = 0;
                if (watch.now() - part.at > watch.expireMs - 2 * MINUTE) part.refused = true;
            } else if (mark) {
                Object.assign(part, { load, from: load, at: watch.now() });
                watch.lookLater(part);
            }
            watch.say();
        },

        // ---- looks by the clock ----

        // How often the server says that each part is looked at: those with a list of which it cannot tell when a row comes in.
        looksAt(seconds) {
            watch.parts.forEach((part) => {
                const look = own(seconds, part.id) && seconds[part.id] > 0 ? seconds[part.id] * SECOND : 0;
                if (look === part.look) return;
                part.look = look;
                watch.lookLater(part, part.at);
            });
            watch.pump();
        },
        // The next look of the clock goes by the last time that the part was read, whatever for, and by nothing that was written. Not all tabs that were
        // read at once look at once again.
        lookLater(part, from) { part.lookAt = part.look && part.restless < RESTLESS ? (from || watch.now()) + Math.round(part.look * (0.75 + watch.random() / 4)) : 0; },
        // whether something is saved now; not what takes long, as an upload
        isSaving: () => (!!moqui.inPlace && moqui.inPlace.underWay()) || Array.from(watch.posts).some((post) => watch.now() - post.at < 30 * SECOND),
        // Data with no array in it has no list, as that of a screen that is only a frame for the ones in it. The server names it where its actions
        // read a list for themselves, as the organizations of the user, which nearly every one does.
        isListless: (part) => part.kind !== "screen" && !!part.text && !/^\s*</.test(part.text) && !part.text.includes("["),
        // When the part is to be looked at by the clock, 0 for not now: not for what is about to be drawn or loaded anyway, and a little later when
        // something is saved or loaded.
        glanceAt(part) {
            if (!part.lookAt || part.once || part.refused || watch.isListless(part) || (part.pending && (part.pending.unasked || part.pending.reload))) return 0;
            return watch.isSaving() || watch.flying.size ? Math.max(part.lookAt, watch.now() + SECOND) : part.lookAt;
        },
        // A look by the clock. It is of what lists have, and what is another in one is told with the chip, as others' changes are. All else is left: not
        // told, and not taken for seen, so that the news of it find it.
        async glance(part) {
            watch.lookLater(part);
            // what the user does not look at now is read again when they do
            if (part.vm.watchUnseen && part.vm.watchUnseen()) { part.vm.watchTake(); return; }
            // a page of live readings reads itself again (m-page-refresh)
            if (!part.text || part.text.includes("<m-page-refresh")) { part.lookAt = 0; return; }
            const { from } = part;
            const { saves, posted } = watch;
            const found = await watch.readAgain(part, nothingTold());
            if (!found) return;
            const { load, result, failed } = found;
            // no answer now: the next time
            if (failed && unanswered(failed)) { watch.say(); return; }
            if (failed) { watch.turnedAway(part, nothingTold(), failed); return; }
            const mark = watch.markOf(result);
            part.refused = !mark;
            watch.isHeld(part, load, mark);
            // what the page shows is of the load that it was of
            part.from = from;
            if (mark !== "1") { part.lookAt = 0; return; }
            // told of meanwhile, so it is looked at for that
            if (part.due) return;
            // it may lack what was saved meanwhile
            if (watch.saves !== saves || watch.posted !== posted || watch.isSaving()) { part.lookAt = watch.now() + 15 * SECOND; return; }
            const { pending } = part;
            const { text } = result;
            const textAt = watch.madeAt(result);
            const [base, baseAt] = pending && !pending.clock ? [pending.text, pending.textAt] : [part.text, part.textAt];
            const differs = watch.listsDiffer(part, base, baseAt, text, textAt);
            // what waits to be taken is taken as it is by then
            if (pending && !pending.clock) { if (differs === "list") Object.assign(pending, { text, textAt, result }); return; }
            const { doubt } = part;
            part.doubt = null;
            if (!differs) {
                part.restless = 0;
                if (pending) { part.pending = null; watch.showNotice(); }
                return;
            }
            if (pending) { Object.assign(pending, { text, textAt, result }); return; }
            // it is seen twice before it counts, as some are another each time
            if (!doubt) { Object.assign(part, { doubt: { text, textAt }, lookAt: watch.now() + SECOND }); return; }
            if (watch.listsDiffer(part, doubt.text, doubt.textAt, text, textAt)) {
                if (++part.restless >= RESTLESS) part.lookAt = 0;
                return;
            }
            part.restless = 0;
            watch.pend(part, { told: nothingTold(), what: "list", text, textAt, result, clock: true });
        },
        // Whether two answers of a part have lists that differ: "list" when no more than that does, or "page". Entries that are in no list, as those of a
        // section-iterate, are one where some came or went and nothing else is another.
        listsDiffer(part, one, oneAt, two, twoAt) {
            const alike = (a, b) => watch.alike(a, oneAt, b, twoAt);
            const isHtml = part.kind === "screen" || /^\s*</.test(two || "");
            const [was, now] = [one, two].map((text) => (isHtml ? watch.read(text) : watch.dataIn(text)));
            if (part.kind === "list") return alike(was.all, now.all) ? "" : "list";
            const isSame = alike(was.page, now.page) || (isHtml && watch.isOfLists(was, now, alike));
            if (!alike(was.lists, now.lists)) return isSame ? "list" : "page";
            return !isSame && isHtml && watch.isMore(was.texts(), now.texts()) ? "list" : "";
        },
        // Whether one has all that the other has, in its order, and more.
        isMore(one, two) {
            const [few, many] = one.length < two.length ? [one, two] : [two, one];
            let at = 0;
            many.forEach((text) => { if (at < few.length && few[at] === text) at++; });
            return few.length < many.length && at === few.length;
        },
        // What an answer that is data has in its lists, and beside them.
        dataIn(text) {
            const lists = [];
            let page = String(text || "");
            try {
                page = JSON.stringify(JSON.parse(page), (_, value) => {
                    if (!Array.isArray(value) || !value.every((one) => one && typeof one === "object")) return value;
                    if (value.length) lists.push(JSON.stringify(value));
                    return [];
                });
            } catch (_) { /* no data: all of it is one text */ }
            return { all: watch.timeless(text), page: watch.timeless(page), lists: watch.timeless(lists.join("\n")) };
        },

        // A form of the part stays with what the user saved, which is not what the page came with: with another's save since the
        // record may have that again.
        undone: (part) => watch.formsIn(part).some((form) => Object.keys(form.watchSaved_ || {}).some((name) => {
            const has = form.watchHas_ || {};
            return !same(form.watchSaved_[name], own(has, name) ? has[name] : form.fieldsOriginal[name]);
        })),
        // The text of the part has by now what was saved in its forms.
        has(part) { watch.formsIn(part).forEach((form) => { form.watchHas_ = Object.assign({}, form.watchSaved_); }); },

        // Whether two texts of a page differ in no more than what its lists have and the numbers beside them. When a list gets its first row or loses
        // its last one, that includes the paragraphs and links which say that it has none and what to do then: those that are only there or only
        // gone, not one that is another now.
        isOfLists(was, now, alike) {
            if (was.filled === now.filled) return alike(was.countless(), now.countless());
            const [before, after] = [was.says(), now.says()];
            const lacks = (all, others) => { const left = others.slice(); return all.some((one) => { const at = left.indexOf(one); if (at >= 0) left.splice(at, 1); return at < 0; }); };
            return !(lacks(before, after) && lacks(after, before)) && alike(was.countless(true), now.countless(true));
        },

        // ---- what a page says ----

        // The views the lists of a page were written at (form id=view, as a query), so that a check has the same rows though
        // the user prefers another by now.
        viewsIn(text) {
            const views = new root.URLSearchParams();
            ((text || "").match(/<m-list-views\b[^>]*>/g) || []).forEach((tag) => {
                const [form, view] = ["rows-form", "shown"].map((name) => (tag.match(new RegExp(" " + name + '="([^"]*)"')) || [])[1]);
                if (form && view) views.set(form, view);
            });
            return views.toString();
        },

        // What is another at each load: a report's range that ends now, a link as of now, and the keys made anew for a save, also as a
        // parameter of a list, a choice or a link. In a page's text and in the data of a server-static screen. When a job last looked at
        // a mirror or a subscribed calendar (lastFetchDate, lastFetchText) is no change of it either. A transition's JSON has spaces at its colons.
        CLOCKS: /("|&quot;)(?:from|thru)\1\s*:\s*\1\d{4}-\d\d-\d\dT[\d:.]+Z?\1|("|'|&quot;)\w*[oO]perationKey\w*\2\s*:\s*\2[^"'&]*\2|\b\w*[oO]perationKey\w*=[^&"'#\s<]*|\basOfDate=\d{12,14}|"lastFetch(?:Date|Text)"\s*:\s*(?:"[^"]*"|\d+|null)/g,
        // The text without these, and without the words for how long ago something was, in the viewer's language too.
        timeless(text) {
            if (!watch.ago) {
                const units = ["min ago", "h ago", "d ago", "minutes ago", "minute ago", "hours ago", "hour ago", "days ago", "day ago", "seconds ago", "s ago"];
                const words = new Set(units.concat(units.map((unit) => moqui.t(unit))));
                const escaped = Array.from(words, (word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).sort((a, b) => b.length - a.length);
                watch.ago = new RegExp("\\d+\\s*(?:" + escaped.join("|") + ")|" + ["just now", moqui.t("just now")].join("|"), "gi");
            }
            return String(text || "").replace(watch.CLOCKS, "~").replace(watch.ago, "~");
        },
        // When an answer was made, by the server's clock.
        madeAt(result) {
            const at = Date.parse(result.headers.get("Date") || "");
            return Number.isFinite(at) ? at : watch.now();
        },
        // The minute of the day of an instant, where the user is.
        minuteOf(at) {
            const parts = {};
            new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "numeric", hourCycle: "h23", timeZone: watch.timeZone }).formatToParts(new Date(at)).forEach((one) => { parts[one.type] = Number(one.value); });
            return parts.hour * 60 + parts.minute;
        },
        // also in an ISO text, and in a link
        CLOCK: /(?:%20|T|\b)(\d{1,2})(?::|%3A)([0-5]\d)(?:(?::|%3A)[0-5]\d)?(?:\s*([AP])M\b)?/gi,
        // Whether two texts are the same but for the time each was made at: "as of 7:04", a date and time a form starts with.
        alike(one, oneAt, two, twoAt) {
            if (one === two) return true;
            const cut = (text) => {
                const times = [];
                const rest = text.replace(watch.CLOCK, (all, hour, minute, half) => {
                    times.push({ all, minute: (Number(hour) % (half ? 12 : 24) + (/p/i.test(half || "") ? 12 : 0)) * 60 + Number(minute) });
                    return "\u0001";
                });
                return { rest, times };
            };
            const a = cut(one);
            const b = cut(two);
            if (a.rest !== b.rest) return false;
            const madeA = watch.minuteOf(oneAt);
            const madeB = watch.minuteOf(twoAt);
            const near = (minute, made) => [0, 1, 1439].includes(Math.abs(minute - made));
            return a.times.every((time, at) => time.all === b.times[at].all || (near(time.minute, madeA) && near(b.times[at].minute, madeB)));
        },
        // The entries of a literal the server writes in :fields-initial ({'name':value, ...}), the values as written.
        entries(literal) {
            const out = [];
            const text = String(literal || "").trim();
            let at = 1;
            const value = () => {
                const from = at;
                let depth = 0;
                for (; at < text.length; at++) {
                    const ch = text[at];
                    if (ch === "'") { at++; while (at < text.length && text[at] !== "'") at += text[at] === "\\" ? 2 : 1; }
                    else if (ch === "[" || ch === "{" || ch === "(") depth++;
                    else if ((ch === "]" || ch === "}" || ch === ")") && depth) depth--;
                    else if (!depth && (ch === "," || ch === ":" || ch === "}")) break;
                }
                return text.slice(from, at);
            };
            while (at < text.length - 1) {
                const name = value();
                at++;
                out.push([watch.literal(name), value()]);
                at++;
            }
            return out;
        },
        // a string literal's text, else null
        literal(text) {
            if (text[0] !== "'") return null;
            return text.slice(1, -1).replace(/\\(u[0-9a-f]{4}|.)/gi, (match, ch) => (ch === "n" ? "\n" : ch === "r" ? "\r" : ch.length > 1 ? String.fromCharCode(parseInt(ch.slice(1), 16)) : ch));
        },
        // A merged screen's text as what the user can see of it: without the values of the fields no control shows (stamps, keys made
        // anew), without what is marked data-volatile or m-volatile. all: with its lists, page: without; hidden: those values by form and field.
        read(text) {
            // the browser keeps a template's content apart
            const doc = new root.DOMParser().parseFromString("<body>" + String(text || "").replace(/<(\/?)template\b/g, "<$1m-template"), "text/html");
            const hidden = {};
            doc.querySelectorAll("m-form, m-form-link").forEach((form) => {
                const shown = new Set();
                const inner = form.innerHTML;
                const names = /\bfields(?:\.([\w$]+)|\[(?:'|&quot;)([^'&\]]+)(?:'|&quot;)\])/g;
                for (let match = names.exec(inner); match; match = names.exec(inner)) shown.add(match[1] || match[2]);
                const entries = watch.entries(form.getAttribute(":fields-initial"));
                const values = {};
                form.setAttribute(":fields-initial", JSON.stringify(entries.filter(([name, value]) => shown.has(name) || (values[name] = value, false))));
                hidden[form.getAttribute("name") || ""] = values;
            });
            doc.querySelectorAll('[data-volatile], .m-volatile, input[type="hidden"]').forEach((el) => el.remove());
            const all = watch.timeless(doc.body.innerHTML);
            // how many lists have rows, those of a table and those a view is made of
            const filled = Array.from(doc.querySelectorAll(".tbody, m-list-views[\\:rows]")).filter((el) => (el.matches(".tbody") ? el.childElementCount : !/^\s*\[\s*\]\s*$/.test(el.getAttribute(":rows")))).length;
            const lists = [];
            doc.querySelectorAll(".q-table__container").forEach((el) => { lists.push(el.innerHTML); el.remove(); });
            // the rows of a list are in its views too: their values, a template for the cells of each, and what it says when it has none
            doc.querySelectorAll("m-list-views").forEach((el) => {
                lists.push(el.outerHTML);
                [":rows", ":board", ":calendar", ":tree"].forEach((name) => el.removeAttribute(name));
                el.replaceChildren();
            });
            // what a link in a row posts is written beside the list
            doc.querySelectorAll("m-form.m-link-form").forEach((el) => { if (/_[tc]?\d+(?:_|$)/.test(el.getAttribute("name") || "")) { lists.push(el.outerHTML); el.remove(); } });
            // how many rows can be ticked, and which
            doc.querySelectorAll("m-checkbox-set").forEach((el) => [":checkbox-count", ":checkbox-values"].forEach((name) => el.removeAttribute(name)));
            return { all, page: watch.timeless(doc.body.innerHTML), lists: watch.timeless(lists.join("\n")), hidden, filled,
                texts: () => watch.textsIn(doc.body), countless: (isFirst) => watch.countless(doc.body, isFirst),
                says: () => Array.from(doc.body.querySelectorAll("p, m-link"), (el) => watch.uncounted(watch.timeless(el.textContent).trim())) };
        },
        // What a page says outside its lists without the numbers in its words, as how many are open: in its texts and titles, not in an address, in
        // what a field that can be typed in has, or in a date or a time. isFirst: a list got its first row or lost its last one, so without the
        // paragraphs and the links, which say that it has none and what to do then.
        countless(body, isFirst) {
            const doc = body.ownerDocument;
            if (isFirst) {
                body.querySelectorAll("p, m-link").forEach((el) => el.remove());
                // from the inner ones out, what held only these
                Array.from(body.querySelectorAll("div")).reverse().forEach((el) => { if (!el.childElementCount && !el.textContent.trim()) el.remove(); });
            }
            const walker = doc.createTreeWalker(body, 4);
            for (let node = walker.nextNode(); node; node = walker.nextNode()) if (!node.parentElement.closest("textarea, script, style")) node.data = watch.uncounted(node.data);
            const says = (els, names) => els.forEach((el) => names.forEach((name) => { if (el.hasAttribute(name)) el.setAttribute(name, watch.uncounted(el.getAttribute(name))); }));
            says(body.querySelectorAll(TITLED.map((name) => "[" + name + "]").join()), TITLED);
            says(body.querySelectorAll("m-number-card"), ["value", "delta", "sparkline"]);
            const html = watch.timeless(body.innerHTML);
            return isFirst ? html.replace(/<!--[^]*?-->/g, "").replace(/\s*([<>])\s*/g, "$1").trim() : html;
        },
        // the texts of a page one after the other, without the numbers in them
        textsIn(body) {
            const out = [];
            const walker = body.ownerDocument.createTreeWalker(body, 4);
            for (let node = walker.nextNode(); node; node = walker.nextNode()) {
                const text = watch.uncounted(watch.timeless(node.data).trim());
                if (text && !node.parentElement.closest("textarea, script, style")) out.push(text);
            }
            return out;
        },
        uncounted(text) {
            if (!watch.numbers) {
                const named = new Set();
                const locales = ["en", (root.document && root.document.documentElement.lang) || "en"];
                locales.forEach((locale) => ["long", "short"].forEach((month) => {
                    let format;
                    try { format = new Intl.DateTimeFormat(locale, { month, day: "numeric", timeZone: "UTC" }); } catch (_) { return; }
                    for (let at = 0; at < 12; at++) format.formatToParts(new Date(Date.UTC(2026, at, 1))).forEach((one) => { if (one.type === "month" && !/\d/.test(one.value)) named.add(one.value.replace(/\.$/, "")); });
                }));
                const month = "(?:" + Array.from(named, (name) => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).sort((a, b) => b.length - a.length).join("|") + ")\\.?";
                const date = "\\d+(?:[-/:]\\d+)+|\\d{1,2}\\.\\d{1,2}\\.(?:\\d{2,4})?|\\d+\\s*[\u5e74\u6708\u65e5\ub144\uc6d4\uc77c]|\\b" + month + "\\s*\\d{1,4}(?:,?\\s+\\d{4})?\\b|\\b\\d{1,2}\\.?(?:\\s+de)?\\s*" + month + "(?:(?:\\s+de)?,?\\s+\\d{4})?";
                watch.numbers = new RegExp("(" + date + ")|\\d+(?:[.,\u00a0\u202f'\u2019]\\d+)*", "giu");
            }
            return text.replace(watch.numbers, (all, date) => (date ? all : "#"));
        },
        // Nothing the user sees changed, but a stamp or a key a form will send did.
        takeHidden(part, was, now) {
            watch.formsIn(part).forEach((form) => {
                const before = was.hidden[nameOf(form)];
                const after = now.hidden[nameOf(form)];
                if (!before || !after) return;
                Object.keys(after).forEach((name) => {
                    const value = watch.literal(after[name]);
                    if (after[name] === before[name] || value === null || !same(form.fields[name], form.fieldsOriginal[name])) return;
                    form.fields[name] = value;
                    form.fieldsOriginal[name] = value;
                });
            });
        },

        // ---- the notice ----

        pend(part, change) {
            part.pending = change;
            if (change.what !== "list" && !change.unasked) watch.state.postponed = watch.state.postponed && !change.told.records.length;
            watch.showNotice();
        },
        pendingParts: () => Array.from(watch.parts.values()).filter((part) => part.pending),
        // the nearest dialog a component is in that is open
        dialogOf(vm) {
            for (let at = vm; at; at = at.$parent) {
                const name = at.$options && at.$options.name;
                if ((name === "mDynamicDialog" || name === "mContainerDialog") && at.isShown) return at;
            }
            return null;
        },
        ownerOf: (part) => (part.follow ? part.follow.vm : part.owner),
        ownersOf: (part) => (part.follow ? watch.followersOf(part.path).map((follow) => follow.vm) : [part.owner]),
        // The open dialogs of a kind: mDynamicDialog loads a screen of its own, the content of an mContainerDialog is the page's. Not by the IDs that
        // the root knows them by: in a section-iterate within another each group has the same ones.
        openDialogs: (name) => Array.from(watch.dialogs).filter((one) => one.isShown && one.$options.name === name),
        anyDialog: () => watch.openDialogs("mDynamicDialog").length + watch.openDialogs("mContainerDialog").length > 0,
        // the dialogs of a page that is made anew, which open again: those of one drawn in place stay open
        dialogsIn: (part) => (part.kind === "screen" && !(moqui.inPlace && moqui.inPlace.of(part.vm)) ? watch.openDialogs("mContainerDialog").filter((dialog) => watch.within(dialog, part.vm)) : []),
        // The parts an Apply takes now: those behind an open dialog wait until it is closed.
        applicable() {
            const over = watch.openDialogs("mDynamicDialog");
            return watch.pendingParts().filter((part) => over.every((dialog) => watch.ownersOf(part).some((vm) => watch.within(vm, dialog))));
        },
        // Those that are drawn without asking. One drawn in place, whose dialogs stay open, does not wait for a dialog over it.
        unaskedParts() {
            const parts = watch.on ? watch.pendingParts().filter((part) => part.pending.unasked) : [];
            const now = parts.length ? watch.applicable() : [];
            return parts.filter((part) => now.includes(part) || (part.pending.unasked === LAPSED && (part.pending.reload || (moqui.inPlace && moqui.inPlace.of(part.vm)))));
        },
        // Whether the user's own change waits, as a row of its page has a dialog open that would close when the row gets another number.
        isUnderDialog: (part) => part.pending.unasked === OWN &&
            watch.openDialogs("mContainerDialog").some((dialog) => isRowsOwn(dialog) && watch.ownersOf(part).some((vm) => watch.within(dialog, vm))),
        drawSoon() {
            clearTimeout(watch.drawTimer);
            const parts = watch.unaskedParts();
            if (!parts.length) return;
            const wait = Math.max(0, Math.min(...parts.map((part) => Math.max((part.pending.until || 0) - watch.now(), watch.isUnderDialog(part) ? 200 : 0))));
            watch.drawTimer = setTimeout(watch.drawUnasked, watch.isBusy() ? Math.max(wait, 100) : wait);
        },
        drawUnasked() {
            const parts = watch.unaskedParts().filter((part) => !(part.pending.until > watch.now()) && !watch.isUnderDialog(part));
            if (!parts.length || watch.isBusy()) { watch.drawSoon(); return; }
            const lapsed = parts.filter((part) => part.pending.unasked === LAPSED);
            // a save of the user's own that would take something they typed with it is shown with the next change
            parts.filter((part) => !lapsed.includes(part)).forEach((part) => { if (watch.apply({ unasked: [part] })) watch.has(part); else part.pending = null; });
            if (lapsed.length) watch.apply({ unasked: lapsed });
            // those that were not ripe yet
            watch.drawSoon();
        },
        // The level of the page, container or dialog that a part which may not be seen any more is in, to be loaded again: it shows then what a page
        // opened now does.
        around(part) {
            const vm = part.kind === "screen" ? part.vm : watch.shownBy(watch.ownerOf(part)) || part.vm;
            return raw({ vm, owner: vm, kind: "screen", pending: part.pending });
        },
        // Inside a screen that takes its changes, so it loads by itself: all that is in one made anew; of one drawn in place the rows of a list in
        // its own text, as the levels, containers and panels in it keep what they show (moqui.inPlace).
        inside: (part, screens) => screens.some((outer) => outer !== part && watch.within(watch.ownerOf(part), outer.vm) &&
            (!(moqui.inPlace && moqui.inPlace.of(outer.vm)) || (part.kind === "list" && watch.shownBy(watch.ownerOf(part)) === outer.vm))),
        // the nearest level or container around a component
        shownBy(vm) {
            for (let at = vm.$parent; at; at = at.$parent) if (at.activeComponent || at.curComponent) return at;
            return null;
        },
        showNotice() {
            const state = watch.state;
            const parts = watch.on ? watch.applicable().filter((part) => !part.pending.unasked) : [];
            if (watch.unaskedParts().length) watch.drawSoon();
            const pages = parts.filter((part) => part.pending.what !== "list");
            const anew = pages.filter((part) => part.kind === "screen");
            const dialog = pages.some((part) => watch.dialogOf(watch.ownerOf(part)));
            state.lists = parts.filter((part) => part.pending.what === "list" && !watch.inside(part, anew)).length;
            state.overDialog = dialog || pages.some((part) => watch.dialogsIn(part).length > 0);
            if (!pages.length) { state.notice = null; state.postponed = false; watch.changerAt = ""; state.changer = ""; }
            else {
                const by = new Set();
                pages.forEach((part) => (part.pending.told.records || []).forEach((record) => by.add(record.by)));
                const reload = pages.every((part) => part.pending.reload);
                const others = [];
                pages.forEach((part) => (part.pending.told.records || []).forEach((record) => {
                    if (record.by === "user" && !others.some(([entity, id]) => entity === record.entity && id === record.id)) others.push([record.entity, record.id]);
                }));
                if (others.length) watch.nameChanger(others);
                state.notice = { by: by.has("user") ? "user" : by.has("you") ? "you" : by.has("system") ? "system" : "", dialog, reload,
                    typed: pages.some((part) => watch.formsIn(part).some((form) => watch.typedNames(form).length > 0)), blocked: null };
            }
            watch.drawNotice();
        },
        registerNotice() {
            const floats = moqui.floats;
            if (!floats || !floats.register) return;
            floats.register(KIND, { title: () => moqui.t("Changed"), icon: "sym_o_sync", defaultSize: { w: 360, h: 200 }, minSize: { w: 260, h: 160 }, place: "right",
                dock: () => { if (!watch.drawing) watch.later(); },
                overModal: () => !!watch.state.overDialog && !!watch.state.notice && !watch.state.postponed,
                // the keys stay where the user has them
                opensItself: true, focus: () => true });
            floats.register(PEOPLE, { title: () => moqui.t("Also here"), icon: "sym_o_group", defaultSize: { w: 320, h: 170 }, minSize: { w: 240, h: 140 },
                // an offer to edit together opens it by itself, so not over the notice
                place: "bottom-right",
                dock: () => { if (!watch.drawing) watch.showPeople(false); },
                overModal: () => watch.state.peopleOpen && watch.state.peopleOver && watch.anyDialog(),
                opensItself: true, focus: () => true });
        },
        floating: () => !!(moqui.floats && moqui.floats.canFloat && moqui.floats.canFloat()),
        // The window is opened and closed with the notice; its content follows the state and nothing takes the focus.
        drawNotice() { watch.draw(KIND, !!watch.state.notice && !watch.state.postponed); },
        draw(kind, wanted) {
            const floats = moqui.floats;
            if (!floats || !floats.find || !floats.kinds || !floats.kinds[kind]) return;
            const open = floats.find(kind, "");
            watch.drawing = true;
            try {
                if (wanted && !open) floats.open(kind, "");
                else if (!wanted && open) floats.end(open.id, false);
            } finally { watch.drawing = false; }
        },
        // Later: a chip keeps it, and the next change of a record the page is about opens the window again.
        later() { watch.state.postponed = !!watch.state.notice; watch.drawNotice(); },
        again() { watch.state.postponed = false; watch.showNotice(); },

        // ---- apply ----

        within(vm, outer) {
            for (let at = vm; at; at = at.$parent) if (at === outer) return true;
            return false;
        },
        // The part a component is in, the nearest one.
        partOf(vm) {
            for (let at = vm; at; at = at.$parent) if (at.watchPart_ && at.watchPart_.live) return at.watchPart_;
            return null;
        },
        formsIn(part) {
            const owner = watch.ownerOf(part);
            // the rows of a view are the cells its answer wrote: the list, its pane and its other views stay as they are
            const inRows = (vm) => { for (let at = vm; at; at = at.$parent) if (at.$options && at.$options.name === "mListViewSlot") return true; return false; };
            return watch.forms().filter((form) => watch.within(form, owner) && (!part.vm.watchRows || inRows(form)));
        },
        // The fields of a form the user changed: not those a control filled in itself as it was drawn, nor those saved since.
        typedNames(form) {
            const saved = form.watchSaved_ || {};
            const auto = form.watchAuto_ || {};
            return Object.keys(form.fields).filter((name) => {
                const base = own(saved, name) ? saved : form.fieldsOriginal;
                // a file has no length, so it passes for an empty value
                const file = isFile(form.fields[name]) && form.fields[name] !== base[name];
                return (file || moqui.fieldChanged(form.fields, base, name)) && !(own(auto, name) && same(auto[name], form.fields[name]));
            });
        },
        // m-form: its fields changed. Until the user touches the form it is its controls that change them.
        fieldsSet(form) {
            if (form.watchTouched_) return;
            const auto = form.watchAuto_ = form.watchAuto_ || {};
            const carried = form.watchCarried_ || {};
            Object.keys(form.fields).forEach((name) => { if (!own(carried, name) && moqui.fieldChanged(form.fields, form.fieldsOriginal, name)) auto[name] = copy(form.fields[name]); });
        },
        touch(form) { form.watchTouched_ = true; },
        // m-form: these values take the place of those the page came with, which undone still asks about.
        settling(form, values) {
            const came = Object.fromEntries(Object.keys(values).map((name) => [name, copy(form.fieldsOriginal[name])]));
            form.watchHas_ = Object.assign(came, form.watchHas_);
        },
        // m-form: these values were saved and the form stays
        saved(form, values) {
            // it took another's changes meanwhile: what is there now is not what was saved
            const now = watch.forms().includes(form) || !(form.coEdit || nameOf(form)) ? null
                : watch.forms().find((one) => nameOf(one) === nameOf(form) && one.coEdit === form.coEdit);
            const part = now ? watch.partOf(now) : null;
            if (part) part.passed = true;
            form.watchSaved_ = Object.assign({}, form.watchSaved_);
            Object.keys(values).forEach((name) => { form.watchSaved_[name] = copy(values[name]); });
            watch.saves++;
            // the changes that wait to be taken were read before this save: they are read again
            const late = watch.pendingParts().filter((one) => !one.pending.reload && !one.follow);
            late.forEach((one) => {
                // of what the clock's look found nobody told
                if (one.pending.clock) one.lookAt = watch.now() + SECOND;
                else watch.still(one, Object.assign({}, one.pending.told, { changed: one.pending.unasked !== OWN }), SECOND);
                one.pending = null;
            });
            if (!late.length) return;
            watch.showNotice();
            watch.pump();
        },

        // The control of a field, its label and the text it shows. Not one of a form in it: a link of a row (Remove) posts the row's key.
        control(form, name) {
            return watch.controls(form, '[name="' + String(name).replace(/["\\]/g, "\\$&") + '"]').get(String(name)) || null;
        },
        // the controls of all its fields, by their names
        controls(form, selector) {
            const el = form.$el;
            const out = new Map();
            if (!el || !el.querySelectorAll) return out;
            const own = (form.$refs && form.$refs.qForm && form.$refs.qForm.$el) || el;
            const isOwn = (one) => { const at = one.closest("form"); return !at || at === own || !el.contains(at) || at === el; };
            el.querySelectorAll(selector || "[name]").forEach((one) => { const name = one.getAttribute("name"); if (!out.has(name) && isOwn(one)) out.set(name, one); });
            return out;
        },
        labelOf(form, name) {
            const control = watch.control(form, name);
            const field = control && control.closest(".q-field, .q-checkbox, .q-toggle, .m-field-text");
            const label = field && field.querySelector(".q-field__label, .q-checkbox__label, .q-toggle__label, .m-field-text-label");
            const text = label ? label.textContent.trim() : "";
            return text || String(name).replace(/_\d+$/, "").replace(/([a-z])([A-Z])/g, "$1 $2").replace(/^./, (ch) => ch.toUpperCase());
        },
        textOf(form, name) {
            const value = form.fields[name];
            const control = watch.control(form, name);
            // a password is given back to its field, and never shown
            if (control && control.type === "password") return form.fields[name] ? "\u2022\u2022\u2022\u2022\u2022\u2022" : "";
            const field = control && control.closest(".q-select");
            const shown = field ? Array.from(field.querySelectorAll(".q-field__native > span, .q-chip__content")).map((el) => el.textContent.trim()).filter((text) => text).join(", ") : "";
            const text = (one) => (one === null || one === undefined ? "" : isFile(one) ? one.name : String(one));
            return shown || (Array.isArray(value) ? value.map(text).join(", ") : text(value));
        },
        isText(form, name) {
            const control = watch.control(form, name);
            return !!control && !control.closest(".q-select") && (control.tagName === "TEXTAREA" || (control.tagName === "INPUT" && ["", "text", "number", "date", "time", "datetime-local", "email", "url", "tel"].includes(control.getAttribute("type") || "")));
        },
        // The key fields of a row's form, when its list says which they are, as one with a tree or lanes does (m-list-views).
        listKey(form) {
            let list = form.$parent;
            while (list && list.$options.name !== "mListViews") list = list.$parent;
            if (!list || !inRow(nameOf(form)) || rowless(nameOf(form)).replace(/_[tc]?$/, "") !== String(list.id).replace(/_views$/, "")) return null;
            const { tree, lanes } = list.conf;
            const names = moqui.listViews.list((tree || lanes || {}).keyFields);
            const given = names.filter((name) => ![undefined, null, ""].includes(form.fieldsOriginal[name]));
            return names.length && given.length === names.length ? Object.fromEntries(names.map((name) => [name, String(form.fieldsOriginal[name])])) : null;
        },
        // A value of a row as it is stored, as text: none is "", and how long ago something was is no difference.
        stored(form, name) {
            const values = own(form.watchSaved_ || {}, name) ? form.watchSaved_ : form.fieldsOriginal;
            return watch.timeless(even(values[name] === null || values[name] === undefined ? "" : String(values[name])));
        },
        // The names a row has, without its ending (all: those with it, when they are known): not the client's own, nor the text shown for a value
        // it has too, nor an operation key and the like, which is another each time the row is drawn (moqui.isOneTime), but where it is a key field (keys).
        rowNames(form, suffix, all, keys) {
            const values = form.fieldsOriginal;
            return (all || Object.keys(values).filter((name) => !suffix || name.endsWith(suffix))).map((name) => (suffix ? name.slice(0, -suffix.length) : name))
                .filter((name) => !(moqui.isOneTime(name) && !(keys || []).includes(name)) && !/^moqui|^pageIndex$|^orderByField$|^_/i.test(name) && !(name.endsWith("_display") && own(values, name.replace(/_display$/, "") + suffix)));
        },
        // What a row (or a form of one) is known by: {known, is: {name: value}, names}. known: the server names its key fields, those of
        // the view its list has (listKey) or of the entity it is of (data-key-fields); then is has these, and of the last what the row posts
        // and does not show too, as a view may lack a part of the key, but for versions (VERSION). Of any other row one cannot tell what is of
        // its key, so is has all it has, also what is empty: with one other value it may be another record, and what was typed in it is offered
        // to be copied, never put in a row by a guess.
        rowKey(form, suffix) {
            const listed = suffix ? null : watch.listKey(form);
            if (listed) return { known: true, is: Object.fromEntries(Object.keys(listed).map((name) => [name, watch.stored(form, name)])), names: Object.keys(listed) };
            const el = form.$el;
            const table = el && el.closest && (el.closest("[data-key-fields]") || el.querySelector("[data-key-fields]"));
            const keyed = table ? table.getAttribute("data-key-fields").split(" ") : [];
            const known = keyed.length > 0 && keyed.every((name) => watch.stored(form, name + suffix) && !watch.control(form, name + suffix));
            const names = watch.rowNames(form, suffix, null, keyed);
            const shown = (name) => own(form.fieldsOriginal, name + "_display" + suffix) || name.endsWith("_display") || !!watch.control(form, name + suffix);
            const of = known ? names.filter((name) => keyed.includes(name) || !(VERSION.test(name) || shown(name))) : names;
            const is = Object.fromEntries(of.map((name) => [name, watch.stored(form, name + suffix)]));
            // the row to add with has it all empty; one that has nothing but what the user sees tells nothing
            return names.some((name) => !watch.control(form, name + suffix)) ? { known, is, names } : null;
        },
        // whether a form, or a row of one that is a whole list (suffix), has the values a row was known by
        holds: (form, suffix, key) => Object.keys(key.is).every((name) => watch.stored(form, name + suffix) === key.is[name]) &&
            (key.known || watch.rowNames(form, suffix).every((name) => key.names.includes(name) || !watch.stored(form, name + suffix))),
        // the rows of such a form with a field of that name, as their endings, that have them
        rowsWith: (form, field, key) => Object.keys(form.fieldsOriginal).filter((one) => one.startsWith(field + "_") && /^\d+$/.test(one.slice(field.length + 1)))
            .map((one) => one.slice(field.length)).filter((suffix) => watch.holds(form, suffix, key)),
        // the forms of rows of that name and place that have them
        rowForms: (formName, box, key) => watch.forms().filter((one) => inRow(nameOf(one)) && rowless(nameOf(one)) === formName && boxOf(one) === box && watch.holds(one, "", key)),
        // Whether the key fields a list names (keys) tell its rows from each other in a text of its screen: not when two rows have the same ones, as
        // where a role or a date is of the key too. By what the forms of those names post (names: of a dialog that is open over a row), or by the
        // addresses that a row's dialogs with such an id load, as the dialogs of the other rows are not there to be asked. A form's name may be the
        // same in all rows: which row it is in is known by the number of the dialog around it, or by its own, else by its place.
        keysTell(text, names, keys) {
            const ofRows = new Set(names.map(unnumbered));
            const doc = new root.DOMParser().parseFromString("<body>" + String(text || "").replace(/<(\/?)template\b/g, "<$1m-template"), "text/html");
            const seen = new Map();
            const numbersOf = (id) => (/(?:_[tc]?\d+)+$/.exec(id || "") || [])[0];
            const rowOf = (el, name) => { const dialog = el.closest("m-container-dialog[id]"); return (dialog && numbersOf(dialog.id)) || numbersOf(name) || el.closest(".tbody .tr") || el; };
            const isNew = (el, name, pairs) => {
                const values = Object.fromEntries(pairs.filter(([one, value]) => value && (keys.includes(one) || (isId(one) && !moqui.isOneTime(one)))));
                if (!keys.every((one) => values[one])) return true;
                const is = unnumbered(name) + JSON.stringify(Object.entries(values).sort());
                const row = rowOf(el, name);
                if (!seen.has(is)) seen.set(is, row);
                return seen.get(is) === row;
            };
            const plain = (value) => { const is = watch.literal(value); return is === null ? value.replace(/^(?:null|undefined)$/, "") : is; };
            return Array.from(doc.querySelectorAll("m-form, m-form-link, m-dynamic-dialog")).every((el) => {
                const isDialog = el.localName === "m-dynamic-dialog";
                const name = el.getAttribute(isDialog ? "id" : "name") || "";
                if (!ofRows.has(unnumbered(name))) return true;
                if (isDialog) return isNew(el, name, Array.from(new URLSearchParams((el.getAttribute("url") || "").split("?")[1] || "")));
                return isNew(el, name, watch.entries(el.getAttribute(":fields-initial")).map(([one, value]) => [one, plain(value)])
                    .concat(Array.from(el.querySelectorAll('input[type="hidden"][name]'), (input) => [input.name, input.value])));
            });
        },
        // The same of the row that a component is in, by the rows beside it.
        rowTells(vm, keys) {
            const row = watch.rowOf(vm);
            if (!row) return true;
            const by = watch.formsByRow();
            const is = watch.rowRecord(by, row, keys);
            return !Array.from(row.parentElement.children).some((one) => one !== row && one.classList.contains("tr") && sameRecord(is, watch.rowRecord(by, one, keys)));
        },
        // The names of the forms that are of another record in the text now than in the one shown before, by parameters that came to the address or
        // went from it (values: what is or was in them): one that no control shows is another there, and is an ID or was or is such a value.
        // Versions say nothing of it, and the forms and values of a row go by the row (rowKey).
        formsOfOthers(shown, now, values) {
            const [before, after] = [shown, now].map((text) => watch.read(text).hidden);
            const of = (form, name) => {
                const value = own(form, name) ? form[name] : "null";
                const text = watch.literal(value);
                return text === null ? value.replace(/^(?:null|undefined)$/, "") : text;
            };
            return Object.keys(before).filter((form) => !inRow(form) && own(after, form) && Object.keys(Object.assign({}, before[form], after[form])).some((name) => {
                if (VERSION.test(name) || /^_|_\d+$/.test(name)) return false;
                const [was, is] = [of(before[form], name), of(after[form], name)];
                return was !== is && ((isId(name) && !moqui.isOneTime(name)) || values.has(was) || values.has(is));
            }));
        },
        // What was typed in those forms of vm is offered to be copied, and they go on with what is stored.
        letGo(vm, names) {
            const forms = watch.forms().filter((form) => names.includes(nameOf(form)) && watch.within(form, vm));
            const typed = forms.reduce((all, form) => all.concat(watch.typedIn(form)), []);
            typed.forEach((item) => { item.form.fields[item.field] = copy(item.form.fieldsOriginal[item.field]); });
            watch.kept = watch.kept.filter((item) => !forms.includes(item.form));
            if (typed.length) watch.keep(typed.map((item) => ({ form: null, label: item.label, mineText: item.mineText })));
        },
        // What the user typed in the forms of a part, to be put in the forms made in their place.
        keepOf(part) {
            const out = [];
            watch.formsIn(part).forEach((form) => out.push(...watch.typedIn(form)));
            return out;
        },
        typedIn(form) {
            const out = [];
            const saved = form.watchSaved_ || {};
            const names = watch.typedNames(form);
            if (names.length) {
                const [box, shown, twin] = [boxOf(form), shownIn(form), inTwin(form)];
                const multi = form.fields._isMulti === "true";
                const row = !multi && inRow(nameOf(form));
                const formName = row ? rowless(nameOf(form)) : nameOf(form);
                // one that another row has too tells nothing
                const alone = (key, others) => (key && !others(key) ? key : null);
                const rowKey = row ? alone(watch.rowKey(form, ""), (key) => watch.rowForms(formName, box, key).some((one) => one !== form)) : undefined;
                names.forEach((name) => {
                    const at = multi ? /_\d+$/.exec(name) : null;
                    const bare = at ? name.slice(0, -at[0].length) : name;
                    out.push({ form, box, shown, twin, field: name, formName, row, key: at ? alone(watch.rowKey(form, at[0]), (key) => watch.rowsWith(form, bare, key).length > 1) : rowKey,
                        inRow: !!at, name: bare, base: copy(own(saved, name) ? saved[name] : form.fieldsOriginal[name]), mine: copy(form.fields[name]),
                        label: watch.labelOf(form, name), mineText: watch.textOf(form, name), text: watch.isText(form, name) });
                });
            }
            return out;
        },
        // m-form: it was saved with these values and comes again on this screen, where it goes on for those who edit it together:
        // what was typed since is put in the form made anew.
        goesOn(form, sent) {
            // the one that is there now, which was made since when they saved twice
            const now = watch.on && moqui.together ? moqui.together.formOf(form.coEdit) : null;
            if (!now) return;
            // what another put in that is not what the user typed
            const typed = now === form ? null : watch.typedNames(now);
            watch.saved(now, typed ? Object.fromEntries(Object.entries(sent).filter(([name]) => typed.includes(name))) : sent);
            watch.kept = watch.kept.filter((item) => item.out);
            // until the next is made
            watch.went = raw({ vm: now, until: watch.now() + 2 * MINUTE });
        },
        // What Apply cannot keep: text outside the forms, and what was typed in a row that cannot be told from another.
        cannotKeep: (parts, kept) => kept.filter((item) => !keepable(item) || item.twin).map((item) => item.mineText).concat(watch.looseIn(parts)),
        looseIn(parts) {
            const out = [];
            Array.from(watch.loose).forEach((el) => {
                if (!el.isConnected) { watch.loose.delete(el); return; }
                const text = looseText(el);
                if (!text) return;
                const inside = parts.some((part) => {
                    if (part.follow && part.follow.changed) return false;
                    if (moqui.inPlace && moqui.inPlace.of(part.vm)) return false;
                    const vm = watch.ownerOf(part);
                    // the rows of a view are made anew, not the list, its pane and its other views
                    if (part.vm.watchRows) return !!(vm.$el && vm.$el.contains && vm.$el.contains(el)) && !!el.closest(part.vm.watchRows);
                    return (vm.$el && vm.$el.contains && vm.$el.contains(el)) || (el.closest(".q-popup-edit") && !watch.dialogOf(vm));
                });
                if (inside) out.push(text);
            });
            return out;
        },

        // What of these parts, which are drawn whatever was typed in them, has no form to be put in.
        lostWith(parts, kept) {
            const anew = parts.filter((part) => part.pending.reload || !(moqui.inPlace && moqui.inPlace.of(part.vm)));
            const items = kept.filter((item) => !keepable(item) && anew.some((part) => watch.formsIn(part).includes(item.form)));
            items.forEach((item) => { item.form.fields[item.field] = copy(item.form.fieldsOriginal[item.field]); });
            return items.map((item) => ({ form: null, label: item.label, mineText: item.mineText }))
                .concat(watch.looseIn(anew).map((text) => ({ form: null, label: moqui.t("Text"), mineText: text })));
        },

        // Put the changes in. anyway: also what cannot be kept is given up. lists: the lists alone. part: that one alone, when
        // nothing has to be asked for it. unasked: these, which the user is not asked about (all of one kind).
        apply(options) {
            const opts = options || {};
            let parts = opts.unasked || watch.applicable().filter((part) => !part.pending.unasked && (opts.part ? part === opts.part : !opts.lists || part.pending.what === "list"));
            if (!parts.length) return false;
            const quiet = !!opts.part || !!opts.unasked;
            const isLapsed = !!opts.unasked && parts[0].pending.unasked === LAPSED;
            const refused = isLapsed ? parts.filter((part) => part.pending.reload) : [];
            if (refused.length) {
                const around = refused.map(watch.around).filter((one, at, all) => all.findIndex((other) => other.vm === one.vm) === at);
                parts = parts.filter((part) => !refused.includes(part)).concat(around);
                refused.forEach((part) => { part.pending = null; });
            }
            // what is inside a screen made anew loads by itself
            const anew = parts.filter((part) => part.kind === "screen");
            parts = parts.filter((part) => !watch.inside(part, anew));
            // a form is in each of the parts around it, and is asked once
            const kept = parts.reduce((all, part) => all.concat(watch.keepOf(part).filter((item) => !all.some((one) => one.form === item.form && one.field === item.field))), []);
            const blocked = opts.anyway || isLapsed ? [] : watch.cannotKeep(parts, kept);
            if (blocked.length && quiet) return false;
            if (blocked.length) {
                if (watch.state.notice) watch.state.notice.blocked = blocked.map((text) => (text.length > 80 ? text.slice(0, 80) + "…" : text));
                else { watch.state.notice = { by: "", typed: true, blocked, lists: true }; watch.state.postponed = false; watch.drawNotice(); }
                return false;
            }
            // What the user may not see any more goes though it takes something typed with it, which is offered to be copied. A screen drawn in place
            // sees to that itself (redraws).
            const lost = isLapsed ? watch.lostWith(parts, kept) : [];
            // the user asked for them, and looks at them; what one of those who edit a form together saved they all saw
            watch.forms().filter((form) => (!quiet || form.coEdit) && watch.pageDialog(form) && parts.some((part) => watch.within(form, part.vm))).forEach((form) => { form.watchTakes_ = true; });
            const place = watch.place(!quiet);
            // what is made now is not yet what a save answered with
            if (watch.went) watch.went.again = true;
            const here = moqui.stillHere();
            // what waits for a form that is not there again yet waits on
            watch.kept = watch.kept.filter((item) => item.out || !watch.forms().includes(item.form)).concat(kept.filter(keepable).map((item) => Object.assign(item, { here, until: watch.now() + KEPT_FOR })));
            watch.keptUntil = watch.now() + KEPT_FOR;
            if (lost.length) watch.keep(lost);
            watch.reopen = new Set(parts.reduce((all, part) => all.concat(watch.dialogsIn(part).map(dialogKey)), []));
            if (quiet && moqui.inPlace) moqui.inPlace.aimed();
            // the other parts that the same news told of are looked at now, and taken with these (check)
            const numbers = quiet ? [] : parts.reduce((all, part) => all.concat((part.pending.told && part.pending.told.numbers) || []), []);
            if (numbers.length) watch.takes = { numbers: new Set(numbers), lists: !!opts.lists, until: watch.now() + 5 * SECOND };
            const followed = new Map();
            parts.forEach((part) => {
                const { pending } = part;
                const { text, textAt, result, reload } = pending;
                part.pending = null;
                part.quiet = quiet && (part.follow || part.vm.watchRows) ? watch.loadNo : 0;
                // the user asked for them
                if (!quiet) watch.ownersOf(part).forEach(watch.afresh);
                if (part.follow) {
                    const { text: shown, textAt: shownAt } = part.taking || part;
                    part.taking = { pending, text: shown, textAt: shownAt, after: watch.loadNo };
                    Object.assign(part, { text, textAt });
                    watch.followersOf(part.path).forEach((follow) => followed.set(follow, (followed.get(follow) || []).concat(part.path)));
                } else if (reload) part.vm.watchReload(isLapsed);
                else {
                    Object.assign(part, { text, textAt });
                    part.vm.watchTake(part.kind === "screen" ? { text, headers: result.headers } : result.json);
                }
            });
            followed.forEach((paths, follow) => watch.take(follow, paths));
            watch.parts.forEach((part) => { if (part.due && part.told && (part.told.numbers || []).some((number) => numbers.includes(number))) watch.look(part, true); });
            watch.showNotice();
            watch.putBack(place, parts);
            watch.settleLater();
            return true;
        },

        // ---- the client loads a part of the page again by itself (the lanes of a list after their changes) ----

        // Whether all that was typed in what vm shows (null: the page) can be put in the forms made in place of those there. When
        // not, what loads waits.
        canKeep(vm) {
            if (watch.forms().some((form) => (!vm || watch.within(form, vm)) && watch.typedIn(form).some((item) => !keepable(item) || item.twin))) return false;
            return !Array.from(watch.loose).some((el) => el.isConnected && looseText(el) && (!vm || !!(vm.$el && vm.$el.contains && vm.$el.contains(el))));
        },
        // A load that makes forms again: still() while it is on its way, here() while the place it is for is shown, and the ids of the open
        // dialogs that open again with it.
        keepWhile(still, here, dialogs) {
            watch.loads = { still, here: here || still, dialogs: dialogs || [] };
            watch.cursor = null;
        },
        // What vm (a level of the page, a container, a dialog) shows is another now. Of that load, or when it is the rows of a list read again
        // in place (here: whether the page they were asked for is still shown), what was typed in it by then is put in the forms made in place
        // of those that go. What has no form to be put in is shown (settle).
        draws(vm, here) {
            // another place is drawn: that load is over, also when the user comes back
            if (watch.loads && !watch.loads.here()) watch.loads = watch.cursor = null;
            const { loads } = watch;
            if (!here && !(loads && loads.still())) return;
            const drawn = watch.drawn = { vm, here: here || loads.here };
            // until it is drawn, which is not asked for yet
            Promise.resolve().then(() => vm.$nextTick(() => {
                if (watch.drawn === drawn) watch.drawn = null;
                if (here) watch.cursorBack();
            }));
            if (here) return;
            // the first of its levels
            if (loads.dialogs) { watch.reopen = new Set(loads.dialogs); watch.errors = []; }
            loads.dialogs = null;
            watch.keep(Array.from(watch.loose).filter((el) => el.isConnected && looseText(el) && vm.$el && vm.$el.contains && vm.$el.contains(el))
                .map((el) => ({ form: null, label: moqui.t("Text"), mineText: looseText(el) })));
        },
        // A form goes: closed by the user, or because the place it is in is drawn anew.
        leaves(form) {
            if (!form.fields || !form.fieldsOriginal || !watch.drawn || !watch.within(form, watch.drawn.vm)) return;
            const at = root.document && root.document.activeElement;
            if (at && form.$el && form.$el.contains && form.$el.contains(at)) watch.cursor = watch.place();
            const { here } = watch.drawn;
            watch.keep(watch.typedIn(form).map((item) => Object.assign(item, { here })));
            // what was wrong with a field stays by it while it has that value (m-form)
            const row = inRow(nameOf(form)) ? watch.rowKey(form, "") : null;
            if (form.fieldErrors && Object.keys(form.fieldErrors).length) watch.errors.push({ form, row, here, errors: Object.assign({}, form.fieldErrors), values: Object.assign({}, form.fieldErrorValues) });
        },
        // the cursor again in the form that is there now, once the load is drawn
        cursorBack() {
            const { cursor } = watch;
            watch.cursor = null;
            if (cursor) watch.putBack(cursor);
        },
        // The data of a server-static screen is about to be read into it, in place: its forms take their new first values, and what
        // was typed stays. A form with a text that could not be told from another's keeps what it has, and so does one in a container or a
        // dialog with a screen of its own, which takes nothing.
        taking(vm, here) {
            const typed = watch.forms().filter((form) => watch.within(form, vm) && boxOf(form) === boxOf(vm)).reduce((all, form) => all.concat(watch.typedIn(form)), []);
            watch.spared = new Set(typed.filter((item) => !keepable(item)).map((item) => item.form));
            watch.keep(typed.filter((item) => !watch.spared.has(item.form)).map((item) => Object.assign(item, { here })));
            watch.merging(vm);
        },
        keep(typed) {
            typed.forEach((item) => { item.until = watch.now() + KEPT_FOR; });
            watch.kept = watch.kept.filter((item) => item.out || !typed.some((other) => other.form && other.form === item.form)).concat(typed);
            watch.keptUntil = watch.now() + KEPT_FOR + SECOND;
            watch.settleLater();
            if (typed.some(isPlaceless)) watch.settleSoon();
        },
        // A dialog is made: whether it was open in the page it was made anew with.
        reopens(vm) {
            if (!watch.reopen || !watch.reopen.size) return false;
            const was = () => { const key = watch.now() <= watch.keptUntil ? dialogKey(vm) : null; return key !== null && watch.reopen.has(key) && !hasTwin(vm) && watch.reopen.delete(key); };
            if (!isRowsOwn(vm)) return was();
            // the forms that tell its row's record are there a little later
            vm.$nextTick(() => { if (!vm.$.isUnmounted && was()) Object.assign(vm, { reopened: true, isShown: true }); });
            return false;
        },
        // none for one of two that are alike
        dialogKey: (vm) => (hasTwin(vm) ? null : dialogKey(vm)),
        // An m-form is made (or given other first values, now): what was typed in the one before it is put in.
        carry(form, now) {
            const went = watch.went && watch.now() <= watch.went.until ? watch.went : null;
            if (went && went.vm !== form && went.vm.coEdit === form.coEdit && nameOf(went.vm) === nameOf(form)) {
                watch.kept = watch.kept.filter((item) => item.form !== went.vm).concat(watch.typedIn(went.vm).map((item) => Object.assign(item, { until: watch.now() + KEPT_FOR })));
                watch.keptUntil = watch.now() + KEPT_FOR;
                watch.went = went.again ? raw({ vm: form, until: went.until }) : null;
            }
            if (watch.now() > watch.keptUntil) return;
            const wrong = now ? null : watch.errors.find((one) => one.here() && sameForm(one.form, form) && (!inRow(nameOf(form)) || (!!one.row && watch.holds(form, "", one.row))));
            if (wrong) {
                watch.errors = watch.errors.filter((one) => one !== wrong);
                Object.assign(form.fieldErrorValues, wrong.values);
                Object.assign(form.fieldErrors, wrong.errors);
            }
            if (!watch.kept.length) return;
            const name = nameOf(form);
            const values = form.fieldsOriginal;
            const twin = !now && inTwin(form);
            // what was typed in a row waits until all of them are there: which one it is of is seen then
            if (inRow(name) && watch.kept.some((item) => item.row)) watch.rowsCome(form);
            watch.kept = watch.kept.filter((item) => {
                if (item.row || item.out) return true;
                if (now ? item.form !== form : !keepable(item) || twin || (item.twin && item.form !== form) || item.box !== boxOf(form) || !sameShown(item.shown, shownIn(form)) || (item.here && !item.here())) return true;
                if (name !== item.formName) return true;
                let at = item.name;
                if (item.inRow) {
                    const rows = watch.rowsWith(form, item.name, item.key);
                    if (rows.length !== 1) { item.out = item.form === form; return true; }
                    at = item.name + rows[0];
                }
                if (!own(form.fields, at) && !own(values, at) && item.inRow) return true;
                watch.put(form, at, item);
                return false;
            });
            if (watch.kept.some(isPlaceless)) watch.settleSoon();
        },
        // What was typed is in the form again, or is asked about when another gave the field another value.
        put(form, at, item) {
            form.watchCarried_ = Object.assign({}, form.watchCarried_, { [at]: true });
            const theirs = copy(form.fieldsOriginal[at]);
            if (same(even(theirs), even(item.base)) || same(even(theirs), even(item.mine)) || (moqui.together && moqui.together.settled(form, at))) form.fields[at] = item.mine;
            else watch.conflict(form, at, { value: item.mine, text: item.mineText, label: item.label, typed: item.text });
        },
        // The form of a row is there with what is stored: once all that come with it are, what was typed in a row is put in the one that is
        // known to be it. When two are like it none is. What has no row then is out: it waits to be shown (settle).
        rowsCome(form) {
            watch.came.add(form);
            if (watch.came.size > 1) return;
            root.Vue.nextTick(() => {
                const { came } = watch;
                watch.came = new Set();
                watch.kept = watch.kept.filter((item) => {
                    if (!item.row || !keepable(item) || item.out || (item.twin && !watch.forms().includes(item.form)) || (item.here && !item.here())) return true;
                    const rows = watch.rowForms(item.formName, item.box, item.key).filter((one) => sameShown(item.shown, shownIn(one)) && (one === item.form || !inTwin(one)));
                    const [row] = rows;
                    if (rows.length === 1 && came.has(row) && (own(row.fields, item.name) || !!watch.control(row, item.name))) { watch.put(row, item.name, item); return false; }
                    // the row it was typed in is another now, or gone
                    if (came.has(item.form) || !watch.forms().includes(item.form)) item.out = true;
                    return true;
                });
                if (watch.kept.some(isPlaceless)) watch.settleSoon();
            });
        },
        came: new Set(),
        // The user and another gave a field two values: it shows the other's now, and is asked about soon, with any others.
        // mine: {value, text (as it was shown), label, typed (it is a text)}.
        conflict(form, name, mine) {
            const typed = mine.typed === undefined ? watch.isText(form, name) : mine.typed;
            // one is asked about once: what it showed last is theirs
            watch.state.conflicts = watch.state.conflicts.filter((item) => item.form.vm !== form || item.name !== name);
            watch.state.conflicts.push({ form: raw({ vm: form }), name, label: mine.label || watch.labelOf(form, name), mine: raw({ value: mine.value }), theirs: raw({ value: copy(form.fields[name]) }),
                mineText: mine.text, theirsText: "", text: typed, choice: "", edited: typed ? String(mine.value === null || mine.value === undefined ? "" : mine.value) : "" });
            clearTimeout(watch.conflictTimer);
            watch.conflictTimer = setTimeout(watch.ask, watch.ASK);
        },
        // The open dialog whose content is the page's own (mContainerDialog) that a form is in, or null
        pageDialog(form) {
            for (let at = form; at; at = at.$parent) {
                const name = at.$options && at.$options.name;
                if (name === "mContainerDialog") return at.isShown ? at : null;
                if (name === "mDynamicDialog" || name === "mDynamicContainer") return null;
            }
            return null;
        },
        besides: (form) => { const dialog = watch.pageDialog(form); return dialog ? watch.forms().filter((one) => watch.pageDialog(one) === dialog) : []; },
        // The versions (VERSION) that a form in an open dialog keeps as it was opened with, while the page around it is drawn with what is
        // stored now: that may be of another person's save that the user has not seen, and the form would be posted over it without a word (a
        // deal closed at another amount, a change approved that nobody looked at). The server refuses it once instead. It takes those of now
        // after its own save or that of another form in the dialog, when it was refused (sent), and when the user asked for the changes (apply).
        // One the user sees in a field is no such version, and an operation key says nothing of what is stored.
        unseen(form, now) {
            const takes = form.watchTakes_;
            form.watchTakes_ = false;
            const kept = takes || form.$options.name !== "mForm" || !watch.pageDialog(form) ? [] : Object.keys(now).filter((name) => isVersion(name) &&
                own(form.fieldsOriginal, name) && !same(form.fieldsOriginal[name], now[name]) && !watch.control(form, name));
            form.watchUnseen_ = kept.length ? Object.fromEntries(kept.map((name) => [name, copy(now[name])])) : null;
            return kept;
        },
        isVersion,
        // Whether what is typed goes into it: not in one that only shows its value.
        isTyped: (control) => !!control && !control.readOnly && !control.disabled,
        // What forms send that the user does not type: [{of, name, value}], of is the name of the form without the number of its row. Not the
        // versions, but with all, and one that is a key field (keys).
        sends(forms, keys, all) {
            return forms.reduce((sent, form) => {
                const of = unnumbered(nameOf(form)) + " ";
                const put = (name, value) => { if (keys.includes(name) || (!moqui.isOneTime(name) && (all || !isVersion(name)))) sent.push({ of, name, value }); };
                hiddenIn(form).forEach((el) => { if (!/^moqui|^pageIndex$|^orderByField$|^_/i.test(el.name)) put(el.name, el.value); });
                const controls = watch.controls(form);
                watch.rowNames(form, "", null, keys).forEach((name) => { if (!watch.isTyped(controls.get(name))) put(name, watch.stored(form, name)); });
                sent.push({ of, name: ACTION, value: String(form.action || "") });
                return sent;
            }, []);
        },
        // What tells a record from others in that, {name: value}: where all key fields of its list (keys) are in it, they and what else is named as
        // an ID, as the rest may be another after a save of the same record; else all of it. Null: it has nothing of a record.
        tells(sent, keys) {
            if (!sent.some((one) => one.name !== ACTION)) return null;
            const known = keys.length > 0 && keys.every((name) => sent.some((one) => one.name === name && one.value));
            const is = Object.fromEntries(sent.filter(({ name }) => !known || name === ACTION || keys.includes(name) || isId(name)).map(({ of, name, value }) => [of + name, value]));
            if (known) is[KNOWN] = "true";
            return is;
        },
        // The forms by the row they are in (its element: one of a list, or a form that is one of several with a number or a link's that posts), a form for all rows in
        // each of them; and by the element that a button names to send one. For one look at many rows.
        formsByRow() {
            const [rows, sent, ends] = [new Map(), new Map(), new Map()];
            const add = (row, form) => { if (rows.has(row)) rows.get(row).push(form); else rows.set(row, [form]); };
            watch.forms().filter((form) => form.$options.name === "mForm" && form.$el && form.$el.querySelectorAll).forEach((form) => {
                const { $el } = form;
                const row = $el.closest(".tbody .tr");
                const isRow = inRow(nameOf(form)) || (!row && hiddenIn(form).length > 0);
                const sender = $el.matches("form") ? $el : $el.querySelector("form");
                if (sender) sent.set(sender, form);
                if (row) add(row, form);
                if (isRow && row !== $el) add($el, form);
                if (form.fields._isMulti === "true" || (isRow && !row)) $el.querySelectorAll(".tbody .tr").forEach((one) => add(one, form));
            });
            // the names of a form for all rows, by the number they end in
            const endsOf = (form) => {
                if (!ends.has(form)) {
                    const all = new Map();
                    Object.keys(form.fieldsOriginal).forEach((name) => { const at = /_\d+$/.exec(name); if (at) { if (all.has(at[0])) all.get(at[0]).push(name); else all.set(at[0], [name]); } });
                    ends.set(form, all);
                }
                return ends.get(form);
            };
            return { rows, sent, endsOf };
        },
        // Which record a row is of, as tells has it: by what its forms send and those its buttons send, its part of a form for all rows, and the
        // links in it, the first one and all (not those of a list in the row).
        rowRecord(by, row, keys) {
            const isAll = (form) => form.fields._isMulti === "true" && form.$el !== row;
            const inIt = by.rows.get(row) || [];
            const forms = new Set(inIt.filter((form) => !isAll(form)));
            row.querySelectorAll("button[form]").forEach((one) => { const form = by.sent.get(one.form); if (form && !isAll(form)) forms.add(form); });
            const sent = watch.sends(Array.from(forms), keys);
            const list = inIt.find(isAll);
            if (list) {
                const shown = Array.from(row.querySelectorAll("[name]"));
                const typed = shown.filter(watch.isTyped).map((one) => one.getAttribute("name"));
                const end = shown.map((one) => (/_\d+$/.exec(one.getAttribute("name")) || [])[0]).find((one) => one);
                if (end) watch.rowNames(list, end, by.endsOf(list).get(end) || [], keys).forEach((name) => { if ((keys.includes(name) || !isVersion(name)) && !typed.includes(name + end)) sent.push({ of: "row ", name, value: watch.stored(list, name + end) }); });
            }
            const link = row.querySelector("a[href]");
            if (link) {
                sent.push({ of: "link", name: "", value: watch.linksTo([link]) });
                sent.push({ of: LINKS, name: "", value: watch.linksTo(Array.from(row.querySelectorAll("a[href]")).filter((one) => one.closest(".tbody .tr") === row.closest(".tbody .tr"))) });
            }
            return watch.tells(sent, keys);
        },
        // A function that tells what record a row is of, as text: all that its forms and links have (rowRecord), else what it says.
        recordsOf() {
            const by = watch.formsByRow();
            return (el) => {
                const is = el.matches(".tbody .tr") ? watch.rowRecord(by, el, []) : null;
                return is ? JSON.stringify(Object.entries(is).sort()) : el.textContent.trim();
            };
        },
        // where links go, without the versions of records
        linksTo: (links) => links.map((one) => {
            const [path, search] = one.getAttribute("href").split("?");
            return path + "?" + Array.from(new URLSearchParams(search || "")).filter(([name]) => !VERSION.test(name)).map((pair) => pair.join("=")).join("&");
        }).join(" "),
        // What tells the record of the entry that an element is in, null when it is in none or nothing tells it: a form that is one of several with a
        // number (an entry of a section-iterate), a link's that posts, or the row of a list; in a row, that of an entry within it first (entryForm). The
        // ID and the number are no guide: another entry has them once the page is drawn again, and in a section-iterate within another each group has
        // the same ones. row: what tells the row that such an entry is in, where the entries of two rows send the same. keys: the key fields that tell the
        // row. lasting: the values of the record that last, where they tell it from the others, as another value of it may have changed (lastingOf).
        entryOf(el, by, keys) {
            const row = el && el.closest ? el.closest(".tbody .tr") : null;
            if (!el || !el.closest) return null;
            const form = row ? watch.entryForm(el, row) : watch.forms().find((one) => one.$el && one.$el.contains && one.$el.contains(el) && (inRow(nameOf(one)) || hiddenIn(one).length > 0));
            if (!row && !form) return null;
            const all = by || watch.formsByRow();
            const rows = row ? Array.from(row.parentElement.children).filter((one) => one.classList.contains("tr")) : [];
            const known = !row ? [] : keys || watch.rowKeys(all, row, rows);
            const tell = (one) => (one === row || rows.includes(one) ? watch.rowRecord(all, one, known) : watch.tells(watch.sends([one], []), []));
            const is = tell(form || row);
            if (!is) return null;
            const lasting = lastingOf(is);
            const beside = () => (form ? watch.forms().filter((one) => rowless(nameOf(one)) === rowless(nameOf(form))) : rows);
            return { is, keys: known, inner: !!row && !!form, row: row && form ? tell(row) : null,
                lasting: !by && lasting && beside().filter((one) => sameRecord(lasting, lastingOf(tell(one)))).length === 1 ? lasting : null };
        },
        // whether an element is in the entry (or the row) that was, or which of some are
        isEntry(el, was) { return watch.inEntry([el], was).length > 0; },
        inEntry(els, was) {
            const by = watch.formsByRow();
            const all = els.map((el) => ({ el, now: watch.entryOf(el, by, was.keys) })).filter(({ now }) => now && now.inner === was.inner);
            const exact = all.filter(({ now }) => sameRecord(now.is, was.is));
            const its = exact.length || !was.lasting ? exact : all.filter(({ now }) => sameRecord(lastingOf(now.is), was.lasting));
            const there = was.row ? its.filter(({ now }) => sameRecord(now.row, was.row)) : [];
            return (there.length ? there : its).map(({ el }) => el);
        },
        // The key fields that tell a row from those beside it, or none: what another row has too under their names is not its key, but maybe that of
        // the page's record.
        rowKeys(by, row, rows) {
            const form = (by.rows.get(row) || [])[0];
            const table = row.closest("[data-key-fields]");
            const keys = form ? keyNames(form) : table ? table.getAttribute("data-key-fields").split(" ") : [];
            const was = keys.length ? watch.rowRecord(by, row, keys) : null;
            return was && was[KNOWN] && !rows.some((one) => one !== row && sameRecord(was, watch.rowRecord(by, one, keys))) ? keys : [];
        },
        // The form of an entry of a section-iterate within a row of a list that an element is in, the innermost one, or null. The row's own form, which
        // has the cells of the row in it, is none: the row tells it, by the key fields of its list.
        entryForm(el, row) {
            const its = watch.forms().filter((one) => one.$el && one.$el.contains && one.$el !== row && row.contains(one.$el) && one.$el.contains(el) &&
                (inRow(nameOf(one)) || hiddenIn(one).length > 0) && !Array.from(one.$el.querySelectorAll(".td")).some((cell) => cell.closest(".tr") === row));
            return its.find((one) => !its.some((other) => other !== one && one.$el.contains(other.$el))) || null;
        },
        // The page is about to be drawn in place: which record the row is of that has the focus, on itself or in a field, a button or a link of
        // it, and which rows are of what while a drop-down or a calendar is open. The function it gives is called once that is done. The focus
        // goes with its record, in a field with the cursor, as what is typed on, Enter or e would be for the record that is at its number by
        // then; a field or a button whose record is gone loses it. What is open in a row that is of another record is closed.
        focusStays() {
            const doc = root.document;
            const el = doc && doc.activeElement;
            const isOpen = !!doc && !!doc.querySelector(".q-menu, .q-dialog");
            const form = el && el.closest ? watch.forms().find((one) => (inRow(nameOf(one)) || (hiddenIn(one).length > 0 && !el.closest(".tbody .tr"))) && one.$el && one.$el.contains && one.$el.contains(el)) : null;
            const box = el && el.closest ? el.closest(".tbody .tr") || (form ? form.$el : null) : null;
            if (!box && !isOpen) return null;
            const same = sameRecord;
            let by = watch.formsByRow();
            const inIt = (row) => by.rows.get(row) || [];
            // the rows of the forms that have something open, maybe
            const rows = !isOpen ? [] : watch.forms().filter((one) => one.$options.name === "mForm" && one.$el && one.$el.querySelectorAll && (inRow(nameOf(one)) || one.fields._isMulti === "true")).map((one) => {
                const boxes = one.fields._isMulti === "true" ? Array.from(one.$el.querySelectorAll(".tbody .tr")) : [one.$el];
                return { form: one, boxes: boxes.map((part) => ({ part, is: watch.rowRecord(by, part, []) })) };
            });
            const goes = box ? watch.focusGoes(by, el, box, form || inIt(box)[0], same) : null;
            const its = box && box.matches(".tbody .tr") ? watch.entryInRow(el, box) : null;
            return () => {
                by = watch.formsByRow();
                rows.forEach((one) => {
                    if (!one.form.$.isUnmounted && one.boxes.some(({ part, is }) => is && part.isConnected && !same(is, watch.rowRecord(by, part, [])))) watch.closeIn(one.form);
                });
                if (goes) goes(by);
                if (its) its();
            };
        },
        // The focus is on el in an entry of a section-iterate within a row of a list (box): once the row has it, the function it gives puts it in the
        // entry of the same record there, or takes it away, as the row is the same whichever entries it has.
        entryInRow(el, box) {
            const doc = root.document;
            const formAt = (at) => { const row = at.closest(".tbody .tr"); return row && watch.entryForm(at, row); };
            const tell = (form) => (form ? watch.tells(watch.sends([form], []), []) : null);
            const form = formAt(el);
            const was = tell(form);
            if (!was) return null;
            const isIt = (one) => { const is = tell(formAt(one)); return sameRecord(was, is) || sameRecord(lastingOf(was), lastingOf(is)); };
            const label = (one) => (one.getAttribute("name") || "") + " " + one.textContent.trim();
            const mine = label(el);
            return () => {
                const now = doc.activeElement;
                const row = now && now.closest ? now.closest(".tbody .tr") : null;
                if (!row || isIt(now)) return;
                // on the row alone: none of the rows was told to be the one it was
                const there = Array.from((row === now ? row.parentElement : row).querySelectorAll("button, input, textarea, select, a[href]")).filter((one) => label(one) === mine && isIt(one));
                if (there.length === 1) there[0].focus({ preventScroll: true });
                else if (row !== now && !now.matches("a[href]")) now.blur();
            };
        },
        // the focus is on el in a row (box, with a form in it): the function it gives puts it where the record of the row is by then
        focusGoes(by, el, box, form, same) {
            const doc = root.document;
            const CONTROLS = 'input:not([type="hidden"]), textarea, select, button, a[href], [role=button], [contenteditable=true]';
            const table = box.closest("[data-key-fields]");
            let keys = form ? keyNames(form) : table ? table.getAttribute("data-key-fields").split(" ") : [];
            let was = watch.rowRecord(by, box, keys);
            if (!was) return null;
            // the rows beside it, itself too: those of its list, or the forms with the same name but for the number
            const body = box.matches(".tbody .tr") ? box.parentElement : null;
            const of = body ? null : [rowless(nameOf(form)), boxOf(form)];
            const beside = () => (body ? Array.from(body.children).filter((one) => one.classList.contains("tr")) : watch.forms().filter((one) => rowless(nameOf(one)) === of[0] && boxOf(one) === of[1]).map((one) => one.$el));
            // what another row has too under the names of the key fields is not its key, but maybe that of the page's record
            const near = beside();
            if (was[KNOWN] && near.some((one) => one !== box && same(was, watch.rowRecord(by, one, keys)))) {
                keys = [];
                was = watch.rowRecord(by, box, keys);
            }
            const isField = el !== box && !el.matches("button, a[href], [role=button]");
            const bare = (one) => (one.getAttribute("name") || "").replace(/_\d+$/, "");
            const at = Array.from(box.querySelectorAll(CONTROLS)).indexOf(el);
            const caret = {};
            if (isField) try { Object.assign(caret, { from: el.selectionStart, to: el.selectionEnd }); } catch (_) { /* a control without a caret */ }
            // where the key is not known by its IDs alone, as another value of the record may have been saved; but not where rows have the same
            // IDs (and other dates, say), as those do not tell which one it is
            const sameId = (is) => same(lastingOf(was), lastingOf(is));
            const byId = !was[KNOWN] && near.filter((one) => sameId(watch.rowRecord(by, one, keys))).length === 1;
            // nor by all its links, as one of them may go to another value of it by then, where the first one tells the rows from each other
            const { [LINKS]: links, ...rest } = was;
            const sameLink = (is) => { const { [LINKS]: its, ...other } = is || {}; return same(rest, other); };
            const byLink = !!links && near.filter((one) => sameLink(watch.rowRecord(by, one, keys))).length === 1;
            return (then) => {
                const now = doc.activeElement;
                const stays = box.isConnected && same(was, watch.rowRecord(then, box, keys));
                if ((stays && (now === el || !el.isConnected)) || (now !== el && now && now !== doc.body)) return;
                const all = stays ? [] : beside().filter((one) => one.isConnected).map((part) => ({ part, is: watch.rowRecord(then, part, keys) }));
                const exact = all.filter(({ is }) => same(was, is));
                const likely = exact.length || !byLink ? exact : all.filter(({ is }) => sameLink(is));
                const there = likely.length || !byId ? likely : all.filter(({ is }) => sameId(is));
                const to = stays ? box : there.length === 1 ? there[0].part : null;
                if (to === box && now === el) return;
                const controls = to ? Array.from(to.querySelectorAll(CONTROLS)) : [];
                const named = isField && bare(el) ? controls.filter((one) => bare(one) === bare(el)) : [];
                // the element itself, when it was only moved with its row
                const target = !to ? null : stays ? el : el === box ? to : named.length === 1 ? named[0] : controls[at];
                if (!target || (isField && target.tagName !== el.tagName)) {
                    // a link that only goes somewhere keeps it
                    const acts = el !== box && !isField && !el.matches("a[href]");
                    if (isField || acts) el.blur();
                    // the row that is there now, where the keyboard goes to the rows of the list, and not its button
                    if (acts && body && box.isConnected && box.hasAttribute("tabindex")) box.focus({ preventScroll: true });
                    return;
                }
                if (moqui.listKeys && moqui.listKeys.rowOf(to)) moqui.listKeys.rove(to);
                target.focus({ preventScroll: true });
                // what was typed is put in its row's form (carry), which moves the cursor
                if (typeof caret.from === "number") setTimeout(() => { if (doc.activeElement === target) try { target.setSelectionRange(caret.from, caret.to); } catch (_) { /* as above */ } }, 0);
            };
        },
        // the drop-downs and calendars open in a form
        closeIn(form) {
            const look = (node) => {
                if (!node) return;
                if (node.component) {
                    const { proxy, type, subTree } = node.component;
                    if (type.name === "QSelect" && proxy.hidePopup) proxy.hidePopup();
                    else if ((type.name === "QMenu" || type.name === "QPopupProxy") && proxy.hide) proxy.hide();
                    look(subTree);
                } else if (Array.isArray(node.children)) node.children.forEach(look);
            };
            look(form.$.subTree);
        },
        // the open menus of rows in what vm shows, but for the drop-downs and calendars of fields
        rowMenus(vm) {
            const menus = [];
            const look = (node) => {
                if (!node) return;
                if (node.component) {
                    const { proxy, type, subTree } = node.component;
                    if (type.name === "QSelect" || type.name === "QPopupProxy") return;
                    if (type.name === "QMenu" && proxy.contentEl && watch.rowOf(proxy)) menus.push(proxy);
                    look(subTree);
                } else if (Array.isArray(node.children)) node.children.forEach(look);
            };
            if (root.document.querySelector(".q-menu")) look(vm.$.subTree);
            return menus;
        },
        // the row of a list that a component is in; a menu has no more than its place there
        rowOf(vm) { const el = vm.$el && (vm.$el.closest ? vm.$el : vm.$el.parentElement); return el ? el.closest(".tbody .tr") : null; },
        // the open menu that a form is in (a link that posts, of a row or the page), or null
        menuOf(form) {
            for (let at = form.$parent; at; at = at.$parent) {
                const name = at.$options && at.$options.name;
                if (name === "QMenu") return at;
                if (name === "mContainerDialog" || name === "mDynamicDialog" || name === "mDynamicContainer") return null;
            }
            return null;
        },
        // The page is about to be drawn in place: what is open over it and is of a row. The function it gives is called once that is done. A row's
        // dialog or menu is known by the number of the row, which another record may have by then: it is closed, and what was typed in it is
        // offered to be copied, as it would be saved there. So is a menu whose links would post another version. The versions that a link's form
        // has as inputs in a dialog stay, as those of a form do (unseen). What a dialog is known by are the key fields of its list, where they tell
        // the rows from each other before and after (keysTell, rowTells), else all that it has.
        staysOpen(vm, drawn, typed) {
            const shown = () => { const at = moqui.inPlace && moqui.inPlace.of(vm); return at ? at.text() : ""; };
            const all = watch.forms().filter((form) => drawn(form) && form.$options.name === "mForm");
            const inIt = (one, of) => () => watch.forms().filter((form) => of(form) === one);
            // what tells the record of one; where its forms send nothing that does, or it has none, where they are sent and what tells its row
            const isOf = (one, sent, keys) => {
                const told = watch.tells(sent, keys);
                if (told) return told;
                const row = one.$el && one.$el.closest && one.$el.closest(".tbody .tr");
                const all = Object.assign(Object.fromEntries(sent.map(({ of, name, value }) => [of + name, value])), row ? watch.rowRecord(watch.formsByRow(), row, keys) : null);
                // of an entry of a section-iterate, in no list, that sends nothing: by what it says
                const card = !row && !Object.keys(all).length && one.$refs.dialog && one.$refs.dialog.$refs.dialogCard;
                return card ? { said: watch.timeless(card.$el.textContent) } : all;
            };
            const open = watch.openDialogs("mContainerDialog").filter((dialog) => dialog !== vm && drawn(dialog)).map((dialog) => {
                const forms = inIt(dialog, watch.pageDialog);
                const versions = forms().reduce((list, form) => list.concat(hiddenIn(form).filter((el) => isVersion(el.name)).map((el) => ({ form, el, value: el.value }))), []);
                const keys = inRow(dialog.id) && !inBoth(dialog.id) ? keyNames(dialog) : [];
                const told = () => (watch.tells(watch.sends(forms(), keys), keys) ? watch.keysTell(shown(), forms().map(nameOf), keys) : watch.rowTells(dialog, keys));
                return { one: dialog, forms, keys, told, is: inRow(dialog.id) ? (by) => isOf(dialog, watch.sends(forms(), keys), by) : () => ({}), versions, there: () => dialog.isShown };
            });
            const menus = new Set(all.map(watch.menuOf).filter((menu) => menu));
            // a menu of a row in which nothing posts, by where its links go and what the row is of
            watch.rowMenus(vm).filter((menu) => !menus.has(menu)).forEach((menu) => {
                const links = () => watch.linksTo(Array.from(menu.contentEl.querySelectorAll("a[href]")));
                open.push({ one: menu, forms: () => [], is: () => Object.assign({ menu: links() }, watch.rowRecord(watch.formsByRow(), watch.rowOf(menu), [])), versions: [], there: () => !!menu.contentEl && !!watch.rowOf(menu) });
            });
            menus.forEach((menu) => {
                const forms = inIt(menu, watch.menuOf);
                open.push({ one: menu, forms, is: () => watch.tells(watch.sends(forms(), [], true), []) || {}, versions: [], there: () => forms().length > 0 });
            });
            // one that loads a screen of its own: that stays, but its address, which it loads again, and its title are of the row there now
            watch.openDialogs("mDynamicDialog").filter((dialog) => dialog !== vm && drawn(dialog) && isRowDialog(dialog)).forEach((dialog) => {
                const keys = inBoth(dialog.id) ? [] : keyNames(dialog);
                const [forms, is] = [() => watch.forms().filter((form) => watch.within(form, dialog)), (by) => {
                    const [path, search] = String(dialog.url || "").split("?");
                    const sent = Array.from(new URLSearchParams(search || "")).filter(([name]) => keys.includes(name) || !VERSION.test(name)).map(([name, value]) => ({ of: "", name, value }));
                    return watch.tells(sent.concat({ of: "", name: "path", value: path }), by);
                }];
                open.push({ one: dialog, forms, keys, told: () => watch.keysTell(shown(), [dialog.id], keys), is, versions: [], there: () => dialog.isShown });
            });
            open.forEach((item) => {
                const { is, keys = [], told } = item;
                [item.was, item.whole] = [is(keys), is([])];
                item.tells = !item.was[KNOWN] || told();
            });
            return () => open.forEach(({ one, forms, is, keys = [], told, was: byKeys, whole, tells, versions, there }) => {
                if (one.$.isUnmounted || !there()) return;
                const tell = tells && (!byKeys[KNOWN] || told());
                const [was, now] = tell ? [byKeys, is(keys)] : [whole, is([])];
                const shared = Object.keys(was).filter((name) => own(now, name));
                if (!Object.keys(was).length || (shared.length && was[KNOWN] === now[KNOWN] && shared.every((name) => was[name] === now[name]))) {
                    versions.forEach(({ form, el, value }) => {
                        if (!el.isConnected || el.value === value) return;
                        if (form.watchTakes_) { delete el.watchUnseen_; return; }
                        el.watchUnseen_ = el.value;
                        el.value = value;
                    });
                    versions.forEach(({ form }) => { form.watchTakes_ = false; });
                    return;
                }
                const its = forms();
                const texts = typed.filter((item) => its.includes(item.form) && keepable(item)).map((item) => ({ form: null, label: item.label, mineText: item.mineText }));
                watch.kept = watch.kept.filter((item) => !its.includes(item.form));
                watch.state.conflicts = watch.state.conflicts.filter((item) => !its.includes(item.form.vm));
                its.forEach((form) => {
                    Object.keys(form.fields).forEach((name) => { if (own(form.fieldsOriginal, name)) form.fields[name] = copy(form.fieldsOriginal[name]); else delete form.fields[name]; });
                });
                // a menu that it is in goes with it
                if (one.$options.name === "QMenu") for (let at = watch.menuOf(one); at; at = watch.menuOf(at)) at.hide();
                one.hide();
                if (texts.length) { watch.keep(texts); watch.settleSoon(); }
            });
        },
        // m-form: it has its answer (moqui.formAnswered)
        sent({ form, ok, json }) {
            const some = (value) => (Array.isArray(value) ? value.length > 0 : !!value);
            const forms = watch.besides(form);
            if (!forms.length || !json) return;
            if (ok) { if (json.screenUrl) forms.forEach((one) => { one.watchTakes_ = true; }); return; }
            // only what was typed was wrong: it is sent with the same version again
            if (!some(json.errors) && !(Array.isArray(json.validationErrors) ? json.validationErrors : []).some((one) => one && VERSION.test(one.field || ""))) return;
            const inputs = forms.reduce((all, one) => all.concat(hiddenIn(one)), []).filter((el) => own(el, "watchUnseen_"));
            inputs.forEach((el) => { el.value = el.watchUnseen_; delete el.watchUnseen_; });
            const behind = forms.filter((one) => one.watchUnseen_);
            if (!behind.length && !inputs.length) { forms.forEach((one) => { one.watchTakes_ = true; }); return; }
            behind.forEach((one) => {
                Object.keys(one.watchUnseen_).forEach((name) => { one.fields[name] = copy(one.watchUnseen_[name]); one.fieldsOriginal[name] = copy(one.watchUnseen_[name]); });
                one.watchUnseen_ = null;
            });
            // whatever it was refused for, the next one is sent for what the page shows now
            moqui.notifyMessages([{ type: "warning", message: moqui.t("This page was changed after you opened the dialog. Look at it before you send again.") }]);
        },
        // m-form: its first values are others now, in a server-static screen that took the changes without being made again.
        merge(form, now) {
            if (watch.now() > (watch.mergeUntil || 0) || (watch.spared && watch.spared.has(form))) return;
            // no choice of the user's, which would clear the fields that depend on it (a drop-down's depends-on)
            const { fields } = form;
            watch.taken.add(fields);
            root.Vue.nextTick(() => watch.taken.delete(fields));
            const typed = new Set(watch.typedNames(form));
            const unseen = watch.unseen(form, now || {});
            // A field that is not there now would still be posted: a row that left a list saved again as it was, over what it is by now. All
            // of such a row goes, also what its controls set. What was typed in it waits (kept), to be copied.
            const row = (name) => (/_\d+$/.exec(name) || [""])[0];
            const rows = new Set(Object.keys(now || {}).map(row));
            const multi = form.fields._isMulti === "true";
            const waits = (name) => watch.kept.some((item) => item.form === form && item.field === name);
            Object.keys(Object.assign({}, form.fields, form.fieldsOriginal)).forEach((name) => {
                if (own(now || {}, name)) return;
                const gone = multi && row(name) && !rows.has(row(name));
                if (!gone && !own(form.fieldsOriginal, name)) return;
                if (gone || !typed.has(name) || waits(name)) { delete form.fields[name]; typed.delete(name); }
                delete form.fieldsOriginal[name];
            });
            const isEmpty = (value) => value === null || value === undefined || value === "";
            const emptied = Object.keys(now || {}).filter((name) => isEmpty(now[name]) && !isEmpty(form.fields[name]) && !typed.has(name) && !unseen.includes(name));
            if (emptied.length) root.Vue.nextTick(() => watch.quiet(form, emptied));
            Object.keys(now || {}).forEach((name) => {
                if (unseen.includes(name)) return;
                if (!typed.has(name)) form.fields[name] = copy(now[name]);
                form.fieldsOriginal[name] = copy(now[name]);
            });
            // One whose text waits to be put back shows what is stored until carry has looked at both. It is drawn more than once with the same
            // data, and what carry put back stays then.
            typed.forEach((name) => {
                if (own(now || {}, name) && waits(name)) form.fields[name] = copy(now[name]);
            });
            form.watchSaved_ = null;
            watch.carry(form, true);
            if (moqui.together) moqui.together.anew(form);
        },
        // Fields that the page has emptied show no error before the user has been in them, as on a page loaded anew: Quasar checks a field
        // whose value changes, once it is drawn.
        quiet(form, names) {
            const { qForm } = form.$refs;
            const controls = names.map((name) => watch.control(form, name)).filter((one) => one);
            if (!controls.length || !qForm || !qForm.getValidationComponents) return;
            qForm.getValidationComponents().forEach((field) => { if (field.$el && field.resetValidation && controls.some((one) => field.$el.contains(one))) field.resetValidation(); });
        },
        // the fields of the forms that are taking what is stored just now
        taken: new Set(),
        // a server-static screen is about to take other data in place
        merging(vm) {
            setTimeout(() => { watch.spared = null; }, SECOND);
            watch.mergeUntil = watch.now() + SECOND;
            setTimeout(() => { if (moqui.together) moqui.together.stays(vm.watchPart_); }, 0);
        },
        // What vm shows is drawn (draw) with another answer of its screen, in which its forms stay (moqui.inPlace): what was typed since
        // the page came goes on in them, in a row's form by the row's record, and what cannot be told apart is shown to be copied. Also
        // with Entity Watch turned off.
        redraws(vm, draw) {
            const here = moqui.stillHere();
            // those of the levels below are not drawn with it
            const below = (vm.$root.activeSubscreens || []).filter((level) => level.pathIndex > vm.pathIndex);
            const drawn = (form) => watch.within(form, vm) && !below.some((level) => watch.within(form, level));
            const typed = watch.forms().filter(drawn).reduce((all, form) => all.concat(watch.typedIn(form)), []);
            const lost = typed.filter((item) => !keepable(item));
            lost.forEach((item) => { item.form.fields[item.field] = copy(item.form.fieldsOriginal[item.field]); });
            if (typed.length) watch.keep(typed.map((item) => (keepable(item) ? Object.assign(item, { here }) : { form: null, label: item.label, mineText: item.mineText })));
            const [stay, focused] = [watch.staysOpen(vm, drawn, typed), watch.focusStays()];
            draw();
            watch.merging(vm);
            vm.$nextTick(() => { stay(); if (focused) focused(); });
            // a row that has another number now has another form
            if (typed.length) vm.$nextTick(() => watch.forms().forEach((form) => { if (watch.kept.length && drawn(form)) watch.carry(form); }));
        },
        // The fields both changed show the others' values now: ask.
        ask() {
            watch.state.conflicts.forEach((item) => { if (!item.theirsText) item.theirsText = watch.textOf(item.form.vm, item.name); });
            watch.asking = true;
            watch.state.conflictShow = true;
        },
        // the form, or the one made in its place
        formNow: (form) => (watch.forms().includes(form) ? form : watch.forms().find((one) => sameForm(one, form)) || null),
        choose(all) { watch.state.conflicts.forEach((item) => { item.choice = all; }); },
        // Each field gets what was chosen for it; one nothing was chosen for keeps what the user typed.
        resolve() {
            watch.asking = false;
            watch.state.conflicts.forEach((item) => {
                // the form may have been made again since
                const { vm } = item.form;
                const form = watch.formNow(vm) || vm;
                const { fields } = form;
                if (item.choice === "theirs" && moqui.together) moqui.together.chose(form, item.name);
                if (item.choice === "edit") fields[item.name] = item.edited;
                else if (item.choice !== "theirs") fields[item.name] = item.mine.value;
                if (item.choice !== "theirs" && moqui.together) moqui.together.keeps(form, item.name);
                watch.touch(form);
            });
            watch.state.conflicts = [];
            watch.state.lost = [];
            watch.state.once = [];
            watch.state.conflictShow = false;
        },
        // What was typed and has no field any more is shown, to be copied, with what is shown so already. A form that was not made again has
        // it still. isDue: of those alone, else of all that wait.
        settle(isDue) {
            const due = watch.kept.filter((item) => !isDue || isDue(item));
            watch.kept = watch.kept.filter((item) => !due.includes(item));
            const lost = due.filter((item) => !(watch.forms().includes(item.form) && same(item.form.fields[item.field], item.mine)));
            if (!lost.length) return;
            watch.state.lost = watch.state.lost.concat(lost.map((item) => ({ label: item.label, text: item.mineText })));
            watch.ask();
        },
        // Each waits for its form for a time of its own, which what is kept after it does not make longer. A page that is slow to come has
        // its forms later.
        settleLater(ms) {
            clearTimeout(watch.lostTimer);
            if (!watch.kept.length) return;
            const next = Math.min(...watch.kept.map((item) => item.until || 0)) - watch.now();
            watch.lostTimer = setTimeout(() => {
                if (watch.loads && watch.loads.still()) { watch.keptUntil = watch.now() + KEPT_FOR + SECOND; watch.settleLater(KEPT_FOR); return; }
                watch.settle((item) => !(item.until > watch.now()));
                watch.settleLater();
            }, Math.max(ms || 0, next, 0));
        },
        // one with no form to come is shown once the others with it are there
        settleSoon() {
            clearTimeout(watch.soonTimer);
            watch.soonTimer = setTimeout(() => watch.settle(isPlaceless), watch.ASK);
        },

        // What was shown only once and went from the page with changes the user did not ask for (moqui.inPlace, put), to be copied.
        offer(texts) {
            if (!texts.length) return;
            watch.state.once.push(...texts);
            watch.ask();
        },

        // The rows in view, each by what it says, with what scrolls it and how far down it is: the first of them that is there again alone is held
        // where the user looks at it, as rows may have come above it or left.
        rowsInView() {
            const seen = Array.from(root.document.querySelectorAll(".tbody .tr"), (el) => ({ el, box: el.getBoundingClientRect() })).filter(({ box }) => box.height > 0 && box.top >= 0 && box.top < root.innerHeight).slice(0, 40);
            const scrollers = new Map();
            const scrollerOf = (el) => {
                if (!el || el === root.document.body || el === root.document.documentElement) return root.document.scrollingElement;
                if (!scrollers.has(el)) scrollers.set(el, el.scrollHeight > el.clientHeight && /auto|scroll/.test(root.getComputedStyle(el).overflowY) ? el : scrollerOf(el.parentElement));
                return scrollers.get(el);
            };
            return seen.map(({ el, box }) => ({ text: el.textContent, top: box.top, scroller: scrollerOf(el.parentElement) })).filter(({ text, scroller }) => text.trim() && scroller && scroller.scrollTop > 0);
        },
        holdRow(rows) {
            if (!rows.length) return;
            const now = new Map();
            root.document.querySelectorAll(".tbody .tr").forEach((el) => now.set(el.textContent, now.has(el.textContent) ? null : el));
            const held = rows.find((row) => now.get(row.text) && row.scroller.contains(now.get(row.text)));
            if (held) held.scroller.scrollTop += now.get(held.text).getBoundingClientRect().top - held.top;
        },
        // Where the page is scrolled to and where the cursor is, put back once the changes are drawn.
        // Where the user is in the page. asked: they pressed what told them of the changes, and are where they came from to do that.
        place(asked) {
            const doc = root.document;
            const back = asked && doc.activeElement && doc.activeElement.closest && doc.activeElement.closest(TELLS) ? watch.cameFrom || {} : null;
            // a field in a row is found by the record of its row (goBack)
            const isBack = !!back && !!back.el && !back.row && back.el.isConnected && isField(back.el) && !!watch.formOf(back.el);
            const el = isBack ? back.el : doc.activeElement;
            const form = el && el.closest ? watch.formOf(el) : null;
            const editor = form && editorField(el);
            const at = { x: root.scrollX, y: root.scrollY, rows: watch.rowsInView(), form: form ? nameOf(form) : "", row: form ? watch.listKey(form) : null, box: form ? boxOf(form) : "", field: form ? (editor || el).getAttribute("name") || "" : "", dialog: !!form && !!el.closest(".q-dialog") };
            // the row or the entry the field is in, by its record: what has its number by then may be another
            if (at.field && !at.row) at.entry = watch.entryOf(el);
            try { at.from = el.selectionStart; at.to = el.selectionEnd; } catch (_) { /* a control without a caret */ }
            if (editor) at.caret = caretIn(el);
            // a button or a link has no field's name: found again as after a save, but for one of the notice and the chips, which go
            if (back && !isBack) at.back = back;
            else if (!at.field && moqui.focusBack && el && el.closest) moqui.focusBack.keep(el);
            return at;
        },
        // The focus was on a chip or the notice, which are gone: it goes back to the field or the row it was on before, by the row's record, else to
        // the list. Never to a button, which a second Enter would run.
        goBack({ el, row, is, list }, parts, tries) {
            const doc = root.document;
            const on = doc.activeElement;
            if (on && on !== doc.body && on.isConnected && !on.closest(TELLS)) return;
            const isIn = !!el && isField(el);
            const put = (to) => { to.focus({ preventScroll: true }); return doc.activeElement === to; };
            if (row) {
                const isIt = watch.recordsOf();
                const there = Array.from(doc.querySelectorAll(".tbody .tr")).filter((one) => isIt(one) === is);
                const [now] = there.length === 1 ? there : [];
                const bare = (one) => (one.getAttribute("name") || "").replace(/_\d+$/, "");
                const field = now && isIn && Array.from(now.querySelectorAll("[name]")).find((one) => bare(one) === bare(el) && one.type !== "hidden");
                if (field && put(field)) return;
                // the row, where the keyboard goes to the rows of the list, for a button or a link in it too
                if (now && now.hasAttribute("tabindex")) { if (moqui.listKeys) moqui.listKeys.rove(now); if (put(now)) return; }
            } else if (isIn && el.isConnected && put(el)) return;
            const inPart = parts.map((part) => watch.ownerOf(part).$el).filter((one) => one && one.querySelector);
            const shown = (one) => !!one && one.isConnected && one.getClientRects().length > 0;
            const to = [list, list && list.id ? doc.getElementById(list.id) : null].concat(inPart.concat(doc.body).map((one) => Array.from(one.querySelectorAll(".q-table__container, .m-list-views")).find(shown))).find(shown);
            // a page made anew has its lists a little later
            if (!to) { if (tries) setTimeout(() => watch.goBack({ el, row, is, list }, parts, tries - 1), 50); return; }
            if (!to.hasAttribute("tabindex")) to.setAttribute("tabindex", "-1");
            put(to);
        },
        putBack(at, parts) {
            const next = moqui.webrootVue && moqui.webrootVue.$nextTick ? (fn) => moqui.webrootVue.$nextTick(() => setTimeout(fn, 0)) : (fn) => setTimeout(fn, 0);
            // the form of a dialog that opens again is there a little later, and the dialog gives its first field the focus then
            const again = at.dialog;
            let held = 0;
            // the form of a row in such a list by its row, which may have another number now
            const isIt = (one) => (at.row ? inRow(nameOf(one)) && rowless(nameOf(one)) === rowless(at.form) && Object.keys(at.row).every((name) => String(one.fieldsOriginal[name]) === at.row[name])
                : nameOf(one) === at.form);
            const bare = (name) => String(name || "").replace(/_\d+$/, "");
            const inEntry = () => {
                const forms = watch.forms().filter((one) => rowless(nameOf(one)) === rowless(at.form) && boxOf(one) === at.box);
                const all = forms.reduce((list, one) => list.concat(Object.keys(one.fields).filter((name) => bare(name) === bare(at.field)).map((name) => watch.control(one, name))), []).filter(Boolean);
                const there = watch.inEntry(all, at.entry);
                return there.length === 1 ? there[0] : null;
            };
            const focus = (tries) => {
                const form = at.entry ? null : watch.forms().find((one) => isIt(one) && boxOf(one) === at.box);
                const named = at.entry ? inEntry() : form && watch.control(form, at.field);
                const el = named && at.caret ? named.parentElement.querySelector("[contenteditable=true]") : named;
                const now = root.document.activeElement;
                const later = () => { if (tries) setTimeout(() => focus(tries - 1), 50); };
                if (!el || !el.focus) { later(); return; }
                if (el === now) { if (again && ++held < 4) later(); return; }
                const free = !now || now === root.document.body || !now.isConnected || now.closest("[data-float-body]") || now.closest(TELLS) || (again && el.closest(".q-dialog") === now.closest(".q-dialog"));
                if (!free) return;
                el.focus({ preventScroll: true });
                if (at.caret) caretTo(el, at.caret);
                if (typeof at.from === "number") try { el.setSelectionRange(at.from, at.to); } catch (_) { /* as above */ }
                if (again) later();
            };
            next(() => {
                if (root.scrollX !== at.x || root.scrollY !== at.y) root.scrollTo(at.x, at.y);
                watch.holdRow(at.rows);
                if (at.field) focus(20);
                if (at.back) watch.goBack(at.back, parts, 20);
            });
        }
    };
    moqui.watch = watch;

    // ---- the components (registered by WebrootVue.qvt.js) ----

    const components = {};

    // What the notice says, in its window, or on a screen where nothing floats in a bar at the bottom.
    components["m-watch-notice"] = {
        name: "mWatchNotice",
        data() { return { s: watch.state }; },
        template:
            '<div v-if="s.notice" class="m-watch-notice" role="status">' +
                '<div v-text="who"></div>' +
                '<div v-if="s.notice.typed && !s.notice.blocked && !s.notice.reload" class="text-caption m-muted" v-text="t(\'What you typed stays. You are asked about a field you both changed.\')"></div>' +
                '<div v-if="s.notice.reload" class="text-caption m-muted" v-text="t(\'This page has to be loaded again to show it.\')"></div>' +
                '<div v-if="s.notice.blocked" class="m-watch-blocked"><div v-text="t(\'This would be lost. Finish or clear it first:\')"></div>' +
                    '<div v-for="(text, index) in s.notice.blocked" :key="index" class="m-watch-text ellipsis" v-text="text"></div></div>' +
                '<div class="row items-center q-gutter-x-sm m-watch-buttons">' +
                    '<q-btn v-if="!s.notice.blocked" dense unelevated no-caps color="primary" data-watch="apply" :label="s.notice.reload ? t(\'Reload\') : t(\'Apply\')" @click="apply()"></q-btn>' +
                    '<q-btn v-else dense flat no-caps color="negative" data-watch="anyway" :label="t(\'Apply anyway\')" @click="apply({ anyway: true })"></q-btn>' +
                    '<q-btn dense flat no-caps data-watch="later" :label="t(\'Later\')" @click="later"></q-btn></div>' +
            '</div>',
        computed: {
            who() {
                const { by, dialog } = this.s.notice;
                const { changer } = this.s;
                if (by === "user" && changer) return (dialog ? this.t("${name} changed what this dialog shows.") : this.t("${name} changed what this page shows.")).replace("${name}", () => changer);
                if (by === "you") return dialog ? this.t("You changed what this dialog shows in another tab.") : this.t("You changed what this page shows in another tab.");
                if (by === "user") return dialog ? this.t("Someone else changed what this dialog shows.") : this.t("Someone else changed what this page shows.");
                return dialog ? this.t("What this dialog shows has changed.") : this.t("What this page shows has changed.");
            }
        },
        methods: { t(text) { return moqui.t(text); }, apply(options) { watch.apply(options); }, later() { watch.later(); } }
    };

    // Who else has a record of the page open, in its window, or on a screen where nothing floats in a bar at the bottom.
    components["m-watch-people"] = {
        name: "mWatchPeople",
        data() { return { s: watch.state, busy: false }; },
        template:
            '<div class="m-watch-notice">' +
                '<div v-for="record in records" :key="record.entity + record.id" :data-record="record.id">' +
                    '<div role="status" v-text="headline(record)"></div>' +
                    '<div v-for="person in record.people" :key="person.key" class="row items-center no-wrap q-gutter-x-sm m-watch-person">' +
                        '<q-icon :name="person.agent ? \'sym_o_smart_toy\' : \'sym_o_person\'" size="sm" aria-hidden="true"></q-icon>' +
                        '<div class="col ellipsis"><span v-text="nameOf(person)"></span>' +
                            '<span v-if="person.name && person.username && person.username !== person.name" class="text-caption m-muted q-ml-xs" v-text="person.username"></span></div>' +
                        '<span v-if="doing(record, person)" class="text-caption m-muted ellipsis" v-text="doing(record, person)"></span>' +
                        '<q-btn v-if="mayChat && person.chat" dense flat round size="sm" icon="sym_o_chat" :disable="busy" data-watch="chat" :aria-label="chatLabel(person)" :title="chatLabel(person)" @click="chat(record, person)"></q-btn></div>' +
                    '<div v-if="record.more" class="text-caption m-muted" v-text="t(\'and ${n} more\').replace(\'${n}\', record.more)"></div>' +
                    '<q-btn v-if="mayChat && record.people.filter((person) => person.chat).length > 1" dense flat no-caps color="primary" icon="sym_o_forum" :disable="busy" data-watch="chat-all" :label="t(\'Chat with all\')" @click="chat(record, null)"></q-btn>' +
                    '<div v-if="told(record)" class="text-caption" role="status" data-watch="together-told" v-text="told(record)"></div>' +
                    '<q-btn v-if="roomOf(record).can && !roomOf(record).on" dense no-caps color="primary" icon="sym_o_edit_note" :flat="!roomOf(record).offers.length" :unelevated="roomOf(record).offers.length > 0" class="q-px-sm" data-watch="together"' +
                        ' :label="roomOf(record).offers.length ? t(\'Join\') : t(\'Edit together\')" @click="together(record, true)"></q-btn>' +
                    '<q-btn v-if="roomOf(record).on" dense flat no-caps icon="sym_o_edit_off" class="q-px-sm" data-watch="together-stop" :label="t(\'Stop editing together\')" @click="together(record, false)"></q-btn>' +
                '</div>' +
                '<div v-if="bar" class="row m-watch-buttons"><q-btn dense flat no-caps data-watch="people-close" :label="t(\'Close\')" @click="close"></q-btn></div>' +
            '</div>',
        props: { bar: Boolean },
        computed: {
            records() { return watch.shownRecords(); },
            mayChat() { return !!(moqui.chat && moqui.chat.canShowRoom && moqui.chat.canShowRoom()); }
        },
        methods: {
            t(text) { return moqui.t(text); },
            nameOf(person) { return watch.personName(person); },
            // how the record's forms on this page are edited together (WebrootTogether.js)
            roomOf(record) { return (moqui.together && moqui.together.state.rooms[record.entity + " " + record.id]) || { can: false, on: false, peers: [], offers: [], saving: "" }; },
            together(record, on) { const key = record.entity + " " + record.id; if (on) moqui.together.begin(key); else moqui.together.end(key); },
            doing(record, person) {
                if (person.agent && person.section) return this.t("in ${field}").replace("${field}", () => person.section);
                const peer = this.roomOf(record).on && this.roomOf(record).peers.find((one) => one.mark === person.mark);
                return peer ? (peer.label ? this.t("in ${field}").replace("${field}", () => peer.label) : this.t("editing with you")) : person.editing ? this.t("editing") : "";
            },
            told(record) {
                const room = this.roomOf(record);
                if (room.saving) return this.t("${name} is saving.").replace("${name}", () => moqui.together.nameOf(room.saving));
                if (room.on) return room.peers.length ? this.t("What you each type is seen by all, and the first to save saves all of it.") : this.t("Nobody else is editing it with you now.");
                if (!room.offers.length) return "";
                const names = Array.from(new Set(room.offers.map((mark) => moqui.together.nameOf(mark)))).join(", ");
                return this.t("Editing together: ${names}").replace("${names}", () => names);
            },
            headline(record) {
                const { people, agents } = watch.countOf(record);
                const text = people === 1 ? this.t("Someone else has \"${name}\" open") : people ? this.t("${n} others have \"${name}\" open")
                    : agents === 1 ? this.t("An agent works on \"${name}\"") : this.t("${n} agents work on \"${name}\"");
                return text.replace("${n}", String(people || agents)).replace("${name}", () => watch.titleOf(record));
            },
            chatLabel(person) { return this.t("Chat with ${name}").replace("${name}", () => this.nameOf(person)); },
            chat(record, person) {
                this.busy = true;
                // a refusal is shown by the request
                watch.chat(record, person).catch(() => {}).then(() => { this.busy = false; });
            },
            close() { watch.showPeople(false); }
        }
    };

    // The notice in its window, the chips, and the dialog that asks about fields both changed. In the shell's root.
    components["m-watch-layer"] = {
        name: "mWatchLayer",
        data() { return { s: watch.state }; },
        computed: {
            target() { return moqui.floats && moqui.floats.target ? moqui.floats.target(KIND, "") : null; },
            // in its window once that is there; a bar where nothing floats
            bar() { return !watch.floating(); },
            peopleTarget() { return moqui.floats && moqui.floats.target ? moqui.floats.target(PEOPLE, "") : null; },
            peopleShown() { return this.s.peopleOpen && watch.shownRecords().length > 0 && (!!this.peopleTarget || this.bar); },
            // of the record with the most people, or where there is none of the one with the most agents
            peopleChip() {
                const most = (of) => Math.max(0, ...watch.shownRecords().map((record) => watch.countOf(record)[of]));
                const people = most("people");
                const agents = most("agents");
                const text = people === 1 ? this.t("1 other here") : people ? this.t("${n} others here") : agents === 1 ? this.t("1 agent here") : agents ? this.t("${n} agents here") : "";
                return text.replace("${n}", String(people || agents));
            },
            dialog() { return watch.anyDialog(); },
            // the people chip opens the window where Edit together is, so the chips lie over a dialog with a form that may be
            together() { return !!moqui.together && Object.values(moqui.together.state.rooms).some((room) => room.can); },
            shown() { return !!this.s.notice && !this.s.postponed && (!!this.target || this.bar); },
            decided() { return this.s.conflicts.every((item) => item.choice); }
        },
        // the next dialog opens over the window
        watch: { dialog(isOpen) { if (!isOpen) this.s.peopleOver = false; } },
        template:
            '<div class="m-watch-layer">' +
                '<teleport :to="target || \'body\'" :disabled="!target"><m-watch-notice v-if="shown" :class="{ \'m-watch-bar\': !target, \'m-watch-bar--over\': s.overDialog }"></m-watch-notice></teleport>' +
                '<teleport :to="peopleTarget || \'body\'" :disabled="!peopleTarget"><m-watch-people v-if="peopleShown" :bar="!peopleTarget" :class="{ \'m-watch-bar\': !peopleTarget, \'m-watch-bar--over\': s.peopleOver && dialog }"></m-watch-people></teleport>' +
                // there from the start and empty, as a screen reader may not say a region that comes with its text
                '<div class="m-watch-chips" :class="{ \'m-watch-chips--over\': dialog && together }" role="status">' +
                    '<q-btn v-if="peopleChip && !s.peopleOpen" dense rounded unelevated no-caps color="secondary" icon="sym_o_group" class="q-px-sm" data-watch="people" :label="peopleChip" @click="people"></q-btn>' +
                    '<q-btn v-if="s.notice && s.postponed" dense rounded unelevated no-caps color="primary" icon="sym_o_sync" class="q-px-sm" data-watch="again" :label="t(\'Page changed\')" @click="again"></q-btn>' +
                    '<q-btn v-if="s.lists" dense rounded unelevated no-caps color="primary" icon="refresh" class="q-px-sm" data-watch="lists" :label="t(\'Something changed: refresh\')" @click="refresh"></q-btn></div>' +
                '<m-dialog v-model="s.conflictShow" id="m-watch-conflicts" :title="s.conflicts.length ? t(\'Changed while you typed\') : t(\'What you typed\')" width="720" @on-hide="closed">' +
                    '<div class="q-gutter-y-md">' +
                        '<div v-if="s.conflicts.length > 1" class="row q-gutter-x-sm"><q-btn dense flat no-caps color="primary" data-watch="all-mine" :label="t(\'All mine\')" @click="choose(\'mine\')"></q-btn>' +
                            '<q-btn dense flat no-caps color="primary" data-watch="all-theirs" :label="t(\'All theirs\')" @click="choose(\'theirs\')"></q-btn></div>' +
                        '<div v-for="item in s.conflicts" :key="item.name" role="radiogroup" :aria-label="item.label" class="m-watch-conflict" :data-conflict="item.name">' +
                            '<div class="text-weight-medium" v-text="item.label"></div>' +
                            '<div><q-radio dense v-model="item.choice" val="mine" :label="t(\'Mine\') + \': \' + (item.mineText || t(\'(empty)\'))"></q-radio></div>' +
                            '<div><q-radio dense v-model="item.choice" val="theirs" :label="t(\'Theirs\') + \': \' + (item.theirsText || t(\'(empty)\'))"></q-radio></div>' +
                            '<div v-if="item.text"><q-radio dense v-model="item.choice" val="edit" :label="t(\'Edit\')"></q-radio>' +
                                '<q-input v-if="item.choice === \'edit\'" v-model="item.edited" type="textarea" autogrow dense outlined :aria-label="item.label"></q-input></div></div>' +
                        '<div v-if="s.lost.length"><div v-text="t(\'The page has changed, and what you typed here is not in it any more. Copy what you need:\')"></div>' +
                            '<div v-for="(item, index) in s.lost" :key="index" class="m-watch-text"><span class="text-weight-medium">{{item.label}}:</span> {{item.text}}</div></div>' +
                        '<div v-if="s.once.length"><div v-text="t(\'This is shown only this once. The page has changed and shows it no more. Copy what you need:\')"></div>' +
                            '<div v-for="(text, index) in s.once" :key="index" class="m-watch-text" data-watch="once" v-text="text"></div></div>' +
                        '<div class="row justify-end"><q-btn unelevated no-caps color="primary" data-watch="resolve" :disable="!decided" :label="s.conflicts.length ? t(\'Use these\') : t(\'Close\')" @click="resolve"></q-btn></div>' +
                    '</div></m-dialog>' +
            '</div>',
        methods: {
            t(text) { return moqui.t(text); },
            again() { watch.again(); },
            people() { watch.showPeople(true); },
            refresh() { watch.apply({ lists: true }); },
            choose(all) { watch.choose(all); },
            resolve() { watch.resolve(); },
            // closed by the user; the end of a dialog that was answered may come when the next question waits
            closed() { if (watch.asking) watch.resolve(); }
        }
    };

    const registry = moqui.qvtComponents = moqui.qvtComponents || {};
    Object.keys(components).forEach((name) => { registry[name] = components[name]; });
    watch.components = components;
})(globalThis);
