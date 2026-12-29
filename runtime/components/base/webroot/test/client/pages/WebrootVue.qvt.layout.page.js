/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The split and the wizard in the page. moqui is /js/MoquiLib.js and /js/WebrootVue.qvt.js.
// The library starts the app only when #moqui-config, Vue and Quasar are all present.
"use strict";

test("returning to a cached custom parent clears its child and retains the placeholder for another visit", () => {
    const subscreen = moqui.qvt.components["m-subscreens-active"];
    const options = moqui.qvt.rootOptions({ basePath: "/apps" });
    const root = Object.assign(options.data(), options.methods, { currentPathList: ["Commons", "Knowledge"], currentSearch: "wikiSpaceId=FIRST", basePathSize: 0 });
    // Knowledge follows its parameters (mqFollowsParameters), so it is kept for a new query
    const commons = {}, knowledge = { mqFollowsParameters: true };
    let staticUses = 0;
    const spaces = { mqStatic: () => ({ use: ++staticUses }) };
    const cache = new Map([["/apps/Commons", commons], ["/apps/Commons/Knowledge", knowledge], ["/apps/Commons/Knowledge/Spaces", spaces]]);
    const originalCache = moqui.componentCache, originalLoad = moqui.loadComponent;
    const loads = [];
    moqui.componentCache = { get: (path) => cache.get(path), containsKey: (path) => cache.has(path) };
    moqui.loadComponent = (url, done) => { loads.push(url); const component = cache.get(url.path); done(component.mqStatic ? component.mqStatic() : component); return { abort() {} }; };
    const make = (index, name, component) => Object.assign(subscreen.data(), subscreen.methods, {
        $root: root, pathIndex: index, pathName: name, searchUsed: "", activeComponent: component
    });
    const child = make(2, "Spaces", { use: 0 });
    root.activeSubscreens = [make(0, "Commons", commons), make(1, "Knowledge", knowledge), child];
    try {
        root.reloadSubscreens();
        assert.equal(root.activeSubscreens[1].activeComponent, knowledge, "the custom parent stays mounted for its parameter watcher");
        assert.equal(child.activeComponent, moqui.EmptyComponent, "the previous Spaces screen is removed");
        assert.equal(root.activeSubscreens[2], child, "its still-mounted placeholder keeps its route index");
        assert.equal(loads.length, 0, "the same cached custom component is not falsely reported as replaced");
        root.currentPathList = ["Commons", "Knowledge", "Spaces"]; root.currentSearch = "";
        root.reloadSubscreens();
        assert.equal(child.activeComponent.use, 1, "the child can be opened again without reloading the document");
        root.currentSearch = "text=filter";
        root.reloadSubscreens();
        assert.equal(child.activeComponent.use, 2, "a server-static target still gets new data for changed query parameters");
        root.currentPathList = ["Commons", "Knowledge"]; root.currentSearch = "wikiSpaceId=SECOND";
        root.reloadSubscreens();
        assert.equal(child.activeComponent, moqui.EmptyComponent, "Back clears the child again");
        assert.equal(root.activeSubscreens.length, 3);
        root.currentSearch = "wikiSpaceId=THIRD";
        root.reloadSubscreens();
        assert.equal(root.activeSubscreens[1].activeComponent, knowledge, "query-only parent navigation retains the custom component");
        root.currentPathList = ["Commons", "Knowledge", "Spaces"]; root.currentSearch = "";
        root.reloadSubscreens();
        assert.equal(child.activeComponent.use, 3, "Forward can reuse the retained child placeholder");
        const files = {}; cache.set("/apps/Commons/Files", files);
        root.currentPathList = ["Commons", "Files"];
        root.reloadSubscreens();
        assert.equal(root.activeSubscreens[1].activeComponent, files);
        assert.equal(root.activeSubscreens.length, 2, "a different parent still removes its old descendants");
    } finally { moqui.componentCache = originalCache; moqui.loadComponent = originalLoad; }
});

test("a cached screen that does not follow its parameters is a new instance for a new query, one that does is kept", () => {
    const subscreen = moqui.qvt.components["m-subscreens-active"];
    const options = moqui.qvt.rootOptions({ basePath: "/apps" });
    const root = Object.assign(options.data(), options.methods, { currentPathList: ["Comms", "Inbox", "Mail"], currentSearch: "", basePathSize: 0 });
    const comms = {}, inbox = {}, mail = { mqFollowsParameters: true }, list = {};
    const cache = new Map([["/apps/Comms", comms], ["/apps/Comms/Inbox", inbox], ["/apps/Comms/Inbox/Mail", mail], ["/apps/Comms/List", list]]);
    const originalCache = moqui.componentCache, originalLoad = moqui.loadComponent;
    const loads = [];
    moqui.componentCache = { get: (path) => cache.get(path), containsKey: (path) => cache.has(path) };
    moqui.loadComponent = (url, done) => { loads.push(url.path); done(cache.get(url.path)); return { abort() {} }; };
    const make = (index, name, component) => Object.assign(subscreen.data(), subscreen.methods, {
        $root: root, pathIndex: index, pathName: name, searchUsed: "", activeComponent: component
    });
    root.activeSubscreens = [make(0, "Comms", comms), make(1, "Inbox", inbox), make(2, "Mail", mail)];
    try {
        // a message opened: only the thread parameter changes, and nothing is loaded or made again
        root.currentSearch = "thread=T1";
        root.reloadSubscreens();
        assert.deepEqual(loads, []);
        assert.equal(root.activeSubscreens.length, 3);
        assert.equal(root.activeSubscreens[2].useKey, 0, "the Mail screen keeps its instance");
        // the same URL again is a reload: a new instance, though it follows its parameters
        root.reloadTarget = true;
        root.reloadSubscreens();
        assert.deepEqual(loads, ["/apps/Comms/Inbox/Mail"]);
        assert.equal(root.activeSubscreens[2].useKey, 1);
        loads.length = 0;
        // a cached screen that reads its parameters once is given again from the cache with a new key: a new instance
        const listLevel = make(1, "List", list);
        root.activeSubscreens = [make(0, "Comms", comms), listLevel];
        root.currentPathList = ["Comms", "List"]; root.currentSearch = "page=2";
        root.reloadSubscreens();
        assert.deepEqual(loads, ["/apps/Comms/List"]);
        assert.equal(listLevel.activeComponent, list);
        assert.equal(listLevel.useKey, 1);
    } finally { moqui.componentCache = originalCache; moqui.loadComponent = originalLoad; }
});

test("a level asked for twice shows the latest answer alone, and the level below registers right under it", () => {
    const subscreen = moqui.qvt.components["m-subscreens-active"];
    const options = moqui.qvt.rootOptions({ basePath: "/apps" });
    const root = Object.assign(options.data(), options.methods, { currentPathList: ["Order", "Detail"], currentSearch: "orderId=1", basePathSize: 0 });
    const originalLoad = moqui.loadComponent;
    const loads = [];
    moqui.loadComponent = (url, done) => { loads.push({ path: url.path, done }); return { abort() {} }; };
    const make = () => Object.assign(subscreen.data(), subscreen.methods, { $root: root });
    try {
        root.addSubscreen(make());
        root.reloadSubscreens();
        const [first, second] = loads.splice(0), order = { second: true };
        first.done({ first: true });
        assert.equal(root.activeSubscreens[0].activeComponent, moqui.EmptyComponent, "the answer of the load that was replaced is not shown");
        second.done(order);
        assert.equal(root.activeSubscreens[0].activeComponent, order);
        assert.equal(root.loading, 0);
        // the screen shown again with an answer that came later: its placeholder below is a new one
        root.addSubscreen(make());
        root.activeSubscreens[0].loadActive();
        loads.pop().done({ third: true });
        root.addSubscreen(make());
        assert.deepEqual(root.activeSubscreens.map((level) => level.pathIndex), [0, 1]);
        assert.equal(loads.pop().path, "/apps/Order/Detail");
    } finally { moqui.loadComponent = originalLoad; }
});

test("a split stacks below 1024 px and when side and main do not fit, and keeps the side width in its limits", () => {
    assert.deepEqual(moqui.splitLayout({ wide: true, width: 1200, sideWidth: 320, minMain: 480 }), { stacked: false, side: 320, min: 200, max: 720 });
    assert.equal(moqui.splitLayout({ wide: false, width: 1200, sideWidth: 320, minMain: 480 }).stacked, true);
    // a container narrower than 200 + 480, as beside an open Assist drawer
    assert.equal(moqui.splitLayout({ wide: true, width: 640, sideWidth: 320, minMain: 480 }).stacked, true);
    // a saved width, and one that would squeeze the main pane
    assert.equal(moqui.splitLayout({ wide: true, width: 1200, sideWidth: 320, minMain: 480, saved: 410 }).side, 410);
    assert.equal(moqui.splitLayout({ wide: true, width: 1200, sideWidth: 320, minMain: 480, saved: 900 }).side, 720);
    assert.equal(moqui.splitLayout({ wide: true, width: 1200, sideWidth: 320, minMain: 480, saved: 50 }).side, 200);
    // not measured yet: the attribute's width, the defaults for text and nonsense
    assert.equal(moqui.splitLayout({ wide: true, width: 0, sideWidth: "280", minMain: "x" }).side, 280);
    assert.equal(moqui.splitLayout({ wide: true, width: 0, sideWidth: 280 }).stacked, false);
    assert.deepEqual(moqui.splitLayout({ wide: true, width: 1000 }), { stacked: false, side: 320, min: 200, max: 520 });
});

test("a step's URL keeps the current parameters under its own and the answer's, without the session token", () => {
    assert.equal(moqui.wizardStepUrl("/apps/gallery/Wizard/Options?step=2", { importId: "I1", moquiSessionToken: "t", empty: "" }, { importId: "I2", rows: "5" }),
        "/apps/gallery/Wizard/Options?importId=I2&step=2&rows=5");
    assert.equal(moqui.wizardStepUrl("/apps/x/Wizard/Source", {}, null), "/apps/x/Wizard/Source");
    assert.equal(moqui.wizardStepUrl("/apps/x/Wizard/Source", { q: "a b" }, null), "/apps/x/Wizard/Source?q=a%20b");
});

test("after an answer the wizard stays on errors, goes where another screen is named, and else to the next step", () => {
    const path = ["gallery", "Wizard", "Customer"];
    assert.deepEqual(moqui.wizardAfterAnswer({ errors: ["Customer name is required"] }, path, 3, 0), { kind: "stay" });
    assert.deepEqual(moqui.wizardAfterAnswer({ validationErrors: [{ field: "x", message: "bad" }] }, path, 3, 0), { kind: "stay" });
    // the transition answered url=".": the next step, with the answer's parameters
    assert.deepEqual(moqui.wizardAfterAnswer({ screenPathList: ["apps", "gallery", "Wizard", "Customer"], screenUrl: "/apps/gallery/Wizard/Customer?draftId=D1",
        screenParameters: { draftId: "D1" } }, path, 3, 0), { kind: "step", index: 1, parameters: { draftId: "D1" } });
    // no screen named (a JSON answer of a service): the next step
    assert.deepEqual(moqui.wizardAfterAnswer({ messageInfos: [] }, path, 3, 1), { kind: "step", index: 2, parameters: {} });
    // the transition chose another screen: there
    assert.deepEqual(moqui.wizardAfterAnswer({ screenPathList: ["apps", "gallery", "List"], screenUrl: "/apps/gallery/List" }, path, 3, 0),
        { kind: "url", url: "/apps/gallery/List" });
    assert.deepEqual(moqui.wizardAfterAnswer({ redirectUrl: "https://example.com/" }, path, 3, 0), { kind: "redirect", url: "https://example.com/" });
    // the last step follows the answer, or stays
    assert.deepEqual(moqui.wizardAfterAnswer({ screenPathList: ["apps", "gallery", "Wizard", "Review"], screenUrl: "/apps/gallery/Wizard/Review?done=Y" },
        ["gallery", "Wizard", "Review"], 3, 2), { kind: "url", url: "/apps/gallery/Wizard/Review?done=Y" });
    assert.deepEqual(moqui.wizardAfterAnswer({}, ["gallery", "Wizard", "Review"], 3, 2), { kind: "stay" });
});

test("full-height screens end at their own boundary, including a scrolled float and the phone keyboard", () => {
    const box = { getBoundingClientRect: () => ({ top: 70.25 }) };
    assert.equal(moqui.contentHeight(box, 200, 500), 429.75);
    assert.equal(moqui.contentHeight(box, 200, 240), 200);
    box.closest = () => ({ matches: (selector) => selector.includes(".m-float-screen"),
        scrollTop: 15, getBoundingClientRect: () => ({ bottom: 320 }) });
    assert.equal(moqui.contentHeight(box, 480, 800), 234.75);
    box.closest = () => ({ matches: (selector) => selector.includes(".m-layout-open .m-layout-page"),
        scrollTop: 0, getBoundingClientRect: () => ({ bottom: 660 }) });
    assert.equal(moqui.contentHeight(box, 480, 800), 589.75);
    // a page framed over what a component draws behind the shell is its own scroller too
    box.closest = () => ({ matches: (selector) => selector.split(", ").includes(".m-page-framed .m-layout-page"),
        scrollTop: 0, getBoundingClientRect: () => ({ bottom: 640 }) });
    assert.equal(moqui.contentHeight(box, 480, 800), 569.75);
});

test("a split side by side fills the viewport below its top, so each pane scrolls in itself; stacked the page scrolls", () => {
    assert.equal(moqui.splitHeight({ stacked: false, top: 120, viewport: 900 }), "780px");
    // at least 360 px, the height attribute as given, nothing stacked or before the viewport is known
    assert.equal(moqui.splitHeight({ stacked: false, top: 700, viewport: 800 }), "360px");
    assert.equal(moqui.splitHeight({ stacked: false, height: "70vh", top: 120, viewport: 900 }), "70vh");
    assert.equal(moqui.splitHeight({ stacked: true, top: 120, viewport: 900 }), undefined);
    assert.equal(moqui.splitHeight({ stacked: false, top: 120, viewport: 0 }), undefined);
    assert.equal(moqui.splitHeight({ stacked: false, top: 100, viewport: 900, margin: 0 }), "800px");
});

test("the wizard covers the step while its form posts and waits for the screen the answer names", () => {
    const wizard = moqui.qvt.components["m-subscreens-wizard"];
    assert.ok(wizard.template.includes('<q-inner-loading :showing="submitting"'), "the step is covered while it posts");
    assert.ok(wizard.template.includes(':disable="submitting"'), "Back waits");
    const calls = [];
    const self = Object.assign({ submitting: true, steps: [{ name: "A", pathWithParams: "/apps/x/W/A" }, { name: "B", pathWithParams: "/apps/x/W/B" }], activeIndex: 1,
        $root: { currentPathList: ["x", "W", "B"], currentParameters: {}, getLinkPath: (url) => url, setUrl: (url, body, done) => calls.push([url, done]) } }, wizard.methods);
    // the last step answered the same step with done=Y: the spinner stays until that screen is there
    wizard.methods.stepAnswered.call(self, null, { screenPathList: ["apps", "x", "W", "B"], screenUrl: "/apps/x/W/B?done=Y" });
    assert.equal(self.submitting, true);
    self.headerTo("A");
    assert.equal(calls.length, 1, "previous headers wait for the active submission too");
    assert.equal(calls[0][0], "/apps/x/W/B?done=Y");
    calls[0][1]();
    assert.equal(self.submitting, false);
    // an answer with errors stays, and the spinner goes at once
    self.submitting = true;
    wizard.methods.stepAnswered.call(self, null, { errors: ["no"] });
    assert.equal(self.submitting, false);
    // a step form that posts by itself (Enter, its own button) shows the spinner too
    wizard.methods.stepSubmitting.call(self);
    assert.equal(self.submitting, true);
});


test("an opt-in wizard keeps only unsent non-secret fields for the same record and discards them after save or exit", () => {
    const wizard = moqui.qvt.components["m-subscreens-wizard"];
    const nav = [];
    const self = Object.assign(wizard.data(), wizard.methods, {
        draftForm: "AccountOptions", draftFields: "accountName,recordFilingEnumId,syncWindowDays", draftParameter: "emailAccountId",
        steps: [{ name: "Test", pathWithParams: "/W/Test" }, { name: "Options", pathWithParams: "/W/Options" }, { name: "Finish", pathWithParams: "/W/Finish" }], activeIndex: 1,
        formsChanged() {},
        $root: { currentParameters: { emailAccountId: "A1" }, currentPathList: ["W", "Options"], getLinkPath: (url) => url,
            setUrl: (url, body, done) => { nav.push(url); if (done) done(); } }
    });
    Object.defineProperty(self, "draftContext", { get: () => wizard.computed.draftContext.call(self) });
    const form = () => ({ fields: { moquiFormName: "AccountOptions", accountName: "Saved", recordFilingEnumId: "ErfAllMatches",
        syncWindowDays: "365", memberUserIds: [], mailPassword: "server-secret", emailAccountId: self.$root.currentParameters.emailAccountId },
        submitForm() { throw new Error("Back must not submit or change sharing"); } });
    const edited = form();
    self.addForm(edited);
    edited.fields.accountName = "UI review local mail";
    edited.fields.recordFilingEnumId = "ErfLinkedOnly";
    edited.fields.syncWindowDays = "90";
    edited.fields.memberUserIds = ["USER2"];
    self.back();
    self.removeForm(edited); // browser Back and a previous-step header also unmount the form
    assert.equal(nav.length, 1);
    assert.deepEqual(self.draftValues, { accountName: "UI review local mail", recordFilingEnumId: "ErfLinkedOnly", syncWindowDays: "90" });
    const revisited = form();
    self.addForm(revisited);
    assert.equal(revisited.fields.accountName, "UI review local mail");
    assert.equal(revisited.fields.recordFilingEnumId, "ErfLinkedOnly");
    assert.equal(revisited.fields.syncWindowDays, "90");
    assert.deepEqual(revisited.fields.memberUserIds, [], "pending remote members require Next; restoring IDs without labels can lose them on the next search");
    assert.equal(revisited.fields.mailPassword, "server-secret", "unlisted credentials are not restored");
    self.captureDraftSubmit(revisited)({ errors: ["Invalid choice"] });
    self.stepAnswered(revisited, { errors: ["Invalid choice"] });
    assert.ok(self.draftValues, "a refused save retains the draft");
    self.captureDraftSubmit(revisited)({});
    self.stepAnswered(revisited, {});
    self.removeForm(revisited);
    assert.equal(self.draftValues, null, "successful save clears it and unmount does not re-save stale options");
    const changedAccount = form();
    self.addForm(changedAccount);
    changedAccount.fields.accountName = "Account A1 draft";
    self.$root.currentParameters.emailAccountId = "A2";
    self.removeForm(changedAccount);
    assert.equal(self.draftValues, null, "a late old-account unmount cannot become the new account's draft");
    const nextAccount = form(); self.addForm(nextAccount);
    assert.equal(nextAccount.fields.accountName, "Saved");
    nextAccount.fields.accountName = "A2 draft"; self.removeForm(nextAccount);
    self.$root.currentParameters = {}; self.syncDraftScope();
    assert.equal(self.draftValues, null, "fresh setup with no account clears the scope");
    self.$root.currentParameters = { emailAccountId: "A2" };
    const last = form(); self.addForm(last); last.fields.accountName = "last draft"; self.removeForm(last);
    self.activeIndex = 2; self.$root.currentPathList = ["W", "Finish"];
    self.stepAnswered(null, {});
    assert.equal(self.draftValues, null, "Finish discards any earlier unsent draft");
    self.addForm(last); self.removeForm(last); wizard.beforeUnmount.call(self);
    assert.equal(self.draftValues, null, "leaving a wizard discards its in-memory draft");
    self.draftForm = null; self.addForm(last); self.removeForm(last);
    assert.equal(self.draftValues, null, "wizards without the opt-in keep their original behavior");
});


test("a wizard acknowledges only its submitted snapshot after a delayed response", async () => {
    const wizard = moqui.qvt.components["m-subscreens-wizard"];
    const formOptions = moqui.qvt.components["m-form"];
    const originalFetch = globalThis.fetch;
    const pending = [];
    const posted = [];
    const makeWizard = () => {
        const self = Object.assign(wizard.data(), wizard.methods, {
            draftForm: "AccountOptions", draftFields: "accountName,recordFilingEnumId", draftParameter: "emailAccountId",
            formsChanged() {}, isStepForm(form) { return this.forms[0] === form; },
            $root: { currentParameters: { emailAccountId: "A1" }, loading: 0, appRootPath: "", moquiSessionToken: "csrf", getCsrfToken() {} }
        });
        Object.defineProperty(self, "draftContext", { get: () => wizard.computed.draftContext.call(self) });
        return self;
    };
    const makeForm = (self) => {
        const fieldsInitial = {moquiFormName:"AccountOptions", accountName:"Saved", recordFilingEnumId:"ErfLinkedOnly", mailPassword:"secret"};
        const form = Object.assign(formOptions.data.call({fieldsInitial}), {
            mWizard:self, method:"POST", action:"/save-options", $root:self.$root, $refs:{qForm:{$el:document.createElement("form")}},
            handleResponse() {}, staysAfter: formOptions.methods.staysAfter, $emit() {}
        });
        self.addForm(form);
        return form;
    };
    const answer = async (json, form) => {
        const handleResponse = form.handleResponse;
        const handled = new Promise((resolve, reject) => {
            form.handleResponse = function (response) {
                try { handleResponse.call(this, response); resolve(); }
                catch (error) { reject(error); throw error; }
            };
        });
        // Resolving fetch does not settle Response.text(). Wait for the submitted form's real completion callback.
        pending.shift()(new Response(JSON.stringify(json), {headers:{"Content-Type":"application/json"}}));
        try { await handled; }
        finally { form.handleResponse = handleResponse; }
    };
    try {
        globalThis.fetch = (_url, init) => { posted.push(init.body); return new Promise(resolve => pending.push(resolve)); };
        const saved = makeWizard(); const first = makeForm(saved); first.fields.accountName="Submitted";
        formOptions.methods.submitGo.call(first); saved.removeForm(first);
        assert.deepEqual(saved.draftValues, {accountName:"Submitted",recordFilingEnumId:"ErfLinkedOnly"}, "only allowlisted values enter the snapshot");
        assert.equal(posted[0].get("accountName"), "Submitted", "the acknowledgment snapshots what the form serialized");
        const restored = makeForm(saved);
        await answer({}, first);
        saved.removeForm(restored);
        assert.equal(saved.draftValues, null, "an accepted snapshot cannot be recaptured by its unchanged remounted form");

        const refused = makeWizard(); const retry = makeForm(refused); retry.fields.accountName="Retry me";
        formOptions.methods.submitGo.call(retry); refused.removeForm(retry); await answer({errors:["Fix the options"]}, retry);
        assert.equal(refused.draftValues.accountName, "Retry me", "a refusal keeps the pending values");

        const edited = makeWizard(); const older = makeForm(edited); older.fields.accountName="Older";
        formOptions.methods.submitGo.call(older); edited.removeForm(older);
        const newer = makeForm(edited); newer.fields.accountName="Newer edit"; edited.removeForm(newer); await answer({}, older);
        assert.equal(edited.draftValues.accountName, "Newer edit", "an older acceptance cannot clear a newer local snapshot");

        const switched = makeWizard(); const oldAccount = makeForm(switched); oldAccount.fields.accountName="Account A1";
        formOptions.methods.submitGo.call(oldAccount); switched.removeForm(oldAccount);
        switched.$root.currentParameters.emailAccountId="A2";
        const nextAccount = makeForm(switched); nextAccount.fields.accountName="Account A2"; switched.removeForm(nextAccount); await answer({}, oldAccount);
        assert.equal(switched.draftValues.accountName, "Account A2", "an old account's acceptance cannot clear the new scope");

        const left = makeWizard(); const leaving = makeForm(left); leaving.fields.accountName="Leaving";
        formOptions.methods.submitGo.call(leaving); wizard.beforeUnmount.call(left); left.removeForm(leaving); await answer({}, leaving);
        assert.equal(left.draftValues, null, "teardown invalidates the acknowledgment and late form removal");
        assert.equal(makeWizard().draftValues, null, "a fresh wizard starts without the old snapshot");

        // The real completion path must not undo snapshot protection: a focused field can change while its POST is pending.
        const live = makeWizard(); const liveForm = makeForm(live); const navigation = [];
        live.activeIndex=1;
        live.steps=[{name:"Test",pathWithParams:"/W/Test"},{name:"Options",pathWithParams:"/W/Options"},{name:"Finish",pathWithParams:"/W/Finish"}];
        live.$root.currentPathList=["W","Options"];
        live.$root.getLinkPath=(url)=>url;
        live.$root.setUrl=(url, _body, done)=>{ navigation.push(url); live.removeForm(liveForm); if(done)done(); };
        liveForm.handleResponse=formOptions.methods.handleResponse;
        liveForm.fields.accountName="Sent value";
        formOptions.methods.submitGo.call(liveForm);
        liveForm.fields.accountName="Edited while saving";
        await answer({screenPathList:["W","Options"],screenUrl:"/W/Options?emailAccountId=A1",screenParameters:{emailAccountId:"A1"}}, liveForm);
        assert.deepEqual(navigation, ["/W/Finish?emailAccountId=A1"], "real handleResponse and stepAnswered retain the normal next-step route");
        assert.equal(live.draftValues.accountName, "Edited while saving", "step completion and unmount preserve values newer than the submitted snapshot");
        assert.equal(live.submitting, false);
        const confirmation={fields:{moquiFormName:"AccountTestConfirm",emailAccountId:"A1"}};
        live.addForm(confirmation);
        assert.equal(live.captureDraftSubmit(confirmation), null, "another step's form does not capture or acknowledge the Options draft");
        live.removeForm(confirmation);
        assert.equal(live.draftValues.accountName, "Edited while saving");
        live.activeIndex=2; live.$root.currentPathList=["W","Finish"];
        live.stepAnswered(null, {});
        assert.equal(live.draftValues, null, "explicit Finish still discards an earlier unsent draft");
    } finally { globalThis.fetch = originalFetch; }
});

test("a page with what somebody typed is not loaded again as the window crosses phone width, until it is saved or cleared", async () => {
    const query = { matches: true };
    let reloads = 0;
    const width = moqui.qvt.phoneWidth(query, () => ["page"], () => { reloads++; });
    const cross = () => { query.matches = !query.matches; width.change(); };
    const settled = () => { document.body.append(document.createElement("i")); return new Promise((resolve) => setTimeout(resolve)); };
    const canvas = document.createElement("div");
    canvas.id = "m-canvas";
    canvas.innerHTML = '<form><input name="firstName"></form><textarea></textarea>';
    document.body.append(canvas);
    const [formEl, note] = canvas.children;
    const form = { $el: formEl, hasFieldsChanged: false };
    moqui.registerScreenForm(form);
    const type = (text) => { note.value = text; note.dispatchEvent(new Event("input", { bubbles: true })); };
    try {
        cross();
        assert.equal(reloads, 1, "nothing typed: the page follows the width");
        form.hasFieldsChanged = true;
        cross();
        await settled();
        assert.equal(reloads, 1, "a form with changes stays");
        form.hasFieldsChanged = false;
        await settled();
        assert.equal(reloads, 2, "saved: the page follows the width");
        note.focus();
        type("milk, eggs");
        cross();
        await settled();
        assert.equal(reloads, 2, "so does a field of no form");
        type("");
        await settled();
        assert.equal(reloads, 2, "cleared, with the cursor in it still");
        note.blur();
        await settled();
        assert.equal(reloads, 3);
    } finally { width.stop(); moqui.unregisterScreenForm(form); canvas.remove(); document.querySelectorAll("i:empty").forEach((node) => node.remove()); }
});

test("a page that shows what is shown once is not loaded again as the window crosses phone width, until that is gone", async () => {
    const query = { matches: true };
    let loads = ["first"], reloads = 0;
    const width = moqui.qvt.phoneWidth(query, () => loads, () => { reloads++; });
    const cross = () => { query.matches = !query.matches; width.change(); };
    const show = () => { const box = document.createElement("div"); box.innerHTML = '<p class="m-shown-once">1234</p>'; document.body.append(box); return box; };
    const settled = () => new Promise((resolve) => setTimeout(resolve));
    try {
        cross();
        assert.equal(reloads, 1, "any other page follows the width");
        let box = show();
        cross();
        document.body.append(document.createElement("i"));
        await settled();
        assert.equal(reloads, 1, "kept while it is shown, whatever else changes");
        box.remove();
        await settled();
        assert.equal(reloads, 2, "closed: the page follows the width");
        box = show();
        cross();
        cross();
        box.remove();
        await settled();
        assert.equal(reloads, 2, "back at the width it was drawn in");
        box = show();
        cross();
        loads = ["second"];
        box.remove();
        await settled();
        assert.equal(reloads, 2, "another page came, in the width of now");
        cross();
        assert.equal(reloads, 3);
    } finally { width.stop(); document.querySelectorAll(".m-shown-once, i:empty").forEach((node) => node.remove()); }
});
