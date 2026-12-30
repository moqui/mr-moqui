/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The grid of photos and the viewer (js/WebrootMediaViews.js) over months of made-up photos that this page answers itself.
"use strict";
const views = moqui.mediaViews;
const PIXEL = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
Quasar.QDialog.props.transitionDuration.default = 0;
views.pictures.RETRY_MS = 1;

const $ = (selector) => document.querySelector(selector);
const $$ = (selector) => Array.from(document.querySelectorAll(selector));
const until = async (check, what) => {
    for (let n = 0; n < 400; n++) { const value = check(); if (value) return value; await new Promise((resolve) => setTimeout(resolve, 5)); }
    assert.fail("waited for " + what);
};
const press = (el, key, more) => el.dispatchEvent(new KeyboardEvent("keydown", Object.assign({ key, bubbles: true, cancelable: true }, more)));

// months of so many photos each, newest first; the ids are the month and a number that stays when others come or go
const library = (months, each) => {
    const list = Array.from({ length: months }, (_, m) => {
        const id = new Date(Date.UTC(2026, 6 - m, 1)).toISOString().slice(0, 7);
        return { id, ids: Array.from({ length: each }, (none, n) => id + "." + n) };
    });
    const data = { list, asked: [], fails: "", busy: "" };
    data.groups = async () => list.map((month) => ({ id: month.id, count: month.ids.length }));
    data.items = async (group, { from, count }) => {
        data.asked.push(group.id);
        if (data.fails === group.id) throw new Error("not now");
        return list.find((month) => month.id === group.id).ids.slice(from, from + count).map((id) => {
            const n = Number(id.split(".")[1]);
            return { id, width: 4000, height: n % 3 ? 3000 : 5000, day: group.id + "-" + String(28 - n % 28).padStart(2, "0"), pictures: { 320: PIXEL, 2048: PIXEL + "#2048" }, original: PIXEL + "#original" };
        }).sort((a, b) => (a.day < b.day ? 1 : -1));
    };
    return data;
};

let app = null, vm = null, data = null;
const show = async (given, route) => {
    if (app) { app.unmount(); $("#host").remove(); }
    data = given;
    const host = document.createElement("div");
    host.id = "host";
    document.body.appendChild(host);
    app = Vue.createApp({
        data: () => ({ selected: [], item: null, last: null, filter: "", other: null }),
        methods: { groups: () => data.groups(), items: (group, span) => data.items(group, span), near(item, by) { return this.other ? (item.id === "raw" && by === 1 ? this.other : null) : this.$refs.grid.neighbor(item, by); }, back(item) { this.last = item.id; this.$refs.grid.focusItem(item); } },
        template: '<button id="other">Another</button><m-media-grid ref="grid" height="600px" :groups="groups" :items="items" :source-key="filter" v-model:selected="selected" @open="item = $event"></m-media-grid>' +
            '<m-media-viewer ref="viewer" v-model="item" :neighbor="near" @closed="back"></m-media-viewer>'
    });
    app.use(Quasar);
    // Quasar's dialogs hear of a new address by these
    if (route) Object.defineProperties(app.config.globalProperties, { $route: { get: () => route }, $router: { value: {} } });
    Object.keys(views.components).forEach((name) => app.component(name, views.components[name]));
    vm = app.mount(host);
    await until(() => $(".m-media-cell"), "the first photos");
};
const grid = () => vm.$refs.grid;
const list = () => $(".m-media-list");
const active = () => { const el = document.getElementById(list().getAttribute("aria-activedescendant")); return el && el.dataset.mediaId; };
const inView = (id) => { const cell = $('[data-media-id="' + id + '"]').getBoundingClientRect(), view = $(".m-media-scroll").getBoundingClientRect(); return cell.top >= view.top && cell.bottom <= view.bottom; };

test("only the photos near the view are in the page, and only their months are asked for", async () => {
    await show(library(120, 800));
    const scroller = $(".m-media-scroll");
    assert.ok(scroller.scrollHeight > 1000000, "the page has the height of all of them at once: " + scroller.scrollHeight);
    assert.ok($$(".m-media-cell").length < 150, $$(".m-media-cell").length + " cells");
    assert.deepEqual(Array.from(new Set(data.asked)), ["2026-07"]);
    assert.equal($(".m-media-cell").getAttribute("aria-setsize"), "96000");
    assert.equal($(".m-media-cell").getAttribute("aria-label"), "Photo, July 28, 2026");
    // by the strip, sixty months down: End is the oldest, and Page up a year
    press($(".m-media-strip"), "End");
    press($(".m-media-strip"), "PageUp");
    await until(() => $$(".m-media-cell").some((cell) => Number(cell.getAttribute("aria-posinset")) > 80000), "the photos of another year");
    assert.ok(data.asked.length < 12, data.asked.length + " answers for " + grid().m.groups.length + " months");
    assert.ok($$(".m-media-cell").length < 150);
});

test("a range goes over months that are not loaded, and is given out whole or not at all", async () => {
    await show(library(12, 60));
    const ids = (await Promise.all(data.list.map((month) => data.items({ id: month.id }, { from: 0, count: 60 })))).flat().map((item) => item.id);
    press(list(), "ArrowRight");
    await until(active, "an active photo");
    list().focus();
    $('[data-index="3"] .m-media-check').click();
    await settled();
    assert.deepEqual(vm.selected, [ids[3]]);
    harness.allowProblems();
    data.fails = data.list[5].id;
    press(list(), "End", { shiftKey: true });
    await until(() => active() === ids[ids.length - 1] && !grid().selecting, "the last photo");
    assert.deepEqual(vm.selected, [ids[3]]);
    data.fails = "";
    press(list(), "X", { shiftKey: true });
    await until(() => vm.selected.length > 1, "the range");
    assert.deepEqual(vm.selected, ids.slice(3));
    // another end of the same range takes its place
    await grid().focusItem(ids[10]);
    press(list(), "X", { shiftKey: true });
    await until(() => vm.selected.length < 100, "the shorter range");
    assert.deepEqual(vm.selected, ids.slice(3, 11));
    press(list(), "Escape");
    await settled();
    assert.deepEqual(vm.selected, []);
});

test("a range is what lies between the two photos chosen, also when others came and the first is read anew, or nothing", async () => {
    await show(library(3, 60));
    const july = data.list[0], source = async () => (await Promise.all(data.list.map((month) => data.items({ id: month.id }, { from: 0, count: 100 })))).flat().map((item) => item.id);
    const chosen = async (index) => { await grid().moveTo(index); await settled(); return active(); };
    const first = await chosen(20);
    press(list(), "x");
    // a photo comes before it, and its month is not loaded any more
    july.ids.unshift(july.id + ".112");
    const last = await chosen(130);
    await grid().refresh();
    grid().drop(grid().m.groups[0].pages[0]);
    assert.equal(active(), last);
    press(list(), "X", { shiftKey: true });
    await until(() => vm.selected.length > 1, "the range");
    const all = await source();
    assert.deepEqual(vm.selected, all.slice(all.indexOf(first), all.indexOf(last) + 1));
    // the first one is gone: nothing is chosen in its place
    grid().clearSelection();
    await chosen(20);
    const gone = active();
    press(list(), "x");
    await grid().moveTo(130);
    july.ids = july.ids.filter((id) => id !== gone);
    await grid().refresh();
    grid().drop(grid().m.groups[0].pages[0]);
    harness.allowProblems();
    press(list(), "X", { shiftKey: true });
    await until(() => !grid().selecting && !grid().anchor, "the answer");
    await settled();
    assert.deepEqual(vm.selected, []);
});

test("a range does not take a photo that came between its ends, and does once the grid has it", async () => {
    harness.allowProblems();
    await show(library(8, 60));
    await grid().moveTo(3);
    const first = active();
    press(list(), "x");
    await grid().moveTo(200);
    const last = active(), june = data.list[1];
    june.ids.push(june.id + ".200");
    press(list(), "X", { shiftKey: true });
    await until(() => grid().m.total === 481, "the grid to have it");
    assert.deepEqual(vm.selected, [first]);
    assert.equal(active(), last);
    // chosen again, while photos come to a month outside of it
    data.list[7].ids.push(data.list[7].id + ".200");
    press(list(), "X", { shiftKey: true });
    await until(() => vm.selected.length > 1, "the range");
    assert.equal(vm.selected.length, 199);
    assert.ok(vm.selected.includes(june.id + ".200") && vm.selected[198] === last);
});

test("nothing stays selected that the source has no more, and other filters start with nothing selected", async () => {
    await show(library(3, 40));
    await grid().moveTo(0);
    const ids = [0, 1, 2].map((index) => grid().itemAt(index).id);
    ids.forEach((id) => document.querySelector('[data-media-id="' + id + '"] .m-media-check').click());
    await settled();
    assert.deepEqual(vm.selected, ids);
    data.list[0].ids = data.list[0].ids.filter((id) => id !== ids[1]);
    const said = [], notify = moqui.notifyMessages;
    moqui.notifyMessages = (list) => said.push(...list.map((one) => one.message));
    await grid().refresh();
    await settled();
    assert.deepEqual(vm.selected, [ids[0], ids[2]]);
    // which is said, but not of what the page itself took out
    data.list[0].ids = data.list[0].ids.filter((id) => id !== ids[2]);
    await grid().refresh({ removed: [ids[2]] });
    moqui.notifyMessages = notify;
    assert.deepEqual([vm.selected, said], [[ids[0]], ["One of the chosen is not there any more, and is chosen no longer."]]);
    vm.filter = "favorites";
    await until(() => !vm.selected.length && $(".m-media-cell"), "nothing selected");
});

test("a file with no picture is named, with its reason and Download, and a slideshow goes on past it", async () => {
    await show(library(1, 3));
    const file = { id: "raw", title: "IMG_2041.CR2", problem: "A raw file cannot be shown here.", download: "/files/IMG_2041.CR2", pictures: {} };
    const next = grid().itemAt(0);
    vm.other = next;
    vm.item = file;
    const problem = await until(() => $("[data-media-problem]"), "the reason");
    assert.ok(problem.textContent.includes(file.title) && problem.textContent.includes(file.problem));
    assert.equal(problem.querySelector("a").getAttribute("href"), file.download);
    vm.$refs.viewer.pace = 0.01;
    press($(".m-media-viewer"), "s");
    await until(() => vm.item.id === next.id, "the next one");
    // a video that is being made says so, and then why there is none
    harness.allowProblems();
    const ask = window.fetch, answers = [];
    window.fetch = (url, options) => (String(url).endsWith("/film") ? new Promise((resolve) => answers.push(resolve)) : ask(url, options));
    try {
        vm.other = null;
        vm.item = { id: "film", kind: "video", title: "Lake", video: "/film", download: "/film", pictures: {} };
        const film = await until(() => $("video.m-media-video"), "the video");
        film.dispatchEvent(new Event("error"));
        const answer = async (response) => { (await until(() => answers.shift(), "a request"))(response); };
        await answer(new Response("", { status: 503, headers: { "Retry-After": "0" } }));
        await until(() => $('[data-media-problem="preparing"]'), "that it is being prepared");
        await answer(Response.json({ errors: "No copy of it can be made" }, { status: 404 }));
        const missing = await until(() => $('[data-media-problem="missing"]'), "why there is none");
        assert.ok(missing.textContent.includes("No copy of it can be made"));
        assert.equal(missing.querySelector("a"), null, "its download is refused as well");
    } finally { window.fetch = ask; }
    vm.item = null;
    await until(() => !$(".m-media-viewer"), "the grid");
    // the addresses that a page gives
    ["/m/1.jpg", "m/1.jpg", location.origin + "/m/1.jpg", "https://example.com/1.jpg", PIXEL, "blob:" + location.origin + "/1"].forEach((url) => assert.equal(views.pictureFor({ pictures: { 320: url } }, 100).url, url));
});

test("the viewer goes on past what is loaded, and gives the focus back at the photo shown last", async () => {
    await show(library(12, 60));
    list().focus();
    press(list(), "ArrowDown");
    await until(active, "an active photo");
    press(list(), "Enter");
    const viewer = await until(() => $(".m-media-viewer"), "the viewer");
    await until(() => $(".m-media-stage").contains(document.activeElement), "the focus in the viewer");
    assert.ok($("#other").closest("[inert]"), "the page behind is out of reach");
    const shown = () => $(".m-media-viewer").dataset.mediaShown;
    // the next two are loaded ahead, by their large picture, and the file itself only for a zoom
    await until(() => $$('[data-media-slide="2"] .m-media-img').length, "the second one ahead");
    assert.ok($('[data-media-slide="1"] .m-media-img').src.endsWith("#2048"));
    assert.equal($("[data-media-original]"), null);
    press(viewer, "+"); press(viewer, "+"); press(viewer, "+"); press(viewer, "+");
    await until(() => $("[data-media-original] .m-media-img"), "the original");
    press(viewer, "0");
    for (let n = 0; n < 130; n++) { const was = shown(); press(viewer, "PageDown"); await until(() => shown() !== was, "photo " + n); }
    const last = shown();
    assert.ok(last < "2026-06", last);
    ["keydown", "keyup"].forEach((type) => window.dispatchEvent(new KeyboardEvent(type, { key: "Escape", keyCode: 27, bubbles: true })));
    await until(() => !$(".m-media-viewer") && active() === last, "the photo in the grid");
    assert.equal(vm.last, last);
    assert.equal(document.activeElement, list());
    assert.ok(inView(last));
    assert.equal($("[inert]"), null);
});

test("a photo that an address names opens at its place, and the viewer stays as the address follows it", async () => {
    const route = Vue.reactive({ fullPath: "/one", path: "/one", matched: [], params: {} });
    await show(library(12, 60), route);
    assert.equal(grid().locate({ id: "none" }, "2020-01", 0), false);
    const [first, second] = (await data.items({ id: "2026-02" }, { from: 0, count: 60 })).slice(7, 9);
    assert.equal(grid().locate(first, "2026-02", 7), true);
    vm.item = first;
    const viewer = await until(() => $(".m-media-viewer"), "the viewer");
    press(viewer, "PageDown");
    await until(() => viewer.dataset.mediaShown === second.id, "the one after it");
    route.fullPath = route.path = "/two";
    await new Promise((resolve) => setTimeout(resolve, 50));
    assert.equal(vm.item.id, second.id);
    assert.equal($(".m-media-viewer").dataset.mediaShown, second.id);
});

test("a slideshow stops at the last one", async () => {
    await show(library(1, 4));
    press(list(), "End");
    await until(() => active(), "an active photo");
    await grid().moveTo(2);
    press(list(), "Enter");
    await until(() => vm.$refs.viewer.ready[vm.item && vm.item.id], "the photo");
    vm.$refs.viewer.pace = 0.01;
    press($(".m-media-viewer"), "s");
    await until(() => !vm.$refs.viewer.isPlaying, "the end");
    assert.equal(vm.item.id, grid().itemAt(3).id);
    assert.match($(".m-media-viewer [role=status]").textContent, /over/);
    vm.item = null;
    await until(() => !$(".m-media-viewer"), "the grid");
});

test("the focus and the place stay when photos come and go", async () => {
    await show(library(3, 40));
    list().focus();
    await grid().moveTo(47);
    const at = () => $('[data-media-id="' + active() + '"]').getBoundingClientRect().top;
    const id = active(), top = at();
    data.list[0].ids.push(...Array.from({ length: 30 }, (_, n) => data.list[0].id + "." + (100 + n)));
    data.list[1].ids = data.list[1].ids.filter((one) => !one.endsWith(".35"));
    await grid().refresh();
    await settled();
    assert.equal(active(), id);
    assert.ok(Math.abs(at() - top) < 2, at() + " and was at " + top);
    assert.equal(document.activeElement, list());
    // it is gone itself: the one after it has the focus, and it leaves the selection
    const next = grid().itemAt(grid().indexOf(id) + 1).id;
    press(list(), "x");
    await settled();
    assert.deepEqual(vm.selected, [id]);
    data.list[1].ids = data.list[1].ids.filter((one) => one !== id);
    await grid().refresh({ removed: [id] });
    await settled();
    assert.equal(active(), next);
    assert.deepEqual(vm.selected, []);
});

test("a picture that is busy is asked for again, with nothing broken shown, and not once it has gone", async () => {
    harness.allowProblems();
    const ask = window.fetch, asked = [];
    const answers = [503, 503, 200];
    window.fetch = async (url, options) => {
        asked.push(url);
        const status = url.includes("busy") ? answers.shift() : 503;
        if (status === 200) return new Response(await (await ask(PIXEL)).blob(), { status });
        return new Response("", { status, headers: { "Retry-After": url.includes("busy") ? "0" : "0.05" } });
    };
    try {
        const states = [];
        const img = await new Promise((resolve, reject) => { views.pictures.load("/media-busy.jpg", { done: resolve, fail: reject }); states.push(document.images.length); });
        assert.ok(img.naturalWidth > 0);
        assert.equal(asked.length, 3);
        asked.length = 0;
        const gone = views.pictures.load("/media-gone.jpg", { done() { assert.fail("shown"); }, fail() { assert.fail("failed"); } });
        await until(() => asked.length, "the first answer");
        gone.stop();
        const count = asked.length;
        await new Promise((resolve) => setTimeout(resolve, 120));
        assert.equal(asked.length, count);
        assert.equal(views.pictures.waiting.size + views.pictures.running.size, 0);
    } finally { window.fetch = ask; }
});

test("rows are of one height, days of a few photos share one, and the store's placeholder is painted", async () => {
    const photos = (...counts) => counts.flatMap((count, at) => Array.from({ length: count }, (none, n) => ({ id: at + "." + n, width: n % 3 ? 4 : 3, height: n % 3 ? 3 : 4, day: "2026-07-0" + (9 - at) })));
    const look = { width: 800, gap: 4, columns: 0, target: 200, dayHeight: 30, dayGap: 20 };
    const { rows } = views.rowsOf(photos(7, 1, 1, 3), look);
    const lines = rows.filter((row) => row.boxes), end = (row) => { const box = row.boxes[row.boxes.length - 1]; return Math.round(box[0] + box[1]); };
    assert.equal(end(lines[0]), 800);
    assert.ok(lines.every((row) => row.height > 140 && row.height < 260 && end(row) <= 800));
    assert.deepEqual(rows.map((row) => (row.days ? row.days.map((one) => one.day.slice(-2)).join() : row.to - row.from)), ["09", 4, 3, "08,07", 2, "06", 3]);
    // three to a row, where a day of one and one of two share it
    assert.deepEqual(views.rowsOf(photos(4, 1, 2, 1), Object.assign({}, look, { width: 390, columns: 3 })).rows.filter((row) => row.boxes).map((row) => row.to - row.from), [3, 1, 3, 1]);
    // the day that the part before it ended with is not named again
    assert.equal(views.rowsOf(photos(2), look, "2026-07-09").rows[0].days, undefined);
    const img = new Image();
    img.src = views.placeholder("2x1-f000c8");
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.getContext("2d").drawImage(img, 0, 0);
    assert.deepEqual(Array.from(canvas.getContext("2d").getImageData(0, 0, 2, 1).data), [255, 0, 0, 255, 0, 204, 136, 255]);
    assert.equal(views.placeholder("4x3-abc"), "");
});
