/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The page bridge of the mobile app (src/host.rs, plans/archive/Mobile-Desktop.md §4): window.moquiDesktop, the host adapter the
// webroot client and the shell call where it is there, as the desktop app's bridge.js has it for a client. One script
// for the one webview: on the shell's origin it has the shell's commands, on the server's pages' (moqui-app) the
// sockets, the outbox and the drafts and a way back to the shell. The host checks every command again by the page
// (the shell's need the shell's page); nothing here is the boundary.
//
// Android's WebView hands the app's scheme no request body, so a page's fetch with one goes to the host as a command
// (scheme_fetch), answered as the scheme would, and its redirect followed here.
(function () {
    "use strict";
    const shell = location.origin === "http://moqui-shell.localhost";
    const appPage = location.origin === "http://moqui-app.localhost";
    // the main frame only: a frame of the app's origins in a page gets no adapter (the host takes no IPC from frames,
    // and gives frames of other origins no scripts at all: patches/README.md)
    if (window.moquiDesktop || !(shell || appPage) || window.top !== window.self) return;
    // the app's IPC is a web message listener (patches/README.md), which an old Android System WebView does not have:
    // nothing the page asks of the app would be answered, so the page says why
    if (typeof window.ipc === "undefined") {
        const tooOld = () => {
            if (!document.body || document.getElementById("moqui-webview-too-old")) return;
            const notice = document.createElement("div");
            notice.id = "moqui-webview-too-old";
            notice.setAttribute("role", "alert");
            notice.textContent = "This app needs a newer Android System WebView: update it from the Play Store, then open the app again.";
            notice.style.cssText = "position:fixed;left:0;right:0;top:0;z-index:2147483647;padding:12px 16px;" +
                "background:#b71c1c;color:#fff;font:15px/1.4 sans-serif;";
            document.body.appendChild(notice);
        };
        if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", tooOld);
        else tooOld();
        console.error("moqui-mobile: this WebView has no web message listeners, so the app cannot answer the page");
    }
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
    const text = (value) => (value === undefined || value === null ? null : String(value));
    const PENDING_SIGN_IN_KEY = "moqui.shell.pendingSignIn";
    // Validate returnPath before triggering sign-in: allow only same-origin relative paths or hashes.
    // Rejects external URLs, protocol-relative URLs, javascript:/data: schemes, backslashes, and control chars.
    const normalizeReturnPath = (raw) => {
        if (raw === undefined || raw === null || raw === "") return "";
        if (typeof raw !== "string") return null;
        const trimmed = raw.trim();
        if (!trimmed) return "";
        if (/[\u0000-\u001f\u007f\\]/.test(trimmed)) return null;
        if (trimmed.startsWith("//")) return null;
        if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)) {
            let parsed;
            try { parsed = new URL(trimmed); } catch (err) { return null; }
            if (parsed.origin !== window.location.origin) return null;
            return (parsed.pathname || "/") + parsed.search + parsed.hash;
        }
        if (!trimmed.startsWith("/") && !trimmed.startsWith("#") && !trimmed.startsWith("?")) return null;
        try {
            const resolved = new URL(trimmed, window.location.origin);
            if (resolved.origin !== window.location.origin) return null;
        } catch (err) {
            return null;
        }
        return trimmed;
    };
    const normalizeReason = (raw) => {
        if (raw === undefined || raw === null) return "";
        return String(raw).replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 200);
    };
    const savePendingSignIn = (detail) => {
        // Persist only the sign-in return metadata; never clear local unsent drafts or app storage.
        try {
            if (window.sessionStorage) window.sessionStorage.setItem(PENDING_SIGN_IN_KEY, JSON.stringify(detail));
        } catch (err) { /* storage off */ }
    };
    // The shell's commands carry the nonce of the shell's current load, which the host hands this document once it has
    // loaded (host.rs nonce_script); they wait for it. A document that came in the shell's place never gets it.
    let shellNonce = null;
    let nonceArrived = null;
    const nonceReady = new Promise((resolve) => { nonceArrived = resolve; });
    if (shell) {
        Object.defineProperty(window, "__moquiShellNonce", { configurable: false, writable: false,
            value: (nonce) => { if (shellNonce === null) { shellNonce = String(nonce); nonceArrived(); } } });
    }
    const shellAsk = (cmd, args) => nonceReady.then(() => ask(cmd, Object.assign({}, args || {}, { nonce: shellNonce })));
    // a phone command's arguments: a plain object, else none
    const simArgs = (args) => (args && typeof args === "object" && !Array.isArray(args) ? args : {});

    // fetch with a body, through the host
    const pageFetch = window.fetch.bind(window);
    const toBase64 = (buffer) => {
        const bytes = new Uint8Array(buffer);
        let raw = "";
        for (let i = 0; i < bytes.length; i += 0x8000) raw += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
        return btoa(raw);
    };
    const fromBase64 = (data) => {
        const raw = atob(String(data || ""));
        const bytes = new Uint8Array(raw.length);
        for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
        return bytes;
    };
    // The page's own GET and HEAD on its origin carry the bridge's mark, by which the scheme tells the page's own
    // request from one a frame of another origin in it started, as the WebView does not say (scheme.rs page_site,
    // SEC-CLI-102). Such a frame cannot send the mark: it needs a preflight, which the scheme refuses.
    const ownHeader = "x-moqui-own";
    const ownGet = (request) => {
        const headers = new Headers(request.headers);
        headers.set(ownHeader, "1");
        // a no-cors request would drop the mark; on the page's own origin cors is the same request
        return pageFetch(new Request(request, { headers, mode: request.mode === "no-cors" ? "cors" : request.mode }));
    };
    const xhrOpen = XMLHttpRequest.prototype.open;
    const xhrSend = XMLHttpRequest.prototype.send;
    const xhrOwn = new WeakMap();
    XMLHttpRequest.prototype.open = function (method, url) {
        let own = false;
        try {
            const verb = String(method).toUpperCase();
            own = (verb === "GET" || verb === "HEAD") && new URL(String(url), location.href).origin === location.origin;
        } catch (err) { own = false; }
        xhrOwn.set(this, own);
        return xhrOpen.apply(this, arguments);
    };
    XMLHttpRequest.prototype.send = function () {
        if (xhrOwn.get(this)) {
            try { this.setRequestHeader(ownHeader, "1"); } catch (err) { /* not opened: send throws as it would */ }
        }
        return xhrSend.apply(this, arguments);
    };
    // the shell's carries its load's nonce, as the host answers the shell's origin only to the shell's current load
    // (scheme.rs refuse_fetch, SEC-CLI-06); the host sets Origin and Sec-Fetch-* itself
    const fetchAsk = shell ? shellAsk : ask;
    const viaHost = (request, hops) => request.arrayBuffer().then((buffer) => {
        const headers = {};
        request.headers.forEach((value, name) => { headers[name] = value; });
        return fetchAsk("scheme_fetch", { method: request.method, url: request.url, headers,
            body: buffer.byteLength ? toBase64(buffer) : null });
    }).then((answer) => {
        const location = answer.headers && answer.headers.location;
        if (answer.status >= 300 && answer.status < 400 && location && request.redirect !== "manual" && hops < 10) {
            const next = new URL(location, request.url);
            // 307 and 308 keep the method and body; the rest are a GET, which the scheme takes
            if (answer.status === 307 || answer.status === 308) return viaHost(new Request(next.href, request), hops + 1);
            const follow = new Request(next.href, { credentials: request.credentials, headers: request.headers });
            return next.origin === location.origin ? ownGet(follow) : pageFetch(follow);
        }
        const nullBody = answer.status === 204 || answer.status === 205 || answer.status === 304;
        return new Response(nullBody ? null : fromBase64(answer.body), { status: answer.status, headers: answer.headers });
    });
    window.fetch = function (input, init) {
        let request;
        try { request = new Request(input, init); } catch (err) { return pageFetch(input, init); }
        const sameOrigin = new URL(request.url, location.href).origin === location.origin;
        if (!sameOrigin) return pageFetch(input, init);
        if (request.method === "GET" || request.method === "HEAD") return ownGet(request);
        return viaHost(request.clone(), 0);
    };

    // The server's socket of a page: the host opens the URL's path on the account's server with its key, and hands
    // each frame back to __moquiSocketEvent. As a WebSocket to the page (moqui.openSocket).
    const sockets = {};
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
            // the terminal's bytes, in base64 from the host; as binaryType arraybuffer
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
        // the terminal's input, binary, in base64 for the host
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
        setTimeout(() => this.ended(1000), 0);
    };
    const socket = (url) => new HostSocket(url);

    // The browser storage of accounts whose data the host deleted, under their storage scopes (MoquiLib scopedKey).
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
    const outboxListeners = [];
    window.__moquiOutboxEvent = (event) => {
        outboxListeners.slice().forEach((fn) => {
            try { fn(event || {}); } catch (err) { console.error("moquiDesktop outbox listener failed", err); }
        });
    };
    const outbox = Object.freeze({
        add: (kind, payload, files) => ask("outbox_add", { kind: String(kind || ""), payload: payload || {}, files: Array.isArray(files) ? files.map(String) : null }),
        list: () => ask("outbox_list"),
        // {clientApi, kinds, internalSend}: what the account's server takes queued (MD5)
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
    const base64Of = (blob) => new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => { const data = String(reader.result || ""); resolve(data.slice(data.indexOf(",") + 1)); };
        reader.onerror = () => reject(reader.error || new Error("The file was not read"));
        reader.readAsDataURL(blob);
    });
    const drafts = Object.freeze({
        get: (key) => ask("draft_get", { key: String(key || "") }),
        list: (prefix) => ask("draft_list", { prefix: String(prefix || "") }),
        put: (key, value, files) => ask("draft_put", { key: String(key || ""), value: String(value ?? ""), files: Array.isArray(files) ? files.map(String) : null }),
        remove: (key) => ask("draft_remove", { key: String(key || "") }),
        saveFile: (file, name) => base64Of(file).then((data) => ask("file_save", { name: String(name || (file && file.name) || "file"), data }))
    });
    // ---- downloads (src/download.rs, docs/ui/Mobile-Client.md "Downloads"): the WebView saves nothing itself ----
    const pageAsk = shell ? shellAsk : ask;
    const PART = 3 * 1024 * 1024;
    // a file the page made, in parts, to the phone's Downloads (MoquiLib saveBlob, and a link to a blob below)
    const saveFile = async ({ name, blob }) => {
        let id = null;
        for (let at = 0; at === 0 || at < blob.size; at += PART) {
            const data = blob.size ? await base64Of(blob.slice(at, at + PART)) : "";
            id = await pageAsk("download_blob", { part: { id, name: String(name || ""), kind: blob.type || null, data, end: at + PART >= blob.size } });
        }
    };
    // the blobs behind the page's blob: URLs, which the shell's policy lets no fetch read; a page often revokes one
    // right after its click
    const blobs = new Map();
    const makeUrl = URL.createObjectURL.bind(URL);
    const dropUrl = URL.revokeObjectURL.bind(URL);
    URL.createObjectURL = (of) => {
        const url = makeUrl(of);
        if (of instanceof Blob) blobs.set(url, of);
        return url;
    };
    URL.revokeObjectURL = (url) => { blobs.delete(String(url)); dropUrl(url); };
    const dataBlob = (url) => {
        const [, kind, coded, body] = /^data:([^,]*?)(;base64)?,([^]*)$/i.exec(url);
        return new Blob([coded ? fromBase64(decodeURIComponent(body)) : decodeURIComponent(body)], { type: kind });
    };
    // follow a link with `download`: whether the host saves it (one to another site is the WebView's)
    const saveLink = (link) => {
        const url = new URL(link.href, location.href);
        let saving;
        if (blobs.has(link.href)) saving = saveFile({ name: link.download, blob: blobs.get(link.href) });
        else if (url.protocol === "data:") saving = Promise.resolve().then(() => saveFile({ name: link.download, blob: dataBlob(link.href) }));
        else if (url.origin === location.origin) saving = pageAsk("download_url", { url: url.pathname + url.search, name: link.download || null });
        else return false;
        saving.catch((err) => console.info("moqui-mobile: a download was not saved", err));
        return true;
    };
    const savable = (link) => link instanceof HTMLAnchorElement && link.hasAttribute("download") && !!link.href;
    window.addEventListener("click", (event) => {
        if (event.defaultPrevented) return;
        const link = event.composedPath().find((node) => node instanceof HTMLAnchorElement);
        if (savable(link) && saveLink(link)) event.preventDefault();
    });
    // a click by script on a link that is not in the page reaches no listener of the page's
    const clickLink = HTMLElement.prototype.click;
    HTMLAnchorElement.prototype.click = function () {
        if (this.isConnected || !savable(this) || !saveLink(this)) clickLink.call(this);
    };

    // the shell's notifications carry its nonce, so the host shows them as the app's; a server page's title names its
    // server (commands.rs notification_title, SEC-CLI-119)
    const notify = (options) => {
        const given = options || {};
        const args = { title: String(given.title || ""), body: text(given.body), link: text(given.link), tag: text(given.tag) };
        if (!shell) return invoke("notify", args);
        return nonceReady.then(() => invoke("notify", Object.assign(args, { nonce: shellNonce })));
    };
    const windowSeen = () => !document.hidden;
    // the room the shell shows now (none: no room): its pushes show no notification while the app is in front, and a
    // room shown clears its notification (plans/archive/Comms-Messaging.md §7.5); with the load's nonce (SEC-CLI-97), and the
    // host forgets the room as the shell's page goes
    const roomShown = (room) => shellAsk("chat_room_shown", { room: room ? String(room) : null }).catch(() => null);

    if (appPage) {
        // a server's page: its account's storage scope and the scopes to clear, asked of the host as the page starts
        // (the one init script cannot carry them); the shell owns the chat crypto device
        let page = { storageScope: "", clearScopes: [] };
        try {
            const request = new XMLHttpRequest();
            request.open("GET", "/__moqui-app/page", false);
            request.send(null);
            if (request.status === 200) page = JSON.parse(request.responseText);
        } catch (err) {
            console.info("The host's page settings were not read", err);
        }
        window.__moquiCryptoInShell = true;
        if (Array.isArray(page.clearScopes) && page.clearScopes.length) clearScopes(page.clearScopes);
        const backToShell = () => ask("client_show_shell");
        // Unified auth recovery (HTTP 401/403 or account-only feature): preserves local drafts and opens shared SignIn.
        const requireSignIn = (options) => {
            const given = options && typeof options === "object" ? options : {};
            const hasReturn = given.returnPath !== undefined && given.returnPath !== null && given.returnPath !== "";
            const returnPath = hasReturn
                ? normalizeReturnPath(given.returnPath)
                : normalizeReturnPath((window.location.pathname || "/") + (window.location.search || "") + (window.location.hash || ""));
            if (returnPath === null) {
                return Promise.reject(new Error("Invalid returnPath: must be a same-origin relative path or hash"));
            }
            const reason = normalizeReason(given.reason);
            const detail = { reason, returnPath };
            savePendingSignIn(detail);
            return ask("client_require_sign_in", detail).catch((err) => {
                const msg = String((err && err.message) || err || "");
                if (/not found|unknown command|unrecognized/i.test(msg)) {
                    return backToShell().then(() => ({ status: "shell", reason, returnPath }));
                }
                throw err;
            });
        };
        // the vault module the app runs natively for the page's account (moqui_client_tauri::vault, plans/archive/Vault-Instances.md
        // V5), which VaultClient.js calls in place of its wasm worker; memory is device memory (state, remember, restore,
        // forget). A page's script can call the app's IPC itself with any argument, so the page sends nothing that stands
        // for the person's consent: remember and restore go on only once the person confirms in the app's own dialog
        // (VaultConfirm.kt), and a restore then asks for the phone's lock or biometrics
        const vault = Object.freeze({
            call: (op, args) => ask("vault_call", { op: String(op || ""), args: args || {} }),
            memory: (action, minutes) => ask("vault_memory", { action: String(action || ""),
                minutes: minutes == null ? null : Math.max(0, Math.floor(Number(minutes)) || 0) })
        });
        // live location from the phone (plans/archive/Location-Sharing.md §3.4): the permission, asked with the app's reason (allow:
        // exact for an exact share); a share sent by the app's foreground service, also in the background, with its
        // notification (start: whether it started; Maps' Share and Send from this device), no longer sent from here (stop),
        // and the shares sent now (status). The host takes them for this page's account only. The page names the share
        // only: the host reads its words from the server and starts nothing before the person says Send in the app's own
        // dialog (LocationShare.start), which is the control, not anything the page sends
        const location = Object.freeze({
            allow: (exact) => ask("location_allow", { exact: exact !== false }).then((ok) => ok === true, () => false),
            // "started", "declined" (the person's Not now in the app's dialog) or "unavailable"
            start: (share) => ask("location_share_start", { share: { shareId: String((share && share.shareId) || "") } })
                .then((answer) => (answer === "started" || answer === "declined" ? answer : "unavailable"), () => "unavailable"),
            // the person extended the share in this page: its new end is not asked about (the host wants their tap)
            extended: (shareId) => ask("location_share_extended", { share: { shareId: String(shareId || "") } }).then((ok) => ok === true, () => false),
            stop: (shareId) => invoke("location_share_stop", { shareId: String(shareId || "") }),
            status: () => ask("location_share_status").then((list) => (Array.isArray(list) ? list : []), () => [])
        });
        // the page's media in the background (src/media.rs): a media notification with play and pause and a
        // foreground service while it plays, so the audio goes on with the app in the background or the screen off.
        // The notification's buttons come back to the listeners of on(fn): {action, position}. Structured audio output
        // route events ({event, type, routeId, routeType, routeIds, monotonicMs}) are delivered via __moquiMediaRoute
        // to both onRoute(fn) and on(fn) listeners (with action matching event/type for compatibility). A video
        // (video: true, aspect: width / height) goes to picture-in-picture when the user leaves the app: pipenter and pipexit.
        const mediaListeners = [];
        const mediaRouteListeners = [];
        let lastMediaRoute = null;
        const normalizeMediaRoute = (raw) => {
            if (typeof raw === "string") {
                if (raw !== "audio-output-ready" && raw !== "audio-output-lost") return null;
                return { action: raw, event: raw, type: raw, routeId: "", routeType: "other", routeIds: [], monotonicMs: 0 };
            }
            if (!raw || typeof raw !== "object") return null;
            const kind = String(raw.event || raw.type || raw.action || "");
            if (kind !== "audio-output-ready" && kind !== "audio-output-lost") return null;
            const routeIds = Array.isArray(raw.routeIds) ? raw.routeIds.map(String).filter(Boolean) : [];
            const routeId = raw.routeId == null ? "" : String(raw.routeId);
            const routeType = raw.routeType ? String(raw.routeType) : "other";
            const monotonicMs = typeof raw.monotonicMs === "number" && isFinite(raw.monotonicMs) ? raw.monotonicMs : 0;
            return { action: kind, event: kind, type: kind, routeId, routeType, routeIds, monotonicMs };
        };
        Object.defineProperty(window, "__moquiMediaAction", { configurable: false, writable: false,
            value: (event) => {
                const normalized = typeof event === "string" ? { action: event, position: null } : (event || {});
                mediaListeners.slice().forEach((fn) => {
                    try { fn(normalized); } catch (err) { console.error("moquiDesktop media listener failed", err); }
                });
            } });
        Object.defineProperty(window, "__moquiMediaRoute", { configurable: false, writable: false,
            value: (raw) => {
                const detail = normalizeMediaRoute(raw);
                if (!detail) return;
                lastMediaRoute = detail;
                mediaRouteListeners.slice().forEach((fn) => {
                    try { fn(detail); } catch (err) { console.error("moquiDesktop media route listener failed", err); }
                });
                mediaListeners.slice().forEach((fn) => {
                    try { fn(detail); } catch (err) { console.error("moquiDesktop media listener failed", err); }
                });
            } });
        const mediaInfo = (given) => {
            const info = given || {};
            const number = (value) => (typeof value === "number" && isFinite(value) ? value : null);
            return { title: text(info.title), artist: text(info.artist), artworkUrl: text(info.artworkUrl),
                playing: typeof info.playing === "boolean" ? info.playing : null, position: number(info.position),
                duration: number(info.duration), rate: number(info.rate), hasNext: info.hasNext === true,
                hasPrevious: info.hasPrevious === true, video: info.video === true, aspect: number(info.aspect) };
        };
        const media = Object.freeze({
            start: (info) => invoke("media_session", { action: "start", info: mediaInfo(info) }),
            update: (info) => invoke("media_session", { action: "update", info: mediaInfo(info) }),
            stop: () => invoke("media_session", { action: "stop", info: null }),
            on: (fn) => {
                if (typeof fn !== "function") return () => {};
                mediaListeners.push(fn);
                return () => { const i = mediaListeners.indexOf(fn); if (i >= 0) mediaListeners.splice(i, 1); };
            },
            onRoute: (fn) => {
                if (typeof fn !== "function") return () => {};
                mediaRouteListeners.push(fn);
                return () => { const i = mediaRouteListeners.indexOf(fn); if (i >= 0) mediaRouteListeners.splice(i, 1); };
            },
            audioRoute: () => (lastMediaRoute ? Object.assign({}, lastMediaRoute, { routeIds: lastMediaRoute.routeIds.slice() }) : null)
        });
        // the web links opened with the app (src/links.rs: a build with link hosts, "Open with" or "Share"): on(fn)
        // calls fn with each link's URL, the ones that came before the page too; the page opens them itself. The app
        // keeps a link until the page says it is done with it, so a page that loads again before then takes it again;
        // one page gives a link once until the app forgot it.
        const linkListeners = [];
        const linksGiven = new Set();
        let linksAsking = false, linksAgain = false;
        const takeLinks = () => {
            if (!linkListeners.length) return;
            if (linksAsking) { linksAgain = true; return; }
            linksAsking = true;
            ask("opened_links", { done: [] }).then((list) => {
                const fresh = (Array.isArray(list) ? list : []).map(String).filter((url) => !linksGiven.has(url));
                // a listener may give a promise: the link is done when it settles (a page that loads again before
                // then takes the link again)
                const opening = [];
                fresh.forEach((url) => {
                    linksGiven.add(url);
                    linkListeners.slice().forEach((fn) => {
                        try { opening.push(fn(url)); } catch (err) { console.error("moquiDesktop links listener failed", err); }
                    });
                });
                if (!fresh.length) return null;
                // done: the app forgets them, and the same link shared again later is given again
                return Promise.allSettled(opening)
                    .then(() => ask("opened_links", { done: fresh }))
                    .then(() => fresh.forEach((url) => linksGiven.delete(url)));
            }).catch(() => {}).then(() => {
                linksAsking = false;
                if (linksAgain) { linksAgain = false; takeLinks(); }
            });
        };
        Object.defineProperty(window, "__moquiOpenedLink", { configurable: false, writable: false, value: takeLinks });
        const links = Object.freeze({
            on: (fn) => {
                if (typeof fn !== "function") return () => {};
                linkListeners.push(fn);
                takeLinks();
                return () => { const i = linkListeners.indexOf(fn); if (i >= 0) linkListeners.splice(i, 1); };
            }
        });
        // the media relay (src/media.rs): the URL a media element of this page plays for a stream on one of the media
        // hosts the account's server publishes, so the app asks the host for bounded ranges (full speed) for it
        const mediaRelay = (url) => "/__moqui-app/media?url=" + encodeURIComponent(String(url || ""));
        // pushDelivers: the chat's notifications come by FCM, not from the page's socket (plans/archive/Comms-Messaging.md §7.2 rule 7)
        window.moquiDesktop = Object.freeze({ socket, outbox, drafts, saveFile, vault, notify, windowSeen, media, mediaRelay, links, pushDelivers: true, location,
            storageScope: String(page.storageScope || ""),
            openInShell: (path) => ask("open_in_shell", { path: String(path || "") }),
            openExternal: (url) => ask("open_external", { url: String(url || "") }),
            share: (opts) => {
                const given = opts && typeof opts === "object" ? opts : {};
                return ask("share_text", {
                    title: given.title == null ? "" : String(given.title),
                    text: given.text == null ? "" : String(given.text),
                    url: given.url == null ? "" : String(given.url)
                });
            },
            openLinkSettings: () => ask("open_link_settings"),
            // the orientation of the next fullscreen: "portrait", "landscape" (the default) or "auto" (the orientation
            // before). Ask it, and wait for it, before requestFullscreen; it holds until the fullscreen ends.
            fullscreenOrientation: (orientation) => ask("fullscreen_orientation", { orientation: String(orientation || "") }),
            // a sign-in to a known web site in the app's own screen (src/signin.rs): {cookie} (the site's session
            // cookie) once the user signed in, null when they closed the screen
            siteSignIn: (site) => ask("site_sign_in", { site: String(site || "") }),
            // a request to the web through the app (src/web.rs): https to the hosts the account's server publishes,
            // no cookies, no CORS; {status, headers: [[name, value]], body (text), bodyBase64 (not text), url}. For a
            // page that relays a sandboxed script's requests.
            webRequest: (given) => {
                const req = given || {};
                const headers = Object.entries(req.headers || {}).map(([name, value]) => [String(name), String(value)]);
                return ask("web_request", { method: String(req.method || "GET"), url: String(req.url || ""), headers,
                    body: req.body == null ? null : String(req.body) });
            },
            backToShell,
            requireSignIn });
        // the way back to the shell: a small button over the server's page, but in a build with a start screen (its home)
        const addButton = () => {
            if (page.home === false) return;
            if (!document.body || document.getElementById("moqui-back-to-shell")) return;
            const button = document.createElement("button");
            button.id = "moqui-back-to-shell";
            button.type = "button";
            button.title = "Back to the app";
            button.setAttribute("aria-label", "Back to the app");
            button.textContent = "⌂";
            button.style.cssText = "position:fixed;left:12px;bottom:calc(12px + env(safe-area-inset-bottom));z-index:2147483647;" +
                "width:44px;height:44px;border-radius:22px;border:none;background:rgba(25,118,210,.9);color:#fff;" +
                "font-size:22px;line-height:44px;padding:0;box-shadow:0 2px 6px rgba(0,0,0,.3);";
            button.addEventListener("click", backToShell);
            document.body.appendChild(button);
        };
        if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", addButton);
        else addButton();
        return;
    }
    window.moquiDesktop = Object.freeze({
        socket, drafts, saveFile, notify, windowSeen, clearScopes, pushDelivers: true, roomShown,
        // a room read here: its notification goes (plans/archive/Comms-Messaging.md §7.5)
        notifyClear: (tag, upTo) => invoke("notify_clear", { tag: String(tag || ""), upTo: Number(upTo) > 0 ? Math.floor(Number(upTo)) : null }),
        // the account view's notification check (§7.6): the phone's state, a fix of one item, a test through the server;
        // with the load's nonce (SEC-CLI-97)
        pushCheck: () => shellAsk("push_check"),
        pushCheckFix: (what) => shellAsk("push_check_fix", { what: String(what || "") }),
        pushTest: () => shellAsk("push_test"),
        outbox: Object.freeze(Object.assign({ unsent: () => ask("outbox_unsent") }, outbox)),
        setCounts: () => Promise.resolve(null),
        setPresence: () => Promise.resolve(null),
        openExternal: (url) => ask("open_external", { url: String(url || "") }),
        share: (opts) => {
            const given = opts && typeof opts === "object" ? opts : {};
            return ask("share_text", {
                title: given.title == null ? "" : String(given.title),
                text: given.text == null ? "" : String(given.text),
                url: given.url == null ? "" : String(given.url)
            });
        },
        openLinkSettings: () => ask("open_link_settings"),
        state: () => shellAsk("client_state"),
        deviceName: String(window.__moquiDeviceName || ""),
        signIn: (given) => shellAsk("client_sign_in", { server: String(given.server || ""), username: String(given.username || ""),
            password: String(given.password || ""), code: given.code ? String(given.code) : null,
            deviceMode: given.deviceMode ? String(given.deviceMode) : null }),
        sendCode: (given) => shellAsk("client_send_code", { server: String(given.server || ""), username: String(given.username || ""),
            password: String(given.password || ""), factor: String(given.factor || "") }),
        signOut: (forget) => shellAsk("client_sign_out", { forget: forget === true }),
        switchAccount: (id) => shellAsk("client_switch_account", { id: String(id) }),
        // the current account's mesh radio (plans/archive/Chat-Mesh.md §4.7, CM10): action status, set (setting {kind:
        // usb, ble or tcp, path (the USB device's ids, the Bluetooth address), name, host, port, background}, or null
        // for none), link, keepKey, restoreKey or devices ({kind}: the USB devices, or the Bluetooth radios a scan
        // finds); answers {status, linked, devices}
        mesh: (action, setting) => shellAsk("client_mesh", { action: String(action || "status"), setting: setting === undefined ? null : setting }),
        // the current account's local addresses for a routed network (plans/archive/Chat-Mesh.md §4.8): action status,
        // or set with addresses (host:port or host); answers {entered, announced, remembered, pinned}
        lan: (action, addresses) => shellAsk("client_lan", { action: String(action || "status"), addresses: Array.isArray(addresses) ? addresses.map(String) : null }),
        // the account menu's Updates (moqui_client_tauri::release): status, check, on or off
        release: (action) => shellAsk("client_release", { action: String(action || "status") }),
        addAccount: () => shellAsk("client_add_account"),
        requireSignIn: (options) => {
            const given = options && typeof options === "object" ? options : {};
            const returnPath = normalizeReturnPath(given.returnPath);
            if (returnPath === null) {
                return Promise.reject(new Error("Invalid returnPath: must be a same-origin relative path or hash"));
            }
            const reason = normalizeReason(given.reason);
            const detail = { reason, returnPath };
            savePendingSignIn(detail);
            if (typeof window.dispatchEvent === "function" && typeof CustomEvent === "function") {
                try { window.dispatchEvent(new CustomEvent("moqui:require-sign-in", { detail })); } catch (err) { /* ignore */ }
            }
            if (window.moquiShell && typeof window.moquiShell.requireSignIn === "function") {
                return Promise.resolve(window.moquiShell.requireSignIn(detail));
            }
            return shellAsk("client_require_sign_in", detail).catch((err) => {
                const msg = String((err && err.message) || err || "");
                if (/not found|unknown command|unrecognized/i.test(msg)) {
                    return shellAsk("client_add_account").then(() => ({ status: "shell", reason, returnPath }));
                }
                throw err;
            });
        },
        removeAccount: (id) => shellAsk("client_remove_account", { id: String(id) }),
        openRemote: (path) => shellAsk("client_open_remote", { path: String(path || "") }),
        takeOpen: () => shellAsk("client_take_open"),
        ssoProviders: (server) => shellAsk("client_sso_providers", { server: String(server || "") }),
        ssoStart: (server, authFlowId, deviceMode) => shellAsk("client_sso_start", { server: String(server || ""), authFlowId: String(authFlowId || ""),
            deviceMode: deviceMode ? String(deviceMode) : null }),
        ssoCancel: () => shellAsk("client_sso_cancel"),
        // the offline map packages on this phone (plans/archive/Maps-Offline.md §2.4): the server's list and the phone's, a
        // download (WorkManager; wifiOnly waits for Wi-Fi), its cancel, a delete and the states; never a path. A
        // package's files are read at /__moqui-app/maps/<packageId>/<path> on this origin.
        packages: Object.freeze({
            overture: (url, start, end) => shellAsk("overture_read", { url, start: start ?? null, end: end ?? null }),
            list: () => shellAsk("packages_list"),
            download: (packageId, revision, wifiOnly) => shellAsk("packages_download", { packageId: String(packageId || ""),
                revision: Number(revision), wifiOnly: wifiOnly === true }),
            cancel: (packageId) => shellAsk("packages_cancel", { packageId: String(packageId || "") }),
            remove: (packageId) => shellAsk("packages_delete", { packageId: String(packageId || "") }),
            status: () => shellAsk("packages_status"),
            // a package's Overture addresses searched by the server's matching (plans/archive/Maps-Offline.md §2.5)
            addresses: (packageId, text, options) => shellAsk("packages_addresses", { packageId: String(packageId || ""), text: String(text || ""),
                country: options && options.country ? String(options.country) : null, near: options && Array.isArray(options.near) ? options.near.map(Number) : null,
                limit: options && options.limit ? Number(options.limit) : null })
        }),
        // speech on this phone (plans/archive/Machine-Learning.md §2.10), which the shell's moqui.speech tries first: the desktop's
        // commands and shapes ({built, models}, never a path; built false in an app without the speech feature), a
        // download the person agreed to (wifiOnly: it waits for Wi-Fi or another unmetered network), its cancel and a
        // removal; a recording's text (16-bit 16 kHz mono samples in base64) and a text read aloud (a 24 kHz WAV in base64)
        speech: Object.freeze({
            models: () => shellAsk("speech_models", { action: "list" }),
            download: (id, wifiOnly) => shellAsk("speech_models", { action: "download", id: String(id || ""), wifiOnly: wifiOnly === true }),
            cancel: (id) => shellAsk("speech_models", { action: "cancel", id: String(id || "") }),
            remove: (id) => shellAsk("speech_models", { action: "remove", id: String(id || "") }),
            transcribe: (audio, language) => shellAsk("speech_transcribe", { audio: String(audio || ""), language: language ? String(language) : null }),
            speak: (text, voice) => shellAsk("speech_speak", { text: String(text || ""), voice: voice ? String(voice) : null })
        }),
        // the shell's call joined or over (WebrootCall.js): the phone's native call (MT2) is kept while it lasts
        // (leg, with joined: the page's own, which the app leaves for a page whose renderer went)
        callState: (callSessionId, state, name, leg) => shellAsk("call_state", { callSessionId: String(callSessionId || ""), state: String(state || ""),
            name: name ? String(name) : null, leg: leg ? String(leg) : null })
            .catch((err) => console.info("The call state was not told to the app", err)),
        // the call's microphone (WebrootCall.js hostStatus, plans/archive/Autofill-Tools.md §3.9): muted, push-to-talk, talking;
        // the call's notification shows Mute or Unmute by it
        callStatus: (callSessionId, status) => {
            const given = status || {};
            return shellAsk("call_status", { callSessionId: String(callSessionId || ""), muted: given.muted === true,
                pushToTalk: given.pushToTalk === true, talking: given.talking === true })
                .catch(() => null);
        },
        // whether the call screen answers this call by itself: once, for the call the user answered on the phone
        takeAnswer: (callSessionId) => shellAsk("call_take_answer", { callSessionId: String(callSessionId || "") })
            .then((taken) => taken === true, () => false),
        // the call's audio through Telecom (plans/archive/Comms-Messaging.md §8.3 item 5): {route, routes}, and the speaker
        // button's choice of a route (earpiece, speaker, wired, bluetooth); changes come by moqui.call.setHostAudio
        callAudio: () => shellAsk("call_audio").catch(() => ({ route: null, routes: [] })),
        callAudioRoute: (route) => shellAsk("call_audio_route", { route: String(route || "") }).catch(() => false),
        // screen security (Android's FLAG_SECURE) for a reason, while a view-once photo is open (plans/archive/Comms-Messaging.md §18.3
        // phase 16): whether it is on now
        // the phone's calendar app on a new event (plans/archive/Comms-Messaging.md §18.3 phase 19): whether one opened
        calendarInsert: (entry) => shellAsk("calendar_insert", { entry: entry || {} }).then((opened) => opened === true, () => false),
        // a shared file's pick in Share to (plans/archive/Autofill-Tools.md §3.12, src/share.rs): to "files", "note" or "drop";
        // the host sends the files, never the page: {kept, failed} for files, {wikiPageId, imagesKept} for a note
        shareSend: (id, to) => shellAsk("share_send", { id: Number(id), to: String(to || "") }),
        // the native screen share (plans/archive/MM-Spike.md): the system's consent and the capture (start), the screen leg's
        // offer, the media server's answer and later offers relayed by the page on its own socket, its state, and its end
        screenStart: () => shellAsk("screen_start"),
        screenOffer: (encrypted) => shellAsk("screen_offer", { encrypted: encrypted === true }),
        // an end-to-end encrypted call's screen leg key (the page's call keys make it): {kid, key (base64), useAfterMs}
        screenKey: (k) => shellAsk("screen_key", { kid: Number(k && k.kid), key: String((k && k.key) || ""),
            useAfterMs: Number((k && k.useAfterMs) || 0) }),
        screenAnswer: (sdp) => shellAsk("screen_answer", { sdp: String(sdp || "") }),
        screenRemoteOffer: (sdp) => shellAsk("screen_remote_offer", { sdp: String(sdp || "") }),
        screenStop: () => shellAsk("screen_stop"),
        screenStatus: () => shellAsk("screen_status").then((json) => JSON.parse(json)),
        secureScreen: (reason, on) => shellAsk("secure_screen", { reason: String(reason || ""), on: on === true }).then((held) => held === true, () => false),
        // the phone's dialer through the app (plans/archive/Comms-Messaging.md §9.1): whether this account has a number to call
        // from (the calling account is registered while one here has); a number waiting for the user's pick of the
        // account that calls it ({number, accounts: [{id, label}]}, or null), and the pick
        dialAccount: (canCall) => shellAsk("call_dial_account", { canCall: canCall === true })
            .catch((err) => console.info("The calling account was not told", err)),
        dialChoice: () => shellAsk("call_dial_choice").catch(() => null),
        dialFrom: (account) => shellAsk("call_dial_from", { account: String(account || "") }),
        // the phone's own contacts (§9.2), read on the phone only: a search (asks for the permission the first time) and
        // the names of numbers (never asks)
        contactsSearch: (term) => shellAsk("contacts_search", { term: String(term || "") })
            .then((list) => (Array.isArray(list) ? list : []), () => []),
        contactNames: (numbers) => shellAsk("contact_names", { numbers: (Array.isArray(numbers) ? numbers : []).map(String) })
            .then((named) => (named && typeof named === "object" && !Array.isArray(named) ? named : {}), () => ({})),
        // ... and their thumbnails as data URLs (never asks), for the avatars of phone rooms
        contactPhotos: (numbers) => shellAsk("contact_photos", { numbers: (Array.isArray(numbers) ? numbers : []).map(String) })
            .then((photos) => (photos && typeof photos === "object" && !Array.isArray(photos) ? photos : {}), () => ({})),
        // the server's contact books synced into the phone's contacts (plans/archive/Comms-Messaging2.md §4): the current account's
        // state ({available, on, lastSync, error, message}; with offer, offer true once after a sign-in), on (after
        // moqui.reauth.ensure(); {state}: on, unavailable, permissionDenied, reauthRequired, refused) and off
        contactsSyncState: (offer) => shellAsk("contacts_sync_state", { offer: offer === true }),
        contactsSyncOn: () => shellAsk("contacts_sync_enable"),
        contactsSyncOff: () => shellAsk("contacts_sync_disable"),
        // the phone APK's SIM texts and default phone app (plans/archive/Comms-Messaging2.md §2, §3; the sim-sms and sim-dialer
        // builds): each takes a plain object of arguments and answers {unavailable: true} in a build without its part.
        // state: {sms: {built, held, syncAccount, lost, otherAppInstalled, mmsMobileData}, dialer: {built, held}}, with
        // {refreshScreening: true} the Blocked list's copy fetched again first (after a block or unblock on the phone);
        // roleRequest("sms" | "dialer"): after the app's own dialog, Android's, or with {settings: true} Android's
        // default apps settings; the threads of the SIM, a page of one, a send (with files the page kept by
        // drafts.saveFile), a read (also an MMS fetched by hand, and the MMS on mobile data setting) and a delete; dial: the
        // Dialer's Call to the host first ({state: placed | goOn}); callLog: the server's page of calls merged with the
        // phone's. The page hears the host's words as moqui.sim.told(what, json).
        sim: Object.freeze({
            state: (args) => shellAsk("sim_state", { args: simArgs(args) }),
            roleRequest: (role, args) => shellAsk("sim_role_request", { args: Object.assign({}, simArgs(args), { role: String(role || "") }) }),
            syncSet: (args) => shellAsk("sim_sync_set", { args: simArgs(args) }),
            importAgain: (args) => shellAsk("sim_import", { args: simArgs(args) }),
            lines: (args) => shellAsk("sim_lines", { args: simArgs(args) }),
            threads: (args) => shellAsk("sim_threads", { args: simArgs(args) }),
            thread: (args) => shellAsk("sim_thread", { args: simArgs(args) }),
            send: (args) => shellAsk("sim_send", { args: simArgs(args) }),
            read: (args) => shellAsk("sim_read", { args: simArgs(args) }),
            remove: (args) => shellAsk("sim_delete", { args: simArgs(args) }),
            dial: (args) => shellAsk("sim_dial", { args: simArgs(args) }),
            callLog: (args) => shellAsk("sim_call_log", { args: simArgs(args) })
        })
    });
    console.info("moqui-mobile: the shell's bridge is ready");
})();
