/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
"use strict";
test("startup sets the session token before mounting and history preserves fragment-only navigation", async () => {
    const config = document.createElement("script");
    config.type = "application/json"; config.id = "moqui-config";
    config.textContent = JSON.stringify({ sessionToken: "token-before-mount", locale: "en", basePath: "/apps", linkBasePath: "/qapps", darkMode: true });
    document.body.appendChild(config);
    // The mount waits for the catalog, but a post can already use the page's token.
    let releaseCatalog;
    moqui.request = () => new Promise((resolve) => { releaseCatalog = resolve; });
    let mounted = false;
    const visits = [];
    const screenUrl = "/qapps/dev/Artifacts/Refs?artifactId=entity%3AUserAccount&name=User%20Account";
    const vm = { currentLinkUrl: screenUrl, bodyParameters: { draft: "unsaved" },
        setUrl(url, body, done, push) { visits.push({ url, body, done, push }); this.currentLinkUrl = url; } };
    let quasarConfig;
    const app = { use(plugin, options) { quasarConfig = options.config; }, component() {}, directive() {}, config: { globalProperties: {} }, mount() { mounted = true; return vm; } };
    window.Vue = { createApp: (options) => { vm.onPopState = options.methods.onPopState.bind(vm); return app; } };
    window.Quasar = {};
    const started = moqui.qvt.start();
    assert.equal(mounted, false);
    assert.equal(quasarConfig.dark, true, "the page is dark while the mount waits");
    assert.equal(moqui.sessionToken, "token-before-mount", "a post made before the mount carries the page's token");
    releaseCatalog({ json: {} });
    await started;
    assert.equal(mounted, true);

    // start puts a button menu's arrow keys on the document (ACC-UI-041, qvt.onButtonMenuKeydown)
    const menu = document.createElement("div");
    menu.className = "q-menu m-button-menu";
    menu.innerHTML = '<div class="q-item"><button id="menu-one">One</button></div><div class="q-item"><button id="menu-two">Two</button></div>';
    document.body.appendChild(menu);
    menu.querySelector("#menu-one").focus();
    menu.querySelector("#menu-one").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
    assert.equal(document.activeElement.id, "menu-two", "ArrowDown in a button menu moves to its next action");
    menu.remove();

    const originalUrl = location.href;
    const fixture = document.createElement("div");
    fixture.innerHTML = '<input id="history-draft"><a id="history-jump" href="#history-end">Uses</a>' +
        '<div id="history-start"></div><div style="height:1600px"></div><div id="history-end">Uses</div>';
    document.body.appendChild(fixture);
    const input = fixture.querySelector("input");
    input.value = "keep this unsaved draft";
    const move = (action) => new Promise((resolve, reject) => {
        const finish = () => { clearTimeout(timer); requestAnimationFrame(() => resolve()); };
        const timer = setTimeout(() => { removeEventListener("popstate", finish); reject(new Error("history event did not arrive")); }, 2000);
        addEventListener("popstate", finish, { once: true });
        action();
    });
    try {
        // The browser keeps '+' and a trailing slash; the shell stores the same query/path in canonical form.
        history.replaceState(null, "", screenUrl.replace("Refs?", "Refs/?").replace("User%20Account", "User+Account"));
        await move(() => fixture.querySelector("a").click());
        assert.equal(location.hash, "#history-end");
        assert.ok(window.scrollY > 0, "the native fragment scroll remains in place");
        fixture.querySelector("a").href = "#history-start";
        await move(() => fixture.querySelector("a").click());
        await move(() => history.back());
        assert.equal(location.hash, "#history-end");
        await move(() => history.forward());
        assert.equal(location.hash, "#history-start");
        assert.deepEqual(visits, [], "fragment navigation never calls the screen loader");
        assert.equal(fixture.querySelector("input"), input, "the form DOM survives");
        assert.equal(input.value, "keep this unsaved draft");
        assert.deepEqual(vm.bodyParameters, { draft: "unsaved" });

        const otherQuery = "/qapps/dev/Artifacts/Refs?artifactId=entity%3AUserGroup";
        history.pushState(null, "", otherQuery);
        vm.currentLinkUrl = otherQuery;
        await move(() => history.back());
        assert.equal(visits.length, 1);
        assert.equal(visits[0].url, location.pathname + location.search);
        assert.equal(visits[0].push, false, "history does not push a new entry");
        await move(() => history.forward());
        assert.equal(visits.length, 2);
        assert.equal(visits[1].url, otherQuery);
        const otherPath = "/qapps/dev/Artifacts/Search";
        history.pushState(null, "", otherPath);
        vm.currentLinkUrl = otherPath;
        await move(() => history.back());
        assert.equal(visits[2].url, otherQuery);
        await move(() => history.forward());
        assert.equal(visits[3].url, otherPath);

        // The menu shows /qapps/dev at its default subscreen, so the screen's link URL is not the address bar: history
        // compares the bar with the bar as last pushed, and a fragment link there still keeps the form.
        history.pushState(null, "", "/qapps/dev/");
        vm.currentLinkUrl = "/qapps/dev/Overview";
        vm.historyUrl = "/qapps/dev";
        fixture.querySelector("a").href = "#history-end";
        await move(() => fixture.querySelector("a").click());
        await move(() => history.back());
        assert.equal(visits.length, 4, "a fragment link under a default subscreen does not reload the screen");
        assert.equal(fixture.querySelector("input"), input);
        assert.equal(input.value, "keep this unsaved draft");
    } finally {
        history.replaceState(null, "", originalUrl);
        fixture.remove();
    }
});

test("the page of a user with dark mode starts dark, until Quasar sets the mode on the body", async () => {
    const sheet = document.createElement("link");
    sheet.rel = "stylesheet"; sheet.href = "/css/WebrootVue.qvt.css";
    const mode = document.createElement("div");
    mode.id = "m-start-mode"; mode.hidden = true;
    const kept = document.body.className;
    document.body.className = "";
    document.body.style.setProperty("--q-dark-page", "#121212");
    const color = () => getComputedStyle(document.body).backgroundColor;
    try {
        await new Promise((resolve, reject) => { sheet.onload = resolve; sheet.onerror = reject; document.head.appendChild(sheet); });
        assert.equal(color(), "rgb(244, 246, 248)", "light without it");
        document.body.appendChild(mode);
        mode.dataset.dark = "true";
        assert.equal(color(), "rgb(18, 18, 18)");
        document.body.className = "body--light";
        assert.equal(color(), "rgb(244, 246, 248)", "a user who then changes to light mode");
    } finally {
        document.body.className = kept;
        document.body.style.removeProperty("--q-dark-page");
        mode.remove();
        sheet.remove();
    }
});
