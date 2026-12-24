/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The client of the qvt render mode on Vue 3.5 (the build with the template compiler) and Quasar 2.35: the m-* components
 * the qvt macros write, and the root application that loads a screen as <path>.qvt, .qjs or .qvue and shows it. It needs
 * MoquiLib.js, MoquiL10n.js, vue.global.prod.js and quasar.umd.prod.js before it, takes its settings from the JSON block
 * <script type="application/json" id="moqui-config"> of the page shell, and has no build step and no other library.
 * docs/ui/Qvt-Client.md lists the components and the settings.
 *
 * moqui.qvt.components holds the component definitions, so a test can compile their templates without a browser. The
 * application starts by itself when the page has the settings block.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const qvt = { components: {}, config: null };
    moqui.qvt = qvt;
    const locText = (text) => moqui.t(text);

    const markRaw = (obj) => (root.Vue && root.Vue.markRaw ? root.Vue.markRaw(obj) : obj);
    const component = (name, definition) => { qvt.components[name] = definition; return definition; };
    // the components of a script loaded before this one (WebrootChat.js: the account menu's status)
    Object.keys(moqui.qvtComponents || {}).forEach((name) => component(name, moqui.qvtComponents[name]));

    moqui.urlExtensions = { js: "qjs", vue: "qvue", qvt: "qvt" };
    // What a screen forgets of the user in this browser at a sign-out (the account menu's Logout, logoutClick): functions,
    // each called once (a promise waited on), added by the screen (Maps › Browse's live location shares this tab sends)
    moqui.beforeLogoutHooks = moqui.beforeLogoutHooks || new Set();

    // Shell indicators (docs/ui/Qvt-Client.md, Shell indicators): status chips in the app bar on every screen, kept by the
    // shell, which outlives the screens (live location's "Sharing location", plans/archive/Location-Sharing.md §3.3). set(key, {label, icon,
    // tone, title, action, sequence}) adds or replaces one (key: letters, digits, _ and -; tone: primary, positive, warning,
    // negative or info; action: a path of this site the shell goes to, {url}, or a function, {onClick}); remove(key) takes
    // it off; note(key, text) puts a screen's few words after its label, kept until note(key, null) or clear(); clear()
    // takes every one off, which a sign-out does (beforeLogoutHooks). Reactive; the label, note and title are plain text, cut
    // short and shown as text. The indicators the server's shell-indicator providers answer (the apps' and those a
    // component's conf registers for every user) are the shell's own (loadShellIndicators).
    const INDICATOR_TONES = ["primary", "positive", "warning", "negative", "info"];
    const indicatorText = (value, max) => (value === null || value === undefined || typeof value === "object" ? "" : String(value))
        .replace(/[\u0000-\u001f\u007f-\u009f‪-‮⁦-⁩]/g, " ").replace(/\s+/g, " ").trim().slice(0, max);
    const indicatorPath = (url) => (typeof url === "string" && /^\/(?![\/\\])/.test(url) && !/[\u0000-\u001f\s]/.test(url) ? url : null);
    const indicatorState = root.Vue && root.Vue.reactive ? root.Vue.reactive({ items: {}, notes: {} }) : { items: {}, notes: {} };
    // noteFrom's words by indicator key and source
    const indicatorSources = {};
    moqui.shellIndicators = {
        state: indicatorState,
        set(key, given) {
            const id = /^[A-Za-z0-9_-]{1,60}$/.test(String(key || "")) ? String(key) : null;
            const value = given && typeof given === "object" ? given : {};
            const label = indicatorText(value.label, 60);
            if (!id || !label) return false;
            const action = value.action;
            const onClick = typeof action === "function" ? action : action && typeof action.onClick === "function" ? action.onClick : null;
            const url = onClick ? null : indicatorPath(typeof action === "string" ? action : action && action.url);
            indicatorState.items[id] = { key: id, label, icon: /^[a-z0-9_]{1,60}$/.test(String(value.icon || "")) ? value.icon : "sym_o_info",
                tone: INDICATOR_TONES.indexOf(value.tone) >= 0 ? value.tone : "primary", title: indicatorText(value.title, 200), url, onClick,
                sequence: Number(value.sequence) || 0, source: indicatorText(value.source, 60) };
            return true;
        },
        remove(key) { delete indicatorState.items[key]; },
        note(key, text) {
            const words = indicatorText(text, 40);
            if (words) indicatorState.notes[key] = words; else delete indicatorState.notes[key];
        },
        // A note kept by source, for an indicator two screens speak to at once (live location's chip: Maps › Browse and
        // Chat each send shares, plans/archive/Location-Sharing.md §3.5): each source's words, or null to take its own off; the
        // note is their distinct words, the first given first, so one screen never clears another's.
        noteFrom(key, source, text) {
            const sources = (indicatorSources[key] = indicatorSources[key] || {});
            const words = indicatorText(text, 40);
            if (words) sources[String(source)] = words; else delete sources[String(source)];
            const all = Array.from(new Set(Object.keys(sources).map((name) => sources[name])));
            this.note(key, all.join(", "));
        },
        get(key) { return indicatorState.items[key] || null; },
        // in sequence then key order, each with its text: its label and its note
        list() {
            return Object.keys(indicatorState.items).map((key) => indicatorState.items[key])
                .sort((a, b) => a.sequence - b.sequence || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0))
                .map((item) => Object.assign({}, item, { text: item.label + (indicatorState.notes[item.key] ? " · " + indicatorState.notes[item.key] : "") }));
        },
        clear() {
            Object.keys(indicatorState.items).forEach((key) => { delete indicatorState.items[key]; });
            Object.keys(indicatorState.notes).forEach((key) => { delete indicatorState.notes[key]; });
            Object.keys(indicatorSources).forEach((key) => { delete indicatorSources[key]; });
        }
    };
    moqui.beforeLogoutHooks.add(() => moqui.shellIndicators.clear());

    moqui.getQuasarColor = (bootstrapColor) => {
        // Quasar colors: primary, secondary, accent, dark, positive, negative, info, warning
        if (bootstrapColor === "success") return "positive";
        if (bootstrapColor === "danger") return "negative";
        return bootstrapColor;
    };
    // The classes of a tonal (soft tinted) button: the secondary kind of the three the macros write (unelevated primary, tonal, flat).
    moqui.tonalClass = (color, extra) => {
        const quasar = moqui.getQuasarColor(color);
        return ["m-btn-tonal", quasar && quasar !== "default" ? "text-" + quasar : "", extra || ""].filter((part) => part).join(" ");
    };
    // A menu image of type icon (menu-image-type="icon") is CSS classes when it has a space or starts with fa- (the baseline's
    // "fa fa-home"), else a Quasar icon name (sym_o_hub, or a Material Icons name), which m-menu-icon shows with q-icon.
    moqui.isIconClass = (image) => /\s/.test(image || "") || String(image || "").startsWith("fa-");

    const rootVm = () => moqui.webrootVue;
    // The address bar's path and query in the shell's canonical form (no trailing slash, encoded as objToSearch writes it).
    // The menu data can show a screen at another path than the bar's (a default subscreen, an extra path), so history
    // compares the bar with the bar as last pushed or replaced, not with the screen's own link URL.
    const historyKey = () => {
        const path = root.location.pathname.replace(/\/$/, "");
        const search = moqui.objToSearch(moqui.searchToObj(root.location.search.slice(1)));
        return path + (search ? "?" + search : "");
    };

    // Material confirmations stay in the application's focus stack. Only the explicit Confirm choice approves an action;
    // Cancel, Escape and backdrop dismissal settle false after focus returns. Approval resolves from the Confirm gesture,
    // retaining its browser activation for links that open another window.
    moqui.confirmAction = (message, opener) => {
        const vm = rootVm();
        if (!vm || !vm.$q || typeof vm.$q.dialog !== "function") {
            console.error("Confirmation dialog unavailable; action cancelled");
            return Promise.resolve(false);
        }
        if (opener && opener.isConnected && typeof opener.focus === "function") opener.focus({ preventScroll: true });
        return new Promise((resolve) => {
            const title = localized("Confirm action");
            vm.$q.dialog({ title, message: String(message || ""), html: false, "aria-label": title, focus: "cancel",
                ok: { label: localized("Confirm"), color: "primary", unelevated: true, noCaps: true },
                cancel: { label: localized("Cancel"), flat: true, noCaps: true } })
                .onOk(() => resolve(true)).onDismiss(() => resolve(false));
        });
    };
    const confirmedClicks = new WeakSet(), pendingConfirmations = new WeakSet();
    // Pause the original click before a form, link or screen handler sees it. Approval resumes that same action once,
    // including its modifiers and submitter; it never skips validation or calls a submit/network method directly.
    qvt.confirmClick = (event, control, message, stillCurrent) => {
        if (confirmedClicks.has(event)) return false;
        event.preventDefault();
        event.stopImmediatePropagation();
        if (pendingConfirmations.has(control)) return true;
        pendingConfirmations.add(control);
        const target = event.target && control.contains(event.target) ? event.target : control;
        const clickOptions = { bubbles: true, cancelable: true, composed: true, view: root, detail: event.detail,
            button: event.button, buttons: event.buttons, ctrlKey: event.ctrlKey, metaKey: event.metaKey,
            shiftKey: event.shiftKey, altKey: event.altKey, clientX: event.clientX, clientY: event.clientY };
        moqui.confirmAction(message, control).then((confirmed) => {
            if (!confirmed || !control.isConnected || control.matches(":disabled, [aria-disabled='true']") ||
                    (stillCurrent && !stillCurrent())) return;
            const replay = new root.MouseEvent("click", clickOptions);
            if (event.qKeyEvent) replay.qKeyEvent = true;
            confirmedClicks.add(replay);
            try { (target.isConnected && control.contains(target) ? target : control).dispatchEvent(replay); }
            finally { confirmedClicks.delete(replay); }
        }).catch((error) => console.error("Confirmation failed; action cancelled", error))
            .finally(() => pendingConfirmations.delete(control));
        return true;
    };
    qvt.onConfirmClick = (event) => {
        const control = event.target.closest && event.target.closest("[data-confirm]");
        if (!control) return;
        const message = control.getAttribute("data-confirm");
        qvt.confirmClick(event, control, message, () => control.getAttribute("data-confirm") === message);
    };
    // A plain link to a transition that needs a recent sign-in (link @recent-auth: a download): the user confirms it is them, then
    // the browser follows it. The server checks too, and answers a click in the middle or without this script with its refusal.
    let linkAsking = false;
    qvt.onRecentAuthClick = (event) => {
        const link = event.target.closest && event.target.closest("a[data-recent-auth]");
        if (!link || event.defaultPrevented || !moqui.reauth || link.getAttribute("aria-disabled") === "true" || !link.href) return;
        event.preventDefault();
        if (linkAsking) return;
        linkAsking = true;
        const href = link.href;
        moqui.reauth.ensure().finally(() => { linkAsking = false; }).then(() => root.location.assign(href), (err) => {
            if (!err || err.reasonCode !== "cancelled") notify(Object.assign({}, moqui.notifyOptsError, { message: String((err && (err.errors || err.message)) || err) }));
        });
    };
    // The shell address of a plain anchor in server-rendered content (a wiki page's markdown, an HTML text) that goes to a
    // screen under the screens' base path ("/apps/..."), or null. An m-link maps its path so (getLinkPath); a plain anchor
    // followed as it is left the shell for the classic render (issue #200). Not an anchor with a target or download, one to
    // another origin, or a path outside the base.
    // The render modes that are documents, not the shell's pages (a print view, an export, a report): the browser opens a
    // URL with one, or with a saveFilename, at the screens' own path ("/apps/..."), never through the shell, which renders
    // only its own page (/qapps answers such a GET with a redirect to /apps).
    qvt.documentModes = ["html-print", "xsl-fo", "csv", "xlsx", "text", "xml"];
    qvt.isDocumentUrl = (url) => !!url && (url.searchParams.has("saveFilename") || qvt.documentModes.includes(url.searchParams.get("renderMode")));
    // Whether a link's target opens another window or tab: one that is set and is not _self.
    qvt.opensWindow = (target) => !!target && target !== "_self";
    // The address a screen link with such a target opens: the screens' own path for a document, else the shell's address
    // (vm.getLinkPath), so the new tab opens the screen in the shell.
    qvt.windowHref = (href, vm, location) => {
        let url = null;
        try { url = new URL(href, location.href); } catch (err) { url = null; }
        if (url && url.origin === location.origin && qvt.isDocumentUrl(url)) {
            const appRoot = (vm && vm.appRootPath) || "";
            return appRoot && href.indexOf(appRoot) !== 0 ? appRoot + href : href;
        }
        return vm && typeof vm.getLinkPath === "function" ? vm.getLinkPath(href) : href;
    };
    qvt.screenAnchorPath = (anchor, vm, location) => {
        if (!anchor || !vm || !vm.basePath || typeof vm.getLinkPath !== "function" || !location) return null;
        const target = anchor.getAttribute("target");
        if (anchor.hasAttribute("data-browser-navigation") || anchor.hasAttribute("download") || (target && target !== "_self")) return null;
        const raw = anchor.getAttribute("href") || "";
        if (!raw || raw.charAt(0) === "#") return null;
        let url;
        try { url = new URL(raw, location.href); } catch (err) { return null; }
        if (url.origin !== location.origin || qvt.isDocumentUrl(url)) return null;
        const base = (vm.appRootPath || "") + vm.basePath;
        if (url.pathname !== base && url.pathname.indexOf(base + "/") !== 0) return null;
        return vm.getLinkPath(url.pathname + url.search + url.hash);
    };
    // A click on such an anchor goes through the shell, as an m-link's does (Ctrl or Cmd opens the shell address in a new
    // tab); one a component already handled is left alone.
    qvt.onScreenAnchorClick = (event) => {
        if (event.defaultPrevented || event.button !== 0 || event.shiftKey || event.altKey) return;
        const anchor = event.target && event.target.closest ? event.target.closest("a[href]") : null;
        const vm = rootVm();
        const path = qvt.screenAnchorPath(anchor, vm, root.location);
        if (!path || typeof vm.setUrl !== "function") return;
        event.preventDefault();
        if (event.ctrlKey || event.metaKey) root.open(path, "_blank");
        else vm.setUrl(path);
    };

    // The keyboard of a button-menu (its menu has the content class m-button-menu): its rows are plain, so each action is
    // one entry, its own button or link (ACC-UI-041). ArrowDown and ArrowUp move the focus between those, wrapping, Home and
    // End to the first and the last; Enter and Space are the control's own (a dialog's button opens its dialog).
    qvt.buttonMenuControls = (menu) => Array.from(menu.querySelectorAll(".q-item"))
        .map((item) => item.querySelector('a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), [tabindex="0"]'))
        .filter((control) => control && !control.closest("[aria-disabled='true']"));
    qvt.onButtonMenuKeydown = (event) => {
        if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key) || event.altKey || event.ctrlKey || event.metaKey || event.defaultPrevented) return;
        const menu = event.target && event.target.closest ? event.target.closest(".q-menu.m-button-menu") : null;
        if (!menu) return;
        const controls = qvt.buttonMenuControls(menu);
        if (!controls.length) return;
        event.preventDefault();
        const at = controls.findIndex((control) => control === event.target || control.contains(event.target));
        let next;
        if (event.key === "Home") next = 0;
        else if (event.key === "End") next = controls.length - 1;
        else if (at < 0) next = event.key === "ArrowDown" ? 0 : controls.length - 1;
        else next = (at + (event.key === "ArrowDown" ? 1 : controls.length - 1)) % controls.length;
        controls[next].focus();
    };

    /* ========== back layers ========== */

    // What Back closes (plans/archive/Comms-Messaging.md §2.2): each open layer of the page (a sheet, a details pane, a thread, a
    // room opened in a list) pushes a function that closes it and takes it off when it closes another way. pop() closes,
    // in order: an open Quasar dialog or menu (as Esc does), the top layer whose element is shown (a layer in a hidden
    // tray waits), then the page root's own history (base, the desktop and mobile shell's), and answers whether it closed
    // one. What is in front goes first (front(): the floating window that has the focus, else the open tray): while it is
    // there only its layers close, and with none pop answers false, so the caller closes it (Esc closes the tray). within
    // keeps pop to the layers inside an element (Chat's own Esc). Esc asks for the layers only (popups: false, base:
    // false); the shell's Back and Android's back gesture (MainActivity.kt of crates/moqui-mobile) ask for all. While a
    // layer closes, closing is true: a link it follows is a step back, not a new place (the shell's history). Layers are
    // not in the browser's history.
    const backLayers = [];
    const shown = (el) => !el || (el.isConnected !== false && (!el.getClientRects || el.getClientRects().length > 0));
    // an open popup: a dialog or menu that is not leaving (Quasar keeps one in the page for its leave transition)
    const openPopup = () => {
        const doc = root.document;
        if (!doc || !doc.querySelectorAll) return null;
        const list = Array.from(doc.querySelectorAll(".q-dialog .q-dialog__inner, .q-menu")).filter((el) => !/-leave-/.test(el.className || ""));
        return list.length ? list[list.length - 1] : null;
    };
    // Quasar closes its top dialog or menu on Esc (a keydown, then a keyup, both on the window)
    const escapePopup = () => {
        ["keydown", "keyup"].forEach((type) => {
            const event = new root.KeyboardEvent(type, { key: "Escape", code: "Escape", keyCode: 27, which: 27, bubbles: true, cancelable: true });
            if (event.keyCode !== 27) Object.defineProperty(event, "keyCode", { get: () => 27 });
            root.dispatchEvent(event);
        });
    };
    moqui.back = {
        base: null,
        closing: false,
        // the element in front of the page: the floating window with the focus, else the open tray (m-qapps-root's)
        front() {
            const doc = root.document;
            const active = doc && doc.activeElement;
            const float = active && active.closest ? active.closest("[id^='m-float-']") : null;
            if (float) return float;
            const vm = rootVm();
            const tray = vm && vm.trayOpen && doc ? doc.getElementById("m-tray") : null;
            return tray && tray.getClientRects().length ? tray : null;
        },
        // a layer: close() closes it; el, when given, is the element that shows it, and isOpen, when given, keeps it on when
        // close() left it open. Answers the function that takes it off.
        push(close, el, isOpen) {
            const layer = { close, el: el || null, isOpen: isOpen || null };
            backLayers.push(layer);
            return () => { const at = backLayers.indexOf(layer); if (at >= 0) backLayers.splice(at, 1); };
        },
        // a layer while isOpen() of a Vue component is true (watched), in mounted; answers the function that stops it, for
        // beforeUnmount
        track(vm, isOpen, close) {
            if (!vm || typeof vm.$watch !== "function") return () => {};
            let off = null;
            const apply = (open) => {
                if (open && !off) off = moqui.back.push(close, vm && vm.$el && vm.$el.nodeType === 1 ? vm.$el : null, () => !!isOpen());
                else if (!open && off) { off(); off = null; }
            };
            const stop = vm.$watch(() => !!isOpen(), apply, { immediate: true, flush: "sync" });
            return () => { stop(); apply(false); };
        },
        depth() { return backLayers.filter((layer) => shown(layer.el)).length; },
        popupOpen() { return !!openPopup(); },
        pop(options) {
            const opts = options || {};
            if (opts.popups !== false && openPopup()) { escapePopup(); return true; }
            const front = opts.within ? null : moqui.back.front();
            const scope = opts.within || front;
            for (let at = backLayers.length - 1; at >= 0; at--) {
                const layer = backLayers[at];
                if (!shown(layer.el) || (scope && !(layer.el && scope.contains(layer.el)))) continue;
                backLayers.splice(at, 1);
                moqui.back.closing = true;
                try { layer.close(); } catch (err) { console.error("Back: a layer did not close", err); } finally { moqui.back.closing = false; }
                if (layer.isOpen && layer.isOpen() && backLayers.indexOf(layer) < 0) backLayers.splice(at, 0, layer);
                return true;
            }
            if (front || opts.within) return false;
            if (opts.base !== false && typeof moqui.back.base === "function") return !!moqui.back.base();
            return false;
        }
    };

    /* ========== user preferences ========== */

    // The user's preferences in the page are config.preferences (the snapshot the server wrote). moqui.applyPreference(key, value)
    // keeps a new value there and applies at once one the shell reads: QUASAR_DARK (dark mode), QUASAR_LEFT_OPEN (the app drawer), QUASAR_LEFT_MINI (its rail),
    // QUASAR_LEFT_WIDTH (its width),
    // KEYMAP (the key overrides), SHELL_DENSITY (comfortable or compact: the m-density-compact body class) and the THEME_* appearance
    // keys (moqui.applyAppearance). A response to a request
    // that set preferences carries them (the X-Moqui-Preferences header, which moqui.request reads), and they are applied the same
    // way, so a Preferences screen that saves through its own transition needs nothing more; one that saves in the browser alone
    // calls moqui.applyPreference itself. Another key is only kept.
    moqui.preferenceAppliers = {
        QUASAR_DARK: (value, vm) => { if (vm && vm.$q && vm.$q.dark) vm.$q.dark.set(value === "auto" ? "auto" : value === "true"); },
        QUASAR_LEFT_OPEN: (value, vm) => { if (vm && "leftOpen" in vm) vm.leftOpen = value === "true"; },
        QUASAR_LEFT_MINI: (value, vm) => { if (vm && "leftMini" in vm) vm.leftMini = value === "true"; },
        QUASAR_LEFT_WIDTH: (value, vm) => { if (vm && "leftWidth" in vm) vm.leftWidth = moqui.drawerWidth(value); },
        KEYMAP: (value) => { if (!moqui.keymap.setOverrides(value === undefined ? null : value)) console.info("The KEYMAP preference is not JSON of {scope: {action: keys}}, ignored"); },
        SHELL_DENSITY: (value) => moqui.applyDensity(value),
        // the whole app's screen security, on or off at once (plans/archive/Comms-Messaging.md §18.3 phase 21; WebrootChat.js)
        CHAT_SCREEN_SECURITY: (value) => { if (moqui.chat && moqui.chat.screen) moqui.chat.screen.applyApp(value || "off"); }
    };
    moqui.applyPreference = (key, value) => {
        if (!key) return;
        // a key the theme's policy locks keeps the theme's value: the server refuses to save it, so the page does not show it either
        if (!moqui.appearanceAllowed(key)) { console.info("The " + key + " preference is locked by the theme, not applied"); return; }
        const text = value === null || value === undefined ? null : String(value);
        const config = qvt.config || moqui.config;
        if (config) {
            if (!config.preferences) config.preferences = {};
            if (text === null || text === "") delete config.preferences[key];
            else config.preferences[key] = text;
            if (key === "SHELL_DENSITY") config.density = text || "comfortable";
        }
        const applier = moqui.preferenceAppliers[key];
        if (applier) applier(text, rootVm());
    };
    moqui.applyPreferences = (map) => { if (moqui.isPlainObject(map)) Object.keys(map).forEach((key) => moqui.applyPreference(key, map[key])); };
    moqui.onPreferences = moqui.applyPreferences;
    // SHELL_DENSITY: compact puts m-density-compact on the body (the style sheet tightens the page, lists, fields and cards);
    // comfortable, empty or anything else is the default.
    // A screen's density (the density attribute, in the menu data of the path) wins over the preference: on a handheld screen the
    // body has m-density-handheld and never m-density-compact; leaving it puts the preference back.
    // moqui.densityState.compact is the same, for a component that draws otherwise under compact (m-display and m-field: a field that only
    // shows a value is label and value text, plans/archive/MR-Upgrade-Framework.md F1).
    moqui.densityState = root.Vue && root.Vue.reactive ? root.Vue.reactive({ compact: false }) : { compact: false };
    moqui.applyDensity = (value) => {
        moqui.densityPreference = value || "";
        const compact = value === "compact" && moqui.currentScreenDensity !== "handheld";
        const body = root.document && root.document.body;
        const was = !!(body && body.classList && body.classList.contains("m-density-compact"));
        if (body && body.classList) body.classList.toggle("m-density-compact", compact);
        moqui.densityState.compact = compact;
        // the lists' columns are measured again at the other density's sizes (moqui.listColumns, defined below)
        if (was !== compact && moqui.listColumns) moqui.listColumns.tables.forEach((table) => moqui.listColumns.schedule(table, true));
    };
    moqui.densityPreference = "";
    moqui.currentScreenDensity = "";
    // The density of the screen shown: that of the deepest screen of the path (the menu data) that sets one, else "".
    moqui.screenDensity = (navMenuList) => {
        const list = Array.isArray(navMenuList) ? navMenuList : [];
        for (let index = list.length - 1; index >= 0; index--) if (list[index] && list[index].density) return String(list[index].density);
        return "";
    };
    moqui.setScreenDensity = (density) => {
        moqui.currentScreenDensity = density || "";
        const body = root.document && root.document.body;
        if (body && body.classList) body.classList.toggle("m-density-handheld", density === "handheld");
        moqui.applyDensity(moqui.densityPreference);
    };
    // A list cell's text wraps (WebrootVue.qvt.css, the list cells). A field that asks to keep its text to one line (style m-clip)
    // is cut with an ellipsis and shows whole on hover, as its title, set as the pointer comes over it while it is cut and taken
    // off when it no longer is (a row drawn again with other data keeps its elements); a title of its own stays. The title it has
    // now, or null. The page's one mouseover listener (an element entered, not each move) returns at once outside an m-clip.
    const CLIPPED = ".q-table .tbody .td .m-clip";
    moqui.clippedCell = (target) => {
        const item = target && target.closest ? target.closest(CLIPPED) : null;
        if (!item || (item.hasAttribute("title") && !item.hasAttribute("data-m-clipped"))) return item ? item.getAttribute("title") : null;
        if (item.scrollWidth > item.clientWidth + 1) {
            item.setAttribute("title", String(item.textContent || "").replace(/\s+/g, " ").trim());
            item.setAttribute("data-m-clipped", "");
            return item.getAttribute("title");
        }
        item.removeAttribute("title");
        item.removeAttribute("data-m-clipped");
        return null;
    };
    // A touch screen has no hover: a tap on a cut m-clip text that is not a link or a control of its cell opens it whole
    // (m-clip-open), and a tap again closes it. A link's tap opens what it links to, whose screen shows the whole text.
    moqui.clippedTap = (target) => {
        const item = target && target.closest ? target.closest(CLIPPED) : null;
        if (!item) return false;
        const control = target.closest("a, button, input, select, textarea, [tabindex]");
        if (control && control.closest(".td") === item.closest(".td") && !item.classList.contains("m-clip-open")) return false;
        if (!item.classList.contains("m-clip-open") && !(item.scrollWidth > item.clientWidth + 1)) return false;
        item.classList.toggle("m-clip-open");
        return true;
    };
    if (root.document && root.document.addEventListener) {
        root.document.addEventListener("mouseover", (event) => {
            if (event.target && event.target.closest && event.target.closest(CLIPPED)) moqui.clippedCell(event.target);
        });
        root.document.addEventListener("pointerup", (event) => {
            if (event.pointerType === "touch") moqui.clippedTap(event.target);
        });
    }

    // Columns chosen by width (docs/ui/Qvt-Client.md, Lists by width). A list (the grid ScreenQvt.js writes with v-m-columns, and
    // m-static-form-list's) shows the columns that fit its width: as it narrows, the column of the largest priority number goes
    // first, of one priority the rightmost first, and as it widens they come back; a column the list is filtered by (a find
    // parameter of one of its fields) is never left out. A column's priority is the one its fields declare (form-list field
    // priority, 1 kept longest), else: the first column 1, never left out; a column of links, buttons, inputs, numbers or
    // statuses 2, and the first column of text that wraps (a name) 2; the rest by its width on one line, up to 10rem (an id, a
    // date, a code) 3, up to 20rem 4, longer text 5. A column needs its width on one line, and one whose text wraps half that,
    // at least 10rem and at least its narrowest (its longest word, its title), so a long name takes a second line before a
    // column goes. The columns are those the list draws, with the user's choice (select-columns) already applied by the server:
    // width only leaves out of what the user chose. The header's +n control (its title names them) shows the columns left out,
    // the list then scrolling sideways, and fits them again. A list without a header row is left as it is.
    const listColumns = moqui.listColumns = {
        // a column left out comes back only with this much more room than it needs, so a scroll bar that comes and goes with the
        // rows' height does not flip it
        slack: 24,
        // the room of the +n control
        control: 40,
        // what a data cell holds that keeps its column (priority 2)
        stays: ".q-btn, .q-field, input:not([type=hidden]), select, textarea, .q-checkbox, .q-toggle, .q-radio, .q-chip, .m-status, " +
            ".currency, .BigDecimal, .Long, .Integer, .Double, .text-right",
        links: "a[href], .m-link-text",
        // The default priority of each column, of {declared, stays, link, wraps, natural} (natural: its width on one line), in order.
        priorities(columns, rem) {
            let named = false;
            return columns.map((column, index) => {
                const text = index > 0 && column.wraps && !column.stays && !column.link;
                const first = text && !named;
                if (text) named = true;
                if (column.declared > 0) return column.declared;
                if (index === 0) return 1;
                if (column.stays || column.link || first) return 2;
                return column.natural <= 10 * rem ? 3 : column.natural <= 20 * rem ? 4 : 5;
            });
        },
        // the width a column needs, from its width on one line and its narrowest
        needOf(natural, least, rem) {
            if (natural <= least + 1) return natural;
            return Math.min(natural, Math.max(least, 10 * rem, natural / 2));
        },
        // The columns to leave out of a room, by index in order: of {priority, need, was, keep} (was: left out now; keep: the list
        // is filtered by it), the largest priority number first and of one priority the rightmost, until the rest fit; never one
        // of priority 1 nor one kept. With any left out, the room of the +n control is kept.
        plan(columns, room) {
            const need = (column) => column.need + (column.was ? listColumns.slack : 0);
            const order = columns.map((column, index) => index).filter((index) => columns[index].priority > 1 && !columns[index].keep)
                .sort((a, b) => columns[b].priority - columns[a].priority || b - a);
            const leave = (space) => {
                let total = columns.reduce((sum, column) => sum + need(column), 0);
                const out = [];
                for (const index of order) {
                    if (total <= space) break;
                    out.push(index);
                    total -= need(columns[index]);
                }
                return out;
            };
            let out = leave(room);
            if (out.length) out = leave(room - listColumns.control);
            return out.sort((a, b) => a - b);
        },
        // Whether a find parameter (a value of the field, or of its range or period) is set for any of the fields.
        filters(fields, params) {
            return (fields || []).some((field) => ["", "_from", "_thru", "_period", "_pdate"].some((suffix) => {
                const value = params.get(field + suffix);
                return value !== null && value !== undefined && String(value).trim() !== "";
            }));
        },
        // the find parameters of a list: the page's, and the list's own in-place query (m-static-form-list's data-list-query)
        paramsOf(table) {
            const params = new URLSearchParams(root.location ? root.location.search : "");
            const own = table.getAttribute("data-list-query");
            if (own) new URLSearchParams(own).forEach((value, key) => params.set(key, value));
            return params;
        },
        // the rows of a list's grid, and the cells of a row, not those of a list inside a cell nor the +n control
        rowsOf: (table) => Array.from(table.querySelectorAll(".tr")).filter((row) => row.closest(".table") === table),
        // (a cell by its class, td or th: an element without one is no table cell in the CSS, whatever its role)
        cellsOf: (row) => Array.from(row.querySelectorAll(".td, .th")).filter((cell) => cell.closest(".tr") === row && !cell.classList.contains("m-cols-more")),
        // the head row, its cells, the selection cells before the columns, and the rows of as many cells (not a sub-row)
        layout(table) {
            const head = table.querySelector(":scope > .thead > .tr");
            if (!head) return null;
            const heads = listColumns.cellsOf(head);
            let offset = 0;
            while (offset < heads.length && heads[offset].classList.contains("m-sel")) offset++;
            const rows = listColumns.rowsOf(table).map((row) => ({ row, cells: listColumns.cellsOf(row) })).filter((entry) => entry.cells.length === heads.length);
            return { head, heads, offset, rows };
        },
        // the width of each head cell, the selection's first: its layout width, which a transform (a dialog's opening scale) does
        // not change
        widths: (lay) => lay.heads.map((cell) => cell.offsetWidth),
        // Whether a box's width follows its content: an inline or table box, a float, an absolute one, or a flex item that does not
        // grow from an auto basis (a col-auto).
        sized(el) {
            const style = root.getComputedStyle(el);
            if (!/^(block|flex|grid|flow-root|list-item)$/.test(style.display) || style.float !== "none" || /^(absolute|fixed)$/.test(style.position)) return true;
            const parent = el.parentElement;
            if (!parent) return false;
            const outer = root.getComputedStyle(parent);
            return /flex$/.test(outer.display) && !/column/.test(outer.flexDirection) && parseFloat(style.flexGrow) === 0 && style.flexBasis === "auto";
        },
        // The box a list's room is read from: its q-table__container, unless it or a box above it has a width that follows its content
        // (a list in a panel's table cell or a col-auto); then the box above the highest such, which keeps its width as columns are
        // left out. Read once, as the grid is attached.
        boxOf(table) {
            const container = table.closest(".q-table__container") || table.parentElement;
            let box = container;
            for (let el = container; el && el.parentElement && el !== root.document.body; el = el.parentElement) {
                if (listColumns.sized(el)) box = el.parentElement;
            }
            return box;
        },
        // The room a list's grid has, 0 when it is not shown: read while the grid is as wide as it could be (m-cols-probe), its
        // container's inner width, which a box with a max-width (a dialog's card) then gives, and no more than the inner width of the
        // box that keeps its width (boxOf), for a container that would grow past it (a col-auto).
        roomOf(table) {
            const container = table.closest(".q-table__container") || table.parentElement;
            const box = table._mColsBox || listColumns.boxOf(table);
            if (!container || !table.getClientRects().length) return 0;
            const inner = (el) => {
                const style = root.getComputedStyle(el);
                return el.clientWidth - (parseFloat(style.paddingLeft) || 0) - (parseFloat(style.paddingRight) || 0);
            };
            return box && box !== container ? Math.min(inner(container), inner(box)) : inner(container);
        },
        // a column's title: the text of its head's title, not of the sort links' icons in it
        titleOf: (cell) => Array.from((cell.querySelector(".form-title") || cell).childNodes)
            .filter((node) => !(node.nodeType === 1 && node.matches(".form-order-by, .q-icon"))).map((node) => node.textContent || "").join("")
            .replace(/\s+/g, " ").trim(),
        // The columns of a measured grid: each one's priority and need (natural and least by column, the selection's left out). What
        // a column holds is read from its data rows, not the first, second or last (add) rows nor the total row.
        describe(table, lay, natural, least) {
            const rem = parseFloat(root.getComputedStyle(root.document.documentElement).fontSize) || 16;
            const given = table._mColsDeclared || {};
            const declared = Array.isArray(given.priorities) ? given.priorities : [];
            const body = lay.rows.filter((entry) => entry.row !== lay.head && !entry.row.matches(".first, .second, .last, .m-total-row"));
            const holds = (index, selector) => body.some((entry) => !!entry.cells[lay.offset + index].querySelector(selector));
            const columns = natural.map((width, index) => ({ declared: Number(declared[index]) || 0, stays: holds(index, listColumns.stays),
                link: holds(index, listColumns.links), wraps: width > least[index] + 1, natural: width }));
            const priorities = listColumns.priorities(columns, rem);
            return columns.map((column, index) => ({ priority: priorities[index], need: listColumns.needOf(column.natural, least[index], rem) }));
        },
        // Fits a measured grid to its room: the columns left out are m-col-off in every row, and the head has the +n control while
        // any is, which shows them all (all: the list scrolls) or fits them again. Nothing is written when the room, the rows and
        // what is left out are as the last fit left them.
        apply(table, room, fresh) {
            const lay = listColumns.layout(table);
            const columns = table._mCols;
            if (!lay || !columns || lay.heads.length - lay.offset !== columns.length) return;
            const was = table._mColsOut || [];
            const given = table._mColsDeclared || {};
            const fields = Array.isArray(given.fields) ? given.fields : [];
            const params = listColumns.paramsOf(table);
            const out = listColumns.plan(columns.map((column, index) => Object.assign({ was: was.includes(index), keep: listColumns.filters(fields[index], params) }, column)),
                room - (table._mColsFixed || 0));
            const key = [room, out.join(","), !!table._mColsAll, lay.rows.length].join(":");
            if (!fresh && key === table._mColsKey) return;
            table._mColsKey = key;
            table._mColsOut = out;
            table._mColsRoom = room;
            const off = table._mColsAll ? [] : out;
            lay.rows.forEach((entry) => columns.forEach((column, index) => entry.cells[lay.offset + index].classList.toggle("m-col-off", off.includes(index))));
            let more = Array.from(lay.head.children).find((cell) => cell.classList.contains("m-cols-more"));
            if (!out.length) {
                if (more) {
                    // the focus on the control goes to the head row, not to the page's start
                    if (more.contains(root.document.activeElement)) {
                        lay.head.setAttribute("tabindex", "-1");
                        lay.head.focus({ preventScroll: true });
                    }
                    more.remove();
                }
                return;
            }
            if (!more) {
                more = root.document.createElement("div");
                more.className = "th m-cols-more";
                more.setAttribute("role", "columnheader");
                const button = root.document.createElement("button");
                button.type = "button";
                button.className = "m-cols-more-btn";
                button.addEventListener("click", () => {
                    table._mColsAll = !table._mColsAll;
                    listColumns.schedule(table, false);
                });
                more.appendChild(button);
            }
            // the last cell of the head, also after the client drew its columns again
            if (lay.head.lastElementChild !== more) lay.head.appendChild(more);
            const button = more.firstChild;
            const names = out.map((index) => listColumns.titleOf(lay.heads[lay.offset + index])).filter((name) => name).join(", ");
            const all = !!table._mColsAll;
            button.textContent = (all ? "−" : "+") + out.length;
            const text = all ? "Fit the columns to the width" : "Show the columns left out for the width";
            button.title = (moqui.l10n ? moqui.l10n.localize(text) : text) + (names ? ": " + names : "");
            button.setAttribute("aria-label", button.title);
            button.setAttribute("aria-expanded", all ? "true" : "false");
        },
        pending: new Set(),
        frame: 0,
        // the grids attached, measured again when the density changes (moqui.applyDensity)
        tables: new Set(),
        // Fits a grid in the next frame, measuring it again first when its rows changed (again).
        schedule(table, again) {
            if (again) table._mCols = null;
            listColumns.pending.add(table);
            if (listColumns.frame) return;
            const next = root.requestAnimationFrame ? root.requestAnimationFrame.bind(root) : (fn) => root.setTimeout(fn, 16);
            listColumns.frame = next(() => listColumns.run());
        },
        // The grids waiting, together: their rooms read, then each layout a measure needs written for all of them before any is read
        // (each column on one line, then each at its narrowest), then each fitted. The probe and a measure change the grid's height
        // for a moment, so the scroll places of the boxes around the grids (and the page's) are put back after them.
        run() {
            listColumns.frame = 0;
            const tables = Array.from(listColumns.pending).filter((table) => table.isConnected);
            listColumns.pending.clear();
            if (!tables.length) return;
            const scrolled = new Map();
            const keep = (el) => { if (el && !scrolled.has(el) && (el.scrollTop || el.scrollLeft)) scrolled.set(el, [el.scrollTop, el.scrollLeft]); };
            tables.forEach((table) => { for (let el = table.parentElement; el; el = el.parentElement) keep(el); });
            keep(root.document.scrollingElement);
            tables.forEach((table) => table.classList.add("m-cols-probe"));
            // a grid not laid out as a table (a page without WebrootVue.qvt.css) has no columns to fit: no room
            const rooms = tables.map((table) => (root.getComputedStyle(table).display === "table" ? listColumns.roomOf(table) : 0));
            tables.forEach((table) => table.classList.remove("m-cols-probe"));
            const measured = tables.filter((table, index) => !table._mCols && rooms[index] > 0);
            const lays = measured.map((table) => listColumns.layout(table));
            const measure = (mode) => {
                measured.forEach((table, index) => {
                    table.classList.remove("m-cols-natural", "m-cols-least");
                    if (mode && lays[index]) table.classList.add(mode);
                });
                return mode ? lays.map((lay) => (lay ? listColumns.widths(lay) : null)) : null;
            };
            lays.forEach((lay) => { if (lay) lay.rows.forEach((entry) => entry.cells.forEach((cell) => cell.classList.remove("m-col-off"))); });
            const natural = measure("m-cols-natural");
            const least = measure("m-cols-least");
            measure(null);
            // the selection column's width is kept out of the room; the others are the columns
            measured.forEach((table, index) => {
                const lay = lays[index];
                if (!lay) return;
                table._mColsFixed = natural[index].slice(0, lay.offset).reduce((sum, width) => sum + width, 0);
                table._mCols = listColumns.describe(table, lay, natural[index].slice(lay.offset), least[index].slice(lay.offset));
            });
            tables.forEach((table, index) => { if (rooms[index] > 0) listColumns.apply(table, rooms[index], measured.includes(table)); });
            scrolled.forEach(([top, left], el) => { el.scrollTop = top; el.scrollLeft = left; });
        },
        observer: null,
        // what the measure of a grid's rows depends on: their number and their text, not the +n control's
        textOf(table) {
            const more = table.querySelector(":scope > .thead .m-cols-more");
            return listColumns.rowsOf(table).length + ":" + (table.textContent.length - (more ? more.textContent.length : 0));
        },
        // A grid's life (the v-m-columns directive): the box its room is read from observed for its width, its declared priorities
        // and the fields of its columns kept, and measured again when its rows or their text changed (an update that only typed in
        // a row's input keeps the measure).
        attach(table, declared) {
            if (!table || !table.classList || !table.querySelectorAll || !root.document) return;
            table._mColsDeclared = declared;
            table._mColsText = listColumns.textOf(table);
            listColumns.tables.add(table);
            const box = listColumns.boxOf(table);
            if (root.ResizeObserver && box) {
                if (!listColumns.observer) {
                    listColumns.observer = new root.ResizeObserver((entries) => entries.forEach((entry) =>
                        (entry.target._mColsTables || []).forEach((each) => listColumns.schedule(each, false))));
                }
                // the container and the box that keeps its width, when that is another
                const container = table.closest(".q-table__container") || table.parentElement;
                [container, box].filter((el, index, all) => el && all.indexOf(el) === index).forEach((el) => {
                    if (!el._mColsTables) {
                        el._mColsTables = new Set();
                        listColumns.observer.observe(el);
                    }
                    el._mColsTables.add(table);
                });
                table._mColsBox = box;
                table._mColsContainer = container;
            }
            listColumns.schedule(table, true);
            const fonts = root.document.fonts;
            if (fonts && fonts.status === "loading" && fonts.ready) fonts.ready.then(() => listColumns.schedule(table, true));
        },
        changed(table, declared) {
            if (!table || !table.classList || !table.querySelectorAll) return;
            if (!table._mColsBox && root.ResizeObserver) { listColumns.attach(table, declared); return; }
            const text = listColumns.textOf(table);
            const again = text !== table._mColsText || JSON.stringify(declared) !== JSON.stringify(table._mColsDeclared);
            table._mColsDeclared = declared;
            table._mColsText = text;
            listColumns.schedule(table, again);
        },
        detach(table) {
            if (!table) return;
            listColumns.pending.delete(table);
            listColumns.tables.delete(table);
            [table._mColsContainer, table._mColsBox].forEach((el) => {
                if (!el || !el._mColsTables) return;
                el._mColsTables.delete(table);
                if (!el._mColsTables.size && listColumns.observer) {
                    listColumns.observer.unobserve(el);
                    el._mColsTables = null;
                }
            });
            table._mColsBox = null;
            table._mColsContainer = null;
        }
    };
    // v-m-columns on a list's grid (ScreenQvt.js writes it; m-static-form-list adds it to its grid): its value is {fields, priorities}:
    // the field names of each column, by which a find parameter keeps it, and the priority each declares (0 for none), or none.
    qvt.columnsDirective = {
        mounted(el, binding) { listColumns.attach(el, binding.value); },
        updated(el, binding) { listColumns.changed(el, binding.value); },
        unmounted(el) { listColumns.detach(el); }
    };
    // The appearance (docs/ui/Qvt-Client.md, Appearance): config.appearance is what org.moqui.ui.ShellServices.get#Appearance built
    // for the theme (after its STRT_APPEARANCE_SERVICE extensions): the color schemes, the fonts, the default scheme, the policy and the
    // user's THEME_* values it allows. The scheme shown is the user's, else the theme's default: a style sheet (the apps colorSchemeCss
    // transition) linked as m-color-scheme, none for one without colors. A font sets its --m-font-* token on the html element and links
    // its style sheet; with no font of the user's the scheme's own (its fonts) counts. The sizes and line height set tokens there too.
    // The accent colors (THEME_PRIMARY_COLOR, and THEME_PRIMARY_COLOR_DARK for dark mode, the light one when it is empty) are --q-primary
    // in the m-accent style, over the scheme and the Quasar brand, when they are CSS colors. THEME_COLOR_OVERRIDES is JSON of
    // {token: {light, dark}} (a value per mode, either may be missing): the user's own tokens over the scheme (m-scheme-colors), with
    // the rules of a scheme's sheet.
    // Motion, links and corners are body classes. An empty or unknown value is the default. A key the policy locks
    // (moqui.appearanceAllowed) has no control in the page, and the server refuses it.
    moqui.appearanceKeys = ["THEME_COLOR_SCHEME", "THEME_FONT_BODY", "THEME_FONT_HEADING", "THEME_FONT_MONO", "THEME_SIZE_SMALL", "THEME_SIZE_LARGE",
        "THEME_PRIMARY_COLOR", "THEME_PRIMARY_COLOR_DARK", "THEME_COLOR_OVERRIDES", "THEME_MOTION", "THEME_LINE_HEIGHT", "THEME_LINKS_UNDERLINE", "THEME_RADIUS"];
    moqui.appearanceSizes = ["0.9", "1", "1.1", "1.25", "1.4"];
    moqui.isCssColor = (value) => typeof value === "string" &&
        /^(#[0-9a-fA-F]{3,8}|(rgba?|hsla?|oklch|oklab|lab|lch)\([0-9a-zA-Z.,%\s/+-]{1,80}\))$/.test(value.trim());
    const appearanceConfig = () => {
        const config = qvt.config || moqui.config || {};
        if (!config.appearance) config.appearance = {};
        const appearance = config.appearance;
        ["colorSchemes", "fonts", "themes"].forEach((name) => { if (!Array.isArray(appearance[name])) appearance[name] = []; });
        if (!moqui.isPlainObject(appearance.values)) appearance.values = {};
        if (!moqui.isPlainObject(appearance.policy)) appearance.policy = {};
        return appearance;
    };
    // whether the theme's policy lets the user change the preference `key` (its policy.lockedKeys)
    moqui.appearanceAllowed = (key) => {
        const locked = appearanceConfig().policy.lockedKeys;
        return !(Array.isArray(locked) && locked.includes(key));
    };
    // The themes the user may choose (appearance.themes, the Quasar themes; docs/ui/Qvt-Client.md, Themes) and the one shown. The account
    // menu's Theme lists them when there are two or more and the theme's policy leaves the choice open (policy.theme, policy.appearance).
    moqui.appearanceThemes = () => appearanceConfig().themes;
    // the page made again from the server, as after a change of theme
    moqui.reloadPage = () => root.location.reload();
    moqui.currentThemeId = () => appearanceConfig().screenThemeId || "";
    moqui.themeChoiceAllowed = () => {
        const appearance = appearanceConfig();
        return appearance.themes.length > 1 && appearance.policy.theme !== false && appearance.policy.appearance !== false;
    };
    // the scheme shown: the user's when it is one of the theme's, else the theme's default
    moqui.appearanceScheme = () => {
        const appearance = appearanceConfig();
        const find = (id) => id ? appearance.colorSchemes.find((scheme) => scheme.id === id) : null;
        return find(appearance.values.THEME_COLOR_SCHEME) || find(appearance.defaultSchemeId) || null;
    };
    // The declarations of one mode's tokens, as a scheme's sheet has them (crates/moqui-core/src/screen/sri/appearance.rs): a brand
    // color as --q-* !important, another as --m-*, in dark mode the panel and page also as Quasar's dark and the link giving way to the
    // dark accent. A name or value that could end its declaration is left out.
    moqui.appearanceBrand = ["primary", "secondary", "accent", "positive", "negative", "info", "warning"];
    moqui.schemeColorDecls = (colors, dark) => {
        const decls = [];
        if (!moqui.isPlainObject(colors)) return decls;
        Object.keys(colors).sort().forEach((name) => {
            const value = String(colors[name] === null || colors[name] === undefined ? "" : colors[name]).trim();
            if (!/^[a-z][a-z0-9-]{0,40}$/.test(name) || !value || /[;{}<>\\"'!]/.test(value)) return;
            if (moqui.appearanceBrand.includes(name)) decls.push("--q-" + name + ":" + value + " !important");
            else if (dark && name === "link") decls.push("--m-link:var(--m-accent-dark-link, " + value + ")");
            else decls.push("--m-" + name + ":" + value);
            if (dark && name === "panel-bg") decls.push("--q-dark:" + value + " !important");
            if (dark && name === "page-bg") decls.push("--q-dark-page:" + value + " !important");
        });
        return decls;
    };
    // html body: over the scheme's body selectors whatever the order of the sheets
    const modeCss = (light, dark) => (light.length ? "html body:not(.body--dark) { " + light.join("; ") + "; }\n" : "") +
        (dark.length ? "html body.body--dark { " + dark.join("; ") + "; }\n" : "");
    // The appearance's revision, counted up when the colors on the page may have changed (a scheme's sheet loaded, the accent or the
    // user's tokens set): what draws with resolved colors (m-chart, a report panel's flame graph) watches it and draws again, as it
    // does for a change of dark mode. Reactive.
    moqui.appearanceState = root.Vue && root.Vue.reactive ? root.Vue.reactive({ revision: 0 }) : { revision: 0 };
    const appearanceChanged = () => { moqui.appearanceState.revision++; };
    // onload: called when the sheet of a new href has loaded
    const setStyleLink = (id, href, onload) => {
        const doc = root.document;
        if (!doc || !doc.getElementById) return;
        let link = doc.getElementById(id);
        if (!href) { if (link) link.remove(); return; }
        if (!link) {
            link = doc.createElement("link");
            link.rel = "stylesheet";
            link.id = id;
            doc.head.appendChild(link);
        }
        if (link.getAttribute("href") !== href) {
            link.onload = onload || null;
            link.setAttribute("href", href);
        }
    };
    const setStyleText = (id, css) => {
        const doc = root.document;
        if (!doc || !doc.getElementById) return;
        let style = doc.getElementById(id);
        if (!css) { if (style) style.remove(); return; }
        if (!style) {
            style = doc.createElement("style");
            style.id = id;
            doc.head.appendChild(style);
        }
        if (style.textContent !== css) style.textContent = css;
    };
    const setToken = (element, name, value, important) => {
        if (!element || !element.style) return;
        if (value) element.style.setProperty(name, value, important ? "important" : "");
        else element.style.removeProperty(name);
    };
    moqui.colorSchemeHref = (scheme) => scheme && scheme.custom ?
        (moqui.appRootPath || "") + "/apps/colorSchemeCss?colorSchemeId=" + encodeURIComponent(scheme.id) + "&v=" + encodeURIComponent(scheme.version || "") : null;
    // the host a font option's style sheet loads from when it is not this server ("Google" for Google Fonts), else ""
    moqui.fontRemoteHost = (href) => {
        const match = /^(?:https?:)?\/\/([^/?#:]+)/i.exec(String(href || ""));
        if (!match) return "";
        const host = match[1].toLowerCase();
        if (root.location && host === String(root.location.hostname || "").toLowerCase()) return "";
        return /(^|\.)(googleapis|gstatic)\.com$/.test(host) ? "Google" : host;
    };
    moqui.applyAppearance = (key, value) => {
        const doc = root.document;
        const html = doc && doc.documentElement, body = doc && doc.body;
        const appearance = appearanceConfig();
        const text = value === null || value === undefined ? "" : String(value);
        if (text) appearance.values[key] = text;
        else delete appearance.values[key];
        const fontRoles = { THEME_FONT_BODY: "body", THEME_FONT_HEADING: "heading", THEME_FONT_MONO: "mono" };
        const applyFont = (fontKey) => {
            const role = fontRoles[fontKey];
            const scheme = moqui.appearanceScheme();
            const id = appearance.values[fontKey] || (scheme && scheme.fonts && scheme.fonts[role]) || "";
            const font = id ? appearance.fonts.find((option) => option.id === id) : null;
            setToken(html, "--m-font-" + role, font && font.family);
            setStyleLink("m-font-" + role, font && font.stylesheet);
        };
        if (key === "THEME_COLOR_SCHEME") {
            // drawn again now (a scheme with no sheet) and when the new sheet has loaded
            setStyleLink("m-color-scheme", moqui.colorSchemeHref(moqui.appearanceScheme()), appearanceChanged);
            appearanceChanged();
            // the scheme's own fonts follow it
            Object.keys(fontRoles).forEach(applyFont);
        } else if (fontRoles[key]) {
            applyFont(key);
        } else if (key === "THEME_SIZE_SMALL" || key === "THEME_SIZE_LARGE") {
            const scale = moqui.appearanceSizes.includes(text) && text !== "1" ? text : "";
            setToken(html, key === "THEME_SIZE_SMALL" ? "--m-fs-small-scale" : "--m-fs-large-scale", scale);
        } else if (key === "THEME_LINE_HEIGHT") {
            setToken(html, "--m-line-height", text === "relaxed" ? "1.75" : "");
        } else if (key === "THEME_PRIMARY_COLOR" || key === "THEME_PRIMARY_COLOR_DARK") {
            const color = (name) => {
                const value = appearance.values[name] || "";
                if (value && !moqui.isCssColor(value)) console.info("The " + name + " preference is not a CSS color, ignored");
                return moqui.isCssColor(value) ? value.trim() : "";
            };
            const light = color("THEME_PRIMARY_COLOR"), dark = color("THEME_PRIMARY_COLOR_DARK") || light;
            setStyleText("m-accent", modeCss(light ? ["--q-primary:" + light + " !important"] : [],
                dark ? ["--q-primary:" + dark + " !important", "--m-accent-dark-link:color-mix(in srgb, " + dark + " 60%, white)"] : []));
            appearanceChanged();
        } else if (key === "THEME_COLOR_OVERRIDES") {
            let overrides = null;
            try { overrides = text ? JSON.parse(text) : null; } catch (e) { console.info("The THEME_COLOR_OVERRIDES preference is not JSON, ignored"); }
            const light = {}, dark = {};
            if (moqui.isPlainObject(overrides)) Object.keys(overrides).forEach((name) => {
                const entry = overrides[name];
                if (!moqui.isPlainObject(entry)) return;
                if (entry.light) light[name] = entry.light;
                if (entry.dark) dark[name] = entry.dark;
            });
            setStyleText("m-scheme-colors", modeCss(moqui.schemeColorDecls(light, false), moqui.schemeColorDecls(dark, true)));
            appearanceChanged();
        } else if (body && body.classList) {
            if (key === "THEME_MOTION") {
                body.classList.toggle("m-motion-reduce", text === "reduce");
                body.classList.toggle("m-motion-full", text === "full");
            } else if (key === "THEME_LINKS_UNDERLINE") {
                body.classList.toggle("m-links-underline", text === "true");
            } else if (key === "THEME_RADIUS") {
                body.classList.toggle("m-radius-square", text === "square");
                body.classList.toggle("m-radius-round", text === "round");
            }
        }
    };
    moqui.appearanceKeys.forEach((key) => { moqui.preferenceAppliers[key] = (value) => moqui.applyAppearance(key, value); });
    // when the page starts: each key from the user's values (the server linked the scheme and font sheets already)
    moqui.applyAppearanceAll = () => {
        const values = Object.assign({}, appearanceConfig().values);
        moqui.appearanceKeys.forEach((key) => moqui.applyAppearance(key, values[key]));
    };
    // SHELL_START_APP: the /qapps address with no path opens that app (config.startApp, set by the server only for an app the user
    // may open) in place of the app list.
    moqui.startPath = (pathname, linkBasePath, startApp) => {
        const base = linkBasePath || "/qapps";
        if (!startApp || (pathname !== base && pathname !== base + "/")) return pathname;
        return base + "/" + startApp;
    };
    const notify = (options) => {
        const vm = rootVm();
        if (vm && vm.$q) vm.$q.notify(options);
        else console.info(options.message);
    };
    const addNotify = (message, type, link, icon) => { if (rootVm()) rootVm().addNotify(message, type, link, icon); };

    /* ========== notify and error handling ========== */

    moqui.notifyOpts = { timeout: 1500, type: "positive" };
    moqui.notifyOptsInfo = { timeout: 5000, type: "info" };
    moqui.notifyOptsError = { timeout: 15000, type: "negative" };

    // Whether a link leaves the application: another scheme or host. A path, a relative link and a URL of this origin stay in the shell.
    moqui.isExternalLink = (link) => {
        const text = String(link || "").trim();
        if (/^\/\//.test(text)) return true;
        if (!/^[a-z][a-z0-9+.-]*:/i.test(text)) return false;
        const location = root.location;
        return !(location && location.origin && (text === location.origin || text.indexOf(location.origin + "/") === 0));
    };
    // Follow a link of a message or notification: an app link through the shell ($root.setUrl), an external one in a new window,
    // or by the system when an app around the page (window.moquiDesktop) opens it.
    moqui.openLink = (link) => {
        // a javascript: or data: link is not followed (SEC-CLU-06)
        const text = moqui.followableLink(link);
        if (!text) return;
        if (moqui.isExternalLink(text)) {
            if (root.moquiDesktop && root.moquiDesktop.openExternal) Promise.resolve(root.moquiDesktop.openExternal(text)).catch((err) => console.info("The link was not opened", err));
            else if (root.open) root.open(text, "_blank", "noopener");
            return;
        }
        const location = root.location;
        const path = location && location.origin && text.indexOf(location.origin) === 0 ? text.slice(location.origin.length) || "/" : text;
        // a link to a card of Assist opens it over the page the user is on (js/WebrootAssistWorkers.js)
        const workers = rootVm() && moqui.assist && moqui.assist.state && moqui.assist.state.available && moqui.assist.workers;
        const card = workers && path.split(/[?#]/)[0] === rootVm().linkBasePath ? workers.linkOf(path) : null;
        if (card) workers.openAt(card.conversationId, card.taskId);
        else if (rootVm() && rootVm().setUrl) rootVm().setUrl(path);
        else if (location) location.href = path;
    };
    // The vault screens (docs/security/Vaults.md, "The vault screens' policy"): a path under /qapps/ or /apps/ naming one of
    // vault@screen-names, which /qapps gives as config.vaultScreens, told as the server tells it (moqui-core web/vault_policy.rs).
    // The server gives a request that resolves to a vault screen the vault screens' Content-Security-Policy, and tells the page it
    // served that way (config.vaultDocument); setUrl loads the page anew to go to a vault screen from a page that was not, so the
    // vault worker runs only in a page with that policy. A name alone (a Knowledge page called Vault) is not a vault screen to the
    // server; the page served for such a path is not loaded again for it (documentPath), so that never loops. Leaving one keeps the page under that policy until the next full load; the
    // vault's own page locks its keys on leaving for anything but the vault's screens (and what reads its open session).
    moqui.vaultScreens = [];
    moqui.vaultDocument = false;
    const PAGE_BODY_KEY = "moqui.pageBody";
    moqui.isVaultPath = (path) => {
        const names = moqui.vaultScreens;
        if (!names || !names.length || !path) return false;
        let bare = String(path).split(/[?#]/)[0];
        const appRoot = (moqui.config && moqui.config.appRootPath) || "";
        if (appRoot && bare.indexOf(appRoot + "/") === 0) bare = bare.slice(appRoot.length);
        const segments = bare.split("/").filter((segment) => segment.length > 0);
        if (segments[0] !== "qapps" && segments[0] !== "apps") return false;
        return segments.slice(1).some((segment) => {
            let name = segment;
            try { name = decodeURIComponent(segment); } catch (e) { /* a malformed escape is kept as written */ }
            return names.indexOf(name.split(".")[0]) >= 0;
        });
    };
    // The Quasar Notify action of a message with a link: a button that follows it.
    moqui.linkNotifyAction = (link, linkText) => ({ label: linkText || (moqui.l10n ? moqui.l10n.localize("Open") : "Open"), color: "white", noCaps: true,
        handler: () => moqui.openLink(link) });

    // The messages, errors and validation errors of an answer as notifications. A message is a text or a map
    // {message, type, link, linkText}: with a link the notification has a button (linkText, "Open" by default) that follows it.
    moqui.notifyMessages = (messages, errors, validationErrors) => {
        let notified = false;
        const show = (options, message, type) => {
            notify(Object.assign({}, options, { message }));
            addNotify(message, type || options.type);
            notified = true;
        };
        if (messages) {
            (Array.isArray(messages) ? messages : [messages]).forEach((item) => {
                if (moqui.isPlainObject(item)) {
                    const type = moqui.getQuasarColor(item.type) || "info";
                    const options = Object.assign({}, moqui.notifyOptsInfo, { type, message: item.message });
                    if (item.link) options.actions = [moqui.linkNotifyAction(item.link, item.linkText)];
                    notify(options);
                    addNotify(item.message, type, item.link || undefined);
                    notified = true;
                } else if (item !== null && item !== undefined && item !== "") show(moqui.notifyOptsInfo, item, "info");
            });
        }
        if (errors) (Array.isArray(errors) ? errors : [errors]).forEach((item) => show(moqui.notifyOptsError, item, "negative"));
        if (validationErrors) (Array.isArray(validationErrors) ? validationErrors : [validationErrors]).forEach(moqui.notifyValidationError);
        if (validationErrors) notified = true;
        return notified;
    };

    moqui.notifyValidationError = (valError) => {
        let message = valError;
        if (moqui.isPlainObject(valError)) {
            message = valError.message;
            if (valError.fieldPretty && valError.fieldPretty.length) message = message + " (for field " + valError.fieldPretty + ")";
        }
        notify(Object.assign({}, moqui.notifyOptsError, { message }));
        addNotify(message, "negative");
    };

    // a page that is leaving (a navigation, a frame given a new source) has its requests cut off: no error for those
    if (root.addEventListener) root.addEventListener("pagehide", () => { moqui.pageLeaving = true; });
    // err is what moqui.request rejects with: { status, json, text, aborted, error }
    moqui.handleAjaxError = (err) => {
        if (!err || err.aborted || (err.status === 0 && moqui.pageLeaving)) return;
        const respObj = err.json && moqui.isPlainObject(err.json) ? err.json : null;
        console.warn("request failed, status " + err.status + (err.statusText ? " " + err.statusText : ""));
        let notified = false;
        if (err.status === 401) notified = moqui.notifyMessages(null, locText("No user authenticated"));
        else if (respObj) notified = moqui.notifyMessages(respObj.messageInfos, respObj.errors, respObj.validationErrors);
        else if (err.text && moqui.isString(err.text) && err.text.length && !/^\s*</.test(err.text)) notified = moqui.notifyMessages(err.text);
        if (err.status === 401) {
            // the session is gone (expired, or ended by the server): the list the tab walked with [ and ] goes with it, as at a sign-out
            if (moqui.recordWalk) moqui.recordWalk.save(null);
            // let the server remember the URL and send the user to login, or ask for the password again in a dialog
            if (rootVm() && rootVm().reLoginCheckShow) rootVm().reLoginCheckShow();
            else root.location.reload();
        } else if (err.status === 0) {
            const msg = locText("Could not connect to server");
            notify(Object.assign({}, moqui.notifyOptsError, { message: msg }));
            addNotify(msg, "negative");
        } else if (!notified && !(respObj && respObj.fieldErrorsPlaced)) {
            const errMsg = "Error: " + (err.statusText || err.status);
            notify(Object.assign({}, moqui.notifyOptsError, { message: errMsg }));
            addNotify(errMsg, "negative");
        }
    };

    moqui.notifyGrowl = (jsonObj) => {
        if (!jsonObj) return;
        const options = Object.assign({}, moqui.notifyOptsInfo, { type: moqui.getQuasarColor(jsonObj.type) || "info", message: jsonObj.title });
        if (jsonObj.link) options.actions = [moqui.linkNotifyAction(jsonObj.link, "View")];
        notify(options);
        addNotify(jsonObj.title, jsonObj.type, jsonObj.link, jsonObj.icon);
    };

    /* ========== component loading ========== */

    moqui.componentCache = new moqui.LruMap(50);

    // render functions, so the runtime build of Vue (no template compiler) shows them too
    moqui.NotFound = markRaw({ name: "mNotFound", render() {
        const h = root.Vue.h;
        return h("div", { id: "current-page-root" }, [h("h4", "Screen not found at " + root.Vue.toDisplayString(this.$root.currentPath))]);
    } });
    moqui.EmptyComponent = markRaw({ name: "mEmptyComponent", render() {
        const h = root.Vue.h;
        return h("div", { id: "current-page-root" }, [h("div", { class: "spinner" }, [h("div", " ")])]);
    } });

    // The screen a component was loaded as (docs/ui/Qvt-Client.md, Loading a screen): {url, path, parameters, containerId}, the path without its
    // query and its .qvt, .qvue or .qjs, the parameters its query. Each m-dynamic-container and m-dynamic-dialog provides it as mScreen
    // for the screen it loaded (so a tray tab, the quick-create dialog and a record panel too), and the root for the page, so a .qvue
    // screen reads its own query with inject: ["mScreen"] wherever it is. The members are getters over the loader, so a watch or a
    // template that reads one follows the next load.
    moqui.urlScreen = (urlOf, containerId) => {
        const parts = () => {
            const url = String(urlOf() || "");
            const quest = url.indexOf("?");
            const path = (quest >= 0 ? url.slice(0, quest) : url).replace(/\.(qvt|qvue|qjs)$/, "");
            return { url, path, search: quest >= 0 ? url.slice(quest + 1) : "" };
        };
        return {
            get url() { return parts().url; },
            get path() { return parts().path; },
            get parameters() { return moqui.searchToObj(parts().search); },
            containerId: containerId || null
        };
    };

    // A text of a merged qvt response as a component: the template of the screen in a div with the id of its container.
    // A script element is run by m-script and a link element is loaded by m-stylesheet, because Vue ignores both.
    moqui.mergedFragmentComponent = (text, divId) => {
        const templateText = text.replace(/<script/g, "<m-script").replace(/<\/script>/g, "</m-script>")
            .replace(/<link\b([^>]*?)\/?>/g, "<m-stylesheet$1></m-stylesheet>");
        return markRaw({ template: "<div" + (divId && divId.length > 0 ? ' id="' + divId + '"' : "") + ">" + templateText + "</div>" });
    };

    // How a qvt response is turned into a component, by the X-Moqui-Qvt response header. A merged fragment is a server-merged template
    // (the compiler build of Vue compiles it). A static template is a script that registers a render function, and its handler is
    // below with the rest of the server-static client. A handler may return the component or a promise of it.
    moqui.qvtHandlers = {
        "merged-fragment": (text, info) => {
            if (qvt.config && qvt.config.qvt && qvt.config.qvt.build === "runtime") {
                throw new Error("This page loads the runtime build of Vue and cannot compile a server-merged qvt response");
            }
            return moqui.mergedFragmentComponent(text, info.divId);
        }
    };

    // a .qvue component's <style>, once per page: the key is the text's length and a hash, compared as an attribute value and never
    // put in a selector (the text's first characters, with a line break or a quote, made an invalid selector and lost the style)
    const styleKey = (css) => {
        let hash = 0;
        for (let i = 0; i < css.length; i++) hash = (Math.imul(hash, 31) + css.charCodeAt(i)) | 0;
        return css.length + "-" + (hash >>> 0).toString(36);
    };
    const addStyle = (css, scoped) => {
        const key = styleKey(String(css));
        const head = root.document.head;
        if (Array.from(head.querySelectorAll("style[data-mq-style]")).some((el) => el.getAttribute("data-mq-style") === key)) return;
        const style = root.document.createElement("style");
        style.setAttribute("data-mq-style", key);
        style.textContent = scoped ? css : css;
        head.appendChild(style);
    };
    moqui.addComponentStyle = addStyle;

    // A screen bundled with the client, precompiled (moqui.qvtBundled, from vue_check::precompiled_qvue: a desktop client's
    // shell, which has no template compiler and no eval), by its name: its component, made the first time with its style
    // added; null when there is none or it did not make (logged once). A shell names a screen under the paths it is asked
    // for by adding them to moqui.qvtBundled; a .qvue, .qjs or .qvt ending is not part of the name.
    moqui.bundledComponent = (name) => {
        const key = String(name || "").replace(/\.(qvue|qjs|qvt)$/, "");
        const bundled = moqui.qvtBundled && moqui.qvtBundled[key];
        if (!bundled || bundled.failed) return null;
        if (!bundled.made) {
            try {
                bundled.made = bundled.make(root.Vue);
            } catch (err) {
                console.error("The bundled screen " + key + " did not make", err);
                bundled.failed = true;
                return null;
            }
            if (bundled.made.style) addStyle(bundled.made.style, bundled.made.scoped);
        }
        return markRaw(bundled.made.component);
    };

    // A .qvue the server compiles for the runtime build (docs/ui/Qvt-Client.md, Bundled qvue): <url>?_qvt=bundle answers a
    // script (X-Moqui-Qvt: bundled-qvue) that registers the screen in moqui.qvtBundled under the name its script element
    // gives (data-moqui-bundle: the path asked for, without .qvue), else the path it was loaded from; never the screen
    // path the server resolved, which a site route maps from the public one. A script element loads it, as the
    // static-template handler does: a policy without unsafe-eval allows that, and nothing here evaluates text. The promise
    // is the component moqui.bundledComponent makes.
    moqui.loadClientLibraries = async (ids) => {
        for (const id of ids) {
            if (!/^[a-zA-Z0-9_-]+\/[a-zA-Z0-9_-]+$/.test(id)) throw new Error("Invalid client library " + id);
            await moqui.loadScript("/clientLibrary/" + id, null, () => !!(moqui.libraries && moqui.libraries[id]));
        }
    };
    moqui.qvueBundleUrl = (url) => url + (url.indexOf("?") >= 0 ? "&" : "?") + "_qvt=bundle";
    moqui.loadBundledQvue = (url, path) => new Promise((resolve, reject) => {
        const script = root.document.createElement("script");
        script.setAttribute("data-moqui-bundle", String(path || "").replace(/\.(qvue|qjs|qvt)$/, ""));
        script.src = moqui.qvueBundleUrl(url);
        script.onload = () => {
            script.remove();
            const entry = moqui.qvtBundled && moqui.qvtBundled[String(path).replace(/\.(qvue|qjs|qvt)$/, "")];
            moqui.loadClientLibraries(entry && entry.libraries || []).then(() => {
                const comp = moqui.bundledComponent(path);
                if (comp) resolve(comp);
                else reject(new Error("The bundled .qvue of " + path + " did not register or did not make"));
            }, reject);
        };
        script.onerror = () => { script.remove(); reject(new Error("Could not load the bundled .qvue of " + path)); };
        root.document.head.appendChild(script);
    });

    // path: the screen path, extraPath, search and bodyParameters as the router has them. renderModes lists the render
    // modes the screen says it supports: qjs or qvue makes the request for that companion instead of qvt. Without them (a string
    // URL: an m-dynamic-container or m-dynamic-dialog, a tray tab, a quick-create kind) the request is .qvt with
    // X-Moqui-Client-Modes: qvue,qjs, and the server answers the first of those the screen's render-modes name, saying which in
    // X-Moqui-Qvt, so a .qvue screen loads as qvue wherever it is loaded, as the router picks it. A path ending in .qvt, .qvue or
    // .qjs is that mode.
    moqui.clientModesHeader = "qvue,qjs";
    // The act of Assist's that a request of vm is made for, or null: the one whose event runs, else that of the screen vm is in (the
    // nearest place a screen is loaded in keeps it as load_) while what it drew comes up, and until the page is quiet after it or the
    // user works on the page. So what a screen asks to fill itself goes with the load, and what the user asks of it never does.
    moqui.loadFor = (vm) => {
        if (moqui.actLoad) return moqui.actLoad;
        for (let at = vm && vm.$ && vm.$.parent; at; at = at.parent) {
            const load = at.proxy && at.proxy.load_;
            if (load !== undefined) return load && (load.mounting > 0 || load.open) ? load : null;
        }
        return null;
    };
    // set(), which draws a part of such a load in vm: what comes up of it is the load's
    moqui.drawFor = (load, vm, set) => {
        if (!load) { set(); return; }
        load.mounting++;
        set();
        vm.$nextTick(() => { load.mounting--; });
    };
    moqui.mobileUi = () => root.innerWidth <= 600 || !!(root.Quasar && root.Quasar.Platform.is.mobile);
    // load: the act of Assist's that this is loaded for (moqui.actLoad), with which all its requests go.
    moqui.loadComponent = (urlInfo, callback, divId, load) => {
        const jsExt = moqui.urlExtensions.js;
        const vueExt = moqui.urlExtensions.vue;
        const qvtExt = moqui.urlExtensions.qvt;
        let path;
        let extraPath;
        let search;
        let bodyParameters;
        let renderModes;
        let pagePath;
        if (typeof urlInfo === "string") {
            const questIdx = urlInfo.indexOf("?");
            if (questIdx > 0) {
                path = urlInfo.slice(0, questIdx);
                search = urlInfo.slice(questIdx + 1);
            } else path = urlInfo;
        } else {
            path = urlInfo.path;
            extraPath = urlInfo.extraPath;
            search = urlInfo.search;
            bodyParameters = urlInfo.bodyParameters;
            renderModes = urlInfo.renderModes;
            pagePath = urlInfo.pagePath;
        }
        // if Quasar says it is mobile then tell the server through the _uiType parameter
        if (moqui.mobileUi() && (!search || search.indexOf("_uiType") === -1)) search = (search ? search + "&" : "") + "_uiType=mobile";

        const use = { path, extraPath, search, divId, load };
        // A server-static template is cached as the means to make a component, since each use fetches its own data.
        const give = (comp) => callback(comp && comp.mqStatic ? comp.mqStatic(use) : comp);
        // a screen the client has bundled is not fetched
        const failed = err => {
            console.error(err); moqui.notifyMessages(null, err.message); callback(null);
        };
        const entry = moqui.qvtBundled && moqui.qvtBundled[String(path).replace(/\.(qvue|qjs|qvt)$/, "")];
        if (entry && entry.libraries && entry.libraries.length) {
            moqui.loadClientLibraries(entry.libraries).then(() => give(moqui.bundledComponent(path)), failed);
            return { abort() {} };
        }
        const bundled = moqui.bundledComponent(path);
        if (bundled) {
            give(bundled);
            return { abort() {} };
        }
        const cached = moqui.componentCache.get(path);
        if (cached) {
            give(cached);
            return { abort() {} };
        }

        let url = path;
        const modes = renderModes || [];
        let kind = qvtExt;
        let negotiate = false;
        if (url.slice(-vueExt.length) === vueExt) kind = vueExt;
        else if (url.slice(-jsExt.length) === jsExt) kind = jsExt;
        else if (url.slice(-qvtExt.length - 1) === "." + qvtExt) kind = qvtExt;
        else if (modes.indexOf(vueExt) >= 0) { url += "." + vueExt; kind = vueExt; }
        else if (modes.indexOf(jsExt) >= 0) { url += "." + jsExt; kind = jsExt; }
        else { url += "." + qvtExt; negotiate = !renderModes; }
        if (extraPath && extraPath.length > 0) url += "/" + extraPath;
        const bareUrl = url;
        if (search && search.length > 0) url += "?" + search;
        // A client on the runtime build (no template compiler, no eval: a desktop client's shell, a page whose policy has no
        // unsafe-eval) cannot make a component of a .qvue or .qjs it has not bundled. One that handles bundled-qvue (a PASS
        // island) loads a .qvue as its bundle, compiled by the server; any other caller gets none, and can open the screen
        // another way.
        const runtimeBuild = moqui.config && moqui.config.qvt && moqui.config.qvt.build === "runtime";
        const handles = (runtimeBuild && moqui.config.qvt.handles) || [];
        const loadBundled = (qvueUrl) => {
            moqui.loadBundledQvue(qvueUrl, path).then(give, failed);
        };
        if (runtimeBuild && kind === vueExt && handles.indexOf("bundled-qvue") >= 0) {
            loadBundled(url);
            return { abort() {} };
        }
        if (runtimeBuild && (kind === vueExt || kind === jsExt)) {
            console.info("loadComponent " + url + ": not bundled, and this client cannot load it");
            callback(null);
            return { abort() {} };
        }

        const controller = new root.AbortController();
        const hasBody = bodyParameters && !moqui.isEmptyObject(bodyParameters);
        const options = { signal: controller.signal, accept: "text/html,application/javascript,*/*", load };
        if (negotiate) options.headers = { "X-Moqui-Client-Modes": moqui.clientModesHeader };
        // a parent level names the page it is loaded for, so a level the user may not open alone answers as that page's frame
        if (pagePath) options.headers = Object.assign(options.headers || {}, { "X-Moqui-Page-Path": encodeURI(pagePath) });
        if (hasBody) { options.method = "POST"; options.params = bodyParameters; }
        // a query longer than the server takes in an address goes as the body: a screen reads its parameters from either
        if (search && moqui.uriTooLong(url)) {
            url = bareUrl;
            options.method = "POST";
            options.params = hasBody ? search + "&" + moqui.objToSearch(bodyParameters) : search;
        }
        console.info("loadComponent " + url + (divId ? " id " + divId : ""));

        const done = (comp, cacheable) => {
            if (cacheable) moqui.componentCache.put(path, comp);
            give(comp);
        };
        moqui.request(url, options).then(async (result) => {
            if (result.status === 205) {
                rootVm().setUrl(result.headers.get("X-Redirect-To"));
                return;
            }
            const text = result.text;
            if (!text) { callback(moqui.NotFound); return; }
            const libraries = result.headers.get("X-Moqui-Libraries");
            if (libraries) {
                try { await moqui.loadClientLibraries(libraries.split(",")); }
                catch (err) { failed(err); return; }
                if (controller.signal.aborted) return;
            }
            const cacheControl = result.headers.get("Cache-Control") || "";
            const cacheable = cacheControl.indexOf("max-age") >= 0;
            // a .qvue or .qjs of a screen that says server-static for its mode is the same for everyone: kept in the page
            // although the HTTP answer to a signed-in user is no-store (X-Moqui-Server-Static)
            const staticComponent = result.headers.get("X-Moqui-Server-Static") === "true";
            // the mode the server chose for a .qvt request that named the client modes
            const answered = negotiate ? result.headers.get("X-Moqui-Qvt") : null;
            if (answered === vueExt || answered === jsExt) kind = answered;
            // a component file this page cannot evaluate: on the runtime build a qvue loads as its bundle, when the page
            // loads those, and anything else is none, as above
            if (runtimeBuild && (kind === vueExt || kind === jsExt)) {
                if (kind === vueExt && handles.indexOf("bundled-qvue") >= 0) {
                    loadBundled(path + "." + vueExt + (extraPath && extraPath.length > 0 ? "/" + extraPath : "") + (search && search.length > 0 ? "?" + search : ""));
                } else callback(null);
                return;
            }
            // a JSON answer that names where to go, only when the server says it is JSON: a merged render's text may be all of
            // it what the request sent, and is a template whatever it looks like. A redirect goes only to a followable link.
            if (result.json && moqui.isPlainObject(result.json) && kind === qvtExt && moqui.isJsonAnswer(result.headers)) {
                const redirect = moqui.followableLink(result.json.redirectUrl);
                if (result.json.screenUrl) rootVm().setUrl(result.json.screenUrl);
                else if (redirect) root.location.replace(redirect);
                else callback(moqui.NotFound);
                return;
            }
            if (kind === vueExt) {
                done(markRaw(moqui.parseVue(text, addStyle)), cacheable || staticComponent);
            } else if (kind === jsExt) {
                // a script only when it was asked for as .qjs or the server answered a .qvt request as qjs (X-Moqui-Qvt):
                // never by its text, since a merged render may begin with what the request sent, and one sent as it was
                // written has no X-Moqui-Qvt
                const comp = markRaw(moqui.evalComponentJs(text));
                // a companion without its template takes the screen's qvt, which may be a merge for this request
                if (comp.template) done(comp, cacheable || staticComponent);
                else {
                    // the companion has the script and the template is the qvt of the same screen
                    const qvtUrl = (path.slice(-jsExt.length - 1) === "." + jsExt ? path.slice(0, -jsExt.length - 1) : path) + "." + qvtExt;
                    moqui.request(qvtUrl + (search ? "?" + search : ""), { signal: controller.signal, accept: "text/html", load }).then((htmlResult) => {
                        comp.template = htmlResult.text;
                        done(comp, cacheable);
                    }, moqui.handleLoadError);
                }
            } else {
                const handlerName = result.headers.get("X-Moqui-Qvt") || "merged-fragment";
                const handler = moqui.qvtHandlers[handlerName];
                if (!handler) throw new Error("Unknown X-Moqui-Qvt response: " + handlerName);
                return Promise.resolve(handler(text, { path, url, divId, headers: result.headers, search })).then((comp) => done(markRaw(comp), cacheable));
            }
        }).catch((err) => {
            if (err instanceof Error) {
                console.error(err);
                moqui.notifyMessages(null, err.message);
                if (rootVm()) rootVm().loading = 0;
            } else moqui.handleLoadError(err);
        });
        return controller;
    };

    moqui.handleLoadError = (err) => {
        // a load a newer one replaced: expected, so not a warning (a walk's clean console counts warnings)
        if (err && err.aborted) { console.debug("load aborted"); return; }
        if (rootVm()) rootVm().loading = 0;
        moqui.handleAjaxError(err);
    };

    // A validation error's line in errors, as the server writes it (Java's ValidationError.toStringPretty): the message, then "(" and the
    // pretty field, form and service names that are there, with no closing parenthesis.
    moqui.validationErrorText = (ve) => (ve.message || "") + "(" + (ve.fieldPretty ? "for field " + ve.fieldPretty : "") +
        (ve.formPretty ? " on form " + ve.formPretty : "") + (ve.serviceNamePretty ? " of service " + ve.serviceNamePretty : "");

    // The validation errors of a form's own fields go to the form (m-form fieldErrors), shown by the field. A copy of the response without
    // them, and without their text in errors, is what is left to notify. An error for another form or for no field stays in the copy.
    moqui.placeFieldErrors = (form, resp) => {
        if (!form || !resp || !moqui.isPlainObject(resp) || !Array.isArray(resp.validationErrors)) return resp;
        const formName = form.fields ? form.fields.moquiFormName : null;
        const placed = [];
        const rest = resp.validationErrors.filter((ve) => {
            if (!moqui.isPlainObject(ve) || !ve.field || (ve.form && formName && ve.form !== formName)) return true;
            if (!Object.prototype.hasOwnProperty.call(form.fields, ve.field)) return true;
            placed.push(ve);
            return false;
        });
        if (!placed.length) return resp;
        form.setFieldErrors(placed);
        const placedText = placed.map((ve) => ve.message).concat(placed.map(moqui.validationErrorText));
        const copy = Object.assign({}, resp, { validationErrors: rest, fieldErrorsPlaced: placed.length });
        if (moqui.isString(resp.errors)) {
            const lines = resp.errors.split("\n").filter((line) => placedText.indexOf(line) === -1);
            copy.errors = lines.length ? lines.join("\n") : null;
        } else if (Array.isArray(resp.errors)) copy.errors = resp.errors.filter((line) => placedText.indexOf(line) === -1);
        return copy;
    };

    /* ========== server-static screens ========== */

    // A screen sent as a data-free template (plans/QvtServerStatic.md) is a script that registers a render function in moqui.qvtStatic[path],
    // the server compiled it with Vue's prefixIdentifiers option so it needs no compiler and no eval. The screen's data is fetched from
    // <path>/actions, and each form-list's rows from <path>/actions/<form>. Expressions in the template read names through a scope chain.
    moqui.qvtStatic = moqui.qvtStatic || {};
    moqui.qvtStaticTags = moqui.qvtStaticTags || {};

    const hasOwn = (obj, key) => obj !== null && obj !== undefined && typeof obj === "object" && Object.prototype.hasOwnProperty.call(obj, key);
    const read = (source) => (typeof source === "function" ? source() : source);

    // A scope: a name is looked up in the extra map, then the map, then the scope around it, as the context stack finds a name. Each of the
    // three is a map or a function that gives one. $scope is the scope itself, for a name that is not an identifier.
    qvt.makeScope = (map, parent, extra) => {
        const scope = new Proxy({}, {
            get(target, key) {
                if (typeof key === "symbol") return undefined;
                if (key === "$scope") return scope;
                const extras = read(extra);
                if (hasOwn(extras, key)) return extras[key];
                const values = read(map);
                if (hasOwn(values, key)) return values[key];
                return parent ? parent[key] : undefined;
            },
            has(target, key) {
                if (typeof key !== "string") return false;
                return key === "$scope" || hasOwn(read(extra), key) || hasOwn(read(map), key) || (parent ? key in parent : false);
            },
            set(target, key, value) {
                const extras = read(extra);
                const values = read(map);
                if (hasOwn(extras, key)) extras[key] = value;
                else if (hasOwn(values, key) || !parent) { if (values && typeof values === "object") values[key] = value; }
                else parent[key] = value;
                return true;
            }
        });
        return scope;
    };

    // The utility calls a server-static template may make: pure functions that give what the server's do (moqui_lib::string).
    qvt.StringUtilities = {
        // A part equal to "id" in any case becomes "ID"; ".", "#", a capital and a digit start a part; a part that repeats the one before is dropped.
        camelCaseToPretty: (camel) => {
            const text = camel === null || camel === undefined ? "" : String(camel);
            const raw = [];
            let current = "";
            for (let i = 0; i < text.length; i++) {
                const ch = text.charAt(i);
                if (i > 0 && /[A-Z0-9.#]/.test(ch) && current) { raw.push(current); current = ""; }
                current += ch;
            }
            if (current) raw.push(current);
            const parts = [];
            let last = null;
            raw.forEach((piece) => {
                let part = piece.charAt(0) === "." || piece.charAt(0) === "#" ? piece.substring(1) : piece;
                if (!part) return;
                if (part.charAt(0) !== part.charAt(0).toUpperCase()) part = part.charAt(0).toUpperCase() + part.substring(1);
                if (part.toLowerCase() === "id") part = "ID";
                if (part === last) return;
                last = part;
                parts.push(part);
            });
            return parts.join(" ");
        }
    };

    // The Quasar color of a btn-type or a dialog type, as the macros map them: success is positive, danger negative, default none.
    qvt.quasarColor = (color) => (color === "success" ? "positive" : color === "danger" ? "negative" : color === "default" ? "" : color || "");

    // The helpers a template calls as $mq: the few things an expression needs that are not in the language.
    const NUMBER_TEXT = /^[-+]?\d+(\.\d+)?$/;
    qvt.helpers = {
        str: (value) => (value === null || value === undefined ? "" : String(value)),
        // A text as HTML that shows it as it is, its line breaks as <br>: an editable's label (encode, the default, SEC-SCR-08).
        enc: (value) => moqui.htmlEncode(value === null || value === undefined ? "" : String(value)).replace(/\n/g, "<br>"),
        dflt: (value, fallback) => (value === null || value === undefined || value === "" ? fallback : value),
        nul: (value) => (value === undefined || value === "" ? null : value),
        // The number checks of a field's browser rules, the same the server writes into the rule text
        // ($mq.isStringNumber and the rest). They are the client's own, so the locale separators are
        // the user's.
        isStringNumber: (value) => moqui.isStringNumber(value),
        isStringInteger: (value) => moqui.isStringInteger(value),
        parseNumber: (value) => moqui.parseNumber(value),
        // The current value of a drop-down, check or radio: a list for several, else the first of a comma list, as the server reads it.
        cur: (value, multiple, none) => {
            let text = value === null || value === undefined || value === "" ? (none === undefined || none === null ? "" : String(none)) : value;
            if (Array.isArray(text)) return multiple ? text.map(String) : text.length ? String(text[0]) : "";
            text = String(text);
            if (text.charAt(0) === "[") text = text.substring(1, text.length - 1).replace(/ /g, "");
            const list = text ? text.split(",") : [];
            return multiple ? list : list.length ? list[0] : "";
        },
        // A value as text with a Java pattern. A decimal arrives as a string, so the pattern says what it is.
        fmt: (value, pattern, type) => qvt.formatValue(value, pattern, type),
        // The kind of a link or menu button by a btn-type that is an expression, as the macros write it (ScreenQvt.js btnKind):
        // primary is the filled primary button, any other value or none a tonal one in that color; btnText is the text color
        // class of a flat button (hidden-form-link).
        btnKind: (btnType, extra) => {
            const type = btnType === null || btnType === undefined ? "" : String(btnType).trim();
            if (type === "primary") return { color: "primary", class: extra || undefined };
            const color = qvt.quasarColor(type || "primary");
            return { class: ["m-btn-tonal", color ? "text-" + color : "", extra || ""].filter((part) => part).join(" ") };
        },
        btnText: (btnType) => {
            const color = qvt.quasarColor(btnType === null || btnType === undefined ? "primary" : String(btnType).trim() || "primary");
            return color ? "text-" + color : "";
        },
        // The color of a submit or a dialog's button by a type that is an expression (ScreenQvtStatic.js colorOf), primary
        // when it is empty.
        color: (type) => qvt.quasarColor(type === null || type === undefined ? "primary" : String(type).trim() || "primary") || null,
        // The classes of a row-col whose sizes are expressions, as the macros write them (ScreenQvt.js colOpen): each size given,
        // and the full width below the smallest one given.
        cols: (lg, md, sm, xs, plain) => {
            const size = (value) => (value === null || value === undefined || value === "null" ? "" : String(value).trim());
            const [l, m, s, x] = [size(lg), size(md), size(sm), size(xs)];
            return [plain ? "" : "q-px-xs", l ? "col-lg-" + l : "", m ? "col-md-" + m : l && !plain ? "col-md-12" : "",
                s ? "col-sm-" + s : (l || m) && !plain ? "col-sm-12" : "", x ? "col-xs-" + x : (l || m || s) && !plain ? "col-xs-12" : ""]
                .filter((part) => part).join(" ");
        },
        merge: (...maps) => {
            const out = {};
            maps.forEach((map) => { if (map && typeof map === "object") Object.keys(map).forEach((key) => { out[key] = map[key]; }); });
            return out;
        },
        // The entries of a map that have a value: not null, undefined or empty text.
        given: (map) => {
            const out = {};
            if (map && typeof map === "object") Object.keys(map).forEach((key) => {
                const value = map[key];
                if (value !== null && value !== undefined && value !== "") out[key] = value;
            });
            return out;
        },
        qs: (params, map) => {
            const merged = qvt.helpers.merge(map, params);
            const pairs = [];
            Object.keys(merged).forEach((key) => {
                const value = merged[key];
                if (value === null || value === undefined || value === "" || key === "moquiSessionToken") return;
                if (Array.isArray(value)) value.forEach((item) => pairs.push(encodeURIComponent(key) + "=" + encodeURIComponent(item)));
                else pairs.push(encodeURIComponent(key) + "=" + encodeURIComponent(value));
            });
            return pairs.join("&");
        },
        url: (path, params, map) => {
            const query = qvt.helpers.qs(params, map);
            return query ? path + (path.indexOf("?") >= 0 ? "&" : "?") + query : path;
        },
        // The url a ${} expression of a link gave, as the server render resolves one: a relative path against the screen's own path
        // (base, a directory: "Detail" under it, ".." its parent), with its query; a "//App/..." path (a screen path searched from
        // the root, as an app's sharedLinks give them) under the shell's link base, as the server finds an app's screens there; an
        // absolute path, an anchor and an external URL as they are.
        link: (text, base) => {
            const value = text === null || text === undefined ? "" : String(text).trim();
            if (!value) return base || "";
            // a first name with no dot or port is a screen, not a host (//cdn.example.com/x stays external)
            if (/^\/\/[A-Za-z][A-Za-z0-9_-]*(?:[/?#]|$)/.test(value)) {
                const vm = rootVm();
                return ((vm && vm.linkBasePath) || "/qapps") + value.slice(1);
            }
            if (value.charAt(0) === "/" || value.charAt(0) === "#" || moqui.isExternalLink(value)) return value;
            const cut = value.search(/[?#]/);
            const path = cut < 0 ? value : value.slice(0, cut);
            const parts = String(base || "").split("/").filter((part) => part);
            path.split("/").forEach((part) => {
                if (part === "" || part === ".") return;
                if (part === "..") parts.pop();
                else parts.push(part);
            });
            return "/" + parts.join("/") + (cut < 0 ? "" : value.slice(cut));
        },
        // A text-map of a text: whether the map has the name, or with value true the entry itself.
        inMap: (map, name, value) => {
            const has = map !== null && map !== undefined && typeof map === "object" && Object.prototype.hasOwnProperty.call(map, name);
            return value ? (has ? map[name] : undefined) : has;
        },
        // The compare of an XML condition (moqui_lib::object::compare): both sides converted by the type, then the operator. A package holds a
        // decimal as text, so a numeric type compares numbers; Object compares numbers when both sides are numbers or numeric text, else text.
        compare: (field, operator, value, toField, format, type) => {
            const empty = (v) => v === null || v === undefined || v === "" || (Array.isArray(v) && !v.length) || (moqui.isPlainObject(v) && !Object.keys(v).length);
            let target = value === null || value === undefined ? toField : value;
            const kind = String(type || "Object");
            const numeric = /^(BigDecimal|Long|Integer|Double|Float|Number|java\.math\.BigDecimal|java\.lang\.(Long|Integer|Double))$/.test(kind);
            const isNum = (v) => typeof v === "number" || (typeof v === "string" && NUMBER_TEXT.test(v.trim()));
            const conv = (v) => {
                if (v === null || v === undefined || (typeof v === "string" && v === "" && kind !== "String")) return null;
                if (numeric) return Number(v);
                if (kind === "Boolean") return v === true || String(v) === "true";
                if (kind === "String") return String(v);
                return v;
            };
            let left = conv(field);
            let right = empty(target) ? (target === undefined ? null : target) : conv(target);
            if (kind === "Object" && isNum(left) && isNum(right)) { left = Number(left); right = Number(right); }
            const text = (v) => (v === null || v === undefined ? "" : String(v));
            const order = () => {
                if (left === null) return right === null ? 0 : 1;
                if (right === null) throw new Error("cannot compare a value to null");
                if (typeof left === "number" && typeof right === "number") return left < right ? -1 : left > right ? 1 : 0;
                const a = text(left);
                const b = text(right);
                return a < b ? -1 : a > b ? 1 : 0;
            };
            const full = (pattern) => new RegExp("^(?:" + text(pattern) + ")$");
            switch (operator || "equals") {
                case "less": return order() < 0;
                case "greater": return order() > 0;
                case "less-equals": return order() <= 0;
                case "greater-equals": return order() >= 0;
                case "contains": return text(left).indexOf(text(right)) >= 0;
                case "not-contains": return text(left).indexOf(text(right)) < 0;
                case "empty": return empty(field);
                case "not-empty": return !empty(field);
                case "matches": return full(right).test(text(left));
                case "not-matches": return !full(right).test(text(left));
                case "not-equals": return !(left === right || (left !== null && right !== null && typeof left === typeof right && String(left) === String(right)));
                default: return left === right || (left !== null && right !== null && typeof left === typeof right && String(left) === String(right));
            }
        },
        // Whether a visible-when or require-when holds: equals (the value, or one of a comma list or collection; with
        // several actual values, any one), not-equals, empty or not-empty. The rule of mr-xml-form.xsd WhenAttributes (DbForms.js holds).
        holds: (expected, actual, operator) => {
            const parts = (Array.isArray(actual) ? actual : actual === null || actual === undefined ? [] : [actual]).map(String).filter((part) => part !== "");
            if (operator === "empty") return !parts.length;
            if (operator === "not-empty") return parts.length > 0;
            let wanted = expected;
            if (typeof wanted === "string") wanted = wanted.split(",").map((part) => part.trim());
            wanted = Array.isArray(wanted) ? wanted.map(String) : [String(wanted)];
            const any = parts.some((part) => wanted.includes(part));
            return operator === "not-equals" ? !any : any;
        },
        // The style of a field shown only while another field has a value.
        shown: (expected, actual, operator) => ({ display: qvt.helpers.holds(expected, actual, operator) ? "" : "none" })
    };

    qvt.formatValue = (value, pattern, type) => {
        if (value === null || value === undefined || value === "") return "";
        let kind = type === "date-time" ? "timestamp" : type;
        // Server Timestamps serialize as epoch text, including when a date widget supplies its explicit type.
        if (kind === "timestamp" && typeof value === "string" && /^-?\d+$/.test(value.trim())) value = Number(value.trim());
        // No pattern: epoch millis text (a time stamp in the screen's data) is the time stamp, as l10n.rs epoch_millis_text
        if (!kind && !pattern && typeof value === "string" && /^\d{12,13}$/.test(value.trim())) {
            const millis = Number(value.trim());
            if (millis >= 1e12 && millis < 4102444800000) { kind = "timestamp"; value = millis; }
        }
        if (!kind && pattern && typeof value === "string") {
            if (NUMBER_TEXT.test(value.trim()) && /[#0]/.test(pattern) && !/[yMdHhms]/.test(pattern.replace(/'[^']*'/g, ""))) kind = "number";
            // epoch millis text with a date pattern (h:mm a as well as yyyy-MM-dd)
            else if (/^-?\d{9,}$/.test(value.trim()) && moqui.l10n.isDatePattern(pattern)) { kind = "timestamp"; value = Number(value.trim()); }
            else if (/^\d{4}-\d\d-\d\d/.test(value)) kind = /^\d{4}-\d\d-\d\d$/.test(value) ? "date" : "timestamp";
            else if (/^\d\d:\d\d/.test(value)) kind = "time";
        }
        try {
            return moqui.l10n.format(value, pattern || undefined, kind);
        } catch (err) {
            return String(value);
        }
    };

    // The ec of a server-static screen (the table in plans/QvtServerStatic.md). It is a window on the session and the formatter, not
    // the server's ec: any other member throws, so a screen that needs more than this has to prepare that data in its actions.
    const unavailable = (name) => new Error("ec." + name + " is not available in a server-static qvt screen; prepare it in the screen actions");
    qvt.makeEc = (config) => {
        const settings = config || {};
        const user = {
            userId: settings.userId || "", username: settings.username || "", locale: settings.locale || "", timeZone: settings.timeZone || "",
            userAccount: Object.assign({ partyId: "", emailAddress: "", userFullName: settings.userFullName || "", locale: settings.locale || "", timeZone: settings.timeZone || "" }, settings.userAccount),
            getPreference: (key) => {
                const preferences = settings.preferences || {};
                return Object.prototype.hasOwnProperty.call(preferences, key) ? preferences[key] : null;
            }
        };
        ["currentPassword", "currentPasswordSalt", "passwordSalt", "passwordHashType", "passwordBase64", "passwordHint"].forEach((name) => { delete user.userAccount[name]; });
        const l10n = {
            localize: (original) => moqui.l10n.localize(original),
            format: (value, pattern, type) => qvt.formatValue(value, pattern, type),
            formatCurrency: (amount, uomId, fractionDigits) => moqui.l10n.formatCurrency(amount, uomId, fractionDigits),
            formatCurrencyNoSymbol: (amount, uomId, fractionDigits) => moqui.l10n.formatCurrencyNoSymbol(amount, uomId, fractionDigits)
        };
        // The text is localized when it is shorter than 256 characters, as the server does. The expressions in it come as a table of
        // functions made by the compiled template, keyed by the expression text, so nothing here compiles or evaluates code.
        const expand = (text, expressions, localize) => {
            if (text === null || text === undefined || text === "") return "";
            let result = String(text);
            if (localize && result.length < 256) result = moqui.l10n.localize(result);
            if (result.indexOf("$") < 0 || result.charAt(result.length - 1) === "$") return result;
            let out = "";
            let i = 0;
            while (i < result.length) {
                if (result.charAt(i) === "$" && result.charAt(i + 1) === "{") {
                    let depth = 1;
                    let j = i + 2;
                    let quote = "";
                    while (j < result.length && depth > 0) {
                        const ch = result.charAt(j);
                        if (quote) { if (ch === "\\") j++; else if (ch === quote) quote = ""; }
                        else if (ch === "'" || ch === '"' || ch === "`") quote = ch;
                        else if (ch === "{") depth++;
                        else if (ch === "}") depth--;
                        j++;
                    }
                    if (depth === 0) {
                        const key = result.slice(i + 2, j - 1).trim();
                        const compute = expressions && expressions[key];
                        if (typeof compute !== "function") throw new Error("The expression ${" + key + "} is not part of this screen's template, so it cannot be evaluated in the browser");
                        const value = compute();
                        out += value === null || value === undefined ? "" : String(value);
                        i = j;
                        continue;
                    }
                }
                out += result.charAt(i);
                i++;
            }
            return out;
        };
        const members = {
            l10n, user, factory: { moquiVersion: settings.moquiVersion || "" },
            resource: { expand: (text, expressions) => expand(text, expressions, true), expandNoL10n: (text, expressions) => expand(text, expressions, false) }
        };
        return new Proxy(members, {
            get(target, key) {
                if (typeof key === "symbol" || key === "then" || key === "toJSON") return undefined;
                if (Object.prototype.hasOwnProperty.call(target, key)) return target[key];
                throw unavailable(String(key));
            },
            has: (target, key) => Object.prototype.hasOwnProperty.call(target, key)
        });
    };

    // The scope a screen is rendered with: its package, the host, and the instance for the names Vue itself gives a template.
    const rootScope = (vm, pkg) => {
        const fallback = new Proxy({}, { get: (target, key) => (typeof key === "string" && key.charAt(0) === "$" ? vm[key] : undefined), has: (target, key) => typeof key === "string" && key.charAt(0) === "$" });
        const host = { ec: qvt.ec(), $mq: qvt.helpers, StringUtilities: qvt.StringUtilities };
        return qvt.makeScope(pkg, fallback, host);
    };
    qvt.ec = () => {
        if (!qvt.hostEc) qvt.hostEc = qvt.makeEc(qvt.config || moqui.config || {});
        return qvt.hostEc;
    };

    // The text of a refused actions package: the errors it answered ({errorCode, errors}), else the status.
    qvt.packageFailure = (err) => {
        const errors = err && err.json && err.json.errors;
        const text = Array.isArray(errors) ? errors.join("\n") : errors ? String(errors) : "";
        return text || (err && err.status ? "Error " + err.status + (err.statusText ? ": " + err.statusText : "") : "Could not load the screen");
    };

    // The component of one use of a static template. Its data is fetched when it is made, so a cached template never shows another request's values.
    qvt.staticComponent = (key, factory, use) => {
        const parameters = use && use.search ? moqui.searchToObj(use.search) : {};
        let render = null;
        return markRaw({
            name: "mStaticScreen",
            data() { return { pkg: null, failure: null }; },
            provide() {
                const scope = rootScope(this, () => this.pkg);
                this.scopeObj = scope;
                return { mqScope: scope, mqScreen: { path: key, parameters } };
            },
            created() { this.mqCache = []; this.loadPackage(); },
            methods: {
                loadPackage() {
                    const load = moqui.loadFor(this);
                    moqui.request(key + "/actions", { params: parameters, load }).then((result) => { moqui.drawFor(load, this, () => { this.pkg = result.json && moqui.isPlainObject(result.json) ? result.json : {}; }); }, (err) => {
                        // a refused package (the screen's guard: its errors, plans/archive/MR-Upgrade-Framework.md, Always-actions errors) shows
                        // the errors in place, as the merged render writes them, not a spinner that never ends
                        this.failure = qvt.packageFailure(err);
                        moqui.handleLoadError(err);
                    });
                }
            },
            render() {
                const h = root.Vue.h;
                if (this.failure !== null) return h("div", { id: use && use.divId ? use.divId : undefined, class: "q-pa-md text-negative m-screen-refused", role: "alert" }, this.failure);
                if (this.pkg === null) return h("div", { id: use && use.divId ? use.divId : undefined, class: "spinner" }, [h("div")]);
                if (render === null) render = factory(root.Vue);
                return h("div", { id: use && use.divId ? use.divId : undefined }, [render.call(this, this.scopeObj, this.mqCache)]);
            }
        });
    };

    // The handler of X-Moqui-Qvt: static-template. The body of the response is the script, which a script element loads (a page whose policy has no
    // unsafe-eval cannot evaluate fetched text), so the cache and the validator of the response serve the second request.
    moqui.qvtHandlers["static-template"] = (text, info) => new Promise((resolve, reject) => {
        const key = info.path;
        const tag = info.headers && info.headers.get ? info.headers.get("ETag") : null;
        const made = () => {
            const factory = moqui.qvtStatic[key];
            if (typeof factory !== "function") reject(new Error("The server-static template of " + key + " did not register"));
            else resolve({ mqStatic: (use) => qvt.staticComponent(key, factory, use) });
        };
        if (typeof moqui.qvtStatic[key] === "function" && tag && moqui.qvtStaticTags[key] === tag) { made(); return; }
        const script = root.document.createElement("script");
        script.src = key + "." + moqui.urlExtensions.qvt;
        script.onload = () => { if (tag) moqui.qvtStaticTags[key] = tag; script.remove(); made(); };
        script.onerror = () => { script.remove(); reject(new Error("Could not load the server-static template of " + key)); };
        root.document.head.appendChild(script);
    });

    /* ========== scope and static form-list ========== */

    // Gives its slot a scope over the map of a form-single or an entry: names are looked up in extra, then value, then the scope around it.
    component("m-scope", {
        name: "mScope",
        props: { value: null, extra: null, parentScope: null },
        inject: { mqScope: { default: null } },
        provide() {
            const scope = qvt.makeScope(() => this.value, this.parentScope || this.mqScope, () => this.extra);
            this.scopeObj = scope;
            return { mqScope: scope };
        },
        render() {
            const slot = this.$slots.default;
            return slot ? slot(this.scopeObj) : null;
        }
    });

    // A form-list of a static screen. It fetches <screen>/actions/<name>, which answers the list and its page keys, and writes the row slot for
    // each row with the row on the scope of the screen: the slot's _ctx. Sorting and paging change the request and fetch again.
    component("m-static-form-list", {
        name: "mStaticFormList",
        inject: { mqScope: { default: null }, mqScreen: { default: null } },
        props: { disable: Boolean, disableKey: String, name: { type: String, required: true }, id: String, action: String, listName: String, multi: Boolean, skipForm: Boolean, skipHeader: Boolean,
            rowInitial: Function, hiddenInitial: Function, formLocation: String, findAction: String, defaultColumns: Array, columnFields: Array, columnsAction: String,
            headerInitial: Function, subFields: Array, specialRows: Object, selectionIdField: String, selectionParameter: String, selectionListMode: Boolean,
            views: [Array, String], board: Object, calendar: Object, tree: Object, peek: Object, viewsLocation: String,
            // the list's focus-field, and the rows that draw it in order (first, second, r for the first data row, last): the first
            // that is there takes the cursor as the page is drawn; an add row takes it back after its own save (refocus-field)
            focusField: String, focusRows: Array,
            // the priorities the fields declare for the columns chosen by width (moqui.listColumns): by field name for a list whose
            // columns this lays out (defaultColumns), else by column index; and the field names of each column of a list whose
            // template lays them out
            columnPriorities: [Object, Array], columnNames: Array },
        data() { return { pkg: null, searchObj: {}, loading: false, generation: 0 }; },
        computed: {
            idVal() { return this.id && this.id.length ? this.id : this.name; },
            listKey() { return this.listName || this.name; },
            // the row of the focus-field (focusRows): a special row the package answers and the template gives, or the first data row
            focusKind() {
                if (!this.focusField || !this.pkg) return "";
                return (this.focusRows || []).find((kind) => (kind === "r" ? this.rows.length > 0 && !this.skipForm
                    : !!(this.specialRows && this.specialRows[kind] && this.specialRows[kind].action))) || "";
            },
            // the rows drawn: the list, and the show-total row the form request answers as {list}Total after it
            rows() {
                const list = this.pkg ? this.pkg[this.listKey] : null;
                const total = this.pkg ? this.pkg[this.listKey + "Total"] : null;
                const rows = Array.isArray(list) ? list : [];
                return moqui.isPlainObject(total) ? rows.concat([Object.assign({ _moquiRowType: "total" }, total)]) : rows;
            },
            paginate() {
                const pkg = this.pkg;
                const name = this.listKey;
                if (!pkg || pkg[name + "Count"] === undefined) return null;
                const num = (suffix) => Number(pkg[name + suffix]);
                return { count: num("Count"), pageIndex: num("PageIndex"), pageSize: num("PageSize"), pageMaxIndex: num("PageMaxIndex"), pageRangeLow: num("PageRangeLow"), pageRangeHigh: num("PageRangeHigh") };
            }
        },
        methods: {
            fetchRows() {
                const screen = this.mqScreen || { path: this.$root.currentPath, parameters: {} };
                this.loading = true;
                const params = Object.assign({}, screen.parameters, this.searchObj);
                moqui.request(screen.path + "/actions/" + encodeURIComponent(this.name), { params, load: moqui.loadFor(this) }).then((result) => {
                    this.loading = false;
                    this.pkg = result.json && moqui.isPlainObject(result.json) ? result.json : {};
                    // the rows of another page or order are new: an m-form copies its fields-initial once, so a row is not patched in place
                    this.generation++;
                }, (err) => { this.loading = false; moqui.handleLoadError(err); });
            },
            screen() { return this.mqScreen || { path: this.$root.currentPath, parameters: {} }; },
            // The parameters of the current find: the screen's and the list's own, without the ones that only move through the pages.
            findParameters() {
                const out = Object.assign({}, this.screen().parameters, this.searchObj);
                ["pageIndex", "moquiFormName", "moquiSessionToken", "lastStandalone", "formListFindId"].forEach((key) => { delete out[key]; });
                Object.keys(out).forEach((key) => { if (out[key] === null || out[key] === undefined || out[key] === "") delete out[key]; });
                return out;
            },
            // What the nav slot of the template binds: the saved finds, the find and export URLs, and the current parameters.
            navProps() {
                const pkg = this.pkg || {};
                const screen = this.screen();
                const params = this.findParameters();
                const linkPath = (this.$root && this.$root.currentLinkPath) || screen.path;
                const query = (extra) => moqui.objToSearch(Object.assign({}, screen.parameters, this.searchObj, extra));
                const finds = Array.isArray(pkg.formListFinds) ? pkg.formListFinds : [];
                const activeFindId = pkg.formListFindId || "";
                return {
                    finds, activeFindId, defaultFindId: pkg.defaultFormListFindId || "",
                    // the active find of the list, its schedule if it has one, and the fields of the form that schedules it
                    activeFind: finds.find((find) => find.formListFindId === activeFindId) || null, activeScheduled: pkg.formListFindScheduled || null,
                    scheduleFields: () => ({ formListFindId: activeFindId, screenPath: screen.path, renderMode: "", cronSelected: "" }),
                    params, hasParams: Object.keys(params).length > 0, orderByField: this.searchObj.orderByField || pkg.orderByField || "",
                    findAction: linkPath, saveFindAction: this.findAction || "", screenPath: screen.path,
                    findUrl: (id) => linkPath + "?formListFindId=" + encodeURIComponent(id),
                    findFields: (id) => Object.assign({ formLocation: this.formLocation, formListFindId: id }, params),
                    newFindFields: () => Object.assign({ formLocation: this.formLocation, _findDescription: "" }, params),
                    exportUrl: (mode) => screen.path + "?" + query({ renderMode: mode, pageNoLimit: "true", lastStandalone: "true", saveFilename: this.name + "." + mode }),
                    // the page as a PDF, under /fop as Java's MoquiFopServlet
                    printUrl: () => "/fop" + screen.path + "?" + query({ pageNoLimit: "true" }),
                    columnsAction: this.columnsAction || "", columnsTree: this.columnsTree()
                };
            },
            // The columns shown: the user's from the package, else the template's, without the sub-list fields, which are the sub columns.
            shownColumns() {
                const chosen = this.pkg && this.pkg.mqColumns;
                const all = Array.isArray(chosen) && chosen.length ? chosen : this.defaultColumns || [];
                const sub = this.subFields || [];
                return all.map((column) => column.filter((field) => !sub.includes(field))).filter((column) => column.length);
            },
            // What moqui.listColumns reads of the columns shown: the field names of each, by which a find parameter keeps it, and the
            // declared priority of each (0 for none), the smallest of its fields'. The columns are the user's when the user chose
            // them, so width leaves out only of what the user chose.
            columnsInfo() {
                const given = this.columnPriorities;
                const fields = this.defaultColumns ? this.shownColumns() : this.columnNames || [];
                let priorities = null;
                if (Array.isArray(given)) priorities = given;
                else if (given && this.defaultColumns) {
                    priorities = fields.map((column) => column.reduce((least, field) => {
                        const priority = Number(given[field]) || 0;
                        return priority > 0 && (!least || priority < least) ? priority : least;
                    }, 0));
                }
                return { fields, priorities: priorities && priorities.some((priority) => priority > 0) ? priorities : null };
            },
            // The sub-list fields in the user's columns (or each in a column of its own), for the sub-rows of an aggregated list.
            subColumns() {
                const sub = this.subFields || [];
                if (!sub.length) return [];
                const chosen = this.pkg && this.pkg.mqColumns;
                const all = Array.isArray(chosen) && chosen.length ? chosen : (this.defaultColumns || []).concat(sub.map((field) => [field]));
                return all.map((column) => column.filter((field) => sub.includes(field))).filter((column) => column.length);
            },
            // The scope of a sub-row: its entry over the row's scope, with the sub index, as Java's startFormListSubRow.
            subScope(entry, subIndex, count, rowScope) {
                const extra = { _formMap: entry };
                extra[this.listKey + "_sub_index"] = subIndex;
                extra[this.listKey + "_sub_has_next"] = subIndex + 1 < count;
                return qvt.makeScope(() => Object.assign({}, entry, extra), rowScope);
            },
            // What the column dialog edits: the fields not shown, then each column with its fields, labelled as the server-merged dialog has them.
            columnsTree() {
                const fields = this.columnFields || [];
                const labelOf = (id) => { const found = fields.find((field) => field.id === id); return found ? found.label : id; };
                const columns = this.shownColumns();
                const shown = new Set(columns.flat());
                const tree = [{ id: "hidden", label: moqui.l10n.localize("Do Not Display"), children: fields.filter((field) => !shown.has(field.id)).map((field) => ({ id: field.id, label: field.label })) }];
                columns.forEach((column, index) => tree.push({ id: "column_" + index, label: moqui.l10n.localize("Column") + " " + (index + 1), children: column.map((id) => ({ id, label: labelOf(id) })) }));
                return tree;
            },
            // The fields of a form that posts every row: each row's starting values under name_rowIndex, as the server-merged form has them.
            multiFields(formScope) {
                // Hidden parameters are posted once, unsuffixed. Row values are name_rowIndex, so they are not this map.
                const hidden = this.hiddenInitial ? (this.hiddenInitial(formScope) || {}) : {};
                const out = Object.assign({}, hidden, { moquiFormName: this.name, _isMulti: "true", pageIndex: String((this.pkg && this.pkg.pageIndex) || 0) });
                const order = this.searchObj.orderByField || (this.pkg && this.pkg.orderByField);
                if (order) out.orderByField = String(order);
                if (!this.rowInitial) return out;
                this.rows.forEach((row, rowIndex) => {
                    const initial = this.rowInitial(this.rowScope(rowIndex, formScope, null)) || {};
                    Object.keys(initial).forEach((key) => { if (initial[key] !== undefined) out[key + "_" + rowIndex] = initial[key]; });
                });
                return out;
            },
            // The scope of a row. In a multi form, formProps reads and writes the row's fields under name_rowIndex in the one form.
            rowScope(rowIndex, formScope, multiProps, formProps) {
                // rowFocusField: the focus-field on the first data row's form (the template's m-form takes it)
                const extra = { rowIndex, _formMap: this.rows[rowIndex], rowFocusField: rowIndex === 0 && this.focusKind === "r" && !multiProps ? this.focusField : null };
                if (this.mqSelState) extra.mqSel = this.mqSelState;
                if (formProps) extra.formProps = formProps;
                if (multiProps) {
                    const suffix = "_" + rowIndex;
                    const fields = new Proxy({}, {
                        get: (target, key) => (typeof key === "string" ? multiProps.fields[key + suffix] : undefined),
                        set: (target, key, value) => { multiProps.fields[key + suffix] = value; return true; },
                        has: (target, key) => typeof key === "string" && (key + suffix) in multiProps.fields,
                        ownKeys: () => Object.keys(multiProps.fields).filter((key) => key.endsWith(suffix)).map((key) => key.slice(0, -suffix.length)),
                        getOwnPropertyDescriptor: (target, key) => (typeof key === "string" && (key + suffix) in multiProps.fields ? { enumerable: true, configurable: true, value: multiProps.fields[key + suffix] } : undefined)
                    });
                    extra.formProps = Object.assign({}, multiProps, { fields });
                }
                return qvt.makeScope(() => Object.assign({}, this.rows[rowIndex], extra), formScope);
            },
            setPageIndex(index) { this.searchObj = Object.assign({}, this.searchObj, { pageIndex: index }); this.fetchRows(); },
            sortBy(field) { this.searchObj = Object.assign({}, this.searchObj, { orderByField: field, pageIndex: 0 }); this.fetchRows(); },
            orderBy(field) {
                const order = this.searchObj.orderByField || (this.pkg && this.pkg.orderByField) || "";
                // Match OrderBy::parse: signs/case prefix, optional direction/null placement, then UPPER/LOWER.
                const parseOrder = (value) => {
                    let name = String(value).trimStart(), descending = false;
                    while (name && "-+^ ".includes(name.charAt(0))) {
                        if (name.charAt(0) === "-") descending = true;
                        else if (name.charAt(0) === "+") descending = false;
                        name = name.slice(1);
                    }
                    name = name.trimEnd().replace(/ NULLS (FIRST|LAST)$/i, "");
                    const direction = / (ASC|DESC)$/i.exec(name);
                    if (direction) {
                        descending = direction[1].toUpperCase() === "DESC";
                        name = name.slice(0, -direction[0].length);
                    }
                    if (name.includes("(")) {
                        if (/^(UPPER|LOWER)\(/i.test(name)) name = name.slice(6);
                        if (name.endsWith(")")) name = name.slice(0, -1);
                    }
                    name = name.trim();
                    return name ? {name, descending} : null;
                };
                const requested = parseOrder(field);
                const current = requested && String(order).split(",").map(parseOrder).find((part) => part && part.name === requested.name);
                if (!current || current.descending !== requested.descending) return "";
                return current.descending ? "desc" : "asc";
            }
        },
        created() { this.searchObj = {}; this.fetchRows(); },
        // one row of each list the one Tab lands on, whatever rows a sort, a page or a fetch left (moqui.listKeys)
        mounted() { listKeys.settle(this.$el); },
        updated() { listKeys.settle(this.$el); },
        render() {
            const V = root.Vue;
            const h = V.h;
            const formScope = qvt.makeScope(() => this.pkg || {}, this.mqScope);
            const slots = this.$slots;
            // With row-selection the table is in an m-checkbox-set (sel): the head starts with select-all and the menu of the row actions,
            // and each row with a checkbox, as Java's form-list; sel is not reactive state of this component.
            const build = (sel) => {
            this.mqSelState = sel;
            // the selection column is m-sel: as narrow as its checkbox, so it does not take the slack of the automatic table layout
            const selCell = (rowIndex) => {
                if (!sel) return null;
                const row = rowIndex === null ? null : this.rows[rowIndex];
                const id = row ? row[this.selectionIdField] : null;
                if (id === null || id === undefined || id === "") return h("div", { role: "gridcell", class: "td m-sel" }, "\u00a0");
                return h("div", { role: "gridcell", class: "td m-sel" }, [h(V.resolveComponent("q-checkbox"), { dense: true, size: "sm", modelValue: !!sel.checkboxStates[rowIndex],
                    "onUpdate:modelValue": (value, event) => { sel.clickCheckbox(event || {}, rowIndex); sel.checkboxStates[rowIndex] = value; } })]);
            };
            const selHead = sel ? h("div", { role: "columnheader", class: "th m-sel" }, [h("span", { class: "q-my-auto" }, [
                h(V.resolveComponent("q-checkbox"), { dense: true, size: "sm", modelValue: sel.checkboxAllState, "onUpdate:modelValue": sel.setCheckboxAllState }),
                h(V.resolveComponent("q-btn"), { dense: true, flat: true, round: true, size: "sm", icon: "more_vert", color: sel.checkboxStates && sel.checkboxStates.includes(true) ? "primary" : "grey-7" }, { default: () => [
                    h(V.resolveComponent("q-tooltip"), null, { default: () => moqui.l10n.localize("Row Actions") }),
                    h(V.resolveComponent("q-menu"), { anchor: "top left", self: "bottom left" }, { default: () => (slots.selection ? slots.selection(sel) : null) })] })])]) : null;
            const hs = { sortBy: this.sortBy, orderBy: this.orderBy, action: this.$root && this.$root.currentLinkPath, orderByField: this.searchObj.orderByField || (this.pkg && this.pkg.orderByField) || "" };
            let header = slots.header ? slots.header(hs) : null;
            if (this.defaultColumns) {
                // the head of each shown column: the hc_ slot of each of its fields, in the header find form when the template gives its starting values
                const ths = (formProps) => this.shownColumns().map((column) => h("div", { role: "columnheader", class: "th text-left" }, column.map((field) => (slots["hc_" + field] ? slots["hc_" + field]({ hs, formProps }) : null))));
                header = this.headerInitial
                    ? [h(V.resolveComponent("m-form-link"), { name: this.idVal + "_header", id: this.idVal + "_header", action: hs.action, fieldsInitial: this.headerInitial(formScope, hs) },
                        { default: (formProps) => ths(formProps) })]
                    : ths(null);
            }
            if (selHead) header = [selHead].concat(header || []);
            const columnsMode = !!this.defaultColumns;
            const columns = columnsMode ? this.shownColumns() : null;
            // In columns mode a row is a tr of a td for each column, each holding the rc_ slot of its fields, in a row form the component makes.
            const cellsOf = (scope) => columns.map((column) => h("div", { role: "gridcell", class: "td" }, column.map((field) => (slots["rc_" + field] ? slots["rc_" + field](scope) : null))));
            const columnsRow = (rowIndex, multiProps) => {
                const total = !!this.rows[rowIndex] && this.rows[rowIndex]._moquiRowType === "total";
                const rowClass = total ? "tr text-weight-bold m-total-row" : "tr";
                // the roving tabindex of the row keys (moqui.listKeys); the row they act on is aria-selected, or with selection the checked
                // rows are and that row is aria-current (an aria-multiselectable grid, as m-form-list's)
                const tabindex = total ? undefined : rowIndex === 0 ? 0 : -1;
                const aria = total ? {} : sel ? { "aria-selected": sel.checkboxStates && sel.checkboxStates[rowIndex] ? "true" : "false", "aria-current": rowIndex === 0 ? "true" : undefined }
                    : { "aria-selected": rowIndex === 0 ? "true" : "false" };
                if (multiProps || this.skipForm) return h("div", Object.assign({ role: "row", class: rowClass, tabindex, key: this.generation + "_" + rowIndex }, aria), [selCell(rowIndex)].concat(cellsOf(this.rowScope(rowIndex, formScope, multiProps, null))));
                const initial = Object.assign({}, this.rowInitial ? this.rowInitial(this.rowScope(rowIndex, formScope, null, null)) : {},
                    { moquiFormName: this.name, pageIndex: String((this.pkg && this.pkg.pageIndex) || 0) });
                return h("div", Object.assign({ role: "row", class: rowClass, tabindex, key: this.generation + "_" + rowIndex }, aria), [selCell(rowIndex), h(V.resolveComponent("m-form"), { name: this.idVal + "_" + rowIndex, id: this.idVal + "_" + rowIndex, action: this.action, disable: this.disableKey ? this.rows[rowIndex][this.disableKey] !== false : this.disable, fieldsInitial: initial,
                    focusField: rowIndex === 0 && this.focusKind === "r" ? this.focusField : undefined },
                    { default: (formProps) => cellsOf(this.rowScope(rowIndex, formScope, null, formProps)) })]);
            };
            // The sub-rows of an aggregated row, under it: each entry of its aggregateSubList as a row of the sub columns.
            const subColumns = columnsMode ? this.subColumns() : null;
            const subRowsOf = (rowIndex) => {
                const entries = this.rows[rowIndex] && this.rows[rowIndex].aggregateSubList;
                if (!Array.isArray(entries) || !entries.length || !(columnsMode ? subColumns.length : slots.subrow)) return null;
                const parent = this.rowScope(rowIndex, formScope, null, null);
                const cells = (scope) => (columnsMode
                    ? subColumns.map((column) => h("div", { class: "col" }, column.map((field) => (slots["rc_" + field] ? slots["rc_" + field](scope) : null))))
                    : slots.subrow(scope));
                return h("div", { role: "row", class: "tr sub-rows" }, [sel ? h("div", { role: "gridcell", class: "td m-sel" }, "\u00a0") : null, h("div", { role: "gridcell", class: "td" }, [h("div", { class: "q-pl-lg" },
                    entries.map((entry, subIndex) => h("div", { class: "row no-wrap q-col-gutter-sm" }, cells(this.subScope(entry, subIndex, entries.length, parent)))))])]);
            };
            const rowsOf = (multiProps) => this.rows.map((row, rowIndex) => h(V.Fragment, { key: this.generation + "_" + rowIndex },
                [columnsMode ? columnsRow(rowIndex, multiProps) : h(V.Fragment, slots.row ? slots.row(this.rowScope(rowIndex, formScope, multiProps)) : []), subRowsOf(rowIndex)]));
            const multiForm = this.multi && !this.skipForm;
            const rowNodes = multiForm ? [] : rowsOf(null);
            // The first, second and last rows: the map the form request answers for each (listFirst, ...), in a form of their own when the
            // template gives the transition, as Java's name_first form; outside a multi form, whose rows are the list's.
            const specialRow = (kind) => {
                const spec = this.specialRows && this.specialRows[kind];
                if (!spec || !this.pkg) return null;
                const map = this.pkg[this.listKey + kind.charAt(0).toUpperCase() + kind.slice(1)] || {};
                const scopeOf = (formProps) => qvt.makeScope(() => Object.assign({}, map, { _formMap: map }, formProps ? { formProps } : {}), formScope);
                const content = (scope) => (columnsMode
                    ? h("div", { role: "row", class: "tr " + kind }, [sel ? h("div", { role: "gridcell", class: "td m-sel" }, "\u00a0") : null].concat(columns.map((column) => h("div", { role: "gridcell", class: "td" },
                        column.map((field) => (slots["rc" + kind.charAt(0) + "_" + field] ? slots["rc" + kind.charAt(0) + "_" + field](scope) : null))))))
                    : (slots["row_" + kind] ? slots["row_" + kind](scope) : null));
                if (!spec.action) return h(V.Fragment, { key: kind + "_" + this.generation }, [content(scopeOf(null))]);
                const initial = Object.assign({}, spec.initial ? spec.initial(scopeOf(null)) : {}, { moquiFormName: this.name, pageIndex: String(this.pkg.pageIndex || 0) });
                const order = this.searchObj.orderByField || this.pkg.orderByField;
                if (order) initial.orderByField = String(order);
                // the focus-field when this row is its row, else the field (or the row's first) the cursor comes back to after its save
                const focus = this.focusKind === kind ? { focusField: this.focusField } : { refocusField: this.focusField || "*" };
                return h(V.resolveComponent("m-form"), Object.assign({ key: kind + "_" + this.generation, name: this.idVal + "_" + kind, id: this.idVal + "_" + kind, action: spec.action, fieldsInitial: initial }, focus),
                    { default: (formProps) => content(scopeOf(formProps)) });
            };
            const empty = [h("div", { role: "row", class: "tr" }, [h("div", { role: "gridcell", class: "td" }, moqui.l10n.localize("No results found"))])];
            const body = multiForm
                ? h(V.resolveComponent("m-form"), { key: "multi_" + this.generation, name: this.idVal, id: this.idVal, action: this.action, disable: this.disable, fieldsInitial: this.multiFields(formScope),
                    parentCheckboxSet: sel || undefined, checkboxOptional: true, focusField: this.focusKind === "r" ? this.focusField + "_0" : undefined },
                    { default: (multiProps) => (this.rows.length || this.loading ? rowsOf(multiProps) : empty) })
                : rowNodes.length || this.loading ? rowNodes : empty;
            // as Java: the titles of the sub-list columns once in the head
            const labelOf = (field) => { const found = (this.columnFields || []).find((item) => item.id === field); return found ? found.label : field; };
            const subHead = columnsMode
                ? (subColumns.length ? subColumns.map((column) => h("div", { class: "col" }, column.map(labelOf).join(" "))) : null)
                : (slots.subhead ? slots.subhead() : null);
            const subHeader = subHead ? h("div", { role: "row", class: "tr sub-header" }, [h("div", { role: "columnheader", class: "th" }, [h("div", { class: "q-pl-lg" },
                [h("div", { class: "row no-wrap q-col-gutter-sm text-weight-bold" }, subHead)])])]) : null;
            // the count and page, as ScreenQvt.js writes them, for a record opened from a row (moqui.recordWalk)
            const page = this.paginate || {};
            // data-list-query: the list's own query of an in-place sort or find (searchObj; its page aside), which the page's URL does
            // not have, so a walk of its rows asks for its other pages in that order (recordWalk.listOf)
            const ownQuery = Object.assign({}, this.searchObj);
            delete ownQuery.pageIndex;
            const table = h("div", { role: "grid", class: "table q-table", "aria-multiselectable": sel ? "true" : undefined, id: this.idVal + "_table", "data-count": page.count, "data-page-index": page.pageIndex, "data-page-size": page.pageSize,
                "data-list-query": Object.keys(ownQuery).length ? moqui.objToSearch(ownQuery) : undefined }, [
                this.skipHeader ? null : h("div", { role: "rowgroup", class: "thead" }, [h("div", { role: "row", class: "tr" }, header), subHeader]),
                h("div", { role: "rowgroup", class: "tbody" }, [specialRow("first"), specialRow("second")].concat(multiForm ? [body] : body, [specialRow("last")]))
            ]);
            // the columns that fit the list's width (moqui.listColumns), with the priorities the fields declare
            return V.withDirectives(table, [[qvt.columnsDirective, this.columnsInfo()]]);
            };
            // hideNav is on the screen package. It hides the tools and the page buttons, as the merged nav row does.
            const hideNav = !!(this.mqScope && this.mqScope.hideNav === "true");
            const nav = hideNav ? null : h("div", { class: "form-list-nav-row row items-center" }, [
                slots.nav ? h("div", { class: "row items-center q-gutter-xs" }, slots.nav(this.navProps())) : null,
                h(V.resolveComponent("q-space")),
                h(V.resolveComponent("m-form-paginate"), { paginate: this.paginate, formList: this }),
                h(V.resolveComponent("m-form-go-page"), { idVal: this.idVal, formList: this })
            ]);
            const table = this.selectionIdField
                ? h(V.resolveComponent("m-checkbox-set"), {
                    key: "sel_" + this.generation, checkboxCount: this.rows.length, checkboxParameter: this.selectionParameter || this.selectionIdField,
                    checkboxListMode: !!this.selectionListMode, checkboxValues: this.rows.map((row) => (row[this.selectionIdField] === undefined ? null : row[this.selectionIdField]))
                }, { default: (sel) => [build(sel)] })
                : build(null);
            // the page buttons again under a list of more than one page, after the table so they are not a row of its first column
            const bottomNav = !hideNav && this.paginate && this.paginate.pageMaxIndex > 0 && !this.skipHeader
                ? h("div", { class: "form-list-nav-row row items-center" }, [
                    h(V.resolveComponent("q-space")),
                    h(V.resolveComponent("m-form-go-page"), { idVal: this.idVal, formList: this }),
                    h(V.resolveComponent("m-form-paginate"), { paginate: this.paginate, formList: this })])
                : null;
            const list = h("div", { class: "q-my-sm q-table__container q-table__card q-table--horizontal-separator q-table--dense q-table--flat" }, [nav, table, bottomNav]);
            if (!this.board && !this.calendar && !this.tree && !this.peek) return list;
            // the board, calendar and tree views over the rows fetched, a card the card slot over the row's scope, a tree row the tree slot
            // over the scope of its row, which may be one the tree fetched (m-list-views)
            const viewSlots = { default: () => [list] };
            if (slots.card) viewSlots.card = (props) => slots.card(this.rowScope(props.index, formScope, null));
            if (slots.tree) {
                viewSlots.tree = (props) => slots.tree(qvt.makeScope(() => Object.assign({}, props.row, { rowIndex: "t" + (props.t ? props.t.key : ""), _formMap: props.row, mqTree: props }), formScope));
            }
            return h(V.resolveComponent("m-list-views"), { id: this.idVal + "_views", formName: this.name, formLocation: this.viewsLocation || this.formLocation,
                views: this.views, rows: this.rows, board: this.board, calendar: this.calendar, tree: this.tree, peek: this.peek, reload: this.fetchRows }, viewSlots);
        }
    });

    /* ========== inline components ========== */

    // A screen link: setUrl in the shell. An external href (another scheme or host, as a ${} url of a server-static screen can give)
    // is a plain anchor the browser follows. With loadId it loads that container instead; loadMethod "post" (a tree link through a
    // transition that changes data) sends it as a POST first. A target other than _self (target-window="_blank") is the
    // browser's too: it opens the shell's address in that target, or for a document (renderMode=html-print, a csv or xlsx
    // export, a saveFilename) the screens' own address, so a print view is the standalone document and not the shell around it.
    component("m-link", {
        name: "mLink",
        props: { href: { type: String, required: true }, loadId: String, loadMethod: String, confirmation: String, disable: Boolean, target: String },
        template: '<a :href="disable ? undefined : anchorHref" :target="target || undefined" :aria-disabled="disable || undefined" :tabindex="disable ? -1 : undefined" @click="go" class="q-link"><slot></slot></a>',
        methods: {
            go(event) {
                if (this.disable) { event.preventDefault(); return; }
                const message = this.confirmation;
                const linkHref = this.linkHref, anchorHref = this.anchorHref, loadId = this.loadId;
                if (message && qvt.confirmClick(event, this.$el, message, () => !this.disable && this.confirmation === message &&
                        this.linkHref === linkHref && this.anchorHref === anchorHref && this.loadId === loadId)) return;
                if (this.external || this.inWindow) return;
                event.preventDefault();
                if (event.button !== 0) return;
                if (this.loadId && this.loadId.length > 0) this.$root.loadContainer(this.loadId, this.href, this.loadMethod);
                else if (event.ctrlKey || event.metaKey) root.open(this.linkHref, "_blank");
                else this.$root.setUrl(this.linkHref);
            }
        },
        computed: {
            external() { return moqui.isExternalLink(this.href); },
            linkHref() { return this.external ? this.href : this.$root.getLinkPath(this.href); },
            // opened by the browser in its target, not loaded in the shell (a loadId still loads its container)
            inWindow() { return qvt.opensWindow(this.target) && !(this.loadId && this.loadId.length > 0); },
            anchorHref() { return this.inWindow && !this.external ? qvt.windowHref(this.href, this.$root, root.location) : this.linkHref; }
        }
    });

    component("m-script", {
        name: "mScript",
        props: { src: String, type: { type: String, default: "text/javascript" } },
        template: '<div :type="type" style="display:none;"><slot></slot></div>',
        created() { if (this.src && this.src.length > 0) moqui.loadScript(this.src); },
        mounted() {
            const innerText = this.$el.textContent;
            if (innerText && innerText.trim().length > 0) moqui.retryInlineScript(innerText, 1);
        }
    });

    component("m-stylesheet", {
        name: "mStylesheet",
        props: { href: { type: String, required: true }, rel: { type: String, default: "stylesheet" }, type: { type: String, default: "text/css" } },
        template: '<div :type="type" style="display:none;"></div>',
        created() { moqui.loadStylesheet(this.href, this.rel, this.type); }
    });

    /* ========== layout components ========== */

    // How the user left a box with an id, open or closed, by the screen that holds the box (its memory-key, which the macros write:
    // a record header's box is the record screen's, on each of its subscreens) and the box's id (MR-Upgrade §5.4: each box opening
    // in place and remembering how the user left it), else by the page's path, in localStorage; a browser that keeps none forgets it.
    const boxMemory = {
        KEY: "moqui.boxOpen",
        key(path, id) { return path && id ? String(path) + "#" + String(id) : ""; },
        read() {
            try { const map = JSON.parse(root.localStorage.getItem(boxMemory.KEY) || "{}"); return map && typeof map === "object" ? map : {}; } catch (e) { return {}; }
        },
        // true or false as the user left it, else null
        get(path, id) {
            const key = boxMemory.key(path, id);
            const value = key ? boxMemory.read()[key] : undefined;
            return typeof value === "boolean" ? value : null;
        },
        set(path, id, open) {
            const key = boxMemory.key(path, id);
            if (!key) return;
            try {
                const map = boxMemory.read();
                // last in the order, so the latest 500 are kept
                delete map[key];
                map[key] = !!open;
                const keys = Object.keys(map);
                // the latest 500 boxes
                if (keys.length > 500) keys.slice(0, keys.length - 500).forEach((old) => { delete map[old]; });
                root.localStorage.setItem(boxMemory.KEY, JSON.stringify(map));
            } catch (e) { /* not kept */ }
        }
    };
    moqui.boxMemory = boxMemory;

    component("m-container-box", {
        name: "mContainerBox",
        inject: { mScreen: { default: null } },
        props: { type: { type: String, default: "default" }, title: String, initialOpen: { type: Boolean, default: true }, memoryKey: String },
        data() {
            const kept = boxMemory.get(this.boxPath(), this.$attrs.id);
            return { isBodyOpen: kept === null ? this.initialOpen : kept };
        },
        computed: {
            boxClass() { const color = moqui.getQuasarColor(this.type); return color && color !== "default" ? "m-box-" + color : ""; },
            toggleLabel() {
                return this.title ? localized(this.isBodyOpen ? "Collapse {title}" : "Expand {title}").replace("{title}", () => this.title)
                    : localized(this.isBodyOpen ? "Collapse section" : "Expand section");
            }
        },
        template:
            '<q-card flat bordered class="q-ma-sm m-container-box" :class="boxClass">' +
                '<div class="m-box-head row items-center q-py-xs q-px-sm" :class="{\'m-box-has-toolbar\': !!$slots.toolbar}" @click.self="toggleBody">' +
                    '<div class="m-box-heading row items-center">' +
                        '<div v-if="title && title.length" class="m-box-title text-subtitle1 text-weight-medium cursor-pointer" @click="toggleBody">{{title}}</div>' +
                        '<slot name="header"></slot>' +
                    '</div>' +
                    '<div v-if="$slots.toolbar" class="m-box-toolbar row items-center"><slot name="toolbar"></slot></div>' +
                    '<q-btn class="m-box-toggle m-muted" flat round dense size="sm" :aria-label="toggleLabel" :aria-expanded="String(isBodyOpen)"' +
                        ' :icon="isBodyOpen ? \'expand_less\' : \'expand_more\'" @click="toggleBody"></q-btn>' +
                '</div>' +
                '<q-slide-transition><div v-show="isBodyOpen" class="m-box-content"><q-separator></q-separator><q-card-section><slot></slot></q-card-section></div></q-slide-transition>' +
            '</q-card>',
        methods: {
            boxPath() { return this.memoryKey || (this.mScreen && this.mScreen.path) || (this.$root && this.$root.currentPath) || ""; },
            toggleBody() {
                this.isBodyOpen = !this.isBodyOpen;
                boxMemory.set(this.boxPath(), this.$attrs.id, this.isBodyOpen);
            }
        }
    });

    component("m-box-body", {
        name: "mBoxBody",
        props: { height: String },
        computed: { bodyStyle() { return this.height ? { "max-height": this.height + "px", "overflow-y": "auto" } : {}; } },
        template: '<div class="q-pa-xs" :style="bodyStyle"><slot></slot></div>'
    });

    // A page's dialog. While Assist is open beside it (moqui.assist.beside(), issue 206) the focus may go out to Assist and back,
    // and docked the dialog and its backdrop leave the drawer's strip, so Assist's approvals and composer stay usable; floated,
    // the float layer goes over the dialog (WebrootFloats.js overModal). The keyboard shortcuts dialog is Assist's to ignore.
    component("m-dialog", {
        name: "mDialog",
        // instant: open with no transition (a keep-open dialog made again by the page's reload shows as it was, no flicker)
        props: { draggable: { type: Boolean, default: true }, modelValue: { type: Boolean, default: false }, id: String, color: String, width: String, title: String,
            instant: Boolean },
        emits: ["update:modelValue", "onShow", "onHide"],
        data() { return { counted: false }; },
        computed: {
            assistBeside() { return this.id !== "m-keys-help" && moqui.assist && moqui.assist.beside ? moqui.assist.beside() : null; },
            // on the q-dialog's root (QDialog spreads its attrs after its own aria-modal)
            besideAttrs() {
                if (!this.assistBeside) return {};
                const attrs = { "aria-modal": "false" };
                if (this.assistBeside === "drawer") {
                    attrs.class = "m-dialog--beside-assist";
                    attrs.style = { "--m-assist-beside": ((moqui.assist.state && moqui.assist.state.width) || 420) + "px" };
                }
                return attrs;
            }
        },
        beforeUnmount() { this.count(false); },
        template:
            '<q-dialog :model-value="modelValue" @update:model-value="$emit(\'update:modelValue\', $event)" :id="id" @show="onShow" @hide="onHide" :maximized="$q.screen.lt.sm"' +
                ' :transition-duration="instant ? 0 : undefined"' +
                ' :allow-focus-outside="!!assistBeside" v-bind="besideAttrs">' +
                '<q-card ref="dialogCard" flat bordered :style="{width:((width||760)+\'px\'),\'max-width\':($q.screen.lt.sm?\'100vw\':\'90vw\')}">' +
                    '<q-card-section ref="dialogHeader" class="row items-center no-wrap q-py-xs q-pr-xs non-selectable" :style="{cursor:(draggable?\'move\':\'default\')}">' +
                        '<div class="text-subtitle1 text-weight-medium ellipsis">{{title}}</div><q-space></q-space>' +
                        '<q-btn icon="close" type="button" :aria-label="t(\'Close dialog\')" flat round dense v-close-popup></q-btn>' +
                    '</q-card-section><q-separator></q-separator>' +
                    '<q-card-section ref="dialogBody" class="scroll m-dialog-body" style="max-height:80vh;"><slot></slot></q-card-section>' +
                '</q-card>' +
            '</q-dialog>',
        methods: {
            t(text) { return moqui.t(text); },
            // one of the page's modal dialogs for Assist (moqui.assist.pageModal), once while shown
            count(open) {
                if (open === this.counted || this.id === "m-keys-help") return;
                this.counted = open;
                if (moqui.assist && moqui.assist.pageModal) moqui.assist.pageModal(open);
            },
            onShow() {
                this.count(true);
                const header = this.dragHeader();
                if (header) {
                    header.addEventListener("pointerdown", this.onGrab);
                    header.classList.add("m-dialog-drag");
                }
                this.focusFirst();
                this.$emit("onShow");
            },
            onHide() {
                this.count(false);
                const header = this.dragHeader();
                if (header) {
                    header.removeEventListener("pointerdown", this.onGrab);
                    header.classList.remove("m-dialog-drag");
                }
                this.$emit("onHide");
            },
            dragHeader() { return this.draggable && this.$refs.dialogHeader ? this.$refs.dialogHeader.$el : null; },
            // The header drags the card by any pointer, mouse, touch or pen (moqui.pointer): from where it was by the pointer's
            // way since the press, kept 10 px inside the window; a lost pointer puts it back. Not from a button in the header,
            // and not while the dialog fills a phone's screen.
            onGrab(event) {
                const target = this.$refs.dialogCard && this.$refs.dialogCard.$el;
                if (!target || !moqui.pointer.primary(event) || this.$q.screen.lt.sm) return;
                if (event.target && event.target.closest && event.target.closest(".q-btn, button, a, input")) return;
                event.preventDefault();
                const styles = root.getComputedStyle(target);
                const left = parseInt(styles.left, 10) || 0;
                const top = parseInt(styles.top, 10) || 0;
                const startX = event.clientX, startY = event.clientY;
                // within the dialog's area: the window, less the Assist drawer's strip beside it
                const area = target.parentElement && target.parentElement.clientWidth ? target.parentElement : null;
                const place = (newLeft, newTop) => {
                    const halfW = (area ? area.clientWidth : root.innerWidth) / 2 - target.offsetWidth / 2 - 10;
                    const halfH = (area ? area.clientHeight : root.innerHeight) / 2 - target.offsetHeight / 2 - 10;
                    target.style.left = Math.max(-halfW, Math.min(halfW, newLeft)) + "px";
                    target.style.top = Math.max(-halfH, Math.min(halfH, newTop)) + "px";
                };
                const follow = (x, y) => place(left + x - startX, top + y - startY);
                moqui.pointer.track(event, {
                    move: follow,
                    end: (x, y) => { if (Number.isFinite(x) && Number.isFinite(y)) follow(x, y); },
                    cancel: () => place(left, top)
                }, null);
            },
            // the .default-focus field, else the first visible field of a form in the dialog
            focusFirst() {
                const body = this.$refs.dialogBody && this.$refs.dialogBody.$el;
                if (!body) return;
                const target = body.querySelector(".default-focus") ||
                    body.querySelector("form input:not([type=hidden]):not([type=submit]):not([type=button]), form textarea, form select");
                if (target && target.focus) target.focus();
            }
        }
    });

    // A dialog that stays open after a successful submit (keep-open on container-dialog and dynamic-dialog; plans/archive/MR-Upgrade-Framework.md
    // F7; docs/ui/Qvt-Client.md, Dialogs that stay open). A form in it (m-form, by the mKeepOpen it injects) that submits without errors
    // does not go where the answer says: the dialog's form starts again (its first values, with the fields named in keep-values as the
    // user left them), the first field has the focus, the answer's message shows, and the screen behind loads again so its list shows
    // the new record (only the container a form's background-reload-id names, when it has one). The page loading again makes the
    // dialog anew, so the dialog leaves here, by its id, that it is to open again with those values; the dialog made again on the
    // same screen within a short time takes it (take), opens, and gives the values to its forms (keptValues).
    const keepOpen = {
        MS: 30000,
        entries: {},
        names(text) { return String(text || "").split(",").map((name) => name.trim()).filter((name) => name); },
        // the values of a form's fields named in keep-values
        values(fields, keepValues) {
            const out = {};
            keepOpen.names(keepValues).forEach((name) => { if (fields && fields[name] !== undefined) out[name] = fields[name]; });
            return out;
        },
        put(id, values, url, now) { if (id) keepOpen.entries[id] = { values: values || {}, url: String(url || ""), at: now === undefined ? Date.now() : now }; },
        // the entry left for a dialog of this id on this screen, taken once; none after MS
        take(id, url, now) {
            const entry = id ? keepOpen.entries[id] : null;
            if (!entry) return null;
            delete keepOpen.entries[id];
            const at = now === undefined ? Date.now() : now;
            return at - entry.at <= keepOpen.MS && entry.url === String(url || "") ? entry : null;
        },
        // Whether a form takes part: not a link's hidden form (m-link-form) nor a row form of a list in the dialog.
        applies(form) {
            const el = form && form.$refs && form.$refs.qForm ? form.$refs.qForm.$el : null;
            return !(el && el.closest && (el.classList.contains("m-link-form") || el.closest(".m-link-form, .tbody")));
        },
        // after a form of the dialog vm submitted without errors: the form starts again with the kept values and the first field
        // focused, now; with reloadPage (no background-reload-id container) the screen behind loads again as a reload of the same
        // URL (reloadTarget: a server-static screen is otherwise kept), which makes the dialog anew, so it leaves its entry (put)
        submitted(vm, form, reloadPage) {
            const values = keepOpen.values(form.fields, vm.keepValues);
            const rootVm_ = vm.$root || {};
            form.fieldsOriginal = Object.assign({}, form.fieldsOriginal, values);
            form.fields = Object.assign({}, form.fieldsOriginal);
            form.fieldErrors = {};
            // once the emptied fields are drawn, their rules (Required) have run on the change: the fresh form shows none
            if (vm.$nextTick) vm.$nextTick(() => {
                const qForm = form.$refs && form.$refs.qForm;
                if (qForm && qForm.resetValidation) qForm.resetValidation();
                const dialog = vm.$refs && vm.$refs.dialog;
                if (dialog && dialog.focusFirst) dialog.focusFirst();
            });
            if (!reloadPage) return;
            keepOpen.put(vm.id, values, rootVm_.currentLinkUrl);
            vm.keptForm = form;
            rootVm_.reloadTarget = true;
            formFocus.reload();
            if (rootVm_.reloadSubscreens) rootVm_.reloadSubscreens();
        },
        // the dialog goes with the page that loads again: its entry takes what the user typed in the form since the save, which
        // the dialog made anew puts back (typed: in the fields, not their first values)
        leaving(vm) {
            const entry = vm.id ? keepOpen.entries[vm.id] : null;
            const form = vm.keptForm;
            vm.keptForm = null;
            if (!entry || !form || !form.fields) return;
            const typed = {};
            Object.keys(form.fields).forEach((name) => {
                if (!(name in entry.values) && form.fields[name] !== (form.fieldsOriginal || {})[name]) typed[name] = form.fields[name];
            });
            entry.typed = typed;
        },
        // a dialog closed by the user: nothing kept for it any more
        close(vm) {
            vm.reopened = false;
            vm.keptValues = null;
            vm.keptTyped = null;
            if (vm.id) delete keepOpen.entries[vm.id];
        },
        // a dialog made: open it again when one of its id was kept open on this screen
        reopen(vm) {
            const entry = keepOpen.take(vm.id, vm.$root && vm.$root.currentLinkUrl);
            if (!entry) return false;
            vm.keptValues = entry.values;
            vm.keptTyped = entry.typed || null;
            // shown as it was before the page loaded again: no opening transition (Quasar's fade and the backdrop's)
            vm.reopened = true;
            vm.isShown = true;
            return true;
        }
    };
    moqui.keepOpen = keepOpen;

    // _openDialog (docs/dev/Practices-App-Dev.md): the dialog whose id the screen's query names opens as it is made, after a
    // transition's answer or from a link. The query is the screen's own (mScreen: a dynamic dialog's or container's, else the page's),
    // so a server-static screen, whose template holds no request data, opens it too.
    moqui.openDialogAsked = (vm) => {
        const params = (vm && vm.mScreen && vm.mScreen.parameters) || (vm && vm.$root && vm.$root.currentParameters) || {};
        return !!(vm && vm.id) && params._openDialog === vm.id;
    };
    // Once a dialog the page's query names (or the server-merged macros' open-dialog) has opened, it does not open again for that
    // URL: the shell loads the screen again in place (the menu data arriving after the screen, a keep-open save, the phone width)
    // and a new instance of the dialog would open once more; one the reload took away while it was open opens again. The page's URL keeps the parameter (taking it out of
    // currentParameters made the screen load again, which closed the dialog just opened): the dialog's id is kept against the URL
    // until the next setUrl (moqui.openedDialogs.clear), so a transition's answer naming it again opens it again, as the terminal
    // opens it each time a screen is gone to with it. A dynamic container's dialog follows its own URL as before.
    moqui.openedDialogs = {
        at: {},
        key(vm) { return vm && vm.id && !(vm.mScreen && vm.mScreen.containerId) && vm.$root ? String(vm.$root.currentLinkUrl || "") : null; },
        // whether the dialog vm, asked to open as it is made, opened already for the page's URL
        opened(vm) { const url = moqui.openedDialogs.key(vm); return url !== null && moqui.openedDialogs.at[vm.id] === url; },
        mark(vm) { const url = moqui.openedDialogs.key(vm); if (url !== null) moqui.openedDialogs.at[vm.id] = url; },
        forget(vm) { if (vm && vm.id) delete moqui.openedDialogs.at[vm.id]; },
        clear() { moqui.openedDialogs.at = {}; }
    };
    // Whether the dialog vm opens as it is made: asked by the server-merged macros (openDialog) or the screen's query, and not
    // opened already for this URL (moqui.openedDialogs). True marks it opened.
    moqui.openDialogNow = (vm) => {
        if (!(vm.openDialog || moqui.openDialogAsked(vm)) || moqui.openedDialogs.opened(vm)) return false;
        moqui.openedDialogs.mark(vm);
        return true;
    };

    // A container-dialog is a container of the root by its id (addContainer), so a form's background-hide-id (submit-hide-id) naming
    // it closes it; its content is the page's, so reload and load do nothing. tooltip is the button's (and the slot button's).
    // data-dialog-id on the element pressed to open it: the row keys' e and f press it (moqui.listKeys). keep-open and keep-values:
    // it stays open after a successful submit (moqui.keepOpen).
    component("m-container-dialog", {
        name: "mContainerDialog",
        inject: { mScreen: { default: null } },
        props: { id: String, color: String, buttonText: String, buttonClass: String, title: String, width: String, openDialog: { type: Boolean, default: false },
            buttonIcon: { type: String, default: "open_in_new" }, tooltip: String, shortcut: String, keepOpen: Boolean, keepValues: String },
        // reopened: made again open by keepOpen.reopen, so it shows with no opening transition until it closes
        data() { return { isShown: false, reopened: false }; },
        provide() { return { mKeepOpen: this.keepOpen ? this : null }; },
        // shortcut: the screen's key that opens it (moqui.keymap.screenBindings), shown in the button
        template:
            '<span>' +
                '<span @click="show()" :data-shortcut="shortcut || undefined" :data-dialog-id="id || undefined"><slot name="button"><q-btn dense unelevated no-caps :icon="buttonIcon" :label="buttonText" :aria-label="!buttonText ? (tooltip || title) : undefined" :aria-keyshortcuts="shortcut ? moqui.keymap.shortcutAria(shortcut) : undefined" :class="moqui.tonalClass(color, buttonClass)">' +
                    '<span v-if="shortcut" class="m-kbd m-shortcut" aria-hidden="true">{{shortcut}}</span></q-btn></slot>' +
                    '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip></span>' +
                '<m-dialog ref="dialog" v-model="isShown" :id="id" :title="title" :color="color" :width="width" :instant="reopened"><slot></slot></m-dialog>' +
            '</span>',
        methods: { show() { this.isShown = true; }, hide() { this.isShown = false; }, reload() {}, load() {} },
        watch: { isShown(shown) { if (!shown) keepOpen.close(this); } },
        created() { this.keptValues = null; this.keptTyped = null; this.keptForm = null; },
        mounted() {
            if (this.id) this.$root.addContainer(this.id, this);
            if (this.keepOpen && keepOpen.reopen(this)) return;
            if (moqui.openDialogNow(this)) this.isShown = true;
        },
        beforeUnmount() {
            keepOpen.leaving(this);
            // taken away open by the screen loading again (not closed by the user): the dialog made anew opens again
            if (this.isShown) moqui.openedDialogs.forget(this);
            if (this.id) this.$root.removeContainer(this.id, this);
        }
    });

    component("m-dynamic-container", {
        name: "mDynamicContainer",
        inject: { mAnswer: { default: null } },
        // answer: asked with the screen that a form or an in-place edit in the container, or in a dialog of it, was answered with
        // ("" for an in-place edit saved without one) and the element id of the edit; true when it shows that itself, so that the
        // page does not go there (the peek pane of m-list-views)
        props: { id: { type: String, required: true }, url: String, answer: Function },
        // shownUrl is the URL of the screen that is shown, curUrl that of the one asked for, which may still load
        data() { return { curComponent: moqui.EmptyComponent, curUrl: "", shownUrl: "" }; },
        provide() { return { mScreen: moqui.urlScreen(() => this.curUrl, this.id), mAnswer: this.answer || this.mAnswer }; },
        template: '<component :is="curComponent" ref="screen"></component>',
        methods: {
            // The shell's refresh of a container it keeps (a tray tab, on a shellCounts push and the poll while the socket is down):
            // the screen's own shellRefresh() when its component has one, so it updates in place (an open chat room stays open),
            // else a reload.
            shellRefresh() {
                const screen = this.$refs.screen;
                if (screen && typeof screen.shellRefresh === "function") {
                    try { screen.shellRefresh(); } catch (err) { console.error("shellRefresh of " + this.id + " failed", err); }
                    return;
                }
                this.reload();
            },
            // the screen again: the content shown stays until the new one is there (a tray tab keeps its place); the same component
            // (a cached one) is made again by a moment without it
            reload() {
                const url = this.curUrl;
                if (!url) return;
                const load = moqui.actLoad;
                moqui.loadComponent(url, (comp) => {
                    if (this.curUrl !== url) return;
                    this.load_ = load;
                    if (comp !== this.curComponent) { moqui.drawFor(load, this, () => { this.curComponent = comp; }); return; }
                    this.curComponent = moqui.EmptyComponent;
                    this.$nextTick(() => moqui.drawFor(load, this, () => { this.curComponent = comp; }));
                }, this.id, load);
            },
            // method "post": url names a transition that changes data, sent as a POST with the session token and its query as the body
            // (a GET of it is refused); then its messages are shown and the container's own screen loads again
            load(url, method) {
                if (method !== "post") { if (this.curUrl === url) this.reload(); else this.curUrl = url; return; }
                const at = url.indexOf("?");
                moqui.request(at > 0 ? url.slice(0, at) : url, { method: "POST", params: at > 0 ? url.slice(at + 1) : "" }).then((result) => {
                    const json = result.json;
                    if (moqui.isPlainObject(json)) moqui.notifyMessages(json.messageInfos, json.errors, json.validationErrors);
                    this.reload();
                }, moqui.handleAjaxError);
            }
        },
        watch: {
            curUrl(newUrl) {
                if (!newUrl || newUrl.length === 0) { this.curComponent = moqui.EmptyComponent; this.shownUrl = ""; return; }
                const load = moqui.loadFor(this);
                moqui.loadComponent(newUrl, (comp) => {
                    this.load_ = load;
                    moqui.drawFor(load, this, () => { this.curComponent = comp; this.shownUrl = newUrl; });
                }, this.id, load);
            }
        },
        created() { this.load_ = moqui.loadFor(this); },
        mounted() { this.$root.addContainer(this.id, this); this.curUrl = this.url; },
        beforeUnmount() { this.$root.removeContainer(this.id, this); }
    });

    component("m-dynamic-dialog", {
        name: "mDynamicDialog",
        inject: { mScreen: { default: null } },
        props: { id: String, url: { type: String, required: true }, color: String, buttonText: String, buttonClass: String, title: String, width: String,
            openDialog: { type: Boolean, default: false }, dynamicParams: { type: Object, default: null }, buttonIcon: { type: String, default: "open_in_new" },
            tooltip: String, shortcut: String, keepOpen: Boolean, keepValues: String },
        data() { return { curComponent: moqui.EmptyComponent, curUrl: "", loadedUrl: "", shownUrl: "", isShown: false, reopened: false }; },
        provide() { return { mScreen: moqui.urlScreen(() => this.loadedUrl, this.id), mKeepOpen: this.keepOpen ? this : null }; },
        template:
            '<span>' +
                '<q-btn dense unelevated no-caps :icon="buttonIcon" :label="buttonText" :class="moqui.tonalClass(color, buttonClass)" @click="isShown = true" :data-dialog-id="id || undefined"' +
                    ' :aria-label="!buttonText ? (tooltip || title) : undefined"' +
                    ' :data-shortcut="shortcut || undefined" :aria-keyshortcuts="shortcut ? moqui.keymap.shortcutAria(shortcut) : undefined"><span v-if="shortcut" class="m-kbd m-shortcut" aria-hidden="true">{{shortcut}}</span><q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip></q-btn>' +
                '<m-dialog ref="dialog" v-model="isShown" :id="id" :title="title" :color="color" :width="width" :instant="reopened"><component :is="curComponent"></component></m-dialog>' +
            '</span>',
        methods: {
            reload() { if (this.isShown) { this.isShown = false; this.$nextTick(() => { this.isShown = true; }); } },
            load(url) { this.curUrl = url; },
            hide() { this.isShown = false; }
        },
        watch: {
            curUrl(newUrl) {
                if (!newUrl || newUrl.length === 0) { this.curComponent = moqui.EmptyComponent; this.loadedUrl = ""; this.shownUrl = ""; return; }
                // values of other fields on the page, by element id, are added to the URL
                if (moqui.isPlainObject(this.dynamicParams)) {
                    const parts = [];
                    Object.keys(this.dynamicParams).forEach((key) => {
                        const el = root.document.getElementById(this.dynamicParams[key]);
                        const value = el && (el.value || (el.querySelector("select") || {}).value);
                        if (value && value.length) parts.push(encodeURIComponent(key) + "=" + encodeURIComponent(value));
                    });
                    if (parts.length) newUrl = newUrl + (newUrl.indexOf("?") > 0 ? "&" : "?") + parts.join("&");
                }
                this.loadedUrl = newUrl;
                const load = moqui.loadFor(this);
                moqui.loadComponent(newUrl, (comp) => {
                    this.load_ = load;
                    moqui.drawFor(load, this, () => { this.curComponent = comp; this.shownUrl = newUrl; });
                    this.$nextTick(() => { if (this.$refs.dialog) this.$refs.dialog.focusFirst(); });
                }, this.id, load);
            },
            isShown(newShown) {
                this.curUrl = newShown ? this.url : "";
                if (!newShown) keepOpen.close(this);
            }
        },
        created() { this.keptValues = null; this.keptTyped = null; this.keptForm = null; this.load_ = null; },
        mounted() {
            this.$root.addContainer(this.id, this);
            if (this.keepOpen && keepOpen.reopen(this)) return;
            if (moqui.openDialogNow(this)) this.isShown = true;
        },
        beforeUnmount() {
            keepOpen.leaving(this);
            // taken away open by the screen loading again (not closed by the user): the dialog made anew opens again
            if (this.isShown) moqui.openedDialogs.forget(this);
            this.$root.removeContainer(this.id, this);
        }
    });

    component("m-tree-top", {
        name: "mTreeTop",
        template: '<ul :id="id" class="tree-list"><m-tree-item v-for="model in itemList" :key="model.id" :model="model" :top="top"></m-tree-item></ul>',
        props: { id: { type: String, required: true }, items: { type: [String, Array], required: true }, openPath: String, parameters: Object },
        data() { return { urlItems: null, currentPath: null }; },
        computed: {
            top() { return this; },
            itemList() { if (this.urlItems) return this.urlItems; return Array.isArray(this.items) ? this.items : []; }
        },
        mounted() {
            if (!moqui.isString(this.items)) return;
            this.currentPath = this.openPath;
            const params = Object.assign({ treeNodeId: "#", treeOpenPath: this.openPath }, this.parameters);
            moqui.request(this.items, { method: "POST", params, load: moqui.loadFor(this) }).then((result) => { this.urlItems = result.json; }, moqui.handleAjaxError);
        }
    });

    // A node of the tree. The server sends a node's children as a list when the node is on the open path, else as a boolean: true means
    // they load from the tree's URL when the node is opened, false that it is a leaf. The list drawn is the loaded one over the model's.
    component("m-tree-item", {
        name: "mTreeItem",
        template:
            '<li :id="model.id">' +
                '<i v-if="isFolder" @click="toggle" class="fa" :class="{\'fa-chevron-right\':!open, \'fa-chevron-down\':open}"></i>' +
                '<i v-else class="fa fa-square-o"></i>' +
                ' <span @click="setSelected">' +
                    '<m-link v-if="linkHref" :href="linkHref" :load-id="model.a_attr.loadId" :load-method="model.a_attr.loadMethod" :class="{\'text-success\':selected}">{{model.text}}</m-link>' +
                    '<span v-else :class="{\'text-success\':selected}">{{model.text}}</span>' +
                '</span>' +
                '<ul v-show="open" v-if="hasChildren"><m-tree-item v-for="child in children" :key="child.id" :model="child" :top="top"></m-tree-item></ul>' +
            '</li>',
        props: { model: Object, top: Object },
        data() { return { open: false, loadedChildren: null }; },
        computed: {
            linkHref() { const attrs = this.model.a_attr; return attrs ? attrs.urlText || attrs.href || "" : ""; },
            children() { return this.loadedChildren || this.model.children; },
            isFolder() { const children = this.children; if (!children) return false; return Array.isArray(children) ? children.length > 0 : true; },
            hasChildren() { return Array.isArray(this.children) && this.children.length > 0; },
            selected() { return this.top.currentPath === this.model.id; }
        },
        watch: {
            open(newVal) {
                if (!newVal) return;
                const url = this.top.items;
                if (this.children && moqui.isBoolean(this.children) && moqui.isString(url)) {
                    const liAttr = this.model.li_attr;
                    const params = Object.assign({ treeNodeId: this.model.id, treeNodeName: liAttr && liAttr.treeNodeName ? liAttr.treeNodeName : "", treeOpenPath: this.top.currentPath }, this.top.parameters);
                    // an answer that is not a list leaves the node a folder that fetches again on the next open
                    moqui.request(url, { method: "POST", params, load: moqui.loadFor(this) }).then((result) => { if (Array.isArray(result.json)) this.loadedChildren = result.json; }, moqui.handleAjaxError);
                }
            }
        },
        methods: {
            toggle() { if (this.isFolder) this.open = !this.open; },
            setSelected() { this.top.currentPath = this.model.id; this.open = true; }
        },
        mounted() { if (this.model.state && this.model.state.opened) this.open = true; }
    });

    /* ========== general field components ========== */

    // The options of an editable select from what its editable-load transition answered: a list of {value, label} (or key and
    // text, or plain values), or as Java's jEditable a map of key to label with the current key under "selected". Gives
    // {options, selected}; selected is undefined when the answer names none. Pure, for the node tests.
    moqui.editableOptions = (answer) => {
        const one = (item) => {
            if (moqui.isPlainObject(item)) {
                const value = item.value !== undefined ? item.value : item.key !== undefined ? item.key : item.id;
                const label = item.label !== undefined ? item.label : item.text !== undefined ? item.text : item.description;
                return { value: value === undefined || value === null ? "" : String(value), label: String(label === undefined || label === null ? value : label) };
            }
            return { value: String(item), label: String(item) };
        };
        if (Array.isArray(answer)) return { options: answer.map(one), selected: undefined };
        if (moqui.isPlainObject(answer)) {
            if (Array.isArray(answer.options)) return { options: answer.options.map(one), selected: answer.selected === undefined ? undefined : String(answer.selected) };
            const options = Object.keys(answer).filter((key) => key !== "selected").map((key) => ({ value: key, label: String(answer[key]) }));
            return { options, selected: answer.selected === undefined ? undefined : String(answer.selected) };
        }
        return { options: [], selected: undefined };
    };

    // Click to edit, or Enter or Space on it. The text is a button in the element named by label-type, so a heading stays one, and an
    // empty one shows as the placeholder (display-if-empty), so there is something to click. Beside the label of a field
    // (m-field-text) the button's name is the label and the text. The widget type is textarea or text-line; select (the options given,
    // or loaded from load-url when the editor opens; value is the current key, else the option whose label is the text); date
    // or date-time (QDate, with QTime, in yyyy-MM-dd and yyyy-MM-dd HH:mm). With load-url the current value is fetched when the
    // editor opens; its answer {value, allowEmpty: true} adds Clear. A save posts what the editor started from as currentValue,
    // shows the answer's valueText, else the option's label or the text, and is told to the page (m-editable-saved); the page of
    // the answer's screenUrl is shown, for a save that changes more of the page than the text. The editor
    // is open until the answer is there, and stays open, or opens again, with what was typed when the save is refused: it then
    // starts from what is saved now, so that a second save writes over a change that the first was refused for.
    component("m-editable", {
        name: "mEditable",
        inject: { mAnswer: { default: null }, mListViews: { default: null } },
        props: { id: { type: String, required: true }, labelType: { type: String, default: "span" }, labelValue: { type: String, default: "" },
            url: { type: String, required: true }, urlParameters: { type: Object, default: () => ({}) },
            parameterName: { type: String, default: "value" }, widgetType: { type: String, default: "textarea" },
            loadUrl: String, loadParameters: Object, indicator: { type: String, default: "Saving" }, tooltip: { type: String, default: "Click to edit" },
            cancel: { type: String, default: "Cancel" }, submit: { type: String, default: "Save" }, placeholder: String,
            options: Array, value: String },
        data() {
            const text = moqui.htmlDecode(String(this.labelValue || "").replace(/<br\s*\/?>/gi, "\n"));
            let current = this.value;
            if (current === undefined || current === null) {
                const match = (this.options || []).find((option) => String(option.label) === text);
                current = match ? String(match.value) : text;
            }
            return { shown: this.labelValue || "", current, editValue: "", startValue: "", mayClear: false, saving: false, open: false, refused: false, loadedOptions: null, loading: false };
        },
        computed: {
            isEmpty() { return !String(this.shown || "").replace(/<[^>]*>/g, "").trim(); },
            isDate() { return this.widgetType === "date" || this.widgetType === "date-time"; },
            dateMask() { return this.widgetType === "date-time" ? "YYYY-MM-DD HH:mm" : "YYYY-MM-DD"; },
            clearLabel() { return moqui.l10n ? moqui.l10n.localize("Clear") : "Clear"; },
            selectOptions() { return (this.loadedOptions || this.options || []).map((option) => ({ value: String(option.value), label: String(option.label) })); }
        },
        template:
            '<component :is="labelType"><span ref="button" :id="id" class="editable-label cursor-pointer" :class="{\'m-editable-empty\': isEmpty}"' +
                ' :title="saving ? indicator : tooltip" :aria-busy="saving" tabindex="0" role="button"' +
                ' @keydown.space.self.prevent @keyup.space.self.prevent="$refs.editor.show()">' +
                '<span v-if="isEmpty" class="m-muted m-editable-placeholder" v-text="placeholder || tooltip"></span><span v-else v-html="shown"></span>' +
                '<q-menu ref="editor" cover class="q-popup-edit" @before-show="beforeShow" @before-hide="open = refused = false">' +
                    '<q-select v-if="widgetType === \'select\'" v-model="editValue" :options="selectOptions" emit-value map-options dense outlined options-dense autofocus' +
                        ' :loading="loading" class="m-editable-select"></q-select>' +
                    '<div v-else-if="isDate" class="row no-wrap q-gutter-sm m-editable-date">' +
                        '<q-date v-model="editValue" :mask="dateMask" minimal flat></q-date>' +
                        '<q-time v-if="widgetType === \'date-time\'" v-model="editValue" :mask="dateMask" format24h flat></q-time>' +
                    '</div>' +
                    '<q-input v-else v-model="editValue" dense autofocus :type="widgetType === \'textarea\' ? \'textarea\' : \'text\'" :loading="loading"' +
                        ' @keyup.enter="widgetType === \'textarea\' ? null : save(editValue)"></q-input>' +
                    '<div class="q-popup-edit__buttons row justify-center no-wrap">' +
                        '<q-btn v-if="mayClear && startValue" flat color="primary" :label="clearLabel" :disable="saving" @click="save(\'\')"></q-btn>' +
                        '<q-btn flat color="primary" :label="cancel" v-close-popup></q-btn>' +
                        '<q-btn flat color="primary" :label="submit" :disable="loading" :loading="saving" @click="save(editValue)"></q-btn>' +
                    '</div>' +
                '</q-menu>' +
            '</span></component>',
        mounted() {
            const field = this.$refs.button.closest(".m-field-text");
            const label = field && field.querySelector(".m-field-text-label");
            if (!label) return;
            if (!label.id) label.id = this.id + "_label";
            this.$refs.button.setAttribute("aria-labelledby", label.id + " " + this.id);
        },
        methods: {
            // the value the editor starts from, and whether it may be cleared; what a refused save had stays in it
            start(value, mayClear) {
                this.startValue = value === null || value === undefined ? "" : String(value);
                if (!this.refused) this.editValue = this.startValue;
                this.mayClear = mayClear === true;
            },
            beforeShow() {
                this.open = true;
                this.start(this.current);
                if (!this.loadUrl || !this.loadUrl.length) return;
                this.loading = true;
                const params = Object.assign({ currentValue: this.current }, this.loadParameters);
                moqui.request(this.loadUrl, { method: "POST", params, accept: "application/json,text/plain" }).then((result) => {
                    this.loading = false;
                    const json = result.json;
                    if (this.widgetType === "select") {
                        const loaded = moqui.editableOptions(json);
                        this.loadedOptions = loaded.options;
                        if (loaded.selected !== undefined) this.start(loaded.selected);
                        return;
                    }
                    const value = json !== undefined ? (Array.isArray(json) ? json[0] : json) : result.text;
                    if (moqui.isPlainObject(value)) this.start(value.value !== undefined ? value.value : value.label, value.allowEmpty);
                    else if (value !== undefined && value !== null) this.start(value);
                }, (err) => { this.loading = false; moqui.handleAjaxError(err); });
            },
            save(value) {
                if (this.saving) return;
                const editor = this.$refs.editor;
                const text = value === null || value === undefined ? "" : String(value);
                if (text === this.startValue) { editor.hide(); return; }
                const params = Object.assign({ parameterName: this.parameterName, currentValue: this.startValue }, this.urlParameters, { [this.parameterName]: text });
                this.saving = true;
                const saved = moqui.request(this.url, { method: "POST", params }).then((result) => {
                    this.saving = false;
                    this.current = text;
                    if (editor) editor.hide();
                    const answer = result.json || {};
                    // a select shows the label of the option chosen
                    const option = this.widgetType === "select" ? this.selectOptions.find((item) => item.value === text) : null;
                    const valueText = answer.valueText !== undefined && answer.valueText !== null ? String(answer.valueText) : option ? option.label : text;
                    this.shown = moqui.htmlEncode(valueText).replace(/\n/g, "<br>");
                    if (result.json) moqui.notifyMessages(answer.messageInfos, answer.errors);
                    if (root.document && root.CustomEvent) root.document.dispatchEvent(new root.CustomEvent("m-editable-saved", { detail: { id: this.id, parameters: params, value: text } }));
                    // without a screen in the answer the peek pane it is in still reads its list's rows again
                    const shown = this.mAnswer && this.mAnswer(answer.screenUrl || "", this.id);
                    if (answer.screenUrl && !shown) this.$root.setUrl(answer.screenUrl);
                    return true;
                }, (err) => {
                    this.saving = false;
                    this.refused = true;
                    this.editValue = text;
                    moqui.handleAjaxError(err);
                    if (this.open) this.beforeShow();
                    else if (editor) editor.show();
                    return false;
                });
                if (this.mListViews) this.mListViews.saving(saved);
            }
        }
    });

    /* ========== form components ========== */

    // The forms of the screens shown (m-form, m-form-link, m-form-list and the m-checkbox-set of a list's selection), while
    // mounted. The root's formsVersion changes with them, so its screenContext is gathered again.
    moqui.screenForms = [];
    const formsChanged = () => { if (moqui.webrootVue && typeof moqui.webrootVue.formsVersion === "number") moqui.webrootVue.formsVersion += 1; };
    moqui.registerScreenForm = (vm) => { if (vm && moqui.screenForms.indexOf(vm) < 0) { moqui.screenForms.push(vm); formsChanged(); } };
    moqui.unregisterScreenForm = (vm) => { const i = moqui.screenForms.indexOf(vm); if (i >= 0) { moqui.screenForms.splice(i, 1); formsChanged(); } };

    // The forms part of the root's screenContext, from the registered forms (vms), the page (dom: hasTable(name), the
    // <name>_table element of a list is on the page; holds(vm, name), that list is inside the vm's element), the current
    // parameters and the context's selection-form:
    // - forms: [{name, kind, fields}], kind form (m-form), find (m-form-link) or list. A list's row forms (<list>_<n>) fold
    //   into it (fields, rows: their count), its header find form (<list>_header) gives its findFields, and an m-form-list
    //   or a multi form (one form for all rows) is a list too. A list is known by its <list>_table element.
    // - filters: [{form, parameters}] or null, the current parameters with a value that are find fields of a list or a find
    //   form (also their _op, _not, _ic, _from, _thru and period companions).
    // - selection: {form, ids} or null, the values of the selected rows of the selection-form list (its m-checkbox-set,
    //   or the rows of an m-form-list with selection, as rows).
    const META_FIELDS = ["moquiFormName", "moquiSessionToken", "_isMulti", "pageIndex", "orderByField", "lastStandalone", "formListFindId"];
    const FIND_SUFFIXES = ["_op", "_not", "_ic", "_from", "_thru", "_period", "_poffset", "_pdate"];
    moqui.screenFormsContext = (vms, dom, parameters, selectionForm) => {
        const page = dom || { hasTable: () => false, holds: () => false };
        const forms = [];
        const byName = {};
        const entry = (name, kind) => {
            if (!byName[name]) { byName[name] = { name, kind, fields: [] }; forms.push(byName[name]); }
            if (kind === "list") byName[name].kind = "list";
            return byName[name];
        };
        const addAll = (target, names) => names.forEach((name) => { if (target.indexOf(name) < 0) target.push(name); });
        const fieldNames = (fields) => Object.keys(fields || {}).filter((name) => META_FIELDS.indexOf(name) < 0);
        const holders = [];
        (vms || []).forEach((vm) => {
            if (!vm) return;
            const type = vm.$options && vm.$options.name ? vm.$options.name : "";
            if (Array.isArray(vm.checkboxValues) && vm.checkboxValues.length && vm.getCheckboxValueArray) holders.push(vm);
            if (type === "mCheckboxSet") return;
            const attrs = vm.$attrs || {};
            const name = String(vm.name || attrs.name || attrs.id || "");
            if (!name) return;
            if (type === "mFormList") {
                const list = entry(name, "list");
                const rows = Array.isArray(vm.rowList) ? vm.rowList : [];
                list.rows = rows.length;
                addAll(list.fields, fieldNames(rows[0]));
                return;
            }
            const part = /^(.+)_(\d+|header|first|second|last|clr)$/.exec(name);
            if (part && page.hasTable(part[1])) {
                const list = entry(part[1], "list");
                if (part[2] === "header") { list.findFields = list.findFields || []; addAll(list.findFields, fieldNames(vm.fields)); }
                else if (/^\d+$/.test(part[2])) { list.rows = (list.rows || 0) + 1; addAll(list.fields, fieldNames(vm.fields)); }
                return;
            }
            const fields = vm.fields || {};
            if (fields._isMulti === "true" && page.hasTable(name)) {
                const list = entry(name, "list");
                const indexes = {};
                fieldNames(fields).forEach((key) => {
                    const match = /^(.+)_(\d+)$/.exec(key);
                    if (!match) return;
                    indexes[match[2]] = true;
                    if (list.fields.indexOf(match[1]) < 0) list.fields.push(match[1]);
                });
                list.rows = Object.keys(indexes).length;
                return;
            }
            addAll(entry(name, type === "mFormLink" ? "find" : "form").fields, fieldNames(fields));
        });
        const filters = [];
        const params = parameters || {};
        forms.forEach((form) => {
            const finds = form.kind === "list" ? form.findFields : form.kind === "find" ? form.fields : null;
            if (!finds || !finds.length) return;
            const found = {};
            Object.keys(params).forEach((key) => {
                const value = params[key];
                if (value === null || value === undefined || value === "" || META_FIELDS.indexOf(key) >= 0) return;
                const suffix = FIND_SUFFIXES.find((end) => key.endsWith(end) && finds.indexOf(key.slice(0, -end.length)) >= 0);
                if (finds.indexOf(key) >= 0 || suffix) found[key] = value;
            });
            if (Object.keys(found).length) filters.push({ form: form.name, parameters: found });
        });
        let selection = null;
        if (selectionForm) {
            selection = { form: selectionForm, ids: [] };
            const holder = holders.find((vm) => page.holds(vm, selectionForm));
            const formList = (vms || []).find((vm) => vm && vm.$options && vm.$options.name === "mFormList" && vm.name === selectionForm && vm.selectedRows);
            if (holder) selection.ids = holder.getCheckboxValueArray().map((value) => String(value));
            else if (formList) selection.rows = formList.selectedRows();
        }
        return { forms, filters: filters.length ? filters : null, selection };
    };
    // the page part of screenFormsContext in the browser
    moqui.screenFormsDom = () => {
        const doc = root.document;
        if (!doc || !doc.getElementById) return null;
        return {
            hasTable: (name) => !!doc.getElementById(name + "_table"),
            holds: (vm, name) => {
                const el = vm && vm.$el;
                const table = doc.getElementById(name + "_table");
                return !!(el && table && el.contains && el.contains(table));
            }
        };
    };

    // Selected rows of a list: a state for each row, the shift click range, and the parameters for the selected values.
    const checkboxSetMixin = {
        inject: { mListViews: { default: null } },
        props: { checkboxCount: { type: Number, default: 100 }, checkboxParameter: String, checkboxListMode: Boolean, checkboxValues: Array },
        data() {
            return { checkboxAllState: false, checkboxLastIndex: null, checkboxLastChange: null, checkboxStates: new Array(this.checkboxCount).fill(false) };
        },
        methods: {
            setCheckboxAllState(newState) {
                this.checkboxAllState = newState;
                this.checkboxStates = this.checkboxStates.map(() => newState);
            },
            clickCheckbox(event, index) {
                if (event.shiftKey && this.checkboxLastIndex !== null && this.checkboxLastIndex !== index) {
                    const dir = index > this.checkboxLastIndex ? 1 : -1;
                    for (let i = this.checkboxLastIndex; i !== index; i += dir) this.checkboxStates[i] = this.checkboxLastChange;
                }
                this.checkboxLastIndex = index;
                // the click comes before the change of the box
                this.checkboxLastChange = !this.checkboxStates[index];
            },
            getCheckboxValueArray() {
                if (!this.checkboxValues) return [];
                const out = [];
                this.checkboxStates.forEach((state, i) => { if (state && this.checkboxValues[i]) out.push(this.checkboxValues[i]); });
                return out;
            },
            // formData has a set(name, value) method. Returns whether any row was selected.
            addCheckboxParameters(formData, parameter, listMode) {
                const parmName = parameter || this.checkboxParameter;
                const useList = listMode !== null && listMode !== undefined && listMode ? listMode : this.checkboxListMode;
                const values = this.getCheckboxValueArray();
                if (!values.length) return false;
                if (useList) formData.set(parmName, values.join(","));
                else {
                    values.forEach((value, i) => formData.set(parmName + "_" + i, value));
                    formData.set("_isMulti", "true");
                }
                return true;
            }
        },
        watch: {
            checkboxStates: { deep: true, handler(states) {
                this.checkboxAllState = states.length > 0 && states.every((state) => state);
                if (this.mListViews) this.mListViews.rowsSelected(this);
            } }
        },
        beforeUnmount() { if (this.mListViews) this.mListViews.selectionGone(this); }
    };
    moqui.checkboxSetMixin = checkboxSetMixin;

    // m-show-all: in a box of class m-show-all-box, the button that shows what in the box has no value (class m-empty), or hides it
    // again; the choice is kept as the user preference of preference-key (all, or some). What gets a value in its place (m-editable)
    // stays when the rest is hidden.
    component("m-show-all", {
        name: "mShowAll",
        props: { all: Boolean, preferenceKey: String, more: { type: String, default: "Show all fields" }, fewer: { type: String, default: "Show fewer" } },
        data() { return { shown: this.all }; },
        template:
            '<q-btn class="m-show-all m-btn-flat" :class="{\'m-show-all--on\': shown}" flat dense no-caps color="primary" :icon="shown ? \'sym_o_unfold_less\' : \'sym_o_unfold_more\'"' +
                ' :label="label" :aria-expanded="String(shown)" @click="toggle"></q-btn>',
        computed: { label() { return moqui.t(this.shown ? this.fewer : this.more); } },
        mounted() { root.document.addEventListener("m-editable-saved", this.filled); },
        beforeUnmount() { root.document.removeEventListener("m-editable-saved", this.filled); },
        methods: {
            toggle() {
                this.shown = !this.shown;
                if (this.preferenceKey && this.$root.setPreference && this.$root.userId) this.$root.setPreference(this.preferenceKey, this.shown ? "all" : "some");
            },
            filled({ detail }) {
                const box = this.$el.closest(".m-show-all-box");
                const editable = detail.value && root.document.getElementById(detail.id);
                if (!box || !editable || !box.contains(editable)) return;
                for (let place = editable.closest(".m-empty"); place; place = place.closest(".m-empty")) place.classList.remove("m-empty");
            }
        }
    });

    component("m-checkbox-set", {
        name: "mCheckboxSet",
        mixins: [checkboxSetMixin],
        template: '<span class="checkbox-set"><slot :checkboxAllState="checkboxAllState" :setCheckboxAllState="setCheckboxAllState"' +
            ' :checkboxStates="checkboxStates" :clickCheckbox="clickCheckbox" :addCheckboxParameters="addCheckboxParameters"></slot></span>',
        // the selected rows of a list are the screen context's selection
        mounted() { moqui.registerScreenForm(this); },
        beforeUnmount() { moqui.unregisterScreenForm(this); }
    });

    // The button a form was submitted with: the one clicked, else the one that has the focus.
    const submitButton = (el, clicked) => {
        const candidate = clicked || root.document.activeElement;
        if (candidate && candidate.matches && candidate.matches('button[type="submit"], input[type="submit"], input[type="image"]') && el.contains(candidate)) return candidate;
        return null;
    };
    const disableButton = (button) => {
        button.disabled = true;
        setTimeout(() => { button.disabled = false; }, 3000);
    };

    const appendFormValue = (formData, key, value, set) => {
        if (Array.isArray(value)) value.forEach((item) => appendFormValue(formData, key, item, false));
        else if (root.Blob && value instanceof root.Blob) formData.append(key, value);
        else if (set) formData.set(key, value === null || value === undefined ? "" : value);
        else formData.append(key, value === null || value === undefined ? "" : value);
    };

    // whether a transition's answer carries errors or validation errors
    moqui.responseHasErrors = (resp) => {
        if (!resp || !moqui.isPlainObject(resp)) return false;
        const some = (value) => (Array.isArray(value) || moqui.isString(value) ? value.length > 0 : !!value);
        return some(resp.errors) || some(resp.validationErrors);
    };

    // The answers of m-form's background submits, for the Assist hand-off (WebrootAssist.js, which reports the user's own save):
    // fn({form, ok, json, status}) after each answer, a refused one too (ok false, the error's json). moqui.onFormAnswer returns the
    // function that takes the listener back.
    moqui.formAnswerListeners = [];
    moqui.onFormAnswer = (fn) => {
        if (typeof fn !== "function") return () => {};
        moqui.formAnswerListeners.push(fn);
        return () => { const index = moqui.formAnswerListeners.indexOf(fn); if (index >= 0) moqui.formAnswerListeners.splice(index, 1); };
    };
    moqui.formAnswered = (vm, info) => {
        // once per submit: an answer whose handling failed is not told again as refused
        if (!vm || vm.answerTold) return;
        vm.answerTold = true;
        const answer = Object.assign({ form: vm }, info);
        moqui.formAnswerListeners.slice().forEach((fn) => {
            try { fn(answer); } catch (err) { console.error("form answer listener failed", err); }
        });
    };

    // A form's focus-field (docs/ui/Qvt-Client.md, Keys): where the cursor goes when the form is drawn. A screen gone to
    // focuses it, as always. A reload of the same screen (the same URL again, a keep-open dialog's save, the phone width)
    // makes its forms anew and must not take the user's focus: there only the form whose submit the screen answered
    // (an entry row posting to url=".") focuses its field again, so the next line is typed at once.
    const formFocus = {
        MS: 15000,
        // {form, at}: the form (its element id) whose submit went to a screen, until a form of that id is drawn
        submitted: null,
        // when the screen was last loaded again in place
        reloaded: 0,
        // a form's element id (the form's name in the macros; a list row's form has its own)
        key(vm) {
            const el = vm && vm.$refs && vm.$refs.qForm ? vm.$refs.qForm.$el : vm && vm.$el;
            return (el && el.id) || "";
        },
        // again: the answer is the form's screen again (screenAgain: a transition's url="."), whatever its parameters
        submit(vm, again, now) { formFocus.submitted = { form: formFocus.key(vm), at: now === undefined ? Date.now() : now, again: !!again }; },
        reload(now) { formFocus.reloaded = now === undefined ? Date.now() : now; },
        // another screen: forms focus their field as they are drawn. The first navigation after a submit the server answered with
        // the form's screen again (screenAgain; its parameters need not be the address's, so setUrl cannot tell it by the URL) is
        // that screen again, where only the submitted form takes the cursor; any later one, or one after another answer (a copy
        // landing on its new record, a record walk), is another screen.
        navigate(now) {
            const at = now === undefined ? Date.now() : now;
            const done = formFocus.submitted;
            if (done && done.again && !done.navigated && at - done.at <= formFocus.MS) { done.navigated = true; formFocus.reloaded = at; return; }
            formFocus.submitted = null;
            formFocus.reloaded = 0;
        },
        // Whether vm is the form just submitted, whose answer was this screen again; once (take) or only asked.
        again(vm, now, take) {
            const at = now === undefined ? Date.now() : now;
            const done = formFocus.submitted && at - formFocus.submitted.at <= formFocus.MS ? formFocus.submitted : null;
            const key = formFocus.key(vm);
            if (!(done && key && done.form === key)) return false;
            if (take) formFocus.submitted = null;
            return true;
        },
        // Whether a form drawn now focuses its focus-field: the one just submitted, once; one a dynamic container or dialog
        // loads (its own screen, drawn on the user's asking); else none for a while after a reload in place; else yes.
        drawn(vm, now) {
            const at = now === undefined ? Date.now() : now;
            if (formFocus.again(vm, at, true)) return true;
            if (vm && vm.mScreen && vm.mScreen.containerId) return true;
            return !(formFocus.reloaded && at - formFocus.reloaded <= formFocus.MS);
        },
        // The first control of a form element a user types in or picks from: an add row's field when its refocus-field names
        // none it has.
        firstControl(el) {
            if (!el || !el.querySelectorAll) return null;
            const found = Array.from(el.querySelectorAll('input:not([type="hidden"]):not([disabled]):not([type="checkbox"]):not([type="radio"]), textarea:not([disabled])'));
            return found.find((one) => !one.readOnly && (!one.getClientRects || one.getClientRects().length)) || null;
        },
        // The text field a focus-field put the cursor in as the page was drawn (not in a dialog, not after its own submit),
        // while it is untouched: no input, click or leaving it since. While it is also empty the screen's keys act in it
        // (moqui.keymap.handle), since a record screen opens with the cursor there.
        placedEl: null,
        place(el) {
            if (formFocus.placedEl === el) return;
            formFocus.placedEl = el;
            if (!el || !el.addEventListener) return;
            const leave = () => {
                if (formFocus.placedEl === el) formFocus.placedEl = null;
                ["input", "mousedown", "blur"].forEach((name) => el.removeEventListener(name, leave));
            };
            ["input", "mousedown", "blur"].forEach((name) => el.addEventListener(name, leave));
        },
        placed(el) { return !!el && el === formFocus.placedEl && !String(el.value || "").length; },
        // A field the form focused itself, left without input, shows no error as the cursor leaves it: Quasar validates a field
        // as it loses the focus, so a required one the user never typed in said Required (a screen key, a click elsewhere).
        // Quasar's order: its focus-out timeout (set at the DOM focusout, after this blur listener) sets the field unfocused,
        // whose watcher (the next tick) asks a debounced validation (a timeout of 0, set then). The timeout set in a timeout
        // this listener sets comes after the first and before the second, so resetValidation there cancels the validation
        // before it runs: nothing is shown and undone. A submit (Enter in the field, a tap on Submit) or an error already
        // shown ends this, so a submit's errors stay. vm is the m-form, whose q-form knows the field's component.
        quiet(vm, el) {
            if (!el || !el.addEventListener) return;
            const formEl = vm && vm.$refs && vm.$refs.qForm ? vm.$refs.qForm.$el : null;
            const done = () => {
                el.removeEventListener("input", done);
                el.removeEventListener("blur", blur);
                if (formEl) formEl.removeEventListener("submit", submit, true);
            };
            let submitted = false;
            const blur = () => {
                done();
                const reset = () => {
                    const fieldEl = el.closest ? el.closest(".q-field") : null;
                    if (submitted || !fieldEl || fieldEl.classList.contains("q-field--error")) return;
                    const qForm = vm.$refs.qForm;
                    const fields = qForm && qForm.getValidationComponents ? qForm.getValidationComponents() : [];
                    fields.forEach((field) => { if (field && field.$el && field.$el.contains && field.$el.contains(el) && field.resetValidation) field.resetValidation(); });
                };
                setTimeout(() => setTimeout(reset));
            };
            const submit = () => { submitted = true; done(); };
            el.addEventListener("input", done);
            el.addEventListener("blur", blur);
            if (formEl) formEl.addEventListener("submit", submit, true);
        },
        // The element to focus for a field name in a form element: a control of that name that is shown (a drop-down's name is
        // on a hidden select, so its search input or its own focus target), by the exact name before one that starts with it
        // (a date range's _from).
        target(el, name) {
            if (!el || !el.querySelectorAll || !name) return null;
            const escaped = String(name).replace(/["\\]/g, "\\$&");
            const named = Array.from(el.querySelectorAll('[name="' + escaped + '"]')).concat(Array.from(el.querySelectorAll('[name^="' + escaped + '"]')));
            for (let i = 0; i < named.length; i++) {
                const one = named[i];
                if (one.type !== "hidden" && !one.disabled && !one.classList.contains("hidden") && (!one.getClientRects || one.getClientRects().length)) return one;
                const field = one.closest && one.closest(".q-field");
                const control = field && field.querySelector('input:not([type="hidden"]):not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])');
                if (control) return control;
            }
            return null;
        }
    };
    moqui.formFocus = formFocus;

    // The fields and the buttons of a form. The value a field starts with is the fields-initial, and a changed field is
    // tinted by the widget through fieldChanged.
    component("m-form", {
        name: "mForm",
        mixins: [checkboxSetMixin],
        // a dialog that closes when a form in it submits without errors and has no submit-hide-id (the shell's quick create), and
        // the wizard whose step this form may be (m-subscreens-wizard: its answer moves the wizard on)
        // and the dialog that stays open after a successful submit (keep-open: moqui.keepOpen), whose kept values start the form
        inject: { mSubmitHide: { default: null }, mWizard: { default: null }, mKeepOpen: { default: null }, mScreen: { default: null },
            mAnswer: { default: null } },
        props: { disable: Boolean, fieldsInitial: Object, action: { type: String, required: true }, method: { type: String, default: "POST" }, readOnly: { type: Boolean, default: false },
            submitMessage: String, submitReloadId: String, submitHideId: String, focusField: String, noValidate: Boolean, excludeEmptyFields: Boolean, recentAuth: Boolean,
            parentCheckboxSet: Object, checkboxOptional: Boolean, bodyParameterNames: Array, validationErrorsInitial: Array,
            // a list's add row (a first-, second- or last-row form): the field the cursor goes back to after its own save answered
            // with this screen, or its first field when it has none of that name ("*": the first); not focused as the page is drawn
            refocusField: String },
        // submitted: after a background submit whose answer has no errors, with the answer (the JSON, or the text), so a .qvue host can react
        emits: ["submitted"],
        data() {
            return { fields: Object.assign({}, this.fieldsInitial), fieldsOriginal: Object.assign({}, this.fieldsInitial), buttonClicked: null,
                fieldErrors: {}, fieldErrorValues: {} };
        },
        provide() { return { mForm: this }; },
        watch: {
            // an error stays by its field until the value changes
            fields: {
                deep: true,
                handler() {
                    Object.keys(this.fieldErrors).forEach((name) => {
                        if (this.fields[name] !== this.fieldErrorValues[name]) delete this.fieldErrors[name];
                    });
                }
            }
        },
        created() {
            if (this.validationErrorsInitial && this.validationErrorsInitial.length) moqui.placeFieldErrors(this, { validationErrors: this.validationErrorsInitial });
            // a keep-open dialog opened again after a submit: the values the user kept, for the fields this form has
            const kept = this.mKeepOpen && this.mKeepOpen.keptValues;
            if (kept) Object.keys(kept).forEach((name) => {
                if (!(name in this.fields)) return;
                this.fields[name] = kept[name];
                this.fieldsOriginal[name] = kept[name];
            });
            // and what the user typed while the screen loaded again, as typed
            const typed = this.mKeepOpen && this.mKeepOpen.keptTyped;
            if (typed) Object.keys(typed).forEach((name) => { if (name in this.fields) this.fields[name] = typed[name]; });
        },
        template:
            '<q-form ref="qForm" @submit.prevent="submitForm" @reset.prevent="resetForm" autocapitalize="off" autocomplete="off">' +
                '<fieldset :disabled="disable" style="border:0;padding:0;margin:0;min-width:0"><slot :fields="fields" :checkboxAllState="checkboxAllState" :setCheckboxAllState="setCheckboxAllState"' +
                    ' :checkboxStates="checkboxStates" :clickCheckbox="clickCheckbox" :addCheckboxParameters="addCheckboxParameters"' +
                    ' :blurSubmitForm="blurSubmitForm" :hasFieldsChanged="hasFieldsChanged" :fieldChanged="fieldChanged"></slot>' +
            '</fieldset></q-form>',
        computed: { hasFieldsChanged() { return moqui.fieldValuesDiff(this.fields, this.fieldsOriginal); } },
        methods: {
            submitForm() {
                if (this.disable) return;
                if (this.noValidate) this.submitGo();
                else this.$refs.qForm.validate().then((success) => {
                    if (success) this.submitGo();
                    else if (this.mWizard) this.mWizard.stepRefused(this);
                });
            },
            resetForm() { this.fields = Object.assign({}, this.fieldsOriginal); },
            blurSubmitForm() {
                if (this.hasFieldsChanged) this.submitForm();
                return true;
            },
            fieldChanged(name) { return moqui.fieldChanged(this.fields, this.fieldsOriginal, name); },
            setFieldErrors(list) {
                const errors = {};
                const values = {};
                list.forEach((ve) => {
                    errors[ve.field] = errors[ve.field] ? errors[ve.field] + "; " + ve.message : ve.message;
                    values[ve.field] = this.fields[ve.field];
                });
                this.fieldErrors = errors;
                this.fieldErrorValues = values;
            },
            // reauthed: sent again once the user confirmed who they are (a refusal for want of a recent sign-in)
            submitGo(reauthed, asked) {
                if (this.disable) return;
                // recent-auth: the transition needs a recent sign-in, so the user is asked before the form, and a file in it, is
                // sent; the server checks too, and its refusal asks as any form's does
                if (this.recentAuth && !reauthed && !asked && moqui.reauth) {
                    if (this.asking) return;
                    this.asking = true;
                    moqui.reauth.ensure().finally(() => { this.asking = false; }).then(() => this.submitGo(false, true), (err) => {
                        if (this.mWizard) this.mWizard.stepRefused(this);
                        if (!err || err.reasonCode !== "cancelled") notify(Object.assign({}, moqui.notifyOptsError, { message: String((err && (err.errors || err.message)) || err) }));
                    });
                    return;
                }
                this.fieldErrors = {};
                this.answerTold = false;
                const formEl = this.$refs.qForm.$el;
                const button = submitButton(formEl, this.buttonClicked);
                let btnName = null;
                let btnValue = null;
                if (button) {
                    if (button.hasAttribute("name")) { btnName = button.getAttribute("name"); btnValue = button.value; }
                    disableButton(button);
                }
                const formData = Object.keys(this.fields).length ? new root.FormData() : new root.FormData(formEl);
                Object.keys(this.fields).forEach((key) => appendFormValue(formData, key, this.fields[key], true));
                const remove = [];
                Array.from(formData.entries()).forEach(([fieldName, fieldValue]) => {
                    // an unfilled mask (underscores) is empty
                    if (moqui.isString(fieldValue) && fieldValue.startsWith("__")) formData.set(fieldName, "");
                    if (this.excludeEmptyFields && (fieldValue === "" || fieldValue === null || fieldValue === undefined)) remove.push(fieldName);
                });
                remove.forEach((name) => formData.delete(name));
                formData.set("moquiSessionToken", this.$root.moquiSessionToken);
                if (btnName) formData.set(btnName, btnValue);
                // A row action posts the selected rows. With none selected it does not post (Java's posted without them).
                if (this.parentCheckboxSet && this.parentCheckboxSet.addCheckboxParameters && !this.parentCheckboxSet.addCheckboxParameters(formData) && !this.checkboxOptional) {
                    if (button) button.disabled = false;
                    notify(Object.assign({}, moqui.notifyOptsInfo, { type: "warning", message: moqui.l10n ? moqui.l10n.localize("Select one or more rows first") : "Select one or more rows first" }));
                    return;
                }

                const root_ = this.$root;
                root_.loading++;
                if (this.mWizard && this.mWizard.isStepForm(this)) this.mWizard.stepSubmitting(this);
                let arrived = false;
                const method = this.method.toUpperCase();
                let target = this.$root.appRootPath + this.action;
                const init = { method, credentials: "same-origin", headers: { Accept: "application/json", "X-CSRF-Token": this.$root.moquiSessionToken } };
                if (method === "GET") {
                    // the session's token goes in the header alone: an address is kept in logs and the history
                    formData.delete("moquiSessionToken");
                    const search = new root.URLSearchParams(formData).toString();
                    target += (target.indexOf("?") > 0 ? "&" : "?") + search;
                } else init.body = formData;
                // A wizard draft acknowledges exactly the submitted values even if its step unmounts before the answer.
                const acknowledgeDraft = this.mWizard && this.mWizard.captureDraftSubmit ? this.mWizard.captureDraftSubmit(this) : null;
                root.fetch(target, init).then((response) => {
                    arrived = true;
                    root_.loading--;
                    root_.getCsrfToken(response);
                    const disposition = response.headers.get("Content-Disposition");
                    if (response.ok && disposition && (disposition.indexOf("attachment") !== -1 || disposition.indexOf("inline") !== -1)) {
                        return response.blob().then((blob) => {
                            const match = /filename[^;=\n]*=((['"]).*?\2|[^;\n]*)/.exec(disposition);
                            const filename = disposition.indexOf("attachment") !== -1 && match && match[1] ? match[1].replace(/['"]/g, "") : "";
                            if (filename) return moqui.saveBlob(filename, blob);
                            const downloadUrl = root.URL.createObjectURL(blob);
                            root.location.href = downloadUrl;
                            setTimeout(() => root.URL.revokeObjectURL(downloadUrl), 100);
                        });
                    }
                    return response.text().then((text) => {
                        // the answer is read as JSON only when the server says it is (a transition's JSON answers are
                        // application/json): another text, a rendered screen, may be all of it what the request sent
                        let json;
                        if (moqui.isJsonAnswer(response.headers)) {
                            try { json = JSON.parse(text); } catch (err) { json = undefined; }
                        }
                        if (!response.ok) throw { status: response.status, statusText: response.statusText, text, json,
                            reauth: response.headers.get("X-Moqui-Reauth") === "required" };
                        const answer = json !== undefined ? json : text;
                        if (acknowledgeDraft) acknowledgeDraft(answer);
                        this.handleResponse(answer);
                    });
                }).catch((err) => {
                    if (!arrived) root_.loading--;
                    // a refused save: the user fixes it and saves again at once (a good one keeps its button off for 3 s)
                    if (button) button.disabled = false;
                    // refused for want of a recent sign-in (check#RecentAuth, docs/security/Recent-Auth.md): the user confirms
                    // who they are and the form is sent once more; a cancel shows the refusal
                    if (err && err.reauth && !reauthed && moqui.reauth) {
                        moqui.reauth.confirm().then(() => this.submitGo(true), () => this.submitRefused(err));
                        return;
                    }
                    this.submitRefused(err);
                });
            },
            submitRefused(err) {
                moqui.formAnswered(this, { ok: false, json: err && moqui.isPlainObject(err.json) ? err.json : null, status: err && err.status !== undefined ? err.status : 0 });
                if (err && err.json) err = Object.assign({}, err, { json: moqui.placeFieldErrors(this, err.json) });
                moqui.handleLoadError(err && err.status !== undefined ? err : { status: 0, error: err, text: "" });
                if (this.mWizard) this.mWizard.stepRefused(this);
            },
            handleResponse(resp) {
                let rest = null;
                // the step form of a wizard: the wizard goes where the answer says (docs/ui/Qvt-Client.md, Wizard and stack panels)
                const wizard = this.mWizard && this.mWizard.isStepForm(this) ? this.mWizard : null;
                // in a keep-open dialog a good answer leaves the dialog open, its form started again (moqui.keepOpen)
                const keep = !wizard && this.mKeepOpen && !moqui.responseHasErrors(resp) && keepOpen.applies(this) ? this.mKeepOpen : null;
                if (resp && moqui.isPlainObject(resp)) {
                    rest = moqui.placeFieldErrors(this, resp);
                    // the screen the answer names: when it is this one again, this form's focus-field takes the cursor (formFocus)
                    if (!wizard && !keep && resp.screenUrl && resp.screenUrl.length > 0 && !moqui.responseHasErrors(resp)) formFocus.submit(this, resp.screenAgain === true);
                    if (!wizard && !keep && resp.screenUrl && resp.screenUrl.length > 0) { if (!(this.mAnswer && this.mAnswer(resp.screenUrl))) this.$root.setUrl(resp.screenUrl); }
                    else if (!wizard && !keep && moqui.followableLink(resp.redirectUrl)) root.location.href = moqui.followableLink(resp.redirectUrl);
                // an empty answer is a transition's type="none" response; other text that is not JSON is worth a warning
                } else if (resp) console.warn("m-form non-JSON response");
                let hidden;
                if (this.submitHideId && this.submitHideId.length > 0) { if (!keep || this.submitHideId !== keep.id) this.$root.hideContainer(this.submitHideId); }
                else if (this.mSubmitHide && !keep && !moqui.responseHasErrors(resp)) hidden = this.mSubmitHide.hide();
                if (this.submitReloadId && this.submitReloadId.length > 0) this.$root.reloadContainer(this.submitReloadId);
                if (keep) keepOpen.submitted(keep, this, !(this.submitReloadId && this.submitReloadId.length > 0));
                const showMessages = () => {
                    const notified = rest && moqui.notifyMessages(rest.messageInfos, rest.errors, rest.validationErrors);
                    if (this.submitMessage && this.submitMessage.length) {
                        notify(Object.assign({}, moqui.notifyOpts, { message: this.submitMessage }));
                        addNotify(this.submitMessage, "success");
                    } else if (!notified && !wizard) notify(Object.assign({}, moqui.notifyOpts, { message: "Submit successful" }));
                };
                // A closing modal still owns its focus and hit targets. Offer actionable success messages once it is gone.
                if (hidden && typeof hidden.then === "function") hidden.then(showMessages);
                else showMessages();
                if (wizard) wizard.stepAnswered(this, resp);
                if (!moqui.responseHasErrors(resp)) this.$emit("submitted", resp);
                moqui.formAnswered(this, { ok: !moqui.responseHasErrors(resp), json: moqui.isPlainObject(resp) ? resp : null, status: 200 });
            }
        },
        mounted() {
            if (this.mWizard) this.mWizard.addForm(this);
            const el = this.$refs.qForm.$el;
            // the focus-field is the dialog's default focus (m-dialog.focusFirst) and takes the cursor as formFocus says
            const target = this.focusField && this.focusField.length ? formFocus.target(el, this.focusField) : null;
            if (target) {
                target.classList.add("default-focus");
                const after = formFocus.again(this);
                if (formFocus.drawn(this) && target.focus) {
                    // as the page is drawn the cursor goes there without scrolling the page: a record screen's entry row far
                    // down would take the header (the status, the actions) off the screen, and the screen's keys act from the
                    // placed field (below) wherever it is; in a dialog, or after its own submit, it is scrolled to as usual
                    const inPage = !after && !(this.mScreen && this.mScreen.containerId) && !(el.closest && el.closest(".q-dialog"));
                    target.focus(inPage ? { preventScroll: true } : undefined);
                    formFocus.quiet(this, target);
                    // put there as the page was drawn: the screen's keys act in it while it is empty and untouched
                    // a form-single's field only: not a list's row or add row (an entry list's add row types its first letter)
                    if (inPage && !(el.closest && el.closest(".table, .tbody")) && keymap.isText(target)) formFocus.place(target);
                }
            } else if (this.refocusField && formFocus.again(this, undefined, true)) {
                const again = formFocus.target(el, this.refocusField) || formFocus.firstControl(el);
                if (again && again.focus) { again.focus(); formFocus.quiet(this, again); }
            }
            el.addEventListener("click", (event) => {
                const button = event.target.closest && event.target.closest('button[type="submit"], input[type="submit"], input[type="image"]');
                if (button) this.buttonClicked = button;
            });
            moqui.registerScreenForm(this);
        },
        beforeUnmount() {
            if (this.mWizard) this.mWizard.removeForm(this);
            moqui.unregisterScreenForm(this);
        }
    });

    // A form that goes to a screen: its fields become the query of the URL. With a target other than _self (a link's
    // target-window) the URL opens in that target, as an m-link's does: the screens' own address for a document, else the
    // shell's. A form with body parameters, which do not go in a URL, stays in the shell.
    component("m-form-link", {
        name: "mFormLink",
        props: { disable: Boolean, fieldsInitial: Object, action: { type: String, required: true }, focusField: String, noValidate: Boolean, bodyParameterNames: Array, target: String },
        data() { return { fields: Object.assign({}, this.fieldsInitial), fieldsOriginal: Object.assign({}, this.fieldsInitial), buttonClicked: null }; },
        provide() { return { mForm: this }; },
        template:
            '<q-form ref="qForm" @submit.prevent="submitForm" @reset.prevent="resetForm" autocapitalize="off" autocomplete="off">' +
                '<fieldset :disabled="disable" style="border:0;padding:0;margin:0;min-width:0"><slot :clearForm="clearForm" :fields="fields" :hasFieldsChanged="hasFieldsChanged" :fieldChanged="fieldChanged"></slot></fieldset></q-form>',
        computed: { hasFieldsChanged() { return moqui.fieldValuesDiff(this.fields, this.fieldsOriginal); } },
        methods: {
            submitForm() {
                if (this.disable) return;
                if (this.noValidate) this.submitGo();
                else this.$refs.qForm.validate().then((success) => { if (success) this.submitGo(); });
            },
            submitGo() {
                if (this.disable) return;
                const formEl = this.$refs.qForm.$el;
                // a pressed QBtn moves the focus to its inner helper, so the button comes from the click, as in m-form
                const button = submitButton(formEl, this.buttonClicked);
                let btnName = null;
                let btnValue = null;
                if (button) {
                    if (button.hasAttribute("name")) { btnName = button.getAttribute("name"); btnValue = button.value; }
                    disableButton(button);
                }
                const formData = Object.keys(this.fields).length ? new root.FormData() : new root.FormData(formEl);
                Object.keys(this.fields).forEach((key) => {
                    const value = this.fields[key];
                    if (!value || (moqui.isString(value) && value.startsWith("__"))) return;
                    appendFormValue(formData, key, value, true);
                });
                const extraList = [];
                const plainKeyList = [];
                const parms = [];
                let bodyParameters = null;
                Array.from(formData.entries()).forEach(([key, value]) => {
                    if (!moqui.isString(value) || value.trim().length === 0 || key === "moquiSessionToken" || key === "moquiFormName" || key.indexOf("[]") > 0) return;
                    if (key.indexOf("_op") > 0 || key.indexOf("_not") > 0 || key.indexOf("_ic") > 0) extraList.push({ name: key, value });
                    else {
                        plainKeyList.push(key);
                        if (this.bodyParameterNames && this.bodyParameterNames.indexOf(key) >= 0) {
                            bodyParameters = bodyParameters || {};
                            bodyParameters[key] = value;
                        } else parms.push(encodeURIComponent(key) + "=" + encodeURIComponent(value));
                    }
                });
                // the operator, not and ignore case values count only for a field that has a value
                extraList.forEach((extra) => {
                    const keyName = extra.name.substring(0, extra.name.indexOf("_"));
                    if (plainKeyList.indexOf(keyName) >= 0) parms.push(encodeURIComponent(extra.name) + "=" + encodeURIComponent(extra.value));
                });
                if (btnName && btnValue && btnValue.trim().length) parms.push(encodeURIComponent(btnName) + "=" + encodeURIComponent(btnValue));
                const parmStr = parms.join("&");
                const url = this.action.indexOf("?") > 0 ? this.action + "&" + parmStr : this.action + "?" + parmStr;
                if (qvt.opensWindow(this.target) && !bodyParameters) root.open(moqui.isExternalLink(url) ? url : qvt.windowHref(url, this.$root, root.location), this.target);
                else {
                    if (qvt.opensWindow(this.target)) console.info("m-form-link: " + this.action + " has body parameters, which do not go in a URL, so it opens in the shell and not in its target " + this.target);
                    this.$root.setUrl(url, bodyParameters);
                }
            },
            resetForm() { this.fields = Object.assign({}, this.fieldsInitial); },
            clearForm() { this.fields = {}; },
            fieldChanged(name) { return moqui.fieldChanged(this.fields, this.fieldsOriginal, name); }
        },
        mounted() {
            if (this.focusField && this.focusField.length > 0) {
                const target = this.$refs.qForm.$el.querySelector('[name="' + this.focusField + '"]');
                // without scrolling the page to it, as m-form's (a find form low on a screen leaves its top where it is)
                if (target) { target.classList.add("default-focus"); target.focus(target.closest(".q-dialog") ? undefined : { preventScroll: true }); }
            }
            this.$refs.qForm.$el.addEventListener("click", (event) => {
                const button = event.target.closest && event.target.closest('button[type="submit"], input[type="submit"], input[type="image"]');
                if (button) this.buttonClicked = button;
            });
            moqui.registerScreenForm(this);
        },
        beforeUnmount() { moqui.unregisterScreenForm(this); }
    });

    component("m-form-paginate", {
        name: "mFormPaginate",
        props: { paginate: Object, formList: Object },
        template:
            '<div v-if="paginate && paginate.count > 1" class="m-form-pager row items-center justify-end">' +
                '<span class="text-caption text-grey-7 q-mx-sm">{{paginate.pageRangeLow}}-{{paginate.pageRangeHigh}} / {{paginate.count}}</span>' +
                '<q-pagination v-if="paginate.pageMaxIndex > 0" :model-value="paginate.pageIndex + 1" @update:model-value="setIndex($event - 1)" :max="paginate.pageMaxIndex + 1" :max-pages="7"' +
                    ' direction-links boundary-links size="sm" flat active-design="unelevated" :color="$q.dark.isActive ? \'grey-4\' : \'grey-8\'" active-color="primary"></q-pagination>' +
            '</div>',
        methods: {
            setIndex(newIndex) {
                if (this.formList) this.formList.setPageIndex(newIndex);
                else this.$root.setParameters({ pageIndex: newIndex });
            }
        }
    });

    component("m-form-go-page", {
        name: "mFormGoPage",
        props: { idVal: { type: String, required: true }, maxIndex: Number, formList: Object },
        data() { return { pageIndex: "" }; },
        template:
            '<q-form v-if="!formList || (formList.paginate && formList.paginate.pageMaxIndex > 4)" ref="pageForm" @submit="goPage" class="m-form-go-page q-mx-xs">' +
                '<q-input dense outlined hide-bottom-space v-model="pageIndex" type="text" name="pageIndex" inputmode="numeric" placeholder="Page #" aria-label="Page number" style="width:8em;" input-class="text-center"' +
                    ' :rules="[val => /^\\d*$/.test(val) || \'digits only\', val => !val || +val >= 1 || \'minimum 1\', val => !val || +val <= (formList ? formList.paginate.pageMaxIndex : maxIndex) + 1 || \'higher than max\']">' +
                    // The input consumes clicks in its append slot. Submit through QForm so the arrow validates just as Enter does.
                    '<template v-slot:append><q-btn flat round dense size="sm" type="button" @click="$refs.pageForm.submit()" icon="arrow_forward" aria-label="Go to page"></q-btn></template>' +
                '</q-input>' +
            '</q-form>',
        methods: {
            goPage() {
                if (!this.pageIndex) return;
                const newIndex = +this.pageIndex - 1;
                if (this.formList) this.formList.setPageIndex(newIndex);
                else this.$root.setParameters({ pageIndex: newIndex });
                this.$nextTick(() => { this.pageIndex = ""; });
            }
        }
    });

    component("m-form-column-config", {
        name: "mFormColumnConfig",
        // column entries have id, label and children
        props: { id: String, action: String, columnsInitial: { type: Array, required: true }, formLocation: { type: String, required: true }, findParameters: Object },
        data() { return { columns: moqui.deepCopy(this.columnsInitial) }; },
        template:
            '<m-form ref="mForm" :id="id" :action="action"><p class="m-muted">{{t(\'Choose which fields appear and arrange them within each column.\')}}</p><div class="m-column-config-fields">' +
                '<q-list v-for="(column, columnIdx) in columns" :key="column.id" bordered dense class="q-mb-sm rounded-borders">' +
                    '<q-item-label header>{{column.label}}</q-item-label>' +
                    '<q-item v-for="(field, fieldIdx) in column.children" :key="field.id" :data-column-field="field.id">' +
                        '<q-item-section side v-if="columnIdx !== 0"><q-btn flat round dense size="sm" icon="close" data-action="hide" :aria-label="t(\'Hide field\')" @click="hideField(columnIdx, fieldIdx)"><q-tooltip>{{t(\'Hide\')}}</q-tooltip></q-btn></q-item-section>' +
                        '<q-item-section><q-item-label>{{field.label}}</q-item-label></q-item-section>' +
                        '<q-item-section v-if="columnIdx === 0" side>' +
                            '<q-btn-dropdown dense flat no-caps :label="t(\'Display\')" data-action="display" :aria-label="t(\'Display field\')" class="m-btn-tonal"><q-list dense>' +
                                '<q-item v-for="(toColumn, toColumnIdx) in columns.slice(1)" :key="toColumn.id" clickable v-close-popup @click="moveToCol(columnIdx, fieldIdx, toColumnIdx+1)">' +
                                    '<q-item-section>{{toColumn.label}}</q-item-section></q-item>' +
                                '<q-item clickable v-close-popup @click="moveToCol(columnIdx, fieldIdx, columns.length+1)"><q-item-section>{{t(\'New Column\')}}</q-item-section></q-item>' +
                            '</q-list></q-btn-dropdown>' +
                        '</q-item-section>' +
                        '<q-item-section v-else side><q-btn-group flat>' +
                            '<q-btn :disabled="columnIdx <= 1" dense flat size="sm" icon="west" data-action="previous-column" :aria-label="t(\'Move to previous column\')" @click="moveToCol(columnIdx, fieldIdx, columnIdx-1)"><q-tooltip>{{t(\'Move to previous column\')}}</q-tooltip></q-btn>' +
                            '<q-btn :disabled="fieldIdx === 0" dense flat size="sm" icon="expand_less" data-action="up" :aria-label="t(\'Move up within column\')" @click="moveInCol(columnIdx, fieldIdx, fieldIdx-1)"><q-tooltip>{{t(\'Move up within column\')}}</q-tooltip></q-btn>' +
                            '<q-btn :disabled="(fieldIdx + 1) === column.children.length" dense flat size="sm" icon="expand_more" data-action="down" :aria-label="t(\'Move down within column\')" @click="moveInCol(columnIdx, fieldIdx, fieldIdx+1)"><q-tooltip>{{t(\'Move down within column\')}}</q-tooltip></q-btn>' +
                            '<q-btn dense flat size="sm" icon="east" data-action="next-column" :aria-label="t(\'Move to next column\')" @click="moveToCol(columnIdx, fieldIdx, columnIdx+1)"><q-tooltip>{{t(\'Move to next column\')}}</q-tooltip></q-btn>' +
                        '</q-btn-group></q-item-section>' +
                    '</q-item>' +
                '</q-list>' +
                '</div><div class="m-dialog-actions q-mt-md">' +
                    '<q-btn dense unelevated no-caps color="primary" @click.prevent="saveColumns()" :label="t(\'Save Changes\')"></q-btn>' +
                    '<q-btn dense flat no-caps @click.prevent="resetColumns()" :label="t(\'Undo Changes\')"></q-btn>' +
                    '<q-btn dense flat no-caps @click.prevent="resetToDefault()" :label="t(\'Reset to Default\')"></q-btn>' +
                '</div>' +
            '</m-form>',
        methods: {
            t(text) { return moqui.t(text); },
            focusField(fieldId, action, fallbackAction) {
                this.$nextTick(() => {
                    const row = Array.from(this.$el.querySelectorAll("[data-column-field]"))
                        .find((element) => element.getAttribute("data-column-field") === String(fieldId));
                    if (!row) return;
                    const buttons = Array.from(row.querySelectorAll("button:not([disabled])"));
                    // by data-action, not the label, which may be localized
                    const target = buttons.find((button) => button.getAttribute("data-action") === action) ||
                        buttons.find((button) => button.getAttribute("data-action") === fallbackAction) || buttons[0];
                    if (target) target.focus();
                });
            },
            moveInCol(columnIdx, fieldIdx, newFieldIdx) {
                const children = this.columns[columnIdx].children;
                const field = children.splice(fieldIdx, 1)[0];
                children.splice(newFieldIdx, 0, field);
                const up = newFieldIdx < fieldIdx;
                this.focusField(field.id, up ? "up" : "down", up ? "down" : "up");
            },
            moveToCol(columnIdx, fieldIdx, newColumnIdx) {
                const newColumn = newColumnIdx >= this.columns.length ? this.addColumn() : this.columns[newColumnIdx];
                const field = this.columns[columnIdx].children.splice(fieldIdx, 1)[0];
                newColumn.children.push(field);
                const previous = newColumnIdx < columnIdx;
                this.focusField(field.id, columnIdx === 0 ? "hide" : previous ? "previous-column" : "next-column",
                    previous ? "next-column" : "previous-column");
            },
            addColumn() {
                const oldLength = this.columns.length;
                const lastCol = this.columns[oldLength - 1];
                this.columns.push({ id: lastCol.id.split("_")[0] + "_" + oldLength, label: lastCol.label.split(" ")[0] + " " + oldLength, children: [] });
                return this.columns[oldLength];
            },
            hideField(columnIdx, fieldIdx) {
                if (columnIdx === 0) return;
                const field = this.columns[columnIdx].children.splice(fieldIdx, 1)[0];
                this.columns[0].children.push(field);
                this.focusField(field.id, "display");
            },
            resetColumns() { this.columns = moqui.deepCopy(this.columnsInitial); },
            saveColumns() {
                this.generalFormFields();
                const fields = this.$refs.mForm.fields;
                fields.SaveColumns = "SaveColumns";
                fields.columnsTree = JSON.stringify(this.columns);
                this.$refs.mForm.submitGo();
            },
            resetToDefault() {
                this.generalFormFields();
                this.$refs.mForm.fields.ResetColumns = "ResetColumns";
                this.$refs.mForm.submitGo();
            },
            generalFormFields() {
                const fields = this.$refs.mForm.fields;
                fields.formLocation = this.formLocation;
                if (this.findParameters) Object.keys(this.findParameters).forEach((key) => { fields[key] = this.findParameters[key]; });
                if (root.innerWidth <= 600 || root.Quasar.Platform.is.mobile) fields._uiType = "mobile";
            }
        }
    });

    // A list drawn by the client from rows it fetches. rows is a list, or the URL of the rows: the answer is a list or a
    // map that holds the list under the name of the form with its page keys (listName + Count, PageIndex, PageSize,
    // PageMaxIndex, PageRangeLow, PageRangeHigh). Without a URL of its own the rows of the form are fetched from
    // <current screen>/actions/<name>. The slots are headerForm, header (search, sortBy, orderBy), nav, rowForm (fields,
    // rowIndex), row (fields, rowIndex, selected), subRow (row, subRow). A column header calls sortBy(field), the page
    // buttons set the page, and rows can be selected when selection is true: selectedRows() are the selected rows.
    component("m-form-list", {
        name: "mFormList",
        props: { name: { type: String, required: true }, id: String, rows: { type: [String, Array], required: true }, search: Object, listName: String,
            action: String, multi: Boolean, skipForm: Boolean, skipHeader: Boolean, headerForm: Boolean, headerDialog: Boolean,
            savedFinds: Boolean, selectColumns: Boolean, allButton: Boolean, csvButton: Boolean, textButton: Boolean, pdfButton: Boolean,
            selection: Boolean, selectionField: String, columns: [String, Number] },
        data() { return { rowList: [], paginate: null, searchObj: {}, selected: [], loading: false }; },
        // the directive here, so a page that registers only this component fits its columns too
        directives: { "m-columns": qvt.columnsDirective },
        template:
            '<div>' +
                '<template v-if="!multi && !skipForm">' +
                    '<m-form v-for="(fields, rowIndex) in rowList" :key="rowIndex" :name="idVal+\'_\'+rowIndex" :id="idVal+\'_\'+rowIndex" :action="action" :fields-initial="fields">' +
                        '<slot name="rowForm" :fields="fields" :row-index="rowIndex"></slot></m-form></template>' +
                '<m-form v-if="multi && !skipForm" :name="idVal" :id="idVal" :action="action" :fields-initial="multiFields">' +
                    '<input type="hidden" name="moquiFormName" :value="name"><input type="hidden" name="_isMulti" value="true">' +
                    '<template v-for="(fields, rowIndex) in rowList" :key="rowIndex"><slot name="rowForm" :fields="fields" :row-index="rowIndex"></slot></template></m-form>' +
                '<div class="q-my-sm q-table__container q-table__card q-table--horizontal-separator q-table--dense q-table--flat" :class="{\'q-table--dark\':$q.dark.isActive}">' +
                    '<div class="form-list-nav-row row items-center">' +
                        '<slot name="navStart"></slot>' +
                        '<q-space></q-space>' +
                        '<m-form-paginate :paginate="paginate" :form-list="this"></m-form-paginate>' +
                        '<m-form-go-page :id-val="idVal" :form-list="this"></m-form-go-page>' +
                        '<q-btn v-if="csvButton" dense flat no-caps icon="download" type="a" download :href="csvUrl" label="CSV"></q-btn>' +
                        '<slot name="nav"></slot>' +
                    '</div>' +
                    // a grid as the macros' lists (round 3): the .qvue's own cells take their roles after each draw (listKeys.cellRoles)
                    // the header find form before the grid: no row of a rowgroup
                    '<m-form-link v-if="!skipHeader && headerForm && !headerDialog" :name="idVal+\'_header\'" :id="idVal+\'_header\'" :action="$root.currentLinkPath" :fields-initial="searchObj" v-slot:default="formProps">' +
                        '<slot name="headerForm" :search="formProps.fields"></slot>' +
                    '</m-form-link>' +
                    // with selection the checked rows are aria-selected and the keys' row aria-current (listKeys.mark)
                    // v-m-columns: the columns that fit the list's width (moqui.listColumns), by the defaults (a .qvue's cells declare none)
                    '<div role="grid" class="table q-table" :aria-multiselectable="selection ? \'true\' : null" :id="idVal+\'_table\'" :data-count="paginate && paginate.count" :data-page-index="paginate && paginate.pageIndex" :data-page-size="paginate && paginate.pageSize" v-m-columns>' +
                        '<div v-if="!skipHeader" role="rowgroup" class="thead">' +
                            '<div role="row" class="tr">' +
                                '<div v-if="selection" role="columnheader" class="th m-sel"><q-checkbox dense size="sm" :model-value="allSelected" @update:model-value="selectAll"></q-checkbox></div>' +
                                '<slot name="header" :search="searchObj" :sort-by="sortBy" :order-by="orderBy"></slot>' +
                            '</div>' +
                        '</div>' +
                        '<div role="rowgroup" class="tbody">' +
                            '<template v-for="(fields, rowIndex) in rowList" :key="rowIndex">' +
                                '<div role="row" class="tr" :class="{selected:selected[rowIndex]}" :tabindex="rowIndex === 0 ? 0 : -1"' +
                                        ' :aria-selected="(selection ? !!selected[rowIndex] : rowIndex === 0) ? \'true\' : \'false\'" :aria-current="selection && rowIndex === 0 ? \'true\' : null">' +
                                    '<div v-if="selection" role="gridcell" class="td m-sel"><q-checkbox dense size="sm" :model-value="!!selected[rowIndex]" @update:model-value="selected[rowIndex] = $event"></q-checkbox></div>' +
                                    '<slot name="row" :fields="fields" :row-index="rowIndex" :selected="!!selected[rowIndex]"></slot>' +
                                '</div>' +
                                '<template v-if="fields.aggregateSubList && fields.aggregateSubList.length">' +
                                    '<div v-for="(subRow, subIndex) in fields.aggregateSubList" :key="rowIndex+\'_\'+subIndex" role="row" class="tr form-list-sub-row"><slot name="subRow" :row="fields" :sub-row="subRow" :sub-index="subIndex"></slot></div>' +
                                '</template>' +
                            '</template>' +
                            '<div v-if="!rowList.length && !loading" role="row" class="tr"><div role="gridcell" class="td">No results found</div></div>' +
                        '</div>' +
                    '</div>' +
                    // the page buttons again under a list of more than one page: after the table, not a row squeezed into its first column
                    '<div v-if="paginate && paginate.pageMaxIndex > 0" class="form-list-nav-row row items-center">' +
                        '<q-space></q-space>' +
                        '<m-form-go-page :id-val="idVal" :form-list="this"></m-form-go-page>' +
                        '<m-form-paginate :paginate="paginate" :form-list="this"></m-form-paginate>' +
                    '</div>' +
                '</div>' +
            '</div>',
        computed: {
            idVal() { return this.id && this.id.length > 0 ? this.id : this.name; },
            allSelected() { return this.rowList.length > 0 && this.rowList.every((row, i) => this.selected[i]); },
            // the rows of a form that posts them all, with the number of the row after the name of each field
            multiFields() {
                const out = {};
                this.rowList.forEach((row, i) => Object.keys(row).forEach((key) => { out[key + "_" + i] = row[key]; }));
                return out;
            },
            csvUrl() {
                return this.$root.currentPath + "?" + moqui.objToSearch(Object.assign({}, this.searchObj, { renderMode: "csv", pageNoLimit: "true", lastStandalone: "true", saveFilename: this.name + ".csv" }));
            }
        },
        methods: {
            // the answer of a rows request: a list, or a map with the list and the page keys
            takeRows(data) {
                const listName = this.listName || this.name;
                let list = data;
                let paginate = null;
                if (moqui.isPlainObject(data)) {
                    list = data[listName] || data.list || data.rows || [];
                    if (data[listName + "Count"] !== undefined) {
                        paginate = {
                            count: Number(data[listName + "Count"]), pageIndex: Number(data[listName + "PageIndex"]), pageSize: Number(data[listName + "PageSize"]),
                            pageMaxIndex: Number(data[listName + "PageMaxIndex"]), pageRangeLow: Number(data[listName + "PageRangeLow"]), pageRangeHigh: Number(data[listName + "PageRangeHigh"])
                        };
                    }
                }
                this.rowList = Array.isArray(list) ? list : [];
                this.selected = this.rowList.map(() => false);
                this.paginate = paginate;
            },
            fetchRows() {
                if (Array.isArray(this.rows)) { this.takeRows(this.rows); return; }
                let url = this.rows;
                if (url.indexOf("/") === -1) url = this.$root.currentPath + "/actions/" + url;
                this.loading = true;
                moqui.request(url, { params: this.searchObj, load: moqui.loadFor(this) }).then((result) => {
                    this.loading = false;
                    const json = result.json;
                    this.takeRows(json);
                    const count = Number(result.headers.get("X-Total-Count"));
                    if (!this.paginate && count && !Number.isNaN(count)) {
                        const header = (name) => Number(result.headers.get(name));
                        this.paginate = { count, pageIndex: header("X-Page-Index"), pageSize: header("X-Page-Size"), pageMaxIndex: header("X-Page-Max-Index"),
                            pageRangeLow: header("X-Page-Range-Low"), pageRangeHigh: header("X-Page-Range-High") };
                    }
                }, (err) => { this.loading = false; moqui.handleAjaxError(err); });
            },
            setPageIndex(newIndex) {
                this.searchObj = Object.assign({}, this.searchObj, { pageIndex: newIndex });
                this.fetchRows();
            },
            // order by a field: the first call is ascending, the same field again descending
            sortBy(field) {
                const current = this.searchObj.orderByField || "";
                const next = current === field ? "-" + field : field;
                this.searchObj = Object.assign({}, this.searchObj, { orderByField: next, pageIndex: 0 });
                this.fetchRows();
            },
            orderBy(field) {
                const current = this.searchObj.orderByField || "";
                return current === field ? "asc" : current === "-" + field ? "desc" : "";
            },
            selectAll(state) { this.selected = this.rowList.map(() => state); },
            selectedRows() { return this.rowList.filter((row, i) => this.selected[i]); }
        },
        watch: {
            rows(newRows) { if (Array.isArray(newRows)) this.takeRows(newRows); else this.fetchRows(); },
            search() { this.searchObj = Object.assign({}, this.search); this.fetchRows(); }
        },
        mounted() {
            this.searchObj = Object.assign({}, this.search || this.$root.currentParameters);
            this.fetchRows();
            moqui.registerScreenForm(this);
            listKeys.cellRoles(this.$el);
            listKeys.settle(this.$el);
        },
        // one row the one Tab lands on, whatever rows a sort, a page or a fetch left (moqui.listKeys); the slots' cells as cells
        updated() { listKeys.cellRoles(this.$el); listKeys.settle(this.$el); },
        beforeUnmount() { moqui.unregisterScreenForm(this); }
    });

    /* ========== form field widget components ========== */

    // What every widget takes from the form around it: the highlight of a changed field.
    const fieldMixin = {
        inject: { mForm: { default: null } },
        props: { bgColor: String },
        computed: {
            bg() {
                if (this.bgColor) return this.bgColor;
                const form = this.mForm;
                if (!form || !this.name || !form.fieldChanged(this.name)) return "";
                return "m-field-changed";
            },
            // the server's validation error for this field, put on the Quasar field; none leaves the rules in charge
            errorAttrs() {
                const form = this.mForm;
                const message = form && this.name && form.fieldErrors ? form.fieldErrors[this.name] : null;
                return message ? { error: true, errorMessage: message } : {};
            }
        }
    };

    // A value held here that follows the value given by the parent: the same widget works inside a form (v-model) and alone.
    const localValueMixin = {
        data() { return { local: this.modelValue }; },
        watch: { modelValue(value) { this.local = value; } },
        methods: { onInput(value) { this.local = value; this.$emit("update:modelValue", value); } }
    };

    // The values of other fields a widget depends on: the fields object of its form, else the page by element id.
    const dependsValues = (vm, dependsOn, parameters) => {
        const reqData = Object.assign({}, parameters);
        let hasAllParms = true;
        Object.keys(dependsOn || {}).forEach((doParm) => {
            let value;
            if (vm.fields) value = vm.fields[dependsOn[doParm]];
            else {
                const el = root.document.getElementById(dependsOn[doParm]);
                value = el && (el.value || (el.querySelector("select") || {}).value);
            }
            if (!value) hasAllParms = false;
            else reqData[doParm] = value;
        });
        return { reqData, hasAllParms };
    };

    component("m-field", {
        name: "mField",
        inheritAttrs: false,
        // compactText: it only shows a value (an anchor link in a form-single field box the macros mark m-field-ro), so under compact
        // density it is label and value text, as m-display's
        props: { label: String, bgColor: String, disable: Boolean, borderless: Boolean, compactText: Boolean },
        computed: { textForm() { return this.compactText && moqui.densityState.compact; } },
        template: '<dl v-if="textForm" class="m-field-text"><dt class="m-field-text-label" :title="label">{{label}}</dt><dd class="m-field-text-value"><slot></slot></dd></dl>' +
            '<q-field v-else dense :outlined="!borderless" :borderless="borderless" stack-label hide-bottom-space :label="label" :bg-color="bgColor" :disable="disable" v-bind="$attrs" :model-value="1"><template v-slot:control><slot></slot></template></q-field>'
    });

    component("m-date-time", {
        name: "mDateTime",
        mixins: [fieldMixin, localValueMixin],
        props: { id: String, name: { type: String, required: true }, modelValue: String, type: { type: String, default: "date-time" }, label: String,
            size: String, format: String, tooltip: String, form: String, required: Boolean, rules: Array, disable: Boolean, autoYear: String,
            minuteStep: { type: Number, default: 5 } },
        emits: ["update:modelValue"],
        template:
            '<q-input dense outlined stack-label hide-bottom-space no-error-icon :label="label" :model-value="local" @update:model-value="onInput" :rules="allRules"' +
                    ' :mask="inputMask" fill-mask :for="id" :name="name" :form="form" :disable="disable" :size="sizeVal"' +
                    ' style="max-width:max-content;" :bg-color="bg" v-bind="errorAttrs">' +
                '<template v-slot:prepend v-if="hasDate">' +
                    '<q-btn flat round dense size="sm" icon="event" :disable="disable" :aria-label="pickerLabel(\'Choose date for {field}\')" @keydown.enter.stop @click.stop>' +
                        '<q-popup-proxy ref="qDateProxy" cover transition-show="scale" transition-hide="scale">' +
                            '<q-date :model-value="local" @update:model-value="onDate" :mask="formatVal" today-btn></q-date>' +
                        '</q-popup-proxy>' +
                    '</q-btn>' +
                '</template>' +
                '<template v-slot:append v-if="hasTime">' +
                    '<q-btn flat round dense size="sm" icon="access_time" :disable="disable" :aria-label="pickerLabel(\'Choose time for {field}\')" @keydown.enter.stop @click.stop>' +
                        '<q-popup-proxy ref="qTimeProxy" cover transition-show="scale" transition-hide="scale">' +
                            '<q-time :model-value="local" @update:model-value="onTime" :mask="formatVal" format24h now-btn></q-time>' +
                        '</q-popup-proxy>' +
                    '</q-btn>' +
                '</template>' +
                '<template v-slot:after><slot name="after"></slot></template>' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
            '</q-input>',
        computed: {
            hasDate() { return this.type === "date" || this.type === "date-time" || this.type === "timestamp" || !this.type; },
            hasTime() { return this.type === "time" || this.type === "date-time" || this.type === "timestamp" || !this.type; },
            formatVal() {
                if (this.format && this.format.length) return this.format;
                return this.type === "time" ? "HH:mm" : (this.type === "date" ? "YYYY-MM-DD" : "YYYY-MM-DD HH:mm");
            },
            inputMask() { return this.formatVal.replace(/\w/g, "#"); },
            sizeVal() { if (this.size && this.size.length) return this.size; return this.type === "time" ? "9" : (this.type === "date" ? "10" : "16"); },
            allRules() {
                const rules = this.rules ? this.rules.slice() : [];
                if (this.required) rules.unshift((val) => !!val || "Required");
                return rules;
            }
        },
        mounted() {
            const input = this.$el && this.$el.querySelector && this.$el.querySelector("input");
            if (input) input.addEventListener("keydown", (event) => this.onKey(event));
        },
        methods: {
            pickerLabel(text) {
                const translated = moqui.l10n ? moqui.l10n.localize(text) : text;
                return translated.replace("{field}", () => this.label || this.name);
            },
            // The date keys of the input (Quasar's q-input has none; its q-date and q-time popups keep their own): t today or
            // now, y, m, d and w a year, month, day and week later, h, i and s an hour, minute-step minutes and a second later,
            // Shift with any of them earlier, ArrowUp and ArrowDown a day later and earlier. A key needs the field it changes
            // in the format, and a value, but t.
            onKey(event) {
                if (this.disable || event.altKey || event.metaKey || (event.ctrlKey && event.key.length === 1)) return;
                const next = qvt.dateKey(this.formatVal, this.local, event.key, event.shiftKey, this.minuteStep, new Date(), root.Quasar.date);
                if (next === null) return;
                event.preventDefault();
                event.stopPropagation();
                this.onInput(next);
            },
            onDate(value) { this.onInput(value); if (this.$refs.qDateProxy) this.$refs.qDateProxy.hide(); },
            onTime(value) { this.onInput(value); if (this.$refs.qTimeProxy) this.$refs.qTimeProxy.hide(); }
        }
    });

    // The value of a date field (a Quasar date format: YYYY-MM-DD HH:mm) after a date key, or null when the key changes
    // nothing; `dates` is Quasar.date. The keys are those of m-date-time's onKey.
    qvt.dateKey = (format, value, key, shift, step, now, dates) => {
        const lower = key.length === 1 ? key.toLowerCase() : key;
        const fields = { year: /Y/, month: /M/, day: /D/, hour: /[Hh]/, minute: /m/, second: /s/ };
        const has = (field) => fields[field].test(format.replace(/\[[^\]]*\]/g, ""));
        if (lower === "t") return has("year") || has("hour") ? dates.formatDate(now, format) : null;
        const arrow = key === "ArrowUp" || key === "ArrowDown";
        if (arrow && shift) return null;
        const change = { y: ["year", "years", 1], m: ["month", "months", 1], d: ["day", "days", 1], w: ["day", "days", 7],
            ArrowUp: ["day", "days", 1], ArrowDown: ["day", "days", -1], h: ["hour", "hours", 1], i: ["minute", "minutes", Number(step) || 1],
            s: ["second", "seconds", 1] }[lower];
        if (!change || !has(change[0]) || !value || /_/.test(value)) return null;
        const date = dates.extractDate(value, format);
        if (!date || isNaN(date.getTime()) || dates.formatDate(date, format) !== value) return null;
        return dates.formatDate(dates.addToDate(date, { [change[1]]: (shift ? -1 : 1) * change[2] }), format);
    };

    // The offsets and periods of a date-period. The offset labels here are for no period yet; once a period is chosen each offset
    // reads as the range it gives (offsetOptions, moqui.periodLabel).
    moqui.dateOffsets = ["0", "-1", "1", "-2", "2", "-3", "-4", "-6", "-12"].map((value) => ({ value, label: value }));
    moqui.datePeriods = [{ value: "day", label: "Day" }, { value: "7d", label: "7 Days" }, { value: "30d", label: "30 Days" }, { value: "week", label: "Week" },
        { value: "weeks", label: "Weeks" }, { value: "month", label: "Month" }, { value: "months", label: "Months" }, { value: "quarter", label: "Quarter" },
        { value: "year", label: "Year" }, { value: "7r", label: "±7 Days" }, { value: "30r", label: "±30 Days" }];
    // An offset with no period: This, Last, Next, 2 Back, 2 Ahead.
    moqui.offsetLabel = (offset) => {
        const count = Number.parseInt(String(offset ?? "0"), 10) || 0;
        if (count >= -1 && count <= 1) return locText(["Last", "This", "Next"][count + 1]);
        return locText(count < 0 ? "{0} Back" : "{0} Ahead").split("{0}").join(String(Math.abs(count)));
    };
    // The name of a period choice, the range of the server's getPeriodRange in words: "Last 90 Days" for 30d at -3, "This Month",
    // "2 Quarters Ago". The same rules as ec.user.getPeriodLabel (crates/moqui-core/src/script/host/user.rs).
    moqui.periodLabel = (period, poffset) => {
        const T = (text, count) => locText(text).split("{0}").join(String(count));
        period = String(period ?? "").trim().toLowerCase() || "day";
        const offset = Number.parseInt(String(poffset ?? "0").trim() || "0", 10) || 0;
        const days = /^(\d+)([dr])$/.exec(period);
        if (days) {
            const count = Number(days[1]);
            if (days[2] === "r") return T("±{0} Days", Math.max(Math.abs(offset), 1) * count);
            return offset < 0 ? T("Last {0} Days", -offset * count) : T("Next {0} Days", (offset + 1) * count);
        }
        const units = { day: "Day", week: "Week", weeks: "Week", month: "Month", months: "Month", quarter: "Quarter", year: "Year" };
        const unit = units[period] || "Day";
        if (period === "weeks" || period === "months") {
            if (offset >= -1 && offset <= 1) return T("This " + unit);
            return offset < 0 ? T("Last {0} " + unit + "s", -offset) : T("Next {0} " + unit + "s", offset);
        }
        if (unit === "Day" && offset >= -1 && offset <= 1) return T(["Yesterday", "Today", "Tomorrow"][offset + 1]);
        if (offset >= -1 && offset <= 1) return T(["Last ", "This ", "Next "][offset + 1] + unit);
        return offset < 0 ? T("{0} " + unit + "s Ago", -offset) : T("In {0} " + unit + "s", offset);
    };
    // The dates a period choice covers, [first, last] as yyyy-MM-dd with the last inclusive, from `pdate` (yyyy-MM-dd) or today in the
    // user's zone; null for a date that does not read. crates/moqui-entity/src/period.rs in JavaScript (the week starts on Sunday).
    moqui.periodRange = (period, poffset, pdate) => {
        const today = moqui.l10n && moqui.l10n.dayKey ? moqui.l10n.dayKey(Date.now()) : new Date().toISOString().slice(0, 10);
        const basisText = /^\d{4}-\d\d-\d\d$/.test(String(pdate || "")) ? String(pdate) : today;
        const [y, m, d] = basisText.split("-").map(Number);
        const basis = Date.UTC(y, m - 1, d);
        if (!Number.isFinite(basis)) return null;
        const DAY = 86400000;
        const addDays = (at, days) => at + days * DAY;
        const addMonths = (at, months) => { const date = new Date(at); return Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + months, date.getUTCDate()); };
        const monthStart = (at) => { const date = new Date(at); return Date.UTC(date.getUTCFullYear(), date.getUTCMonth(), 1); };
        const weekStart = (at) => addDays(at, -new Date(at).getUTCDay());
        period = String(period ?? "").trim().toLowerCase() || "day";
        const offset = Number.parseInt(String(poffset ?? "0").trim() || "0", 10) || 0;
        let range;
        const days = /^(\d+)([dr])$/.exec(period);
        if (days && days[2] === "d") {
            const count = Number(days[1]);
            range = offset < 0 ? [addDays(basis, offset * count + 1), addDays(basis, 1)] : [basis, addDays(basis, (offset + 1) * count)];
        } else if (days) {
            const around = Math.max(Math.abs(offset), 1) * Number(days[1]);
            range = [addDays(basis, -around), addDays(basis, around + 1)];
        } else if (period === "week") {
            const from = addDays(weekStart(basis), offset * 7);
            range = [from, addDays(from, 7)];
        } else if (period === "weeks") {
            const week = weekStart(basis);
            range = offset < 0 ? [addDays(week, (offset + 1) * 7), addDays(week, 7)] : [week, addDays(week, (offset === 0 ? 1 : offset) * 7)];
        } else if (period === "month") {
            const from = addMonths(monthStart(basis), offset);
            range = [from, addMonths(from, 1)];
        } else if (period === "months") {
            const month = monthStart(basis);
            range = offset < 0 ? [addMonths(month, offset + 1), addMonths(month, 1)] : [month, addMonths(month, offset === 0 ? 1 : offset)];
        } else if (period === "quarter") {
            const date = new Date(basis);
            const from = addMonths(Date.UTC(date.getUTCFullYear(), Math.floor(date.getUTCMonth() / 3) * 3, 1), offset * 3);
            range = [from, addMonths(from, 3)];
        } else if (period === "year") {
            const from = Date.UTC(new Date(basis).getUTCFullYear() + offset, 0, 1);
            range = [from, Date.UTC(new Date(from).getUTCFullYear() + 1, 0, 1)];
        } else {
            const from = addDays(basis, offset);
            range = [from, addDays(from, 1)];
        }
        const text = (at) => new Date(at).toISOString().slice(0, 10);
        return [text(range[0]), text(Math.max(range[0], range[1] - DAY))];
    };

    component("m-date-period", {
        name: "mDatePeriod",
        props: { fields: { type: Object, required: true }, name: { type: String, required: true }, id: String, allowEmpty: Boolean,
            fromThruType: { type: String, default: "date" }, form: String, tooltip: String, label: String },
        data() { return { fromThruMode: false, fieldsOriginal: Object.assign({}, this.fields) }; },
        template:
            '<div v-if="fromThruMode" class="row">' +
                '<m-date-time :name="name+\'_from\'" :id="id+\'_from\'" :label="label+\' From\'" :form="form" :type="fromThruType" v-model="fields[name+\'_from\']"></m-date-time>' +
                '<q-icon class="q-my-auto" name="remove"></q-icon>' +
                '<m-date-time :name="name+\'_thru\'" :id="id+\'_thru\'" :label="label+\' Thru\'" :form="form" :type="fromThruType" v-model="fields[name+\'_thru\']">' +
                    '<template v-slot:after>' +
                        '<q-btn flat round dense size="sm" icon="calendar_view_day" :aria-label="controlLabels.periodMode" @click="toggleMode"><q-tooltip>{{controlLabels.periodMode}}</q-tooltip></q-btn>' +
                        '<q-btn flat round dense size="sm" icon="clear" :aria-label="controlLabels.clear" @click="clearAll"><q-tooltip>{{controlLabels.clear}}</q-tooltip></q-btn>' +
                    '</template>' +
                '</m-date-time>' +
            '</div>' +
            // Period mode is one labeled field: the base date, with the period and offset selects in a menu behind the button in its
            // append slot (as the find options of m-text-find), which reads the choice ("Last Month") once one is made.
            '<div v-else class="row"><q-input dense outlined stack-label hide-bottom-space :label="label" v-model="fields[name+\'_pdate\']"' +
                    ' mask="####-##-##" fill-mask :for="id" :name="name+\'_pdate\'" :form="form" style="max-width:max-content;"' +
                    ' :bg-color="changed(name+\'_pdate\')">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
                '<template v-slot:prepend>' +
                    '<q-icon name="event" size="xs" class="cursor-pointer">' +
                        '<q-popup-proxy ref="qDateProxy" cover transition-show="scale" transition-hide="scale">' +
                            '<q-date v-model="fields[name+\'_pdate\']" mask="YYYY-MM-DD" today-btn @update:model-value="hideDate"></q-date>' +
                        '</q-popup-proxy>' +
                    '</q-icon>' +
                '</template>' +
                '<template v-slot:append>' +
                    '<q-btn flat dense no-caps size="sm" icon="event_repeat" :aria-label="controlLabels.choosePeriod" :round="!periodText" :label="periodText || undefined" :color="periodText ? \'primary\' : \'grey-6\'">' +
                        '<q-tooltip>{{periodDates || controlLabels.choosePeriod}}</q-tooltip>' +
                        '<q-menu class="m-date-period-options q-pa-sm"><div class="column q-gutter-y-xs">' +
                            '<q-select dense outlined options-dense emit-value map-options hide-bottom-space v-model="fields[name+\'_period\']"' +
                                ' :name="name+\'_period\'" :bg-color="changed(name+\'_period\')" stack-label :label="controlLabels.period" :options="periodOptions" :clearable="allowEmpty" :form="form" behavior="menu"></q-select>' +
                            '<q-select dense outlined options-dense emit-value map-options hide-bottom-space v-model="fields[name+\'_poffset\']"' +
                                ' :name="name+\'_poffset\'" :bg-color="changed(name+\'_poffset\')" stack-label :label="controlLabels.offset" :options="offsetOptions" :clearable="allowEmpty" :form="form" behavior="menu"></q-select>' +
                        '</div></q-menu>' +
                    '</q-btn>' +
                '</template>' +
                '<template v-slot:after>' +
                    '<q-btn flat round dense size="sm" icon="date_range" :aria-label="controlLabels.rangeMode" @click="toggleMode"><q-tooltip>{{controlLabels.rangeMode}}</q-tooltip></q-btn>' +
                    '<q-btn flat round dense size="sm" icon="clear" :aria-label="controlLabels.clear" @click="clearAll"><q-tooltip>{{controlLabels.clear}}</q-tooltip></q-btn>' +
                '</template>' +
            '</q-input></div>',
        computed: {
            controlLabels() {
                const label = (text) => fieldControlLabel(text, this.label, this.name);
                return { periodMode: label("Use a period for {field}"), rangeMode: label("Use a date range for {field}"),
                    choosePeriod: label("Choose a period for {field}"), clear: label("Clear {field} filter"),
                    period: locText("Period"), offset: locText("Offset") };
            },
            chosenPeriod() { const period = this.fields[this.name + "_period"]; return period === undefined || period === null ? "" : String(period); },
            chosenOffset() { const offset = this.fields[this.name + "_poffset"]; return offset === undefined || offset === null ? "" : String(offset); },
            periodOptions() { return moqui.datePeriods.map((option) => ({ value: option.value, label: locText(option.label) })); },
            // each offset as the range it gives with the chosen period ("Last 90 Days" for -3 with 30 Days), else This, Last, 2 Back
            offsetOptions() {
                return moqui.dateOffsets.map((option) => ({ value: option.value,
                    label: this.chosenPeriod ? moqui.periodLabel(this.chosenPeriod, option.value) : moqui.offsetLabel(option.value) }));
            },
            // the choice as the range it names, "Last 90 Days"; empty until a period or an offset is chosen
            periodText() {
                if (this.chosenPeriod) return moqui.periodLabel(this.chosenPeriod, this.chosenOffset || "0");
                return this.chosenOffset ? moqui.offsetLabel(this.chosenOffset) : "";
            },
            // the dates of the chosen period, "2026-09-08 to 2026-12-06", for the button's tooltip
            periodDates() {
                if (!this.chosenPeriod) return "";
                const range = moqui.periodRange(this.chosenPeriod, this.chosenOffset || "0", this.fields[this.name + "_pdate"]);
                return range ? this.periodText + ": " + range[0] + " " + locText("to##period") + " " + range[1] : "";
            }
        },
        methods: {
            // one mode at a time: the server reads a period before from and thru, so the mode left is cleared
            toggleMode() {
                this.fromThruMode = !this.fromThruMode;
                const cleared = this.fromThruMode ? ["_period", "_poffset", "_pdate"] : ["_from", "_thru"];
                cleared.forEach((suffix) => { this.fields[this.name + suffix] = null; });
            },
            hideDate() { if (this.$refs.qDateProxy) this.$refs.qDateProxy.hide(); },
            clearAll() { ["_pdate", "_poffset", "_period", "_from", "_thru"].forEach((suffix) => { this.fields[this.name + suffix] = null; }); },
            changed(name) { return moqui.equalsOrPlaceholder(this.fields[name], this.fieldsOriginal[name]) ? "" : (this.$q.dark.isActive ? "blue-10" : "blue-1"); }
        },
        mounted() {
            const fromDate = this.fields[this.name + "_from"];
            const thruDate = this.fields[this.name + "_thru"];
            if ((fromDate && fromDate.length) || (thruDate && thruDate.length)) this.fromThruMode = true;
        }
    });

    // A time range of two date math texts (now-7d, now/d, a date): one labeled field named by the range ("Last 7 days", or the two
    // texts), whose menu has the quick ranges (moqui.timeRanges, as the dashboard's time picker) and the From and Through texts to
    // type, each with a calendar. It posts fields[fromName] and fields[thruName]; the server resolves them (search/time.rs).
    component("m-time-range", {
        name: "mTimeRange",
        props: { fields: { type: Object, required: true }, name: String, id: String, fromName: { type: String, default: "from" },
            thruName: { type: String, default: "thru" }, form: String, tooltip: String, label: String },
        data() { return { open: false, drafts: { from: "", thru: "" } }; },
        template:
            '<div class="m-time-range row no-wrap items-center">' +
                '<input type="hidden" :name="fromName" :value="fields[fromName] || \'\'" :form="form">' +
                '<input type="hidden" :name="thruName" :value="fields[thruName] || \'\'" :form="form">' +
                '<q-field dense outlined stack-label :label="label" :for="id" class="cursor-pointer" style="min-width:14em" tabindex="0"' +
                        ' role="button" aria-haspopup="dialog" :aria-expanded="open ? \'true\' : \'false\'" :aria-label="labels.choose + (rangeText ? \': \' + rangeText : \'\')"' +
                        ' @keydown.enter.prevent="open = true" @keydown.space.prevent="open = true">' +
                    '<template v-slot:prepend><q-icon name="schedule" size="xs"></q-icon></template>' +
                    '<template v-slot:control><div :id="id" class="self-center no-outline">{{rangeText}}</div></template>' +
                    '<template v-slot:append><q-icon name="arrow_drop_down"></q-icon></template>' +
                    '<q-tooltip v-if="tooltip || rangeDetail">{{tooltip || rangeDetail}}</q-tooltip>' +
                    '<q-menu v-model="open" class="m-time-range-menu" @before-show="reset">' +
                        '<div class="row no-wrap q-pa-sm q-gutter-md">' +
                            '<div class="column q-gutter-y-sm" style="min-width:15em">' +
                                '<div class="text-caption text-weight-medium">{{labels.custom}}</div>' +
                                '<template v-for="part in parts" :key="part.key">' +
                                    '<q-input dense outlined stack-label :label="part.label" v-model="drafts[part.key]" :class="\'m-time-range-\' + part.key"' +
                                            ' @keydown.enter.prevent="apply">' +
                                        '<template v-slot:append>' +
                                            '<q-btn flat round dense size="sm" icon="event" :aria-label="part.pick" @click.stop>' +
                                                '<q-popup-proxy cover transition-show="scale" transition-hide="scale">' +
                                                    '<q-date :model-value="dayOf(drafts[part.key])" mask="YYYY-MM-DD" today-btn' +
                                                        ' @update:model-value="(day) => { drafts[part.key] = day; }" v-close-popup></q-date>' +
                                                '</q-popup-proxy>' +
                                            '</q-btn>' +
                                        '</template>' +
                                    '</q-input>' +
                                '</template>' +
                                '<div class="text-caption text-grey-7">{{labels.hint}}</div>' +
                                '<q-btn dense unelevated no-caps color="primary" class="m-time-range-apply" :label="labels.apply" @click="apply"></q-btn>' +
                            '</div>' +
                            '<div class="column">' +
                                '<div class="text-caption text-weight-medium">{{labels.quick}}</div>' +
                                '<q-list dense class="m-time-range-quick" style="columns:2">' +
                                    '<q-item v-for="range in quickRanges" :key="range.from + \'|\' + range.thru" clickable v-close-popup' +
                                            ' :active="range.from === fields[fromName] && range.thru === (fields[thruName] || \'now\')" @click="choose(range)">' +
                                        '<q-item-section>{{range.text}}</q-item-section>' +
                                    '</q-item>' +
                                '</q-list>' +
                            '</div>' +
                        '</div>' +
                    '</q-menu>' +
                '</q-field>' +
            '</div>',
        computed: {
            labels() {
                return { choose: fieldControlLabel("Choose a time range for {field}", this.label, this.name), custom: locText("From and through"),
                    quick: locText("Quick ranges"), apply: locText("Apply time range"), hint: locText("A time such as now-7d, now/d or 2026-11-01") };
            },
            parts() {
                return [{ key: "from", label: locText("From"), pick: fieldControlLabel("Choose a from date for {field}", this.label, this.name) },
                    { key: "thru", label: locText("Through"), pick: fieldControlLabel("Choose a through date for {field}", this.label, this.name) }];
            },
            quickRanges() { return moqui.timeRanges.map((range) => Object.assign({ text: moqui.timeRangeName(range) }, range)); },
            // "Last 7 days", or the two texts
            rangeText() {
                const from = this.fields[this.fromName], thru = this.fields[this.thruName];
                if (!from && !thru) return "";
                return moqui.timeRangeName({ from, thru }) || (from || "") + " – " + (thru || "now");
            },
            rangeDetail() {
                const from = this.fields[this.fromName], thru = this.fields[this.thruName];
                return from && moqui.timeRangeName({ from, thru }) ? from + " – " + (thru || "now") : "";
            }
        },
        methods: {
            reset() { this.drafts.from = this.fields[this.fromName] || ""; this.drafts.thru = this.fields[this.thruName] || ""; },
            dayOf(text) { return /^\d{4}-\d\d-\d\d/.test(String(text || "")) ? String(text).slice(0, 10) : null; },
            choose(range) { this.fields[this.fromName] = range.from; this.fields[this.thruName] = range.thru; },
            apply() {
                // a text left empty keeps what the field had
                this.fields[this.fromName] = String(this.drafts.from || "").trim() || this.fields[this.fromName] || "now-7d";
                this.fields[this.thruName] = String(this.drafts.thru || "").trim() || this.fields[this.thruName] || "now";
                this.open = false;
            }
        }
    });

    // The display of a value: the text, or with label-wrapper a read-only field with the label. With value-url the text is fetched
    // from a transition when the fields it depends on change.
    component("m-display", {
        name: "mDisplay",
        props: { modelValue: [String, Number], display: String, valueUrl: String, valueParameters: Object, dependsOn: Object, dependsOptional: Boolean, valueLoadInit: Boolean,
            fields: Object, tooltip: String, label: String, labelWrapper: Boolean, compactText: Boolean, name: String, id: String },
        emits: ["update:modelValue"],
        data() { return { curDisplay: this.display, loading: false }; },
        // Under compact density (moqui.densityState) a label-wrapper display with compact-text (the macros give it to a display in a
        // form-single field box that only shows values, m-field-ro) is label and value text, not a read-only field box: a
        // description list of its one term and value (the label muted, an m-id value in the mono font, a number right aligned).
        template:
            '<dl v-if="labelWrapper && textForm" class="m-field-text"><dt class="m-field-text-label" :id="id ? id + \'_label\' : undefined" :title="label">{{label}}</dt>' +
                '<dd class="m-field-text-value" :id="id">{{displayValue}}<q-spinner v-if="loading" size="1em" class="q-ml-xs"></q-spinner>' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip></dd></dl>' +
            '<q-input v-else-if="labelWrapper" dense outlined readonly stack-label autogrow :model-value="displayValue" :label="label" :for="id" :name="name" :loading="loading">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
            '</q-input>' +
            '<span v-else :id="id">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip><slot></slot>' +
                '{{displayValue}}' +
            '</span>',
        computed: {
            displayValue() { return this.curDisplay && this.curDisplay.length ? this.curDisplay : this.modelValue; },
            textForm() { return this.compactText && moqui.densityState.compact; }
        },
        watch: { display(value) { this.curDisplay = value; } },
        methods: {
            populateFromUrl() {
                if (!this.valueUrl || !this.valueUrl.length) return;
                const { reqData, hasAllParms } = dependsValues(this, this.dependsOn, this.valueParameters);
                if (!hasAllParms && !this.dependsOptional) {
                    this.$emit("update:modelValue", null);
                    this.curDisplay = null;
                    return;
                }
                this.loading = true;
                moqui.request(this.valueUrl, { method: "POST", params: reqData, accept: "application/json,text/plain", load: moqui.loadFor(this) }).then((result) => {
                    this.loading = false;
                    let newLabel = "";
                    let newValue = "";
                    let response = result.json;
                    if (Array.isArray(response) && response.length) response = response[0];
                    else if (moqui.isPlainObject(response) && Array.isArray(response.options) && response.options.length) response = response.options[0];
                    if (response && moqui.isPlainObject(response)) {
                        if (response.label !== undefined) newLabel = response.label;
                        if (response.value !== undefined) newValue = response.value;
                    }
                    if (!newLabel || !String(newLabel).length) newLabel = result.text;
                    if (!newValue || !String(newValue).length) newValue = result.text;
                    this.$emit("update:modelValue", String(newValue));
                    if (this.fields && this.name) this.fields[this.name + "_display"] = newLabel;
                    this.curDisplay = newLabel;
                }, (err) => { this.loading = false; moqui.handleAjaxError(err); });
            }
        },
        mounted() {
            if (!this.valueUrl || !this.valueUrl.length) return;
            if (this.fields) Object.keys(this.dependsOn || {}).forEach((doParm) => { this.$watch(() => this.fields[this.dependsOn[doParm]], () => this.populateFromUrl()); });
            if (this.valueLoadInit) this.populateFromUrl();
        }
    });

    // A drop-down over the options given, or fetched from options-url (all at once, or as the user types with server-search).
    // multiple makes the value a list. combo lets the user add a value that is not an option.
    // Quick entry in a drop-down search (a barcode scanner types fast and ends with ENTER or TAB): the key waits while the
    // options load and until `quiet` ms have passed since the last key, so it acts on the options of what was typed.
    qvt.quickKeyWaits = (loading, lastKeyTime, now, quiet) => !!loading || (lastKeyTime > 0 && now - lastKeyTime < (quiet || 500));
    // The fields a TAB goes through, in page order.
    const focusNext = (from, back) => {
        const list = Array.from(root.document.querySelectorAll("input, select, textarea, button, a[href], [tabindex]")).filter((node) =>
            node.tabIndex >= 0 && !node.disabled && node.type !== "hidden" && node.getClientRects().length);
        const next = list[list.indexOf(from) + (back ? -1 : 1)];
        if (next) next.focus();
        else from.blur();
    };
    // On a q-select's input: an ENTER or TAB typed while the options of the search are not there yet waits for them
    // (quickKeyWaits), then goes to the q-select, which takes the highlighted option (the first match), and a TAB then
    // moves to the next field (Shift+TAB the one before). At other times the keys are q-select's own.
    const quickEntry = (holder, input, loading) => {
        let lastKey = 0;
        input.addEventListener("input", () => { lastKey = Date.now(); });
        holder.addEventListener("keydown", (event) => {
            if (event.moquiReplay || event.target !== input) return;
            if (event.key !== "Enter" && event.key !== "Tab") { lastKey = Date.now(); return; }
            if (!qvt.quickKeyWaits(loading(), lastKey, Date.now())) return;
            event.preventDefault();
            event.stopPropagation();
            const started = Date.now();
            const check = () => {
                if (qvt.quickKeyWaits(loading(), lastKey, Date.now()) && Date.now() - started < 10000) { root.setTimeout(check, 50); return; }
                const replay = new root.KeyboardEvent("keydown", { key: event.key, keyCode: event.keyCode || (event.key === "Enter" ? 13 : 9),
                    shiftKey: event.shiftKey, bubbles: true, cancelable: true });
                replay.moquiReplay = true;
                input.dispatchEvent(replay);
                if (event.key === "Tab") focusNext(input, event.shiftKey);
            };
            check();
        }, true);
    };

    // The form defaults Big-Reviews1 4.3 and 4.4 change are in force: a copy of moqui_lib::form_defaults::FORM_DEFAULTS_V2,
    // which a moqui-core test holds this to. With them a server search starts at no letters (serverMinLength) and its
    // answer chooses nothing on its own (checkCurrentValue).
    qvt.formDefaultsV2 = true;

    component("m-drop-down", {
        name: "mDropDown",
        mixins: [fieldMixin],
        props: { modelValue: [Array, String, Number], options: { type: Array, default: () => [] }, combo: Boolean, allowEmpty: Boolean, multiple: Boolean,
            // required checks the selected value; as a plain attribute it would reach the search input, which is empty once a value is chosen
            required: Boolean,
            requiredManualSelect: Boolean, submitOnSelect: Boolean, optionsUrl: String, optionsParameters: Object, optionsLoadInit: Boolean, serverSearch: Boolean,
            // "get" for a transition declared method="get", which answers no POST: the parameters go in the query
            optionsMethod: String,
            serverDelay: { type: Number, default: 300 }, serverMinLength: { type: Number, default: () => (qvt.formDefaultsV2 ? 0 : 1) }, labelField: { type: String, default: "label" },
            valueField: { type: String, default: "value" }, dependsOn: Object, dependsOptional: Boolean, form: String, fields: Object, tooltip: String,
            label: String, name: String, id: String, disable: Boolean, onSelectGoTo: String,
            // a server search's extra options of the page's own: a function of the term, answering options (or a promise of them),
            // added after the server's (the mobile app's phone contacts in Chat's new-chat pickers)
            optionsExtra: Function },
        emits: ["update:modelValue"],
        data() { return { curOptions: this.options, allOptions: this.options, lastSearch: null, loading: false }; },
        // Selected text stays visible: hide-selected suppresses the chips as well as a single value.
        template:
            '<q-select ref="qSelect" :model-value="modelValue" @update:model-value="handleInput"' +
                    ' dense outlined options-dense use-input :use-chips="multiple" :name="name" :for="id" :form="form"' +
                    ' :input-debounce="serverSearch ? serverDelay : 100" @filter="filterFn" :clearable="allowEmpty||multiple" :disable="disable"' +
                    ' :multiple="multiple" :emit-value="!onSelectGoTo" map-options behavior="menu" :new-value-mode="combo ? \'add-unique\' : undefined"' +
                    ' :rules="[val => (required ? hasValue(val) : (allowEmpty||multiple||combo||val===\'\'||(val&&val.length)))||t(\'Please select an option\')]"' +
                    ' stack-label hide-bottom-space no-error-icon :label="label || undefined" :loading="loading" :bg-color="bg" :options="curOptions" v-bind="errorAttrs">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
                '<template v-slot:no-option><q-item><q-item-section class="text-grey">No results</q-item-section></q-item></template>' +
                '<template v-if="$slots.after" v-slot:after><slot name="after"></slot></template>' +
            '</q-select>',
        watch: { options(list) {
            // A parent form render can recreate its empty initial-options array. The remote search owns
            // its loaded pages; do not discard them when that unchanged seed is rendered again.
            if (this.serverSearch && this.optionsUrl) {
                if (list && list.length) this.setNewOptions(list);
            } else { this.curOptions = list; this.allOptions = list; }
        } },
        methods: {
            t(text) { return moqui.t(text); },
            hasValue(value) { return Array.isArray(value) ? value.length > 0 : value !== null && value !== undefined && value !== ""; },
            handleInput(value) {
                if (this.onSelectGoTo && this.onSelectGoTo.length) {
                    if (value && value[this.onSelectGoTo]) this.$root.setUrl(value[this.onSelectGoTo]);
                } else this.$emit("update:modelValue", value);
                this.maybeSubmit();
            },
            maybeSubmit() {
                if (this.submitOnSelect && this.mForm && this.mForm.submitForm) this.$nextTick(() => this.mForm.submitForm());
            },
            filterFn(search, filterDone, abortFn) {
                // what was typed highlights the first match, so ENTER or TAB takes it
                const doneFn = (update) => filterDone(update, (ref) => {
                    if (search && search.length && ref.getOptionIndex() === -1 && ref.options && ref.options.length) ref.moveOptionSelection(1, true);
                });
                if (this.serverSearch) {
                    if (this.lastSearch === search || (this.serverMinLength && (search ? search.length : 0) < this.serverMinLength)) doneFn();
                    else {
                        this.lastSearch = search;
                        this.populateFromUrl({ term: search }, doneFn, abortFn);
                    }
                } else if (this.allOptions && this.allOptions.length) {
                    if (search && search.length) {
                        const needle = search.toLowerCase();
                        doneFn(() => { this.curOptions = this.allOptions.filter((v) => v.label && String(v.label).toLowerCase().indexOf(needle) > -1); });
                    } else if (this.curOptions.length === this.allOptions.length) doneFn();
                    else doneFn(() => { this.curOptions = this.allOptions; });
                } else if (this.optionsUrl && this.optionsUrl.length) {
                    this.populateFromUrl({}, doneFn, abortFn);
                } else {
                    console.error("m-drop-down " + this.name + " has no options and no options-url");
                    abortFn();
                }
            },
            processOptionList(list) {
                return (list || []).map((obj) => {
                    const valueVal = obj[this.valueField];
                    const labelVal = obj[this.labelField];
                    return Object.assign({}, obj, { value: valueVal || labelVal, label: labelVal || valueVal });
                });
            },
            populateFromUrl(params, doneFn, abortFn) {
                if (!this.optionsUrl || !this.optionsUrl.length) {
                    console.warn("In m-drop-down tried to populateFromUrl but no optionsUrl");
                    if (abortFn) abortFn();
                    return;
                }
                const { reqData, hasAllParms } = dependsValues(this, this.dependsOn, this.optionsParameters);
                if (params) { reqData.term = params.term || ""; reqData.pageIndex = (params.page || 1) - 1; }
                else if (this.serverSearch) { reqData.term = ""; reqData.pageIndex = 0; }
                if (!hasAllParms && !this.dependsOptional) {
                    this.curOptions = [];
                    this.allOptions = [];
                    if (abortFn) abortFn();
                    return;
                }
                this.loading = true;
                const method = String(this.optionsMethod || "").toUpperCase() === "GET" ? "GET" : "POST";
                moqui.request(this.optionsUrl, { method, params: reqData, load: moqui.loadFor(this) }).then((result) => {
                    this.loading = false;
                    const data = result.json;
                    const list = Array.isArray(data) ? data : data && data.options;
                    if (!list) return;
                    const processed = this.processOptionList(list);
                    const show = (options) => { if (doneFn) doneFn(() => this.setNewOptions(options)); else this.setNewOptions(options); };
                    if (!this.optionsExtra || !reqData.term) { show(processed); return; }
                    Promise.resolve(this.optionsExtra(reqData.term)).then((extra) => {
                        const more = this.processOptionList(Array.isArray(extra) ? extra : []).filter((option) => !processed.some((known) => known.value === option.value));
                        show(processed.concat(more));
                    }, () => show(processed));
                }, (err) => {
                    this.loading = false;
                    moqui.handleAjaxError(err);
                    if (abortFn) abortFn();
                });
            },
            setNewOptions(options) {
                this.curOptions = options;
                if (this.multiple && this.allOptions && this.allOptions.length && Array.isArray(this.modelValue) && this.modelValue.length) {
                    // keep the selected values in allOptions, at the end of the list, so that they still show their labels
                    const all = options.slice();
                    this.modelValue.forEach((curValue) => this.allOptions.forEach((curOption) => { if (curValue === curOption.value) all.push(curOption); }));
                    this.allOptions = all;
                } else {
                    // Search pages need not contain the selected row. Keep its authorized label until the
                    // user clears it; dependency changes already clear modelValue before fetching again.
                    if (this.serverSearch && this.modelValue && this.allOptions) {
                        const selected = this.allOptions.find((option) => option.value === this.modelValue);
                        if (selected && !options.some((option) => option.value === selected.value)) options = options.concat([selected]);
                    }
                    this.curOptions = options;
                    this.allOptions = options;
                    this.checkCurrentValue(this.allOptions);
                }
            },
            // a value that is not in the new options is cleared, or becomes the first option when an empty value is not allowed;
            // with the new form defaults (qvt.formDefaultsV2, Big-Reviews1 4.4) a server search's answer gives its first row
            // only when it is the one row for no term, so opening a picker, or typing and leaving, chooses nothing
            checkCurrentValue(options) {
                const value = this.modelValue;
                const isArray = Array.isArray(value);
                let found = false;
                if (value && value.length && options) {
                    found = options.some((option) => (isArray ? value.includes(option.value) : option.value === value));
                }
                if (found) return;
                const searched = this.serverSearch && qvt.formDefaultsV2 && (!options || options.length !== 1 || !!this.lastSearch);
                if (!this.allowEmpty && !this.multiple && options && options.length && options[0].value && !searched &&
                        (!this.requiredManualSelect || (!this.submitOnSelect && options.length === 1))) {
                    this.$emit("update:modelValue", options[0].value);
                } else this.$emit("update:modelValue", null);
            },
        },
        mounted() {
            const input = this.$el && this.$el.querySelector && this.$el.querySelector("input");
            if (input) quickEntry(this.$el, input, () => this.loading);
            if (this.serverSearch && !this.optionsUrl) console.error("m-drop-down in form " + this.form + " has no options-url but has server-search");
            if (this.optionsUrl && this.optionsUrl.length) {
                if (this.fields) {
                    Object.keys(this.dependsOn || {}).forEach((doParm) => {
                        this.$watch(() => this.fields[this.dependsOn[doParm]], () => {
                            // when what the options depend on changes, the value goes and the options are fetched again
                            this.$emit("update:modelValue", null);
                            this.populateFromUrl({ term: this.lastSearch });
                        });
                    });
                }
                if (this.optionsLoadInit) {
                    if (!this.serverSearch) this.populateFromUrl();
                    else if (this.modelValue && this.modelValue.length && moqui.isString(this.modelValue)) this.populateFromUrl({ term: this.modelValue });
                }
            }
            // with an empty value not allowed the first option is the value, but only for one option when the user has to choose
            if (!this.multiple && !this.allowEmpty && (!this.modelValue || !this.modelValue.length) && this.options && this.options.length &&
                (!this.requiredManualSelect || (!this.submitOnSelect && this.options.length === 1))) {
                this.$emit("update:modelValue", this.options[0].value);
            }
        }
    });

    // The default-transition of a field: asked as the field is drawn (defaultLoadInit) and as a field it depends on changes. The
    // component's takeDefault(text) says what the answer does; of two answers the one asked for last counts.
    const defaultValueMixin = {
        props: { fields: Object, defaultUrl: String, defaultParameters: Object, dependsOn: Object, dependsOptional: Boolean, defaultLoadInit: Boolean },
        data() { return { loading: false, defaultAsks: 0 }; },
        methods: {
            populateFromUrl() {
                if (!this.defaultUrl || !this.defaultUrl.length) return;
                const { reqData, hasAllParms } = dependsValues(this, this.dependsOn, this.defaultParameters);
                if (!hasAllParms && !this.dependsOptional) return;
                const ask = ++this.defaultAsks;
                this.loading = true;
                moqui.request(this.defaultUrl, { method: "POST", params: reqData, accept: "text/plain,application/json", load: moqui.loadFor(this) }).then((result) => {
                    if (ask !== this.defaultAsks) return;
                    this.loading = false;
                    this.takeDefault(result.text || "");
                }, (err) => { this.loading = false; moqui.handleAjaxError(err); });
            }
        },
        mounted() {
            if (!this.defaultUrl || !this.defaultUrl.length) return;
            if (this.fields) Object.keys(this.dependsOn || {}).forEach((doParm) => { this.$watch(() => this.fields[this.dependsOn[doParm]], () => this.populateFromUrl()); });
            if (this.defaultLoadInit) this.populateFromUrl();
        }
    };

    component("m-text-line", {
        name: "mTextLine",
        mixins: [fieldMixin, localValueMixin, defaultValueMixin],
        props: { modelValue: [String, Number], type: { type: String, default: "text" }, id: String, name: String, size: String, label: String,
            tooltip: String, prefix: String, disable: Boolean, mask: String, fillMask: String, reverseFillMask: Boolean, rules: Array, required: Boolean,
            requiredMessage: { type: String, default: "Required" }, maxlength: String, form: String, autocomplete: { type: String, default: "off" } },
        emits: ["update:modelValue"],
        template:
            '<q-input dense outlined stack-label hide-bottom-space no-error-icon :label="label || undefined" :prefix="prefix" :model-value="local" @update:model-value="onInput" :type="type"' +
                    ' :for="id" :name="name" :size="size" :maxlength="maxlength" :form="form" :loading="loading" :rules="allRules" :disable="disable" :bg-color="bg"' +
                    ' :mask="mask" :fill-mask="fillMask" :reverse-fill-mask="reverseFillMask" autocapitalize="off" :autocomplete="autocomplete" v-bind="errorAttrs">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
                '<template v-if="$slots.append" v-slot:append><slot name="append"></slot></template>' +
            '</q-input>',
        computed: {
            allRules() {
                const rules = this.rules ? this.rules.slice() : [];
                if (this.required) rules.unshift((val) => (val !== null && val !== undefined && String(val).length > 0) || this.requiredMessage);
                return rules;
            }
        },
        methods: {
            takeDefault(text) { if (text) this.onInput(text); }
        }
    });

    // A scan field (the scan-input element; docs/ui/Qvt-Client.md, Scan input). The rules, tested in the page:
    //  - scanOutcome: the resolver's answer as none, one (the match) or many; a match with no id is not one;
    //  - scanIntent: the same text again within 2 s of its first scan is a double scan, the same intent with the same id (the
    //    window does not slide with each repeat); other text, or the same later, is a new intent with a new id;
    //  - scanEndsWithTab: a Tab ends a scan when the text came in a burst (a keyboard wedge, under 35 ms a key on average);
    //  - randomId: a UUID from crypto.randomUUID, else from crypto.getRandomValues (randomUUID needs a secure origin, which a
    //    handheld on a plain http site is not); moqui-html.js has the same rules for the html mode.
    qvt.scanOutcome = (answer) => {
        const matches = answer && Array.isArray(answer.matches) ? answer.matches.filter((item) => item && item.id) : [];
        if (!matches.length) return { kind: "none", matches };
        return matches.length === 1 ? { kind: "one", match: matches[0], matches } : { kind: "many", matches };
    };
    qvt.scanIntent = (last, text, now, makeId, windowMs) => {
        if (last && last.text === text && now - last.time < (windowMs || 2000)) return { text, id: last.id, time: last.time, repeat: true };
        return { text, id: makeId(), time: now, repeat: false };
    };
    qvt.scanEndsWithTab = (length, firstKeyTime, now) => length >= 3 && firstKeyTime > 0 && (now - firstKeyTime) / length < 35;
    moqui.randomId = () => {
        const crypto = root.crypto;
        if (crypto && crypto.randomUUID) return crypto.randomUUID();
        if (!crypto || !crypto.getRandomValues) throw new Error("no crypto.getRandomValues for a random id");
        const bytes = crypto.getRandomValues(new Uint8Array(16));
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
        return hex.slice(0, 8) + "-" + hex.slice(8, 12) + "-" + hex.slice(12, 16) + "-" + hex.slice(16, 20) + "-" + hex.slice(20);
    };
    qvt.scanId = () => moqui.randomId();
    qvt.scanMatchText = (match) => [match.label || match.id, match.detail].filter(Boolean).join(" · ");

    // Enter, or a scanner's quick Tab, posts the text to resolve-url (the screen's scanResolve transition) with resolve-parameters,
    // the depends-on fields and the scan intent's id. A new intent first clears what the last one put in the form (the id,
    // name_type, name_scanText, the scan-id-field and a match waiting for Confirm), and an answer for an intent that is no longer
    // the current one is dropped. One match fills the field with its id, name_type, name_scanText and the scan-id-field, and
    // submits the form (auto-submit false: it does not). With confirm the match waits under the field with a Confirm button and
    // the focus stays in the field: Enter on the same text, or the button, confirms; other text is a new scan. Several open the
    // chooser (the number keys or a click pick one, Escape goes back); none is named under the field, the text selected for the
    // next scan. A double scan of the intent filled or in flight says Already scanned. After a submit the text clears and the field
    // keeps the focus; an answer without errors for the form clears the scan's fields, so a later submit of the form does not
    // reuse the scan id as its operation key. Outside a form it emits update:modelValue with the id. It emits resolved with
    // {match, parsed, scanId, scanText} for a .qvue host.
    component("m-scan-input", {
        name: "mScanInput",
        mixins: [fieldMixin],
        props: { modelValue: [String, Number], name: String, id: String, label: String, form: String, tooltip: String, disable: Boolean,
            resolveUrl: String, resolveParameters: Object, dependsOn: Object, allowedTypes: String, scanIdField: { type: String, default: "scanId" },
            autoSubmit: { type: Boolean, default: true }, confirm: Boolean, placeholder: String, size: String, maxlength: String, fields: Object },
        emits: ["update:modelValue", "resolved"],
        data() {
            return { text: "", loading: false, message: "", messageType: "", matches: [], chooser: false, pending: null, done: null, last: null,
                firstKey: 0, parsed: null };
        },
        template:
            '<div class="m-scan-input">' +
                '<q-input ref="input" dense outlined stack-label hide-bottom-space :label="label || undefined" :model-value="text" @update:model-value="onInput"' +
                        ' :for="id" :name="name + \'_scanText\'" :form="form" :size="size" :maxlength="maxlength" :disable="disable" :loading="loading"' +
                        ' :placeholder="placeholder || L(\'Scan or type\')" :bg-color="bg" autocomplete="off" autocapitalize="off" spellcheck="false"' +
                        ' input-class="m-scan-text" @keydown="onKey" v-bind="errorAttrs">' +
                    '<template v-slot:prepend><q-icon name="sym_o_barcode_scanner" size="xs"></q-icon></template>' +
                    '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
                '</q-input>' +
                '<div v-if="message" class="m-scan-message text-caption" :class="messageType ? \'text-\' + messageType : \'m-muted\'" role="status">{{message}}</div>' +
                '<div v-if="pending" class="m-scan-confirm row items-center q-gutter-sm q-mt-xs">' +
                    '<div class="col text-body2">{{matchText(pending.match)}}</div>' +
                    '<q-btn unelevated no-caps color="primary" icon="check" :label="L(\'Confirm\')" @click="confirmPending"></q-btn>' +
                    '<q-btn flat no-caps :label="L(\'Cancel\')" @click="cancel"></q-btn>' +
                '</div>' +
                '<q-dialog v-model="chooser" @hide="onChooserHide"><q-card class="m-scan-chooser" style="min-width:300px;max-width:520px;">' +
                    '<q-card-section class="text-subtitle1">{{L(\'Which one?\')}} <span class="text-mono">{{last ? last.text : \'\'}}</span></q-card-section>' +
                    '<q-list separator>' +
                        '<q-item v-for="(match, index) in matches" :key="match.identityType + \':\' + match.id" clickable @click="choose(match)" class="m-scan-choice">' +
                            '<q-item-section avatar v-if="index < 9"><q-badge outline color="primary">{{index + 1}}</q-badge></q-item-section>' +
                            '<q-item-section><q-item-label>{{match.label || match.id}}</q-item-label>' +
                                '<q-item-label v-if="match.detail" caption>{{match.detail}}</q-item-label></q-item-section>' +
                            '<q-item-section side v-if="match.identityType"><q-chip dense square class="m-tonal">{{match.identityType}}</q-chip></q-item-section>' +
                        '</q-item>' +
                    '</q-list>' +
                    '<q-card-actions align="right"><q-btn flat no-caps :label="L(\'Cancel\')" v-close-popup></q-btn></q-card-actions>' +
                '</q-card></q-dialog>' +
            '</div>',
        watch: {
            chooser(open) {
                if (open) root.document.addEventListener("keydown", this.onChooserKey, true);
                else root.document.removeEventListener("keydown", this.onChooserKey, true);
            }
        },
        methods: {
            L(text) { return moqui.t(text); },
            matchText(match) { return qvt.scanMatchText(match); },
            onInput(value) {
                this.text = value === null || value === undefined ? "" : String(value);
                if (!this.text) this.firstKey = 0;
                else if (!this.firstKey) this.firstKey = Date.now();
            },
            focus() {
                this.$nextTick(() => {
                    const input = this.$refs.input;
                    if (input && input.focus) input.focus();
                    if (input && input.select) input.select();
                });
            },
            onKey(event) {
                if (this.chooser) return;
                const tabEnds = event.key === "Tab" && !event.shiftKey && qvt.scanEndsWithTab(this.text.length, this.firstKey, Date.now());
                if (event.key === "Escape" && this.pending) { event.preventDefault(); this.cancel(); return; }
                if (event.key !== "Enter" && !tabEnds) return;
                event.preventDefault();
                event.stopPropagation();
                this.firstKey = 0;
                const text = this.text.trim();
                // a match waiting for Confirm: Enter on its text (or on nothing) confirms it, other text is a new scan
                if (this.pending && (!text || text === this.pending.intent.text)) { this.confirmPending(); return; }
                this.resolve(text);
            },
            // the scan's fields in the form, empty: before a new intent, and after the form's answer took the scan
            clearScan() {
                const form = this.mForm;
                if (form && form.fields) {
                    form.fields[this.name] = "";
                    form.fields[this.name + "_type"] = "";
                    form.fields[this.name + "_scanText"] = "";
                    form.fields[this.scanIdField || "scanId"] = "";
                }
            },
            resolve(text) {
                if (!text || this.disable) return;
                const intent = qvt.scanIntent(this.last, text, Date.now(), qvt.scanId);
                if (intent.repeat && (this.loading || this.done === intent.id || this.pending)) {
                    // the code was taken: the field is ready for the next one
                    this.say(this.L("Already scanned") + " " + text, "warning");
                    this.text = "";
                    this.focus();
                    return;
                }
                this.last = intent;
                this.pending = null;
                this.done = null;
                this.chooser = false;
                this.clearScan();
                if (!this.mForm) this.$emit("update:modelValue", "");
                const { reqData } = dependsValues({ fields: this.fields || (this.mForm && this.mForm.fields) }, this.dependsOn, this.resolveParameters);
                Object.assign(reqData, { scanText: text, scanId: intent.id });
                this.loading = true;
                this.message = "";
                moqui.request(this.resolveUrl, { method: "POST", params: reqData }).then((result) => {
                    if (!this.isCurrent(intent)) return;
                    this.loading = false;
                    this.answered(result.json || {}, intent);
                }, (err) => {
                    if (!this.isCurrent(intent)) return;
                    this.loading = false;
                    const errors = err && err.json && err.json.errors;
                    this.say(errors ? String(errors) : this.L("The scan could not be resolved"), "negative");
                    this.focus();
                });
            },
            // a late answer, for an intent a newer scan replaced, is dropped
            isCurrent(intent) { return !!this.last && this.last.id === intent.id; },
            answered(answer, intent) {
                const outcome = qvt.scanOutcome(answer);
                this.parsed = answer.parsed || null;
                if (outcome.kind === "none") {
                    const types = this.allowedTypes ? " (" + this.allowedTypes.split(",").join(", ") + ")" : "";
                    this.say(this.L("No match for") + " " + intent.text + types, "negative");
                    this.focus();
                } else if (outcome.kind === "one") this.accept(outcome.match, intent);
                else {
                    this.matches = outcome.matches;
                    this.chooser = true;
                    this.say(outcome.matches.length + " " + this.L("matches"), "warning");
                }
            },
            choose(match) {
                this.chooser = false;
                if (this.last) this.accept(match, this.last);
            },
            // the chooser closed without a choice: back to the field, unless the current intent was filled or waits for Confirm
            onChooserHide() { if (!this.pending && !(this.last && this.done === this.last.id)) this.focus(); },
            // the number keys pick in the chooser, 1 for the first
            onChooserKey(event) {
                if (!this.chooser || !/^[1-9]$/.test(event.key)) return;
                const match = this.matches[Number(event.key) - 1];
                if (!match) return;
                event.preventDefault();
                this.choose(match);
            },
            say(text, type) { this.message = text; this.messageType = type || ""; },
            accept(match, intent) {
                if (this.confirm) {
                    // the match waits; the focus stays in the field, so a next scan is a scan and not a Confirm
                    this.pending = { match, intent };
                    this.say(this.L("Enter or Confirm to take it"), "");
                    this.focus();
                    return;
                }
                this.fill(match, intent);
            },
            confirmPending() {
                const pending = this.pending;
                if (!pending || !this.isCurrent(pending.intent)) return;
                this.pending = null;
                this.fill(pending.match, pending.intent);
            },
            cancel() {
                this.pending = null;
                this.say("");
                this.focus();
            },
            fill(match, intent) {
                this.done = intent.id;
                const form = this.mForm;
                if (form && form.fields) {
                    form.fields[this.name] = match.id;
                    form.fields[this.name + "_type"] = match.identityType || "";
                    form.fields[this.name + "_scanText"] = intent.text;
                    form.fields[this.scanIdField || "scanId"] = intent.id;
                }
                this.$emit("update:modelValue", match.id);
                this.$emit("resolved", { match, parsed: this.parsed || null, scanId: intent.id, scanText: intent.text });
                this.say(qvt.scanMatchText(match), "positive");
                if (this.autoSubmit && form && form.submitForm) {
                    this.$nextTick(() => {
                        form.submitForm();
                        this.text = "";
                        this.focus();
                    });
                } else this.focus();
            },
            // the form's answer: one without errors took the scan, so its fields go and a later submit carries no scan id
            onFormAnswer(answer) {
                if (answer && answer.ok && answer.form === this.mForm && this.done) this.clearScan();
            }
        },
        created() { this.offFormAnswer = moqui.onFormAnswer((answer) => this.onFormAnswer(answer)); },
        beforeUnmount() {
            root.document.removeEventListener("keydown", this.onChooserKey, true);
            if (this.offFormAnswer) this.offFormAnswer();
        },
        mounted() {
            // a scan field takes the focus when nothing else on the page has it (a handheld task keeps scan focus)
            // (at once, not on the next tick, so a second scan field mounted after it sees the focus taken)
            const active = root.document.activeElement;
            const input = this.$refs.input;
            if ((!active || active === root.document.body) && input && input.focus) input.focus();
        }
    });

    // A text area. editor-type html is the Quasar editor (QEditor); md is a text area with a preview drawn by Marked (and
    // sanitized by DOMPurify), both lazy. The html editor simplifies markup it does not understand. rich and rich-light are the
    // Tiptap editor m-rich-text (full and light), its mentions over mention-url and its record links over record-url. code is the
    // CodeMirror editor m-code-editor of js/WebrootCode.js, loaded with it; until it loads, and when it cannot, a text area.
    // Its default-transition's text goes in an area that is empty or still has the text it gave before, never over what was typed.
    component("m-text-area", {
        name: "mTextArea",
        mixins: [fieldMixin, localValueMixin, defaultValueMixin],
        props: { modelValue: String, name: String, id: String, label: String, editorType: String, rows: { type: String, default: "3" }, cols: String,
            readonly: Boolean, autogrow: Boolean, maxlength: String, disable: Boolean, form: String, tooltip: String, mentionUrl: String,
            mentionParameters: Object, recordUrl: String, recordParameters: Object, language: String },
        emits: ["update:modelValue"],
        data() {
            return { givenText: null, preview: false, previewHtml: "", codeReady: !!(moqui.codeEditor && moqui.codeEditor.components), toolbar: [["bold", "italic", "strike", "underline"], ["unordered", "ordered", "outdent", "indent"],
                ["quote", "link"], ["left", "center", "right", "justify"], ["undo", "redo"], ["viewsource"]] };
        },
        template:
            '<m-rich-text v-if="editorType === \'rich\' || editorType === \'rich-light\'" :light="editorType === \'rich-light\'" :model-value="local"' +
                ' @update:model-value="onInput" :name="name" :id="id" :label="label" :form="form" :disable="disable" :readonly="readonly" :tooltip="tooltip"' +
                ' :rows="rows" :mention-url="mentionUrl" :mention-parameters="mentionParameters" :record-url="recordUrl" :record-parameters="recordParameters"></m-rich-text>' +
            '<div v-else-if="editorType === \'code\' && codeReady" class="m-text-area-editor">' +
                '<div v-if="label" class="text-caption text-grey-7">{{label}}</div>' +
                '<m-code-editor :model-value="local" @update:model-value="onInput" :language="language" :read-only="readonly || disable" :name="name"' +
                    ' :form="form" :aria-label="label || undefined" min-height="8rem" max-height="32rem"></m-code-editor>' +
            '</div>' +
            '<div v-else-if="editorType === \'html\'" class="m-text-area-editor">' +
                '<div v-if="label" class="text-caption text-grey-7">{{label}}</div>' +
                '<q-editor :model-value="local" @update:model-value="onInput" :toolbar="toolbar" dense min-height="12rem" :readonly="readonly" :disable="disable"></q-editor>' +
                '<input type="hidden" :name="name" :value="local" :form="form">' +
            '</div>' +
            '<div v-else-if="editorType === \'md\'" class="m-text-area-editor">' +
                '<q-input type="textarea" dense outlined stack-label hide-bottom-space :label="label" :model-value="local" @update:model-value="onInput" :name="name" :for="id" :rows="rows"' +
                    ' :readonly="readonly" :disable="disable" :form="form" :bg-color="bg" autogrow v-bind="errorAttrs">' +
                    '<template v-slot:after><q-btn flat round dense size="sm" :icon="preview ? \'edit\' : \'visibility\'" :aria-label="preview ? \'Edit\' : \'Preview\'" :aria-pressed="preview ? \'true\' : \'false\'" @click="togglePreview"><q-tooltip>{{preview ? \'Edit\' : \'Preview\'}}</q-tooltip></q-btn></template>' +
                '</q-input>' +
                '<div v-if="preview" class="q-pa-sm markdown-preview" v-html="previewHtml"></div>' +
            '</div>' +
            '<q-input v-else type="textarea" dense outlined stack-label hide-bottom-space no-error-icon :label="label" :model-value="local" @update:model-value="onInput" :name="name" :for="id" :rows="rows"' +
                ' :cols="cols" :readonly="readonly" :autogrow="autogrow" :maxlength="maxlength" :disable="disable" :form="form" :bg-color="bg" v-bind="errorAttrs">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
            '</q-input>',
        created() {
            if (this.editorType !== "code" || this.codeReady) return;
            moqui.loadScript("/js/WebrootCode.js", null, () => !!(moqui.codeEditor && moqui.codeEditor.components))
                .then(() => { this.codeReady = true; }, (err) => console.error("The code editor could not load; editing as plain text", err));
        },
        methods: {
            takeDefault(text) {
                if (this.local && this.local !== this.givenText) return;
                this.givenText = text;
                if ((this.local || "") !== text) this.onInput(text);
            },
            togglePreview() {
                this.preview = !this.preview;
                if (!this.preview) return;
                // as m-markdown shows the saved text
                loadMarkdown().then(() => {
                    const md = moqui.markdown;
                    this.previewHtml = md.sanitize(root.DOMPurify, md.render(root.marked, this.local, { mermaid: false }).html);
                }, (err) => console.error(err));
            }
        }
    });

    component("m-check", {
        name: "mCheck",
        mixins: [fieldMixin, localValueMixin],
        props: { modelValue: [Array, String], name: String, id: String, label: String, options: { type: Array, default: () => [] }, disable: Boolean, form: String,
            tooltip: String, noWrapper: Boolean, trueValue: String, falseValue: String, singleLabel: String, toggle: Boolean },
        emits: ["update:modelValue"],
        template:
            '<q-toggle v-if="!options.length && toggle" dense size="xs" :model-value="local" @update:model-value="onInput" :true-value="trueValue" :false-value="falseValue"' +
                ' :label="singleLabel" :name="name" :id="id" :form="form" :disable="disable"></q-toggle>' +
            '<q-checkbox v-else-if="!options.length" dense size="xs" :model-value="local" @update:model-value="onInput" :true-value="trueValue" :false-value="falseValue"' +
                ' :label="singleLabel" :name="name" :id="id" :form="form" :disable="disable"></q-checkbox>' +
            '<m-field v-else-if="!noWrapper" borderless class="m-field-group" :label="label" :bg-color="bg" :disable="disable" v-bind="errorAttrs">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
                '<q-option-group type="checkbox" inline dense size="sm" :options="options" :model-value="local" @update:model-value="onInput" :name="name" :id="id" :disable="disable">' +
                    '<template v-if="needsOptionName" v-slot:label="option"><span v-if="blankOptionLabel(option)" class="m-visually-hidden">{{tooltip || label}}</span><template v-else>{{option.label}}</template></template>' +
                '</q-option-group>' +
            '</m-field>' +
            '<q-option-group v-else type="checkbox" inline dense size="sm" :options="options" :model-value="local" @update:model-value="onInput" :name="name" :id="id" :disable="disable">' +
                '<template v-if="needsOptionName" v-slot:label="option"><span v-if="blankOptionLabel(option)" class="m-visually-hidden">{{tooltip || label}}</span><template v-else>{{option.label}}</template></template>' +
            '</q-option-group>',
        computed: {
            needsOptionName() { return !!(this.tooltip || this.label) && this.options.some((option) => this.blankOptionLabel(option)); }
        },
        methods: {
            blankOptionLabel(option) { return !String(option.label == null ? "" : option.label).trim(); }
        }
    });

    component("m-radio", {
        name: "mRadio",
        mixins: [fieldMixin, localValueMixin],
        props: { modelValue: String, name: String, id: String, label: String, options: { type: Array, default: () => [] }, disable: Boolean, form: String, tooltip: String },
        emits: ["update:modelValue"],
        template:
            '<m-field borderless class="m-field-group" :label="label" :bg-color="bg" :disable="disable" v-bind="errorAttrs">' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
                '<q-option-group type="radio" inline dense size="sm" :options="options" :model-value="local" @update:model-value="onInput" :name="name" :id="id" :disable="disable"></q-option-group>' +
            '</m-field>'
    });

    component("m-file", {
        name: "mFile",
        mixins: [fieldMixin],
        props: { modelValue: { type: null }, name: String, id: String, label: String, size: String, multiple: Boolean, accept: String, maxlength: String,
            disable: Boolean, form: String, tooltip: String },
        emits: ["update:modelValue"],
        template:
            '<q-file dense outlined stack-label hide-bottom-space no-error-icon :use-chips="multiple" :counter="multiple" :label="label" :model-value="modelValue" @update:model-value="$emit(\'update:modelValue\', $event)" :name="name" :for="id"' +
                ' :size="size" :multiple="multiple" :accept="accept" :form="form" :disable="disable" :bg-color="bg" v-bind="errorAttrs">' +
                '<template v-slot:append><q-icon name="attach_file" size="xs"></q-icon></template>' +
                '<q-tooltip v-if="tooltip">{{tooltip}}</q-tooltip>' +
            '</q-file>'
    });

    component("m-range-find", {
        name: "mRangeFind",
        props: { fields: { type: Object, required: true }, name: { type: String, required: true }, id: String, label: String, size: { type: String, default: "10" },
            maxlength: String, form: String, tooltip: String },
        template:
            '<div class="row">' +
                '<m-text-line :label="label + \' From\'" :name="name + \'_from\'" :id="id + \'_from\'" :size="size" :maxlength="maxlength" :form="form" :tooltip="tooltip" v-model="fields[name + \'_from\']"></m-text-line>' +
                '<m-text-line class="q-pl-xs" :label="label + \' Thru\'" :name="name + \'_thru\'" :id="id + \'_thru\'" :size="size" :maxlength="maxlength" :form="form" :tooltip="tooltip" v-model="fields[name + \'_thru\']"></m-text-line>' +
            '</div>'
    });

    // A find field: the text, with the options of the search (not, operator, ignore case) in the after slot of the input.
    component("m-text-find", {
        name: "mTextFind",
        props: { fields: { type: Object, required: true }, name: { type: String, required: true }, id: String, label: String, size: { type: String, default: "30" },
            maxlength: String, form: String, tooltip: String, hideOptions: { type: String, default: "false" } },
        data() {
            return { operators: [{ value: "equals", label: "Equals" }, { value: "like", label: "Like" }, { value: "contains", label: "Contains" },
                { value: "begins", label: locText("Begins With") }, { value: "empty", label: "Empty" }] };
        },
        computed: {
            optionsActive() { const op = this.fields[this.name + "_op"]; return this.fields[this.name + "_not"] === "Y" || (!!op && op !== "contains"); },
            optionsLabel() { return fieldControlLabel("Find options for {field}", this.label, this.name); }
        },
        template:
            '<m-text-line :label="label" :name="name" :id="id" :size="size" :maxlength="maxlength" :form="form" :tooltip="tooltip" v-model="fields[name]">' +
                '<template v-if="hideOptions !== \'true\'" v-slot:append>' +
                    '<q-btn flat round dense size="sm" icon="tune" :aria-label="optionsLabel" :color="optionsActive ? \'primary\' : \'grey-6\'">' +
                        '<q-tooltip>{{optionsLabel}}</q-tooltip>' +
                        '<q-menu class="m-text-find-options q-pa-sm"><div class="column q-gutter-y-xs">' +
                            '<q-select v-if="hideOptions !== \'operator\'" dense outlined options-dense emit-value map-options stack-label hide-bottom-space label="Operator" :name="name + \'_op\'" v-model="fields[name + \'_op\']" :options="operators" :form="form" behavior="menu"></q-select>' +
                            '<q-toggle v-if="hideOptions !== \'operator\'" dense size="sm" :name="name + \'_not\'" label="Not" true-value="Y" false-value="N" v-model="fields[name + \'_not\']" :form="form"></q-toggle>' +
                            '<q-toggle v-if="hideOptions !== \'ignore-case\'" dense size="sm" :name="name + \'_ic\'" label="Ignore Case" true-value="Y" false-value="N" v-model="fields[name + \'_ic\']" :form="form"></q-toggle>' +
                        '</div></q-menu>' +
                    '</q-btn>' +
                '</template>' +
            '</m-text-line>'
    });

    /* ========== lazy libraries ========== */

    component("m-chart", {
        name: "mChart",
        props: { config: { type: Object, required: true }, height: { type: String, default: "400px" }, width: { type: String, default: "100%" } },
        template: '<div class="chart-container" style="position:relative;" :style="{height:height,width:width}"><canvas ref="canvas"></canvas></div>',
        computed: {
            themeDark() { return !!(this.$q && this.$q.dark && this.$q.dark.isActive); },
            appearanceRevision() { return moqui.appearanceState.revision; }
        },
        mounted() {
            moqui.loadScript("/libs/chartjs/chart.umd.min.js", null, () => !!root.Chart).then(() => {
                if (!this.$refs.canvas) return;
                // the chart keeps its own copy of the config, a reactive object would be walked by Chart.js
                const config = moqui.deepCopy(this.config);
                // Scales are resolved by Chart.js before this hook, including implicit x/y or radial scales.
                config.plugins = (config.plugins || []).concat({ id: "moquiTheme", beforeUpdate: (chart) => this.applyTheme(chart) });
                this.instance = new root.Chart(this.$refs.canvas, config);
            }, (err) => console.error("Error loading m-chart script: " + err));
        },
        watch: {
            config: {
                deep: true,
                handler(val) {
                    if (!this.instance) return;
                    if (val.type) this.instance.config.type = val.type;
                    if (val.data) this.instance.data = moqui.deepCopy(val.data);
                    if (val.options) this.instance.options = moqui.deepCopy(val.options);
                    this.instance.update();
                }
            },
            themeDark() { this.repaint(); },
            // a change of color scheme within the same mode
            appearanceRevision() { this.repaint(); }
        },
        methods: {
            repaint() {
                this.$nextTick(() => {
                    // Repaint the existing instance so interactive bounds and dataset state survive.
                    if (this.instance) this.instance.update("none");
                });
            },
            applyTheme(chart) {
                const authored = this.config.options || {};
                const style = root.getComputedStyle(this.$refs.canvas);
                const color = authored.color === undefined ? style.color : authored.color;
                const surface = style.getPropertyValue("--m-panel-bg").trim() || (this.themeDark ? "#1d1d1d" : "#fff");
                // Chart.js routes these defaults to its global color, not the canvas or chart-level color.
                const text = (target, source) => { if (target && (!source || source.color === undefined)) target.color = color; };
                text(chart.options, authored);
                const plugins = chart.options.plugins, specified = authored.plugins || {};
                if (plugins) {
                    text(plugins.title, specified.title);
                    text(plugins.subtitle, specified.subtitle);
                    if (plugins.legend) {
                        text(plugins.legend.labels, specified.legend && specified.legend.labels);
                        text(plugins.legend.title, specified.legend && specified.legend.title);
                    }
                }
                Object.keys(chart.scales).forEach((id) => {
                    const scale = chart.scales[id].options, source = (authored.scales || {})[id] || {};
                    text(scale.ticks, source.ticks);
                    // Radial ticks have a pale default backdrop; theme the pair so dark text defaults stay readable.
                    if (scale.ticks && scale.ticks.showLabelBackdrop && (!source.ticks || source.ticks.backdropColor === undefined)) {
                        scale.ticks.backdropColor = surface;
                    }
                    text(scale.title, source.title);
                    text(scale.pointLabels, source.pointLabels);
                });
            }
        },
        beforeUnmount() { if (this.instance) { this.instance.destroy(); this.instance = null; } }
    });

    // The text of the element is the diagram. Mermaid draws it with mermaid.run into an element that is not Vue's.
    // Mermaid, loaded on first use: run(nodes, config) draws each node's text (a pre whose text is the diagram) in place, with
    // strict security unless the config says otherwise; one call at a time, as initialize is global.
    let mermaidQueue = Promise.resolve();
    const mermaidSources = new WeakMap();
    moqui.mermaid = {
        load() { return moqui.loadScript("/libs/mermaid/mermaid.min.js", null, () => !!root.mermaid); },
        run(nodes, config, redraw) {
            if (redraw) nodes.forEach((node) => {
                if (!mermaidSources.has(node)) mermaidSources.set(node, node.textContent);
            });
            const next = mermaidQueue.then(() => moqui.mermaid.load()).then(() => {
                // Reset inside the queue: a theme change must not replace a diagram another run is still drawing.
                if (redraw) nodes = nodes.filter((node) => {
                    if (!node.isConnected) return false;
                    node.removeAttribute("data-processed");
                    node.classList.remove("m-md-mermaid-drawn", "m-md-mermaid-failed");
                    node.textContent = mermaidSources.get(node);
                    return true;
                });
                if (!nodes.length) return;
                root.mermaid.initialize(Object.assign({ startOnLoad: false, securityLevel: "strict" }, config));
                return root.mermaid.run({ nodes });
            });
            mermaidQueue = next.catch(() => {});
            return next;
        }
    };
    // The size of a drawn diagram at 100%: its viewBox ("minX minY width height"), else its box on the page.
    moqui.mermaid.size = (svg) => {
        const box = String((svg && svg.getAttribute && svg.getAttribute("viewBox")) || "").trim().split(/[\s,]+/).map(Number);
        if (box.length === 4 && box[2] > 0 && box[3] > 0) return { width: box[2], height: box[3] };
        const rect = svg && svg.getBoundingClientRect ? svg.getBoundingClientRect() : null;
        return { width: Math.max(1, rect ? rect.width : 1), height: Math.max(1, rect ? rect.height : 1) };
    };
    // Where `event` is in the diagram `svg`, as fractions of its width and height (for m-diagram-zoom's `at`), or null
    // when it is not on it.
    moqui.mermaid.pointIn = (svg, event) => {
        const rect = svg && svg.getBoundingClientRect ? svg.getBoundingClientRect() : null;
        if (!rect || !rect.width || !rect.height || !event || event.clientX === undefined) return null;
        const fx = (event.clientX - rect.left) / rect.width, fy = (event.clientY - rect.top) / rect.height;
        return fx >= 0 && fx <= 1 && fy >= 0 && fy <= 1 ? { fx, fy } : null;
    };
    // The button that opens a drawn diagram in m-diagram-zoom, in the corner of the element that holds it.
    moqui.mermaid.zoomButton = (holder) => {
        if (!holder || !root.document || holder.querySelector(":scope > .m-md-mermaid-zoom")) return null;
        const label = moqui.l10n ? moqui.l10n.localize("Zoom diagram") : "Zoom diagram";
        const button = root.document.createElement("button");
        button.type = "button";
        button.className = "m-md-mermaid-zoom";
        button.title = label;
        button.setAttribute("aria-label", label);
        const icon = root.document.createElement("i");
        icon.className = "q-icon notranslate material-symbols-outlined";
        icon.setAttribute("aria-hidden", "true");
        icon.textContent = "zoom_out_map";
        button.appendChild(icon);
        holder.appendChild(button);
        return button;
    };

    component("m-mermaid", {
        name: "mMermaid",
        // The diagram comes in the text prop: the Vue compiler condenses the whitespace of slot content, and a diagram
        // needs its line breaks. The slot is kept for a single-line diagram or one written with explicit newlines.
        // Once drawn, a click on it (or its corner button) opens it in m-diagram-zoom.
        props: { text: String, config: { type: Object, default: () => ({ startOnLoad: false, securityLevel: "strict" }) }, height: { type: String, default: "400px" }, width: { type: String, default: "100%" } },
        data() { return { zoom: { open: false, source: null, at: null } }; },
        computed: { diagramTheme() { return (this.config && this.config.theme) || (this.$q && this.$q.dark && this.$q.dark.isActive ? "dark" : "default"); } },
        watch: { diagramTheme() { this.zoom.open = false; this.draw(); } },
        template: '<div class="mermaid-container" :style="{height:height,width:width}" @click="onClick"><pre ref="source" style="display:none;"><slot></slot></pre><div ref="target" class="m-mermaid-target"></div>' +
            '<m-diagram-zoom v-model="zoom.open" :source="zoom.source" :at="zoom.at"></m-diagram-zoom></div>',
        mounted() {
            const diagram = root.document.createElement("pre");
            diagram.className = "mermaid";
            diagram.textContent = (this.text || this.$refs.source.textContent).trim();
            this.$refs.target.appendChild(diagram);
            this.draw();
        },
        methods: {
            draw() {
                const diagram = this.$refs.target && this.$refs.target.firstElementChild;
                if (!diagram) return;
                return moqui.mermaid.run([diagram], Object.assign({}, this.config, { theme: this.diagramTheme }), true).then(() => {
                    diagram.classList.add("m-md-mermaid-drawn");
                    moqui.mermaid.zoomButton(diagram);
                }, (err) => console.error("m-mermaid: " + err));
            },
            onClick(event) {
                const drawn = event.target && event.target.closest ? event.target.closest("pre.m-md-mermaid-drawn") : null;
                const svg = drawn && this.$refs.target.contains(drawn) ? drawn.querySelector("svg") : null;
                if (!svg) return;
                const onButton = !!event.target.closest(".m-md-mermaid-zoom");
                this.zoom = { open: true, source: svg, at: onButton ? null : moqui.mermaid.pointIn(svg, event) };
            }
        }
    });

    // A drawn diagram (the `source` svg, cloned) in a dialog nearly the size of the window, on m-pan-zoom (js/WebrootCode.js,
    // loaded on first use): the wheel zooms at the pointer, a drag pans, and the buttons zoom out, to 100%, in and to fit.
    // With `at` ({fx, fy}, where the diagram was clicked) it opens at 100% with that point in the middle, else fit.
    component("m-diagram-zoom", {
        name: "mDiagramZoom",
        props: { modelValue: Boolean, source: Object, at: Object, title: String },
        emits: ["update:modelValue"],
        data() { return { ready: !!(moqui.codeEditor && moqui.codeEditor.components), failed: "", shown: false }; },
        template:
            '<q-dialog :model-value="modelValue" @update:model-value="$emit(\'update:modelValue\', $event)" @show="onShow" @hide="shown = false" :maximized="$q.screen.lt.sm">' +
                '<q-card class="m-diagram-zoom column no-wrap">' +
                    '<q-card-section class="row items-center no-wrap q-py-xs q-pr-xs">' +
                        '<div class="text-subtitle1 text-weight-medium ellipsis">{{title || label}}</div><q-space></q-space>' +
                        '<q-btn icon="close" flat round dense v-close-popup :aria-label="closeLabel"></q-btn>' +
                    '</q-card-section><q-separator></q-separator>' +
                    '<div v-if="failed" class="col q-pa-md text-negative">{{failed}}</div>' +
                    '<component :is="panZoom" v-else-if="panZoom" ref="layer" class="col m-diagram-zoom-frame" wheel-zoom controls :min-zoom="0.01" :max-zoom="4">' +
                        '<div ref="diagram" class="m-diagram-zoom-diagram"></div></component>' +
                    '<div v-else class="col flex flex-center"><q-spinner size="2em"></q-spinner></div>' +
                '</q-card>' +
            '</q-dialog>',
        computed: {
            // m-pan-zoom by its definition, not its name: the dialog's content is a compiled slot that keeps what it
            // resolved before js/WebrootCode.js loaded, while this is read each time it renders
            panZoom() { return this.ready ? moqui.codeEditor.components["m-pan-zoom"] : null; },
            label() { return moqui.l10n ? moqui.l10n.localize("Diagram") : "Diagram"; },
            closeLabel() { return moqui.l10n ? moqui.l10n.localize("Close") : "Close"; }
        },
        methods: {
            onShow() {
                this.shown = true;
                if (this.ready) { this.place(); return; }
                moqui.loadScript("/js/WebrootCode.js", null, () => !!(moqui.codeEditor && moqui.codeEditor.components)).then(() => {
                    this.ready = true;
                    this.$nextTick(() => this.place());
                }, (err) => { this.failed = (moqui.l10n ? moqui.l10n.localize("The zoom view did not load") : "The zoom view did not load") + ": " + (err && err.message || err); });
            },
            place() {
                const holder = this.$refs.diagram, layer = this.$refs.layer;
                if (!this.shown || !holder || !layer || !this.source) return;
                const size = moqui.mermaid.size(this.source);
                const svg = this.source.cloneNode(true);
                svg.style.maxWidth = "none";
                svg.setAttribute("width", String(size.width));
                svg.setAttribute("height", String(size.height));
                holder.textContent = "";
                holder.style.width = size.width + "px";
                holder.style.height = size.height + "px";
                holder.appendChild(svg);
                const frame = layer.size();
                if (this.at && (size.width > frame.width || size.height > frame.height)) {
                    layer.setView({ x: 0, y: 0, k: 1 });
                    layer.centerOn({ x: this.at.fx * size.width, y: this.at.fy * size.height });
                } else layer.fit();
                if (layer.$el && layer.$el.focus) layer.$el.focus({ preventScroll: true });
            }
        }
    });

    /* ========== rich text: m-rich-text (Tiptap, lazy) ========== */

    // The pure part of m-rich-text, tested under Node (WebrootVue.qvt.records.test.js): the HTML of a mention and a record link
    // and the ones in a text, the editor's empty value, plain text from its HTML and HTML from plain text (the plain-text toggle),
    // and the answer of a mention or record search. The editor writes only what allow-html="safe" keeps (docs/ui/Qvt-Client.md, Rich text):
    // p, h1-h3, strong, em, s, u, code, pre, blockquote, ul, ol (start), li, br, hr, a (href, title), img (src, alt, title),
    // table, thead, tbody, tr, th, td (colspan, rowspan), the mention <span data-mention-id="id">@Label</span> and the record
    // <span data-record-entity="entity" data-record-id="id">#Label</span>.
    const htmlEscape = (text) => String(text === null || text === undefined ? "" : text).replace(/[&<>"']/g,
        (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[ch]);
    const htmlEntities = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0" };
    const htmlDecode = (text) => String(text || "").replace(/&(#x[0-9a-f]+|#[0-9]+|[a-z]+);/gi, (whole, code) => {
        if (code[0] === "#") {
            const point = code[1] === "x" || code[1] === "X" ? parseInt(code.slice(2), 16) : parseInt(code.slice(1), 10);
            return isNaN(point) ? whole : String.fromCodePoint(point);
        }
        const named = htmlEntities[code.toLowerCase()];
        return named === undefined ? whole : named;
    });
    const tagAttr = (tag, name) => {
        const match = new RegExp("\\s" + name + "\\s*=\\s*(\"([^\"]*)\"|'([^']*)'|([^\\s>]+))", "i").exec(tag);
        return match ? htmlDecode(match[2] !== undefined ? match[2] : match[3] !== undefined ? match[3] : match[4]) : null;
    };
    moqui.richText = {
        // a mention as the editor writes it: the id in data-mention-id, the label shown after the @
        mentionHtml(id, label) {
            return '<span data-mention-id="' + htmlEscape(id) + '">@' + htmlEscape(label || id) + "</span>";
        },
        // the mentions in an HTML text, each id once, in order: [{id, label}]
        mentions(html) {
            const out = [];
            const seen = {};
            const re = /<span\b([^>]*)>([\s\S]*?)<\/span>/gi;
            let match;
            while ((match = re.exec(String(html || "")))) {
                const id = tagAttr(match[1], "data-mention-id");
                if (id === null || id === "" || seen[id]) continue;
                seen[id] = true;
                out.push({ id, label: htmlDecode(match[2].replace(/<[^>]*>/g, "")).replace(/^@/, "") });
            }
            return out;
        },
        // a record link as the editor writes it: the entity and id in data attributes, the label shown after the #
        recordHtml(entity, id, label) {
            return '<span data-record-entity="' + htmlEscape(entity) + '" data-record-id="' + htmlEscape(id) + '">#' + htmlEscape(label || id) + "</span>";
        },
        // the record links in an HTML text, each id once, in order: [{entity, id, label}]; the span text already has the #
        records(html) {
            const out = [];
            const seen = {};
            const re = /<span\b([^>]*)>([\s\S]*?)<\/span>/gi;
            let match;
            while ((match = re.exec(String(html || "")))) {
                const id = tagAttr(match[1], "data-record-id");
                if (id === null || id === "" || seen[id]) continue;
                seen[id] = true;
                out.push({ entity: tagAttr(match[1], "data-record-entity") || "", id, label: htmlDecode(match[2].replace(/<[^>]*>/g, "")).replace(/^#/, "") });
            }
            return out;
        },
        // nothing but empty paragraphs, breaks and spaces (Tiptap's empty document is <p></p>)
        isEmpty(html) {
            const text = String(html || "");
            if (/<(img|hr|table)\b/i.test(text) || /data-mention-id|data-record-id/i.test(text)) return false;
            return htmlDecode(text.replace(/<[^>]*>/g, "")).replace(/[\s\u00a0]+/g, "") === "";
        },
        // the value of the field for the editor's HTML: empty for an empty document, so a required check and the change tint see it
        value(html) { return moqui.richText.isEmpty(html) ? "" : String(html); },
        // what the editor opens a value as: HTML as it is, and text with no markup (a note written before, a plain mail part) as
        // its paragraphs
        toHtml(value) {
            const text = String(value === null || value === undefined ? "" : value);
            return /<[a-zA-Z!/]/.test(text) ? text : moqui.richText.fromPlain(text);
        },
        // Plain text of the editor's HTML (the plain-text toggle, a plain mail part): paragraphs and blocks apart by a blank
        // line, list items on lines of their own with "- " or their number, a quote's lines after "> ", a link as its text and
        // (its address) when they differ, an image as its alt text, a mention as @Label, a record link as #Label (the span
        // text already has the hash), a table as cells joined by " | " with a dashed underline under a header row, entities decoded.
        toPlain(html) {
            const out = [];
            const lists = [];
            let quote = 0;
            let pre = 0;
            let breaks = 0;
            let lineStart = true;
            let prefix = "";
            const links = [];
            let table = null;
            const owe = (count) => { if (out.length) breaks = Math.max(breaks, count); };
            const put = (text) => {
                if (!text) return;
                if (breaks) { out.push("\n".repeat(breaks)); breaks = 0; lineStart = true; }
                if (lineStart) {
                    if (!pre) text = text.replace(/^ +/, "");
                    if (!text) return;
                    out.push("> ".repeat(quote) + prefix);
                    prefix = "";
                    lineStart = false;
                }
                out.push(text);
            };
            const tokens = String(html || "").match(/<!--[\s\S]*?-->|<\/?[a-zA-Z][^>]*>|[^<]+|</g) || [];
            tokens.forEach((token) => {
                if (token.startsWith("<!--")) return;
                const tagMatch = /^<(\/?)([a-zA-Z0-9]+)/.exec(token);
                if (!tagMatch) {
                    if (table) {
                        if (table.inCell) table.cell += htmlDecode(token).replace(/[\s\u00a0]+/g, " ");
                        return;
                    }
                    let text = htmlDecode(token);
                    if (!pre) text = text.replace(/[\s\u00a0]+/g, (space) => (space.indexOf("\u00a0") >= 0 ? "\u00a0" : " "));
                    if (pre) {
                        text.split("\n").forEach((line, index) => { if (index) { owe(1); breaks = Math.max(breaks, 1); } put(line); });
                    } else put(text);
                    return;
                }
                const closing = tagMatch[1] === "/";
                const tag = tagMatch[2].toLowerCase();
                if (tag === "table") {
                    if (!closing && !table) {
                        owe(2);
                        table = { rows: [], cells: null, cell: "", inCell: false, header: false };
                    } else if (closing && table) {
                        if (table.inCell && table.cells) table.cells.push(table.cell.replace(/[\s\u00a0]+/g, " ").trim());
                        if (table.cells) table.rows.push({ cells: table.cells, header: table.header });
                        const lines = [];
                        table.rows.forEach((row) => {
                            lines.push(row.cells.join(" | "));
                            if (row.header) lines.push(row.cells.map((cell) => "-".repeat(Math.max(3, cell.length))).join(" | "));
                        });
                        lines.forEach((line, index) => { if (index) owe(1); put(line); });
                        owe(2);
                        table = null;
                    }
                    return;
                }
                if (table) {
                    if (tag === "tr") {
                        if (!closing) { table.cells = []; table.header = false; table.inCell = false; table.cell = ""; }
                        else if (table.cells) {
                            if (table.inCell) { table.cells.push(table.cell.replace(/[\s\u00a0]+/g, " ").trim()); table.inCell = false; }
                            table.rows.push({ cells: table.cells, header: table.header });
                            table.cells = null;
                        }
                    } else if (tag === "td" || tag === "th") {
                        if (!closing) { table.inCell = true; table.cell = ""; if (tag === "th") table.header = true; }
                        else if (table.inCell && table.cells) {
                            table.cells.push(table.cell.replace(/[\s\u00a0]+/g, " ").trim());
                            table.inCell = false;
                            table.cell = "";
                        }
                    } else if (tag === "br" && table.inCell) table.cell += " ";
                    return;
                }
                const inList = lists.length > 0;
                if (/^(p|div|h[1-6])$/.test(tag)) owe(inList ? 1 : 2);
                else if (tag === "br") { if (out.length) breaks = Math.max(breaks, 1); }
                else if (tag === "blockquote") { owe(2); quote += closing ? -1 : 1; if (quote < 0) quote = 0; }
                else if (tag === "pre") { owe(2); pre += closing ? -1 : 1; if (pre < 0) pre = 0; }
                else if (tag === "ul" || tag === "ol") {
                    if (closing) lists.pop();
                    else lists.push(tag === "ol" ? (parseInt(tagAttr(token, "start"), 10) || 1) - 1 : null);
                    owe(lists.length ? 1 : 2);
                } else if (tag === "li" && !closing) {
                    owe(1);
                    const depth = Math.max(lists.length - 1, 0);
                    const top = lists.length - 1;
                    let marker = "- ";
                    if (top >= 0 && lists[top] !== null) { lists[top] += 1; marker = lists[top] + ". "; }
                    prefix = "  ".repeat(depth) + marker;
                    if (!out.length) lineStart = true;
                } else if (tag === "hr" && !closing) { owe(2); put("---"); owe(2); }
                else if (tag === "img" && !closing) put(tagAttr(token, "alt") || "");
                else if (tag === "a") {
                    if (!closing) links.push({ href: tagAttr(token, "href"), at: out.length });
                    else {
                        const link = links.pop();
                        if (link && link.href) {
                            const text = out.slice(link.at).join("").trim();
                            if (text !== link.href && text !== link.href.replace(/^mailto:/, "")) put(" (" + link.href + ")");
                        }
                    }
                }
            });
            return out.join("").replace(/[ \t]+$/gm, "").replace(/^\n+|\s+$/g, "");
        },
        // HTML of plain text: a paragraph for each run of lines, a <br> inside one, everything escaped; empty text is ""
        fromPlain(text) {
            const value = String(text || "").replace(/\r\n?/g, "\n").trim();
            if (!value) return "";
            return value.split(/\n[ \t]*\n+/).map((para) => "<p>" + para.split("\n").map(htmlEscape).join("<br>") + "</p>").join("");
        },
        // The plain-text toggle's way back. When plain is toPlain(originalHtml), the original comes back whole (formatting,
        // images, chips, tables). An edit is fromPlain, then each mention, record link and table of the original, in order,
        // replaces the first remaining copy of its own plain text. A second chip with the same label takes the next copy.
        // A piece whose text was deleted stays gone. Bold, lists, links and images follow fromPlain once the text changed.
        fromPlainKeeping(plain, originalHtml) {
            const original = String(originalHtml || "");
            const normalized = String(plain || "").replace(/\r\n?/g, "\n").replace(/[ \t]+$/gm, "").replace(/^\n+|\s+$/g, "");
            if (normalized === moqui.richText.toPlain(original)) return original;
            let html = moqui.richText.fromPlain(normalized);
            const pieces = [];
            const re = /<table\b[^>]*>[\s\S]*?<\/table>|<span\b[^>]*\bdata-mention-id\b[^>]*>[\s\S]*?<\/span>|<span\b[^>]*\bdata-record-id\b[^>]*>[\s\S]*?<\/span>/gi;
            let found;
            while ((found = re.exec(original))) pieces.push(found[0]);
            let from = 0;
            pieces.forEach((fragment) => {
                const token = moqui.richText.toPlain(fragment);
                if (!token) return;
                const needle = token.split("\n").map(htmlEscape).join("<br>");
                const wrapped = "<p>" + needle + "</p>";
                let at = html.indexOf(wrapped, from);
                let length = wrapped.length;
                if (at < 0) { at = html.indexOf(needle, from); length = needle.length; }
                if (at < 0) return;
                html = html.slice(0, at) + fragment + html.slice(at + length);
                from = at + fragment.length;
            });
            return html;
        },
        // The rows of a mention or record search answer: a list (or a map with it in options, optionList, mentions or rows) of
        // {id, label}, value and title or name also read, a plain string as both. A record row prefers recordId, and keeps
        // entity (or recordEntityName) when the row has one. At most limit (10), each id once.
        mentionItems(answer, limit) {
            const list = Array.isArray(answer) ? answer : moqui.isPlainObject(answer) ? (answer.options || answer.optionList || answer.mentions || answer.rows || []) : [];
            const out = [];
            const seen = {};
            list.forEach((row) => {
                if (out.length >= (limit || 10)) return;
                const item = moqui.isPlainObject(row) ? row : { id: row, label: row };
                const recordId = item.recordId;
                const id = recordId !== undefined && recordId !== null && recordId !== "" ? recordId : (item.id !== undefined && item.id !== null ? item.id : item.value);
                if (id === undefined || id === null || id === "" || seen[id]) return;
                seen[id] = true;
                const label = item.label || item.title || item.name || id;
                const found = { id: String(id), label: String(label), image: item.image || null };
                const entity = item.entity || item.recordEntityName;
                if (entity) found.entity = String(entity);
                out.push(found);
            });
            return out;
        },
        // A link a person typed: an address with a scheme as it is, an email address as mailto:, a bare host as https://
        linkHref(text) {
            const value = String(text || "").trim();
            if (!value) return "";
            if (/^[a-z][a-z0-9+.-]*:/i.test(value) || value.startsWith("/") || value.startsWith("#")) return value;
            if (/^[^\s@/]+@[^\s@/]+\.[^\s@/]+$/.test(value)) return "mailto:" + value;
            return "https://" + value;
        },
        // the buttons of the toolbar: light is the compact one of notes and chat
        toolbar(light, plainToggle) {
            const button = (key, icon, label) => ({ key, icon, label });
            const sep = (key) => ({ key, separator: true });
            if (light) {
                return [button("bold", "sym_o_format_bold", "Bold"), button("italic", "sym_o_format_italic", "Italic"), button("link", "sym_o_link", "Link"),
                    button("bulletList", "sym_o_format_list_bulleted", "Bulleted list"), button("code", "sym_o_code", "Code")];
            }
            const list = [button("block", "sym_o_title", "Paragraph style"), sep("s1"),
                button("bold", "sym_o_format_bold", "Bold"), button("italic", "sym_o_format_italic", "Italic"), button("strike", "sym_o_strikethrough_s", "Strikethrough"), sep("s2"),
                button("bulletList", "sym_o_format_list_bulleted", "Bulleted list"), button("orderedList", "sym_o_format_list_numbered", "Numbered list"), sep("s3"),
                button("link", "sym_o_link", "Link"), button("image", "sym_o_image", "Image"), button("table", "sym_o_table", "Table"), button("code", "sym_o_code", "Code"),
                button("codeBlock", "sym_o_code_blocks", "Code block"), button("blockquote", "sym_o_format_quote", "Quote"), sep("s4"),
                button("undo", "sym_o_undo", "Undo"), button("redo", "sym_o_redo", "Redo")];
            if (plainToggle) list.push(sep("s5"), button("plain", "sym_o_text_fields", "Plain text"));
            return list;
        }
    };

    // The editor's extensions: StarterKit (paragraphs, headings 1 to 3, bold, italic, strike, underline, code, code blocks,
    // quotes, lists, rules, breaks, history), Link (no target, class or rel of its own: the safe cleaning adds rel), Image by
    // URL (no data: URLs), the placeholder, a table (full editor only), the mention when the editor has a mention URL, the
    // record link when it has a record URL, and the keys of the component. With collab (m-coedit) the document is the Yjs
    // fragment "default" and the history is Yjs's (undo and redo of this editor's own changes), with the carets of the
    // others; StarterKit's history and trailing paragraph are off (each editor adding that paragraph would add one each).
    const richTextExtensions = (T, vm) => {
        const starter = { heading: { levels: [1, 2, 3] }, link: false, codeBlock: { HTMLAttributes: { class: null } } };
        if (vm.collab) Object.assign(starter, { undoRedo: false, trailingNode: false });
        const list = [
            T.StarterKit.configure(starter),
            T.Link.configure({ openOnClick: false, autolink: true, linkOnPaste: true, defaultProtocol: "https",
                HTMLAttributes: { target: null, rel: null, class: null } }),
            T.Image.configure({ inline: false, allowBase64: false }),
            T.Placeholder.configure({ placeholder: () => vm.placeholder || "" }),
            T.Extension.create({
                name: "mRichTextKeys",
                priority: 1000,
                addKeyboardShortcuts() {
                    return {
                        "Mod-Enter": () => { vm.submit(); return true; },
                        "Mod-k": () => { vm.ask("link"); return true; },
                        Enter: () => {
                            if (vm.enter !== "submit" || vm.mention.open) return false;
                            vm.submit();
                            return true;
                        }
                    };
                }
            })
        ];
        if (!vm.light && T.Table && T.TableRow && T.TableCell && T.TableHeader) {
            list.push(T.Table.configure({ resizable: false }), T.TableRow, T.TableHeader, T.TableCell);
        }
        if (vm.collab) {
            list.push(T.Collaboration.configure({ document: vm.collab.doc, field: "default" }),
                T.CollaborationCaret.configure({ provider: { awareness: vm.collab.awareness }, user: vm.collab.user }));
        }
        if (vm.mentionUrl) {
            const Mention = T.Mention.extend({
                // the mention in the HTML: <span data-mention-id="id">@Label</span>, and nothing the safe cleaning drops
                addAttributes() {
                    return {
                        id: { default: null, parseHTML: (el) => el.getAttribute("data-mention-id"), renderHTML: (attrs) => ({ "data-mention-id": attrs.id }) },
                        label: { default: null, parseHTML: (el) => (el.textContent || "").replace(/^@/, ""), renderHTML: () => ({}) },
                        mentionSuggestionChar: { default: "@", parseHTML: () => "@", renderHTML: () => ({}) }
                    };
                },
                parseHTML() { return [{ tag: "span[data-mention-id]" }]; },
                renderHTML({ node }) { return ["span", { "data-mention-id": node.attrs.id }, "@" + (node.attrs.label || node.attrs.id || "")]; }
            });
            list.push(Mention.configure({
                suggestion: { char: "@", debounce: 150, items: ({ query, signal }) => vm.searchMentions(query, signal), render: () => vm.mentionRenderer() }
            }));
        }
        if (vm.recordUrl) {
            const RecordMention = T.Mention.extend({
                name: "recordMention",
                // a record link, not a person: <span data-record-entity="entity" data-record-id="id">#Label</span>
                addAttributes() {
                    return {
                        id: { default: null, parseHTML: (el) => el.getAttribute("data-record-id"), renderHTML: () => ({}) },
                        entity: { default: null, parseHTML: (el) => el.getAttribute("data-record-entity"), renderHTML: () => ({}) },
                        label: { default: null, parseHTML: (el) => (el.textContent || "").replace(/^#/, ""), renderHTML: () => ({}) },
                        mentionSuggestionChar: { default: "#", parseHTML: () => "#", renderHTML: () => ({}) }
                    };
                },
                parseHTML() { return [{ tag: "span[data-record-id]" }]; },
                renderHTML({ node }) {
                    const attrs = { "data-record-id": node.attrs.id };
                    if (node.attrs.entity) attrs["data-record-entity"] = node.attrs.entity;
                    return ["span", attrs, "#" + (node.attrs.label || node.attrs.id || "")];
                }
            });
            list.push(RecordMention.configure({
                suggestion: {
                    char: "#",
                    pluginKey: T.PluginKey ? new T.PluginKey("recordSuggestion") : undefined,
                    debounce: 150,
                    items: ({ query, signal }) => vm.searchRecords(query, signal),
                    render: () => vm.mentionRenderer(),
                    command: ({ editor, range, props }) => {
                        editor.chain().focus().insertContentAt(range, [
                            { type: "recordMention", attrs: { id: props.id, label: props.label, entity: props.entity || null } },
                            { type: "text", text: " " }
                        ]).run();
                    }
                }
            }));
        }
        return list;
    };

    // A rich-text editor with the m-* model contract (v-model or model-value, a name, the change tint and the form's field
    // errors inside an m-form, a hidden input for a form that reads the DOM): Tiptap from /libs/tiptap, loaded when the first
    // editor mounts. The value is HTML ("" when empty). light is the compact toolbar; enter="submit" makes Enter submit the
    // form (and emit submit) with Shift+Enter a line break; Ctrl+Enter always submits; mention-url is searched with term for
    // the @ list and record-url for the # list (only when that URL is set, on light and full). The plain-text toggle
    // (v-model:plain, a boolean) shows toPlain in the textarea and keeps the HTML in the model (fromPlainKeeping on each
    // edit, so a save while the toggle is on still stores HTML). Paste, drop and the full toolbar's file button upload an
    // image to /richTextImage and insert the returned address; a data: image is uploaded the same way. When the library
    // does not load, the field is the html editor of m-text-area, with a control that tries the editor again; a later
    // editor that does load starts the ones still waiting. collab ({doc, awareness, user: {name, color}}, from m-coedit)
    // makes the document a shared Yjs one: no content of its own, no model, no plain-text toggle, and a failure emits
    // failed (for m-coedit's host to show its own field) instead of the html editor.
    let richTextCount = 0;
    // one load of the library for the page; a failure clears it so the next try starts again. Yjs (libs/yjs, the global Yjs)
    // first: the Tiptap bundle reads Y and the awareness protocol from it, so a page has one copy of Yjs
    let tiptapLoad = null;
    const loadTiptap = () => tiptapLoad || (tiptapLoad = (root.Yjs ? Promise.resolve() : moqui.loadScript("/libs/yjs/yjs.min.js", null, () => !!root.Yjs))
        .then(() => (root.Tiptap ? null : moqui.loadScript("/libs/tiptap/tiptap.min.js", null, () => !!root.Tiptap)))
        .catch((error) => { tiptapLoad = null; throw error; }));
    // editors whose load or start failed, so a later success (or Try the editor again) can start them
    const failedRichTexts = [];
    const dropFailed = (vm) => {
        const index = failedRichTexts.indexOf(vm);
        if (index >= 0) failedRichTexts.splice(index, 1);
    };
    const rememberFailed = (vm) => { if (failedRichTexts.indexOf(vm) < 0) failedRichTexts.push(vm); };
    const wakeFailed = () => {
        failedRichTexts.slice().forEach((other) => {
            if (!other || other.unmountedNow || other.state !== "failed" || !root.Tiptap) return;
            other.state = "loading";
            other.$nextTick(() => {
                if (other.unmountedNow || other.state !== "loading" || !root.Tiptap) return;
                try {
                    other.start();
                    dropFailed(other);
                } catch (err) {
                    other.startFailed("the editor did not start, the html editor stands in: " + err);
                }
            });
        });
    };
    component("m-rich-text", {
        name: "mRichText",
        mixins: [fieldMixin, localValueMixin],
        props: { modelValue: String, name: String, id: String, label: String, form: String, disable: Boolean, readonly: Boolean, tooltip: String,
            light: Boolean, placeholder: String, rows: [String, Number], enter: { type: String, default: "newline" }, mentionUrl: String,
            mentionParameters: Object, recordUrl: String, recordParameters: Object, plain: Boolean, plainToggle: { type: Boolean, default: true }, autofocus: Boolean,
            collab: Object, aiOptOut: Boolean },
        emits: ["update:modelValue", "update:plain", "submit", "mention", "failed"],
        data() {
            richTextCount += 1;
            return { state: "loading", isPlain: this.plain, focused: false, plainFocused: false, htmlBeforePlain: "", plainText: "", aiOffInside: false,
                active: {}, blockLabel: "Paragraph", asking: null, askValue: "", proposal: null,
                mention: { open: false, items: [], index: 0, loading: false }, uid: "m-rich-text-" + richTextCount };
        },
        template:
            '<div class="m-rich-text" :class="{\'m-rich-text-light\': light, \'m-rich-text-focused\': focused}" :data-state="state">' +
                '<div v-if="state === \'failed\' && !collab">' +
                    '<div class="row items-center q-mb-xs"><q-btn dense flat no-caps icon="sym_o_refresh" :label="t(\'Try the editor again\')" @click="retryEditor"></q-btn></div>' +
                    '<m-text-area editor-type="html" :model-value="local" @update:model-value="onInput" :name="name" :id="id"' +
                        ' :label="label" :form="form" :disable="disable" :readonly="readonly" :tooltip="tooltip"></m-text-area>' +
                '</div>' +
                '<template v-else>' +
                    '<div v-if="label" class="text-caption m-muted m-rich-text-label">{{label}}</div>' +
                    '<div class="m-rich-text-box" :class="[bg ? \'bg-\' + bg : \'\', errorAttrs.error ? \'m-rich-text-error\' : \'\']">' +
                        '<div v-if="!readonly" class="m-rich-text-toolbar row items-center">' +
                            '<template v-for="button in buttons" :key="button.key">' +
                                '<q-separator v-if="button.separator" vertical class="q-mx-xs"></q-separator>' +
                                '<q-btn-dropdown v-else-if="button.key === \'block\'" flat dense no-caps size="sm" :label="t(blockLabel)" :disable="!editable || isPlain"' +
                                        ' class="m-rich-text-block" content-class="m-rich-text-menu">' +
                                    '<q-list dense>' +
                                        '<q-item v-for="block in blocks" :key="block.key" clickable v-close-popup @click="run(block.key)" :active="blockLabel === block.label">' +
                                            '<q-item-section>{{t(block.label)}}</q-item-section></q-item>' +
                                    '</q-list>' +
                                '</q-btn-dropdown>' +
                                '<q-btn-dropdown v-else-if="button.key === \'table\'" flat dense size="sm" icon="sym_o_table" :disable="!editable || isPlain"' +
                                        ' class="m-rich-text-table" content-class="m-rich-text-menu" :aria-label="t(\'Table\')" @mousedown.prevent>' +
                                    '<q-list dense>' +
                                        '<q-item v-for="item in tableItems" :key="item.key" clickable v-close-popup @click="run(item.key)">' +
                                            '<q-item-section>{{t(item.label)}}</q-item-section></q-item>' +
                                    '</q-list>' +
                                '</q-btn-dropdown>' +
                                '<q-btn v-else flat dense size="sm" :icon="button.icon" :data-command="button.key" :aria-label="t(button.label)"' +
                                        ' :color="(button.key === \'plain\' ? isPlain : active[button.key]) ? \'primary\' : undefined"' +
                                        ' :class="{\'m-rich-text-on\': button.key === \'plain\' ? isPlain : active[button.key]}"' +
                                        ' :disable="button.key === \'plain\' ? (disable || state !== \'ready\') : (!editable || isPlain)" @mousedown.prevent @click="run(button.key)">' +
                                    '<q-tooltip>{{t(button.label)}}</q-tooltip></q-btn>' +
                            '</template>' +
                            // Assist's text actions (moqui.assist, js/WebrootAssist.js): a proposal below, applied only by a click
                            '<q-btn-dropdown v-if="textActions.length" flat dense size="sm" icon="sym_o_auto_awesome" :disable="!canEdit || (state !== \'ready\' && !isPlain)"' +
                                    ' class="m-rich-text-assist" content-class="m-rich-text-menu" data-assist-text-actions :aria-label="assistLabel" @mousedown.prevent>' +
                                '<q-list dense><q-item v-for="item in textActions" :key="item.key" clickable v-close-popup :data-assist-text-action="item.key" @click="textAction(item)">' +
                                    '<q-item-section>{{item.label}}</q-item-section></q-item></q-list>' +
                            '</q-btn-dropdown>' +
                        '</div>' +
                        '<input ref="imageFile" type="file" accept="image/png,image/gif,image/jpeg,image/webp" style="display:none" @change="onImageFile">' +
                        '<div v-if="asking" class="m-rich-text-ask row items-center no-wrap q-px-sm q-py-xs q-gutter-x-xs">' +
                            '<q-input ref="askInput" dense outlined hide-bottom-space class="col" v-model="askValue" :placeholder="asking === \'image\' ? \'https://\u2026/picture.png\' : \'https://\u2026\'"' +
                                ' :aria-label="t(asking === \'image\' ? \'Image address\' : \'Link address\')" @keydown.enter.prevent="applyAsk" @keydown.esc.prevent.stop="asking = null"></q-input>' +
                            '<q-btn v-if="asking === \'image\'" dense flat no-caps icon="sym_o_upload" :label="t(\'File\')" @click="pickImage"></q-btn>' +
                            '<q-btn dense unelevated no-caps class="m-btn-tonal" :label="t(\'Apply\')" @click="applyAsk"></q-btn>' +
                            '<q-btn v-if="asking === \'link\' && active.link" dense flat no-caps :label="t(\'Remove\')" @click="removeLink"></q-btn>' +
                            '<q-btn dense flat round size="sm" icon="sym_o_close" :aria-label="t(\'Close\')" @click="asking = null"></q-btn>' +
                        '</div>' +
                        '<div v-if="proposal" class="m-rich-text-proposal q-px-sm q-py-xs" data-assist-text-proposal :data-state="proposal.state" :data-action="proposal.key">' +
                            '<div v-if="proposal.state === \'loading\'" class="row items-center text-caption m-muted"><q-spinner-dots size="16px" class="q-mr-xs"></q-spinner-dots>{{proposal.label}}</div>' +
                            '<div v-else-if="proposal.state === \'failed\'" class="text-caption text-negative">{{proposal.error}}</div>' +
                            '<div v-else class="m-rich-text-proposal-text">{{proposal.text}}</div>' +
                            '<div class="row q-gutter-x-xs q-mt-xs">' +
                                '<template v-if="proposal.state === \'ready\'"><q-btn dense unelevated no-caps color="primary" :label="proposal.labels.replace" data-assist-text-apply="replace" @click="useProposal(\'replace\')"></q-btn>' +
                                    '<q-btn dense flat no-caps :label="proposal.labels.insertBelow" data-assist-text-apply="insert" @click="useProposal(\'insert\')"></q-btn></template>' +
                                '<q-btn dense flat no-caps :label="proposal.labels.discard" data-assist-text-apply="discard" @click="proposal = null"></q-btn>' +
                                // a Translate's language: the user's own first (bootstrap features.languages), then Translate again
                                '<template v-if="proposal.key === \'translate\' && proposal.languages.length"><q-space></q-space>' +
                                    '<q-select dense options-dense borderless emit-value map-options style="min-width: 9em" v-model="proposal.language" :options="proposal.languages"' +
                                        ' option-value="code" option-label="name" :aria-label="proposal.labels.language" data-assist-text-language></q-select>' +
                                    '<q-btn dense flat no-caps :label="proposal.labels.translateAgain" :disable="proposal.state === \'loading\'" data-assist-text-apply="again" @click="translateAgain"></q-btn></template>' +
                            '</div>' +
                        '</div>' +
                        '<textarea v-if="isPlain" ref="plainArea" :id="id ? id + \'_plain\' : null" class="m-rich-text-plain" :style="{minHeight: minHeight}" :value="plainText"' +
                            ' :readonly="readonly" :disabled="disable" @input="onPlainInput($event.target.value)" @keydown="plainKey"' +
                            ' @focus="plainFocused = true; focused = true" @blur="plainFocused = false; focused = false"></textarea>' +
                        '<div v-show="!isPlain" ref="content" class="m-rich-text-content" :style="{minHeight: minHeight}" @click="focusEnd"></div>' +
                        '<div v-if="state === \'loading\'" class="m-rich-text-loading m-muted text-caption q-px-sm">{{t(\'Loading the editor\')}}</div>' +
                    '</div>' +
                    '<div v-if="errorAttrs.error" class="text-negative text-caption q-px-sm">{{errorAttrs.errorMessage}}</div>' +
                    '<input type="hidden" :name="name" :value="local" :form="form">' +
                    '<teleport to="body">' +
                        '<div v-show="mention.open" ref="mentionMenu" class="m-rich-text-mentions" :id="uid + \'-mentions\'" role="listbox">' +
                            '<q-list dense>' +
                                '<q-item v-for="(item, index) in mention.items" :key="item.id" clickable :active="index === mention.index" role="option"' +
                                        ' :aria-selected="index === mention.index" @mousedown.prevent @click="pickMention(index)">' +
                                    '<q-item-section avatar class="m-rich-text-mention-avatar"><m-avatar :name="item.label" :image="item.image" size="22px"></m-avatar></q-item-section>' +
                                    '<q-item-section>{{item.label}}</q-item-section>' +
                                '</q-item>' +
                                '<q-item v-if="!mention.items.length"><q-item-section class="m-muted">{{t(mention.loading ? \'Searching\' : \'No matches\')}}</q-item-section></q-item>' +
                            '</q-list>' +
                        '</div>' +
                    '</teleport>' +
                '</template>' +
            '</div>',
        computed: {
            buttons() { return moqui.richText.toolbar(this.light, this.plainToggle && !this.light && !this.collab); },
            blocks() { return [{ key: "paragraph", label: "Paragraph" }, { key: "h1", label: "Heading 1" }, { key: "h2", label: "Heading 2" }, { key: "h3", label: "Heading 3" }]; },
            tableItems() { return [{ key: "insertTable", label: "Insert table" }, { key: "addRowAfter", label: "Add row" }, { key: "addColumnAfter", label: "Add column" },
                { key: "deleteRow", label: "Delete row" }, { key: "deleteColumn", label: "Delete column" }, { key: "deleteTable", label: "Delete table" }]; },
            canEdit() { return !this.disable && !this.readonly; },
            editable() { return this.state === "ready" && this.canEdit; },
            // Assist's text actions when the server offers them (bootstrap.features.textActions), never on a shared document, nor on
            // a field opted out of AI: the ai-opt-out prop, or inside a [data-ai-opt-out] field, section or screen (design-people PE-21)
            aiOff() { return this.aiOptOut || this.aiOffInside; },
            textActions() { const assist = moqui.assist; return assist && assist.textActionsOn && !this.collab && !this.aiOff && assist.textActionsOn() ? assist.textActionList() : []; },
            assistLabel() { return moqui.assist ? moqui.assist.labels.textActions : "Assist"; },
            minHeight() {
                const rows = parseInt(this.rows, 10) || (this.light ? 2 : 6);
                return (Math.max(rows, this.light ? 1 : 2) * 1.5 + 0.6) + "em";
            }
        },
        watch: {
            modelValue(value) {
                if (this.collab) return;
                if (this.isPlain) {
                    // the textarea is the plain text; do not rewrite it from the model while it is focused
                    if (this.plainFocused) return;
                    const html = value || "";
                    const kept = moqui.richText.fromPlainKeeping(this.plainText, this.htmlBeforePlain);
                    if (html !== kept && html !== moqui.richText.value(kept)) {
                        this.htmlBeforePlain = html;
                        this.plainText = moqui.richText.toPlain(html);
                    }
                    return;
                }
                const editor = this.editor;
                if (!editor) return;
                if ((value || "") !== moqui.richText.value(editor.getHTML())) editor.commands.setContent(moqui.richText.toHtml(value), { emitUpdate: false });
            },
            plain(value) { if (value !== this.isPlain) this.togglePlain(); },
            label(value) {
                const editor = this.editor;
                if (!editor || editor.isDestroyed) return;
                // The visible label may change without remounting (for example, a chat room is renamed).
                // Update its accessible name without replacing the editor, selection or event handlers.
                const props = editor.options.editorProps;
                const attributes = Object.assign({}, props.attributes);
                if (value) attributes["aria-label"] = value;
                else delete attributes["aria-label"];
                editor.setOptions({ editorProps: Object.assign({}, props, { attributes }) });
            },
            canEdit(value) { if (this.editor) this.editor.setEditable(value); }
        },
        methods: {
            t(text) { return moqui.t(text); },
            start() {
                const T = root.Tiptap;
                if (this.editor) { this.editor.destroy(); this.editor = null; }
                const vm = this;
                this.editor = markRaw(new T.Editor({
                    element: this.$refs.content,
                    extensions: richTextExtensions(T, this),
                    // a shared document starts empty and takes the server's content through Yjs
                    content: this.collab ? "" : moqui.richText.toHtml(this.local),
                    editable: this.canEdit,
                    autofocus: this.autofocus ? "end" : false,
                    editorProps: {
                        attributes: Object.assign({ class: "m-rich-text-editor", role: "textbox", "aria-multiline": "true" },
                            this.id ? { id: this.id } : {}, this.label ? { "aria-label": this.label } : {}),
                        handlePaste(_view, event) {
                            if (!vm.takeImages(event.clipboardData)) return false;
                            event.preventDefault();
                            return true;
                        },
                        handleDrop(_view, event) {
                            if (!vm.takeImages(event.dataTransfer)) return false;
                            event.preventDefault();
                            return true;
                        }
                    },
                    onUpdate: ({ editor }) => {
                        if (this.isPlain || this.collab) return;
                        const html = moqui.richText.value(editor.getHTML());
                        if (html !== (this.local || "")) this.onInput(html);
                    },
                    onTransaction: () => this.readActive(),
                    onFocus: () => { this.focused = true; },
                    onBlur: () => { this.focused = false; }
                }));
                this.state = "ready";
                this.readActive();
            },
            readActive() {
                const editor = this.editor;
                if (!editor) return;
                const active = {};
                ["bold", "italic", "strike", "code", "link", "bulletList", "orderedList", "codeBlock", "blockquote"].forEach((name) => { active[name] = editor.isActive(name); });
                this.active = active;
                const level = [1, 2, 3].find((n) => editor.isActive("heading", { level: n }));
                this.blockLabel = level ? "Heading " + level : "Paragraph";
            },
            run(key) {
                const editor = this.editor;
                if (key === "plain") { this.togglePlain(); return; }
                if (!editor || !this.editable || this.isPlain) return;
                if (key === "link" || key === "image") { this.ask(key); return; }
                const chain = editor.chain().focus();
                const commands = {
                    bold: () => chain.toggleBold(), italic: () => chain.toggleItalic(), strike: () => chain.toggleStrike(), code: () => chain.toggleCode(),
                    bulletList: () => chain.toggleBulletList(), orderedList: () => chain.toggleOrderedList(), codeBlock: () => chain.toggleCodeBlock(),
                    blockquote: () => chain.toggleBlockquote(), undo: () => chain.undo(), redo: () => chain.redo(), paragraph: () => chain.setParagraph(),
                    h1: () => chain.toggleHeading({ level: 1 }), h2: () => chain.toggleHeading({ level: 2 }), h3: () => chain.toggleHeading({ level: 3 }),
                    insertTable: () => chain.insertTable({ rows: 3, cols: 3, withHeaderRow: true }), addRowAfter: () => chain.addRowAfter(),
                    addColumnAfter: () => chain.addColumnAfter(), deleteRow: () => chain.deleteRow(), deleteColumn: () => chain.deleteColumn(),
                    deleteTable: () => chain.deleteTable()
                };
                if (commands[key]) commands[key]().run();
            },
            // An Assist text action on the selection, or the whole field without one, as plain text: the proposal is shown under the
            // toolbar and applied (moqui.assist.proposalEdit, applyTextProposal) only by Replace or Insert below.
            textAction(item) {
                const assist = moqui.assist;
                const editor = this.editor;
                if (!assist || this.aiOff) return;
                let source;
                if (this.isPlain) {
                    const area = this.$refs.plainArea;
                    const from = area ? area.selectionStart : 0;
                    const to = area ? area.selectionEnd : 0;
                    source = { selected: to > from, from, to, text: to > from ? this.plainText.slice(from, to) : this.plainText };
                } else if (editor) {
                    const sel = editor.state.selection;
                    source = { selected: !sel.empty, from: sel.from, to: sel.to, text: sel.empty ? moqui.richText.toPlain(this.local) : editor.state.doc.textBetween(sel.from, sel.to, "\n\n") };
                } else return;
                const languages = item.key === "translate" && assist.textLanguages ? assist.textLanguages() : [];
                const labels = assist.namedLabels ? assist.namedLabels() : assist.labels;
                this.proposal = { token: "", key: item.key, state: "loading", label: labels.proposing, source, plain: this.isPlain, text: "",
                    error: "", labels, languages, language: languages.length ? languages[0].code : "" };
                this.runProposal();
            },
            // The proposal's action on the text it was asked for (its source, whatever the selection is now), in the language
            // picked for a Translate; a later run replaces an earlier one's answer.
            runProposal() {
                const assist = moqui.assist;
                const proposal = this.proposal;
                if (!assist || !proposal) return;
                const labels = proposal.labels;
                const token = assist.newId("t-");
                Object.assign(proposal, { token, state: "loading", label: labels.proposing, error: "" });
                const mine = () => this.proposal && this.proposal.token === token;
                const options = { field: this.label };
                if (proposal.key === "translate" && proposal.language) options.language = proposal.language;
                assist.runTextAction(proposal.key, proposal.source.text, options).then((json) => {
                    if (mine()) Object.assign(this.proposal, { state: "ready", text: String(json.text || "") });
                }, (err) => { if (mine()) Object.assign(this.proposal, { state: "failed", error: (err && err.errors) || labels.errorTitle }); });
            },
            translateAgain() { this.runProposal(); },
            useProposal(mode) {
                const proposal = this.proposal;
                this.proposal = null;
                const assist = moqui.assist;
                if (!proposal || proposal.state !== "ready" || !assist) return;
                if (this.isPlain) { if (proposal.plain) this.onPlainInput(assist.applyTextProposal(this.plainText, proposal.source, proposal.text, mode)); return; }
                const editor = this.editor;
                if (!editor || !this.editable || proposal.plain) return;
                const doc = editor.state.doc;
                const src = proposal.source;
                const current = src.selected && src.to <= doc.content.size ? doc.textBetween(src.from, src.to, "\n\n") : null;
                const edit = assist.proposalEdit(src, proposal.text, mode, current);
                if (!edit.content) return;
                const chain = editor.chain().focus();
                if (edit.kind === "range") chain.insertContentAt({ from: edit.from, to: edit.to }, edit.content).run();
                else if (edit.kind === "all") chain.setContent(edit.content).run();
                else {
                    // below the block the selection ends in, else below the whole text
                    const end = doc.content.size;
                    const at = edit.kind === "after" ? (() => { const pos = doc.resolve(Math.min(edit.pos, end)); return pos.depth ? pos.after(1) : end; })() : end;
                    chain.insertContentAt(at, edit.content).run();
                }
            },
            // the address of a link or an image, asked in a line under the toolbar
            ask(kind) {
                if (!this.editor || !this.editable) return;
                this.asking = kind;
                this.askValue = kind === "link" ? (this.editor.getAttributes("link").href || "") : "";
                this.$nextTick(() => { if (this.$refs.askInput) this.$refs.askInput.focus(); });
            },
            applyAsk() {
                const editor = this.editor;
                const kind = this.asking;
                this.asking = null;
                if (!editor) return;
                const value = this.askValue.trim();
                if (kind === "image") {
                    // the server keeps an outside image in public text (a page, a mail) and takes it out of app text
                    // (allow-html="app", SEC-CLI-82)
                    if (/^(https?:)?\/\//i.test(value) || value.startsWith("/")) editor.chain().focus().setImage({ src: value }).run();
                    else if (value) moqui.notifyMessages(null, this.t("An image address starts with https:// or /"));
                    return;
                }
                const href = moqui.richText.linkHref(value);
                if (!href) { this.removeLink(); return; }
                if (editor.state.selection.empty && !editor.isActive("link")) {
                    editor.chain().focus().insertContent({ type: "text", text: value, marks: [{ type: "link", attrs: { href } }] }).run();
                } else editor.chain().focus().extendMarkRange("link").setLink({ href }).run();
            },
            removeLink() {
                this.asking = null;
                if (this.editor) this.editor.chain().focus().extendMarkRange("link").unsetLink().run();
            },
            togglePlain() {
                const editor = this.editor;
                if (!this.isPlain) {
                    this.htmlBeforePlain = this.local || "";
                    this.plainText = moqui.richText.toPlain(this.local);
                    this.isPlain = true;
                } else {
                    const html = moqui.richText.fromPlainKeeping(this.plainText, this.htmlBeforePlain);
                    this.isPlain = false;
                    if (editor) {
                        editor.commands.setContent(html, { emitUpdate: false });
                        this.onInput(moqui.richText.value(editor.getHTML()));
                    } else this.onInput(moqui.richText.value(html));
                }
                this.$emit("update:plain", this.isPlain);
            },
            // each edit writes the kept HTML into the model; the textarea stays the plain text
            onPlainInput(value) {
                this.plainText = value;
                this.onInput(moqui.richText.value(moqui.richText.fromPlainKeeping(value, this.htmlBeforePlain)));
            },
            // the plain string on screen, for a mail part; the model stays the HTML
            plainValue() { return this.isPlain ? this.plainText : moqui.richText.toPlain(this.local); },
            pickImage() { if (this.$refs.imageFile) this.$refs.imageFile.click(); },
            onImageFile(event) {
                const file = event.target.files && event.target.files[0];
                event.target.value = "";
                this.asking = null;
                if (file) this.uploadImage(file);
            },
            // paste or drop of an image file, or a data: image, uploads and inserts nothing of the original
            takeImages(data) {
                if (!data || !this.editable || this.isPlain) return false;
                const files = [];
                const list = data.files || [];
                for (let i = 0; i < list.length; i++) if (list[i] && /^image\//i.test(list[i].type || "")) files.push(list[i]);
                if (!files.length && data.items) {
                    for (let i = 0; i < data.items.length; i++) {
                        const item = data.items[i];
                        if (item.kind === "file" && /^image\//i.test(item.type || "")) {
                            const file = item.getAsFile && item.getAsFile();
                            if (file) files.push(file);
                        }
                    }
                }
                if (!files.length) {
                    const html = data.getData ? (data.getData("text/html") || "") : "";
                    const match = /src\s*=\s*["'](data:image\/[a-z0-9.+-]+;base64,[a-z0-9+/=\s]+)["']/i.exec(html);
                    const text = !match && data.getData ? String(data.getData("text/plain") || "").trim() : "";
                    const url = match ? match[1] : (/^data:image\/[a-z0-9.+-]+;base64,/i.test(text) ? text : "");
                    const file = url ? this.fileFromDataUrl(url) : null;
                    if (file) files.push(file);
                }
                if (!files.length) return false;
                files.forEach((file) => this.uploadImage(file));
                return true;
            },
            fileFromDataUrl(url) {
                const match = /^data:(image\/[a-z0-9.+-]+);base64,([a-z0-9+/=\s]+)$/i.exec(String(url || "").replace(/\s/g, ""));
                if (!match || typeof root.atob !== "function") return null;
                let binary;
                try { binary = root.atob(match[2]); } catch (err) { return null; }
                const bytes = new Uint8Array(binary.length);
                for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
                const subtype = match[1].slice(6).toLowerCase();
                const ext = subtype === "jpeg" ? "jpg" : subtype === "svg+xml" ? "svg" : (subtype.replace(/[^a-z0-9]/g, "") || "img");
                try { return new File([bytes], "image." + ext, { type: match[1].toLowerCase() }); } catch (err) { return null; }
            },
            uploadImage(file) {
                if (!file || !this.editor) { moqui.notifyMessages(null, this.t("The image was not saved")); return; }
                const body = new FormData();
                body.append("contentFile", file, file.name || "image.png");
                const alt = file.name || "";
                moqui.request("/richTextImage", { method: "POST", params: body }).then((result) => {
                    const url = result.json && result.json.url;
                    if (!url || !this.editor) { moqui.notifyMessages(null, this.t("The image was not saved")); return; }
                    this.editor.chain().focus().setImage({ src: url, alt: alt }).run();
                }, () => { moqui.notifyMessages(null, this.t("The image was not saved")); });
            },
            // the load or the start failed: the html editor stands in and waits for a later success, or with collab the host
            // is told (failed) and shows its own field
            startFailed(message) {
                this.state = "failed";
                if (this.collab) {
                    console.error("m-rich-text: " + message.replace(/, the html editor stands in/, ""));
                    this.$emit("failed", message);
                    return;
                }
                console.error("m-rich-text: " + message);
                rememberFailed(this);
            },
            retryEditor() {
                this.state = "loading";
                this.$nextTick(() => {
                    loadTiptap().then(() => {
                        if (this.unmountedNow) return;
                        try {
                            this.start();
                            dropFailed(this);
                            wakeFailed();
                        } catch (err) {
                            this.startFailed("the editor did not start, the html editor stands in: " + err);
                        }
                    }, (err) => {
                        if (this.unmountedNow) return;
                        this.startFailed("Tiptap did not load, the html editor stands in: " + err);
                    });
                });
            },
            plainKey(event) {
                if (event.key !== "Enter" || event.isComposing) return;
                if (event.ctrlKey || event.metaKey || (this.enter === "submit" && !event.shiftKey)) { event.preventDefault(); this.submit(); }
            },
            focusEnd(event) {
                if (this.editor && event.target === this.$refs.content) this.editor.commands.focus("end");
            },
            // Enter (with enter="submit") or Ctrl+Enter: the submit event, and the form's submit inside an m-form
            submit() {
                this.$emit("submit", this.local);
                if (this.mForm && this.mForm.submitForm) this.mForm.submitForm();
            },
            searchMentions(query, signal) {
                if (!this.mentionUrl) return Promise.resolve([]);
                const params = Object.assign({}, this.mentionParameters, { term: query || "" });
                return moqui.request(this.mentionUrl, { params, signal }).then((result) => moqui.richText.mentionItems(result.json),
                    (err) => {
                        if (!err || !err.aborted) console.info("m-rich-text: the mention search " + this.mentionUrl + " failed, status " + (err && err.status));
                        return [];
                    });
            },
            searchRecords(query, signal) {
                if (!this.recordUrl) return Promise.resolve([]);
                const params = Object.assign({}, this.recordParameters, { term: query || "" });
                return moqui.request(this.recordUrl, { params, signal }).then((result) => moqui.richText.mentionItems(result.json),
                    (err) => {
                        if (!err || !err.aborted) console.info("m-rich-text: the record search " + this.recordUrl + " failed, status " + (err && err.status));
                        return [];
                    });
            },
            // the renderer of the suggestion plugin: the list is this component's (teleported to the body), placed by the plugin
            mentionRenderer() {
                const vm = this;
                const show = (props) => {
                    vm.mentionProps = props;
                    vm.mention.items = props.items || [];
                    vm.mention.loading = !!props.loading;
                    if (vm.mention.index >= vm.mention.items.length) vm.mention.index = 0;
                };
                return {
                    onStart(props) {
                        show(props);
                        vm.mention.index = 0;
                        vm.mention.open = true;
                        vm.$nextTick(() => {
                            if (!vm.mention.open) return;
                            if (vm.mentionUnmount) vm.mentionUnmount();
                            vm.mentionUnmount = vm.$refs.mentionMenu && props.mount ? props.mount(vm.$refs.mentionMenu) : null;
                        });
                    },
                    onUpdate: show,
                    onKeyDown({ event }) {
                        if (!vm.mention.open) return false;
                        const count = vm.mention.items.length;
                        if (event.key === "ArrowDown" && count) { vm.mention.index = (vm.mention.index + 1) % count; return true; }
                        if (event.key === "ArrowUp" && count) { vm.mention.index = (vm.mention.index + count - 1) % count; return true; }
                        if ((event.key === "Enter" || event.key === "Tab") && count) { vm.pickMention(vm.mention.index); return true; }
                        return false;
                    },
                    onExit() {
                        vm.mention.open = false;
                        vm.mentionProps = null;
                        if (vm.mentionUnmount) { vm.mentionUnmount(); vm.mentionUnmount = null; }
                    }
                };
            },
            pickMention(index) {
                const item = this.mention.items[index];
                if (!item || !this.mentionProps) return;
                const picked = { id: item.id, label: item.label };
                if (item.entity) picked.entity = item.entity;
                this.mentionProps.command(picked);
                this.$emit("mention", item);
            }
        },
        created() {
            if (this.isPlain) {
                this.htmlBeforePlain = this.local || "";
                this.plainText = moqui.richText.toPlain(this.local);
            }
        },
        mounted() {
            this.aiOffInside = !!(this.$el && this.$el.closest && this.$el.closest("[data-ai-opt-out]"));
            loadTiptap().then(() => {
                if (this.unmountedNow) return;
                try {
                    this.start();
                    dropFailed(this);
                    wakeFailed();
                } catch (err) {
                    this.startFailed("the editor did not start, the html editor stands in: " + err);
                }
            }, (err) => {
                if (this.unmountedNow) return;
                this.startFailed("Tiptap did not load, the html editor stands in: " + err);
            });
        },
        beforeUnmount() {
            this.unmountedNow = true;
            dropFailed(this);
            if (this.mentionUnmount) { this.mentionUnmount(); this.mentionUnmount = null; }
            if (this.editor) { this.editor.destroy(); this.editor = null; }
        }
    });

    /* ========== collaborative editing: m-coedit (Yjs over the notification socket) ========== */

    // The pure part of m-coedit, tested in test/client/pages/WebrootVue.qvt.coedit.page.js with a fake notification client: base64 of
    // the binary Yjs updates (btoa in a browser, Buffer where there is none), the caret color of a user, and the provider,
    // the protocol of docs/ui/Qvt-Client.md (Collaborative editing) between a Y.Doc and its Awareness and the socket.
    const coeditColors = ["#1e88e5", "#e53935", "#43a047", "#8e24aa", "#fb8c00", "#00897b", "#d81b60", "#3949ab", "#6d4c41",
        "#00acc1", "#7cb342", "#f4511e"];
    moqui.coedit = {
        toBase64(bytes) {
            if (typeof root.btoa !== "function") return Buffer.from(bytes).toString("base64");
            let binary = "";
            for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
            return root.btoa(binary);
        },
        fromBase64(text) {
            if (typeof root.atob !== "function") return new Uint8Array(Buffer.from(String(text || ""), "base64"));
            const binary = root.atob(String(text || ""));
            const bytes = new Uint8Array(binary.length);
            for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
            return bytes;
        },
        // Another editor's awareness user as an editor may show it, a new object of these fields only (nothing of the
        // peer's object is copied, not its prototype from a JSON __proto__ key): the name of its peer frame (the server's,
        // not its own claim; "" until the peer is known), and its color and colorLight when they are its own #rrggbb or
        // #rrggbbaa, else the color of its user id (and no colorLight).
        cleanUser(user, peer, id) {
            const own = (name) => (user && typeof user === "object" && Object.prototype.hasOwnProperty.call(user, name) ? user[name] : undefined);
            const valid = (value) => typeof value === "string" && moqui.coedit.COLOR.test(value);
            const out = { name: peer ? String(peer.name || peer.userId || "") : "",
                color: valid(own("color")) ? own("color") : moqui.coedit.userColor(peer ? peer.userId || peer.name : id) };
            if (valid(own("colorLight"))) out.colorLight = own("colorLight");
            return out;
        },
        // An awareness update (y-protocols: a count, then per client its id, clock and state JSON, as lib0 varUints and
        // varStrings) with only the entries of client `allowed`: a peer's frame changes its own state, never another's.
        // null when it holds none of them, or does not read as an update.
        ownAwareness(bytes, allowed) {
            let at = 0;
            const uint = () => {
                let value = 0, shift = 0;
                for (;;) {
                    if (at >= bytes.length || shift > 49) throw new Error("not an awareness update");
                    const byte = bytes[at++];
                    value += (byte & 0x7f) * Math.pow(2, shift);
                    shift += 7;
                    if (byte < 0x80) return value;
                }
            };
            const put = (out, value) => {
                while (value >= 0x80) { out.push((value % 0x80) | 0x80); value = Math.floor(value / 0x80); }
                out.push(value);
            };
            try {
                const count = uint();
                const kept = [];
                for (let i = 0; i < count; i++) {
                    const id = uint(), clock = uint(), length = uint();
                    if (at + length > bytes.length) throw new Error("not an awareness update");
                    const state = bytes.subarray(at, at + length);
                    at += length;
                    if (allowed !== null && allowed !== undefined && id === allowed) kept.push([id, clock, state]);
                }
                if (!kept.length) return null;
                const out = [];
                put(out, kept.length);
                for (const [id, clock, state] of kept) {
                    put(out, id);
                    put(out, clock);
                    put(out, state.length);
                    for (const byte of state) out.push(byte);
                }
                return new Uint8Array(out);
            } catch (err) {
                return null;
            }
        },
        COLOR: /^#[0-9a-f]{6}([0-9a-f]{2})?$/i,
        // a color for a user id (or a name), the same each time; #rrggbb, the only form the caret extension takes
        userColor(id) {
            let hash = 0;
            for (const ch of String(id || "")) hash = (hash * 31 + ch.codePointAt(0)) >>> 0;
            return coeditColors[hash % coeditColors.length];
        }
    };

    // One editor's side of a shared document. options: client (a moqui.NotificationClient: send, registerListener, onState,
    // isOpen), docKey, doc (a Y.Doc), awareness (an Awareness of it), lib (the Yjs global, or Tiptap's, which re-exports it:
    // Y and the awareness functions),
    // onStatus({state, peers, pending}), onAccess(canEdit, message), onSaved(message), onFallback({reason, code, message,
    // joined}), rejoin (false, for a document the server seeds again when its room closes, such as a Dev AIDE file: a
    // join answered with another room seed than the first, `seed` of the joined frame, falls back (410) instead of
    // merging this doc into it, for the owner to start a new doc; an error that keeps the room joins again as always),
    // batchMs. joinedInfo is the last join's {seed, hash} (a file's room: the hash of the file it was seeded from).
    // (50: local updates in that time go as one message), joinTimeoutMs (20 s: a join no one answers on an open socket is a
    // fallback). A remote update is applied with the provider as its origin, so it is not sent back. Each open of the socket
    // joins again with the state vector, so what was edited offline merges; an update sent and not acknowledged before a
    // close is in that exchange too.
    class CoeditProvider {
        constructor(options) {
            this.options = options;
            this.client = options.client;
            this.doc = options.doc;
            this.awareness = options.awareness;
            this.lib = options.lib;
            this.docKey = options.docKey;
            this.clientId = options.clientId || "c" + Math.random().toString(36).slice(2, 10) + Date.now().toString(36);
            this.batchMs = options.batchMs === undefined ? 50 : options.batchMs;
            this.joined = false;
            this.joinedOnce = false;
            this.wasOpen = false;
            this.canEdit = false;
            this.failed = null;
            this.destroyed = false;
            this.peers = [];
            this.unacked = new Set();
            this.nextId = 0;
            this.queue = [];
            this.retries = 0;
            this.lastStatus = "";
            this.onMessage = (message) => this.receive(message);
            this.onDocUpdate = (update, origin) => {
                if (origin === this || this.destroyed) return;
                this.queue.push(update);
                if (!this.batchTimer) this.batchTimer = setTimeout(() => this.flush(), this.batchMs);
                this.tell();
            };
            // the others' states as received, before an editor reads them: each one's name is the server's (its peer
            // frame), its colors only #rrggbb or #rrggbbaa, so a caret's style takes nothing else (registered here, ahead
            // of the editor's own listener)
            this.onAwarenessChange = (changes, origin) => {
                if (origin !== this || this.destroyed) return;
                this.cleanStates([].concat(changes.added, changes.updated));
            };
            this.awareness.on("change", this.onAwarenessChange);
            // the local state changed (a caret, the user; the Awareness renews it every 15 s): sent once per batch
            this.onAwarenessUpdate = (changes, origin) => {
                if (origin === this || this.destroyed) return;
                const own = this.awareness.clientID;
                if (![].concat(changes.added, changes.updated, changes.removed).includes(own)) return;
                if (!this.awarenessTimer) this.awarenessTimer = setTimeout(() => { this.awarenessTimer = null; this.sendAwareness(); }, this.batchMs);
            };
        }
        start() {
            this.listenerOff = this.client.registerListener("collab:" + this.docKey, this.onMessage);
            this.stateOff = this.client.onState((state) => { if (state === "open") this.join(); else this.closed(); });
            this.doc.on("update", this.onDocUpdate);
            this.awareness.on("update", this.onAwarenessUpdate);
            if (this.client.isOpen()) this.join();
            else this.tell();
        }
        send(message) { this.client.send(Object.assign({ doc: this.docKey, client: this.clientId }, message)); }
        cleanStates(ids) {
            const states = this.awareness.getStates();
            for (const id of ids) {
                if (id === this.awareness.clientID) continue;
                const state = states.get(id);
                if (!state || typeof state !== "object") continue;
                state.user = moqui.coedit.cleanUser(state.user, this.peers.find((peer) => peer.awareness === id), id);
            }
        }
        join() {
            if (this.destroyed || this.failed) return;
            this.joined = false;
            this.wasOpen = true;
            this.unacked.clear();
            this.dropQueue();
            this.send({ collab: "join", awareness: this.doc.clientID, sv: moqui.coedit.toBase64(this.lib.Y.encodeStateVector(this.doc)) });
            clearTimeout(this.joinTimer);
            this.joinTimer = setTimeout(() => {
                if (!this.joined && !this.destroyed && this.client.isOpen()) this.fail("timeout", null, "no answer to the join");
            }, this.options.joinTimeoutMs || 20000);
            this.tell();
        }
        // the socket closed: the others' carets go, and what is sent from here on waits for the next join's exchange
        closed() {
            if (this.destroyed) return;
            this.joined = false;
            this.unacked.clear();
            this.dropQueue();
            clearTimeout(this.joinTimer);
            const others = Array.from(this.awareness.getStates().keys()).filter((id) => id !== this.awareness.clientID);
            if (others.length) this.lib.removeAwarenessStates(this.awareness, others, this);
            this.peers = [];
            this.tell();
        }
        dropQueue() {
            clearTimeout(this.batchTimer);
            this.batchTimer = null;
            this.queue = [];
        }
        // the local updates of the batch as one message; nothing while not joined (the join's exchange carries them)
        flush() {
            this.batchTimer = null;
            const updates = this.queue.splice(0);
            if (updates.length && this.joined && this.canEdit && this.client.isOpen()) {
                this.sendUpdate(updates.length === 1 ? updates[0] : this.lib.Y.mergeUpdates(updates));
            }
            this.tell();
        }
        sendUpdate(update) {
            this.nextId += 1;
            this.unacked.add(this.nextId);
            this.send({ collab: "update", id: this.nextId, update: moqui.coedit.toBase64(update) });
        }
        sendAwareness() {
            if (!this.joined || this.destroyed || !this.client.isOpen()) return;
            const update = this.lib.encodeAwarenessUpdate(this.awareness, [this.awareness.clientID]);
            this.send({ collab: "awareness", update: moqui.coedit.toBase64(update) });
        }
        applyRemote(text) {
            try {
                this.lib.Y.applyUpdate(this.doc, moqui.coedit.fromBase64(text), this);
            } catch (err) {
                console.error("m-coedit: an update of " + this.docKey + " did not apply: " + err);
            }
        }
        // a frame on the topic; ack, error and joined of another client id (another editor of the same user) are not ours
        receive(message) {
            if (!message || this.destroyed || this.failed) return;
            const own = message.client === this.clientId;
            if (message.type === "joined") { if (own) this.onJoined(message); }
            else if (message.type === "update") { if (!own && message.update) this.applyRemote(message.update); }
            else if (message.type === "ack") {
                if (!own) return;
                this.unacked.delete(Number(message.id));
                this.retries = 0;
                this.tell();
            } else if (message.type === "awareness") {
                if (own || !message.update) return;
                // only the sender's own entry: the awareness id its peer frame names (none before it is known)
                const sender = this.peers.find((peer) => peer.client === message.client);
                const update = moqui.coedit.ownAwareness(moqui.coedit.fromBase64(message.update), sender ? sender.awareness : null);
                if (!update) return;
                try {
                    this.lib.applyAwarenessUpdate(this.awareness, update, this);
                } catch (err) {
                    console.error("m-coedit: an awareness update of " + this.docKey + " did not apply: " + err);
                }
            } else if (message.type === "peer") { if (!own) this.onPeer(message); }
            else if (message.type === "saved") { if (this.options.onSaved) this.options.onSaved(message); }
            else if (message.type === "error") { if (own) this.onError({...message, message: moqui.l10n?.localize(message.message) || message.message}); }
        }
        // the server's diff against our state vector, then ours against its, when it holds anything (an empty update is 2 bytes)
        onJoined(message) {
            clearTimeout(this.joinTimer);
            // rejoin false: a room seeded again (another seed than the first join's) is never merged with this doc, which
            // holds the old one's text; the owner starts a new doc
            if (this.options.rejoin === false && message.seed) {
                if (this.seed && message.seed !== this.seed) {
                    this.joinedOnce = true;
                    this.fail("server", 410, "the room was seeded again");
                    return;
                }
                this.seed = message.seed;
            }
            this.joinedInfo = { seed: message.seed || null, hash: message.hash || null };
            this.joined = true;
            this.joinedOnce = true;
            this.canEdit = message.canEdit !== false;
            this.dropQueue();
            if (message.update) this.applyRemote(message.update);
            this.peers = (message.peers || []).filter((peer) => peer && peer.client !== this.clientId).map(peerOf);
            if (this.canEdit) {
                const diff = this.lib.Y.encodeStateAsUpdate(this.doc, message.sv ? moqui.coedit.fromBase64(message.sv) : undefined);
                if (diff.length > 2) this.sendUpdate(diff);
            }
            this.sendAwareness();
            if (this.options.onAccess) this.options.onAccess(this.canEdit);
            this.tell();
        }
        onPeer(message) {
            const peer = peerOf(message);
            this.peers = this.peers.filter((other) => other.client !== peer.client);
            if (message.joined !== false) {
                this.peers.push(peer);
                // a state that came before its peer frame takes the peer's name now, and the editors draw it again
                if (peer.awareness !== null && this.awareness.getStates().has(peer.awareness)) {
                    this.cleanStates([peer.awareness]);
                    this.awareness.emit("change", [{ added: [], updated: [peer.awareness], removed: [] }, this]);
                }
            }
            else if (peer.awareness !== null) this.lib.removeAwarenessStates(this.awareness, [peer.awareness], this);
            this.tell();
        }
        // Before the join is answered any error is the end (the host shows its own field). After it, 403 is read-only, and
        // another code joins again (the exchange of state vectors makes the document whole), three times without an ack between.
        onError(message) {
            const code = Number(message.code) || 500;
            if (!this.joined) { this.fail("server", code, message.message); return; }
            if (code === 403) {
                this.canEdit = false;
                this.unacked.clear();
                this.dropQueue();
                if (this.options.onAccess) this.options.onAccess(false, message.message);
                this.tell();
                return;
            }
            this.retries += 1;
            if (this.retries > 3) { this.fail("server", code, message.message); return; }
            console.info("m-coedit: the server answered " + code + " for " + this.docKey + ", joining again: " + (message.message || ""));
            if (this.client.isOpen()) this.join();
        }
        fail(reason, code, text) {
            if (this.failed) return;
            this.failed = reason;
            clearTimeout(this.joinTimer);
            this.dropQueue();
            if (this.client.isOpen()) this.send({ collab: "leave" });
            this.tell();
            if (this.options.onFallback) this.options.onFallback({ reason, code: code || null, message: text || "", joined: this.joinedOnce });
        }
        status() {
            let state;
            if (this.failed) state = "failed";
            else if (!this.joined) state = this.wasOpen && !this.client.isOpen() ? "offline" : "connecting";
            else if (!this.canEdit) state = "readonly";
            else state = this.unacked.size || this.queue.length ? "saving" : "synced";
            return { state, peers: this.peers.map((peer) => ({ client: peer.client, userId: peer.userId, name: peer.name })), pending: this.unacked.size };
        }
        tell() {
            const status = this.status();
            const key = JSON.stringify(status);
            if (key === this.lastStatus) return;
            this.lastStatus = key;
            if (this.options.onStatus) this.options.onStatus(status);
        }
        // the last batch goes, then leave; the doc, its awareness and the editor are the owner's to destroy
        destroy() {
            if (this.destroyed) return;
            if (this.queue.length) { clearTimeout(this.batchTimer); this.flush(); }
            this.destroyed = true;
            clearTimeout(this.joinTimer);
            clearTimeout(this.awarenessTimer);
            this.dropQueue();
            if (this.client.isOpen() && !this.failed) this.send({ collab: "leave" });
            if (this.listenerOff) this.listenerOff();
            if (this.stateOff) this.stateOff();
            this.doc.off("update", this.onDocUpdate);
            this.awareness.off("update", this.onAwarenessUpdate);
            this.awareness.off("change", this.onAwarenessChange);
        }
    }
    const peerOf = (message) => ({ client: message.client, userId: message.userId || "", name: message.name || message.userId || "",
        awareness: message.awareness === undefined || message.awareness === null ? null : Number(message.awareness),
        legId: message.legId || null });
    moqui.coedit.Provider = CoeditProvider;

    if (root.Vue && root.Vue.defineAsyncComponent) {
        for (const [name,key] of [["m-ink-layer","layer"],["m-image-markup","markup"]]) {
            component(name, root.Vue.defineAsyncComponent(() =>
                moqui.loadScript("/js/WebrootInk.js", null, () => !!moqui.ink).then(() => moqui.ink[key])));
        }
        component("m-whiteboard", root.Vue.defineAsyncComponent(() =>
            moqui.loadScript("/js/WebrootWhiteboard.js", null, () => !!moqui.whiteboard)
                .then(() => moqui.whiteboard.component)));
    }

    // m-rich-text on a shared document (docs/ui/Qvt-Client.md, Collaborative editing): doc-key names it ("WikiPage:100023"), and the
    // server seeds and renders it, so the editor never sets content of its own. The presence line shows the others (by user)
    // and the sync state. Emits status ({state: loading, connecting, synced, saving, offline, readonly or failed, peers:
    // [{client, userId, name}], pending}), saved (the server's saved frame: a version was made) and fallback ({reason: library,
    // socket, server or timeout, code, message}) when the host should show its own markdown field instead. Other attributes
    // (id, label, autofocus) go to the editor. html() is the editor's HTML now, for a preview.
    component("m-coedit", {
        name: "mCoedit",
        inheritAttrs: false,
        props: { docKey: { type: String, required: true }, placeholder: String, rows: [String, Number], light: Boolean, readonly: Boolean,
            userName: String, userColor: String },
        emits: ["status", "saved", "fallback"],
        data() { return { collab: null, status: { state: "loading", peers: [], pending: 0 }, canEdit: false, joinedOnce: false }; },
        template:
            '<div class="m-coedit" :data-state="status.state">' +
                '<div class="m-coedit-presence row items-center no-wrap" role="status">' +
                    '<m-avatar v-for="person in people" :key="person.key" class="m-coedit-peer" :name="person.name" :user-id="person.userId" size="22px" tooltip></m-avatar>' +
                    '<q-icon :name="stateIcon" size="16px" class="m-coedit-state-icon"></q-icon>' +
                    '<span class="m-coedit-state text-caption">{{t(stateLabel)}}</span>' +
                '</div>' +
                '<m-rich-text v-if="collab" ref="editor" v-bind="$attrs" :collab="collab" :light="light" :placeholder="placeholder" :rows="rows"' +
                    ' :readonly="readonly || (joinedOnce && !canEdit)" :disable="!joinedOnce" :plain-toggle="false" @failed="editorFailed"></m-rich-text>' +
            '</div>',
        computed: {
            // the others, once per user (two tabs of one person are one face), not the user here
            people() {
                const me = (this.$root && this.$root.userId) || "";
                const seen = {};
                const out = [];
                this.status.peers.forEach((peer) => {
                    const key = peer.userId || peer.client;
                    if ((me && peer.userId === me) || seen[key]) return;
                    seen[key] = true;
                    out.push({ key, userId: peer.userId, name: peer.name });
                });
                return out;
            },
            stateLabel() {
                return { loading: "Loading the editor", connecting: "Connecting", synced: "Up to date", saving: "Saving", offline: "Offline, the changes wait here",
                    readonly: "Read only", failed: "Not available" }[this.status.state] || "";
            },
            stateIcon() {
                return { loading: "sym_o_hourglass_empty", connecting: "sym_o_sync", synced: "sym_o_cloud_done", saving: "sym_o_cloud_upload",
                    offline: "sym_o_cloud_off", readonly: "sym_o_visibility", failed: "sym_o_error" }[this.status.state] || "sym_o_sync";
            }
        },
        watch: {
            docKey() {
                this.stop();
                this.collab = null;
                this.$nextTick(() => { this.dropDoc(); this.begin(); });
            }
        },
        methods: {
            t(text) { return moqui.t(text); },
            setStatus(status) {
                this.status = status;
                this.$emit("status", status);
            },
            fallback(reason, code, message) {
                if (this.fellBack) return;
                this.fellBack = true;
                this.stop();
                this.collab = null;
                this.setStatus({ state: "failed", peers: [], pending: 0 });
                this.$emit("fallback", { reason, code: code || null, message: message || "" });
            },
            editorFailed(message) { this.fallback("library", null, message); },
            html() {
                const editor = this.$refs.editor && this.$refs.editor.editor;
                return editor ? moqui.richText.value(editor.getHTML()) : "";
            },
            begin() {
                const client = this.$root && this.$root.notificationClient;
                this.fellBack = false;
                this.canEdit = false;
                this.joinedOnce = false;
                this.setStatus({ state: "loading", peers: [], pending: 0 });
                if (!client || typeof client.send !== "function") { this.fallback("socket", null, "no notification socket"); return; }
                loadTiptap().then(() => {
                    if (this.unmountedNow) return;
                    const T = root.Tiptap;
                    if (!T.Y || !T.Awareness || !T.Collaboration || !T.CollaborationCaret) { this.fallback("library", null, "the Tiptap bundle has no collaboration"); return; }
                    try {
                        this.open(T, client);
                    } catch (err) {
                        console.error("m-coedit: the shared document did not start: " + err);
                        this.fallback("library", null, String(err));
                    }
                }, (err) => {
                    if (this.unmountedNow) return;
                    console.error("m-coedit: Tiptap did not load: " + err);
                    this.fallback("library", null, String(err));
                });
            },
            open(T, client) {
                const rootVm = this.$root || {};
                const doc = new T.Y.Doc();
                const awareness = new T.Awareness(doc);
                const name = this.userName || rootVm.userFullName || rootVm.username || rootVm.userId || "";
                const color = /^#[0-9a-f]{6}$/i.test(this.userColor || "") ? this.userColor : moqui.coedit.userColor(rootVm.userId || name);
                this.ydoc = markRaw(doc);
                this.awareness = markRaw(awareness);
                this.provider = markRaw(new moqui.coedit.Provider({ client, docKey: this.docKey, doc, awareness, lib: T,
                    onStatus: (status) => { if (!this.fellBack) this.setStatus(status); },
                    onAccess: (canEdit) => { this.canEdit = canEdit; this.joinedOnce = true; },
                    onSaved: (message) => this.$emit("saved", message),
                    onFallback: (info) => this.fallback(info.reason, info.code, info.message) }));
                this.collab = markRaw({ doc, awareness, user: { name, color } });
                this.provider.start();
            },
            // leave (the provider sends its last batch first)
            stop() {
                if (this.provider) { this.provider.destroy(); this.provider = null; }
            },
            // after the editor is gone
            dropDoc() {
                if (this.awareness) { this.awareness.destroy(); this.awareness = null; }
                if (this.ydoc) { this.ydoc.destroy(); this.ydoc = null; }
            }
        },
        mounted() { this.begin(); },
        beforeUnmount() {
            this.unmountedNow = true;
            this.stop();
        },
        unmounted() { this.dropDoc(); }
    });

    /* ========== subscreens and the menu ========== */

    component("m-subscreens-tabs", {
        name: "mSubscreensTabs",
        data() { return { pathIndex: -1 }; },
        template:
            '<div v-if="subscreens.length > 1"><q-tabs dense no-caps align="left" narrow-indicator inline-label class="text-grey-7" active-color="primary" indicator-color="primary" :model-value="activeTab">' +
                '<q-tab v-for="tab in subscreens" :key="tab.name" :name="tab.name" :label="tab.title" :disable="tab.disableLink" @click.prevent="goTo(tab.pathWithParams)"></q-tab>' +
            '</q-tabs><q-separator class="q-mb-md"></q-separator></div>',
        methods: { goTo(pathWithParams) { this.$root.setUrl(this.$root.getLinkPath(pathWithParams)); } },
        computed: {
            subscreens() {
                if (!this.pathIndex || this.pathIndex < 0) return [];
                const navMenu = this.$root.navMenuList[this.pathIndex];
                return navMenu && navMenu.subscreens ? navMenu.subscreens : [];
            },
            activeTab() {
                const active = this.subscreens.find((tab) => tab.active);
                return active ? active.name : null;
            }
        },
        // the tabs need to be before the m-subscreens-active of the same screen
        mounted() { this.pathIndex = this.$root.activeSubscreens.length; }
    });
    qvt.components["m-subscreens-menu"] = qvt.components["m-subscreens-tabs"];

    component("m-subscreens-active", {
        name: "mSubscreensActive",
        // useKey changes with each load, so a cached component given again for new parameters is a new instance
        data() { return { activeComponent: moqui.EmptyComponent, useKey: 0, pathIndex: -1, pathName: null, searchUsed: null }; },
        template: '<component :is="activeComponent" :key="useKey" style="height:100%;width:100%;"></component>',
        methods: {
            // a method and not a watch on pathName, so that it runs when the path is the same and the screen is not static
            loadActive() {
                const rootVm_ = this.$root;
                const curPathList = rootVm_.currentPathList;
                const pathIndex = this.pathIndex;
                const newPath = curPathList[pathIndex];
                const pathChanged = this.pathName !== newPath;
                this.pathName = newPath;
                // A cached (server-static) target screen is used again for new parameters: its data comes from them, so a find or a saved
                // find on the same path makes a new use. The screens above the target keep theirs.
                const isTarget = pathIndex === curPathList.length - 1;
                const searchNow = isTarget ? rootVm_.currentSearch || "" : "";
                const reloading = isTarget && rootVm_.reloadTarget === true;
                const searchChanged = (this.searchUsed !== null && this.searchUsed !== searchNow) || reloading;
                if (isTarget) rootVm_.reloadTarget = false;
                this.searchUsed = searchNow;
                if (!newPath || newPath.length === 0) {
                    this.activeComponent = moqui.EmptyComponent;
                    return true;
                }
                const fullPath = rootVm_.basePath + "/" + curPathList.slice(0, pathIndex + 1).join("/");
                if (!pathChanged && !searchChanged && moqui.componentCache.containsKey(fullPath)) return false;
                // A cached component that says it follows its parameters (mqFollowsParameters: a .qvue that watches
                // $root.currentParameters) stays mounted for new ones, and so do its child placeholders; any other is made
                // again from the cache, a new instance that reads the new parameters. A bundled screen is kept as a cached one.
                // The same URL again (reloadTarget) is a reload, a new instance either way.
                const active = this.activeComponent;
                if (!pathChanged && !reloading && active && active.mqFollowsParameters === true &&
                    (moqui.componentCache.get(fullPath) === active || moqui.bundledComponent(fullPath) === active)) return false;
                const urlInfo = { path: fullPath };
                if (pathIndex === curPathList.length - 1) {
                    const extra = rootVm_.extraPathList;
                    if (extra && extra.length > 0) urlInfo.extraPath = extra.join("/");
                }
                const search = rootVm_.currentSearch;
                if (search && search.length > 0) urlInfo.search = search;
                urlInfo.bodyParameters = rootVm_.bodyParameters;
                const navMenuItem = rootVm_.navMenuList[pathIndex + rootVm_.basePathSize];
                if (navMenuItem && navMenuItem.renderModes) urlInfo.renderModes = navMenuItem.renderModes;
                // a parent of the page: the server answers a level the user may not open alone as the frame of the page below
                if (!isTarget) urlInfo.pagePath = rootVm_.basePath + "/" + curPathList.join("/");
                rootVm_.loading++;
                // a cached or bundled component is given at once, before there is a request to keep: then none is
                let given = false;
                const load = rootVm_.navLoad && rootVm_.navLoad.live ? rootVm_.navLoad : null;
                const request = moqui.loadComponent(urlInfo, (comp) => {
                    given = true;
                    rootVm_.currentLoadRequest = null;
                    this.load_ = load;
                    moqui.drawFor(load, this, () => { this.activeComponent = comp; this.useKey++; });
                    rootVm_.loading--;
                }, undefined, load);
                if (!given) rootVm_.currentLoadRequest = request;
                return true;
            }
        },
        created() { this.load_ = null; },
        mounted() { this.$root.addSubscreen(this); }
    });

    component("m-subscreens-panel", {
        name: "mSubscreensPanel",
        template: '<div><m-subscreens-tabs></m-subscreens-tabs><m-subscreens-active></m-subscreens-active></div>'
    });

    /* ========== wizard and stack panels, and the split container ========== */

    const localized = (text) => moqui.t(text);
    const fieldControlLabel = (text, label, name) => localized(text).replace("{field}", () => label || name || localized("field"));

    // The URL of a step: its path with the current parameters, then its own, then those the step's answer gave (screenParameters),
    // without the session token and the form name. Pure, for the node tests.
    moqui.wizardStepUrl = (pathWithParams, current, answer) => {
        const text = String(pathWithParams || "");
        const at = text.indexOf("?");
        const path = at >= 0 ? text.substring(0, at) : text;
        const own = at >= 0 ? moqui.searchToObj(text.substring(at + 1)) : {};
        const merged = Object.assign({}, current || {}, own, answer || {});
        ["moquiSessionToken", "moquiFormName", "lastStandalone"].forEach((name) => delete merged[name]);
        Object.keys(merged).forEach((name) => { if (merged[name] === null || merged[name] === undefined || merged[name] === "") delete merged[name]; });
        const search = moqui.objToSearch(merged);
        return search ? path + "?" + search : path;
    };
    // Where a wizard goes when its step form's answer comes, from the answer, the current path, the steps and the active one:
    // {kind: "stay"} (errors, a last step that names no screen, a redirect that is not a followable link), {kind: "redirect", url}
    // (a URL off the screens), {kind: "url", url} (a screen other than this step: the transition chose where to go), or
    // {kind: "step", index, parameters} (the next step).
    moqui.wizardAfterAnswer = (answer, currentPathList, stepCount, activeIndex) => {
        if (moqui.responseHasErrors(answer)) return { kind: "stay" };
        const resp = answer && moqui.isPlainObject(answer) ? answer : {};
        if (resp.redirectUrl) return moqui.followableLink(resp.redirectUrl) ? { kind: "redirect", url: moqui.followableLink(resp.redirectUrl) } : { kind: "stay" };
        const answerPath = Array.isArray(resp.screenPathList) ? resp.screenPathList : null;
        const current = currentPathList || [];
        const sameStep = !answerPath || (answerPath.length >= current.length &&
            current.every((name, index) => answerPath[answerPath.length - current.length + index] === name));
        if (!sameStep && resp.screenUrl) return { kind: "url", url: resp.screenUrl };
        if (activeIndex >= stepCount - 1) return resp.screenUrl ? { kind: "url", url: resp.screenUrl } : { kind: "stay" };
        return { kind: "step", index: activeIndex + 1, parameters: resp.screenParameters || {} };
    };

    // subscreens-panel type="wizard": a q-stepper with a step per subscreen (the menu titles, in menu order), the active subscreen
    // below it, and Back and Next. The current step is the subscreen in the URL. Next submits the step form, the first m-form of the
    // step that is not in a list or a dialog (the forms register through inject mWizard), and moves on when the answer has no errors
    // (moqui.wizardAfterAnswer); a step without a form moves on at once. The last step's button is finishText and only shows with a form.
    // While the step form posts (by Next, Enter or a button of its own) the step is covered by a spinner and Back and Next wait, until
    // the answer says to stay or the screen it goes to is there: the last step's submit (an import, a run) may take a while.
    component("m-subscreens-wizard", {
        name: "mSubscreensWizard",
        props: { id: String, finishText: String, nextText: String, backText: String,
            draftForm: String, draftFields: String, draftParameter: String },
        data() { return { pathIndex: -1, forms: [], submitting: false, hasForm: false, draftScope: "", draftValues: null }; },
        provide() { return { mWizard: this }; },
        template:
            '<div class="m-wizard" :id="id" :data-step="activeName" :data-step-form="hasForm ? \'true\' : \'false\'" :data-forms="forms.length">' +
                '<q-stepper v-if="steps.length" :model-value="activeName" flat bordered header-nav class="m-wizard-stepper" active-color="primary" done-color="primary"' +
                        ' :alternative-labels="$q.screen.lt.sm" @update:model-value="headerTo">' +
                    '<q-step v-for="(step, index) in steps" :key="step.name" :name="step.name" :title="step.title" :done="index < activeIndex"' +
                        ' :header-nav="index < activeIndex" :disable="submitting && index < activeIndex" :prefix="step.imageType === \'icon\' && step.image ? undefined : String(index + 1)"' +
                        ' :icon="step.imageType === \'icon\' && step.image ? step.image : undefined" :data-step="step.name"></q-step>' +
                '</q-stepper>' +
                '<div ref="body" class="m-wizard-body"><m-subscreens-active></m-subscreens-active>' +
                    '<q-inner-loading :showing="submitting" class="m-wizard-working"><q-spinner color="primary" size="40px"></q-spinner>' +
                        '<div class="text-caption m-muted q-mt-sm" v-text="workingLabel"></div></q-inner-loading></div>' +
                '<div v-if="steps.length" class="m-wizard-nav row items-center q-gutter-sm">' +
                    '<q-btn v-if="activeIndex > 0" unelevated no-caps class="m-btn-tonal m-wizard-back" icon="arrow_back" :label="backLabel" :disable="submitting" @click="back"></q-btn>' +
                    '<q-space></q-space>' +
                    '<q-btn v-if="!isLast || hasForm" unelevated no-caps color="primary" class="m-wizard-next" :icon-right="isLast ? \'check\' : \'arrow_forward\'"' +
                        ' :label="isLast ? finishLabel : nextLabel" :loading="submitting" @click="next"></q-btn>' +
                '</div>' +
            '</div>',
        computed: {
            steps() {
                if (this.pathIndex < 0) return [];
                const navMenu = this.$root.navMenuList[this.pathIndex];
                return navMenu && navMenu.subscreens ? navMenu.subscreens.filter((step) => !step.disableLink) : [];
            },
            activeIndex() { return Math.max(0, this.steps.findIndex((step) => step.active)); },
            activeName() { const step = this.steps[this.activeIndex]; return step ? step.name : null; },
            isLast() { return this.activeIndex >= this.steps.length - 1; },
            nextLabel() { return this.nextText || localized("Next"); },
            backLabel() { return this.backText || localized("Back"); },
            finishLabel() { return this.finishText || localized("Finish"); },
            workingLabel() { return localized("Working..."); },
            draftContext() {
                if (!this.draftForm || !this.draftFields || !this.draftParameter) return "";
                const value = (this.$root.currentParameters || {})[this.draftParameter];
                return value === null || value === undefined || value === "" ? "" : String(value);
            }
        },
        watch: {
            draftContext() { this.syncDraftScope(); },
            "$root.menuLoadGeneration"(generation) {
                if (this._stepNavigation && this._stepNavigation.generation !== generation) {
                    this._stepNavigation = null;
                    this.submitting = false;
                }
            }
        },
        methods: {
            // Explicit, non-secret fields of one form, in this mounted wizard only. Back never submits them.
            syncDraftScope() {
                const scope = this.draftContext || "";
                if (this.draftScope !== scope) { this.draftScope = scope; this.clearDraft(); }
                return scope;
            },
            clearDraft() {
                this.draftValues = null;
                this._draftRecord = null;
                this._draftEpoch = (this._draftEpoch || 0) + 1;
                this._draftForms = new WeakMap();
            },
            draftFieldNames() {
                return String(this.draftFields || "").split(/[\s,]+/).filter((name) =>
                    /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) && !["__proto__", "constructor", "prototype"].includes(name));
            },
            restoreDraft(form) {
                const scope = this.syncDraftScope();
                if (!scope || !form.fields || form.fields.moquiFormName !== this.draftForm) return;
                if (!this._draftForms) this._draftForms = new WeakMap();
                this._draftForms.set(form, { scope, record: this.draftValues ? this._draftRecord : null });
                if (!this.draftValues) return;
                this.draftFieldNames().forEach((name) => {
                    if (!Object.prototype.hasOwnProperty.call(form.fields, name) || !Object.prototype.hasOwnProperty.call(this.draftValues, name)) return;
                    const value = this.draftValues[name];
                    form.fields[name] = Array.isArray(value) ? value.slice() : value;
                });
            },
            draftFieldValues(form) {
                const values = {};
                const scalar = (value) => value === null || ["string", "number", "boolean"].includes(typeof value);
                this.draftFieldNames().forEach((name) => {
                    const value = form.fields[name];
                    if (scalar(value)) values[name] = value;
                    else if (Array.isArray(value) && value.every(scalar)) values[name] = value.slice();
                });
                return values;
            },
            sameDraftValues(left, right) {
                const keys = Object.keys(left || {});
                return !!right && keys.length === Object.keys(right).length && keys.every((name) => {
                    const a = left[name], b = right[name];
                    return Array.isArray(a) ? Array.isArray(b) && a.length === b.length && a.every((value, index) => Object.is(value, b[index])) : Object.is(a, b);
                });
            },
            rememberDraft(form) {
                const scope = this.syncDraftScope();
                const saved = this._draftForms && this._draftForms.get(form);
                // A previous account's form may unmount after the route has changed; never recapture it in the new scope.
                if (!scope || !saved || saved.scope !== scope) return;
                const values = this.draftFieldValues(form);
                const record = saved.record && this.sameDraftValues(values, saved.record.values) ? saved.record : { values, accepted: false };
                // A remounted step may still show the snapshot that a delayed answer has since accepted.
                if (record.accepted) return;
                this._draftRecord = record;
                this.draftValues = values;
            },
            captureDraftSubmit(form) {
                const scope = this.syncDraftScope();
                const saved = this._draftForms && this._draftForms.get(form);
                if (!scope || !saved || saved.scope !== scope) return null;
                const epoch = this._draftEpoch;
                const record = { values: this.draftFieldValues(form), accepted: false };
                saved.record = record;
                this._draftRecord = record;
                this.draftValues = record.values;
                return (answer) => {
                    if (moqui.responseHasErrors(answer) || this._draftEpoch !== epoch || this.draftContext !== scope) return;
                    record.accepted = true;
                    if (this._draftRecord === record) { this.draftValues = null; this._draftRecord = null; }
                };
            },
            addForm(form) {
                if (this.forms.indexOf(form) < 0) { this.forms.push(form); this.restoreDraft(form); }
                this.formsChanged();
            },
            removeForm(form) {
                this.rememberDraft(form);
                if (this._draftForms) this._draftForms.delete(form);
                const at = this.forms.indexOf(form); if (at >= 0) this.forms.splice(at, 1);
                this.formsChanged();
            },
            // whether the step has a form, once the DOM of a step that came or went is in place (the step form is found in the DOM)
            formsChanged() { this.$nextTick(() => { this.hasForm = !!this.stepForm(); }); },
            // the first form of the step in document order that is not a list row form and not in a dialog (a dialog is teleported)
            stepForm() {
                const body = this.$refs.body;
                if (!body) return null;
                const forms = this.forms.filter((form) => form.$el && body.contains(form.$el) && !form.$el.closest("table, .q-table, .m-form-list, .q-dialog, .m-link-form"));
                forms.sort((a, b) => (a.$el.compareDocumentPosition(b.$el) & 4 ? -1 : 1));
                return forms[0] || null;
            },
            isStepForm(form) { return this.stepForm() === form; },
            goTo(index, answerParameters, onComplete) {
                const step = this.steps[index];
                if (!step) { if (onComplete) onComplete(); return; }
                this.$root.setUrl(this.$root.getLinkPath(moqui.wizardStepUrl(step.pathWithParams, this.$root.currentParameters, answerParameters)), null, onComplete);
            },
            next() {
                if (this.submitting) return;
                const form = this.stepForm();
                if (!form) { this.goTo(this.activeIndex + 1, null); return; }
                this.submitting = true;
                form.submitForm();
            },
            back() { if (!this.submitting) this.goTo(this.activeIndex - 1, null); },
            stepSubmitting() { this._stepNavigation = null; this.submitting = true; },
            headerTo(name) {
                if (this.submitting) return;
                const index = this.steps.findIndex((step) => step.name === name);
                if (index >= 0 && index < this.activeIndex) this.goTo(index, null);
            },
            stepRefused() { this._stepNavigation = null; this.submitting = false; },
            // the spinner stays until the screen the answer names is there (a redirect leaves the page)
            stepAnswered(form, resp) {
                const way = moqui.wizardAfterAnswer(resp, this.$root.currentPathList, this.steps.length, this.activeIndex);
                const navigation = { generation: this.$root.menuLoadGeneration };
                this._stepNavigation = navigation;
                const done = () => {
                    if (this._stepNavigation !== navigation) return;
                    this._stepNavigation = null;
                    this.submitting = false;
                };
                if (!moqui.responseHasErrors(resp)) {
                    // The captured acknowledgment owns saved draft values; unmount still keeps edits made during the POST.
                    // Finishing the wizard explicitly discards any earlier unsent step draft.
                    if (this.activeIndex >= this.steps.length - 1) this.clearDraft();
                }
                if (way.kind === "redirect") root.location.href = way.url;
                else if (way.kind === "url") this.$root.setUrl(way.url, null, done);
                else if (way.kind === "step") this.goTo(way.index, way.parameters, done);
                else done();
                // setUrl increments synchronously; the watcher runs afterward. A later navigation cancels this wait only.
                if (this._stepNavigation === navigation) navigation.generation = this.$root.menuLoadGeneration;
            }
        },
        // before the m-subscreens-active inside registers, as m-subscreens-tabs is mounted before its sibling
        beforeMount() { this.pathIndex = this.$root.activeSubscreens.length; },
        beforeUnmount() { this._stepNavigation = null; this.submitting = false; this.clearDraft(); }
    });

    // subscreens-panel type="stack": the first subscreen in menu order is the bottom of the stack and the others open over it, with a
    // breadcrumb back to it; no tabs.
    component("m-subscreens-stack", {
        name: "mSubscreensStack",
        props: { id: String },
        data() { return { pathIndex: -1 }; },
        template:
            '<div class="m-stack" :id="id">' +
                '<q-breadcrumbs v-if="stacked" class="m-stack-crumbs q-mb-sm" active-color="grey-8">' +
                    '<q-breadcrumbs-el icon="arrow_back" :label="base.title" class="cursor-pointer text-primary" @click="goTo(base)"></q-breadcrumbs-el>' +
                    '<q-breadcrumbs-el :label="active.title" class="text-weight-medium"></q-breadcrumbs-el>' +
                '</q-breadcrumbs>' +
                '<m-subscreens-active></m-subscreens-active>' +
            '</div>',
        computed: {
            subscreens() {
                if (this.pathIndex < 0) return [];
                const navMenu = this.$root.navMenuList[this.pathIndex];
                return navMenu && navMenu.subscreens ? navMenu.subscreens : [];
            },
            base() { return this.subscreens[0] || null; },
            active() { return this.subscreens.find((item) => item.active) || null; },
            stacked() { return !!(this.base && this.active && this.active.name !== this.base.name); }
        },
        methods: { goTo(item) { this.$root.setUrl(this.$root.getLinkPath(item.pathWithParams)); } },
        beforeMount() { this.pathIndex = this.$root.activeSubscreens.length; }
    });

    // The layout of a container-split from the viewport, its width and the attributes: stacked below 1024 px (wide is false) or when
    // the side and the main pane's minimum do not fit; the side width kept within [min, max]. Pure, for the node tests.
    moqui.splitLayout = (options) => {
        const sideWidth = Number(options.sideWidth) > 0 ? Number(options.sideWidth) : 320;
        const minMain = Number(options.minMain) > 0 ? Number(options.minMain) : 480;
        const width = Number(options.width) || 0;
        const min = Math.min(200, sideWidth);
        const max = width > 0 ? Math.max(min, width - minMain) : Number.MAX_SAFE_INTEGER;
        const stacked = !options.wide || (width > 0 && width < min + minMain);
        const saved = Number(options.saved);
        const side = Math.round(Math.min(Math.max(saved > 0 ? saved : sideWidth, min), max));
        return { stacked, side, min, max: width > 0 ? max : Math.max(sideWidth, min) * 3 };
    };

    // The height of a split's panes side by side: the height attribute when given, else the viewport below the split's top (at
    // least 360 px by default), so the side list and the main pane each scroll in their own pane and the page does not; none
    // when stacked, where the page scrolls. Pure, for the node tests.
    moqui.splitHeight = (options) => {
        if (options.stacked) return undefined;
        if (options.height) return String(options.height);
        const viewport = Number(options.viewport) || 0;
        if (viewport <= 0) return undefined;
        const top = Math.max(0, Number(options.top) || 0);
        return Math.max(options.minHeight ?? 360, viewport - top - (Number(options.margin) || 0)) + "px";
    };

    // container-split (style-guide §3.8): a q-splitter with the side at side-width px from 1024 px, draggable between 200 px and what
    // leaves min-main to the main pane, its width kept per id in the session and the user's preferences (SPLIT_WIDTH_<id>); stacked
    // below that, where a selection in the URL (select-parameter) shows the main pane with a back button that clears it, and none
    // shows the side. The panes keep their content across the change, so a form in them keeps its values.
    component("m-container-split", {
        name: "mContainerSplit",
        props: { id: String, sideWidth: { type: [Number, String], default: 320 }, minMain: { type: [Number, String], default: 480 },
            sidePosition: { type: String, default: "left" }, selectParameter: String, backText: String, height: String },
        data() { return { width: 0, side: null, observer: null, saveTimer: null, viewport: 0, onResize: null }; },
        template:
            '<div ref="root" class="m-container-split" :id="id" :data-stacked="layout.stacked ? \'true\' : \'false\'"' +
                    ' :class="{\'m-split-stacked\': layout.stacked, \'m-split-right\': right, \'m-split-selected\': selected, \'m-page-fill\': !height && !layout.stacked}">' +
                '<q-splitter :model-value="layout.side" @update:model-value="drag" unit="px" :limits="[layout.min, layout.max]" :reverse="right"' +
                        ' :disable="layout.stacked" :style="paneHeight ? {height: paneHeight} : undefined" separator-class="m-split-separator">' +
                    '<template v-slot:before>' +
                        '<div v-if="right" v-show="showMain" class="m-split-main">' +
                            '<q-btn v-if="backShown" flat dense no-caps icon="arrow_back" :label="backLabel" class="m-split-back" @click="back"></q-btn>' +
                            '<slot name="main"></slot></div>' +
                        '<div v-else v-show="showSide" class="m-split-side"><slot name="side"></slot></div>' +
                    '</template>' +
                    '<template v-slot:after>' +
                        '<div v-if="right" v-show="showSide" class="m-split-side"><slot name="side"></slot></div>' +
                        '<div v-else v-show="showMain" class="m-split-main">' +
                            '<q-btn v-if="backShown" flat dense no-caps icon="arrow_back" :label="backLabel" class="m-split-back" @click="back"></q-btn>' +
                            '<slot name="main"></slot></div>' +
                    '</template>' +
                '</q-splitter>' +
            '</div>',
        computed: {
            right() { return this.sidePosition === "right"; },
            storageKey() { return this.id ? "SPLIT_WIDTH_" + this.id : null; },
            layout() {
                return moqui.splitLayout({ wide: !!(this.$q && this.$q.screen && this.$q.screen.gt.sm), width: this.width, sideWidth: this.sideWidth,
                    minMain: this.minMain, saved: this.side });
            },
            selected() {
                if (!this.selectParameter) return false;
                const value = (this.$root.currentParameters || {})[this.selectParameter];
                return value !== undefined && value !== null && String(value) !== "";
            },
            paneHeight() { return moqui.splitHeight({ stacked: this.layout.stacked, height: this.height, minHeight: 0, viewport: this.viewport }); },
            showSide() { return !this.layout.stacked || !this.selectParameter || !this.selected; },
            showMain() { return !this.layout.stacked || !this.selectParameter || this.selected; },
            backShown() { return this.layout.stacked && !!this.selectParameter && this.selected; },
            backLabel() { return this.backText || localized("Back"); }
        },
        methods: {
            drag(value) {
                this.side = Math.round(value);
                if (!this.storageKey) return;
                try { root.sessionStorage.setItem("moqui." + this.storageKey, String(this.side)); } catch (err) { /* no storage */ }
                // the preference once the dragging stops
                if (this.saveTimer) clearTimeout(this.saveTimer);
                this.saveTimer = setTimeout(() => {
                    this.saveTimer = null;
                    if (this.$root.setPreference && this.$root.userId) this.$root.setPreference(this.storageKey, String(this.side));
                }, 800);
            },
            // where the split starts in the page and the viewport's height, for the panes' height
            measure() {
                const el = this.$refs.root;
                if (!el || !el.getBoundingClientRect) return;
                this.viewport = moqui.contentHeight(el, 360);
            },
            back() {
                const current = Object.assign({}, this.$root.currentParameters || {});
                delete current[this.selectParameter];
                const search = moqui.objToSearch(current);
                this.$root.setUrl(this.$root.currentLinkPath + (search ? "?" + search : ""));
            }
        },
        created() {
            if (!this.storageKey) return;
            let saved = null;
            try { saved = root.sessionStorage.getItem("moqui." + this.storageKey); } catch (err) { saved = null; }
            if (!saved && qvt.config && qvt.config.preferences) saved = qvt.config.preferences[this.storageKey] || null;
            if (Number(saved) > 0) this.side = Number(saved);
        },
        mounted() {
            const el = this.$refs.root;
            this.width = el.clientWidth;
            this.measure();
            if (root.ResizeObserver) {
                this.observer = moqui.observeContent(el, () => { this.width = el.clientWidth; this.measure(); });
                this.observer.observe(el);
            }
            this.onResize = () => this.measure();
            if (root.addEventListener) root.addEventListener("resize", this.onResize);
        },
        beforeUnmount() {
            if (this.observer) this.observer.disconnect();
            if (this.saveTimer) clearTimeout(this.saveTimer);
            if (this.onResize && root.removeEventListener) root.removeEventListener("resize", this.onResize);
        }
    });

    // The rows of the shell drawer from the menu data (navMenuList, /menuData): flat, opened along the current path alone, as the
    // menu data has the subscreens of the path's screens only. The subscreens of navMenuList[0], the apps root, are the apps,
    // without a row for the root itself; a root with no subscreens is the app itself. Under the open app its
    // subscreens are the top-level screens, level 1, one below the apps; each deeper screen is a level more. A screen on the path
    // with no subscreens and a screen after it has that one as its child; the last screen's saved finds are its children. A screen
    // on the path whose active subscreen has its title (its own list) gives way to it, its subtree a level up. Each row:
    // {key, kind (app, screen or find), level, title, image, imageType, to (none for a disabled link), onPath, current (the
    // screen shown, or its active saved find), inApp (a row of the open app, its own row too), group, and caption on the first
    // row of a run of siblings in one group}. Pure, for the node tests.
    moqui.drawerRows = (navMenuList) => {
        const list = Array.isArray(navMenuList) ? navMenuList.filter(Boolean) : [];
        const rows = [];
        if (!list.length) return rows;
        const hasRoot = Array.isArray(list[0].subscreens) && list[0].subscreens.length > 0;
        const appIndex = hasRoot ? 1 : 0;
        const lastIndex = list.length - 1;
        const findActive = (list[lastIndex].savedFinds || []).some((find) => find && find.active);
        // the row of an entry at menu index index: an app at appIndex, else a screen one level below its app, deeper along the active path
        const row = (entry, index, kind, onPath, current) => ({
            key: (entry.path || entry.name || entry.title || "") + (kind === "find" ? "#" + (entry.name || "") : ""),
            kind: kind || (index === appIndex ? "app" : "screen"), level: Math.max(0, index - appIndex),
            title: entry.title || entry.name || "", image: entry.image || "", imageType: entry.imageType || "",
            to: entry.disableLink ? "" : (entry.pathWithParams || entry.path || ""), onPath: !!onPath, current: !!current,
            inApp: !!onPath && index >= appIndex, group: kind === "find" ? "" : (entry.group || "")
        });
        const walk = (index) => {
            const entry = list[index];
            if (!entry) return;
            const subscreens = Array.isArray(entry.subscreens) ? entry.subscreens.filter(Boolean) : [];
            const finds = Array.isArray(entry.savedFinds) ? entry.savedFinds.filter(Boolean) : [];
            if (!(hasRoot && index === 0)) rows.push(row(entry, index, null, true, index === lastIndex && !findActive));
            if (subscreens.length) {
                subscreens.forEach((subscreen) => {
                    if (subscreen.active && list[index + 1]) walk(index + 1);
                    else rows.push(Object.assign(row(subscreen, index + 1, null, false, false), { inApp: index >= appIndex }));
                });
            } else if (finds.length) {
                finds.forEach((find) => rows.push(Object.assign(row(find, index + 1, "find", false, !!find.active), { inApp: index >= appIndex })));
            } else if (index < lastIndex) {
                walk(index + 1);
            }
        };
        walk(0);
        // a screen whose active child is its own list (same title) shows the list in its place: drop the parent row and pull the
        // parent's whole subtree (the list wherever it is among its siblings, and the siblings too) up one level, so the menu never
        // reads "Work items > Work items"; an app keeps its row
        for (let i = 0; i < rows.length; i++) {
            const parent = rows[i];
            if (parent.kind !== "screen" || !parent.onPath) continue;
            let end = i + 1;
            while (end < rows.length && rows[end].level > parent.level) end++;
            const child = rows.slice(i + 1, end).find((row) => row.onPath && row.level === parent.level + 1);
            if (!child || child.title !== parent.title) continue;
            rows.splice(i, 1);
            for (let j = i; j < end - 1; j++) rows[j].level--;
            i--;
        }
        // a menu group (the menu data's group, a menu-group): the first row of each run of siblings that share one has it as
        // its caption, drawn above it; a row with no group has none
        rows.forEach((item, i) => {
            if (!item.group) return;
            let before = null;
            for (let j = i - 1; j >= 0 && rows[j].level >= item.level; j--) {
                if (rows[j].level === item.level) { before = rows[j]; break; }
            }
            if (!before || before.kind !== item.kind || before.group !== item.group) item.caption = item.group;
        });
        return rows;
    };

    // The rows of the rail (the drawer in mini): those of moqui.drawerRows three levels deep (the apps, the open app's
    // top-level screens and the open one's subscreens), without captions. When the current row is deeper, the row of its
    // path at the deepest level shown is current in its place, so the rail always marks where the user is. Pure, for the node tests.
    moqui.drawerMiniRows = (rows) => {
        const list = Array.isArray(rows) ? rows : [];
        const deepest = 2;
        const hiddenCurrent = list.some((row) => row.current && row.level > deepest);
        return list.filter((row) => row.level <= deepest).map((row) => {
            const shown = Object.assign({}, row);
            delete shown.caption;
            if (hiddenCurrent && row.onPath && row.level === deepest) shown.current = true;
            return shown;
        });
    };

    // The sizes of the shell drawer, in px: a dragged width is kept within [min, max] (and at most half the window), and a
    // drag to under snap makes it the rail (miniWidth wide); dragged past snap again, the rail opens at min or more.
    moqui.drawerSizes = { min: 180, max: 480, miniWidth: 56, snap: 140, width: 260 };
    const drawerMax = (viewport) => {
        const sizes = moqui.drawerSizes;
        const view = Number(viewport) > 0 ? Number(viewport) : 0;
        return view ? Math.min(sizes.max, Math.max(sizes.min, Math.floor(view / 2))) : sizes.max;
    };
    // The drawer's width from the saved one (QUASAR_LEFT_WIDTH) and the window's width: the saved width within the limits,
    // else the default. Pure, for the node tests.
    moqui.drawerWidth = (saved, viewport) => {
        const sizes = moqui.drawerSizes;
        const width = Number(saved) > 0 ? Math.round(Number(saved)) : sizes.width;
        return Math.min(Math.max(width, sizes.min), drawerMax(viewport));
    };
    // The drawer after a drag of its right border to x px from its left edge: {mini: true} under snap (the width is
    // left as it was), else {mini: false, width} with the width within the limits. Pure, for the node tests.
    moqui.drawerResize = (options) => {
        const opts = options || {};
        const x = Number(opts.x) || 0;
        if (x < moqui.drawerSizes.snap) return { mini: true };
        return { mini: false, width: moqui.drawerWidth(x, opts.viewport) };
    };

    // The shell drawer: the rows of moqui.drawerRows, or in mini (the rail) those of moqui.drawerMiniRows as icons, a nested
    // row's smaller and set in by its level. A row with no image has the first letter of its title. Routed QItems activate
    // on keyup; prevent a second, native Enter click on keydown.
    component("m-menu-drawer", {
        name: "mMenuDrawer",
        props: { mini: Boolean },
        template:
            '<q-list dense class="m-drawer" :class="{\'m-drawer-mini\': mini}">' +
                '<template v-for="row in shownRows" :key="row.key">' +
                '<q-item-label v-if="row.caption && !mini" header class="m-drawer-group" :class="{\'m-drawer-in-app\': row.inApp}" :style="rowStyle(row)">{{row.caption}}</q-item-label>' +
                '<q-item :to="row.to || undefined" :clickable="!!row.to" :title="mini ? undefined : row.title" @keydown.enter.prevent' +
                        ' :class="rowClass(row)" :style="rowStyle(row)">' +
                    '<q-item-section v-if="mini || row.kind === \'app\' || row.image || row.kind === \'find\'" avatar>' +
                        '<q-icon v-if="row.kind === \'find\' && !row.image" name="sym_o_bookmark" size="xs"></q-icon>' +
                        '<m-menu-icon v-else-if="row.image && row.imageType === \'icon\'" :name="row.image" :size="iconSize(row)"></m-menu-icon>' +
                        '<img v-else-if="row.image" :src="row.image" :alt="row.title" :height="imageHeight(row)" class="invertible">' +
                        '<span v-else class="m-drawer-letter">{{row.title.charAt(0)}}</span>' +
                    '</q-item-section>' +
                    '<q-item-section v-if="!mini"><div class="ellipsis">{{row.title}}</div></q-item-section>' +
                    '<q-tooltip v-if="mini" anchor="center right" self="center left">{{row.title}}</q-tooltip>' +
                '</q-item>' +
                '</template>' +
            '</q-list>',
        computed: {
            rows() { return moqui.drawerRows(this.$root.navMenuList); },
            shownRows() { return this.mini ? moqui.drawerMiniRows(this.rows) : this.rows; },
            currentKey() { const row = this.shownRows.find((row) => row.current); return row ? row.key : null; }
        },
        watch: {
            // Keep the app heading and parent screens in view. In a long menu bring the current row
            // at least halfway up the drawer so there is also room for its children.
            currentKey: {
                immediate: true,
                handler() {
                    this.$nextTick(() => {
                        const list = this.$el;
                        const container = list && list.closest ? list.closest(".q-scrollarea__container") : null;
                        const item = list && list.querySelector ? list.querySelector(".m-drawer-current") : null;
                        if (!container || !item) return;
                        const app = list.querySelector(".m-drawer-app.m-drawer-in-app") || item;
                        const origin = container.getBoundingClientRect().top - container.scrollTop;
                        const top = Math.max(app.getBoundingClientRect().top,
                            item.getBoundingClientRect().top - container.clientHeight / 2);
                        container.scrollTop = Math.max(0, top - origin);
                    });
                }
            }
        },
        methods: {
            // the left padding of the row's level, and where a nested row's guide line goes: under its parent's title; in the
            // rail the icon is set in 8px a level, the guide line at the left of its level
            rowStyle(row) {
                if (this.mini) return row.level > 0 ? { paddingLeft: (8 * row.level) + "px", "--m-guide": (4 + 8 * (row.level - 1)) + "px" } : null;
                const style = { paddingLeft: (8 + 12 * row.level) + "px" };
                if (row.level > 0) style["--m-guide"] = (12 + 12 * (row.level - 1)) + "px";
                return style;
            },
            rowClass(row) {
                return ["m-drawer-" + row.kind, "m-drawer-level-" + Math.min(row.level, 2), { "m-drawer-on-path": row.onPath, "m-drawer-current": row.current,
                    "m-drawer-in-app": row.inApp, "m-drawer-nested": row.level > 0 }];
            },
            // an app's icon is larger than a screen's; in the rail a nested one is smaller a level
            iconSize(row) {
                if (row.kind === "app") return "sm";
                return this.mini ? (row.level > 1 ? "15px" : "18px") : "xs";
            },
            imageHeight(row) {
                if (row.kind === "app") return 18;
                return this.mini && row.level > 1 ? 13 : 14;
            }
        }
    });

    // The image of a menu entry whose imageType is icon, in the drawer, the breadcrumbs and the screen history: q-icon for a Quasar
    // icon name, an i element with the classes for CSS classes (moqui.isIconClass).
    component("m-menu-icon", {
        name: "mMenuIcon",
        props: { name: String, size: String },
        template: '<i v-if="isClass" :class="name"></i><q-icon v-else :name="name" :size="size"></q-icon>',
        computed: { isClass() { return moqui.isIconClass(this.name); } }
    });

    /* ========== status ========== */

    // How a status-bar draws what org.moqui.ui.StatusServices.get#StatusBar answered (style-guide §3.3, §5.2): each stage a chip,
    // the current one filled in its color, a done one tinted with a check, one to come outlined and muted; each transition a
    // button, the next stage the filled primary action, the others tonal (negative for those that end badly), with the
    // confirmation "Label: title?". labels (a server-static screen's status-bar labels, read as moqui.listViews.labels reads a
    // board's column-labels) titles a stage, the current status and a transition without a name of its own (named) by status id
    // over the description. Pure, for the node tests; m-status-bar binds what it gives.
    moqui.statusBarView = (bar, options) => {
        const opts = options || {};
        const data = bar && typeof bar === "object" ? bar : {};
        const titles = opts.labels ? moqui.listViews.labels(opts.labels) : null;
        const titled = (statusId, label) => (titles && Object.prototype.hasOwnProperty.call(titles, String(statusId)) ? titles[String(statusId)] : label);
        const color = (value) => (value === null || value === undefined || value === "" ? "grey-7" : String(value));
        // white cannot be read on the light ones (1.7 to 1 on warning, 2.6 on positive)
        const textOn = (value) => (["warning", "positive"].includes(value) ? "dark" : "white");
        const stages = (Array.isArray(data.stages) ? data.stages : []).filter((stage) => stage && stage.statusId).map((stage) => {
            const state = stage.state === "current" || stage.state === "done" ? stage.state : "todo";
            const chip = state === "current" ? { color: color(stage.color), "text-color": textOn(stage.color), class: "q-ma-none text-weight-medium m-status-current" } :
                state === "done" ? { icon: "sym_o_check", class: "q-ma-none m-tonal text-grey-8 m-status-done" } :
                    { outline: true, class: "q-ma-none text-grey-7 m-status-todo" };
            return { statusId: String(stage.statusId), label: String(titled(stage.statusId, stage.label) || stage.statusId), state, chip };
        });
        const title = opts.title ? String(opts.title) : "";
        const buttons = (Array.isArray(data.transitions) ? data.transitions : []).filter((tr) => tr && tr.toStatusId).map((tr) => {
            const label = String((tr.named ? tr.label : titled(tr.toStatusId, tr.label)) || tr.toStatusId);
            const button = tr.isNext ? { color: "primary", class: "m-status-next" } :
                { class: "m-btn-tonal " + (tr.isDanger ? "text-negative" : "text-primary") };
            return { toStatusId: String(tr.toStatusId), label, isNext: !!tr.isNext, isDanger: !!tr.isDanger, button,
                confirm: opts.confirm === false ? null : label + (title ? ": " + title : "") + "?" };
        });
        const current = data.current && titles && data.current.statusId != null ?
            Object.assign({}, data.current, { label: titled(data.current.statusId, data.current.label) }) : data.current || null;
        return { current, stages, buttons };
    };

    // The status-bar element: the stage chips and, with an action (the transition), the buttons that post it with the new status
    // in parameterName and the parameters, each in an m-form, so the answer (the screen again, with the new status) is followed
    // as any form's. The server-merged macros write the bar's data in; a server-static screen gives the status and the bar is
    // asked of the root screen's statusBar transition (barUrl), again when the status changes.
    // A status-bar's shortcuts (F2 on its buttons): "OrderApproved:a, OrderCompleted:F", or a map, to {statusId: key}, each key one
    // character that is not a space, as a shortcut attribute is read (ScreenQvt.js keyOf).
    moqui.statusShortcuts = (value) => {
        const out = {};
        const add = (statusId, key) => {
            const id = String(statusId === null || statusId === undefined ? "" : statusId).trim();
            const chars = Array.from(String(key === null || key === undefined ? "" : key).trim());
            if (id && chars.length === 1 && !/[\s\x00-\x1f\x7f-\x9f]/.test(chars[0])) out[id] = chars[0];
        };
        if (value && typeof value === "object" && !Array.isArray(value)) Object.keys(value).forEach((id) => add(id, value[id]));
        else String(value || "").split(",").forEach((pair) => { const at = pair.indexOf(":"); if (at > 0) add(pair.slice(0, at), pair.slice(at + 1)); });
        return out;
    };

    // shortcuts: the screen keys of its buttons by the status they move to (moqui.statusShortcuts), pressed as a click like any
    // data-shortcut element (moqui.keymap.screenBindings), so the confirmation is the button's.
    component("m-status-bar", {
        name: "mStatusBar",
        props: { id: String, bar: Object, barUrl: { type: String, default: "/statusBar" }, statusId: String, statusTypeId: String, statusFlowId: String,
            stages: [Array, String], allowedStatusIds: [Array, String], readOnly: Boolean, action: String, parameters: Object,
            parameterName: { type: String, default: "statusId" }, title: String, confirm: { type: Boolean, default: true }, labels: [Object, Array, String],
            shortcuts: [Object, String] },
        data() { return { loaded: null }; },
        template:
            '<div class="m-status-bar row items-center" :id="id" :data-status="view.current ? view.current.statusId : null">' +
                '<div class="m-status-stages row items-center">' +
                    '<template v-for="(stage, index) in view.stages" :key="stage.statusId + \':\' + index">' +
                        '<q-icon v-if="index" name="sym_o_chevron_right" size="xs" class="m-muted m-status-sep"></q-icon>' +
                        '<q-chip dense square :ripple="false" v-bind="stage.chip" :data-stage="stage.statusId" :data-state="stage.state">{{ stage.label }}</q-chip>' +
                    '</template>' +
                '</div>' +
                '<div v-if="action && view.buttons.length" class="m-status-actions row items-center">' +
                    '<m-form v-for="item in view.buttons" :key="item.toStatusId" :action="action" :fields-initial="fieldsOf(item)" class="m-status-form">' +
                        '<q-btn dense no-caps unelevated type="submit" v-bind="item.button" :label="item.label" :data-confirm="item.confirm"' +
                            ' :data-to-status="item.toStatusId" :data-shortcut="keys[item.toStatusId] || undefined"' +
                            ' :aria-keyshortcuts="keys[item.toStatusId] ? moqui.keymap.shortcutAria(keys[item.toStatusId]) : undefined">' +
                            '<span v-if="keys[item.toStatusId]" class="m-kbd m-shortcut" aria-hidden="true">{{keys[item.toStatusId]}}</span></q-btn>' +
                    '</m-form>' +
                '</div>' +
            '</div>',
        computed: {
            view() { return moqui.statusBarView(this.bar || this.loaded, { title: this.title, confirm: this.confirm, labels: this.labels }); },
            keys() { return moqui.statusShortcuts(this.shortcuts); },
            requestKey() {
                if (this.bar) return null;
                const list = (value) => (Array.isArray(value) ? value.join(",") : value || "");
                return [this.statusId || "", this.statusTypeId || "", this.statusFlowId || "", list(this.stages), this.readOnly ? "ro" : list(this.allowedStatusIds)].join("|");
            }
        },
        watch: { requestKey() { this.load(); } },
        methods: {
            fieldsOf(item) { return Object.assign({}, this.parameters || {}, { [this.parameterName || "statusId"]: item.toStatusId }); },
            load() {
                if (this.bar || !this.statusId) { this.loaded = null; return; }
                const list = (value) => (Array.isArray(value) ? value.join(",") : value || "");
                const params = { statusId: this.statusId, statusTypeId: this.statusTypeId || "", statusFlowId: this.statusFlowId || "", stages: list(this.stages) };
                if (this.readOnly) params.readOnly = "true";
                else if (this.allowedStatusIds !== undefined && this.allowedStatusIds !== null) params.allowedStatusIds = list(this.allowedStatusIds);
                const base = this.$root && this.$root.appRootPath ? this.$root.appRootPath : "";
                moqui.request(base + this.barUrl, { params, load: moqui.loadFor(this) }).then((result) => { this.loaded = result.json || null; }, moqui.handleAjaxError);
            }
        },
        mounted() { this.load(); }
    });

    /* ========== list views: a form-list as a board or a calendar ========== */

    // The views of a form-list (style-guide §3.6, §3.7, §8.2; form-list views, view-board, view-calendar): the same rows, filters,
    // saved finds and page as the list, shown as cards in columns by a field or on a calendar. The rows are the list's page (the
    // server-merged macros write them in, an m-static-form-list hands over the ones it fetched), so a filter, a sort, a saved find or
    // another page changes what both views show. The helpers are pure, for the node tests (WebrootVue.qvt.views.test.js);
    // m-list-views draws them. Times are wall clock in the user's time zone as UTC day numbers and minutes, so the browser's own zone
    // never counts: a row's time stamp (epoch millis) is read in the zone, and a moved one is posted back as epoch millis.
    const lvText = (value) => (value === null || value === undefined ? "" : String(value));
    const lvLocalize = (text) => moqui.t(text);
    // the levels a tree is expanded to
    const lvTreeLevels = () => ["1", "2", "3"].map((value) => ({ value, label: lvLocalize("Level") + " " + value })).concat([{ value: "all", label: lvLocalize("All") }]);
    const LV_DAY_MS = 86400000;
    const LV_PALETTE = ["primary", "secondary", "accent", "info", "positive", "warning", "negative"];
    const lvFormatters = {};
    const lvFormatter = (tz) => {
        const key = tz || "";
        if (lvFormatters[key]) return lvFormatters[key];
        const options = { hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric" };
        let made;
        try { made = new Intl.DateTimeFormat("en-US", Object.assign({ timeZone: tz || undefined }, options)); } catch (err) { made = new Intl.DateTimeFormat("en-US", options); }
        lvFormatters[key] = made;
        return made;
    };
    moqui.listViews = {
        icons: { list: "sym_o_view_list", board: "sym_o_view_kanban", calendar: "sym_o_calendar_month", tree: "sym_o_account_tree" },
        modeIcons: { month: "sym_o_calendar_view_month", week: "sym_o_calendar_view_week", day: "sym_o_calendar_view_day", list: "sym_o_view_agenda" },
        palette: LV_PALETTE,
        // The views offered: the views attribute (a comma list or a list) without the ones that have no element, else list and each
        // element there is; list stays in the list wherever it is named.
        views(views, board, calendar, tree) {
            const has = { list: true, board: !!board, calendar: !!calendar, tree: !!tree };
            const named = (Array.isArray(views) ? views : lvText(views).split(",")).map((name) => lvText(name).trim()).filter((name) => has[name]);
            const out = named.filter((name, index) => named.indexOf(name) === index);
            if (out.length) return out;
            return ["list"].concat(board ? ["board"] : [], calendar ? ["calendar"] : [], tree ? ["tree"] : []);
        },
        // The board as grouped by field (view-board group-fields): the board itself for its own group-field, else the board with that
        // field, the group's columns and flow (a status field's), and none of the default field's column-order, column-labels, status
        // type and parameter name.
        boardFor(board, field) {
            if (!board || !field || field === board.groupField) return board;
            const group = (board.groups || []).find((entry) => entry.field === field);
            if (!group) return board;
            return Object.assign({}, board, { groupField: field, columns: group.columns || null, flow: group.flow || null, columnOrder: [], columnLabels: null,
                statusTypeId: null, statusFlowId: null, parameterName: null });
        },
        // The find of the list's screen without its paging and the client's own keys, for a request of the views (range-find,
        // all-rows, a tree's level); without the names in drop (a tree's parent field and its operators)
        findParams(shown, drop) {
            const out = {};
            const paging = ["pageIndex", "pageSize", "pageNoLimit", "moquiFormName", "moquiListRows", "moquiSessionToken", "lastStandalone", "renderMode", "view", "peekId", "treeLevel"];
            const dropped = moqui.listViews.list(drop);
            Object.keys(shown || {}).forEach((name) => {
                if (paging.includes(name) || shown[name] === null || shown[name] === undefined) return;
                if (dropped.some((field) => name === field || name.indexOf(field + "_") === 0)) return;
                out[name] = shown[name];
            });
            return out;
        },
        // the rows of a form request's answer: the list's (listName), else the first list in it, else the answer when it is a list
        answerRows(json, listName) {
            if (Array.isArray(json)) return json;
            if (!json || typeof json !== "object") return [];
            if (listName && Array.isArray(json[listName])) return json[listName];
            const found = Object.values(json).find(Array.isArray);
            return Array.isArray(found) ? found : [];
        },
        // a list attribute: a list, or comma text
        list(value) {
            if (Array.isArray(value)) return value.map(lvText).map((item) => item.trim()).filter((item) => item);
            return lvText(value).split(",").map((item) => item.trim()).filter((item) => item);
        },
        isStatusField(name) { return /^statusId$|StatusId$/.test(lvText(name)); },
        // a board's column-labels (columnLabels): an object of a column's value to its title, each an own property (looked up with
        // hasOwnProperty, so a value such as constructor is no inherited member), from an object, a Map, value:title comma text or a
        // list of value:title texts or [value, title] pairs (a server-static screen's expression); a value with an empty title is
        // left out
        labels(value) {
            const out = {};
            const put = (key, title) => {
                const name = lvText(key).trim();
                const text = lvText(title).trim();
                if (name && text) Object.defineProperty(out, name, { value: text, enumerable: true, writable: true, configurable: true });
            };
            const pair = (entry) => {
                if (Array.isArray(entry)) { put(entry[0], entry[1]); return; }
                const text = lvText(entry);
                const cut = text.indexOf(":");
                if (cut > 0) put(text.slice(0, cut), text.slice(cut + 1));
            };
            if (typeof value === "string") value.split(",").forEach(pair);
            else if (Array.isArray(value)) value.forEach(pair);
            else if (value instanceof Map) value.forEach((title, key) => put(key, title));
            else if (value && typeof value === "object") Object.keys(value).forEach((key) => put(key, value[key]));
            return out;
        },
        // a row's text for a field: what the list shows (its _display text) when the row has one, else the value
        text(row, field) {
            if (!row || !field) return "";
            const shown = row[field + "_display"];
            return lvText(shown !== undefined && shown !== null && shown !== "" ? shown : row[field]);
        },
        number(value) {
            if (value === null || value === undefined || value === "") return 0;
            const number = typeof value === "number" ? value : parseFloat(String(value).replace(/[^0-9.eE+-]/g, ""));
            return isNaN(number) ? 0 : number;
        },
        // the key fields of a row as parameters, for the transition a move posts
        keyParams(row, keyFields) {
            const out = {};
            moqui.listViews.list(keyFields).forEach((name) => { if (row && row[name] !== undefined && row[name] !== null) out[name] = lvText(row[name]); });
            return out;
        },
        // a semantic color for a value: the map's (status colors, a color-map attribute), else one of the brand palette by the value's hash,
        // so the same value always has the same color
        colorOf(value, colors) {
            const key = lvText(value);
            if (colors && colors[key]) return String(colors[key]);
            if (!key) return "grey-7";
            let hash = 0;
            for (let i = 0; i < key.length; i++) hash = (hash * 31 + key.charCodeAt(i)) | 0;
            return LV_PALETTE[Math.abs(hash) % LV_PALETTE.length];
        },
        // A color's text class on a tinted chip, and whether white text reads on it filled (warning is light).
        lightColor(color) { return /^(warning|yellow|amber|lime|grey-[1-4]|white)/.test(lvText(color)); },

        // The columns of a board: the known columns in order (the status flow's, or column-order's, with their labels and colors),
        // then a column for each other value the rows have, in the order of the rows; each with its rows, count and sum. moved holds the
        // value of a card moved here, until the list loads again.
        // The controls of a card whose click is their own, not the card's: links, buttons, form fields and labels, Quasar's buttons,
        // fields, toggles and clickable chips, an in-place edit (m-editable), anything with a button-like role or marked data-card-control.
        controlSelector: "a, button, input, select, textarea, label, summary, [contenteditable='true'], [contenteditable=''], [role='button'], " +
            "[role='checkbox'], [role='switch'], [role='combobox'], [role='link'], [role='menuitem'], .q-btn, .q-field, .q-toggle, .q-checkbox, " +
            ".q-radio, .q-chip--clickable, .editable-label, .q-popup-edit, [data-card-control]",
        // whether a click on target (inside card) was on one of the card's controls
        onControl(target, card) {
            if (!target || typeof target.closest !== "function") return false;
            const hit = target.closest(moqui.listViews.controlSelector);
            if (!hit || hit === card) return false;
            return !card || typeof card.contains !== "function" || card.contains(hit);
        },
        boardColumns(items, board, known, moved) {
            const lv = moqui.listViews;
            const cfg = board || {};
            const group = cfg.groupField;
            const given = Array.isArray(known) ? known : [];
            // column-labels: the app's titles of the columns it names, over the descriptions
            const titles = lv.labels(cfg.columnLabels);
            const titleOf = (key) => (Object.prototype.hasOwnProperty.call(titles, key) ? titles[key] : "");
            const columns = [];
            // by a column's value, with no prototype: a value such as constructor is no inherited member
            const byValue = Object.create(null);
            const labelInRows = (value) => {
                const hit = (items || []).find((item) => lvText(item.row[group]) === value);
                return hit ? lv.text(hit.row, group) : "";
            };
            const add = (value, label, color) => {
                const key = lvText(value);
                if (byValue[key]) return byValue[key];
                const column = { value: key, label: titleOf(key) || label || labelInRows(key) || key || lvLocalize("None"), color: color || "", items: [], count: 0, sum: 0 };
                byValue[key] = column;
                columns.push(column);
                return column;
            };
            const knownOf = (value) => given.find((column) => lvText(column.value) === value);
            const order = lv.list(cfg.columnOrder);
            if (order.length) order.forEach((value) => { const found = knownOf(value); add(value, found && found.label, found && found.color); });
            else given.forEach((column) => add(column.value, column.label, column.color));
            (items || []).forEach((item) => {
                const over = moved && moved[item.index];
                const value = lvText(over && over.group !== undefined ? over.group : item.row[group]);
                // a value outside column-order: the label and color the server sent for it (a status's description), else the row's text
                const found = byValue[value] ? null : knownOf(value);
                const column = byValue[value] || add(value, (found && found.label) || lv.text(item.row, group), (found && found.color) || "");
                column.items.push(item);
                column.count++;
                if (cfg.sumField) column.sum += lv.number(item.row[cfg.sumField]);
            });
            return columns;
        },

        // ---- time: UTC day numbers and minutes of the wall clock in a zone ----
        dayOf(year, month, day) { return Math.floor(Date.UTC(year, month - 1, day) / LV_DAY_MS); },
        ymd(day) { const d = new Date(day * LV_DAY_MS); return { y: d.getUTCFullYear(), m: d.getUTCMonth() + 1, d: d.getUTCDate(), dow: d.getUTCDay() }; },
        dayKey(day) { const p = moqui.listViews.ymd(day); return p.y + "-" + String(p.m).padStart(2, "0") + "-" + String(p.d).padStart(2, "0"); },
        wall(millis, tz) {
            const parts = {};
            lvFormatter(tz).formatToParts(new Date(Number(millis))).forEach((part) => { parts[part.type] = part.value; });
            let hour = Number(parts.hour);
            if (hour === 24) hour = 0;
            return { day: moqui.listViews.dayOf(Number(parts.year), Number(parts.month), Number(parts.day)), minutes: hour * 60 + Number(parts.minute) };
        },
        // the epoch millis of a wall clock time in a zone (the later of the two in a fall-back hour, the shifted one in a spring-forward gap)
        millis(day, minutes, tz) {
            const target = day * LV_DAY_MS + minutes * 60000;
            let guess = target;
            for (let i = 0; i < 3; i++) {
                const shown = moqui.listViews.wall(guess, tz);
                const diff = target - (shown.day * LV_DAY_MS + shown.minutes * 60000);
                if (diff === 0) return guess;
                guess += diff;
            }
            return guess;
        },
        today(tz, now) { return moqui.listViews.wall(now === undefined ? Date.now() : now, tz); },
        // A value of a row as a time: epoch millis (a time stamp as the server sends one) in the zone, a date (yyyy-MM-dd) as a date
        // only, a wall clock text (yyyy-MM-dd HH:mm) as it is, other text with a zone by Date.parse; null for nothing.
        parseTime(value, tz) {
            const lv = moqui.listViews;
            if (value === null || value === undefined || value === "") return null;
            if (typeof value === "number") return Object.assign(lv.wall(value, tz), { dateOnly: false });
            const text = String(value).trim();
            if (/^-?\d{9,}$/.test(text)) return Object.assign(lv.wall(Number(text), tz), { dateOnly: false });
            let match = /^(\d{4})-(\d\d)-(\d\d)$/.exec(text);
            if (match) return { day: lv.dayOf(+match[1], +match[2], +match[3]), minutes: 0, dateOnly: true };
            match = /^(\d{4})-(\d\d)-(\d\d)[T ](\d\d):(\d\d)(?::\d\d(?:\.\d+)?)?$/.exec(text);
            if (match) return { day: lv.dayOf(+match[1], +match[2], +match[3]), minutes: +match[4] * 60 + +match[5], dateOnly: false };
            const parsed = Date.parse(text);
            return isNaN(parsed) ? null : Object.assign(lv.wall(parsed, tz), { dateOnly: false });
        },
        // what a moved time posts: a date for a date-only value, else epoch millis of the wall clock in the zone
        timeOut(abs, dateOnly, tz) {
            const day = Math.floor(abs / 1440);
            return dateOnly ? moqui.listViews.dayKey(day) : String(moqui.listViews.millis(day, abs - day * 1440, tz));
        },
        // wall clock text for a form field (m-date-time): yyyy-MM-dd HH:mm, or yyyy-MM-dd
        timeText(abs, dateOnly) {
            const day = Math.floor(abs / 1440);
            const minutes = abs - day * 1440;
            return moqui.listViews.dayKey(day) + (dateOnly ? "" : " " + String(Math.floor(minutes / 60)).padStart(2, "0") + ":" + String(minutes % 60).padStart(2, "0"));
        },
        weekStart(day, firstDay) {
            const dow = moqui.listViews.ymd(day).dow;
            return day - ((dow - (firstDay || 0) + 7) % 7);
        },
        monthStart(day) { const p = moqui.listViews.ymd(day); return moqui.listViews.dayOf(p.y, p.m, 1); },
        // the weeks of the month of anchor: from the week of its first day through the week of its last
        monthWeeks(anchor, firstDay) {
            const lv = moqui.listViews;
            const p = lv.ymd(anchor);
            const first = lv.dayOf(p.y, p.m, 1);
            const last = lv.dayOf(p.m === 12 ? p.y + 1 : p.y, p.m === 12 ? 1 : p.m + 1, 1) - 1;
            const weeks = [];
            for (let start = lv.weekStart(first, firstDay); start <= last; start += 7) {
                const days = [];
                for (let i = 0; i < 7; i++) days.push(start + i);
                weeks.push(days);
            }
            return weeks;
        },
        // a month, week or day later or earlier
        shift(anchor, mode, by) {
            const lv = moqui.listViews;
            if (mode === "week") return anchor + 7 * by;
            if (mode === "day") return anchor + by;
            const p = lv.ymd(anchor);
            const months = p.y * 12 + (p.m - 1) + by;
            const year = Math.floor(months / 12);
            const month = months - year * 12 + 1;
            const length = lv.dayOf(month === 12 ? year + 1 : year, month === 12 ? 1 : month + 1, 1) - lv.dayOf(year, month, 1);
            return lv.dayOf(year, month, Math.min(p.d, length));
        },
        // The days a calendar mode shows ({first, last}): the month's weeks, the week, the day, or for the list (agenda) the anchor's month.
        visibleDays(mode, anchor, firstDay) {
            const lv = moqui.listViews;
            if (mode === "week") { const start = lv.weekStart(anchor, firstDay); return { first: start, last: start + 6 }; }
            if (mode === "day") return { first: anchor, last: anchor };
            if (mode === "month") { const weeks = lv.monthWeeks(anchor, firstDay); return { first: weeks[0][0], last: weeks[weeks.length - 1][6] }; }
            const p = lv.ymd(anchor);
            return { first: lv.monthStart(anchor), last: lv.dayOf(p.m === 12 ? p.y + 1 : p.y, p.m === 12 ? 1 : p.m + 1, 1) - 1 };
        },
        // The finds of a calendar's dates (view-calendar range-find): the list's find with the start and end field range added
        // ({field}_from and {field}_thru, as search-form-inputs reads them) and no paging, a day wider on each side (a date field
        // reads a time stamp in UTC), as epoch millis. With an end field two: what overlaps the dates (starts before their end and ends
        // after their start), and what starts in them (an event with no end); else what starts in them.
        rangeFinds(cal, days, tz) {
            const lv = moqui.listViews;
            const from = String(lv.millis(days.first - 1, 0, tz));
            const thru = String(lv.millis(days.last + 2, 0, tz) - 1);
            const starts = { pageNoLimit: "true" };
            starts[cal.startField + "_from"] = from;
            starts[cal.startField + "_thru"] = thru;
            if (!cal.endField) return [starts];
            const overlaps = { pageNoLimit: "true" };
            overlaps[cal.startField + "_thru"] = thru;
            overlaps[cal.endField + "_from"] = from;
            return [overlaps, starts];
        },
        // The rows of a range's finds as the calendar's items, each once (by its key fields, else all its values): a row on the list's
        // page is that item (its index, so its card_{index} slot, and its values as the page has them), another is an item of its own
        // with an index from 100000.
        rangeItems(pageItems, lists, keyFields) {
            const keys = moqui.listViews.list(keyFields);
            const keyOf = (row) => JSON.stringify(keys.length ? keys.map((name) => lvText(row[name])) : row);
            const page = {};
            (pageItems || []).forEach((item) => { page[keyOf(item.row)] = item; });
            const seen = new Set();
            const out = [];
            let next = 100000;
            (lists || []).forEach((rows) => (Array.isArray(rows) ? rows : []).forEach((row) => {
                if (!row || typeof row !== "object" || row._moquiRowType) return;
                const key = keyOf(row);
                if (seen.has(key)) return;
                seen.add(key);
                out.push(page[key] || { index: next++, row });
            }));
            return out;
        },

        // The events of a calendar: each row with a start, its title, color and resource; start and end are minutes from the epoch day 0 of
        // the wall clock (end exclusive). An all-day event (a date-only start, or the all-day field Y) covers whole days: a date-only end is the
        // last day, a time stamp end at midnight the day after. A timed event without an end is an hour long. moved and preview hold where a
        // drag put an event ({start, end, resource} in the same minutes).
        events(items, cal, tz, moved, preview) {
            const lv = moqui.listViews;
            const cfg = cal || {};
            const out = [];
            (items || []).forEach((item) => {
                const row = item.row;
                const start = lv.parseTime(row[cfg.startField], tz);
                if (!start) return;
                const end = cfg.endField ? lv.parseTime(row[cfg.endField], tz) : null;
                const flag = cfg.allDayField ? lvText(row[cfg.allDayField]) : "";
                const allDay = start.dateOnly || flag === "Y" || flag === "true";
                let from = start.day * 1440 + (allDay ? 0 : start.minutes);
                let thru;
                if (allDay) {
                    const endDay = end ? (end.dateOnly || end.minutes > 0 ? end.day + 1 : end.day) : start.day + 1;
                    thru = Math.max(endDay, start.day + 1) * 1440;
                } else {
                    thru = end ? end.day * 1440 + end.minutes : from + 60;
                    if (thru <= from) thru = from + 30;
                }
                let resource = cfg.resourceField ? lvText(row[cfg.resourceField]) : null;
                const over = (preview && preview.index === item.index ? preview : null) || (moved && moved[item.index]) || null;
                if (over) {
                    if (over.start !== undefined) from = over.start;
                    if (over.end !== undefined) thru = over.end;
                    if (over.resource !== undefined && over.resource !== null) resource = over.resource;
                }
                const colorValue = cfg.colorField ? row[cfg.colorField] : null;
                out.push({ index: item.index, key: String(item.index), row, title: lv.text(row, cfg.titleField) || lvLocalize("(no title)"), allDay, start: from, end: thru,
                    startDateOnly: start.dateOnly, endDateOnly: end ? end.dateOnly : start.dateOnly, resource,
                    color: cfg.colorField ? lv.colorOf(colorValue, cfg.colors) : "primary" });
            });
            return out.sort((a, b) => a.start - b.start || b.end - a.end || a.index - b.index);
        },
        // The places of the timed events of one day column: each in a lane of its group of overlapping events, lanes the group's width.
        layoutDay(list) {
            const sorted = (list || []).slice().sort((a, b) => a.start - b.start || b.end - a.end);
            const out = [];
            let group = [];
            let lanes = [];
            let groupEnd = -Infinity;
            const close = () => { group.forEach((entry) => { entry.lanes = lanes.length; }); group = []; lanes = []; };
            sorted.forEach((ev) => {
                if (group.length && ev.start >= groupEnd) { close(); groupEnd = -Infinity; }
                let lane = lanes.findIndex((laneEnd) => laneEnd <= ev.start);
                if (lane < 0) { lane = lanes.length; lanes.push(ev.end); } else lanes[lane] = ev.end;
                const entry = { ev, lane, lanes: 1 };
                group.push(entry);
                out.push(entry);
                groupEnd = Math.max(groupEnd, ev.end);
            });
            close();
            return out;
        },
        // What a moved or resized event posts: its key fields, the transition's parameters, and the start and end as the row had them (a
        // date for a date-only value, else epoch millis; a date-only end is the last day), the resource when it changed.
        moveParams(ev, cal, tz, change) {
            const lv = moqui.listViews;
            const cfg = cal || {};
            const out = Object.assign({}, cfg.parameters || {}, lv.keyParams(ev.row, cfg.keyFields));
            out[cfg.startParameter || cfg.startField] = lv.timeOut(change.start, ev.startDateOnly, tz);
            if (cfg.endField) out[cfg.endParameter || cfg.endField] = ev.endDateOnly ? lv.timeOut(change.end - 1, true, tz) : lv.timeOut(change.end, false, tz);
            if (cfg.resourceField && change.resource !== undefined && change.resource !== null && change.resource !== ev.resource) {
                out[cfg.resourceParameter || cfg.resourceField] = change.resource;
            }
            return out;
        },
        snap(minutes, step) { return Math.round(minutes / step) * step; }
    };

    // The board and calendar of a form-list (the views attribute and the view-board and view-calendar elements), around the list. The list
    // is the default slot: in the board and calendar its rows are hidden and its nav row (find options, saved finds, the page buttons) and
    // the head's find fields stay. A card is the card_{index} slot the server-merged macros write for each row, else the card slot with
    // {index, row} (an m-static-form-list gives it over the row's scope). The view is the URL's view parameter, else the user's choice
    // (the LIST_VIEW_{form} preference, set on a switch), else the first. A card dragged to another column posts the board's transition
    // with the row's key fields and the new value; a refusal puts it back with the answer's message. The calendar shows month, week, day
    // and list (agenda) of the rows by their start (and end), colors by the color field, a drag moves an event and its lower edge
    // resizes it (the transition with the new start and end, and resource), a click on empty time opens the quick create (the
    // create-transition's form, or the create-screen) with the time in it. On a phone the board scrolls sideways and the calendar
    // offers day and list. A board with group-fields has a Group by choice (kept for the tab), and with all-rows it asks the screen's
    // form request for every row of the find while it shows. The tree is m-list-tree over the same rows (a tree_{index} slot per row of
    // the page, else the tree slot). With a peek-url and from 1280 px, the Peek toggle puts a pane at the right of the views: a click on
    // a row, a card or a tree row (not on a control) loads its detail there with peek=true, Up and Down move to the next row, Escape
    // closes it; the key is in the URL as peekId, and the pane's width is kept for the tab. A server-merged page has the rows of the
    // view it opens with; another view's are read when it is picked (askView).
    // What the peek pane shows while the page is loaded again in place: {pref, key, url, at}; the pane made anew opens there.
    let keptPane = null;
    // The element of an id in a peek pane has the focus again once it is drawn anew, unless the user has gone elsewhere by then.
    const focusDrawnAgain = (id) => {
        const doc = root.document;
        const old = id && doc ? doc.getElementById(id) : null;
        if (!old) return;
        const until = Date.now() + formFocus.MS;
        const look = () => {
            const el = doc.getElementById(id);
            if (el && el !== old) { if (!doc.activeElement || doc.activeElement === doc.body) el.focus(); return; }
            if (Date.now() < until) setTimeout(look, 100);
        };
        setTimeout(look, 100);
    };
    let listViewsCount = 0;
    let listViewReads = 0;
    // The lists with views on the page itself, none of them in a container or a dialog: they share its address
    const pageListViews = new Set();
    // The answer to a request for the rows of a view: their values and settings, and a card_{index} or tree_{index} slot for each, as
    // m-list-views has them in the page. It hands them to the m-list-views that asked and draws nothing.
    component("m-list-view-rows", {
        name: "mListViewRows",
        inject: { mListViews: { default: null } },
        props: { view: String, rows: { type: Array, default: () => [] }, board: Object, calendar: Object, tree: Object },
        created() { if (this.mListViews) this.mListViews.takeRows(this); },
        render() { return null; }
    });
    // A slot of such an answer drawn where the row is, else what is in it.
    component("m-list-view-slot", {
        name: "mListViewSlot",
        props: { from: Object, name: String, with: Object },
        render() {
            const slot = (this.from && this.from[this.name]) || this.$slots.default;
            return slot ? slot(this.with || {}) : null;
        }
    });
    component("m-list-views", {
        name: "mListViews",
        inject: { mScreen: { default: null } },
        provide() { return { mListViews: this }; },
        // shown, chosen, rows-url and rows-form: the server's, which writes the rows of one view (see askView); none for a server-static
        // list, whose slots draw every view
        props: { id: String, formName: String, formLocation: String, views: [Array, String], view: String, rows: { type: Array, default: () => [] },
            board: Object, calendar: Object, tree: Object, peek: Object, infoUrl: { type: String, default: "/listViewColumns" }, reload: Function,
            shown: String, chosen: String, rowsUrl: String, rowsForm: String },
        data() {
            return { current: "list", uid: "mlv" + (++listViewsCount), moved: {}, dirty: false, info: null, infoKey: "", dragging: null, dragEnded: 0,
                calMode: "", anchor: 0, drag: null, preview: null, selection: null, pop: { open: false, index: null, when: "" }, anchorRect: { left: 0, top: 0, width: 0, height: 0 },
                create: { open: false, initial: {}, url: "", dateType: "date-time" }, hourPx: 44, nowAbs: 0, range: { key: "", seq: 0, rows: null },
                groupBy: "", all: { key: "", seq: 0, rows: null }, peekOn: false, peekKey: "", peekKept: null, peekWidth: 0, treeKeys: [], treeLevel: "",
                reads: {}, coming: null, asking: "", changes: 0, selected: 0, said: "" };
        },
        template:
            '<div class="m-list-views" :id="id" :class="[\'m-list-views--\' + current, {\'m-list-views--peek\': peekShown}]" :data-view="current">' +
                '<div v-if="viewOptions.length > 1 || peekAvailable || expandOptions.length" class="m-list-views-bar row items-center no-wrap">' +
                    '<q-btn-dropdown v-if="current === \'board\' && groupOptions.length > 1" flat dense no-caps class="m-board-group" :label="labels.groupBy + \': \' + groupLabel">' +
                        '<q-list dense><q-item v-for="option in groupOptions" :key="option.field" clickable v-close-popup :active="option.field === boardView.groupField"' +
                                ' :data-group="option.field" @click="setGroup(option.field)"><q-item-section>{{option.label}}</q-item-section></q-item></q-list>' +
                    '</q-btn-dropdown>' +
                    '<q-btn-dropdown v-if="expandOptions.length" flat dense no-caps icon="sym_o_unfold_more" class="m-tree-expand" :label="labels.expand">' +
                        '<q-list dense><q-item v-for="option in expandOptions" :key="option.value" clickable v-close-popup :active="treeLevel === option.value"' +
                                ' :data-level="option.value" @click="$refs.tree.expandTo(option.value)"><q-item-section>{{option.label}}</q-item-section></q-item></q-list>' +
                    '</q-btn-dropdown>' +
                    '<q-space></q-space>' +
                    '<q-chip v-if="current !== \'list\' && selected" dense clickable removable icon="sym_o_check_box" class="m-list-views-selected m-tonal q-mr-sm text-primary"' +
                            ' :remove-aria-label="labels.clear" @click="toSelection" @remove="clearSelection">{{selectedText}}</q-chip>' +
                    '<q-btn v-if="peekAvailable" flat dense no-caps icon="sym_o_right_panel_open" class="m-peek-toggle q-mr-sm" :class="{\'text-primary\': peekOn}"' +
                            ' :label="labels.peek" :aria-pressed="peekOn ? \'true\' : \'false\'" @click="setPeek(!peekOn)"><q-tooltip>{{labels.peekTip}}</q-tooltip></q-btn>' +
                    '<q-btn-toggle v-if="viewOptions.length > 1" :model-value="current" @update:model-value="setView" @click="pressView" dense unelevated no-caps toggle-color="primary" class="m-list-views-toggle" :options="viewOptions">' +
                        '<template v-slot:list><q-tooltip>{{labels.list}}</q-tooltip></template>' +
                        '<template v-slot:board><q-tooltip>{{labels.board}}</q-tooltip></template>' +
                        '<template v-slot:calendar><q-tooltip>{{labels.calendar}}</q-tooltip></template>' +
                        '<template v-slot:tree><q-tooltip>{{labels.tree}}</q-tooltip></template>' +
                    '</q-btn-toggle>' +
                '</div>' +
                '<div ref="body" class="m-list-views-body" :class="{\'row no-wrap\': peekShown}">' +
                '<div class="m-list-views-content" :class="{\'col\': peekShown}" :aria-busy="asking ? \'true\' : null" @click="onPeekClick">' +
                '<div class="m-list-views-list"><slot></slot></div>' +
                // ---- the tree ----
                '<m-list-tree v-if="current === \'tree\' && conf.tree" ref="tree" :tree="conf.tree" :items="items" :pref-key="prefKey" :find="findOf" :post="post"' +
                        ' :peekable="peekShown" :selected="peekShown ? peekKey : \'\'" :peek-field="peek ? peek.keyField : \'\'" @select="(row) => peekSelect(peekKeyOf(row))"' +
                        ' @moved="reloadRows" @level="(level) => { treeLevel = level; }" @focusrow="(row) => treeFocus(peekKeyOf(row))" @keys="(rows) => { treeKeys = rows.map(peekKeyOf); }">' +
                    '<template v-for="name in treeSlotNames()" :key="name" v-slot:[name]="props">' +
                        '<m-list-view-slot v-if="reads.tree" :from="reads.tree.slots" :name="name" :with="props"></m-list-view-slot><slot v-else :name="name" v-bind="props"></slot></template>' +
                '</m-list-tree>' +
                // ---- the board ----
                '<div v-if="current === \'board\'" ref="board" class="m-board row no-wrap" :class="{\'m-board--dragging\': !!dragging}">' +
                    '<div v-for="column in columns" :key="column.value" class="m-board-col column no-wrap" :data-value="column.value"' +
                            ' :class="dragging ? (column.value === dragging.from ? \'m-board-col--from\' : (dragAllowed(column.value) ? \'m-board-col--target\' : \'m-board-col--blocked\')) : \'\'">' +
                        '<div class="m-board-col-head row items-center no-wrap">' +
                            '<span class="m-board-col-dot" :class="\'bg-\' + (column.color || \'grey-6\')"></span>' +
                            '<span class="m-board-col-label ellipsis">{{column.label}}</span>' +
                            '<q-badge class="m-board-col-count m-tonal q-ml-xs" :class="column.color ? \'text-\' + column.color : \'text-grey-8\'">{{column.count}}</q-badge>' +
                            '<q-space></q-space>' +
                            '<span v-if="conf.board.sumField" class="m-board-col-sum m-muted">{{sumText(column.sum)}}</span>' +
                        '</div>' +
                        '<div class="m-board-cards col" :data-value="column.value">' +
                            '<div v-for="item in column.items" :key="item.index" class="m-board-card" :data-index="item.index" @click="openCard($event, item)"' +
                                    ' :class="{\'m-board-card--selected\': peekShown && !!peekKey && peekKey === peekKeyOf(item.row)}">' +
                                '<m-list-view-slot v-if="reads.card" :from="reads.card.slots" :name="\'card_\' + item.index" :with="item"><div class="m-card-title">{{cardTitle(item.row)}}</div></m-list-view-slot>' +
                                '<slot v-else :name="\'card_\' + item.index" :index="item.index" :row="item.row"><slot name="card" :index="item.index" :row="item.row">' +
                                    '<div class="m-card-title">{{cardTitle(item.row)}}</div></slot></slot>' +
                            '</div>' +
                        '</div>' +
                        '<div v-if="!column.count" class="m-board-empty m-muted">{{labels.noCards}}</div>' +
                    '</div>' +
                    '<div v-if="!columns.length" class="m-board-empty m-muted q-pa-md">{{labels.noCards}}</div>' +
                '</div>' +
                // ---- the calendar ----
                '<div v-if="current === \'calendar\'" class="m-calendar" :class="{\'m-calendar--dragging\': !!drag && drag.moved}">' +
                    '<div class="m-calendar-bar row items-center no-wrap">' +
                        '<q-btn unelevated dense no-caps class="m-btn-tonal q-px-sm" :label="labels.today" @click="goToday"></q-btn>' +
                        '<template v-if="calMode !== \'list\'">' +
                            '<q-btn flat dense round icon="chevron_left" class="m-cal-prev" :aria-label="labels.previous" @click="shift(-1)"><q-tooltip>{{labels.previous}}</q-tooltip></q-btn>' +
                            '<q-btn flat dense round icon="chevron_right" class="m-cal-next" :aria-label="labels.next" @click="shift(1)"><q-tooltip>{{labels.next}}</q-tooltip></q-btn>' +
                        '</template>' +
                        '<div class="m-calendar-title ellipsis q-ml-sm" :class="phone ? \'text-subtitle1 text-weight-medium\' : \'text-h6\'">{{rangeTitle}}</div>' +
                        '<q-space></q-space>' +
                        '<q-btn-toggle v-if="modeOptions.length > 1" :model-value="calMode" @update:model-value="setMode" dense no-caps unelevated toggle-color="primary" class="m-cal-modes" :options="modeOptions"></q-btn-toggle>' +
                    '</div>' +
                    // month
                    '<q-card v-if="calMode === \'month\'" flat bordered class="m-cal-month">' +
                        '<div class="row no-wrap m-cal-dow"><div v-for="name in weekdayNames" :key="name" class="col text-center text-caption m-muted">{{name}}</div></div>' +
                        '<div v-for="week in monthWeeks" :key="week.key" class="row no-wrap m-cal-week">' +
                            '<div v-for="cell in week.days" :key="cell.day" class="col m-cal-cell" :class="{\'m-cal-cell--out\': !cell.inMonth, \'m-cal-cell--sel\': selection && selection.day === cell.day}"' +
                                    ' :data-day="cell.day" data-zone="month" @pointerdown="onCellDown($event, cell.day, \'month\', null)">' +
                                '<div class="m-cal-daynum"><span :class="{\'m-cal-today\': cell.isToday}" @pointerdown.stop @click.stop="goDay(cell.day)">{{cell.dayNum}}</span></div>' +
                                '<div v-for="ev in cell.items.slice(0, cell.limit)" :key="ev.key" class="m-cal-chip ellipsis" :class="chipClass(ev)" :data-index="ev.index"' +
                                        ' @pointerdown.stop="onEventDown($event, ev, \'move\')">' +
                                    '<template v-if="ev.allDay">{{ev.title}}</template>' +
                                    '<template v-else><span class="m-cal-dot" :class="\'bg-\' + ev.color"></span><span class="m-cal-chip-time">{{ev.shortTime}}</span> {{ev.title}}</template>' +
                                '</div>' +
                                '<div v-if="cell.items.length > cell.limit" class="m-cal-more text-primary" @pointerdown.stop @click.stop="goDay(cell.day)">+{{cell.items.length - cell.limit}} {{labels.more}}</div>' +
                            '</div>' +
                        '</div>' +
                    '</q-card>' +
                    // week and day: the time grid, columns of days or, for a day with a resource field, of resources
                    '<q-card v-else-if="calMode === \'week\' || calMode === \'day\'" flat bordered class="m-cal-grid">' +
                        '<div class="row no-wrap m-cal-head">' +
                            '<div class="m-cal-gutter"></div>' +
                            '<div v-for="col in gridCols" :key="col.key" class="col m-cal-head-cell text-center ellipsis" :class="{\'m-cal-head-cell--today\': col.isToday}" @click="col.resource === null ? goDay(col.day) : null">' +
                                '<div class="text-caption" :class="col.isToday ? \'text-primary text-weight-medium\' : \'m-muted\'">{{col.top}}</div><div class="m-cal-head-label">{{col.label}}</div></div>' +
                        '</div>' +
                        '<div class="row no-wrap m-cal-allday">' +
                            '<div class="m-cal-gutter text-caption m-muted">{{labels.allDay}}</div>' +
                            '<div v-for="col in gridCols" :key="col.key" class="col m-cal-allday-cell" :data-day="col.day" :data-res="col.resource" data-zone="allday"' +
                                    ' @pointerdown="onCellDown($event, col.day, \'allday\', col.resource)">' +
                                '<div v-for="ev in col.allDay" :key="ev.key" class="m-cal-chip ellipsis" :class="chipClass(ev)" :data-index="ev.index" @pointerdown.stop="onEventDown($event, ev, \'move\')">{{ev.title}}</div>' +
                            '</div>' +
                        '</div>' +
                        '<div ref="calScroll" class="m-cal-scroll">' +
                            '<div class="row no-wrap m-cal-hours" :style="{height: (24 * hourPx) + \'px\'}">' +
                                '<div class="m-cal-gutter relative-position">' +
                                    '<div v-for="hour in 23" :key="hour" class="m-cal-hour-label text-caption m-muted" :style="{top: (hour * hourPx - 8) + \'px\'}">{{hourLabel(hour)}}</div>' +
                                '</div>' +
                                '<div v-for="col in gridCols" :key="col.key" class="col m-cal-col" :style="{backgroundSize: \'100% \' + hourPx + \'px\'}" :data-day="col.day" :data-res="col.resource" data-zone="time"' +
                                        ' @pointerdown="onCellDown($event, col.day, \'time\', col.resource)">' +
                                    '<div v-for="place in col.timed" :key="place.ev.key" class="m-cal-event" :class="eventClass(place.ev)" :style="eventStyle(place)" :data-index="place.ev.index"' +
                                            ' @pointerdown.stop="onEventDown($event, place.ev, \'move\')">' +
                                        '<div class="m-cal-event-title ellipsis">{{place.ev.title}}</div>' +
                                        '<div v-if="(place.ev.end - place.ev.start) >= 45" class="m-cal-event-time ellipsis">{{place.ev.timeText}}</div>' +
                                        '<div v-if="canMove && !phone" class="m-cal-resize" @pointerdown.stop="onEventDown($event, place.ev, \'resize\')"></div>' +
                                    '</div>' +
                                    '<div v-if="selection && selection.zone === \'time\' && selection.col === col.key" class="m-cal-selection" :style="spanStyle(selection.start, selection.end, col.day)">{{selectionText}}</div>' +
                                    '<div v-if="col.isToday" class="m-cal-now" :style="{top: (nowMinutes / 60 * hourPx) + \'px\'}"></div>' +
                                '</div>' +
                            '</div>' +
                        '</div>' +
                    '</q-card>' +
                    // list: the agenda of the rows, by day
                    '<q-card v-else flat bordered class="m-cal-agenda">' +
                        '<template v-for="(group, groupIndex) in agenda" :key="group.day">' +
                            '<q-separator v-if="groupIndex > 0"></q-separator>' +
                            '<div class="m-cal-agenda-day text-subtitle2 q-px-md q-pt-sm" :class="group.isToday ? \'text-primary\' : \'\'">{{group.label}}</div>' +
                            '<q-list dense class="q-pb-xs">' +
                                '<q-item v-for="ev in group.items" :key="ev.key" clickable class="m-cal-agenda-item" :data-index="ev.index" @click="openEvent($event, ev)">' +
                                    '<q-item-section side class="m-cal-agenda-time text-caption">{{ev.allDay ? labels.allDay : (phone ? ev.shortTime : ev.timeText)}}</q-item-section>' +
                                    '<q-item-section avatar class="m-cal-agenda-dot"><span class="m-cal-dot" :class="\'bg-\' + ev.color"></span></q-item-section>' +
                                    '<q-item-section><q-item-label>{{ev.title}}</q-item-label><q-item-label v-if="ev.resourceLabel" caption>{{ev.resourceLabel}}</q-item-label></q-item-section>' +
                                '</q-item>' +
                            '</q-list>' +
                        '</template>' +
                        '<div v-if="!agenda.length" class="q-pa-md m-muted">{{labels.noEvents}}</div>' +
                    '</q-card>' +
                    // the event's card, by the event clicked
                    '<div :id="uid + \'_anchor\'" class="m-cal-anchor" :style="{left: anchorRect.left + \'px\', top: anchorRect.top + \'px\', width: anchorRect.width + \'px\', height: anchorRect.height + \'px\'}"></div>' +
                    '<q-menu v-model="pop.open" :target="\'#\' + uid + \'_anchor\'" no-parent-event anchor="bottom left" self="top left" class="m-cal-pop">' +
                        '<div v-if="pop.index !== null" class="m-cal-pop-body q-pa-sm">' +
                            '<div class="text-caption m-muted q-mb-xs">{{pop.when}}</div>' +
                            '<m-list-view-slot v-if="reads.card" :from="reads.card.slots" :name="\'card_\' + pop.index" :with="{index: pop.index, row: popRow}"><div class="m-card-title">{{cardTitle(popRow)}}</div></m-list-view-slot>' +
                            '<slot v-else :name="\'card_\' + pop.index" :index="pop.index" :row="popRow"><slot name="card" :index="pop.index" :row="popRow">' +
                                '<div class="m-card-title">{{cardTitle(popRow)}}</div></slot></slot>' +
                        '</div>' +
                    '</q-menu>' +
                    // the quick create
                    '<m-dialog v-model="create.open" :title="labels.newEvent" width="520">' +
                        '<template v-if="create.open">' +
                            '<m-dynamic-container v-if="create.url" :id="uid + \'_create\'" :url="create.url"></m-dynamic-container>' +
                            '<m-form v-else :action="conf.calendar.createTransition" :fields-initial="create.initial" @submitted="afterCreate" v-slot="formProps">' +
                                '<m-text-line v-if="conf.calendar.titleField" v-model="formProps.fields[conf.calendar.titleField]" :name="conf.calendar.titleField" :id="uid + \'_ctitle\'" :label="labels.title" required></m-text-line>' +
                                '<div class="row q-col-gutter-sm q-mt-xs">' +
                                    '<div class="col-12 col-sm-6"><m-date-time v-model="formProps.fields[startName]" :name="startName" :id="uid + \'_cstart\'" :type="create.dateType" :label="labels.starts"></m-date-time></div>' +
                                    '<div v-if="conf.calendar.endField" class="col-12 col-sm-6"><m-date-time v-model="formProps.fields[endName]" :name="endName" :id="uid + \'_cend\'" :type="create.dateType" :label="labels.ends"></m-date-time></div>' +
                                '</div>' +
                                '<div class="row justify-end q-mt-md"><q-btn unelevated dense no-caps color="primary" type="submit" class="q-px-md m-cal-create-submit" :label="labels.create"></q-btn></div>' +
                            '</m-form>' +
                        '</template>' +
                    '</m-dialog>' +
                '</div>' +
                '</div>' +
                // ---- the peek pane ----
                '<div v-if="peekShown" class="m-peek-sep" role="separator" aria-orientation="vertical" @pointerdown="onPeekResize"></div>' +
                '<div v-if="peekShown" class="m-peek-pane" :style="{width: peekWidth ? peekWidth + \'px\' : \'55%\'}">' +
                    '<div class="m-peek-bar row items-center no-wrap">' +
                        '<q-space></q-space>' +
                        '<q-btn v-if="peekKey" flat dense no-caps icon="sym_o_open_in_full" class="m-peek-full" :label="labels.openFull" @click="openFull"></q-btn>' +
                        '<q-btn flat dense round icon="sym_o_close" class="m-peek-close" :aria-label="labels.close" @click="peekSelect(\'\')"><q-tooltip>{{labels.close}}</q-tooltip></q-btn>' +
                    '</div>' +
                    '<m-dynamic-container v-if="peekSrc" ref="pane" :key="peekSrc" :id="uid + \'_peek\'" :url="peekSrc" :answer="peekAnswer"></m-dynamic-container>' +
                    '<div v-else class="m-peek-empty m-muted q-pa-md">{{labels.peekEmpty}}</div>' +
                '</div>' +
                '</div>' +
                // the rows read for a view: nothing to see but the forms of their links
                '<component v-for="read in readList" :key="read.key" :is="read.comp"></component>' +
                '<div v-if="viewOptions.length > 1" class="m-visually-hidden m-list-views-said" role="status">{{said}}</div>' +
            '</div>',
        computed: {
            lv() { return moqui.listViews; },
            labels() {
                const l = lvLocalize;
                return { list: l("List"), board: l("Board"), calendar: l("Calendar"), today: l("Today"), previous: l("Previous"), next: l("Next"), allDay: l("All day"),
                    more: l("more"), noCards: l("No cards"), noEvents: l("Nothing to show"), newEvent: l("New"), title: l("Title"), starts: l("Starts"), ends: l("Ends"),
                    create: l("Create"), month: l("Month"), week: l("Week"), day: l("Day"), agenda: l("List"), tree: l("Tree"), groupBy: l("Group by"), peek: l("Peek"), expand: l("Expand"),
                    peekTip: l("Open a row beside the list"), openFull: l("Open full"), close: l("Close"), peekEmpty: l("Select a row to see it here"),
                    view: l("{view} view"), selected: l("{count} selected in the list"), clear: l("Clear the selection"), cleared: l("The list was read again, and its selection is cleared"),
                    noRows: l("The rows of this view did not load") };
            },
            phone() { return !!(this.$q && this.$q.screen && this.$q.screen.lt.sm); },
            // ---- the rows of the view shown: those the page came with, or those read for the view ----
            conf() {
                const { card, tree } = this.reads;
                return { board: card ? card.board : this.board, calendar: card ? card.calendar : this.calendar, tree: tree ? tree.tree : this.tree };
            },
            viewRows() { const read = this.reads[this.kindOf(this.current)]; return (read ? read.rows : this.rows) || []; },
            readList() { return Object.values(this.reads).concat(this.coming ? [this.coming] : []); },
            selectedText() { return this.labels.selected.replace("{count}", this.selected); },
            viewList() { return moqui.listViews.views(this.views, this.conf.board, this.conf.calendar, this.conf.tree); },
            // ---- group by (view-board group-fields) and all-rows ----
            boardView() { return moqui.listViews.boardFor(this.conf.board, this.groupBy); },
            groupOptions() { return (this.conf.board && this.conf.board.groups) || []; },
            expandOptions() { return this.current === "tree" && this.conf.tree ? lvTreeLevels() : []; },
            groupLabel() { const found = this.groupOptions.find((option) => option.field === this.boardView.groupField); return found ? found.label : ""; },
            allOn() { return !!(this.conf.board && this.conf.board.allRows && this.conf.board.rowsUrl); },
            boardItems() { return this.allOn && this.all.rows ? this.all.rows : this.items; },
            // ---- peek (form-list peek-url): from 1280 px ----
            peekAvailable() { return !!(this.peek && this.peek.url) && !!(this.$q && this.$q.screen && this.$q.screen.width >= 1280); },
            peekShown() { return this.peekAvailable && this.peekOn; },
            peekSrc() {
                if (!this.peekShown || !this.peekKey) return "";
                if (this.peekKept && this.peekKept.key === this.peekKey) return this.peekKept.url;
                // the screen's own path, as the calendar's create-screen (the shell's link path is for the address bar)
                const params = Object.assign({}, this.peek.parameters || {}, { [this.peek.keyField]: this.peekKey, peek: "true" });
                return this.peek.url + "?" + moqui.objToSearch(params);
            },
            viewOptions() { return this.viewList.map((name) => ({ value: name, icon: moqui.listViews.icons[name], slot: name, attrs: { id: this.buttonId(name), "aria-label": this.labels[name], "data-view": name } })); },
            timeZone() { const config = qvt.config || moqui.config || {}; return config.timeZone || (this.$root && this.$root.timeZone) || ""; },
            locale() { const config = qvt.config || moqui.config || {}; return lvText(config.locale || (this.$root && this.$root.locale) || "").replace("_", "-") || undefined; },
            prefKey() { return "LIST_VIEW_" + (this.formLocation || this.formName || ""); },
            peekPref() { return "LIST_PEEK_" + (this.formLocation || this.formName || ""); },
            // the rows the views show: the list's page without its total row, each with its index (the card_{index} slot)
            items() { return this.viewRows.map((row, index) => ({ index, row: row || {} })).filter((item) => !item.row._moquiRowType); },
            // ---- board ----
            columns() {
                if (!this.conf.board) return [];
                const known = this.boardView.columns || (this.info && this.info.columns) || [];
                return moqui.listViews.boardColumns(this.boardItems, this.boardView, known, this.moved);
            },
            flow() { return (this.boardView && this.boardView.flow) || (this.info && this.info.transitions) || null; },
            canMove() { return !!(this.conf.calendar && this.conf.calendar.transition); },
            // the calendar's rows: those of the dates shown when it asks for them (range-find), else the list's page
            rangeOn() { return !!(this.conf.calendar && this.conf.calendar.rangeFind && this.conf.calendar.rangeUrl); },
            calItems() { return this.rangeOn && this.range.rows ? this.range.rows : this.items; },
            // ---- calendar ----
            calendarColors() { return Object.assign({}, this.info && this.info.colors, this.conf.calendar && this.conf.calendar.colors); },
            events() {
                if (!this.conf.calendar) return [];
                const cfg = Object.assign({}, this.conf.calendar, { colors: this.calendarColors });
                const lv = moqui.listViews;
                const resources = this.resourceLabels;
                return lv.events(this.calItems, cfg, this.timeZone, this.moved, this.preview).map((ev) => Object.assign(ev, {
                    timeText: this.timeRange(ev), shortTime: ev.allDay ? "" : this.clock(ev.start - Math.floor(ev.start / 1440) * 1440),
                    resourceLabel: ev.resource !== null && ev.resource !== undefined ? (resources[ev.resource] || ev.resource) : ""
                }));
            },
            resourceLabels() {
                const out = {};
                const field = this.conf.calendar && this.conf.calendar.resourceField;
                if (!field) return out;
                (this.conf.calendar.resources || []).forEach((res) => { out[lvText(res.value)] = res.label || lvText(res.value); });
                this.calItems.forEach((item) => { const value = lvText(item.row[field]); if (value && !out[value]) out[value] = moqui.listViews.text(item.row, field); });
                return out;
            },
            modeOptions() {
                const lv = moqui.listViews;
                let modes = lv.list(this.conf.calendar && this.conf.calendar.modes);
                if (!modes.length) modes = ["month", "week", "day", "list"];
                modes = modes.filter((mode) => lv.modeIcons[mode]);
                if (this.phone) { const small = modes.filter((mode) => mode === "day" || mode === "list"); if (small.length) modes = small; }
                return modes.map((mode) => ({ value: mode, label: this.phone ? undefined : this.labels[mode === "list" ? "agenda" : mode], icon: this.phone ? lv.modeIcons[mode] : undefined,
                    attrs: { "data-mode": mode } }));
            },
            firstDay() { const lang = this.$q && this.$q.lang && this.$q.lang.date; return lang && lang.firstDayOfWeek !== undefined ? Number(lang.firstDayOfWeek) : 0; },
            // today and the time now in the user's zone, again each minute (nowAbs)
            todayDay() { return moqui.listViews.today(this.timeZone, this.nowAbs || undefined).day; },
            nowMinutes() { return moqui.listViews.today(this.timeZone, this.nowAbs || undefined).minutes; },
            weekdayNames() {
                const out = [];
                const start = moqui.listViews.weekStart(this.anchor || this.todayDay, this.firstDay);
                for (let i = 0; i < 7; i++) out.push(this.dayFormat(start + i, this.phone ? { weekday: "narrow" } : { weekday: "short" }));
                return out;
            },
            monthWeeks() {
                const lv = moqui.listViews;
                const month = lv.ymd(this.anchor).m;
                const byDay = this.eventsByDay;
                return lv.monthWeeks(this.anchor, this.firstDay).map((days) => ({
                    key: days[0],
                    days: days.map((day) => ({ day, dayNum: lv.ymd(day).d, inMonth: lv.ymd(day).m === month, isToday: day === this.todayDay,
                        items: byDay[day] || [], limit: this.phone ? 2 : 3 }))
                }));
            },
            // the events on each day they touch, all-day first
            eventsByDay() {
                const out = {};
                this.events.forEach((ev) => {
                    const first = Math.floor(ev.start / 1440);
                    const last = Math.floor((ev.end - 1) / 1440);
                    for (let day = first; day <= last && day - first < 62; day++) (out[day] = out[day] || []).push(ev);
                });
                Object.keys(out).forEach((day) => out[day].sort((a, b) => (b.allDay ? 1 : 0) - (a.allDay ? 1 : 0) || a.start - b.start));
                return out;
            },
            // the columns of the time grid: the days of the week, or the day; a day with a resource field has a column per resource
            gridCols() {
                const lv = moqui.listViews;
                const resourceField = this.conf.calendar && this.conf.calendar.resourceField;
                const cols = [];
                if (this.calMode === "day" && resourceField) {
                    const values = Object.keys(this.resourceLabels);
                    this.events.forEach((ev) => { if (ev.resource && !values.includes(ev.resource)) values.push(ev.resource); });
                    (values.length ? values : [""]).forEach((value) => cols.push({ key: "r" + value, day: this.anchor, resource: value, isToday: this.anchor === this.todayDay,
                        top: this.dayFormat(this.anchor, { weekday: "short", day: "numeric" }), label: value ? (this.resourceLabels[value] || value) : lvLocalize("None") }));
                } else {
                    const start = this.calMode === "week" ? lv.weekStart(this.anchor, this.firstDay) : this.anchor;
                    for (let i = 0; i < (this.calMode === "week" ? 7 : 1); i++) {
                        const day = start + i;
                        cols.push({ key: "d" + day, day, resource: null, isToday: day === this.todayDay, top: this.dayFormat(day, { weekday: "short" }), label: String(lv.ymd(day).d) });
                    }
                }
                // each column's all-day events, and its timed ones in their lanes, cut to the day (from and to: minutes in the day)
                return cols.map((col) => {
                    const dayStart = col.day * 1440;
                    const inCol = this.events.filter((ev) => (col.resource === null || lvText(ev.resource) === col.resource) && ev.start < dayStart + 1440 && ev.end > dayStart);
                    const spans = inCol.filter((ev) => !ev.allDay).map((ev) => ({ ev, start: Math.max(ev.start, dayStart) - dayStart, end: Math.min(ev.end, dayStart + 1440) - dayStart }));
                    const timed = lv.layoutDay(spans).map((place) => ({ ev: place.ev.ev, from: place.ev.start, to: place.ev.end, lane: place.lane, lanes: place.lanes }));
                    return Object.assign(col, { allDay: inCol.filter((ev) => ev.allDay), timed });
                });
            },
            agenda() {
                const groups = [];
                const byDay = {};
                this.events.forEach((ev) => {
                    const day = Math.floor(ev.start / 1440);
                    if (!byDay[day]) { byDay[day] = { day, label: this.dayFormat(day, { weekday: "long", month: "long", day: "numeric", year: "numeric" }), isToday: day === this.todayDay, items: [] }; groups.push(byDay[day]); }
                    byDay[day].items.push(ev);
                });
                return groups;
            },
            rangeTitle() {
                const lv = moqui.listViews;
                if (this.calMode === "month") return this.dayFormat(this.anchor, { month: "long", year: "numeric" });
                if (this.calMode === "day") return this.dayFormat(this.anchor, { weekday: "long", month: "long", day: "numeric", year: "numeric" });
                if (this.calMode === "week") {
                    const start = lv.weekStart(this.anchor, this.firstDay);
                    return this.dayFormat(start, { month: "short", day: "numeric" }) + " – " + this.dayFormat(start + 6, { month: "short", day: "numeric", year: "numeric" });
                }
                return this.labels.agenda;
            },
            rowsKey() { try { return JSON.stringify(this.rows || []); } catch (err) { return String(Math.random()); } },
            popRow() {
                if (this.pop.index === null) return {};
                const item = this.calItems.find((entry) => entry.index === this.pop.index) || this.items.find((entry) => entry.index === this.pop.index);
                return item ? item.row : {};
            },
            selectionText() { return this.selection ? this.clock(this.selection.start) + " – " + this.clock(this.selection.end) : ""; },
            startName() { return this.conf.calendar ? this.conf.calendar.startParameter || this.conf.calendar.startField : ""; },
            endName() { return this.conf.calendar ? this.conf.calendar.endParameter || this.conf.calendar.endField : ""; }
        },
        watch: {
            current() { this.afterViewChange(); },
            calMode() { this.saveCalendar(); this.$nextTick(this.scrollToMorning); this.loadRange(false); },
            anchor() { this.saveCalendar(); this.loadRange(false); },
            // other rows (another page, a reload): the moves are in them now. The server-merged rows are a literal of the screen's template,
            // a new array whenever the screen draws again, so their text tells a change
            rowsKey() { this.moved = {}; this.reads = {}; this.loadInfo(); this.loadRange(true); this.loadAll(true); this.$nextTick(this.markPeekRow); },
            peekKey() { this.peekKept = null; this.markPeekRow(); this.peekUrlParam(); },
            peekShown() { this.$nextTick(this.markPeekRow); }
        },
        created() {
            const lv = moqui.listViews;
            const views = this.viewList;
            const params = (this.mScreen && this.mScreen.parameters) || (this.$root && this.$root.currentParameters) || {};
            const pref = ((qvt.config || moqui.config || {}).preferences || {})[this.prefKey];
            let stored = null;
            try { stored = root.sessionStorage.getItem("moqui." + this.prefKey); } catch (err) { stored = null; }
            // the server has read the view parameter and the preference (chosen, shown); a view kept for this tab that it wrote no rows
            // of shows once they are read
            const picked = (this.rowsUrl ? [this.chosen, this.view, stored, this.shown] : [params.view, this.view, stored, pref])
                .find((name) => name && views.includes(name)) || views[0];
            this.current = this.hasRows(picked) ? picked : this.shown;
            this.picked = picked;
            // the calendar's mode and day, kept for the tab while it is open; else the first mode, and today unless the rows are elsewhere
            let saved = null;
            try { saved = JSON.parse(root.sessionStorage.getItem("moqui." + this.prefKey + "_cal") || "null"); } catch (err) { saved = null; }
            const modes = this.modeOptions.map((option) => option.value);
            this.calMode = saved && modes.includes(saved.mode) ? saved.mode : modes[0] || "month";
            if (saved && typeof saved.anchor === "number") this.anchor = saved.anchor;
            else {
                const today = lv.today(this.timeZone).day;
                const days = this.events.map((ev) => Math.floor(ev.start / 1440));
                const month = lv.monthStart(today);
                this.anchor = !days.length || days.some((day) => lv.monthStart(day) === month) ? today : days[0];
            }
            // the board's grouping, kept for the tab; the peek pane as the user left it (LIST_PEEK_), its width for the tab, the URL's row
            let group = null;
            try { group = root.sessionStorage.getItem("moqui." + this.prefKey + "_group"); } catch (err) { group = null; }
            if (group && this.groupOptions.some((option) => option.field === group)) this.groupBy = group;
            if (this.peek) {
                let peekOn = null;
                let width = null;
                try { peekOn = root.sessionStorage.getItem("moqui." + this.peekPref); width = root.sessionStorage.getItem("moqui." + this.peekPref + "_width"); } catch (err) { peekOn = null; }
                if (peekOn === null) peekOn = ((qvt.config || moqui.config || {}).preferences || {})[this.peekPref] || null;
                this.peekOn = peekOn === "true";
                if (Number(width) > 0) this.peekWidth = Number(width);
                if (params.peekId) { this.peekKey = String(params.peekId); this.peekOn = true; }
                if (keptPane && keptPane.pref === this.peekPref && Date.now() - keptPane.at <= formFocus.MS) this.peekKept = keptPane;
                keptPane = null;
            }
            this.loadInfo();
        },
        mounted() {
            if (!(this.mScreen && this.mScreen.containerId)) pageListViews.add(this);
            this.nowTimer = setInterval(() => { this.nowAbs = Date.now(); }, 60000);
            this.afterViewChange();
            if (this.picked !== this.current) this.askView(this.picked, false);
            this.onPeekKeyBound = (event) => this.onPeekKey(event);
            if (this.peek && root.document) root.document.addEventListener("keydown", this.onPeekKeyBound);
            // the list's current row moved by its row keys (moqui.listKeys): the peek pane follows it
            this.onRowCurrentBound = (event) => this.onRowCurrent(event);
            if (this.peek && this.$el && this.$el.addEventListener) this.$el.addEventListener("m-row-current", this.onRowCurrentBound);
            this.$nextTick(this.markPeekRow);
        },
        updated() { if (this.current === "board") this.bindSortables(); },
        beforeUnmount() {
            this.gone = true;
            pageListViews.delete(this);
            clearInterval(this.nowTimer);
            this.stopAsking();
            this.unbindSortables();
            this.endPointer();
            if (this.onPeekKeyBound && root.document) root.document.removeEventListener("keydown", this.onPeekKeyBound);
            if (this.onRowCurrentBound && this.$el && this.$el.removeEventListener) this.$el.removeEventListener("m-row-current", this.onRowCurrentBound);
        },
        methods: {
            // a view the user picks: at once when its rows are here, else once they are read; until then the view before it stays
            setView(name) {
                if (!name || name === this.asking || !this.viewList.includes(name)) return;
                if (this.asking === this.current) this.old = true;
                this.stopAsking();
                if (name === this.current) this.freshen();
                else if (this.hasRows(name)) this.openView(name, true);
                else this.askView(name, true);
            },
            // the shown view pressed while another is read: the user stays (the switch tells no change of value)
            pressView(event) {
                const button = this.asking && event.target.closest("[data-view]");
                if (button && button.dataset.view === this.current) this.setView(this.current);
            },
            // picked: the user's choice, kept for the tab and as the preference, and told to a screen reader
            openView(name, picked) {
                // back to the list after a card or event moved or was edited in place: the list again from the server, so it has what changed
                const reloadList = name === "list" && this.dirty;
                if (this.current === name) this.afterViewChange();
                this.current = name;
                this.old = false;
                if (!picked) return;
                this.keepView(name);
                this.said = this.labels.view.replace("{view}", this.labels[name]);
                if (reloadList) this.listAgain();
            },
            listAgain() {
                if (this.selected) moqui.notifyMessages([{ message: this.labels.cleared, type: "info" }]);
                focusDrawnAgain(this.buttonId("list"));
                this.reloadRows();
            },
            keepView(name) {
                try { root.sessionStorage.setItem("moqui." + this.prefKey, name); } catch (err) { /* no storage */ }
                const config = qvt.config || moqui.config;
                if (config) config.preferences = Object.assign({}, config.preferences, { [this.prefKey]: name });
                if (this.$root && this.$root.setPreference && this.$root.userId) this.$root.setPreference(this.prefKey, name);
                this.viewUrlParam(name);
            },
            // a page opened at a view (its URL's view parameter, or the screen's) is at the one picked now: the page loaded again, a
            // copied address and the way back to it show that. A screen's own parameter named view, whose value is no view, is left. With
            // another list on the page, which view names too, the view goes in a parameter of this list alone
            viewUrlParam(name) {
                const rootVm = this.$root;
                const params = rootVm && rootVm.currentParameters;
                if (!params || (this.mScreen && this.mScreen.containerId) || !(this.chosen || this.viewList.includes(params.view))) return;
                const own = this.rowsForm + "_view";
                if ((params[own] || params.view) === name) return;
                this.replaceParams(Object.assign({}, params, { [this.rowsForm && (params[own] || pageListViews.size > 1) ? own : "view"]: name }));
            },
            replaceParams(params) {
                const rootVm = this.$root;
                if (!root.history || !root.history.replaceState) return;
                rootVm.currentParameters = params;
                root.history.replaceState(root.history.state, "", rootVm.currentLinkUrl);
                if (rootVm.rememberHistory) rootVm.rememberHistory();
            },
            buttonId(name) { return (this.id || this.uid) + "_" + name; },
            // ---- the rows of a view ----
            // The server writes the list and the rows of the view it shows: the cards of the board and the calendar, or the tree's.
            // Another view asks the screen's own address for its rows (moquiListRows) when it is first picked, and they are kept until
            // something is moved or edited in a view: then each other view reads them again, so none shows what was before, and one that
            // shows by the time the change is saved reads them then. A view draws from the rows of its own answer, their values and their
            // cells, since the list may have changed since the page.
            kindOf(name) { return name === "tree" ? "tree" : name === "list" ? "" : "card"; },
            hasRows(name) {
                const kind = this.kindOf(name);
                if (!this.rowsUrl || !kind) return true;
                const read = this.reads[kind];
                return (read ? read.changes : this.kindOf(this.shown) === kind ? 0 : -1) === this.changes;
            },
            askView(name, picked) {
                const rootVm = this.$root;
                const ask = { name, picked, controller: new root.AbortController(), counted: !!rootVm && typeof rootVm.loading === "number" };
                this.ask = ask;
                this.asking = name;
                if (ask.counted) rootVm.loading++;
                const load = moqui.loadFor(this);
                // a move or an edit still being saved is in the rows
                Promise.resolve(this.posting).then(() => {
                    if (this.ask !== ask) return null;
                    ask.changes = this.changes;
                    const url = this.viewRowsUrl();
                    return moqui.request(url, Object.assign(this.viewRowsOptions(url, name), { signal: ask.controller.signal, load }));
                }).then((result) => {
                    if (this.ask !== ask) return null;
                    if (result.status === 205) { this.stopAsking(); rootVm.setUrl(result.headers.get("X-Redirect-To")); return null; }
                    if (result.headers.get("X-Moqui-Qvt") !== "merged-fragment" || result.text.indexOf("<m-list-view-rows") < 0) throw new Error(this.labels.noRows);
                    const comp = moqui.qvtHandlers["merged-fragment"](result.text, {});
                    moqui.drawFor(load, this, () => { this.coming = { key: ++listViewReads, name, comp }; });
                    return this.$nextTick().then(() => { if (this.ask === ask) throw new Error(this.labels.noRows); });
                }).catch((err) => {
                    if (this.ask !== ask) return;
                    this.stopAsking();
                    if (err instanceof Error) { console.error(err); moqui.notifyMessages(null, err.message); } else moqui.handleLoadError(err);
                    if (name !== this.current) this.freshen();
                });
            },
            stopAsking() {
                const ask = this.ask;
                if (!ask) return;
                this.ask = null;
                this.asking = "";
                this.coming = null;
                ask.controller.abort();
                if (ask.counted) this.$root.loading--;
            },
            // the list's screen with the parameters it has now, as moqui.loadComponent asks for it
            viewRowsUrl() {
                const rootVm = this.$root || {};
                const extra = !(this.mScreen && this.mScreen.containerId) && rootVm.extraPathList && rootVm.extraPathList.length ? "/" + rootVm.extraPathList.join("/") : "";
                return (rootVm.appRootPath || "") + this.rowsUrl + "." + moqui.urlExtensions.qvt + extra;
            },
            viewRowsOptions(url, name) {
                const rootVm = this.$root || {};
                const inPage = !(this.mScreen && this.mScreen.containerId);
                const params = Object.assign({}, (this.mScreen && this.mScreen.parameters) || rootVm.currentParameters, inPage ? rootVm.bodyParameters : null,
                    moqui.mobileUi() ? { _uiType: "mobile" } : null, { moquiListRows: this.rowsForm + "." + name });
                const post = (inPage && !moqui.isEmptyObject(rootVm.bodyParameters || {})) || moqui.uriTooLong(url + "?" + moqui.objToSearch(params));
                return { method: post ? "POST" : "GET", params, accept: "text/html" };
            },
            // the rows of an answer, from its m-list-view-rows as it is made: the view asked for shows them
            takeRows(rows) {
                const { ask, coming } = this;
                if (!ask || !coming || rows.view !== coming.name) return;
                const kind = this.kindOf(coming.name);
                this.reads = Object.assign({}, this.reads, { [kind]: markRaw({ key: coming.key, comp: coming.comp, changes: ask.changes, rows: rows.rows, slots: rows.$slots,
                    board: rows.board, calendar: rows.calendar, tree: rows.tree }) });
                this.stopAsking();
                // what was moved is in them, and what a board or a calendar asked for is matched to them
                if (kind === "card") {
                    this.moved = {};
                    this.range = { key: "", seq: this.range.seq + 1, rows: null };
                    this.all = { key: "", seq: this.all.seq + 1, rows: null };
                }
                this.openView(coming.name, ask.picked);
                // something was saved after they were asked for
                if (ask.changes !== this.changes) { this.old = true; this.freshen(); }
            },
            // ---- the list's selected rows, told while another view hides them ----
            rowsSelected(set) {
                const list = set.$el && set.$el.closest ? set.$el.closest(".m-list-views-list") : null;
                if (!list || list.closest(".m-list-views") !== this.$el) return;
                this.selection_ = set;
                this.selected = set.checkboxStates.filter((state) => state).length;
            },
            selectionGone(set) { if (this.selection_ === set) { this.selection_ = null; this.selected = 0; } },
            toSelection() { this.focusView("list"); this.setView("list"); },
            clearSelection() { this.focusView(this.current); this.selection_.setCheckboxAllState(false); },
            // the chip that had the focus goes: the switch has it
            focusView(name) { const button = root.document.getElementById(this.buttonId(name)); if (button) button.focus(); },
            afterViewChange() {
                this.pop.open = false;
                if (this.current === "board") this.$nextTick(this.bindSortables);
                else this.unbindSortables();
                if (this.current === "calendar") { this.$nextTick(this.scrollToMorning); this.loadRange(false); }
                if (this.current === "board") this.loadAll(false);
                this.$nextTick(this.markPeekRow);
            },
            // the list's find: the screen's parameters without the paging (moqui.listViews.findParams), less the names in drop
            findOf(drop) {
                const shown = (this.mScreen && this.mScreen.parameters) || (this.$root && this.$root.currentParameters) || {};
                return moqui.listViews.findParams(shown, drop);
            },
            // a GET of a path of the app (a form request, a transition) answering rows: the list's (listName), else the first list in it
            askRows(path, params, listName) {
                const prefix = this.$root && this.$root.appRootPath ? this.$root.appRootPath : "";
                return moqui.request(prefix + path, { params, load: moqui.loadFor(this) }).then((result) => moqui.listViews.answerRows(result.json, listName));
            },
            // range-find: the rows of the dates shown, asked of the screen's form request (the list's find with the start and end field range
            // added, no paging, with the list's other parameters) when other dates show or the list changed; the last answer asked for wins,
            // and until one comes (or when it fails) the list's page shows
            loadRange(force) {
                if (!this.rangeOn || this.current !== "calendar") return;
                const lv = moqui.listViews;
                const cal = this.conf.calendar;
                const base = this.findOf();
                const finds = lv.rangeFinds(cal, lv.visibleDays(this.calMode, this.anchor, this.firstDay), this.timeZone).map((find) => Object.assign({}, base, find));
                const key = JSON.stringify([cal.rangeUrl, finds]);
                if (!force && key === this.range.key) return;
                const seq = this.range.seq + 1;
                this.range = Object.assign({}, this.range, { key, seq });
                Promise.all(finds.map((params) => this.askRows(cal.rangeUrl, params, cal.listName))).then((lists) => {
                    if (seq === this.range.seq) this.range = Object.assign({}, this.range, { rows: lv.rangeItems(this.items, lists, cal.keyFields) });
                }, (err) => {
                    if (seq === this.range.seq) this.range = Object.assign({}, this.range, { key: "" });
                    moqui.handleAjaxError(err);
                });
            },
            // all-rows: every row of the list's find for the board, asked of the screen's form request with no paging (a pageSize would
            // be kept as the user's page size), the first max-rows shown, when the board shows or the list changed; the last answer asked
            // for wins, and until one comes the list's page shows
            loadAll(force) {
                if (!this.allOn || this.current !== "board") return;
                const board = this.conf.board;
                const params = Object.assign(this.findOf(), { pageNoLimit: "true" });
                const key = JSON.stringify([board.rowsUrl, params]);
                if (!force && key === this.all.key) return;
                const seq = this.all.seq + 1;
                this.all = Object.assign({}, this.all, { key, seq });
                this.askRows(board.rowsUrl, params, board.listName).then((list) => {
                    if (seq !== this.all.seq) return;
                    this.all = Object.assign({}, this.all, { rows: moqui.listViews.rangeItems(this.items, [list.slice(0, board.maxRows || 500)], board.keyFields) });
                    this.loadInfo();
                }, (err) => {
                    if (seq === this.all.seq) this.all = Object.assign({}, this.all, { key: "" });
                    moqui.handleAjaxError(err);
                });
            },
            // a change made in the view shown, until its answer (true once it is saved)
            saving(answered) {
                const from = this.current;
                const saved = answered.then((ok) => { if (ok && !this.gone) this.rowsChanged(from); return ok; });
                this.posting = Promise.all([this.posting, saved]);
                return saved;
            },
            // a row changed in a view: the others read it again when they are picked, and one that shows by now at once
            rowsChanged(from) {
                this.changes++;
                if (from !== "list") this.dirty = true;
                if (from !== this.current) this.old = true;
                this.freshen();
            },
            // the shown view's rows are from before a change: they are read again, unless the user waits for another view
            freshen() {
                if (!this.old || this.asking) return;
                this.old = false;
                if (this.current === "list") { if (this.dirty) this.listAgain(); }
                else if (!this.hasRows(this.current)) this.askView(this.current, false);
            },
            reloadRows() {
                this.dirty = false;
                if (this.reload) { this.reload(); return; }
                // the screen in place again: its forms do not take the cursor
                formFocus.reload();
                const screen = this.mScreen;
                if (screen && screen.containerId && this.$root.reloadContainer) this.$root.reloadContainer(screen.containerId);
                else if (this.$root && this.$root.reloadSubscreens) this.$root.reloadSubscreens();
            },
            // the columns of a status board and the colors of a status calendar (or the labels of column-order values), asked once for the
            // values the rows have when the server did not write them in (a server-static screen, a status field chosen to group by)
            loadInfo() {
                const board = this.conf.board ? this.boardView : null;
                const cal = this.conf.calendar;
                const lv = moqui.listViews;
                const wantBoard = board && !board.columns && (board.statusTypeId || lv.isStatusField(board.groupField) || lv.list(board.columnOrder).length);
                const wantColors = cal && cal.colorField && !cal.colors && lv.isStatusField(cal.colorField);
                if (!wantBoard && !wantColors) return;
                const values = new Set(lv.list(board && board.columnOrder));
                (board ? this.boardItems : this.items).forEach((item) => {
                    if (wantBoard) values.add(lvText(item.row[board.groupField]));
                });
                this.items.forEach((item) => {
                    if (wantColors) values.add(lvText(item.row[cal.colorField]));
                });
                values.delete("");
                const params = { values: Array.from(values).join(","), statusTypeId: (board && board.statusTypeId) || "", statusFlowId: (board && board.statusFlowId) || "",
                    status: wantBoard ? (lv.isStatusField(board.groupField) || board.statusTypeId ? "true" : "false") : "true" };
                const key = JSON.stringify(params);
                if (key === this.infoKey) return;
                this.infoKey = key;
                const base = this.$root && this.$root.appRootPath ? this.$root.appRootPath : "";
                moqui.request(base + this.infoUrl, { params, load: moqui.loadFor(this) }).then((result) => { this.info = result.json || null; }, moqui.handleAjaxError);
            },
            // POST a transition with parameters; true when the answer has no errors (its messages shown), false after showing what was wrong
            post(action, params) {
                const token = this.$root ? this.$root.moquiSessionToken : "";
                const body = Object.assign({}, params, { moquiSessionToken: token });
                const base = this.$root && this.$root.appRootPath ? this.$root.appRootPath : "";
                const answered = moqui.request(base + action, { method: "POST", params: body, headers: token ? { "X-CSRF-Token": token } : {} }).then((result) => {
                    const json = result.json;
                    if (json && moqui.responseHasErrors(json)) { moqui.notifyMessages(json.messageInfos, json.errors, json.validationErrors); return false; }
                    if (json) moqui.notifyMessages(json.messageInfos);
                    return true;
                }, (err) => { moqui.handleAjaxError(err); return false; });
                return this.saving(answered);
            },
            cardTitle(row) { const field = (this.conf.board && this.conf.board.titleField) || (this.conf.calendar && this.conf.calendar.titleField); return moqui.listViews.text(row, field); },
            sumText(sum) {
                try { return moqui.l10n && moqui.l10n.format ? moqui.l10n.format(sum, (this.conf.board && this.conf.board.sumFormat) || "#,##0.##") : String(sum); } catch (err) { return String(sum); }
            },
            // ---- board ----
            dragAllowed(value) {
                if (!this.dragging) return false;
                const flow = this.flow;
                if (!flow || !moqui.listViews.isStatusField(this.boardView.groupField)) return true;
                return (flow[this.dragging.from] || []).includes(value);
            },
            // the board grouped by another of its group-fields: its columns asked for when it is a status field the server gave none of
            setGroup(field) {
                if (!field || field === this.boardView.groupField) return;
                this.groupBy = field === this.conf.board.groupField ? "" : field;
                this.moved = {};
                this.info = null;
                this.infoKey = "";
                try { root.sessionStorage.setItem("moqui." + this.prefKey + "_group", field); } catch (err) { /* no storage */ }
                this.loadInfo();
            },
            // a click on a card opens it: the link of its title (the first link of the card), unless the click was on a control of the
            // card (a link, a button, a field, an in-place edit: moqui.listViews.onControl) or ended a drag; in the peek pane while it shows
            openCard(event, item) {
                if (Date.now() - this.dragEnded < 350) return;
                const target = event.target;
                if (moqui.listViews.onControl(target, event.currentTarget)) return;
                if (this.peekShown && item) { this.peekSelect(this.peekKeyOf(item.row)); return; }
                const card = event.currentTarget;
                const link = card && card.querySelector ? card.querySelector(".m-card-title a[href], a[href]") : null;
                if (link) link.click();
            },
            bindSortables() {
                const board = this.$refs.board;
                if (!board || !this.conf.board || !this.conf.board.transition) return;
                const lists = Array.from(board.querySelectorAll(".m-board-cards"));
                this.sortables = (this.sortables || []).filter((sortable) => lists.includes(sortable.el) || (sortable.destroy(), false));
                const bind = () => {
                    lists.forEach((el) => {
                        if (this.sortables.some((sortable) => sortable.el === el)) return;
                        this.sortables.push(root.Sortable.create(el, {
                            group: this.uid, sort: false, draggable: ".m-board-card", forceFallback: true, fallbackTolerance: 4, delay: 150, delayOnTouchOnly: true,
                            animation: 120, ghostClass: "m-board-card--ghost", chosenClass: "m-board-card--chosen", dragClass: "m-board-card--drag",
                            onStart: (evt) => { this.dragging = { from: evt.from.dataset.value, index: Number(evt.item.dataset.index) }; },
                            onEnd: (evt) => {
                                const from = evt.from.dataset.value;
                                const to = evt.to.dataset.value;
                                const index = Number(evt.item.dataset.index);
                                // the card back where the page has it; the model moves it
                                if (evt.from !== evt.to && evt.item.parentNode === evt.to) {
                                    evt.to.removeChild(evt.item);
                                    evt.from.insertBefore(evt.item, evt.from.children[evt.oldIndex] || null);
                                }
                                this.dragging = null;
                                this.dragEnded = Date.now();
                                if (from !== to) this.moveCard(index, to);
                            }
                        }));
                    });
                };
                if (root.Sortable) bind();
                else moqui.loadScript("/libs/sortablejs/Sortable.min.js", null, () => !!root.Sortable).then(() => { if (this.current === "board") bind(); }, (err) => console.warn("SortableJS did not load", err));
            },
            unbindSortables() {
                (this.sortables || []).forEach((sortable) => { try { sortable.destroy(); } catch (err) { /* gone with its element */ } });
                this.sortables = [];
            },
            moveCard(index, to) {
                const item = this.boardItems.find((entry) => entry.index === index);
                if (!item || !this.conf.board.transition) return;
                const before = this.moved[index];
                this.moved = Object.assign({}, this.moved, { [index]: Object.assign({}, before, { group: to }) });
                const params = Object.assign({}, this.conf.board.parameters || {}, moqui.listViews.keyParams(item.row, this.conf.board.keyFields));
                // the new value under the field's name (parameter-name for group-field) and, with group-fields, the field as groupField
                const view = this.boardView;
                params[view.parameterName || view.groupField] = to;
                if (this.groupOptions.length) params.groupField = view.groupField;
                this.post(this.conf.board.transition, params).then((ok) => {
                    if (ok) return;
                    const moved = Object.assign({}, this.moved);
                    if (before) moved[index] = before; else delete moved[index];
                    this.moved = moved;
                });
            },
            // ---- tree: the slots m-list-tree draws a row with, passed on ----
            treeSlotNames() { return Object.keys((this.reads.tree ? this.reads.tree.slots : this.$slots) || {}).filter((name) => name === "tree" || name.indexOf("tree_") === 0); },
            // ---- peek ----
            peekKeyOf(row) { return row && this.peek ? lvText(row[this.peek.keyField]) : ""; },
            setPeek(on) {
                const value = on ? "true" : "false";
                this.peekOn = !!on;
                if (!on) this.peekSelect("");
                try { root.sessionStorage.setItem("moqui." + this.peekPref, value); } catch (err) { /* no storage */ }
                const config = qvt.config || moqui.config;
                if (config) config.preferences = Object.assign({}, config.preferences, { [this.peekPref]: value });
                if (this.$root && this.$root.setPreference && this.$root.userId) this.$root.setPreference(this.peekPref, value);
            },
            peekSelect(key) { this.peekKey = key ? String(key) : ""; },
            // a change made in the pane whose answer is the peeked record again stays beside the list: the list and the pane load
            // again, the pane with the parameters it has now, or the pane alone with the dialog that the answer opens again; one
            // whose answer names no screen has the rows read again. id is the element's that made it, else the one with the focus;
            // it has the focus again. Any other answer is the page's
            peekAnswer(url, id) {
                if (!this.peekShown) return false;
                const pane = this.$refs.pane;
                const active = root.document && root.document.activeElement;
                const held = active && active.closest && active.closest(".m-peek-pane") ? active.closest("[id]") : null;
                const focusId = id || (held && held.closest(".m-peek-pane") ? held.id : "");
                if (!url) {
                    if (!this.reload) { this.keepPane(this.paneUrl({})); focusDrawnAgain(focusId); }
                    this.reloadRows();
                    return true;
                }
                const to = moqui.parseHref(this.$root.getLinkPath(url));
                const params = moqui.searchToObj(to.search);
                if (to.path !== moqui.parseHref(this.$root.getLinkPath(this.peek.url)).path || String(params[this.peek.keyField]) !== this.peekKey) return false;
                const next = this.paneUrl(params);
                focusDrawnAgain(focusId);
                if (params._openDialog) { pane.load(next); return true; }
                if (this.reload) pane.load(next); else this.keepPane(next);
                this.reloadRows();
                return true;
            },
            // the peeked record's screen with the parameters the pane has now, less a dialog opened by them, and these
            paneUrl(params) {
                const at = (text) => moqui.parseHref(this.$root.getLinkPath(text));
                const now = this.$refs.pane && this.$refs.pane.curUrl ? at(this.$refs.pane.curUrl) : null;
                const present = now && now.path === at(this.peek.url).path ? moqui.searchToObj(now.search)
                    : Object.assign({}, this.peek.parameters, { [this.peek.keyField]: this.peekKey });
                delete present._openDialog;
                return this.peek.url + "?" + moqui.objToSearch(Object.assign(present, params, { peek: "true" }));
            },
            keepPane(url) { keptPane = url ? { pref: this.peekPref, key: this.peekKey, url, at: Date.now() } : null; },
            // the selected key in the URL as peekId, so a peeked row is a link; not for a list in a container, whose URL is its own
            peekUrlParam() {
                const rootVm = this.$root;
                if ((this.mScreen && this.mScreen.containerId) || !rootVm || !rootVm.currentParameters) return;
                const params = Object.assign({}, rootVm.currentParameters);
                if (this.peekKey) params.peekId = this.peekKey; else delete params.peekId;
                if (String(params.peekId || "") === String(rootVm.currentParameters.peekId || "")) return;
                this.replaceParams(params);
            },
            // a click on a list row, not on a control of it, opens the row in the peek pane
            onPeekClick(event) {
                if (!this.peekShown || this.current !== "list") return;
                const target = event.target;
                const rowEl = target && target.closest ? target.closest("[data-row]") : null;
                if (!rowEl || rowEl.closest(".m-list-views") !== this.$el || moqui.listViews.onControl(target, rowEl)) return;
                const row = this.rows[Number(rowEl.getAttribute("data-row"))];
                if (row && !row._moquiRowType) this.peekSelect(this.peekKeyOf(row));
            },
            // the list's row of the peeked key marked selected (the list's own rows are the server's, so by their class)
            markPeekRow() {
                const el = this.$el;
                if (!el || !el.querySelectorAll) return;
                el.querySelectorAll(".m-list-views-list [data-row]").forEach((rowEl) => {
                    if (rowEl.closest(".m-list-views") !== el) return;
                    const row = this.rows[Number(rowEl.getAttribute("data-row"))];
                    rowEl.classList.toggle("selected", this.peekShown && !!this.peekKey && !!row && this.peekKeyOf(row) === this.peekKey);
                });
            },
            // the keys of the rows in the order the view shows them, for Up and Down
            peekOrder() {
                if (this.current === "tree") return this.treeKeys;
                if (this.current === "board") return [].concat(...this.columns.map((column) => column.items.map((item) => this.peekKeyOf(item.row))));
                return this.items.map((item) => this.peekKeyOf(item.row));
            },
            // Up and Down move the peek pane through the rows, Escape closes it; not while typing, in a menu or dialog, or with a modifier.
            // On a focused list row the row keys move (moqui.listKeys) and the pane follows (onRowCurrent); from elsewhere in the list view
            // Up and Down peek the next row and focus it, so the keys after are the row's.
            onPeekKey(event) {
                if (!this.peekShown || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
                const target = event.target;
                if (target && target.closest && target.closest("input, textarea, select, [contenteditable='true'], [contenteditable=''], .q-menu, .q-dialog, .m-list-tree")) return;
                if (event.key === "Escape" && this.peekKey) { event.preventDefault(); this.peekSelect(""); return; }
                if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
                if (moqui.listKeys && moqui.listKeys.rowOf(target)) return;
                const keys = this.peekOrder().filter((key) => key);
                if (!keys.length) return;
                const at = keys.indexOf(this.peekKey);
                const next = at < 0 ? (event.key === "ArrowDown" ? 0 : keys.length - 1) : at + (event.key === "ArrowDown" ? 1 : -1);
                if (next < 0 || next >= keys.length) return;
                event.preventDefault();
                this.peekSelect(keys[next]);
                if (this.current === "list") this.$nextTick(() => { const rowEl = this.listRowOf(keys[next]); if (rowEl && moqui.listKeys) moqui.listKeys.rove(rowEl); if (rowEl && rowEl.focus) rowEl.focus(); });
            },
            // the list's row element of a peek key
            listRowOf(key) {
                const el = this.$el;
                if (!el || !el.querySelectorAll || !key) return null;
                return Array.from(el.querySelectorAll(".m-list-views-list [data-row]")).find((rowEl) => {
                    if (rowEl.closest(".m-list-views") !== el) return false;
                    const row = this.rows[Number(rowEl.getAttribute("data-row"))];
                    return !!row && this.peekKeyOf(row) === key;
                }) || null;
            },
            // a row key moved the list's current row: the peek pane shows it, as Up and Down do
            onRowCurrent(event) {
                if (!this.peekShown || this.current !== "list") return;
                const rowEl = event && event.target;
                if (!rowEl || !rowEl.getAttribute || rowEl.closest(".m-list-views") !== this.$el) return;
                const row = this.rows[Number(rowEl.getAttribute("data-row"))];
                if (row && !row._moquiRowType) this.peekSelect(this.peekKeyOf(row));
            },
            // the tree's focused row follows into the pane once a row is peeked
            treeFocus(key) { if (this.peekShown && this.peekKey && key) this.peekSelect(key); },
            openFull() {
                const linkOf = (key) => {
                    const url = this.peek.url + "?" + moqui.objToSearch(Object.assign({}, this.peek.parameters || {}, { [this.peek.keyField]: key }));
                    return this.$root && this.$root.getLinkPath ? this.$root.getLinkPath(url) : url;
                };
                const url = linkOf(this.peekKey);
                // the walk of the list's page (moqui.recordWalk), as a click on a row's link keeps it: [ and ] step from the record
                const keys = this.viewRows.filter((row) => row && !row._moquiRowType).map((row) => this.peekKeyOf(row)).filter((key) => key !== null && key !== undefined && key !== "");
                const at = keys.indexOf(this.peekKey);
                const root_ = this.$root;
                const rowCount = this.viewRows.filter((row) => row && !row._moquiRowType).length;
                // as fromLink: every row of the page has a key, else no walk of the whole list
                if (at >= 0 && keys.length > 1 && keys.length === rowCount && root_ && "recordWalk" in root_) {
                    const table = this.$el && this.$el.querySelector ? this.$el.querySelector(".m-list-views-list .table") : null;
                    const number = (name) => {
                        const text = table ? table.getAttribute(name) : null;
                        const value = text === null || text === "" ? NaN : Number(text);
                        return Number.isFinite(value) && value >= 0 ? value : null;
                    };
                    const walk = recordWalk.ofLinks(keys.map(linkOf), at, recordWalk.listOf(table, root_.currentLinkUrl), number("data-count"), number("data-page-index"), number("data-page-size"));
                    root_.recordWalk = walk;
                    recordWalk.save(walk);
                }
                if (root_ && root_.setUrl) root_.setUrl(url);
            },
            // the separator dragged: the pane's width, kept for the tab, between 320 px and what leaves the list 480 px
            onPeekResize(event) {
                const body = this.$refs.body;
                if (!body || !body.getBoundingClientRect) return;
                event.preventDefault();
                const rect = body.getBoundingClientRect();
                const move = (moved) => { this.peekWidth = Math.round(Math.max(320, Math.min(rect.right - moved.clientX, rect.width - 480))); };
                const up = () => {
                    root.removeEventListener("pointermove", move);
                    root.removeEventListener("pointerup", up);
                    try { root.sessionStorage.setItem("moqui." + this.peekPref + "_width", String(this.peekWidth)); } catch (err) { /* no storage */ }
                };
                root.addEventListener("pointermove", move);
                root.addEventListener("pointerup", up);
            },
            // ---- calendar ----
            setMode(mode) { if (mode) { this.calMode = mode; this.pop.open = false; } },
            saveCalendar() { try { root.sessionStorage.setItem("moqui." + this.prefKey + "_cal", JSON.stringify({ mode: this.calMode, anchor: this.anchor })); } catch (err) { /* no storage */ } },
            shift(by) { this.anchor = moqui.listViews.shift(this.anchor, this.calMode, by); },
            goToday() { this.anchor = this.todayDay; },
            goDay(day) { this.anchor = day; if (this.modeOptions.some((option) => option.value === "day")) this.calMode = "day"; },
            scrollToMorning() {
                const el = this.$refs.calScroll;
                // the time grid starts at seven in the morning, once for each grid shown
                if (el && el !== this.scrolledEl) { el.scrollTop = 7 * this.hourPx - 10; this.scrolledEl = el; }
            },
            dayFormat(day, options) {
                try { return new Intl.DateTimeFormat(this.locale, Object.assign({ timeZone: "UTC" }, options)).format(new Date(day * LV_DAY_MS)); } catch (err) { return moqui.listViews.dayKey(day); }
            },
            clock(minutes) {
                const m = ((minutes % 1440) + 1440) % 1440;
                try { return new Intl.DateTimeFormat(this.locale, { timeZone: "UTC", hour: "numeric", minute: "2-digit" }).format(new Date(m * 60000)); } catch (err) { return String(Math.floor(m / 60)).padStart(2, "0") + ":" + String(m % 60).padStart(2, "0"); }
            },
            hourLabel(hour) {
                try { return new Intl.DateTimeFormat(this.locale, { timeZone: "UTC", hour: "numeric" }).format(new Date(hour * 3600000)); } catch (err) { return String(hour); }
            },
            timeRange(ev) {
                const startDay = Math.floor(ev.start / 1440);
                const endDay = Math.floor((ev.end - 1) / 1440);
                if (ev.allDay) return startDay === endDay ? this.labels.allDay : this.dayFormat(startDay, { month: "short", day: "numeric" }) + " – " + this.dayFormat(endDay, { month: "short", day: "numeric" });
                const from = this.clock(ev.start);
                const to = this.clock(ev.end);
                return startDay === Math.floor(ev.end / 1440) || ev.end % 1440 === 0 ? from + " – " + to : from + " – " + this.dayFormat(Math.floor(ev.end / 1440), { month: "short", day: "numeric" }) + " " + to;
            },
            chipClass(ev) { return ev.allDay ? ["m-cal-chip--filled", "bg-" + ev.color, moqui.listViews.lightColor(ev.color) ? "text-dark" : "text-white"] : []; },
            eventClass(ev) { return ["bg-" + ev.color, moqui.listViews.lightColor(ev.color) ? "text-dark" : "text-white", { "m-cal-event--moving": this.preview && this.preview.index === ev.index }]; },
            eventStyle(place) {
                const width = 100 / place.lanes;
                return { top: (place.from / 60 * this.hourPx) + "px", height: Math.max((place.to - place.from) / 60 * this.hourPx - 2, 16) + "px",
                    left: "calc(" + (place.lane * width) + "% + 1px)", width: "calc(" + width + "% - 3px)" };
            },
            spanStyle(start, end, day) {
                const from = start - day * 1440;
                return { top: (from / 60 * this.hourPx) + "px", height: Math.max((end - start) / 60 * this.hourPx - 2, 14) + "px" };
            },
            // the zone under the pointer: {zone, day, resource, minutes} for a time column (minutes from its top), day and resource for the others
            zoneAt(event) {
                const el = root.document.elementFromPoint ? root.document.elementFromPoint(event.clientX, event.clientY) : null;
                const zoneEl = el && el.closest ? el.closest("[data-zone]") : null;
                if (!zoneEl || !this.$el.contains(zoneEl)) return null;
                const out = { zone: zoneEl.dataset.zone, day: Number(zoneEl.dataset.day), resource: zoneEl.dataset.res === undefined ? null : zoneEl.dataset.res };
                if (out.zone === "time") {
                    const rect = zoneEl.getBoundingClientRect();
                    out.minutes = Math.max(0, Math.min(1440, (event.clientY - rect.top) / this.hourPx * 60));
                }
                return out;
            },
            onEventDown(event, ev, kind) {
                if (event.button !== undefined && event.button !== 0) return;
                const at = this.zoneAt(event);
                this.drag = { kind, ev, x: event.clientX, y: event.clientY, moved: false, target: event.currentTarget,
                    grab: at && at.zone === "time" ? at.day * 1440 + at.minutes - ev.start : 0, grabDay: at ? at.day : Math.floor(ev.start / 1440) };
                this.startPointer();
            },
            onCellDown(event, day, zone, resource) {
                if (event.button !== undefined && event.button !== 0) return;
                if (!this.conf.calendar || !(this.conf.calendar.createTransition || this.conf.calendar.createScreen)) return;
                const at = this.zoneAt(event);
                const start = zone === "time" && at ? day * 1440 + Math.floor((at.minutes || 0) / 30) * 30 : day * 1440;
                this.drag = { kind: "create", zone, day, resource, x: event.clientX, y: event.clientY, moved: false, start, target: event.currentTarget };
                this.selection = { zone, day, col: (resource !== null && resource !== undefined ? "r" + resource : "d" + day), start, end: zone === "time" ? start + 60 : start + 1440 };
                this.startPointer();
            },
            startPointer() {
                if (!this.pointerMove) {
                    this.pointerMove = (event) => this.onPointerMove(event);
                    this.pointerUp = (event) => this.onPointerUp(event);
                    // the browser took the pointer (a touch that scrolls the page): nothing is moved or made
                    this.pointerCancel = () => { this.endPointer(); this.drag = null; this.preview = null; this.selection = null; };
                }
                root.addEventListener("pointermove", this.pointerMove);
                root.addEventListener("pointerup", this.pointerUp);
                root.addEventListener("pointercancel", this.pointerCancel);
            },
            endPointer() {
                if (!this.pointerMove) return;
                root.removeEventListener("pointermove", this.pointerMove);
                root.removeEventListener("pointerup", this.pointerUp);
                root.removeEventListener("pointercancel", this.pointerCancel);
            },
            onPointerMove(event) {
                const drag = this.drag;
                if (!drag) return;
                if (!drag.moved && Math.abs(event.clientX - drag.x) + Math.abs(event.clientY - drag.y) < 5) return;
                if (drag.kind !== "create" && !this.canMove) return;
                drag.moved = true;
                if (event.preventDefault) event.preventDefault();
                const at = this.zoneAt(event);
                if (!at) return;
                const lv = moqui.listViews;
                if (drag.kind === "create") {
                    if (drag.zone !== "time" || at.zone !== "time" || at.day !== drag.day) return;
                    const minutes = at.day * 1440 + lv.snap(at.minutes, 30);
                    this.selection = Object.assign({}, this.selection, { start: Math.min(drag.start, minutes), end: Math.max(drag.start + 30, minutes) });
                    return;
                }
                const ev = drag.ev;
                const length = ev.end - ev.start;
                if (drag.kind === "resize") {
                    if (at.zone !== "time") return;
                    const end = Math.max(ev.start + 15, at.day * 1440 + lv.snap(at.minutes, 15));
                    this.preview = { index: ev.index, start: ev.start, end };
                } else if (at.zone === "time" && !ev.allDay) {
                    const start = Math.max(at.day * 1440, Math.min(at.day * 1440 + 1440 - 15, at.day * 1440 + lv.snap(at.minutes - drag.grab, 15)));
                    this.preview = { index: ev.index, start, end: start + length, resource: at.resource };
                } else if ((at.zone === "month" || (at.zone === "allday" && ev.allDay)) && !isNaN(at.day)) {
                    const shift = (at.day - drag.grabDay) * 1440;
                    this.preview = { index: ev.index, start: ev.start + shift, end: ev.end + shift, resource: at.zone === "allday" ? at.resource : undefined };
                }
            },
            onPointerUp(event) {
                this.endPointer();
                const drag = this.drag;
                this.drag = null;
                if (!drag) return;
                if (drag.kind === "create") {
                    const selection = this.selection;
                    if (selection) this.openCreate(selection, drag.resource);
                    return;
                }
                const preview = this.preview;
                if (!drag.moved || !preview) {
                    this.preview = null;
                    if (drag.kind !== "resize") this.openEvent(event, drag.ev, drag.target);
                    return;
                }
                this.preview = null;
                const ev = drag.ev;
                if (preview.start === ev.start && preview.end === ev.end && (preview.resource === undefined || preview.resource === ev.resource)) return;
                this.moveEvent(ev, preview);
            },
            moveEvent(ev, change) {
                const before = this.moved[ev.index];
                const move = { start: change.start, end: change.end };
                if (change.resource !== undefined && change.resource !== null) move.resource = change.resource;
                this.moved = Object.assign({}, this.moved, { [ev.index]: move });
                const params = moqui.listViews.moveParams(ev, this.conf.calendar, this.timeZone, change);
                this.post(this.conf.calendar.transition, params).then((ok) => {
                    if (ok) return;
                    const moved = Object.assign({}, this.moved);
                    if (before) moved[ev.index] = before; else delete moved[ev.index];
                    this.moved = moved;
                });
            },
            openEvent(event, ev, target) {
                const el = target || (event && event.currentTarget) || null;
                const rect = el && el.getBoundingClientRect ? el.getBoundingClientRect() : { left: event.clientX || 0, top: event.clientY || 0, width: 0, height: 0 };
                this.anchorRect = { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
                this.pop = { open: false, index: ev.index, when: ev.timeText + (ev.allDay ? "" : ", " + this.dayFormat(Math.floor(ev.start / 1440), { weekday: "short", month: "short", day: "numeric" })) };
                this.$nextTick(() => { this.pop.open = true; });
            },
            // the quick create: the create-screen in the dialog with the start and end (and resource) as parameters, else the form that posts the
            // create-transition with the title, start and end
            openCreate(selection, resource) {
                const cal = this.conf.calendar;
                const lv = moqui.listViews;
                // a day without a time: all day with an all-day field (its first and last day), else nine to ten
                const allDay = selection.zone !== "time";
                const dateOnly = allDay && !!cal.allDayField;
                let start = selection.start;
                let end = selection.end;
                if (allDay && !dateOnly) { start += 9 * 60; end = start + 60; }
                const values = {};
                values[this.startName] = lv.timeText(start, dateOnly);
                if (cal.endField) values[this.endName] = lv.timeText(dateOnly ? end - 1440 : end, dateOnly);
                if (cal.allDayField) values[cal.allDayParameter || cal.allDayField] = allDay ? "Y" : "N";
                if (cal.resourceField && resource !== null && resource !== undefined && resource !== "") values[cal.resourceParameter || cal.resourceField] = resource;
                const fixed = Object.assign({}, cal.createParameters || {});
                this.selection = null;
                if (cal.createScreen) {
                    const search = moqui.objToSearch(Object.assign({}, fixed, values));
                    this.create = { open: true, initial: {}, url: cal.createScreen + (search ? (cal.createScreen.indexOf("?") >= 0 ? "&" : "?") + search : ""), dateType: "date-time" };
                    return;
                }
                const initial = Object.assign({}, fixed, values);
                if (cal.titleField) initial[cal.titleField] = "";
                this.create = { open: true, initial, url: "", dateType: dateOnly ? "date" : "date-time" };
            },
            afterCreate() {
                this.create = Object.assign({}, this.create, { open: false });
                if (this.reload) this.reload();
                this.loadRange(true);
            }
        }
    });

    /* ========== list views: a form-list as a tree ========== */

    // The tree of a form-list (view-tree; style-guide §3.15): the rows known (the list's page, the levels fetched as rows open, the
    // ancestors the find left out) as {key: {key, row, index, parent, muted, order}}, index the row's place on the page (its tree_{index}
    // slot) or null. The helpers are pure, for the node tests (WebrootVue.qvt.views.test.js); m-list-tree draws them.
    moqui.listTree = {
        // the key of a row: its first key field's value as text
        keyOf(row, keyFields) {
            const name = moqui.listViews.list(keyFields)[0];
            return name && row ? lvText(row[name]) : "";
        },
        // the parent of a known row as the tree places it: its parent when that is known, else the top ("")
        placed(known, key) {
            const parent = known[key] ? lvText(known[key].parent) : "";
            return parent && known[parent] && parent !== key ? parent : "";
        },
        // the keys under each parent ("" the top) in order
        childrenOf(known) {
            const out = {};
            Object.keys(known).forEach((key) => {
                const parent = moqui.listTree.placed(known, key);
                (out[parent] = out[parent] || []).push(key);
            });
            Object.keys(out).forEach((parent) => out[parent].sort((a, b) => known[a].order - known[b].order));
            return out;
        },
        // The rows shown, depth first from the top: a row's children when it is open, each with its level (1 at the top), its place among
        // its siblings and their count; after an open row's children what extra(key) gives (a loading, error or more row) at their level.
        visible(known, children, isOpen, extra) {
            const out = [];
            const seen = new Set();
            const walk = (parent, level) => {
                const keys = children[parent] || [];
                keys.forEach((key, index) => {
                    if (seen.has(key)) return;
                    seen.add(key);
                    out.push({ kind: "row", key, level, posinset: index + 1, setsize: keys.length });
                    if (!isOpen(key)) return;
                    walk(key, level + 1);
                    (extra ? extra(key) : []).forEach((kind) => out.push({ kind, key, level: level + 1 }));
                });
            };
            walk("", 1);
            return out;
        },
        // the parents the known rows name that are not known (what ancestor-transition is asked for)
        missing(known) {
            const out = [];
            Object.keys(known).forEach((key) => {
                const parent = lvText(known[key].parent);
                if (parent && !known[parent] && out.indexOf(parent) < 0) out.push(parent);
            });
            return out;
        },
        // whether key is under (or is) top, by the known parents
        within(known, key, top) {
            const seen = new Set();
            let at = key;
            while (at && !seen.has(at)) {
                if (at === top) return true;
                seen.add(at);
                at = known[at] ? lvText(known[at].parent) : "";
            }
            return false;
        },
        // Where a row goes for a key (indent under the sibling above as its last child, outdent to after its parent, up and down among its
        // siblings), as the parent and the previous sibling a move posts (empty for the top and the first); null when it cannot move so.
        move(known, children, key, how) {
            const node = known[key];
            if (!node) return null;
            const parent = moqui.listTree.placed(known, key);
            const siblings = children[parent] || [];
            const at = siblings.indexOf(key);
            const own = lvText(node.parent);
            if (how === "indent") {
                if (at < 1) return null;
                const under = siblings[at - 1];
                const kids = (children[under] || []).filter((other) => other !== key);
                return { parent: under, previous: kids.length ? kids[kids.length - 1] : "" };
            }
            if (how === "outdent") return own && known[own] ? { parent: lvText(known[own].parent), previous: own } : null;
            if (how === "up") return at >= 1 ? { parent: own, previous: at >= 2 ? siblings[at - 2] : "" } : null;
            if (how === "down") return at >= 0 && at < siblings.length - 1 ? { parent: own, previous: siblings[at + 1] } : null;
            return null;
        },
        // A drop of key on the row target: before or after it (zone), or into it as its last child; after an open row with children is its
        // first child. null onto itself or into its own branch.
        drop(known, children, key, target, zone, targetOpen) {
            if (!known[key] || !known[target] || moqui.listTree.within(known, target, key)) return null;
            const kidsOf = (parent) => (children[parent] || []).filter((other) => other !== key);
            if (zone === "into") { const kids = kidsOf(target); return { parent: target, previous: kids.length ? kids[kids.length - 1] : "" }; }
            if (zone === "after" && targetOpen && kidsOf(target).length) return { parent: target, previous: "" };
            const parent = lvText(known[target].parent);
            if (zone === "after") return { parent, previous: target };
            const siblings = kidsOf(moqui.listTree.placed(known, target));
            const at = siblings.indexOf(target);
            return { parent, previous: at >= 1 ? siblings[at - 1] : "" };
        },
        // the parent and the previous sibling a row has now, to tell a move that changes nothing
        place(known, children, key) {
            const siblings = children[moqui.listTree.placed(known, key)] || [];
            const at = siblings.indexOf(key);
            return { parent: known[key] ? lvText(known[key].parent) : "", previous: at >= 1 ? siblings[at - 1] : "" };
        },
        // the indent of a level: 20 px a level to the sixth (12 px to the fourth on a phone), then its number shown
        indent(level, phone) {
            const cap = phone ? 4 : 6;
            return { px: (Math.min(level, cap) - 1) * (phone ? 12 : 20), deep: level > cap };
        },
        // The rows open at a level (Expand to level n: the rows above level n that have children; all for "all") over the known rows;
        // hasChildren(key) tells a row that may have children
        openTo(children, level, hasChildren) {
            const max = level === "all" ? Infinity : Number(level) || 1;
            const out = {};
            const walk = (parent, depth) => (children[parent] || []).forEach((key) => {
                if (depth >= max || !hasChildren(key) || out[key]) return;
                out[key] = true;
                walk(key, depth + 1);
            });
            walk("", 1);
            return out;
        }
    };

    // The tree view of m-list-views (view-tree, style-guide §3.15), in the list's look: a div table with the list's columns (each row of
    // the page its tree_{index} slot, the list's cells; else the tree slot, else the text of its fields) and the roll-up columns at the
    // right, a totals row of the top-level rows. A row opens to its children (asked of children-transition with the list's find; 200 shown
    // and a Show more row for the next 200), under it with a skeleton row while they come and an error row with Retry if they fail. The
    // rows open are the branches that hold a row of the page until the user opens or closes one, then those kept for the tab; Expand to
    // level n opens the rows above
    // it (the level in the URL as treeLevel). The page's rows whose parents are not known are placed under their ancestors, asked of
    // ancestor-transition and shown muted. With a transition a row is dragged (from anywhere but a control of it) before, after or into
    // another, or moved by Tab, Shift+Tab (once a row is clicked or reached with the arrows), Alt+Up and Alt+Down; each posts the key fields, the parent field and previousSiblingId and asks
    // the list to load again. The keys are the treegrid's.
    // The row a key moved, until its tree has loaded again: {tree, key, at, by, items}, the tree's pref-key, the row's key, when, the
    // instance it was moved in and the rows that had then
    let movedRow = null;
    component("m-list-tree", {
        name: "mListTree",
        inject: { mScreen: { default: null } },
        props: { tree: { type: Object, required: true }, items: { type: Array, default: () => [] }, prefKey: String, find: Function, post: Function,
            peekable: Boolean, selected: String, peekField: String },
        emits: ["select", "moved", "focusrow", "keys", "level"],
        data() {
            return { known: {}, loaded: {}, loading: {}, failed: {}, more: {}, order: 0, openState: null, level: "", focusKey: "", armed: "", dragKey: "",
                dropAt: null, hover: { key: "", since: 0 }, capped: false, inTree: false };
        },
        template:
            '<div class="m-list-tree" :class="{\'m-list-tree--dragging\': !!dragKey}">' +
                '<div class="q-my-sm q-table__container q-table__card q-table--horizontal-separator q-table--dense q-table--flat"' +
                        ' :class="{\'q-table--dark\': $q.dark.isActive, \'q-table__card--dark\': $q.dark.isActive, \'q-dark\': $q.dark.isActive}">' +
                    '<div class="table q-table m-tree-table" role="treegrid" :aria-label="labels.tree">' +
                        '<div class="thead"><div class="tr" role="row">' +
                            '<div v-for="(column, c) in tree.columns" :key="\'h\' + c" class="th" role="columnheader" :class="column.align === \'right\' ? \'text-right\' : \'text-left\'">{{column.label}}</div>' +
                            '<div v-for="rollup in rollups" :key="\'r\' + rollup.name" class="th text-right m-tree-rollup" role="columnheader">{{rollup.label}}</div>' +
                        '</div></div>' +
                        '<div ref="body" class="tbody" @keydown="onKey">' +
                            '<template v-for="entry in rows" :key="entry.id">' +
                                '<div v-if="entry.kind === \'row\'" class="tr m-tree-row" role="row" :data-tree-key="entry.key" :tabindex="entry.key === focusShown ? 0 : -1"' +
                                        ' :aria-level="entry.level" :aria-setsize="entry.setsize" :aria-posinset="entry.posinset" :aria-expanded="entry.parent ? String(entry.open) : null"' +
                                        ' :aria-selected="entry.selected ? \'true\' : null" :class="entry.classes" :draggable="canMove && !entry.muted && armed === entry.key ? \'true\' : null"' +
                                        ' @click="onRowClick($event, entry)" @focus="focusKey = entry.key" @pointerdown="arm($event, entry)"' +
                                        ' @dragstart="onDragStart($event, entry)" @dragover="onDragOver($event, entry)" @drop="onDrop($event, entry)" @dragend="onDragEnd">' +
                                    '<slot :name="\'tree_\' + entry.index" :t="entry.t" :row="entry.row"><slot name="tree" :t="entry.t" :row="entry.row">' +
                                        '<div v-for="(column, c) in tree.columns" :key="c" class="td" :class="column.align === \'right\' ? \'text-right\' : null">' +
                                            '<div v-if="c === 0" class="m-tree-cell row no-wrap items-center"><m-tree-lead :t="entry.t"></m-tree-lead><div class="m-tree-label">{{cellText(entry.row, column)}}</div></div>' +
                                            '<template v-else>{{cellText(entry.row, column)}}</template>' +
                                        '</div>' +
                                    '</slot></slot>' +
                                    '<div v-for="rollup in rollups" :key="rollup.name" class="td text-right m-tree-rollup" :class="{\'m-muted\': !entry.parent}">{{rollupText(entry.row, rollup.name)}}</div>' +
                                '</div>' +
                                '<div v-else class="tr m-tree-extra" :data-extra="entry.kind">' +
                                    '<div class="td"><div class="m-tree-cell row no-wrap items-center" :style="{paddingLeft: (indentOf(entry.level).px + 24) + \'px\'}">' +
                                        '<q-skeleton v-if="entry.kind === \'loading\'" type="text" width="160px" height="20px"></q-skeleton>' +
                                        '<template v-else-if="entry.kind === \'error\'"><span class="text-negative">{{labels.failed}}</span>' +
                                            '<q-btn flat dense no-caps color="primary" class="q-ml-sm m-tree-retry" :label="labels.retry" @click="fetchLevel(entry.key)"></q-btn></template>' +
                                        '<q-btn v-else flat dense no-caps color="primary" class="m-tree-more" :label="labels.more" @click="more[entry.key] = shownOf(entry.key) + 200"></q-btn>' +
                                    '</div></div>' +
                                    '<div v-for="n in fillers" :key="n" class="td"></div>' +
                                '</div>' +
                            '</template>' +
                            '<div v-if="!rows.length" class="tr"><div class="td m-muted">{{labels.empty}}</div><div v-for="n in fillers" :key="n" class="td"></div></div>' +
                            '<div v-if="rollups.length && rows.length" class="tr m-tree-total text-weight-bold">' +
                                '<div class="td">{{totalLabel}}</div>' +
                                '<div v-for="n in tree.columns.length - 1" :key="\'f\' + n" class="td"></div>' +
                                '<div v-for="rollup in rollups" :key="rollup.name" class="td text-right m-tree-rollup">{{totalText(rollup.name)}}</div>' +
                            '</div>' +
                        '</div>' +
                    '</div>' +
                '</div>' +
            '</div>',
        computed: {
            labels() {
                const l = lvLocalize;
                return { tree: l("Tree"), failed: l("Could not load these rows"), retry: l("Retry"), more: l("Show 200 more"),
                    empty: l("Nothing to show"), open: l("Open"), close: l("Close"), total: l("Total") };
            },
            lt() { return moqui.listTree; },
            phone() { return !!(this.$q && this.$q.screen && this.$q.screen.lt.sm); },
            keyField() { return moqui.listViews.list(this.tree.keyFields)[0] || ""; },
            canMove() { return !!this.tree.transition; },
            rollups() { return this.tree.rollups || []; },
            fillers() { return Math.max(0, (this.tree.columns || []).length + this.rollups.length - 1); },
            children() { return moqui.listTree.childrenOf(this.known); },
            // the rows of the page by key, for a fetched row that is on the page (its slot)
            pageIndex() {
                const out = {};
                this.items.forEach((item) => { const key = moqui.listTree.keyOf(item.row, this.tree.keyFields); if (key) out[key] = item.index; });
                return out;
            },
            itemsKey() { try { return JSON.stringify(this.items.map((item) => item.row)); } catch (err) { return String(Math.random()); } },
            rows() {
                const lt = moqui.listTree;
                // a level shows 200 rows, and 200 more for each Show more (the top level is the list's page)
                const shown = {};
                Object.keys(this.children).forEach((key) => { shown[key] = key ? this.children[key].slice(0, this.shownOf(key)) : this.children[key]; });
                const extra = (key) => (this.loading[key] ? ["loading"] : this.failed[key] ? ["error"] : (this.children[key] || []).length > this.shownOf(key) ? ["more"] : []);
                return lt.visible(this.known, shown, (key) => this.isOpen(key), extra).map((entry, at) => {
                    if (entry.kind !== "row") return Object.assign(entry, { id: entry.kind + ":" + entry.key + ":" + at });
                    const node = this.known[entry.key];
                    const parent = this.hasChildren(entry.key);
                    const open = parent && this.isOpen(entry.key);
                    const selected = !!this.selected && !!this.peekField && lvText(node.row[this.peekField]) === this.selected;
                    const indent = lt.indent(entry.level, this.phone);
                    const drop = this.dropAt && this.dropAt.key === entry.key ? this.dropAt.zone : "";
                    return Object.assign(entry, { id: "row:" + entry.key, row: node.row, index: node.index, muted: node.muted, parent, open, selected,
                        classes: { "m-tree-row--parent": parent, "m-tree-row--muted": node.muted, selected, "m-tree-row--focus": entry.key === this.focusKey,
                            "m-tree-row--dragged": entry.key === this.dragKey, ["m-tree-drop-" + drop]: !!drop },
                        t: { key: entry.key, level: entry.level, parent, open, loading: !!this.loading[entry.key], indent: indent.px, deep: indent.deep,
                            openLabel: this.labels.open, closeLabel: this.labels.close, toggle: () => this.toggle(entry.key) } });
                });
            },
            focusShown() {
                const shown = this.rows.filter((entry) => entry.kind === "row");
                return shown.some((entry) => entry.key === this.focusKey) ? this.focusKey : (shown[0] ? shown[0].key : "");
            },
            topKeys() { return this.children[""] || []; },
            totalLabel() { return this.labels.total + " (" + this.topKeys.length + ")"; }
        },
        watch: {
            itemsKey() { this.rebuild(); },
            level: { handler(level) { this.$emit("level", level); }, immediate: true },
            rows: { handler(rows) { this.$emit("keys", rows.filter((entry) => entry.kind === "row").map((entry) => entry.row)); this.focusMoved(); }, immediate: true }
        },
        mounted() { this.$el.addEventListener("focusin", this.onFocusIn); this.focusMoved(); },
        created() {
            const params = (this.mScreen && this.mScreen.parameters) || (this.$root && this.$root.currentParameters) || {};
            let stored = null;
            try { stored = JSON.parse(root.sessionStorage.getItem("moqui." + this.prefKey + "_tree") || "null"); } catch (err) { stored = null; }
            if (Array.isArray(stored)) { this.openState = {}; stored.forEach((key) => { this.openState[String(key)] = true; }); }
            if (params.treeLevel && lvTreeLevels().some((option) => option.value === String(params.treeLevel))) this.level = String(params.treeLevel);
            this.rebuild();
        },
        methods: {
            indentOf(level) { return moqui.listTree.indent(level, this.phone); },
            shownOf(key) { return this.more[key] || 200; },
            // ---- the rows known ----
            add(row, muted, reorder) {
                const key = moqui.listTree.keyOf(row, this.tree.keyFields);
                if (!key) return false;
                const had = this.known[key];
                const index = this.pageIndex[key] === undefined ? null : this.pageIndex[key];
                // a row of the page or of a level keeps its place and is not muted; an ancestor does not take the place of either
                if (had && muted) return false;
                this.known[key] = { key, row: had && had.index !== null && index !== null ? had.row : row, index, parent: lvText(row[this.tree.parentField]), muted: !!muted,
                    order: had && !reorder ? had.order : ++this.order };
                return !had;
            },
            rebuild() {
                this.known = {};
                this.loaded = {};
                this.loading = {};
                this.failed = {};
                this.more = {};
                this.items.forEach((item) => this.add(item.row, false, true));
                this.loadAncestors(0);
                this.fetchOpen();
                if (this.level) this.applyLevel();
            },
            // the parents of the known rows that are not known, from ancestor-transition (ids), again for the ones its answer names
            loadAncestors(round) {
                const missing = moqui.listTree.missing(this.known);
                if (!this.tree.ancestorUrl || !missing.length || round > 8) return;
                this.ask(this.tree.ancestorUrl, Object.assign({}, this.tree.childrenParameters, { ids: missing.join(",") })).then((list) => {
                    let added = 0;
                    list.forEach((row) => { if (row && typeof row === "object" && this.add(row, true, true)) added++; });
                    if (added) this.loadAncestors(round + 1);
                }, (err) => console.warn("The ancestors of the tree did not load", err));
            },
            ask(path, params) {
                const prefix = this.$root && this.$root.appRootPath ? this.$root.appRootPath : "";
                return moqui.request(prefix + path, { params, load: moqui.loadFor(this) }).then((result) => moqui.listViews.answerRows(result.json, this.tree.listName));
            },
            // One level: the children of key, with the list's find without the parent field's own find, no paging (a pageSize would be kept
            // as the user's page size); the rows of the answer in its order.
            fetchLevel(key) {
                if (!this.tree.childrenUrl || this.loading[key]) return Promise.resolve();
                const tree = this.tree;
                const params = Object.assign(this.find ? this.find([tree.parentField]) : {}, tree.childrenParameters || {},
                    { [tree.parentField]: key, pageNoLimit: "true" });
                this.loading[key] = true;
                this.failed[key] = false;
                return this.ask(tree.childrenUrl, params).then((list) => {
                    list.forEach((row) => { if (row && typeof row === "object" && !row._moquiRowType) this.add(row, false, true); });
                    this.loaded[key] = true;
                    this.loading[key] = false;
                    // the rows under it that a level chosen opens, else the ones kept open
                    if (this.level) this.applyLevel(); else this.fetchOpen();
                }, (err) => {
                    this.loading[key] = false;
                    this.failed[key] = true;
                    console.warn("The rows under " + key + " did not load", err);
                });
            },
            // the children of the open rows that are not shown yet: each open row with no children known (or fewer than its child count)
            fetchOpen() {
                if (!this.openState) return;
                const count = this.tree.childCountField;
                Object.keys(this.openState).forEach((key) => {
                    const node = this.known[key];
                    if (!this.openState[key] || !node || this.loaded[key] || this.loading[key] || this.failed[key]) return;
                    const knownKids = (this.children[key] || []).length;
                    if (count ? moqui.listViews.number(node.row[count]) > knownKids : knownKids === 0) this.fetchLevel(key);
                });
            },
            // ---- open and closed ----
            hasChildren(key) {
                const node = this.known[key];
                if (!node) return false;
                if ((this.children[key] || []).length) return true;
                const count = this.tree.childCountField;
                if (count) return moqui.listViews.number(node.row[count]) > 0;
                return !this.loaded[key];
            },
            // open: as the user left it, else the branches that hold a known row
            isOpen(key) { return this.openState ? !!this.openState[key] : (this.children[key] || []).length > 0; },
            saveOpen() {
                const keys = Object.keys(this.openState || {}).filter((key) => this.openState[key]);
                try { root.sessionStorage.setItem("moqui." + this.prefKey + "_tree", JSON.stringify(keys)); } catch (err) { /* no storage */ }
            },
            // a row opened or closed by hand (or by a move): the level chosen no longer says what is open
            setOpen(key, open) {
                this.level = "";
                if (!this.openState) {
                    const now = {};
                    Object.keys(this.known).forEach((other) => { if (this.isOpen(other)) now[other] = true; });
                    this.openState = now;
                }
                this.openState[key] = !!open;
                this.saveOpen();
                if (open && !this.loaded[key] && this.hasChildren(key)) this.fetchLevel(key);
            },
            toggle(key) { this.setOpen(key, !this.isOpen(key)); },
            // Expand to level n: the rows above it open, their levels asked for as they come (Expand all stops past 500 rows)
            expandTo(value) {
                this.level = value;
                this.capped = false;
                this.applyLevel();
                this.levelParam();
            },
            applyLevel() {
                const level = this.level;
                if (!level) return;
                this.openState = moqui.listTree.openTo(this.children, level, (key) => this.hasChildren(key));
                this.saveOpen();
                const big = Object.keys(this.known).length > 500;
                if (big && level === "all" && !this.capped) {
                    this.capped = true;
                    moqui.notifyMessages(lvLocalize("Expand all stopped at 500 rows"));
                }
                Object.keys(this.openState).forEach((key) => {
                    if (!big && !this.loaded[key] && !this.loading[key] && !this.failed[key]) this.fetchLevel(key);
                });
            },
            // the level chosen in the URL as treeLevel; not for a list in a container
            levelParam() {
                const rootVm = this.$root;
                if ((this.mScreen && this.mScreen.containerId) || !rootVm || !rootVm.currentParameters || !root.history || !root.history.replaceState) return;
                rootVm.currentParameters = Object.assign({}, rootVm.currentParameters, { treeLevel: this.level });
                root.history.replaceState(root.history.state, "", rootVm.currentLinkUrl);
                if (rootVm.rememberHistory) rootVm.rememberHistory();
            },
            // ---- cells ----
            cellText(row, column) { return (column.fields || []).map((field) => moqui.listViews.text(row, field)).filter((text) => text).join(" "); },
            rollupText(row, name) {
                const shown = row ? row[name + "_display"] : null;
                if (shown !== undefined && shown !== null && shown !== "") return lvText(shown);
                const value = row ? row[name] : null;
                if (value === null || value === undefined || value === "") return "";
                // a number formatted, other text (done of total, 6/8) as it is
                return typeof value === "number" || /^-?\d+(\.\d+)?$/.test(String(value)) ? this.number(Number(value)) : lvText(value);
            },
            number(value) {
                try { return moqui.l10n && moqui.l10n.format ? moqui.l10n.format(value, "#,##0.##") : String(value); } catch (err) { return String(value); }
            },
            // the totals row: the top-level rows' roll-ups, so nothing counts twice; none for a roll-up that is not a number (done of total)
            totalText(name) {
                const values = this.topKeys.map((key) => this.known[key].row[name]).filter((value) => value !== null && value !== undefined && value !== "");
                if (values.some((value) => typeof value !== "number" && !/^-?\d+(\.\d+)?$/.test(String(value)))) return "";
                return this.number(values.reduce((sum, value) => sum + Number(value), 0));
            },
            // ---- rows: click, keys ----
            onRowClick(event, entry) {
                if (moqui.listViews.onControl(event.target, event.currentTarget)) return;
                this.focusKey = entry.key;
                this.inTree = true;
                if (this.peekable) this.$emit("select", entry.row);
            },
            rowEl(key) {
                const body = this.$refs.body;
                if (!body) return null;
                return Array.from(body.querySelectorAll("[data-tree-key]")).find((el) => el.getAttribute("data-tree-key") === key) || null;
            },
            focusRow(key) {
                if (!key) return;
                this.focusKey = key;
                const entry = this.rows.find((other) => other.kind === "row" && other.key === key);
                if (entry) this.$emit("focusrow", entry.row);
                this.$nextTick(() => { const el = this.rowEl(key); if (el) { el.focus(); this.inTree = true; } });
            },
            // the row that a key moved has the focus again once the rows loaded since then show it (a level may load after the page's
            // rows), so that the next key is its too; not when the user has gone elsewhere meanwhile
            focusMoved() {
                const moved = movedRow;
                if (!moved || !this.$el || moved.tree !== this.prefKey || (moved.by === this && moved.items === this.itemsKey)) return;
                const at = root.document.activeElement;
                if (Date.now() - moved.at > formFocus.MS || (at && at !== root.document.body && !this.$el.contains(at))) { movedRow = null; return; }
                if (!this.rows.some((entry) => entry.kind === "row" && entry.key === moved.key)) return;
                movedRow = null;
                this.focusRow(moved.key);
            },
            // the treegrid's keys on the focused row (not in a control of it): Up, Down, Home, End, Right, Left, Enter, and the moves.
            // Tab moves a row only for one who works in the tree (inTree: a row clicked, or reached with these keys, until Escape or
            // the focus is elsewhere); for one who came to the row with Tab it goes on through the page
            onFocusIn(event) {
                const at = event.target;
                if (!at.hasAttribute("data-tree-key") || !event.relatedTarget || !event.currentTarget.contains(event.relatedTarget)) this.inTree = false;
            },
            onKey(event) {
                const rowEl = event.target && event.target.closest ? event.target.closest("[data-tree-key]") : null;
                if (!rowEl || rowEl !== event.target) return;
                const key = rowEl.getAttribute("data-tree-key");
                const shown = this.rows.filter((entry) => entry.kind === "row");
                const at = shown.findIndex((entry) => entry.key === key);
                const entry = shown[at];
                if (!entry) return;
                const go = (other) => { event.preventDefault(); if (other) this.focusRow(other.key); };
                if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) { event.preventDefault(); this.moveBy(entry, event.key === "ArrowUp" ? "up" : "down"); return; }
                if (event.altKey || event.ctrlKey || event.metaKey) return;
                if (event.key === "ArrowDown") go(shown[at + 1]);
                else if (event.key === "ArrowUp") go(shown[at - 1]);
                else if (event.key === "Home") go(shown[0]);
                else if (event.key === "End") go(shown[shown.length - 1]);
                else if (event.key === "ArrowRight") {
                    event.preventDefault();
                    if (entry.parent && !entry.open) this.setOpen(key, true);
                    else if (entry.open && shown[at + 1] && shown[at + 1].level > entry.level) this.focusRow(shown[at + 1].key);
                } else if (event.key === "ArrowLeft") {
                    event.preventDefault();
                    if (entry.open) this.setOpen(key, false);
                    else { const up = moqui.listTree.placed(this.known, key); if (up) this.focusRow(up); }
                } else if (event.key === "Enter") {
                    const link = rowEl.querySelector("a[href]");
                    event.preventDefault();
                    if (link) link.click();
                    else if (this.peekable) this.$emit("select", entry.row);
                } else if (event.key === "Escape") {
                    this.inTree = false;
                } else if (event.key === "Tab" && this.inTree && this.canMove && !entry.muted) {
                    event.preventDefault();
                    this.moveBy(entry, event.shiftKey ? "outdent" : "indent");
                }
            },
            // ---- moves ----
            // a row's level known (its children fetched when it may have some), for a move that makes the row its last child
            levelKnown(key) { return this.loaded[key] || !this.hasChildren(key) ? Promise.resolve() : this.fetchLevel(key); },
            moveBy(entry, how) {
                if (!this.canMove || entry.muted) return;
                const lt = moqui.listTree;
                const siblings = this.children[lt.placed(this.known, entry.key)] || [];
                const under = how === "indent" ? siblings[siblings.indexOf(entry.key) - 1] : null;
                (under ? this.levelKnown(under) : Promise.resolve()).then(() => this.postMove(entry.key, lt.move(this.known, this.children, entry.key, how), true));
            },
            // byKey: moved with the keyboard, so the row keeps the focus
            postMove(key, target, byKey) {
                if (!target) return;
                const lt = moqui.listTree;
                const now = lt.place(this.known, this.children, key);
                if (now.parent === target.parent && now.previous === target.previous) return;
                const tree = this.tree;
                const move = () => {
                    const params = Object.assign({}, tree.parameters || {}, moqui.listViews.keyParams(this.known[key].row, tree.keyFields),
                        { [tree.parentField]: target.parent || "", previousSiblingId: target.previous || "" });
                    // the new parent open when the list loads again
                    if (target.parent) this.setOpen(target.parent, true);
                    return this.post(tree.transition, params).then((ok) => {
                        if (!ok) return;
                        movedRow = byKey ? { tree: this.prefKey, key, at: Date.now(), by: this, items: this.itemsKey } : null;
                        this.$emit("moved");
                    });
                };
                if (!tree.confirmMove) return move();
                const column = (tree.columns || [])[0];
                const label = (at) => !at ? lvLocalize("Top level") : this.known[at] && column
                    ? column.fields.map((field) => moqui.listViews.text(this.known[at].row, field)).filter(Boolean).join(" / ") || at : at;
                const message = lvLocalize("Move") + ' "' + label(key) + '" ' + lvLocalize("from") + ' "' + label(now.parent)
                    + '" ' + lvLocalize("to") + ' "' + label(target.parent) + '"?';
                // the in-app confirmation, in the dialog stack like the others; only Confirm moves the row
                return moqui.confirmAction(message).then((confirmed) => confirmed ? move() : undefined);
            },
            // a drag starts from a row's own area, not from a control of it (a field keeps its text selection)
            arm(event, entry) { this.armed = this.canMove && !entry.muted && !moqui.listViews.onControl(event.target, event.currentTarget) ? entry.key : ""; },
            onDragStart(event, entry) {
                if (this.armed !== entry.key) { event.preventDefault(); return; }
                this.dragKey = entry.key;
                if (event.dataTransfer) { event.dataTransfer.effectAllowed = "move"; try { event.dataTransfer.setData("text/plain", entry.key); } catch (err) { /* IE */ } }
            },
            // the zone of a row under the pointer: its upper quarter before it, its lower quarter after it, the middle into it
            zoneOf(event) {
                const rect = event.currentTarget.getBoundingClientRect();
                const y = event.clientY - rect.top;
                return y < rect.height * 0.25 ? "before" : y > rect.height * 0.75 ? "after" : "into";
            },
            onDragOver(event, entry) {
                if (!this.dragKey) return;
                const zone = this.zoneOf(event);
                if (!moqui.listTree.drop(this.known, this.children, this.dragKey, entry.key, zone, entry.open)) { this.dropAt = null; return; }
                event.preventDefault();
                if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
                if (!this.dropAt || this.dropAt.key !== entry.key || this.dropAt.zone !== zone) this.dropAt = { key: entry.key, zone };
                // a closed row held over for 600 ms opens
                if (zone === "into" && entry.parent && !entry.open) {
                    if (this.hover.key !== entry.key) this.hover = { key: entry.key, since: Date.now() };
                    else if (Date.now() - this.hover.since > 600) { this.hover = { key: "", since: 0 }; this.setOpen(entry.key, true); }
                }
            },
            onDrop(event, entry) {
                const key = this.dragKey;
                const zone = this.zoneOf(event);
                const open = entry.open;
                event.preventDefault();
                this.onDragEnd();
                if (!key) return;
                (zone === "into" ? this.levelKnown(entry.key) : Promise.resolve())
                    .then(() => this.postMove(key, moqui.listTree.drop(this.known, this.children, key, entry.key, zone, open)));
            },
            onDragEnd() { this.dragKey = ""; this.dropAt = null; this.armed = ""; this.hover = { key: "", since: 0 }; }
        }
    });

    // The indent, number past the deepest level and chevron of a tree row (m-list-tree), first in its first cell; t is the row's tree
    // props: level, parent (it has or may have children), open, loading, indent (px), deep, toggle. The guide lines of the open branches
    // above it are the indent's background, a line at the middle of each level's chevron.
    component("m-tree-lead", {
        name: "mTreeLead",
        props: { t: Object },
        template:
            '<span v-if="t" class="m-tree-lead row no-wrap items-center">' +
                '<span class="m-tree-indent" :style="{width: t.indent + \'px\'}"></span>' +
                '<span v-if="t.deep" class="m-tree-depth m-muted text-caption">{{t.level}}</span>' +
                '<q-btn v-if="t.parent" flat dense round size="sm" tabindex="-1" icon="sym_o_chevron_right" class="m-tree-chevron" :class="{\'m-tree-chevron--open\': t.open}"' +
                    ' :loading="t.loading" :aria-label="t.open ? t.closeLabel : t.openLabel" @click.stop="t.toggle()"></q-btn>' +
                '<span v-else class="m-tree-gutter"></span>' +
            '</span>'
    });

    /* ========== elapsed time ========== */

    // The time since a moment as h:mm (the hours past 24 as they are), 0:00 for a moment to come; empty for none. from is epoch millis
    // (a number or its text) or a date and time text. Pure, for the node tests.
    moqui.elapsedText = (from, now) => {
        if (from === null || from === undefined || from === "") return "";
        const text = String(from).trim();
        const start = from instanceof Date ? from.getTime() : /^-?\d+$/.test(text) ? Number(text) : Date.parse(text.replace(/^(\d{4}-\d\d-\d\d) /, "$1T"));
        if (!isFinite(start)) return "";
        const minutes = Math.max(0, Math.floor(((now === undefined ? Date.now() : now) - start) / 60000));
        return Math.floor(minutes / 60) + ":" + String(minutes % 60).padStart(2, "0");
    };

    // m-elapsed (design-projects §15): <m-elapsed :from="…"> the time since from as h:mm, ticking as each minute passes, for a running
    // timer; in an XML screen through render-mode.
    component("m-elapsed", {
        name: "mElapsed",
        props: { from: [Number, String, Date] },
        data() { return { now: Date.now() }; },
        template: '<span class="m-elapsed">{{text}}</span>',
        computed: { text() { return moqui.elapsedText(this.from, this.now); } },
        watch: { from() { this.now = Date.now(); this.schedule(); } },
        mounted() { this.schedule(); },
        beforeUnmount() { clearTimeout(this.timer); },
        methods: {
            // the next tick when the next minute since from passes
            schedule() {
                clearTimeout(this.timer);
                const start = Number(this.from);
                const since = isFinite(start) && start > 0 ? (Date.now() - start) % 60000 : 0;
                this.timer = setTimeout(() => { this.now = Date.now(); this.schedule(); }, Math.max(1000, 60000 - since));
            }
        }
    });

    /* ========== markdown ========== */

    // Markdown text as HTML (m-markdown, the markdown-view element): GitHub flavored markdown by Marked (libs/marked), cleaned by DOMPurify
    // (libs/dompurify), both loaded on first use. Each heading gets an id from its text (headingPrefix, md- by default, then the words, made
    // unique), and the outline is emitted; a link goes through the resolver (the resolveLink prop: (href, info) => a new href, an object
    // {href, external, className, title, missing}, or nothing for the default), else a relative link is resolved from basePath; a link that
    // leaves the application (another scheme or host) opens in a new tab with noopener noreferrer, an application path goes through the shell
    // (setUrl, or a new tab with Ctrl or Cmd), #id scrolls to the heading. wikiLinks expands [[path]] and [[path|text]] to wiki:path links first,
    // outside code, as index#WikiPageLinks reads them, so a resolver sees wiki:path. A table is wrapped in a scrolling q-table container and
    // code blocks and tables take their tint from the text color, so both read in dark mode. The helpers are pure
    // (test/client/pages/WebrootVue.qvt.markdown.page.js).
    const mdAttr = (value) => String(value === null || value === undefined ? "" : value).replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
    const mdDecode = (text) => String(text || "").replace(/<[^>]*>/g, "").replace(/&(#x[0-9a-f]+|#\d+|amp|lt|gt|quot|apos|nbsp|#39);/gi, (whole, code) => {
        const named = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " ", "#39": "'" };
        const key = code.toLowerCase();
        if (named[key] !== undefined) return named[key];
        const number = key.charAt(1) === "x" ? parseInt(key.slice(2), 16) : parseInt(key.slice(1), 10);
        return isNaN(number) ? whole : String.fromCodePoint(number);
    });
    const MD_WIKI_LINK = /\[\[([^\]|\n]+)(?:\|([^\]\n]+))?\]\]/g;
    moqui.markdown = {
        // [[path]] and [[path|text]] as markdown links to wiki:path, outside fenced code and code spans
        expandWikiLinks(text) {
            const out = [];
            let fence = null;
            String(text || "").split("\n").forEach((line) => {
                const open = line.match(/^ {0,3}(`{3,}|~{3,})/);
                if (fence) {
                    if (open && open[1].charAt(0) === fence.charAt(0) && open[1].length >= fence.length) fence = null;
                    out.push(line);
                    return;
                }
                if (open) { fence = open[1]; out.push(line); return; }
                out.push(line.split(/(`[^`\n]*`)/).map((piece, index) => (index % 2 ? piece : piece.replace(MD_WIKI_LINK, (all, path, label) =>
                    "[" + String(label || path).replace(/[[\]]/g, "").trim() + "](wiki:" + String(path).trim().split("/").map((part) => encodeURIComponent(part.trim())).join("/") + ")"))).join(""));
            });
            return out.join("\n");
        },
        // the words of a heading as an id: letters and digits, the rest one dash, at most 60 characters
        slug(text) {
            return mdDecode(text).toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "-").replace(/^-+|-+$/g, "").substring(0, 60) || "section";
        },
        // what a link is: anchor (#id), mail (mailto:, tel:), wiki (wiki:), external (another scheme or host), path (/...), relative, or none
        linkKind(href) {
            const text = String(href || "").trim();
            if (!text) return "none";
            if (text.charAt(0) === "#") return "anchor";
            if (/^(mailto|tel):/i.test(text)) return "mail";
            if (/^wiki:/i.test(text)) return "wiki";
            if (/^\/\//.test(text) || /^[a-z][a-z0-9+.-]*:/i.test(text)) return moqui.isExternalLink(text) ? "external" : "path";
            if (text.charAt(0) === "/") return "path";
            return "relative";
        },
        // a relative link from a base path, a directory ("a/b" from "/x/y" is "/x/y/a/b"; ".." its parent), its query and anchor kept
        resolvePath(href, basePath) {
            const text = String(href || "").trim();
            const cut = text.search(/[?#]/);
            const path = cut < 0 ? text : text.slice(0, cut);
            const parts = String(basePath || "").split("/").filter((part) => part);
            path.split("/").forEach((part) => {
                if (part === "" || part === ".") return;
                if (part === "..") parts.pop();
                else parts.push(part);
            });
            return "/" + parts.join("/") + (cut < 0 ? "" : text.slice(cut));
        },
        // a link of the text as the page shows it: {href, kind, external, className, title}; the resolver first, then the base path
        resolve(href, options, info) {
            const md = moqui.markdown;
            const opts = options || {};
            let out = { href: String(href || ""), kind: md.linkKind(href), className: "", title: "" };
            if (typeof opts.resolveLink === "function") {
                let given = null;
                try { given = opts.resolveLink(out.href, Object.assign({ kind: out.kind }, info)); } catch (err) { console.warn("m-markdown: the link resolver failed for " + out.href, err); }
                if (typeof given === "string") out = { href: given, kind: md.linkKind(given), className: "", title: "" };
                else if (given && typeof given === "object" && given.href !== undefined) {
                    out = { href: String(given.href), kind: md.linkKind(given.href), className: given.className || (given.missing ? "text-negative" : ""), title: given.title || "" };
                    if (given.external !== undefined) out.kind = given.external ? "external" : (out.kind === "external" ? "path" : out.kind);
                }
            }
            if (out.kind === "relative" && opts.basePath) out = Object.assign(out, { href: md.resolvePath(out.href, opts.basePath), kind: "path" });
            out.external = out.kind === "external";
            return out;
        },
        // {html, outline, linkClasses}: the markdown with heading ids and resolved links, tables in their containers; not cleaned
        // yet (sanitize, which keeps linkClasses, what the resolver gave its links)
        render(marked, text, options) {
            const md = moqui.markdown;
            const opts = options || {};
            const prefix = opts.headingPrefix === undefined || opts.headingPrefix === null ? "md-" : String(opts.headingPrefix);
            const used = new Set();
            const outline = [];
            const linkClasses = [];
            const instance = new marked.Marked({ gfm: true });
            instance.use({
                renderer: {
                    heading(token) {
                        const inner = this.parser.parseInline(token.tokens);
                        const plain = mdDecode(this.parser.parseInline(token.tokens, this.parser.textRenderer)).trim();
                        let id = prefix + md.slug(plain);
                        while (used.has(id)) id += "-1";
                        used.add(id);
                        outline.push({ id, level: token.depth, text: plain });
                        return "<h" + token.depth + ' id="' + mdAttr(id) + '">' + inner + "</h" + token.depth + ">\n";
                    },
                    link(token) {
                        const inner = this.parser.parseInline(token.tokens);
                        const link = md.resolve(token.href, opts, { text: mdDecode(inner) });
                        let attrs = ' href="' + mdAttr(link.href) + '"';
                        if (token.title || link.title) attrs += ' title="' + mdAttr(link.title || token.title) + '"';
                        if (link.className) {
                            attrs += ' class="' + mdAttr(link.className) + '"';
                            linkClasses.push(...String(link.className).split(/\s+/));
                        }
                        if (link.kind === "external") attrs += ' target="_blank" rel="noopener noreferrer"';
                        else if (link.kind === "anchor") attrs += ' data-md-anchor="' + mdAttr(prefix + md.slug(decodeURIComponent(link.href.slice(1)))) + '"';
                        else if (link.kind === "path") attrs += " data-md-link";
                        return "<a" + attrs + ">" + inner + "</a>";
                    },
                    image(token) {
                        const link = md.resolve(token.href, opts, { image: true });
                        return '<img src="' + mdAttr(link.href) + '" alt="' + mdAttr(token.text) + '"' + (token.title ? ' title="' + mdAttr(token.title) + '"' : "") + ">";
                    },
                    // a mermaid fence: its text in a pre that m-markdown draws after the render (mermaid false: a code block)
                    code(token) {
                        if (opts.mermaid === false || !/^mermaid(\s|$)/i.test(String(token.lang || ""))) return false;
                        return '<pre class="m-md-mermaid">' + mdAttr(token.text) + "</pre>\n";
                    },
                    // escapeHtml (a text that never needs raw HTML, such as an agent's answer): raw HTML is shown as text
                    html(token) {
                        return opts.escapeHtml ? mdAttr(token.text !== undefined ? token.text : token.raw) : false;
                    }
                }
            });
            let html;
            try {
                const tokens = instance.lexer(opts.wikiLinks ? md.expandWikiLinks(text) : String(text || ""));
                // a first heading that is the title the page shows already
                const lead = tokens.findIndex((token) => token.type !== "space");
                if (opts.stripTitle && lead >= 0 && tokens[lead].type === "heading" && tokens[lead].depth === 1 &&
                    mdDecode(tokens[lead].text).replace(/[*_`~]/g, "").trim() === String(opts.stripTitle).trim()) tokens.splice(lead, 1);
                html = instance.parser(tokens).replace(/<table>/g, '<div class="m-md-table q-table__container q-table--flat q-table--bordered q-table--dense"><table class="q-table">')
                    .replace(/<\/table>/g, "</table></div>");
            } catch (err) { console.warn("m-markdown: the text did not render", err); html = "<pre>" + mdAttr(text) + "</pre>"; }
            return { html, outline, linkClasses };
        },
        // the classes the renderer writes; a code block's language and highlighting names stay too
        ownClasses: ["m-md-mermaid", "m-md-table", "q-table__container", "q-table--flat", "q-table--bordered", "q-table--dense", "q-table"],
        // the HTML cleaned: no script, style, form or frame, no event attribute; a link's target and rel and its data-md-
        // attributes stay. The text's own HTML has no say in how the page looks or is wired: of its classes only those above
        // (and options.linkClasses) stay, and an id, as of <a id="part">, gets the headings' prefix (options.headingPrefix), so
        // a #part link finds it and it is never an id of the page. A name, as of <a name="part">, becomes such an id: a name too
        // would stand for a variable or an element of the page (OWASP ASVS 3.2.3).
        sanitize(purify, html, options) {
            const opts = options || {};
            const prefix = opts.headingPrefix || "md-";
            const own = new Set(moqui.markdown.ownClasses.concat("text-negative", opts.linkClasses || []));
            const fragment = purify.sanitize(html, { ADD_ATTR: ["target", "data-md-link", "data-md-anchor"], ALLOW_DATA_ATTR: false,
                FORBID_TAGS: ["style", "form", "input", "button", "textarea", "select", "dialog"], FORBID_ATTR: ["style"], RETURN_DOM_FRAGMENT: true });
            Array.from(fragment.querySelectorAll("[class], [id], [name]")).forEach((el) => {
                const classes = (el.getAttribute("class") || "").split(/\s+/).filter((name) => own.has(name) || /^(lang|language|hljs)(-|$)/.test(name));
                if (classes.length) el.setAttribute("class", classes.join(" "));
                else el.removeAttribute("class");
                const id = el.getAttribute("id") || el.getAttribute("name");
                el.removeAttribute("name");
                if (id && !id.startsWith(prefix)) el.setAttribute("id", prefix + moqui.markdown.slug(id));
            });
            const box = root.document.createElement("div");
            box.appendChild(fragment);
            return box.innerHTML;
        }
    };

    let markdownLoad = null;
    const loadMarkdown = () => markdownLoad || (markdownLoad = Promise.all([
        moqui.loadScript("/libs/marked/marked.umd.min.js", null, () => !!root.marked),
        moqui.loadScript("/libs/dompurify/purify.min.js", null, () => !!root.DOMPurify)
    ]).catch((err) => { markdownLoad = null; throw err; }));
    component("m-markdown", {
        name: "mMarkdown",
        // mermaid: draw mermaid fences as diagrams (false: code blocks); copyable: an icon button that copies the markdown
        props: { id: String, text: String, basePath: String, resolveLink: Function, headingPrefix: { type: String, default: "md-" }, stripTitle: String, wikiLinks: Boolean,
            mermaid: { type: Boolean, default: true }, copyable: Boolean },
        // outline: the headings [{id, level, text}] once rendered; rendered: the root element; link: {href, event, anchor, preventDefault()}
        // before an application link is followed through the shell (preventDefault: the host follows it)
        emits: ["outline", "rendered", "link"],
        data() { return { html: "", failed: false, loaded: false, zoom: { open: false, source: null, at: null, title: "" } }; },
        template:
            '<div class="m-markdown" :class="{\'m-markdown-copyable\': copyable}" :id="id" @click="onClick">' +
                '<q-btn v-if="copyable" class="m-markdown-copy" flat round dense size="sm" icon="sym_o_content_copy" :aria-label="copyLabel" @click.stop="copy">' +
                    '<q-tooltip>{{copyLabel}}</q-tooltip></q-btn>' +
                '<div v-if="failed" class="m-markdown-plain">{{text}}</div>' +
                '<div v-else class="m-markdown-body" v-html="html"></div>' +
                '<m-diagram-zoom v-model="zoom.open" :source="zoom.source" :at="zoom.at" :title="zoom.title"></m-diagram-zoom>' +
            '</div>',
        computed: {
            renderKey() { return [this.text || "", this.basePath || "", this.headingPrefix, this.stripTitle || "", this.wikiLinks ? "w" : "", this.resolveLink ? "r" : "", this.mermaid ? "m" : ""].join("\u0000"); },
            diagramTheme() { return this.$q && this.$q.dark && this.$q.dark.isActive ? "dark" : "default"; },
            copyLabel() { return moqui.l10n ? moqui.l10n.localize("Copy Markdown") : "Copy Markdown"; }
        },
        watch: {
            renderKey() { this.render(); },
            diagramTheme() { this.zoom.open = false; this.drawDiagrams(this.text); }
        },
        // the page's #hash names a heading: scrolled to after the first render at an address and on each hash change
        mounted() {
            this.scrolledFor = null;
            this.onHashChange = () => this.scrollToHash();
            root.addEventListener("hashchange", this.onHashChange);
            this.render();
        },
        beforeUnmount() { root.removeEventListener("hashchange", this.onHashChange); },
        methods: {
            render() {
                const text = this.text;
                loadMarkdown().then(() => {
                    if (text !== this.text) return;
                    const md = moqui.markdown;
                    const out = md.render(root.marked, text, { basePath: this.basePath, resolveLink: this.resolveLink, headingPrefix: this.headingPrefix, stripTitle: this.stripTitle, wikiLinks: this.wikiLinks, mermaid: this.mermaid });
                    this.failed = false;
                    this.html = md.sanitize(root.DOMPurify, out.html, { headingPrefix: this.headingPrefix, linkClasses: out.linkClasses });
                    this.$emit("outline", out.outline);
                    this.$nextTick(() => {
                        this.drawDiagrams(text);
                        this.$emit("rendered", this.$el);
                        // the first render at this address (a new text at a new address too: a link to another page's heading)
                        const here = root.location ? root.location.href : "";
                        if (here !== this.scrolledFor) { this.scrolledFor = here; this.scrollToHash(); }
                    });
                }, (err) => { console.warn("m-markdown: Marked or DOMPurify did not load", err); this.failed = true; });
            },
            // each mermaid fence drawn on its own, so one that does not parse stays as its text (with a warning) and the rest are drawn
            drawDiagrams(text) {
                const nodes = this.$el && this.$el.querySelectorAll ? Array.from(this.$el.querySelectorAll("pre.m-md-mermaid")) : [];
                if (!nodes.length) return Promise.resolve();
                const config = { theme: this.diagramTheme };
                return nodes.reduce((done, node) => done.then(() => {
                    if (text !== this.text || config.theme !== this.diagramTheme || !node.isConnected) return null;
                    const source = mermaidSources.get(node) || node.textContent;
                    return moqui.mermaid.run([node], config, true).then(() => { node.classList.add("m-md-mermaid-drawn"); moqui.mermaid.zoomButton(node); }, (err) => {
                        console.warn("m-markdown: a mermaid diagram did not draw", err);
                        node.removeAttribute("data-processed");
                        node.textContent = source;
                        node.classList.add("m-md-mermaid-failed");
                    });
                }), Promise.resolve());
            },
            copy() {
                const clipboard = root.navigator && root.navigator.clipboard;
                if (!clipboard) return;
                clipboard.writeText(this.text || "").then(() => {
                    if (this.$q && this.$q.notify) this.$q.notify({ message: moqui.l10n ? moqui.l10n.localize("Copied") : "Copied", type: "positive", timeout: 1200 });
                }, (err) => console.warn("m-markdown: the markdown was not copied", err));
            },
            scrollTo(id) {
                const el = this.$el && this.$el.querySelector ? this.$el.querySelector('[id="' + String(id).replace(/["\\]/g, "") + '"]') : null;
                if (el && el.scrollIntoView) el.scrollIntoView({ behavior: "smooth", block: "start" });
                return !!el;
            },
            // the heading the page's #hash names, by its id as rendered or by its words (#business-case, from a link on another
            // page, is md-business-case); nothing when no heading of this text has it
            scrollToHash() {
                const hash = root.location && root.location.hash ? root.location.hash.slice(1) : "";
                if (!hash) return false;
                let words = hash;
                try { words = decodeURIComponent(hash); } catch (e) { /* the hash as it is */ }
                return this.scrollTo(words) || this.scrollTo(this.headingPrefix + moqui.markdown.slug(words));
            },
            // a drawn diagram opens in m-diagram-zoom: its corner button fit, a click on it at 100% where clicked; the
            // title is the heading above it
            zoomDiagram(drawn, event) {
                const svg = drawn.querySelector("svg");
                if (!svg) return;
                let title = "";
                for (let el = drawn.previousElementSibling; el && !title; el = el.previousElementSibling) if (/^H[1-6]$/.test(el.tagName)) title = el.textContent.trim();
                const onButton = !!event.target.closest(".m-md-mermaid-zoom");
                this.zoom = { open: true, source: svg, at: onButton ? null : moqui.mermaid.pointIn(svg, event), title };
            },
            onClick(event) {
                const anchor = event.target && event.target.closest ? event.target.closest("a[href]") : null;
                const drawn = !anchor && event.target && event.target.closest ? event.target.closest("pre.m-md-mermaid-drawn") : null;
                if (drawn && this.$el.contains(drawn)) { this.zoomDiagram(drawn, event); return; }
                if (!anchor || !this.$el.contains(anchor)) return;
                if (anchor.hasAttribute("data-md-anchor")) { event.preventDefault(); this.scrollTo(anchor.getAttribute("data-md-anchor")); return; }
                if (!anchor.hasAttribute("data-md-link") || event.ctrlKey || event.metaKey || event.shiftKey || event.button) return;
                event.preventDefault();
                const href = anchor.getAttribute("href");
                // a host that opens the link itself (a wiki page in place) calls preventDefault on what link gives it
                const link = { href, event, anchor, prevented: false, preventDefault() { this.prevented = true; } };
                this.$emit("link", link);
                if (link.prevented) return;
                if (this.$root && this.$root.setUrl) this.$root.setUrl(href);
                else root.location.href = href;
            }
        }
    });

    /* ========== code ========== */

    // Source code with line numbers (m-code, the code-view element): highlight.js (libs/highlightjs: its core and the languages of
    // refresh.mjs's HLJS_LANGS) loaded on first use. The language is the one given, else the file name's extension, else plain text:
    // never guessed, so a large file costs no detection. The code shows at once as plain lines and is highlighted when the library
    // has loaded; a file over 512 KB stays plain. Lines in highlightLines ("3,5-7") are marked and the first is scrolled to. The line
    // numbers are drawn by CSS (data-line), so a copy takes only the code. The helpers are pure (node tests in WebrootVue.qvt.code.test.js).
    // the pure helpers (moqui.code: languageOf, parseLines, splitLines, plainLines, trimEnd) are in MoquiLib.js, which plain html pages
    // load too (moqui-highlight.js)
    let highlightLoad = null;
    const loadHighlight = () => highlightLoad || (highlightLoad = moqui.loadScript("/libs/highlightjs/highlight.min.js", null, () => !!root.hljs)
        .catch((err) => { highlightLoad = null; throw err; }));
    component("m-code", {
        name: "mCode",
        props: { id: String, text: String, language: String, fileName: String, lineNumbers: { type: Boolean, default: true }, highlightLines: String },
        data() { return { highlighted: null }; },
        template:
            '<div class="m-code" :id="id" :class="{\'m-code-numbered\': lineNumbers}">' +
                '<table class="m-code-table"><tbody>' +
                    '<tr v-for="(line, index) in lines" :key="index" :class="{\'m-code-marked\': marked.has(index + 1)}" :data-line-row="index + 1">' +
                        '<td v-if="lineNumbers" class="m-code-number" :data-line="index + 1"></td>' +
                        '<td class="m-code-line"><code class="hljs" v-html="line || \' \'"></code></td>' +
                    '</tr>' +
                '</tbody></table>' +
            '</div>',
        computed: {
            code() { return moqui.code.trimEnd(this.text); },
            lang() { return this.language || moqui.code.languageOf(this.fileName); },
            lines() { return this.highlighted || moqui.code.plainLines(this.code); },
            marked() { return moqui.code.parseLines(this.highlightLines); }
        },
        watch: { code() { this.render(); }, lang() { this.render(); }, highlightLines() { this.$nextTick(() => this.scrollToMark()); } },
        mounted() { this.render(); this.$nextTick(() => this.scrollToMark()); },
        methods: {
            render() {
                this.highlighted = null;
                const code = this.code, lang = this.lang;
                if (lang === "plaintext" || !code || code.length > 512 * 1024) return;
                loadHighlight().then(() => {
                    if (code !== this.code || lang !== this.lang || !root.hljs.getLanguage(lang)) return;
                    try { this.highlighted = moqui.code.splitLines(root.hljs.highlight(code, { language: lang, ignoreIllegals: true }).value); }
                    catch (err) { console.warn("m-code: " + lang + " did not highlight", err); }
                }, (err) => console.warn("m-code: highlight.js did not load", err));
            },
            scrollToMark() {
                const first = Array.from(this.marked).sort((a, b) => a - b)[0];
                const row = first && this.$el && this.$el.querySelector ? this.$el.querySelector('[data-line-row="' + first + '"]') : null;
                if (row && row.scrollIntoView) row.scrollIntoView({ block: "center" });
            }
        }
    });

    // m-map (plans/archive/Maps.md §3.2), the map-view element: js/WebrootMap.js, the vendored OpenLayers bundle (an ES module with
    // shared chunks, imported and set as the global MoquiOl; its raster and projection part is imported by m-map-view only
    // for a map that needs it) and its style sheet, loaded once when the first map mounts, then m-map-view of that file drawn
    // by its definition (as m-diagram-zoom draws m-pan-zoom). The bundle failing is passed on as library-error, so m-map-view lists the places in its place; until the file
    // has loaded, and when it cannot, the places are listed here, so a record's actions stay usable. config is the map's
    // configuration (an object or its JSON; the shape is in js/WebrootMap.js), config-url a transition answering the effective
    // one (or, in the apps' shell, an offline package's manifest: package mode, js/WebrootMap.js). Emits pick ({lon, lat}),
    // select, view-change and edit-change; a live-change listener (the live layer's shares, plans/archive/Location-Sharing.md §3.3)
    // is passed on to m-map-view with the other attributes it does not declare, and m-map-view emits it.
    // editCommand(name, value) is m-map-view's (the editing of an overlay, js/WebrootMap.js), answering null until the map
    // has loaded, and showPlace(place) marks a place found.
    let mapLoad = null;
    // The bundle is imported by js/WebrootMap.js's map.loadOpenLayers (its entries by the hashed names ol-map.json gives); a
    // library that did not load is not kept, so the next map tries again.
    const loadMap = () => mapLoad || (mapLoad = (moqui.loadStylesheet("/libs/openlayers/ol.css"),
        moqui.loadScript("/js/WebrootMap.js", null, () => !!(moqui.map && moqui.map.components)))
        .then(() => moqui.map.loadOpenLayers().then(() => "", (err) => String(err && err.message || err || "OpenLayers did not load")))
        .then((libraryError) => { if (libraryError) mapLoad = null; return libraryError; }, (err) => { mapLoad = null; throw err; }));
    component("m-map", {
        name: "mMap",
        props: { id: String, config: [Object, String], configUrl: String, height: String, pick: Boolean },
        emits: ["pick", "select", "view-change", "edit-change"],
        data() { return { view: null, libraryError: "", failed: "" }; },
        methods: {
            editCommand(name, value) { return this.$refs.view && this.$refs.view.editCommand ? this.$refs.view.editCommand(name, value) : null; },
            // a place a page found (the offline Maps screen's search, plans/archive/Maps-Offline.md §2.5) marked and shown
            showPlace(place) { if (this.$refs.view && this.$refs.view.showPlace) this.$refs.view.showPlace(place); }
        },
        computed: {
            // the places given, for the list shown while the map loads or when it cannot
            places() {
                let config = this.config;
                if (typeof config === "string") { try { config = JSON.parse(config); } catch (err) { config = null; } }
                const points = config && Array.isArray(config.points) ? config.points : [];
                // a number, or NaN for nothing (Number(null) would be 0, a real coordinate)
                const num = (value) => (value === null || value === undefined || String(value).trim() === "" ? NaN : Number(value));
                const first = (point, a, b) => (point[a] !== undefined && point[a] !== null ? point[a] : point[b]);
                return points.filter((point) => point && typeof point === "object").map((point, index) => ({ key: index, label: String(point.label || ""),
                    lat: num(first(point, "lat", "latitude")), lon: num(first(point, "lon", "longitude")),
                    details: [first(point, "precision", "precisionEnumId"), first(point, "source", "sourceText")].filter((part) => part).join(" \u00b7 ") }))
                    .filter((point) => point.lat >= -90 && point.lat <= 90 && point.lon >= -180 && point.lon <= 180);
            },
            frameHeight() { return this.height || "360px"; }
        },
        template:
            '<component :is="view" v-if="view" ref="view" :id="id" :config="config" :config-url="configUrl" :height="height" :pick="pick" :library-error="libraryError"' +
                ' @pick="$emit(\'pick\', $event)" @select="$emit(\'select\', $event)" @view-change="$emit(\'view-change\', $event)" @edit-change="$emit(\'edit-change\', $event)">' +
                '<template v-if="$slots.notice" v-slot:notice><slot name="notice"></slot></template>' +
            '</component>' +
            '<div v-else class="m-map m-map-waiting" :id="id">' +
                '<div v-if="failed" class="m-map-fallback" role="status">{{failed}}</div>' +
                '<div v-else class="m-map-frame flex flex-center" :style="{height: frameHeight}"><q-spinner size="2em"></q-spinner></div>' +
                '<ul v-if="places.length" class="m-map-places"><li v-for="place in places" :key="place.key" class="m-map-place">' +
                    '<span class="m-map-place-label">{{place.label}}</span> <span class="m-map-place-coordinates">{{place.lat.toFixed(5)}}, {{place.lon.toFixed(5)}}</span>' +
                    '<span v-if="place.details" class="m-map-place-details">{{place.details}}</span>' +
                '</li></ul>' +
            '</div>',
        mounted() {
            loadMap().then((libraryError) => {
                this.libraryError = libraryError;
                this.view = markRaw(moqui.map.components["m-map-view"]);
            }, (err) => {
                console.error("m-map: js/WebrootMap.js did not load", err);
                this.failed = (moqui.l10n ? moqui.l10n.localize("The map could not be drawn here") : "The map could not be drawn here") + ": " + (err && err.message || err);
            });
        }
    });

    /* ========== dashboards ========== */

    // The delta of a number-card: its sign (a leading + or -, else the number's; 0 or no number is none) and, against
    // deltaGood (up, the default: a rise is good; down: a fall is), its tone and arrow. ScreenHtml.js reads it the same way.
    moqui.numberCardDelta = (delta, deltaGood) => {
        const text = String(delta === null || delta === undefined ? "" : delta).trim();
        if (!text || text === "null") return null;
        const number = parseFloat(text.replace(/[^0-9.\-+]/g, ""));
        const sign = /^[-\u2212]/.test(text) ? -1 : /^\+/.test(text) ? 1 : (isNaN(number) ? 0 : Math.sign(number));
        const good = deltaGood === "down" ? sign < 0 : sign > 0;
        return { sign, tone: sign === 0 ? "neutral" : good ? "good" : "bad",
            icon: sign > 0 ? "sym_o_trending_up" : sign < 0 ? "sym_o_trending_down" : "sym_o_trending_flat" };
    };

    // Whether a page that reads itself again on a timer may do so now: it is in view, no dialog or menu is open over it, and
    // the user is not typing in a field. Pure over the document, for the node tests.
    moqui.pageRefreshDue = (doc) => {
        if (!doc || doc.visibilityState === "hidden") return false;
        if (doc.querySelector && doc.querySelector(".q-dialog, .q-menu")) return false;
        const active = doc.activeElement;
        return !(active && /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName || ""));
    };

    // m-page-refresh: a screen that shows live readings (the System home) puts one in its page to be read again every
    // `seconds` (ten at least), through the shell's reloadSubscreens, while moqui.pageRefreshDue allows it. It draws nothing,
    // and its timer ends with the page it is in.
    component("m-page-refresh", {
        name: "mPageRefresh",
        props: { seconds: [Number, String] },
        template: '<span class="m-page-refresh" hidden></span>',
        mounted() {
            const seconds = Number(this.seconds);
            if (!(seconds > 0)) return;
            this.timer = setInterval(() => {
                if (moqui.pageRefreshDue(document) && this.$root && this.$root.reloadSubscreens) this.$root.reloadSubscreens();
            }, Math.max(10, seconds) * 1000);
        },
        beforeUnmount() { if (this.timer) clearInterval(this.timer); }
    });

    // The number-card element (style-guide §8.2): a q-card flat bordered with the title as text-overline, the value (text-h5 for
    // size md, h6 for sm, h4 for lg), the delta in the tone of numberCardDelta, a sparkline of its recent values (numbers with
    // commas, drawn with moqui.sparklinePath) and the icon; with href the whole card is a link,
    // m-link for a screen (the shell's setUrl) and a plain anchor when external.
    component("m-number-card", {
        name: "mNumberCard",
        props: { title: String, value: [String, Number], delta: [String, Number], deltaGood: { type: String, default: "up" },
            icon: String, href: String, external: Boolean, size: { type: String, default: "md" }, sparkline: [String, Array] },
        computed: {
            deltaInfo() { return moqui.numberCardDelta(this.delta, this.deltaGood); },
            // the sparkline's numbers (a list, or its text with commas; an empty place is a gap) as a path, none under two numbers
            sparkPath() {
                const values = Array.isArray(this.sparkline) ? this.sparkline : String(this.sparkline || "").split(",").map((text) => text.trim());
                const numbers = values.map((value) => (value === "" || value === null || value === "null" ? null : Number(value)));
                return numbers.filter((value) => value !== null && Number.isFinite(value)).length > 1 ? moqui.sparklinePath(numbers) : "";
            },
            deltaClass() {
                const tone = this.deltaInfo ? this.deltaInfo.tone : "neutral";
                return tone === "good" ? "text-positive" : tone === "bad" ? "text-negative" : "m-muted";
            },
            valueClass() { return this.size === "sm" ? "text-h6" : this.size === "lg" ? "text-h4" : "text-h5"; },
            shownValue() { return this.value === null || this.value === undefined || this.value === "" || this.value === "null" ? "\u2013" : String(this.value); },
            wrapper() { return this.href ? (this.external ? "a" : "m-link") : "div"; }
        },
        template:
            '<component :is="wrapper" :href="href || undefined" class="m-number-card-wrap" :class="{\'m-number-card-link\': !!href}">' +
                '<q-card flat bordered class="m-number-card" :class="\'m-number-card-\' + size">' +
                    '<q-card-section class="row no-wrap items-start q-pa-md">' +
                        '<div class="col m-number-card-body">' +
                            '<div class="text-overline m-number-card-title ellipsis" :title="title">{{title}}</div>' +
                            '<div class="m-number-card-value" :class="valueClass">{{shownValue}}</div>' +
                            '<div v-if="deltaInfo" class="text-caption row no-wrap items-center m-number-card-delta" :class="deltaClass">' +
                                '<q-icon :name="deltaInfo.icon" size="xs" class="q-mr-xs"></q-icon><span>{{delta}}</span>' +
                            '</div>' +
                            '<svg v-if="sparkPath" class="m-number-card-spark" viewBox="0 0 100 24" preserveAspectRatio="none" aria-hidden="true">' +
                                '<path :d="sparkPath" fill="none" stroke="currentColor" stroke-width="1.5" vector-effect="non-scaling-stroke"></path></svg>' +
                        '</div>' +
                        '<m-menu-icon v-if="icon" :name="icon" size="sm" class="m-number-card-icon"></m-menu-icon>' +
                    '</q-card-section>' +
                '</q-card>' +
            '</component>'
    });

    // The nav-card element (plans/archive/Tools-Fancy.md B6): a q-card flat bordered with the icon in a tonal avatar, the title
    // (text-subtitle1, medium) and one line of text (text-caption, muted); size lg has the larger avatar. With href the title is
    // the card's link, m-link for a screen (the shell's setUrl) and a plain anchor when external, and it covers the whole card
    // (m-nav-card-link in the style sheet), so the card is one link; the default slot holds the element's child links, text
    // links along the bottom that stay above the card's own.
    component("m-nav-card", {
        name: "mNavCard",
        props: { title: String, text: String, icon: String, href: String, external: Boolean, size: { type: String, default: "md" } },
        computed: {
            wrapper() { return this.href ? (this.external ? "a" : "m-link") : "div"; },
            large() { return this.size === "lg"; },
            avatarSize() { return this.large ? "48px" : "36px"; },
            iconSize() { return this.large ? "md" : "sm"; }
        },
        template:
            '<q-card flat bordered class="m-nav-card column no-wrap" :class="[\'m-nav-card-\' + size, {\'m-nav-card-link\': !!href}]">' +
                '<q-card-section class="col row no-wrap q-pa-md" :class="large ? \'items-start\' : \'items-center\'">' +
                    '<q-avatar v-if="icon" rounded :size="avatarSize" class="m-nav-card-avatar q-mr-md">' +
                        '<m-menu-icon :name="icon" :size="iconSize"></m-menu-icon>' +
                    '</q-avatar>' +
                    '<div class="col m-nav-card-body">' +
                        '<component :is="wrapper" :href="href || undefined" class="m-nav-card-title text-subtitle1 text-weight-medium">{{title}}</component>' +
                        '<div v-if="text" class="text-caption m-muted m-nav-card-text">{{text}}</div>' +
                    '</div>' +
                '</q-card-section>' +
                '<div v-if="$slots.default" class="m-nav-card-links row items-center q-px-md q-pb-sm"><slot></slot></div>' +
            '</q-card>'
    });

    // The screen context of the suite shell (the context element of a screen): while mounted it registers recordEntity, recordId,
    // title and selectionForm with the root, again when one changes, and takes them back when unmounted. The root's screenContext
    // is the latest registration of the screens shown (a dialog's over the page's). state is what the screen or a component of
    // it shows now, up to 20 short values by name (shapes selected, a sheet's range, unsaved cells), for an agent: Assist reads
    // it from moqui.screenStates when a message is sent. One with only a state adds it to the screen's and registers no context.
    moqui.screenStates = [];
    let screenContextCount = 0;
    component("m-screen-context", {
        name: "mScreenContext",
        props: { recordEntity: String, recordId: [String, Number], title: String, selectionForm: String, state: Object },
        template: '<span style="display:none;"></span>',
        data() { screenContextCount += 1; return { contextKey: "screenContext" + screenContextCount }; },
        computed: {
            value() {
                const text = (value) => (value === null || value === undefined || value === "null" ? "" : String(value));
                return { recordEntity: text(this.recordEntity), recordId: text(this.recordId), title: text(this.title), selectionForm: text(this.selectionForm) };
            },
            // the props are undefined, not empty, where the element has none of them
            stateOnly() { return !!this.state && [this.recordEntity, this.recordId, this.title, this.selectionForm].every((prop) => prop === undefined); }
        },
        watch: {
            value(newValue) { if (this.$root.setScreenContext && !this.stateOnly) this.$root.setScreenContext(this.contextKey, newValue, moqui.loadFor(this)); },
            state(now, before) {
                if (moqui.assist && moqui.assist.pageStateChanged && JSON.stringify(now) !== JSON.stringify(before)) moqui.assist.pageStateChanged();
            }
        },
        mounted() {
            moqui.screenStates.push(this);
            if (this.$root.setScreenContext && !this.stateOnly) this.$root.setScreenContext(this.contextKey, this.value, moqui.loadFor(this));
        },
        unmounted() {
            moqui.screenStates = moqui.screenStates.filter((vm) => vm !== this);
            if (this.$root.removeScreenContext) this.$root.removeScreenContext(this.contextKey);
        }
    });

    /* ========== records: the record panels, avatars and record cards ========== */

    // Where m-chatter or m-record-files loads its panel (the chatter and record-files elements, IronStone R5), tested under Node:
    // the subscreen the theme names (shellData.shell chatterScreen or recordFilesScreen) as the current app root mounts it
    // (shellData.apps[].recordScreens[kind]: its link, null when that app has no such subscreen the user may open), as a
    // /apps/... path with .qvue or .qjs when the screen renders that way, and the record and the hints as the query. Without a
    // URL, reason says why (to log once), and wait that the shell data is not there yet.
    moqui.recordPanelUrl = (shellData, appName, kind, record, basePath, linkBasePath) => {
        if (!shellData) return { url: null, wait: true };
        const themeName = (shellData.shell || {})[kind + "Screen"];
        if (!themeName) return { url: null, reason: "the theme names no " + kind + " screen" };
        if (!appName) return { url: null, reason: "there is no current app root" };
        const app = (shellData.apps || []).find((item) => item.name === appName);
        const screen = app && app.recordScreens ? app.recordScreens[kind] : null;
        if (!screen || !screen.url) return { url: null, reason: "app " + appName + " has no " + themeName + " screen the user may open" };
        const info = record || {};
        if (!info.recordEntity || !info.recordId) return { url: null };
        let path = String(screen.url);
        if (linkBasePath && (path === linkBasePath || path.indexOf(linkBasePath + "/") === 0)) path = (basePath || "") + path.slice(linkBasePath.length);
        const modes = screen.renderModes || [];
        if (modes.indexOf(moqui.urlExtensions.vue) >= 0) path += "." + moqui.urlExtensions.vue;
        else if (modes.indexOf(moqui.urlExtensions.js) >= 0) path += "." + moqui.urlExtensions.js;
        const query = { recordEntity: info.recordEntity, recordId: info.recordId, appRoot: appName };
        if (info.defaultTab) query.defaultTab = info.defaultTab;
        if (info.hide) query.hide = info.hide;
        return { url: path + "?" + moqui.objToSearch(query) };
    };

    // The chatter and record-files elements: the panel loaded into an m-dynamic-container (id, for submit-reload-id), as its own
    // request, so the app's authorization applies to it. Nothing (logged once) when the theme names no screen, the page is in no
    // app, or the app does not mount the screen. The panel gets the record and hints from its query, and a .qvue panel, which
    // does not see the query of its own request, from inject: ['mRecordPanel'] ({kind, recordEntity, recordId, appRoot,
    // defaultTab, hide, containerId}), with mRecordPanelFloat for the window it can open in.
    const recordPanelLogged = {};
    let recordPanelCount = 0;
    const recordPanel = (kind, name) => ({
        name,
        props: { id: String, recordEntity: [String, Number], recordId: [String, Number], defaultTab: String, hide: String },
        data() { recordPanelCount += 1; return { containerId: this.id || "m-" + kind + "-" + recordPanelCount }; },
        // Open in a window (Terminal-Fancy2 §4.8): the panel's screen in a window of its own, with the record's provide; the
        // panel in the page stays. The panel draws the button in its title bar (mRecordPanelFloat, what opens the window; null
        // where nothing floats)
        provide() {
            const given = (get) => (root.Vue ? root.Vue.computed(get) : null);
            return { mRecordPanel: given(() => this.panel), mRecordPanelFloat: given(() => (this.canFloat ? this.float : null)) };
        },
        template: '<div v-if="loadUrl" :class="\'m-record-panel m-record-panel-\' + kind">' +
            '<m-dynamic-container ref="container" :id="containerId" :url="loadUrl"></m-dynamic-container></div>',
        methods: {
            float() {
                const title = (this.$root.headerTitle ? this.$root.headerTitle + " · " : "") + (kind === "chatter" ? moqui.l10n.localize("Chatter") : moqui.l10n.localize("Files"));
                const panel = Object.assign({}, this.panel);
                delete panel.containerId;
                moqui.floats.openScreen(this.loadUrl, title, { icon: kind === "chatter" ? "sym_o_forum" : "sym_o_folder", recordPanel: panel });
            }
        },
        computed: {
            kind() { return kind; },
            record() {
                const text = (value) => (value === null || value === undefined || value === "null" ? "" : String(value));
                return { recordEntity: text(this.recordEntity), recordId: text(this.recordId), defaultTab: text(this.defaultTab), hide: text(this.hide) };
            },
            appName() { return this.$root.currentAppName || ""; },
            target() { return moqui.recordPanelUrl(this.$root.shellData, this.appName, kind, this.record, this.$root.basePath, this.$root.linkBasePath); },
            loadUrl() { return this.target.url || null; },
            canFloat() { return !!(moqui.floats && moqui.floats.canFloat()); },
            panel() { return Object.assign({ kind, appRoot: this.appName, containerId: this.containerId }, this.record); }
        },
        watch: {
            target: {
                immediate: true,
                handler(target) {
                    if (!target.reason || recordPanelLogged[target.reason]) return;
                    recordPanelLogged[target.reason] = true;
                    console.info(name + " shows nothing: " + target.reason);
                }
            },
            loadUrl(url, oldUrl) {
                const container = this.$refs.container;
                if (url && oldUrl && container) container.load(url);
            }
        }
    });
    component("m-record-boards", {
        name:"mRecordBoards",
        props:{record:Object},
        data() {return {boards:[],load:0};},
        watch:{record:{immediate:true, async handler(record) {
            const serial=++this.load;
            this.boards=[];
            if (!moqui.call || !record.recordEntity || !record.recordId) return;
            try {
                const response=await moqui.request(moqui.call.base().replace(/Calls$/,"Chat/recordBoards"),
                    {method:"GET",params:{recordEntityName:record.recordEntity,recordId:record.recordId}});
                if (serial===this.load) this.boards=response.json.boards || [];
            } catch (_) { /* The chatter's other entries remain usable if the room is unavailable. */ }
        }}},
        methods:{open(id) {moqui.openLink(moqui.call.appRoot()+"/Boards/Board?wikiPageId="+encodeURIComponent(id));}},
        template:'<div v-if="boards.length" class="row items-center q-gutter-xs m-record-boards"><q-btn v-for="b in boards" :key="b.wikiPageId" flat dense icon="sym_o_draw" :label="b.title" @click="open(b.wikiPageId)"/></div>'
    });
    const chatterPanel=recordPanel("chatter", "mChatter");
    chatterPanel.template=chatterPanel.template.replace("</m-dynamic-container></div>", '</m-dynamic-container><m-record-boards :record="record"></m-record-boards></div>');
    component("m-chatter", chatterPanel);
    component("m-record-files", recordPanel("recordFiles", "mRecordFiles"));

    // An avatar (design §19): the face image, else the initials of the name on a color of the name, else a person icon. The
    // presence dot is drawn with presence (online, away, dnd, offline), or for user-id with the presence the chat store has
    // (moqui.chat, WebrootChat.js), which it asks for.
    moqui.avatar = {
        // the first letters of the first and the last word ("Ada Lovelace" AL, "ada.lovelace@example.com" AL), one for one word
        initials(name) {
            const text = String(name || "").trim().replace(/@.*$/, "");
            if (!text) return "";
            let words = text.split(/\s+/).filter((word) => word);
            if (words.length === 1) words = words[0].split(/[._-]+/).filter((word) => word);
            const letter = (word) => Array.from(word.replace(/^[^\p{L}\p{N}]+/u, ""))[0] || "";
            const first = letter(words[0] || "");
            const last = words.length > 1 ? letter(words[words.length - 1]) : "";
            return (first + last).toUpperCase();
        },
        // a brand color for a name, the same each time
        color(name) {
            const colors = ["primary", "secondary", "accent", "positive", "info", "deep-purple", "teal", "indigo", "brown", "blue-grey"];
            let hash = 0;
            for (const ch of String(name || "")) hash = (hash * 31 + ch.codePointAt(0)) >>> 0;
            return colors[hash % colors.length];
        },
        // the face image of a user id, from the theme's STRT_AVATAR_URL (qvt.config.avatarUrl). The template must contain
        // ${userId}. Empty without a template or a user id, so the initials show. A 404 still falls back to initials.
        imageUrl(userId, template) {
            const id = String(userId || "").trim();
            const text = String(template || "");
            if (!id || text.indexOf("${userId}") < 0) return "";
            return text.split("${userId}").join(encodeURIComponent(id));
        }
    };
    component("m-avatar", {
        name: "mAvatar",
        props: { name: String, image: String, size: { type: String, default: "32px" }, color: String, textColor: { type: String, default: "white" },
            presence: String, userId: String, square: Boolean, rounded: Boolean, tooltip: Boolean },
        data() { return { failedImage: "" }; },
        computed: {
            shownPresence() { return this.presence || (this.userId && moqui.chat ? moqui.chat.presenceOf(this.userId) : ""); },
            // an image given on the component, else the theme's face-image URL for user-id (none: the initials)
            resolvedImage() {
                if (this.image) return this.image;
                const config = (typeof qvt !== "undefined" && qvt && qvt.config) || moqui.config || {};
                return moqui.avatar.imageUrl(this.userId, config.avatarUrl);
            },
            showImage() { return !!this.resolvedImage && this.failedImage !== this.resolvedImage; },
            initials() { return moqui.avatar.initials(this.name); },
            background() { return this.showImage ? undefined : this.color || moqui.avatar.color(this.name); }
        },
        watch: { userId(id) { if (id && moqui.chat) moqui.chat.watchUsers([id]); } },
        mounted() { if (this.userId && !this.presence && moqui.chat) moqui.chat.watchUsers([this.userId]); },
        template:
            '<q-avatar class="m-avatar" :size="size" :color="background" :text-color="showImage ? undefined : textColor" :square="square" :rounded="rounded"' +
                    ' :aria-label="name || undefined">' +
                '<img v-if="showImage" :src="resolvedImage" :alt="name || \'\'" @error="failedImage = resolvedImage">' +
                '<span v-else-if="initials" class="m-avatar-initials">{{initials}}</span>' +
                '<q-icon v-else name="sym_o_person"></q-icon>' +
                '<span v-if="shownPresence" class="m-avatar-presence" :class="\'m-presence-\' + shownPresence" :title="shownPresence"></span>' +
                '<q-tooltip v-if="tooltip && name">{{name}}</q-tooltip>' +
            '</q-avatar>'
    });

    // A record card (design §19 Record cards): the card JSON a host's card-url answers for {recordEntity, recordId} (BOSS: a
    // transition over mantle.GeneralServices.lookup#ById), or the card prop, as m-record-card shows it:
    //   { title, typeLabel, icon, id, entity, url, status: {label, color} | "label", fields: [{label, value}] }
    // or that object under card. At most two fields with a value are shown; the title falls back to the id.
    moqui.recordCard = {
        normalize(data, entity, id) {
            if (!moqui.isPlainObject(data)) return null;
            const card = moqui.isPlainObject(data.card) ? data.card : data;
            const text = (value) => (value === null || value === undefined ? "" : String(value));
            let status = null;
            if (moqui.isPlainObject(card.status) && card.status.label) status = { label: text(card.status.label), color: text(card.status.color) || "primary" };
            else if (card.status || card.statusLabel) status = { label: text(card.statusLabel || card.status), color: text(card.statusColor) || "primary" };
            const fields = (Array.isArray(card.fields) ? card.fields : []).filter((field) => moqui.isPlainObject(field) && text(field.value) !== "")
                .slice(0, 2).map((field) => ({ label: text(field.label), value: text(field.value) }));
            const recordId = text(card.id || id);
            return { entity: text(card.entity || entity), id: recordId, title: text(card.title) || recordId, typeLabel: text(card.typeLabel || card.type),
                icon: text(card.icon) || "sym_o_description", status, fields, url: text(card.url) || null };
        }
    };
    moqui.recordCardCache = new moqui.LruMap(100);
    component("m-record-card", {
        name: "mRecordCard",
        props: { recordEntity: String, recordId: [String, Number], cardUrl: String, cardParameters: Object, card: Object, dense: Boolean },
        data() { return { loaded: null, failed: false }; },
        computed: {
            info() {
                if (this.card) return moqui.recordCard.normalize(this.card, this.recordEntity, this.recordId);
                return this.loaded;
            },
            requestKey() {
                return this.cardUrl && this.recordId ? this.cardUrl + "|" + (this.recordEntity || "") + "|" + this.recordId + "|" + JSON.stringify(this.cardParameters || {}) : "";
            }
        },
        template:
            '<q-card flat bordered class="m-record-card">' +
                '<q-item v-if="info" :dense="dense" class="m-record-card-item">' +
                    '<q-item-section avatar class="m-record-card-icon"><m-menu-icon :name="info.icon" size="sm"></m-menu-icon></q-item-section>' +
                    '<q-item-section class="m-record-card-body">' +
                        '<q-item-label class="ellipsis text-weight-medium">' +
                            '<m-link v-if="info.url" :href="info.url" class="m-link-text">{{info.title}}</m-link><span v-else>{{info.title}}</span></q-item-label>' +
                        '<q-item-label caption class="ellipsis">{{info.typeLabel}}<span v-if="info.typeLabel && info.id"> · </span>{{info.id}}</q-item-label>' +
                        '<q-item-label v-for="field in info.fields" :key="field.label" caption class="ellipsis"><span class="m-muted">{{field.label}}</span> {{field.value}}</q-item-label>' +
                    '</q-item-section>' +
                    '<q-item-section v-if="info.status" side top><q-chip dense square :class="\'m-tonal text-\' + info.status.color">{{info.status.label}}</q-chip></q-item-section>' +
                '</q-item>' +
                '<q-item v-else-if="failed || !requestKey" :dense="dense" class="m-record-card-item"><q-item-section class="m-muted">{{recordEntity}} {{recordId}}</q-item-section></q-item>' +
                '<q-item v-else :dense="dense" class="m-record-card-item"><q-item-section avatar><q-skeleton type="QAvatar" size="24px"></q-skeleton></q-item-section>' +
                    '<q-item-section><q-skeleton type="text" width="60%"></q-skeleton><q-skeleton type="text" width="40%"></q-skeleton></q-item-section></q-item>' +
            '</q-card>',
        watch: { requestKey: { immediate: true, handler() { this.load(); } } },
        methods: {
            // one request per card URL and record for the page (a timeline repeats a record); a failure shows the entity and id
            load() {
                const key = this.requestKey;
                if (this.card || !key) return;
                let pending = moqui.recordCardCache.get(key);
                if (!pending) {
                    const params = Object.assign({}, this.cardParameters, { recordEntity: this.recordEntity || "", recordId: String(this.recordId) });
                    pending = moqui.request(this.cardUrl, { params }).then((result) => moqui.recordCard.normalize(result.json, this.recordEntity, this.recordId));
                    moqui.recordCardCache.put(key, pending);
                }
                this.failed = false;
                pending.then((info) => {
                    if (key !== this.requestKey) return;
                    if (info) this.loaded = info; else this.failed = true;
                }, (err) => {
                    moqui.recordCardCache.remove(key);
                    if (key !== this.requestKey) return;
                    console.info("m-record-card: " + this.cardUrl + " answered status " + (err && err.status) + " for " + key);
                    this.failed = true;
                });
            }
        }
    });

    /* ========== m-html-view: an email or HTML body in a sandboxed frame ========== */

    // The pure part of m-html-view (IronStone design-drawers-commons §12 reading pane, §19), tested under Node with a small
    // fake DOM (WebrootVue.qvt.htmlview.test.js). The body is cleaned with DOMPurify (libs/dompurify, loaded with the first
    // view), then walked by process: images by imageSource (data: kept, cid: through the host's map, remote ones only when
    // allowed, a placeholder otherwise, tracking pixels dropped), links by linkHref (http, https, mailto, tel; a new window
    // with rel noopener noreferrer, but mailto:, which the view emits as compose), a scheme-relative // URL taking the page's
    // scheme as the frame would (dropped where the page has none of http and https), the CSS of style attributes and style blocks by css (remote url() only when allowed,
    // no @import, no expression() or behaviors, no fixed positions), and the reply history at the end (Gmail, Outlook,
    // Apple Mail, Thunderbird and Yahoo markers, or a last blockquote) collapsed into a <details> behind a "..." summary,
    // which opens without a script. srcdoc makes the frame's document with its content security policy: no script, no
    // connection, images only data: (and http and https when remote images are allowed), styles inline.
    const hvEscape = (text) => String(text === null || text === undefined ? "" : text).replace(/[&<>"']/g,
        (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[ch]);
    const HV_QUOTE_CLASSES = ["gmail_quote", "gmail_extra", "yahoo_quoted", "moz-cite-prefix", "protonmail_quote", "zmail_extra"];
    const HV_RUN_IDS = ["divRplyFwdMsg", "appendonsend", "mail-editor-reference-message-container"];
    const HV_ORIGINAL = /^\s*-{2,}\s*(Original Message|Forwarded message|Ursprüngliche Nachricht|Message d'origine)\s*-{2,}/i;
    const HV_ATTRIBUTION = /^\s*(On\s.+\swrote:|Am\s.+\sschrieb.*:|Le\s.+\sa écrit\s*:|El\s.+\sescribió:)\s*$/i;
    moqui.htmlView = {
        // a scheme-relative URL (//host/path) with the scheme of the page (protocol, else the page's), as the frame resolves
        // it; null when that is not http or https
        schemeRelative(text, protocol) {
            const scheme = String(protocol || (root.location && root.location.protocol) || "").toLowerCase();
            return /^https?:$/.test(scheme) ? scheme + text : null;
        },
        // what a mailto: link asks for: {href, to, cc, bcc, subject, body}, the fields it has; null for another link
        mailto(href) {
            const text = String(href || "").trim();
            const match = /^mailto:([^?#]*)(?:\?([^#]*))?/i.exec(text);
            if (!match) return null;
            const decode = (value) => { try { return decodeURIComponent(value.replace(/\+/g, " ")); } catch (err) { return value; } };
            const out = { href: text };
            const to = decode(match[1]).trim();
            if (to) out.to = to;
            String(match[2] || "").split("&").forEach((pair) => {
                const at = pair.indexOf("=");
                const name = (at < 0 ? pair : pair.slice(0, at)).toLowerCase();
                const value = at < 0 ? "" : decode(pair.slice(at + 1));
                if (!value || !["to", "cc", "bcc", "subject", "body"].includes(name)) return;
                out[name] = name === "to" && out.to ? out.to + ", " + value : value;
            });
            return out;
        },
        // a Content-ID as a key of the host's map: without its angle brackets, lower case
        cidKey(id) { return String(id || "").trim().replace(/^cid:/i, "").replace(/^<|>$/g, "").toLowerCase(); },
        // where an image may come from: {src, remote, blocked}; src null drops it (a relative path, javascript:, file:)
        imageSource(src, options) {
            const opts = options || {};
            const text = String(src || "").trim();
            if (/^data:image\/(png|gif|jpe?g|webp|bmp|svg\+xml|x-icon|avif);/i.test(text)) return { src: text, remote: false, blocked: false };
            if (/^cid:/i.test(text)) {
                const map = opts.cidMap || {};
                const found = map[moqui.htmlView.cidKey(text)];
                return found ? { src: found, remote: false, blocked: false } : { src: null, remote: false, blocked: false };
            }
            const absolute = text.indexOf("//") === 0 ? moqui.htmlView.schemeRelative(text, opts.protocol) || "" : text;
            if (/^https?:\/\//i.test(absolute)) return opts.allowRemote ? { src: absolute, remote: true, blocked: false } : { src: null, remote: true, blocked: true };
            return { src: null, remote: false, blocked: false };
        },
        // a link the frame may open: http, https, mailto and tel, and an anchor in the message; null removes the link
        linkHref(href, protocol) {
            const text = String(href || "").trim();
            if (!text) return null;
            if (text.charAt(0) === "#") return text;
            if (/^(https?:\/\/|mailto:|tel:)/i.test(text)) return text;
            if (text.indexOf("//") === 0) return moqui.htmlView.schemeRelative(text, protocol);
            return null;
        },
        // CSS as the frame may use it: {css, blocked} with remote url() only when allowed (counted when not), no @import,
        // no expression(), behavior or -moz-binding, no fixed positions; backslash escapes are read first, so none hides
        // a url()
        css(text, allowRemote) {
            let blocked = 0;
            let css = String(text || "").replace(/\\([0-9a-f]{1,6})\s?|\\(.)/gi, (whole, hex, ch) => {
                if (ch !== undefined) return ch;
                const point = parseInt(hex, 16);
                return point > 0 && point <= 0x10ffff ? String.fromCodePoint(point) : "";
            });
            css = css.replace(/@import[^;]*;?/gi, "").replace(/expression\s*\(/gi, "(").replace(/(behavior|-moz-binding)\s*:[^;}]*/gi, "");
            css = css.replace(/position\s*:\s*fixed/gi, "position:static");
            css = css.replace(/url\(\s*(['"]?)([^'")]*)\1\s*\)/gi, (whole, quote, target) => {
                const url = target.trim();
                if (/^data:/i.test(url) && !/^data:[^,]*(script|html)/i.test(url)) return whole;
                if (/^(https?:)?\/\//i.test(url)) {
                    if (allowRemote) return "url(" + quote + url + quote + ")";
                    blocked++;
                    return "none";
                }
                return "none";
            });
            return { css, blocked };
        },
        // a designed message (its own colors or backgrounds) keeps a light card in dark mode; a plain one follows the theme
        isDesigned(html) {
            return /\bbgcolor\s*=|\sbackground\s*=|background(-color|-image)?\s*:|(^|[\s;"'{])color\s*:|<font[^>]*\scolor\s*=/i.test(String(html || ""));
        },
        escape: hvEscape,
        // text already escaped, with its addresses and URLs as links that open in a new window (a URL ends before a
        // space, a quote or an angle bracket, and its trailing punctuation stays text)
        autolink(escaped) {
            return String(escaped || "").replace(/\b(?:https?:\/\/|www\.)(?:(?!&(?:quot|#39|lt|gt);)[^\s<>"'])+|[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g, (whole) => {
                let url = whole;
                let tail = "";
                const trailing = /[.,;:!?)\]}]+$/.exec(url);
                if (trailing) { tail = trailing[0]; url = url.slice(0, -tail.length); }
                if (!url) return whole;
                const plainUrl = url.replace(/&amp;/g, "&");
                const href = /^www\./i.test(plainUrl) ? "https://" + plainUrl : (/^https?:\/\//i.test(plainUrl) ? plainUrl : "mailto:" + plainUrl);
                const target = /^mailto:/i.test(href) ? "" : ' target="_blank" rel="noopener noreferrer"';
                return '<a href="' + hvEscape(href) + '"' + target + ">" + url + "</a>" + tail;
            });
        },
        // the index of the first line of the reply history at the end of a text (quoted lines, an attribution or an
        // "Original Message" line before them), or -1
        quoteStart(lines) {
            for (let index = 0; index < lines.length; index++) if (HV_ORIGINAL.test(lines[index])) return index;
            let end = lines.length - 1;
            while (end >= 0 && !lines[end].trim()) end--;
            if (end < 0 || !/^\s*>/.test(lines[end])) return -1;
            let start = end;
            while (start > 0 && (/^\s*>/.test(lines[start - 1]) || !lines[start - 1].trim())) start--;
            while (start < end && !lines[start].trim()) start++;
            let before = start - 1;
            while (before >= 0 && !lines[before].trim()) before--;
            if (before >= 0 && HV_ATTRIBUTION.test(lines[before])) start = before;
            else if (before >= 1 && HV_ATTRIBUTION.test(lines[before - 1] + " " + lines[before])) start = before - 1;
            return start;
        },
        summary() { return '<summary class="m-hv-more" title="Show trimmed content" aria-label="Show trimmed content">•••</summary>'; },
        // a text/plain body as HTML: escaped, with links, the reply history at the end collapsed
        textToHtml(text, collapseQuotes) {
            const lines = String(text || "").replace(/\r\n?/g, "\n").split("\n");
            const start = collapseQuotes === false ? -1 : moqui.htmlView.quoteStart(lines);
            const block = (part) => moqui.htmlView.autolink(hvEscape(part.join("\n")));
            if (start < 0) return '<div class="m-hv-plain">' + block(lines) + "</div>";
            const shown = lines.slice(0, start);
            while (shown.length && !shown[shown.length - 1].trim()) shown.pop();
            return '<div class="m-hv-plain">' + block(shown) + "</div>" + '<details class="m-hv-quote">' + moqui.htmlView.summary() +
                '<div class="m-hv-plain">' + block(lines.slice(start)) + "</div></details>";
        },
        // whether a node shows nothing: no text but spaces, no image (a tracking pixel aside)
        isEmptyContent(node) {
            if (!node) return true;
            if (node.nodeType === 3) return !String(node.textContent || "").trim();
            if (node.nodeType !== 1) return true;
            if (String(node.textContent || "").trim()) return false;
            const stack = [node];
            while (stack.length) {
                const el = stack.pop();
                if (String(el.tagName || "").toLowerCase() === "img") {
                    const width = parseInt(el.getAttribute("width") || "", 10), height = parseInt(el.getAttribute("height") || "", 10);
                    if (!(width <= 2 && height <= 2)) return false;
                }
                for (const child of Array.from(el.childNodes || [])) if (child.nodeType === 1) stack.push(child);
            }
            return true;
        },
        // whether nothing shows after a node, up to the root
        isTrailing(node, rootNode) {
            let current = node;
            while (current && current !== rootNode) {
                for (let next = current.nextSibling; next; next = next.nextSibling) if (!moqui.htmlView.isEmptyContent(next)) return false;
                current = current.parentNode;
            }
            return true;
        },
        // what kind of reply history an element starts: "element" (it is the quote), "run" (it and what follows), or null
        quoteKind(el) {
            if (!el || el.nodeType !== 1) return null;
            const tag = String(el.tagName || "").toLowerCase();
            const classes = String(el.getAttribute("class") || "").split(/\s+/);
            const id = String(el.getAttribute("id") || "");
            if (HV_RUN_IDS.indexOf(id) >= 0) return "run";
            if (tag === "hr" && el.nextSibling && el.nextSibling.nodeType === 1 && HV_RUN_IDS.indexOf(String(el.nextSibling.getAttribute("id") || "")) >= 0) return "run";
            if (tag === "blockquote" || classes.some((name) => HV_QUOTE_CLASSES.indexOf(name) >= 0)) return "element";
            if ((tag === "div" || tag === "p") && HV_ORIGINAL.test(String(el.textContent || "")) && String(el.textContent || "").length < 2000) return "run";
            return null;
        },
        // the reply history at the end of a cleaned body, wrapped in <details>; the count of blocks collapsed
        collapse(rootNode, doc) {
            const found = [];
            const walk = (node) => {
                for (const child of Array.from(node.childNodes || [])) {
                    if (child.nodeType !== 1) continue;
                    const kind = moqui.htmlView.quoteKind(child);
                    if (kind) {
                        found.push({ node: child, kind });
                        // a run takes the siblings after it
                        if (kind === "run") return;
                        continue;
                    }
                    walk(child);
                }
            };
            walk(rootNode);
            let count = 0;
            for (const item of found) {
                const parent = item.node.parentNode;
                if (!parent) continue;
                const nodes = [item.node];
                if (item.kind === "run") for (let next = item.node.nextSibling; next; next = next.nextSibling) nodes.push(next);
                if (!moqui.htmlView.isTrailing(nodes[nodes.length - 1], rootNode)) continue;
                const details = doc.createElement("details");
                details.setAttribute("class", "m-hv-quote");
                const summary = doc.createElement("summary");
                summary.setAttribute("class", "m-hv-more");
                summary.setAttribute("title", "Show trimmed content");
                summary.setAttribute("aria-label", "Show trimmed content");
                summary.textContent = "•••";
                details.appendChild(summary);
                parent.insertBefore(details, item.node);
                for (const node of nodes) details.appendChild(node);
                count++;
            }
            return count;
        },
        // the cleaned body made safe for the frame: images, links, style attributes and the reply history; {blocked}
        process(rootNode, doc, options) {
            const opts = options || {};
            let blocked = 0;
            const elements = [];
            const gather = (node) => {
                for (const child of Array.from(node.childNodes || [])) if (child.nodeType === 1) { elements.push(child); gather(child); }
            };
            gather(rootNode);
            const size = (el, name) => {
                const value = parseInt(el.getAttribute(name) || "", 10);
                if (!isNaN(value)) return value;
                const style = /(?:^|;)\s*NAME\s*:\s*(\d+)px/i.source.replace("NAME", name);
                const match = new RegExp(style, "i").exec(String(el.getAttribute("style") || ""));
                return match ? parseInt(match[1], 10) : null;
            };
            for (const el of elements) {
                const tag = String(el.tagName || "").toLowerCase();
                if (el.getAttribute("style") !== null && el.getAttribute("style") !== undefined) {
                    const cleaned = moqui.htmlView.css(el.getAttribute("style"), opts.allowRemote);
                    blocked += cleaned.blocked;
                    el.setAttribute("style", cleaned.css);
                }
                const background = el.getAttribute("background");
                if (background !== null && background !== undefined) {
                    const source = moqui.htmlView.imageSource(background, opts);
                    if (source.blocked) blocked++;
                    if (source.src) el.setAttribute("background", source.src); else el.removeAttribute("background");
                }
                if (tag === "img") {
                    const source = moqui.htmlView.imageSource(el.getAttribute("src"), opts);
                    const width = size(el, "width"), height = size(el, "height");
                    const pixel = width !== null && height !== null && width <= 2 && height <= 2;
                    if (source.src) { el.setAttribute("src", source.src); continue; }
                    if (source.blocked && !pixel) blocked++;
                    // a pixel, or an image with nothing to show and nothing to say, is left out
                    if (pixel || !el.parentNode || (!source.blocked && !el.getAttribute("alt"))) { if (el.parentNode) el.parentNode.removeChild(el); continue; }
                    const holder = doc.createElement("span");
                    holder.setAttribute("class", "m-hv-blocked");
                    holder.setAttribute("title", source.blocked ? "Image hidden" : "Image not available");
                    const dims = [];
                    if (width) dims.push("width:" + Math.min(width, 2000) + "px");
                    if (height) dims.push("height:" + Math.min(height, 2000) + "px");
                    if (dims.length) holder.setAttribute("style", dims.join(";"));
                    holder.textContent = el.getAttribute("alt") || "";
                    el.parentNode.replaceChild(holder, el);
                    continue;
                }
                if (tag === "a" || tag === "area") {
                    const href = moqui.htmlView.linkHref(el.getAttribute("href"), opts.protocol);
                    if (href === null) el.removeAttribute("href");
                    else {
                        el.setAttribute("href", href);
                        // a mailto: link stays in the frame, where the view's click listener hands it to the composer
                        if (/^mailto:/i.test(href)) el.removeAttribute("target");
                        else if (href.charAt(0) !== "#") { el.setAttribute("target", "_blank"); el.setAttribute("rel", "noopener noreferrer"); }
                    }
                } else if (el.getAttribute("target") !== null && el.getAttribute("target") !== undefined) {
                    el.removeAttribute("target");
                }
            }
            const collapsed = opts.collapseQuotes === false ? 0 : moqui.htmlView.collapse(rootNode, doc);
            return { blocked, collapsed };
        },
        // DOMPurify's options: HTML only (no SVG or MathML), no forms, frames, plugins, media, scripts or document-level
        // elements, no srcset, poster or ping (which reach the network on their own), no data- attributes of the sender
        purifyOptions: {
            USE_PROFILES: { html: true }, RETURN_DOM: true, FORCE_BODY: true, ALLOW_DATA_ATTR: false,
            FORBID_TAGS: ["style", "form", "input", "button", "select", "option", "optgroup", "textarea", "iframe", "frame", "frameset",
                "object", "embed", "applet", "base", "link", "meta", "audio", "video", "source", "track", "script", "noscript", "template",
                "dialog", "portal", "title"],
            FORBID_ATTR: ["srcset", "poster", "ping", "formaction", "action", "autofocus", "srcdoc"]
        },
        // the style blocks of an HTML message (the head's included), as one cleaned CSS text, and the rest of it
        splitStyles(html, allowRemote) {
            let blocked = 0;
            const parts = [];
            const rest = String(html || "").replace(/<style[^>]*>([\s\S]*?)<\/style\s*>/gi, (whole, css) => {
                const cleaned = moqui.htmlView.css(css, allowRemote);
                blocked += cleaned.blocked;
                parts.push(cleaned.css.replace(/<\/?style/gi, ""));
                return "";
            });
            return { css: parts.join("\n"), html: rest, blocked };
        },
        // an HTML message cleaned for the frame (a browser, DOMPurify loaded): {content, css, blocked, designed}
        sanitize(html, purify, options) {
            const opts = options || {};
            const styles = moqui.htmlView.splitStyles(html, opts.allowRemote);
            const body = purify.sanitize(styles.html, moqui.htmlView.purifyOptions);
            const done = moqui.htmlView.process(body, body.ownerDocument, opts);
            return { content: body.innerHTML, css: styles.css, blocked: styles.blocked + done.blocked, designed: moqui.htmlView.isDesigned(html) };
        },
        // the frame's content security policy: nothing but inline styles and images (data:, and http and https when
        // remote images are allowed), no script, connection, form, frame or base
        csp(allowRemote) {
            const images = allowRemote ? "data: https: http:" : "data:";
            return "default-src 'none'; img-src " + images + "; style-src 'unsafe-inline'; font-src " + images +
                "; base-uri 'none'; form-action 'none'; frame-src 'none'";
        },
        // the frame's document: its policy, no referrer, the theme (dark for a plain message in dark mode, a light card
        // for a designed one), the message's own styles, then the content in #m-hv-root, which the host measures
        srcdoc(parts) {
            const p = parts || {};
            const dark = !!p.dark && !p.designed;
            const font = p.font || "system-ui, -apple-system, 'Segoe UI', Helvetica, Arial, sans-serif";
            const base = [
                ":root { color-scheme: " + (dark ? "dark" : "light") + "; }",
                "html, body { margin: 0; padding: 0; overflow: hidden; background: " + (p.designed && p.dark ? "#ffffff" : "transparent") + "; }",
                "body { font-family: " + font + "; font-size: " + (p.fontSize || "14px") + "; line-height: 1.5; color: " +
                    (dark ? "#e3e3e3" : "#1f1f1f") + "; overflow-wrap: anywhere; }",
                "#m-hv-root { display: flow-root; overflow-x: auto; padding: " + (p.designed && p.dark ? "12px" : "0") + "; }",
                "img { max-width: 100%; }",
                "a[href] { color: " + (dark ? "#8ab4f8" : "#1a73e8") + "; }",
                "a:not([href]) { color: inherit; text-decoration: none; }",
                ".m-hv-plain { white-space: pre-wrap; font-family: inherit; }",
                "blockquote { margin: 0 0 0 .8ex; padding-left: 1ex; border-left: 2px solid " + (dark ? "#5f6368" : "#dadce0") + "; }",
                "details.m-hv-quote { margin: 8px 0 0; }",
                "summary.m-hv-more { display: inline-block; list-style: none; cursor: pointer; padding: 0 8px; line-height: 14px; font-size: 11px;" +
                    " letter-spacing: 1px; border-radius: 7px; color: " + (dark ? "#e3e3e3" : "#3c4043") + "; background: " + (dark ? "#3c4043" : "#e8eaed") + "; }",
                "summary.m-hv-more::-webkit-details-marker { display: none; }",
                "details.m-hv-quote[open] > summary.m-hv-more { margin-bottom: 6px; }",
                ".m-hv-blocked { display: inline-block; vertical-align: middle; max-width: 100%; min-width: 16px; min-height: 16px; overflow: hidden;" +
                    " box-sizing: border-box; font-size: 11px; color: #80868b; background: " + (dark ? "#2d2e30" : "#f1f3f4") + "; border: 1px dashed #bdc1c6; }"
            ].join("\n");
            return "<!DOCTYPE html><html><head><meta charset=\"utf-8\">" +
                "<meta http-equiv=\"Content-Security-Policy\" content=\"" + hvEscape(moqui.htmlView.csp(!!p.allowRemote)) + "\">" +
                "<meta name=\"referrer\" content=\"no-referrer\">" +
                "<style>" + base + "</style>" + (p.css ? "<style>" + String(p.css).replace(/<\/?style/gi, "") + "</style>" : "") +
                "</head><body><div id=\"m-hv-root\">" + (p.content || "") + "</div></body></html>";
        }
    };

    // The host's cid: images as data: URLs, as the frame shows no other: a data: URL as it is, a URL of this origin
    // fetched with the session (once per page for each, at most 5 MB), anything else left out.
    const hvCidCache = new moqui.LruMap(50);
    const hvCidData = (map) => {
        const out = {};
        const pending = [];
        for (const key of Object.keys(map || {})) {
            const url = String(map[key] || "");
            const id = moqui.htmlView.cidKey(key);
            if (!url || !id) continue;
            if (/^data:image\//i.test(url)) { out[id] = url; continue; }
            let absolute;
            try { absolute = new root.URL(url, root.location.href); } catch (err) { continue; }
            if (absolute.origin !== root.location.origin) continue;
            let loading = hvCidCache.get(absolute.href);
            if (!loading) {
                loading = root.fetch(absolute.href, { credentials: "same-origin" }).then((response) => {
                    if (!response.ok) throw new Error("status " + response.status);
                    return response.blob();
                }).then((blob) => new Promise((resolve, reject) => {
                    if (blob.size > 5 * 1024 * 1024 || !/^image\//.test(blob.type)) { resolve(null); return; }
                    const reader = new root.FileReader();
                    reader.onload = () => resolve(String(reader.result));
                    reader.onerror = () => reject(reader.error);
                    reader.readAsDataURL(blob);
                }));
                hvCidCache.put(absolute.href, loading);
            }
            pending.push(loading.then((data) => { if (data) out[id] = data; }, (err) => {
                hvCidCache.remove(absolute.href);
                console.info("m-html-view: the inline image " + key + " did not load: " + err);
            }));
        }
        return Promise.all(pending).then(() => out);
    };

    // An email or HTML body (design §12 reading pane): html (or text, a text/plain body), cleaned and shown in a frame
    // sandboxed without scripts (allow-same-origin, so the host measures it, and allow-popups-to-escape-sandbox, so its
    // links open in a normal window). Remote images are hidden until "Show images" (the show-images event) or allow-remote
    // (a trusted sender); remote-images says how many were hidden. cid-map is {contentId: url} for the inline images. A mailto:
    // link is emitted as compose ({href, to, cc, bcc, subject, body}, the fields it has) for the host's composer; with no
    // compose listener it opens as other links do.
    // The reply history at the end is collapsed (collapse-quotes). dark is auto (the theme), on or off. The frame is as
    // tall as its content.
    component("m-html-view", {
        name: "mHtmlView",
        props: { html: String, text: String, allowRemote: Boolean, cidMap: Object, collapseQuotes: { type: Boolean, default: true },
            imagesBar: { type: Boolean, default: true }, dark: { type: String, default: "auto" }, title: { type: String, default: "Message" } },
        emits: ["remote-images", "show-images", "loaded", "compose"],
        data() { return { showRemote: false, srcdoc: "", blocked: 0, designed: false, state: "loading", height: 0 }; },
        computed: {
            remoteAllowed() { return this.allowRemote || this.showRemote; },
            isDark() {
                if (this.dark === "on") return true;
                if (this.dark === "off") return false;
                return !!(this.$q && this.$q.dark && this.$q.dark.isActive);
            },
            source() { return [this.html || "", this.text || "", this.remoteAllowed, this.isDark, this.collapseQuotes, JSON.stringify(this.cidMap || {})]; },
            frameStyle() {
                return { height: (this.height || 24) + "px", colorScheme: this.isDark && !this.designed ? "dark" : "light" };
            }
        },
        template:
            '<div class="m-html-view" :data-state="state" :data-blocked="blocked">' +
                '<div v-if="blocked && !remoteAllowed && imagesBar" class="m-html-view-images row items-center no-wrap">' +
                    '<q-icon name="sym_o_hide_image" size="xs" class="q-mr-sm"></q-icon>' +
                    '<span class="col m-muted">{{t("Images from this sender are hidden")}}</span>' +
                    '<q-btn flat dense no-caps color="primary" class="m-html-view-show" :label="t(\'Show images\')" @click="showImages"></q-btn>' +
                '</div>' +
                '<iframe ref="frame" class="m-html-view-frame" :class="{\'m-html-view-card\': designed && isDark}" :title="title"' +
                    ' sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox" referrerpolicy="no-referrer"' +
                    ' :srcdoc="srcdoc" :style="frameStyle" @load="onLoad"></iframe>' +
            '</div>',
        watch: { source() { this.render(); } },
        mounted() {
            this.renderCount = 0;
            if (root.ResizeObserver) {
                this.widthObserver = new root.ResizeObserver(() => this.measure());
                this.widthObserver.observe(this.$el);
            }
            this.render();
        },
        beforeUnmount() {
            if (this.widthObserver) this.widthObserver.disconnect();
            if (this.contentObserver) this.contentObserver.disconnect();
            if (this.timers) this.timers.forEach((timer) => root.clearTimeout(timer));
        },
        methods: {
            t(text) { return moqui.t(text); },
            render() {
                const count = ++this.renderCount;
                const hv = moqui.htmlView;
                const host = this.$el && root.getComputedStyle ? root.getComputedStyle(this.$el) : null;
                const look = { dark: this.isDark, allowRemote: this.remoteAllowed, font: host ? host.fontFamily : null, fontSize: host ? host.fontSize : null };
                const finish = (built) => {
                    if (count !== this.renderCount) return;
                    this.designed = !!built.designed;
                    this.blocked = built.blocked || 0;
                    this.srcdoc = hv.srcdoc(Object.assign({}, look, built));
                    this.$emit("remote-images", this.remoteAllowed ? 0 : this.blocked);
                };
                const plain = (text) => ({ content: hv.textToHtml(text, this.collapseQuotes), css: "", blocked: 0, designed: false });
                if (!this.html) { this.state = "ready"; finish(plain(this.text || "")); return; }
                Promise.all([moqui.loadScript("/libs/dompurify/purify.min.js", null, () => !!root.DOMPurify), hvCidData(this.cidMap)]).then(([, cids]) => {
                    if (count !== this.renderCount) return;
                    this.state = "ready";
                    finish(hv.sanitize(this.html, root.DOMPurify, { allowRemote: this.remoteAllowed, cidMap: cids, collapseQuotes: this.collapseQuotes }));
                }).catch((err) => {
                    if (count !== this.renderCount) return;
                    // without the cleaner the message is its text: the text body, or the HTML's text read without running it
                    console.info("m-html-view: showing the text of the message: " + err);
                    this.state = "failed";
                    let text = this.text;
                    if (!text && root.DOMParser) text = new root.DOMParser().parseFromString(String(this.html), "text/html").body.textContent;
                    finish(plain(text || ""));
                });
            },
            showImages() { this.showRemote = true; this.$emit("show-images"); },
            // the height of the content: #m-hv-root's box, measured from here (no script runs in the frame), again when
            // the frame's width or content changes, an image loads or a quote opens
            measure() {
                const frame = this.$refs.frame;
                let doc = null;
                try { doc = frame ? frame.contentDocument : null; } catch (err) { doc = null; }
                const box = doc ? doc.getElementById("m-hv-root") : null;
                if (!box) return;
                const height = Math.max(Math.ceil(box.getBoundingClientRect().height), 16);
                if (height !== this.height) this.height = height;
            },
            onLoad() {
                const frame = this.$refs.frame;
                let doc = null;
                try { doc = frame ? frame.contentDocument : null; } catch (err) { doc = null; }
                if (!doc || !doc.getElementById("m-hv-root")) return;
                this.measure();
                if (this.contentObserver) this.contentObserver.disconnect();
                if (root.ResizeObserver) {
                    this.contentObserver = new root.ResizeObserver(() => this.measure());
                    this.contentObserver.observe(doc.getElementById("m-hv-root"));
                }
                const again = () => this.measure();
                doc.addEventListener("toggle", again, true);
                doc.addEventListener("load", again, true);
                doc.addEventListener("click", (event) => this.onFrameClick(event));
                if (this.timers) this.timers.forEach((timer) => root.clearTimeout(timer));
                this.timers = [100, 400, 1500].map((delay) => root.setTimeout(again, delay));
                this.$emit("loaded", { height: this.height, blocked: this.blocked });
            },
            // a mailto: link to the composer (the compose event), or a new window when nothing listens for it
            onFrameClick(event) {
                const target = event.target && event.target.closest ? event.target : event.target && event.target.parentElement;
                const link = target && target.closest ? target.closest("a[href], area[href]") : null;
                const mail = link ? moqui.htmlView.mailto(link.getAttribute("href")) : null;
                if (!mail || event.defaultPrevented) return;
                event.preventDefault();
                const props = this.$.vnode && this.$.vnode.props;
                if (props && props.onCompose) this.$emit("compose", mail);
                else root.open(mail.href, "_blank", "noopener,noreferrer");
            }
        }
    });

    /* ========== the suite shell: palette, keys, tray and quick create ========== */

    // The pure part of the palette (IronStone design-drawers-commons §1.5), tested under Node: the prefix of the text, the
    // screens of the shell data with their ranking by title, and the groups in the order the palette shows them.
    const palette = {
        // The walk of a provider group's rows (round 2; moqui.recordWalk): when the row opened is one of a group the server
        // answered (a find: record codes, `so acme`), the group's rows that open the same screen, at least two, in its order;
        // else null. Its list is none, so leaving the records found drops it.
        walkOf(groups, row) {
            const same = (one) => one === row || (one && row && one.index !== undefined && one.index === row.index);
            const group = (groups || []).find((one) => String(one.key || "").indexOf("source:") === 0 && (one.rows || []).some(same));
            if (!group || !row || !row.url || row.more) return null;
            const path = recordWalk.pathOf(row.url);
            const links = group.rows.filter((one) => one && !one.more && one.url && recordWalk.pathOf(one.url) === path).map((one) => one.url);
            const at = links.indexOf(row.url);
            return at < 0 || links.length < 2 ? null : recordWalk.ofLinks(links, at, "", null, null, null);
        },
        LIMIT: 5,
        RECENT_LIMIT: 25,
        // The palette's Recent (round 3): the records the user last opened that they may still see, as the server lists them
        // (/apps/recentRecords: HomeServices.get#ShellRecentRecords, the check of an app home's recent-records), so the palette
        // and the home agree across tabs and sessions. Each row is the record's title under its app's title, to its screen under
        // linkBase with its parameters, and keeps its entity and id (Assist's @); the record of the screen shown (current:
        // {entity, id}) is left out, as history leaves out the screen shown. With no record (none answered yet, an empty
        // answer, the shell outside an apps root) the rows are history, the tab's own screens.
        recentRows(records, apps, linkBase, history, current) {
            const rows = [];
            (Array.isArray(records) ? records : []).forEach((record) => {
                if (!record || !record.app || !record.title) return;
                if (current && current.entity === record.recordEntity && String(current.id) === String(record.recordId)) return;
                const app = (apps || []).find((one) => one && one.name === record.app);
                const query = moqui.objToSearch(moqui.isPlainObject(record.parameters) ? record.parameters : {});
                const url = (linkBase || "") + "/" + record.app + (record.path ? "/" + record.path : "") + (query ? "?" + query : "");
                rows.push(Object.assign({ title: String(record.title), subtitle: app ? app.title : String(record.app), url,
                    image: app ? app.image : null, imageType: app ? app.imageType : null },
                    record.recordEntity && record.recordId ? { recordEntity: String(record.recordEntity), recordId: String(record.recordId) } : {}));
            });
            return rows.length ? rows : (history || []);
        },
        // The server's list is asked again only once it is a minute old (RECENT_FRESH_MS), as the palette opens: the server
        // keeps each record's check a minute too, so opening the palette renders no screen while the answer is fresh.
        RECENT_FRESH_MS: 60000,
        recentDue(at, now) { return !at || now - at >= palette.RECENT_FRESH_MS; },
        // Whether the palette was opened in this browser session (sessionStorage), so a page asks for its Recent before the
        // palette opens; set with true. No storage: never.
        recentUsed(set) {
            try {
                if (set) root.sessionStorage.setItem("moqui.palette.used", "1");
                return root.sessionStorage.getItem("moqui.palette.used") === "1";
            } catch (err) { return false; }
        },
        // The records with the one the tab just showed first (once: the same entity and id leave their place), so it is there
        // before the next ask; none answered yet stays none.
        recentNoted(records, record) {
            if (!Array.isArray(records) || !record || !record.app) return records;
            const same = (one) => one && one.recordEntity === record.recordEntity && String(one.recordId) === String(record.recordId);
            return [record].concat(records.filter((one) => !same(one))).slice(0, 50);
        },
        // > is actions only, : screens only, and the prefix of a palette source (@, #, the gallery's ~) the provider groups of
        // the sources with it (the longest prefix that starts the text); otherwise everything is searched. The text after the
        // prefix is trimmed.
        parse(text, sources) {
            const raw = String(text === null || text === undefined ? "" : text).replace(/^\s+/, "");
            const head = raw.charAt(0);
            if (head === ">") return { text: raw.slice(1).trim(), mode: "actions", prefix: ">", groups: [] };
            if (head === ":") return { text: raw.slice(1).trim(), mode: "screens", prefix: ":", groups: [] };
            // ? asks Assist the rest of the text (the Ask row alone)
            if (head === "?") return { text: raw.slice(1).trim(), mode: "ask", prefix: "?", groups: [] };
            let prefix = "";
            (sources || []).forEach((source) => {
                const own = source && source.prefix ? String(source.prefix) : "";
                if (own && raw.startsWith(own) && own.length > prefix.length) prefix = own;
            });
            if (prefix) {
                const groups = [];
                sources.forEach((source) => { if (source && source.prefix === prefix && groups.indexOf(source.group) < 0) groups.push(source.group); });
                return { text: raw.slice(prefix.length).trim(), mode: "sources", prefix, groups };
            }
            return { text: raw.trim(), mode: "all", prefix: "", groups: [] };
        },
        // How well a title matches the text, lower is better and -1 is no match: the whole title, its start, every word of
        // the text starting a word of the title, every word anywhere in it. Case is ignored.
        score(title, text) {
            const shown = String(title || "").toLowerCase();
            const wanted = String(text || "").toLowerCase().trim();
            if (!wanted) return 0;
            if (shown === wanted) return 0;
            if (shown.startsWith(wanted)) return 1;
            const words = wanted.split(/\s+/);
            const titleWords = shown.split(/[\s\-_/.,:;()·›]+/).filter((word) => word.length);
            if (words.every((word) => titleWords.some((titleWord) => titleWord.startsWith(word)))) return 2;
            if (words.every((word) => shown.indexOf(word) >= 0)) return 3;
            return -1;
        },
        // The items of list whose title matches, best first; ties keep the order of the list (the menu order).
        rank(list, text, titleOf) {
            const title = titleOf || ((item) => item.title);
            const scored = [];
            (list || []).forEach((item, index) => {
                const score = palette.score(title(item), text);
                if (score >= 0) scored.push({ item, score, index });
            });
            scored.sort((left, right) => left.score - right.score || left.index - right.index);
            return scored.map((entry) => entry.item);
        },
        // The Screens group's rows: each app root, then its menu entries (depth one and two, as shellData lists them) with
        // the app and the parent entry as the subtitle.
        screens(apps) {
            const out = [];
            (apps || []).forEach((app) => {
                if (!app) return;
                out.push({ title: app.title, subtitle: "", url: app.path, image: app.image, imageType: app.imageType, app: app.name });
                const parents = [];
                (app.menu || []).forEach((entry) => {
                    const depth = Math.max(1, Number(entry.depth) || 1);
                    parents.length = depth - 1;
                    const trail = [app.title].concat(parents.filter((title) => title)).join(" › ");
                    out.push({ title: entry.title, subtitle: trail, url: entry.path, image: entry.image, imageType: entry.imageType, app: app.name });
                    parents[depth - 1] = entry.title;
                });
            });
            return out;
        },
        // The groups shown for a parsed text, in this order: Recent before any text; else Screens, Saved finds and Actions,
        // which the client has, then the provider groups the server answered (input.remote, shellSearch), each with up to
        // LIMIT rows and a last "more" row to its moreUrl. A > text shows only Actions and a : text only Screens, with more
        // rows each; a source prefix only the provider groups of its sources. The provider groups of input.lead (the
        // current app's switcher sources, those with a prefix: Comms' Chat rooms) come first with no prefix, before
        // Screens, so a few letters and Enter open one. Every row is a copy with its index in the whole list (the arrow keys
        // move over it). With input.ask the last group asks Assist the text, by input.assistName (the user's own name for it).
        groups(query, input) {
            const given = input || {};
            const labels = given.labels || {};
            const out = [];
            const add = (key, label, icon, rows, limit, moreUrl) => {
                if (!rows || !rows.length) return;
                const group = { key, label, icon: icon || null, rows: rows.slice(0, limit).map((row) => Object.assign({}, row)) };
                if (moreUrl) group.rows.push({ more: true, title: (labels.more || "More") + ": " + label, url: moreUrl, icon: "sym_o_arrow_forward" });
                out.push(group);
            };
            const text = query.text;
            const recentLabel = labels.recent || "Recent";
            const screensLabel = labels.screens || "Screens";
            const findsLabel = labels.savedFinds || "Saved finds";
            const actionsLabel = labels.actions || "Actions";
            if (query.mode === "all" && !text) {
                add("recent", recentLabel, "sym_o_history", given.recent, palette.RECENT_LIMIT);
            } else if (query.mode === "screens") {
                add("screens", screensLabel, "sym_o_web", palette.rank(given.screens, text), palette.RECENT_LIMIT);
            } else if (query.mode === "actions") {
                add("actions", actionsLabel, "sym_o_bolt", palette.rank(given.actions, text), 50);
            } else if (query.mode === "ask") {
                // nothing else: the Ask row comes last, below
            } else {
                const lead = query.mode === "all" && Array.isArray(given.lead) ? given.lead : [];
                const addRemote = (leading) => (given.remote || []).forEach((group) => {
                    if (!group || (query.mode === "sources" && query.groups.indexOf(group.group) < 0)) return;
                    if ((lead.indexOf(group.group) >= 0) !== leading) return;
                    // a row of a record keeps its entity and id (recordEntity, recordId), so Assist's @ inserts the record
                    const rows = (group.rows || []).filter((row) => row && row.url).map((row) => Object.assign({ title: row.title || row.url, subtitle: row.subtitle || "",
                        icon: row.icon || group.icon || null, url: row.url }, row.recordEntity && row.recordId ? { recordEntity: String(row.recordEntity), recordId: String(row.recordId) } : {}));
                    add("source:" + group.group, group.label || group.group, group.icon, rows, palette.LIMIT, group.moreUrl);
                });
                if (lead.length) addRemote(true);
                if (query.mode === "all") {
                    add("screens", screensLabel, "sym_o_web", palette.rank(given.screens, text), palette.LIMIT);
                    add("savedFinds", findsLabel, "sym_o_saved_search", palette.rank(given.savedFinds, text), palette.LIMIT);
                    add("actions", actionsLabel, "sym_o_bolt", palette.rank(given.actions, text), palette.LIMIT);
                }
                addRemote(false);
            }
            // the last group: Ask Assist the text (given.ask: Assist is there for this user), alone after ?
            if (given.ask && text && (query.mode === "all" || query.mode === "ask")) {
                const asked = text.length > 80 ? text.slice(0, 79) + "…" : text;
                // the agent's name as the user knows it (their own name for Assist, docs/ai/Assist.md) in place of {name}
                const name = given.assistName || labels.assist || "Assist";
                const ask = (labels.askAssist || "Ask {name}").split("{name}").join(name);
                out.push({ key: "ask", label: labels.assist || "Assist", icon: "sym_o_auto_awesome",
                    rows: [{ ask: true, text, title: ask + " ‘" + asked + "’", icon: "sym_o_auto_awesome" }] });
            }
            let index = 0;
            out.forEach((group) => group.rows.forEach((row) => { row.index = index; index += 1; }));
            return out;
        },
        rows(groups) { return [].concat(...(groups || []).map((group) => group.rows)); },
        // The lead groups of the current app (palette.groups input.lead): the groups of its palette sources with a prefix,
        // which are its switchers (Comms' Chat rooms), from the shell data's app of that name.
        leadGroups(apps, appName) {
            const app = (apps || []).find((one) => one && one.name === appName);
            const out = [];
            ((app && app.providers && app.providers.paletteSources) || []).forEach((source) => {
                if (source && source.prefix && source.group && out.indexOf(source.group) < 0) out.push(source.group);
            });
            return out;
        },
        // Actions of the client's own (the terminal's, Terminal-Fancy §9.6): rows with run(), not a url, by source. A source
        // registers its rows again to change them, and a function gives them anew each time the palette asks.
        client: (root.Vue && root.Vue.reactive ? root.Vue.reactive({}) : {}),
        registerActions(source, rows) {
            palette.client[source] = rows;
            return () => { delete palette.client[source]; };
        },
        clientActions() {
            const out = [];
            Object.keys(palette.client).forEach((source) => {
                const given = palette.client[source];
                const rows = typeof given === "function" ? given() : given;
                (rows || []).forEach((row) => { if (row && typeof row.run === "function") out.push(Object.assign({ icon: "sym_o_bolt" }, row)); });
            });
            return out;
        }
    };
    moqui.shellPalette = palette;

    // The key map of the suite shell (design-drawers-commons §1.7), tested under Node. Bindings are registered by scope: the
    // shell's under "global", a screen's or a .qvue component's with registerScope(scope, bindings), which returns the
    // function that takes them back. A binding is { keys, label, run(event), action, when(), notInEditor }: keys like "Mod+K"
    // (Ctrl, or Cmd on a Mac), "Ctrl+Shift+A", "Esc", "?" or the chord "g c" (g, then c within 1.5 s); run returns false
    // when it did not use the key; when() says whether it is on now; notInEditor leaves the key to a rich-text editor
    // (contenteditable, but not the CodeMirror code editor, whose Ctrl+K is free and would open the browser's search). The
    // latest scope is tried first and "global" last. A text input, select or editable element keeps the single keys it
    // types (a key with no Ctrl, Alt or Cmd). The KEYMAP user preference changes a binding's keys: JSON {scope: {id: keys}},
    // where the id is the binding's action, else its keys as registered.
    // The screen's own keys come last, in the scope "screen" (docs/ui/Qvt-Client.md, Keys): each element the screen macros
    // gave a data-shortcut (a link, a dialog's button or a submit with a shortcut attribute) in the open dialog or menu, else
    // in the page outside them, that is shown and enabled, the first of each key. A key is pressed as a click on its element.
    // It is tried only when no registered binding used the key or started a chord with it, so a shell, app or component key
    // always keeps what it does; and never while focus is in a text field.
    const KEY_NAMES = { esc: "escape", escape: "escape", enter: "enter", return: "enter", space: " ", spacebar: " ", tab: "tab", up: "arrowup",
        down: "arrowdown", left: "arrowleft", right: "arrowright", del: "delete", delete: "delete", backspace: "backspace", plus: "+" };
    const MODIFIER_KEYS = ["shift", "control", "alt", "meta", "os", "altgraph"];
    const keymap = {
        scopes: [],
        overrides: {},
        pending: null,
        CHORD_MS: 1500,
        isMac: false,
        // The document whose data-shortcut elements are the screen's keys; none (as under Node) has none.
        screenDoc: null,
        // A function that, when it answers true, keeps the single typed keys from running (the shell: while a dialog is open).
        typedBlocked: null,
        // The steps of a key text: each { key, ctrl, alt, shift, meta, mod }, key in lower case as KeyboardEvent.key has it.
        parse(text) {
            return String(text || "").trim().split(/\s+/).filter((part) => part.length).map((part) => {
                let key = part;
                let modifiers = [];
                if (part.length > 1 && part.endsWith("++")) { key = "+"; modifiers = part.slice(0, -2).split("+"); }
                else if (part !== "+" && part.indexOf("+") > 0) { const pieces = part.split("+"); key = pieces.pop(); modifiers = pieces; }
                const step = { key: "", ctrl: false, alt: false, shift: false, meta: false, mod: false };
                modifiers.forEach((name) => {
                    const lower = name.toLowerCase();
                    if (lower === "ctrl" || lower === "control") step.ctrl = true;
                    else if (lower === "alt" || lower === "option") step.alt = true;
                    else if (lower === "shift") step.shift = true;
                    else if (lower === "meta" || lower === "cmd" || lower === "command") step.meta = true;
                    else if (lower === "mod") step.mod = true;
                });
                const lower = key.toLowerCase();
                step.key = KEY_NAMES[lower] || lower;
                return step;
            });
        },
        // Whether a keydown event is the step. Mod is Ctrl or Cmd. A letter typed alone (no Ctrl, Alt or Cmd) with Caps Lock
        // off is the character typed (KeyboardEvent.key), so a key event of "B" with no Shift (an automation's) is B (Shift+b
        // in a key text, a capital shortcut); with Caps Lock on, the letter and the Shift key decide, so Caps Lock changes
        // no key (g is still g, b still b). With Ctrl, Alt or Cmd, and for a named key, Shift is the Shift key. Other
        // printable characters (? !) are what the keyboard types with or without it.
        matches(step, event) {
            if (!step || !event || String(event.key || "").toLowerCase() !== step.key) return false;
            if (step.mod) { if (!(event.ctrlKey || event.metaKey)) return false; }
            else if (!!event.ctrlKey !== step.ctrl || !!event.metaKey !== step.meta) return false;
            if (!!event.altKey !== step.alt) return false;
            // a letter of any script has a case, which Shift picks
            const letter = step.key.length === 1 && step.key.toUpperCase() !== step.key.toLowerCase();
            const capsLock = !!(event.getModifierState && event.getModifierState("CapsLock"));
            if (letter && keymap.isTyped(step) && !capsLock) return String(event.key) === (step.shift ? step.key.toUpperCase() : step.key);
            if ((letter || step.key.length > 1) && !!event.shiftKey !== step.shift) return false;
            return true;
        },
        sameStep(left, right) {
            return left.key === right.key && left.ctrl === right.ctrl && left.alt === right.alt && left.shift === right.shift && left.meta === right.meta && left.mod === right.mod;
        },
        // a key a text input types: one character with no Ctrl, Alt, Cmd or Mod
        isTyped(step) { return step.key.length === 1 && !step.ctrl && !step.alt && !step.meta && !step.mod; },
        isEditable(target) {
            if (!target) return false;
            if (target.isContentEditable) return true;
            return !!(target.closest && target.closest("[contenteditable]:not([contenteditable=false])"));
        },
        // an editable element of a rich-text editor, which keeps the notInEditor keys; the code editor (CodeMirror's
        // .cm-editor, contenteditable too) does not
        isRichText(target) { return keymap.isEditable(target) && !(target.closest && target.closest(".cm-editor")); },
        // a text input, a text area, a select or an editable element
        isText(target) {
            if (!target) return false;
            if (keymap.isEditable(target)) return true;
            const tag = String(target.tagName || "").toUpperCase();
            if (tag === "TEXTAREA" || tag === "SELECT") return true;
            if (tag !== "INPUT") return false;
            const type = String(target.type || "text").toLowerCase();
            return ["button", "checkbox", "radio", "submit", "reset", "image", "file", "range", "color"].indexOf(type) < 0;
        },
        registerScope(scope, bindings) {
            const entry = { scope: String(scope || "global"), bindings: (bindings || []).filter((binding) => binding && binding.keys) };
            keymap.scopes.push(entry);
            return () => {
                const index = keymap.scopes.indexOf(entry);
                if (index >= 0) keymap.scopes.splice(index, 1);
            };
        },
        // The KEYMAP preference: JSON text or a map of scope to {id: keys}. A value that is not one is ignored and answered false.
        setOverrides(value) {
            let map = value;
            if (typeof value === "string") {
                if (!value.trim()) { keymap.overrides = {}; return true; }
                try { map = JSON.parse(value); } catch (err) { keymap.overrides = {}; return false; }
            }
            if (!moqui.isPlainObject(map)) { keymap.overrides = {}; return value === null || value === undefined; }
            const out = {};
            Object.keys(map).forEach((scope) => {
                if (!moqui.isPlainObject(map[scope])) return;
                out[scope] = {};
                Object.keys(map[scope]).forEach((id) => { if (typeof map[scope][id] === "string" && map[scope][id].trim()) out[scope][id] = map[scope][id].trim(); });
            });
            keymap.overrides = out;
            return true;
        },
        idOf(binding) { return binding.action || binding.keys; },
        keysOf(scope, binding) {
            const own = keymap.overrides[scope];
            const id = keymap.idOf(binding);
            return own && own[id] ? own[id] : binding.keys;
        },
        // The bindings on now, in the order they are tried: the other scopes, latest first, then global.
        active() {
            const ordered = keymap.scopes.filter((entry) => entry.scope !== "global").reverse()
                .concat(keymap.scopes.filter((entry) => entry.scope === "global"));
            const out = [];
            ordered.forEach((entry) => entry.bindings.forEach((binding) => {
                if (binding.when && !binding.when()) return;
                const keys = keymap.keysOf(entry.scope, binding);
                out.push({ scope: entry.scope, binding, keys, steps: keymap.parse(keys) });
            }));
            return out;
        },
        // Whether a character is a capital letter (A, É): one with a lower case of its own.
        isCapital(key) { return key !== key.toLowerCase() && key === key.toUpperCase(); },
        // The keys of a data-shortcut: a capital letter is the letter with Shift.
        shortcutKeys(key) { return keymap.isCapital(key) ? "Shift+" + key.toLowerCase() : key; },
        // The aria-keyshortcuts of a key, as ScreenQvt.js writes it: Shift+R for R.
        shortcutAria(key) { return keymap.isCapital(key) ? "Shift+" + key : key; },
        // The name of a data-shortcut element: its text without its icons and key hint, else its aria-label or title.
        shortcutLabel(el) {
            const copy = el.cloneNode(true);
            if (copy.querySelectorAll) Array.from(copy.querySelectorAll(".q-icon, .material-icons, .m-shortcut, i, .q-tooltip")).forEach((part) => part.remove());
            const text = String(copy.textContent || "").replace(/\s+/g, " ").trim();
            return text || el.getAttribute("aria-label") || el.getAttribute("title") || el.getAttribute("data-shortcut");
        },
        // The screen's keys on now (see above), as bindings of the scope "screen". With menus false an open menu is not a
        // layer (the ? list, which a menu still closing must not empty).
        screenBindings(menus) {
            const doc = keymap.screenDoc;
            if (!doc || !doc.querySelectorAll) return [];
            const layer = menus === false ? ".q-dialog" : ".q-dialog, .q-menu";
            const layers = doc.querySelectorAll(layer);
            const top = layers.length ? layers[layers.length - 1] : null;
            const seen = {};
            const out = [];
            Array.from((top || doc).querySelectorAll("[data-shortcut]")).forEach((el) => {
                if (el.closest && el.closest(".q-dialog, .q-menu") !== top) return;
                if (el.disabled || el.getAttribute("aria-disabled") === "true" || (el.closest && el.closest("[disabled], .disabled"))) return;
                if (el.getClientRects && !el.getClientRects().length) return;
                const key = el.getAttribute("data-shortcut");
                if (!key || Array.from(key).length !== 1 || seen[key]) return;
                seen[key] = true;
                out.push({ keys: keymap.shortcutKeys(key), label: keymap.shortcutLabel(el), run: () => { el.click(); return true; } });
            });
            return out;
        },
        // The keys as the help overlay shows them: Mod as Ctrl, or ⌘ on a Mac.
        format(keys) {
            return String(keys || "").trim().split(/\s+/).map((part) => part.replace(/\bMod\b/g, keymap.isMac ? "⌘" : "Ctrl")
                .replace(/\bEsc(ape)?\b/gi, "Esc")).join(" ");
        },
        // What the ? overlay lists: each active binding with a label, the keys formatted, once per scope and keys; then the screen's
        // keys that no active binding takes or starts a chord with.
        describe() {
            const seen = {};
            const active = keymap.active();
            const firsts = active.map((entry) => entry.steps[0]).filter(Boolean);
            const screen = keymap.screenBindings(false).map((binding) => ({ scope: "screen", binding, keys: binding.keys, steps: keymap.parse(binding.keys) }))
                .filter((entry) => !firsts.some((step) => keymap.sameStep(step, entry.steps[0])));
            const described = active.concat(screen).filter((entry) => entry.binding.label).filter((entry) => {
                const key = entry.scope + "\u0001" + entry.keys;
                if (seen[key]) return false;
                seen[key] = true;
                return true;
            }).map((entry) => ({ scope: entry.scope, keys: keymap.format(entry.keys), label: entry.binding.label }));
            // a list's row keys (moqui.listKeys), while the page shows a list that has them
            const vm = rootVm();
            if (!listKeys.onPage(keymap.screenDoc)) return described;
            return described.concat(listKeys.describe(vm && vm.labels).map((entry) => ({ scope: "list", keys: entry.keys, label: entry.label })));
        },
        // Handle a keydown event: run the binding the key completes, or keep it as the start of a chord. True when the key
        // was used, and then its default is prevented.
        handle(event, now) {
            if (!event || event.isComposing || event.defaultPrevented) return false;
            const at = now === undefined ? Date.now() : now;
            if (MODIFIER_KEYS.indexOf(String(event.key || "").toLowerCase()) >= 0) return false;
            const inText = keymap.isText(event.target);
            const inEditor = keymap.isRichText(event.target);
            const typedBlocked = keymap.typedBlocked ? !!keymap.typedBlocked() : false;
            const pending = keymap.pending && at - keymap.pending.time <= keymap.CHORD_MS ? keymap.pending.steps : [];
            keymap.pending = null;
            const used = () => { if (event.preventDefault) event.preventDefault(); return true; };
            const attempt = (prefix) => {
                let started = null;
                const entries = keymap.active();
                for (let i = 0; i < entries.length; i++) {
                    const entry = entries[i];
                    const steps = entry.steps;
                    if (steps.length <= prefix.length || !prefix.every((step, index) => keymap.sameStep(step, steps[index]))) continue;
                    const step = steps[prefix.length];
                    if (!keymap.matches(step, event)) continue;
                    // an earlier key of a chord was typed already, so only the first key is kept by a text input
                    if (keymap.isTyped(step) && prefix.length === 0 && (inText || typedBlocked)) continue;
                    if (inEditor && entry.binding.notInEditor) continue;
                    if (steps.length === prefix.length + 1) {
                        if (entry.binding.run && entry.binding.run(event) !== false) return "ran";
                    } else if (!started) started = prefix.concat([step]);
                }
                if (started) {
                    keymap.pending = { steps: started, time: at };
                    return "started";
                }
                return null;
            };
            if (pending.length && attempt(pending)) return used();
            if (attempt([])) return used();
            // the screen's own keys, last: one key, never in a text field (a dialog's keys are its own, so typedBlocked does not apply),
            // but the one a focus-field put the cursor in as the page was drawn, while it is empty and untouched (formFocus.placed)
            if ((inText && !formFocus.placed(event.target)) || inEditor) return false;
            const screen = keymap.screenBindings().find((binding) => keymap.matches(keymap.parse(binding.keys)[0], event));
            if (screen && screen.run(event) !== false) return used();
            // a list's row keys, last: only on a focused list row (moqui.listKeys)
            const vm = rootVm();
            return listKeys.handle(event, (vm && vm.currentLinkPath) || (root.location && root.location.pathname) || "") ? used() : false;
        }
    };
    moqui.keymap = keymap;

    // Next and previous record over the list a record was opened from, on [ and ] (plans/archive/MR-Upgrade-Framework.md F5; docs/ui/Qvt-Client.md,
    // Keys). A click on a link in a list row (a div table's .tbody .tr) keeps, for this tab (sessionStorage), the walk of that list: the
    // links at the same place (column and link) in every row of the page shown, the ones to the same screen as the link clicked, in the
    // list's order, with the list's count and page (the table's data-count, data-page-index and data-page-size) for "3 of 212". While the
    // screen shown is one of those links (its path, or a subscreen of it, with the link's parameters), the shell shows where it is and [
    // and ] open the one before and after it, on the same subscreen. The walk is the page the list showed: past its first or last row the
    // list's next page is not asked for. When it keeps fewer links than the page has rows (a column whose rows link different screens),
    // "n of m" counts the links kept, not the list. Going to a screen that is neither in the walk nor the list as it was (another screen,
    // or the list filtered, sorted or paged) drops it, and so does a sign-out.
    const recordWalk = {
        KEY: "moqui.recordWalk",
        rowsOf(table) {
            return Array.from(table.querySelectorAll(".tbody .tr")).filter((row) => row.closest(".table") === table &&
                !(row.matches && row.matches(".first, .second, .last, .sub-rows, .sub-header, .form-list-sub-row, .m-total-row")));
        },
        cellsOf(row) { return Array.from(row.querySelectorAll(".td")).filter((cell) => cell.closest(".tr") === row); },
        linksOf(cell) { return Array.from(cell.querySelectorAll("a[href]")).filter((link) => link.closest(".td") === cell); },
        pathOf(href) { return moqui.parseHref(String(href || "")).path.replace(/\/+$/, ""); },
        // The walk of the list a link of a row is in, here the list screen's url (path and parameters): null when the link is not in a
        // list row, goes outside the app (another host) or to the list's own screen (a filter), or is the only one kept.
        fromLink(link, here) {
            if (!link || !link.closest || !link.getAttribute) return null;
            const href = link.getAttribute("href") || "";
            if (!href || href.charAt(0) !== "/" || href.charAt(1) === "/") return null;
            const row = link.closest(".tr");
            const table = row && row.closest(".table");
            const cell = link.closest(".td");
            if (!table || !cell || recordWalk.rowsOf(table).indexOf(row) < 0) return null;
            const column = recordWalk.cellsOf(row).indexOf(cell);
            const place = recordWalk.linksOf(cell).indexOf(link);
            const target = recordWalk.pathOf(href);
            if (column < 0 || place < 0 || target === recordWalk.pathOf(here)) return null;
            const links = [];
            let at = -1;
            recordWalk.rowsOf(table).forEach((other) => {
                const otherCell = recordWalk.cellsOf(other)[column];
                const otherLink = otherCell ? recordWalk.linksOf(otherCell)[place] : null;
                const otherHref = otherLink ? otherLink.getAttribute("href") : "";
                if (!otherHref || recordWalk.pathOf(otherHref) !== target) return;
                if (otherLink === link) at = links.length;
                links.push(otherHref);
            });
            if (at < 0 || links.length < 2) return null;
            // every row of the page kept: its place in the whole list; else in the links kept
            if (links.length < recordWalk.rowsOf(table).length) return { list: String(here || ""), links, at, offset: 0, total: links.length };
            const number = (name) => {
                const text = table.getAttribute(name);
                const value = text === null || text === "" ? NaN : Number(text);
                return Number.isFinite(value) && value >= 0 ? value : null;
            };
            return recordWalk.ofLinks(links, at, recordWalk.listOf(table, here), number("data-count"), number("data-page-index"), number("data-page-size"));
        },
        // The url of the list a table shows: here, the page's url, with the list's own query of an in-place sort or find over it
        // (data-list-query, which m-static-form-list writes)
        listOf(table, here) {
            const own = table && table.getAttribute ? table.getAttribute("data-list-query") : null;
            if (!own) return String(here || "");
            const at = moqui.parseHref(String(here || ""));
            const query = Object.assign({}, at.query, moqui.parseHref("?" + own).query);
            delete query.pageIndex;
            return at.path + (Object.keys(query).length ? "?" + moqui.objToSearch(query) : "");
        },
        // The walk of every row's link of a page of a list (here the list's url, with the list's count, page index and size when
        // it has them), at the link at: its place in the whole list, and the page and size by which the pages before and after
        // are asked for (round 2).
        ofLinks(links, at, here, count, pageIndex, pageSize) {
            const offset = pageIndex !== null && pageSize ? pageIndex * pageSize : 0;
            const total = count !== null && count >= offset + links.length ? count : offset + links.length;
            const paged = pageIndex !== null && pageSize ? { page: pageIndex, size: pageSize } : {};
            return Object.assign({ list: String(here || ""), links, at, offset, total }, paged);
        },
        // The list's page before (delta -1) or after (1) to ask for: its url in the terminal's render (renderMode=tui, the rows as
        // JSON, which the shell reads without drawing the screen), loaded at loadPath; null when the walk is not of a whole page or
        // the list ends there.
        otherPage(walk, delta, loadPath) {
            if (!walk || !walk.size || !walk.list) return null;
            if (delta < 0 ? walk.offset === 0 : walk.offset + walk.links.length >= walk.total) return null;
            const page = (Number(walk.page) || 0) + (delta < 0 ? -1 : 1);
            const list = moqui.parseHref(walk.list);
            const query = Object.assign({}, list.query, { pageIndex: String(page) });
            return { page, list: list.path + "?" + moqui.objToSearch(query),
                url: (loadPath ? loadPath(list.path) : list.path) + "?" + moqui.objToSearch(Object.assign({}, query, { renderMode: "tui" })) };
        },
        // The walk of another page of the list from its terminal model (the answer to otherPage's url): each row's first link to the
        // screen of target (the walk's links), at the page's first (delta 1) or last (-1); toLink makes a model's /apps link the
        // page's. null when the page asked for is not the one answered or opens no such record.
        fromModel(model, target, delta, asked, toLink) {
            const lists = [];
            const visit = (nodes) => (Array.isArray(nodes) ? nodes : []).forEach((node) => {
                if (!node || typeof node !== "object") return;
                if (node.t === "formList") lists.push(node);
                visit(node.c);
            });
            visit(model && model.c);
            const path = recordWalk.pathOf(target);
            const linkOf = (cell) => {
                if (Array.isArray(cell)) { for (const one of cell) { const found = linkOf(one); if (found) return found; } return null; }
                if (!cell || cell.t !== "link" || !cell.url) return null;
                const href = toLink ? toLink(cell.url) : cell.url;
                return recordWalk.pathOf(href) === path ? href : null;
            };
            for (const list of lists) {
                const paging = list.paging || {};
                if (Number(paging.index) !== asked.page) continue;
                const links = (list.rows || []).filter((row) => !row.total).map((row) => (row.cells || []).map(linkOf).find(Boolean)).filter(Boolean);
                if (!links.length) continue;
                const at = delta < 0 ? links.length - 1 : 0;
                const count = Number.isFinite(Number(paging.count)) ? Number(paging.count) : null;
                return recordWalk.ofLinks(links, at, asked.list, count, asked.page, Number(paging.size) || null);
            }
            return null;
        },
        // Where the screen at path with parameters is in the walk: the index of its link, the one the walk is at first; -1 for none.
        where(walk, path, parameters) {
            if (!walk || !Array.isArray(walk.links) || !walk.links.length) return -1;
            const here = recordWalk.pathOf(path);
            const params = parameters || {};
            const matches = (href) => {
                const info = moqui.parseHref(href);
                const target = recordWalk.pathOf(info.path);
                if (here !== target && here.indexOf(target + "/") !== 0) return false;
                return Object.keys(info.query).every((name) => String(params[name] === undefined ? "" : params[name]) === String(info.query[name]));
            };
            const at = Number(walk.at);
            if (at >= 0 && at < walk.links.length && matches(walk.links[at])) return at;
            return walk.links.findIndex(matches);
        },
        // The parameters a list writes into its own url as it is used (replaceState), which do not change its rows: the peeked row and
        // the tree's level.
        CLIENT_STATE: ["peekId", "treeLevel"],
        // Whether the walk no longer holds for the screen at path with parameters: neither in it nor its list as it was (its
        // client-state parameters aside).
        stale(walk, path, parameters) {
            if (!walk) return false;
            if (recordWalk.where(walk, path, parameters) >= 0) return false;
            const list = moqui.parseHref(String(walk.list || ""));
            const search = (obj) => moqui.objToSearch(Object.keys(obj || {}).filter((name) => recordWalk.CLIENT_STATE.indexOf(name) < 0).sort()
                .reduce((out, name) => { out[name] = obj[name]; return out; }, {}));
            return !(recordWalk.pathOf(list.path) === recordWalk.pathOf(path) && search(list.query) === search(parameters));
        },
        // The url of the record delta from the one at index, on the same subscreen as path; null past the walk's ends.
        target(walk, index, delta, path) {
            const next = index + delta;
            if (!walk || index < 0 || next < 0 || next >= walk.links.length) return null;
            return recordWalk.onSubscreen(walk.links[index], walk.links[next], path);
        },
        // The url of the record toHref on the subscreen of fromHref's record that path is on.
        onSubscreen(fromHref, toHref, path) {
            const from = recordWalk.pathOf(fromHref);
            const to = moqui.parseHref(toHref);
            const here = recordWalk.pathOf(path);
            const rest = here.indexOf(from + "/") === 0 ? here.slice(from.length) : "";
            return recordWalk.pathOf(to.path) + rest + (to.search ? "?" + to.search : "");
        },
        // "3 of 212": the record's place in the whole list, and the list's count.
        text(walk, index, pattern) {
            return String(pattern || "{n} of {total}").replace("{n}", String((Number(walk.offset) || 0) + index + 1)).replace("{total}", String(walk.total));
        },
        load(storage) {
            try {
                const walk = JSON.parse((storage || root.sessionStorage).getItem(recordWalk.KEY) || "null");
                return walk && Array.isArray(walk.links) ? walk : null;
            } catch (err) { return null; }
        },
        save(walk, storage) {
            try {
                const store = storage || root.sessionStorage;
                if (walk) store.setItem(recordWalk.KEY, JSON.stringify(walk));
                else store.removeItem(recordWalk.KEY);
            } catch (err) { /* no storage: the walk lasts until the page goes */ }
        }
    };
    moqui.recordWalk = recordWalk;
    // a sign-out forgets the list the tab walked (sessionStorage outlives it); the next page load starts with none
    moqui.beforeLogoutHooks.add(() => {
        recordWalk.save(null);
        if (rootVm() && "recordWalk" in rootVm()) rootVm().recordWalk = null;
    });

    // The row keys of a list (plans/archive/MR-Upgrade-Framework.md F3; docs/ui/Qvt-Client.md, Keys), as the terminal has them. The rows of
    // a form-list (a div table's .tbody .tr, but not a special, sub or total row, nor a tree's) are focusable with a roving tabindex,
    // which the screen macros and the list components write: the first row 0, the others -1, so Tab reaches a list once and lands on
    // its current row, and a click on a row focuses it. Roving tabindex rather than aria-activedescendant: the focus is on the row
    // itself, so the browser scrolls it into view, :focus-visible draws its ring, a screen reader reads it, and Tab goes on into its
    // links and fields; the div tables have no grid roles for an active descendant, and their Quasar controls take the focus
    // themselves. The tree view (m-list-tree) keeps its own treegrid keys.
    // While a row itself has the focus (never a field or a control in it): Up and Down or k and j move, Home and End go to the first
    // and last row, Enter opens the row (the link of the list's row-open-field, else its first link to another screen, else its first
    // link; a row with no link but fields edits), e edits it (its first field, else its first dialog: the edit dialog a row carries),
    // Space selects it (row-selection), f goes to the list's find (its header find fields, else the Find Options dialog). The keys
    // are tried last of all (moqui.keymap.handle), after every registered binding and the screen's own keys, so they never shadow a
    // key of the shell, an app, a component, a screen's shortcut or [ and ]. Moving fires m-row-current on the row, which the peek
    // pane follows (m-list-views).
    const listKeys = {
        SKIP: ".first, .second, .last, .sub-rows, .sub-header, .form-list-sub-row, .m-total-row, .m-tree-row",
        // The row a keydown or a focus is on: the target itself when it is a list row, else null.
        rowOf(target) {
            if (!target || !target.matches || !target.matches(".tbody .tr[tabindex]") || target.matches(listKeys.SKIP)) return null;
            return target.closest(".table") ? target : null;
        },
        rowsOf(row) {
            const table = row && row.closest ? row.closest(".table") : null;
            return table ? recordWalk.rowsOf(table).filter((other) => other.hasAttribute("tabindex") && !other.matches(listKeys.SKIP)) : [];
        },
        // The row the list's Tab goes to: tabindex 0 on it, -1 on the list's other rows, and in a grid (role="grid", the macros')
        // aria-selected true on it alone, the row the keys act on; in a grid whose rows are selected by their check boxes
        // (aria-multiselectable, an m-form-list with selection) aria-selected is the check and the keys' row is aria-current.
        // Its keys are described to a screen reader (aria-describedby, the hidden hint).
        mark(rows, current) {
            rows.forEach((other) => {
                other.setAttribute("tabindex", other === current ? "0" : "-1");
                const grid = other.closest && other.closest('[role="grid"]');
                if (!grid) return;
                if (grid.getAttribute("aria-multiselectable") !== "true") other.setAttribute("aria-selected", other === current ? "true" : "false");
                else if (other === current) other.setAttribute("aria-current", "true");
                else other.removeAttribute("aria-current");
            });
        },
        // The cells of a grid's rows under el that have no role of their own (an m-form-list's, which are a .qvue's slots): a
        // th, or any cell of the head's row, a columnheader, else a gridcell. Only an element child of a row: a slot's text
        // stays as it is.
        cellRoles(el) {
            if (!el || !el.querySelectorAll) return;
            Array.from(el.querySelectorAll('[role="grid"] [role="row"]')).forEach((row) => Array.from(row.children).forEach((cell) => {
                if (cell.hasAttribute("role")) return;
                cell.setAttribute("role", cell.classList.contains("th") || !!cell.closest(".thead") ? "columnheader" : "gridcell");
            }));
        },
        rove(row) {
            if (!listKeys.rowOf(row)) return;
            listKeys.mark(listKeys.rowsOf(row), row);
            const hint = listKeys.hint(row.ownerDocument);
            if (hint) row.setAttribute("aria-describedby", hint.id);
        },
        // Exactly one row of each list under el with tabindex 0, after a list component drew its rows again (a sort, a page, a
        // fetch: rows keyed by their index keep the tabindex the keys set, and a shorter list may have lost the row that had 0):
        // the focused row, else the first that has 0, else the first.
        settle(el) {
            if (!el || !el.querySelectorAll) return;
            const doc = el.ownerDocument;
            Array.from(el.querySelectorAll(".table")).forEach((table) => {
                const rows = recordWalk.rowsOf(table).filter((row) => row.hasAttribute("tabindex") && !row.matches(listKeys.SKIP));
                if (!rows.length || rows.filter((row) => row.getAttribute("tabindex") === "0").length === 1) return;
                const pick = rows.find((row) => doc && row === doc.activeElement) || rows.find((row) => row.getAttribute("tabindex") === "0") || rows[0];
                listKeys.mark(rows, pick);
            });
        },
        // The hidden text a focused row is described by: its keys, in the shell's words.
        HINT_ID: "m-list-row-keys",
        hint(doc) {
            if (!doc || !doc.getElementById || !doc.body) return null;
            let el = doc.getElementById(listKeys.HINT_ID);
            if (el) return el;
            const vm = rootVm();
            el = doc.createElement("span");
            el.id = listKeys.HINT_ID;
            el.hidden = true;
            el.textContent = (vm && vm.labels && vm.labels.listKeysHint) || "Up and Down move between rows, Enter opens, e edits, Space selects, f finds";
            doc.body.appendChild(el);
            return el;
        },
        // Focus a row (the list's current row from now on) and say so with m-row-current, which bubbles.
        focus(row) {
            if (!row) return false;
            listKeys.rove(row);
            if (row.focus) row.focus();
            if (row.dispatchEvent && root.CustomEvent) row.dispatchEvent(new root.CustomEvent("m-row-current", { bubbles: true }));
            return true;
        },
        shown(el) { return !!el && !(el.getClientRects && !el.getClientRects().length); },
        // the elements of the row, not those of a list nested in one of its cells
        own(row, selector) { return Array.from(row.querySelectorAll(selector)).filter((el) => el.closest(".tr") === row); },
        // The link Enter follows, as the terminal picks it (docs/ui/TUI.md, Enter): the row-open-field's (data-row-open: its link,
        // else the button of a link that posts, a hidden-form-link, whose confirmation still asks), else the first link to another
        // screen than here, else the first link. A link to here or under it (a transition of this screen) is not another screen.
        openLink(row, here) {
            const links = listKeys.own(row, "a[href]").filter((link) => {
                const href = link.getAttribute("href") || "";
                return href && href.charAt(0) !== "#" && href.indexOf("javascript:") !== 0;
            });
            const cell = listKeys.own(row, "[data-row-open]")[0];
            if (cell) {
                const named = links.find((link) => cell.contains(link)) ||
                    Array.from(cell.querySelectorAll("button, [role=button]")).find((el) => !el.disabled && listKeys.shown(el));
                if (named) return named;
            }
            const path = recordWalk.pathOf(here);
            const elsewhere = (link) => {
                const target = recordWalk.pathOf(link.getAttribute("href"));
                return target !== path && target.indexOf(path + "/") !== 0;
            };
            return links.find(elsewhere) || links[0] || null;
        },
        // The fields of the row a user types in (a list with a transition edits its rows in place): enabled, not read only, shown.
        fieldsOf(row) {
            return listKeys.own(row, "input, textarea, select, .q-field__native[tabindex]").filter((el) => {
                const type = String(el.type || "").toLowerCase();
                if (["hidden", "checkbox", "radio", "submit", "button", "reset", "image"].indexOf(type) >= 0) return false;
                if (el.disabled || el.readOnly || el.getAttribute("aria-disabled") === "true" || el.getAttribute("aria-readonly") === "true") return false;
                return listKeys.shown(el);
            });
        },
        // An edit action by its name: a dialog id or a text with the word edit or update (EditDialog, Edit_3, "Edit", "Update item";
        // not Credit).
        isEditName(text) { return /\b(edit|update)\b/i.test(String(text || "").replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[_\-.]/g, " ")); },
        editLike(el) { return listKeys.isEditName(el.getAttribute("data-dialog-id")) || listKeys.isEditName(String(el.textContent || "").trim()); },
        // e: the row's first field (a list with a transition edits in place); else its edit dialog, else its edit link (editLike);
        // else the opener of its first dialog (m-container-dialog, m-dynamic-dialog: data-dialog-id)
        edit(row) {
            const field = listKeys.fieldsOf(row)[0];
            if (field) { field.focus(); return true; }
            const openers = listKeys.own(row, "[data-dialog-id]").filter(listKeys.shown);
            const opener = openers.find(listKeys.editLike) || listKeys.own(row, "a[href]").filter(listKeys.shown).find(listKeys.editLike) || openers[0];
            if (opener) { opener.click(); return true; }
            return false;
        },
        // Enter: the open link, else the edit; with neither a message says so (the terminal's "Nothing to open on this row")
        open(row, here) {
            const link = listKeys.openLink(row, here);
            if (link) { link.click(); return true; }
            if (listKeys.edit(row)) return true;
            const vm = rootVm();
            addNotify((vm && vm.labels && vm.labels.listNothingToOpen) || "Nothing to open on this row", "info");
            return true;
        },
        // Space: the row's selection check box (row-selection)
        select(row) {
            const box = listKeys.own(row, ".q-checkbox").find((el) => listKeys.shown(el) && el.getAttribute("aria-disabled") !== "true");
            if (!box) return false;
            box.click();
            // the click focuses the check box, where the Space's keyup would toggle it back (Quasar's own key): the row keeps the focus
            if (row.focus) row.focus({ preventScroll: true });
            return true;
        },
        // f: the first find field in the list's head, else the button of its Find Options dialog (the m-container-dialog <list>_hdialog)
        find(row) {
            const table = row.closest(".table");
            if (!table) return false;
            const head = Array.from(table.querySelectorAll(".thead input, .thead textarea, .thead .q-field__native[tabindex]")).filter((el) => {
                const type = String(el.type || "").toLowerCase();
                return el.closest(".table") === table && ["hidden", "checkbox", "radio", "submit", "button"].indexOf(type) < 0 && !el.disabled && listKeys.shown(el);
            })[0];
            if (head) { head.focus(); return true; }
            const box = table.closest(".q-table__container") || table.parentElement;
            const id = table.id && /_table$/.test(table.id) ? table.id.slice(0, -"_table".length) + "_hdialog" : "";
            const opener = box ? Array.from(box.querySelectorAll("[data-dialog-id]")).find((el) => (id ? el.getAttribute("data-dialog-id") === id : /_hdialog$/.test(el.getAttribute("data-dialog-id") || ""))) : null;
            if (opener && listKeys.shown(opener)) { opener.click(); return true; }
            return false;
        },
        // A keydown on a focused row: true when a row key used it. here is the path of the screen shown (for the open link).
        handle(event, here) {
            const row = listKeys.rowOf(event && event.target);
            if (!row || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return false;
            // Caps Lock changes no key (moqui.keymap.matches): J is j
            const capsLock = !!(event.getModifierState && event.getModifierState("CapsLock"));
            const key = capsLock && String(event.key || "").length === 1 ? String(event.key).toLowerCase() : event.key;
            const rows = listKeys.rowsOf(row);
            const at = rows.indexOf(row);
            const go = (index) => (index >= 0 && index < rows.length && index !== at ? listKeys.focus(rows[index]) : false);
            if (key === "ArrowDown" || key === "j") return go(at + 1);
            if (key === "ArrowUp" || key === "k") return go(at - 1);
            if (key === "Home") return go(0);
            if (key === "End") return go(rows.length - 1);
            if (key === "Enter") return listKeys.open(row, here);
            if (key === "e") return listKeys.edit(row);
            if (key === " " || key === "Spacebar") return listKeys.select(row);
            if (key === "f") return listKeys.find(row);
            return false;
        },
        // Whether the page has a list with row keys (outside a dialog, or in the open one): the ? list shows them then.
        onPage(doc) {
            if (!doc || !doc.querySelectorAll) return false;
            const layers = doc.querySelectorAll(".q-dialog");
            const top = layers.length ? layers[layers.length - 1] : null;
            return Array.from((top || doc).querySelectorAll(".tbody .tr[tabindex]")).some((row) => !!listKeys.rowOf(row) && (row.closest(".q-dialog") || null) === top);
        },
        // The keys as the ? list shows them, under labels (the shell's): [{keys, label}]
        describe(labels) {
            const l = labels || {};
            return [["↑ ↓  k j", l.listMove || "Move to the row before or after"], ["Home End", l.listEnds || "Go to the first or last row"],
                ["Enter", l.listOpen || "Open the row"], ["e", l.listEdit || "Edit the row"], ["Space", l.listSelect || "Select the row"],
                ["f", l.listFind || "Find in the list"]].map(([keys, label]) => ({ keys, label }));
        }
    };
    moqui.listKeys = listKeys;

    // The palette (design §1.5): a dialog at the top with one input and grouped results. The groups are palette.groups over
    // the root's shell data and the shellSearch answer, which is asked 250 ms after the text stops changing; the arrow keys
    // move, Enter opens the selected row (the first by default) and Ctrl+Enter or Cmd+Enter opens it in a new tab.
    component("m-shell-palette", {
        name: "mShellPalette",
        data() { return { text: "", remote: [], searching: false, selected: 0, seq: 0, timer: null, pendingEnter: null }; },
        template:
            '<q-dialog :model-value="$root.paletteOpen" @update:model-value="$root.paletteOpen = $event" position="top" @show="onShow">' +
                '<q-card id="m-palette" flat bordered class="m-palette column no-wrap">' +
                    '<div class="q-pa-sm"><m-text-line v-model="text" id="m-palette-input" name="paletteText" :placeholder="$root.labels.paletteHint" @keydown="onKey">' +
                        '<template v-slot:append><q-spinner v-if="searching" size="xs" color="grey-6"></q-spinner><q-icon v-else name="sym_o_search" size="xs"></q-icon></template>' +
                    '</m-text-line></div>' +
                    '<q-separator></q-separator>' +
                    '<div ref="results" class="col scroll m-palette-results"><q-list dense class="q-pb-sm">' +
                        '<template v-for="group in groups" :key="group.key">' +
                            '<q-item-label header class="q-pt-sm q-pb-xs text-weight-medium">{{group.label}}</q-item-label>' +
                            '<q-item v-for="row in group.rows" :key="group.key + \'_\' + row.index" clickable :active="row.index === selected" active-class="m-palette-active"' +
                                    ' :data-index="row.index" @click="open(row, $event)" @mousemove="selected = row.index">' +
                                '<q-item-section avatar class="m-palette-icon">' +
                                    '<m-menu-icon v-if="row.icon || (row.image && row.imageType === \'icon\')" :name="row.icon || row.image" size="xs"></m-menu-icon>' +
                                    '<img v-else-if="row.image" :src="row.image" alt="" width="18" class="invertible">' +
                                    '<q-icon v-else name="sym_o_chevron_right" size="xs"></q-icon>' +
                                '</q-item-section>' +
                                '<q-item-section><q-item-label lines="1" :class="{\'text-primary\': row.more}">{{row.title}}</q-item-label>' +
                                    '<q-item-label v-if="row.subtitle" caption lines="1">{{row.subtitle}}</q-item-label></q-item-section>' +
                            '</q-item>' +
                        '</template>' +
                        '<q-item v-if="!rows.length && !searching"><q-item-section class="m-muted">{{query.text ? $root.labels.noResults : $root.labels.paletteEmpty}}</q-item-section></q-item>' +
                    '</q-list></div>' +
                    '<q-separator class="gt-xs"></q-separator>' +
                    '<div class="row items-center q-px-sm q-py-xs text-caption m-muted gt-xs">{{hint}}</div>' +
                '</q-card>' +
            '</q-dialog>',
        computed: {
            query() { return palette.parse(this.text, this.$root.paletteSources); },
            groups() {
                const root_ = this.$root;
                return palette.groups(this.query, { recent: root_.paletteRecent, screens: root_.paletteScreens, savedFinds: root_.paletteSavedFinds,
                    actions: root_.paletteActions, remote: this.remote, labels: root_.labels, ask: !!root_.assistOn, lead: root_.paletteLead || [],
                    assistName: moqui.assist && moqui.assist.agentName ? moqui.assist.agentName() : "" });
            },
            // a lead group (the current app's switcher) may answer this text: Enter waits for the answer
            leadWanted() { return this.query.mode === "all" && !!this.query.text && (this.$root.paletteLead || []).length > 0; },
            rows() { return palette.rows(this.groups); },
            // the keys and the prefixes, under the results
            hint() {
                const labels = this.$root.labels;
                const prefixes = [];
                (this.$root.paletteSources || []).forEach((source) => { if (source.prefix && prefixes.indexOf(source.prefix + " " + source.label) < 0) prefixes.push(source.prefix + " " + source.label); });
                return [labels.paletteKeys, "> " + labels.actions, ": " + labels.screens].concat(prefixes).join(" · ");
            }
        },
        watch: {
            query: { flush: "sync", handler(next) { this.schedule(next); } },
            rows(list) { if (this.selected >= list.length) this.selected = 0; },
            // Invalidate the search on dismissal, before the dialog finishes its transition.
            "$root.paletteOpen": { flush: "sync", handler() { this.resetSearch(); this.text = ""; this.offlineSaid = false; } }
        },
        beforeUnmount() { this.resetSearch(); },
        methods: {
            onShow() {
                const input = root.document.getElementById("m-palette-input");
                if (input && input.focus) input.focus();
            },
            resetSearch() {
                clearTimeout(this.timer);
                this.timer = null;
                this.seq += 1;
                this.pendingEnter = null;
                this.remote = [];
                this.searching = false;
                this.selected = 0;
            },
            // the provider groups of the text, 250 ms after it stops changing; an answer to an older text is dropped
            schedule(query) {
                this.resetSearch();
                const wanted = query.text && (query.mode === "all" || query.mode === "sources") && (this.$root.paletteSources || []).length;
                if (!wanted || !this.$root.paletteOpen) return;
                this.searching = true;
                this.timer = setTimeout(() => this.search(query), 250);
            },
            search(query) {
                this.timer = null;
                const seq = this.seq;
                const params = { text: query.text, limit: String(palette.LIMIT) };
                if (query.groups.length) params.groups = query.groups.join(",");
                const settled = () => {
                    // an Enter that waited for this answer opens the first row now
                    const enter = this.pendingEnter;
                    this.pendingEnter = null;
                    if (enter) this.$nextTick(() => {
                        if (seq === this.seq && this.$root.paletteOpen) this.open(this.rows[0], enter);
                    });
                };
                moqui.request(this.$root.appRootPath + "/shellSearch", { params }).then((result) => {
                    if (seq !== this.seq) return;
                    this.searching = false;
                    this.remote = result.json && Array.isArray(result.json.groups) ? result.json.groups : [];
                    settled();
                }, (err) => {
                    if (seq !== this.seq) return;
                    this.searching = false;
                    this.remote = [];
                    settled();
                    // the server out of reach (the desktop app offline): said once while the palette is open, no error each time
                    if (moqui.unreachable && moqui.unreachable(err)) {
                        if (!this.offlineSaid) moqui.notifyMessages([{ type: "info", message: moqui.t("Searching needs a connection to the server: screens and actions are still found") }]);
                        this.offlineSaid = true;
                        return;
                    }
                    moqui.handleAjaxError(err);
                });
            },
            onKey(event) {
                if (event.isComposing) {
                    // Quasar dismisses dialogs on Escape keyup following a window keydown.
                    if (event.key === "Escape") event.stopPropagation();
                    return;
                }
                if (event.defaultPrevented) return;
                const key = event.key;
                if (key === "ArrowDown" || key === "ArrowUp") {
                    event.preventDefault();
                    const count = this.rows.length;
                    if (!count) return;
                    this.selected = (this.selected + (key === "ArrowDown" ? 1 : count - 1)) % count;
                    this.$nextTick(() => {
                        const el = this.$refs.results && this.$refs.results.querySelector('[data-index="' + this.selected + '"]');
                        if (el && el.scrollIntoView) el.scrollIntoView({ block: "nearest" });
                    });
                } else if (key === "Enter" && event.shiftKey && this.$root.assistOn) {
                    // Shift+Enter asks Assist the text
                    event.preventDefault();
                    this.open(this.rows.find((row) => row.ask), event);
                } else if (key === "Enter") {
                    event.preventDefault();
                    // typed and Enter at once, while the current app's switcher (Comms' rooms) may still answer: its first row
                    // when the answer comes, the search asked now rather than after its pause
                    if (this.searching && this.selected === 0 && this.leadWanted) {
                        this.pendingEnter = { ctrlKey: !!event.ctrlKey, metaKey: !!event.metaKey };
                        if (this.timer) {
                            clearTimeout(this.timer);
                            this.search(this.query);
                        }
                        return;
                    }
                    this.open(this.rows.find((row) => row.index === this.selected) || this.rows[0], event);
                }
            },
            open(row, event) {
                if (row && row.ask) {
                    this.$root.paletteOpen = false;
                    if (moqui.assist) moqui.assist.ask(row.text, true);
                    return;
                }
                // a client action: its function (a copy of the row keeps it)
                if (row && typeof row.run === "function") {
                    this.$root.paletteOpen = false;
                    row.run();
                    return;
                }
                if (!row || !row.url) return;
                const newTab = !!(event && (event.ctrlKey || event.metaKey));
                this.$root.paletteOpen = false;
                // a new tab, or the root's own place for one (the desktop and mobile shell: an app window)
                if (newTab && this.$root.openNewTab) this.$root.openNewTab(row.url);
                else if (newTab) root.open(this.$root.getLinkPath(row.url), "_blank");
                else {
                    // a row of a provider group (a find the server answered: record codes, so acme) starts a walk over that
                    // group's rows to the same screen, so [ and ] step through what was found
                    const walk = palette.walkOf(this.groups, row);
                    if (walk && "recordWalk" in this.$root) { this.$root.recordWalk = walk; recordWalk.save(walk); }
                    this.$root.setUrl(row.url);
                }
            }
        }
    });

    // The tray panel (design §1.4): one panel at the right of the canvas, 400 px from 600 px and the full width below, with a tab
    // for each tray screen the theme names. A tab is an m-dynamic-container loaded on its first opening and kept (v-show), so
    // its state lasts across navigation; the root keeps the open state, the tab and each tab's scroll position.
    // Undocked (plans/archive/Terminal-Fancy.md §10.6, D17) a tab is a float of kind tray on its own: its body is held
    // in a teleport that targets the float's body while it floats ($root.trayFloatTarget) and is off while docked, so
    // the tab's screen is the same instance in both places (a chat's draft stays); it leaves the strip, and the tray
    // shows only the docked tabs.
    component("m-shell-tray", {
        name: "mShellTray",
        // the containers and scroll elements of the tabs, by key, from the function refs: not reactive
        data() { return { containers: markRaw({}), bodies: markRaw({}) }; },
        computed: {
            // Move the card as a unit. Individual tab teleports remain independent.
            groupTarget() { return this.$root.trayGroup && moqui.floats.target("trayGroup", ""); },
            // the floated tabs whose window has its body, as text: a change is a move
            moved() { return this.$root.trayTabs.filter((tab) => this.$root.trayFloatTarget(tab.key)).map((tab) => tab.key).join(","); },
            // Undock is offered where something may float (not below 600 px nor on a handheld screen)
            canFloat() { return !!(moqui.floats && moqui.floats.canFloat()); }
        },
        template:
            '<q-page-sticky v-if="$root.trayMounted" v-show="!groupTarget && $root.trayOpen && $root.trayDockedTabs.length" position="right" expand class="m-tray-sticky">' +
                '<teleport :to="groupTarget || \'body\'" :disabled="!groupTarget">' +
                '<q-card id="m-tray" flat bordered square class="m-tray column no-wrap">' +
                    '<div class="row items-center no-wrap q-pl-xs">' +
                        '<q-tabs :model-value="$root.trayTab" @update:model-value="$root.openTray($event)" dense no-caps :inline-label="$root.trayDockedTabs.length < 4" narrow-indicator align="left"' +
                                ' class="col text-grey-7" active-color="primary" indicator-color="primary">' +
                            '<q-tab v-for="tab in $root.trayDockedTabs" :key="tab.key" :name="tab.key" :icon="tab.icon" :label="tab.label">' +
                                '<q-badge v-if="$root.countOf(tab.key)" color="negative" rounded floating>{{$root.countText(tab.key)}}</q-badge></q-tab>' +
                        '</q-tabs>' +
                        '<q-btn v-if="canFloat" flat round dense icon="sym_o_picture_in_picture_alt" id="m-tray-undock" :aria-label="$root.labels.undockTab" @click="$root.undockTrayTab($root.trayTab)">' +
                            '<q-tooltip>{{$root.labels.undockTab}}</q-tooltip></q-btn>' +
                        '<q-btn v-if="canFloat && !$root.trayGroup" flat round dense icon="sym_o_open_in_new" id="m-tray-undock-group" :aria-label="$root.labels.undockDrawer" @click="$root.undockTrayGroup()">' +
                            '<q-tooltip>{{$root.labels.undockDrawer}}</q-tooltip></q-btn>' +
                        '<q-btn v-if="!$root.trayGroup" flat round dense icon="sym_o_close" :aria-label="$root.labels.closeTray" @click="$root.closeTray()"><q-tooltip>{{$root.labels.closeTray}}</q-tooltip></q-btn>' +
                    '</div>' +
                    '<q-separator></q-separator>' +
                    '<template v-for="tab in $root.trayTabs" :key="tab.key">' +
                        '<teleport :to="$root.trayFloatTarget(tab.key) || \'body\'" :disabled="!$root.trayFloatTarget(tab.key)">' +
                            '<div v-show="$root.trayTab === tab.key || $root.trayFloating[tab.key]" :ref="(el) => { bodies[tab.key] = el; }"' +
                                    ' class="col scroll q-pa-sm m-tray-body" :data-tray-tab="tab.key" @scroll="onScroll(tab.key, $event)">' +
                                '<m-dynamic-container v-if="$root.trayLoaded[tab.key]" :ref="(vm) => { containers[tab.key] = vm; }" :id="\'m-tray-\' + tab.key" :url="tab.loadUrl"></m-dynamic-container>' +
                            '</div>' +
                        '</teleport>' +
                    '</template>' +
                '</q-card></teleport>' +
            '</q-page-sticky>',
        methods: {
            onScroll(key, event) { this.$root.keepTrayScroll(key, event.target.scrollTop); },
            // the tab's last scroll position, once it shows again (a hidden element loses it, and so does one moved to or from a
            // float); taken now, as the move may report a scroll of 0
            restoreScroll(key) {
                const top = this.$root.trayScroll[key];
                this.$nextTick(() => {
                    const body = this.bodies[key];
                    if (body && top) body.scrollTop = top;
                });
            },
            // a tab's screen refreshes itself when it can (m-dynamic-container.shellRefresh), else it is loaded again
            reload(key) {
                const container = this.containers[key];
                if (container && container.shellRefresh) container.shellRefresh();
                else if (container && container.reload) container.reload();
            }
        },
        watch: {
            "$root.trayTab"(key) { if (key) this.restoreScroll(key); },
            "$root.trayOpen"(open) { if (open && this.$root.trayTab) this.restoreScroll(this.$root.trayTab); },
            groupTarget() { if (this.$root.trayTab) this.restoreScroll(this.$root.trayTab); },
            // a tab moved into a float or back: its scroll put back
            moved(now, before) {
                const was = before ? before.split(",") : [], is = now ? now.split(",") : [];
                was.filter((key) => key && is.indexOf(key) < 0).concat(is.filter((key) => key && was.indexOf(key) < 0)).forEach((key) => this.restoreScroll(key));
            }
        },
        mounted() { this.$root.shellTray = this; },
        unmounted() { if (this.$root.shellTray === this) this.$root.shellTray = null; }
    });

    // The quick-create frame (design §1.5): the screen of a + menu kind in a dialog, with the screen context as parameters
    // (recordEntity, recordId, recordTitle). A form in it that submits without errors closes it (mSubmitHide, which m-form
    // takes when it has no submit-hide-id of its own); it is also the container m-quick-create while open.
    component("m-shell-quick-create", {
        name: "mShellQuickCreate",
        data() { return { isShown: false, hideResolvers: [] }; },
        provide() { return { mSubmitHide: this }; },
        beforeUnmount() { this.onHide(); },
        template:
            '<m-dialog :model-value="$root.quickCreateShow" @update:model-value="$root.quickCreateShow = $event" id="m-quick-create" :title="$root.quickCreateTitle" width="560" @on-show="onShow" @on-hide="onHide">' +
                '<m-dynamic-container v-if="$root.quickCreateShow && $root.quickCreateUrl" id="m-quick-create-body" :url="$root.quickCreateUrl"></m-dynamic-container>' +
            '</m-dialog>',
        methods: {
            onShow() { this.isShown = true; this.$root.addContainer("m-quick-create", this); },
            onHide() { this.isShown = false; this.hideResolvers.splice(0).forEach((resolve) => resolve()); },
            // Resolves once the dialog is gone; only a dialog that finished showing emits on-hide, so only it is waited for.
            hide() {
                const waiting = this.isShown;
                this.$root.quickCreateShow = false;
                return waiting ? new Promise((resolve) => { this.hideResolvers.push(resolve); }) : Promise.resolve();
            },
            reload() { const url = this.$root.quickCreateUrl; this.$root.quickCreateUrl = ""; this.$nextTick(() => { this.$root.quickCreateUrl = url; }); },
            load(url) { this.$root.quickCreateUrl = url; }
        }
    });

    // The ? overlay: the keys on now, by scope.
    component("m-shell-keys", {
        name: "mShellKeys",
        data() { return { entries: [] }; },
        template:
            '<m-dialog :model-value="$root.keysHelpShow" @update:model-value="$root.keysHelpShow = $event" id="m-keys-help" :title="$root.labels.keyboardShortcuts" width="520">' +
                '<div v-for="group in groups" :key="group.scope" class="q-mb-md">' +
                    '<div class="text-subtitle2 q-mb-xs">{{group.title}}</div>' +
                    '<q-list dense bordered separator class="rounded-borders">' +
                        '<q-item v-for="entry in group.entries" :key="entry.keys"><q-item-section>{{entry.label}}</q-item-section>' +
                            '<q-item-section side><span class="m-kbd">{{entry.keys}}</span></q-item-section></q-item>' +
                    '</q-list>' +
                '</div>' +
            '</m-dialog>',
        computed: {
            groups() {
                const out = [];
                this.entries.forEach((entry) => {
                    let group = out.find((item) => item.scope === entry.scope);
                    if (!group) {
                        group = { scope: entry.scope, title: entry.scope === "global" ? this.$root.labels.keysEverywhere
                            : entry.scope === "screen" ? this.$root.labels.keysScreen : entry.scope === "list" ? this.$root.labels.keysList : entry.scope, entries: [] };
                        out.push(group);
                    }
                    group.entries.push(entry);
                });
                return out;
            }
        },
        watch: { "$root.keysHelpShow"(shown) { if (shown) this.entries = keymap.describe(); } }
    });

    // The Appearance dialog of the account menu (docs/ui/Qvt-Client.md, Appearance): each choice applies at once and is saved as the user's
    // preference (QUASAR_DARK, SHELL_DENSITY and the THEME_* keys); Reset to defaults clears the THEME_* keys. A scheme card shows its
    // light and dark colors, the theme's own scheme (no colors) the style sheet's defaults. A choice the theme's policy locks is not shown.
    moqui.appearanceSwatchDefaults = { light: { primary: "#1976d2", "page-bg": "#f4f6f8", "panel-bg": "#ffffff", text: "#000000" },
        dark: { primary: "#1976d2", "page-bg": "#121212", "panel-bg": "#1d1d1d", text: "#ffffff" } };
    component("m-appearance-dialog", {
        name: "mAppearanceDialog",
        data() { return { version: 0 }; },
        template:
            '<m-dialog :model-value="$root.appearanceShow" @update:model-value="$root.appearanceShow = $event" id="m-appearance" :title="labels.appearance" width="560">' +
                '<div class="q-gutter-y-md">' +
                    '<div v-if="allowed(\'QUASAR_DARK\')"><div class="text-subtitle2 q-mb-xs">{{labels.appearanceMode}}</div>' +
                        '<q-btn-toggle :model-value="darkMode" @update:model-value="setDark" no-caps unelevated toggle-color="primary" class="m-appearance-toggle" ' +
                            ':options="[{label:labels.modeLight,value:false,icon:\'light_mode\'},{label:labels.modeDark,value:true,icon:\'dark_mode\'},{label:labels.modeAuto,value:\'auto\',icon:\'brightness_auto\'}]"></q-btn-toggle></div>' +
                    '<div v-if="schemes.length && allowed(\'THEME_COLOR_SCHEME\')"><div class="text-subtitle2 q-mb-xs">{{labels.colorScheme}}</div>' +
                        '<div class="m-appearance-schemes">' +
                            '<button v-for="scheme in schemes" :key="scheme.id" type="button" class="m-appearance-scheme" :class="{\'m-appearance-scheme--on\': scheme.id === schemeId}" ' +
                                    ':aria-pressed="scheme.id === schemeId ? \'true\' : \'false\'" @click="set(\'THEME_COLOR_SCHEME\', scheme.id)">' +
                                '<span v-for="mode in [\'light\',\'dark\']" :key="mode" class="m-appearance-swatches" :style="{background: swatch(scheme, mode, \'page-bg\')}">' +
                                    '<span :style="{background: swatch(scheme, mode, \'panel-bg\'), color: swatch(scheme, mode, \'text\')}">Aa</span>' +
                                    '<span :style="{background: swatch(scheme, mode, \'primary\')}"></span></span>' +
                                '<span class="m-appearance-scheme-label">{{scheme.description}}</span>' +
                            '</button>' +
                        '</div></div>' +
                    '<div v-if="accentRoles.length"><div class="text-subtitle2 q-mb-xs">{{labels.accentColor}}</div>' +
                        '<div class="row items-center q-gutter-x-md">' +
                            '<label v-for="accent in accentRoles" :key="accent.key" class="row items-center q-gutter-x-xs">' +
                                '<input type="color" class="m-appearance-color" :value="accentInput(accent)" @change="set(accent.key, $event.target.value)" :aria-label="labels.accentColor + \' \' + accent.label">' +
                                '<span class="text-caption">{{accent.label}}</span></label>' +
                            '<q-btn v-if="accentRoles.some((accent) => value(accent.key))" flat dense no-caps :label="labels.schemeColor" ' +
                                '@click="accentRoles.forEach((accent) => set(accent.key, \'\'))"></q-btn></div></div>' +
                    '<div v-if="fonts.length && fontRoles.length"><div class="text-subtitle2 q-mb-xs">{{labels.fonts}}</div>' +
                        '<div class="row q-col-gutter-sm">' +
                            '<div v-for="role in fontRoles" :key="role.key" class="col-12 col-sm-4">' +
                                '<q-select dense outlined emit-value map-options :label="role.label" :options="role.options" :model-value="value(role.key)" @update:model-value="set(role.key, $event)">' +
                                    '<template v-slot:option="scope"><q-item v-bind="scope.itemProps"><q-item-section :style="{fontFamily: scope.opt.family || null}">{{scope.opt.label}}</q-item-section></q-item></template>' +
                                '</q-select></div>' +
                        '</div>' +
                        '<div v-if="fontsRemote" class="text-caption m-muted q-mt-xs" id="m-appearance-fonts-remote">{{labels.fontsRemote}}</div></div>' +
                    '<div v-if="sizeRoles.length"><div class="text-subtitle2 q-mb-xs">{{labels.textSize}}</div>' +
                        '<div v-for="size in sizeRoles" :key="size.key" class="q-mb-xs"><div class="text-caption">{{size.label}}</div>' +
                            '<q-btn-toggle :model-value="value(size.key) || \'1\'" @update:model-value="set(size.key, $event === \'1\' ? \'\' : $event)" dense no-caps unelevated toggle-color="primary" ' +
                                ':options="sizeOptions"></q-btn-toggle></div></div>' +
                    '<div class="row q-col-gutter-md">' +
                        '<div v-if="allowed(\'SHELL_DENSITY\')" class="col-12 col-sm-6"><div class="text-subtitle2 q-mb-xs">{{labels.density}}</div>' +
                            '<q-btn-toggle :model-value="density" @update:model-value="setDensity" dense no-caps unelevated toggle-color="primary" ' +
                                ':options="[{label:labels.densityComfortable,value:\'comfortable\'},{label:labels.densityCompact,value:\'compact\'}]"></q-btn-toggle></div>' +
                        '<div v-if="allowed(\'THEME_RADIUS\')" class="col-12 col-sm-6"><div class="text-subtitle2 q-mb-xs">{{labels.corners}}</div>' +
                            '<q-btn-toggle :model-value="value(\'THEME_RADIUS\')" @update:model-value="set(\'THEME_RADIUS\', $event)" dense no-caps unelevated toggle-color="primary" ' +
                                ':options="[{label:labels.cornersDefault,value:\'\'},{label:labels.cornersSquare,value:\'square\'},{label:labels.cornersRound,value:\'round\'}]"></q-btn-toggle></div>' +
                        '<div v-if="allowed(\'THEME_MOTION\')" class="col-12 col-sm-6"><div class="text-subtitle2 q-mb-xs">{{labels.motion}}</div>' +
                            '<q-btn-toggle :model-value="value(\'THEME_MOTION\')" @update:model-value="set(\'THEME_MOTION\', $event)" dense no-caps unelevated toggle-color="primary" ' +
                                ':options="[{label:labels.motionAuto,value:\'\'},{label:labels.motionReduce,value:\'reduce\'},{label:labels.motionFull,value:\'full\'}]"></q-btn-toggle></div>' +
                        '<div v-if="allowed(\'THEME_LINE_HEIGHT\') || allowed(\'THEME_LINKS_UNDERLINE\')" class="col-12 col-sm-6"><div class="text-subtitle2 q-mb-xs">{{labels.readability}}</div>' +
                            '<template v-if="allowed(\'THEME_LINE_HEIGHT\')"><q-toggle dense :label="labels.lineRelaxed" :model-value="value(\'THEME_LINE_HEIGHT\') === \'relaxed\'" @update:model-value="set(\'THEME_LINE_HEIGHT\', $event ? \'relaxed\' : \'\')"></q-toggle><br></template>' +
                            '<q-toggle v-if="allowed(\'THEME_LINKS_UNDERLINE\')" dense :label="labels.linksUnderline" :model-value="value(\'THEME_LINKS_UNDERLINE\') === \'true\'" @update:model-value="set(\'THEME_LINKS_UNDERLINE\', $event ? \'true\' : \'\')"></q-toggle></div>' +
                    '</div>' +
                    // the terminal client's keys (docs/ui/TUI.md, Keys): TUI_KEYS, which the TUI palette's Keys row sets too
                    '<div v-if="allowed(\'TUI_KEYS\')" id="m-appearance-terminal-keys"><div class="text-subtitle2 q-mb-xs">{{labels.terminalKeys}}</div>' +
                        '<q-btn-toggle :model-value="terminalKeys" @update:model-value="setTerminalKeys" dense no-caps unelevated toggle-color="primary" ' +
                            ':options="[{label:labels.keysModern,value:\'modern\'},{label:labels.keysClassic,value:\'classic\'}]"></q-btn-toggle>' +
                        '<div class="text-caption m-muted q-mt-xs">{{labels.terminalKeysHint}}</div></div>' +
                    '<div class="row justify-between items-center"><q-btn flat dense no-caps color="negative" :label="labels.resetDefaults" @click="reset"></q-btn>' +
                        '<q-btn unelevated no-caps color="primary" :label="labels.done" v-close-popup></q-btn></div>' +
                '</div>' +
            '</m-dialog>',
        computed: {
            labels() { return this.$root.labels || {}; },
            appearance() { return appearanceConfig(); },
            schemes() { return this.appearance.colorSchemes; },
            fonts() { return this.appearance.fonts; },
            schemeId() { this.version; const scheme = moqui.appearanceScheme(); return (scheme && scheme.id) || (this.schemes[0] && this.schemes[0].id) || ""; },
            darkMode() { this.version; return this.$q.dark.mode; },
            density() { this.version; const config = qvt.config || moqui.config || {}; return config.density === "compact" ? "compact" : "comfortable"; },
            // the light and dark accent colors the policy allows
            accentRoles() {
                return [{ key: "THEME_PRIMARY_COLOR", mode: "light", label: this.labels.modeLight }, { key: "THEME_PRIMARY_COLOR_DARK", mode: "dark", label: this.labels.modeDark }]
                    .filter((accent) => this.allowed(accent.key));
            },
            fontRoles() {
                // a font whose sheet is on another host is labeled with that host: choosing it makes the browser ask that host
                const options = (kinds) => [{ label: this.labels.themeDefault, value: "", family: "" }].concat(this.fonts.filter((font) => kinds.includes(font.kind))
                    .map((font) => {
                        const host = moqui.fontRemoteHost(font.stylesheet);
                        return { label: host ? font.description + " (" + host + ")" : font.description, value: font.id, family: font.family };
                    }));
                return [{ key: "THEME_FONT_BODY", label: this.labels.fontBody, options: options(["sans", "serif"]) },
                    { key: "THEME_FONT_HEADING", label: this.labels.fontHeading, options: options(["sans", "serif"]) },
                    { key: "THEME_FONT_MONO", label: this.labels.fontMono, options: options(["mono"]) }].filter((role) => this.allowed(role.key));
            },
            fontsRemote() { return this.fonts.some((font) => moqui.fontRemoteHost(font.stylesheet)); },
            sizeRoles() {
                return [{ key: "THEME_SIZE_SMALL", label: this.labels.sizeSmall }, { key: "THEME_SIZE_LARGE", label: this.labels.sizeLarge }]
                    .filter((size) => this.allowed(size.key));
            },
            sizeOptions() { return moqui.appearanceSizes.map((size) => ({ label: Math.round(Number(size) * 100) + "%", value: size })); },
            // the shell data's tui.keyScheme: the user's TUI_KEYS, else the theme's STRT_TUI_KEY_SCHEME, else modern
            terminalKeys() {
                this.version;
                const tui = (this.$root.shellData && this.$root.shellData.tui) || {};
                return tui.keyScheme === "classic" ? "classic" : "modern";
            }
        },
        methods: {
            value(key) { this.version; return this.appearance.values[key] || ""; },
            allowed(key) { return moqui.appearanceAllowed(key); },
            // the color input of an accent: the user's, else the light one for dark, else the scheme's primary of that mode
            accentInput(accent) {
                const hex = (color) => /^#[0-9a-fA-F]{6}$/.test(color || "") ? color : "";
                const scheme = moqui.appearanceScheme();
                return hex(this.value(accent.key)) || (accent.mode === "dark" && hex(this.value("THEME_PRIMARY_COLOR"))) ||
                    hex(scheme && scheme[accent.mode] && scheme[accent.mode].primary) || moqui.appearanceSwatchDefaults[accent.mode].primary;
            },
            swatch(scheme, mode, name) { return (scheme[mode] && scheme[mode][name]) || moqui.appearanceSwatchDefaults[mode][name]; },
            set(key, value) {
                const text = value === null || value === undefined ? "" : String(value);
                moqui.applyPreference(key, text);
                this.$root.setPreference(key, text);
                this.version++;
            },
            setDark(mode) {
                this.$q.dark.set(mode);
                this.$root.setPreference("QUASAR_DARK", mode === "auto" ? "auto" : mode ? "true" : "false");
                this.version++;
            },
            setDensity(value) { this.set("SHELL_DENSITY", value); },
            setTerminalKeys(value) {
                this.$root.setPreference("TUI_KEYS", value);
                if (this.$root.shellData) this.$root.shellData.tui = Object.assign({}, this.$root.shellData.tui, { keyScheme: value });
                this.version++;
            },
            reset() { moqui.appearanceKeys.forEach((key) => { if (this.appearance.values[key] && this.allowed(key)) this.set(key, ""); }); }
        }
    });

    /* ========== the application ========== */

    // The application component. Its template is the markup of the page shell (WebrootVue.qvt.html.fancy), which Vue takes from
    // the element it mounts on.
    // The shell of /qapps: the layout, the navigation and the re-login dialog. It is the root's template, kept as a component so it is precompiled
    // with the others; the text the server knows (the theme's logo, title and attribution, the labels in the user's language, the logout URL) comes in
    // config.shell and config.labels.
    component("m-qapps-root", {
        template:
        "<q-layout view=\"hHh LpR fFf\">\n" +
        // the header's colors are the --m-header-bg and --m-header-fg tokens of the style sheet (a color scheme sets them)
        "    <q-header bordered id=\"top\"><q-toolbar dense>\n" +
        // a handheld screen (density="handheld") has no drawer: no menu button, and the header is the title and the account alone
        "        <q-btn v-if=\"!handheld\" flat round dense icon=\"menu\" :aria-label=\"labels.menu\" @click=\"toggleLeftOpen()\"></q-btn>\n" +
        // the launcher: the theme's logo, a link to the all-applications screen (the AppList) — the app grid it chose from before was a
        // second left menu, and the page carries the same choice with more
        "        <q-btn v-if=\"!handheld\" flat dense no-caps id=\"m-launcher\" class=\"q-mx-xs\" :aria-label=\"labels.allApplications\" @click=\"setUrl(linkBasePath + '/AppList')\">\n" +
        "            <img v-if=\"shell.logoUrl\" :src=\"shell.logoUrl\" alt=\"\" height=\"28\"><q-icon v-else name=\"sym_o_apps\"></q-icon>\n" +
        "            <q-tooltip>{{labels.allApplications}}</q-tooltip>\n" +
        "        </q-btn>\n" +
        // the current app's title; the theme's title outside an app (the AppList). In an app the title opens the menu of the
        // app root's subscreens (the top-level screens): the menu the app-root breadcrumb had before the trail started below it.
        // The routed menu items leave keyboard activation to Quasar's keyup handler, as the drawer does.
        // (below 600 px the launcher stands for it: the title is hidden, style-guide §2.2 and §7)
        "        <q-btn v-if=\"appScreenMenu\" flat dense no-caps id=\"m-app-screens\" class=\"m-app-screens text-weight-medium\" :class=\"handheld ? '' : 'gt-xs'\">\n" +
        "            {{headerTitle}}<q-icon name=\"arrow_drop_down\" size=\"xs\"></q-icon>\n" +
        "            <q-menu anchor=\"bottom left\" self=\"top left\"><q-list dense style=\"min-width:200px;\">\n" +
        "                <q-item v-for=\"subscreen in appScreenMenu.subscreens\" :key=\"subscreen.name\" clickable v-close-popup :active=\"subscreen.active\" active-class=\"text-primary text-weight-medium\" :to=\"subscreen.pathWithParams\" @keydown.enter.prevent>\n" +
        "                    <q-item-section avatar>\n" +
        "                        <m-menu-icon v-if=\"subscreen.image && subscreen.imageType === 'icon'\" :name=\"subscreen.image\" size=\"xs\"></m-menu-icon>\n" +
        "                        <img v-else-if=\"subscreen.image\" :src=\"subscreen.image\" :alt=\"subscreen.title\" width=\"18\" class=\"invertible\">\n" +
        "                        <q-icon v-else name=\"chevron_right\" size=\"xs\"></q-icon>\n" +
        "                    </q-item-section>\n" +
        "                    <q-item-section>{{subscreen.title}}</q-item-section>\n" +
        "                </q-item>\n" +
        // this screen in a window of its own, beside the page (Terminal-Fancy2 §4.8)
        "                <template v-if=\"canFloatScreen\"><q-separator></q-separator>\n" +
        "                <q-item clickable v-close-popup id=\"m-screen-float\" @click=\"openScreenWindow()\"><q-item-section avatar><q-icon name=\"sym_o_open_in_new\" size=\"xs\"></q-icon></q-item-section>\n" +
        "                    <q-item-section>{{labels.openInWindow}}</q-item-section></q-item></template>\n" +
        "            </q-list></q-menu>\n" +
        "        </q-btn>\n" +
        "        <q-toolbar-title v-else-if=\"headerTitle\" shrink class=\"text-subtitle1 text-weight-medium q-pr-sm\" :class=\"handheld ? '' : 'gt-xs'\">{{headerTitle}}</q-toolbar-title>\n" +
        // the screen path from the app root: not the apps root, nor the app root whose title the header shows (style-guide §2.2)
        "        <q-breadcrumbs v-if=\"!handheld\" id=\"m-breadcrumbs\" class=\"gt-xs\" gutter=\"xs\" separator-color=\"grey-5\" active-color=\"grey-8\">\n" +
        "            <template v-for=\"(navMenuItem, menuIndex) in navMenuList\" :key=\"navMenuItem.path || menuIndex\"><template v-if=\"menuIndex >= breadcrumbStart && (menuIndex === navMenuList.length - 1 || navMenuList[menuIndex + 1].title !== navMenuItem.title)\">\n" +
        "                <q-breadcrumbs-el v-if=\"menuIndex === navMenuList.length - 1\" :label=\"navMenuItem.title\" class=\"text-weight-medium\"></q-breadcrumbs-el>\n" +
        "                <q-breadcrumbs-el v-else-if=\"navMenuItem.subscreens && navMenuItem.subscreens.length && !navMenuItem.hasTabMenu\">\n" +
        "                    <q-btn flat dense no-caps class=\"m-breadcrumb-menu\">\n" +
        "                    {{navMenuItem.title}}<q-icon name=\"arrow_drop_down\" size=\"xs\"></q-icon>\n" +
        "                    <q-menu anchor=\"bottom left\" self=\"top left\"><q-list dense style=\"min-width:200px;\">\n" +
        "                        <q-item v-for=\"subscreen in navMenuItem.subscreens\" :key=\"subscreen.name\" clickable v-close-popup :active=\"subscreen.active\" active-class=\"text-primary text-weight-medium\" :to=\"subscreen.pathWithParams\" @keydown.enter.prevent>\n" +
        "                            <q-item-section avatar>\n" +
        "                                <m-menu-icon v-if=\"subscreen.image && subscreen.imageType === 'icon'\" :name=\"subscreen.image\" size=\"xs\"></m-menu-icon>\n" +
        "                                <img v-else-if=\"subscreen.image\" :src=\"subscreen.image\" :alt=\"subscreen.title\" width=\"18\" class=\"invertible\">\n" +
        "                                <q-icon v-else name=\"chevron_right\" size=\"xs\"></q-icon>\n" +
        "                            </q-item-section>\n" +
        "                            <q-item-section>{{subscreen.title}}</q-item-section>\n" +
        "                        </q-item>\n" +
        "                    </q-list></q-menu>\n" +
        "                    </q-btn>\n" +
        "                </q-breadcrumbs-el>\n" +
        "                <q-breadcrumbs-el v-else :label=\"navMenuItem.title\" :to=\"getNavHref(menuIndex)\"></q-breadcrumbs-el>\n" +
        "            </template></template>\n" +
        "        </q-breadcrumbs>\n" +
        // where the record shown is in the list it was opened from, with the one before and after it ([ and ], moqui.recordWalk)
        "        <span v-if=\"recordWalkText\" id=\"m-record-walk\" class=\"m-record-walk row no-wrap items-center q-ml-sm\">\n" +
        "            <q-btn flat dense round size=\"sm\" icon=\"chevron_left\" :aria-label=\"labels.recordPrevious\" aria-keyshortcuts=\"[\" @click=\"stepRecord(-1)\"><q-tooltip>{{labels.recordPrevious}} [</q-tooltip></q-btn>\n" +
        "            <span class=\"m-record-walk-text\" aria-live=\"polite\">{{recordWalkText}}</span>\n" +
        "            <q-btn flat dense round size=\"sm\" icon=\"chevron_right\" :aria-label=\"labels.recordNext\" aria-keyshortcuts=\"]\" @click=\"stepRecord(1)\"><q-tooltip>{{labels.recordNext}} ]</q-tooltip></q-btn>\n" +
        "        </span>\n" +
        "\n" +
        "        <q-space></q-space>\n" +
        "\n" +
        // the shell indicators (moqui.shellIndicators): a chip each, with the label in the tooltip at narrow widths
        "        <q-chip v-for=\"indicator in shellIndicatorList\" :key=\"indicator.key\" :id=\"'m-indicator-' + indicator.key\" dense square clickable\n" +
        "                class=\"m-shell-indicator q-mx-xs\" :color=\"indicator.tone\" text-color=\"white\" :icon=\"indicator.icon\" :aria-label=\"indicator.text\" @click=\"indicatorClick(indicator)\">\n" +
        "            <span class=\"m-shell-indicator-label gt-xs\">{{indicator.text}}</span>\n" +
        "            <q-tooltip>{{indicator.title ? indicator.text + ': ' + indicator.title : indicator.text}}</q-tooltip>\n" +
        "        </q-chip>\n" +
        // Search opens the palette (Ctrl+K or Cmd+K anywhere); a label and the key from 1024 px, the icon alone below
        "        <template v-if=\"!handheld\">\n" +
        "        <q-btn flat dense no-caps id=\"m-search\" icon=\"sym_o_search\" :aria-label=\"labels.search\" :round=\"!$q.screen.gt.sm\" :label=\"$q.screen.gt.sm ? labels.search : undefined\" @click=\"openPalette()\">\n" +
        "            <span v-if=\"$q.screen.gt.sm\" class=\"m-kbd q-ml-sm\">{{paletteKeyHint}}</span>\n" +
        "            <q-tooltip>{{labels.search}} ({{paletteKeyHint}})</q-tooltip>\n" +
        "        </q-btn>\n" +
        // quick create: the kinds of the apps the user may open, the current app's first; a kind that needs a record only with one in context
        "        <q-btn v-if=\"quickCreateItems.length\" flat round dense id=\"m-quick-create-menu\" icon=\"sym_o_add\" :aria-label=\"labels.quickCreate\">\n" +
        "            <q-tooltip>{{labels.quickCreate}}</q-tooltip>\n" +
        "            <q-menu anchor=\"bottom right\" self=\"top right\"><q-list dense style=\"min-width:220px;\">\n" +
        "                <q-item v-for=\"item in quickCreateItems\" :key=\"item.key\" clickable v-close-popup @click=\"openQuickCreate(item)\">\n" +
        "                    <q-item-section avatar><m-menu-icon :name=\"item.icon || 'sym_o_add'\" size=\"xs\"></m-menu-icon></q-item-section>\n" +
        "                    <q-item-section>{{item.label}}</q-item-section>\n" +
        "                </q-item>\n" +
        "            </q-list></q-menu>\n" +
        "        </q-btn>\n" +
        // Today, Chat and Notifications, which open the tray on their tab, then a divider and Mail, Messages and Missed calls, which
        // go to their screens; each only when the theme names its screen
        "        <template v-for=\"counter in headerCounters\" :key=\"counter.key\">\n" +
        "        <q-separator v-if=\"counter.dividerBefore\" vertical inset class=\"q-mx-xs m-header-divider\"></q-separator>\n" +
        "        <q-btn flat round dense :id=\"'m-counter-' + counter.key\" :icon=\"counter.icon\" :aria-label=\"counter.label\"\n" +
        "                :class=\"{'text-primary': counter.tray && ((trayOpen && (counter.any || trayTab === counter.key)) || trayFloatShown(counter.key))}\" @click=\"counter.tray ? toggleTray(counter.any ? null : counter.key) : setUrl(counter.url)\">\n" +
        "            <q-badge v-if=\"counterCount(counter)\" floating rounded color=\"negative\">{{counterText(counter)}}</q-badge>\n" +
        "            <span v-if=\"counter.key === 'chat' && myPresence\" class=\"m-avatar-presence m-shell-presence\" :class=\"'m-presence-' + myPresence\"></span>\n" +
        "            <q-tooltip>{{counter.label}}</q-tooltip>\n" +
        "        </q-btn>\n" +
        "        </template>\n" +
        "\n" +
        "\n" +
        "        <q-btn v-if=\"documentMenuList.length\" flat round dense icon=\"help_outline\" :aria-label=\"labels.documentation\">\n" +
        "            <q-tooltip>{{labels.documentation}}</q-tooltip>\n" +
        "            <q-menu><q-list dense style=\"min-width:200px;\">\n" +
        "                <q-item v-for=\"screenDoc in documentMenuList\" :key=\"screenDoc.path + '#' + screenDoc.index\"><q-item-section>\n" +
        "                    <m-dynamic-dialog :url=\"screenDoc.path + '/screenDoc?docIndex=' + screenDoc.index\" :button-text=\"screenDoc.title\" :title=\"screenDoc.title\"></m-dynamic-dialog>\n" +
        "                </q-item-section></q-item>\n" +
        "            </q-list></q-menu>\n" +
        "        </q-btn>\n" +
        "\n" +
        "        <template v-for=\"navPlugin in navPlugins\"><component :is=\"navPlugin\"></component></template>\n" +
        "\n" +
        // the notifications of this page, when no Notifications tab is in the tray (a deployment without BOSS)
        "        <q-btn v-if=\"!shellValues.trayNotifications\" flat round dense icon=\"notifications\" :aria-label=\"labels.notifyHistory\">\n" +
        "            <q-tooltip>{{labels.notifyHistory}}</q-tooltip>\n" +
        "            <q-menu><q-list dense separator style=\"min-width:320px;max-width:440px;\">\n" +
        "                <q-item v-if=\"!notifyHistoryList.length\"><q-item-section class=\"m-muted\">{{labels.notifyHistory}}</q-item-section></q-item>\n" +
        "                <q-item v-for=\"(histItem, histIndex) in notifyHistoryList\" :key=\"histIndex\" :clickable=\"!!histItem.link\" @click=\"histItem.link && moqui.openLink(histItem.link)\">\n" +
        "                    <q-item-section avatar><q-icon :name=\"notifyIcon(histItem.type)\" :color=\"getQuasarColor(histItem.type) || 'info'\"></q-icon></q-item-section>\n" +
        "                    <q-item-section><q-item-label>{{histItem.message}}</q-item-label><q-item-label caption>{{histItem.time}}</q-item-label></q-item-section>\n" +
        "                </q-item>\n" +
        "            </q-list></q-menu>\n" +
        "        </q-btn>\n" +
        "\n" +
        "        </template>\n" +
        // (the screen history is the palette's Recent group)
        "        <q-btn flat round dense id=\"m-account\" :aria-label=\"userFullName || labels.account\">\n" +
        // the user's avatar with their presence dot (the chat store's, design §1.2)
        "            <m-avatar :name=\"userFullName || username\" :user-id=\"userId\" size=\"28px\"></m-avatar>\n" +
        "            <q-tooltip>{{userFullName || labels.account}}</q-tooltip>\n" +
        "            <q-menu><q-list style=\"min-width:240px;\">\n" +
        // the name, here only without the status menu, which shows it in its first row
        "                <q-item v-if=\"!chatStatus && (userFullName || username)\"><q-item-section>\n" +
        "                    <q-item-label class=\"text-weight-medium\">{{userFullName || username}}</q-item-label><q-item-label v-if=\"userFullName\" caption>{{username}}</q-item-label>\n" +
        "                </q-item-section></q-item>\n" +
        "                <q-separator v-if=\"!chatStatus && (userFullName || username)\"></q-separator>\n" +
        // the status: online, away, do not disturb, invisible, a status message (WebrootChat.js)
        "                <m-user-status-menu v-if=\"chatStatus\"></m-user-status-menu>\n" +
        "                <q-separator v-if=\"chatStatus\"></q-separator>\n" +
        // the account-menu-item providers of the apps (IronStone: Preferences and Account)
        "                <q-item v-for=\"item in accountMenuItems\" :key=\"item.url\" clickable v-close-popup @click=\"setUrl(item.url)\">\n" +
        "                    <q-item-section avatar><m-menu-icon :name=\"item.icon || 'sym_o_chevron_right'\"></m-menu-icon></q-item-section>\n" +
        "                    <q-item-section>{{item.label}}</q-item-section>\n" +
        "                </q-item>\n" +
        "                <q-separator v-if=\"accountMenuItems.length\"></q-separator>\n" +
        "                <q-item v-for=\"(accountPlugin, accountIndex) in accountPlugins\" :key=\"accountIndex\" class=\"m-account-plugin\"><q-item-section><component :is=\"accountPlugin\"></component></q-item-section></q-item>\n" +
        // the browser terminal (apps/Terminal.xml), when the server serves /termws
        "                <q-item v-if=\"terminalUrl\" id=\"m-account-terminal\" clickable v-close-popup @click=\"setUrl(terminalUrl)\">\n" +
        "                    <q-item-section avatar><q-icon name=\"terminal\"></q-icon></q-item-section>\n" +
        "                    <q-item-section>{{labels.terminal}}</q-item-section>\n" +
        "                </q-item>\n" +
        // notifications on this device: desktop notifications and Web Push (js/WebrootPush.js), turned on by this click only
        "                <m-push-item v-if=\"pushOn\"></m-push-item>\n" +
        "                <q-item v-if=\"appearanceAllowed('QUASAR_DARK')\" tag=\"label\" clickable>\n" +
        "                    <q-item-section avatar><q-icon name=\"dark_mode\"></q-icon></q-item-section>\n" +
        "                    <q-item-section>{{labels.switchDarkLight}}</q-item-section>\n" +
        "                    <q-item-section side><q-toggle dense :model-value=\"$q.dark.isActive\" @update:model-value=\"switchDarkLight()\"></q-toggle></q-item-section>\n" +
        "                </q-item>\n" +
        // the Theme: the Quasar themes the user may choose, the current one checked; a choice is saved and the page reloads in it
        "                <q-item v-if=\"themeMenuAllowed()\" id=\"m-account-theme\" clickable>\n" +
        "                    <q-item-section avatar><q-icon name=\"style\"></q-icon></q-item-section>\n" +
        "                    <q-item-section>{{labels.theme}}</q-item-section>\n" +
        "                    <q-item-section side><q-icon name=\"chevron_right\"></q-icon></q-item-section>\n" +
        "                    <q-menu anchor=\"top end\" self=\"top start\" id=\"m-account-theme-menu\"><q-list dense style=\"min-width:180px\">\n" +
        "                        <q-item v-for=\"theme in appearanceThemes()\" :key=\"theme.id\" :id=\"'m-theme-' + theme.id\" clickable v-close-popup=\"2\"\n" +
        "                                :active=\"theme.id === currentThemeId()\" @click=\"setScreenTheme(theme.id)\">\n" +
        "                            <q-item-section avatar><q-icon name=\"check\" :class=\"{invisible: theme.id !== currentThemeId()}\"></q-icon></q-item-section>\n" +
        "                            <q-item-section>{{theme.description}}</q-item-section>\n" +
        "                        </q-item>\n" +
        "                    </q-list></q-menu>\n" +
        "                </q-item>\n" +
        // the Appearance dialog: mode, color scheme, fonts, text sizes and the rest (m-appearance-dialog)
        // shown when the theme's policy leaves the user something to change
        "                <q-item v-if=\"appearanceMenuAllowed()\" id=\"m-account-appearance\" clickable v-close-popup @click=\"appearanceShow = true\">\n" +
        "                    <q-item-section avatar><q-icon name=\"palette\"></q-icon></q-item-section>\n" +
        "                    <q-item-section>{{labels.appearance}}…</q-item-section>\n" +
        "                </q-item>\n" +
        "                <q-item v-if=\"desktopPrinting\" clickable v-close-popup @click=\"configurePrinters\">\n" +
        "                    <q-item-section avatar><q-icon name=\"print\"></q-icon></q-item-section>\n" +
        "                    <q-item-section>{{desktopPrinting}}</q-item-section>\n" +
        "                </q-item>\n" +
        "                <q-item clickable v-close-popup @click=\"reLoginShowDialog\">\n" +
        "                    <q-item-section avatar><q-icon name=\"autorenew\"></q-icon></q-item-section>\n" +
        "                    <q-item-section>{{labels.reLogin}}</q-item-section>\n" +
        "                </q-item>\n" +
        "                <q-separator></q-separator>\n" +
        "                <q-item clickable tag=\"a\" :href=\"shell.logoutUrl\" :data-confirm=\"labels.logout + ' ' + userFullName + '?'\" @click=\"logoutClick\">\n" +
        "                    <q-item-section avatar><q-icon name=\"logout\" color=\"negative\"></q-icon></q-item-section>\n" +
        "                    <q-item-section class=\"text-negative\">{{labels.logout}}</q-item-section>\n" +
        "                </q-item>\n" +
        "                <q-separator></q-separator>\n" +
        "                <a class=\"block text-caption text-center q-pa-sm\" id=\"m-built-on\" href=\"https://www.moqui.org/\" target=\"_blank\" rel=\"noopener\">{{shell.builtOn}}</a>\n" +
        "            </q-list></q-menu>\n" +
        "        </q-btn>\n" +
        // the Assist toggle, rightmost (WebrootAssist.js, for a user who may use it); its right q-drawer (view LpR) below, the
        // screen context and assistReach its inputs (IronStone impl-drawers-commons R1)
        // the browser terminal's button while the user has sessions: its menu lists them (WebrootTerminal.js, Terminal-Fancy §10.4)
        "        <m-terminal-button v-if=\"terminalOn && !handheld\"></m-terminal-button>\n" +
        "        <m-assist-button v-if=\"assistOn && !handheld\"></m-assist-button>\n" +
        "    </q-toolbar></q-header>\n" +
        "\n" +
        // the screen menu (m-menu-drawer); mini (QUASAR_LEFT_MINI) is a rail of the path's icons, its toggle at the foot; docked,
        // its right border is dragged for its width (QUASAR_LEFT_WIDTH) and to the rail and back (leftResizeStart); below the
        // breakpoint the drawer is an overlay, never a rail, and has no toggle and no border to drag
        "    <q-drawer v-if=\"!handheld\" v-model=\"leftOpen\" side=\"left\" bordered :width=\"leftWidthShown\" :mini=\"leftMiniShown\" :mini-width=\"56\" :breakpoint=\"1023\">\n" +
        "        <div v-if=\"$q.screen.width > 1023\" class=\"m-drawer-resize\" :class=\"{'m-drawer-resize-active': leftResizing}\" role=\"separator\" aria-orientation=\"vertical\" tabindex=\"0\"\n" +
        "            :aria-label=\"labels.resizeMenu\" :aria-valuenow=\"leftMiniShown ? 56 : leftWidthShown\" aria-valuemin=\"56\" :aria-valuemax=\"leftWidthMax\" :title=\"labels.resizeMenu\"\n" +
        "            @pointerdown=\"leftResizeStart\" @keydown=\"leftResizeKey\" @dblclick=\"toggleLeftMini\"></div>\n" +
        "        <div class=\"column fit no-wrap\">\n" +
        "            <q-scroll-area class=\"col\"><m-menu-drawer :mini=\"leftMiniShown\"></m-menu-drawer></q-scroll-area>\n" +
        "            <div v-if=\"$q.screen.width > 1023\" class=\"m-drawer-foot\" :class=\"leftMini ? 'flex-center' : 'justify-end'\"><q-btn flat round dense size=\"sm\" color=\"grey-7\"\n" +
        "                    :icon=\"leftMini ? 'chevron_right' : 'chevron_left'\" :aria-label=\"leftMini ? labels.expandMenu : labels.collapseMenu\" @click=\"toggleLeftMini\">\n" +
        "                <q-tooltip>{{leftMini ? labels.expandMenu : labels.collapseMenu}}</q-tooltip></q-btn></div>\n" +
        "        </div>\n" +
        "    </q-drawer>\n" +
        "    <m-shell-assist v-if=\"assistOn\"></m-shell-assist>\n" +
        "\n" +
        "    <q-page-container id=\"m-canvas\">\n" +
        // an Assist canvas takes the page while the drawer stays docked; the page stays mounted under it (WebrootAssist.js)
        "        <q-page v-show=\"!assistCanvasShown\" class=\"q-pa-sm m-layout-page\"><m-subscreens-active></m-subscreens-active></q-page>\n" +
        "        <m-assist-canvas v-if=\"assistOn\"></m-assist-canvas>\n" +
        "        <m-shell-tray v-if=\"trayTabs.length\"></m-shell-tray>\n" +
        // calls: the ring bar, the LiveCall window and the call's audio on every screen (WebrootCall.js)
        "        <m-call-dock v-if=\"callsOn\"></m-call-dock>\n" +
        "    </q-page-container>\n" +
        "\n" +
        "</q-layout>\n" +
        // the floating windows (WebrootFloats.js, plans/archive/Terminal-Fancy.md §10.1): outside #m-canvas and over
        // the layout, below the dialogs, menus and notices; what floats is its owner's content, moved into a window's
        // body
        "<m-float-layer v-if=\"floatsOn\"></m-float-layer>\n" +
        // the screens in windows (WebrootFloats.js m-float-screens, Terminal-Fancy2 §4.8): each in its window's body
        "<m-float-screens v-if=\"floatsOn\"></m-float-screens>\n" +
        // the copy a terminal's program made that the browser refused, to copy by hand (WebrootTerminal.js)
        "<m-terminal-copy v-if=\"terminalOn\"></m-terminal-copy>\n" +
        // the floating terminals' views, each teleported into its window (WebrootTerminal.js, Terminal-Fancy2 §4.1)
        "<m-terminal-floats v-if=\"terminalOn && floatsOn\"></m-terminal-floats>\n" +
        "\n" +
        "<m-dialog v-model=\"reLoginShow\" width=\"400\" :title=\"labels.reLogin\">\n" +
        "    <div v-if=\"reLoginMfaData\">\n" +
        "        <div class=\"text-center q-pb-sm\">User <strong>{{username}}</strong> requires an authentication code, you have these options:</div>\n" +
        "        <div class=\"text-center q-pb-sm\">{{reLoginMfaData.factorTypeDescriptions.join(\", \")}}</div>\n" +
        "        <q-form @submit.prevent=\"reLoginVerifyOtp\" autocapitalize=\"off\" autocomplete=\"off\" class=\"q-gutter-y-sm\">\n" +
        "            <m-text-line v-model=\"reLoginOtp\" name=\"code\" type=\"password\" :label=\"labels.authenticationCode\"></m-text-line>\n" +
        "            <q-btn unelevated no-caps color=\"primary\" type=\"submit\" :label=\"labels.signIn\"></q-btn>\n" +
        "        </q-form>\n" +
        "        <div v-for=\"sendableFactor in reLoginMfaData.sendableFactors\" :key=\"sendableFactor.factorId\" class=\"q-pt-sm\">\n" +
        "            <q-btn unelevated no-caps dense class=\"m-btn-tonal\" :label=\"labels.sendCodeTo + ' ' + sendableFactor.factorOption\" @click.prevent=\"reLoginSendOtp(sendableFactor.factorId)\"></q-btn>\n" +
        "        </div>\n" +
        "    </div>\n" +
        "    <div v-else>\n" +
        "        <div class=\"text-center q-pb-sm\">{{t('Please sign in to continue as user')}} <strong>{{username}}</strong></div>\n" +
        "        <q-form @submit.prevent=\"reLoginSubmit\" autocapitalize=\"off\" autocomplete=\"off\" class=\"q-gutter-y-sm\">\n" +
        "            <m-text-line v-model=\"reLoginPassword\" name=\"password\" type=\"password\" :label=\"labels.password\"></m-text-line>\n" +
        "            <div><q-btn unelevated no-caps color=\"primary\" type=\"submit\" :label=\"labels.signIn\"></q-btn>\n" +
        "            <q-btn flat no-caps color=\"negative\" @click.prevent=\"reLoginReload\" :label=\"labels.reloadPage\"></q-btn></div>\n" +
        "        </q-form>\n" +
        "    </div>\n" +
        "</m-dialog>\n" +
        "\n" +
        // the palette, the quick-create dialog and the ? overlay of the keys
        "<m-shell-palette></m-shell-palette>\n" +
        "<m-shell-quick-create></m-shell-quick-create>\n" +
        "<m-shell-keys></m-shell-keys>\n" +
        "<m-appearance-dialog></m-appearance-dialog>\n" +
        "<m-user-status-dialog v-if=\"chatStatus\"></m-user-status-dialog>\n"
    });

    // The text of the suite shell when the page's labels (qapps.xml, localized there) do not have it.
    qvt.shellLabels = { terminal: "Terminal UI", menu: "Menu", applications: "Applications", allApplications: "All applications", search: "Search", quickCreate: "Create", paletteCreate: "Create: {label}",
        quickCreateFirst: "Create in this app", today: "Today", chat: "Chat", mail: "Mail", messages: "Messages", notifications: "Notifications", dialer: "Dialer", trayNotifications: "Alerts", trayDialer: "Call", missedCalls: "Missed calls", close: "Close", closeTray: "Close tray", undockTab: "Undock this tab", undockDrawer: "Undock drawer", openInWindow: "Open in a window",
        closeTopmost: "Close the dialog, menu or panel", keyboardShortcuts: "Keyboard shortcuts", keysEverywhere: "Everywhere", keysScreen: "This screen", recent: "Recent",
        keysList: "A list row", listMove: "Move to the row before or after", listEnds: "Go to the first or last row", listOpen: "Open the row", listEdit: "Edit the row",
        listSelect: "Select the row", listFind: "Find in the list", listNothingToOpen: "Nothing to open on this row", listKeysHint: "Up and Down move between rows, Enter opens, e edits, Space selects, f finds",
        recordPrevious: "Previous record", recordNext: "Next record", recordOf: "{n} of {total}", recordFirst: "This is the list's first record",
        recordLast: "This is the list's last record", recordFirstOfPage: "This is the first record of the list's page; the page before is on the list",
        recordLastOfPage: "This is the last record of the list's page; the next page is on the list",
        screens: "Screens", savedFinds: "Saved finds", actions: "Actions", more: "More", noResults: "Nothing found",
        paletteHint: "Search screens, records and actions", paletteEmpty: "Type to search screens, records, people and actions",
        paletteKeys: "↑ ↓ to move, Enter to open, Ctrl+Enter in a new tab", assist: "Assist", askAssist: "Ask {name}",
        expandMenu: "Expand the menu", collapseMenu: "Collapse the menu", resizeMenu: "Resize the menu",
        // the account menu's Theme, and the Appearance dialog
        theme: "Theme", appearance: "Appearance", appearanceMode: "Mode", modeLight: "Light", modeDark: "Dark", modeAuto: "Auto (system)", colorScheme: "Color scheme",
        accentColor: "Accent color", schemeColor: "Scheme color", fonts: "Fonts",
        fontsRemote: "A font marked with a host, such as (Google), is downloaded from that host's servers once chosen; the others are served from here.",
        fontBody: "Text", fontHeading: "Headings", fontMono: "Code",
        themeDefault: "Theme default", textSize: "Text size", sizeSmall: "Small text (tables, captions)", sizeLarge: "Large text (headings)",
        density: "Density", densityComfortable: "Comfortable", densityCompact: "Compact", motion: "Motion", motionAuto: "Follow the system",
        motionReduce: "Reduce", motionFull: "Full", readability: "Readability", lineRelaxed: "Relaxed line spacing", linksUnderline: "Underline links",
        corners: "Corners", cornersDefault: "Rounded", cornersSquare: "Square", cornersRound: "More rounded", resetDefaults: "Reset to defaults", done: "Done",
        terminalKeys: "Terminal keys", keysModern: "Modern", keysClassic: "Classic (green screen)", terminalKeysHint: "For the terminal client: moqui tui, and over SSH" };

    const rootOptions = (config) => ({
        data() {
            return {
                basePath: config.basePath || "", linkBasePath: config.linkBasePath || "", currentPathList: [], extraPathList: [], currentParameters: {}, bodyParameters: null,
                activeSubscreens: [], navMenuList: [], navHistoryList: [], navPlugins: [], accountPlugins: [], notifyHistoryList: [],
                lastNavTime: Date.now(), loading: 0, currentLoadRequest: null, menuLoadGeneration: 0, menuAnswered: 0, historyUrl: null, activeContainers: {}, urlListeners: [],
                moquiSessionToken: config.sessionToken || "", appHost: config.appHost || "", appRootPath: config.appRootPath || "", userId: config.userId || "",
                username: config.username || "", locale: config.locale || "en", userFullName: config.userFullName || "",
                desktopPrinting: config.userId && root.moquiDesktop?.printing ? locText("Desktop printers…") : "",
                terminalUrl: config.terminalUrl || "", pushOn: !!(config.userId && moqui.push && !root.moquiDesktop),
                reLoginShow: false, reLoginPassword: null, reLoginMfaData: null, reLoginOtp: null,
                // the sign-out under way (signOutNow)
                signingOut: null,
                notificationClient: null, sessionTokenBc: null, leftOpen: !!config.leftOpen, leftMini: !!config.leftMini,
                // the drawer's width (QUASAR_LEFT_WIDTH), and while its border is dragged
                leftWidth: moqui.drawerWidth(config.leftWidth), leftResizing: false, leftResizeTimer: null, leftResizeFrom: null,
                // the m-screen-context registrations, oldest first; formsVersion changes as the forms of the screens come and go
                screenContexts: [], formsVersion: 0,
                // the suite shell: shellData (fetched once per page load and after a re-login) and the latest counts; the palette;
                // the tray's open state, tab, the tabs loaded once and their scroll positions; the quick-create dialog; the ? overlay
                shellData: null, shellCounts: {}, paletteOpen: false,
                // the palette's Recent from the server (loadRecentRecords): null until answered, and when it was last asked
                recentRecords: null, recentRecordsAt: 0, recentPending: null,
                trayOpen: false, trayTab: "", trayMounted: false, trayLoaded: {}, trayScroll: {},
                quickCreateShow: false, quickCreateUrl: "", quickCreateTitle: "", pageContext: null, browseOpenedTray: false, keysHelpShow: false, appearanceShow: false,
                // the list a record was opened from, for [ and ] (moqui.recordWalk), kept for the tab
                recordWalk: recordWalk.load(),
                shell: Object.assign({ logoUrl: "", title: "", logoutUrl: "/Login/logout", builtOn: "" }, config.shell), labels: Object.assign({}, qvt.shellLabels, config.labels)
            };
        },
        // the page's screen for inject: ["mScreen"] (moqui.urlScreen; a container provides its own): the current path and parameters
        provide() {
            const vm = this;
            return { mScreen: { get url() { const search = vm.currentSearch; return vm.currentPath + (search ? "?" + search : ""); },
                get path() { return vm.currentPath; }, get parameters() { return vm.currentParameters; }, containerId: null } };
        },
        methods: {
            onPopState() {
                // A native fragment link also fires popstate. Keep its DOM, unsaved fields and native scroll intact;
                // setUrl intentionally reloads when called with the current screen URL.
                if (historyKey() === (this.historyUrl == null ? this.currentLinkUrl : this.historyUrl)) return;
                this.setUrl(root.location.pathname + root.location.search, null, null, false);
            },
            // the address bar as it is now, after a push or replace of history or a load from it (see historyKey)
            rememberHistory() { this.historyUrl = historyKey(); },
            // load: the act of Assist's that goes there (moqui.actLoad while its event runs): the menu data, the screens and what they ask
            // to fill themselves go with it. Any other navigation, the user's, has none.
            setUrl(url, bodyParameters, onComplete, pushState = true, load = moqui.actLoad) {
                this.navLoad = load;
                // a dialog asked by the next URL opens again (moqui.openedDialogs)
                moqui.openedDialogs.clear();
                // cancel the load that is going on
                if (this.currentLoadRequest) {
                    this.currentLoadRequest.abort();
                    this.currentLoadRequest = null;
                    this.loading = 0;
                }
                // always set bodyParameters, null when there are none, to clear the last ones
                this.bodyParameters = bodyParameters;
                url = this.getLinkPath(url);
                // a vault screen loads as a new page unless this page was served as one, so it runs under the vault screens' policy;
                // the body parameters go with it (kept for the new page's first setUrl in this tab only) and onComplete is told now
                if (moqui.isVaultPath(url) && !moqui.vaultDocument && moqui.parseHref(url).path !== moqui.documentPath) {
                    if (bodyParameters && !moqui.isEmptyObject(bodyParameters)) {
                        try { root.sessionStorage.setItem(PAGE_BODY_KEY, JSON.stringify({ url, body: bodyParameters })); } catch (e) { /* none kept */ }
                    }
                    if (onComplete) {
                        const target = moqui.parseHref(url);
                        const names = target.path.split("/").filter((name) => name.length > 0);
                        onComplete({ name: names[names.length - 1], meta: {}, path: target.path, hash: "", query: moqui.searchToObj(target.search),
                            params: bodyParameters || {}, fullPath: url, matched: [{ path: target.path }], redirectedFrom: this.currentPath });
                    }
                    if (pushState) root.location.assign(url);
                    else root.location.replace(url);
                    return;
                }
                // a navigation span of real-user monitoring (WebrootRum.js), whose requests are its children
                if (moqui.rum && moqui.rum.navigate) moqui.rum.navigate(url);
                if (this.currentLinkUrl === url && url !== this.linkBasePath) {
                    // the same URL again is a reload: a cached (server-static) target screen makes a new use with fresh data too
                    this.reloadTarget = true;
                    formFocus.reload();
                    this.reloadSubscreens();
                    this.rememberHistory();
                    if (onComplete) this.callOnComplete(onComplete, this.currentPath);
                    return;
                }
                formFocus.navigate();
                const redirectedFrom = this.currentPath;
                // what is shown now, for a path that turns out to be no screen (leaveShell)
                const shown = { href: root.location.href, pathList: this.currentPathList, extraPathList: this.extraPathList,
                    parameters: this.currentParameters, containers: this.activeContainers };
                const urlInfo = moqui.parseHref(url);
                // the extra path comes from the menu data when the screen has one
                this.extraPathList = [];
                // currentSearch before currentPath so that it is there when the path changes
                this.currentSearch = urlInfo.search;
                this.currentPath = urlInfo.path;
                const srch = this.currentSearch;
                const screenUrl = this.currentPath + (srch.length > 0 ? "?" + srch : "");
                if (!screenUrl || screenUrl.length === 0) return;
                this.lastNavTime = Date.now();
                this.activeContainers = {};
                // a link or a response that goes to another screen closes the quick-create dialog
                this.quickCreateShow = false;

                // the menu data changes, and that changes the screens and subscreens shown
                const menuDataUrl = this.appRootPath && this.appRootPath.length && screenUrl.indexOf(this.appRootPath) === 0 ?
                    this.appRootPath + "/menuData" + screenUrl.slice(this.appRootPath.length) : "/menuData" + screenUrl;
                // Menu requests outlive a screen-template abort. Only the latest request may choose the visible route.
                const menuGeneration = ++this.menuLoadGeneration;
                moqui.request(menuDataUrl, { load }).then((result) => {
                    if (menuGeneration !== this.menuLoadGeneration) return;
                    if (Array.isArray(result.json)) {
                        const last = result.json[result.json.length - 1];
                        if (last && last.leavesScreen && moqui.isEmptyObject(bodyParameters || {})) {
                            this.leaveShell(screenUrl, shown, pushState);
                            if (onComplete) this.callOnComplete(onComplete, redirectedFrom);
                            return;
                        }
                        this.navMenuList = result.json;
                        // the path below is this answer's now, and its screens load (Assist reads the page only then)
                        this.menuAnswered = menuGeneration;
                        if (onComplete) this.callOnComplete(onComplete, redirectedFrom);
                    }
                }, (err) => {
                    if (menuGeneration === this.menuLoadGeneration) moqui.handleAjaxError(err);
                });

                if (pushState) root.history.pushState(null, this.ScreenTitle, url);
                this.rememberHistory();
                this.urlListeners.forEach((callback) => callback(url, this));
                root.document.documentElement.scrollTop = 0;
                root.document.body.scrollTop = 0;
            },
            // A path that ends in a transition that answers no screen (leavesScreen in the menu data: a download, a record
            // link's resolver, followed from a toast or a plain link) is the browser's own request, under the screens' path.
            // The shell goes back to what it shows, in its history too: a download leaves this page where it was, and Back
            // from another page returns to it.
            leaveShell(screenUrl, shown, pushState) {
                this.currentParameters = shown.parameters;
                this.currentPathList = shown.pathList;
                this.extraPathList = shown.extraPathList;
                this.activeContainers = shown.containers;
                if (pushState) {
                    root.history.replaceState(null, this.ScreenTitle, shown.href);
                    this.rememberHistory();
                    this.urlListeners.forEach((callback) => callback(this.currentLinkUrl, this));
                }
                this.replacePage(screenUrl);
            },
            replacePage(url) { root.location.replace(url); },
            callOnComplete(onComplete, redirectedFrom) {
                if (!onComplete) return;
                const route = this.getRoute();
                if (redirectedFrom) route.redirectedFrom = redirectedFrom;
                onComplete(route);
            },
            getRoute() {
                return { name: this.currentPathList[this.currentPathList.length - 1], meta: {}, path: this.currentPath, hash: "", query: this.currentParameters,
                    params: this.bodyParameters || {}, fullPath: this.currentLinkUrl, matched: [{ path: this.currentPath }] };
            },
            setParameters(parmObj) {
                this.navLoad = moqui.actLoad;
                if (parmObj) {
                    this.currentParameters = Object.assign({}, this.currentParameters, parmObj);
                    // no change of path, so the parameters of the latest history item change
                    const curUrl = this.currentLinkUrl;
                    const curHistoryItem = this.navHistoryList[0];
                    if (curHistoryItem) curHistoryItem.pathWithParams = curUrl;
                    root.history.pushState(null, (curHistoryItem && curHistoryItem.title) || "", curUrl);
                    this.rememberHistory();
                }
                this.reloadSubscreens();
            },
            addSubscreen(saComp) {
                saComp.pathIndex = this.activeSubscreens.length;
                // this also makes the first load of an m-subscreens-active
                saComp.loadActive();
                this.activeSubscreens.push(saComp);
            },
            reloadSubscreens() {
                const fullPathList = this.currentPathList;
                const activeSubscreens = this.activeSubscreens;
                if (fullPathList.length === 0 && activeSubscreens.length > 0) {
                    activeSubscreens.splice(1);
                    activeSubscreens[0].loadActive();
                    return;
                }
                for (let i = 0; i < activeSubscreens.length; i++) {
                    // The placeholder just beyond the route must clear its old child and remain registered for a later visit.
                    if (i > fullPathList.length) break;
                    // the first one that loads clears the rest, whose placeholders will register and load
                    if (activeSubscreens[i].loadActive()) { activeSubscreens.splice(i + 1); break; }
                }
            },
            goPreviousScreen() {
                const currentPath = this.currentPath;
                const prev = this.navHistoryList.find((item) => item.pathWithParams.indexOf(currentPath) < 0);
                if (prev && prev.pathWithParams && prev.pathWithParams.length) this.setUrl(prev.pathWithParams);
            },
            // a container component has reload(), load(url) and hide()
            addContainer(contId, comp) { this.activeContainers[contId] = comp; },
            // an unmounted container takes its registration back, unless another has the id since
            removeContainer(contId, comp) { if (this.activeContainers[contId] === comp) delete this.activeContainers[contId]; },
            // _screen is the screen the page shows: a dialog's form reloads the page behind it in place (the local-map dialog's Save location)
            reloadContainer(contId) {
                if (contId === "_screen") { this.reloadSubscreens(); return; }
                const comp = this.activeContainers[contId]; if (comp) comp.reload(); else console.error("Container with ID " + contId + " not found, not reloading");
            },
            loadContainer(contId, url, method) { const comp = this.activeContainers[contId]; if (comp) comp.load(url, method); else console.error("Container with ID " + contId + " not found, not loading url " + url); },
            hideContainer(contId) { const comp = this.activeContainers[contId]; if (comp && comp.hide) comp.hide(); else console.error("Container with ID " + contId + " not found, not hiding"); },

            // The context of a screen, from its m-screen-context: a new key is the latest registration, a known one keeps its place.
            // load: the act of Assist's that drew the screen, whose record is not noted as the user's latest
            setScreenContext(key, value, load) {
                this.contextLoad = load || null;
                const entry = { key, value: Object.assign({}, value) };
                const index = this.screenContexts.findIndex((item) => item.key === key);
                if (index >= 0) this.screenContexts.splice(index, 1, entry); else this.screenContexts.push(entry);
            },
            removeScreenContext(key) {
                const index = this.screenContexts.findIndex((item) => item.key === key);
                if (index >= 0) this.screenContexts.splice(index, 1);
            },

            // ---- the suite shell (docs/ui/Qvt-Client.md, "Shell data and providers") ----

            // The shell data of the page: the apps, their providers, the theme's shell values and the first counts. Fetched
            // once when the page starts and again after a re-login; the keys of the providers are registered from it.
            loadShellData() {
                return moqui.request(this.appRootPath + "/shellData").then((result) => {
                    const data = result.json && moqui.isPlainObject(result.json) ? result.json : null;
                    if (!data) return;
                    this.shellData = { apps: Array.isArray(data.apps) ? data.apps : [], shell: moqui.isPlainObject(data.shell) ? data.shell : {}, counts: data.counts,
                        tui: moqui.isPlainObject(data.tui) ? data.tui : {} };
                    this.shellCounts = moqui.isPlainObject(data.counts) ? data.counts : {};
                    this.registerProviderKeys();
                    this.restoreTray();
                    this.loadShellIndicators();
                    // the palette's Recent, asked anew for this session's user: once the page has settled, only when the palette
                    // was opened before in this browser session (palette.recentUsed); else as it opens
                    this.recentRecords = null;
                    this.recentPending = null;
                    this.recentRecordsAt = 0;
                    clearTimeout(this.recentTimer);
                    if (palette.recentUsed()) this.recentTimer = setTimeout(() => this.loadRecentRecords(), 3000);
                }, moqui.handleAjaxError);
            },
            // The palette's Recent (palette.recentRows): /apps/recentRecords, asked as the palette opens once the answer is a minute
            // old (palette.recentDue), and a moment after the shell data once the palette has been opened in the session, in the
            // background: the palette shows the answer it has (else the tab's history) and never waits, and an open renders no
            // screen on the server while the answer is fresh. An answer that comes while the palette is open waits for its next
            // opening (recentPending), so no row moves under the user. Only the answer to the last ask is taken; a failure keeps
            // what was there until the next minute.
            loadRecentRecords() {
                const now = Date.now();
                if (!this.userId || !palette.recentDue(this.recentRecordsAt, now)) return null;
                this.recentRecordsAt = now;
                const ask = this.recentAsk = (this.recentAsk || 0) + 1;
                return moqui.request(this.appRootPath + "/apps/recentRecords").then((result) => {
                    if (ask !== this.recentAsk) return;
                    if (!result.json || !Array.isArray(result.json.records)) return;
                    if (this.paletteOpen) this.recentPending = result.json.records;
                    else this.recentRecords = result.json.records;
                }, (err) => { console.info("recent records not read", err && err.status); });
            },
            // The indicators of the server (/shellIndicators: the shell-indicator providers), set as the shell's own: asked
            // when the shell data is, when the notification socket opens again, after the soonest refreshInSeconds they name
            // (relative, so the server's clock and this one need not agree), and on a push whose topic starts with a refreshOn
            // topicPrefix of a provider and whose event is one of its events; one no longer answered is taken off. Only the
            // answer to the last ask is taken.
            loadShellIndicators() {
                if (!this.userId) return null;
                clearTimeout(this.indicatorTimer);
                const ask = this.indicatorAsk = (this.indicatorAsk || 0) + 1;
                return moqui.request(this.appRootPath + "/shellIndicators").then((result) => {
                    if (ask !== this.indicatorAsk) return;
                    clearTimeout(this.indicatorTimer);
                    this.indicatorFailures = 0;
                    const json = result.json && moqui.isPlainObject(result.json) ? result.json : {};
                    const keys = [];
                    let next = null;
                    (Array.isArray(json.indicators) ? json.indicators : []).forEach((given) => {
                        if (!moqui.isPlainObject(given) || !moqui.shellIndicators.set(given.key, Object.assign({}, given, { action: { url: given.url }, source: "server" }))) return;
                        keys.push(String(given.key));
                        const seconds = Number(given.refreshInSeconds);
                        if (Number.isFinite(seconds) && seconds >= 0 && (next === null || seconds < next)) next = seconds;
                    });
                    moqui.shellIndicators.list().filter((item) => item.source === "server" && keys.indexOf(item.key) < 0).forEach((item) => moqui.shellIndicators.remove(item.key));
                    this.indicatorRules = (Array.isArray(json.refreshOn) ? json.refreshOn : []).filter((rule) => moqui.isPlainObject(rule) && moqui.isString(rule.topicPrefix) && rule.topicPrefix)
                        .map((rule) => ({ topicPrefix: rule.topicPrefix, events: Array.isArray(rule.events) ? rule.events.map(String) : null }));
                    if (next !== null) this.indicatorTimer = setTimeout(() => this.loadShellIndicators(), Math.min(Math.max(next * 1000 + 1000, 5000), 86400000));
                    this.noteHostSending();
                }, (err) => {
                    console.info("shell indicators not loaded", err && err.status);
                    // the last ask failed: asked again after a minute, doubling to half an hour, so a chip does not stay as
                    // it was; not when the user is signed out or refused (401, 403), which the next sign-in reads again
                    const status = err && err.status;
                    if (ask === this.indicatorAsk && status !== 401 && status !== 403) {
                        this.indicatorFailures = (this.indicatorFailures || 0) + 1;
                        clearTimeout(this.indicatorTimer);
                        this.indicatorTimer = setTimeout(() => this.loadShellIndicators(), Math.min(60000 * Math.pow(2, this.indicatorFailures - 1), 1800000));
                    }
                });
            },
            // The Android app's location service sends live location shares from the phone after Maps closes
            // (plans/archive/Location-Sharing.md §3.4, moquiDesktop.location): Maps' "Sharing location" chip says "sending from this
            // phone" while it does, read from the app at each load of the indicators (a share's start, change and end are
            // among their pushes), so the note goes when the service stops with Maps closed.
            noteHostSending() {
                const native = window.moquiDesktop && window.moquiDesktop.location;
                if (!native || typeof native.status !== "function") return;
                const text = locText("sending from this phone");
                Promise.resolve(native.status()).then((list) => {
                    // its own words by source, beside Maps' and Chat's (noteFrom), so none clears another's
                    moqui.shellIndicators.noteFrom("locationSharing", "host", Array.isArray(list) && list.length ? text : null);
                }, () => {});
            },
            indicatorClick(indicator) {
                const item = moqui.shellIndicators.get(indicator.key);
                if (!item) return;
                if (item.onClick) { try { item.onClick(item); } catch (err) { console.warn("A shell indicator's action failed", err); } return; }
                if (item.url) this.setUrl(item.url);
            },
            // whether a push names a topic and an event an indicator provider asked to be read again on
            indicatorRefreshFor(topic, jsonObj) {
                if (!this.indicatorRules || !this.indicatorRules.length) return false;
                let message = jsonObj.message;
                if (moqui.isString(message)) { try { message = JSON.parse(message); } catch (err) { message = null; } }
                const event = moqui.isPlainObject(message) && message.event !== undefined ? String(message.event) : "";
                return this.indicatorRules.some((rule) => topic.indexOf(rule.topicPrefix) === 0 && (!rule.events || rule.events.indexOf(event) >= 0));
            },
            // the counts alone, for the poll while the notification socket is down; nothing without a counts service
            loadShellCounts() {
                if (!this.shellData || this.shellData.counts === null || this.shellData.counts === undefined) return null;
                return moqui.request(this.appRootPath + "/shellCounts").then((result) => {
                    const counts = result.json && moqui.isPlainObject(result.json.counts) ? result.json.counts : null;
                    if (counts) this.shellCounts = counts;
                }, (err) => console.info("shell counts not loaded", err && err.status));
            },
            pollShellCounts() {
                if (this.notificationClient && this.notificationClient.isOpen()) return;
                this.loadShellCounts();
                this.reloadShownTrayTabs();
            },
            // the tabs in view: the tray's open tab and every floated one (a floated tab refreshes as a docked one, §10.6)
            reloadShownTrayTabs() {
                const keys = ((this.trayOpen || this.trayFloatShown(this.trayTab)) && !this.trayFloating[this.trayTab] ? [this.trayTab] : []).concat(Object.keys(this.trayFloating));
                keys.forEach((key) => this.reloadTrayTab(key));
            },
            // A message of the notification socket: shellCounts sets the badges and reloads the open tab; todayItems, a chatRoom:
            // topic, notifications and the apps' notification-topic providers reload their tab. A chat signal (typing, read) does
            // not, nor a chat event while a screen listens to the chat store (moqui.chat.trayReloads).
            onShellNotification(jsonObj) {
                const topic = jsonObj && jsonObj.topic ? String(jsonObj.topic) : "";
                if (!topic) return;
                if (this.indicatorRefreshFor(topic, jsonObj)) {
                    clearTimeout(this.indicatorDebounce);
                    this.indicatorDebounce = setTimeout(() => this.loadShellIndicators(), 500);
                }
                if (topic === "shellCounts") {
                    let counts = jsonObj.message;
                    if (moqui.isString(counts)) { try { counts = JSON.parse(counts); } catch (err) { counts = null; } }
                    if (moqui.isPlainObject(counts)) this.shellCounts = counts;
                    this.reloadShownTrayTabs();
                } else if (topic === "todayItems") this.reloadTrayTab("today");
                else if (topic.indexOf("chatRoom:") === 0) { if (!moqui.chat || moqui.chat.trayReloads(jsonObj)) this.reloadTrayTab("chat"); }
                else if (topic === "notifications" || this.shellNotificationTopics.indexOf(topic) >= 0) this.reloadTrayTab("notifications");
            },
            // a count of shellCounts: a number, or a map's total or count
            countOf(key) {
                const value = this.shellCounts ? this.shellCounts[key] : null;
                if (moqui.isPlainObject(value)) return Number(value.total !== undefined ? value.total : value.count) || 0;
                return Number(value) || 0;
            },
            countText(key) { const count = this.countOf(key); return count > 99 ? "99+" : String(count); },
            // a header button's badge: the sum of its counts
            counterCount(counter) { return (counter.counts || [counter.key]).reduce((sum, key) => sum + this.countOf(key), 0); },
            counterText(counter) { const count = this.counterCount(counter); return count > 99 ? "99+" : String(count); },
            // a /qapps link of the shell data as a path to load a screen from (/apps)
            shellLoadPath(url) {
                const text = String(url || "");
                const link = this.linkBasePath;
                if (link && (text === link || text.indexOf(link + "/") === 0 || text.indexOf(link + "?") === 0)) return this.basePath + text.slice(link.length);
                return text;
            },

            openPalette() { this.paletteOpen = true; },
            openTray(key) {
                if (!this.trayTabs.some((tab) => tab.key === key)) return;
                // a floated tab: its window shows and is raised in place of the tray (§10.6)
                const float = this.trayFloating[key] ? moqui.floats.find("tray", key) : null;
                if (float) { moqui.floats.focus(float.id); return; }
                this.trayTab = key;
                this.trayLoaded[key] = true;
                this.trayMounted = true;
                this.trayOpen = !this.trayGroup;
                if (this.trayGroup) moqui.floats.focus(this.trayGroup.id);
                this.saveTray();
            },
            closeTray() { this.trayOpen = false; this.saveTray(); },
            // key null: the one tray button of a phone header, which closes the tray, or opens it on its last tab (else the first)
            // A floated tab's button shows, raises or hides its window; with every tab floated the tray has nothing to open.
            onPageContext(event) {
                const detail = (event && event.detail) || {};
                const url = String(detail.url || "");
                if (!/^https?:\/\//i.test(url)) return;
                this.pageContext = { url, title: String(detail.title || "").slice(0, 300), text: String(detail.text || "").slice(0, 4000), at: Date.now() };
                const item = detail.open ? this.quickCreateItems.find((one) => one.kind === detail.open) : null;
                if (item) this.openQuickCreate(item);
            },
            onAssistContext(event) {
                if (moqui.assist && moqui.assist.withWebContext) moqui.assist.withWebContext((event && event.detail) || {});
            },
            onBrowse(event) {
                const detail = (event && event.detail) || {};
                if (detail.column) {
                    const tab = this.trayTabs.some((t) => t.key === detail.tab) ? detail.tab
                        : this.trayDockedTabs.some((t) => t.key === this.trayTab) ? this.trayTab : (this.trayDockedTabs[0] || {}).key;
                    if (!this.trayOpen) this.browseOpenedTray = true;
                    if (tab) this.openTray(tab);
                } else if (this.browseOpenedTray) {
                    this.browseOpenedTray = false;
                    this.closeTray();
                }
            },
            toggleTray(key) {
                if (key === null || key === undefined) {
                    const docked = this.trayDockedTabs;
                    if (this.trayOpen) this.closeTray();
                    else if (!docked.length && this.trayTabs.length) this.openTray(this.trayTabs[0].key);
                    else if (docked.length) this.openTray(docked.some((tab) => tab.key === this.trayTab) ? this.trayTab : docked[0].key);
                    return;
                }
                if (this.trayFloating[key]) { moqui.floats.toggle("tray", key); return; }
                if (this.trayOpen && this.trayTab === key) this.closeTray(); else this.openTray(key);
            },
            // a header button's tab floating and in view
            trayFloatShown(key) {
                const float = key && this.trayFloating[key] ? moqui.floats.find("tray", key) :
                    key === this.trayTab ? this.trayGroup : null;
                return !!float && moqui.floats.shown(float);
            },
            // the float body a tab's teleport targets, while it floats and the body is mounted (moqui.floats.target)
            trayFloatTarget(key) { return this.trayFloating[key] ? moqui.floats.target("tray", key) : null; },
            undockTrayGroup(restore) {
                const floats = this.trayFloatKind();
                if (!floats || !floats.canFloat() || !this.trayTabs.length) return false;
                const current = this.trayDockedTabs.find(tab => tab.key === this.trayTab) || this.trayDockedTabs[0];
                const id = floats.open("trayGroup", "", { restore: !!restore });
                if (!id) return false;
                this.trayOpen = false;
                this.trayMounted = true;
                this.trayTab = current?.key || "";
                if (current) this.trayLoaded[current.key] = true;
                else floats.hide(id);
                this.saveTray();
                return true;
            },
            // Undock (§10.6): the tab becomes a float, 400 by 560 at the right to start, with the tab's label and its count, and
            // leaves the strip; the tray, when it was open on it, closes. restore: at a load, as it was. Answers whether it floats.
            undockTrayTab(key, restore) {
                const floats = this.trayFloatKind();
                if (!floats || !floats.canFloat() || !this.trayTabs.some((tab) => tab.key === key)) return false;
                this.trayLoaded[key] = true;
                this.trayMounted = true;
                if (!floats.open("tray", key, { restore: !!restore })) return false;
                if (this.trayTab === key) {
                    const next = this.trayDockedTabs[0];
                    this.trayTab = next ? next.key : "";
                    this.trayOpen = false;
                    if (this.trayGroup) {
                        if (next) this.trayLoaded[next.key] = true;
                        else floats.hide(this.trayGroup.id);
                    }
                }
                this.saveTray();
                return true;
            },
            // The float kind of the tray's tabs: in Assist's reach (a floated Chat is read as the docked one, D18); Dock puts the tab
            // back and opens the tray on it, Close puts it back in the strip and leaves the tray as it was.
            trayFloatKind() {
                const floats = moqui.floats;
                if (!floats) return null;
                const tabOf = (key) => this.trayTabs.find((tab) => tab.key === key) || {};
                if (!floats.kinds.tray || floats.kinds.tray.owner !== this) floats.register("tray", { owner: this, inReach: true, place: "right",
                    defaultSize: { w: 400, h: 560 }, minSize: { w: 280, h: 240 },
                    title: (key) => tabOf(key).label || key, icon: (key) => tabOf(key).icon,
                    badge: (key) => (this.countOf(key) ? this.countText(key) : ""),
                    dock: (shown, key) => {
                        if (shown || (this.trayGroup && !this.trayTab)) this.openTray(key);
                        else this.saveTray();
                    },
                    // dragged to the right edge it docks: the tray panel's strip at the right of the canvas
                    home: () => {
                        const area = floats.state.area;
                        const canvas = root.document && root.document.getElementById("m-canvas");
                        const box = canvas ? canvas.getBoundingClientRect() : null;
                        const right = box && box.width ? Math.min(box.right, area.x + area.w) : area.x + area.w;
                        const w = Math.min(400, area.w);
                        return { edge: "right", rect: { x: right - w, y: area.y, w, h: area.h } };
                    } });
                if (!floats.kinds.trayGroup || floats.kinds.trayGroup.owner !== this) floats.register("trayGroup", {
                    owner: this, inReach: true, place: "right", defaultSize: { w: 420, h: 620 }, minSize: { w: 320, h: 280 },
                    title: () => this.trayDockedTabs.map(tab => tab.label).join(" · "), icon: "sym_o_dock_to_right",
                    badge: () => this.trayDockedTabs.reduce((sum, tab) => sum + this.countOf(tab.key), 0),
                    home: floats.kinds.tray.home,
                    dock: (shown) => { if (shown) this.openTray(this.trayTab); else this.closeTray(); }
                });
                return floats;
            },
            reloadTrayTab(key) { if (key && this.trayLoaded[key] && this.shellTray) this.shellTray.reload(key); },
            keepTrayScroll(key, top) {
                this.trayScroll[key] = top;
                clearTimeout(this.traySaveTimer);
                this.traySaveTimer = setTimeout(() => this.saveTray(), 250);
            },
            // the tray's state for a reload of the page, in sessionStorage (each tab of the browser its own); none when storage is off
            saveTray() {
                try { root.sessionStorage.setItem("moqui.shell.tray", JSON.stringify({ open: this.trayOpen, tab: this.trayTab, scroll: this.trayScroll })); } catch (err) { /* no storage */ }
            },
            // Restore detached tabs first, then their group. Opening a minimized group would raise it.
            restoreTray() {
                let saved = null;
                try { saved = JSON.parse(root.sessionStorage.getItem("moqui.shell.tray") || "null"); } catch (err) { saved = null; }
                if (moqui.isPlainObject(saved) && moqui.isPlainObject(saved.scroll)) this.trayScroll = Object.assign({}, saved.scroll);
                if (moqui.floats) this.trayTabs.forEach((tab) => { if (moqui.floats.wasFloated("tray", tab.key)) this.undockTrayTab(tab.key, true); });
                const selected = this.trayDockedTabs.find(tab => tab.key === saved?.tab);
                if (selected) this.trayTab = selected.key;
                if (moqui.floats?.wasFloated("trayGroup", "")) this.undockTrayGroup(true);
                else if (selected && saved.open) this.openTray(selected.key);
            },

            // This screen in a window of its own (Terminal-Fancy2 §4.8): it loads anew there, and its links open in the page.
            openScreenWindow() {
                if (moqui.floats) moqui.floats.openScreen(this.currentLinkUrl, this.headerTitle || "");
            },
            // The record of the screen shown, posted once for each record and screen (/apps/recentRecord: HomeServices.note#RecentRecord
            // keeps it for an app home's recent-records); the screen's path under the apps root and its parameters, a peek or
            // tree level left out. Its answer is not waited for, and a failure is only logged.
            noteRecentRecord(record) {
                if (!record || !record.entity || !record.id || !this.userId || (this.contextLoad && this.contextLoad.live)) return null;
                const link = this.linkBasePath || "";
                const path = String(this.currentLinkPath || "");
                const under = link && path.indexOf(link + "/") === 0 ? path.slice(link.length + 1) : path.replace(/^\/+/, "");
                const key = [record.entity, record.id, under].join("\u0001");
                if (!under || key === this.recentRecordKey) return null;
                this.recentRecordKey = key;
                const parameters = Object.assign({}, this.currentParameters || {});
                recordWalk.CLIENT_STATE.forEach((name) => { delete parameters[name]; });
                // first in the palette's Recent at once (the server lists it from its next ask)
                const names = under.split("/");
                this.recentRecords = palette.recentNoted(this.recentRecords, { app: names[0], path: names.slice(1).join("/"), parameters,
                    recordEntity: record.entity, recordId: record.id, title: record.title || record.id });
                return moqui.request(this.appRootPath + "/apps/recentRecord", { method: "POST", params: { moquiSessionToken: this.moquiSessionToken,
                    recordEntity: record.entity, recordId: record.id, recordTitle: record.title || "", screenPath: under,
                    screenParameters: JSON.stringify(parameters) } }).then(null, (err) => { console.info("recent record not kept", err && err.status); });
            },
            // A + menu kind: its screen in the quick-create dialog, with the record of the screen context as parameters.
            openQuickCreate(item) {
                if (!item || !item.url) return;
                const record = this.screenRecord;
                const params = {};
                if (record) {
                    params.recordEntity = record.entity;
                    params.recordId = record.id;
                    if (record.title) params.recordTitle = record.title;
                }
                // a web page the desktop app handed over on the user's ask (moqui-page-context), once, for a while
                const page = this.pageContext;
                if (page && Date.now() - page.at < 600000) {
                    params.pageUrl = page.url;
                    if (page.title) params.pageTitle = page.title;
                    if (page.text) params.pageText = page.text;
                }
                this.pageContext = null;
                const search = moqui.objToSearch(params);
                const url = this.shellLoadPath(item.url);
                this.quickCreateTitle = item.label || "";
                this.quickCreateUrl = url + (search ? (url.indexOf("?") > 0 ? "&" : "?") + search : "");
                this.quickCreateShow = true;
            },

            // The shell's own keys: the palette (not inside a rich-text editor, whose Ctrl+K is its own), Esc, ? and c.
            shellKeyBindings() {
                const labels = this.labels;
                return [
                    { keys: "Mod+K", action: "palette", label: labels.search, notInEditor: true, run: () => { this.openPalette(); } },
                    { keys: "Esc", action: "close", label: labels.closeTopmost, run: () => this.closeTopmost() },
                    { keys: "?", action: "help", label: labels.keyboardShortcuts, run: () => { this.keysHelpShow = true; } },
                    { keys: "c", action: "quickCreate", label: labels.quickCreateFirst, run: () => {
                        const item = this.currentAppQuickCreate[0];
                        if (!item) return false;
                        this.openQuickCreate(item);
                        return true;
                    } },
                    // only on a record opened from a list (moqui.recordWalk), so a screen key never takes them (they are reserved)
                    { keys: "[", action: "recordPrevious", label: labels.recordPrevious, when: () => this.recordWalkAt >= 0, run: () => this.stepRecord(-1) },
                    { keys: "]", action: "recordNext", label: labels.recordNext, when: () => this.recordWalkAt >= 0, run: () => this.stepRecord(1) }
                ];
            },
            // [ and ]: the record before or after this one in the list it was opened from, on the same subscreen; past the page the list
            // showed, a message
            stepRecord(delta) {
                const at = this.recordWalkAt;
                if (at < 0) return false;
                const url = recordWalk.target(this.recordWalk, at, delta, this.currentLinkPath);
                if (!url) {
                    const walk = this.recordWalk;
                    // past the page: the list's page before or after, read as the terminal's model, and its first or last record
                    const asked = recordWalk.otherPage(walk, delta, (path) => this.shellLoadPath(path));
                    if (asked) {
                        const from = walk.links[at];
                        const path = this.currentLinkPath;
                        moqui.request(asked.url).then((result) => {
                            const next = recordWalk.fromModel(result && result.json, from, delta, asked,
                                (href) => (this.basePath && href.indexOf(this.basePath + "/") === 0 ? this.linkBasePath + href.slice(this.basePath.length) : href));
                            if (!next || this.recordWalk !== walk) {
                                if (!next) this.addNotify(delta < 0 ? this.labels.recordFirstOfPage : this.labels.recordLastOfPage, "info");
                                return;
                            }
                            this.recordWalk = next;
                            recordWalk.save(next);
                            this.setUrl(recordWalk.onSubscreen(from, next.links[next.at], path));
                        }, () => this.addNotify(delta < 0 ? this.labels.recordFirstOfPage : this.labels.recordLastOfPage, "info"));
                        return true;
                    }
                    const whole = delta < 0 ? walk.offset === 0 : walk.offset + walk.links.length >= walk.total;
                    this.addNotify(delta < 0 ? (whole ? this.labels.recordFirst : this.labels.recordFirstOfPage) : (whole ? this.labels.recordLast : this.labels.recordLastOfPage), "info");
                    return true;
                }
                this.recordWalk = Object.assign({}, this.recordWalk, { at: at + delta });
                recordWalk.save(this.recordWalk);
                this.setUrl(url);
                return true;
            },
            // a click on a link in a list row (not with a modifier, which opens another tab) keeps that list's walk for [ and ]
            onListLinkClick(event) {
                if (!event || event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
                const link = event.target && event.target.closest ? event.target.closest("a[href]") : null;
                if (!link || !link.closest(".tbody")) return;
                const walk = recordWalk.fromLink(link, this.currentLinkUrl);
                if (!walk) return;
                this.recordWalk = walk;
                recordWalk.save(walk);
            },
            // Esc: a Quasar dialog or menu closes itself; else the top back layer (moqui.back), else the tray closes
            closeTopmost() {
                if (this.shellPopupOpen()) return false;
                if (moqui.back.pop({ popups: false, base: false })) return true;
                if (this.trayOpen) { this.closeTray(); return true; }
                return false;
            },
            shellPopupOpen() { return !!(root.document && root.document.querySelector(".q-dialog, .q-menu")); },
            // The keymap providers of the apps: a "global" scope is on everywhere, another while its app is the current one.
            registerProviderKeys() {
                (this.providerKeysOff || []).forEach((off) => off());
                this.providerKeysOff = [];
                this.shellApps.forEach((app) => {
                    const keymaps = app.providers && Array.isArray(app.providers.keymaps) ? app.providers.keymaps : [];
                    keymaps.forEach((map) => {
                        const scope = map.scope || "global";
                        const when = scope === "global" ? null : () => this.currentAppName === app.name || this.currentAppName === scope;
                        const bindings = (map.keys || []).map((key) => ({
                            keys: key.keys, label: key.label, action: key.action || null, when,
                            run: () => {
                                if (key.url) { this.setUrl(key.url); return true; }
                                if (key.action === "palette") { this.openPalette(); return true; }
                                if (key.action === "quickCreate") { const item = this.currentAppQuickCreate[0]; if (item) { this.openQuickCreate(item); return true; } }
                                return false;
                            }
                        }));
                        this.providerKeysOff.push(keymap.registerScope(scope, bindings));
                    });
                });
            },
            onShellKeydown(event) { keymap.handle(event); },
            // a list row focused by a click or Tab is its list's current row: the one Tab comes back to (moqui.listKeys)
            onListFocus(event) { listKeys.rove(event && event.target); },

            addPlugin(list, url) { moqui.loadComponent(this.appRootPath + url, (comp) => { list.push(comp); }); },
            addPluginsWait(list, urlList, urlIndex) {
                if (!urlList || urlList.length <= urlIndex) return;
                this.addPlugin(list, urlList[urlIndex]);
                if (urlList.length > urlIndex + 1) setTimeout(() => this.addPluginsWait(list, urlList, urlIndex + 1), 500);
            },
            addUrlListener(listener) { if (this.urlListeners.indexOf(listener) < 0) this.urlListeners.push(listener); },

            addNotify(message, type, link, icon) {
                const now = new Date();
                const time = String(now.getHours()).padStart(2, "0") + ":" + String(now.getMinutes()).padStart(2, "0");
                this.notifyHistoryList = [{ message, type, time, link, icon }].concat(this.notifyHistoryList).slice(0, 25);
            },
            setPreference(key, value) {
                return moqui.request(this.appRootPath + "/apps/setPreference", { method: "POST", params: { moquiSessionToken: this.moquiSessionToken, preferenceKey: key, preferenceValue: value } })
                    .catch(moqui.handleAjaxError);
            },
            async configurePrinters() {
                try { await root.moquiDesktop.printing.configure(); }
                catch (err) { this.$q.notify({ type: "negative", message: err?.message || String(err) }); }
            },
            // Logout asks the server to sign out, and only once it answered ends what this browser has of the user: its Web Push
            // subscription (moqui.push.endHere), what a screen forgets of the user (moqui.beforeLogoutHooks: Maps › Browse's live
            // location shares this tab sends), the page's crypto store (WebrootCrypto.js) and the drafts and unsent messages
            // (moqui.forgetUnsent; asked before when there are some). Then it goes where the answer says. With no answer the user
            // is told, and all of it goes on as it was. The chat keys stay, encrypted, for the user's next sign-in; a browser made
            // a shared device drops them there (/Device).
            logoutClick(event) {
                if (event.defaultPrevented) return;
                event.preventDefault();
                const unsent = this.signingOut ? 0 : moqui.unsentCount();
                if (!unsent) return this.signOutNow();
                return moqui.confirmAction(locText("This browser keeps drafts or messages you have not sent, and signing out removes them: {count}. Sign out?")
                    .replace("{count}", String(unsent)), event.currentTarget).then((confirmed) => (confirmed ? this.signOutNow() : undefined));
            },
            // One sign-out at a time: a second click waits for the first one's answer. Asked again, the server would say that nobody
            // is signed in, and the page would go to / in place of the identity provider's address.
            async signOutNow() {
                if (!this.signingOut) this.signingOut = this.signOut();
                const next = await this.signingOut;
                if (next) this.leaveTo(next);
                else this.signingOut = null;
            },
            // resolves to the address to go to, or null when the server did not confirm the sign-out
            async signOut() {
                const href = this.shell.logoutUrl;
                // each bounded at 2 seconds: one that hangs never keeps the page here
                const bounded = (work) => Promise.race([Promise.resolve().then(work).catch((err) => { console.warn("A step of the sign-out failed", err); }),
                    new Promise((resolve) => setTimeout(resolve, 2000))]);
                const end = (...more) => Promise.all([() => moqui.push && moqui.push.endHere(), () => moqui.crypto && moqui.crypto.close()]
                    .concat(Array.from(moqui.beforeLogoutHooks || []), more).map(bounded));
                // the desktop client's host acts on the address itself, and keeps its own drafts and outbox
                if (moqui.drafts.host() || moqui.hostOutbox()) { await end(); return href; }
                const stop = new root.AbortController(), timer = setTimeout(() => stop.abort(), 20000);
                let answer = null;
                try { answer = (await moqui.request(href, { signal: stop.signal })).json; }
                catch (err) {
                    // 401: the session had ended by itself
                    if (!err || err.status !== 401) {
                        this.$q.notify({ timeout: 12000, type: "negative",
                            message: locText("The server did not confirm the sign-out, so you may still be signed in. Your drafts and unsent messages are kept. Try again when you are connected.") });
                        return null;
                    }
                } finally { clearTimeout(timer); }
                await end(() => moqui.forgetUnsent());
                return (answer && (answer.redirectUrl || answer.screenUrl)) || "/";
            },
            leaveTo(url) { root.location.href = url; },
            appearanceAllowed(key) { return moqui.appearanceAllowed(key); },
            themeMenuAllowed() { return !!this.userId && moqui.themeChoiceAllowed(); },
            appearanceThemes() { return moqui.appearanceThemes(); },
            currentThemeId() { return moqui.currentThemeId(); },
            // the user's Quasar theme (/apps/setScreenTheme): the page reloads to load the theme's style sheets, scripts and values
            setScreenTheme(screenThemeId) {
                if (!screenThemeId || screenThemeId === moqui.currentThemeId()) return;
                moqui.request(this.appRootPath + "/apps/setScreenTheme", { method: "POST", params: { moquiSessionToken: this.moquiSessionToken, screenThemeId } })
                    .then(() => { moqui.reloadPage(); })
                    .catch(moqui.handleAjaxError);
            },
            appearanceMenuAllowed() { return ["QUASAR_DARK", "SHELL_DENSITY"].concat(moqui.appearanceKeys).some((key) => moqui.appearanceAllowed(key)); },
            switchDarkLight() {
                this.$q.dark.toggle();
                this.setPreference("QUASAR_DARK", this.$q.dark.isActive ? "true" : "false");
            },
            toggleLeftOpen() {
                this.leftOpen = !this.leftOpen;
                this.setPreference("QUASAR_LEFT_OPEN", this.leftOpen ? "true" : "false");
            },
            toggleLeftMini() {
                this.leftMini = !this.leftMini;
                this.setPreference("QUASAR_LEFT_MINI", this.leftMini ? "true" : "false");
            },
            // the drawer after its right border is at x px from its left edge (moqui.drawerResize): its width, or the rail
            leftResizeTo(x) {
                const next = moqui.drawerResize({ x, viewport: this.$q.screen.width });
                this.leftMini = next.mini;
                if (!next.mini) this.leftWidth = next.width;
            },
            // the preferences of what a drag or the keys changed; one that ends in the rail keeps the width it started from,
            // the width the rail's button opens it at again
            leftResizeSave(from) {
                if (this.leftMini) this.leftWidth = from.width;
                if (from.mini !== this.leftMini) this.setPreference("QUASAR_LEFT_MINI", this.leftMini ? "true" : "false");
                if (from.width !== this.leftWidth) this.setPreference("QUASAR_LEFT_WIDTH", String(this.leftWidth));
            },
            // a drag of the drawer's right border: the width follows the pointer, under moqui.drawerSizes.snap the drawer is the
            // rail and past it again open; the preferences once it is let go
            leftResizeStart(event) {
                if (event.button !== 0) return;
                const handle = event.currentTarget;
                const drawer = handle.closest(".q-drawer");
                const left = drawer ? drawer.getBoundingClientRect().left : 0;
                const from = { mini: this.leftMini, width: this.leftWidth };
                event.preventDefault();
                // the pointer's events come to the handle while it is held; the document's listeners hear them either way
                try { if (handle.setPointerCapture) handle.setPointerCapture(event.pointerId); } catch (err) { /* no capture: the document still hears it */ }
                this.leftResizing = true;
                const doc = root.document;
                doc.body.classList.add("m-drawer-resizing");
                const move = (moveEvent) => this.leftResizeTo(moveEvent.clientX - left);
                const end = () => {
                    doc.removeEventListener("pointermove", move);
                    doc.removeEventListener("pointerup", end);
                    doc.removeEventListener("pointercancel", end);
                    doc.body.classList.remove("m-drawer-resizing");
                    this.leftResizing = false;
                    this.leftResizeSave(from);
                };
                doc.addEventListener("pointermove", move);
                doc.addEventListener("pointerup", end);
                doc.addEventListener("pointercancel", end);
            },
            // the arrow keys on the focused border: 16 px a press; a press left at the least width makes it the rail, and a
            // press right opens the rail at the least width; saved once the keys stop
            leftResizeKey(event) {
                if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
                event.preventDefault();
                const step = event.key === "ArrowLeft" ? -16 : 16;
                const sizes = moqui.drawerSizes;
                const from = this.leftResizeFrom || { mini: this.leftMini, width: this.leftWidth };
                const next = this.leftWidthShown + step;
                if (this.leftMiniShown) { if (step > 0) this.leftResizeTo(sizes.min); }
                else this.leftResizeTo(next < sizes.min ? 0 : next);
                this.leftResizeFrom = from;
                clearTimeout(this.leftResizeTimer);
                this.leftResizeTimer = setTimeout(() => {
                    this.leftResizeFrom = null;
                    this.leftResizeSave(from);
                }, 800);
            },
            getNavHref(navIndex) {
                if (navIndex === undefined || navIndex === null || navIndex < 0) navIndex = this.navMenuList.length - 1;
                const navMenu = this.navMenuList[navIndex];
                if (navMenu.extraPathList && navMenu.extraPathList.length) {
                    let href = navMenu.path + "/" + navMenu.extraPathList.join("/");
                    const questionIdx = navMenu.pathWithParams.indexOf("?");
                    if (questionIdx > 0) href += navMenu.pathWithParams.slice(questionIdx);
                    return href;
                }
                return navMenu.pathWithParams || navMenu.path;
            },
            // A path from the screens ("/apps/...") as the address of the page ("/qapps/...").
            getLinkPath(path) {
                if (moqui.isPlainObject(path)) path = moqui.makeHref(path);
                if (this.appRootPath && this.appRootPath.length && path.indexOf(this.appRootPath) !== 0) path = this.appRootPath + path;
                // the query and the hash may follow the base itself (/qapps?assist=...)
                const end = path.search(/[?#]/);
                const pathList = (end < 0 ? path : path.slice(0, end)).split("/");
                // element 0 is the empty text before the leading slash
                const wrapperIdx = this.appRootPath.split("/").length;
                pathList[wrapperIdx] = this.linkBasePath.split("/").slice(-1)[0];
                return pathList.join("/") + (end < 0 ? "" : path.slice(end));
            },
            getQuasarColor(bootstrapColor) { return moqui.getQuasarColor(bootstrapColor); },
            notifyIcon(type) {
                const color = moqui.getQuasarColor(type);
                return color === "positive" ? "check_circle" : color === "negative" ? "error" : color === "warning" ? "warning" : "info";
            },
            // the session token changes with a new session, after login
            getCsrfToken(response) {
                const token = response && response.headers && response.headers.get ? response.headers.get("X-CSRF-Token") : null;
                if (token && token.length && token !== this.moquiSessionToken) this.setSessionToken(token, true);
            },
            setSessionToken(token, share) {
                this.moquiSessionToken = token;
                moqui.sessionToken = token;
                if (share && this.sessionTokenBc) this.sessionTokenBc.postMessage(token);
            },
            receiveBcCsrfToken(event) {
                const token = event.data;
                if (token && token.length && this.moquiSessionToken !== token) this.setSessionToken(token, false);
            },
            // a session that expired or that the server ended (a 401): the walk of [ and ] is dropped, as a sign-out drops it
            reLoginCheckShow() {
                this.recordWalk = null;
                recordWalk.save(null);
                this.reLoginShowDialog();
            },
            reLoginShowDialog() {
                // no MFA data, that would skip the login with the password
                this.reLoginMfaData = null;
                this.reLoginOtp = null;
                this.reLoginShow = true;
            },
            reLoginPostLogin() {
                this.reLoginShow = false;
                this.reLoginPassword = null;
                this.reLoginOtp = null;
                this.reLoginMfaData = null;
                const msg = "Background login successful";
                this.$q.notify({ timeout: 12000, type: "positive", message: msg });
                this.addNotify(msg, "positive");
                // the new session may be another user's view of the apps
                this.loadShellData();
            },
            reLoginSubmit() {
                moqui.request(this.appRootPath + "/rest/login", { method: "POST", params: { username: this.username, password: this.reLoginPassword } })
                    .then(this.reLoginHandleResponse, this.reLoginRefused);
            },
            // a refused password, or a sign-in that ended while its code was typed: the reason, and the password is asked again
            reLoginRefused(err) {
                const errors = err && err.status === 401 && err.json && err.json.errors;
                if (!errors) return moqui.handleAjaxError(err);
                moqui.notifyMessages(null, errors);
                this.reLoginCheckShow();
            },
            reLoginHandleResponse(result) {
                this.getCsrfToken(result.response);
                const resp = result.json || {};
                if (resp.secondFactorRequired) this.reLoginMfaData = resp;
                else if (resp.loggedIn) this.reLoginPostLogin();
            },
            reLoginReload() {
                moqui.confirmAction(localized("Reload page? All changes will be lost."))
                    .then((confirmed) => { if (confirmed) root.location.href = this.currentLinkUrl; });
            },
            reLoginSendOtp(factorId) {
                moqui.request(this.appRootPath + "/rest/sendOtp", { method: "POST", params: { moquiSessionToken: this.moquiSessionToken, factorId } })
                    .then((result) => { if (result.json) moqui.notifyMessages(result.json.messages, result.json.errors, result.json.validationErrors); }, moqui.handleAjaxError);
            },
            reLoginVerifyOtp() {
                moqui.request(this.appRootPath + "/rest/verifyOtp", { method: "POST", params: { moquiSessionToken: this.moquiSessionToken, code: this.reLoginOtp } })
                    .then((result) => { this.getCsrfToken(result.response); if (result.json && result.json.loggedIn) this.reLoginPostLogin(); }, this.reLoginRefused);
            },
            qLayoutMinHeight(offset) { return { minHeight: offset ? "calc(100vh - " + offset + "px)" : "100vh" }; }
        },
        watch: {
            // A changed theme can remove or replace tabs while the windows are open.
            trayTabs(tabs) {
                const floats = moqui.floats;
                if (!floats || !this.trayMounted) return;
                for (const f of [...floats.state.floats]) {
                    if (f.kind === "tray" && !tabs.some(tab => tab.key === f.key)) floats.close(f.id);
                }
                if (!this.trayDockedTabs.some(tab => tab.key === this.trayTab)) {
                    this.trayTab = this.trayDockedTabs[0]?.key || "";
                    if (this.trayTab) this.trayLoaded[this.trayTab] = true;
                    else if (this.trayGroup) floats.hide(this.trayGroup.id);
                    else this.closeTray();
                }
            },
            // a screen with a record (its context) is kept as one the user last opened, for an app home's recent-records
            screenRecord(record) { this.noteRecentRecord(record); },
            // the palette's Recent asked again as it opens, once a minute old
            // the palette's Recent: an answer that came while it was open is shown from this opening; asked again once a minute old
            paletteOpen(open) {
                if (!open) return;
                palette.recentUsed(true);
                if (this.recentPending) { this.recentRecords = this.recentPending; this.recentPending = null; }
                this.loadRecentRecords();
            },
            // a screen neither in the walk of [ and ] nor its list as it was drops the walk (moqui.recordWalk)
            currentLinkUrl() {
                if (!recordWalk.stale(this.recordWalk, this.currentLinkPath, this.currentParameters)) return;
                this.recordWalk = null;
                recordWalk.save(null);
            },
            // the bar at the top of the page while anything loads
            loading(count, before) {
                if (!this.$q || !this.$q.loadingBar) return;
                if (count > 0 && !(before > 0)) this.$q.loadingBar.start();
                else if (count <= 0 && before > 0) this.$q.loadingBar.stop();
            },
            screenDensity: { immediate: true, handler(density) { moqui.setScreenDensity(density); } },
            navMenuList(newList) {
                if (newList.length === 0) return;
                const cur = newList[newList.length - 1];
                const par = newList.length > 1 ? newList[newList.length - 2] : null;
                if (cur.extraPathList) this.extraPathList = cur.extraPathList;
                // the full path, for a minimal path URL: the menu and link paths are in the screen tree, so the servlet context path is not in them
                this.currentPathList = cur.path.split("/").slice(this.basePathSize + 1);
                this.reloadSubscreens();

                // history and the title of the document
                let newTitle = (par ? par.title + " - " : "") + cur.title;
                let curUrl = cur.pathWithParams;
                const questIdx = curUrl.indexOf("?");
                if (questIdx > 0) {
                    const excludeKeys = ["pageIndex", "orderBySelect", "orderByField", "moquiSessionToken"];
                    const parmList = curUrl.substring(questIdx + 1).split("&");
                    curUrl = curUrl.substring(0, questIdx);
                    let dpCount = 0;
                    let titleParms = "";
                    parmList.forEach((parm) => {
                        curUrl += curUrl.indexOf("?") === -1 ? "?" : "&";
                        curUrl += parm;
                        if (dpCount > 3) return;
                        const eqIdx = parm.indexOf("=");
                        if (eqIdx <= 0) return;
                        const key = parm.substring(0, eqIdx);
                        const value = parm.substring(eqIdx + 1);
                        if (key.indexOf("_op") > 0 || key.indexOf("_not") > 0 || key.indexOf("_ic") > 0 || excludeKeys.indexOf(key) >= 0 || key === value) return;
                        if (titleParms.length > 0) titleParms += ", ";
                        try { titleParms += decodeURIComponent(value); } catch (err) { titleParms += value; }
                        dpCount++;
                    });
                    if (titleParms.length > 0) {
                        if (titleParms.length > 70) titleParms = titleParms.substring(0, 70) + "...";
                        newTitle += " (" + titleParms + ")";
                    }
                }
                this.navHistoryList = [{ title: newTitle, pathWithParams: curUrl, image: cur.image, imageType: cur.imageType }]
                    .concat(this.navHistoryList.filter((item) => item.pathWithParams !== curUrl)).slice(0, 25);
                root.document.title = newTitle;
            },
            currentPathList(newList) {
                // the class of the last screen on the container of the application, for styles that depend on the screen
                const lastPath = newList[newList.length - 1];
                const container = root.document.getElementById("apps-root");
                if (lastPath && container) container.className = lastPath;
            }
        },
        computed: {
            currentPath: {
                get() {
                    const curPath = this.currentPathList;
                    const extraPath = this.extraPathList;
                    return this.basePath + (curPath && curPath.length > 0 ? "/" + curPath.join("/") : "") + (extraPath && extraPath.length > 0 ? "/" + extraPath.join("/") : "");
                },
                set(newPath) {
                    if (!newPath || newPath.length === 0) { this.currentPathList = []; return; }
                    if (newPath.slice(newPath.length - 1) === "/") newPath = newPath.slice(0, newPath.length - 1);
                    if (newPath.indexOf(this.linkBasePath) === 0) newPath = newPath.slice(this.linkBasePath.length + 1);
                    else if (newPath.indexOf(this.basePath) === 0) newPath = newPath.slice(this.basePath.length + 1);
                    this.currentPathList = newPath.split("/");
                }
            },
            currentLinkPath() {
                const curPath = this.currentPathList;
                const extraPath = this.extraPathList;
                return this.linkBasePath + (curPath && curPath.length > 0 ? "/" + curPath.join("/") : "") + (extraPath && extraPath.length > 0 ? "/" + extraPath.join("/") : "");
            },
            currentSearch: {
                get() { return moqui.objToSearch(this.currentParameters); },
                set(newSearch) { this.currentParameters = moqui.searchToObj(newSearch); }
            },
            currentLinkUrl() { const search = this.currentSearch; return this.currentLinkPath + (search.length > 0 ? "?" + search : ""); },
            basePathSize() { return this.basePath.split("/").length - this.appRootPath.split("/").length; },
            // the first menu entry the breadcrumbs show: past the apps root, and past the current app's root, whose title is in the
            // header (outside an app, as on the AppList, the trail starts below the apps root)
            breadcrumbStart() { return this.basePathSize + (this.currentApp ? 1 : 0); },
            // the app root's menu entry, the one breadcrumbStart skips: its subscreens are the app's top-level screens, and the
            // header title opens that menu. Null outside an app, while the menu data is still loading, and when the app root is
            // its own tab, wizard or stack menu (hasTabMenu) or has no subscreens.
            appScreenMenu() {
                if (!this.currentApp) return null;
                const item = this.navMenuList[this.basePathSize];
                if (!item || item.hasTabMenu || !(item.subscreens && item.subscreens.length)) return null;
                return item;
            },
            ScreenTitle() { return this.navMenuList.length > 0 ? this.navMenuList[this.navMenuList.length - 1].title : ""; },
            // where the screen shown is in the list it was opened from (moqui.recordWalk): its index, -1 when it is not there; and "3 of 212"
            recordWalkAt() { return recordWalk.where(this.recordWalk, this.currentLinkPath, this.currentParameters); },
            recordWalkText() { return this.recordWalkAt < 0 ? "" : recordWalk.text(this.recordWalk, this.recordWalkAt, this.labels.recordOf); },
            // the density of the screen shown (handheld, from the density attribute of a screen on the path), over the preference
            screenDensity() { return moqui.screenDensity(this.navMenuList); },
            handheld() { return this.screenDensity === "handheld"; },
            // The record of the latest m-screen-context (a record needs an entity and an id), apart from the rest of the screen
            // context so the + menu does not follow every field of every form.
            screenRecord() {
                const list = this.screenContexts;
                const latest = list.length ? list[list.length - 1].value : null;
                return latest && latest.recordEntity && latest.recordId ? { entity: latest.recordEntity, id: latest.recordId, title: latest.title || "" } : null;
            },
            // What the shell and Assist know of the screen shown: its path and parameters, the record of the latest m-screen-context,
            // the selected rows of its selection-form, the active find parameters of the lists, and the forms with their field
            // names (moqui.screenFormsContext).
            screenContext() {
                const list = this.screenContexts;
                const latest = list.length ? list[list.length - 1].value : null;
                const selectionForm = latest && latest.selectionForm ? latest.selectionForm : "";
                // formsVersion: a form came or went
                const gathered = this.formsVersion >= 0 ? moqui.screenFormsContext(moqui.screenForms, moqui.screenFormsDom(), this.currentParameters, selectionForm) :
                    { forms: [], filters: null, selection: null };
                return { path: this.currentPath, parameters: Object.assign({}, this.currentParameters), record: this.screenRecord,
                    selection: gathered.selection, filters: gathered.filters, forms: gathered.forms };
            },
            // The ids of the elements Assist may reach (IronStone design §1.1): the canvas, the tray panel while it is there and the
            // quick-create dialog while it is open; not the header, the drawer or the palette.
            // A float is in reach only when its kind says so (plans/archive/Terminal-Fancy.md §10.7, D18): a floated
            // tray tab's body is, a floated Assist is not; whatever carries data-assist-self (Assist's body, a
            // terminal) never is, wherever it is.
            assistReach() {
                return ["m-canvas"].concat(this.trayMounted && this.trayOpen && this.trayDockedTabs.length ? ["m-tray"] : [], this.quickCreateShow ? ["m-quick-create"] : [],
                    moqui.floats ? moqui.floats.reach() : []);
            },

            // ---- the suite shell ----
            shellApps() { return this.shellData ? this.shellData.apps : []; },
            // the drawer as a rail: the user's QUASAR_LEFT_MINI where the drawer is docked (wider than its breakpoint, as Quasar has it)
            leftMiniShown() { return this.leftMini && !!(this.$q && this.$q.screen && this.$q.screen.width > 1023); },
            // the drawer's width within its limits for the window (moqui.drawerWidth), and the widest it may be dragged
            leftWidthShown() { return moqui.drawerWidth(this.leftWidth, this.$q && this.$q.screen ? this.$q.screen.width : 0); },
            leftWidthMax() { return moqui.drawerWidth(Number.MAX_SAFE_INTEGER, this.$q && this.$q.screen ? this.$q.screen.width : 0); },
            shellValues() { return this.shellData && this.shellData.shell ? this.shellData.shell : {}; },
            currentAppName() { return this.currentPathList.length ? this.currentPathList[0] : ""; },
            currentApp() { return this.shellApps.find((app) => app.name === this.currentAppName) || null; },
            // the current app's title in the header; the theme's title outside an app (the AppList)
            headerTitle() { return this.currentApp ? this.currentApp.title : this.shell.title; },
            // the apps with the current one first, for the + menu and the account menu
            shellAppsCurrentFirst() {
                const current = this.currentApp;
                return current ? [current].concat(this.shellApps.filter((app) => app !== current)) : this.shellApps;
            },
            // the + menu: the quick-create kinds of the apps, the current app's first, once per screen; a kind that needs a record
            // only with one in the screen context
            quickCreateItems() {
                const record = this.screenRecord;
                const seen = {};
                const out = [];
                this.shellAppsCurrentFirst.forEach((app) => ((app.providers && app.providers.quickCreate) || []).forEach((item) => {
                    if (!item.url || seen[item.url] || (item.requiresRecord && !record)) return;
                    seen[item.url] = true;
                    out.push(Object.assign({ key: app.name + ":" + (item.kind || item.url), app: app.name }, item));
                }));
                return out;
            },
            currentAppQuickCreate() { return this.quickCreateItems.filter((item) => this.currentApp && item.app === this.currentApp.name); },
            accountMenuItems() {
                const seen = {};
                const out = [];
                this.shellAppsCurrentFirst.forEach((app) => ((app.providers && app.providers.accountMenuItems) || []).forEach((item) => {
                    if (!item.url || seen[item.url]) return;
                    seen[item.url] = true;
                    out.push(item);
                }));
                return out;
            },
            shellNotificationTopics() {
                const out = [];
                this.shellApps.forEach((app) => ((app.providers && app.providers.notificationTopics) || []).forEach((topic) => { if (out.indexOf(topic) < 0) out.push(topic); }));
                return out;
            },
            // the tabs of the tray: the screens the theme names (STRT_TRAY_TODAY, STRT_TRAY_CHAT, STRT_TRAY_NOTIFICATIONS, STRT_TRAY_DIALER)
            trayTabs() {
                const values = this.shellValues;
                const labels = this.labels;
                // label: the tab's short name, to fit four in the 400 px tray; title: the full name of the header button
                return [{ key: "today", icon: "sym_o_today", label: labels.today, title: labels.today, url: values.trayToday },
                    { key: "chat", icon: "sym_o_chat", label: labels.chat, title: labels.chat, url: values.trayChat },
                    { key: "notifications", icon: "sym_o_notifications", label: labels.trayNotifications, title: labels.notifications, url: values.trayNotifications },
                    // the dialer (Comms V3): no count of its own, a tab of the tray only
                    { key: "dialer", icon: "sym_o_dialpad", label: labels.trayDialer, title: labels.dialer, url: values.trayDialer }]
                    .filter((tab) => tab.url).map((tab) => Object.assign(tab, { loadUrl: this.shellLoadPath(tab.url) }));
            },
            // the tabs that float, by key (moqui.floats, kept with the float places), and the ones left in the tray's strip
            trayFloating() {
                const out = {};
                if (moqui.floats) moqui.floats.state.floats.forEach((float) => { if (float.kind === "tray") out[float.key] = true; });
                return out;
            },
            trayGroup() { return moqui.floats?.find("trayGroup", "") || null; },
            trayDockedTabs() { return this.trayTabs.filter((tab) => !this.trayFloating[tab.key]); },
            // the header's count buttons in their order: the ones that open the tray, in the tray's tab order (Today, Chat, Notifications),
            // then the links to screens (Mail and Messages, Missed calls), each when its theme value is set; `counts` are the shellCounts
            // keys of its badge, and the first link after a tray button has dividerBefore (a separator between the two kinds). Below
            // 800 px Mail and Messages are one button to the mail screen with the two counts summed, and the tray tabs one tray button
            // (key tray, any: it opens the tray on its last tab, whose tabs switch) with their counts summed, so a phone header does not
            // overflow. The updates count has no button: the Notifications tab shows it.
            shellIndicatorList() { return moqui.shellIndicators.list(); },
            headerCounters() {
                const tray = (key) => this.trayTabs.find((tab) => tab.key === key);
                const values = this.shellValues;
                const screen = this.$q && this.$q.screen;
                const narrow = screen && (screen.lt.sm || screen.width < 800);
                const out = [];
                const trayTabs = this.trayTabs.filter((tab) => ["today", "chat", "notifications"].indexOf(tab.key) >= 0);
                const foldTray = narrow && trayTabs.length > 1;
                if (foldTray) {
                    const icon = (tray("notifications") || trayTabs[0]).icon;
                    out.push({ key: "tray", icon, label: trayTabs.map((tab) => tab.title).join(", "), tray: true, any: true, counts: trayTabs.map((tab) => tab.key) });
                }
                if (!foldTray) ["today", "chat", "notifications"].forEach((key) => { const tab = tray(key); if (tab) out.push({ key, icon: tab.icon, label: tab.title, tray: true, counts: [key] }); });
                const trayCount = out.length;
                const mail = values.mailScreen ? { key: "email", icon: "sym_o_mail", label: this.labels.mail, url: values.mailScreen, tray: false, counts: ["email"] } : null;
                const messages = values.messagesScreen ? { key: "messages", icon: "sym_o_forum", label: this.labels.messages, url: values.messagesScreen, tray: false, counts: ["messages"] } : null;
                if (mail && messages && narrow) {
                    out.push({ key: "mail", icon: "sym_o_mail", label: this.labels.mail, url: mail.url, tray: false, counts: ["email", "messages"] });
                } else {
                    if (mail) out.push(mail);
                    if (messages) out.push(messages);
                }
                // the missed calls (the calls count, Comms W2), to the theme's calls screen; below 600 px only while there are some
                if (values.callsScreen && (!(screen && screen.lt.sm) || this.countOf("calls") > 0)) {
                    out.push({ key: "calls", icon: "sym_o_phone_missed", label: this.labels.missedCalls, url: values.callsScreen, tray: false, counts: ["calls"] });
                }
                if (trayCount && out.length > trayCount) out[trayCount].dividerBefore = true;
                return out;
            },
            paletteKeyHint() { return keymap.isMac ? "⌘K" : "Ctrl K"; },
            // the chat store (WebrootChat.js), for a signed in user: the status in the account menu and the user's own dot
            chatStatus() { return !!(moqui.chat && this.userId); },
            // Assist (WebrootAssist.js): for a signed in user whose bootstrap answered with an agent to use
            assistOn() { return !!(moqui.assist && this.userId && moqui.assist.state.available); },
            callsOn() { return !!(moqui.call && this.userId && moqui.config && moqui.config.calls); },
            // floats (WebrootFloats.js): the layer, on any page that loads the store
            floatsOn() { return !!moqui.floats; },
            terminalOn() { return !!(moqui.terminal && this.userId); },
            // an Assist canvas covers the page (the page under it stays mounted)
            assistCanvasShown() { return !!(this.assistOn && moqui.assist.canvasShown && moqui.assist.canvasShown()); },
            myPresence() { return moqui.chat && this.userId ? moqui.chat.myPresence() : ""; },
            paletteSources() {
                const out = [];
                this.shellApps.forEach((app) => ((app.providers && app.providers.paletteSources) || []).forEach((source) => {
                    if (!out.some((other) => other.group === source.group)) out.push(source);
                }));
                return out;
            },
            paletteScreens() { return palette.screens(this.shellApps); },
            // the current app's switcher groups, first in the palette with no prefix (Comms' Chat rooms)
            paletteLead() { return palette.leadGroups(this.shellApps, this.currentAppName); },
            paletteActions() {
                const seen = {};
                const out = [];
                this.shellAppsCurrentFirst.forEach((app) => ((app.providers && app.providers.paletteActions) || []).forEach((action) => {
                    if (!action.url || seen[action.url]) return;
                    seen[action.url] = true;
                    out.push({ title: action.label, subtitle: app.title, icon: action.icon || "sym_o_bolt", url: action.url });
                }));
                // the + menu's kinds too, as Create: <label> (Big-Reviews1 6.3, A1-2): those the + menu offers (a kind that needs a
                // record only with one, a condition-service's kind only where the shell data kept it), each opening its quick-create
                // dialog; a kind whose screen a palette-action already names is left to that action
                const titles = {};
                this.shellApps.forEach((app) => { titles[app.name] = app.title; });
                this.quickCreateItems.forEach((item) => {
                    if (seen[item.url]) return;
                    seen[item.url] = true;
                    out.push({ title: this.labels.paletteCreate.replace("{label}", item.label || ""), subtitle: titles[item.app] || item.app,
                        icon: item.icon || "sym_o_add", run: () => this.openQuickCreate(item) });
                });
                if (this.canFloatScreen)
                    out.push({ title: this.labels.openInWindow, subtitle: this.headerTitle || "", icon: "sym_o_open_in_new", run: () => this.openScreenWindow() });
                return out.concat(palette.clientActions());
            },
            // the screen may open in a window of its own (Terminal-Fancy2 §4.8): where windows float
            canFloatScreen() { return !!(moqui.floats && moqui.floats.canFloat() && this.currentLinkPath); },
            // the saved finds of the screens on the current path, from its menu data
            paletteSavedFinds() {
                const seen = {};
                const out = [];
                this.navMenuList.forEach((item) => (item.savedFinds || []).forEach((find) => {
                    if (!find.pathWithParams || seen[find.pathWithParams]) return;
                    seen[find.pathWithParams] = true;
                    out.push({ title: find.title, subtitle: item.title, icon: "sym_o_saved_search", url: find.pathWithParams });
                }));
                return out;
            },
            // the palette's Recent: the server's recent records (palette.recentRows), else the screens of this page before the
            // current one, newest first
            paletteRecent() {
                const history = this.navHistoryList.slice(1).map((item) => ({ title: item.title, url: item.pathWithParams, image: item.image, imageType: item.imageType }));
                return palette.recentRows(this.recentRecords, this.shellApps, this.linkBasePath, history, this.screenRecord);
            },
            // the help: the documents of each level of the path, as a screen's show on its subscreens (a detail screen's on
            // each tab), each sent by its own screen's screenDoc; a title once, where a screen and its tab name one document
            documentMenuList() {
                const docList = [];
                this.navMenuList.forEach((item) => {
                    (item.screenDocList || []).forEach((doc) => {
                        if (!docList.some((seen) => seen.title === doc.title)) docList.push({ ...doc, path: doc.path || item.path || this.currentPath });
                    });
                });
                return docList;
            }
        },
        created() {
            moqui.webrootVue = this;
            if (moqui.floats?.bindAccount) moqui.floats.bindAccount(this.userId);
            // before any screen reads its drafts: another user's, whose session ended without a sign-out, go
            moqui.claimUnsent(this.userId);
            moqui.sessionToken = this.moquiSessionToken;
            moqui.pageTraceId = config.pageTraceId || "";
            moqui.appRootPath = this.appRootPath;
            moqui.onSessionToken = (token) => { if (token !== this.moquiSessionToken) this.setSessionToken(token, true); };
            this.$q.dark.set(config.darkMode === "auto" ? "auto" : !!config.darkMode);
            moqui.applyDensity(config.density);
            moqui.applyAppearanceAll();
            // Open the socket only for a signed in user, and when the server names an endpoint (/notws by default).
            if (config.notificationEndpoint && config.userId) {
                const wsScheme = root.location.protocol === "https:" ? "wss://" : "ws://";
                this.notificationClient = new moqui.NotificationClient(wsScheme + this.appHost + this.appRootPath + config.notificationEndpoint);
                // a request to verify this browser's device reaches it before Chat opens its store (WebrootCrypto.js)
                if (moqui.crypto && moqui.crypto.listenForWakes) moqui.crypto.listenForWakes();
            }
            // the session token is shared between the tabs and windows of the site
            if (root.BroadcastChannel) {
                this.sessionTokenBc = new root.BroadcastChannel(moqui.scopedKey("SessionToken"));
                this.sessionTokenBc.onmessage = this.receiveBcCsrfToken;
            }
            this.addPluginsWait(this.navPlugins, config.navPlugins, 0);
            this.addPluginsWait(this.accountPlugins, config.accountPlugins, 0);
            // the keys: Mod is Cmd on a Mac; the user's KEYMAP preference changes bindings; single keys wait while a dialog is open
            const nav = root.navigator || {};
            keymap.isMac = /Mac|iPhone|iPad|iPod/.test(nav.platform || nav.userAgent || "");
            const keymapPref = config.preferences ? config.preferences.KEYMAP : null;
            if (!keymap.setOverrides(keymapPref)) console.info("The KEYMAP preference is not JSON of {scope: {action: keys}}, ignored");
            keymap.typedBlocked = () => !!(root.document && root.document.querySelector(".q-dialog"));
            keymap.screenDoc = root.document;
        },
        mounted() {
            // the shell is hidden until Vue has compiled it
            root.document.getElementById("apps-root").style.display = "";
            // The browser already made this document's history entry. Keep it when mounting; a preferred start app
            // replaces the bare shell URL, so Back returns to the previous page after a plain-link navigation.
            const startUrl = moqui.startPath(root.location.pathname, this.linkBasePath, config.startApp) + root.location.search;
            if (startUrl !== root.location.pathname + root.location.search)
                root.history.replaceState(root.history.state, "", startUrl + root.location.hash);
            // the body parameters of a setUrl that loaded this page anew (a vault screen), once
            let startBody = null;
            try {
                const kept = JSON.parse(root.sessionStorage.getItem(PAGE_BODY_KEY) || "null");
                root.sessionStorage.removeItem(PAGE_BODY_KEY);
                if (kept && kept.url === startUrl) startBody = kept.body;
            } catch (e) { /* none kept */ }
            this.setUrl(startUrl, startBody, null, false);
            if (this.notificationClient) {
                this.notificationClient.registerListener("ALL");
                this.notificationClient.registerListener("ALL", this.onShellNotification);
                // the socket back after a drop: what was pushed meanwhile is not heard, so the indicators are read again
                let opened = false;
                this.notificationClient.onState((state) => {
                    if (state !== "open") return;
                    if (opened) this.loadShellIndicators();
                    opened = true;
                });
            }
            // the chat store: presence, status, heartbeat, the chat pushes (WebrootChat.js)
            if (moqui.chat) moqui.chat.start(this);
            // Assist: its bootstrap, the keys, follow and the run signals (WebrootAssist.js)
            if (moqui.assist) moqui.assist.start(this);
            // calls: the pushes of the user's calls and the calls going on after a reload (WebrootCall.js)
            if (moqui.call) moqui.call.start(this);
            // the browser terminal: floating terminals back where they were, the quick terminal's key (WebrootTerminal.js)
            if (moqui.terminal && this.userId) moqui.terminal.startShell(this);
            // the suite shell: its data once, its keys, and the counts every 5 minutes while the socket is down
            this.loadShellData();
            this.shellKeysOff = keymap.registerScope("global", this.shellKeyBindings());
            root.document.addEventListener("keydown", this.onShellKeydown);
            root.document.addEventListener("click", this.onListLinkClick, true);
            root.document.addEventListener("focusin", this.onListFocus);
            // the desktop app's side panel (plans/archive/Autofill-Tools.md §3.3): beside a web tab this page is a column, where
            // the tray opens (on a count's tab when one was picked, else its last); the whole window again, a tray it
            // opened closes
            root.addEventListener("moqui-browse", this.onBrowse);
            // a web tab's page as quick create's context (the desktop app's chrome, plans/archive/Autofill-Tools.md §3.10)
            root.addEventListener("moqui-page-context", this.onPageContext);
            // a web tab's page handed to Assist (§3.11): a chip of its composer, sent as content from the web
            root.addEventListener("moqui-assist-context", this.onAssistContext);
            this.shellPollTimer = setInterval(() => this.pollShellCounts(), 5 * 60 * 1000);
            // the PWA's service worker and Web Push (js/WebrootPush.js); notification permission is asked only from the
            // account menu's toggle, a user's click. Not in an app around the page (window.moquiDesktop): it shows the
            // notifications itself, and gets the counts and my presence for its tray and badge.
            if (this.pushOn) moqui.push.start().catch((err) => console.info("Web Push not started", err));
            const host = root.moquiDesktop;
            if (host && host.setCounts) this.$watch("shellCounts", (counts) => {
                const out = {};
                Object.keys(counts || {}).forEach((key) => { out[key] = this.countOf(key); });
                host.setCounts(out);
            }, { immediate: true });
            if (host && host.setPresence && moqui.chat) this.$watch(() => moqui.chat.myPresence(), (status) => { if (status) host.setPresence(status); },
                { immediate: true });
            // the Comms app the desktop app's mailto:, tel: and sip: links open (it cannot read a sidecar node's conf)
            if (host && host.setCommsRoot && config.calls && config.calls.appRoot) host.setCommsRoot(config.calls.appRoot);
            // A form-list's columns type="mobile" is chosen by the _uiType the screen loads with (moqui.loadComponent: 600 px
            // wide at most, or a Quasar mobile platform); the style guide defines a phone by width, so crossing 600 px loads
            // the screen again in the other set (not on a mobile platform, mobile at any width).
            if (root.matchMedia && !(root.Quasar && root.Quasar.Platform.is.mobile)) {
                this.phoneQuery = root.matchMedia("(max-width: 600px)");
                // a reload of the target too when it is a cached (server-static) screen, whose data the _uiType selects
                this.onPhoneWidth = () => { this.reloadTarget = true; formFocus.reload(); this.reloadSubscreens(); };
                if (this.phoneQuery.addEventListener) this.phoneQuery.addEventListener("change", this.onPhoneWidth);
                else if (this.phoneQuery.addListener) this.phoneQuery.addListener(this.onPhoneWidth);
            }
        },
        unmounted() {
            if (this.phoneQuery) {
                if (this.phoneQuery.removeEventListener) this.phoneQuery.removeEventListener("change", this.onPhoneWidth);
                else if (this.phoneQuery.removeListener) this.phoneQuery.removeListener(this.onPhoneWidth);
            }
            if (this.sessionTokenBc) this.sessionTokenBc.close();
            if (this.shellKeysOff) this.shellKeysOff();
            (this.providerKeysOff || []).forEach((off) => off());
            root.document.removeEventListener("keydown", this.onShellKeydown);
            root.document.removeEventListener("click", this.onListLinkClick, true);
            root.document.removeEventListener("focusin", this.onListFocus);
            root.removeEventListener("moqui-browse", this.onBrowse);
            root.removeEventListener("moqui-page-context", this.onPageContext);
            root.removeEventListener("moqui-assist-context", this.onAssistContext);
            clearInterval(this.shellPollTimer);
            clearTimeout(this.indicatorTimer);
            clearTimeout(this.recentTimer);
            clearTimeout(this.indicatorDebounce);
            clearTimeout(this.leftResizeTimer);
        }
    });

    qvt.rootMethods = { t(text) { return moqui.t(text); } };
    qvt.rootOptions = rootOptions;

    // Quasar link components call a vue-router. This is the part of one that they use, over setUrl.
    qvt.makeRouter = () => ({
        resolve(to) {
            const location = moqui.isString(to) ? moqui.parseHref(to) : Object.assign({ path: "/", query: {} }, to);
            let path = location.path;
            if (moqui.webrootVue) location.path = path = moqui.webrootVue.getLinkPath(path);
            const lslIdx = path.lastIndexOf("/");
            const name = lslIdx === -1 ? path : path.slice(lslIdx + 1);
            const route = { name, meta: {}, path, hash: location.hash || "", query: location.query || {}, params: {}, fullPath: path, matched: [{ path }] };
            return { location, route, href: moqui.makeHref(location), normalizedTo: location, resolved: route, matched: route.matched, params: {}, path, fullPath: path, name };
        },
        replace(location) { moqui.webrootVue.setUrl(location, null); return Promise.resolve(location); },
        push(location) { moqui.webrootVue.setUrl(location, null); return Promise.resolve(location); }
    });

    // The Quasar plugins of the qapps shell and of the public shell: Notify (moqui.notifyMessages, $q.notify), LoadingBar (the root's
    // loading count) and Dialog, so a screen can confirm with this.$q.dialog({title, message, cancel: true}).onOk(...).
    qvt.quasarPlugins = (quasar) => {
        const plugins = {};
        ["Notify", "LoadingBar", "Dialog"].forEach((name) => { if (quasar && quasar[name]) plugins[name] = quasar[name]; });
        return plugins;
    };

    // Start the application: the language pack, the formatter, the components, and the mount on the shell.
    // The render functions of the components, precompiled from their templates into WebrootVue.qvt.render.js (moqui.qvtRenders), which loads
    // first. One is used only while its hash matches the template here, so a template edited without making the file again is compiled in the
    // browser as before; the build without the compiler needs them all. The hash is FNV-1a over the UTF-16 code units, as the generator reads it.
    qvt.templateHash = (text) => {
        let hash = 0x811c9dc5;
        for (let i = 0; i < text.length; i++) {
            hash ^= text.charCodeAt(i);
            hash = Math.imul(hash, 0x01000193) >>> 0;
        }
        return hash.toString(16);
    };
    qvt.applyRenders = () => {
        const renders = moqui.qvtRenders || {};
        Object.keys(renders).forEach((name) => {
            const comp = qvt.components[name];
            const made = renders[name];
            if (!comp || typeof comp.template !== "string" || made.hash !== qvt.templateHash(comp.template)) return;
            comp.render = made.make(root.Vue);
            delete comp.template;
        });
    };
    // A component of a script that loads after this one (a client part loaded on first use, such as the Assist canvas): its
    // precompiled render function is applied as applyRenders does (moqui.qvtRenders, while the hash matches), so a page of the
    // build without the compiler (webapp-list/webapp[webroot]@qvt-static-only) runs it too, and it is registered on the running application, or kept
    // for start when the application is not running yet. Returns the definition.
    qvt.registerLate = (name, def) => {
        component(name, def);
        const made = (moqui.qvtRenders || {})[name];
        if (made && root.Vue && typeof def.template === "string" && made.hash === qvt.templateHash(def.template)) {
            def.render = made.make(root.Vue);
            delete def.template;
        }
        if (qvt.app) qvt.app.component(name, def);
        return def;
    };

    // config: the settings of the client, or none for those /qapps writes in its page (#moqui-config); a page that has
    // them otherwise (a desktop client's shell, from clientConfig) passes them.
    qvt.start = (given) => {
        qvt.applyRenders();
        const doc = root.document;
        const config = given || JSON.parse(doc.getElementById("moqui-config").textContent);
        qvt.config = config;
        moqui.config = config;
        // the vault screens, which the /qapps page names (not a desktop client's shell, which opens them in a window of their own)
        moqui.vaultScreens = Array.isArray(config.vaultScreens) ? config.vaultScreens : [];
        moqui.vaultDocument = config.vaultDocument === true;
        // the path this page was served for: the server already decided about it, so it is never loaded anew for that reason
        moqui.documentPath = root.location.pathname;
        // The session token now, not at the mount: the mount waits for the language catalog, and a page script (or a test)
        // that posts once the document has loaded would otherwise send an empty token and get a 401.
        if (config.sessionToken) moqui.sessionToken = config.sessionToken;
        moqui.setNumberSeparators(config.locale);
        let catalogReady = Promise.resolve();
        if (moqui.l10n) {
            moqui.l10n.setLocale(config.locale);
            moqui.l10n.setTimeZone(config.timeZone);
            if (config.currencies) moqui.l10n.setCurrencies(config.currencies);
            const catalogUrl = (config.appRootPath || "") + "/apps/l10nCatalog?locale=" + encodeURIComponent((config.locale || "en").replace("-", "_"));
            // The catalog is not reactive, so the app mounts once it is in (or failed, or is slow): text the browser
            // localizes in the first render is then in the user's language.
            const loading = moqui.l10n.loadCatalog(config.locale, () => moqui.request(catalogUrl).then((result) => result.json)).catch((err) => console.warn("no locale catalog", err));
            catalogReady = Promise.race([loading, new Promise((resolve) => root.setTimeout(resolve, 3000))]);
        }
        // Both qvt renderers put confirmations on the control; approval resumes its existing click/submit behavior.
        doc.addEventListener("click", qvt.onConfirmClick, true);
        doc.addEventListener("click", qvt.onRecentAuthClick, true);
        // bubbling, after the components: a plain anchor to a screen in rendered content stays in the shell
        doc.addEventListener("click", qvt.onScreenAnchorClick);
        // a button-menu's arrow keys (ACC-UI-041)
        doc.addEventListener("keydown", qvt.onButtonMenuKeydown);
        const options = rootOptions(config);
        Object.assign(options.methods, qvt.rootMethods);
        // the shell's render function when it is precompiled, else its template for the compiler build
        const shell = qvt.components["m-qapps-root"];
        if (shell.render) options.render = shell.render;
        else options.template = shell.template;
        const app = root.Vue.createApp(options);
        const quasarOptions = { config: Object.assign({ brand: { info: "#1e7b8e" }, notify: { progress: true, closeBtn: "X", position: "top-right" }, loadingBar: { color: "primary", size: "3px", position: "top" } }, config.quasar),
            plugins: qvt.quasarPlugins(root.Quasar) };
        const langKey = String(config.quasarLang || "enUS").replace(/-([a-zA-Z])/g, (m, ch) => ch.toUpperCase()).replace("-", "");
        if (root.Quasar.Lang && root.Quasar.Lang[langKey]) quasarOptions.lang = root.Quasar.Lang[langKey];
        // Quasar's own icons (select arrows, pagination, expansion) as Material Symbols, outlined (the sym_o_* names; qapps.xml loads the set)
        if (root.Quasar.IconSet && root.Quasar.IconSet.materialSymbolsOutlined) quasarOptions.iconSet = root.Quasar.IconSet.materialSymbolsOutlined;
        app.use(root.Quasar, quasarOptions);
        Object.keys(qvt.components).forEach((name) => app.component(name, qvt.components[name]));
        // a list's columns chosen by its width (moqui.listColumns)
        app.directive("m-columns", qvt.columnsDirective);
        qvt.app = app;
        app.config.globalProperties.moqui = moqui;
        // Field rules call $mq. The browser compiler reads this, not the page global.
        app.config.globalProperties.$mq = moqui;
        app.config.globalProperties.window = root;
        app.config.globalProperties.$router = qvt.makeRouter();
        Object.defineProperty(app.config.globalProperties, "$route", { get: () => (moqui.webrootVue ? moqui.webrootVue.getRoute() : { matched: [], params: {} }) });
        // $bridge: a .qvue screen's reads and submits, the same calls as a Vue SFC canvas's (plans/archive/design-dev-aide.md F12),
        // so the code an agent previewed in the sandbox is the screen's: get reads a transition that answers JSON, a
        // name alone being the current screen's; submit posts to a transition of the current screen
        app.config.globalProperties.$bridge = moqui.bridge = moqui.bridge || {
            path(name) {
                const text = String(name || "");
                if (text.charAt(0) === "/") return text;
                return (root.location.pathname || "").replace(/\/+$/, "") + "/" + text.replace(/^\/+/, "");
            },
            get(path, query, list) {
                const params = Object.assign({}, query || {});
                if (list) params.list = list;
                return moqui.request(this.path(path), { params }).then((result) => result.json);
            },
            submit(name, values) {
                return moqui.request(this.path(name), { method: "POST", params: values || {} })
                    .then((result) => ({ status: "saved", json: result.json }), (error) => ({ status: "failed", error: String((error && error.message) || error) }));
            }
        };
        app.config.errorHandler = (err, instance, info) => {
            console.error("Vue error (" + info + ")", err);
            if (moqui.rum && moqui.rum.error) moqui.rum.error(err, "vue " + info);
        };
        return catalogReady.then(() => {
            moqui.webrootVue = app.mount("#apps-root");
            root.addEventListener("popstate", () => { moqui.webrootVue.onPopState(); });
            return moqui.webrootVue;
        });
    };

    // The application starts when the shell is there and the libraries are. A test or another page can load this file alone.
    if (root.document && root.document.getElementById && root.document.getElementById("moqui-config") && root.Vue && root.Quasar) qvt.start();
})(globalThis);
