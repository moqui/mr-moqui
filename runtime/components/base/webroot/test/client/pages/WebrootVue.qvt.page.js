// The qvt components, in the page. Was js/WebrootVue.qvt.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
const compiler = globalThis.VueCompilerDOM;
const qvt = moqui.qvt;

test("confirmed clicks preserve modifiers and cannot act on moved, disabled or stale targets", async () => {
    const fixture = document.createElement("div");
    fixture.innerHTML = '<button type="button" data-confirm="Run this action?"><span id="confirm-icon">Run</span></button><div id="moved-target"></div><a id="confirm-link" href="/next">Next</a>';
    document.body.appendChild(fixture);
    const control = fixture.querySelector("button"), icon = fixture.querySelector("span"), elsewhere = fixture.querySelector("div"), link = fixture.querySelector("a");
    const savedConfirm = moqui.confirmAction, savedOpen = window.open, answers = [], actions = [], opened = [], visits = [], external = [];
    let movedActions = 0;
    moqui.confirmAction = () => new Promise(resolve => answers.push(resolve));
    window.open = (...args) => opened.push(args);
    const answer = async value => { answers.shift()(value); await new Promise(resolve => setTimeout(resolve, 0)); };
    const click = (element, extra) => element.dispatchEvent(new MouseEvent("click", Object.assign({ bubbles: true, cancelable: true, button: 0 }, extra)));
    const vm = { $el: link, disable: false, confirmation: "Leave this record?", external: false, href: "/next", linkHref: "/next", loadId: "",
        $root: { setUrl: path => visits.push(path) } };
    control.addEventListener("click", event => actions.push({ target: event.target.tagName, ctrl: event.ctrlKey, meta: event.metaKey, shift: event.shiftKey, alt: event.altKey }));
    elsewhere.addEventListener("click", () => movedActions++);
    link.addEventListener("click", event => qvt.components["m-link"].methods.go.call(vm, event));
    link.addEventListener("click", event => {
        if (vm.external) { external.push({ prevented: event.defaultPrevented, meta: event.metaKey, target: link.target, href: link.href }); event.preventDefault(); }
    });
    document.addEventListener("click", qvt.onConfirmClick, true);
    try {
        click(icon, { ctrlKey: true, metaKey: true, shiftKey: true, altKey: true });
        assert.equal(actions.length, 0);
        elsewhere.appendChild(icon);
        await answer(true);
        assert.deepEqual(actions, [{ target: "BUTTON", ctrl: true, meta: true, shift: true, alt: true }]);
        assert.equal(movedActions, 0, "a connected descendant moved elsewhere never receives the approved replay");

        click(control); control.setAttribute("data-confirm", "A different action?"); await answer(true);
        assert.equal(actions.length, 1, "changed confirmation text invalidates the pending approval");
        click(control); control.disabled = true; await answer(true); control.disabled = false;
        assert.equal(actions.length, 1, "a disabled control cannot replay");
        click(control); control.remove(); await answer(true);
        assert.equal(actions.length, 1, "a removed control cannot replay");

        click(link, { ctrlKey: true }); await answer(true);
        assert.deepEqual(opened, [["/next", "_blank"]]);
        assert.deepEqual(visits, []);
        click(link); vm.linkHref = "/changed"; await answer(true);
        assert.deepEqual(visits, [], "a changed link target invalidates the pending approval");
        vm.external = true; vm.href = vm.linkHref = link.href = "https://example.invalid/record"; link.target = "_blank";
        click(link, { metaKey: true }); await answer(true);
        assert.deepEqual(external, [{ prevented: false, meta: true, target: "_blank", href: "https://example.invalid/record" }], "external links retain their native target and modifiers");
    } finally {
        document.removeEventListener("click", qvt.onConfirmClick, true);
        moqui.confirmAction = savedConfirm; window.open = savedOpen; fixture.remove();
    }
});

test("every component has a template that compiles", () => {
    const names = Object.keys(qvt.components);
    assert.ok(names.length >= 38, "components: " + names.length);
    names.forEach((name) => {
        const template = qvt.components[name].template;
        if (!template) return;
        const errors = [];
        compiler.compile(template, { mode: "function", onError: (err) => errors.push(err.message) });
        assert.deepEqual(errors, [], name);
    });
});

test("the components the macros write are all defined", async () => {
    const used = new Set();
    for (const file of ["ScreenQvt.js", "ScreenQvtStatic.js"]) {
        const macros = await (await fetch("/files/component/framework/template/screen/" + file)).text();
        for (const match of macros.matchAll(/<(m-[a-z-]+)/g)) used.add(match[1]);
    }
    // m-box-body and the like are written through a string that holds the whole tag
    assert.ok(used.size >= 20, "tags: " + used.size);
    used.forEach((name) => assert.ok(qvt.components[name], name + " is written by ScreenQvt.js but not defined"));
});

// A Boolean prop given as text is the text: "false" is truthy, so container-box initial="closed" stayed open. The macros bind a
// Boolean prop (":initial-open") or write it with no value; this reads every m-* tag of the render goldens.
test("no golden writes a Boolean prop of an m-* component as text", async () => {
    const hyphen = (name) => name.replace(/[A-Z]/g, (ch) => "-" + ch.toLowerCase());
    const isBoolean = (prop) => prop === Boolean || (Array.isArray(prop) && prop.includes(Boolean)) ||
        (prop && (prop.type === Boolean || (Array.isArray(prop.type) && prop.type.includes(Boolean))));
    const booleans = {};
    Object.keys(qvt.components).forEach((name) => {
        const props = qvt.components[name].props;
        if (!props || Array.isArray(props)) return;
        Object.keys(props).forEach((key) => { if (isBoolean(props[key])) (booleans[name] = booleans[name] || new Set()).add(hyphen(key)); });
    });
    assert.ok(booleans["m-container-box"].has("initial-open"));
    // The offline origin does not list a directory. These are the .qvt and .html names in the three dirs at conversion.
    // A golden added later is covered when this list grows.
    const files = {
        "script/testdata/screen/qvt/render": ["Dashboard.qvt", "braces.qvt", "cells.qvt", "codeview.qvt", "containers.qvt", "extras.qvt", "fields.qvt", "gated.qvt", "htmlview.qvt", "lists.qvt", "menu-one.qvt", "menu-two.qvt", "panel-one.qvt", "panel-two.qvt", "records.qvt", "shell.qvt", "split.qvt", "stack.qvt", "status.qvt", "views.qvt", "wizard.qvt"],
        "screen/testdata/Static/golden/render": ["Dashboard.html", "braces.html", "cells.html", "containers.html", "extras.html", "fields.html", "gated.html", "lists.html", "mobile.html", "panels.html", "records.html", "shell.html", "split.html", "status.html", "views.html"],
        "screen/testdata/Static/golden": ["Items.template.html", "Parity.template.html"]
    };
    const found = [];
    let tags = 0;
    for (const dir of Object.keys(files)) {
        for (const file of files[dir]) {
            const text = await (await fetch("/files/crates/moqui-core/src/" + dir + "/" + file)).text();
            for (const tag of text.matchAll(/<(m-[a-z-]+)((?:\s+[^\s=>]+(?:="[^"]*")?)*)\s*\/?>/g)) {
                const names = booleans[tag[1]];
                if (!names) continue;
                tags++;
                for (const at of tag[2].matchAll(/\s+([^\s=>]+)(?:="([^"]*)")?/g)) {
                    if (names.has(at[1]) && at[2] !== undefined && at[2] !== "" && at[2] !== at[1]) found.push(dir + "/" + file + ": " + tag[1] + " " + at[1] + '="' + at[2] + '"');
                }
            }
        }
    }
    assert.ok(tags > 50, "tags read: " + tags);
    assert.deepEqual(found, []);
});

test("both shells install Quasar's Notify, LoadingBar and Dialog plugins", async () => {
    const quasar = { Notify: { n: 1 }, LoadingBar: { l: 1 }, Dialog: { d: 1 }, Loading: { x: 1 } };
    assert.deepEqual(qvt.quasarPlugins(quasar), { Notify: quasar.Notify, LoadingBar: quasar.LoadingBar, Dialog: quasar.Dialog });
    assert.deepEqual(qvt.quasarPlugins({ Notify: quasar.Notify }), { Notify: quasar.Notify });
    for (const file of ["WebrootVue.qvt.js", "WebrootPublic.qvt.js"]) {
        assert.match(await (await fetch("/js/" + file)).text(), /plugins: (qvt && qvt\.quasarPlugins \? )?qvt\.quasarPlugins\(root\.Quasar\)/, file);
    }
});

test("the shell mounts: links, dark mode, and the latest page address", async () => {
    const options = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" });
    const link = options.methods.getLinkPath;
    const vmLike = { appRootPath: "", linkBasePath: "/qapps" };
    assert.equal(link.call(vmLike, "/apps/System/Foo?a=1"), "/qapps/System/Foo?a=1");
    assert.equal(link.call(vmLike, "/qapps/System"), "/qapps/System");
    assert.equal(link.call({ appRootPath: "/moqui", linkBasePath: "/moqui/qapps" }, "/apps/x"), "/moqui/qapps/x");
    assert.equal(link.call(vmLike, { path: "/apps/a", query: { b: "1 2" } }), "/qapps/a?b=1%202");
    const data = options.data();
    assert.equal(data.basePath, "/apps");
    assert.equal(options.computed.basePathSize.call({ basePath: "/moqui/apps", appRootPath: "/moqui" }), 1);
    assert.equal(options.computed.basePathSize.call({ basePath: "/apps", appRootPath: "" }), 1);
    // the current path text is the path list, then the extra path
    const cp = options.computed.currentPath;
    assert.equal(cp.get.call({ basePath: "/apps", currentPathList: ["System", "Foo"], extraPathList: ["x"] }), "/apps/System/Foo/x");
    const target = { basePath: "/apps", linkBasePath: "/qapps", currentPathList: [] };
    cp.set.call(target, "/qapps/System/Foo/");
    assert.deepEqual(target.currentPathList, ["System", "Foo"]);
    cp.set.call(target, "/apps/Bar");
    assert.deepEqual(target.currentPathList, ["Bar"]);
    // Use the real root setters and menu watcher, with deferred responses instead of timing-sensitive HTTP delays.
    const vm = options.data(), pending = [], completions = [], reloads = [], errors = [];
    Object.keys(options.methods).forEach((name) => { vm[name] = options.methods[name].bind(vm); });
    Object.keys(options.computed).forEach((name) => {
        const computed = options.computed[name];
        Object.defineProperty(vm, name, { configurable: true,
            get: () => (typeof computed === "function" ? computed : computed.get).call(vm),
            set: typeof computed.set === "function" ? (value) => computed.set.call(vm, value) : undefined });
    });
    vm.reloadSubscreens = () => reloads.push(vm.currentPath);
    let menu = vm.navMenuList;
    Object.defineProperty(vm, "navMenuList", { get: () => menu, set(value) {
        menu = value;
        options.watch.navMenuList.call(vm, value);
    } });
    const originalRequest = moqui.request, originalError = moqui.handleAjaxError, originalTitle = document.title;
    const originalScroll = [document.documentElement.scrollTop, document.body.scrollTop];
    moqui.request = (url) => new Promise((resolve, reject) => pending.push({ url, resolve, reject }));
    moqui.handleAjaxError = (err) => errors.push(err);
    const result = (path, title) => ({ json: [{ path, pathWithParams: path + "?jobName=Demo", title }] });
    const go = (path, label) => vm.setUrl("/qapps/system/" + path + "?jobName=Demo", null,
        (route) => completions.push({ label, path: route.path }), false);
    try {
        go("JobList", "find");
        go("JobDetail", "detail");
        assert.deepEqual(pending.map((request) => request.url), [
            "/menuData/apps/system/JobList?jobName=Demo", "/menuData/apps/system/JobDetail?jobName=Demo"
        ]);
        pending[1].resolve(result("/apps/system/JobDetail", "Job Detail"));
        await Promise.resolve();
        assert.equal(vm.currentPath, "/apps/system/JobDetail");
        pending[0].resolve(result("/apps/system/JobList", "Job List"));
        await Promise.resolve();
        assert.equal(vm.currentPath, "/apps/system/JobDetail", "an older Find response cannot replace the newer detail route");
        assert.equal(vm.currentLinkUrl, "/qapps/system/JobDetail?jobName=Demo");
        assert.equal(document.title, "Job Detail (Demo)");
        assert.deepEqual(reloads, ["/apps/system/JobDetail"]);
        assert.deepEqual(vm.navHistoryList.map((entry) => entry.pathWithParams), ["/apps/system/JobDetail?jobName=Demo"]);
        assert.deepEqual(completions, [{ label: "detail", path: "/apps/system/JobDetail" }]);

        go("JobList", "older-error");
        go("JobRuns", "runs");
        pending[3].resolve(result("/apps/system/JobRuns", "Job Runs"));
        await Promise.resolve();
        pending[2].reject({ status: 503, text: "Old request unavailable" });
        await Promise.resolve();
        assert.deepEqual(errors, [], "an obsolete request must not report an error on the new page");
        assert.equal(vm.currentPath, "/apps/system/JobRuns");

        go("JobDetail", "pending-detail");
        // The same-URL branch reloads components without another menu request. Its pending menu is still useful.
        go("JobDetail", "reload-detail");
        assert.equal(pending.length, 5);
        pending[4].resolve(result("/apps/system/JobDetail", "Job Detail"));
        await Promise.resolve();
        assert.equal(vm.navMenuList[0].path, "/apps/system/JobDetail");
        assert.equal(document.title, "Job Detail (Demo)");

        go("JobList", "current-error");
        const currentError = { status: 503, text: "Current request unavailable" };
        pending[5].reject(currentError);
        await Promise.resolve();
        assert.deepEqual(errors, [currentError], "the current request retains ordinary failure feedback");

        // a path the menu data says answers no screen (a download, a record link's resolver from a toast) is the browser's request
        // under /apps, with its parameters; the shell keeps what it shows: route, title, containers and address
        const replaced = [], shownHref = location.href, container = {}, menus = reloads.length;
        vm.replacePage = (url) => replaced.push(url);
        go("JobDetail", "shown");
        pending[6].resolve(result("/apps/system/JobDetail", "Job Detail"));
        await Promise.resolve();
        vm.addContainer("Part", container);
        vm.setUrl("/apps/Commons/openRecord?id=C%201&recordEntityName=Claim", null, (route) => completions.push({ label: "record", path: route.path }));
        assert.equal(pending[7].url, "/menuData/apps/Commons/openRecord?id=C%201&recordEntityName=Claim");
        pending[7].resolve({ json: [{ path: "/apps/Commons" }, { path: "/apps/Commons/openRecord", pathWithParams: "/apps/Commons/openRecord", leavesScreen: true }] });
        await Promise.resolve();
        assert.deepEqual(replaced, ["/apps/Commons/openRecord?id=C%201&recordEntityName=Claim"]);
        assert.equal(vm.currentLinkUrl, "/qapps/system/JobDetail?jobName=Demo");
        assert.equal(vm.activeContainers.Part, container);
        assert.equal(vm.navMenuList[0].path, "/apps/system/JobDetail");
        assert.equal(location.href, shownHref);
        assert.equal(reloads.length, menus + 1, "what is shown is not loaded again");
        assert.deepEqual(completions[completions.length - 1], { label: "record", path: "/apps/system/JobDetail" });
        go("JobList", "back-to-list");
        pending[8].resolve(result("/apps/system/JobList", "Job List"));
        await Promise.resolve();

        // a form's submit the server answered with its screen again (screenAgain, url=".") at other parameters than the address's
        // is that screen again: the submitted form takes the cursor, no other; the next navigation is another screen
        const pack = { $el: { id: "PackItem" } }, other = { $el: { id: "AddLine" } };
        moqui.formFocus.submit(pack, true);
        vm.setUrl("/qapps/system/JobList?jobName=Demo&productId=P1", null, null, false);
        assert.equal(moqui.formFocus.drawn(other), false, "another form does not take the cursor on the same screen");
        assert.equal(moqui.formFocus.drawn(pack), true, "the submitted form does");
        moqui.formFocus.submit(pack, true);
        vm.setUrl("/qapps/system/JobList?jobName=Demo&productId=P2", null, null, false);
        vm.setUrl("/qapps/system/JobList?jobName=Other", null, null, false);
        assert.equal(moqui.formFocus.drawn(other), true, "a later navigation (a record walk) is another screen");
        // an answer that is not the screen again (a copy landing on its new record at the same path) is another screen
        moqui.formFocus.submit(pack, false);
        vm.setUrl("/qapps/system/JobList?jobName=B", null, null, false);
        assert.equal(moqui.formFocus.drawn(other), true, "a same-path answer to another record lets every form focus");
        assert.equal(moqui.formFocus.again(pack), false);

        // A wizard ancestor stays mounted when browser Back supersedes its successful POST's step navigation.
        const wizard = qvt.components["m-subscreens-wizard"];
        const wizardVm = Object.assign(wizard.data(), wizard.methods, { $root: vm, activeIndex: 0,
            steps: [{name:"Options",pathWithParams:"/qapps/system/W/Options"}, {name:"Finish",pathWithParams:"/qapps/system/W/Finish"}] });
        let generation = vm.menuLoadGeneration;
        Object.defineProperty(vm, "menuLoadGeneration", { get: () => generation, set(value) {
            generation = value;
            // Like Vue's watcher, observe after setUrl returns and the wizard records its own request's generation.
            Promise.resolve().then(() => wizard.watch["$root.menuLoadGeneration"].call(wizardVm, generation));
        } });
        const navigate = vm.setUrl, callbacks = [];
        vm.setUrl = (url, body, done) => { if (done) callbacks.push(done); navigate(url, body, done, false); };
        vm.currentPath="/apps/system/W/Options";vm.currentSearch="";
        wizardVm.stepSubmitting();wizardVm.stepAnswered(null, {});
        const forward=pending[pending.length-1];
        await Promise.resolve();
        assert.equal(wizardVm.submitting,true,"the wizard waits for its own step navigation");
        vm.setUrl("/qapps/system/W/Options");
        const back=pending[pending.length-1];
        await Promise.resolve();
        assert.equal(wizardVm.submitting,false,"superseding navigation releases the still-mounted wizard");
        back.resolve(result("/apps/system/W/Options","Options"));await Promise.resolve();
        wizardVm.stepSubmitting();
        forward.resolve(result("/apps/system/W/Finish","Finish"));await Promise.resolve();
        assert.equal(vm.currentPath,"/apps/system/W/Options","the obsolete response cannot restore the discarded step");
        callbacks[0]();
        assert.equal(wizardVm.submitting,true,"an obsolete completion cannot release a newer submission");
        wizard.beforeUnmount.call(wizardVm);callbacks[0]();
        assert.equal(wizardVm.submitting,false,"teardown invalidates its outstanding navigation cleanup");
    } finally {
        moqui.request = originalRequest;
        moqui.handleAjaxError = originalError;
        document.title = originalTitle;
        document.documentElement.scrollTop = originalScroll[0];
        document.body.scrollTop = originalScroll[1];
    }

});

test("the version link follows Logout in the account menu and takes no page space", () => {
    const shell = qvt.components["m-qapps-root"].template;
    assert.match(shell, /shell\.logoutUrl[\s\S]*?<q-separator><\/q-separator>\s*<a [^>]*id="m-built-on"[^>]*>{{shell\.builtOn}}<\/a>\s*<\/q-list><\/q-menu>/);
    assert.equal(shell.includes("<q-footer"), false);
});

test("the router stand-in resolves what Quasar asks and pushes through setUrl", async () => {
    const router = qvt.makeRouter();
    moqui.webrootVue = { getLinkPath: (p) => p.replace("/apps", "/qapps"), setUrl: (location) => { moqui.pushed = location; } };
    const resolved = router.resolve("/apps/System/Foo?x=1");
    assert.equal(resolved.href, "/qapps/System/Foo?x=1");
    assert.equal(resolved.matched.length, 1);
    await router.push("/apps/Other");
    assert.equal(moqui.pushed, "/apps/Other");
    delete moqui.webrootVue;
});

test("a merged fragment is the template in a div, with script and link made into components", () => {
    const comp = moqui.mergedFragmentComponent('<p>x</p><script>a()</script><link href="a.css">', "Dyn");
    assert.equal(comp.template, '<div id="Dyn"><p>x</p><m-script>a()</m-script><m-stylesheet href="a.css"></m-stylesheet></div>');
    assert.equal(moqui.mergedFragmentComponent("<b/>", "").template, "<div><b/></div>");
    const errors = [];
    compiler.compile(comp.template, { onError: (err) => errors.push(err.message) });
    assert.deepEqual(errors, []);
});

const answer = (text, headers) => Promise.resolve({ ok: true, status: 200, text, json: undefined, headers: new Map(Object.entries(headers || {})) });

test("loadComponent picks the handler from X-Moqui-Qvt and caches by Cache-Control", async () => {
    const requests = [];
    const original = moqui.request;
    moqui.request = (url) => {
        requests.push(url);
        if (url.indexOf(".qvt") > 0) return answer("<p>merged</p>", { "X-Moqui-Qvt": "merged-fragment", "Cache-Control": "private, no-store" });
        if (url.indexOf(".qjs") > 0) return answer("{ data: function () { return { n: 1 }; }, template: '<i/>' }", { "Cache-Control": "public, max-age=60" });
        return answer("<template><b>{{n}}</b></template><script>module.exports = { data() { return { n: 2 }; } }</script>");
    };
    const load = (info) => new Promise((resolve) => moqui.loadComponent(info, resolve, "id1"));
    const merged = await load({ path: "/apps/A" });
    assert.equal(merged.template, '<div id="id1"><p>merged</p></div>');
    assert.deepEqual(requests, ["/apps/A.qvt"]);
    const js = await load({ path: "/apps/B", renderModes: ["qjs"], search: "a=1" });
    assert.equal(js.data().n, 1);
    assert.equal(requests[1], "/apps/B.qjs?a=1");
    // max-age puts the component in the cache by path
    const again = await load({ path: "/apps/B", renderModes: ["qjs"] });
    assert.equal(again, js);
    assert.equal(requests.length, 2);
    const sfc = await load({ path: "/apps/C", renderModes: ["qvue"] });
    assert.equal(sfc.template, "<b>{{n}}</b>");
    assert.equal(sfc.data().n, 2);
    assert.equal(requests[2], "/apps/C.qvue");
    // a no-store .qvue is asked for again; one the server says is server-static (X-Moqui-Server-Static) is kept in the page
    await load({ path: "/apps/C", renderModes: ["qvue"] });
    assert.equal(requests.length, 4);
    const sfcText = "<template><b/></template><script>module.exports = { mqFollowsParameters: true }</script>";
    moqui.request = (url) => { requests.push(url); return answer(sfcText, { "Cache-Control": "private, no-store", "X-Moqui-Server-Static": "true" }); };
    const kept = await load({ path: "/apps/D", renderModes: ["qvue"], search: "thread=1" });
    assert.equal(kept.mqFollowsParameters, true);
    assert.equal(await load({ path: "/apps/D", renderModes: ["qvue"], search: "thread=2" }), kept);
    assert.equal(requests.length, 5);
    // the handler of a server-static template is installed (qvt.static tests run it), and a handler can be replaced
    assert.equal(typeof moqui.qvtHandlers["static-template"], "function");
    moqui.qvtHandlers["static-template"] = (text) => ({ template: "static:" + text });
    moqui.request = () => answer("<p/>", { "X-Moqui-Qvt": "static-template" });
    const stat = await load({ path: "/apps/E" });
    assert.equal(stat.template, "static:<p/>");
    moqui.request = original;
});

// v5.0.0-4.2.5
test("loadComponent sends a query longer than the server takes in an address as the body", async () => {
    const original = moqui.request, asked = [];
    moqui.request = (url, options) => { asked.push([url, options.method, options.params]); return answer("<p/>", { "X-Moqui-Qvt": "merged-fragment", "Cache-Control": "no-store" }); };
    const load = (info) => new Promise((resolve) => moqui.loadComponent(info, resolve, "id1"));
    const long = "ids=" + "1".repeat(moqui.maxUriLength());
    try {
        await load({ path: "/apps/Long", search: "a=1" });
        await load({ path: "/apps/Long", search: long });
        await load({ path: "/apps/Long", search: long, bodyParameters: { b: "2 3" } });
    } finally { moqui.request = original; }
    assert.deepEqual(asked[0], ["/apps/Long.qvt?a=1", undefined, undefined]);
    assert.deepEqual(asked[1], ["/apps/Long.qvt", "POST", long]);
    assert.deepEqual(asked[2], ["/apps/Long.qvt", "POST", long + "&b=2%203"]);
});

test("a qvt answer that begins with define( is a template, never a script; only a qjs answer is run", async () => {
    const original = moqui.request;
    const ran = [];
    window.mqDefineRan = (where) => ran.push(where);
    const text = (where) => "define((window.mqDefineRan('" + where + "'), { template: '<i/>' }))";
    moqui.request = (url) => {
        if (url.indexOf("/apps/Merged.qvt") === 0) return answer(text("merged"), { "X-Moqui-Qvt": "merged-fragment" });
        // a merged render sent as it was written (over the stream threshold) has no X-Moqui-Qvt of its own
        if (url.indexOf("/apps/Streamed.qvt") === 0) return answer(text("streamed"), {});
        if (url.indexOf("/apps/Answered.qvt") === 0) return answer(text("answered"), { "X-Moqui-Qvt": "qjs" });
        if (url.indexOf("/apps/Negotiated.qvt") === 0) return answer(text("negotiated"), {});
        return answer(text("qjs"));
    };
    const load = (info) => new Promise((resolve) => moqui.loadComponent(info, resolve, "id3"));
    try {
        const merged = await load({ path: "/apps/Merged" });
        assert.equal(merged.template, '<div id="id3">' + text("merged") + "</div>");
        const streamed = await load("/apps/Streamed.qvt");
        assert.equal(streamed.template, '<div id="id3">' + text("streamed") + "</div>");
        assert.deepEqual(ran, []);
        // a real JS module still runs: asked for as .qjs, or a .qvt the server answered as qjs
        assert.equal((await load({ path: "/apps/Module", renderModes: ["qjs"] })).template, "<i/>");
        assert.equal((await load("/apps/Answered")).template, "<i/>");
        assert.deepEqual(ran, ["qjs", "answered"]);
        // a container's load (negotiated) the server answered with no X-Moqui-Qvt: a template too
        const negotiated = await load("/apps/Negotiated");
        assert.equal(negotiated.template, '<div id="id3">' + text("negotiated") + "</div>");
        assert.deepEqual(ran, ["qjs", "answered"]);
    } finally {
        moqui.request = original;
        delete window.mqDefineRan;
    }
});

test("a qvt answer goes where its JSON says only when it is application/json, and a redirect only to a followable link", async () => {
    const original = moqui.request;
    const originalRoot = moqui.webrootVue;
    const urls = [];
    moqui.webrootVue = { setUrl: (url) => urls.push(url) };
    // moqui.request reads any text that looks like JSON as JSON, whatever its type; a redirect to a fragment moves no page
    const json = (body, headers) => Promise.resolve({ ok: true, status: 200, text: JSON.stringify(body), json: body, headers: new Map(Object.entries(headers)) });
    moqui.request = (url) => {
        if (url.indexOf("/apps/Merged.qvt") === 0) return json({ redirectUrl: "#mq-merged" }, { "X-Moqui-Qvt": "merged-fragment", "Content-Type": "text/html;charset=UTF-8" });
        if (url.indexOf("/apps/Bare.qvt") === 0) return json({ screenUrl: "/apps/Elsewhere" }, {});
        if (url.indexOf("/apps/Script.qvt") === 0) return json({ redirectUrl: "javascript:window.mqRedirected=1" }, { "Content-Type": "application/json" });
        if (url.indexOf("/apps/Screen.qvt") === 0) return json({ screenUrl: "/apps/There" }, { "Content-Type": "application/json;charset=UTF-8" });
        return json({ redirectUrl: "#mq-real" }, { "Content-Type": "application/json" });
    };
    // a load that goes elsewhere gives no component
    const load = (info) => Promise.race([new Promise((resolve) => moqui.loadComponent(info, resolve, "id4")),
        new Promise((resolve) => setTimeout(() => resolve("no component"), 1000))]);
    const hash = location.hash;
    try {
        const merged = await load({ path: "/apps/Merged" });
        assert.equal(merged.template, '<div id="id4">{"redirectUrl":"#mq-merged"}</div>');
        const bare = await load("/apps/Bare.qvt");
        assert.equal(bare.template, '<div id="id4">{"screenUrl":"/apps/Elsewhere"}</div>');
        assert.equal(location.hash, hash);
        assert.deepEqual(urls, []);
        // a JSON answer of the server's: its screen, its redirect when it is a followable link, else not found
        moqui.loadComponent({ path: "/apps/Screen" }, () => {}, "id4");
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.deepEqual(urls, ["/apps/There"]);
        assert.equal(await load({ path: "/apps/Script" }), moqui.NotFound);
        // a javascript: URL a location took would run in a later task
        await new Promise((resolve) => setTimeout(resolve, 100));
        assert.equal(window.mqRedirected, undefined);
        moqui.loadComponent({ path: "/apps/Real" }, () => {}, "id4");
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.equal(location.hash, "#mq-real");
    } finally {
        history.replaceState(null, "", location.pathname + location.search + hash);
        moqui.request = original;
        moqui.webrootVue = originalRoot;
    }
});

test("a screen the server refuses says why in its place, in words without the code, and any other failure stays a notice", async () => {
    const original = moqui.request;
    const originalError = moqui.handleAjaxError;
    const failures = [];
    moqui.handleAjaxError = (err) => failures.push(err.status);
    const answers = {
        "/apps/Closed.qvt": { status: 403, text: '<div class="alert m-screen-errors" role="alert"><div>Error: ORGANIZATION_DENIED: Not this &lt;b&gt;organization&lt;/b&gt;</div><div>Note: ask for it</div></div>' },
        "/apps/Hidden.qvt": { status: 403, text: "", json: { errors: 'View not permitted for path ["apps", "Hidden"]' } },
        "/apps/Gone.qvt": { status: 404, text: "" }, "/apps/Broken.qvt": { status: 500, text: "" } };
    moqui.request = (url) => Promise.reject(answers[url]);
    const shown = async (path) => {
        const comp = await new Promise((resolve) => moqui.loadComponent({ path }, resolve));
        const drawn = comp.render();
        assert.equal(drawn.props.role, "alert");
        return drawn.children.map((line) => line.children);
    };
    // the page has no Vue: a render function asks it only for h
    const originalVue = window.Vue;
    window.Vue = { h: (tag, props, children) => Array.isArray(props) || typeof props === "string" ? { tag, props: {}, children: props } : { tag, props, children } };
    try {
        assert.deepEqual(await shown("/apps/Closed"), ["Not this <b>organization</b>", "Note: ask for it"]);
        assert.deepEqual(await shown("/apps/Hidden"), ["You may not open this page"]);
        assert.deepEqual(await shown("/apps/Gone"), ["There is no page at this address"]);
        assert.deepEqual(failures, []);
        moqui.loadComponent({ path: "/apps/Broken" }, () => assert.fail("a server error gives no component"));
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.deepEqual(failures, [500]);
    } finally {
        moqui.request = original;
        moqui.handleAjaxError = originalError;
        if (originalVue === undefined) delete window.Vue;
        else window.Vue = originalVue;
    }
});

test("an m-form sends the values of its number inputs as the server reads them in the user's locale", async () => {
    const formOptions = qvt.components["m-form"];
    const originalFetch = globalThis.fetch;
    const el = document.createElement("form");
    el.innerHTML = '<input type="number" step="any" name="weight"><input type="number" step="any" name="amount"><input name="total">';
    const form = Object.assign(formOptions.data.call({ fieldsInitial: { weight: "1.234", amount: "65000.5", total: "1.234" } }), formOptions.methods, {
        method: "POST", action: "/save", $refs: { qForm: { $el: el } }, $emit() {},
        $root: { loading: 0, appRootPath: "", moquiSessionToken: "t", getCsrfToken() {} }
    });
    let sent;
    try {
        moqui.setNumberSeparators("de-DE");
        await new Promise((resolve) => {
            globalThis.fetch = (url, init) => { sent = init.body; return Promise.resolve(new Response("{}", { headers: { "Content-Type": "application/json" } })); };
            form.handleResponse = resolve;
            form.submitGo();
        });
    } finally {
        moqui.setNumberSeparators("en-US");
        globalThis.fetch = originalFetch;
    }
    assert.deepEqual(["weight", "amount", "total"].map((name) => sent.get(name)), ["1.2340", "65000.5", "1.234"]);
    // what the form shows stays as it was typed
    assert.equal(form.fields.weight, "1.234");
});

test("an m-form answer is read as JSON only when it is application/json, and its redirect followed only when it is a followable link", async () => {
    const formOptions = qvt.components["m-form"];
    const originalFetch = globalThis.fetch;
    const got = [];
    let reply;
    const submit = (body, type) => new Promise((resolve) => {
        reply = new Response(body, { status: 200, headers: { "Content-Type": type } });
        const form = Object.assign(formOptions.data.call({ fieldsInitial: {} }), formOptions.methods, {
            method: "POST", action: "/save", $refs: { qForm: { $el: document.createElement("form") } }, $emit() {},
            $root: { loading: 0, appRootPath: "", moquiSessionToken: "t", getCsrfToken() {} }
        });
        form.handleResponse = (answer) => { got.push(answer); resolve(); };
        form.submitGo();
    });
    try {
        globalThis.fetch = () => Promise.resolve(reply);
        await submit('{"redirectUrl":"#mq-form"}', "text/html;charset=UTF-8");
        assert.equal(got[0], '{"redirectUrl":"#mq-form"}');
        await submit('{"messageInfos":[]}', "application/json");
        assert.deepEqual(got[1], { messageInfos: [] });
    } finally {
        globalThis.fetch = originalFetch;
    }
    const hash = location.hash;
    const form = Object.assign(formOptions.data.call({ fieldsInitial: {} }), formOptions.methods, {
        $refs: { qForm: { $el: document.createElement("form") } }, $emit() {}, $root: { hideContainer() {} }
    });
    form.handleResponse({ redirectUrl: "javascript:window.mqFormRedirected=1" });
    await new Promise((resolve) => setTimeout(resolve, 100));
    assert.equal(window.mqFormRedirected, undefined);
    assert.equal(location.hash, hash);
    assert.deepEqual(moqui.wizardAfterAnswer({ redirectUrl: "javascript:alert(1)" }, ["W", "One"], 2, 0), { kind: "stay" });
});

test("a message list notifies once for each item and says whether it did", () => {
    const seen = [];
    moqui.webrootVue = { $q: { notify: (options) => seen.push(options) }, addNotify() {} };
    assert.equal(moqui.notifyMessages(null, null, null), false);
    assert.equal(moqui.notifyMessages(["one", { message: "two", type: "success" }], "bad"), true);
    assert.deepEqual(seen.map((o) => [o.message, o.type]), [["one", "info"], ["two", "positive"], ["bad", "negative"]]);
    delete moqui.webrootVue;
});

test("a message info with a link notifies with a button that follows it: an app link in the shell, an external one in a window", async () => {
    const seen = [];
    const history = [];
    const went = [];
    const opened = [];
    const savedOpen = globalThis.open;
    // location cannot be replaced, and the library closed over this page. The origin here is https://moqui.test,
    // so a URL of this origin is what the Node stand-in used https://erp.example.com for.
    globalThis.open = (url, target, features) => opened.push([url, target, features]);
    moqui.webrootVue = { $q: { notify: (options) => seen.push(options) }, addNotify: (...args) => history.push(args), setUrl: (url) => went.push(url) };
    try {
        assert.equal(moqui.notifyMessages([{ message: "Task created", type: "success", link: "/qapps/Hub/Task/T1", linkText: "Open task" },
            { message: "Mail sent", link: "https://mail.example.org/m/1" }, "plain", { message: "no link", type: "info" }]), true);
        assert.deepEqual(seen.map((o) => [o.message, o.type, o.actions ? o.actions[0].label : null]),
            [["Task created", "positive", "Open task"], ["Mail sent", "info", "Open"], ["plain", "info", null], ["no link", "info", null]]);
        // the button has the notification's own text color, dark on a light one
        assert.equal(seen[0].actions[0].color, undefined);
        seen[0].actions[0].handler();
        seen[1].actions[0].handler();
        assert.deepEqual(went, ["/qapps/Hub/Task/T1"]);
        assert.deepEqual(opened, [["https://mail.example.org/m/1", "_blank", "noopener"]]);
        assert.deepEqual(history[0].slice(0, 3), ["Task created", "positive", "/qapps/Hub/Task/T1"]);
        // a URL of this origin and a relative link stay in the shell; another scheme or a protocol-relative URL leaves it
        moqui.openLink("https://moqui.test/qapps/Orders/Order?orderId=1");
        moqui.openLink("Detail?x=1");
        assert.deepEqual(went.slice(1), ["/qapps/Orders/Order?orderId=1", "Detail?x=1"]);
        assert.ok(moqui.isExternalLink("mailto:a@b.c") && moqui.isExternalLink("//cdn.example.org/x") && !moqui.isExternalLink("/apps/x"));
        // SEC-CLU-06: a link that runs script or carries a document is not followed, however it is written
        for (const link of ["javascript:alert(1)", " JavaScript:alert(1)", "java\tscript:alert(1)", "java\nscript:alert(1)",
            "data:text/html,<b>x</b>", "vbscript:x"]) moqui.openLink(link);
        assert.deepEqual(opened.length, 1, JSON.stringify(opened));
        assert.deepEqual(went.length, 3, JSON.stringify(went));
        assert.equal(moqui.followableLink("tel:+15551234"), "tel:+15551234");
        // an app around the page opens an external link; one it does not open is said, as the person may not see why
        globalThis.moquiDesktop = { openExternal: (url) => (url === "tel:+15551234" ? Promise.reject(new Error("no")) : Promise.resolve()) };
        seen.length = 0;
        moqui.openLink("https://example.com/a");
        moqui.openLink("tel:+15551234");
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.deepEqual(seen.map((o) => o.message), ["The link was not opened."]);
        for (const link of ["java\nscript:alert(1)", "/apps\t/x", "/apps/x\n", "https://example.com/\u0085"]) assert.equal(moqui.followableLink(link), null);
    } finally {
        delete globalThis.moquiDesktop;
        delete moqui.webrootVue;
        globalThis.open = savedOpen;
    }
});

test("an m-form keeps its own field errors and leaves the rest to notify", () => {
    const options = qvt.components["m-form"];
    const form = options.data.call({ fieldsInitial: { moquiFormName: "EditThing", title: "x", note: "" } });
    form.setFieldErrors = options.methods.setFieldErrors.bind(form);
    const resp = {
        errors: "Title needs a letter\nOther failure",
        validationErrors: [
            { form: "EditThing", field: "title", message: "Title needs a letter", fieldPretty: "Title" },
            { form: "OtherForm", field: "title", message: "Other form" },
            { field: "missing", message: "No such field" }
        ]
    };
    const rest = moqui.placeFieldErrors(form, resp);
    assert.deepEqual(form.fieldErrors, { title: "Title needs a letter" });
    assert.equal(form.fieldErrorValues.title, "x");
    assert.equal(rest.errors, "Other failure");
    assert.deepEqual(rest.validationErrors.map((ve) => ve.message), ["Other form", "No such field"]);
    assert.equal(resp.validationErrors.length, 3, "the response itself is not changed");
    // a changed value drops its error
    form.fields.title = "xy";
    options.watch.fields.handler.call(form);
    assert.deepEqual(form.fieldErrors, {});
    // nothing placed is the same response
    assert.equal(moqui.placeFieldErrors(form, { errors: "e" }).errors, "e");
    // the server writes a validation error's line as Java's toStringPretty; a placed one's line goes too
    const pretty = { field: "title", message: "Field cannot be empty", fieldPretty: "Title", serviceName: "save#Thing", serviceNamePretty: "Save#Thing" };
    assert.equal(moqui.validationErrorText(pretty), "Field cannot be empty(for field Title of service Save#Thing");
    const placedPretty = moqui.placeFieldErrors(form, { errors: "Field cannot be empty(for field Title of service Save#Thing\nOther", validationErrors: [pretty] });
    assert.equal(placedPretty.errors, "Other");
});

test("a tree node draws the children it loads, is a leaf on false, and keeps the ones that came inline", async () => {
    const options = qvt.components["m-tree-item"];
    assert.match(options.template, /v-for="child in children"/, "the list drawn is the children computed, not model.children (the server's boolean)");
    const node = (model, loadedChildren, top) => {
        const self = { ...options.methods, model, loadedChildren: loadedChildren === undefined ? null : loadedChildren, top: top || { items: "/apps/Gallery/Widgets/actions/EnumTree", currentPath: null, parameters: {} } };
        Object.keys(options.computed).forEach((name) => Object.defineProperty(self, name, { get: () => options.computed[name].call(self) }));
        return self;
    };
    // children: true is a folder with nothing to draw yet; false is a leaf; a list came inline (open-path)
    const lazy = node({ id: "A", text: "A", li_attr: { treeNodeName: "TypeNode" }, children: true });
    assert.equal(lazy.isFolder, true);
    assert.equal(lazy.hasChildren, false);
    const leaf = node({ id: "L", text: "L", children: false });
    assert.equal(leaf.isFolder, false);
    assert.equal(leaf.hasChildren, false);
    const inline = node({ id: "I", text: "I", state: { opened: true }, children: [{ id: "I/1", text: "one", children: false }] });
    assert.equal(inline.hasChildren, true);
    assert.equal(inline.children[0].id, "I/1");
    // opening a lazy node fetches <tree url> with the node's id and name, and the list answered is what it draws
    const original = moqui.request;
    const requests = [];
    moqui.request = (url, opts) => { requests.push([url, opts.params]); return Promise.resolve({ json: [{ id: "A/1", text: "a one", children: false }] }); };
    options.watch.open.call(lazy, true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.deepEqual(requests, [["/apps/Gallery/Widgets/actions/EnumTree", { treeNodeId: "A", treeNodeName: "TypeNode", treeOpenPath: null }]]);
    assert.equal(lazy.hasChildren, true);
    assert.deepEqual(lazy.children.map((child) => child.id), ["A/1"]);
    // an inline node does not fetch, and an answer that is not a list leaves a lazy node to fetch again
    options.watch.open.call(inline, true);
    moqui.request = () => Promise.resolve({ json: { errors: "no" } });
    const other = node({ id: "B", text: "B", children: true });
    options.watch.open.call(other, true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(requests.length, 1);
    assert.equal(other.loadedChildren, null);
    assert.equal(other.isFolder, true);
    moqui.request = original;
});

test("a field widget puts its form's error on the Quasar field", () => {
    const mixinOwner = qvt.components["m-text-line"];
    const errorAttrs = mixinOwner.mixins.map((m) => m.computed && m.computed.errorAttrs).find((f) => f);
    assert.deepEqual(errorAttrs.call({ name: "title", mForm: { fieldErrors: { title: "Bad" } } }), { error: true, errorMessage: "Bad" });
    assert.deepEqual(errorAttrs.call({ name: "note", mForm: { fieldErrors: { title: "Bad" } } }), {});
    assert.deepEqual(errorAttrs.call({ name: "note", mForm: null }), {});
});

test("a menu image of type icon is a Quasar icon name for q-icon, or CSS classes for an i element", () => {
    ["fa fa-home", "fa-home", "glyphicon glyphicon-cog"].forEach((image) => assert.equal(moqui.isIconClass(image), true, image));
    ["sym_o_hub", "home", "o_home", "mdi-home", "", null, undefined].forEach((image) => assert.equal(moqui.isIconClass(image), false, String(image)));
    const icon = qvt.components["m-menu-icon"];
    assert.equal(icon.computed.isClass.call({ name: "sym_o_receipt_long" }), false);
    assert.equal(icon.computed.isClass.call({ name: "fa fa-cog" }), true);
    // the drawer, the breadcrumbs' subscreen menus and the palette (its Recent group is the screen history) all
    // draw a menu icon through it
    assert.match(qvt.components["m-menu-drawer"].template, /<m-menu-icon v-else-if="row.image && row.imageType === 'icon'" :name="row.image"/);
    const shell = qvt.components["m-qapps-root"].template;
    assert.match(shell, /<m-menu-icon v-if="subscreen.image && subscreen.imageType === 'icon'" :name="subscreen.image"/);
    assert.match(qvt.components["m-shell-palette"].template, /<m-menu-icon v-if="row.icon \|\| \(row.image && row.imageType === 'icon'\)" :name="row.icon \|\| row.image"/);
    assert.doesNotMatch(shell, /:class="(subscreen|histItem)\.image"/);
    // the screen history menu is gone from the header
    assert.doesNotMatch(shell, /navHistoryList|screenHistory/);
});

test("an m-screen-context registers with the root, follows its props and leaves on unmount; the latest one is the screen context, posted once as a recent record", async () => {
    const options = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" });
    const data = options.data();
    assert.deepEqual(data.screenContexts, []);
    assert.deepEqual(options.computed.assistReach.call(data), ["m-canvas"]);
    const root = Object.assign(data, { currentPath: "/apps/gallery/Detail", currentParameters: { enumId: "STT_INTERNAL" } });
    Object.keys(options.methods).forEach((name) => { root[name] = options.methods[name].bind(root); });
    Object.defineProperty(root, "screenRecord", { get: () => options.computed.screenRecord.call(root) });
    const screenContext = () => options.computed.screenContext.call(root);
    assert.deepEqual(screenContext(), { path: "/apps/gallery/Detail", parameters: { enumId: "STT_INTERNAL" }, record: null, selection: null, filters: null, forms: [] });

    // the component as Vue runs it: its data, its computed value, mounted, a prop change, unmounted
    const comp = qvt.components["m-screen-context"];
    const make = (props) => {
        const self = Object.assign({ $root: root }, props, comp.data());
        ["value", "stateOnly"].forEach((name) => Object.defineProperty(self, name, { get: () => comp.computed[name].call(self) }));
        return self;
    };
    const page = make({ recordEntity: "moqui.basic.Enumeration", recordId: "STT_INTERNAL", title: "Internal", selectionForm: undefined });
    comp.mounted.call(page);
    assert.deepEqual(screenContext().record, { entity: "moqui.basic.Enumeration", id: "STT_INTERNAL", title: "Internal" });
    assert.equal(screenContext().selection, null);
    // a dialog's screen over the page is the latest; when it goes the page's is back
    const dialog = make({ recordEntity: "moqui.basic.EnumerationType", recordId: 42, selectionForm: "EnumList" });
    comp.mounted.call(dialog);
    assert.deepEqual(screenContext().record, { entity: "moqui.basic.EnumerationType", id: "42", title: "" });
    // no list of that name is on the page, so nothing is selected
    assert.deepEqual(screenContext().selection, { form: "EnumList", ids: [] });
    // a prop change keeps the registration's place
    page.recordId = "STT_ERROR";
    comp.watch.value.call(page, page.value);
    assert.equal(screenContext().record.entity, "moqui.basic.EnumerationType");
    comp.unmounted.call(dialog);
    assert.deepEqual(screenContext().record, { entity: "moqui.basic.Enumeration", id: "STT_ERROR", title: "Internal" });
    // without an id (or with the text null an empty expression gives) there is no record
    page.recordId = "null";
    comp.watch.value.call(page, page.value);
    assert.equal(screenContext().record, null);
    // a component of the screen with only a state is listed for Assist while it is mounted, and takes the place of no context
    const board = make({ state: { selected: 3 } });
    comp.mounted.call(board);
    assert.equal(root.screenContexts.length, 1);
    assert.equal(moqui.screenStates[moqui.screenStates.length - 1], board);
    comp.unmounted.call(board);
    assert.equal(moqui.screenStates.indexOf(board), -1);
    comp.unmounted.call(page);
    assert.deepEqual(root.screenContexts, []);
    // the canvas the reach list names is in the shell
    assert.match(qvt.components["m-qapps-root"].template, /<q-page-container id="m-canvas">/);

    // Round 2 browser check (plans/archive/MR-Upgrade-Framework.md): the root's screenRecord watcher posts a record screen's record
    // once to /apps/recentRecord, its path under the apps root; the same record and screen again does not, another does
    const posted = [], original = moqui.request;
    moqui.request = (url, opts) => { posted.push({ url, params: opts.params }); return Promise.resolve({}); };
    try {
        Object.assign(root, { userId: "U1", linkBasePath: "/qapps", currentPathList: ["marble", "Task", "TaskSummary"], extraPathList: [],
            currentParameters: { workEffortId: "ACME-1" } });
        Object.defineProperty(root, "currentLinkPath", { configurable: true, get: () => options.computed.currentLinkPath.call(root) });
        const opened = (id) => { const task = make({ recordEntity: "mantle.work.effort.WorkEffort", recordId: id, title: id });
            comp.mounted.call(task); options.watch.screenRecord.call(root, root.screenRecord); return task; };
        comp.unmounted.call(opened("ACME-1"));
        opened("ACME-1");
        assert.equal(posted.length, 1);
        assert.equal(posted[0].url, "/apps/recentRecord");
        assert.deepEqual([posted[0].params.recordId, posted[0].params.screenPath, posted[0].params.screenParameters],
            ["ACME-1", "marble/Task/TaskSummary", '{"workEffortId":"ACME-1"}']);
        opened("ACME-2");
        assert.equal(posted.length, 2);
        // the palette's Recent (round 3): the server's list asked once a minute, its answer taken; a record the tab shows then
        // goes first at once
        moqui.request = (url) => { posted.push({ url }); return Promise.resolve({ json: { records: [{ app: "marble", recordEntity: "E",
            recordId: "9", title: "Nine", path: "Task", parameters: {} }] } }); };
        posted.length = 0;
        await root.loadRecentRecords();
        assert.equal(root.loadRecentRecords(), null);
        assert.deepEqual(root.recentRecords.map((one) => one.title), ["Nine"]);
        opened("ACME-3");
        assert.deepEqual(posted.map((one) => one.url), ["/apps/recentRecords", "/apps/recentRecord"]);
        assert.deepEqual(root.recentRecords.map((one) => [one.title, one.app, one.path]), [["ACME-3", "marble", "Task/TaskSummary"], ["Nine", "marble", "Task"]]);
        // an answer that comes while the palette is open waits for its next opening, which also marks the session's palette used
        const shown = root.recentRecords;
        Object.assign(root, { paletteOpen: true, recentRecordsAt: 0 });
        await root.loadRecentRecords();
        assert.equal(root.recentRecords, shown);
        assert.deepEqual(root.recentPending.map((one) => one.title), ["Nine"]);
        root.paletteOpen = false;
        options.watch.paletteOpen.call(root, true);
        assert.deepEqual([root.recentRecords.map((one) => one.title), root.recentPending], [["Nine"], null]);
        assert.equal(sessionStorage.getItem("moqui.palette.used"), "1");
        sessionStorage.removeItem("moqui.palette.used");
    } finally {
        moqui.request = original;
    }
});

test("a screen the client bundled is not fetched, and its style is added once", async () => {
    const original = moqui.request;
    const requests = [];
    moqui.request = (url) => { requests.push(url); return Promise.reject(new Error("not to be fetched")); };
    const render = () => null;
    let makes = 0;
    const entry = { make: () => { makes++; return { component: { name: "ChatPanel", render }, style: ".m-bundled-test { color: red; }", scoped: false }; } };
    const errors = [];
    const savedError = console.error;
    console.error = (...args) => errors.push(args.join(" "));
    // a shell names a bundled screen under the path its caller asks for
    moqui.qvtBundled = { "BasicComms/Panel/Chat": entry, "/apps/Comms/Panel/Chat": entry, Broken: { make: () => { throw new Error("no"); } } };
    try {
        const comp = await new Promise((resolve) => moqui.loadComponent("/apps/Comms/Panel/Chat", resolve));
        assert.equal(comp.name, "ChatPanel");
        assert.equal(comp.render, render);
        assert.equal(moqui.bundledComponent("BasicComms/Panel/Chat.qvue").name, "ChatPanel");
        assert.equal(makes, 1, "made once");
        assert.equal(moqui.bundledComponent("Other"), null);
        // one that does not make is none, logged once
        assert.equal(moqui.bundledComponent("Broken"), null);
        assert.equal(moqui.bundledComponent("Broken"), null);
        assert.equal(errors.length, 1);
        assert.deepEqual(requests, []);
        const styles = Array.from(document.head.querySelectorAll("style[data-mq-style]")).filter((el) => el.textContent.includes("m-bundled-test"));
        assert.equal(styles.length, 1);
        styles.forEach((el) => el.remove());
        // on the runtime build a .qvue that is not bundled is none, not fetched
        moqui.config = { qvt: { build: "runtime" } };
        const none = await new Promise((resolve) => moqui.loadComponent("/apps/Comms/Chat.qvue", resolve));
        assert.equal(none, null);
        assert.deepEqual(requests, []);
    } finally {
        moqui.request = original;
        console.error = savedError;
        delete moqui.qvtBundled;
        delete moqui.config;
    }
});

test("loadComponent asks for the best client mode of a screen whose render modes it does not know", async () => {
    const requests = [];
    const original = moqui.request;
    moqui.request = (url, options) => {
        requests.push({ url, modes: options && options.headers ? options.headers["X-Moqui-Client-Modes"] : undefined });
        if (url.indexOf("/apps/QvueOnly.qvt") === 0) {
            return answer("<template><i>{{n}}</i></template><script>module.exports = { data() { return { n: 3 }; } }</script>", { "X-Moqui-Qvt": "qvue" });
        }
        if (url.indexOf("/apps/JsOnly.qvt") === 0) return answer("{ data: function () { return { n: 4 }; }, template: '<u/>' }", { "X-Moqui-Qvt": "qjs" });
        if (url.indexOf("/apps/Js.qvt") === 0) return answer("<p>template of qjs</p>", { "X-Moqui-Qvt": "merged-fragment" });
        if (url.indexOf("/apps/Js.qjs") === 0) return answer("{ data: function () { return { n: 5 }; } }");
        return answer("<p>merged</p>", { "X-Moqui-Qvt": "merged-fragment" });
    };
    const load = (info) => new Promise((resolve) => moqui.loadComponent(info, resolve, "id2"));
    try {
        // a container's string URL: .qvt with the client modes, and the answer is the mode the server says
        const sfc = await load("/apps/QvueOnly?recordId=R1");
        assert.deepEqual(requests[0], { url: "/apps/QvueOnly.qvt?recordId=R1", modes: "qvue,qjs" });
        assert.equal(sfc.template, "<i>{{n}}</i>");
        assert.equal(sfc.data().n, 3);
        const js = await load("/apps/JsOnly");
        assert.equal(js.template, "<u/>");
        assert.equal(js.data().n, 4);
        // a screen that stays qvt
        const merged = await load("/apps/Plain");
        assert.equal(merged.template, '<div id="id2"><p>merged</p></div>');
        assert.equal(requests[2].modes, "qvue,qjs");
        // the router knows the modes: no header; an explicit extension is kept as it is
        await load({ path: "/apps/Known", renderModes: ["qvt", "html"] });
        assert.deepEqual(requests[3], { url: "/apps/Known.qvt", modes: undefined });
        await load("/apps/Explicit.qvt?x=1");
        assert.deepEqual(requests[4], { url: "/apps/Explicit.qvt?x=1", modes: undefined });
        // a qjs without a template takes the qvt of the same screen
        const companion = await load("/apps/Js.qjs");
        assert.equal(requests[6].url, "/apps/Js.qvt");
        assert.equal(companion.template, "<p>template of qjs</p>");
    } finally {
        moqui.request = original;
    }
});

test("a parent level names the page it is loaded for, and the page's own level does not", async () => {
    const requests = [];
    const original = moqui.request, originalCache = moqui.componentCache;
    moqui.request = (url, options) => { requests.push({ url: url.split("?")[0], page: options && options.headers ? options.headers["X-Moqui-Page-Path"] : undefined }); return answer("<p/>", { "X-Moqui-Qvt": "merged-fragment" }); };
    moqui.componentCache = { get: () => undefined, containsKey: () => false, put() {} };
    const subscreen = qvt.components["m-subscreens-active"];
    const options = qvt.rootOptions({ basePath: "/apps" });
    const root = Object.assign(options.data(), options.methods, { currentPathList: ["People", "Time", "Leave Requests"], currentSearch: "", basePathSize: 0, navMenuList: [] });
    const level = (index) => Object.assign(subscreen.data(), subscreen.methods, { $root: root, pathIndex: index });
    try {
        level(0).loadActive();
        level(2).loadActive();
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.deepEqual(requests[0], { url: "/apps/People.qvt", page: "/apps/People/Time/Leave%20Requests" });
        assert.deepEqual(requests[1], { url: "/apps/People/Time/Leave Requests.qvt", page: undefined });
    } finally { moqui.request = original; moqui.componentCache = originalCache; }
});

test("a container provides the screen it loaded as mScreen, and the root the page's", () => {
    const vm = { id: "Dyn1", curUrl: "/apps/gallery/QuickTask.qvue?recordEntity=moqui.basic.Enumeration&recordId=A%20B&tag=x&tag=y" };
    const screen = qvt.components["m-dynamic-container"].provide.call(vm).mScreen;
    assert.equal(screen.path, "/apps/gallery/QuickTask");
    assert.deepEqual(screen.parameters, { recordEntity: "moqui.basic.Enumeration", recordId: "A B", tag: ["x", "y"] });
    assert.equal(screen.url, vm.curUrl);
    assert.equal(screen.containerId, "Dyn1");
    // the members follow the next load
    vm.curUrl = "/apps/Other";
    assert.equal(screen.path, "/apps/Other");
    assert.deepEqual(screen.parameters, {});
    // a dialog gives the URL it loaded, with its dynamic parameters
    const dialog = { id: "Dlg", loadedUrl: "/apps/Edit?id=7" };
    const dialogScreen = qvt.components["m-dynamic-dialog"].provide.call(dialog).mScreen;
    assert.deepEqual([dialogScreen.path, dialogScreen.parameters.id], ["/apps/Edit", "7"]);
    // the root: the current path and parameters of the page
    const page = { currentPath: "/apps/gallery/Detail", currentSearch: "enumId=E1", currentParameters: { enumId: "E1" } };
    const pageScreen = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps" }).provide.call(page).mScreen;
    assert.deepEqual([pageScreen.url, pageScreen.path, pageScreen.parameters, pageScreen.containerId], ["/apps/gallery/Detail?enumId=E1", "/apps/gallery/Detail", { enumId: "E1" }, null]);
    page.currentParameters = { enumId: "E2" };
    assert.equal(pageScreen.parameters.enumId, "E2");
});

test("the tray refreshes a tab's screen in place when it has shellRefresh, and loads it again otherwise", () => {
    const container = qvt.components["m-dynamic-container"];
    assert.match(container.template, /<component :is="curComponent" ref="screen">/);
    const calls = [];
    const withHook = { id: "m-tray-chat", $refs: { screen: { shellRefresh: () => calls.push("in place") } }, reload: () => calls.push("reload") };
    container.methods.shellRefresh.call(withHook);
    container.methods.shellRefresh.call({ id: "m-tray-today", $refs: { screen: {} }, reload: () => calls.push("reload") });
    container.methods.shellRefresh.call({ id: "m-tray-empty", $refs: {}, reload: () => calls.push("reload") });
    assert.deepEqual(calls, ["in place", "reload", "reload"]);
    // a failing hook is logged, and the tab is left as it is
    const error = console.error;
    console.error = () => calls.push("logged");
    try { container.methods.shellRefresh.call({ id: "m-tray-bad", $refs: { screen: { shellRefresh() { throw new Error("no"); } } }, reload: () => calls.push("reload") }); }
    finally { console.error = error; }
    assert.deepEqual(calls.slice(3), ["logged"]);
    // the tray's reload of a tab goes through it
    const tray = qvt.components["m-shell-tray"].methods;
    tray.reload.call({ idOf: (key) => key + " 1", containers: { "chat 1": { shellRefresh: () => calls.push("tray"), reload: () => calls.push("tray reload") } } }, "chat");
    assert.equal(calls[4], "tray");
});

test("a number card's delta has the tone of its sign against delta-good, and the card is a link only with an href", () => {
    const tone = (delta, good) => { const info = moqui.numberCardDelta(delta, good); return info ? [info.sign, info.tone, info.icon] : null; };
    assert.deepEqual(tone("+3"), [1, "good", "sym_o_trending_up"]);
    assert.deepEqual(tone("-12%"), [-1, "bad", "sym_o_trending_down"]);
    assert.deepEqual(tone("−4"), [-1, "bad", "sym_o_trending_down"], "a minus sign");
    assert.deepEqual(tone("7", "up"), [1, "good", "sym_o_trending_up"], "a number's own sign");
    assert.deepEqual(tone("+3", "down"), [1, "bad", "sym_o_trending_up"], "more late shipments are bad");
    assert.deepEqual(tone("-2 days", "down"), [-1, "good", "sym_o_trending_down"]);
    assert.deepEqual(tone("0"), [0, "neutral", "sym_o_trending_flat"]);
    assert.deepEqual(tone("steady"), [0, "neutral", "sym_o_trending_flat"]);
    assert.equal(tone(""), null);
    assert.equal(tone(null), null);
    const card = qvt.components["m-number-card"];
    const computed = (props) => {
        const self = Object.assign({ deltaGood: "up", size: "md", external: false }, props);
        Object.keys(card.computed).forEach((name) => Object.defineProperty(self, name, { get: () => card.computed[name].call(self) }));
        return self;
    };
    assert.equal(computed({}).wrapper, "div");
    assert.equal(computed({ href: "/apps/gallery/List" }).wrapper, "m-link");
    assert.equal(computed({ href: "https://example.com", external: true }).wrapper, "a");
    assert.equal(computed({ value: "" }).shownValue, "–");
    assert.equal(computed({ value: 42 }).shownValue, "42");
    assert.equal(computed({ size: "lg" }).valueClass, "text-h4");
    assert.equal(computed({ delta: "+3", deltaGood: "down" }).deltaClass, "text-negative");
    assert.equal(computed({ delta: "+3" }).deltaClass, "text-positive");
    assert.equal(computed({ delta: "0" }).deltaClass, "m-muted");
    // the sparkline: numbers with commas or a list, a gap for an empty place, nothing for fewer than two numbers
    assert.equal(computed({}).sparkPath, "");
    assert.equal(computed({ sparkline: "5" }).sparkPath, "");
    assert.equal(computed({ sparkline: "0,10" }).sparkPath, "M0.00,22.00 L100.00,2.00");
    assert.equal(computed({ sparkline: [0, 10] }).sparkPath, "M0.00,22.00 L100.00,2.00");
    assert.equal(computed({ sparkline: "0,,10,10" }).sparkPath, "M0.00,22.00  M66.67,2.00 L100.00,2.00");
});

test("a page reads itself again only in view, with no dialog or menu open and no field in use", () => {
    const doc = (over) => Object.assign({ visibilityState: "visible", querySelector: () => null, activeElement: { tagName: "BODY" } }, over);
    assert.equal(moqui.pageRefreshDue(doc({})), true);
    assert.equal(moqui.pageRefreshDue(doc({ visibilityState: "hidden" })), false);
    assert.equal(moqui.pageRefreshDue(doc({ querySelector: (selector) => (selector.includes(".q-dialog") ? {} : null) })), false);
    assert.equal(moqui.pageRefreshDue(doc({ activeElement: { tagName: "INPUT" } })), false);
    assert.equal(moqui.pageRefreshDue(null), false);
});

test("a nav card is a link only with an href, and its title is the one link of the card", () => {
    const card = qvt.components["m-nav-card"];
    const computed = (props) => {
        const self = Object.assign({ size: "md", external: false }, props);
        Object.keys(card.computed).forEach((name) => Object.defineProperty(self, name, { get: () => card.computed[name].call(self) }));
        return self;
    };
    assert.equal(computed({}).wrapper, "div");
    assert.equal(computed({ href: "/apps/tools/Data/Grid" }).wrapper, "m-link");
    assert.equal(computed({ href: "https://example.com", external: true }).wrapper, "a");
    assert.deepEqual([computed({}).large, computed({}).avatarSize, computed({}).iconSize], [false, "36px", "sm"]);
    assert.deepEqual([computed({ size: "lg" }).large, computed({ size: "lg" }).avatarSize, computed({ size: "lg" }).iconSize], [true, "48px", "md"]);
    assert.equal(card.props.size.default, "md");
    // the card itself is no anchor (its child links are anchors, and an anchor holds none): the title is, and the style sheet
    // stretches it over the card; the child links are the default slot, left out with its row when there are none
    const template = card.template;
    assert.match(template, /^<q-card flat bordered class="m-nav-card /);
    assert.equal((template.match(/:href=/g) || []).length, 1);
    assert.match(template, /<component :is="wrapper" :href="href \|\| undefined" class="m-nav-card-title text-subtitle1 text-weight-medium">\{\{title\}\}<\/component>/);
    assert.match(template, /<div v-if="text" class="text-caption m-muted m-nav-card-text">\{\{text\}\}<\/div>/);
    assert.match(template, /<q-avatar v-if="icon" rounded :size="avatarSize" class="m-nav-card-avatar /);
    assert.match(template, /<div v-if="\$slots\.default" class="m-nav-card-links [^"]*"><slot><\/slot><\/div><\/q-card>$/);
});

// a .qvue component's <style> is added once, whatever its text: a line break or a quote at its start made the old selector
// invalid (impl-projects.md F53)
test("a component style with any text is added to the head once", () => {
    // Styles land in the real head. The selector check and the tag check stay, and the elements are removed afterwards.
    const realQuery = document.head.querySelectorAll.bind(document.head);
    const realCreate = document.createElement.bind(document);
    document.head.querySelectorAll = (selector) => { assert.equal(selector, "style[data-mq-style]"); return realQuery(selector); };
    document.createElement = (tag) => { assert.equal(tag, "style"); return realCreate(tag); };
    try {
        const css = '\n.a { content: "x" }\n.b { color: red }\n';
        moqui.addComponentStyle(css);
        moqui.addComponentStyle(css);
        moqui.addComponentStyle(".c { color: blue }");
        const added = [...realQuery("style[data-mq-style]")];
        assert.equal(added.length, 2);
        assert.equal(added[0].textContent, css);
        assert.match(added[0].getAttribute("data-mq-style"), /^\d+-[0-9a-z]+$/);
    } finally {
        document.head.querySelectorAll = realQuery;
        document.createElement = realCreate;
        [...document.head.querySelectorAll("style[data-mq-style]")].forEach((el) => el.remove());
    }
});

test("quickKeyWaits holds ENTER and TAB in a drop-down search while options load and until the typing stops", () => {
    assert.equal(qvt.quickKeyWaits(false, 1000, 1200), true);
    assert.equal(qvt.quickKeyWaits(false, 1000, 1600), false);
    assert.equal(qvt.quickKeyWaits(true, 1000, 9000), true);
    assert.equal(qvt.quickKeyWaits(false, 0, 50), false);
});

test("form submissions preserve Java empty, scalar, masked, and multivalued controls", async () => {
    const originalFetch = globalThis.fetch;
    try {
        for (const exclude of [false, true]) {
            const options = qvt.components["m-form"];
            const fieldsInitial = {empty:"", whitespace:" ", zero:0, flag:false, tags:["a","b"], masked:"__-__"};
            const form = Object.assign(options.data.call({fieldsInitial}), options.methods, {
                excludeEmptyFields:exclude, method:"POST", action:"/save", $refs:{qForm:{$el:document.createElement("form")}},
                $root:{loading:0,appRootPath:"",moquiSessionToken:"csrf",getCsrfToken(){}}, handleResponse(){}, $emit(){},
            });
            let posted;
            globalThis.fetch = (_url, init) => { posted = init.body; return Promise.resolve(new Response("{}", {headers:{"Content-Type":"application/json"}})); };
            options.methods.submitGo.call(form);
            await new Promise(resolve => setTimeout(resolve, 0));
            assert.equal(posted.has("empty"), !exclude);
            assert.equal(posted.get("whitespace"), " ");
            assert.equal(posted.get("zero"), "0");
            assert.equal(posted.get("flag"), "false");
            assert.deepEqual(posted.getAll("tags"), ["a","b"]);
            assert.equal(posted.get("masked"), "", "Java's fallback normalizes the unfilled mask to an explicit empty value");
        }
    } finally { globalThis.fetch = originalFetch; }
});


test("a screen waits for its library before evaluation, including a precompiled screen", async () => {
    const request = moqui.request, loadScript = moqui.loadScript, notify = moqui.notifyMessages;
    const bundled = moqui.qvtBundled, prior = moqui.libraries;
    const calls = [], messages = [];
    const logError = console.error;
    const load = path => new Promise(resolve => moqui.loadComponent({path,renderModes:["qjs"]},resolve));
    try {
        moqui.libraries = {};
        moqui.notifyMessages = (_, message) => messages.push(message);
        moqui.request = () => answer("({template: moqui.libraries['fixture/note'].template})",
            {"X-Moqui-Libraries":"fixture/note"});
        moqui.loadScript = async (url, _, ready) => {
            await Promise.resolve();
            if (!ready()) {
                calls.push(url);
                moqui.libraries["fixture/note"] = {template:"<b>ready</b>"};
            }
        };
        assert.equal((await load("/LibraryScreen")).template, "<b>ready</b>");
        moqui.qvtBundled = {"/Compiled": {libraries:["fixture/note"],make: () => ({component:moqui.libraries["fixture/note"]})}};
        assert.equal((await load("/Compiled")).template, "<b>ready</b>");
        assert.deepEqual(calls, ["/clientLibrary/fixture/note"]);
        const errors = [];
        console.error = error => errors.push(error.message);
        moqui.loadScript = () => Promise.reject(new Error("Library unavailable"));
        assert.equal(await load("/Unavailable"), null);
        assert.deepEqual(errors, ["Library unavailable"]);
        assert.ok(messages.includes("Library unavailable"));
    } finally {
        console.error = logError;
        moqui.qvtBundled = bundled; moqui.request = request; moqui.loadScript = loadScript;
        moqui.notifyMessages = notify; moqui.libraries = prior;
    }
});
