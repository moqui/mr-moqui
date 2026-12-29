/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Floats in the /qapps shell (plans/archive/Terminal-Fancy.md §10, D12, D13, D17): windows over the shell that are not
 * dialogs. They are not modal, several are open at once, they move and resize by pointer events (mouse, touch and pen)
 * and by keys, snap to halves and quarters, tile, cascade and minimize. The word is float: "panel" already names the
 * tray panel, the record panels and the layout panels.
 *
 *   - moqui.floats, the store: the kinds of content that float (register), the windows (state.floats: id, kind, key, title,
 *     x, y, w, h, z, minimized, maximized, hidden), what opens, docks, closes, raises and arranges them, and the places kept
 *     in sessionStorage, separately per account and window;
 *   - m-float-layer, in the shell's root outside #m-canvas: a fixed layer over the page, the header and the drawers, below
 *     dialogs, menus, notices and the call's ring bar. It draws what the store lists and holds no content of its own; the
 *     minimized windows are chips in a strip at its bottom, beside the Arrange menu;
 *   - m-float, one window: a title bar (the kind's icon or status dot, the title, a badge; Minimize, Maximize, Dock, Close),
 *     eight resize grips, and an empty body element with a stable id.
 *
 * Content comes to the window; the window never makes it (D17). The owner of a piece of content keeps its component where it is
 * in the component tree and moves its element into the body: a Vue teleport,
 *     <teleport :to="floats.target(kind, key) || 'body'" :disabled="!floats.target(kind, key)">
 * or, for content that is an element of its own (a terminal), floats.whenReady(kind, key) and appendChild. target answers the
 * body's selector only once the body is mounted, so a teleport never names an element that is not there yet (Vue 3.5 resolves
 * a teleport's target when its to changes, which is why to changes with it). Nothing is mounted again, so a draft, a run or a
 * screen survives the move; a moved element loses its scroll position, and each kind puts its own back.
 *
 * Below 600 px, and on a density="handheld" screen, nothing floats (§10.8): open answers false, canFloat() says so for an
 * owner's Undock button, and the windows open when the page narrows are docked, closed.
 *
 * Loaded after MoquiLib.js and before WebrootVue.qvt.js (qapps.xml): its components are in moqui.qvtComponents, which
 * WebrootVue.qvt.js registers and precompiles into WebrootVue.qvt.render.js. Its tests are test/client/WebrootFloats.spec.js.
 */
// hemp: webroot:outline/AppearanceDialog
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);

    const STORE_KEY = "moqui.floats";
    // nothing floats in a viewport narrower than this (§10.8)
    const MIN_VIEWPORT = 600;
    // a drag whose pointer is this close to an edge snaps to that half, and this close to a corner along an edge to its quarter
    const EDGE = 16;
    const CORNER = 96;
    // an open strip above or below the page has landing zones of its own (stripZone): each an eighth of its width, this far from
    // the strip's outer edge and from the page, so a title bar resting at either is outside them
    const STRIP_MARGIN = 48;
    // CSS pixels from the bottom for following a taller viewport, or from a line for a resize grip.
    const MAGNET = 16;
    // what an arrow key moves or resizes a window by, the gap arranging leaves, and the offset of a cascade
    const STEP = 16;
    const GAP = 8;
    const CASCADE = 32;
    // a pointer that moves less than this has clicked, not dragged
    const SLOP = 3;
    const MIN_SIZE = { w: 240, h: 160 };
    const EDGES = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];
    const FOCUSABLE = "[autofocus], textarea, input:not([type=hidden]), select, [contenteditable=true], button, a[href], [tabindex]:not([tabindex='-1'])";

    const placeKey = (kind, key) => kind + "|" + (key || "");
    const idOf = (kind, key) => kind + (key ? ":" + key : "");
    // an id as an element id and a selector: letters, digits, - and _
    const domIdOf = (id) => String(id).replace(/[^A-Za-z0-9_-]/g, "-");
    const valueOf = (value, key, float) => (typeof value === "function" ? value(key, float) : value);
    const edgeNames = ["top", "bottom"];
    const pageMinimum = 360;
    const edgeOf = (zone) => zone && zone.split("-")[0];
    const validSnap = (zone) => typeof zone === "string" && /^(top|bottom)(-left|-right|-free)?$/.test(zone);
    const freeSnap = (zone) => zone === "top-free" || zone === "bottom-free";
    const edgeMinimum = (f) => Math.max(200, floats.kinds[f.kind]?.minSize?.h || MIN_SIZE.h);
    const edgesOf = (saved) => Object.fromEntries(edgeNames.map((name) => {
        const edge = saved?.[name];
        const height = num(edge?.height) ? Math.max(0, Math.round(edge.height)) : 0;
        return [name, {height, last: num(edge?.last) && edge.last > 0 ? Math.round(edge.last) : height || 360}];
    }));
    const storage = () => { try { return root.sessionStorage || null; } catch (err) { return null; } };
    const storeKey = (account = floats.account) => {
        const key = STORE_KEY + (account ? "." + account : "");
        return moqui.scopedKey ? moqui.scopedKey(key) : key;
    };
    const rectOf = (obj) => ({ x: Math.round(obj.x), y: Math.round(obj.y), w: Math.round(obj.w), h: Math.round(obj.h) });
    const num = (value) => typeof value === "number" && isFinite(value);

    const floats = {
        labels: { minimize: "Minimize", maximize: "Maximize", restore: "Restore", dock: "Dock", close: "Close", arrange: "Arrange windows",
            tile: "Tile", cascade: "Cascade", column: "Column at the right", minimizeAll: "Minimize all", windows: "Floating windows",
            moveKeys: "arrow keys move, Shift and arrow keys resize", show: "Show", gather: "Gather" },
        EDGES,
        MIN_VIEWPORT,
        // the kinds by name: their definitions, functions and all, not reactive
        kinds: {},
        // the windows in the order they opened (never reordered: a moved element loses its scroll, so z orders them); the
        // bodies mounted (ready, by id); the snap outline of a drag; the area the windows keep to; a handheld screen
        state: reactive({ floats: [], ready: {}, snap: null, edges: edgesOf(), reserved: {top: 0, bottom: 0}, area: { x: 0, y: 0, w: 0, h: 0 }, handheld: false }),
        // what the storage had at load: the places by kind and key (also of windows docked since), and the windows that were
        // floating, which their kinds open again when they register (wasFloated)
        saved: { places: {} },
        restoring: {},
        loaded: false, account: "",
        bindAccount(userId) {
            const account = userId || "";
            if (account !== floats.account) {
                floats.account = account;
                floats.state.floats.splice(0);
                floats.load(true);
            }
        },
        waiters: [],

        // ---- kinds ----

        // A kind of content that floats (§10.1). def:
        //   title, icon, badge, dot: a value or a function (key, float) of the window's title, icon, count badge and status dot
        //     (a dot is a color name: positive, warning, negative, grey), read at each render so a reactive count shows;
        //   defaultSize {w, h}, minSize {w, h}; place "right" (at the right below the header), "bottom-right" (in
        //     that corner, clear of a page's action buttons, which are at its top right) or "center" (the default);
        //   dock(shown, key, float): put the content back where it lives, shown there or closed; the window is gone by then;
        //   inReach: true when Assist may read the floated content (§10.7, D18), false or absent when it may not;
        //   opensItself: true for a window the user did not open, which leaves the keys where they are: a region and not a dialog;
        //   focus(key, bodyEl): give the content the keys (the first focusable element of the body otherwise);
        //   gatherLabel: an Arrange item that docks every window of the kind (§10.4's Gather);
        //   home(key, float): where the content docks, measured when a drag starts: {rect, edge}, or null for nowhere now. A
        //     window dragged to that edge of the area (left, right, top or bottom; outside the corners and the open strips), or
        //     with no edge onto the rect, shows the rect as a Dock outline and docks at the drop, in place of that edge's snap (§15);
        //   overModal(): true while the kind's window is to be used over a modal dialog (Assist beside a page's dialog): the layer
        //     goes over the dialogs and the other windows are hidden until it answers false (overKind);
        //   close(key, float): Close asked; true keeps the window, minimized, instead of ending it (a call goes on, Terminal-Fancy2
        //     §4.8).
        // Registering again replaces the definition. A kind asks wasFloated(kind, key) and opens itself when it was.
        register(kind, def) {
            floats.load();
            floats.kinds[kind] = Object.assign({ minSize: MIN_SIZE, defaultSize: { w: 400, h: 480 }, place: "center" }, def || {});
            return floats.kinds[kind];
        },
        // whether this (kind, key) was floating when the page was last left, and has not been opened or docked since
        wasFloated(kind, key) {
            floats.load();
            return !!floats.restoring[placeKey(kind, key)] && floats.canFloat();
        },

        // ---- the windows ----

        find(kind, key) { return floats.state.floats.find((f) => f.kind === kind && f.key === (key || "")) || null; },
        get(id) { return floats.state.floats.find((f) => f.id === id) || null; },
        // the element ids of a window and of its body
        domId(id) { return "m-float-" + domIdOf(id); },
        bodyId(id) { return "m-float-body-" + domIdOf(id); },
        // The teleport target of a (kind, key): the body's selector once its window is open and its body mounted, else null.
        target(kind, key) {
            const f = floats.find(kind, key);
            return f && floats.state.ready[f.id] ? "#" + floats.bodyId(f.id) : null;
        },
        bodyOf(kind, key) {
            const f = floats.find(kind, key);
            return f && floats.state.ready[f.id] && root.document ? root.document.getElementById(floats.bodyId(f.id)) : null;
        },
        // A promise of the body element of a (kind, key), for content that moves its own element; null when the window closes
        // before its body is there.
        whenReady(kind, key) {
            const now = floats.bodyOf(kind, key);
            if (now) return Promise.resolve(now);
            if (!floats.find(kind, key)) return Promise.resolve(null);
            return new Promise((resolve) => floats.waiters.push({ kind, key: key || "", resolve }));
        },
        // m-float's mount and unmount of its body
        bodyReady(id, on) {
            const s = floats.state;
            if (on) s.ready[id] = true; else delete s.ready[id];
            const f = floats.get(id);
            floats.waiters = floats.waiters.filter((waiter) => {
                const mine = f && waiter.kind === f.kind && waiter.key === f.key;
                if (!mine && floats.find(waiter.kind, waiter.key)) return true;
                waiter.resolve(mine && on ? floats.bodyOf(f.kind, f.key) : null);
                return false;
            });
        },
        // the shown title, icon, badge and dot of a window, from its kind
        titleOf(f) { const def = floats.kinds[f.kind] || {}; return String(valueOf(def.title, f.key, f) || f.title || f.kind); },
        iconOf(f) { const def = floats.kinds[f.kind] || {}; return valueOf(def.icon, f.key, f) || "sym_o_select_window"; },
        badgeOf(f) { const def = floats.kinds[f.kind] || {}; const value = valueOf(def.badge, f.key, f); return value ? String(value) : ""; },
        dotOf(f) { const def = floats.kinds[f.kind] || {}; return valueOf(def.dot, f.key, f) || ""; },
        // a kind's own buttons on the title bar, before Minimize: [{icon, label, run(key, float)}] (a terminal's End session)
        actionsOf(f) { const def = floats.kinds[f.kind] || {}; const list = valueOf(def.actions, f.key, f); return Array.isArray(list) ? list : []; },

        // Whether anything may float now: a viewport 600 px or wider and not a handheld screen (§10.8).
        canFloat() {
            const s = floats.state;
            if (!s.area.w) floats.measure();
            return s.area.w >= MIN_VIEWPORT && !s.handheld && !(moqui && moqui.currentScreenDensity === "handheld");
        },

        // Open a window of (kind, key), or raise the one open (its id). options: title; rect {x, y, w, h}; restore, to take the
        // kept order, minimized, maximized and hidden of before the load. Answers the id, or false when the kind is unknown or
        // nothing may float.
        open(kind, key, options) {
            floats.load();
            // measured again: at the layer's mount the header may not be laid out yet, and a window must not cover it
            floats.measure();
            const def = floats.kinds[kind];
            const k = key || "";
            if (!def) return false;
            const existing = floats.find(kind, k);
            if (existing) { floats.focus(existing.id); return existing.id; }
            if (!floats.canFloat()) return false;
            const opts = options || {};
            const pk = placeKey(kind, k);
            const was = opts.restore ? floats.restoring[pk] : null;
            delete floats.restoring[pk];
            const s = floats.state;
            const place = opts.rect || floats.saved.places[pk] || floats.defaultRect(def);
            const rect = floats.clampRect(place, s.area, def.minSize);
            // a window's title and data (a screen's, a record panel's) come back after a load with the window
            const title = String(opts.title || (was && was.title) || "");
            const data = opts.data !== undefined ? opts.data : was ? was.data : undefined;
            const f = { id: idOf(kind, k), kind, key: k, title, data, x: rect.x, y: rect.y, w: rect.w, h: rect.h,
                z: floats.topZ() + 1, minimized: !!(was && was.minimized), maximized: !!(was && was.maximized), hidden: !!(was && was.hidden), restoreRect: null };
            if (was && num(was.z)) f.z = was.z;
            f.snap = validSnap(was?.snap) ? was.snap : null;
            f.edgeGap = was?.edgeGap;
            f.collapsed = !!(f.snap && was.collapsed);
            floats.fitSnap(f);
            s.floats.push(f);
            floats.save();
            return f.id;
        },
        // Close: the content docks closed (§10.2: closing a float ends nothing). Dock: it docks and shows where it lives.
        close(id) {
            const f = floats.get(id);
            const def = f && floats.kinds[f.kind];
            if (def && typeof def.close === "function" && def.close(f.key, f)) return floats.minimize(id);
            return floats.end(id, false);
        },
        dock(id) { return floats.end(id, true); },
        // The window goes first and then the kind docks its content, so a dock that opens the content where it lives (the tray
        // on a tab) finds it no longer floating.
        end(id, shown) {
            const f = floats.get(id);
            if (!f) return false;
            const s = floats.state;
            floats.saved.places[placeKey(f.kind, f.key)] = rectOf(f.restoreRect || f);
            delete floats.restoring[placeKey(f.kind, f.key)];
            s.floats.splice(s.floats.indexOf(f), 1);
            delete s.ready[id];
            if (s.snap && s.snap.id === id) s.snap = null;
            floats.bodyReady(id, false);
            floats.save();
            const def = floats.kinds[f.kind];
            if (def && def.dock) def.dock(shown, f.key, f);
            return true;
        },
        // every window docked, shown or closed; of one kind when it is given
        dockAll(shown, kind) {
            floats.state.floats.filter((f) => !kind || f.kind === kind).map((f) => f.id).forEach((id) => floats.end(id, shown));
        },
        // Hidden: still a float (Assist's Mod+J, a header button), drawn nowhere and its body still mounted. Shown again by show
        // or focus.
        hide(id) { const f = floats.get(id); if (!f) return false; f.hidden = true; floats.save(); return true; },
        show(id) {
            const f = floats.get(id);
            if (!f) return false;
            if (f.collapsed) {
                // Restoring a chip while the target is gone brings it back as a free window.
                floats.release(f);
            }
            f.hidden = false;
            f.minimized = false;
            floats.raise(id);
            return true;
        },
        minimize(id) { const f = floats.get(id); if (!f) return false; f.minimized = true; f.collapsed = false; floats.save(); return true; },
        // whether a window is shown: not hidden and not minimized
        shown(f) { return !!f && !f.hidden && !f.minimized; },
        // the kind whose window is over the modal dialogs now (its overModal), else null
        overKind() {
            if (!floats.state.floats.length) return null;
            return Object.keys(floats.kinds).find((kind) => typeof floats.kinds[kind].overModal === "function" && floats.kinds[kind].overModal()) || null;
        },
        topZ() { return floats.state.floats.reduce((top, f) => Math.max(top, f.z || 0), 0); },
        isTop(f) {
            const shown = floats.state.floats.filter((one) => floats.shown(one));
            return !!f && floats.shown(f) && shown.every((one) => one === f || one.z < f.z);
        },
        // to the top of the order; the order is kept small
        raise(id) {
            const f = floats.get(id);
            if (!f) return false;
            if (!floats.isTop(f) || !floats.shown(f)) f.z = floats.topZ() + 1;
            if (f.z > 1000) floats.state.floats.slice().sort((a, b) => a.z - b.z).forEach((one, index) => { one.z = index + 1; });
            floats.save();
            return true;
        },
        // Shown, raised and the content given the keys (§10.2: a click raises the window and gives its content the keys).
        focus(id) {
            if (!floats.show(id)) return false;
            floats.focusContent(id);
            return true;
        },
        focusContent(id) {
            const f = floats.get(id);
            if (!f || !root.document) return;
            const def = floats.kinds[f.kind] || {};
            root.setTimeout(() => {
                const body = root.document.getElementById(floats.bodyId(id));
                if (!body) return;
                if (def.focus && def.focus(f.key, body) !== false) return;
                if (body.contains(root.document.activeElement)) return;
                // without scrolling: the content stays where its reader left it
                const first = body.querySelector(FOCUSABLE);
                if (first && first.focus) first.focus({ preventScroll: true });
                else { body.setAttribute("tabindex", "-1"); body.focus({ preventScroll: true }); }
            }, 0);
        },
        // The header button of a floated piece of content (§10.5, §10.6): a hidden or minimized window shows, one under another
        // is raised, the top one hides. With none open, one opens. Answers the id, or false.
        toggle(kind, key) {
            const f = floats.find(kind, key);
            if (!f) return floats.open(kind, key);
            if (!floats.shown(f) || !floats.isTop(f)) floats.focus(f.id);
            else floats.hide(f.id);
            return f.id;
        },
        maximize(id, on) {
            const f = floats.get(id);
            if (!f) return false;
            f.maximized = on === undefined ? !f.maximized : !!on;
            if (!f.maximized && f.snap) floats.fitSnap(f);
            else if (f.maximized && !f.snap && f.restoreRect) floats.release(f);
            floats.raise(id);
            return true;
        },
        // Ids of the bodies Assist may reach (§10.7): the shown windows of a kind that says inReach, with their body there.
        reach() {
            const s = floats.state;
            return s.floats.filter((f) => floats.shown(f) && s.ready[f.id] && (floats.kinds[f.kind] || {}).inReach).map((f) => floats.bodyId(f.id));
        },

        // ---- the area and the geometry (pure: the specs check them) ----

        // the viewport above the shell's foot (moqui.footHeight), and the bottom of its header (#top), which the windows keep below; a
        // spec replaces it
        viewport() {
            const doc = root.document;
            const header = doc && doc.getElementById ? doc.getElementById("top") : null;
            const top = header && header.getBoundingClientRect ? Math.max(0, Math.round(header.getBoundingClientRect().bottom)) : 0;
            return { w: root.innerWidth || 0, h: (root.innerHeight || 0) - (moqui.footHeight || 0), top };
        },
        measure() {
            const view = floats.viewport();
            const top = Math.min(view.top || 0, Math.max(0, view.h - 200));
            const s = floats.state, previousBottom = s.area.y + s.area.h;
            // A free window resting near the lower edge follows that edge down with its gap intact.
            // Compare viewport bottoms, since a wrapping header can also change the available height.
            if (view.h > previousBottom) {
                for (const f of s.floats) {
                    if (f.snap || f.restoreRect || f.maximized) continue;
                    const gap = previousBottom - (f.y + f.h);
                    if (gap >= 0 && gap <= MAGNET) f.y = view.h - gap - f.h;
                }
            }
            s.area = { x: 0, y: top, w: view.w, h: Math.max(0, view.h - top) };
            floats.layout();
            return floats.state.area;
        },
        // A browser resize: the windows stay inside the viewport; a viewport that can no longer float docks them, closed.
        onViewport(save = true) {
            const area = floats.measure();
            if (!floats.canFloat()) { floats.dockAll(false); return; }
            floats.state.floats.forEach((f) => {
                const def = floats.kinds[f.kind] || {};
                Object.assign(f, floats.clampRect(f, area, def.minSize));
                if (f.restoreRect) f.restoreRect = floats.clampRect(f.restoreRect, area, def.minSize);
            });
            if (save) floats.save();
        },
        // the handheld screen of the root (m-float-layer watches it): nothing floats while it is shown
        setHandheld(on) {
            floats.state.handheld = !!on;
            floats.layout();
            if (on) floats.dockAll(false);
        },
        // Heights in edges are the user's preference. Effective heights shrink together on a shorter
        // monitor. The float layer always spans the entire area below the header.
        layout() {
            const s = floats.state, {top, bottom} = s.edges;
            const total = top.height + bottom.height;
            const room = s.area.w >= MIN_VIEWPORT && !s.handheld && moqui.currentScreenDensity !== "handheld"
                ? Math.max(0, s.area.h - pageMinimum) : 0;
            const space = Math.min(total, room);
            s.reserved.top = total ? Math.round(space * top.height / total) : 0;
            s.reserved.bottom = space - s.reserved.top;
            const body = root.document?.body;
            if (body) {
                body.classList.toggle("m-layout-open", space > 0);
                body.style.setProperty("--m-layout-top", s.reserved.top + "px");
                body.style.setProperty("--m-layout-bottom", s.reserved.bottom + "px");
                body.style.setProperty("--m-layout-height", (s.area.h - space) + "px");
            }
            s.floats.forEach(floats.fitSnap);
        },
        edgeLimit(name) {
            const s = floats.state;
            return Math.max(0, s.area.h - pageMinimum - s.reserved[name === "top" ? "bottom" : "top"]);
        },
        // Capture the facing edges once per gesture. Passing another window mid-drag must
        // not pick it up. The outer gap stays fixed, including across a collapse and reload.
        edgeGroup(name) {
            const {area, reserved, floats: windows} = floats.state;
            const top = name === "top", bottom = area.y + area.h;
            const line = top ? area.y + reserved.top : bottom - reserved.bottom;
            const followers = [];
            let minimum = 0;
            for (const f of windows) {
                if (f.maximized || f.hidden || (f.minimized && !f.collapsed)) continue;
                if (f.snap && edgeOf(f.snap) !== name) continue;
                if (f.snap && !freeSnap(f.snap)) {
                    minimum = Math.max(minimum, edgeMinimum(f));
                    continue;
                }
                const facing = top ? f.y + f.h : f.y;
                if (!f.snap && (f.restoreRect || !reserved[name] || Math.abs(facing - line) > MAGNET)) continue;
                const gap = f.snap ? f.edgeGap || 0 : top ? f.y - area.y : bottom - f.y - f.h;
                minimum = Math.max(minimum, edgeMinimum(f) + gap);
                const before = {y: f.y, h: f.h, snap: f.snap, edgeGap: f.edgeGap, collapsed: f.collapsed, minimized: f.minimized};
                followers.push({f, gap, before});
            }
            return {followers, minimum};
        },
        setEdge(name, value, save = true, group) {
            const s = floats.state;
            if (!edgeNames.includes(name) || !num(value)) return;
            const edge = s.edges[name];
            const {followers, minimum} = group || floats.edgeGroup(name);
            const limit = floats.edgeLimit(name);
            let height = Math.max(0, Math.min(Math.round(value), limit));
            // Keep the whole row visible or close it. Arrow keys step onto the minimum
            // before closing and reopen directly to a usable height.
            if (height && height < minimum) {
                if (minimum > limit) height = height < s.reserved[name] ? 0 : s.reserved[name];
                else height = height < s.reserved[name] && s.reserved[name] <= minimum ? 0 : minimum;
            }
            // During a temporary viewport reduction the stored heights can exceed the available
            // room. A key at the limit must not change either preference. On a real adjustment
            // hold the opposite boundary at its visible position.
            if (height === s.reserved[name] && edge.height !== height) return;
            const other = name === "top" ? "bottom" : "top";
            if (height !== s.reserved[name]) {
                s.edges[other].height = s.reserved[other];
                for (const {f, gap} of followers) {
                    f.snap = name + "-free";
                    f.edgeGap = gap;
                }
            }
            edge.height = height;
            if (height && save) edge.last = height;
            floats.layout();
            if (save) floats.save();
        },
        toggleEdge(name) {
            const edge = floats.state.edges[name];
            floats.setEdge(name, edge.height ? 0 : edge.last);
        },
        edgeKey(name, event) {
            const key = event.key;
            if (key === "Enter" || key === " ") floats.toggleEdge(name);
            else if (key === "Home" || key === "End") floats.setEdge(name, key === "Home" ? 0 : floats.edgeLimit(name));
            else if (key === "ArrowDown" || key === "ArrowUp") {
                const step = (key === "ArrowDown") === (name === "top") ? STEP : -STEP;
                floats.setEdge(name, floats.state.reserved[name] + step);
            } else return;
            event.preventDefault();
        },
        edgeStart(name, event) {
            if (!primary(event)) return;
            event.preventDefault();
            const s = floats.state, before = edgesOf(s.edges), start = s.reserved[name], y0 = event.clientY;
            const group = floats.edgeGroup(name);
            // A shorter viewport may already have compressed a snapped row below its
            // preferred height. Pulling outward at that limit must never close it.
            const minimum = Math.min(group.minimum, floats.edgeLimit(name));
            let opening = start < minimum;
            const move = (_, y, save) => {
                if (Math.abs(y - y0) < SLOP && start === s.reserved[name]) return;
                let height = start + (name === "bottom" ? y0 - y : y - y0);
                // An empty area can be any height. With tools, hold the last usable size
                // across the magnet, then jump straight to zero without a blank strip.
                if (height >= minimum) opening = false;
                if (height < Math.min(EDGE, start || EDGE) || (!opening && height < minimum - MAGNET)) height = 0;
                else if (minimum && height <= minimum + MAGNET) height = minimum;
                floats.setEdge(name, height, save, group);
            };
            track(event, {
                move: (x, y) => move(x, y, false),
                end: (x, y) => move(x, y, true),
                cancel: () => {
                    for (const item of group.followers) Object.assign(item.f, item.before);
                    s.edges = before;
                    floats.layout();
                }
            });
        },
        // What a window tiled in an open strip takes: its full width (top, bottom) or a half. Null for a closed strip.
        edgeRect(zone) {
            const side = edgeOf(zone), {area, reserved} = floats.state;
            const h = reserved[side];
            if (!h) return null;
            const half = Math.floor(area.w / 2);
            const x = zone.endsWith("-right") ? half : 0;
            return { x, y: side === "top" ? area.y : area.y + area.h - h, w: zone === side ? area.w : x ? area.w - x : half, h };
        },
        targetRect(f, zone) {
            if (!zone) return null;
            const edge = floats.edgeRect(zone);
            const rect = edge || floats.snapRect(zone, floats.state.area);
            const min = floats.kinds[f.kind]?.minSize || MIN_SIZE;
            return rect.w >= min.w && rect.h >= (edge ? edgeMinimum(f) : min.h) ? rect : null;
        },
        fitSnap(f) {
            if (!f.snap || f.maximized) return;
            // A custom-width window keeps its opposite edge. Remember the side only while
            // collapsed, so another drag can restore it without turning it into a half or tile.
            if (freeSnap(f.snap)) {
                const {area, reserved} = floats.state;
                const gap = num(f.edgeGap) ? Math.max(0, f.edgeGap) : 0;
                const height = reserved[edgeOf(f.snap)] - gap;
                if (height >= edgeMinimum(f)) {
                    f.h = height;
                    if (f.collapsed) f.minimized = f.collapsed = false;
                } else if (!f.minimized) {
                    f.minimized = f.collapsed = true;
                }
                const y = f.snap === "top-free" ? area.y + gap : area.y + area.h - gap - f.h;
                f.y = Math.max(area.y, Math.min(y, area.y + area.h - f.h));
                if (!f.collapsed) f.snap = null;
                return;
            }
            if (!f.restoreRect) f.restoreRect = rectOf(f);
            const rect = floats.edgeRect(f.snap) && floats.targetRect(f, f.snap);
            if (rect) {
                Object.assign(f, rect);
                if (f.collapsed) f.minimized = f.collapsed = false;
            } else if (!f.minimized) {
                f.minimized = f.collapsed = true;
            }
        },
        release(f) {
            if (f.restoreRect) Object.assign(f, f.restoreRect);
            f.restoreRect = f.snap = null;
            f.collapsed = false;
        },
        defaultRect(def) {
            const area = floats.state.area;
            const size = def.defaultSize || { w: 400, h: 480 };
            const w = Math.min(size.w, area.w - 2 * GAP);
            const h = Math.min(size.h, area.h - 2 * GAP);
            const [atRight, atBottom] = [def.place === "right" || def.place === "bottom-right", def.place === "bottom-right"];
            let x = atRight ? area.x + area.w - w - GAP : area.x + Math.round((area.w - w) / 2);
            let y = atBottom ? area.y + area.h - h - GAP : atRight ? area.y + GAP : area.y + Math.round((area.h - h) / 3);
            // a window opened where another already is goes down and in a step, so both can be seen
            while (floats.state.floats.some((f) => Math.abs(f.x - x) < 4 && Math.abs(f.y - y) < 4)) {
                x += atRight ? -CASCADE : CASCADE;
                y += atBottom ? -CASCADE : CASCADE;
            }
            return { x, y, w, h };
        },
        // a rect inside the area: no smaller than the minimum (unless the area is), no larger than the area
        clampRect(rect, area, min) {
            const least = min || MIN_SIZE;
            const w = Math.round(Math.min(Math.max(num(rect.w) ? rect.w : least.w, Math.min(least.w, area.w)), area.w));
            const h = Math.round(Math.min(Math.max(num(rect.h) ? rect.h : least.h, Math.min(least.h, area.h)), area.h));
            const x = Math.round(Math.min(Math.max(num(rect.x) ? rect.x : area.x, area.x), area.x + area.w - w));
            const y = Math.round(Math.min(Math.max(num(rect.y) ? rect.y : area.y, area.y), area.y + area.h - h));
            return { x, y, w, h };
        },
        // §10.3: a pointer at an edge snaps to that half, near a corner along an edge to that quarter; null elsewhere
        snapZone(px, py, area) {
            const left = px <= area.x + EDGE, right = px >= area.x + area.w - EDGE;
            const top = py <= area.y + EDGE, bottom = py >= area.y + area.h - EDGE;
            const nearLeft = px <= area.x + CORNER, nearRight = px >= area.x + area.w - CORNER;
            const nearTop = py <= area.y + CORNER, nearBottom = py >= area.y + area.h - CORNER;
            if ((left && nearTop) || (top && nearLeft)) return "top-left";
            if ((right && nearTop) || (top && nearRight)) return "top-right";
            if ((left && nearBottom) || (bottom && nearLeft)) return "bottom-left";
            if ((right && nearBottom) || (bottom && nearRight)) return "bottom-right";
            if (left) return "left";
            if (right) return "right";
            if (top) return "top";
            if (bottom) return "bottom";
            return null;
        },
        // The zone of a pointer over an open strip, which has its own in place of the edges' and corners': undefined outside the
        // strips; the strip's half around the middle of its left or right half, its full width around its center; null elsewhere,
        // out to the edges and into the corners, where the window stays as it is dragged. rect is the window under the pointer,
        // before it is kept inside the area: one that just rests on the outer edge stays free too, wherever its bar is.
        stripZone(px, py, area, reserved, rect) {
            const bottom = area.y + area.h;
            const side = reserved.top && py < area.y + reserved.top ? "top" : reserved.bottom && py >= bottom - reserved.bottom ? "bottom" : null;
            if (!side) return undefined;
            const depth = side === "top" ? py - area.y : bottom - py;
            if (depth < STRIP_MARGIN || depth > reserved[side] - STRIP_MARGIN) return null;
            const gap = side === "top" ? rect.y - area.y : bottom - rect.y - rect.h;
            if (Math.abs(gap) <= MAGNET) return null;
            const near = (part) => Math.abs(px - area.x - area.w * part) <= area.w / 16;
            return near(1 / 4) ? side + "-left" : near(1 / 2) ? side : near(3 / 4) ? side + "-right" : null;
        },
        snapRect(zone, area) {
            const halfW = Math.round(area.w / 2), halfH = Math.round(area.h / 2);
            const x = zone.indexOf("right") >= 0 ? area.x + area.w - halfW : area.x;
            const y = zone.indexOf("bottom") >= 0 ? area.y + area.h - halfH : area.y;
            const w = zone === "top" || zone === "bottom" ? area.w : halfW;
            const h = zone === "left" || zone === "right" ? area.h : halfH;
            return { x, y, w, h };
        },
        // The kind's home for a window (def.home), or null: a rect with a size, and an edge of the area or none.
        homeOf(f) {
            const def = floats.kinds[f.kind];
            if (!def || typeof def.home !== "function") return null;
            let home = null;
            try { home = def.home(f.key, f); } catch (err) { home = null; }
            const rect = home && home.rect;
            if (!rect || !num(rect.x) || !num(rect.y) || !(rect.w > 0) || !(rect.h > 0)) return null;
            return { rect: rectOf(rect), edge: ["left", "right", "top", "bottom"].indexOf(home.edge) >= 0 ? home.edge : null };
        },
        // whether a drag at (x, y), in snap zone `zone`, is at the window's home
        atHome(home, zone, x, y) {
            if (!home) return false;
            if (home.edge) return zone === home.edge;
            const r = home.rect;
            return x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
        },
        // a window in a snap zone; its place before is kept, for a drag out of it and for Dock
        snapTo(id, zone, before) {
            const f = floats.get(id);
            if (!f) return false;
            const target = floats.targetRect(f, zone);
            if (!target) return false;
            f.restoreRect = rectOf(before || f.restoreRect || f);
            f.snap = floats.edgeRect(zone) ? zone : null;
            f.collapsed = f.maximized = false;
            Object.assign(f, target);
            floats.save();
            return true;
        },

        // ---- gestures: the pointer handlers of m-float call these, and a spec can too ----

        // A drag of the title bar from (cx, cy): move(x, y) for each pointer move, end(x, y) at the drop. A window maximized or
        // snapped takes its own size again under the pointer, at the same fraction of its width. The snap outline shows while
        // the pointer is in a zone; the drop takes it.
        beginMove(id, cx, cy) {
            const f = floats.get(id);
            const s = floats.state;
            const gesture = { moved: false, zone: null, move() {}, end() { return gesture; }, cancel() {} };
            if (!f) return gesture;
            const min = (floats.kinds[f.kind] || {}).minSize;
            let start = rectOf(f.maximized ? s.area : f);
            // where the kind docks, measured once the drag has begun
            let home;
            gesture.move = (x, y) => {
                if (!gesture.moved && Math.abs(x - cx) < SLOP && Math.abs(y - cy) < SLOP) return;
                if (!gesture.moved) {
                    gesture.moved = true;
                    if (f.maximized || f.restoreRect) {
                        const own = f.restoreRect || rectOf(f);
                        const fraction = start.w ? (cx - start.x) / start.w : 0.5;
                        start = { x: cx - fraction * own.w, y: start.y, w: own.w, h: own.h };
                        f.maximized = false;
                        floats.release(f);
                        f.w = own.w;
                        f.h = own.h;
                    }
                }
                const dragged = { x: start.x + x - cx, y: start.y + y - cy, w: start.w, h: start.h };
                const rect = floats.clampRect(dragged, s.area, min);
                f.x = rect.x;
                f.y = rect.y;
                if (home === undefined) home = floats.homeOf(f);
                const strip = floats.stripZone(x, y, s.area, s.reserved, dragged);
                const zone = strip === undefined ? floats.snapZone(x, y, s.area) : strip;
                // a home at an edge is at the window's edge zones, never over an open strip, whose zones have the same names
                if (floats.atHome(home, strip === undefined ? zone : null, x, y)) {
                    gesture.zone = "home";
                    s.snap = { id, zone: "home", rect: rectOf(home.rect) };
                } else {
                    const target = floats.targetRect(f, zone);
                    gesture.zone = target ? zone : null;
                    s.snap = target ? { id, zone, rect: target } : null;
                }
            };
            gesture.end = (x, y) => {
                if (num(x) && num(y)) gesture.move(x, y);
                s.snap = null;
                if (gesture.moved && gesture.zone === "home") {
                    // its place before the drag is the one kept for the next time it floats
                    Object.assign(f, floats.clampRect(start, s.area, min));
                    floats.dock(id);
                } else if (gesture.moved && gesture.zone) floats.snapTo(id, gesture.zone, floats.clampRect(start, s.area, min));
                else floats.save();
                return gesture;
            };
            gesture.cancel = () => { s.snap = null; Object.assign(f, floats.clampRect(start, s.area, min)); floats.save(); };
            return gesture;
        },
        // A resize by an edge or corner grip (n, s, e, w, ne, nw, se, sw), kept to the kind's minimum and the area.
        beginResize(id, edge, cx, cy) {
            const f = floats.get(id);
            const s = floats.state;
            const gesture = { moved: false, move() {}, end() { return gesture; }, cancel() {} };
            if (!f) return gesture;
            const min = (floats.kinds[f.kind] || {}).minSize || MIN_SIZE;
            const start = rectOf(f.maximized ? s.area : f);
            if (f.maximized) { f.maximized = false; Object.assign(f, start); }
            gesture.move = (x, y) => {
                gesture.moved = gesture.moved || Math.abs(x - cx) >= SLOP || Math.abs(y - cy) >= SLOP;
                if (!gesture.moved) return;
                Object.assign(f, floats.resized(start, edge, x - cx, y - cy, s.area, min, s.reserved));
                f.snap = f.restoreRect = null;
            };
            gesture.end = (x, y) => { if (num(x) && num(y)) gesture.move(x, y); floats.save(); return gesture; };
            gesture.cancel = () => { Object.assign(f, start); floats.save(); };
            return gesture;
        },
        // Align only the dragged sides. Magnetism is for pointer gestures, so one keyboard step
        // (also 16 px) can always move off a line. A resize never attaches a window to a snap zone.
        resized(start, edge, dx, dy, area, min, reserved) {
            let { x, y, w, h } = start;
            const right = x + w, bottom = y + h;
            const align = (value, low, high, lines) => {
                const line = lines.find(at => at >= low && at <= high && Math.abs(at - value) <= MAGNET);
                return line ?? Math.min(Math.max(value, low), high);
            };
            // Match edgeRect's center seam even when the viewport is an odd number of pixels wide.
            const columns = reserved && dx ? [area.x + Math.round(area.w / 3), area.x + Math.floor(area.w / 2),
                area.x + Math.round(2 * area.w / 3)] : [];
            const minW = Math.min(min.w, area.w), minH = Math.min(min.h, area.h);
            if (edge.includes("e")) w = align(right + dx, x + minW, area.x + area.w, columns) - x;
            if (edge.includes("w")) { x = align(x + dx, area.x, right - minW, columns); w = right - x; }
            if (edge.includes("s")) {
                const line = reserved?.top && dy ? [area.y + reserved.top] : [];
                h = align(bottom + dy, y + minH, area.y + area.h, line) - y;
            }
            if (edge.includes("n")) {
                const line = reserved?.bottom && dy ? [area.y + area.h - reserved.bottom] : [];
                y = align(y + dy, area.y, bottom - minH, line);
                h = bottom - y;
            }
            return rectOf({ x, y, w, h });
        },
        // The keys of a focused title bar: the arrows move a step, with Shift they resize. Answers whether it took the key.
        keyMove(id, event) {
            const f = floats.get(id);
            const step = { ArrowLeft: [-STEP, 0], ArrowRight: [STEP, 0], ArrowUp: [0, -STEP], ArrowDown: [0, STEP] }[event && event.key];
            if (!f || !step || event.ctrlKey || event.metaKey || event.altKey) return false;
            const s = floats.state;
            const min = (floats.kinds[f.kind] || {}).minSize || MIN_SIZE;
            if (f.maximized) { f.maximized = false; }
            f.snap = f.restoreRect = null;
            if (event.shiftKey) Object.assign(f, floats.resized(rectOf(f), "se", step[0], step[1], s.area, min));
            else Object.assign(f, floats.clampRect({ x: f.x + step[0], y: f.y + step[1], w: f.w, h: f.h }, s.area, min));
            floats.save();
            return true;
        },

        // ---- arranging (§10.3) ----

        // mode: tile, cascade, column (at the right), minimizeAll, or gather (every window of kind docked, shown, §10.4)
        arrange(mode, kind) {
            const s = floats.state;
            const area = s.area;
            if (mode === "gather") { floats.dockAll(true, kind); return true; }
            const list = s.floats.filter((f) => !f.hidden);
            if (!list.length) return false;
            if (mode === "minimizeAll") { list.forEach((f) => { f.minimized = true; f.collapsed = false; }); floats.save(); return true; }
            const n = list.length;
            const place = (f, rect) => {
                f.collapsed = f.minimized = false;
                f.maximized = false;
                f.snap = f.restoreRect = null;
                Object.assign(f, floats.clampRect(rect, area, (floats.kinds[f.kind] || {}).minSize));
            };
            if (mode === "tile") {
                const cols = Math.ceil(Math.sqrt(n));
                const rows = Math.ceil(n / cols);
                const h = Math.floor((area.h - GAP * (rows + 1)) / rows);
                list.forEach((f, index) => {
                    const row = Math.floor(index / cols);
                    const inRow = row === rows - 1 ? n - cols * (rows - 1) : cols;
                    const col = index - row * cols;
                    const w = Math.floor((area.w - GAP * (inRow + 1)) / inRow);
                    place(f, { x: area.x + GAP + col * (w + GAP), y: area.y + GAP + row * (h + GAP), w, h });
                });
            } else if (mode === "cascade") {
                list.forEach((f, index) => {
                    const size = (floats.kinds[f.kind] || {}).defaultSize || { w: f.w, h: f.h };
                    const w = Math.min(size.w, area.w - 2 * GAP), h = Math.min(size.h, area.h - 2 * GAP);
                    const span = Math.max(1, Math.floor(Math.min(area.w - w, area.h - h) / CASCADE));
                    const offset = (index % span) * CASCADE;
                    place(f, { x: area.x + GAP + offset, y: area.y + GAP + offset, w, h });
                    f.z = index + 1;
                });
            } else if (mode === "column") {
                const w = Math.min(480, Math.floor(area.w / 2));
                const h = Math.floor((area.h - GAP * (n + 1)) / n);
                list.forEach((f, index) => place(f, { x: area.x + area.w - w - GAP, y: area.y + GAP + index * (h + GAP), w, h }));
            } else return false;
            floats.save();
            return true;
        },

        // ---- kept and restored (§10.9, D13) ----

        snapshot() {
            const s = floats.state;
            const places = {...floats.saved.places};
            const windows = s.floats.map((f) => {
                const rect = rectOf(f.restoreRect || f);
                places[placeKey(f.kind, f.key)] = rect;
                return {kind: f.kind, key: f.key, z: f.z, minimized: f.minimized, maximized: f.maximized, hidden: f.hidden,
                    edgeGap: freeSnap(f.snap) ? f.edgeGap : undefined,
                    snap: f.snap || undefined, collapsed: !!f.collapsed, title: f.title || undefined, data: f.data, ...rect};
            });
            return {edges: edgesOf(s.edges), floats: windows, places};
        },
        // Opening tools or switching to a screen is the owner's job. Reuse their live contents.
        applyGeometry(snapshot) {
            floats.state.edges = edgesOf(snapshot.edges);
            for (const item of snapshot.floats || []) {
                const f = floats.find(item.kind, item.key);
                if (!f) continue;
                const rect = floats.clampRect(item, floats.state.area, floats.kinds[f.kind]?.minSize);
                Object.assign(f, rect, {restoreRect: null, snap: validSnap(item.snap) ? item.snap : null, edgeGap: item.edgeGap, z: num(item.z) ? item.z : f.z,
                    // one that belongs to a shell not shown now stays out of sight (the tray's, WebrootVue.qvt.js changeTrayShell)
                    hidden: !!item.hidden || !!(f.data && f.data.away), minimized: !!item.minimized, maximized: !!item.maximized, collapsed: !!item.collapsed});
            }
            floats.layout();
            floats.save();
        },
        // The live arrangement belongs to this browser tab. Other windows of the account only share
        // an explicitly saved layout, never a move, resize or close.
        save() {
            const store = storage();
            if (!store) return;
            try { store.setItem(storeKey(), JSON.stringify(floats.snapshot())); } catch (err) { /* full or off */ }
        },
        // what the storage has, once (and again with force, for a spec)
        load(force) {
            if (floats.loaded && !force) return;
            floats.loaded = true;
            floats.saved = { places: {} };
            floats.restoring = {};
            const store = storage();
            let kept = null;
            try { kept = store ? JSON.parse(store.getItem(storeKey()) || "null") : null; } catch (err) { kept = null; }
            // Only free rectangles can safely seed a new tab from the old shared storage. Never
            // reopen a URL, tool or session named by a different account.
            if (!kept) {
                try { kept = {places: JSON.parse(root.localStorage.getItem(storeKey("")) || "null")?.places}; }
                catch (err) { /* no local storage */ }
            }
            floats.state.edges = edgesOf(kept?.edges);
            floats.layout();
            if (!kept || typeof kept !== "object") return;
            const places = kept.places && typeof kept.places === "object" ? kept.places : {};
            Object.keys(places).forEach((pk) => {
                const place = places[pk];
                if (place && num(place.x) && num(place.y) && num(place.w) && num(place.h)) floats.saved.places[pk] = rectOf(place);
            });
            (Array.isArray(kept.floats) ? kept.floats : []).forEach((f) => {
                if (!f || typeof f.kind !== "string") return;
                const pk = placeKey(f.kind, f.key);
                floats.restoring[pk] = { snap: f.snap, edgeGap: f.edgeGap, collapsed: !!f.collapsed, z: num(f.z) ? f.z : 0, minimized: !!f.minimized, maximized: !!f.maximized, hidden: !!f.hidden,
                    title: typeof f.title === "string" ? f.title : "", data: f.data && typeof f.data === "object" ? f.data : undefined };
                if (num(f.x) && num(f.y) && num(f.w) && num(f.h)) floats.saved.places[pk] = rectOf(f);
            });
        }
    };
    moqui.floats = floats;
    floats.measure();

    // ---- the components (registered by WebrootVue.qvt.js) ----

    const components = {};
    const L = (text) => moqui.t(text);
    const labelsOf = (vm) => {
        const shell = vm && vm.$root && vm.$root.labels ? vm.$root.labels : {};
        const out = {};
        Object.keys(floats.labels).forEach((key) => {
            const value = shell["float_" + key] || floats.labels[key];
            out[key] = typeof value === "string" ? L(value) : value;
        });
        return out;
    };
    // the drag of a bar or a grip, by mouse, touch or pen (MoquiLib.js)
    const primary = (event) => moqui.pointer.primary(event);
    const track = (event, gesture, after) => moqui.pointer.track(event, gesture, after);

    // The layer: a fixed layer over the shell that draws the windows, the snap outline of a drag and the strip at its bottom
    // (the Arrange menu and the minimized windows as chips). It holds no content. It keeps the windows inside a resized
    // viewport and docks them on a handheld screen.
    components["m-float-layer"] = {
        name: "mFloatLayer",
        data() { return { s: floats.state }; },
        computed: {
            labels() { return labelsOf(this); },
            chips() { return this.s.floats.filter((f) => f.minimized && !f.hidden); },
            anyShown() { return this.s.floats.some((f) => !f.hidden); },
            layoutsOn() { return !!moqui.layouts; },
            handles() {
                if (!floats.canFloat() || this.over || this.s.area.h <= pageMinimum) return [];
                return edgeNames.map(name => ({name, height: this.s.reserved[name], max: floats.edgeLimit(name),
                    title: L(name === "top" ? "Space above the page" : "Space below the page"),
                    style: name === "top" ? {top: (this.s.area.y + this.s.reserved.top) + "px"} : {bottom: this.s.reserved.bottom + "px"}}));
            },
            // the kinds with a Gather item and a window open
            gatherKinds() {
                return Object.keys(floats.kinds).filter((kind) => floats.kinds[kind].gatherLabel && this.s.floats.some((f) => f.kind === kind))
                    .map((kind) => ({ kind, label: valueOf(floats.kinds[kind].gatherLabel) }));
            },
            handheld() { return !!(this.$root && this.$root.handheld); },
            // a kind's window over a modal dialog (overModal): the layer above the dialogs, and the menus above the layer
            over() { return floats.overKind(); }
        },
        watch: {
            handheld: { immediate: true, handler(on) { floats.setHandheld(on); } },
            over: { immediate: true, handler(kind) { if (root.document && root.document.body) root.document.body.classList.toggle("m-float-over-modal", !!kind); } }
        },
        methods: {
            edgeStart: floats.edgeStart, edgeKey: floats.edgeKey, toggleEdge: floats.toggleEdge,
            arrange(mode, kind) { floats.arrange(mode, kind); },
            restore(id) { floats.focus(id); },
            titleOf(f) { return floats.titleOf(f); },
            iconOf(f) { return floats.iconOf(f); },
            badgeOf(f) { return floats.badgeOf(f); },
            rectStyle(rect) { return { left: rect.x + "px", top: rect.y + "px", width: rect.w + "px", height: rect.h + "px" }; },
            onResize() {
                // Follow a live window resize immediately. Only the session write waits for the drag to stop.
                floats.onViewport(false);
                clearTimeout(this.resizeTimer);
                this.resizeKey = storeKey();
                this.resizeTimer = setTimeout(this.saveResize, 100);
            },
            saveResize() {
                if (!this.resizeTimer) return;
                clearTimeout(this.resizeTimer);
                this.resizeTimer = null;
                if (this.resizeKey === storeKey()) floats.save();
            }
        },
        mounted() {
            floats.measure();
            root.addEventListener("resize", this.onResize);
            root.addEventListener("pagehide", this.saveResize);
            const header = root.document.getElementById("top");
            if (header && root.ResizeObserver) {
                this.headerObserver = new root.ResizeObserver(this.onResize);
                this.headerObserver.observe(header);
            }
            // the Arrange items as key map actions: no keys of their own, a KEYMAP preference gives them some
            // ({"global": {"floatsTile": "Mod+Alt+T"}}, docs/ui/Qvt-Client.md "Keys")
            const keymap = moqui.keymap;
            const own = keymap && keymap.overrides ? keymap.overrides.global || {} : {};
            if (keymap) this.keysOff = keymap.registerScope("global", ["tile", "cascade", "column", "minimizeAll"].map((mode) => {
                const action = "floats" + mode.charAt(0).toUpperCase() + mode.slice(1);
                return { keys: own[action] || "", action, label: this.labels[mode], run: () => floats.arrange(mode) };
            }));
        },
        unmounted() {
            if (root.document && root.document.body) root.document.body.classList.remove("m-float-over-modal");
            root.removeEventListener("resize", this.onResize);
            root.removeEventListener("pagehide", this.saveResize);
            if (this.headerObserver) this.headerObserver.disconnect();
            root.document.body.classList.remove("m-layout-open");
            this.saveResize();
            if (this.keysOff) this.keysOff();
        },
        template:
            '<div v-if="s.floats.length || handles.length" class="m-float-layer" :class="{\'m-float-layer--over-modal\': !!over}" data-float-layer :data-float-over="over || undefined">' +
                '<div v-for="handle in handles" :key="handle.name" class="m-layout-handle" :data-layout-edge="handle.name" :style="handle.style"' +
                    ' role="separator" tabindex="0" aria-orientation="horizontal" :aria-label="handle.title" :title="handle.title"' +
                    ' aria-valuemin="0" :aria-valuemax="handle.max" :aria-valuenow="handle.height"' +
                    ' @keydown="edgeKey(handle.name, $event)" @pointerdown="edgeStart(handle.name, $event)" @dblclick="toggleEdge(handle.name)"></div>' +
                '<m-float v-for="f in s.floats" :key="f.id" :float="f"></m-float>' +
                '<div v-if="s.snap" class="m-float-snap" :class="{\'m-float-snap--home\': s.snap.zone === \'home\'}" :style="rectStyle(s.snap.rect)" aria-hidden="true" data-float-snap :data-float-snap-zone="s.snap.zone">' +
                    '<span v-if="s.snap.zone === \'home\'" class="m-float-snap-label">{{labels.dock}}</span></div>' +
                '<div v-if="anyShown || (layoutsOn && handles.length)" class="m-float-strip row items-center no-wrap" role="toolbar" :aria-label="labels.windows">' +
                    '<q-btn flat round dense size="sm" icon="sym_o_view_quilt" id="m-float-arrange" class="m-float-strip-btn" :aria-label="labels.arrange">' +
                        '<q-tooltip>{{labels.arrange}}</q-tooltip>' +
                        '<q-menu anchor="top left" self="bottom left"><q-list dense style="min-width:200px;">' +
                            '<template v-if="anyShown">' +
                            '<q-item clickable v-close-popup data-float-arrange="tile" @click="arrange(\'tile\')"><q-item-section avatar><q-icon name="sym_o_grid_view"></q-icon></q-item-section><q-item-section>{{labels.tile}}</q-item-section></q-item>' +
                            '<q-item clickable v-close-popup data-float-arrange="cascade" @click="arrange(\'cascade\')"><q-item-section avatar><q-icon name="sym_o_stacks"></q-icon></q-item-section><q-item-section>{{labels.cascade}}</q-item-section></q-item>' +
                            '<q-item clickable v-close-popup data-float-arrange="column" @click="arrange(\'column\')"><q-item-section avatar><q-icon name="sym_o_view_column"></q-icon></q-item-section><q-item-section>{{labels.column}}</q-item-section></q-item>' +
                            '<q-item clickable v-close-popup data-float-arrange="minimizeAll" @click="arrange(\'minimizeAll\')"><q-item-section avatar><q-icon name="sym_o_minimize"></q-icon></q-item-section><q-item-section>{{labels.minimizeAll}}</q-item-section></q-item>' +
                            '<template v-if="gatherKinds.length"><q-separator></q-separator>' +
                                '<q-item v-for="one in gatherKinds" :key="one.kind" clickable v-close-popup :data-float-arrange="\'gather-\' + one.kind" @click="arrange(\'gather\', one.kind)">' +
                                    '<q-item-section avatar><q-icon name="sym_o_dock_to_right"></q-icon></q-item-section><q-item-section>{{one.label}}</q-item-section></q-item></template>' +
                            '</template><slot></slot><m-layout-actions v-if="layoutsOn"></m-layout-actions>' +
                        '</q-list></q-menu></q-btn>' +
                    '<q-chip v-for="f in chips" :key="f.id" clickable dense square :icon="iconOf(f)" class="m-float-chip" :data-float-chip="f.id" :aria-label="labels.show + \' \' + titleOf(f)" @click="restore(f.id)">' +
                        '<span class="ellipsis">{{titleOf(f)}}</span><q-badge v-if="badgeOf(f)" color="negative" rounded class="q-ml-xs">{{badgeOf(f)}}</q-badge></q-chip>' +
                '</div>' +
            '</div>'
    };

    // One window (§10.2): a non-modal dialog, or a region when it opened by itself, labelled by its title. The title bar moves
    // it (pointer capture, so a drag outside the window keeps going) and its arrow keys move or resize it; a double click maximizes and restores. A click anywhere
    // raises it; Esc is the content's, never the window's. The body is empty: its owner's teleport fills it.
    components["m-float"] = {
        name: "mFloat",
        props: { float: { type: Object, required: true } },
        data() { return { s: floats.state, edges: EDGES }; },
        computed: {
            labels() { return labelsOf(this); },
            title() { return floats.titleOf(this.float); },
            role() { const def = floats.kinds[this.float.kind]; return def && def.opensItself ? "region" : "dialog"; },
            icon() { return floats.iconOf(this.float); },
            badge() { return floats.badgeOf(this.float); },
            dot() { return floats.dotOf(this.float); },
            actions() { return floats.actionsOf(this.float); },
            domId() { return floats.domId(this.float.id); },
            bodyId() { return floats.bodyId(this.float.id); },
            top() { return floats.isTop(this.float); },
            // hidden or minimized: kept laid out but invisible (visibility, not display), so the content keeps its scroll; a
            // window of another kind than the one over a modal dialog waits hidden the same way (its place unchanged)
            shown() { const over = floats.overKind(); return floats.shown(this.float) && (!over || over === this.float.kind); },
            frame() {
                const f = this.float;
                const rect = f.maximized ? this.s.area : f;
                return { left: rect.x + "px", top: rect.y + "px", width: rect.w + "px", height: rect.h + "px", zIndex: f.z };
            }
        },
        methods: {
            raise() { floats.raise(this.float.id); },
            minimize() { floats.minimize(this.float.id); },
            toggleMax() { floats.maximize(this.float.id); },
            dock() { floats.dock(this.float.id); },
            close() { floats.close(this.float.id); },
            act(action) { action.run(this.float.key, this.float); },
            onBarKey(event) { if (floats.keyMove(this.float.id, event)) event.preventDefault(); },
            startMove(event) {
                if (!primary(event) || (event.target && event.target.closest && event.target.closest(".q-btn, button, a, input"))) return;
                const id = this.float.id;
                track(event, floats.beginMove(id, event.clientX, event.clientY), (gesture) => { if (!gesture.moved) floats.focusContent(id); });
            },
            startResize(edge, event) {
                if (!primary(event)) return;
                event.preventDefault();
                track(event, floats.beginResize(this.float.id, edge, event.clientX, event.clientY), null);
            }
        },
        mounted() { floats.bodyReady(this.float.id, true); },
        beforeUnmount() { floats.bodyReady(this.float.id, false); },
        template:
            '<section class="m-float column no-wrap" :class="{\'m-float--top\': top, \'m-float--max\': float.maximized, \'m-float--hidden\': !shown}" :style="frame"' +
                    ' :aria-hidden="shown ? undefined : \'true\'"' +
                    ' :role="role" :aria-modal="role === \'dialog\' ? \'false\' : undefined" :aria-label="title" :id="domId" :data-float-kind="float.kind" :data-float-key="float.key" @pointerdown.capture="raise">' +
                '<div class="m-float-bar row items-center no-wrap" tabindex="0" role="group" :aria-label="title + \': \' + labels.moveKeys" data-float-bar' +
                        ' @pointerdown="startMove" @dblclick="toggleMax" @keydown="onBarKey">' +
                    '<span v-if="dot" class="m-float-dot" :class="\'bg-\' + dot" aria-hidden="true"></span>' +
                    '<q-icon v-else :name="icon" size="18px" class="m-float-icon" aria-hidden="true"></q-icon>' +
                    '<div class="col ellipsis m-float-title">{{title}}</div>' +
                    '<q-badge v-if="badge" color="negative" rounded class="q-mx-xs" data-float-badge>{{badge}}</q-badge>' +
                    '<q-btn v-for="action in actions" :key="action.label" flat round dense size="sm" :icon="action.icon" :aria-label="action.label" :data-float-action="action.id || action.label" @click="act(action)"><q-tooltip>{{action.label}}</q-tooltip></q-btn>' +
                    '<q-btn flat round dense size="sm" icon="sym_o_minimize" :aria-label="labels.minimize" data-float-action="minimize" @click="minimize"><q-tooltip>{{labels.minimize}}</q-tooltip></q-btn>' +
                    '<q-btn flat round dense size="sm" :icon="float.maximized ? \'sym_o_close_fullscreen\' : \'sym_o_open_in_full\'" :aria-label="float.maximized ? labels.restore : labels.maximize"' +
                        ' data-float-action="maximize" @click="toggleMax"><q-tooltip>{{float.maximized ? labels.restore : labels.maximize}}</q-tooltip></q-btn>' +
                    '<q-btn flat round dense size="sm" icon="sym_o_dock_to_right" :aria-label="labels.dock" data-float-action="dock" @click="dock"><q-tooltip>{{labels.dock}}</q-tooltip></q-btn>' +
                    '<q-btn flat round dense size="sm" icon="sym_o_close" :aria-label="labels.close" data-float-action="close" @click="close"><q-tooltip>{{labels.close}}</q-tooltip></q-btn>' +
                '</div>' +
                '<div class="m-float-body" :id="bodyId" data-float-body></div>' +
                '<div v-for="edge in edges" :key="edge" class="m-float-grip" :class="\'m-float-grip--\' + edge" :data-float-grip="edge" aria-hidden="true" @pointerdown="startResize(edge, $event)"></div>' +
            '</section>'
    };

    // ---- screens in windows (Terminal-Fancy2 §4.8, D11) ----
    // A screen floats by its URL: a window of kind "screen" whose body holds a dynamic container of its own, so the screen
    // loads anew there (the one exception to moving content into a window: a screen has no other place to be moved from).
    // Its links open in the page, as a tray tab's do. It comes back at a load, and Dock opens it in the page. A record
    // panel (Chatter, Files) floats the same way with its panel's provide (data.recordPanel).
    const SCREEN = "screen";
    floats.register(SCREEN, {
        title: (key, f) => (f && f.title) || key,
        icon: (key, f) => (f && f.data && f.data.icon) || "sym_o_web_asset",
        defaultSize: { w: 560, h: 520 },
        minSize: { w: 320, h: 240 },
        place: "right",
        inReach: true,
        dock: (shown, key) => {
            const shell = moqui.webrootVue;
            if (shown && shell && typeof shell.setUrl === "function") shell.setUrl(key);
        }
    });
    // Open `url` in a window titled `title` (data: what the window keeps, such as a record panel's provide); the window's id, or
    // false where nothing floats.
    floats.openScreen = (url, title, data) => (url ? floats.open(SCREEN, String(url), { title: title || "", data }) : false);
    // the screens floating when the page was last left, opened again
    floats.restoreScreens = () => {
        floats.load();
        Object.keys(floats.restoring)
            .filter((pk) => pk.startsWith(SCREEN + "|"))
            .forEach((pk) => floats.open(SCREEN, pk.slice(SCREEN.length + 1), { restore: true }));
    };

    // One screen in its window: its own container (a unique id), and a record panel's provide when it is one.
    let screenIds = 0;
    components["m-float-screen"] = {
        name: "mFloatScreen",
        props: { url: { type: String, required: true }, panel: { type: Object, default: null } },
        data() { return { containerId: "m-float-screen-" + (++screenIds) }; },
        provide() {
            // mr-boss's Chatter and Files screens read the record they are of from it, as in the page
            return { mRecordPanel: moqui.isPlainObject(this.panel) ? Object.assign({}, this.panel, { containerId: this.containerId }) : undefined };
        },
        template: '<div class="m-float-screen col scroll q-pa-sm" :data-float-screen="url"><m-dynamic-container :id="containerId" :url="url"></m-dynamic-container></div>'
    };

    // The floating screens, each teleported into its window's body; mounted with the layer.
    components["m-float-screens"] = {
        name: "mFloatScreens",
        data() { return { s: floats.state }; },
        computed: {
            shown() { return this.s.floats.filter((f) => f.kind === SCREEN && floats.target(SCREEN, f.key)); }
        },
        mounted() { floats.restoreScreens(); },
        template:
            '<template v-for="f in shown" :key="f.id"><teleport :to="s.ready[f.id] ? \'#\' + bodyIdOf(f.id) : \'body\'" :disabled="!s.ready[f.id]">' +
            '<m-float-screen :url="f.key" :panel="f.data && f.data.recordPanel ? f.data.recordPanel : null"></m-float-screen></teleport></template>',
        methods: { bodyIdOf(id) { return floats.bodyId(id); } }
    };

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    if (qvt && qvt.registerLate) Object.keys(components).forEach((name) => qvt.registerLate(name, components[name]));
    else {
        const registry = moqui.qvtComponents = moqui.qvtComponents || {};
        Object.keys(components).forEach((name) => { registry[name] = components[name]; });
    }
    floats.components = components;

    if (typeof module !== "undefined" && module.exports) module.exports = floats;
})(globalThis);
