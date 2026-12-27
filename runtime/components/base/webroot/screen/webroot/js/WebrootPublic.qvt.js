/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The public shell of the anonymous token routes (/s/token, /u/token, /call/token; PublicShell.xml): a Vue and Quasar
 * application with the m-* components of WebrootVue.qvt.js (loaded before this, for its components only) that shows one
 * screen, the route's, with no header, drawers or login. It takes its settings from
 * <script type="application/json" id="moqui-public-config">: route {name, basePath, title, renderModes}, context (what the
 * route's token check answered), the locale and the theme's Quasar configuration. The screen loads as basePath.qvt (or
 * .qvue, .qjs, by its render modes) and its transitions are under basePath. The root offers the parts of m-qapps-root a
 * screen and the m-* components use (setUrl, currentParameters, currentLinkPath, basePath, ...); a link outside the route
 * leaves the page.
 *
 * Island mode (config shell: "island") renders a route's screen without the q-layout at a named element of a page the
 * server rendered, possibly several per page, each its own Vue app with its own config: a
 * <script type="application/json" data-moqui-island="mountId"> holds each island's config (the same shape, with shell
 * "island"), and the island mounts at the element with that id. A link under an island's route reloads only that island
 * and leaves the page's URL as it is. The page mode is unchanged.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const qvt = moqui && moqui.qvt;

    // The roots are render functions, so a page on the runtime build of Vue (no template compiler, and no 'unsafe-eval' in
    // its policy) mounts them as the compiler build does. The screen: its component once loaded, the not-found text when
    // it failed, else a spinner.
    const renderScreen = (vm, Vue) => {
        if (vm.activeComponent) return Vue.h(Vue.resolveDynamicComponent(vm.activeComponent));
        if (vm.failed) return Vue.h("div", { class: "text-body1 q-pa-lg text-center" }, Vue.toDisplayString(vm.labels.notFound));
        return Vue.h("div", { class: "row justify-center q-pa-xl" }, [Vue.h(Vue.resolveComponent("q-spinner"), { size: "2em" })]);
    };
    // The page: the screen in a Quasar layout.
    function renderRoot() {
        const Vue = root.Vue;
        const h = Vue.h;
        const screen = renderScreen(this, Vue);
        const page = Vue.resolveComponent("q-page");
        const container = Vue.resolveComponent("q-page-container");
        return h(Vue.resolveComponent("q-layout"), { view: "hHh lpR fFf", class: "m-public-shell" }, {
            default: () => [h(container, null, { default: () => [h(page, { class: "q-pa-md" }, {
                default: () => [h("div", { class: "m-public-page", style: "max-width:1100px;margin:0 auto;" }, [screen])]
            })] })]
        });
    }
    // An island: the screen alone, in the page around it.
    function renderIsland() {
        return root.Vue.h("div", { class: "m-public-island" }, [renderScreen(this, root.Vue)]);
    }
    const isIsland = (config) => config && config.shell === "island";
    // The page's config: only a <script type="application/json">, so markup of the page (a theme's
    // <div id="moqui-public-config">) cannot stand in for it.
    const pageConfigElement = (doc) => {
        const found = doc && doc.getElementById ? doc.getElementById("moqui-public-config") : null;
        return found && found.tagName === "SCRIPT" && found.type === "application/json" ? found : null;
    };

    // A location share's guest link (/location/<selector>#<secret>, the tools route location; plans/archive/Location-Sharing.md
    // §3.7): its secret is the URL's fragment. It is taken here, as this script loads and before the route's screen does,
    // and the address bar is set to the URL without it, so a copy, a bookmark or a later Referer has none; it is kept for
    // the tab (session storage) so a reload still reads it, and the page asks for it by moqui.routeFragment(). The first
    // URL may still be in the browser's history and its sync, which keep what was opened.
    let routeFragment = null;
    let routeFragmentKey = null;
    (() => {
        const element = pageConfigElement(root.document);
        if (!element || !root.location) return;
        let config = null;
        try { config = JSON.parse(element.textContent); } catch (err) { return; }
        if (!config || !config.route || config.route.name !== "location") return;
        const key = "moqui.routeFragment:" + config.route.basePath;
        routeFragmentKey = key;
        const hash = String(root.location.hash || "").replace(/^#/, "");
        if (hash) {
            routeFragment = hash;
            if (root.history && root.history.replaceState) root.history.replaceState(null, "", root.location.pathname + root.location.search);
            try { root.sessionStorage.setItem(key, hash); } catch (err) { /* this page alone */ }
        } else {
            try { routeFragment = root.sessionStorage.getItem(key); } catch (err) { routeFragment = null; }
        }
    })();
    if (moqui) moqui.routeFragment = () => routeFragment;
    // the page's "this link has ended or was not found": the secret forgotten, here and in the tab's storage
    if (moqui) moqui.clearRouteFragment = () => {
        routeFragment = null;
        if (routeFragmentKey) { try { root.sessionStorage.removeItem(routeFragmentKey); } catch (err) { /* nothing kept */ } }
    };

    const queryOf = (search) => {
        const out = {};
        new root.URLSearchParams(search || "").forEach((value, key) => { out[key] = value; });
        return out;
    };

    // The root's options: the route's screen as the one active component, and the parts of the /qapps root the components ask
    // for. Exposed as moqui.publicRootOptions for a test.
    const publicRootOptions = (config) => {
        const route = config.route || {};
        const basePath = route.basePath || "";
        return {
            data() {
                return {
                    activeComponent: null, failed: false, loading: 0, config: config, labels: config.labels || {}, context: config.context || {},
                    basePath: basePath, linkBasePath: basePath, appRootPath: config.appRootPath || "", currentPath: basePath,
                    currentPathList: [], currentParameters: queryOf(root.location ? root.location.search : ""), activeSubscreens: [],
                    navMenuList: [], moquiSessionToken: config.sessionToken || "", userId: null, formsVersion: 0, notifyHistoryList: []
                };
            },
            computed: {
                currentLinkPath() { return this.basePath; }
            },
            // the route's screen for inject: ["mScreen"], as the /qapps root gives it
            provide() {
                const vm = this;
                return { mScreen: { get url() { const search = moqui.objToSearch(vm.currentParameters); return vm.basePath + (search ? "?" + search : ""); },
                    get path() { return vm.basePath; }, get parameters() { return vm.currentParameters; }, containerId: null } };
            },
            methods: {
                // a path under the route stays here (its parameters reload the screen); any other URL leaves the page
                setUrl(url) {
                    if (url == null) return;
                    const href = typeof url === "string" ? url : moqui.makeHref(url);
                    const parsed = moqui.parseHref(href);
                    if (parsed.path === this.basePath || parsed.path === "") {
                        this.currentParameters = parsed.query || {};
                        // an island is part of a page whose URL is not its own
                        if (!isIsland(config) && root.history && root.history.replaceState) root.history.replaceState(null, "", href);
                        this.load();
                    } else root.location.assign(href);
                },
                setParameters(parameters) { this.currentParameters = Object.assign({}, this.currentParameters, parameters || {}); },
                getLinkPath(path) { return path; },
                getRoute() { return { path: this.basePath, matched: [{ path: this.basePath }], params: {}, query: this.currentParameters }; },
                // a form's answer may name the token of a session it began: this root sends it from now on, and so do the
                // page's other islands
                getCsrfToken(response) {
                    const token = response && response.headers && response.headers.get ? response.headers.get("X-CSRF-Token") : null;
                    if (!token) return;
                    moqui.sessionToken = token;
                    [this].concat(Object.values(moqui.publicIslands || {})).forEach((vm) => { vm.moquiSessionToken = token; });
                },
                addNotify(message, type) { this.notifyHistoryList.unshift({ message, type, time: Date.now() }); },
                reLoginCheckShow() { root.location.reload(); },
                setPreference() {},
                setScreenContext() {},
                removeScreenContext() {},
                addSubscreen() {},
                addContainer() {},
                removeContainer() {},
                hideContainer() {},
                loadContainer() {},
                reloadContainer() {},
                load() {
                    this.loading++;
                    const search = Object.keys(this.currentParameters).map((key) => encodeURIComponent(key) + "=" +
                        encodeURIComponent(this.currentParameters[key])).join("&");
                    moqui.loadComponent({ path: this.basePath, search: search, renderModes: route.renderModes || [] }, (comp) => {
                        this.loading = Math.max(0, this.loading - 1);
                        if (!comp || comp === moqui.NotFound) { this.failed = true; this.activeComponent = null; return; }
                        this.failed = false;
                        this.activeComponent = comp;
                    }, "public-screen-root");
                }
            },
            created() {
                moqui.sessionToken = this.moquiSessionToken;
                moqui.appRootPath = this.appRootPath;
            },
            mounted() {
                const container = root.document.getElementById(isIsland(config) ? config.mount : "public-root");
                if (container) container.style.display = "";
                this.load();
            }
        };
    };
    if (moqui) moqui.publicRootOptions = publicRootOptions;

    // What every app of the page shares, set once from the first config.
    let globalsSet = false;
    const setGlobals = (config) => {
        if (globalsSet) return;
        globalsSet = true;
        if (qvt) {
            qvt.applyRenders();
            qvt.config = config;
        }
        moqui.config = config;
        if (moqui.setNumberSeparators) moqui.setNumberSeparators(config.locale);
        if (moqui.l10n) {
            moqui.l10n.setLocale(config.locale);
            moqui.l10n.setTimeZone(config.timeZone);
        }
    };

    // The messages the page's configs carry (each island's own texts, IslandMessages.js): a public page loads no locale
    // catalog, so these are what moqui.l10n.localize finds; every island of the page adds its own before it mounts.
    const messages = {};
    const addMessages = (config) => {
        if (!moqui.l10n || !config.messages || typeof config.messages !== "object") return;
        Object.assign(messages, config.messages);
        moqui.l10n.setCatalog(Object.assign({}, messages));
    };

    // One Vue app of a config, mounted at `selector`; its $route is its own root's.
    const mountApp = (config, render, selector) => {
        setGlobals(config);
        addMessages(config);
        const options = publicRootOptions(config);
        options.render = render;
        const app = root.Vue.createApp(options);
        const quasarOptions = { config: Object.assign({ notify: { progress: true, closeBtn: "X", position: "top-right" } }, config.quasar),
            plugins: qvt && qvt.quasarPlugins ? qvt.quasarPlugins(root.Quasar) : { Notify: root.Quasar.Notify, LoadingBar: root.Quasar.LoadingBar, Dialog: root.Quasar.Dialog } };
        const langKey = String(config.quasarLang || "enUS").replace(/-([a-zA-Z])/g, (m, ch) => ch.toUpperCase()).replace("-", "");
        if (root.Quasar.Lang && root.Quasar.Lang[langKey]) quasarOptions.lang = root.Quasar.Lang[langKey];
        if (root.Quasar.IconSet && root.Quasar.IconSet.materialSymbolsOutlined) quasarOptions.iconSet = root.Quasar.IconSet.materialSymbolsOutlined;
        app.use(root.Quasar, quasarOptions);
        if (qvt) Object.keys(qvt.components).forEach((name) => { if (name !== "m-qapps-root") app.component(name, qvt.components[name]); });
        if (qvt && qvt.columnsDirective) app.directive("m-columns", qvt.columnsDirective);
        app.config.globalProperties.moqui = moqui;
        app.config.globalProperties.window = root;
        if (qvt && qvt.makeRouter) app.config.globalProperties.$router = qvt.makeRouter();
        let mounted = null;
        Object.defineProperty(app.config.globalProperties, "$route", { get: () => {
            const owner = mounted || moqui.webrootVue;
            return owner ? owner.getRoute() : { matched: [], params: {} };
        } });
        app.config.errorHandler = (err, instance, info) => { console.error("Vue error (" + info + ")", err); };
        mounted = app.mount(selector);
        return mounted;
    };

    const start = () => {
        const config = JSON.parse(pageConfigElement(root.document).textContent);
        if (isIsland(config) && config.mount) return startIslands();
        moqui.webrootVue = mountApp(config, renderRoot, "#public-root");
        return moqui.webrootVue;
    };

    // The islands of a page: each <script type="application/json" data-moqui-island="mountId"> with the config of the
    // island at that element (shell "island"), and #moqui-public-config when it says shell "island" with its mount.
    const islandConfigs = (doc) => {
        const found = [];
        const scripts = doc.querySelectorAll ? Array.from(doc.querySelectorAll('script[type="application/json"][data-moqui-island]')) : [];
        for (const script of scripts) {
            try {
                const config = Object.assign(JSON.parse(script.textContent), { shell: "island", mount: script.getAttribute("data-moqui-island") });
                if (config.mount && doc.getElementById(config.mount)) found.push(config);
            } catch (err) { console.error("A public island's config is not JSON", err); }
        }
        const page = pageConfigElement(doc);
        if (page) {
            try {
                const config = JSON.parse(page.textContent);
                if (isIsland(config) && config.mount && doc.getElementById(config.mount) && !found.some((other) => other.mount === config.mount)) found.push(config);
            } catch (err) { console.error("The public config is not JSON", err); }
        }
        return found;
    };

    // Mount every island; one that fails is logged and the others still mount. The first is moqui.webrootVue, for the
    // components that ask the root.
    const startIslands = () => {
        const islands = {};
        for (const config of islandConfigs(root.document)) {
            try {
                islands[config.mount] = mountApp(config, renderIsland, "#" + config.mount);
                if (!moqui.webrootVue) moqui.webrootVue = islands[config.mount];
            } catch (err) { console.error("The public island " + config.mount + " did not mount", err); }
        }
        moqui.publicIslands = islands;
        return islands;
    };
    if (moqui) {
        moqui.publicIslandConfigs = islandConfigs;
        moqui.startPublicIslands = startIslands;
        moqui.publicRenders = { root: renderRoot, island: renderIsland };
    }
    if (moqui) moqui.startPublic = start;

    const ready = root.document && root.document.getElementById && root.Vue && root.Quasar && moqui;
    if (ready && pageConfigElement(root.document)) start();
    else if (ready && root.document.querySelector && root.document.querySelector("script[data-moqui-island]")) startIslands();
})(globalThis);
