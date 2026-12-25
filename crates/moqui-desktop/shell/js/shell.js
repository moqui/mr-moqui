/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The desktop client's shell (plans/archive/Mobile-Desktop.md §4, configuration 3): bundled with the app, so it opens with no
// network. The host (src/client/, window.moquiDesktop) keeps the accounts and their device keys; this page asks it which
// account is current and either signs in (Shell/SignIn) or shows the account's shell (Shell/Root). Requests go through
// the host's app scheme to the account's server with its key, so the page holds no credential, sends no cookie and needs
// no CSRF token; the host answers the shell's own requests from its cache when the server cannot be reached.
//
// On the runtime build of Vue, under a CSP without unsafe-eval: the components are the precompiled ones of
// WebrootVue.qvt.render.js (with the call components of WebrootCall.js) and the bundled screens of bundled-screens.js (the
// shell's own, and BasicComms' chat panel, Chat, Inbox, Compose, Call and Dialer, which Shell/Root shows); a screen that is
// not bundled opens in a window of its own, the server's page through the host (moquiDesktop.openRemote).
(function () {
    "use strict";
    const host = window.moquiDesktop;
    const qvt = moqui.qvt;
    fetch("/libs/fonts-extra/installed.json").then(response => response.json()).then(packs => {
        for (const pack of packs) {
            if (pack !== "excalidraw-cjk" && /^[a-z0-9-]+$/.test(pack))
                moqui.loadStylesheet("/libs/fonts-extra/" + pack + "/" + pack + ".css");
        }
    }).catch(error => console.warn("Could not load installed font packs", error));

    // the config until the server's: the runtime build, so loadComponent asks for nothing it cannot make
    moqui.config = { qvt: { build: "runtime", handles: ["static-template"] } };
    // the page's CSP keeps images to its own origin (src/client/assets.rs SHELL_CSP): a mail's images from other sites
    // cannot show here, so the Inbox offers no Show images
    moqui.remoteImages = false;

    // The apps' privacy notice (docs/Privacy.md; plans/archive/Security-Review.md SEC-CLI-122), in the system browser, from the
    // account menu and the sign-in: the store listings link the same page.
    const PRIVACY_URL = "https://github.com/moqui/mr-moqui/blob/master/docs/Privacy.md";
    moqui.shellPrivacy = () => {
        if (host && typeof host.openExternal === "function") Promise.resolve(host.openExternal(PRIVACY_URL)).catch(() => window.open(PRIVACY_URL, "_blank", "noopener"));
        else window.open(PRIVACY_URL, "_blank", "noopener");
    };

    // The comms app of the server (its clientConfig's calls.appRoot, under /qapps), and the bundled BasicComms screens named
    // under it, as the server's paths, so their requests go to its transitions (an app such as BOSS that mounts them under
    // its own root, with its transitions added by screen-extend, gets those): ChatPanel, which opens a room with Chat's room
    // view; Chat; the Inbox (Mail), whose compose docks load Compose; Compose; a call's screen (Calls/Call, m-call), which
    // the page's call store (moqui.call) opens; and the Dialer.
    const commsApp = (config) => String((config.calls && config.calls.appRoot) || "/qapps/BasicComms").replace(/^\/qapps/, "/apps");
    const BUNDLED_COMMS = ["Panel/Chat", "Chat", "Inbox/Mail", "Inbox/Compose", "Calls/Call", "Calls/Dialer", "Settings/Devices"];
    const nameBundled = (config) => {
        BUNDLED_COMMS.forEach((name) => {
            const screen = moqui.qvtBundled["BasicComms/" + name];
            if (screen) moqui.qvtBundled[commsApp(config) + "/" + name] = screen;
        });
    };

    // A comms screen the host keeps for the shell (an OS mailto: link, a notification's link: src/client/windows.rs
    // open_page), taken by Shell/Root as it mounts and when the host pokes it; until then (a sign-in, a load) the host keeps it.
    // As it mounts with no such screen, a build with a start screen (state.startPath) opens that, its home.
    let rootVm = null;
    const takeOpen = (mounting) => {
        if (!rootVm || !host || typeof host.takeOpen !== "function") return;
        const home = () => { if (mounting === true && rootVm && rootVm.startPath) rootVm.goHome(); };
        host.takeOpen().then((path) => {
            if (path && rootVm) rootVm.openPathFromHost(String(path));
            else home();
        }, (err) => { console.info("No link taken from the app", err); home(); });
    };
    const PENDING_SIGN_IN_KEY = "moqui.shell.pendingSignIn";
    const normalizeReturnPath = (raw) => {
        if (typeof raw !== "string") return "";
        const trimmed = raw.trim();
        if (!trimmed || /[\u0000-\u001f\u007f\\]/.test(trimmed) || trimmed.startsWith("//")) return "";
        if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)) return "";
        if (!trimmed.startsWith("/") && !trimmed.startsWith("#") && !trimmed.startsWith("?")) return "";
        return trimmed;
    };
    const takePendingSignIn = () => {
        try {
            const raw = window.sessionStorage && window.sessionStorage.getItem(PENDING_SIGN_IN_KEY);
            if (!raw) return null;
            window.sessionStorage.removeItem(PENDING_SIGN_IN_KEY);
            const parsed = JSON.parse(raw);
            if (!parsed || typeof parsed !== "object") return null;
            return {
                reason: String(parsed.reason || "").trim().slice(0, 200),
                returnPath: normalizeReturnPath(parsed.returnPath)
            };
        } catch (err) { return null; }
    };
    let lastState = { accounts: [] };
    window.moquiShell = Object.freeze({
        poke: () => takeOpen(false),
        requireSignIn: (opts) => {
            const given = opts && typeof opts === "object" ? opts : {};
            const reason = String(given.reason || "").trim().slice(0, 200);
            const returnPath = normalizeReturnPath(given.returnPath);
            signIn(lastState, "", true, "", reason, returnPath);
            return { status: "signin", reason, returnPath };
        }
    });

    // A Vue app of a bundled screen, with Quasar and the client's components, mounted on #shell (the one mounted before
    // is unmounted first).
    let mounted = null;
    let showing = null;
    const mount = (name, props, config) => {
        const root = typeof name === "string" ? moqui.bundledComponent(name) : name;
        if (!root) throw new Error("The shell screen " + name + " is not bundled");
        if (mounted) { mounted.unmount(); mounted = null; rootVm = null; }
        showing = root;
        const app = window.Vue.createApp(root, props);
        const quasarOptions = {
            config: Object.assign({ dark: "auto", brand: { info: "#1e7b8e" }, notify: { progress: true, closeBtn: "X", position: "top-right" } },
                (config && config.quasar) || {}),
            plugins: qvt.quasarPlugins(window.Quasar)
        };
        if (window.Quasar.IconSet && window.Quasar.IconSet.materialSymbolsOutlined) quasarOptions.iconSet = window.Quasar.IconSet.materialSymbolsOutlined;
        app.use(window.Quasar, quasarOptions);
        Object.keys(qvt.components).forEach((component) => app.component(component, qvt.components[component]));
        app.config.globalProperties.moqui = moqui;
        app.config.globalProperties.$mq = moqui;
        app.config.globalProperties.window = window;
        app.config.errorHandler = (err, vm, info) => console.error("Vue error (" + info + ")", err);
        mounted = app;
        return app.mount("#shell");
    };

    // The server's answer to path through the host: its JSON (null when it failed), its status, its text, and whether it
    // came from the host's cache (the server not reached).
    const fetchJson = (path) => moqui.request(path).then((result) => ({
        json: result.json, status: result.status, text: "",
        offline: !!(result.headers && result.headers.get && result.headers.get("X-Moqui-Offline"))
    }), (err) => ({ json: null, status: (err && err.status) || 0, text: (err && moqui.isString(err.text) ? err.text : ""), offline: false }));

    // Why the shell could not open the account: what the server or the host answered.
    const why = (answer) => {
        if (answer.status === 401) return "The server no longer takes this computer's key; sign in again.";
        if (answer.status === 403) return "The server refuses this account on this computer; sign in again.";
        if (answer.status === 0 || answer.status === 502) return answer.text || "The server could not be reached, and nothing is kept for this account yet.";
        return "The server did not answer with its settings (HTTP " + answer.status + ").";
    };

    // Each start's retries stop when another start, a sign-in or the shell's own mount takes over.
    let attempt = 0;
    const signIn = (state, failed, asked, retryServer, reason, returnPath) => {
        attempt++;
        return mount("Shell/SignIn", {
            state,
            failed: failed || "",
            asked: !!asked,
            retryServer: retryServer || "",
            reason: reason || "",
            returnPath: normalizeReturnPath(returnPath)
        }, null);
    };

    // The last settings and apps the server gave this account (MoquiLib scopedKey): a server that restarts or does not
    // answer (502, 503, 504, a lost network) opens the shell with them, offline, and never sends a saved account to the
    // sign-in. Only the server's own refusal of the key (401, 403) or a user's request does.
    const CONFIG_KEY = "moqui.shell.clientConfig";
    const SHELL_DATA_KEY = "moqui.shell.shellData";
    const keep = (key, value) => {
        try { window.localStorage.setItem(moqui.scopedKey(key), JSON.stringify(value)); } catch (err) { /* no storage: not kept */ }
    };
    const kept = (key) => {
        try {
            const value = JSON.parse(window.localStorage.getItem(moqui.scopedKey(key)) || "null");
            return moqui.isPlainObject(value) ? value : null;
        } catch (err) { return null; }
    };
    const refused = (answer) => answer.status === 401 || answer.status === 403;
    // the wait before retry n (1, 2, ...): 1 s, 2 s, 4 s, ... at most 60 s (a test's page sets a shorter first wait)
    const RETRY_MAX_MS = 60000;
    const retryWait = (n) => {
        const first = typeof window.moquiShellRetryMs === "number" ? window.moquiShellRetryMs : 1000;
        return Math.min(RETRY_MAX_MS, first * Math.pow(2, n - 1));
    };

    // A cold start with nothing kept and a server that does not answer: a spinner while the shell asks again, with
    // "Sign in again" for a user who wants the sign-in.
    const Connecting = {
        props: { server: String, failed: String, onSignIn: Function },
        render() {
            const h = window.Vue.h, Q = window.Quasar;
            return h("div", { class: "column flex-center q-pa-lg text-center m-shell-connecting", style: "min-height: 100vh" }, [
                h(Q.QSpinner, { size: "48px", color: "primary" }),
                h("div", { class: "text-h6 q-mt-md" }, this.t("Connecting to the server")),
                this.server ? h("div", { class: "text-caption" }, this.server) : null,
                this.failed ? h("div", { class: "text-caption text-grey-7 q-mt-sm m-shell-connecting-why" }, this.failed) : null,
                h("div", { class: "text-caption text-grey-7" }, this.t("Trying again...")),
                h(Q.QBtn, { flat: true, noCaps: true, color: "primary", class: "q-mt-md m-shell-sign-in-again", label: this.t("Sign in again"),
                    onClick: () => this.onSignIn() })
            ]);
        },
        methods: { t: (text) => moqui.t(text) }
    };
    const accountServer = (state) => {
        const account = (state.accounts || []).find((item) => item.id === state.current);
        return (account && account.server) || "";
    };

    const start = () => {
        if (!host || !host.state) {
            document.getElementById("shell").textContent = "This page is the desktop client's shell; it runs in the MR Moqui app.";
            return;
        }
        qvt.applyRenders();
        const params = new URL(location.href).searchParams;
        let asked = null;
        let failedBefore = "";
        let retryServer = "";
        let reason = "";
        let returnPath = "";
        let state = { accounts: [] };
        const pending = takePendingSignIn();
        if (pending) {
            reason = pending.reason;
            returnPath = pending.returnPath;
            asked = true;
        }
        // the browser storage of accounts the host deleted goes first (a shared device's account signed out)
        host.state().then((given) => (host.clearScopes ? host.clearScopes(given && given.clearScopes) : Promise.resolve()).then(() => given)).then((given) => {
            state = given || state;
            lastState = state;
            // the page's query only from the host's own load of it (its token, answered once by its state): the sign-in it
            // asks for, why the last one failed (an SSO sign-in that did not finish), and its server
            const token = params.get("load");
            if (token && token === state.loadToken) {
                asked = params.get("signIn") || asked;
                failedBefore = params.get("failed") || "";
                retryServer = params.get("server") || "";
                reason = params.get("reason") || reason;
                returnPath = normalizeReturnPath(params.get("returnPath")) || returnPath;
            }
            // what this page keeps in the browser's storage is the account's (MoquiLib scopedKey)
            moqui.storageScope = state.current || "";
            if (!state.current || !state.signedIn || asked) {
                signIn(state, failedBefore, asked, retryServer, reason, returnPath);
                return null;
            }
            return openAccount(state, 0);
        }).catch((err) => {
            console.error("The shell did not start", err);
            signIn(state, String((err && err.message) || "The shell did not start"));
        });
    };

    // The account's shell: the server's settings and apps, else the kept ones (offline) while the shell asks again; a cold
    // start with nothing kept waits on Connecting. tries: the retries so far.
    const openAccount = (state, tries) => {
        const mine = ++attempt;
        return Promise.all([fetchJson("/qapps/clientConfig"), fetchJson("/shellData")]).then(([configAnswer, shellAnswer]) => {
            if (mine !== attempt) return null;
            let config = configAnswer.json;
            let shellJson = shellAnswer.json;
            let offline = configAnswer.offline || shellAnswer.offline;
            if (moqui.isPlainObject(config)) {
                keep(CONFIG_KEY, config);
                if (moqui.isPlainObject(shellJson)) keep(SHELL_DATA_KEY, shellJson);
            } else if (refused(configAnswer)) {
                signIn(state, why(configAnswer));
                return null;
            } else {
                config = kept(CONFIG_KEY);
                const later = () => {
                    if (mine !== attempt) return;
                    // the server answers again: a shell with no screen open opens again with its settings; else it
                    // stays as it is, and Root loads the page again when its socket opens (socketState)
                    fetchJson("/qapps/clientConfig").then((answer) => {
                        if (mine !== attempt) return;
                        if (moqui.isPlainObject(answer.json) && !answer.offline) {
                            keep(CONFIG_KEY, answer.json);
                            if (!rootVm || !rootVm.view) openAccount(state, 0);
                        } else if (refused(answer)) {
                            signIn(state, why(answer));
                        } else {
                            tries++;
                            setTimeout(later, retryWait(tries));
                        }
                    });
                };
                if (!config) {
                    console.info("The server did not answer and nothing is kept: asking again", configAnswer.status);
                    if (showing !== Connecting) mount(Connecting, { server: accountServer(state), failed: why(configAnswer),
                        onSignIn: () => signIn(state, why(configAnswer), true) }, null);
                    setTimeout(() => { if (mine === attempt) openAccount(state, tries + 1); }, retryWait(tries + 1));
                    return null;
                }
                console.info("The server did not answer: the kept settings, offline", configAnswer.status);
                offline = true;
                if (!moqui.isPlainObject(shellJson)) shellJson = kept(SHELL_DATA_KEY);
                setTimeout(later, retryWait(tries + 1));
            }
            config.qvt = { build: "runtime", handles: ["static-template"] };
            moqui.config = config;
            qvt.config = config;
            // what the server offers of its speech (its gateway's, and whether the browser's API may stand in), after this
            // computer's own models (js/WebrootSpeech.js)
            if (moqui.speech) moqui.speech.configure(config.server && config.server.features && config.server.features.speech);
            nameBundled(config);
            moqui.setNumberSeparators(config.locale);
            // no apps (a server that did not answer them) is an empty list, not a shell that does not open
            const shellData = moqui.isPlainObject(shellJson) ? shellJson : { apps: [], counts: null };
            if (moqui.l10n) {
                moqui.l10n.setLocale(config.locale);
                moqui.l10n.setTimeZone(config.timeZone);
                if (config.currencies) moqui.l10n.setCurrencies(config.currencies);
            }
            const ready = moqui.l10n
                ? Promise.race([
                    moqui.l10n.loadCatalog(config.locale, () => moqui.request("/apps/l10nCatalog?locale=" + encodeURIComponent((config.locale || "en").replace("-", "_")))
                        .then((result) => result.json)).catch((err) => console.warn("no locale catalog", err)),
                    new Promise((resolve) => setTimeout(resolve, 3000))
                ])
                : Promise.resolve();
            return ready.then(() => {
                rootVm = mount("Shell/Root", {
                    state,
                    config,
                    shellData,
                    offline,
                    chatPath: commsApp(config) + "/Panel/Chat",
                    commsPath: commsApp(config)
                }, config);
                // a link the host kept for the shell (opened while it signed in or loaded), else the start screen
                takeOpen(true);
            });
        }).catch((err) => {
            console.error("The shell did not start", err);
            signIn(state, String((err && err.message) || "The shell did not start"));
        });
    };

    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start, { once: true });
    else start();
})();
