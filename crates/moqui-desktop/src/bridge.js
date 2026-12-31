/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The page bridge of the desktop app (src/bridge.rs, plans/archive/Mobile-Desktop.md section 4, configuration 1): the host
// adapter window.moquiDesktop that the webroot client calls when it is there (MoquiLib.js notifyNotification and
// saveBlob, WebrootVue.qvt.js openLink and the shell's counts and presence, WebrootCall.js the ring). An
// initialization script of the main window, so it runs on every page the window shows; it defines the adapter only on
// the node's loopback origin, and the host's capability lets only that exact origin call the commands. A client of a
// server (src/client/) has it on its shell, with the accounts and sign-in, and on its app windows with the sockets, the
// outbox and the drafts only.
//
// No saveFile: a download link (moqui.saveBlob without it, an export link, an attachment) goes to Chromium's download,
// which the host takes with a save dialog and a notification when done (bridge.rs on_download).
(function () {
    "use strict";
    // the node's loopback origin (configuration 1, and 2 with its ports open), its app scheme in process (configuration 2,
    // src/node/scheme.rs), or the client's shell and app windows (configuration 3, src/client/)
    const inProcess = location.origin === "http://moqui-node.localhost";
    const node = inProcess || (location.protocol === "http:" && location.hostname === "127.0.0.1");
    const shell = location.origin === "http://moqui-shell.localhost";
    const appWindow = location.origin === "http://moqui-app.localhost";
    if (window.moquiDesktop || !(node || shell || appWindow)) return;
    const invoke = (cmd, args) => {
        const ipc = window.__TAURI_INTERNALS__;
        if (!ipc || !ipc.invoke) return Promise.resolve(null);
        return ipc.invoke(cmd, args).catch((err) => {
            console.info("moquiDesktop " + cmd + " failed", err);
            return null;
        });
    };
    // a command whose failure the caller hears (the shell's sign-in shows the server's reason)
    const ask = (cmd, args) => {
        const ipc = window.__TAURI_INTERNALS__;
        if (!ipc || !ipc.invoke) return Promise.reject(new Error("Not in the MR Moqui app"));
        return ipc.invoke(cmd, args).catch((err) => { throw new Error(String((err && err.message) || err)); });
    };
    // The sign-in for this page's account at its server (moqui_client_tauri::sign_in_ask): the app shows its own sign-in,
    // which names the server, and comes back to returnPath (by default this page; a path, query or hash of this origin)
    // once the person signed in or closed it. reason: session_expired, account_required or unauthorized (any other).
    // Answers {status}: signin (it shows, in the main window), waiting (it shows already) or later (nothing was shown: one
    // ended less than half a minute ago, this window is not in front, or the main window is in a call); rejects a
    // returnPath elsewhere.
    const signInAsk = (send) => (options) => {
        const given = options && typeof options === "object" ? options : {};
        const path = given.returnPath === undefined || given.returnPath === null ? "" : given.returnPath;
        let url = null;
        if (typeof path === "string" && !/[\u0000-\u001f\u007f\\]/.test(path) && (path === "" || /^([/?#]|https?:)/i.test(path))) {
            try { url = new URL(path || location.href, location.href); } catch (err) { url = null; }
        }
        if (!url || url.origin !== location.origin || url.pathname.startsWith("//"))
            return Promise.reject(new Error("Invalid returnPath: must be a path on this server"));
        // the shell has no path of a server's to come back to unless it names one
        const returnPath = shell && !path.startsWith("/") ? null : url.pathname + url.search + url.hash;
        return send("client_require_sign_in", { reason: String(given.reason || ""), returnPath });
    };
    // The host resolves the active account, authorizes settings in a native prompt and fetches
    // shipment files. The page sends a constrained document reference only.
    const printer = (action, data = {}) => ask("desktop_print", { action, data }).catch((err) => {
        if (err.message.startsWith("Uncertain: ")) err.uncertain = true;
        throw err;
    });
    const printText = (text) => window.moqui?.t?.(text) || text;
    const printForm = (title, build) => new Promise((resolve) => {
        const dialog = document.createElement("dialog");
        dialog.style.cssText = "max-width:min(94vw,28rem);padding:1.3rem;border:1px solid #888;border-radius:.6rem;color-scheme:light dark";
        dialog.setAttribute("aria-label", printText(title));
        const form = document.createElement("form");
        dialog.append(form);
        const add = (tag, text, parent = form) => {
            const el = document.createElement(tag);
            if (text) el.textContent = printText(text);
            parent.append(el);
            return el;
        };
        add("strong", title);
        const field = (name, control) => {
            const row = add("label", name);
            row.style.cssText = "display:flex;flex-wrap:wrap;gap:.6rem;justify-content:space-between;align-items:center;margin:.85rem 0";
            row.append(control);
            control.style.cssText = "max-width:100%;padding:.25rem";
            return control;
        };
        const message = document.createElement("p");
        message.setAttribute("role", "status");
        const run = async (work) => {
            if (form.ariaBusy === "true") return;
            form.ariaBusy = "true";
            message.textContent = "";
            try { await work(); }
            catch (err) { message.textContent = err.message || String(err); }
            finally { form.ariaBusy = "false"; }
        };
        const finish = build({add, field, run, message});
        form.append(message);
        const buttons = add("div");
        buttons.style.cssText = "display:flex;justify-content:flex-end;gap:.7rem";
        const cancel = add("button", "Cancel", buttons);
        cancel.type = "button";
        cancel.onclick = () => dialog.close();
        add("button", finish.title, buttons).type = "submit";
        let answer = finish.cancel;
        form.onsubmit = (event) => {
            event.preventDefault();
            run(async () => {
                answer = await finish.submit();
                dialog.close();
            });
        };
        dialog.onclose = () => { dialog.remove(); resolve(answer); };
        document.body.append(dialog);
        dialog.showModal();
    });
    const configurePrinters = async () => {
        const { printers, settings } = await printer("choices");
        return printForm("Desktop printers", ({add, field, run, message}) => {
            const select = (name, options, value) => {
                const el = field(name, document.createElement("select"));
                for (const [key, label] of options) el.add(new Option(label, key));
                if (value && !options.some(([key]) => key === value))
                    el.add(new Option(value + " (" + printText("Unavailable") + ")", value));
                el.value = value || "";
                return el;
            };
            const toggle = (name, checked) => {
                const el = field(name, document.createElement("input"));
                el.type = "checkbox";
                el.checked = checked;
                return el;
            };
            const queues = [["", printText("None")], ...printers.map((name) => [name, name])];
            const test = (role) => {
                const button = add("button", role === "main" ? "Test Main" : "Test Label");
                button.type = "button";
                button.onclick = () => run(async () => {
                    const result = await printer("test", { ...values(), role });
                    message.textContent = printText("Submitted to the print queue") + (result.jobId ? " " + result.jobId : "");
                });
            };
            const main = select("Main", queues, settings.main);
            test("main");
            const label = select("Label", queues, settings.label);
            test("label");
            const zpl = toggle("Label printer accepts ZPL II", settings.zpl);
            const automatic = toggle("Allow automatic shipment printing", settings.automatic);
            const destinations = [["", printText("Use account default")], ["none", printText("No printing")], ["desktop", printText("Desktop")]];
            if (settings.destination.startsWith("network:")) destinations.push([settings.destination, settings.destination]);
            const dest = select("Purchase destination", destinations, settings.destination);
            add("p", "Choose a network printer when buying labels. Test Label uses 4 × 6 inch stock or ZPL II.");
            label.onchange = () => { zpl.checked = automatic.checked = false; };
            main.onchange = () => { automatic.checked = false; };
            const values = () => ({ main: main.value || null, label: label.value || null, zpl: zpl.checked,
                automatic: automatic.checked, destination: dest.value });
            return { title: "Save", cancel: settings, submit: () => printer("configure", values()) };
        });
    };
    const printing = Object.freeze({
        settings: () => printer("settings"),
        setDestination: (destination) => printer("destination", { destination }),
        configure: configurePrinters,
        submit: async ({itemId, role, format, url, copies, widthMm, heightMm, automatic}) => {
            const job = {itemId, role, format, url, copies, widthMm, heightMm, automatic};
            try { return await printer("submit", job); }
            catch (err) {
                if (err.message !== "PNG requires width and height in mm") throw err;
                const size = await printForm("PNG label size", ({field}) => {
                    const number = (name) => Object.assign(field(name, document.createElement("input")),
                        {type: "number", min: 1, max: 1500, step: "any", required: true});
                    const width = number("Width (mm)"), height = number("Height (mm)");
                    return { title: "Print", submit: () => ({widthMm: width.valueAsNumber, heightMm: height.valueAsNumber}) };
                });
                if (!size) throw err;
                return printer("submit", { ...job, ...size });
            }
        }
    });
    // The shell's commands carry the nonce of the shell's current load, which the host hands this document once it has
    // loaded (client/windows.rs shell_window, SEC-CLI-07); they wait for it. A document that came in the shell's place
    // never gets it.
    let shellNonce = null;
    let nonceArrived = null;
    const nonceReady = new Promise((resolve) => { nonceArrived = resolve; });
    if (shell) {
        Object.defineProperty(window, "__moquiShellNonce", { configurable: false, writable: false,
            value: (nonce) => { if (shellNonce === null) { shellNonce = String(nonce); nonceArrived(); } } });
    }
    // A Tauri channel the host sends to (tauri::ipc::Channel): its wire form for a command's argument, each message to
    // onMessage in the order sent (each comes as {message, index}, the end as {end, index}), ended() resolving at the end
    let speechStreams = 0;
    const orderedChannel = (onMessage) => {
        const internals = window.__TAURI_INTERNALS__;
        const held = {};
        let next = 0;
        let ended = false;
        let onEnd = null;
        const endedPromise = new Promise((resolve) => { onEnd = resolve; });
        const id = internals.transformCallback((raw) => {
            if (!raw || typeof raw.index !== "number") return;
            held[raw.index] = raw;
            while (Object.prototype.hasOwnProperty.call(held, next)) {
                const one = held[next];
                delete held[next];
                next += 1;
                if (one.end) { ended = true; onEnd(); return; }
                onMessage(one.message);
            }
        });
        return {
            wire: "__CHANNEL__:" + id,
            // the end may come after the command's answer: a moment's wait for it, then on
            ended: () => (ended ? Promise.resolve() : Promise.race([endedPromise, new Promise((resolve) => setTimeout(resolve, 500))])),
            close: () => { if (internals.unregisterCallback) internals.unregisterCallback(id); }
        };
    };
    const shellAsk = (cmd, args) => (shell
        ? nonceReady.then(() => ask(cmd, Object.assign({}, args || {}, { nonce: shellNonce })))
        : ask(cmd, args));
    const text = (value) => (value === undefined || value === null ? null : String(value));
    // a link of the page as a full URL, so the host can tell it is on the node's origin; the shell's links are its
    // server's, which the app windows show
    const linkBase = shell ? "http://moqui-app.localhost/" : location.href;
    const absolute = (link) => {
        if (!link) return null;
        try {
            return new URL(String(link), linkBase).href;
        } catch (err) {
            return null;
        }
    };

    // The server's socket of a client's page (src/client/sockets.rs): the host opens the URL's path on the page's
    // account's server with its key, and hands each frame back to __moquiSocketEvent. As a WebSocket to the page
    // (moqui.openSocket): readyState, send, close, and onopen, onmessage, onclose, onerror.
    const sockets = {};
    // events of a socket the page has not heard the id of yet: the host's open can come before socket_open's answer;
    // kept a few seconds, a few per socket, and none for a socket that ended
    const early = {};
    const ended = new Set();
    window.__moquiSocketEvent = (id, event) => {
        const socket = sockets[id];
        if (socket) { socket.deliver(event); return; }
        if (ended.has(id)) return;
        const now = Date.now();
        Object.keys(early).forEach((key) => { if (now - early[key].at > 10000) delete early[key]; });
        const waiting = early[id] || (early[id] = { at: now, events: [] });
        if (waiting.events.length < 20) waiting.events.push(event);
    };
    function HostSocket(url) {
        this.url = String(url);
        this.readyState = 0;
        this.id = null;
        let path = "/";
        try { const parsed = new URL(this.url, location.href); path = parsed.pathname + parsed.search; } catch (err) { path = "/"; }
        ask("socket_open", { path }).then((id) => {
            if (this.readyState >= 2) { ended.add(id); delete early[id]; invoke("socket_close", { id }); return; }
            this.id = id;
            sockets[id] = this;
            const waiting = early[id] ? early[id].events : [];
            delete early[id];
            waiting.forEach((event) => this.deliver(event));
        }, (err) => {
            console.info("The host's socket did not open", err);
            this.ended(1006);
        });
    }
    HostSocket.prototype.deliver = function (event) {
        if (!event) return;
        if (event.kind === "open") {
            this.readyState = 1;
            if (this.onopen) this.onopen({ type: "open" });
        } else if (event.kind === "text") {
            if (this.onmessage) this.onmessage({ type: "message", data: event.text });
        } else if (event.kind === "binary") {
            // the terminal's bytes (the node in process), in base64 from the host; as binaryType arraybuffer
            const raw = atob(String(event.data || ""));
            const bytes = new Uint8Array(raw.length);
            for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
            if (this.onmessage) this.onmessage({ type: "message", data: bytes.buffer });
        } else this.ended(event.kind === "revoked" ? 1008 : 1006, event.reason);
    };
    // the reason of a close the server gave (the terminal's: "opened elsewhere"), as a browser socket's close event has it
    HostSocket.prototype.ended = function (code, reason) {
        if (this.readyState === 3) return;
        this.readyState = 3;
        if (this.id !== null) { delete sockets[this.id]; ended.add(this.id); invoke("socket_close", { id: this.id }); }
        if (this.onclose) this.onclose({ type: "close", code: reason ? 1000 : code, reason: reason || "", wasClean: code === 1000 || !!reason });
    };
    HostSocket.prototype.send = function (data) {
        if (this.readyState !== 1 || this.id === null) throw new Error("The socket is not open");
        if (data instanceof ArrayBuffer || ArrayBuffer.isView(data)) {
            const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
            let raw = "";
            for (let i = 0; i < bytes.length; i += 0x8000) raw += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
            invoke("socket_send", { id: this.id, text: btoa(raw), binary: true });
            return;
        }
        invoke("socket_send", { id: this.id, text: String(data) });
    };
    HostSocket.prototype.close = function () {
        if (this.readyState >= 2) return;
        this.readyState = 2;
        // as a browser socket: the close is heard after the call returns
        setTimeout(() => this.ended(1000), 0);
    };

    // screen protection (bridge.rs secure_screen, SEC-CLI-117): macOS and Windows keep a window out of screenshots and
    // screen recording, a Linux desktop cannot, where the page has none to ask and says a screenshot cannot be stopped
    const screenProtection = !/\bLinux\b/.test(navigator.userAgent || "");
    const pageCommands = {
        notify: (options) => {
            const given = options || {};
            return invoke("notify", { title: String(given.title || ""), body: text(given.body), link: absolute(given.link), tag: text(given.tag) });
        },
        // a room read here: its notification goes (plans/archive/Comms-Messaging.md §7.5), on a node's page as in the shell
        notifyClear: (tag, upTo) => invoke("notify_clear", { tag: String(tag || ""), upTo: Number(upTo) > 0 ? Math.floor(Number(upTo)) : null }),
        // the shellCounts of the shell, each a number
        setCounts: (counts) => {
            const numbers = {};
            Object.keys(counts || {}).forEach((key) => {
                const count = Number(counts[key]);
                if (isFinite(count)) numbers[key] = count;
            });
            return invoke("set_counts", { counts: numbers });
        },
        // my own presence: online, away, dnd or offline
        setPresence: (status) => invoke("set_presence", { status: String(status || "") }),
        // the call this page is in, for the app's call controls (src/tools/call.rs, WebrootCall.js hostCallState and
        // hostStatus): joined (with its name), voice or video, held, left; and its microphone and who speaks
        callState: (callSessionId, state, name) => invoke("call_state", { callSessionId: String(callSessionId || ""),
            state: String(state || ""), name: name ? String(name) : null }),
        callStatus: (callSessionId, status) => {
            const given = status || {};
            const since = Number(given.since);
            return invoke("call_status", { callSessionId: String(callSessionId || ""), status: { muted: given.muted === true,
                pushToTalk: given.pushToTalk === true, talking: given.talking === true, speaker: text(given.speaker),
                since: isFinite(since) && since > 0 ? since : null } });
        },
        openExternal: (url) => invoke("open_external", { url: String(url || "") }),
        // whether the user sees this window: focused and shown, as the host tells it (bridge.rs tell_focus) and, before
        // it has, as the page finds it; a call rings with a native notification when not (WebrootCall.js)
        windowSeen: () => !document.hidden && (typeof window.__moquiWindowFocused === "boolean" ? window.__moquiWindowFocused : document.hasFocus())
    };
    // for a reason (a view-once photo open, a room's or the app's setting): whether the window is protected now
    if (screenProtection) {
        pageCommands.secureScreen = (reason, on) => invoke("secure_screen", { reason: String(reason || ""), on: on === true }).then((held) => held === true, () => false);
    }
    // sharing a screen on macOS (capture.rs): the webview has no picker of its own, so the page shows the app's list of
    // displays and windows, and asks for the one picked by its desktop media id (WebrootCall.js shareScreen)
    // and on every desktop the annotation overlay over a shared window or screen (capture.rs capture_overlay)
    const capture = Object.assign({
        captureOverlay: (bounds) => invoke("capture_overlay", { bounds: bounds || {} }).then((shown) => shown === true),
        captureInk: (strokes) => invoke("capture_ink", { strokes: Array.isArray(strokes) ? strokes : [] }),
        captureOverlayClose: () => invoke("capture_overlay_close"),
        // a picture of this page alone, for Assist (WebrootAssistPicture.js): {type, data}; clip {x, y, width, height} in the page
        capturePage: (clip) => ask("capture_page", { clip: clip || null })
    }, /\bMac OS X\b|\bMacintosh\b/.test(navigator.userAgent || "") ? {
        captureSources: () => ask("capture_sources"),
        captureChoose: (id) => ask("capture_choose", { id: String(id || "") })
    } : {});
    Object.assign(pageCommands, capture);
    if (node) {
        // in process the node's sockets are the host's too, which has the window's cookies (moqui.openSocket); the
        // Comms app the OS's links open is the node's conf's, which the host reads, never a page's (SEC-CLI-05)
        const own = { printing };
        if (inProcess) own.socket = (url) => new HostSocket(url);
        // a page in a tab beside Home (src/pages.rs), which owns the calls, the notifications, the counts and the presence:
        // as in an app window, a call opens there (WebrootCall.js inAppWindow)
        if (window.__moquiPageTab) {
            if (pageCommands.secureScreen) own.secureScreen = pageCommands.secureScreen;
            window.moquiDesktop = Object.freeze(Object.assign({ openExternal: pageCommands.openExternal,
                openInShell: (path) => ask("open_in_shell", { path: String(path || "") }) }, capture, own));
            return;
        }
        window.moquiDesktop = Object.freeze(Object.assign({}, pageCommands, own));
        // A sidecar asks every caller for its first administrator's setup secret, its window too (any account of the
        // computer reaches its loopback port, SEC-CLI-101): the host made it and hands it here only, to the Login form.
        if (!inProcess) {
            const fillSetupSecret = () => {
                const field = document.querySelector('#InitialAdminForm input[name="setupSecret"]');
                if (!field) return;
                invoke("node_setup_secret").then((secret) => {
                    if (!secret) return;
                    field.value = String(secret);
                    field.type = "hidden";
                    const hint = field.nextElementSibling;
                    if (hint && hint.tagName === "P") hint.hidden = true;
                });
            };
            if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", fillSetupSecret);
            else fillSetupSecret();
        }
        return;
    }
    const socket = (url) => new HostSocket(url);
    // The browser storage of accounts whose data the host deleted (a shared device's account signed out, an account
    // removed): the keys and IndexedDB databases under their storage scopes (MoquiLib scopedKey, `<account>:`), on this
    // origin. Other accounts' are under other scopes and stay.
    const clearScopes = (scopes) => {
        const prefixes = (Array.isArray(scopes) ? scopes : []).filter((scope) => typeof scope === "string" && scope).map((scope) => scope + ":");
        if (!prefixes.length) return Promise.resolve();
        const owned = (name) => prefixes.some((prefix) => String(name).indexOf(prefix) === 0);
        [window.localStorage, window.sessionStorage].forEach((storage) => {
            try {
                for (let i = storage.length - 1; i >= 0; i--) {
                    const key = storage.key(i);
                    if (key && owned(key)) storage.removeItem(key);
                }
            } catch (err) {
                /* storage off: nothing kept */
            }
        });
        const idb = window.indexedDB;
        if (!idb || !idb.databases) return Promise.resolve();
        return idb.databases().then((databases) => Promise.all(databases.filter((db) => db.name && owned(db.name)).map((db) => new Promise((resolve) => {
            const request = idb.deleteDatabase(db.name);
            request.onsuccess = request.onerror = request.onblocked = () => resolve();
        })))).catch((err) => console.info("Deleted accounts' browser databases not all removed", err));
    };
    // The outbox and drafts the host keeps for the window's account (src/client/outbox.rs, flush.rs): an operation kept
    // is sent by the host, also while no window shows it; on() hears each change ({kind: "changed"}, or "sent" with the
    // server's answer). Used by WebrootChat.js and MoquiLib.js (moqui.drafts) where present; the web keeps localStorage.
    const outboxListeners = [];
    window.__moquiOutboxEvent = (event) => {
        outboxListeners.slice().forEach((fn) => {
            try { fn(event || {}); } catch (err) { console.error("moquiDesktop outbox listener failed", err); }
        });
    };
    const outbox = Object.freeze({
        // kind chat-send, chat-read, mail-send or mail-state, and with a server at clientApi 4 chat-edit, chat-redact,
        // chat-react, poll-vote and internal-send (kinds() says which); files: the store's names (drafts.saveFile) it sends
        add: (kind, payload, files) => ask("outbox_add", { kind: String(kind || ""), payload: payload || {}, files: Array.isArray(files) ? files.map(String) : null }),
        // each with its state (a conflict's current, a rejection's status and error)
        list: () => ask("outbox_list"),
        // {clientApi, kinds, internalSend}: what the account's server takes queued
        kinds: () => ask("outbox_kinds"),
        retry: (id) => ask("outbox_retry", { id: String(id || "") }),
        discard: (id) => ask("outbox_discard", { id: String(id || "") }),
        // what came by the account's mesh radio, and the mesh's limit while it is the path (plans/archive/Chat-Mesh.md
        // §4.7): {messages: [{id, chatRoomId, source, senderName, text, sentAt, heardMs}], mesh: {connected, linked,
        // directMax, follows, peerRooms}}
        mesh: () => ask("outbox_mesh"),
        on: (fn) => {
            if (typeof fn !== "function") return () => {};
            outboxListeners.push(fn);
            return () => { const at = outboxListeners.indexOf(fn); if (at >= 0) outboxListeners.splice(at, 1); };
        }
    });
    // a Blob or File as base64, for the host to keep
    const base64Of = (blob) => new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => { const text = String(reader.result || ""); resolve(text.slice(text.indexOf(",") + 1)); };
        reader.onerror = () => reject(reader.error || new Error("The file was not read"));
        reader.readAsDataURL(blob);
    });
    const drafts = Object.freeze({
        get: (key) => ask("draft_get", { key: String(key || "") }),
        list: (prefix) => ask("draft_list", { prefix: String(prefix || "") }),
        // value: text (JSON); files: the store's names of the files attached to it
        put: (key, value, files) => ask("draft_put", { key: String(key || ""), value: String(value ?? ""), files: Array.isArray(files) ? files.map(String) : null }),
        remove: (key) => ask("draft_remove", { key: String(key || "") }),
        // a File or Blob kept by the host for a draft or a send: resolves to its name in the store
        saveFile: (file, name) => base64Of(file).then((data) => ask("file_save", { name: String(name || (file && file.name) || "file"), data }))
    });
    // The vault module the app runs natively for the window's account (moqui_client_tauri::vault, plans/archive/Vault-Instances.md
    // V5): VaultClient.js calls it in place of its wasm worker, with the same ops; memory is device memory (state,
    // remember, restore, forget). The keys stay in the app. A page's script can call the app's IPC itself with any
    // argument, so the page sends nothing that stands for the person's consent: remember and restore go on only once the
    // person confirms in the app's own dialog (client/vault_confirm.rs)
    const vault = Object.freeze({
        call: (op, args) => ask("vault_call", { op: String(op || ""), args: args || {} }),
        memory: (action, minutes) => ask("vault_memory", { action: String(action || ""),
            minutes: minutes == null ? null : Math.max(0, Math.floor(Number(minutes)) || 0) })
    });
    if (appWindow) {
        // the scopes the host gave this window to clear, once (its later pages carry the same list)
        const scopes = window.__moquiClearScopes;
        if (Array.isArray(scopes) && scopes.length) {
            let first = true;
            try {
                first = !window.sessionStorage.getItem("moqui.scopesCleared");
                window.sessionStorage.setItem("moqui.scopesCleared", "1");
            } catch (err) {
                /* no session storage: cleared on each page, which holds nothing of theirs */
            }
            if (first) clearScopes(scopes);
        }
        // a server's page: its sockets, the storage scope of its account (MoquiLib scopedKey), and a comms screen of the
        // main window shown there (an encrypted room: the shell owns the chat crypto device, window.__moquiCryptoInShell)
        window.moquiDesktop = Object.freeze(Object.assign({ printing, socket, outbox, drafts, vault, storageScope: String(window.__moquiStorageScope || ""),
            openInShell: (path) => ask("open_in_shell", { path: String(path || "") }), requireSignIn: signInAsk(ask) }, capture));
        return;
    }
    window.moquiDesktop = Object.freeze(Object.assign({}, pageCommands, {
        socket,
        // the account view's notification check (§7.6): the platform's permission, and a test notification
        pushCheck: () => invoke("push_check"),
        pushTest: (title, body) => invoke("push_test", { title: String(title || ""), body: text(body) }),
        outbox: Object.freeze(Object.assign({ unsent: () => ask("outbox_unsent") }, outbox)),
        drafts,
        // the shell (shell/js/shell.js): the accounts and sign-in, which the host keeps; never the key
        state: () => shellAsk("client_state"),
        // the name of the shell's chat crypto device (WebrootCrypto deviceName): "MR Moqui desktop on <OS>"
        deviceName: String(window.__moquiDeviceName || ""),
        // the storage of the accounts state's clearScopes names, as the shell loads
        clearScopes,
        // deviceMode: personal or shared, when the build asks (state's deviceMode is choose)
        signIn: (given) => shellAsk("client_sign_in", { server: String(given.server || ""), username: String(given.username || ""),
            password: String(given.password || ""), code: given.code ? String(given.code) : null,
            deviceMode: given.deviceMode ? String(given.deviceMode) : null }),
        sendCode: (given) => shellAsk("client_send_code", { server: String(given.server || ""), username: String(given.username || ""),
            password: String(given.password || ""), factor: String(given.factor || "") }),
        signOut: (forget) => shellAsk("client_sign_out", { forget: forget === true }),
        switchAccount: (id) => shellAsk("client_switch_account", { id: String(id) }),
        // the current account's mesh radio (plans/archive/Chat-Mesh.md §4.7): action status, set (setting {kind: serial
        // or tcp, path, host, port, poll}, or null for none), link, keepKey, restoreKey, ports or devices ({kind});
        // answers {status, linked, ports, devices}
        mesh: (action, setting) => shellAsk("client_mesh", { action: String(action || "status"), setting: setting === undefined ? null : setting }),
        // the current account's local addresses for a routed network (plans/archive/Chat-Mesh.md §4.8): action status,
        // or set with addresses (host:port or host); answers {entered, announced, remembered, pinned}
        lan: (action, addresses) => shellAsk("client_lan", { action: String(action || "status"), addresses: Array.isArray(addresses) ? addresses.map(String) : null }),
        // the account menu's Updates (moqui_client_tauri::release): status, check, on or off
        release: (action) => shellAsk("client_release", { action: String(action || "status") }),
        addAccount: () => shellAsk("client_add_account"),
        requireSignIn: signInAsk(shellAsk),
        // the person closed the sign-in a page asked for (state's signInAsked): the shell and the page's window again
        signInClosed: () => shellAsk("client_sign_in_closed"),
        removeAccount: (id) => shellAsk("client_remove_account", { id: String(id) }),
        openRemote: (path) => shellAsk("client_open_remote", { path: String(path || "") }),
        // the comms screen the host keeps for the shell to show (an OS mailto:, a notification), once
        takeOpen: () => shellAsk("client_take_open"),
        // SSO in the system browser: the server's providers, and a sign-in through one (the server hands it back)
        ssoProviders: (server) => shellAsk("client_sso_providers", { server: String(server || "") }),
        ssoStart: (server, authFlowId, deviceMode) => shellAsk("client_sso_start", { server: String(server || ""), authFlowId: String(authFlowId || ""),
            deviceMode: deviceMode ? String(deviceMode) : null }),
        ssoCancel: () => shellAsk("client_sso_cancel"),
        // the offline map packages on this computer (plans/archive/Maps-Offline.md §2.4): the server's list and this computer's,
        // a download (a task of the host), its cancel, a delete and the states; never a path. A package's files are read
        // at /__moqui-app/maps/<packageId>/<path> on the shell's origin.
        packages: Object.freeze({
            list: () => shellAsk("packages_list"),
            download: (packageId, revision) => shellAsk("packages_download", { packageId: String(packageId || ""),
                revision: Number(revision) }),
            cancel: (packageId) => shellAsk("packages_cancel", { packageId: String(packageId || "") }),
            remove: (packageId) => shellAsk("packages_delete", { packageId: String(packageId || "") }),
            status: () => shellAsk("packages_status"),
            // a package's Overture addresses searched by the server's matching (plans/archive/Maps-Offline.md §2.5)
            addresses: (packageId, text, options) => shellAsk("packages_addresses", { packageId: String(packageId || ""), text: String(text || ""),
                country: options && options.country ? String(options.country) : null, near: options && Array.isArray(options.near) ? options.near.map(Number) : null,
                limit: options && options.limit ? Number(options.limit) : null })
        }),
        // speech on this computer (plans/archive/Machine-Learning.md §2.10), which the shell's moqui.speech tries first: the speech
        // models ({built, models}: each one's id, mode stt or tts, size, state, licence and attribution; never a path), a
        // download the person agreed to, its cancel and a removal; a recording's text (16-bit 16 kHz mono samples in
        // base64) and a text read aloud (a 24 kHz WAV in base64)
        speech: Object.freeze({
            models: () => shellAsk("speech_models", { action: "list" }),
            download: (id) => shellAsk("speech_models", { action: "download", id: String(id || "") }),
            cancel: (id) => shellAsk("speech_models", { action: "cancel", id: String(id || "") }),
            remove: (id) => shellAsk("speech_models", { action: "remove", id: String(id || "") }),
            transcribe: (audio, language) => shellAsk("speech_transcribe", { audio: String(audio || ""), language: language ? String(language) : null }),
            speak: (text, voice) => shellAsk("speech_speak", { text: String(text || ""), voice: voice ? String(voice) : null }),
            // a text read aloud as it is made: each piece of audio (16-bit 24 kHz mono samples in base64) to onAudio as it
            // comes; {done (resolves once it has all come, with {model, millis, firstMillis, stopped}), stop}
            speakStream: (text, voice, onAudio) => {
                const id = ++speechStreams;
                const channel = orderedChannel((message) => { try { onAudio(message); } catch (err) { console.error(err); } });
                const done = shellAsk("speech_speak_stream", { text: String(text || ""), voice: voice ? String(voice) : null, id, onAudio: channel.wire })
                    .then((answer) => channel.ended().then(() => answer))
                    .finally(() => channel.close());
                return { done, stop: () => shellAsk("speech_speak_stop", { id }).catch(() => {}) };
            }
        })
    }));
})();
