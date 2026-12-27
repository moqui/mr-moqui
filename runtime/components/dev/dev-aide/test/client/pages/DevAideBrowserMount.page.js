/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The Artifact Browser mounted (DevAideBrowser.js, plans/archive/Dev-HEMP.md H9): with Vue and Quasar, its transitions
// answered in the page and m-pan-zoom a plain stand-in, a HEMP item drawn on a board renders its center, its sides by
// flow and the boards' card under the center, which is no center and is joined to nothing.
"use strict";

const settle = async () => {
    for (let i = 0; i < 6; i++) { await Vue.nextTick(); await new Promise((resolve) => setTimeout(resolve, 0)); }
};

test("the Workspace rail keeps the file commands together inside the tree pane", async () => {
    // Install the Workspace styles, then mount just the pane header without opening a repository.
    await moqui.devAide.start();
    const source = moqui.devAide.components["m-dev-workspace"].template;
    const start = source.indexOf('<div class="m-dev-side ');
    const end = source.indexOf('<div v-show="rail', start);
    const host = document.createElement("div");
    host.style.width = "1080px";
    document.body.appendChild(host);
    const workspace = moqui.devAide.components["m-dev-workspace"];
    const app = Vue.createApp({ template: '<div ref="code">' + source.slice(start, end) + '</div><input id="editor"></div>',
        data: () => ({ ...workspace.data(), guided: false, narrow: false, canWrite: true }),
        computed: { treeLayout: workspace.computed.treeLayout },
        methods: { ...workspace.methods, t: text => text, treeSave(width) { this.treePreferred = width; } } });
    app.use(Quasar);
    try {
        const vm = app.mount(host);
        await document.fonts.ready;
        vm.measureTree();
        await Vue.nextTick();
        const pane = host.querySelector(".m-dev-side");
        const commands = Array.from(pane.querySelectorAll("button[aria-label]")).filter(button => !button.closest("#DevRail"));
        assert.equal(commands.length, 4);
        assert.ok(commands.every(button => button.offsetTop === commands[0].offsetTop), "command row");
        assert.ok(pane.scrollWidth <= pane.clientWidth);
        const editor = host.querySelector("#editor"), handle = host.querySelector("[role=separator]"), width = pane.offsetWidth;
        handle.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
        await Vue.nextTick();
        assert.equal(pane.offsetWidth, width + 16);
        handle.dispatchEvent(new PointerEvent("pointerdown", { clientX: width + 16 }));
        handle.dispatchEvent(new PointerEvent("pointermove", { clientX: width + 80 }));
        handle.dispatchEvent(new PointerEvent("pointerup", { clientX: width + 80 }));
        await Vue.nextTick();
        assert.equal(pane.offsetWidth, width + 80);
        vm.treeAvailable = 620;
        await Vue.nextTick();
        assert.equal(host.querySelector("[role=separator]"), null);
        vm.measureTree();
        await Vue.nextTick();
        assert.equal(pane.offsetWidth, width + 80);
        assert.equal(host.querySelector("#editor"), editor);
        host.querySelector("[role=separator]").dispatchEvent(new MouseEvent("dblclick"));
        await Vue.nextTick();
        assert.equal(pane.offsetWidth, width);
    } finally {
        app.unmount();
        host.remove();
    }
});

test("a center drawn on a board renders its sides by flow and the boards' card under it", async () => {
    const id = "outline-element:example:outline/GroupTasksByMilestone#e0go7";
    const other = (kind, key, shortName) => ({ id: kind + ":" + key, kind, shortName, name: key, component: "example" });
    const answers = {
        artifactDetail: { artifact: { id, kind: "outline-element", shortName: "e0go7", name: "example:outline/GroupTasksByMilestone#e0go7",
            component: "example", line: 27 } },
        artifactFlow: { found: true, artifactId: id, hemp: true, hempKinds: ["activity", "board", "outline-element"],
            truncated: { requirements: false, implementation: true, designedBy: false },
            requirements: [{ refType: "designs", toKind: "activity", toId: "activity:a", other: other("activity", "a", "a3wcn reviews tasks") }],
            implementation: [{ refType: "prototype", toKind: "screen", toId: "screen:s", other: other("screen", "s", "GroupTasksByMilestone") }],
            drawn: [{ refType: "drawn", toKind: "board", toId: "board:b", other: other("board", "b", "GroupTasksByMilestone") }], designedBy: [] }
    };
    const asked = [];
    const request = moqui.request;
    moqui.request = (url, options) => {
        const name = String(url).split("/").pop();
        const toward = ((options && options.params) || {}).toward;
        asked.push(toward ? name + " " + toward : name);
        return Promise.resolve({ json: answers[name] || {} });
    };
    const host = document.createElement("div");
    host.style.height = "600px";
    document.body.appendChild(host);
    const errors = [];
    const app = Vue.createApp({ data() { return { id }; },
        template: '<m-dev-artifact-browser base="/qapps/dev/Workspace" :artifact-id="id"></m-dev-artifact-browser>' });
    app.config.errorHandler = (error) => errors.push(String(error && error.stack || error));
    app.use(Quasar);
    app.component("m-pan-zoom", { props: ["height", "wheelZoom", "controls", "maxZoom"], methods: { fit() {}, centerOn() {} },
        template: '<div class="relative-position"><slot name="under"></slot><slot></slot></div>' });
    app.component("m-dev-artifact-browser", moqui.devAide.browserComponents["m-dev-artifact-browser"]);
    try {
        app.mount(host);
        await settle();
        assert.deepEqual(errors, []);
        assert.deepEqual(asked, ["artifactDetail", "artifactFlow"]);
        const center = host.querySelector('[data-card="c"]');
        assert.ok(center && center.classList.contains("m-dev-browser-center"));
        assert.ok(center.textContent.includes("Trace"));
        const drawn = host.querySelector('[data-card="c:drawn"]');
        assert.ok(drawn, "the boards' card");
        assert.equal(drawn.getAttribute("data-generation"), "0");
        assert.ok(!drawn.classList.contains("m-dev-browser-center"));
        assert.ok(drawn.textContent.includes("drawn on"));
        assert.ok(drawn.querySelector('[data-row="board:b"]'));
        assert.ok(host.querySelector('[data-card="c:requirements"] [data-row="activity:a"]'));
        assert.ok(host.querySelector('[data-card="c:implementation"] [data-row="screen:s"]'));
        // the two sides are joined to the center; the boards' card to nothing
        assert.deepEqual(Array.from(host.querySelectorAll("[data-connector]")).map((path) => path.getAttribute("data-connector")).sort(),
            ["c:implementation", "c:requirements"]);
        // a side cut at its limit says so in its heading
        assert.ok(host.querySelector('[data-truncated="c:implementation"]'));
        assert.ok(!host.querySelector('[data-truncated="c:requirements"]'));
        // a HEMP row expanded along a side asks for that side only
        host.querySelector('[data-card="c:requirements"] [data-expand="activity:a"]').click();
        await settle();
        assert.deepEqual(errors, []);
        assert.equal(asked[asked.length - 1], "artifactFlow requirements");
        assert.ok(host.querySelector('[data-generation="-2"]'));
    } finally {
        app.unmount();
        host.remove();
        moqui.request = request;
    }
});
