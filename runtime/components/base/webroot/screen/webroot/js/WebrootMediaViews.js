/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Many pictures in a page, and one of them large (docs/ui/Qvt-Client.md, Media grid and viewer):
 *
 *   - m-media-grid: photos in rows of one height by day and month, or covers in equal cells, of any number: the page gives
 *     functions for the groups with their counts and for the items of a group, and only the rows near the view are in the page;
 *   - m-media-viewer: one photo or video on a dark ground, with the ones beside it from a function.
 *
 * WebrootVue.qvt.js loads this file, and css/WebrootMediaViews.css, when the first of them is drawn. The components are render
 * functions, so they need no template compiler. The rest of moqui.mediaViews is what they share: placeholder(text), pictures (the
 * loading of pictures: how many at once, nearest first, and again when the server is busy) and the layout as pure functions, which
 * test/client/pages/WebrootMediaViews.page.js checks with the components.
 *
 * An item, of which only id is needed:
 *   { id, width, height,            of the picture, upright
 *     day,                          "2026-07-04", for the day's heading and the label
 *     label, title, line,           for a screen reader; the two lines under a cover
 *     kind,                         "video", or nothing for a picture
 *     duration, isFavorite, isMotion,
 *     placeholder,                  "4x3-" and three hex digits a cell (docs/interfaces/Media-Helper.md, Derived pictures)
 *     pictures: { 320: url, ... },  by the longest side
 *     original, video, motion, download, problem }   for the viewer
 */
(function (root) {
    "use strict";

    const moqui = root.moqui || (root.moqui = {});
    const views = moqui.mediaViews = {};
    const L = (text, values) => moqui.t(text, values);
    const h = (...args) => root.Vue.h(...args);
    const part = (name) => root.Vue.resolveComponent(name);
    const icon = (name, className) => h("i", { class: ["q-icon material-symbols-outlined", className], "aria-hidden": "true" }, name);
    const clamp = (value, low, high) => Math.max(low, Math.min(high, value));
    const isRtl = (el) => !!el && root.getComputedStyle(el).direction === "rtl";
    const inField = (el) => !!el && !!el.closest && !!el.closest("input, textarea, select, [contenteditable='true'], .q-menu, .q-slider");

    // The style sheet, before the first of them measures itself
    let styled = null;
    views.ready = () => styled || (styled = new Promise((resolve) => {
        moqui.loadStylesheet("/css/WebrootMediaViews.css");
        const link = Array.from(root.document.querySelectorAll("link[href]")).find((one) => one.getAttribute("href").includes("/css/WebrootMediaViews.css"));
        if (!link || link.sheet) { resolve(views); return; }
        ["load", "error"].forEach((type) => link.addEventListener(type, () => resolve(views), { once: true }));
        root.setTimeout(() => resolve(views), 3000);
    }));

    // ---- words ----

    // a day ("2026-07-04") or a month ("2026-07") in the page's language
    const formatters = {};
    const dayText = (day, options) => {
        const at = /^(\d{4})-(\d\d)(?:-(\d\d))?$/.exec(day || "");
        if (!at) return day || "";
        const locale = String((moqui.config && moqui.config.locale) || root.document.documentElement.lang || "en-US").replace(/_/g, "-");
        const key = locale + JSON.stringify(options);
        if (!formatters[key]) {
            const all = Object.assign({ timeZone: "UTC" }, options);
            try { formatters[key] = new Intl.DateTimeFormat(locale, all); } catch (err) { formatters[key] = new Intl.DateTimeFormat("en-US", all); }
        }
        return formatters[key].format(new Date(Date.UTC(Number(at[1]), Number(at[2]) - 1, Number(at[3] || 1))));
    };
    views.labelOf = (item) => {
        if (!item) return "";
        if (item.label || item.title) return item.label || [item.title, item.line].filter(Boolean).join(", ");
        const what = item.kind === "video" ? L("Video") : L("Photo");
        return item.day ? what + ", " + dayText(item.day, { year: "numeric", month: "long", day: "numeric" }) : what;
    };
    const durationText = (seconds) => {
        const all = Math.round(Number(seconds) || 0);
        const two = (value) => String(value).padStart(2, "0");
        return all >= 3600 ? Math.floor(all / 3600) + ":" + two(Math.floor(all / 60) % 60) + ":" + two(all % 60) : Math.floor(all / 60) + ":" + two(all % 60);
    };

    // ---- pictures ----

    // The store's placeholder as the address of a tiny picture, which the browser smooths as it stretches it; empty for none
    const placeholders = new Map();
    views.placeholder = (text) => {
        if (placeholders.has(text)) return placeholders.get(text);
        const parts = /^(\d{1,2})x(\d{1,2})-([0-9a-f]+)$/i.exec(text || "");
        const width = parts ? Number(parts[1]) : 0, height = parts ? Number(parts[2]) : 0;
        let url = "";
        if (width && height && width <= 16 && height <= 16 && parts[3].length === width * height * 3) {
            const canvas = root.document.createElement("canvas");
            canvas.width = width;
            canvas.height = height;
            const context = canvas.getContext("2d");
            const cells = context.createImageData(width, height);
            for (let i = 0; i < width * height; i++) {
                for (let c = 0; c < 3; c++) cells.data[i * 4 + c] = parseInt(parts[3][i * 3 + c], 16) * 17;
                cells.data[i * 4 + 3] = 255;
            }
            context.putImageData(cells, 0, 0);
            url = canvas.toDataURL();
        }
        if (placeholders.size > 3000) placeholders.delete(placeholders.keys().next().value);
        placeholders.set(text, url);
        return url;
    };

    // An address of an item as it is, when it is one of this site, http(s), blob: or data:, else empty
    views.addressOf = (url) => {
        if (!url) return "";
        try {
            const at = new URL(url, root.location.href), here = root.location;
            return ["http:", "https:", "blob:", "data:"].includes(at.protocol) || (at.protocol === here.protocol && at.host === here.host) ? url : "";
        } catch (err) { return ""; }
    };

    // The address of the smallest picture that is large enough for a longest side of `need` pixels of the screen, else the largest
    views.pictureFor = (item, need) => {
        const sizes = Object.keys((item && item.pictures) || {}).map(Number).filter((size) => size > 0 && views.addressOf(item.pictures[size])).sort((a, b) => a - b);
        const size = sizes.find((one) => one >= need * 0.8) || sizes[sizes.length - 1];
        return size ? { size, url: item.pictures[size] } : null;
    };

    // Pictures are loaded a few at a time, by rank (the lowest first), so that what has scrolled away before its turn is never asked
    // for. The element loads it; only when that fails is the address asked by a request, whose status says why: 503 and 429 are tried
    // again after their Retry-After. No failure is ever shown as the browser's broken picture.
    const pictures = views.pictures = {
        AT_ONCE: 12,
        // while the server says it is busy, which it does when over some six wait for new pictures
        AT_ONCE_BUSY: 4,
        BUSY_MS: 10000,
        TRIES: 6,
        RETRY_MS: 2000,
        waiting: new Set(),
        running: new Set(),
        busyUntil: 0,
        // the grid sets it while its rows only pass by
        isHeld: false,
        timer: 0,
        // done(img) or fail(reason): busy, network, missing or unreadable. Answers the job, whose stop() ends it
        load(url, { rank, done, fail }) {
            const job = { url, rank: rank || (() => 0), done, fail, tries: 0, img: null, control: null, timer: 0, over: false };
            job.stop = () => {
                if (job.over) return;
                job.over = true;
                root.clearTimeout(job.timer);
                if (job.img) { job.img.onload = job.img.onerror = null; job.img.removeAttribute("src"); }
                if (job.control) job.control.abort();
                pictures.waiting.delete(job);
                pictures.running.delete(job);
                pictures.soon();
            };
            pictures.waiting.add(job);
            pictures.soon();
            return job;
        },
        // once those of this moment are all there, so that their ranks count
        soon() { if (!pictures.timer) pictures.timer = root.setTimeout(() => { pictures.timer = 0; pictures.pump(); }, 0); },
        pump() {
            if (pictures.isHeld) return;
            const most = Date.now() < pictures.busyUntil ? pictures.AT_ONCE_BUSY : pictures.AT_ONCE;
            while (pictures.running.size < most && pictures.waiting.size) {
                let next = null, least = Infinity;
                pictures.waiting.forEach((job) => { const rank = job.rank(); if (next === null || rank < least) { next = job; least = rank; } });
                pictures.waiting.delete(next);
                pictures.running.add(next);
                if (next.tries) pictures.ask(next); else pictures.show(next, next.url, () => pictures.ask(next));
            }
        },
        end(job, call, value) {
            if (job.over) return;
            job.over = true;
            pictures.running.delete(job);
            pictures.soon();
            if (call) call(value);
        },
        show(job, src, failed) {
            const img = job.img = new root.Image();
            img.decoding = "async";
            img.alt = "";
            img.draggable = false;
            img.onload = () => { img.onload = img.onerror = null; pictures.end(job, job.done, img); };
            img.onerror = () => { img.onload = img.onerror = null; job.img = null; failed(); };
            img.src = src;
        },
        async ask(job) {
            if (/^(data|blob):/.test(job.url) || moqui.isOtherSite(job.url)) { pictures.end(job, job.fail, "unreadable"); return; }
            const control = job.control = new root.AbortController();
            let answer = null, blob = null;
            try {
                answer = await root.fetch(job.url, { signal: control.signal, credentials: "same-origin" });
                if (answer.ok) blob = await answer.blob(); else if (answer.body) answer.body.cancel().catch(() => {});
            } catch (err) { answer = null; }
            if (job.over) return;
            job.control = null;
            if (blob) {
                const src = root.URL.createObjectURL(blob);
                const done = job.done;
                job.done = (img) => { root.URL.revokeObjectURL(src); done(img); };
                pictures.show(job, src, () => { root.URL.revokeObjectURL(src); pictures.end(job, job.fail, "unreadable"); });
                return;
            }
            const isBusy = !!answer && (answer.status === 503 || answer.status === 429);
            if (answer && !isBusy) { pictures.end(job, job.fail, answer.status === 415 ? "unreadable" : "missing"); return; }
            if (isBusy) pictures.busyUntil = Date.now() + pictures.BUSY_MS;
            job.tries++;
            if (job.tries >= pictures.TRIES) { pictures.end(job, job.fail, isBusy ? "busy" : "network"); return; }
            pictures.running.delete(job);
            pictures.soon();
            const header = isBusy ? Number(answer.headers.get("Retry-After")) : NaN;
            const wait = (header >= 0 && answer.headers.get("Retry-After") ? Math.min(30, header) * 1000 : pictures.RETRY_MS * job.tries);
            // not all at the same moment again
            job.timer = root.setTimeout(() => { pictures.waiting.add(job); pictures.soon(); }, wait * (1 + Math.random() * 0.3));
        }
    };

    // One picture over its placeholder. When src changes, what is shown stays until the new one is there.
    const Picture = {
        name: "mMediaPicture",
        props: { src: String, placeholder: String, rank: Function, at: Number },
        emits: ["loaded", "failed"],
        watch: { src() { this.take(); } },
        created() { this.job = null; this.img = null; },
        mounted() { this.take(); },
        beforeUnmount() { if (this.job) this.job.stop(); },
        methods: {
            take() {
                if (this.job) this.job.stop();
                this.job = null;
                if (!this.src) { if (this.img) { this.img.remove(); this.img = null; } return; }
                const asked = Date.now();
                this.job = pictures.load(this.src, {
                    rank: () => (this.rank ? this.rank(this.at) : 0),
                    done: (img) => {
                        this.job = null;
                        const before = this.img;
                        this.img = img;
                        // one from the browser's cache is simply there
                        img.className = "m-media-img" + (Date.now() - asked > 120 ? " m-media-img--new" : "");
                        this.$el.appendChild(img);
                        if (before) root.setTimeout(() => before.remove(), 250);
                        this.$emit("loaded", img);
                    },
                    fail: (reason) => { this.job = null; this.$emit("failed", reason); }
                });
            }
        },
        render() {
            const paint = views.placeholder(this.placeholder);
            return h("span", { class: "m-media-picture", style: paint ? { backgroundImage: "url(" + paint + ")" } : null });
        }
    };

    // ---- the layout, pure ----

    // The rows of items (part of one group) for look: { width, gap, columns (0: rows of one height, as wide as the pictures are),
    // target (their height), dayHeight, dayGap }, after an item of dayBefore. A row is { top, height, from, to, boxes: [[start, width], ...] },
    // or { top, height, days: [{ day, start, width }, ...] } for the line above one. Days of a few photos share a row, each with its
    // day above it; a day of more than a row begins its own.
    const DAY_LEAST = 100;
    const ratioOf = (item) => clamp(Number(item && item.width) / Number(item && item.height) || 1, 0.4, 3.5);
    views.rowsOf = (items, look, dayBefore) => {
        const rows = [], dayOf = (at) => (items[at] && items[at].day) || "";
        const cell = look.columns ? (look.width - look.gap * (look.columns - 1)) / look.columns : 0, height = cell || look.target;
        const widthOf = (at) => cell || ratioOf(items[at]) * look.target;
        let top = 0, line = [], used = 0;
        const add = (from, to, high, boxes) => { rows.push({ top, height: high, from, to, boxes }); top += high + look.gap; };
        const addDays = (days) => {
            const named = days.filter((one) => one.day && !(one.from === 0 && one.day === dayBefore));
            if (named.length) { rows.push({ top, height: look.dayHeight, days: named.map(({ day, start, width }) => ({ day, start, width })) }); top += look.dayHeight; }
        };
        const flush = () => {
            if (!line.length) return;
            // the last one's day may take what is left
            line[line.length - 1].width = look.width - line[line.length - 1].start;
            addDays(line);
            add(line[0].from, line[line.length - 1].to, height, line.flatMap((one) => one.boxes));
            line = [];
            used = 0;
        };
        for (let from = 0, to = 0; from < items.length; from = to) {
            const day = dayOf(from), boxes = [];
            let width = 0;
            while (to < items.length && dayOf(to) === day) { const wide = widthOf(to); if (width <= look.width) boxes.push([width, wide]); width += wide + look.gap; to++; }
            width -= look.gap;
            if (width <= look.width + 0.5) {
                const between = cell ? look.gap : look.dayGap, least = cell || !day ? width : Math.max(width, DAY_LEAST);
                if (line.length && used + between + least > look.width + 0.5) flush();
                const start = line.length ? used + between : 0;
                line.push({ day, from, to, start, width: least, boxes: boxes.map((box) => [start + box[0], box[1]]) });
                used = start + least;
                continue;
            }
            flush();
            addDays([{ day, from, start: 0, width: look.width }]);
            for (let at = from; at < to;) {
                let end = at, sum = 0, high = Infinity, before = Infinity;
                if (cell) { end = Math.min(to, at + look.columns); high = cell; } else {
                    while (end < to && high > look.target) { before = high; sum += ratioOf(items[end++]); high = (look.width - look.gap * (end - at - 1)) / sum; }
                    // one less, when that comes nearer to the height wanted
                    if (high < look.target && end - at > 1 && before - look.target < look.target - high) { end--; high = before; }
                    // the last row of a day is not stretched
                    if (end === to && high > look.target) high = look.target;
                }
                let start = 0;
                add(at, end, high, items.slice(at, end).map((item) => { const wide = cell || ratioOf(item) * high, box = [start, wide]; start += wide + look.gap; return box; }));
                at = end;
            }
        }
        flush();
        return { rows, height: top };
    };
    // the last of a sorted list whose value is at most `most`, or 0
    const lastAt = (list, most, valueOf) => {
        let low = 0, high = list.length - 1;
        while (low < high) { const middle = (low + high + 1) >> 1; if (valueOf(list[middle]) <= most) low = middle; else high = middle - 1; }
        return low;
    };

    // ---- m-media-grid ----

    const PAGE = 500;
    // pages kept with their items: some 15,000. The others are asked for again when they come near
    const KEEP = 30;
    const TARGETS = [96, 140, 200, 280, 400];
    const COLUMNS = [6, 4, 3, 2, 1], COLUMNS_LARGE_TEXT = [4, 3, 2, 2, 1];
    const COVERS = [100, 130, 170, 220, 300];
    const HOLD_MS = 450;
    let grids = 0;

    const Grid = {
        name: "mMediaGrid",
        props: {
            // () => [{ id, count, label, year, version }], or its promise. An id such as 2026-07 needs no label and no year. A group
            // whose version (any text) and count are as before is not asked again at a refresh.
            groups: { type: Function, required: true },
            // (group, { from, count, signal }) => the items of the group from `from` on, at most count, or their promise
            items: { type: Function, required: true },
            // another value starts over: what the functions read by, such as the filters as text
            sourceKey: [String, Number],
            // photos, or covers
            kind: { type: String, default: "photos" },
            // of covers: the picture's width by its height, whether it is cut to it (cover) or shown whole (contain), and the height of the
            // card's text in lines
            ratio: { type: Number, default: 1 },
            // where a cover has no picture
            coverIcon: { type: String, default: "album" },
            fit: { type: String, default: "cover" },
            lines: { type: Number, default: 2 },
            // v-model:selected, the ids; v-model:size, -2 (small) to 2
            selected: Array,
            selectable: { type: Boolean, default: true },
            size: { type: Number, default: 0 },
            label: String,
            // a CSS height; without one, down to the end of the page
            height: String,
            minHeight: { type: Number, default: 320 }
        },
        emits: ["open", "favorite", "update:selected", "update:size", "selecting", "loaded"],
        data() { return { tick: 0, state: "loading", month: 0, selecting: 0, own: "", isMoving: false }; },
        watch: {
            sourceKey() { this.startOver(); },
            selected(ids) { if (root.Vue.toRaw(ids) !== this.given) this.takeSelected(ids); },
            size() { this.resize(true); },
            kind() { this.resize(); }, ratio() { this.resize(); }, lines() { this.resize(); }
        },
        created() {
            this.uid = "m-media-" + (++grids);
            this.m = this.modelOf([]);
            this.chosen = new Set(this.selected || []);
            this.given = this.selected || null;
            this.look = null;
            this.active = null;
            // the item a range starts from: { id, group, index (where it was, to look there first), isOn }
            this.anchor = null;
            this.rangeBase = null;
            // the groups of the selected ones
            this.homes = new Map();
            this.known = new Map();
            this.cells = new Map();
            this.learned = 0;
            this.moves = this.ranges = this.refreshes = 0;
            this.rangeDone = null;
            this.shown = { from: 0, to: 0 };
            this.rankOf = (at) => Math.abs((at || 0) - this.middle);
            this.middle = 0;
        },
        mounted() {
            this.offs = [];
            const on = (el, type, call, options) => { el.addEventListener(type, call, options); this.offs.push(() => el.removeEventListener(type, call, options)); };
            const scroller = this.$refs.scroller;
            on(scroller, "scroll", () => this.onScroll(), { passive: true });
            on(scroller, "touchstart", (event) => this.onPinch(event), { passive: true });
            on(scroller, "touchmove", (event) => this.onPinch(event), { passive: true });
            on(root, "resize", () => this.fill());
            on(root, "online", () => { this.pagesOf(this.m).forEach((page) => { page.isFailed = false; }); this.tick++; this.settle(); });
            if (!this.height && moqui.observeContent) { const seen = moqui.observeContent(this.$el, () => this.fill()); this.offs.push(() => { if (seen && seen.disconnect) seen.disconnect(); }); }
            this.sized = new root.ResizeObserver(() => this.resize());
            this.sized.observe(scroller);
            this.sized.observe(this.$refs.head);
            this.offs.push(() => this.sized.disconnect());
            if (moqui.back && moqui.back.track) this.offs.push(moqui.back.track(this, () => this.tick >= 0 && this.chosen.size > 0, () => this.clearSelection()));
            this.fill();
            this.resize();
            this.refresh();
        },
        beforeUnmount() {
            this.gone = true;
            this.offs.forEach((off) => off());
            root.cancelAnimationFrame(this.frame);
            [this.settleTimer, this.idleTimer, this.holdTimer, this.staleTimer].forEach((timer) => root.clearTimeout(timer));
            this.moves++; this.refreshes++;
            this.stopRange();
            this.pagesOf(this.m).forEach((page) => this.drop(page));
            pictures.isHeld = false;
        },
        methods: {
            // ---- the model: groups with pages of PAGE items, asked for one by one ----
            modelOf(given) {
                const model = { groups: [], total: 0, height: 0, where: new Map() };
                given.forEach((one) => {
                    const count = Math.max(0, Math.floor(Number(one.count) || 0));
                    if (!count) return;
                    const isMonth = /^\d{4}-\d\d$/.test(one.id);
                    const group = { given: one, id: String(one.id), count, start: model.total, pages: [], top: 0, height: 0,
                        label: one.label || (isMonth ? dayText(one.id, { year: "numeric", month: "long" }) : ""), year: one.year || (isMonth ? one.id.slice(0, 4) : "") };
                    for (let from = 0; from < count; from += PAGE) group.pages.push({ group, from, count: Math.min(PAGE, count - from), items: null, top: 0, height: 0, rows: null, used: 0 });
                    model.groups.push(group);
                    model.total += count;
                });
                return model;
            },
            pagesOf(model) { return model.groups.flatMap((group) => group.pages); },
            groupAt(index, model) { const groups = (model || this.m).groups; return groups[lastAt(groups, index, (group) => group.start)]; },
            pageAt(index, model) { const group = this.groupAt(index, model); return group ? group.pages[Math.floor((index - group.start) / PAGE)] : null; },
            itemAt(index) { const page = index >= 0 && index < this.m.total ? this.pageAt(index) : null; return page && page.items ? page.items[index - page.group.start - page.from] || null : null; },
            indexIn(model, id) { const at = model.where.get(id); return at ? at[0].group.start + at[0].from + at[1] : -1; },
            // where an item is: a loaded one, or one given out before (the viewer's), whose page may be gone by now
            indexOf(item) {
                const id = item && typeof item === "object" ? item.id : item;
                const index = this.indexIn(this.m, id);
                return index >= 0 ? index : this.known.has(id) ? this.known.get(id) : -1;
            },
            put(model, page, list) {
                page.items = Array.from(list || []).slice(0, page.count);
                page.items.forEach((item, at) => { if (item) model.where.set(item.id, [page, at]); });
            },
            drop(page) {
                if (page.control) page.control.abort();
                page.control = page.asked = null;
                if (page.items) page.items.forEach((item) => { const at = item && this.m.where.get(item.id); if (at && at[0] === page) this.m.where.delete(item.id); });
                page.items = page.rows = null;
            },
            async fetchPage(page, signal) {
                const list = await this.items(page.group.given, { from: page.from, count: page.count, signal });
                if (!Array.isArray(list)) throw new Error("m-media-grid: items gave no list");
                return list;
            },
            // the page with its items; the promise of one under way is shared
            loadPage(page) {
                page.used = Date.now();
                if (page.items) return Promise.resolve(page);
                if (page.asked) return page.asked;
                const control = page.control = new root.AbortController();
                page.isFailed = false;
                const asked = page.asked = this.fetchPage(page, control.signal).then((list) => {
                    if (this.gone || page.asked !== asked) return page;
                    page.asked = page.control = null;
                    this.put(this.m, page, list);
                    // fewer than were counted: the count is old
                    if (page.items.length < page.count) this.staleSoon();
                    this.unselect(this.lost());
                    this.forgetFar();
                    this.arrange();
                    return page;
                }, (err) => {
                    if (page.asked === asked) { page.asked = page.control = null; page.isFailed = !control.signal.aborted; if (page.isFailed) { console.warn("m-media-grid: items did not load", err); this.tick++; } }
                    throw err;
                });
                asked.catch(() => {});
                return asked;
            },
            forgetFar() {
                const loaded = this.pagesOf(this.m).filter((page) => page.items);
                if (loaded.length <= KEEP) return;
                loaded.sort((a, b) => a.used - b.used).slice(0, loaded.length - KEEP).forEach((page) => { if (Date.now() - page.used > 1000 && !this.isNear(page)) this.drop(page); });
            },
            staleSoon() {
                if (this.staleTimer || Date.now() - (this.staleAt || 0) < 10000) return;
                this.staleAt = Date.now();
                this.staleTimer = root.setTimeout(() => { this.staleTimer = 0; this.refresh(); }, 500);
            },

            // ---- the layout ----
            measure() {
                const scroller = this.$refs.scroller;
                const style = root.getComputedStyle(scroller);
                const width = scroller.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
                // the words of the grid are 13px as they come
                const text = parseFloat(style.fontSize) / 13 || 1;
                const isLarge = text >= 1.3, isNarrow = width < 600, isCovers = this.kind === "covers";
                const step = clamp(Math.round(this.size), -2, 2) + 2;
                const gap = isCovers ? (isNarrow ? 10 : 16) : (isNarrow ? 2 : 4);
                let columns = isNarrow ? (isLarge ? COLUMNS_LARGE_TEXT : COLUMNS)[step] : 0;
                if (isCovers && !columns) columns = Math.max(2, Math.floor((width + gap) / (COVERS[step] * (isLarge ? 1.25 : 1) + gap)));
                const cell = columns ? (width - gap * (columns - 1)) / columns : 0;
                const look = { width, gap, columns, isNarrow, isCovers, target: TARGETS[step], dayHeight: Math.round(30 * text), dayGap: 20, headHeight: Math.round(44 * text),
                    picture: isCovers ? cell / (this.ratio || 1) : 0, cell, view: scroller.clientHeight, text, isRtl: style.direction === "rtl" };
                look.row = look.picture + (isCovers ? Math.round(this.lines * 20 * text) + (this.lines ? 6 : 0) : 0);
                look.key = [width, columns, look.target, look.row, text].join();
                return look;
            },
            fill() {
                if (this.height || !this.$el) return;
                const height = moqui.contentHeight ? moqui.contentHeight(this.$el, this.minHeight) : Math.max(this.minHeight, root.innerHeight - this.$el.getBoundingClientRect().top);
                this.own = Math.round(height) + "px";
            },
            resize(fromMiddle) {
                if (this.gone || !this.$refs.scroller) return;
                const look = this.measure();
                const same = this.look && this.look.key === look.key;
                const anchor = same ? null : this.anchorOf(fromMiddle ? 0.5 : 0);
                const wasAt = this.offset;
                this.look = look;
                this.offset = this.$refs.head.offsetHeight;
                if (same && wasAt === this.offset) { this.settle(); return; }
                if (!same) this.learned = 0;
                this.place(this.m);
                this.goBack(anchor);
            },
            place(model) {
                const look = this.look;
                if (!look || look.width <= 0) return;
                let top = 0;
                model.groups.forEach((group) => {
                    group.top = top;
                    group.head = group.label ? look.headHeight : (top ? look.gap : 0);
                    let within = group.head;
                    if (look.isCovers) {
                        group.rowCount = Math.ceil(group.count / look.columns);
                        within += group.rowCount * (look.row + look.gap);
                    } else group.pages.forEach((page, at) => {
                        const before = at ? group.pages[at - 1].items : null;
                        const dayBefore = before && before.length ? (before[before.length - 1] || {}).day || "" : "";
                        const key = look.key + "|" + dayBefore;
                        if (page.items && (!page.rows || page.key !== key)) {
                            const made = views.rowsOf(page.items, look, dayBefore);
                            page.rows = made.rows;
                            page.lines = made.rows.filter((row) => row.boxes);
                            page.height = made.height;
                            page.key = key;
                            page.lookKey = look.key;
                            // what an item takes here, for the pages that are not there yet
                            this.learned = this.learned ? this.learned * 0.7 + 0.3 * made.height / page.count : made.height / page.count;
                        } else if (!page.items && page.lookKey !== look.key) page.height = page.count * (this.learned || this.guess(look));
                        page.top = within;
                        within += page.height;
                    });
                    group.height = within;
                    top += within;
                });
                model.height = top;
            },
            // the height an item takes before any is known: of pictures of 4 by 3, some eight a day
            guess(look) {
                const perRow = look.columns || Math.max(1, look.width / (look.target * 1.33 + look.gap));
                const row = (look.columns ? look.cell : look.target) + look.gap;
                return (Math.ceil(8 / perRow) * row + look.dayHeight) / 8;
            },
            // lays out again, with what is at the top of the view kept there
            arrange() {
                const anchor = this.anchorOf(0);
                this.place(this.m);
                this.goBack(anchor);
            },
            // the item at a share of the view, and how far its top is from the view's
            anchorOf(share) {
                const top = this.top();
                if (!this.look || !this.m.total || (top <= 0 && !share)) return null;
                const index = this.pointIndex(0, top + this.look.view * share);
                const box = this.boxOf(index);
                return { index, by: box.top - top, within: share ? box.height / 2 : 0, id: (this.itemAt(index) || {}).id };
            },
            goBack(anchor) {
                if (this.gone) return;
                const list = this.$refs.list;
                if (list) list.style.height = this.m.height + "px";
                if (anchor) {
                    const box = this.boxOf(clamp(anchor.index, 0, Math.max(0, this.m.total - 1)));
                    const top = box.top - anchor.by + (anchor.within ? box.height / 2 - anchor.within : 0);
                    if (Math.abs(top - this.top()) >= 1) this.$refs.scroller.scrollTop = top + this.offset;
                }
                this.tick++;
                this.settle();
            },
            top() { return this.$refs.scroller ? this.$refs.scroller.scrollTop - (this.offset || 0) : 0; },
            isNear(page) {
                const top = page.group.top + page.top, view = this.look ? this.look.view : 0;
                if (this.look && this.look.isCovers) {
                    const rowOf = (at) => page.group.top + page.group.head + Math.floor(at / this.look.columns) * (this.look.row + this.look.gap);
                    return rowOf(page.from) < this.top() + view * 2.5 && rowOf(page.from + page.count) + this.look.row > this.top() - view * 1.5;
                }
                return top < this.top() + view * 2.5 && top + page.height > this.top() - view * 1.5;
            },
            // the row of an item: { top, height, from, to (indexes of all), boxes }, or null while its page is not there
            rowOf(index) {
                const group = this.groupAt(index), look = this.look;
                if (!group || !look) return null;
                const at = index - group.start;
                if (look.isCovers) return this.coverRow(group, Math.floor(at / look.columns));
                const page = group.pages[Math.floor(at / PAGE)];
                if (!page.rows || !page.lines.length) return null;
                const lines = page.lines;
                return this.wholeRow(page, lines[lastAt(lines, at - page.from, (row) => row.from)]);
            },
            wholeRow(page, row) {
                const start = page.group.start + page.from;
                return { top: page.group.top + page.top + row.top, height: row.height, from: start + row.from, to: start + row.to, boxes: row.boxes };
            },
            coverRow(group, n) {
                const look = this.look;
                const from = n * look.columns, to = Math.min(group.count, from + look.columns);
                if (n < 0 || from >= group.count) return null;
                const boxes = [];
                for (let i = from; i < to; i++) boxes.push([(i - from) * (look.cell + look.gap), look.cell]);
                return { top: group.top + group.head + n * (look.row + look.gap), height: look.row, from: group.start + from, to: group.start + to, boxes };
            },
            boxOf(index) {
                const row = this.rowOf(index);
                if (row) { const box = row.boxes[index - row.from] || [0, 0]; return { top: row.top, height: row.height, start: box[0], width: box[1], row }; }
                const page = this.pageAt(index);
                if (!page) return { top: 0, height: 0, start: 0, width: 0, row: null };
                const share = (index - page.group.start - page.from) / page.count;
                return { top: page.group.top + page.top + page.height * share, height: 0, start: 0, width: 0, row: null };
            },
            // the item nearest to a point of the list
            pointIndex(start, y) {
                const groups = this.m.groups;
                if (!groups.length) return 0;
                const group = groups[lastAt(groups, y, (one) => one.top)];
                const within = y - group.top;
                let row = null;
                if (this.look.isCovers) row = this.coverRow(group, clamp(Math.floor((within - group.head) / (this.look.row + this.look.gap)), 0, group.rowCount - 1));
                else {
                    const page = group.pages[lastAt(group.pages, within, (one) => one.top)];
                    if (!page.rows || !page.rows.length) return group.start + page.from + clamp(Math.floor((within - page.top) / page.height * page.count), 0, page.count - 1);
                    let n = lastAt(page.rows, within - page.top, (one) => one.top);
                    if (!page.rows[n].boxes) n = page.rows[n + 1] ? n + 1 : n - 1;
                    row = page.rows[n] ? this.wholeRow(page, page.rows[n]) : null;
                }
                if (!row) return group.start;
                let at = row.boxes.findIndex((box) => start < box[0] + box[1] + this.look.gap / 2);
                if (at < 0) at = row.boxes.length - 1;
                return row.from + at;
            },

            // ---- the view ----
            onScroll() {
                if (this.frame) return;
                this.frame = root.requestAnimationFrame(() => {
                    this.frame = 0;
                    if (!this.look) return;
                    const now = root.performance.now(), top = this.top();
                    // over some six views a second, the rows only pass by: nothing is asked for them
                    const isFast = this.lastTop !== undefined && Math.abs(top - this.lastTop) > this.look.view * 6 * Math.max(0.016, Math.min(0.2, (now - this.lastTime) / 1000));
                    this.lastTop = top;
                    this.lastTime = now;
                    root.clearTimeout(this.settleTimer);
                    if (pictures.isHeld && !isFast) pictures.soon();
                    pictures.isHeld = isFast;
                    this.settleTimer = root.setTimeout(() => this.settle(), 120);
                    if (!this.isMoving) this.isMoving = true;
                    root.clearTimeout(this.idleTimer);
                    this.idleTimer = root.setTimeout(() => { this.isMoving = false; }, 1500);
                    this.see(isFast);
                });
            },
            settle() {
                if (this.gone) return;
                pictures.isHeld = false;
                pictures.soon();
                this.see(false);
            },
            see(isPassing) {
                const look = this.look;
                if (!look) return;
                const top = this.top();
                this.middle = top + look.view / 2;
                const from = top - look.view * 0.6, to = top + look.view * 1.6;
                // drawn again only when the view comes near what is not drawn yet
                if (from < this.shown.from - look.view * 0.3 || to > this.shown.to + look.view * 0.3 || this.shown.tick !== this.tick) {
                    this.shown = { from, to, tick: this.tick + 1 };
                    this.tick++;
                }
                const at = this.m.total ? this.m.groups.indexOf(this.groupAt(this.pointIndex(0, top + 1))) : 0;
                if (at !== this.month) this.month = Math.max(0, at);
                this.moveThumb();
                if (isPassing) return;
                this.m.groups.forEach((group) => {
                    if (group.top > top + look.view * 2.5 || group.top + group.height < top - look.view * 1.5) return;
                    group.pages.forEach((page) => { if (this.isNear(page)) { page.used = Date.now(); if (!page.items && !page.isFailed) this.loadPage(page).catch(() => {}); } });
                });
                // what was asked for and has scrolled away again
                this.pagesOf(this.m).forEach((page) => { if (page.control && !page.isWanted && !this.isNear(page)) { page.control.abort(); page.asked = page.control = null; } });
            },
            again(page) { page.isFailed = false; this.tick++; this.settle(); this.focus(); },

            // ---- fresh data ----
            startOver() {
                this.pagesOf(this.m).forEach((page) => this.drop(page));
                this.m = this.modelOf([]);
                this.active = null;
                this.known.clear();
                this.clearSelection();
                this.state = "loading";
                this.$refs.scroller.scrollTop = 0;
                return this.refresh();
            },
            // Reads the groups again, and of those that changed the items in view, then shows both at once: what is in view, the item
            // with the focus and the selection stay. removed: the ids of what is gone, which leave the selection. Of others that left it is said how many.
            async refresh(options) {
                const turn = ++this.refreshes;
                if (this.rangeDone) await this.rangeDone;
                let given;
                try { given = await this.groups(); if (!Array.isArray(given)) throw new Error("m-media-grid: groups gave no list"); } catch (err) {
                    if (turn !== this.refreshes) return false;
                    console.warn("m-media-grid: groups did not load", err);
                    if (!this.m.total) { this.state = "failed"; this.tick++; }
                    return false;
                }
                if (turn !== this.refreshes) return false;
                const old = this.m, model = this.modelOf(given);
                if (old.total) {
                    const before = new Map(old.groups.map((group) => [group.id, group]));
                    model.groups.forEach((group) => {
                        const was = before.get(group.id);
                        if (!was) return;
                        const isSame = group.given.version !== undefined && group.given.version === was.given.version && group.count === was.count;
                        group.pages.forEach((page, at) => {
                            const its = was.pages[at];
                            if (!its) return;
                            if (isSame && its.items) this.put(model, page, its.items);
                            page.height = its.height * page.count / its.count;
                            page.lookKey = its.lookKey;
                        });
                    });
                    // the pages that take the place of those in view, and of the one with the focus
                    const top = this.top();
                    const kept = [this.pointIndex(0, top), this.pointIndex(this.look.width, top + this.look.view)].concat(this.active ? [this.active.index] : []);
                    const wanted = new Set();
                    kept.forEach((index) => {
                        const was = this.groupAt(index), group = was && model.groups.find((one) => one.id === was.id);
                        if (!group) return;
                        [0, group.count - was.count].forEach((by) => wanted.add(group.pages[Math.floor(clamp(index - was.start + by, 0, group.count - 1) / PAGE)]));
                    });
                    try { await Promise.all(Array.from(wanted).filter((page) => !page.items).map((page) => this.fetchPage(page).then((list) => this.put(model, page, list)))); } catch (err) {
                        console.warn("m-media-grid: items did not load", err);
                        return false;
                    }
                    if (turn !== this.refreshes) return false;
                }
                this.swap(model, options && options.removed);
                return true;
            },
            swap(model, removed) {
                const old = this.m, top = this.top();
                // where the item of an old index is now, or the next one that is still there
                const follow = (index) => {
                    for (let by = 0; by < PAGE; by++) for (const at of by ? [index + by, index - by] : [index]) {
                        const item = this.itemAt(at), now = item ? this.indexIn(model, item.id) : -1;
                        if (now >= 0) return { index: now, was: at };
                    }
                    // nothing of it is known: at its place in its group, with what came put before it
                    const was = this.groupAt(index), group = was && model.groups.find((one) => one.id === was.id);
                    return { index: group ? group.start + clamp(index - was.start + group.count - was.count, 0, group.count - 1) : clamp(index, 0, Math.max(0, model.total - 1)), was: index };
                };
                const ofItem = (id, index) => { const now = this.indexIn(model, id); return now >= 0 ? now : follow(index).index; };
                let anchor = null;
                if (old.total && top > 0) { const now = follow(this.anchorOf(0).index); anchor = { index: now.index, by: this.boxOf(now.was).top - top }; }
                if (this.active) this.active.index = ofItem(this.active.id, this.active.index);
                Array.from(this.known).forEach(([id, index]) => this.known.set(id, ofItem(id, index)));
                this.pagesOf(old).forEach((page) => { if (page.control) page.control.abort(); page.asked = page.control = null; });
                this.m = model;
                if (this.active) this.active.id = (this.itemAt(this.active.index) || {}).id;
                const taken = new Set(removed || []), lost = this.lost().filter((id) => !taken.has(id));
                this.unselect((removed || []).concat(lost));
                // somebody else took them out: what is done next is not done with them
                if (lost.length) this.say(lost.length === 1 ? L("One of the chosen is not there any more, and is chosen no longer.") : L("{count} of the chosen are not there any more, and are chosen no longer.", { count: lost.length.toLocaleString() }));
                const isFirst = this.state !== "ready";
                this.state = "ready";
                this.place(model);
                this.goBack(anchor);
                if (isFirst) this.$nextTick(() => this.resize());
                this.$emit("loaded", { count: model.total, groups: model.groups.length });
            },
            // items that changed (a favorite, a title), with their id and the fields that are new
            update(list) {
                [].concat(list).forEach((item) => {
                    const at = this.m.where.get(item.id);
                    if (!at) return;
                    at[0].items[at[1]] = Object.assign({}, at[0].items[at[1]], item);
                    at[0].rows = null;
                });
                this.arrange();
            },

            // ---- the item with the focus ----
            idOf(item) { return this.uid + "-" + String(item.id).replace(/\s/g, "_"); },
            // scrolls no further than it has to
            reveal(index, toMiddle) {
                const box = this.boxOf(index), view = this.look.view, top = this.top();
                const above = this.look.isNarrow ? 8 : 12, isFirst = box.row && index - this.groupAt(index).start < box.row.to - box.row.from;
                const from = box.top - above - (isFirst ? this.groupAt(index).head + (this.look.isCovers ? 0 : this.look.dayHeight) : 0), to = box.top + box.height + above;
                let next = top;
                if (from < top || to > top + view) next = toMiddle ? box.top + box.height / 2 - view / 2 : from < top || to - from > view ? from : to - view;
                if (Math.abs(next - top) < 1) return;
                this.$refs.scroller.scrollTop = Math.max(0, next + (next <= 0 ? 0 : this.offset));
                this.settle();
            },
            // makes an item the active one, once its page is there; answers whether it is
            async moveTo(index, how) {
                if (!this.m.total) return false;
                const options = how || {}, turn = ++this.moves, before = this.active, model = this.m;
                const to = clamp(index, 0, this.m.total - 1);
                if (!this.itemAt(to)) {
                    this.reveal(to, true);
                    const page = this.pageAt(to);
                    page.isWanted = true;
                    try { await this.loadPage(page); } catch (err) { return false; } finally { page.isWanted = false; }
                    // other data meanwhile: another item is at that place
                    if (turn !== this.moves || this.gone || model !== this.m) return false;
                }
                const item = this.itemAt(to);
                if (!item) return false;
                this.active = { index: to, id: item.id };
                if (!options.keepLine) this.goal = null;
                if (options.isRange) this.range(before || this.active, this.active);
                this.tick++;
                this.reveal(to, options.toMiddle);
                return true;
            },
            focus() { if (this.$refs.list) this.$refs.list.focus({ preventScroll: true }); },
            // for a page that comes back to an item, as when the viewer is closed
            async focusItem(item) {
                const index = this.indexOf(item);
                this.focus();
                return index >= 0 ? this.moveTo(index, { toMiddle: true }) : false;
            },
            // tells where an item is that was never read here, as one that an address names: `at` places into a group. Then neighbor and
            // focusItem know it. Answers whether there is such a place, so ask once the groups are there (`loaded`)
            locate(item, groupId, at) {
                const group = this.m.groups.find((one) => one.id === groupId);
                if (!group || !(at >= 0 && at < group.count)) return false;
                if (this.indexOf(item) < 0) this.known.set(item.id, group.start + at);
                return true;
            },
            // the item `by` places after one (before it when negative), or null past the ends: for m-media-viewer
            async neighbor(item, by) {
                const index = this.indexOf(item);
                if (index < 0 || index + by < 0 || index + by >= this.m.total) return null;
                const page = this.pageAt(index + by);
                page.isWanted = true;
                try { await this.loadPage(page); } finally { page.isWanted = false; }
                const found = this.itemAt(this.indexOf(item) + by);
                if (found) this.known.set(found.id, this.indexOf(found));
                return found;
            },
            // the item in the row above or below, nearest to the middle of the one the keys started from
            async moveLine(by, isRange) {
                const box = this.boxOf(this.active.index);
                if (!box.row) return this.moveTo(this.active.index);
                if (this.goal === null || this.goal === undefined) this.goal = box.start + box.width / 2;
                const next = by > 0 ? box.row.to : box.row.from - 1;
                if (next < 0 || next >= this.m.total) return false;
                if (!this.itemAt(next)) {
                    const turn = ++this.moves, page = this.pageAt(next), model = this.m;
                    page.isWanted = true;
                    try { await this.loadPage(page); } catch (err) { return false; } finally { page.isWanted = false; }
                    if (turn !== this.moves || this.gone || model !== this.m) return false;
                }
                const row = this.rowOf(next);
                let least = Infinity, to = next;
                if (row) row.boxes.forEach((one, at) => { const off = Math.abs(one[0] + one[1] / 2 - this.goal); if (off < least) { least = off; to = row.from + at; } });
                return this.moveTo(to, { keepLine: true, isRange });
            },
            onFocus() {
                if (this.active || !this.m.total) return;
                this.moveTo(this.top() <= 0 ? 0 : this.pointIndex(0, this.top() + this.look.view * 0.2));
            },
            onKeydown(event) {
                if (event.defaultPrevented || event.altKey || event.isComposing || !this.m.total) return;
                const key = event.key.length === 1 ? event.key.toLowerCase() : event.key, isRange = event.shiftKey && this.selectable, isCommand = event.ctrlKey || event.metaKey;
                if (!this.active) { this.onFocus(); if (!this.active) return; }
                const at = this.active.index, aside = this.look.isRtl ? -1 : 1;
                const item = this.itemAt(at);
                let isUsed = true;
                if (isCommand && !["Home", "End", "a"].includes(key)) return;
                if (key === "ArrowRight") this.moveTo(at + aside, { isRange });
                else if (key === "ArrowLeft") this.moveTo(at - aside, { isRange });
                else if (key === "ArrowDown") this.moveLine(1, isRange);
                else if (key === "ArrowUp") this.moveLine(-1, isRange);
                else if (key === "Home") this.moveTo(0, { isRange });
                else if (key === "End") this.moveTo(this.m.total - 1, { isRange });
                else if (key === "PageDown" || key === "PageUp") {
                    const box = this.boxOf(at), by = (this.look.view * 0.9) * (key === "PageDown" ? 1 : -1);
                    this.moveTo(this.pointIndex(box.start + box.width / 2, clamp(box.top + box.height / 2 + by, 0, this.m.height - 1)), { isRange });
                } else if (isCommand && key === "a" && this.selectable) this.selectAll();
                else if (key === "Enter" && item) this.open(at);
                else if ((key === "x" || key === " ") && item && this.selectable) { if (isRange && this.anchor) this.range(this.active, this.active); else this.toggle(at); }
                else if (key === "f" && item) this.$emit("favorite", item);
                else if ((key === "+" || key === "=") && !isCommand) this.changeSize(1);
                else if (key === "-" && !isCommand) this.changeSize(-1);
                else if (key === "Escape" && (this.chosen.size || this.selecting)) this.clearSelection();
                else isUsed = false;
                if (isUsed) { event.preventDefault(); event.stopPropagation(); }
            },
            open(index) {
                const item = this.itemAt(index);
                if (!item) return;
                this.known.clear();
                this.known.set(item.id, index);
                this.$emit("open", item);
            },
            changeSize(by) { const next = clamp(this.size + by, -2, 2); if (next !== this.size) this.$emit("update:size", next); },

            // ---- the pointer ----
            indexOfEvent(event) { const cell = event.target.closest ? event.target.closest("[data-index]") : null; return cell ? Number(cell.dataset.index) : -1; },
            onClick(event) {
                const index = this.indexOfEvent(event), item = this.itemAt(index);
                if (this.isHeld) { this.isHeld = false; return; }
                // a control of the page's own card
                if (!item || (event.target.closest("a, button") && !event.target.closest(".m-media-check"))) return;
                const isRange = event.shiftKey && this.selectable;
                const before = this.active;
                this.active = { index, id: item.id };
                this.goal = null;
                this.tick++;
                if (isRange) { root.getSelection().removeAllRanges(); this.range(before || this.active, this.active); }
                else if (this.selectable && (this.chosen.size || event.ctrlKey || event.metaKey || event.target.closest(".m-media-check"))) this.toggle(index);
                else this.open(index);
            },
            // the focus goes to the list, whose active item is the one pressed; with shift no text is selected
            onMousedown(event) { if (event.shiftKey) event.preventDefault(); if (event.shiftKey) this.focus(); },
            // a finger that stays selects, and the click that follows is not one
            onPointerdown(event) {
                root.clearTimeout(this.holdTimer);
                this.isHeld = false;
                this.pointer = event.pointerType;
                const index = this.indexOfEvent(event);
                if (event.pointerType === "mouse" || !this.selectable || index < 0) return;
                this.holdFrom = [event.clientX, event.clientY];
                const id = (this.itemAt(index) || {}).id;
                this.holdTimer = root.setTimeout(() => {
                    // the one that was pressed, which may have moved on since
                    const now = this.indexIn(this.m, id);
                    if (now < 0) return;
                    this.isHeld = true;
                    this.active = { index: now, id };
                    if (root.navigator.vibrate) root.navigator.vibrate(10);
                    this.toggle(now);
                }, HOLD_MS);
            },
            onPointermove(event) { if (this.holdTimer && this.holdFrom && Math.hypot(event.clientX - this.holdFrom[0], event.clientY - this.holdFrom[1]) > 10) root.clearTimeout(this.holdTimer); },
            onPointerend() { root.clearTimeout(this.holdTimer); },
            onContextmenu(event) { if (this.pointer !== "mouse") event.preventDefault(); },
            onPinch(event) {
                if (event.touches.length !== 2) { this.pinch = 0; return; }
                root.clearTimeout(this.holdTimer);
                const apart = Math.hypot(event.touches[0].clientX - event.touches[1].clientX, event.touches[0].clientY - event.touches[1].clientY);
                if (event.type === "touchstart" || !this.pinch) { this.pinch = apart; return; }
                if (apart > this.pinch * 1.35 || apart < this.pinch / 1.35) { this.changeSize(apart > this.pinch ? 1 : -1); this.pinch = apart; }
            },

            // ---- the selection ----
            takeSelected(ids) { this.chosen = new Set(ids || []); this.rangeBase = null; this.tick++; },
            giveSelected() { this.given = Array.from(this.chosen); this.$emit("update:selected", this.given); this.tick++; },
            unselect(ids) {
                if (this.rangeBase) ids.forEach((id) => this.rangeBase.delete(id));
                if (ids.filter((id) => this.chosen.delete(id)).length) this.giveSelected();
            },
            // The selected ones that the source has no more: their group is gone, or read whole and without them. Of a group that is read in
            // part it is not known yet, nor of an id the page gave that no group has shown.
            lost() {
                if (!this.chosen.size) return [];
                const read = new Map(this.m.groups.map((group) => [group.id, group.pages.every((page) => page.items)]));
                return Array.from(this.chosen).filter((id) => {
                    const at = this.m.where.get(id);
                    if (at) { this.homes.set(id, at[0].group.id); return false; }
                    const home = this.homes.get(id);
                    return home !== undefined && read.get(home) !== false;
                });
            },
            toggle(index) {
                const item = this.itemAt(index);
                if (!item) return;
                this.stopRange();
                if (this.chosen.has(item.id)) this.chosen.delete(item.id); else this.chosen.add(item.id);
                this.homes.set(item.id, this.groupAt(index).id);
                this.anchor = this.endOf({ id: item.id, index }, this.chosen.has(item.id));
                this.rangeBase = null;
                this.giveSelected();
            },
            endOf(at, isOn) { return { id: at.id, index: at.index, group: this.groupAt(at.index).id, isOn }; },
            // From the item last selected by itself (or where the keys started) to this one. Another range from there takes the place of
            // the last.
            range(from, to) {
                if (!this.anchor) this.anchor = this.endOf(from, true);
                if (!this.rangeBase) this.rangeBase = new Set(this.chosen);
                return this.selectSpan([this.anchor, this.endOf(to)], this.rangeBase, this.anchor.isOn);
            },
            selectAll() { this.anchor = null; this.rangeBase = null; return this.selectSpan(null, new Set(), true); },
            // Selects what lies between two items, both by their ids, or with no ends all, beside base. A delete may follow, so it is
            // exactly that or nothing: what is loaded without a gap is taken as it is seen, anything else is read anew.
            async selectSpan(ends, base, isOn) {
                this.stopRange();
                const turn = this.ranges;
                let found = this.loadedSpan(ends);
                if (!found) {
                    const control = this.rangeControl = new root.AbortController();
                    this.selecting = ends ? Math.abs(ends[0].index - ends[1].index) + 1 : this.m.total;
                    this.$emit("selecting", true);
                    let isRead = true, gone = null;
                    const done = this.rangeDone = this.readSpan(ends, control.signal).then((answer) => { found = answer.rows; gone = answer.gone; }, (err) => { isRead = false; if (turn === this.ranges) console.warn("m-media-grid: a range did not load", err); });
                    await done;
                    if (turn !== this.ranges) return false;
                    this.stopRange();
                    if (!found) {
                        if (gone) {
                            this.anchor = this.rangeBase = null;
                            this.unselect(gone);
                            this.say(L("The first or the last one is not there any more. Choose the range again."));
                            this.refresh();
                        } else if (isRead) {
                            this.say(this.kind === "covers" ? L("Items were added or removed, so the range was not selected. Choose it again.") : L("Photos were added or removed, so the range was not selected. Choose it again."));
                            this.refresh();
                        } else this.say(L("They could not all be selected. Try again."));
                        return false;
                    }
                }
                this.chosen = new Set(base);
                found.forEach(([id, group]) => { if (isOn) { this.chosen.add(id); this.homes.set(id, group); } else this.chosen.delete(id); });
                this.giveSelected();
                return true;
            },
            // [[id, group], ...] of the items from one index to another of lists by page, or null when one is missing or there twice
            spanOf(model, from, to, listOf) {
                const rows = [], seen = new Set();
                for (let index = from; index <= to;) {
                    const page = this.pageAt(index, model), start = page.group.start + page.from, list = listOf(page);
                    if (!list || list.length !== page.count) return null;
                    for (; index <= to && index < start + page.count; index++) {
                        const item = list[index - start];
                        if (!item || seen.has(item.id)) return null;
                        seen.add(item.id);
                        rows.push([item.id, page.group.id]);
                    }
                }
                return rows;
            },
            loadedSpan(ends) {
                const at = ends ? ends.map((end) => this.indexIn(this.m, end.id)) : [0, this.m.total - 1];
                return at[0] < 0 || at[1] < 0 ? null : this.spanOf(this.m, Math.min(...at), Math.max(...at), (page) => page.items);
            },
            // The same as rows, read from the source: null when an end is not in its group any more (gone), or when a group
            // from one end to the other is not as the grid shows it now, so that nothing is taken that the person was not shown
            async readSpan(ends, signal) {
                // the groups of the range, by version, or by count without one
                const sign = (list) => {
                    const at = ends ? ends.map((end) => list.findIndex((group) => String(group.id) === end.group)) : [0, list.length - 1];
                    return Math.min(...at) < 0 ? "" : JSON.stringify(list.slice(Math.min(...at), Math.max(...at) + 1).map((group) => [String(group.id), Number(group.count), group.version]));
                };
                const shown = sign(this.m.groups.map((group) => group.given));
                if (!shown) return { rows: null, gone: (ends || []).filter((end) => !this.m.groups.some((group) => group.id === end.group)).map((end) => end.id) };
                const given = (await this.groups()).filter((group) => group.count > 0), model = this.modelOf(given), lists = new Map(), places = new Map();
                const read = async (pages) => {
                    const left = pages.filter((page) => !lists.has(page));
                    const work = async () => {
                        while (left.length && !signal.aborted) {
                            const page = left.shift(), list = await this.fetchPage(page, signal);
                            lists.set(page, list.map((item) => ({ id: item.id })));
                            list.forEach((item, at) => places.set(item.id, page.group.start + page.from + at));
                        }
                    };
                    await Promise.all([work(), work(), work(), work()]);
                    if (signal.aborted) throw new Error("given up");
                };
                const between = (from, to) => this.pagesOf(model).filter((page) => page.group.start + page.from <= to && page.group.start + page.from + page.count > from);
                if (sign(given) !== shown) return { rows: null };
                let at = [0, model.total - 1];
                if (ends) {
                    const groups = ends.map((end) => model.groups.find((group) => group.id === end.group));
                    // where they were first, and the rest of their groups if they are elsewhere by now
                    const near = ends.map((end, n) => { const was = this.m.groups.find((group) => group.id === end.group); return groups[n].start + clamp(was ? end.index - was.start : 0, 0, groups[n].count - 1); });
                    await read(between(Math.min(...near), Math.max(...near)));
                    for (const n of [0, 1]) if (!places.has(ends[n].id)) await read(groups[n].pages);
                    const gone = ends.map((end) => end.id).filter((id) => !places.has(id));
                    if (gone.length) return { rows: null, gone };
                    at = ends.map((end) => places.get(end.id));
                }
                const from = Math.min(...at), to = Math.max(...at);
                await read(between(from, to));
                if (sign((await this.groups()).filter((group) => group.count > 0)) !== shown) return { rows: null };
                return { rows: this.spanOf(model, from, to, (page) => lists.get(page)) };
            },
            // a range that is still being read is given up, and the selection stays as it was
            stopRange() {
                this.ranges++;
                if (this.rangeControl) this.rangeControl.abort();
                this.rangeControl = this.rangeDone = null;
                if (this.selecting) { this.selecting = 0; this.$emit("selecting", false); }
            },
            clearSelection() {
                this.stopRange();
                this.anchor = this.rangeBase = null;
                this.homes.clear();
                if (this.chosen.size) { this.chosen = new Set(); this.giveSelected(); }
            },
            say(text) { if (moqui.notifyMessages) moqui.notifyMessages([{ type: "warning", message: text }]); else console.warn(text); },

            // ---- the strip of months ----
            stripLength() { return this.$refs.strip ? this.$refs.strip.clientHeight - 24 : 0; },
            moveThumb() {
                const thumb = this.$refs.thumb;
                if (!thumb) return;
                const share = clamp(this.top() / Math.max(1, this.m.height - this.look.view), 0, 1);
                thumb.style.transform = "translateY(" + share * this.stripLength() + "px)";
            },
            goToGroup(at) {
                const group = this.m.groups[clamp(at, 0, this.m.groups.length - 1)];
                if (!group) return;
                this.$refs.scroller.scrollTop = group.top + this.offset;
                this.settle();
            },
            onStripPointer(event) {
                const strip = this.$refs.strip;
                if (event.type === "pointerdown") { strip.setPointerCapture(event.pointerId); this.isDragging = true; strip.classList.add("is-dragging"); }
                if (event.type === "pointerup" || event.type === "pointercancel") { this.isDragging = false; strip.classList.remove("is-dragging"); this.settle(); return; }
                if (!this.isDragging) return;
                const share = clamp((event.clientY - strip.getBoundingClientRect().top - 12) / Math.max(1, this.stripLength()), 0, 1);
                this.$refs.scroller.scrollTop = share * Math.max(0, this.m.height - this.look.view) + this.offset;
            },
            onStripKeydown(event) {
                const groups = this.m.groups, at = this.month;
                const yearFrom = (step) => { let n = at + step; while (groups[n] && groups[n].year === groups[at].year) n += step; return clamp(n, 0, groups.length - 1); };
                const to = { ArrowDown: at + 1, ArrowRight: at + 1, ArrowUp: at - 1, ArrowLeft: at - 1, Home: 0, End: groups.length - 1, PageDown: yearFrom(1), PageUp: yearFrom(-1) }[event.key];
                if (to === undefined) return;
                event.preventDefault();
                event.stopPropagation();
                this.goToGroup(to);
            },
            groupText(group) { return [group.label, group.count === 1 ? L("1 item") : L("{count} items", { count: group.count.toLocaleString() })].filter(Boolean).join(", "); },
            drawStrip() {
                const groups = this.m.groups;
                if (this.look && (groups.length < 2 || this.m.height < this.look.view * 2)) return null;
                const now = groups[this.month] || groups[0], length = this.stripLength() || (this.look ? this.look.view - 24 : 0), all = Math.max(1, this.m.height - (this.look ? this.look.view : 0));
                const years = [];
                let last = -100;
                groups.forEach((group, at) => {
                    if (!group.year || (at && groups[at - 1].year === group.year)) return;
                    const y = clamp(group.top / all, 0, 1) * length;
                    if (y - last < 22 * (this.look ? this.look.text : 1)) return;
                    last = y;
                    years.push(h("span", { key: group.id, class: "m-media-year", style: { top: y + 12 + "px" } }, group.year));
                });
                return h("div", { ref: "strip", class: ["m-media-strip", this.isMoving ? "is-moving" : ""], role: "slider", tabindex: 0, "aria-orientation": "vertical", "aria-label": L("Month"),
                    "aria-valuemin": 1, "aria-valuemax": groups.length, "aria-valuenow": groups.length - this.month, "aria-valuetext": now ? this.groupText(now) : "", "data-media-strip": "",
                    onPointerdown: this.onStripPointer, onPointermove: this.onStripPointer, onPointerup: this.onStripPointer, onPointercancel: this.onStripPointer, onKeydown: this.onStripKeydown },
                [h("span", { "aria-hidden": "true", class: "m-media-years" }, years), h("span", { ref: "thumb", class: "m-media-thumb", "aria-hidden": "true" }, [h("span", { class: "m-media-bubble" }, now ? now.label : "")])]);
            },

            // ---- drawing ----
            drawCell(index, item, box, row) {
                const look = this.look, isChosen = !!item && this.chosen.has(item.id), isActive = !!item && !!this.active && this.active.index === index;
                const style = { top: row.top + "px", insetInlineStart: box[0] + "px", width: box[1] + "px", height: row.height + "px" };
                if (!item) return h("div", { key: "w" + index, class: "m-media-cell m-media-cell--waiting", style, "aria-hidden": "true" }, look.isCovers ? [h("span", { class: "m-media-picture", style: { height: look.picture + "px" } })] : null);
                const height = look.isCovers ? look.picture : row.height, ratio = ratioOf(item);
                // the longest side of the picture on the screen, cut to its cell or shown whole
                const scale = look.isCovers && this.fit === "contain" ? Math.min(box[1] / ratio, height) : Math.max(box[1] / ratio, height);
                const picture = views.pictureFor(item, scale * Math.max(1, ratio) * Math.min(2, root.devicePixelRatio || 1));
                const marks = [];
                if (item.kind === "video") marks.push(h("span", { key: "v", class: "m-media-mark" }, [icon("play_circle"), item.duration ? durationText(item.duration) : null]));
                else if (item.isMotion) marks.push(h("span", { key: "m", class: "m-media-mark" }, [icon("motion_photos_on")]));
                if (item.isFavorite) marks.push(h("span", { key: "f", class: "m-media-mark m-media-mark--favorite" }, [icon("star")]));
                const card = !look.isCovers ? null : h("div", { class: "m-media-card" }, this.$slots.card ? this.$slots.card({ item, selected: isChosen, active: isActive })
                    : [h("div", { class: "m-media-title ellipsis" }, item.title || ""), h("div", { class: "m-media-line ellipsis" }, item.line || "")]);
                return h("div", { key: item.id, id: this.idOf(item), role: "option", class: ["m-media-cell", isChosen ? "is-chosen" : "", isActive ? "is-active" : ""], style, "data-index": index, "data-media-id": item.id,
                    "aria-selected": this.selectable ? String(isChosen) : undefined, "aria-setsize": this.m.total, "aria-posinset": index + 1, "aria-label": views.labelOf(item) + (item.isFavorite ? ", " + L("favorite") : "") },
                [h("div", { class: ["m-media-box", this.fit === "contain" && look.isCovers ? "m-media-box--whole" : ""], style: { height: height + "px" } }, [
                    h(Picture, { src: picture ? picture.url : "", placeholder: item.placeholder, rank: this.rankOf, at: row.top + row.height / 2 }),
                    !picture ? h("span", { class: "m-media-none" }, [icon(item.kind === "video" ? "movie" : look.isCovers ? this.coverIcon : "image")]) : null,
                    marks.length ? h("span", { class: "m-media-marks" }, marks) : null,
                    this.selectable ? h("span", { class: "m-media-check" }, [icon(isChosen ? "check_circle" : "radio_button_unchecked")]) : null]), card]);
            },
            draw() {
                const look = this.look, cells = [], over = [], drawn = new Map();
                if (!look || !this.m.total) return { cells, over };
                const from = this.shown.from - look.view * 0.3, to = this.shown.to + look.view * 0.3;
                let hasActive = !this.active;
                const addRow = (row) => {
                    for (let index = row.from; index < row.to; index++) {
                        if (this.active && this.active.index === index) hasActive = true;
                        const item = this.itemAt(index), box = row.boxes[index - row.from], key = item ? item.id : "w" + index;
                        const memo = [item, index, row.top, box[0], box[1], row.height, !!item && this.chosen.has(item.id), !!this.active && this.active.index === index, look, this.m.total];
                        const was = this.cells.get(key);
                        // as withMemo: a cell that is as it was is not even compared. A page's own card may show more than its item
                        const cell = was && !this.$slots.card && root.Vue.isMemoSame(was, memo) ? was : this.drawCell(index, item, box, row);
                        if (!this.$slots.card) cell.memo = memo;
                        drawn.set(key, cell);
                        cells.push(cell);
                    }
                };
                // the row of the active item stays in the page, wherever the view is, for who has the focus on it
                const activeRow = this.active && this.rowOf(this.active.index);
                if (activeRow && activeRow.top + activeRow.height <= from) { addRow(activeRow); hasActive = true; }
                this.m.groups.forEach((group) => {
                    if (group.top > to || group.top + group.height < from) return;
                    if (group.label) over.push(h("div", { key: "g" + group.id, class: "m-media-month", role: "heading", "aria-level": 2, style: { top: group.top + "px", height: group.head + "px" } }, group.label));
                    if (look.isCovers) {
                        const step = look.row + look.gap, first = Math.max(0, Math.floor((from - group.top - group.head) / step));
                        for (let n = first; n < group.rowCount && group.top + group.head + n * step < to; n++) addRow(this.coverRow(group, n));
                    } else group.pages.forEach((page) => {
                        const top = group.top + page.top;
                        if (top > to || top + page.height < from) return;
                        if (!page.rows) {
                            over.push(h("div", { key: "w" + group.id + page.from, class: "m-media-waiting", style: { top: top + "px", height: page.height + "px", "--m-media-row": (look.columns ? look.cell : look.target) + look.gap + "px" } }));
                            return;
                        }
                        for (let n = lastAt(page.rows, from - top, (row) => row.top); n < page.rows.length && top + page.rows[n].top < to; n++) {
                            const row = page.rows[n];
                            if (row.boxes) addRow(this.wholeRow(page, row));
                            else row.days.forEach((one) => over.push(h("div", { key: "d" + group.id + page.from + "-" + one.day, class: "m-media-day", role: "heading", "aria-level": 3,
                                style: { top: top + row.top + "px", height: row.height + "px", insetInlineStart: one.start + "px", width: one.width + "px" } },
                            [h("span", { class: "ellipsis" }, dayText(one.day, row.days.some((it) => it.width < 220 * look.text) ? { weekday: "short", month: "short", day: "numeric" } : { weekday: "long", month: "long", day: "numeric" }))])));
                        }
                    });
                    group.pages.forEach((page) => {
                        if (!page.isFailed || !this.isNear(page)) return;
                        const top = look.isCovers ? group.head + Math.floor(page.from / look.columns) * (look.row + look.gap) : page.top;
                        over.push(h("div", { key: "f" + group.id + page.from, class: "m-media-failed", role: "alert", style: { top: group.top + top + "px" } }, [h("span", L("These could not be loaded.")),
                            h(part("q-btn"), { flat: true, dense: true, noCaps: true, color: "primary", label: L("Try again"), onClick: () => this.again(page) })]));
                    });
                });
                if (!hasActive && activeRow) addRow(activeRow);
                this.cells = drawn;
                return { cells, over };
            },
            drawSize() {
                const button = (by, name, text) => h(part("q-btn"), { flat: true, round: true, dense: true, size: "sm", icon: "sym_o_" + name, "aria-label": text, title: text, disable: clamp(this.size + by, -2, 2) === this.size,
                    "data-media-size": by, onClick: () => this.changeSize(by) });
                return h("span", { class: "m-media-sizes", role: "group", "aria-label": L("Size of the pictures") }, [button(-1, "zoom_out", L("Smaller pictures")), button(1, "zoom_in", L("Larger pictures"))]);
            }
        },
        updated() { if (this.look) this.moveThumb(); },
        render() {
            void this.tick;
            const slots = this.$slots, isEmpty = this.state === "ready" && !this.m.total;
            const { cells, over } = this.draw();
            const active = this.active && this.itemAt(this.active.index);
            return h("div", { class: ["m-media-grid", "m-media-grid--" + this.kind, this.chosen.size ? "is-selecting" : "", this.look && this.look.isNarrow ? "m-media-grid--narrow" : "", this.look && this.look.isRtl ? "is-rtl" : ""], style: { height: this.height || this.own || null } }, [
                h("div", { ref: "scroller", class: "m-media-scroll" }, [
                    h("div", { ref: "head", class: "m-media-head" }, [h("div", { class: "m-media-head-slot" }, slots.header ? slots.header() : null), this.m.total ? this.drawSize() : null]),
                    this.state === "loading" ? h("div", { class: "m-media-state", role: "status" }, [h(part("q-spinner"), { size: "32px" }), h("span", { class: "m-visually-hidden" }, L("Loading"))]) : null,
                    this.state === "failed" ? h("div", { class: "m-media-state", role: "alert" }, [h("div", L("This could not be loaded.")),
                        h(part("q-btn"), { unelevated: true, noCaps: true, color: "primary", label: L("Try again"), onClick: () => { this.state = "loading"; this.refresh(); } })]) : null,
                    isEmpty ? h("div", { class: "m-media-state" }, slots.empty ? slots.empty() : L("Nothing here yet.")) : null,
                    h("div", { class: "m-media-body" }, [
                        h("div", { class: "m-media-over" }, over),
                        h("div", { ref: "list", class: "m-media-list", role: "listbox", tabindex: this.m.total ? 0 : -1, "aria-label": this.label || L("Photos"), "aria-multiselectable": this.selectable ? "true" : undefined,
                            "aria-orientation": "horizontal", "aria-activedescendant": active ? this.idOf(active) : undefined, "aria-hidden": this.m.total ? undefined : "true", style: { height: this.m.height + "px" },
                            onKeydown: this.onKeydown, onFocus: this.onFocus, onClick: this.onClick, onMousedown: this.onMousedown, onPointerdown: this.onPointerdown, onPointermove: this.onPointermove, onPointerup: this.onPointerend,
                            onPointercancel: this.onPointerend, onContextmenu: this.onContextmenu }, cells)
                    ])
                ]),
                this.m.total ? this.drawStrip() : null,
                this.selecting ? h("div", { class: "m-media-selecting" }, [h(part("q-spinner"), { size: "18px" }), L("Selecting {count}", { count: this.selecting.toLocaleString() }),
                    h(part("q-btn"), { flat: true, dense: true, noCaps: true, label: L("Cancel"), onClick: () => { this.stopRange(); this.focus(); } })]) : null,
                h("div", { class: "m-visually-hidden", role: "status", "aria-live": "polite" }, this.chosen.size ? L("{count} selected", { count: this.chosen.size.toLocaleString() }) : "")
            ]);
        }
    };

    // ---- m-media-viewer ----

    const ZOOM_STEP = 1.5;
    // the controls go after this long with nothing moved, in full screen and in a slideshow
    const QUIET_MS = 3000;

    // One of the viewer's slides: the one shown, or one beside it that is loaded ahead
    const Slide = {
        name: "mMediaSlide",
        props: { item: Object, by: Number, stage: Object, mayLoad: Boolean, need: Number, isMotion: Boolean },
        emits: ["ready", "ended"],
        data() { return { large: false, original: false, natural: null, bad: "", why: "", plays: 0, tries: 0, hasBegun: this.mayLoad, isSlow: false }; },
        watch: {
            mayLoad(may) { if (may) this.hasBegun = true; },
            // the page may have its address only now
            item() { if (this.bad === "none") { this.bad = ""; this.begin(); } },
            by(by) { if (by === 0) this.begin(); else if (this.$refs.video) this.$refs.video.pause(); }
        },
        mounted() { this.begin(); },
        beforeUnmount() { root.clearTimeout(this.slowTimer); this.quiet(); if (this.asking) this.asking.abort(); },
        computed: {
            size() {
                const its = this.item.width && this.item.height ? this.item : this.natural;
                const { width, height } = this.stage;
                if (!its) return { width, height };
                const share = Math.min(width / its.width, height / its.height);
                // a small one is shown at up to twice its size
                const fit = Math.min(share, Math.max(1, Math.min(2, share)));
                return { width: its.width * fit, height: its.height * fit };
            },
            isVideo() { return this.item.kind === "video"; },
            files() { return Object.fromEntries(["original", "video", "motion", "download"].map((name) => [name, views.addressOf(this.item[name])])); },
            picture() { return views.pictureFor(this.item, Math.max(960, this.by === 0 ? this.need : 0, Math.max(this.size.width, this.size.height) * (root.devicePixelRatio || 1))); },
            // the file itself, once a pixel of the largest picture is larger than one of the screen
            wantsOriginal() {
                const largest = views.pictureFor(this.item, Infinity);
                return this.by === 0 && !!largest && this.need > largest.size * 1.15 && !(Math.max(this.item.width || Infinity, this.item.height || 0) <= largest.size);
            },
            // of a photo with no derived picture, the file itself, if the browser can
            source() { return this.picture ? this.picture.url : this.isVideo ? "" : this.files.original; },
            low() { const least = views.pictureFor(this.item, 1); return least && this.picture && least.size < this.picture.size ? least.url : ""; }
        },
        methods: {
            begin() {
                if (this.by !== 0) return;
                this.hasBegun = true;
                root.clearTimeout(this.slowTimer);
                this.slowTimer = root.setTimeout(() => { this.isSlow = true; }, 500);
                if (!this.bad && !(this.isVideo ? this.files.video : this.source)) this.bad = "none";
                if (this.large || this.bad || (this.isVideo && !this.source)) this.$emit("ready", this.item.id, !!this.bad);
            },
            rank() { return -1000 + Math.abs(this.by); },
            onLarge(img) { this.large = true; if (!this.item.width || !this.item.height) this.natural = { width: img.naturalWidth, height: img.naturalHeight }; this.$emit("ready", this.item.id); },
            onLargeFailed(reason) {
                // a larger one for the zoom, while there is one to see
                if (this.large) return;
                // the browser may know the file that the server could make no picture of
                if (this.picture && this.files.original && !this.isVideo && reason !== "busy" && reason !== "network" && !this.original) { this.original = true; return; }
                if (this.isVideo) { this.large = true; this.$emit("ready", this.item.id); return; }
                this.fail(reason);
            },
            onOriginalFailed(reason) { if (!this.large) this.fail(reason); },
            fail(reason) { this.bad = reason; this.$emit("ready", this.item.id, true); },
            // a video that did not play, which may have gone from the page meanwhile: one that is being made plays once it is there
            async askWhy(video) {
                if (this.asking) this.asking.abort();
                const asking = this.asking = new root.AbortController();
                const { reason, text } = await moqui.whyNoMedia(video, { signal: asking.signal, onPreparing: () => { this.bad = "preparing"; } });
                if (reason === "stopped" || asking.signal.aborted) return;
                if (reason === "ready" && this.plays++ < 3) { this.retry(); return; }
                this.why = text;
                this.fail(reason === "ready" ? "network" : reason);
            },
            retry() { this.bad = ""; this.why = ""; this.original = false; this.isSlow = true; this.tries++; },
            quiet() { const video = this.$refs.video; if (video) { video.pause(); video.removeAttribute("src"); video.load(); } },
            play() { const video = this.$refs.video; if (video) return video.play(); return Promise.reject(new Error("no video")); },
            drawProblem() {
                // where the server refused the file with a reason, it refuses its download with the same
                const item = this.item, download = this.why ? "" : this.files.download, isLater = this.bad === "busy" || this.bad === "network";
                if (this.bad === "preparing") {
                    return h("div", { class: "m-media-problem", role: "status", "data-media-problem": this.bad }, [h(part("q-spinner"), { size: "40px", color: "white" }),
                        h("div", { class: "m-media-problem-name" }, item.title || views.labelOf(item)), h("div", L("This video is being prepared. It plays as soon as it is ready."))]);
                }
                const text = isLater ? L("This is not ready yet.") : this.why || item.problem || (this.isVideo ? L("This video cannot be played here.") : L("This file cannot be shown here."));
                return h("div", { class: "m-media-problem", role: "alert", "data-media-problem": this.bad }, [icon(isLater ? "hourglass_top" : "hide_image"), h("div", { class: "m-media-problem-name" }, item.title || views.labelOf(item)), h("div", text),
                    !isLater && download ? h("div", L("Download it to open it with another program.")) : null,
                    h("div", { class: "row justify-center q-gutter-sm q-mt-sm" }, [
                        isLater ? h(part("q-btn"), { unelevated: true, noCaps: true, color: "primary", label: L("Try again"), onClick: () => this.retry() }) : null,
                        download ? h(part("q-btn"), { unelevated: !isLater, flat: isLater, noCaps: true, color: isLater ? undefined : "primary", icon: "sym_o_download", label: L("Download"), href: download, download: "" }) : null])]);
            }
        },
        render() {
            const item = this.item, files = this.files, isCurrent = this.by === 0;
            if (this.bad && isCurrent) return this.drawProblem();
            const isVideo = this.isVideo && isCurrent && !!files.video;
            const box = { width: this.size.width + "px", height: this.size.height + "px" };
            const wantsOriginal = !this.isVideo && (this.original || (this.wantsOriginal && this.large && !!files.original && files.original !== this.source));
            return h("div", { class: "m-media-frame", key: this.tries, style: box }, [
                this.hasBegun && isCurrent && this.low && !this.large ? h(Picture, { key: "low", src: this.low, placeholder: item.placeholder, rank: this.rank }) : null,
                h(Picture, { key: "large", src: this.hasBegun ? this.source : "", placeholder: item.placeholder && !this.low ? item.placeholder : "", rank: this.rank, onLoaded: this.onLarge, onFailed: this.onLargeFailed,
                    class: this.large ? "" : "m-media-picture--over" }),
                wantsOriginal ? h(Picture, { key: "original", src: files.original, rank: this.rank, onFailed: this.onOriginalFailed, onLoaded: (img) => { if (!this.large) this.onLarge(img); }, "data-media-original": "" }) : null,
                isVideo ? h("video", { ref: "video", key: "video", class: "m-media-video", "data-sound": "video", src: files.video, poster: this.source || undefined, controls: true, playsinline: true, preload: "metadata", "aria-label": views.labelOf(item),
                    onError: (event) => this.askWhy(event.target), onEnded: () => this.$emit("ended") }) : null,
                !this.isVideo && isCurrent && this.isMotion && files.motion ? h("video", { ref: "video", key: "motion", class: "m-media-video", src: files.motion, autoplay: true, playsinline: true, muted: true, "aria-hidden": "true",
                    onError: () => this.$emit("ended"), onEnded: () => this.$emit("ended") }) : null,
                isCurrent && !this.large && !this.isVideo && this.isSlow ? h("div", { class: "m-media-wait", role: "status", "aria-label": L("Loading") }, [h(part("q-spinner"), { size: "40px", color: "white" })]) : null
            ]);
        }
    };

    const Viewer = {
        name: "mMediaViewer",
        inheritAttrs: false,
        props: {
            // v-model, the item shown, or null
            modelValue: Object,
            // (item, by) => the item so many places after (or, negative, before) it, or null past the ends, or its promise: 1, 2 and -1
            // are asked for. m-media-grid's neighbor(item, by) is one.
            neighbor: Function,
            label: String,
            // v-model:details and v-model:seconds, of a slideshow (3 to 30)
            details: Boolean,
            seconds: { type: Number, default: 5 }
        },
        // closed: the item that was shown last, once the viewer is gone and the focus may go back to it
        emits: ["update:modelValue", "update:details", "update:seconds", "closed", "favorite"],
        data() {
            return { item: null, around: {}, stage: { width: 1, height: 1 }, zoom: 1, drag: 0, isDragging: false, need: 0, isPlaying: false, isFull: false, isQuiet: false, isMotion: false, isNarrow: false, isRtl: false, isWaiting: false,
                showDetails: this.details, pace: clamp(this.seconds || 5, 3, 30), said: "", ready: {} };
        },
        computed: { isOpen() { return !!this.modelValue; }, hasDetails() { return !!this.$slots.details; } },
        watch: {
            modelValue(item) { if (item && (!this.item || this.item.id !== item.id)) this.show(item); else if (item) this.item = item; else this.stop(); },
            isOpen(isOpen) { this.setInert(isOpen); if (!isOpen) this.leaveFull(); },
            details(is) { this.showDetails = is; },
            seconds(seconds) { this.pace = clamp(seconds || 5, 3, 30); this.plan(); }
        },
        created() { this.turn = 0; this.view = { scale: 1, x: 0, y: 0 }; this.points = new Map(); this.inerted = []; if (this.modelValue) this.show(this.modelValue); },
        mounted() {
            this.offs = [];
            const on = (el, type, call) => { el.addEventListener(type, call); this.offs.push(() => el.removeEventListener(type, call)); };
            on(root.document, "visibilitychange", () => this.plan());
            on(root.document, "fullscreenchange", () => { this.isFull = !!root.document.fullscreenElement; this.wake(); });
            if (moqui.back && moqui.back.track) this.offs.push(moqui.back.track(this, () => this.isOpen, () => this.close()));
            if (this.isOpen) this.setInert(true);
        },
        beforeUnmount() { this.turn++; this.stop(); this.setInert(false); this.leaveFull(); this.offs.forEach((off) => off()); if (this.sized) this.sized.disconnect(); },
        methods: {
            // ---- which one is shown ----
            show(item) { this.take(item); this.beside({}); },
            take(item) {
                this.item = item;
                this.isMotion = false;
                this.drag = 0;
                this.resetZoom();
                this.said = views.labelOf(item);
            },
            // the ones beside it, for the slides and the buttons: undefined while one is not known, null past the ends
            beside(around, isAgain) {
                const turn = ++this.turn, item = this.item;
                this.around = around;
                [1, -1, 2].filter((by) => isAgain || !around[by]).forEach(async (by) => {
                    let found = null;
                    try { found = this.neighbor ? await this.neighbor(item, by) : null; } catch (err) { console.warn("m-media-viewer: a neighbor did not load", err); return; }
                    if (turn === this.turn) this.around = Object.assign({}, this.around, { [by]: found || null });
                });
                // once its slide is the one shown
                this.$nextTick(() => this.plan());
            },
            async step(by) {
                if (this.isWaiting || !this.item) return false;
                let next = this.around[by];
                if (next === undefined) {
                    const turn = this.turn;
                    this.isWaiting = true;
                    try { next = this.neighbor ? await this.neighbor(this.item, by) : null; } catch (err) {
                        if (moqui.notifyMessages) moqui.notifyMessages([{ type: "warning", message: L("The next one could not be loaded. Try again.") }]);
                        return false;
                    } finally { this.isWaiting = false; }
                    if (turn !== this.turn || !this.isOpen) return false;
                }
                if (!next) { this.said = by > 0 ? L("This is the last one") : L("This is the first one"); return false; }
                // the slides go one place on, so that what is loaded stays
                const from = this.item, before = this.around;
                this.take(next);
                this.beside(by > 0 ? { [-1]: from, 1: before[2] || undefined } : { 1: from, 2: before[1] || undefined });
                this.$emit("update:modelValue", next);
                return true;
            },
            // asks for the ones beside it again: after the page's grid was refreshed
            refresh() { if (this.item) this.beside(this.around, true); },
            // what is shown is gone (removed, moved elsewhere): on to the next, else the one before, else the viewer closes
            async leave() { if (!(await this.step(1)) && !(await this.step(-1))) this.close(); },
            close() { this.$emit("update:modelValue", null); },
            onHidden() { const last = this.item; this.stop(); this.turn++; this.around = {}; this.ready = {}; this.item = null; this.$emit("closed", last); },
            // shown or not to be shown: a slideshow goes on, and the ones beside it are loaded
            onReady(id, isBad) { this.ready = Object.assign({}, this.ready, { [id]: isBad ? "bad" : "shown" }); if (this.item && this.item.id === id) this.plan(); },

            // The page behind is out of reach of a screen reader too: all beside the dialogs, but for the floating windows, which may be
            // in front (moqui.floats)
            setInert(isOn) {
                if (!isOn) { this.inerted.forEach((el) => { el.inert = false; }); this.inerted = []; return; }
                const mark = (el) => Array.from(el.children).forEach((child) => {
                    if (child.inert || /^(SCRIPT|STYLE|LINK|TEMPLATE)$/.test(child.tagName) || /^q-(portal|notify|loading)/.test(child.id || "") || child.matches(".q-notifications, .q-loading, .m-float-layer")) return;
                    if (child.querySelector(".m-float-layer, .q-notifications")) mark(child); else { child.inert = true; this.inerted.push(child); }
                });
                mark(root.document.body);
            },

            // ---- the zoom, on the element itself ----
            frame() { const slide = this.$refs.current; return slide && slide.$el && slide.$el.classList && slide.$el.classList.contains("m-media-frame") ? slide.$el : null; },
            canZoom() { return !!this.item && this.item.kind !== "video" && !!this.frame() && !this.isMotion; },
            mostZoom() { const frame = this.frame(), width = this.item && this.item.width; return Math.max(4, frame && width ? width / frame.offsetWidth * 2 : 4); },
            resetZoom() { this.view = { scale: 1, x: 0, y: 0 }; this.zoom = 1; this.need = 0; },
            // to a scale, with the point of the stage (from its middle) kept where it is
            zoomTo(scale, x, y) {
                const frame = this.frame();
                if (!this.canZoom()) return;
                const view = this.view, to = clamp(scale, 1, this.mostZoom()), share = to / view.scale;
                const px = x || 0, py = y || 0;
                this.view = { scale: to, x: px - (px - view.x) * share, y: py - (py - view.y) * share };
                this.applyZoom(frame);
                if (to > 1 && this.isPlaying) this.stop();
            },
            panBy(x, y) { if (this.view.scale <= 1) return; this.view.x += x; this.view.y += y; this.applyZoom(this.frame()); },
            applyZoom(frame) {
                if (!frame) return;
                const view = this.view, width = frame.offsetWidth * view.scale, height = frame.offsetHeight * view.scale;
                const most = [Math.max(0, (width - this.stage.width) / 2), Math.max(0, (height - this.stage.height) / 2)];
                view.x = clamp(view.x, -most[0], most[0]);
                view.y = clamp(view.y, -most[1], most[1]);
                frame.style.transform = view.scale === 1 ? "" : "translate(" + view.x + "px," + view.y + "px) scale(" + view.scale + ")";
                this.zoom = view.scale;
                // the pixels that its longest side takes now: the slide asks for a larger picture by it
                const need = Math.round(Math.max(width, height) * (root.devicePixelRatio || 1)), picture = this.$refs.current.picture;
                if (view.scale > 1 && need > this.need && (!picture || need > picture.size * 1.15)) this.need = need;
            },
            middleOf(event) { const box = this.$refs.stage.getBoundingClientRect(); return [event.clientX - box.left - box.width / 2, event.clientY - box.top - box.height / 2]; },
            onWheel(event) {
                if (!this.canZoom()) return;
                event.preventDefault();
                const by = event.deltaMode === 1 ? event.deltaY * 30 : event.deltaY;
                this.zoomTo(this.view.scale * Math.exp(-clamp(by, -200, 200) * (event.ctrlKey ? 0.01 : 0.002)), ...this.middleOf(event));
            },
            toggleZoom(x, y) { this.zoomTo(this.view.scale > 1.01 ? 1 : Math.min(2.5, this.mostZoom()), x, y); },

            // ---- the pointer: a swipe goes on, two fingers zoom, and what is zoomed is moved ----
            onPointerdown(event) {
                if (event.button || event.target.closest("button, a, .m-media-problem")) return;
                const video = event.target.closest("video");
                // the lower part of a video is its controls
                if (video && (event.pointerType === "mouse" || event.clientY > video.getBoundingClientRect().bottom - 80)) return;
                this.points.set(event.pointerId, [event.clientX, event.clientY]);
                if (this.points.size === 1) this.press = { x: event.clientX, y: event.clientY, time: Date.now(), type: event.pointerType, isPinch: false };
                else { this.press.isPinch = true; this.drag = 0; this.pinch = null; }
            },
            onPointermove(event) {
                this.wake();
                const from = this.points.get(event.pointerId);
                if (!from) return;
                const x = event.clientX - from[0], y = event.clientY - from[1];
                this.points.set(event.pointerId, [event.clientX, event.clientY]);
                if (!this.isDragging && Math.hypot(event.clientX - this.press.x, event.clientY - this.press.y) > 6) {
                    this.isDragging = true;
                    this.$refs.stage.setPointerCapture(event.pointerId);
                }
                if (this.points.size === 2) {
                    const [one, other] = Array.from(this.points.values());
                    const apart = Math.hypot(one[0] - other[0], one[1] - other[1]), middle = this.middleOf({ clientX: (one[0] + other[0]) / 2, clientY: (one[1] + other[1]) / 2 });
                    if (this.pinch) { this.zoomTo(this.view.scale * apart / this.pinch.apart, ...middle); this.panBy(middle[0] - this.pinch.middle[0], middle[1] - this.pinch.middle[1]); }
                    this.pinch = { apart, middle };
                } else if (this.view.scale > 1) this.panBy(x, y);
                else if (this.isDragging && !this.press.isPinch && this.press.type !== "mouse") {
                    const by = event.clientX - this.press.x, side = this.sideOf(by);
                    this.drag = this.around[side] === null ? by / 4 : by;
                }
            },
            // which one a drag to the right brings: the one before, and the next where the page reads from the right
            sideOf(x) { return (x < 0 ? 1 : -1) * (this.isRtl ? -1 : 1); },
            onPointerup(event) {
                if (!this.points.delete(event.pointerId)) return;
                this.pinch = null;
                if (this.points.size) return;
                const press = this.press, by = event.clientX - press.x, wasDragging = this.isDragging;
                this.isDragging = false;
                if (event.type === "pointercancel") { this.drag = 0; return; }
                if (this.drag) {
                    const isFar = Math.abs(by) > Math.min(120, this.stage.width / 4) || (Math.abs(by) > 30 && Math.abs(by) / (Date.now() - press.time) > 0.4);
                    if (isFar && Math.abs(by) > Math.abs(event.clientY - press.y)) this.step(this.sideOf(by)).then((went) => { if (!went) this.drag = 0; }); else this.drag = 0;
                } else if (!wasDragging && !press.isPinch && press.type !== "mouse") {
                    // a tap shows or hides the controls, a second one at once zooms
                    const now = Date.now();
                    if (this.tapped && now - this.tapped < 300) { this.tapped = 0; root.clearTimeout(this.tapTimer); this.toggleZoom(...this.middleOf(event)); return; }
                    this.tapped = now;
                    this.tapTimer = root.setTimeout(() => { if (this.isQuiet) this.wake(); else { this.isQuiet = true; root.clearTimeout(this.quietTimer); } }, 300);
                }
            },
            onDblclick(event) { if (this.press && this.press.type === "mouse" && !event.target.closest("button, a, video")) this.toggleZoom(...this.middleOf(event)); },

            // ---- keys ----
            onKeydown(event) {
                this.wake();
                if (event.key === "Tab") { this.keepIn(event); return; }
                if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || event.isComposing || inField(event.target)) return;
                const key = event.key.length === 1 ? event.key.toLowerCase() : event.key, aside = this.isRtl ? -1 : 1, isZoomed = this.view.scale > 1;
                // a video's own keys are the browser's
                if (event.target.tagName === "VIDEO" && key !== "PageDown" && key !== "PageUp") return;
                const far = 80;
                let isUsed = true;
                if (key === "PageDown") this.step(1);
                else if (key === "PageUp") this.step(-1);
                else if (key === "ArrowRight") { if (isZoomed) this.panBy(-far, 0); else this.step(aside); }
                else if (key === "ArrowLeft") { if (isZoomed) this.panBy(far, 0); else this.step(-aside); }
                else if (key === "ArrowDown" && isZoomed) this.panBy(0, -far);
                else if (key === "ArrowUp" && isZoomed) this.panBy(0, far);
                else if (key === "+" || key === "=") this.zoomTo(this.view.scale * ZOOM_STEP);
                else if (key === "-") this.zoomTo(this.view.scale / ZOOM_STEP);
                else if (key === "0") this.zoomTo(1);
                else if (key === "f") this.$emit("favorite", this.item);
                else if (key === "i" && this.hasDetails) this.toggleDetails();
                else if (key === "s") { if (this.isPlaying) this.stop(); else this.start(); }
                else isUsed = false;
                if (isUsed) { event.preventDefault(); event.stopPropagation(); }
            },
            // the Tab key goes round in the viewer
            keepIn(event) {
                const all = Array.from(event.currentTarget.querySelectorAll("button, a[href], input, select, textarea, video, [tabindex]")).filter((el) => el.tabIndex >= 0 && !el.disabled && el.getClientRects().length && root.getComputedStyle(el).visibility !== "hidden");
                const last = event.shiftKey ? all[0] : all[all.length - 1], at = root.document.activeElement;
                if (!all.length || (at !== last && !(event.shiftKey && at === this.$refs.stage))) return;
                event.preventDefault();
                (event.shiftKey ? all[all.length - 1] : all[0]).focus();
            },
            toggleDetails() { this.showDetails = !this.showDetails; this.$emit("update:details", this.showDetails); },

            // ---- full screen, of the document, as the menus and notices are outside of the viewer ----
            canFull() { return !!root.document.fullscreenEnabled; },
            toggleFull() { if (this.isFull) root.document.exitFullscreen(); else root.document.documentElement.requestFullscreen().then(() => { this.wentFull = true; }, () => {}); },
            leaveFull() { if (this.wentFull && root.document.fullscreenElement) root.document.exitFullscreen().catch(() => {}); this.wentFull = false; },

            // ---- the slideshow ----
            start() { this.isPlaying = true; this.zoomTo(1); this.said = L("The slideshow runs"); this.wake(); this.plan(); },
            stop() { this.isPlaying = false; root.clearTimeout(this.timer); root.clearTimeout(this.quietTimer); this.isQuiet = false; },
            setPace(seconds) { this.pace = seconds; this.$emit("update:seconds", seconds); this.plan(); },
            // the next step: once what is shown is there, and never while the page is hidden
            plan() {
                root.clearTimeout(this.timer);
                if (!this.isPlaying || !this.isOpen || !this.item || root.document.hidden || !this.ready[this.item.id]) return;
                if (this.item.kind === "video" && views.addressOf(this.item.video)) {
                    // to its end
                    const slide = this.$refs.current;
                    if (slide && slide.play) { slide.play().catch(() => { this.timer = root.setTimeout(() => this.go(), this.pace * 1000); }); return; }
                }
                this.timer = root.setTimeout(() => this.go(), this.pace * 1000);
            },
            async go() {
                if (!this.isPlaying) return;
                const item = this.item;
                if (!(await this.step(1)) && this.item === item && this.isPlaying) { this.stop(); this.said = L("The slideshow is over"); }
            },
            onEnded() { if (this.isMotion) { this.isMotion = false; return; } if (this.isPlaying) this.go(); },
            // the controls are there again, and go after a while in a slideshow or in full screen, unless the keys are on one
            wake() {
                this.isQuiet = false;
                root.clearTimeout(this.quietTimer);
                if (!this.isPlaying && !this.isFull) return;
                this.quietTimer = root.setTimeout(() => {
                    const at = root.document.activeElement;
                    if ((this.isPlaying || this.isFull) && !(at && at.closest(".m-media-bar, .m-media-details, .m-media-step") && at.matches(":focus-visible")) && !root.document.querySelector(".q-menu")) this.isQuiet = true;
                }, QUIET_MS);
            },

            // ---- drawing ----
            onShown() {
                const stage = this.$refs.stage;
                if (!stage) return;
                const measure = () => {
                    this.stage = { width: stage.clientWidth || 1, height: stage.clientHeight || 1 };
                    this.isNarrow = root.innerWidth < 600;
                    this.isRtl = isRtl(stage);
                    this.$nextTick(() => this.applyZoom(this.frame()));
                };
                if (this.sized) this.sized.disconnect();
                this.sized = new root.ResizeObserver(measure);
                this.sized.observe(stage);
                measure();
            },
            drawPace() {
                return h("div", { class: "q-pa-md", style: { width: "240px" } }, [h("div", { id: "m-media-pace" }, L("{count} seconds each", { count: this.pace })),
                    h(part("q-slider"), { modelValue: this.pace, min: 3, max: 30, step: 1, "aria-labelledby": "m-media-pace", "onUpdate:modelValue": (seconds) => this.setPace(seconds) }),
                    root.Vue.withDirectives(h(part("q-btn"), { unelevated: true, noCaps: true, color: "primary", class: "full-width", icon: "sym_o_play_arrow", label: L("Start the slideshow"), "data-media-start": "", onClick: () => this.start() }), [[root.Vue.resolveDirective("close-popup")]])]);
            },
            drawBar() {
                const item = this.item, slots = this.$slots;
                const button = (name, text, run, more) => h(part("q-btn"), Object.assign({ flat: true, round: true, icon: "sym_o_" + name, "aria-label": text, title: text, onClick: run }, more));
                const isZoomed = this.zoom > 1.01, isPicture = item.kind !== "video" && this.ready[item.id] !== "bad";
                const zoom = isPicture ? [button("zoom_out", L("Smaller"), () => this.zoomTo(this.view.scale / ZOOM_STEP), { "aria-disabled": String(!isZoomed), class: isZoomed ? "" : "is-off" }), button("zoom_in", L("Larger"), () => this.zoomTo(this.view.scale * ZOOM_STEP), { "data-media-zoom-in": "" })] : [];
                const full = this.canFull() ? button(this.isFull ? "fullscreen_exit" : "fullscreen", this.isFull ? L("Leave full screen") : L("Full screen"), () => this.toggleFull()) : null;
                const slideshow = this.isPlaying ? button("pause", L("Stop the slideshow"), () => this.stop(), { "data-media-slideshow": "playing" })
                    : h(part("q-btn"), { flat: true, round: true, icon: "sym_o_slideshow", "aria-label": L("Slideshow"), title: L("Slideshow"), "aria-haspopup": "dialog", "data-media-slideshow": "" },
                        { default: () => h(part("q-menu"), { anchor: "bottom right", self: "top right" }, { default: () => this.drawPace() }) });
                return h("div", { class: "m-media-bar row items-center no-wrap" }, [button("close", L("Close"), () => this.close(), { "data-media-close": "" }),
                    h("div", { class: "col m-media-name" }, slots.title ? slots.title({ item }) : [h("div", { class: "ellipsis" }, item.title || views.labelOf(item)), item.line ? h("div", { class: "ellipsis m-media-line" }, item.line) : null]),
                    slots.actions ? slots.actions({ item }) : null,
                    isPicture && views.addressOf(item.motion) ? button("motion_photos_on", L("Play the motion"), () => { this.zoomTo(1); this.isMotion = !this.isMotion; }, { "aria-pressed": String(this.isMotion), "data-media-motion": "" }) : null,
                    this.isNarrow ? null : zoom, slideshow, this.isNarrow ? null : full,
                    this.hasDetails ? button("info", L("Details"), () => this.toggleDetails(), { "aria-pressed": String(this.showDetails), "data-media-details": "" }) : null]);
            },
            drawSlide(by, item) {
                const isBeside = by !== 0, aside = this.isRtl ? -1 : 1;
                return h("div", { key: item.id, class: ["m-media-slide", this.isDragging ? "is-dragged" : "", isBeside && !this.drag ? "is-beside" : ""], "data-media-slide": by, "aria-hidden": isBeside ? "true" : undefined,
                    style: { "--m-media-at": "calc(" + by * aside * 100 + "% + " + this.drag + "px)" } },
                [h(Slide, { ref: isBeside ? undefined : "current", item, by, stage: this.stage, mayLoad: !isBeside || !!this.ready[this.item.id], need: this.need, isMotion: this.isMotion, onReady: this.onReady, onEnded: this.onEnded })]);
            },
            drawAll() {
                const item = this.item, slots = this.$slots;
                if (!item) return null;
                const slides = [-1, 0, 1, 2].map((by) => [by, by ? this.around[by] : item]).filter(([by, one]) => one && (by === 0 || one.id !== item.id));
                const side = (by, name, text) => (this.neighbor ? h("button", { type: "button", class: ["m-media-step", by > 0 ? "m-media-step--next" : "m-media-step--back", this.around[by] === null ? "is-off" : ""], "aria-label": text, title: text,
                    "aria-disabled": this.around[by] === null ? "true" : undefined, "data-media-step": by, onClick: () => this.step(by) }, [icon(name)]) : null);
                return h("div", { class: ["m-media-viewer", this.isQuiet ? "is-quiet" : "", this.zoom > 1.01 ? "is-zoomed" : "", this.isRtl ? "is-rtl" : ""], "data-media-shown": item.id, onKeydown: this.onKeydown, onFocusin: this.wake }, [
                    this.drawBar(),
                    h("div", { class: "m-media-main" }, [
                        h("div", { class: "m-media-theater" }, [
                            h("div", { ref: "stage", class: "m-media-stage", tabindex: -1, "data-autofocus": "", role: item.kind === "video" ? "group" : "img", "aria-label": views.labelOf(item), onPointerdown: this.onPointerdown, onPointermove: this.onPointermove,
                                onPointerup: this.onPointerup, onPointercancel: this.onPointerup, onDblclick: this.onDblclick, onWheel: this.onWheel }, slides.map(([by, one]) => this.drawSlide(by, one))),
                            side(-1, "chevron_left", L("Previous##Item")), side(1, "chevron_right", L("Next##Item")),
                            this.isWaiting ? h("div", { class: "m-media-wait" }, [h(part("q-spinner"), { size: "40px", color: "white" })]) : null
                        ]),
                        this.hasDetails && this.showDetails ? h("aside", { class: "m-media-details", "aria-label": L("Details") }, slots.details({ item })) : null
                    ]),
                    h("div", { class: "m-visually-hidden", role: "status", "aria-live": "polite" }, this.said)
                ]);
            }
        },
        render() {
            // a page may keep what is shown in its address: a new one closes nothing, and a page that is left takes the viewer with it
            return h(part("q-dialog"), { modelValue: this.isOpen, maximized: true, noRouteDismiss: true, transitionShow: "fade", transitionHide: "fade", "aria-label": this.label || L("Photo"), onShow: this.onShown, onBeforeShow: () => this.$nextTick(() => this.onShown()), onHide: this.onHidden,
                "onUpdate:modelValue": (isOpen) => { if (!isOpen) this.close(); } }, { default: () => this.drawAll() });
        }
    };

    views.components = { "m-media-grid": Grid, "m-media-viewer": Viewer, "m-media-picture": Picture };
    if (typeof module !== "undefined" && module.exports) module.exports = views;
})(globalThis);
