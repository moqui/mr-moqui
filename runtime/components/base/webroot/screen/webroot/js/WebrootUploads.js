/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Uploads in the /qapps shell: files sent in parts, which go on while the person moves to other pages, after a lost
 * connection and after a reload (UploadServices, docs/data/Uploads.md).
 *
 *   - moqui.uploads, the store: add(options) takes files for a target, three are sent at once with one request at a time for each;
 *     pause, resume and cancel act on one (or on all, with no id), choose(files) goes on with uploads a reload interrupted,
 *     watch(fn) tells a page of each file that is there;
 *   - m-upload-tracker, in the shell's root outside #m-canvas: a card with a line for each file, its progress and its buttons.
 *
 * moqui.uploads.add({
 *     url,         the start transition of the screen, which says where the files go and calls UploadServices.start#Upload
 *     params,      what it is sent beside the file's own (uploadId, uploadGroupId, fileName, relativePath, totalSize, contentType, modifiedDate)
 *     files,       File objects, or {file, relativePath, params} for those of a folder, with params of one file's own
 *     target,      text that says where they go, for the name of each upload: params without conflictPolicy and versionNote if none
 *     onFile(item) each file that is there, with item.result ({driveId, path, name, outcome, versionName, more})
 * }) answers a promise of {isWhole, items} once none of them is under way: isWhole when every one is there. An item has id,
 * name, relativePath, size, received, state (waiting, sending, finishing, retrying, held, paused, needsFile, failed, done or
 * cancelled), message and result.
 *
 * The files of one add are a group (uploadGroupId). On a drive kept in git, where they are one commit, each that is whole is
 * held until the others are too, but for those that failed or were cancelled; the person may have those that are here saved
 * without one that is paused or was interrupted (saveGroups), and the server does so after a while.
 *
 * The same file for the same target has the same id, so choosing it again goes on where the server is. The server lists what
 * a user left unfinished (/qapps/uploadList); the browser keeps only that there is something, and how many were not begun.
 * What is whole after a reload is saved when the person says so (saveHeld), as it may be old by then. Loaded after MoquiLib.js and
 * before WebrootVue.qvt.js (qapps.xml), for a signed-in user. Its tests are test/client/WebrootUploads.spec.js.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);
    const L = (text, values) => moqui.t(text, values);

    const AT_ONCE = 3;
    // the first part; the next ones grow while they take under FAST_MS, up to the server's partBytes, and halve after a failure
    const FIRST_PART = 1024 * 1024;
    const FAST_MS = 2000;
    // requests are at least this far apart, below the server's rate limit for one address (web-protection)
    const APART_MS = 25;
    // a part with no progress for this long is sent again
    const STALL_MS = 60000;
    const DONE_MS = 8000;
    const UNDER_WAY = ["waiting", "sending", "finishing", "retrying"];
    const PENDING = UNDER_WAY.concat("held", "paused");
    const STOPPED = { stopped: true };

    // by item id: what is not shown (the file, the target, the request under way, turn: another number once it is stopped)
    const works = new Map();
    const watchers = new Set();
    let batches = [];
    let lastRequest = 0;
    let clearTimer = null;
    // groups found after a reload, not saved until the person acts on them
    const asks = new Set();
    // another number once the page forgot its uploads (a sign-out)
    let session = 0;

    // 53 bits of a text (cyrb53), for an id that only has to differ among one user's own files
    const hash = (text, seed) => {
        let a = 0xdeadbeef ^ seed, b = 0x41c6ce57 ^ seed;
        for (let i = 0; i < text.length; i++) {
            const code = text.charCodeAt(i);
            a = Math.imul(a ^ code, 2654435761);
            b = Math.imul(b ^ code, 1597334677);
        }
        a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909);
        b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909);
        return (4294967296 * (2097151 & b) + (a >>> 0)).toString(36);
    };
    const idOf = (parts) => { const text = JSON.stringify(parts); return "f-" + hash(text, 1) + "-" + hash(text, 2) + "-" + hash(text, 3); };
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    // refused by the server for what it is, not for now
    const isRefusal = (err) => err.status >= 400 && err.status < 500 && ![401, 408, 425, 429].includes(err.status);
    const sizeText = (bytes) => {
        let value = Number(bytes) || 0, unit = 0;
        while (value >= 1024 && unit < 4) { value /= 1024; unit++; }
        return value.toLocaleString(undefined, { maximumFractionDigits: unit > 1 && value < 100 ? 1 : 0 }) + " " + ["B", "KB", "MB", "GB", "TB"][unit];
    };
    // the server's word for it, else ours
    const messageOf = (err) => (err && err.message && !(err instanceof Error) ? String(err.message)
        : (err && err.json && (Array.isArray(err.json.errors) ? err.json.errors.join("\n") : err.json.errors)) || L("The upload failed"));

    const uploads = moqui.uploads = {
        state: reactive({ items: [], saving: [], notBegun: 0, collapsed: false, announce: "" }),
        account: "",
        base: "/qapps/",

        get(id) { return uploads.state.items.find((item) => item.id === id) || null; },
        // whether one is under way, which closing the tab would stop
        isBusy: () => uploads.state.saving.length > 0 || uploads.state.items.some((item) => UNDER_WAY.includes(item.state)),
        sizeText,

        add(options) {
            const params = Object.assign({}, options.params);
            const { conflictPolicy, versionNote, ...where } = params;
            const target = options.target || JSON.stringify([options.url, where]);
            const items = [];
            const given = Array.from(options.files || []);
            const groupId = given.length > 1 ? idOf([uploads.account, target, Date.now(), Math.random()]).replace("f-", "g-") : "";
            given.forEach((given) => {
                const file = given.file || given;
                const relativePath = given.relativePath || file.name;
                const id = idOf([uploads.account, target, relativePath, file.size, file.lastModified]);
                let item = uploads.get(id);
                if (item && items.includes(item)) return;
                if (item && PENDING.includes(item.state)) { items.push(item); return; }
                if (item) uploads.state.items.splice(uploads.state.items.indexOf(item), 1);
                uploads.state.items.push({ id, groupId, name: file.name, relativePath, size: file.size, received: 0, loaded: 0, state: "waiting", message: "", result: null });
                item = uploads.get(id);
                works.set(id, { item, file, turn: 0, failures: 0, partSize: FIRST_PART, url: options.url, params: Object.assign({}, params, given.params), onFile: options.onFile });
                items.push(item);
            });
            if (!items.length) return Promise.resolve({ isWhole: true, items });
            clearTimeout(clearTimer);
            uploads.keepFlag();
            uploads.state.announce = items.length === 1 ? L("Uploading {name}", { name: items[0].name }) : L("Uploading {count} files", { count: items.length });
            const answered = new Promise((resolve) => batches.push({ items, resolve }));
            uploads.pump();
            return answered;
        },

        // Call fn(item) for each file that is there from now on, whoever added it, also one that went on after a reload. Answers
        // the function that ends it.
        watch(fn) { watchers.add(fn); return () => watchers.delete(fn); },

        pause(id) {
            uploads.state.items.filter((item) => (id ? item.id === id : UNDER_WAY.includes(item.state))).forEach((item) => {
                if (!["waiting", "sending", "retrying"].includes(item.state)) return;
                uploads.halt(item);
                item.state = "paused";
            });
            uploads.settle();
            uploads.pump();
        },
        // go on with a paused one, or try a failed one again
        resume(id) {
            uploads.state.items.filter((item) => (id ? item.id === id : item.state === "paused")).forEach((item) => {
                const work = works.get(item.id);
                if (!work || !work.file || !["paused", "failed", "retrying"].includes(item.state)) return;
                if (item.state === "retrying") { if (work.wake) work.wake(); return; }
                work.failures = 0;
                item.message = "";
                item.state = "waiting";
            });
            uploads.pump();
        },
        cancel(id) {
            uploads.state.items.filter((item) => (id ? item.id === id : item.state !== "done")).forEach((item) => {
                // the server is putting it in its place; a start under way is dropped once it is answered, or it would leave one behind
                if (item.state === "finishing" || (item.state === "held" && uploads.state.saving.includes(item.groupId))) return;
                const work = works.get(item.id);
                uploads.halt(item);
                item.state = "cancelled";
                works.delete(item.id);
                Promise.resolve(work && work.starting).catch(() => { /* the row may be there */ })
                    .then(() => uploads.post("uploadCancel", { uploadId: item.id })).catch(() => { /* it expires */ });
            });
            uploads.state.items = uploads.state.items.filter((item) => item.state !== "cancelled");
            uploads.settle();
            uploads.pump();
        },
        // Save the files that are held: groups without what is paused or was interrupted, and what was whole before a reload
        saveHeld() {
            asks.clear();
            uploads.heldGroups().forEach((id) => { if (id) uploads.finishGroup(id); });
            uploads.state.items.filter((item) => item.state === "held" && !item.isChecked).forEach((item) => { item.state = "waiting"; });
            uploads.pump();
        },
        // the groups with a file that is held and none under way
        heldGroups() {
            const held = new Set(), busy = new Set();
            uploads.state.items.forEach((item) => {
                if (item.state === "held" && item.isChecked) held.add(item.groupId);
                else if (UNDER_WAY.includes(item.state)) busy.add(item.groupId);
            });
            return Array.from(held).filter((id) => !busy.has(id) && !uploads.state.saving.includes(id));
        },
        // take what is done or failed off the card
        clear(states) {
            uploads.state.items = uploads.state.items.filter((item) => !(states || ["done", "failed"]).includes(item.state));
            works.forEach((work, id) => { if (!uploads.get(id)) works.delete(id); });
        },
        // Files the person chose again for the uploads a reload interrupted: each goes on with the one of its name, size and time.
        // The number that matched.
        choose(files) {
            let found = 0;
            Array.from(files || []).forEach((file) => {
                const path = file.webkitRelativePath || "";
                const fits = uploads.state.items.filter((item) => item.state === "needsFile" && item.name === file.name.replace(/#/g, "_") && item.size === file.size
                    && (!item.modified || Math.abs(item.modified - file.lastModified) < 1000));
                const item = fits.find((one) => path && (path === one.relativePath || path.endsWith("/" + one.relativePath))) || fits[0];
                if (!item) return;
                found++;
                works.set(item.id, { item, file, turn: 0, failures: 0, partSize: FIRST_PART });
                item.state = "waiting";
                asks.delete(item.groupId);
            });
            uploads.pump();
            return found;
        },

        // ---- the work ----

        halt(item) {
            const work = works.get(item.id);
            item.loaded = 0;
            if (!work) return;
            work.turn++;
            const xhr = work.xhr;
            work.xhr = null;
            if (xhr) xhr.abort();
            if (work.wake) work.wake();
        },
        pump() {
            const active = uploads.state.items.filter((item) => ["sending", "finishing", "retrying"].includes(item.state)).length;
            uploads.state.items.filter((item) => item.state === "waiting").slice(0, Math.max(0, AT_ONCE - active)).forEach((item) => {
                item.state = "sending";
                uploads.run(item, works.get(item.id));
            });
        },
        async run(item, work) {
            const turn = ++work.turn;
            const check = () => { if (work.turn !== turn) throw STOPPED; };
            // a request until it is answered; one that cannot be answered now is sent again, later each time
            const steady = async (send) => {
                for (;;) {
                    try {
                        const out = await send();
                        check();
                        work.failures = 0;
                        if (item.state === "retrying") item.state = "sending";
                        item.message = "";
                        return out;
                    } catch (err) {
                        check();
                        if (err === STOPPED || !err || isRefusal(err)) throw err;
                        // a file that changed or went away since cannot be read, which a browser says as a lost connection
                        if (!err.status && item.size) {
                            const isThere = await work.file.slice(0, 1).arrayBuffer().then(() => true, () => false);
                            check();
                            if (!isThere) throw { message: L("The file changed or cannot be read any more. Choose it again") };
                        }
                        work.failures++;
                        // the server's own error, not a server that is away or busy, and it does not pass
                        if (err.status === 500 && work.failures > 5) throw err;
                        work.partSize = Math.max(work.minPart || 262144, Math.floor(work.partSize / 2));
                        item.loaded = 0;
                        item.state = "retrying";
                        item.message = err.status === 401 ? L("Sign in again to go on") : L("No connection. It goes on by itself");
                        await new Promise((resolve) => {
                            work.wake = resolve;
                            setTimeout(resolve, Math.min(30000, 1000 * Math.pow(2, Math.min(work.failures - 1, 5))));
                        });
                        work.wake = null;
                        check();
                    }
                }
            };
            const take = (answer) => {
                if (answer.partBytes) { work.mostPart = Number(answer.partBytes); work.minPart = Number(answer.minPartBytes) || 1; }
                item.received = Number(answer.receivedSize) || 0;
                item.loaded = 0;
                return answer;
            };
            const start = async () => {
                if (!work.url) {
                    const answer = take(await steady(() => uploads.post("uploadState", { uploadId: item.id })));
                    if (!answer.found) throw { message: L("What was sent of it is not there any more. Upload it again") };
                    return answer;
                }
                const answer = take(await steady(() => work.starting = uploads.post(work.url, Object.assign({}, work.params, { uploadId: item.id, uploadGroupId: item.groupId,
                    fileName: item.name, relativePath: item.relativePath, totalSize: item.size, contentType: work.file.type || "", modifiedDate: work.file.lastModified || "",
                    isContinued: work.isBegun ? "true" : "" }))));
                work.isBegun = true;
                uploads.keepFlag();
                return answer;
            };
            try {
                // why it was not put in its place before is not why it is not now
                let answer = Object.assign(await start(), { message: null });
                let restarts = 0;
                while (answer.status === "open" && item.received < item.size) {
                    const from = item.received;
                    const began = Date.now();
                    const part = await steady(() => uploads.sendPart(item, work, check, from, Math.min(item.size, from + Math.min(work.partSize, work.mostPart || FIRST_PART))));
                    if (part.found === false) {
                        // it expired, or was cancelled in another tab
                        if (!work.url || restarts++) throw { message: L("What was sent of it is not there any more. Upload it again") };
                        answer = await start();
                        continue;
                    }
                    answer = take(part);
                    if (Date.now() - began < FAST_MS) work.partSize = Math.min(work.mostPart || FIRST_PART, work.partSize * 2);
                }
                item.state = "finishing";
                while (answer.status !== "finished" && answer.status !== "waiting") {
                    if (answer.status === "refused") throw { message: answer.message };
                    // the last part's answer has what the finish said
                    if (answer.status === "open" && answer.message) throw { message: answer.message };
                    if (answer.status === "finishing") { await wait(2000); check(); }
                    answer = await steady(() => uploads.post("uploadFinish", { uploadId: item.id }));
                    if (answer.found === false) throw { message: L("What was sent of it is not there any more. Upload it again") };
                    item.state = "finishing";
                }
                item.received = item.size;
                if (answer.status === "waiting") { item.isChecked = true; item.state = "held"; }
                else uploads.isThere(item, answer.result);
            } catch (err) {
                if (err === STOPPED) return;
                uploads.isNot(item, messageOf(err));
            }
            uploads.settle();
            uploads.pump();
        },
        isThere(item, result) {
            item.result = result || null;
            item.message = "";
            item.state = "done";
            const work = works.get(item.id);
            [work && work.onFile].concat(Array.from(watchers)).filter((told) => told).forEach((told) => {
                try { told(item); } catch (err) { console.error("What a page does with an uploaded file failed", err); }
            });
        },
        isNot(item, message) {
            item.loaded = 0;
            item.state = "failed";
            item.message = message;
            uploads.state.announce = L("The upload of {name} failed", { name: item.name }) + ": " + message;
        },
        // Have the server put the files of a group that are held in their place, as one commit; asked again until it says how each
        // of them is
        async finishGroup(id) {
            if (uploads.state.saving.includes(id)) return;
            const now = session;
            const held = () => uploads.state.items.filter((item) => item.groupId === id && item.state === "held");
            uploads.state.saving.push(id);
            try {
                let answer = null;
                for (let failures = 0; !answer;) {
                    try {
                        const out = await uploads.post("uploadGroupFinish", { uploadGroupId: id });
                        failures = 0;
                        if (out.status === "finishing") await wait(2000);
                        else if (!out.isMore) answer = out;
                    } catch (err) {
                        if (isRefusal(err) || ++failures > 8) throw err;
                        await wait(Math.min(30000, 1000 * Math.pow(2, failures - 1)));
                    }
                    if (session !== now) return;
                }
                const rows = new Map((answer.itemList || []).map((row) => [row.uploadId, row]));
                held().forEach((item) => {
                    const row = rows.get(item.id);
                    if (row && row.status === "finished") uploads.isThere(item, row.result);
                    else uploads.isNot(item, (row && row.message) || answer.message || L("What was sent of it is not there any more. Upload it again"));
                });
            } catch (err) {
                if (session !== now) return;
                held().forEach((item) => uploads.isNot(item, messageOf(err)));
            } finally {
                if (session === now) {
                    uploads.state.saving = uploads.state.saving.filter((one) => one !== id);
                    uploads.settle();
                }
            }
        },
        // answers its turn, requests being APART_MS from each other
        paced() {
            const at = Math.max(Date.now(), lastRequest + APART_MS);
            lastRequest = at;
            return wait(at - Date.now());
        },
        async post(name, params) {
            await uploads.paced();
            const out = await moqui.request(name.includes("/") ? name : uploads.base + name, { method: "POST", params });
            return out.json || {};
        },
        async sendPart(item, work, check, from, to) {
            await uploads.paced();
            const form = new root.FormData();
            form.append("uploadId", item.id);
            form.append("offset", String(from));
            form.append("finish", "true");
            // read into memory, at most a part: a file that changed is then an error of its own, and an app's page can send it
            const bytes = await work.file.slice(from, to).arrayBuffer().catch(() => { throw { status: 0 }; });
            // paused or cancelled while it was read: there was no request to end
            check();
            form.append("uploadPart", new root.Blob([bytes]), "part");
            return new Promise((resolve, reject) => {
                const xhr = work.xhr = new root.XMLHttpRequest();
                let stall = null;
                const watch = () => { clearTimeout(stall); stall = setTimeout(() => xhr.abort(), STALL_MS); };
                const end = (settle, value) => { clearTimeout(stall); if (work.xhr === xhr) work.xhr = null; settle(value); };
                xhr.open("POST", uploads.base + "uploadPart");
                xhr.setRequestHeader("Accept", "application/json");
                if (moqui.sessionToken) xhr.setRequestHeader("X-CSRF-Token", moqui.sessionToken);
                Object.entries((moqui.tabHeaders && moqui.tabHeaders()) || {}).forEach(([name, value]) => xhr.setRequestHeader(name, value));
                xhr.upload.onprogress = (event) => { watch(); if (event.lengthComputable && work.xhr === xhr) item.loaded = Math.min(to - from, event.loaded); };
                // all of it is sent: what the server does then (the scan, a copy) takes the time it takes
                xhr.upload.onload = () => { clearTimeout(stall); if (work.xhr === xhr && to === item.size) item.state = "finishing"; };
                xhr.onload = () => {
                    const token = xhr.getResponseHeader("X-CSRF-Token");
                    if (token && moqui.onSessionToken) moqui.onSessionToken(token);
                    let json = {};
                    try { json = JSON.parse(xhr.responseText || "{}"); } catch (err) { json = {}; }
                    if (xhr.status >= 200 && xhr.status < 300) end(resolve, json);
                    else end(reject, { status: xhr.status, json });
                };
                xhr.onerror = xhr.onabort = () => end(reject, { status: 0 });
                watch();
                xhr.send(form);
            });
        },
        // the batches none of whose files is under way are answered, and a card with nothing but what is done goes
        settle() {
            const isPending = (item) => PENDING.includes(item.state);
            // a group none of whose files may still come
            const open = new Set(uploads.state.items.filter((item) => ["paused", "needsFile"].includes(item.state)).map((item) => item.groupId));
            uploads.heldGroups().filter((id) => !open.has(id) && !asks.has(id)).forEach((id) => uploads.finishGroup(id));
            const over = batches.filter((batch) => !batch.items.some(isPending));
            batches = batches.filter((batch) => !over.includes(batch));
            over.forEach((batch) => batch.resolve({ isWhole: batch.items.every((item) => item.state === "done"), items: batch.items }));
            uploads.keepFlag();
            const items = uploads.state.items;
            if (!items.length || items.some(isPending)) return;
            if (items.every((item) => item.state === "done")) uploads.state.announce = L("The uploads are done");
            clearTimeout(clearTimer);
            clearTimer = setTimeout(() => { if (!uploads.state.items.some(isPending)) uploads.clear(["done"]); }, DONE_MS);
        },

        // ---- after a reload ----

        flagKey: () => moqui.scopedKey("moqui.uploads." + uploads.account),
        // that something is unfinished, and how many files the server does not know of yet, which is all this browser keeps
        keepFlag() {
            if (!uploads.account) return;
            try {
                const left = uploads.state.items.filter((item) => item.state !== "done");
                const notBegun = left.filter((item) => { const work = works.get(item.id); return work && work.url && !work.isBegun && item.state !== "failed"; }).length;
                if (left.length || uploads.state.notBegun) root.localStorage.setItem(uploads.flagKey(), String(notBegun + uploads.state.notBegun));
                else root.localStorage.removeItem(uploads.flagKey());
            } catch (err) { /* no storage */ }
        },
        // Show what this user left unfinished, but for what another tab is sending
        async restore(always) {
            let kept = null;
            try { kept = root.localStorage.getItem(uploads.flagKey()); } catch (err) { /* no storage */ }
            if ((kept === null && !always) || !uploads.account) return;
            const others = await uploads.askOthers();
            // those of a tab that is still there are its own
            if (!others.size) uploads.state.notBegun = Number(kept) || 0;
            let list;
            try { list = (await uploads.post("uploadList", {})).uploadList || []; } catch (err) { return; }
            list.filter((row) => !uploads.get(row.uploadId) && !others.has(row.uploadId)).forEach((row) => {
                // one whose bytes are all there needs no file, and is saved when the person says so
                const isWhole = Number(row.receivedSize) === Number(row.totalSize);
                const isChecked = row.status === "waiting" && !!row.uploadGroupId;
                if (isWhole && row.uploadGroupId) asks.add(row.uploadGroupId);
                uploads.state.items.push({ id: row.uploadId, groupId: row.uploadGroupId || "", name: row.fileName, relativePath: row.relativePath, size: Number(row.totalSize), received: Number(row.receivedSize),
                    loaded: 0, modified: Number(row.modifiedDate) || 0, isChecked, state: isWhole ? "held" : "needsFile", message: "", result: null });
                if (isWhole) works.set(row.uploadId, { item: uploads.get(row.uploadId), file: new root.Blob([]), turn: 0, failures: 0, partSize: FIRST_PART });
            });
            if (!others.size) uploads.keepFlag();
            uploads.settle();
            uploads.pump();
        },
        // the uploads other tabs of this browser have, who answer within a moment
        async askOthers() {
            const found = new Set();
            if (!uploads.channel) return found;
            uploads.heard = (ids) => ids.forEach((id) => found.add(id));
            uploads.channel.postMessage({ account: uploads.account, asks: true });
            await wait(300);
            uploads.heard = null;
            return found;
        },
        // by the shell, once it knows its user
        bindAccount(userId) {
            const account = userId || "";
            if (uploads.account === account) return;
            if (uploads.account) uploads.stop();
            uploads.account = account;
            uploads.restore();
        },
        // at a sign-out: nothing more is sent, and the page forgets it all. What arrived waits on the server for its user
        stop() {
            uploads.state.items.forEach((item) => uploads.halt(item));
            works.clear();
            session++;
            uploads.state.items = [];
            uploads.state.saving = [];
            uploads.state.notBegun = 0;
            asks.clear();
            uploads.state.announce = "";
            const open = batches;
            batches = [];
            open.forEach((batch) => batch.resolve({ isWhole: false, items: batch.items }));
        }
    };

    if (root.BroadcastChannel) {
        uploads.channel = new root.BroadcastChannel(moqui.scopedKey("moqui.uploads"));
        uploads.channel.onmessage = ({ data }) => {
            if (!data || data.account !== uploads.account) return;
            if (data.asks) uploads.channel.postMessage({ account: uploads.account, ids: Array.from(works.keys()) });
            else if (uploads.heard && Array.isArray(data.ids)) uploads.heard(data.ids);
        };
    }
    // not where the templates are compiled, with no window
    if (root.addEventListener) {
        root.addEventListener("beforeunload", (event) => {
            if (!uploads.isBusy()) return;
            event.preventDefault();
            event.returnValue = "";
        });
        root.addEventListener("online", () => works.forEach((work) => { if (work.wake) work.wake(); }));
    }
    moqui.beforeLogoutHooks = moqui.beforeLogoutHooks || new Set();
    moqui.beforeLogoutHooks.add(() => uploads.stop());

    // ---- the component (registered by WebrootVue.qvt.js) ----

    const SHOWN = 60;
    const ORDER = { failed: 0, needsFile: 1, sending: 2, finishing: 2, retrying: 2, paused: 3, waiting: 4, held: 5, done: 6 };
    const components = {};
    components["m-upload-tracker"] = {
        name: "mUploadTracker",
        props: { userId: { type: String, default: "" } },
        data() { return { s: uploads.state, picked: null, note: "" }; },
        computed: {
            labels() {
                const out = { uploads: "Uploads", pause: "Pause", pauseAll: "Pause all", resume: "Continue", resumeAll: "Continue all", cancel: "Cancel", retry: "Try again",
                    remove: "Remove from the list", close: "Close", show: "Show the files", hide: "Hide the files", choose: "Choose the files again", saveHeld: "Save them" };
                Object.keys(out).forEach((key) => { out[key] = L(out[key]); });
                return out;
            },
            // those that need the person first, then what is under way; the rest is counted
            rows() { return this.s.items.slice().sort((a, b) => ORDER[a.state] - ORDER[b.state]).slice(0, SHOWN); },
            more() { return this.s.items.length - this.rows.length; },
            waitsForFile() { return this.s.items.filter((item) => item.state === "needsFile").length; },
            canPause() { return this.s.items.some((item) => ["waiting", "sending", "retrying"].includes(item.state)); },
            canResume() { return !this.canPause && this.s.items.some((item) => item.state === "paused"); },
            // held files that wait for the person, or for one that is paused or was interrupted
            held() {
                const groups = new Set(uploads.heldGroups());
                return this.s.items.filter((item) => item.state === "held" && (!item.isChecked || groups.has(item.groupId))).length;
            },
            isBusy() { return this.s.saving.length > 0 || this.s.items.some((item) => item.state !== "held" && PENDING.includes(item.state)); },
            // of the bytes of what is not given up
            share() {
                let sent = 0, size = 0;
                this.s.items.forEach((item) => {
                    if (["failed", "needsFile"].includes(item.state)) return;
                    // an empty file counts for something
                    size += item.size + 1;
                    sent += item.state === "done" ? item.size + 1 : item.received + item.loaded;
                });
                return size ? Math.min(1, sent / size) : 0;
            },
            title() {
                const items = this.s.items;
                const failed = items.filter((item) => item.state === "failed").length;
                const done = items.filter((item) => item.state === "done").length;
                if (this.s.saving.length && !this.canPause) return L("Saving the files together");
                if (this.isBusy) return L("Uploading {done} of {count}", { done: Math.min(items.length, done + 1), count: items.length }) + " · " + Math.floor(this.share * 100) + "%";
                if (failed) return failed === 1 ? L("1 upload failed") : L("{count} uploads failed", { count: failed });
                if (this.waitsForFile) return this.waitsForFile === 1 ? L("1 upload was interrupted") : L("{count} uploads were interrupted", { count: this.waitsForFile });
                if (this.held) return this.held === 1 ? L("1 upload is not saved yet") : L("{count} uploads are not saved yet", { count: this.held });
                if (this.s.notBegun) return L("Uploads were interrupted");
                return L("The uploads are done");
            }
        },
        watch: { userId: { immediate: true, handler(userId) { uploads.bindAccount(userId); } } },
        methods: {
            icon(item) { return { done: "sym_o_check_circle", failed: "sym_o_error", paused: "sym_o_pause_circle", needsFile: "sym_o_history", retrying: "sym_o_cloud_off" }[item.state] || "sym_o_upload"; },
            color(item) { return { done: "positive", failed: "negative", retrying: "warning" }[item.state] || "primary"; },
            shareOf(item) { return item.size ? Math.min(1, (item.received + item.loaded) / item.size) : 0; },
            line(item) {
                const progress = L("{sent} of {size}", { sent: sizeText(item.received + item.loaded), size: sizeText(item.size) });
                if (item.state === "done" && item.result && item.result.unpacked) return L("Unpacked") + ": " + item.result.unpacked.message;
                if (item.state === "done") return item.result && item.result.outcome === "renamed" ? L("Uploaded as {name}", { name: item.result.name })
                    : item.result && item.result.outcome === "skipped" ? L("Skipped, it is there already") : L("Uploaded");
                if (item.state === "failed" || item.state === "retrying") return item.message;
                if (item.state === "finishing") return L("Checking and saving");
                if (item.state === "held") return this.s.saving.includes(item.groupId) ? L("Saving with the others") : L("Sent, not saved yet");
                if (item.state === "waiting") return L("Waiting") + " · " + sizeText(item.size);
                if (item.state === "paused") return L("Paused") + " · " + progress;
                if (item.state === "needsFile") return L("Interrupted") + " · " + progress;
                return progress;
            },
            canPauseItem(item) { return ["waiting", "sending", "retrying"].includes(item.state); },
            labelOf(text, item) { return text + ": " + item.name; },
            pause(item) { uploads.pause(item && item.id); this.keepFocus(); },
            resume(item) { uploads.resume(item && item.id); this.keepFocus(); },
            cancel(item) { uploads.cancel(item.id); this.keepFocus(); },
            // a button that went with its line, or became another, leaves the focus in the card
            keepFocus() {
                this.$nextTick(() => {
                    const card = this.$refs.card;
                    if (!card || (root.document.activeElement && root.document.activeElement !== root.document.body)) return;
                    const button = card.querySelector("[data-uploads-toggle]");
                    if (button) button.focus();
                });
            },
            saveHeld() { uploads.saveHeld(); this.keepFocus(); },
            toggle() { this.s.collapsed = !this.s.collapsed; },
            // what failed is given up, so that it counts no more on the server
            close() {
                this.s.notBegun = 0;
                this.s.items.filter((item) => item.state === "failed").forEach((item) => uploads.cancel(item.id));
                uploads.clear();
                uploads.keepFlag();
            },
            discard() { this.s.items.filter((item) => item.state === "needsFile").forEach((item) => uploads.cancel(item.id)); },
            choose() { this.note = ""; this.$refs.picker.click(); },
            onPicked(event) {
                const files = Array.from(event.target.files || []);
                event.target.value = "";
                if (files.length && !uploads.choose(files)) this.note = L("None of these is a file that was interrupted");
            }
        },
        mounted() { if (root.innerWidth < 600) this.s.collapsed = true; },
        template:
            '<div class="m-uploads-root"><div class="m-visually-hidden" role="status" aria-live="polite">{{s.announce}}</div>' +
            '<section v-if="s.items.length || s.notBegun" ref="card" class="m-uploads" :aria-label="labels.uploads" data-uploads>' +
                '<div class="m-uploads-head row items-center no-wrap">' +
                    '<div class="col ellipsis" data-uploads-title>{{title}}</div>' +
                    '<q-btn v-if="canPause" flat round dense size="sm" icon="sym_o_pause" :aria-label="labels.pauseAll" data-uploads-pause @click="pause(null)"><q-tooltip>{{labels.pauseAll}}</q-tooltip></q-btn>' +
                    '<q-btn v-if="canResume" flat round dense size="sm" icon="sym_o_play_arrow" :aria-label="labels.resumeAll" data-uploads-resume @click="resume(null)"><q-tooltip>{{labels.resumeAll}}</q-tooltip></q-btn>' +
                    '<q-btn flat round dense size="sm" :icon="s.collapsed ? \'sym_o_expand_less\' : \'sym_o_expand_more\'" :aria-label="s.collapsed ? labels.show : labels.hide"' +
                        ' :aria-expanded="s.collapsed ? \'false\' : \'true\'" data-uploads-toggle @click="toggle"></q-btn>' +
                    '<q-btn v-if="!isBusy && !waitsForFile && !held" flat round dense size="sm" icon="sym_o_close" :aria-label="labels.close" data-uploads-close @click="close"></q-btn>' +
                '</div>' +
                '<q-linear-progress v-if="isBusy" :value="share" size="3px" :animation-speed="300" :aria-label="title"></q-linear-progress>' +
                '<div v-if="waitsForFile" class="m-uploads-ask">' +
                    '<div>{{t("Choose the same files again, and they go on where they were.")}}</div><div v-if="note" class="text-negative" role="alert">{{note}}</div>' +
                    '<div class="row q-gutter-xs"><q-btn unelevated dense no-caps color="primary" class="q-px-sm" :label="labels.choose" data-uploads-choose @click="choose"></q-btn>' +
                    '<q-btn flat dense no-caps class="q-px-sm" :label="t(\'Discard them\')" data-uploads-discard @click="discard"></q-btn></div>' +
                    '<input ref="picker" type="file" multiple hidden tabindex="-1" aria-hidden="true" @change="onPicked">' +
                '</div>' +
                '<div v-if="s.notBegun" class="m-uploads-ask" data-uploads-not-begun>{{s.notBegun === 1 ? t("1 file was not begun. Upload it again where it goes.") : t("{count} files were not begun. Upload them again where they go.", {count: s.notBegun})}}</div>' +
                '<div v-if="held" class="m-uploads-ask" data-uploads-held>' +
                    '<div>{{held === 1 ? t("1 file is sent and not saved yet.") : t("{count} files are sent and not saved yet.", {count: held})}}</div>' +
                    '<q-btn unelevated dense no-caps color="primary" class="q-px-sm" :label="labels.saveHeld" data-uploads-save @click="saveHeld"></q-btn>' +
                '</div>' +
                '<ul v-show="!s.collapsed" class="m-uploads-list">' +
                    '<li v-for="item in rows" :key="item.id" class="row items-center no-wrap" :data-upload="item.name" :data-upload-state="item.state">' +
                        '<q-icon :name="icon(item)" :color="color(item)" size="20px" aria-hidden="true"></q-icon>' +
                        '<div class="col m-uploads-file"><div class="ellipsis" :title="item.relativePath">{{item.name}}</div>' +
                            '<q-linear-progress v-if="item.state === \'sending\' || item.state === \'finishing\'" :value="shareOf(item)" :indeterminate="item.state === \'finishing\'" rounded size="4px" :aria-label="labelOf(labels.uploads, item)"></q-linear-progress>' +
                            '<div class="m-uploads-line" :class="{\'text-negative\': item.state === \'failed\'}">{{line(item)}}</div></div>' +
                        '<q-btn v-if="canPauseItem(item)" flat round dense size="sm" icon="sym_o_pause" :aria-label="labelOf(labels.pause, item)" data-upload-pause @click="pause(item)"><q-tooltip>{{labels.pause}}</q-tooltip></q-btn>' +
                        '<q-btn v-if="item.state === \'paused\'" flat round dense size="sm" icon="sym_o_play_arrow" :aria-label="labelOf(labels.resume, item)" data-upload-resume @click="resume(item)"><q-tooltip>{{labels.resume}}</q-tooltip></q-btn>' +
                        '<q-btn v-if="item.state === \'failed\' || item.state === \'retrying\'" flat round dense size="sm" icon="sym_o_refresh" :aria-label="labelOf(labels.retry, item)" data-upload-retry @click="resume(item)"><q-tooltip>{{labels.retry}}</q-tooltip></q-btn>' +
                        '<q-btn v-if="item.state !== \'done\' && item.state !== \'finishing\' && !(item.state === \'held\' && s.saving.includes(item.groupId))" flat round dense size="sm" icon="sym_o_close" :aria-label="labelOf(item.state === \'failed\' ? labels.remove : labels.cancel, item)" data-upload-cancel @click="cancel(item)"><q-tooltip>{{item.state === \'failed\' ? labels.remove : labels.cancel}}</q-tooltip></q-btn>' +
                    '</li>' +
                    '<li v-if="more" class="m-uploads-line">{{t("and {count} more", {count: more})}}</li>' +
                '</ul>' +
            '</section></div>'
    };
    components["m-upload-tracker"].methods.t = L;

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    if (qvt && qvt.registerLate) Object.keys(components).forEach((name) => qvt.registerLate(name, components[name]));
    else {
        const registry = moqui.qvtComponents = moqui.qvtComponents || {};
        Object.keys(components).forEach((name) => { registry[name] = components[name]; });
    }
    uploads.components = components;

    if (typeof module !== "undefined" && module.exports) module.exports = uploads;
})(globalThis);
