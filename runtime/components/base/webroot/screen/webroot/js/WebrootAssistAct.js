/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * moqui.assist.page.perform: the acts of the agent's `page` tool in the user's page (docs/ai/Assist.md "Acts in the page"): click,
 * type, select, check and scroll on an element of the outline. They only change what the page shows or what its fields hold.
 *
 * THE RULE: Assist never sends a write from the user's own page. It rests on an allow list (tell): an act runs only on a control
 * whose whole effect is the framework's own and known. That is told from what drew it, Vue's own tree, and never from its words:
 *   - the components on the way to it are the framework's (KNOWN) or Quasar's, in a screen that is XML alone, or in a .qvue screen
 *     whose script has no handler on the way;
 *   - what it opens is looked at before it opens (content): plain content and such components only, nothing of a screen's own;
 *   - what it makes the page load (this screen again, a dialog's screen, a field's options) only reads: the server tells that from the
 *     definitions (POST /assist/page `reads`, crates/moqui-core/src/screen/reads.rs).
 * All else is refused as not to be told. A .qvue screen says of a control that it only changes what is shown with data-ai-act="view",
 * and that so does all it opens with data-ai-act="view opens".
 *
 * THE FENCE holds it, whatever the telling takes for reading: what an act loads only reads on the server. While the act's own event runs,
 * its handlers and the microtasks after them, moqui.actLoad is the act, and the shell hands that on with what is loaded then: setUrl
 * to the menu data and the screens, a dialog to its screen, each to the lists, options and values they fill themselves with (loadFor and
 * drawFor in WebrootVue.qvt.js). Those requests carry X-Moqui-Assist-Act, and the server runs them in a fence nothing lifts. No timer or
 * promise is watched, and what the user asks, then or later, never has the mark.
 *
 * Loaded after WebrootAssistPage.js (qapps.xml); without it the tab answers no acts (page.version).
 */
(function (root) {
    "use strict";
    const moqui = root.moqui || {};
    const assist = moqui.assist || {};
    const page = assist.page;
    if (!page) return;
    page.version = 2;
    const T = (text) => (moqui.l10n && typeof moqui.l10n.localize === "function" ? moqui.l10n.localize(String(text)) : String(text));
    const oneLine = (text) => String(text || "").replace(/\s+/g, " ").trim();
    const later = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

    /* ========== the load of an act ========== */

    const MARK = moqui.ACT_MARK;
    // how many microtasks deep the act's own event is followed: a form's check of its fields, Vue's updates
    const DEEP = 200;
    // Run fn, the act itself: {live: until it is over, open: until then or the user's own key or press, pending, refused}. All of it is in one
    // task, so no timer or press of the user's comes in between; a fetch of the page's own code in it is marked too.
    page.belt = (fn) => {
        const load = { live: true, open: true, mounting: 0, pending: 0, refused: false };
        const own = root.fetch;
        let on = true;
        const marked = function (input, init) {
            const asked = root.Request && input instanceof root.Request ? input : null;
            const headers = new root.Headers((init && init.headers) || (asked ? asked.headers : undefined));
            if (!on || headers.has(MARK) || new root.URL(asked ? asked.url : String(input), root.location.href).origin !== root.location.origin) return own.apply(root, arguments);
            const all = Object.fromEntries(headers.entries());
            return moqui.askForLoad(load, all, () => own.call(root, input, Object.assign({}, init, { headers: all })));
        };
        root.fetch = marked;
        moqui.actLoad = page.load = load;
        let left = DEEP;
        const end = () => {
            if (left-- > 0) { root.queueMicrotask(end); return; }
            on = false;
            if (root.fetch === marked) root.fetch = own;
            if (moqui.actLoad === load) moqui.actLoad = null;
        };
        try { fn(); } finally { root.queueMicrotask(end); }
        return load;
    };
    // the user's own key or press on the page: what the screen asks from then on may be because of it
    if (root.document && root.document.addEventListener) ["pointerdown", "keydown"].forEach((kind) => root.document.addEventListener(kind, (event) => {
        if (page.load && event.isTrusted && !(event.target && event.target.closest && event.target.closest("[data-assist-self]"))) page.load.open = false;
    }, { capture: true, passive: true }));
    // how long an act is shown before it is done, and how long the page has to draw what came of it
    page.pace = { shown: 500, drawn: 350 };
    const WAIT = 3000;
    // what is still opening or closing, so that not all of it can be read yet: by the classes Vue has on it until then, and a menu
    // that Quasar keeps hidden until it has its place
    const moving = () => !!root.document.querySelector("[class*='-enter-active'], [class*='-leave-active'], [id^='q-portal'] > [style*='visibility: hidden']");
    // the next frame drawn (both of the above wait for one), or a moment later where the tab draws none
    const frame = () => new Promise((resolve) => {
        const late = setTimeout(resolve, 200);
        if (root.requestAnimationFrame) root.requestAnimationFrame(() => { clearTimeout(late); resolve(); });
    });
    // once nothing of the load is asked any more and nothing moves, at two looks with a frame between them, or after WAIT
    const settled = (load) => {
        const began = Date.now();
        let still = 0;
        const look = () => {
            still = load.pending === 0 && !moving() ? still + 1 : 0;
            return still > 1 || Date.now() - began > WAIT ? load : later(40).then(frame).then(look);
        };
        return later(page.pace.drawn).then(frame).then(look);
    };
    const over = (load) => { load.live = load.open = false; };

    /* ========== telling what an act does ========== */

    // The framework's components whose own handlers only change what the page shows or what its fields hold, and that load nothing but
    // what their properties say (docs/ui/Qvt-Client.md). A form's submit is told apart below.
    const KNOWN = ["m-container-box", "m-box-body", "m-dialog", "m-container-dialog", "m-dynamic-container", "m-dynamic-dialog", "m-checkbox-set", "m-form", "m-form-link",
        "m-form-paginate", "m-form-go-page", "m-field", "m-date-time", "m-date-period", "m-time-range", "m-display", "m-drop-down", "m-text-line", "m-text-area",
        "m-check", "m-radio", "m-range-find", "m-text-find", "m-link", "m-subscreens-tabs", "m-subscreens-menu", "m-subscreens-active", "m-subscreens-panel", "m-container-split"];
    // those that may be in what opens, as they send nothing until they are pressed, which is the user's to do
    const DRAWN = ["m-form-column-config", "m-editable", "m-file", "m-avatar", "m-elapsed", "m-markdown", "m-code"];
    // those that draw the template of an XML screen: what is in it is judged
    const FRAMES = ["m-static-form-list", "m-scope"];
    const FORMS = ["mForm", "mFormLink", "mFormGoPage"];
    // the methods that the screens' templates hand to a control, and the expressions they write (framework template/screen)
    const SAFE_METHODS = ["clearForm", "setCheckboxAllState"];
    const GENERATED = [
        /^\(?\$event\)?\s*=>\s*\(+(?:_ctx\.)?(formProps|mqSel)(\.[\w$]+|\[[^()\]]+\])+\)*\s*=\s*\$event\)*$/,
        /^\(value,\s*event\)\s*=>\s*\{\s*(?:_ctx\.)?(formProps|mqSel)\.clickCheckbox\(event \|\| \{\},\s*\w+\);\s*(?:_ctx\.)?\1\.checkboxStates\[\w+\]\s*=\s*value;?\s*\}$/,
        /^\$event\s*=>\s*\(+(?:_ctx\.)?hs\.sortBy\((?:"[^"\\]*"|'[^'\\]*')\)\)+$/
    ];
    // a script that hears the page by itself has no handler to see
    const HEARS = /addEventListener|\$watch|\$on\b|setInterval|IntersectionObserver|MutationObserver|\bwatchEffect\b/;
    const QUIET_TAGS = /^(iframe|script|object|embed|audio|video|frame|portal|fencedframe)$/i;

    // the handler under the one that stops or keeps the event (Vue's withModifiers and withKeys), which the page's templates call
    const inner = new WeakMap();
    ["withModifiers", "withKeys"].forEach((name) => {
        const vue = root.Vue;
        const own = vue && vue[name];
        if (typeof own !== "function") return;
        try { vue[name] = (fn, how) => { const made = own(fn, how); if (typeof fn === "function" && typeof made === "function") inner.set(made, fn); return made; }; } catch (err) { /* it cannot be told then */ }
    });

    // the template of a slot, by the function that Vue made of it: its text has each branch of it, also those not drawn now
    const templates = new WeakMap();
    try { const own = root.Vue.withCtx; root.Vue.withCtx = (fn, ...rest) => { const made = own(fn, ...rest); if (typeof fn === "function" && typeof made === "function") templates.set(made, fn); return made; }; } catch (err) { /* it cannot be told then */ }

    const context = () => (assist.vm && assist.vm.$ ? assist.vm.$.appContext : { components: {}, directives: {} });
    // The template of a page that is drawn in place, as it is drawn now: "" while another is about to be, null for any other component. By the
    // object that the shell made, as with the names below (WebrootVue.qvt.js, inPlace.templateOf).
    const placedTemplate = (type) => (moqui.inPlace && moqui.inPlace.templateOf ? moqui.inPlace.templateOf(type) : null);
    // the framework's name of a component ("m-form"), or "": by what the app registered, not by what one calls itself
    const ownName = (type) => { const all = context().components; return Object.keys(all).find((name) => all[name] === type) || ""; };
    const isQuasar = (type) => !!type && !!type.name && /^Q[A-Z]/.test(type.name) && !!root.Quasar && root.Quasar[type.name] === type;
    const isVue = (type) => !!root.Vue && ["Transition", "TransitionGroup", "KeepAlive", "BaseTransition"].some((name) => root.Vue[name] === type);
    const kinds = new WeakMap();
    // what a component is: "own" (the framework's or Quasar's, its handlers known), "xml" (a template with no script), "script" (a
    // screen's own), "other" (the framework's, what it does not known here)
    const kindOf = (type) => {
        if (isVue(type)) return "own";
        if (!type || typeof type !== "object") return "other";
        // an XML screen that is drawn in place: a template too, and no script, whatever its text is by now
        if (placedTemplate(type) !== null) return "xml";
        if (!kinds.has(type)) {
            const name = ownName(type);
            const bare = Object.keys(type).every((key) => ["template", "render", "name", "inheritAttrs"].indexOf(key) >= 0 || key.indexOf("__") === 0);
            kinds.set(type, isQuasar(type) || KNOWN.indexOf(name) >= 0 ? "own" : FRAMES.indexOf(name) >= 0 || type.name === "mStaticScreen" || (!name && bare) ? "xml" : name ? "other" : "script");
        }
        return kinds.get(type);
    };
    const kindIn = (instance) => (!instance ? "script" : assist.vm && instance === assist.vm.$ ? "own" : kindOf(instance.type));
    const heard = (type) => Object.keys(type).some((key) => [].concat(type[key] && typeof type[key] === "object" ? Object.values(type[key]) : type[key])
        .some((one) => [one, one && one.handler, one && one.get].some((fn) => typeof fn === "function" && HEARS.test(Function.prototype.toString.call(fn)))));

    // Each element that Vue drew with the vnodes from the app to it, for one look at the page: el → {vnode, up}
    const drawn = () => {
        const of = new Map();
        const visit = (vnode, up) => {
            if (!vnode || typeof vnode !== "object") return;
            if (Array.isArray(vnode)) { vnode.forEach((one) => visit(one, up)); return; }
            const at = { vnode, up };
            if (vnode.component) visit(vnode.component.subTree, at);
            else if (vnode.suspense) visit(vnode.suspense.activeBranch, at);
            else {
                if (typeof vnode.type === "string" && vnode.el) of.set(vnode.el, at);
                if (Array.isArray(vnode.children)) vnode.children.forEach((one) => visit(one, at));
            }
        };
        if (assist.vm && assist.vm.$) visit(assist.vm.$.subTree, null);
        return of;
    };
    const wayTo = (at) => { const way = []; for (let one = at; one; one = one.up) way.push(one.vnode); return way.reverse(); };
    const comp = (way, name) => { for (let at = way.length - 1; at >= 0; at--) { const one = way[at].component; if (one && one.type.name === name && kindOf(one.type) === "own") return one; } return null; };

    const UNKNOWN = (what) => ({ problem: "unknown", detail: what });
    const WRITES = (detail) => ({ problem: "write", detail });
    const shellPath = (url) => page.pathOf(url).replace(/^\/qapps(?=\/|$)/, "/apps").replace(/\.(qvt|qvue|qjs)$/, "");
    const thisScreen = () => shellPath(page.pagePath());
    const here = (url) => !!shellPath(url) && shellPath(url) === thisScreen();

    const dirsKnown = (vnode) => (vnode.dirs || []).every((one) => [root.Quasar, root.Vue, context().directives].some((all) => all && Object.values(all).indexOf(one.dir) >= 0));
    // Whether a handler is one the XML macros write, for the components on the way to it (whose methods they hand on)
    const generated = (handler, way) => [].concat(handler).every((one) => {
        if (one === null || one === undefined) return true;
        if (typeof one !== "function") return false;
        let fn = one;
        for (let left = 4; left && inner.has(fn); left--) fn = inner.get(fn);
        return way.some((vnode) => vnode.component && vnode.component.proxy && ["own", "xml"].indexOf(kindIn(vnode.component)) >= 0 && SAFE_METHODS.some((name) => vnode.component.proxy[name] === fn)) ||
            GENERATED.some((shape) => shape.test(Function.prototype.toString.call(fn).trim()));
    });
    // the events an act makes on an element, or that follow it as the focus moves
    const MADE = /^on(Click|Input|Change|Focus|Focusin|Focusout|Blur|Scroll|Submit)/;
    // Why the handlers of a vnode cannot be told, "" when they can. Of a component each name counts, also one that looks like the
    // browser's; of an element those the act makes.
    const strange = (vnode, way) => {
        const kind = kindIn(vnode.ctx);
        if (kind === "own") return "";
        const all = typeof vnode.type !== "string";
        const bad = Object.keys(vnode.props || {}).find((key) => /^on[A-Z]/.test(key) && !!vnode.props[key] && (all || MADE.test(key) || /^onVnode/.test(key)) && !(kind === "xml" && generated(vnode.props[key], way)));
        return bad ? "it runs the screen's own script" : dirsKnown(vnode) ? "" : "it has a directive of the screen's own";
    };

    // Addresses that a component asks by its properties as it is drawn, or as it is opened
    const asksOf = (props) => Object.keys(props || {}).filter((key) => /url$/i.test(key) && typeof props[key] === "string" && props[key]).map((key) => props[key]);
    // A stand-in for what a slot is given: any name of it is another, and it is an empty list and an empty text
    const anything = new Proxy(function () {}, {
        get: (target, key) => (key === Symbol.toPrimitive ? () => "" : key === Symbol.iterator ? [][Symbol.iterator].bind([]) : key === "length" ? 0 : key === "__v_isRef" || key === "then" ? undefined : anything),
        apply: () => anything, has: () => true
    });
    const formProps = (props) => new Proxy({ fields: Object.assign({}, props && (props.fieldsInitial || props["fields-initial"])) }, { get: (target, key) => (key in target ? target[key] : anything) });
    // Why a slot cannot be told by its template, "" when it can: each component, element and event that any branch of it (v-if, v-else,
    // v-for) may draw. One that Vue made of no template is Quasar's own, and what it draws is looked at as it comes.
    const branches = (slot) => {
        // on a page drawn in place the shell has put another function around it
        const own = templates.get(moqui.inPlace && moqui.inPlace.slotOf ? moqui.inPlace.slotOf(slot) : slot);
        if (!own) return "";
        const text = Function.prototype.toString.call(own);
        if (/resolveDynamicComponent|innerHTML/.test(text)) return "what it opens has a part of its own";
        const parts = text.match(/_component_\w+/g) || [];
        const unknown = parts.map((one) => one.slice(11).replace(/_/g, "-")).find((name) => !/^[qQ]-?[A-Za-z]/.test(name) && KNOWN.indexOf(name) < 0 && DRAWN.indexOf(name) < 0 && FRAMES.indexOf(name) < 0);
        if (unknown) return "what it opens may have a component that is not known here, " + unknown;
        if ((text.match(/Element(?:VNode|Block)\("([\w-]+)"/g) || []).some((one) => QUIET_TAGS.test(one.replace(/^.*"([\w-]+)"$/, "$1")))) return "what it opens has a part of its own";
        const events = (text.match(/\bon[A-Z]\w*(?::[\w-]+)?"?\s*:(?!\w)/g) || []).map((one) => one.replace(/["\s]|:$/g, ""));
        return events.some((name) => !/^on(Click|Submit|Reset|Keydown|Keyup|Update:modelValue)$/.test(name)) ? "what it opens runs the screen's own script" : "";
    };
    // What would be drawn of a part that is closed now, looked at without drawing it: {asks} of what it loads, or {problem}.
    const content = (slots) => {
        const asks = [];
        let bad = "", left = 4000;
        const visit = (vnode) => {
            if (bad || !vnode || typeof vnode !== "object") return;
            if (--left < 0) { bad = "what it opens is too large to tell"; return; }
            if (Array.isArray(vnode)) { vnode.forEach(visit); return; }
            const props = vnode.props || {};
            const kind = kindIn(vnode.ctx);
            if (typeof vnode.type === "string" && (QUIET_TAGS.test(vnode.type) || (props.innerHTML && kind === "script"))) { bad = "what it opens has a part of its own"; return; }
            // as it is drawn nobody presses anything: what then runs is a component's own event, or that of a picture
            const runs = Object.keys(props).some((key) => /^on[A-Z]/.test(key) && !!props[key] && kind !== "own" && (typeof vnode.type === "string" ? /^on(Load|Error|Vnode|Animation|Transition|Focus)/.test(key) :
                !/^on(Click|Update:)/.test(key)) && !(kind === "xml" && generated(props[key], [])));
            if (runs || !dirsKnown(vnode)) { bad = "what it opens runs the screen's own script"; return; }
            if (typeof vnode.type === "object" && vnode.type) {
                const is = kindOf(vnode.type);
                if (is === "script" || (is === "other" && DRAWN.indexOf(ownName(vnode.type)) < 0)) { bad = "what it opens has a component that is not known here" + (ownName(vnode.type) ? ", " + ownName(vnode.type) : ""); return; }
                // a dialog in it opens by a press of its own
                const name = vnode.type.name;
                const shut = ["mDynamicDialog", "mContainerDialog"].indexOf(name) >= 0 && !props.openDialog && !props["open-dialog"];
                if (name === "mDynamicContainer" || !shut) asks.push(...asksOf(props));
                if (shut) return;
                slotsOf(vnode.children, name === "mForm" || name === "mFormLink" ? formProps(props) : anything);
                return;
            }
            if (Array.isArray(vnode.children)) vnode.children.forEach(visit);
        };
        const slotsOf = (given, props) => {
            if (Array.isArray(given)) { given.forEach(visit); return; }
            Object.keys(given || {}).forEach((name) => {
                if (bad || name.charAt(0) === "_" || typeof given[name] !== "function") return;
                bad = branches(given[name]);
                if (!bad) visit(given[name](props));
            });
        };
        try { slotsOf(slots, anything); } catch (err) { return UNKNOWN("what it opens cannot be told"); }
        return bad ? UNKNOWN(bad) : { asks };
    };
    // a closed menu, picker or dialog that stands in what is pressed
    const CLOSED = ["QMenu", "QPopupProxy", "QDialog"];
    const opens = (vnode) => {
        const found = [];
        const look = (one, within) => {
            if (!one || typeof one !== "object") return;
            if (Array.isArray(one)) { one.forEach((each) => look(each, within)); return; }
            if (one.component) {
                // a button with a menu of its own hands on the slots it was given
                if (isQuasar(one.type) && CLOSED.indexOf(one.type.name) >= 0) found.push(...within.concat(one.component).map((each) => each.slots));
                else look(one.component.subTree, within.concat(one.component));
                return;
            }
            if (Array.isArray(one.children)) one.children.forEach((each) => look(each, within));
        };
        look(vnode, []);
        return found;
    };

    // the components drawn in a part of the page, with their kind
    const drawnIn = (vnode, take) => {
        const look = (one) => {
            if (!one || typeof one !== "object") return false;
            if (Array.isArray(one)) return one.some(look);
            if (one.component) return take(one, kindOf(one.type)) || look(one.component.subTree);
            return take(one, "") || (Array.isArray(one.children) && one.children.some(look));
        };
        return look(vnode);
    };
    // (a part that Quasar's or the framework's own component draws for itself, as a menu's place at the end of the page, is of it)
    const strangeIn = (vnode, scriptsOnly) => drawnIn(vnode, (one, kind) => (kind === "script" && kindIn(one.ctx) !== "own") || (kind === "other" && (ownName(one.type) === "m-script" || (!scriptsOnly && DRAWN.indexOf(ownName(one.type)) < 0))));
    // a handler that hears a scroll, or what comes into view
    const ROLLS = /^on(Scroll|Load|VirtualScroll|Request|Refresh|Wheel|Intersection)/;
    const rollsIn = (vnode) => drawnIn(vnode, (one) => kindIn(one.ctx) !== "own" && (Object.keys(one.props || {}).some((key) => ROLLS.test(key) && !!one.props[key]) || (one.dirs || []).some((dir) => typeof dir.value === "function")));

    // Whether the template of a screen has only what is known, so that whatever it shows next is that
    // (that of a page in place is read each time, as it is another after each answer)
    const plainTemplate = (type) => {
        const placed = placedTemplate(type);
        const template = placed !== null ? placed : type.template;
        if (typeof template !== "string" || placed === "") return false;
        return !/<component\b|v-html/i.test(template) && (template.match(/<([a-zA-Z][\w.-]*)/g) || []).map((tag) => tag.slice(1))
            .every((tag) => (/^q-/.test(tag) ? true : /^m-/.test(tag) ? KNOWN.indexOf(tag) >= 0 && tag !== "m-dynamic-container" : !QUIET_TAGS.test(tag) && !(type.components || {})[tag] && !(root.document.createElement(tag) instanceof root.HTMLUnknownElement)));
    };
    // the handlers an element may have by itself, written in its markup or set by a script
    const HANDLERS = ["onclick", "onmousedown", "onmouseup", "onpointerdown", "onpointerup", "onchange", "oninput", "onbeforeinput", "onfocus", "onblur", "onfocusin", "onfocusout", "onscroll",
        "onsubmit", "onreset", "onkeydown", "onkeyup", "ontoggle"];
    // Why an act on el cannot be told from the way to it, or null.
    const judge = (el, way) => {
        for (let at = el; at; at = at.parentElement) {
            if (HANDLERS.some((name) => typeof at[name] === "function")) return UNKNOWN("it runs a script of the page");
            if (at.isContentEditable) return UNKNOWN("it is in an editor that may save by itself");
        }
        // the author's word for a control, by the vnode's own property
        const word = (vnode) => (typeof vnode.type === "string" ? String((vnode.props || {})["data-ai-act"] || "") : "");
        const from = way.findIndex((vnode) => /\bview\b/.test(word(vnode)));
        const sayer = from >= 0 ? way[from].ctx : null;
        if (from >= 0 && !/\bopens\b/.test(word(way[from])) && !(sayer && plainTemplate(sayer.type))) return UNKNOWN("it may open a part of the screen's own");
        for (let at = way.length - 1; at >= 0; at--) {
            const instance = way[at].component;
            if (instance) {
                const kind = kindIn(instance);
                if (kind === "other") return UNKNOWN("what " + (ownName(instance.type) || "a component") + " does is not known here");
                if (kind === "script" && instance !== sayer && heard(instance.type)) return UNKNOWN("the screen's own script may hear it");
            }
            const why = from >= 0 && at >= from ? "" : strange(way[at], way);
            if (why) return UNKNOWN(why);
        }
        // an inline script of an XML screen may hear anything in it
        const screen = screenOf(way);
        if (screen && drawnIn(screen.component.subTree, (one) => !!one.component && ownName(one.type) === "m-script")) return UNKNOWN("the screen has an inline script, which may hear it");
        // what an open dialog has goes with it as it closes, or may hear what is done in it
        const dialog = way.find((vnode) => vnode.component && isQuasar(vnode.type) && vnode.type.name === "QDialog");
        return dialog && strangeIn(dialog.component.subTree) ? UNKNOWN("the dialog has a part that is not known here") : null;
    };

    // the first on the way that is no component of the framework's: the screen's template
    const screenOf = (way) => way.find((vnode) => vnode.component && kindIn(vnode.component) !== "own");
    // a link: this screen again with other parameters (a sort, a page of a list), or away from it
    const linkOf = (link, way) => {
        const made = comp(way, "mLink");
        const props = made ? made.props : {};
        const url = made ? String(made.proxy.linkHref || props.href || "") : link.getAttribute("href") || "";
        if (link.hasAttribute("download") || (link.target && link.target !== "_self") || (made && made.proxy.external)) return { problem: "leave", detail: "a link to another window, a file or another site" };
        if (made && props.confirmation) return UNKNOWN("it asks for a confirmation");
        if (made && props.loadId) return props.loadMethod === "post" ? WRITES(shellPath(url)) : { asks: [url] };
        // the sorts of a list that the browser draws
        if (url === "#") return { how: "press", asks: [thisScreen()] };
        const to = shellPath(url);
        if (!to) return { problem: "leave", detail: "a link out of the application" };
        if (made && here(url)) return { how: "go", asks: [to] };
        const at = url.indexOf("?");
        return { problem: "link", path: to + (at > 0 ? url.slice(at) : "") };
    };
    const formOf = (way) => { for (let at = way.length - 1; at >= 0; at--) { const one = way[at].component; if (one && FORMS.indexOf(one.type.name) >= 0 && kindOf(one.type) === "own") return one; } return null; };
    // a form's submit: the find of this screen goes to it again with other parameters; any other may write
    const submits = (form) => {
        if (!form) return UNKNOWN("it submits a form of the screen's own");
        if (form.type.name === "mFormGoPage") return { how: "go", asks: [thisScreen()] };
        if (form.type.name !== "mFormLink") return WRITES(shellPath(form.props.action) || oneLine(form.props.action));
        if (form.props.target && form.props.target !== "_self") return { problem: "leave", detail: "a find in another window" };
        return here(form.props.action) ? { how: "go", asks: [thisScreen()] } : { problem: "link", path: shellPath(form.props.action) };
    };
    const TEXTS = ["text", "search", "email", "url", "tel", "number", "date", "time", "datetime-local", "month", "week"];
    const CHOICES = ["checkbox", "radio", "switch"];
    const FIELDS = ["textbox", "searchbox", "spinbutton"];
    // the name of the form's field that el puts its value in: its own, else that of the component around it (a select, a box)
    const fieldName = (el, told) => {
        const fields = (told.form && told.form.proxy && told.form.proxy.fields) || {};
        const named = [el.getAttribute("name")].concat(told.way.slice().reverse().map((vnode) => vnode.component && vnode.component.props && vnode.component.props.name));
        return named.find((name) => typeof name === "string" && name in fields) || "";
    };
    // whether another field of the form asks the server when this one changes
    const askedBy = (form, name) => {
        let found = false;
        const look = (vnode) => {
            if (found || !vnode || typeof vnode !== "object") return;
            if (Array.isArray(vnode)) { vnode.forEach(look); return; }
            if (vnode.component) { const on = vnode.component.props && vnode.component.props.dependsOn; if (on && Object.values(on).indexOf(name) >= 0) found = true; else look(vnode.component.subTree); return; }
            if (Array.isArray(vnode.children)) vnode.children.forEach(look);
        };
        look(form.subTree);
        return found;
    };
    // a field of a form that holds it until its submit: {how: put, asks, form}
    const fieldOf = (el, way, told) => {
        const form = formOf(way);
        const boxes = way.some((vnode) => vnode.component && vnode.component.type.name === "mCheckboxSet");
        if (!form) return boxes ? { how: "put", asks: [] } : UNKNOWN("a field in no form may save by itself");
        const drop = comp(way, "mDropDown");
        if (drop && drop.props.onSelectGoTo) return { problem: "leave", detail: "a choice that goes to another screen" };
        const name = fieldName(el, { form, way });
        if (name && askedBy(form, name)) return UNKNOWN("another field asks the server as it changes");
        const asks = way.slice(way.findIndex((vnode) => vnode.component === form) + 1).filter((vnode) => vnode.component).flatMap((vnode) => asksOf(vnode.component.props));
        const sent = drop && drop.props.submitOnSelect ? submits(form) : null;
        if (sent && sent.problem) return sent;
        return Object.assign({ how: "put", form, asks: asks.concat((sent && sent.asks) || []) }, sent ? { how: "go" } : null, told);
    };

    let looked = null;
    // One look at the page for many controls (the outline's), as each needs the whole of Vue's tree
    page.looking = (body) => { looked = drawn(); try { return body(); } finally { looked = null; } };

    // The link in an item that has one and does nothing itself (the sizes of a list's page), else the element
    const pressed = (el) => {
        const item = el.matches(".q-item") && !el.matches("a") ? el.querySelectorAll("a[href]") : [];
        return item.length === 1 && oneLine(item[0].textContent) === oneLine(el.textContent) ? item[0] : el;
    };
    // What an act does: {how: press | put | go | roll, asks, way, form} when it is known and stays in the page, else {problem, detail, path}.
    page.tell = (el, kind) => {
        if (kind === "click") el = pressed(el);
        const role = page.roleOf(el);
        if (el.disabled === true || el.getAttribute("aria-disabled") === "true" || el.closest("fieldset[disabled]")) return { problem: "disabled" };
        const tree = looked || drawn();
        let at = tree.get(el);
        // text that Vue did not draw scrolls with what it is in
        if (kind === "scroll") for (let around = el.parentElement; !at && around; around = around.parentElement) at = tree.get(around);
        const way = at ? wayTo(at) : null;
        const link = kind === "click" ? el.closest("a[href]") : null;
        if (!way) { const told = link ? linkOf(link, []) : null; return told && told.problem ? told : UNKNOWN("no component of the page drew it"); }
        if (kind === "scroll") {
            const screen = screenOf(way);
            const why = judge(el, way);
            // what loads as it comes into view stands beside as well as around
            return why || (screen && (rollsIn(screen) || strangeIn(screen.component.subTree, true)) ? UNKNOWN("the screen may hear the scroll") : { how: "roll", asks: [], way });
        }
        // what stands in a secret field (the eye that shows it) is as out of reach as the field
        const box = el.closest(".q-field");
        const secret = /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) ? el : box && box.querySelector("input, textarea");
        if (secret && page.secret(secret, page.nameOf(secret, "textbox"))) return { problem: "secret" };
        const type = String(el.type || "").toLowerCase();
        if (type === "file" || comp(way, "QFile") || comp(way, "QUploader")) return WRITES("an upload");
        const misfit = { problem: "kind", detail: role || "element" };
        const choice = CHOICES.indexOf(role) >= 0;
        let told;
        if (kind === "type" || kind === "select" || (choice && (kind === "check" || kind === "click"))) {
            if (kind === "type" && !(el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && TEXTS.indexOf(type) >= 0))) return el.isContentEditable ? UNKNOWN("it is an editor that may save by itself") : misfit;
            if (kind === "select" && !(el.tagName === "SELECT" || comp(way, "QSelect"))) return misfit;
            if (el.readOnly === true && role !== "combobox") return { problem: "disabled" };
            told = fieldOf(el, way);
        } else {
            if (kind !== "click" || page.controls.indexOf(role) < 0 || FIELDS.indexOf(role) >= 0) return misfit;
            const tabs = comp(way, "mSubscreensTabs"), tab = comp(way, "QTab");
            const button = el.closest("button, input");
            if (tabs && tab) {
                const to = (tabs.proxy.subscreens || []).find((one) => one.name === tab.props.name);
                return to ? { problem: "link", path: shellPath(to.pathWithParams) } : UNKNOWN("a tab to another screen");
            }
            if (link) told = linkOf(link, way);
            else if (button && /^(submit|image)$/.test(button.type) && (button.form || button.getAttribute("form"))) {
                const by = button.getAttribute("form");
                const other = by && !formOf(way) ? tree.get(root.document.getElementById(by)) : null;
                told = submits(formOf(other ? wayTo(other) : way));
            } else if (button && button.type === "reset") return UNKNOWN("it puts a form back");
            else if (comp(way, "mFormPaginate")) told = { how: "go", asks: [thisScreen()] };
            // what stands in a field: its choices, its picker
            else if (formOf(way) && comp(way, "QField")) told = fieldOf(el, way);
            else told = role === "option" || role === "combobox" ? fieldOf(el, way) : { how: "press", asks: [] };
        }
        if (told.problem) return told;
        const why = judge(el, way);
        if (why) return why;
        // this screen again: a part of its own may hear that its parameters change, or that it goes
        const page_ = told.how === "go" ? screenOf(way) : null;
        if (page_ && strangeIn(page_.component.subTree, true)) return UNKNOWN("the screen has a part of its own, which may hear it");
        const asks = (told.asks || []).slice();
        if (kind === "click") {
            const dialog = comp(way, "mContainerDialog"), loads = comp(way, "mDynamicDialog");
            const shut = opens(way.slice().reverse().find((vnode) => vnode.component && vnode.el === el) || way[way.length - 1]);
            // the dialog's button, not what is in an open one
            if (dialog && !dialog.proxy.isShown) shut.push(dialog.slots);
            if (loads && !loads.proxy.isShown) asks.push(loads.props.url);
            for (const slots of shut) {
                const found = content(slots);
                if (found.problem) return found;
                asks.push(...found.asks);
            }
        }
        return Object.assign({ how: "press", way, closes: way.some((vnode) => (vnode.dirs || []).some((one) => root.Quasar && one.dir === root.Quasar.ClosePopup)) }, told, { asks: Array.from(new Set(asks.map(shellPath))) });
    };

    /* ---------- what the server knows ---------- */

    // whether a screen or a transition only reads, by its path
    const reads = new Map();
    const learn = (paths) => {
        const asked = Array.from(new Set(paths.filter((path) => path && !reads.has(path)))).slice(0, 200);
        return asked.length ? assist.call("page", { reads: asked }, "POST").then((json) => { asked.forEach((path) => reads.set(path, !!(json.reads && json.reads[path] === true))); }, () => null) : Promise.resolve(null);
    };
    // what was told, with what the server says of what it loads
    const settle = (told) => {
        if (told.problem) return told;
        const bad = told.asks.find((path) => reads.get(path) !== true);
        return bad === undefined ? told : UNKNOWN(bad ? "it loads " + bad + ", which may write or run a script of its own" : "what it loads is not known");
    };
    const ACT_OF = { textbox: "type", searchbox: "type", spinbutton: "type", checkbox: "check", radio: "check", switch: "check", combobox: "select" };
    const tellAs = (el, role) => page.tell(el, ACT_OF[role] || "click");
    // Before an outline: what its controls would load, asked of the server once each
    page.learn = () => {
        const paths = [];
        page.looking(() => page.areas().filter((area) => !area.left).forEach((area) => Array.from(area.el.querySelectorAll('a, button, input, textarea, select, [role], [tabindex="0"]')).slice(0, 3000).forEach((el) => {
            const role = page.roleOf(el);
            if (page.controls.indexOf(role) >= 0) paths.push(...(tellAs(el, role).asks || []));
        })));
        return learn(paths);
    };
    // Whether the outline says of a control that only the user can press it. A link is not marked: go takes the page there.
    page.userOnly = (el, role) => { const told = settle(tellAs(el, role)); return !!told.problem && ["link", "disabled", "secret"].indexOf(told.problem) < 0; };

    /* ========== doing it ========== */

    // the value of a field as the user's typing sets it: the element's own setter, which Vue's does not see, then its events
    const put = (el, value) => {
        const proto = el.tagName === "TEXTAREA" ? root.HTMLTextAreaElement : el.tagName === "SELECT" ? root.HTMLSelectElement : root.HTMLInputElement;
        Object.getOwnPropertyDescriptor(proto.prototype, "value").set.call(el, value);
        el.dispatchEvent(new root.Event("input", { bubbles: true }));
        el.dispatchEvent(new root.Event("change", { bubbles: true }));
    };
    const same = (one, other) => oneLine(one).toLowerCase() === oneLine(other).toLowerCase();
    const MOST = 20;
    const noChoice = (labels) => ({ problem: "choice", detail: labels.slice(0, MOST).map((label) => oneLine(label).slice(0, 60)).filter((label) => label).join("; ") + (labels.length > MOST ? "; and " + (labels.length - MOST) + " more" : "") });
    // choose an option of a field by its text or its value; a select of Quasar's may ask for its options as it opens
    const choose = (el, way, value, stopped, there) => {
        if (el.tagName === "SELECT") {
            const options = Array.from(el.options);
            const found = options.find((one) => same(one.textContent, value)) || options.find((one) => one.value === value);
            return Promise.resolve(found ? page.belt(() => put(el, found.value)) : noChoice(options.map((one) => one.textContent)));
        }
        const select = comp(way, "QSelect").proxy;
        const label = (one) => String(select.getOptionLabel(one));
        return settled(page.belt(() => select.showPopup())).then((act) => {
            if (stopped() || !there()) over(act);
            // the user's own key or press since it opened is theirs
            if (stopped()) return { problem: "busy" };
            // drawn in place meanwhile, it may be the field of another record
            if (!there()) return { problem: "gone" };
            const options = Array.from(select.options || []);
            const found = options.find((one) => same(label(one), value)) || options.find((one) => String(select.getOptionValue(one)) === value);
            if (found === undefined) { select.hidePopup(); return noChoice(options.map(label)); }
            const chosen = page.belt(() => { if (!select.isOptionSelected(found)) select.toggleOption(found, true); select.hidePopup(); });
            chosen.refused = act.refused;
            over(act);
            return chosen;
        });
    };
    const scrollerOf = (el) => {
        for (let at = el; at && at !== root.document.body; at = at.parentElement) if (at.scrollHeight > at.clientHeight + 4 && /(auto|scroll)/.test(root.getComputedStyle(at).overflowY)) return at;
        return root.document.scrollingElement;
    };
    const roll = (el, value) => {
        const box = scrollerOf(el), by = box.clientHeight * 0.8;
        box.scrollTo({ top: value === "top" ? 0 : value === "bottom" ? box.scrollHeight : value === "up" ? box.scrollTop - by : box.scrollTop + by, behavior: "instant" });
    };
    const checkedNow = (el) => (el.tagName === "INPUT" ? el.checked : el.getAttribute("aria-checked") === "true");
    const DONE = { click: "clicked", type: "typed in", select: "chose in", check: "set", scroll: "scrolled" };
    const SAYS = { click: "Click", type: "Type here", select: "Choose here", check: "Check", scroll: "Scroll" };

    // Whether the user lets agents work the screens el is in: the server tells, when they turned anything off.
    const allowed = (p, el) => {
        if (!p.guarded) return Promise.resolve(true);
        const area = page.areas().filter((one) => one.el.contains(el)).sort((one, other) => (one.el.contains(other.el) ? 1 : -1))[0];
        return assist.call("page", Object.assign({}, p.asked, { may: [page.pathOf(page.pagePath())].concat(area ? area.screens : [""]) }), "POST").then((json) => json.may === true, () => false);
    };
    // An act may take the focus (a dialog, a menu), so it waits for the end of what the user types, in Assist too: true once
    // they have stopped for a moment, false when they go on for ms.
    const stillFor = (ms) => {
        const began = Date.now();
        const look = () => (Date.now() - (assist.lastInputAt || 0) > 1000 ? true : Date.now() - began > ms ? false : later(100).then(look));
        return Promise.resolve(look());
    };
    // the focus back where the user had it in Assist, unless a menu is open, which would close
    const refocus = (was) => {
        const doc = root.document;
        if (!was || !was.isConnected || doc.activeElement === was || !was.closest("[data-assist-self]") || Array.from(doc.querySelectorAll(".q-menu")).some((one) => one.offsetHeight > 0)) return;
        was.focus({ preventScroll: true });
    };

    // An act the server asked for ({kind, ref, value, label, maxChars}): {ok: true, text, elements, screens} or {ok: false, problem}.
    // It is shown first, as point does; the user's own click, key or scroll before it is done stops it.
    page.perform = (p) => {
        const began = Date.now();
        const stopped = () => page.workedAt() > began;
        const el = page.elementOf(p.ref);
        // whether it may be done, looked at before it is shown and again as it is done
        const look = () => {
            if (!el || page.elementOf(p.ref) !== el) return { problem: "gone" };
            if (page.reader().why(el)) return { problem: "closed" };
            if (!page.shown(el) || assist.canvasShown()) return { problem: "hidden" };
            const told = settle(page.tell(el, p.kind));
            if (told.problem) return told;
            // what loses the user's text is not done: the screen again, a dialog's close
            const dialog = told.closes && p.kind === "click" ? el.closest(".q-dialog") : null;
            const forms = told.how === "go" ? page.unsaved() : dialog ? page.unsaved(dialog) : [];
            if (forms.length) return { problem: "unsaved", forms };
            // and their own text in a field stays
            const name = told.form && told.form.type.name === "mForm" && fieldName(el, told);
            return name && page.typed(told.form.proxy, name) ? { problem: "unsaved", forms: [page.nameOf(el, page.roleOf(el)) || name] } : told;
        };
        const refuse = (told) => ({ ok: false, problem: told.problem, detail: told.detail, path: told.path, forms: told.forms });
        if (began - page.workedAt() < 1500) return Promise.resolve({ ok: false, problem: "busy" });
        return learn((el && el.isConnected && page.tell(el, p.kind).asks) || []).then(() => {
            const first = look();
            if (!first.problem) return Promise.all([allowed(p, el), stillFor(2500)]);
            // the press is the user's: the button is shown to them
            if (first.problem !== "write" || p.kind !== "click") return refuse(first);
            return page.point(p.ref, T("This one is for you to press")).then((shown) => Object.assign(refuse(first), { pointed: !!shown.ok }));
        }).then((ready) => {
            if (!Array.isArray(ready)) return ready;
            if (!ready[0]) return { ok: false, problem: "withheld" };
            if (!ready[1]) return { ok: false, problem: "busy" };
            return page.point(p.ref, p.label || T(SAYS[p.kind])).then((shown) => (shown.ok ? later(page.reduced() ? Math.min(100, page.pace.shown) : page.pace.shown).then(() => {
                if (stopped()) return { ok: false, problem: "busy" };
                const told = look();
                return told.problem ? refuse(told) : done(p, el, told, shown, stopped);
            }) : shown));
        });
    };
    const done = (p, el, told, shown, stopped) => {
        const was = root.document.activeElement;
        // a navigation the page makes because of this is not the user's (assist.onUrl)
        assist.agentNavAt = Date.now();
        const value = p.value === undefined || p.value === null ? "" : String(p.value);
        if (p.kind === "check" && checkedNow(el) === (value !== "false")) return { ok: true, text: "it is " + (value === "false" ? "not checked" : "checked") + " already", elements: 1 };
        const acted = p.kind === "select" ? choose(el, told.way, value, stopped, () => page.elementOf(p.ref) === el) : Promise.resolve(page.belt(() => { if (p.kind === "type") put(el, value); else if (p.kind === "scroll") roll(el, value); else pressed(el).click(); }));
        return acted.then((act) => {
            if (act.problem) return { ok: false, problem: act.problem, detail: act.detail };
            return settled(act).then(() => {
                // not when the page was drawn in place meanwhile: the field may be another record's
                const name = page.elementOf(p.ref) === el && told.form && fieldName(el, told);
                if (name) { page.filled(told.form.proxy, name); assist.markField(told.form.subTree.el, name, "ui.fill"); }
                // the screen again, with what it fills itself with
                return told.how === "go" ? page.ready(WAIT).then((at) => settled(act).then(() => at)) : "still";
            }).finally(() => over(act)).then((at) => (at ? page.read({ maxChars: p.maxChars }) : { ok: false, problem: act.refused ? "refused" : "loading" })).then((found) => {
                if (!found.ok) return found;
                refocus(was);
                // what was done is seen in the page now, and the words would cover what stands above
                page.unmark(el);
                const line = p.kind !== "click" && page.elementOf(p.ref) === el && page.shown(el) ? page.lineFor(el) : shown.text.replace(/^shown to the user: /, "");
                return Object.assign(found, { text: DONE[p.kind] + " " + line + "\n" + (act.refused ? "what this loads tried to write, which was refused, so a part of the page may be missing: use screen for it, or ask the user to press\n" : "") + found.text });
            });
        });
    };
})(typeof window !== "undefined" ? window : globalThis);
