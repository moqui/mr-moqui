/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */
/*
 * The browser terminal's store (moqui.terminal, plans/archive/Terminal-Fancy.md §9) and its views.
 *
 * Sessions are the server's: the Terminal screen opens one by a transition (open#TerminalSession), which answers its id,
 * and the socket attaches to it by that id (/termws?session=, crates/moqui-host/src/termws.rs). A session outlives the
 * page: a reload, another device or a dropped connection attaches again, saying how many of the session's bytes it
 * already has, and goes on from there or is given the session's last output again (§5.4). The page acknowledges what
 * xterm.js has drawn, so a program that writes faster than the page draws waits for it.
 *
 * A session's xterm.js instance, its socket and its element live here, not in a view (D11). A view (a pane of the
 * Terminal screen, later a floating window) puts the session's element into itself when it is mounted and takes it out
 * when it is unmounted, without disposing anything, so moving a terminal between places moves its element and nothing
 * reconnects (§9.2). Past MAX_LIVE terminals the one shown longest ago is let go here; its session goes on, and it
 * replays when it is shown again.
 *
 * A link a session writes (OSC 8) opens in a new tab when it is a web link or a path of this site. Text it copies (a
 * mouse drag, OSC 52) goes to the clipboard, or to a dialog to copy by hand where the browser refuses; not in a window
 * that watches, nor from what a window is shown again as it attaches. xterm.js and its
 * addons load on the first session. The keys of the terminal's own actions (Ctrl+Shift chords, and what the Terminal
 * screen binds in moqui.keymap) are passed over by xterm.js, so the shell's keymap gets them.
 *
 * Loaded after MoquiLib.js and before WebrootVue.qvt.js (qapps.xml) for a signed-in user when the server serves the
 * socket; its components go in moqui.qvtComponents.
 */
// hemp: webroot:outline/TerminalPage
(function (root) {
    "use strict";
    const moqui = (root.moqui = root.moqui || {});
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);
    const t = (text) => moqui.t(text);

    // The terminal's colors: the apps ask for the background (OSC 11), and xterm.js answers with these.
    const THEMES = {
        light: { background: "#ffffff", foreground: "#1f2328", cursor: "#1f2328", selectionBackground: "#b6d6fd" },
        dark: { background: "#16181d", foreground: "#e6e6e6", cursor: "#e6e6e6", selectionBackground: "#3a4a63" }
    };
    const FONT = 'ui-monospace, "Cascadia Mono", "DejaVu Sans Mono", Menlo, Consolas, monospace';
    // Named palettes for Settings (§9.6, P9), with the 16 ANSI colors; "follow" takes the app's light or dark one.
    const ansi = (colors) => {
        const names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
        const out = {};
        names.forEach((name, at) => {
            out[name] = colors[at];
            out["bright" + name.charAt(0).toUpperCase() + name.slice(1)] = colors[at + 8];
        });
        return out;
    };
    const PALETTES = {
        "solarized-dark": Object.assign({ background: "#002b36", foreground: "#93a1a1", cursor: "#93a1a1", selectionBackground: "#2e4f5a" },
            ansi(["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5",
                "#586e75", "#cb4b16", "#859900", "#b58900", "#268bd2", "#6c71c4", "#2aa198", "#fdf6e3"])),
        "solarized-light": Object.assign({ background: "#fdf6e3", foreground: "#586e75", cursor: "#586e75", selectionBackground: "#e6dfc8" },
            ansi(["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5",
                "#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3"])),
        "gruvbox-dark": Object.assign({ background: "#282828", foreground: "#ebdbb2", cursor: "#ebdbb2", selectionBackground: "#504945" },
            ansi(["#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984",
                "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2"])),
        "high-contrast": Object.assign({ background: "#000000", foreground: "#ffffff", cursor: "#ffff00", selectionBackground: "#4a4a4a" },
            ansi(["#000000", "#ff5555", "#55ff55", "#ffff55", "#5c9dff", "#ff55ff", "#55ffff", "#bbbbbb",
                "#777777", "#ff8080", "#80ff80", "#ffff80", "#8cb8ff", "#ff80ff", "#80ffff", "#ffffff"]))
    };
    const PALETTE_NAMES = { follow: "Follow the app", "solarized-dark": "Solarized dark", "solarized-light": "Solarized light",
        "gruvbox-dark": "Gruvbox dark", "high-contrast": "High contrast" };
    // Fonts offered in Settings; any CSS font list may be typed instead.
    const FONTS = ["", '"JetBrains Mono", monospace', '"Fira Code", monospace', '"Source Code Pro", monospace', '"Cascadia Mono", monospace',
        '"DejaVu Sans Mono", monospace', "Menlo, monospace", "Consolas, monospace"];
    // The page acknowledges what it drew each this many bytes (§5.4).
    const ACK_EVERY = 100000;
    // A finger held on the screen this long is a long press (tests set it).
    const PRESS = 550;
    // Live xterm.js instances kept; past it the one shown longest ago is let go (§9.2).
    const MAX_LIVE = 12;
    // A dropped connection is tried again after these waits, then each last one.
    const RETRY = [500, 1000, 2000, 5000, 10000];
    // A refusal of an attach to a command line or a shell, as the socket's close reason (crates/moqui-host/src/termws.rs).
    const REFUSALS = { reauthRequired: "Confirm it is you to open this terminal from here.", notAvailable: "This terminal is not available here." };
    const SETTINGS_PREFERENCE = "TERMINAL_CONFIG";
    const DEFAULT_SETTINGS = { fontSize: 14, fontFamily: "", scrollback: 5000, copyOnSelect: false, pasteProtection: true, opensFirst: "", bell: "visual",
        keepOnClear: true,
        notifyBlocked: true, notifyDone: false, notifyBell: false, notifyLongCommandSeconds: 0 };

    function readSettings() {
        const prefs = (moqui.config && moqui.config.preferences) || {};
        let saved = {};
        try {
            saved = prefs[SETTINGS_PREFERENCE] ? JSON.parse(prefs[SETTINGS_PREFERENCE]) : {};
        } catch (e) {
            saved = {};
        }
        return Object.assign({}, DEFAULT_SETTINGS, saved && typeof saved === "object" ? saved : {});
    }

    const state = reactive({
        // per session key, what its views show: closed with a reason, taken by another window, reconnecting, failed
        views: {},
        // the text to copy by hand: the browser refused the copy, or (asked) a program sent it with no key or mouse of the user's
        copy: { open: false, text: "", asked: false },
        // the server's sessions of this user, by id, as find#TerminalSessions lists them
        sessions: {},
        // their ids, oldest first
        order: [],
        // what the user may open from here (get#TerminalOptions)
        options: null,
        settings: readSettings(),
        loaded: false,
        // the sessions shown in a floating window, by id, and the one floated last (the quick terminal's)
        floating: {},
        lastFloat: "",
        // a session to show in a pane once the Terminal screen is there
        pendingShow: "",
        // the Settings dialog (m-terminal-settings), and the session it was opened from, if one
        settingsOpen: false,
        settingsKey: ""
    });
    // Per session key, not reactive: { key, kind, term, fit, el, socket, received, drawn, acked, opened, shown }.
    const sessions = new Map();
    let libs = null;
    let dark = null;

    function view(key) {
        // watching: this window only watches (Terminal-Fancy2 §4.4), takenAway when another window took the typing
        if (!state.views[key])
            state.views[key] = { closed: false, reason: "", failed: "", taken: false, reauth: false, reconnecting: false, searching: false,
                watching: false, takenAway: false, owner: "", away: false };
        return state.views[key];
    }

    function isDark() {
        if (dark !== null) return dark;
        const quasar = root.Quasar;
        return !!(quasar && quasar.Dark && quasar.Dark.isActive);
    }

    // Only web links and paths of this site open, in a new tab.
    function openLink(event, uri) {
        if (!/^(https?:\/\/|\/(?!\/))/i.test(uri)) return;
        const open = () => root.open(uri, "_blank", "noopener");
        if (root.moqui && root.moqui.askOutside) root.moqui.askOutside(uri, open);
        else open();
    }

    // How long after the user's mouse release or key a copy by the program counts as the user's.
    const COPY_MS = 5000;
    // The user released the mouse in the session or pressed a key there: a program may copy for a moment (a drag's
    // text, vim, tmux). Enter ends that, as what runs then may write anything; a modifier alone changes nothing.
    function onUserKey(session, event) {
        if (/^(Control|Shift|Alt|AltGraph|Meta|CapsLock)$/.test(event.key || "")) return;
        const enter = event.key === "Enter" || (event.ctrlKey && /^[jm]$/i.test(event.key || ""));
        session.copyUntil = enter ? 0 : Date.now() + COPY_MS;
    }
    function watchMouse(session) {
        session.el.addEventListener("mousedown", () => {
            // a drag may end outside the terminal
            root.addEventListener("mouseup", () => (session.copyUntil = Date.now() + COPY_MS), { capture: true, once: true });
        }, true);
    }

    // A copy from the session (a drag selects text, OSC 52 "c;<base64>"): to the clipboard shortly after the user's mouse
    // release or key there (onUserKey), on a secure page or localhost; else the dialog to copy by hand. It is
    // for the window that types: one that watches keeps its user's clipboard, and what is drawn again as a window attaches
    // was copied when it was new. No control character but a line's end and a tab goes with the text.
    function onCopy(session, data) {
        const at = data.indexOf(";");
        if (at < 0 || session.viewer || session.replaying) return true;
        let text;
        try {
            const bytes = Uint8Array.from(atob(data.slice(at + 1)), (ch) => ch.charCodeAt(0));
            text = new TextDecoder().decode(bytes);
        } catch (e) {
            return true;
        }
        text = text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/g, "");
        if (Date.now() < (session.copyUntil || 0)) copyText(text);
        else copyByHand(text, true);
        return true;
    }

    // The event a long press sends from a session's element to the view holding it.
    const LONG_PRESS = "m-terminal-long-press";

    function copyByHand(text, asked) {
        state.copy.text = text;
        state.copy.asked = !!asked;
        state.copy.open = true;
    }

    function copyText(text) {
        const byHand = () => copyByHand(text);
        if (root.navigator && root.navigator.clipboard && root.isSecureContext) root.navigator.clipboard.writeText(text).catch(byHand);
        else byHand();
    }

    function shellVm() {
        return moqui.webrootVue || {};
    }

    function socketUrl(key, observe) {
        const shell = shellVm();
        const scheme = root.location.protocol === "https:" ? "wss://" : "ws://";
        const host = shell.appHost || root.location.host;
        return scheme + host + (shell.appRootPath || "") + "/termws?session=" + encodeURIComponent(key) + (observe ? "&observe=1" : "");
    }

    // A session shared with this user that does not let them type: its windows only watch (§4.4).
    function watchOnly(key) {
        const info = state.sessions[key];
        return !!(info && info.shared && !info.write);
    }

    // A watching window shows the session at its own size, scrolled in its box, rather than fitting it.
    function sizeToSession(session, cols, rows) {
        const c = Number(cols), r = Number(rows);
        if (session.viewer && c > 0 && r > 0 && (session.term.cols !== c || session.term.rows !== r)) session.term.resize(c, r);
    }

    // ---- a recent sign-in in the Desktop and Mobile apps (§12) ----
    // Their host signs each request in by the device's key, and keeps no session to hold a sign-in in: the user confirms
    // who they are in one request (confirm#TerminalUser), which answers a ticket the opening and the socket show.
    const TICKET_MS = 4 * 60 * 1000;
    let ticket = null;
    function inApp() {
        return !!(root.moquiDesktop && typeof root.moquiDesktop.socket === "function");
    }
    function currentTicket() {
        return ticket && Date.now() < ticket.until ? ticket.value : "";
    }
    function dialogOf() {
        const vm = shellVm();
        if (vm.$q && vm.$q.dialog) return vm.$q.dialog.bind(vm.$q);
        return root.Quasar && root.Quasar.Dialog ? root.Quasar.Dialog.create.bind(root.Quasar.Dialog) : null;
    }
    function ask(title, message, type) {
        const dialog = dialogOf();
        if (!dialog) return Promise.reject({ reasonCode: "cancelled" });
        return new Promise((resolve, reject) => {
            dialog({ title, message, prompt: { model: "", type: type || "password", isValid: (value) => !!value }, cancel: true, persistent: true })
                .onOk(resolve)
                .onCancel(() => reject({ reasonCode: "cancelled" }));
        });
    }
    function confirmTicket() {
        const title = t("Confirm it is you");
        return ask(title, t("Your password, to open a terminal on this server from here")).then((password) =>
            request("confirm", { password }).then((out) => {
                if (out.ticket) return out;
                if (!out.codeNeeded) throw { reasonCode: "notConfirmed", errors: t("Not confirmed") };
                return ask(title, out.codeText || t("The code of your second factor"), "text").then((code) => request("confirm", { password, code }));
            })
        ).then((out) => {
            if (!out.ticket) throw { reasonCode: "notConfirmed", errors: t("Not confirmed") };
            ticket = { value: out.ticket, until: Date.now() + TICKET_MS };
            return ticket.value;
        });
    }

    // A transition of the Terminal screen, as JSON: {errors, reasonCode} rejects.
    function request(name, body) {
        const headers = { Accept: "application/json" };
        const init = { method: body ? "POST" : "GET", headers, credentials: "same-origin" };
        if (body) {
            headers["Content-Type"] = "application/json";
            if (moqui.sessionToken) headers["X-CSRF-Token"] = moqui.sessionToken;
            init.body = JSON.stringify(Object.assign({ moquiSessionToken: moqui.sessionToken || "" }, body));
        }
        return root.fetch((shellVm().appRootPath || "") + "/apps/Terminal/" + name, init).then((response) => {
            const token = response.headers.get("X-CSRF-Token");
            if (token && moqui.onSessionToken) moqui.onSessionToken(token);
            return response
                .json()
                .catch(() => ({}))
                .then((json) => {
                    if (!response.ok) throw { reasonCode: response.status === 401 ? "notSignedIn" : "failed", errors: (json && json.errors) || String(response.status) };
                    if (json && json.errors) throw { reasonCode: json.reasonCode || "failed", errors: json.errors };
                    return json || {};
                });
        });
    }

    // With the recent sign-in check where a refusal asks for it: moqui.reauth in a browser, a ticket in an app (§12).
    function withReauth(fn) {
        if (inApp()) {
            return Promise.resolve().then(fn).catch((err) => {
                if (!err || err.reasonCode !== "reauthRequired") throw err;
                return confirmTicket().then(() => fn());
            });
        }
        return moqui.reauth && moqui.reauth.retry ? moqui.reauth.retry(fn) : fn();
    }

    // The server closes a socket on a message over 1 MiB (termws.rs MAX_MESSAGE), so a long paste goes in pieces.
    const MAX_SEND = 256 * 1024;
    function send(session, bytes) {
        if (!session.socket || session.socket.readyState !== 1 || !session.attached) return;
        for (let from = 0; from < bytes.length; from += MAX_SEND) session.socket.send(bytes.subarray(from, from + MAX_SEND));
    }

    function control(session, message) {
        if (session.socket && session.socket.readyState === 1) session.socket.send(JSON.stringify(message));
    }

    // The attach goes out once the terminal has been fitted in a view, so the session takes the size it is shown at.
    function attach(session) {
        if (!session.opened || session.attachSent || !session.socket || session.socket.readyState !== 1) return;
        session.attachSent = true;
        control(session, {
            type: "attach", cols: session.term.cols, rows: session.term.rows, have: session.everAttached ? session.received : null,
            ticket: currentTicket() || undefined,
        });
    }

    function fit(session) {
        if (!session.fit || !session.el.isConnected || session.viewer) return;
        try {
            session.fit.fit();
        } catch (e) {
            /* not laid out yet */
        }
    }

    // What the page drew is acknowledged each ACK_EVERY bytes, and when it has drawn everything it was sent.
    function drew(session, length) {
        session.drawn += length;
        if (session.drawn - session.acked >= ACK_EVERY || session.drawn === session.received) {
            if (session.drawn - session.acked > 0) {
                session.acked = session.drawn;
                control(session, { type: "ack", count: session.drawn });
            }
        }
    }

    function notifyError(err) {
        const vm = shellVm();
        if (vm.$q && vm.$q.notify) vm.$q.notify({ type: "negative", message: (err && err.errors) || String(err) });
    }

    // What an attached window is shown again comes between the server's `attached` and its first `state` (or `ended`): over
    // once the terminal has drawn it.
    function replayed(session) {
        if (session.replaying) session.term.write("", () => { session.replaying = false; });
    }

    function onControl(session, message) {
        const info = state.sessions[session.key];
        if (message.type === "attached") {
            session.attached = true;
            session.everAttached = true;
            session.replaying = true;
            session.viewer = !!message.viewer;
            Object.assign(view(session.key), { watching: session.viewer, takenAway: false, owner: message.owner || "" });
            if (message.reset) {
                session.term.reset();
                session.received = session.drawn = session.acked = Number(message.from) || 0;
            }
            sizeToSession(session, message.cols, message.rows);
            if (!session.viewer) fit(session);
            if (info) Object.assign(info, { title: message.title, cwd: message.cwd, attached: true });
            session.visibleSent = null;
            reportView(session);
        } else if (message.type === "cleared") {
            // a thread terminal's Clear (Terminal-Fancy2 §4.7): its kept output is gone, and so is this screen's
            session.term.reset();
        } else if (message.type === "restarted") {
            // a thread terminal started again: its history comes first, then the new program
            if (info) Object.assign(info, { state: "running", exitStatus: null, reason: "" });
        } else if (message.type === "role") {
            // another window took the typing (D7): this one watches on, and offers Take it back; one whose share is to
            // watch now has nothing to take
            session.viewer = !!message.viewer;
            Object.assign(view(session.key), { watching: session.viewer,
                takenAway: session.viewer && message.reason !== "shared to watch" });
            if (!session.viewer) fit(session);
        } else if (message.type === "state") {
            replayed(session);
            sizeToSession(session, message.cols, message.rows);
            if (info && Array.isArray(message.viewers)) info.viewers = message.viewers;
            if (info && message.recording !== undefined) info.recording = !!message.recording;
            if (info) {
                info.title = message.title;
                info.cwd = message.cwd;
                info.status = message.status;
                info.statusText = message.statusText;
                info.progress = message.progress;
                if (message.unseen !== undefined) info.unseen = message.unseen;
            }
        } else if (message.type === "ended") {
            replayed(session);
            if (info) Object.assign(info, { state: "ended", exitStatus: message.status, reason: message.reason });
        }
    }

    // Whether the user sees the session (§11.1): shown in a view, in a page they look at, not in a hidden or minimized
    // window. The server tells nobody of what the user sees.
    function seen(session) {
        const doc = root.document;
        if (!doc || doc.visibilityState === "hidden" || !session.el.isConnected) return false;
        return !(session.el.closest && session.el.closest(".m-float--hidden"));
    }

    function reportView(session) {
        if (!session.attached) return;
        const visible = seen(session);
        if (session.visibleSent === visible) return;
        session.visibleSent = visible;
        control(session, { type: "view", visible });
        const info = state.sessions[session.key];
        if (visible && info) info.unseen = false;
    }

    function reportViews() {
        for (const session of sessions.values()) reportView(session);
    }

    let viewWatch = null;
    function watchViews() {
        if (viewWatch || !root.document) return;
        root.document.addEventListener("visibilitychange", reportViews);
        // a window minimized or hidden changes no event of the page's own: looked at each 2 s
        viewWatch = root.setInterval(reportViews, 2000);
    }

    // A program's clear of the screen (CSI 2 J, 3 J) in a command line or a shell, where Settings keeps the output: what
    // the screen showed scrolls off into the scrollback, which stays. A full-screen program draws in the alternate buffer,
    // and clears that as it likes.
    function onErase(session, params) {
        const keep = state.settings.keepOnClear !== false && session.term.buffer.active.type === "normal";
        if (params[0] === 3) return keep;
        if (params[0] === 2 && session.term.options.scrollOnEraseInDisplay !== keep) session.term.options.scrollOnEraseInDisplay = keep;
        return false;
    }

    // Whether the terminal is scrolled up from its end, for its views' Jump to end. xterm.js keeps the place while output
    // comes, and follows it at the end.
    function followed(session) {
        const buffer = session.term.buffer.active;
        const away = buffer.viewportY < buffer.baseY;
        const shown = state.views[session.key];
        if (shown && shown.away !== away) shown.away = away;
    }

    // A prompt's place in the scrollback (OSC 133;A, §11.2), for jumping between prompts: xterm.js passes over the
    // sequence, so the page marks the line.
    function onMark(session, data) {
        if (String(data).charAt(0) !== "A") return false;
        const marker = session.term.registerMarker(0);
        if (marker) {
            session.prompts.push(marker);
            marker.onDispose(() => {
                session.prompts = session.prompts.filter((other) => other !== marker);
            });
        }
        return false;
    }

    // Files and lines in a shell's output: `src/term/mod.rs:42`, `./a.js:3:7`, `/home/dev/x.xml:10`.
    const FILE_LINE = /(^|[\s"'(\[=])((?:\.{1,2}\/|\/|~\/)?[\w@.+-]+(?:\/[\w@.+-]+)*\.[A-Za-z0-9]{1,8}):(\d+)(?::(\d+))?/g;
    // the Dev AIDE's roots (rootId and path), asked once
    let workspaceRoots = null;
    function fileLinks(session) {
        return {
            provideLinks(y, callback) {
                const line = session.term.buffer.active.getLine(y - 1);
                if (!line) return callback(undefined);
                const text = line.translateToString(true);
                const links = [];
                FILE_LINE.lastIndex = 0;
                let match;
                while ((match = FILE_LINE.exec(text))) {
                    const start = match.index + match[1].length;
                    const whole = match[0].slice(match[1].length);
                    const [file, lineNo] = [match[2], Number(match[3])];
                    links.push({ text: whole, range: { start: { x: start + 1, y }, end: { x: start + whole.length, y } },
                        activate: () => openFile(session, file, lineNo) });
                }
                callback(links.length ? links : undefined);
            }
        };
    }
    function openFile(session, file, line) {
        const info = state.sessions[session.key] || {};
        const home = (root.moqui && moqui.config && moqui.config.homeDir) || "";
        let path = file;
        if (path.startsWith("~/") && home) path = home + path.slice(1);
        else if (!path.startsWith("/") && info.cwd) path = info.cwd.replace(/\/$/, "") + "/" + path.replace(/^\.\//, "");
        const shell = shellVm();
        const rootsOf = workspaceRoots || root.fetch((shell.appRootPath || "") + "/apps/dev/Workspace/roots", { credentials: "same-origin", headers: { Accept: "application/json" } })
            .then((response) => (response.ok ? response.json() : {}))
            .then((out) => (out && out.roots) || [], () => []);
        workspaceRoots = rootsOf;
        rootsOf.then((roots) => {
            const found = roots
                .filter((one) => one && one.path && (path === one.path || path.startsWith(one.path.replace(/\/$/, "") + "/")))
                .sort((a, b) => b.path.length - a.path.length)[0];
            if (!found) {
                notifyError({ errors: t("This file is in none of the Workspace's roots: ") + path });
                return;
            }
            const relative = path.slice(found.path.replace(/\/$/, "").length + 1);
            const url = "/qapps/dev/Workspace?rootId=" + encodeURIComponent(found.id) + "&path=" + encodeURIComponent(relative) + "&line=" + line;
            if (shell.setUrl) shell.setUrl((shell.appRootPath || "") + url);
            else root.open(url, "_blank", "noopener");
        });
    }

    // The bell (§9.6): a flash of the terminal, a sound, or nothing.
    let bellAudio = null;
    function onBell(session) {
        const bell = state.settings.bell || "visual";
        if (bell === "visual") {
            session.el.classList.add("m-terminal-bell");
            root.setTimeout(() => session.el.classList.remove("m-terminal-bell"), 150);
        } else if (bell === "sound" && root.AudioContext) {
            try {
                bellAudio = bellAudio || new root.AudioContext();
                const tone = bellAudio.createOscillator();
                const gain = bellAudio.createGain();
                gain.gain.value = 0.05;
                tone.frequency.value = 880;
                tone.connect(gain).connect(bellAudio.destination);
                tone.start();
                tone.stop(bellAudio.currentTime + 0.08);
            } catch (e) {
                /* no sound */
            }
        }
    }

    // A phone's key bar (§12): Ctrl makes the next letter its control character, Alt sends ESC before it; each once.
    function applyModifiers(session, data) {
        const mods = session.mods || {};
        if (!mods.ctrl && !mods.alt) return data;
        let text = data;
        if (mods.ctrl && text.length === 1) {
            const code = text.toUpperCase().charCodeAt(0);
            if (code >= 64 && code <= 95) text = String.fromCharCode(code - 64);
            else if (text === " ") text = "\x00";
        }
        if (mods.alt) text = "\x1b" + text;
        session.mods = { ctrl: false, alt: false };
        state.modsChanged = (state.modsChanged || 0) + 1;
        return text;
    }

    // Touch (§12): two fingers pinch the font size; a long press selects the line under it and asks its view for the menu
    // there (LONG_PRESS, on the element) without copying it: Copy in the menu is the tap a clipboard write wants.
    function touchGestures(session) {
        const el = session.el;
        let pinch = null;
        let press = null;
        const distance = (touches) => Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY);
        el.addEventListener("touchstart", (event) => {
            if (event.touches.length === 2) {
                clearTimeout(press);
                pinch = { from: distance(event.touches), size: session.term.options.fontSize };
            } else if (event.touches.length === 1) {
                const touch = event.touches[0];
                press = root.setTimeout(() => {
                    const rect = el.getBoundingClientRect();
                    const row = Math.floor(((touch.clientY - rect.top) / rect.height) * session.term.rows);
                    const line = session.term.buffer.active.viewportY + Math.max(0, Math.min(session.term.rows - 1, row));
                    session.term.selectLines(line, line);
                    el.dispatchEvent(new root.CustomEvent(LONG_PRESS, { bubbles: true, detail: { clientX: touch.clientX, clientY: touch.clientY } }));
                }, terminal.PRESS);
            }
        }, { passive: true });
        el.addEventListener("touchmove", (event) => {
            clearTimeout(press);
            if (pinch && event.touches.length === 2) {
                const size = Math.round(Math.max(8, Math.min(32, (pinch.size * distance(event.touches)) / pinch.from)));
                if (size !== session.term.options.fontSize) {
                    session.term.options.fontSize = size;
                    fit(session);
                }
            }
        }, { passive: true });
        el.addEventListener("touchend", () => {
            clearTimeout(press);
            pinch = null;
        }, { passive: true });
    }

    // The terminal's colors: a named palette of the user's, else the app's light or dark one.
    function themeOf() {
        return PALETTES[state.settings.palette] || (isDark() ? THEMES.dark : THEMES.light);
    }

    // The settings a terminal takes from the user's preferences.
    function termOptions(kind) {
        const settings = state.settings;
        return {
            fontFamily: settings.fontFamily || FONT,
            fontSize: Number(settings.fontSize) || 14,
            // the apps draw their own screen and keep no scrollback; a shell keeps what scrolled off (§9.4)
            scrollback: kind === "apps" ? 0 : Math.max(0, Number(settings.scrollback) || 0)
        };
    }

    // A key the Terminal screen binds while it is shown, with the user's own keys for its actions (KEYMAP): Ctrl+PgUp and
    // PgDn in the desktop app. A chord of two keys and a typed letter stay the program's.
    function isScreenKey(event) {
        const keymap = moqui.keymap;
        if (!keymap || !keymap.active) return false;
        return keymap.active().some((entry) => entry.scope === "terminal" && entry.steps.length === 1 &&
            !keymap.isTyped(entry.steps[0]) && keymap.matches(entry.steps[0], event));
    }

    // The keys of the terminal's own actions: xterm.js passes them over, and the shell's keymap acts on them. Copy and
    // paste (Ctrl+Shift+C, V) stay the terminal's.
    function isOwnKey(event) {
        // the quick terminal's key (Ctrl+`) shows and hides it from inside it too
        if (event.ctrlKey && !event.altKey && !event.metaKey && event.key === "`") return true;
        if (isScreenKey(event)) return true;
        if (!event.ctrlKey || !event.shiftKey || event.altKey || event.metaKey) return false;
        const key = String(event.key || "").toLowerCase();
        return key !== "c" && key !== "v" && key !== "shift" && key !== "control";
    }

    // ---- floating terminals (§10.4) ----
    const FLOAT = "terminal";
    // this browser has had a terminal: a load restores floating terminals only then, so a user who never opens one costs no
    // request (§9.1)
    const USED_KEY = "moqui.terminal.used";
    // a session's status as a Quasar color, for a window's dot
    const DOT_COLORS = { working: "info", blocked: "warning", done: "positive", error: "negative", ended: "grey-6" };
    const scoped = (key) => (moqui.scopedKey ? moqui.scopedKey(key) : key);

    function usedHere() {
        try {
            return !!root.localStorage.getItem(scoped(USED_KEY)) || !!root.localStorage.getItem(scoped("moqui.terminal.layout"));
        } catch (e) {
            return false;
        }
    }

    function markUsed() {
        try {
            root.localStorage.setItem(scoped(USED_KEY), "1");
        } catch (e) {
            /* storage refused: a load does not restore floating terminals */
        }
    }

    function statusOf(info) {
        if (!info) return "idle";
        if (info.state === "ended") return "ended";
        return info.status || "idle";
    }

    function registerFloat() {
        const floats = moqui.floats;
        if (!floats || floats.kinds[FLOAT]) return;
        floats.register(FLOAT, {
            title: (key) => ((state.sessions[key] && state.sessions[key].title) || t("Terminal")) + (state.sessions[key] && state.sessions[key].recording ? " · REC" : ""),
            icon: "sym_o_terminal",
            dot: (key) => DOT_COLORS[statusOf(state.sessions[key])] || "",
            defaultSize: { w: 760, h: 440 },
            minSize: { w: 320, h: 180 },
            place: "right",
            // never in Assist's reach (D18)
            inReach: false,
            gatherLabel: t("Gather terminals"),
            actions: (key) => [
                { id: "settings", icon: "sym_o_settings", label: t("Terminal settings"), run: () => terminal.openSettings(key) },
                { id: "popout", icon: "sym_o_open_in_new", label: t("Pop out"), run: () => terminal.popOut(key) },
                { id: "end", icon: "sym_o_power_settings_new", label: t("End session"), run: () => terminal.endFloating(key) }
            ],
            // shown: its view (m-terminal-floats) starts the terminal there if it was not (a chip of a session attached
            // elsewhere takes it here)
            focus: (key) => {
                terminal.showFloating(key);
                return true;
            },
            // on the Terminal screen, dropped on its tab strip it docks into a pane; elsewhere it has no home to drag to
            home: () => {
                const el = terminal.workspace && terminal.workspace.$el;
                const strip = el && el.querySelector ? el.querySelector(".m-terminal-strip") : null;
                if (!strip) return null;
                const box = strip.getBoundingClientRect();
                return { rect: { x: box.left, y: box.top, w: box.width, h: box.height } };
            },
            // its view leaves with the window, and takes the element with it
            dock: (shown, key) => {
                delete state.floating[key];
                if (state.lastFloat === key) state.lastFloat = "";
                if (shown) terminal.showInScreen(key);
            }
        });
    }

    const terminal = {
        state,
        THEMES,
        PALETTES,
        PALETTE_NAMES,
        FONTS,
        ACK_EVERY,
        PRESS,
        MAX_LIVE,
        request,

        // xterm.js and its addons, once.
        loadLibs() {
            if (!libs) {
                moqui.loadStylesheet("/libs/xterm/xterm.css");
                // the addons that only add (search, plain URLs as links, wide characters) do not stop a terminal that lacks them
                const optional = (src, check) => moqui.loadScript(src, null, check).catch(() => null);
                libs = Promise.all([
                    moqui.loadScript("/libs/xterm/xterm.js", null, () => !!root.Terminal),
                    moqui.loadScript("/libs/xterm/addon-fit.js", null, () => !!root.FitAddon),
                    optional("/libs/xterm/addon-search.js", () => !!root.SearchAddon),
                    optional("/libs/xterm/addon-web-links.js", () => !!root.WebLinksAddon),
                    optional("/libs/xterm/addon-unicode11.js", () => !!root.Unicode11Addon)
                ]).catch((err) => {
                    libs = null;
                    throw err;
                });
            }
            return libs;
        },

        // ---- the server's sessions ----

        // The user's sessions and what they may open, from the server.
        refresh() {
            return Promise.all([request("sessions"), state.options ? null : request("options")]).then(([listed, options]) => {
                if (options && options.options) state.options = options.options;
                const next = {};
                const order = [];
                for (const session of (listed && listed.sessions) || []) {
                    next[session.id] = Object.assign(state.sessions[session.id] || {}, session);
                    order.push(session.id);
                }
                state.sessions = next;
                state.order = order;
                state.loaded = true;
                return order;
            });
        },

        // Open a session: kind apps, command or host, with a host profile; answers its id.
        open(kind, options) {
            const opts = options || {};
            const body = { kind: kind || "apps", cols: opts.cols || 100, rows: opts.rows || 30 };
            for (const name of ["profileName", "directory", "title"]) if (opts[name]) body[name] = opts[name];
            if (opts.resume) body.resume = "true";
            return withReauth(() => request("open", Object.assign({}, body, currentTicket() ? { ticket: currentTicket() } : {}))).then((out) => {
                markUsed();
                const session = out.session || { id: out.sessionId, kind: body.kind };
                state.sessions[session.id] = session;
                if (!state.order.includes(session.id)) state.order.push(session.id);
                return session.id;
            });
        },

        rename(id, title) {
            return request("rename", { sessionId: id, title: title || "" }).then((out) => {
                if (out.session && state.sessions[id]) Object.assign(state.sessions[id], out.session);
            });
        },

        // End the session on the server, and its terminal here.
        close(id) {
            return request("close", { sessionId: id }).then(() => {
                const info = state.sessions[id];
                if (info) info.state = "ended";
            });
        },

        // Let go of an ended session's listing here; the server drops it in its own time.
        forget(id) {
            terminal.end(id);
            delete state.sessions[id];
            state.order = state.order.filter((other) => other !== id);
        },

        // The Settings dialog, with what acts on the session `key` alone when it is opened from one.
        openSettings(key) {
            state.settingsKey = key || "";
            state.settingsOpen = true;
            if (!state.options) terminal.refresh().catch(() => {});
        },

        // What the user may open, for the New menu and Settings' Opens first.
        choices() {
            const options = state.options || {};
            const kinds = options.kinds || ["apps"];
            const out = [];
            if (kinds.includes("command")) out.push({ key: "command", kind: "command", label: t("Command line"), icon: "sym_o_terminal" });
            out.push({ key: "apps", kind: "apps", label: t("Apps"), icon: "sym_o_apps" });
            if (kinds.includes("host"))
                for (const profile of options.profiles || [])
                    out.push({ key: "host-" + profile.name, kind: "host", profile: profile.name, label: profile.title || profile.name, icon: "sym_o_computer" });
            return out;
        },

        saveSettings(changes) {
            Object.assign(state.settings, changes || {});
            for (const session of sessions.values()) {
                const options = termOptions(session.kind);
                session.term.options.fontFamily = options.fontFamily;
                session.term.options.fontSize = options.fontSize;
                session.term.options.theme = themeOf();
                // the apps ask again for the background, so their own colors follow it
                if (session.kind === "apps") session.term.write("\x1b]11;?\x1b\\");
                if (session.kind !== "apps") session.term.options.scrollback = options.scrollback;
                fit(session);
            }
            const vm = shellVm();
            if (vm.setPreference) vm.setPreference(SETTINGS_PREFERENCE, JSON.stringify(state.settings));
        },

        // ---- terminals on this page ----

        session(key) {
            return sessions.get(key) || null;
        },

        // The session `key`: its terminal made and its socket opened the first time. A view calls this when mounted.
        start(key, options) {
            view(key);
            const known = sessions.get(key);
            if (known) return Promise.resolve(known);
            return terminal.loadLibs().then(
                () => sessions.get(key) || terminal.create(key, options),
                (err) => {
                    view(key).failed = t("The terminal could not load.");
                    throw err;
                }
            );
        },

        // A new terminal and element for the session `key`, and its socket unless `options.connect` is false (a test,
        // which may also take what it sends with `options.send`).
        create(key, options) {
            const opts = options || {};
            const info = state.sessions[key];
            const kind = opts.kind || (info && info.kind) || "apps";
            const el = root.document.createElement("div");
            el.className = "m-terminal-screen";
            // never in Assist's reach (plans/archive/Terminal-Fancy.md D18): an agent does not type into a shell
            // through the page
            el.setAttribute("data-assist-self", "terminal");
            el.style.cssText = "width: 100%; height: 100%; overflow: hidden";
            const term = new root.Terminal(
                Object.assign(
                    {
                        cursorBlink: false,
                        macOptionIsMeta: true,
                        // Muted text, frame titles and application theme overrides still need to be readable on this background.
                        minimumContrastRatio: 4.5,
                        theme: themeOf(),
                        linkHandler: { activate: openLink },
                        // the unicode11 addon's widths are a proposed API
                        allowProposedApi: true
                    },
                    termOptions(kind)
                )
            );
            const fitAddon = new root.FitAddon.FitAddon();
            term.loadAddon(fitAddon);
            const session = { key, kind, term, fit: fitAddon, el, socket: null, received: 0, drawn: 0, acked: 0, opened: false, shown: Date.now(), retries: 0, prompts: [] };
            sessions.set(key, session);
            term.parser.registerOscHandler(133, (data) => onMark(session, data));
            if (kind !== "apps") term.parser.registerCsiHandler({ final: "J" }, (params) => onErase(session, params));
            term.onRender(() => followed(session));
            // a file and line in the output of a shell (path:line) opens in the Dev AIDE's Workspace (P9)
            if (kind !== "apps" && term.registerLinkProvider) term.registerLinkProvider(fileLinks(session));
            term.onBell(() => onBell(session));
            watchViews();
            // wide characters and emoji at their width, plain URLs as links, and search (§9.4)
            if (root.Unicode11Addon) {
                term.loadAddon(new root.Unicode11Addon.Unicode11Addon());
                term.unicode.activeVersion = "11";
            }
            if (root.WebLinksAddon) term.loadAddon(new root.WebLinksAddon.WebLinksAddon(openLink));
            if (root.SearchAddon) {
                session.search = new root.SearchAddon.SearchAddon();
                term.loadAddon(session.search);
            }
            term.parser.registerOscHandler(52, (data) => onCopy(session, data));
            watchMouse(session);
            term.attachCustomKeyEventHandler((event) => {
                if (event.type === "keydown") onUserKey(session, event);
                // copy and paste (§9.5): Ctrl+Shift+C copies a selection, Ctrl+Shift+V pastes; the program gets neither
                if (event.type === "keydown" && event.ctrlKey && event.shiftKey && !event.altKey && !event.metaKey) {
                    const letter = String(event.key || "").toLowerCase();
                    if (letter === "c") {
                        if (term.hasSelection()) copyText(term.getSelection());
                        return false;
                    }
                    if (letter === "v") {
                        terminal.pasteFromClipboard(key);
                        return false;
                    }
                }
                return !isOwnKey(event);
            });
            // copy on select, where the clipboard takes it without asking (§9.5)
            term.onSelectionChange(() => {
                if (state.settings.copyOnSelect && term.hasSelection() && root.navigator && root.navigator.clipboard && root.isSecureContext)
                    root.navigator.clipboard.writeText(term.getSelection()).catch(() => {});
            });
            // a paste goes through paste protection first
            el.addEventListener("paste", (event) => {
                const text = event.clipboardData && event.clipboardData.getData("text/plain");
                event.preventDefault();
                event.stopPropagation();
                if (text) terminal.paste(key, text);
            }, true);
            const encoder = new TextEncoder();
            const out = opts.send || ((bytes) => send(session, bytes));
            // what a watching window types goes nowhere (the server drops it too)
            session.out = (data) => (session.viewer ? undefined : out(encoder.encode(data)));
            // the key bar's Ctrl and Alt (§12) apply to the next key typed
            term.onData((data) => session.out(applyModifiers(session, data)));
            touchGestures(session);
            // the bytes of a mouse report in the X10 encoding, one per character
            term.onBinary((data) => out(Uint8Array.from(data, (ch) => ch.charCodeAt(0) & 0xff)));
            term.onResize(({ cols, rows }) => {
                if (session.attached) control(session, { type: "resize", cols, rows });
            });
            session.observer = new ResizeObserver(() => fit(session));
            session.observer.observe(el);
            if (opts.connect !== false) terminal.connect(key);
            terminal.letGoOldest();
            return session;
        },

        // The last `lines` lines of the session `key`'s screen, read on the server (get#TerminalScreen, Terminal-Fancy2
        // §4.2): the session list's preview. None for an apps session, which keeps no screen, or when the read fails.
        preview(key, lines) {
            const info = state.sessions[key];
            if (!info || info.kind === "apps") return Promise.resolve([]);
            const query = "?sessionId=" + encodeURIComponent(key) + "&scope=last&lines=" + (lines || 3);
            return request("screen" + query).then((out) => (Array.isArray(out.lines) ? out.lines : []), () => []);
        },

        // Past MAX_LIVE terminals, the one shown longest ago that no view holds is let go; its session goes on.
        letGoOldest() {
            if (sessions.size <= MAX_LIVE) return;
            let oldest = null;
            for (const session of sessions.values()) {
                if (session.el.isConnected) continue;
                if (!oldest || session.shown < oldest.shown) oldest = session;
            }
            if (oldest) terminal.end(oldest.key);
        },

        // Put the session's element into `container` and open its terminal there the first time (xterm.js measures the
        // font in the page); its scroll and screen are kept.
        attach(key, container) {
            const session = sessions.get(key);
            if (!session || !container) return;
            if (session.el.parentNode !== container) container.appendChild(session.el);
            session.shown = Date.now();
            if (!session.opened) {
                session.term.open(session.el);
                session.opened = true;
            }
            fit(session);
            attach(session);
            reportView(session);
        },

        // Take the session's element out of `container`, if it is there; nothing is disposed.
        detach(key, container) {
            const session = sessions.get(key);
            if (session && session.el.parentNode && (!container || session.el.parentNode === container)) {
                session.shown = Date.now();
                session.el.parentNode.removeChild(session.el);
                reportView(session);
            }
        },

        // Scroll to the prompt before (or after) the top of the view (§11.2).
        jumpPrompt(key, back) {
            const session = sessions.get(key);
            if (!session || !session.prompts.length) return false;
            const top = session.term.buffer.active.viewportY;
            const lines = session.prompts.map((marker) => marker.line).filter((line) => line >= 0).sort((a, b) => a - b);
            const target = back ? lines.filter((line) => line < top).pop() : lines.find((line) => line > top);
            if (target === undefined) {
                if (!back) session.term.scrollToBottom();
                return false;
            }
            session.term.scrollToLine(target);
            return true;
        },

        // A session's own notify setting, cycled: default (the user's settings), all, off.
        cycleNotify(id) {
            const info = state.sessions[id];
            return terminal.setNotify(id, { default: "all", all: "off", off: "default" }[(info && info.notify) || "default"]);
        },
        setNotify(id, notify) {
            return request("rename", { sessionId: id, notify }).then((out) => {
                if (out.session && state.sessions[id]) Object.assign(state.sessions[id], out.session);
            });
        },

        focus(key) {
            const session = sessions.get(key);
            if (session) session.term.focus();
        },

        // Paste `text` into the session. Several lines into a host session whose program has not asked for bracketed
        // paste (a shell would run each line) ask first, unless the user turned paste protection off (§9.5).
        paste(key, text) {
            const session = sessions.get(key);
            if (!session) return;
            const lines = String(text).split(/\r\n|\r|\n/);
            const risky = session.kind === "host" && state.settings.pasteProtection && lines.length > 1 && !session.term.modes.bracketedPasteMode;
            if (!risky) {
                session.term.paste(text);
                return;
            }
            const vm = shellVm();
            const dialog = vm.$q && vm.$q.dialog ? vm.$q.dialog.bind(vm.$q) : root.Quasar && root.Quasar.Dialog ? root.Quasar.Dialog.create.bind(root.Quasar.Dialog) : null;
            if (!dialog) {
                session.term.paste(text);
                return;
            }
            const shown = lines.slice(0, 6).join("\n") + (lines.length > 6 ? "\n…" : "");
            dialog({ title: t("Paste several lines?"), message: t("The program may run each line as a command:") + "\n\n" + shown,
                style: "white-space: pre-wrap", cancel: true, ok: { label: t("Paste"), color: "primary", unelevated: true } })
                .onOk(() => session.term.paste(text))
                .onDismiss(() => session.term.focus());
        },

        pasteFromClipboard(key) {
            if (!root.navigator || !root.navigator.clipboard || !root.navigator.clipboard.readText) return;
            root.navigator.clipboard.readText().then((text) => { if (text) terminal.paste(key, text); }, () => {});
        },

        // The find bar of the session's views.
        openSearch(key) {
            view(key).searching = true;
        },

        copySelection(key) {
            const session = sessions.get(key);
            if (session && session.term.hasSelection()) copyText(session.term.getSelection());
        },

        selectAll(key) {
            const session = sessions.get(key);
            if (session) session.term.selectAll();
        },

        // Clear what scrolled off the screen.
        clearScrollback(key) {
            const session = sessions.get(key);
            if (session) session.term.clear();
        },

        // To the end of the output, which the terminal then follows again.
        jumpToEnd(key) {
            const session = sessions.get(key);
            if (!session) return;
            session.term.scrollToBottom();
            session.term.focus();
        },

        // Find `text` in the session's scrollback, after (or before, `back`) the last match.
        find(key, text, back) {
            const session = sessions.get(key);
            if (!session || !session.search || !text) return false;
            const options = { caseSensitive: false, decorations: { matchOverviewRuler: "#888888", activeMatchColorOverviewRuler: "#ffaa00", activeMatchBackground: "#ffaa0080" } };
            return back ? session.search.findPrevious(text, options) : session.search.findNext(text, options);
        },

        endFind(key) {
            const session = sessions.get(key);
            if (session && session.search) session.search.clearDecorations();
            if (session) session.term.focus();
        },

        fit(key) {
            const session = sessions.get(key);
            if (session) fit(session);
        },

        // Attach to the session: a new socket that says how far this page got. `options.observe` watches only; a
        // session shared to watch always does.
        connect(key, options) {
            const session = sessions.get(key);
            if (!session) return;
            if (options && options.observe !== undefined) session.observe = !!options.observe;
            const observe = !!session.observe || watchOnly(key);
            const shown = view(key);
            Object.assign(shown, { closed: false, reason: "", taken: false, reauth: false, reconnecting: false });
            clearTimeout(session.retryTimer);
            if (session.socket) {
                session.socket.onclose = null;
                session.socket.close();
            }
            session.attached = false;
            session.attachSent = false;
            // the host's socket in a desktop client (moqui.openSocket); readyState 1 is open in either
            const socket = moqui.openSocket(socketUrl(key, observe));
            socket.binaryType = "arraybuffer";
            socket.onopen = () => {
                session.retries = 0;
                fit(session);
                attach(session);
            };
            socket.onmessage = (event) => {
                if (event.data instanceof ArrayBuffer) {
                    const bytes = new Uint8Array(event.data);
                    session.received += bytes.length;
                    session.term.write(bytes, () => drew(session, bytes.length));
                } else if (typeof event.data === "string") {
                    let message = null;
                    try {
                        message = JSON.parse(event.data);
                    } catch (e) {
                        message = null;
                    }
                    if (message) onControl(session, message);
                }
            };
            socket.onclose = (event) => {
                if (session.socket !== socket) return;
                session.attached = false;
                const reason = event.reason || "";
                const info = state.sessions[key];
                const ended = info && info.state === "ended";
                // a connection that dropped, with no reason from the server, attaches again and goes on (§5.4)
                if (!reason && !ended && !session.disposed) {
                    shown.reconnecting = true;
                    const wait = RETRY[Math.min(session.retries, RETRY.length - 1)];
                    session.retries += 1;
                    session.retryTimer = setTimeout(() => {
                        if (!session.disposed && session.socket === socket) terminal.connect(key);
                    }, wait);
                    return;
                }
                shown.closed = true;
                shown.taken = reason === "opened elsewhere";
                shown.reauth = reason === "reauthRequired";
                shown.reason = shown.taken ? t("This terminal was opened in another window.")
                    : REFUSALS[reason] ? t(REFUSALS[reason]) : reason || t("The terminal session ended.");
                if (reason === "no such terminal session" && info) info.state = "ended";
            };
            session.socket = socket;
        },

        // Start or stop recording the session (Terminal-Fancy2 §4.5): what it shows, never what is typed.
        setRecording(key, on) {
            return request("rename", { sessionId: key, record: on ? "Y" : "N" })
                .then((out) => {
                    if (out.session && state.sessions[key]) Object.assign(state.sessions[key], { recording: !!out.session.recording, recordingForced: !!out.session.recordingForced });
                })
                .catch(notifyError);
        },

        // The user's recordings, newest first.
        recordings() {
            return request("recordings").then((out) => (Array.isArray(out.recordings) ? out.recordings : []));
        },

        // Where a recording's asciicast file is: inline for the player, or to download.
        recordingUrl(recordingId, download) {
            return (shellVm().appRootPath || "") + "/apps/Terminal/recording?recordingId=" + encodeURIComponent(recordingId) + (download ? "&download=true" : "");
        },

        // This window types again: it attaches as the one that types, and the window that typed watches (D7).
        takeBack(key) {
            terminal.connect(key, { observe: false });
        },

        // Share the session with another user (§4.4): to watch it, or to type in it too.
        share(key) {
            const dialog = dialogOf();
            if (!dialog) return Promise.resolve(null);
            return ask(t("Share this session"), t("The username of who may watch it"), "text")
                .then((username) =>
                    new Promise((resolve) =>
                        dialog({ title: t("Share this session"), message: t("May they type in it too? Only a user with its permission may."),
                            ok: t("Let them type"), cancel: t("Watch only"), persistent: true })
                            .onOk(() => resolve({ username, write: "Y" }))
                            .onCancel(() => resolve({ username, write: "N" }))
                    )
                )
                .then((asked) => request("share", { sessionId: key, username: asked.username, write: asked.write }))
                .then((out) => {
                    if (out.session && state.sessions[key]) Object.assign(state.sessions[key], { shares: out.session.shares || [] });
                    return out;
                })
                .catch((err) => {
                    if (!err || err.reasonCode !== "cancelled") notifyError(err);
                });
        },

        // Take a user's share of the session back: their windows on it are let go.
        revoke(key, userId) {
            return request("revoke", { sessionId: key, userId })
                .then((out) => {
                    if (out.session && state.sessions[key]) Object.assign(state.sessions[key], { shares: out.session.shares || [] });
                })
                .catch(notifyError);
        },

        // Let go of the session's terminal here: its socket closed, its terminal disposed. The session goes on.
        end(key) {
            const session = sessions.get(key);
            if (!session) return;
            sessions.delete(key);
            session.disposed = true;
            clearTimeout(session.retryTimer);
            if (session.socket) {
                session.socket.onclose = null;
                session.socket.close();
            }
            if (session.observer) session.observer.disconnect();
            terminal.detach(key);
            session.term.dispose();
            delete state.views[key];
        },

        // The app's light or dark mode, to every terminal. An apps session is asked again for its background: xterm's
        // OSC 11 reply goes to the session over onData, and it changes its palette without losing its place.
        setDark(value) {
            if (dark === !!value) return;
            dark = !!value;
            for (const session of sessions.values()) {
                session.term.options.theme = themeOf();
                if (session.kind === "apps") session.term.write("\x1b]11;?\x1b\\");
            }
        },

        isOwnKey,
        copyText,
        applyModifiers,

        // A key of the phone's key bar (§12): its bytes to the session, or Ctrl and Alt for the next key.
        key(key, name) {
            const session = sessions.get(key);
            if (!session) return;
            if (name === "ctrl" || name === "alt") {
                session.mods = Object.assign({ ctrl: false, alt: false }, session.mods);
                session.mods[name] = !session.mods[name];
                state.modsChanged = (state.modsChanged || 0) + 1;
                session.term.focus();
                return;
            }
            // the arrows as the program asked for them: application cursor keys (ESC O) or normal (ESC [)
            const app = session.term.modes.applicationCursorKeysMode;
            const arrows = { up: "A", down: "B", right: "C", left: "D" };
            const bytes = arrows[name] ? "\x1b" + (app ? "O" : "[") + arrows[name] : { esc: "\x1b", tab: "\t" }[name] || name;
            session.copyUntil = Date.now() + COPY_MS;
            session.out(applyModifiers(session, bytes));
            session.term.focus();
        },
        mods(key) {
            const session = sessions.get(key);
            return (session && session.mods) || { ctrl: false, alt: false };
        },

        // ---- floating terminals ----

        // The shell's start: the float kind, the quick terminal's key, and the floating terminals of the last visit back.
        startShell(vm) {
            registerFloat();
            // a session that wants its user (a notification of the TerminalAttention topic): the list and the header count
            if (vm && vm.notificationClient && !terminal.attentionOff)
                terminal.attentionOff = vm.notificationClient.registerListener("TerminalAttention", () => terminal.refresh().catch(() => {}));
            if (moqui.keymap && moqui.keymap.registerScope && !terminal.keysOff)
                terminal.keysOff = moqui.keymap.registerScope("global", [
                    { keys: "Ctrl+`", action: "terminalToggle", label: t("Show or hide the quick terminal"), run: () => terminal.toggleQuick() }
                ]);
            if (usedHere()) terminal.restoreFloating();
            terminal.registerPaletteActions();
        },

        // The terminal's actions in the command palette (P9): a new session, the quick terminal, and the windows.
        registerPaletteActions() {
            const palette = moqui.shellPalette;
            if (!palette || !palette.registerActions || terminal.paletteOff) return;
            terminal.paletteOff = palette.registerActions("terminal", () => {
                const kinds = (state.options && state.options.kinds) || ["apps"];
                const opening = (kind, profile, title) => ({ title, subtitle: t("Terminal"), icon: "sym_o_terminal",
                    run: () => terminal.open(kind, { profileName: profile }).then((id) => terminal.showSomewhere(id), (err) => notifyError(err)) });
                const rows = [];
                if (kinds.includes("command")) rows.push(opening("command", "", t("New command line")));
                rows.push(opening("apps", "", t("New terminal of the apps")));
                if (kinds.includes("host")) rows.push(opening("host", "shell", t("New shell on the server")));
                rows.push({ title: t("Show or hide the quick terminal"), subtitle: "Ctrl+`", icon: "sym_o_terminal", run: () => terminal.toggleQuick() });
                rows.push({ title: t("Open the Terminal"), icon: "sym_o_terminal", run: () => terminal.showInScreen("") });
                if (moqui.floats) {
                    rows.push({ title: t("Gather terminals"), subtitle: t("Windows"), icon: "sym_o_dock_to_right", run: () => moqui.floats.arrange("gather", FLOAT) });
                    rows.push({ title: t("Tile windows"), subtitle: t("Windows"), icon: "sym_o_grid_view", run: () => moqui.floats.arrange("tile") });
                    rows.push({ title: t("Cascade windows"), subtitle: t("Windows"), icon: "sym_o_stacks", run: () => moqui.floats.arrange("cascade") });
                }
                return rows;
            });
        },

        // A new session shown floating where windows float, else in the Terminal screen.
        showSomewhere(id) {
            if (moqui.floats && moqui.floats.canFloat()) terminal.float(id);
            else terminal.showInScreen(id);
        },

        // The floating terminals of the last visit, as they were: one attached in another window comes back as a chip, and
        // takes the session here only when it is shown (§10.9).
        restoreFloating() {
            const floats = moqui.floats;
            return terminal.refresh().then(() => {
                if (!floats) return;
                floats.load();
                const keys = Object.keys(floats.restoring || {})
                    .filter((pk) => pk.startsWith(FLOAT + "|"))
                    .map((pk) => pk.slice(FLOAT.length + 1));
                for (const key of keys) {
                    const info = state.sessions[key];
                    if (!info || info.state === "ended") continue;
                    if (info.attached) {
                        const id = floats.open(FLOAT, key, { restore: true });
                        if (id) {
                            state.floating[key] = true;
                            floats.minimize(id);
                        }
                    } else {
                        terminal.float(key, { restore: true });
                    }
                }
            }, () => {});
        },

        // Show the session `key` in a floating window, which holds its whole view (m-terminal-floats); answers the
        // window's id, or false where nothing floats.
        float(key, options) {
            registerFloat();
            const floats = moqui.floats;
            if (!floats) return false;
            const id = floats.open(FLOAT, key, options || {});
            if (!id) return false;
            state.floating[key] = true;
            state.lastFloat = key;
            floats.whenReady(FLOAT, key).then((body) => {
                if (body && floats.shown(floats.find(FLOAT, key))) terminal.showFloating(key);
            });
            return id;
        },

        // The floating session `key` shown: started, and focused once its view has its element.
        showFloating(key) {
            if (!moqui.floats || !moqui.floats.find(FLOAT, key)) return;
            terminal.start(key).then(() => {
                if (moqui.floats.find(FLOAT, key)) root.setTimeout(() => terminal.focus(key), 0);
            }, () => {});
        },

        // Out of its window, docked closed: the session goes on, in the Terminal's list.
        unfloat(key) {
            const f = moqui.floats && moqui.floats.find(FLOAT, key);
            if (f) moqui.floats.close(f.id);
        },

        endFloating(key) {
            return terminal.close(key).then(() => {
                terminal.unfloat(key);
                terminal.forget(key);
            });
        },

        // A pane of the Terminal screen: there now, or once it opens.
        showInScreen(key) {
            if (key && terminal.workspace) {
                terminal.workspace.showHere(key);
                return;
            }
            state.pendingShow = key || "";
            const vm = shellVm();
            if (vm.setUrl) vm.setUrl((vm.appRootPath || "") + "/qapps/Terminal");
        },

        // A browser window of its own for the session, the page with no chrome; it takes the session, and this window offers
        // to take it back (§10.4).
        popOut(key) {
            const url = (shellVm().appRootPath || "") + "/qapps/Terminal?session=" + encodeURIComponent(key) + "&solo=true";
            root.open(url, "_blank", "popup,width=960,height=600");
        },

        // The quick terminal (§10.4): the last floating terminal shown or hidden, else a session floated, else a new one.
        toggleQuick() {
            registerFloat();
            const floats = moqui.floats;
            if (!floats || !floats.canFloat()) {
                terminal.showInScreen(state.lastFloat || state.order[0] || "");
                return;
            }
            if (state.lastFloat && floats.find(FLOAT, state.lastFloat)) {
                floats.toggle(FLOAT, state.lastFloat);
                return;
            }
            const floating = Object.keys(state.floating).find((key) => floats.find(FLOAT, key));
            if (floating) {
                floats.toggle(FLOAT, floating);
                return;
            }
            const pick = () => state.order.find((id) => state.sessions[id] && state.sessions[id].state !== "ended"
                && !state.sessions[id].attached && state.sessions[id].kind !== "apps");
            terminal.refresh().then(() => {
                const existing = pick();
                if (existing) return terminal.float(existing);
                const kinds = (state.options && state.options.kinds) || ["apps"];
                const kind = kinds.includes("command") ? "command" : "apps";
                return terminal.open(kind, { cols: 100, rows: 28 }).then((id) => terminal.float(id));
            }).catch((err) => {
                const vm = shellVm();
                if (vm.$q && vm.$q.notify) vm.$q.notify({ type: "negative", message: (err && err.errors) || String(err) });
            });
        }
    };

    // ---- the Terminal screen's layout: tabs, each a tree of splits whose leaves are panes showing a session ----
    // A node is {pane, id, session} or {split, id, dir: "row" | "column", ratio, a, b}; pure functions, kept by the page.
    let lastId = 0;
    const nodeId = () => "n" + Date.now().toString(36) + (++lastId).toString(36);
    const tree = {
        // a pane showing `session`; `about` keeps what opens it again (kind, profile, cwd) for Start again (§7.5)
        pane(session, about) {
            return Object.assign({ pane: true, id: nodeId(), session }, about || {});
        },
        // the panes of `node`, in order
        panes(node) {
            if (!node) return [];
            return node.pane ? [node] : tree.panes(node.a).concat(tree.panes(node.b));
        },
        find(node, id) {
            return tree.panes(node).find((pane) => pane.id === id) || null;
        },
        // `node` with the pane `id` split in `dir`: the pane and a new one showing `session`, beside or below it
        split(node, id, dir, session, about) {
            if (!node) return null;
            if (node.pane) {
                if (node.id !== id) return node;
                return { split: true, id: nodeId(), dir, ratio: 0.5, a: node, b: tree.pane(session, about) };
            }
            return Object.assign({}, node, { a: tree.split(node.a, id, dir, session, about), b: tree.split(node.b, id, dir, session, about) });
        },
        // `node` without the pane `id`; its sibling takes the split's place. Null when it was the last pane.
        remove(node, id) {
            if (!node) return null;
            if (node.pane) return node.id === id ? null : node;
            const a = tree.remove(node.a, id);
            const b = tree.remove(node.b, id);
            if (!a) return b;
            if (!b) return a;
            return Object.assign({}, node, { a, b });
        },
        // the sessions `node` shows
        sessions(node) {
            return tree.panes(node).map((pane) => pane.session);
        },
        // a pane next to `id` in the direction of an arrow: the next or previous pane in order
        neighbor(node, id, forward) {
            const panes = tree.panes(node);
            const at = panes.findIndex((pane) => pane.id === id);
            if (at < 0 || panes.length < 2) return null;
            return panes[(at + (forward ? 1 : panes.length - 1)) % panes.length];
        }
    };
    terminal.tree = tree;
    moqui.terminal = terminal;

    // ---- components (registered by WebrootVue.qvt.js) ----
    const components = (moqui.qvtComponents = moqui.qvtComponents || {});

    // One session's terminal, where this view is: its element moves in when mounted and out when unmounted.
    components["m-terminal-view"] = {
        name: "mTerminalView",
        props: { sessionKey: { type: String, required: true }, kind: { type: String, default: "" } },
        emits: ["focused"],
        data() {
            return { views: state.views, query: "", found: true,
                labels: { reconnect: t("Reconnect"), takeBack: t("Take it back"), confirm: t("Confirm it is you"), reconnecting: t("Connecting again…"),
                    find: t("Find"), previous: t("Previous match"), next: t("Next match"), close: t("Close"), copy: t("Copy"),
                    paste: t("Paste"), selectAll: t("Select all"), clear: t("Clear scrollback"), toEnd: t("Jump to end"),
                    takenAway: t("Opened in another window: this one watches."), watchingOwn: t("This window watches."),
                    watching: t("Watching {owner}'s session") } };
        },
        computed: {
            shown() {
                return this.views[this.sessionKey] || { closed: false, reason: "", failed: "" };
            },
            // what a watching window says (Terminal-Fancy2 §4.4)
            watchingText() {
                const owner = this.shown.owner || "";
                const info = state.sessions[this.sessionKey];
                if (info && info.shared) return this.labels.watching.replace("{owner}", owner);
                return this.shown.takenAway ? this.labels.takenAway : this.labels.watchingOwn;
            },
            // the window may type: the owner's, or one a share lets type
            mayType() {
                const info = state.sessions[this.sessionKey];
                return !info || !info.shared || !!info.write;
            },
            // a phone or a tablet: the key bar (§12)
            touch() {
                return !!(this.$q.platform && this.$q.platform.is && (this.$q.platform.is.mobile || (this.$q.platform.has && this.$q.platform.has.touch && this.$q.screen.lt.md)));
            },
            dark() {
                return this.$q.dark.isActive;
            }
        },
        mounted() {
            terminal.setDark(this.dark);
            this.show();
            // the menu opens by these alone (§4.1 of Terminal-Fancy2): a right click at the pointer, a long press at the
            // finger; the hold of a touch is the long press's, so its own contextmenu (Android's) opens nothing more
            const screen = this.$refs.screen;
            this.onTouch = () => {
                this.touchedAt = Date.now();
            };
            this.onContextMenu = (event) => {
                event.preventDefault();
                if (event.pointerType === "touch" || Date.now() - (this.touchedAt || 0) < 1500) return;
                this.openMenu(event);
            };
            this.onLongPress = (event) => this.openMenu(new root.MouseEvent("contextmenu", event.detail || {}));
            screen.addEventListener("touchstart", this.onTouch, { passive: true, capture: true });
            screen.addEventListener("contextmenu", this.onContextMenu);
            screen.addEventListener(LONG_PRESS, this.onLongPress);
        },
        beforeUnmount() {
            this.unmounted = true;
            const screen = this.$refs.screen;
            screen.removeEventListener("touchstart", this.onTouch, { capture: true });
            screen.removeEventListener("contextmenu", this.onContextMenu);
            screen.removeEventListener(LONG_PRESS, this.onLongPress);
            terminal.detach(this.sessionKey, screen);
        },
        methods: {
            show() {
                const key = this.sessionKey;
                terminal.start(key, this.kind ? { kind: this.kind } : {}).then(
                    () => {
                        if (!this.unmounted && this.sessionKey === key) terminal.attach(key, this.$refs.screen);
                    },
                    () => {}
                );
            },
            focus() {
                terminal.focus(this.sessionKey);
                this.$emit("focused");
            },
            find(back) {
                this.found = terminal.find(this.sessionKey, this.query, back) !== false;
            },
            closeSearch() {
                if (this.views[this.sessionKey]) this.views[this.sessionKey].searching = false;
                terminal.endFind(this.sessionKey);
            },
            // The menu at the point of `event` (a right click, or a long press's).
            openMenu(event) {
                if (this.$refs.menu) this.$refs.menu.show(event);
            },
            menu(action) {
                const key = this.sessionKey;
                if (action === "copy") terminal.copySelection(key);
                else if (action === "paste") terminal.pasteFromClipboard(key);
                else if (action === "selectAll") terminal.selectAll(key);
                else if (action === "find") terminal.openSearch(key);
                else if (action === "clear") terminal.clearScrollback(key);
            },
            takeBack() {
                terminal.takeBack(this.sessionKey);
            },
            toEnd() {
                terminal.jumpToEnd(this.sessionKey);
            },
            reconnect() {
                // a remote attach to a command line or a shell wants a recent sign-in first (§8.2): a ticket in an app
                if (this.shown.reauth && inApp()) confirmTicket().then(() => terminal.connect(this.sessionKey), () => {});
                else if (this.shown.reauth && moqui.reauth) moqui.reauth.confirm().then(() => terminal.connect(this.sessionKey), () => {});
                else terminal.connect(this.sessionKey);
            }
        },
        watch: {
            dark(value) {
                terminal.setDark(value);
            },
            sessionKey(key, before) {
                terminal.detach(before, this.$refs.screen);
                this.show();
            },
            "shown.searching"(on) {
                if (on) this.$nextTick(() => this.$refs.search && this.$refs.search.focus());
            }
        },
        template:
            '<div class="m-terminal-view column no-wrap fit" @focusin="$emit(\'focused\')">' +
            '<div v-if="shown.searching" class="m-terminal-search row items-center no-wrap q-px-xs q-gutter-xs">' +
            '<q-input ref="search" dense borderless v-model="query" :placeholder="labels.find" class="col" :error="!found" hide-bottom-space ' +
            '@update:model-value="find(false)" @keydown.enter.prevent="find($event.shiftKey)" @keydown.esc.prevent.stop="closeSearch"></q-input>' +
            '<q-btn flat dense round size="sm" icon="sym_o_keyboard_arrow_up" :aria-label="labels.previous" @click="find(true)"></q-btn>' +
            '<q-btn flat dense round size="sm" icon="sym_o_keyboard_arrow_down" :aria-label="labels.next" @click="find(false)"></q-btn>' +
            '<q-btn flat dense round size="sm" icon="sym_o_close" :aria-label="labels.close" @click="closeSearch"></q-btn></div>' +
            '<div class="col relative-position" style="min-height: 0"><div ref="screen" class="m-terminal-host absolute-full overflow-hidden" @click="focus"></div>' +
            '<q-btn v-if="shown.away" unelevated dense no-caps size="sm" color="primary" icon="sym_o_vertical_align_bottom" class="m-terminal-end" ' +
            ':label="labels.toEnd" @mousedown.prevent @click="toEnd"></q-btn></div>' +
            '<q-menu ref="menu" no-parent-event touch-position auto-close><q-list dense style="min-width: 160px">' +
            '<q-item clickable @click="menu(\'copy\')"><q-item-section>{{labels.copy}}</q-item-section><q-item-section side class="text-caption">Ctrl+Shift+C</q-item-section></q-item>' +
            '<q-item clickable @click="menu(\'paste\')"><q-item-section>{{labels.paste}}</q-item-section><q-item-section side class="text-caption">Ctrl+Shift+V</q-item-section></q-item>' +
            '<q-item clickable @click="menu(\'selectAll\')"><q-item-section>{{labels.selectAll}}</q-item-section></q-item>' +
            '<q-item clickable @click="menu(\'find\')"><q-item-section>{{labels.find}}</q-item-section><q-item-section side class="text-caption">Ctrl+Shift+F</q-item-section></q-item>' +
            '<q-item clickable @click="menu(\'clear\')"><q-item-section>{{labels.clear}}</q-item-section></q-item>' +
            "</q-list></q-menu>" +
            '<div v-if="shown.reconnecting" class="m-terminal-closed row items-center no-wrap q-pa-xs q-gutter-sm text-caption">' +
            '<q-spinner size="1em"></q-spinner><span>{{labels.reconnecting}}</span></div>' +
            '<div v-else-if="shown.closed" class="m-terminal-closed row items-center no-wrap q-pa-sm q-gutter-sm" id="TerminalClosed">' +
            '<q-icon name="sym_o_link_off"></q-icon><span class="col">{{shown.reason}}</span>' +
            '<q-btn dense unelevated no-caps color="primary" :label="shown.taken ? labels.takeBack : shown.reauth ? labels.confirm : labels.reconnect" @click="reconnect"></q-btn></div>' +
            '<div v-else-if="shown.failed" class="m-terminal-closed q-pa-sm text-negative">{{shown.failed}}</div>' +
            '<div v-else-if="shown.watching" class="m-terminal-closed row items-center no-wrap q-pa-xs q-gutter-sm text-caption" id="TerminalWatching">' +
            '<q-icon name="sym_o_visibility"></q-icon><span class="col">{{watchingText}}</span>' +
            '<q-btn v-if="mayType" dense flat no-caps color="primary" :label="labels.takeBack" @click="takeBack"></q-btn></div>' +
            '<m-terminal-keys v-if="touch" :session-key="sessionKey"></m-terminal-keys>' +
            "</div>"
    };

    // A node of a tab's layout: a pane with its header, or a split of two nodes with a divider to drag. The Terminal
    // screen provides `workspace`, which acts on the layout; a zoomed tab draws its one pane's node alone.
    components["m-terminal-node"] = {
        name: "mTerminalNode",
        props: { node: { type: Object, required: true } },
        inject: ["workspace"],
        data() {
            return { sessions: state.sessions, labels: { splitRight: t("Split right"), splitDown: t("Split down"), zoom: t("Zoom"),
                unzoom: t("Restore"), close: t("Close pane"), end: t("End session"), float: t("Float"),
                gone: t("This session ended with the server."), startAgain: t("Start again"),
                floating: t("This session is in a floating window."), showHere: t("Show here"), watchers: t("Watching"),
                revoke: t("Revoke"), mayType: t("may type"), mayWatch: t("may watch"), settings: t("Terminal settings"),
                recordingHint: t("What this session shows is being recorded") } };
        },
        computed: {
            info() {
                if (this.node.gone) return { title: this.node.title || this.node.profile, cwd: this.node.cwd, state: "ended" };
                return (this.node.pane && this.sessions[this.node.session]) || {};
            },
            focused() {
                return this.workspace.focusedPane === this.node.id;
            },
            watchers() {
                return Array.isArray(this.info.viewers) ? this.info.viewers : [];
            },
            shares() {
                return Array.isArray(this.info.shares) ? this.info.shares : [];
            },
            zoomed() {
                return this.workspace.zoomedPane === this.node.id;
            },
            floating() {
                return !!(this.node.pane && state.floating[this.node.session]);
            },
            dot() {
                return this.workspace.dotOf(this.info);
            }
        },
        methods: {
            revoke(userId) {
                terminal.revoke(this.node.session, userId);
            },
            settings() {
                terminal.openSettings(this.node.session);
            },
            startDrag(event) {
                const box = this.$el.getBoundingClientRect();
                const row = this.node.dir === "row";
                const move = (e) => {
                    const ratio = row ? (e.clientX - box.left) / box.width : (e.clientY - box.top) / box.height;
                    this.workspace.setRatio(this.node.id, Math.min(0.9, Math.max(0.1, ratio)));
                };
                const up = () => {
                    root.removeEventListener("pointermove", move);
                    root.removeEventListener("pointerup", up);
                    this.workspace.save();
                };
                root.addEventListener("pointermove", move);
                root.addEventListener("pointerup", up);
                event.preventDefault();
            }
        },
        template:
            '<div v-if="node.pane" class="m-terminal-pane column no-wrap" :class="{ \'m-terminal-pane-focused\': focused }" :data-pane="node.id">' +
            '<div class="m-terminal-pane-header row items-center no-wrap q-px-xs" @click="workspace.focusPane(node.id)">' +
            '<span class="m-terminal-dot" :class="\'m-terminal-dot-\' + dot" :title="dot"></span>' +
            '<span class="ellipsis q-ml-xs">{{info.title || node.session}}</span>' +
            '<span v-if="info.cwd" class="ellipsis q-ml-sm text-caption m-terminal-muted">{{info.cwd}}</span>' +
            '<q-badge v-if="info.recording" color="negative" class="q-ml-sm" :title="labels.recordingHint">REC</q-badge>' +
            "<q-space></q-space>" +
            // who watches it, and the shares to take back (Terminal-Fancy2 §4.4)
            '<q-btn v-if="watchers.length || shares.length" flat dense no-caps size="sm" icon="sym_o_visibility" :label="String(watchers.length)" ' +
            ':aria-label="labels.watchers" @click.stop><q-tooltip>{{labels.watchers}}</q-tooltip><q-menu><q-list dense style="min-width: 200px">' +
            '<q-item v-for="(name, at) in watchers" :key="\'w\' + at"><q-item-section>{{name}}</q-item-section></q-item>' +
            '<q-separator v-if="watchers.length && shares.length"></q-separator>' +
            '<q-item v-for="share in shares" :key="share.userId"><q-item-section>{{share.username}}' +
            '<q-item-label caption>{{share.write ? labels.mayType : labels.mayWatch}}</q-item-label></q-item-section>' +
            '<q-item-section side><q-btn flat dense no-caps size="sm" color="negative" :label="labels.revoke" @click="revoke(share.userId)"></q-btn></q-item-section></q-item>' +
            "</q-list></q-menu></q-btn>" +
            '<q-btn v-if="!workspace.narrow" flat dense round size="sm" icon="sym_o_vertical_split" :aria-label="labels.splitRight" @click.stop="workspace.splitPane(node.id, \'row\')"><q-tooltip>{{labels.splitRight}}</q-tooltip></q-btn>' +
            '<q-btn v-if="!workspace.narrow" flat dense round size="sm" icon="sym_o_horizontal_split" :aria-label="labels.splitDown" @click.stop="workspace.splitPane(node.id, \'column\')"><q-tooltip>{{labels.splitDown}}</q-tooltip></q-btn>' +
            '<q-btn flat dense round size="sm" :icon="zoomed ? \'sym_o_close_fullscreen\' : \'sym_o_open_in_full\'" :aria-label="zoomed ? labels.unzoom : labels.zoom" @click.stop="workspace.zoomPane(node.id)"><q-tooltip>{{zoomed ? labels.unzoom : labels.zoom}}</q-tooltip></q-btn>' +
            '<q-btn v-if="!node.gone" flat dense round size="sm" icon="sym_o_settings" :aria-label="labels.settings" data-pane-settings @click.stop="settings"><q-tooltip>{{labels.settings}}</q-tooltip></q-btn>' +
            '<q-btn v-if="workspace.canFloat" flat dense round size="sm" icon="sym_o_picture_in_picture" :aria-label="labels.float" @click.stop="workspace.floatPane(node.id)"><q-tooltip>{{labels.float}}</q-tooltip></q-btn>' +
            '<q-btn flat dense round size="sm" icon="sym_o_close" :aria-label="labels.close" @click.stop="workspace.closePane(node.id)"><q-tooltip>{{labels.close}}</q-tooltip></q-btn>' +
            '<q-btn flat dense round size="sm" icon="sym_o_power_settings_new" :aria-label="labels.end" @click.stop="workspace.endPane(node.id)"><q-tooltip>{{labels.end}}</q-tooltip></q-btn>' +
            "</div>" +
            '<div v-if="node.gone" class="col column flex-center q-pa-md text-center m-terminal-muted">' +
            '<div>{{labels.gone}}</div>' +
            '<q-btn unelevated no-caps color="primary" class="q-mt-sm" :label="labels.startAgain" @click="workspace.startAgain(node.id)"></q-btn></div>' +
            '<div v-else-if="floating" class="col column flex-center q-pa-md text-center m-terminal-muted">' +
            '<div>{{labels.floating}}</div>' +
            '<q-btn unelevated no-caps color="primary" class="q-mt-sm" :label="labels.showHere" @click="workspace.showHere(node.session)"></q-btn></div>' +
            '<m-terminal-view v-else class="col" style="min-height: 0" :session-key="node.session" @focused="workspace.focusPane(node.id)"></m-terminal-view>' +
            "</div>" +
            '<div v-else class="m-terminal-split no-wrap" :class="node.dir === \'row\' ? \'row\' : \'column\'">' +
            '<m-terminal-node :node="node.a" :style="{ flex: node.ratio + \' 1 0\' }" style="min-width: 0; min-height: 0"></m-terminal-node>' +
            '<div class="m-terminal-divider" :class="node.dir === \'row\' ? \'m-terminal-divider-row\' : \'m-terminal-divider-column\'" @pointerdown="startDrag"></div>' +
            '<m-terminal-node :node="node.b" :style="{ flex: (1 - node.ratio) + \' 1 0\' }" style="min-width: 0; min-height: 0"></m-terminal-node>' +
            "</div>"
    };

    // The header's terminal button, while the user has sessions (§10.4): the count of those that want attention, and a menu
    // of them, each shown floating (or in the Terminal screen where nothing floats).
    components["m-terminal-button"] = {
        name: "mTerminalButton",
        data() {
            return { state, labels: { terminal: t("Terminal sessions"), open: t("Open the Terminal") } };
        },
        computed: {
            running() {
                return this.state.order.filter((id) => this.state.sessions[id] && this.state.sessions[id].state !== "ended");
            },
            attention() {
                return this.running.filter((id) => {
                    const info = this.state.sessions[id];
                    return info.unseen && (info.status === "blocked" || info.status === "done");
                }).length;
            }
        },
        methods: {
            dot(id) {
                return "m-terminal-dot-" + statusOf(this.state.sessions[id]);
            },
            show(id) {
                if (moqui.floats && moqui.floats.canFloat()) terminal.float(id);
                else terminal.showInScreen(id);
            },
            openScreen() {
                const vm = shellVm();
                if (vm.setUrl) vm.setUrl((vm.appRootPath || "") + "/qapps/Terminal");
            },
            refresh() {
                terminal.refresh().catch(() => {});
            }
        },
        template:
            '<q-btn v-if="running.length" flat round dense icon="sym_o_terminal" id="m-terminal-button" :aria-label="labels.terminal">' +
            '<q-badge v-if="attention" color="warning" floating rounded>{{attention}}</q-badge>' +
            "<q-tooltip>{{labels.terminal}}</q-tooltip>" +
            '<q-menu @before-show="refresh"><q-list dense style="min-width: 260px">' +
            '<q-item v-for="id in running" :key="id" clickable v-close-popup @click="show(id)" :data-terminal-session="id">' +
            '<q-item-section avatar style="min-width: 0"><span class="m-terminal-dot" :class="dot(id)"></span></q-item-section>' +
            '<q-item-section><q-item-label class="ellipsis">{{state.sessions[id].title || id}}</q-item-label>' +
            '<q-item-label v-if="state.sessions[id].cwd" caption class="ellipsis">{{state.sessions[id].cwd}}</q-item-label></q-item-section></q-item>' +
            '<q-separator></q-separator><q-item clickable v-close-popup @click="openScreen"><q-item-section>{{labels.open}}</q-item-section></q-item>' +
            "</q-list></q-menu></q-btn>"
    };

    // The phone's key bar (§12), above the keyboard: what a phone's keyboard has not got.
    const BAR = [
        { name: "esc", label: "Esc" }, { name: "tab", label: "Tab" }, { name: "ctrl", label: "Ctrl" }, { name: "alt", label: "Alt" },
        { name: "left", icon: "sym_o_arrow_back" }, { name: "up", icon: "sym_o_arrow_upward" }, { name: "down", icon: "sym_o_arrow_downward" },
        { name: "right", icon: "sym_o_arrow_forward" }, { name: "|", label: "|" }, { name: "~", label: "~" }, { name: "/", label: "/" },
        { name: "-", label: "-" }, { name: "`", label: "`" }
    ];
    components["m-terminal-keys"] = {
        name: "mTerminalKeys",
        props: { sessionKey: { type: String, required: true } },
        data() {
            return { state, keys: BAR };
        },
        computed: {
            mods() {
                // read again when a modifier changes
                return this.state.modsChanged >= 0 ? terminal.mods(this.sessionKey) : {};
            }
        },
        methods: {
            press(name) {
                terminal.key(this.sessionKey, name);
            }
        },
        // mousedown.prevent: the terminal keeps the focus, and the phone its keyboard
        template:
            '<div class="m-terminal-keys row no-wrap items-center" role="toolbar" aria-label="Keys">' +
            '<q-btn v-for="key in keys" :key="key.name" dense flat no-caps size="sm" class="m-terminal-key" :data-key="key.name"' +
            ' :icon="key.icon" :label="key.label" :aria-label="key.label || key.name" :class="{ \'m-terminal-key-on\': mods[key.name] }"' +
            ' @mousedown.prevent @click="press(key.name)"></q-btn></div>'
    };

    // The copy the browser refused, to select and copy by hand.
    // The floating sessions' views, each in its window's body by a teleport (as Assist and the tray are): the whole view,
    // with its menu, find bar, banners and key bar. Always mounted while the terminal is on, so a view goes only with its
    // window.
    components["m-terminal-floats"] = {
        name: "mTerminalFloats",
        data() {
            return { floating: state.floating };
        },
        computed: {
            keys() {
                return Object.keys(this.floating).filter((key) => this.floating[key]);
            }
        },
        methods: {
            target(key) {
                return moqui.floats ? moqui.floats.target(FLOAT, key) : null;
            }
        },
        template:
            '<template v-for="key in keys" :key="key"><teleport v-if="target(key)" :to="target(key)">' +
            '<m-terminal-view :session-key="key" :data-float-terminal="key"></m-terminal-view></teleport></template>' +
            "<m-terminal-settings></m-terminal-settings>"
    };

    // The terminal's Settings (§9.6), one dialog for the Terminal screen, its panes and the floating windows: the user's
    // preferences (TERMINAL_CONFIG) and own programs (TERMINAL_PROFILES), kept by Save, and first, when it was opened from
    // a session, what acts on that session alone, at once.
    const PROFILES_PREFERENCE = "TERMINAL_PROFILES";
    components["m-terminal-settings"] = {
        name: "mTerminalSettings",
        data() {
            return { state, draft: {}, profileDraft: [],
                labels: { settings: t("Terminal settings"), fontSize: t("Font size"), fontFamily: t("Font"),
                    fontFamilyHint: t("A CSS font list; empty for the default"), palette: t("Colors"), scrollback: t("Scrollback lines"),
                    opensFirst: t("Opens first"), default: t("The default"), bell: t("Bell"), bellVisual: t("A flash"),
                    bellSound: t("A sound"), bellNone: t("Nothing"), copyOnSelect: t("Copy on select"),
                    pasteProtection: t("Ask before pasting several lines into a shell"),
                    keepOnClear: t("Keep output when a program clears the screen"),
                    thisSession: t("This session"), sessionHint: t("These act at once, on this session alone."),
                    sessionNotify: t("Notifications of this session"), notifyDefault: t("As in Settings"), notifyAll: t("Always"), notifyOff: t("Off"),
                    record: t("Record what it shows"), clear: t("Clear scrollback"),
                    notifications: t("Notifications"), notificationsHint: t("For a session you are not looking at, on this device and your others."),
                    notifyBlocked: t("When a session waits for you"), notifyDone: t("When a session is done"),
                    notifyBell: t("When a session rings the bell"), notifyLong: t("When a command runs longer than (seconds)"),
                    notifyLongHint: t("0 for never; needs the shell integration"),
                    profiles: t("Your programs"), profilesHint: t("Programs the New menu opens on the server, such as an agent or a log; the command must be on the server's PATH."),
                    profileName: t("Name"), profileCommand: t("Command"), profileArgs: t("Arguments"), profileDirectory: t("Directory"),
                    profileAgent: t("Agent"), remove: t("Remove"), addProfile: t("Add a program"), cancel: t("Cancel"), save: t("Save") } };
        },
        computed: {
            canHost() {
                return ((this.state.options && this.state.options.kinds) || []).includes("host");
            },
            // the session it was opened from
            info() {
                return (this.state.settingsKey && this.state.sessions[this.state.settingsKey]) || null;
            },
            own() {
                return !!(this.info && !this.info.shared);
            },
            keepsScrollback() {
                return !!(this.info && this.info.kind !== "apps");
            },
            mayRecord() {
                const offered = this.state.options && this.state.options.recording && this.state.options.recording !== "off";
                return !!(offered && this.own && this.info.kind !== "apps" && this.info.state !== "ended" && !this.info.recordingForced);
            },
            notifyChoices() {
                return [{ label: this.labels.notifyDefault, value: "default" }, { label: this.labels.notifyAll, value: "all" }, { label: this.labels.notifyOff, value: "off" }];
            },
            paletteChoices() {
                return Object.keys(PALETTE_NAMES).map((value) => ({ label: t(PALETTE_NAMES[value]), value: value === "follow" ? "" : value }));
            },
            fontChoices() {
                return FONTS.filter((font) => font);
            },
            firstChoices() {
                return [{ label: this.labels.default, value: "" }].concat(terminal.choices().map((choice) => ({ label: choice.label, value: choice.key })));
            },
            bellChoices() {
                return [{ label: this.labels.bellVisual, value: "visual" }, { label: this.labels.bellSound, value: "sound" }, { label: this.labels.bellNone, value: "none" }];
            }
        },
        watch: {
            "state.settingsOpen"(open) {
                if (open) this.begin();
            }
        },
        methods: {
            begin() {
                this.draft = Object.assign({}, state.settings);
                let own = [];
                try {
                    own = JSON.parse((moqui.config && moqui.config.preferences && moqui.config.preferences[PROFILES_PREFERENCE]) || "[]");
                } catch (e) {
                    own = [];
                }
                this.profileDraft = (Array.isArray(own) ? own : []).map((profile) => ({ name: profile.name || "", command: profile.command || "",
                    args: Array.isArray(profile.args) ? profile.args.join(" ") : profile.args || "", directory: profile.directory || "", agent: !!profile.agent }));
            },
            save() {
                terminal.saveSettings(this.draft);
                if (!this.canHost) return;
                const own = this.profileDraft.filter((profile) => profile.name.trim() && profile.command.trim()).map((profile) => ({
                    name: profile.name.trim(), command: profile.command.trim(), args: profile.args.trim(), directory: profile.directory.trim(), agent: profile.agent }));
                const vm = shellVm();
                const text = JSON.stringify(own);
                if (moqui.config && moqui.config.preferences) moqui.config.preferences[PROFILES_PREFERENCE] = text;
                if (vm.setPreference) Promise.resolve(vm.setPreference(PROFILES_PREFERENCE, text)).then(() => {
                    // the New menu lists the profiles the server resolves
                    state.options = null;
                    terminal.refresh().catch(() => {});
                });
            },
            setNotify(value) {
                terminal.setNotify(state.settingsKey, value).catch(notifyError);
            },
            setRecording(on) {
                terminal.setRecording(state.settingsKey, on);
            },
            clearScrollback() {
                terminal.clearScrollback(state.settingsKey);
            }
        },
        template:
            '<q-dialog v-model="state.settingsOpen" aria-labelledby="TerminalSettingsTitle">' +
            '<q-card style="min-width: 320px; max-width: 92vw" id="TerminalSettings">' +
            '<q-card-section class="text-h6" id="TerminalSettingsTitle">{{labels.settings}}</q-card-section>' +
            '<q-card-section v-if="own || keepsScrollback" class="q-pt-none q-gutter-sm" id="TerminalThisSession">' +
            '<div><div class="text-subtitle2 ellipsis">{{labels.thisSession}}: {{info.title || state.settingsKey}}</div>' +
            '<div class="text-caption m-terminal-muted">{{labels.sessionHint}}</div></div>' +
            '<q-select v-if="own" dense outlined emit-value map-options :model-value="info.notify || \'default\'" :options="notifyChoices" :label="labels.sessionNotify" @update:model-value="setNotify"></q-select>' +
            '<q-toggle v-if="mayRecord" :model-value="!!info.recording" :label="labels.record" @update:model-value="setRecording"></q-toggle>' +
            '<q-btn v-if="keepsScrollback" outline no-caps size="sm" icon="sym_o_clear_all" :label="labels.clear" id="TerminalClearScrollback" @click="clearScrollback"></q-btn>' +
            "</q-card-section>" +
            '<q-card-section class="q-pt-none q-gutter-sm">' +
            '<q-input dense outlined type="number" v-model.number="draft.fontSize" :label="labels.fontSize" :min="8" :max="32"></q-input>' +
            '<q-select dense outlined emit-value map-options v-model="draft.palette" :options="paletteChoices" :label="labels.palette"></q-select>' +
            '<q-select dense outlined v-model="draft.fontFamily" :options="fontChoices" :label="labels.fontFamily" :hint="labels.fontFamilyHint" ' +
            'use-input fill-input hide-selected input-debounce="0" new-value-mode="add" @input-value="(value) => draft.fontFamily = value"></q-select>' +
            '<q-input dense outlined type="number" v-model.number="draft.scrollback" :label="labels.scrollback" :min="0" :max="100000"></q-input>' +
            '<q-select dense outlined emit-value map-options v-model="draft.opensFirst" :options="firstChoices" :label="labels.opensFirst"></q-select>' +
            '<q-select dense outlined emit-value map-options v-model="draft.bell" :options="bellChoices" :label="labels.bell"></q-select>' +
            '<q-toggle v-model="draft.keepOnClear" :label="labels.keepOnClear"></q-toggle>' +
            '<q-toggle v-model="draft.copyOnSelect" :label="labels.copyOnSelect"></q-toggle>' +
            '<q-toggle v-model="draft.pasteProtection" :label="labels.pasteProtection"></q-toggle>' +
            "</q-card-section>" +
            '<q-card-section class="q-pt-none" id="TerminalNotify">' +
            '<div class="text-subtitle2">{{labels.notifications}}</div>' +
            '<div class="text-caption m-terminal-muted">{{labels.notificationsHint}}</div>' +
            '<q-toggle v-model="draft.notifyBlocked" :label="labels.notifyBlocked"></q-toggle>' +
            '<q-toggle v-model="draft.notifyDone" :label="labels.notifyDone"></q-toggle>' +
            '<q-toggle v-model="draft.notifyBell" :label="labels.notifyBell"></q-toggle>' +
            '<q-input dense outlined type="number" v-model.number="draft.notifyLongCommandSeconds" :min="0" :label="labels.notifyLong" :hint="labels.notifyLongHint"></q-input>' +
            "</q-card-section>" +
            '<q-card-section v-if="canHost" class="q-pt-none" id="TerminalProfiles">' +
            '<div class="text-subtitle2">{{labels.profiles}}</div>' +
            '<div class="text-caption m-terminal-muted q-mb-sm">{{labels.profilesHint}}</div>' +
            '<div v-for="(profile, index) in profileDraft" :key="index" class="row q-col-gutter-xs items-center q-mb-xs">' +
            '<q-input dense outlined class="col-3" v-model="profile.name" :label="labels.profileName"></q-input>' +
            '<q-input dense outlined class="col-3" v-model="profile.command" :label="labels.profileCommand"></q-input>' +
            '<q-input dense outlined class="col" v-model="profile.args" :label="labels.profileArgs"></q-input>' +
            '<q-input dense outlined class="col-12" v-model="profile.directory" :label="labels.profileDirectory"></q-input>' +
            '<q-toggle dense v-model="profile.agent" :label="labels.profileAgent"></q-toggle>' +
            "<q-space></q-space>" +
            '<q-btn flat dense round size="sm" icon="sym_o_delete" :aria-label="labels.remove" @click="profileDraft.splice(index, 1)"></q-btn></div>' +
            '<q-btn flat dense no-caps icon="sym_o_add" :label="labels.addProfile" @click="profileDraft.push({ name: \'\', command: \'\', args: \'\', directory: \'\', agent: false })"></q-btn>' +
            "</q-card-section>" +
            '<q-card-actions align="right">' +
            '<q-btn flat no-caps :label="labels.cancel" v-close-popup></q-btn>' +
            '<q-btn unelevated no-caps color="primary" :label="labels.save" id="TerminalSettingsSave" @click="save" v-close-popup></q-btn>' +
            "</q-card-actions></q-card></q-dialog>"
    };

    // A recording played (Terminal-Fancy2 §4.5): xterm.js fed the asciicast's output at its times, with play, pause,
    // speed, and seek by feeding again from the start. It answers nothing: its terminal sends nowhere.
    components["m-terminal-player"] = {
        name: "mTerminalPlayer",
        props: { recordingId: { type: String, required: true } },
        data() {
            return { loaded: false, failed: "", playing: false, speed: 1, at: 0, duration: 0,
                labels: { play: t("Play"), pause: t("Pause"), download: t("Download"), failed: t("The recording could not be read.") } };
        },
        mounted() {
            terminal.loadLibs().then(() => this.load(), () => (this.failed = this.labels.failed));
        },
        beforeUnmount() {
            this.stop();
            if (this.term) this.term.dispose();
        },
        methods: {
            load() {
                root.fetch(terminal.recordingUrl(this.recordingId, false), { credentials: "same-origin" })
                    .then((response) => (response.ok ? response.text() : Promise.reject(response.status)))
                    .then((text) => {
                        const lines = text.split("\n").filter((line) => line.trim());
                        const header = JSON.parse(lines[0] || "{}");
                        this.events = lines.slice(1).map((line) => JSON.parse(line)).filter((event) => Array.isArray(event));
                        this.duration = this.events.length ? Number(this.events[this.events.length - 1][0]) || 0 : 0;
                        this.term = new root.Terminal({ cols: header.width || 80, rows: header.height || 24, disableStdin: true, scrollback: 1000,
                            fontFamily: state.settings.fontFamily || FONT, fontSize: Number(state.settings.fontSize) || 14, theme: themeOf() });
                        this.term.open(this.$refs.screen);
                        this.loaded = true;
                        this.seek(0);
                    })
                    .catch(() => (this.failed = this.labels.failed));
            },
            // feed every event up to `to` seconds, from the start
            seek(to) {
                if (!this.term) return;
                const playing = this.playing;
                this.stop();
                this.term.reset();
                this.next = 0;
                this.at = Math.max(0, Math.min(Number(to) || 0, this.duration));
                while (this.next < this.events.length && Number(this.events[this.next][0]) <= this.at) this.apply(this.events[this.next++]);
                if (playing) this.play();
            },
            apply(event) {
                if (event[1] === "o") this.term.write(String(event[2]));
                else if (event[1] === "r") {
                    const size = String(event[2]).split("x").map(Number);
                    if (size[0] > 0 && size[1] > 0) this.term.resize(size[0], size[1]);
                }
            },
            play() {
                if (!this.term) return;
                if (this.at >= this.duration) this.seek(0);
                this.playing = true;
                this.started = Date.now() - (this.at * 1000) / this.speed;
                const step = () => {
                    if (!this.playing) return;
                    this.at = Math.min(this.duration, ((Date.now() - this.started) * this.speed) / 1000);
                    while (this.next < this.events.length && Number(this.events[this.next][0]) <= this.at) this.apply(this.events[this.next++]);
                    if (this.next >= this.events.length) this.playing = false;
                    else this.timer = root.setTimeout(step, 30);
                };
                step();
            },
            stop() {
                this.playing = false;
                clearTimeout(this.timer);
            },
            setSpeed(speed) {
                const playing = this.playing;
                this.stop();
                this.speed = speed;
                if (playing) this.play();
            }
        },
        template:
            '<div class="column no-wrap q-gutter-y-xs m-terminal-player">' +
            '<div v-if="failed" class="text-negative">{{failed}}</div>' +
            '<div ref="screen" class="m-terminal-player-screen" style="overflow: auto"></div>' +
            '<div v-if="loaded" class="row items-center no-wrap q-gutter-x-sm">' +
            '<q-btn dense flat round :icon="playing ? \'sym_o_pause\' : \'sym_o_play_arrow\'" :aria-label="playing ? labels.pause : labels.play" @click="playing ? stop() : play()"></q-btn>' +
            '<q-slider class="col" dense :min="0" :max="duration || 1" :step="0.1" :model-value="at" @update:model-value="seek"></q-slider>' +
            '<q-btn-toggle dense flat no-caps size="sm" :model-value="speed" @update:model-value="setSpeed" :options="[{label: \'1×\', value: 1}, {label: \'2×\', value: 2}, {label: \'4×\', value: 4}]"></q-btn-toggle>' +
            '<q-btn dense flat no-caps size="sm" icon="sym_o_download" :label="labels.download" :href="downloadUrl" target="_blank"></q-btn>' +
            "</div></div>",
        computed: {
            downloadUrl() {
                return terminal.recordingUrl(this.recordingId, true);
            }
        }
    };

    components["m-terminal-copy"] = {
        name: "mTerminalCopy",
        data() {
            return { copy: state.copy, labels: { copyByHand: t("The browser did not allow the copy. Select the text and copy it:"),
                asked: t("A program in the terminal sent this text to copy. To take it, select the text and copy it:"), close: t("Close") } };
        },
        methods: {
            shown() {
                if (this.$refs.text) this.$refs.text.select();
            }
        },
        template:
            '<q-dialog v-model="copy.open" @show="shown">' +
            '<q-card style="min-width: 360px; max-width: 90vw">' +
            '<q-card-section class="text-subtitle1">{{copy.asked ? labels.asked : labels.copyByHand}}</q-card-section>' +
            '<q-card-section class="q-pt-none"><textarea ref="text" readonly :value="copy.text" rows="8" style="width: 100%; font-family: monospace"></textarea></q-card-section>' +
            '<q-card-actions align="right"><q-btn flat no-caps :label="labels.close" v-close-popup></q-btn></q-card-actions>' +
            "</q-card></q-dialog>"
    };
})(typeof window !== "undefined" ? window : globalThis);
