/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * moqui.assist.page.perform: the acts of the agent's `page` tool in the user's page (docs/ai/Assist.md "The user's page"): click,
 * type, select, check and scroll on an element of the outline. They only change what the page shows or what its fields hold.
 *
 * THE RULE: Assist never sends a write from the user's own page. Two things hold it, and each is there for where the other may fail:
 *   - telling (tell): what an act does is found before it, from what the page declares and never from its words: the components
 *     that drew the element (Vue's own tree), the form it is in, the link's path, and each handler on the way. The framework's and
 *     Quasar's own components are known by name; the script of a screen is not, so what runs it is refused, but for a plain
 *     assignment. What cannot be told is refused. A .qvue screen says of a part that its controls only change what is shown with
 *     data-ai-act="view".
 *   - the net: what the page asks because of an act carries X-Moqui-Assist-Act, and the server runs it in the read fence
 *     (moqui-core screen/mod.rs), so a write that comes all the same is refused there. "Because of" follows the act through its
 *     timers (a debounce) and the answers of its requests, and for a short time it is all the page asks. What cannot carry the
 *     mark (a socket's message, a beacon, a native form, another window or site) is held back here. No act is done
 *     before the server has answered one request with the mark: an app that drops it has no net.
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

    /* ========== the net ========== */

    const MARK = "X-Moqui-Assist-Act";
    // the longest an act's answer waits for that, the longest all that
    // the page asks is marked, and how long what repeats (an interval, a timer that sets itself again) goes on being the act's
    const WAIT = 3000, OPEN = 10000, REPEATS = 15000;

    // the act whose work runs now: its handlers, the microtasks after them, its timers, the answers of its requests
    let zone = null;
    // the last act while the page is not quiet after it: whatever is asked then is marked too
    let open = null;
    const ended = (act) => !act || Date.now() - act.began > OPEN || (act.pending === 0 && Date.now() > act.due && Date.now() - act.last > net.quiet);
    const owner = () => {
        if (zone) return zone;
        if (open && ended(open)) open = null;
        return open;
    };
    // the zone ends at the next task: the microtasks in between (a promise's then, Vue's own updates) are still the act's
    const over = root.MessageChannel ? new root.MessageChannel() : null;
    if (over) over.port1.onmessage = () => { zone = null; };
    const enter = (act) => {
        zone = act;
        act.last = Date.now();
        if (over) over.port2.postMessage(0); else root.Promise.resolve().then(() => { zone = null; });
    };
    const held = (act, what) => { act.held.push(what); console.info("Assist's act in the page: " + what + " was held back"); };

    const net = page.net = {
        installed: false,
        proved: null,
        // how long the page must be quiet for an act to be over, and how long an act is shown before it is done
        quiet: 250,
        shown: 500,
        // run fn as a new act: {began, refused, held}
        begin(fn) {
            net.install();
            const now = Date.now();
            const act = { began: now, last: now, due: now, pending: 0, refused: false, held: [] };
            open = act;
            enter(act);
            fn();
            return act;
        },
        // resolves once the page is quiet after the act, or after ms
        settled(act, ms) {
            const started = Date.now();
            return new Promise((resolve) => {
                const look = () => { if (ended(act) || Date.now() - started > (ms || WAIT)) resolve(act); else net.later(look, 40); };
                net.later(look, 40);
            });
        },
        later: (fn, ms) => root.setTimeout(fn, ms),
        // Whether the server sees the marks: one request with the mark, answered with it. Asked once for each page load.
        prove() {
            if (net.proved) return net.proved;
            net.install();
            const url = assist.base() + assist.paths().calls + "/tasks";
            net.proved = net.fetch(url, { credentials: "same-origin", headers: { Accept: "application/json", [MARK]: "1" } })
                .then((answer) => { if (!answer.headers.get(MARK)) throw new Error("the server's answer has no " + MARK); return true; })
                .catch((err) => { console.warn("Assist does no acts in this page", err); net.proved = null; return false; });
            return net.proved;
        },
        // In place of the page's own ways to ask and to wait, once, at the first act: each does what it did when no act is on.
        install() {
            if (net.installed) return;
            net.installed = true;
            const doc = root.document;
            const own = { setTimeout: root.setTimeout, setInterval: root.setInterval, frame: root.requestAnimationFrame, idle: root.requestIdleCallback,
                fetch: root.fetch, beacon: root.navigator.sendBeacon, open: root.open };
            net.fetch = (...args) => own.fetch.apply(root, args);
            net.later = (fn, ms) => own.setTimeout.call(root, fn, ms);

            // what an act sets to run later is the act's when it runs
            // (an act whose write was refused keeps all that: what failed may be tried again for as long as the page stands)
            const goesOn = (act) => act.refused || Date.now() - act.began < REPEATS;
            const once = (name, wait) => {
                const set = own[name];
                if (!set) return null;
                return function (fn, ...rest) {
                    const act = zone;
                    if (!act || typeof fn !== "function" || !goesOn(act)) return set.call(root, fn, ...rest);
                    const ms = wait(rest);
                    if (ms <= WAIT) act.due = Math.max(act.due, Date.now() + ms);
                    return set.call(root, function (...args) { enter(act); return fn.apply(this, args); }, ...rest);
                };
            };
            root.setTimeout = once("setTimeout", (rest) => Number(rest[0]) || 0);
            root.requestAnimationFrame = once("frame", () => 20);
            if (own.idle) root.requestIdleCallback = once("idle", () => 50);
            root.setInterval = function (fn, ...rest) {
                const act = zone;
                if (!act || typeof fn !== "function") return own.setInterval.call(root, fn, ...rest);
                return own.setInterval.call(root, function (...args) { if (goesOn(act)) enter(act); return fn.apply(this, args); }, ...rest);
            };

            // the answer's body is read in a task of its own: what goes on from there is the act's too
            const carried = (act, answer) => {
                ["text", "json", "blob", "arrayBuffer", "formData"].forEach((name) => {
                    answer[name] = () => {
                        act.pending++;
                        return root.Response.prototype[name].call(answer).then((value) => { act.pending--; enter(act); return value; }, (err) => { act.pending--; enter(act); throw err; });
                    };
                });
                return answer;
            };
            const other = (url) => { try { const at = new root.URL(url, root.location.href); return /^https?:$/.test(at.protocol) && at.origin !== root.location.origin; } catch (err) { return false; } };
            const named = (url) => { try { return new root.URL(url, root.location.href).pathname; } catch (err) { return ""; } };
            // the page's telemetry is never the act's, nor are Assist's own calls that only come in the same moment
            const spared = (url, strict) => { const path = named(url); return path.indexOf("/rum/") === 0 || (!strict && path.indexOf(assist.base() + assist.paths().calls + "/") === 0); };
            const reads = (method) => /^(GET|HEAD|OPTIONS)$/i.test(method || "GET");
            root.fetch = function (input, init) {
                const act = owner();
                const asked = root.Request && input instanceof root.Request ? input : null;
                const url = asked ? asked.url : String(input);
                const strict = !!act && zone === act;
                if (!act || spared(url, strict)) return own.fetch.apply(root, arguments);
                if (other(url)) {
                    if (!strict || reads((init && init.method) || (asked && asked.method))) return own.fetch.apply(root, arguments);
                    held(act, "a request to another site");
                    return Promise.reject(new TypeError("not sent for Assist's act in the page"));
                }
                const headers = new root.Headers((init && init.headers) || (asked ? asked.headers : undefined));
                headers.set(MARK, "1");
                act.pending++;
                return own.fetch.call(root, input, Object.assign({}, init, { headers })).then((answer) => {
                    act.pending--;
                    act.last = Date.now();
                    if (strict && answer.headers.get(MARK) === "refused") act.refused = true;
                    if (!strict) return answer;
                    enter(act);
                    return carried(act, answer);
                }, (err) => { act.pending--; act.last = Date.now(); if (strict) enter(act); throw err; });
            };
            const Xhr = root.XMLHttpRequest && root.XMLHttpRequest.prototype;
            if (Xhr) {
                const begin = Xhr.open, send = Xhr.send;
                Xhr.open = function (method, url) { this.assistAsked = { method, url: String(url) }; return begin.apply(this, arguments); };
                Xhr.send = function () {
                    const act = owner(), asked = this.assistAsked;
                    const strict = !!act && zone === act;
                    if (act && asked && !spared(asked.url, strict)) {
                        if (!other(asked.url)) this.setRequestHeader(MARK, "1");
                        else if (strict && !reads(asked.method)) { held(act, "a request to another site"); this.abort(); return undefined; }
                        if (strict) this.addEventListener("readystatechange", () => enter(act));
                    }
                    return send.apply(this, arguments);
                };
            }

            // what cannot carry the mark is held back, when it is the act's own
            if (own.beacon) root.navigator.sendBeacon = function (url) {
                if (!zone || spared(String(url), true)) return own.beacon.apply(root.navigator, arguments);
                held(zone, "a beacon");
                return false;
            };
            const Socket = root.WebSocket && root.WebSocket.prototype;
            if (Socket) {
                const send = Socket.send;
                Socket.send = function (data) {
                    // a part of the page that says which topics it listens to
                    if (!zone || (typeof data === "string" && /^(un)?subscribe:/.test(data))) return send.apply(this, arguments);
                    held(zone, "a message of a socket");
                    return undefined;
                };
            }
            // a desktop client's outbox sends for the page later, with no mark
            const outbox = moqui.hostOutbox;
            if (typeof outbox === "function") moqui.hostOutbox = () => (zone ? null : outbox());
            root.open = function () {
                if (!zone) return own.open.apply(root, arguments);
                held(zone, "another window");
                return null;
            };
            const Form = root.HTMLFormElement.prototype, submit = Form.submit;
            Form.submit = function () { if (zone) { held(zone, "a form"); return undefined; } return submit.apply(this, arguments); };
            const leaves = (el) => { const link = el && el.closest ? el.closest("a[href], area[href]") : null; return !!link && (link.hasAttribute("download") || !!(link.target && link.target !== "_self") || other(link.href) || /^(blob|data|mailto|tel|sms):/.test(link.href)); };
            const click = root.HTMLElement.prototype.click;
            root.HTMLElement.prototype.click = function () { if (zone && !this.isConnected && leaves(this)) { held(zone, "a download or a link"); return undefined; } return click.apply(this, arguments); };
            // after the page's own handlers: what is left to the browser then would load another page
            root.addEventListener("submit", (event) => { if (zone && !event.defaultPrevented) { event.preventDefault(); held(zone, "a form"); } });
            root.addEventListener("click", (event) => { if (zone && !event.isTrusted && !event.defaultPrevented && leaves(event.target)) { event.preventDefault(); held(zone, "a download or a link"); } });
            if (root.navigation && root.navigation.addEventListener) root.navigation.addEventListener("navigate", (event) => {
                if (zone && event.cancelable && !event.destination.sameDocument) { event.preventDefault(); held(zone, "another page"); }
            });

            // what the user does from here on is theirs, at once; what the act set to run later stays the act's
            ["pointerdown", "keydown", "touchstart"].forEach((kind) => root.addEventListener(kind, (event) => {
                if (!event.isTrusted || (event.target && event.target.closest && event.target.closest("[data-assist-self]"))) return;
                zone = null;
                open = null;
            }, { capture: true, passive: true }));
        }
    };

    /* ========== telling what an act does ========== */

    // The framework's components whose own handlers only change what the page shows or what its fields hold (docs/ui/Qvt-Client.md).
    // m-form's and m-form-link's submit are told apart below; any other component of the framework is not known here.
    const KNOWN = ["m-container-box", "m-box-body", "m-dialog", "m-container-dialog", "m-dynamic-container", "m-dynamic-dialog", "m-tree-top", "m-tree-item",
        "m-checkbox-set", "m-form", "m-form-link", "m-form-paginate", "m-form-go-page", "m-form-list", "m-field", "m-date-time", "m-date-period", "m-time-range",
        "m-display", "m-drop-down", "m-text-line", "m-text-area", "m-check", "m-radio", "m-range-find", "m-text-find", "m-link", "m-subscreens-tabs",
        "m-subscreens-active", "m-subscreens-panel", "m-number-card", "m-nav-card"];
    // those that hold the template of a screen and add no handler of their own to it: what is in it is judged
    const FRAMES = ["m-static-form-list", "m-scope"];
    const FORMS = ["mForm", "mFormLink", "mFormGoPage"];
    // the methods that the screens' templates hand to a control, and what they write in its place (framework template/screen)
    const SAFE_METHODS = ["clearForm", "setCheckboxAllState", "clickCheckbox", "sortBy", "setPageIndex"];
    const TEMPLATE_CALLS = [
        /^\(value,\s*event\)\s*=>\s*\{\s*(?:_ctx\.)?(formProps|mqSel)\.clickCheckbox\(event \|\| \{\},\s*\w+\);\s*(?:_ctx\.)?\1\.checkboxStates\[\w+\]\s*=\s*value;?\s*\}$/,
        /^\$event\s*=>\s*\(+(?:_ctx\.)?hs\.sortBy\((?:"[^"\\]*"|'[^'\\]*')\)\)+$/
    ];
    // $event => ((name.of.it) = $event), and name = a plain value or its own opposite
    const ASSIGNS = /^\(?\$event\)?\s*=>\s*\(*\s*([A-Za-z_$][\w$]*(?:\.[\w$]+|\[(?:\w+|'[^'\\]*'|"[^"\\]*")\])*)\s*\)?\s*=\s*(\$event|'[^'\\]*'|"[^"\\]*"|-?[\d.]+|true|false|null|!\(?[\w$.]+\)?)\s*\)*$/;
    const PARTS = ["methods", "computed", "watch"];
    // what hears the browser itself, or goes on by itself, so that a handler need not show in the template
    const HEARS = /addEventListener|\$watch|\$on\b|setInterval|IntersectionObserver|MutationObserver|\bwatchEffect\b/;

    // the handler under the one that stops or keeps the event (Vue's withModifiers and withKeys), which the page's templates call
    const inner = new WeakMap();
    ["withModifiers", "withKeys"].forEach((name) => {
        const vue = root.Vue;
        const own = vue && vue[name];
        if (typeof own !== "function") return;
        try { vue[name] = (fn, how) => { const made = own(fn, how); if (typeof fn === "function" && typeof made === "function") inner.set(made, fn); return made; }; } catch (err) { /* it cannot be told then */ }
    });
    const plain = (fn) => { let at = fn; for (let left = 4; left && inner.has(at); left--) at = inner.get(at); return at; };

    const registered = () => (assist.vm && assist.vm.$ && assist.vm.$.appContext.components) || {};
    let names = null;
    // the framework's name of a component ("m-form"), or "": by what the app registered, not by what one calls itself
    const ownName = (type) => {
        const all = registered();
        if (!names || names.count !== Object.keys(all).length) { names = { count: Object.keys(all).length, of: new Map() }; Object.keys(all).forEach((name) => { if (!names.of.has(all[name])) names.of.set(all[name], name); }); }
        return names.of.get(type) || "";
    };
    const isQuasar = (type) => !!type && !!type.name && /^Q[A-Z]/.test(type.name) && !!root.Quasar && root.Quasar[type.name] === type;
    const isVue = (type) => !!type && !!root.Vue && [root.Vue.Transition, root.Vue.TransitionGroup, root.Vue.KeepAlive, root.Vue.BaseTransition].indexOf(type) >= 0;
    const isRoot = (instance) => !!instance && !!assist.vm && instance === assist.vm.$;
    const trusted = (instance) => !!instance && (isRoot(instance) || isQuasar(instance.type) || isVue(instance.type) || KNOWN.indexOf(ownName(instance.type)) >= 0);
    const isFrame = (type) => FRAMES.indexOf(ownName(type)) >= 0 || type.name === "mStaticScreen";
    const comp = (path, name) => { for (let at = path.length - 1; at >= 0; at--) { const one = path[at].component; if (one && one.type.name === name && trusted(one)) return one; } return null; };

    // What the script of a component is: {plain} with none (a screen's template alone), else its state's watchers and what it hears.
    const scripts = new WeakMap();
    const scriptOf = (type) => {
        if (scripts.has(type)) return scripts.get(type);
        const own = Object.keys(type).filter((key) => ["template", "render", "name", "staticRenderFns", "inheritAttrs", "components"].indexOf(key) < 0 && key.indexOf("__") !== 0);
        const texts = own.flatMap((key) => (PARTS.indexOf(key) >= 0 && type[key] && typeof type[key] === "object" ? Object.values(type[key]) : [type[key]]))
            .flatMap((one) => (one && typeof one === "object" ? [one.get, one.set, one.handler] : [one])).filter((one) => typeof one === "function").map((one) => Function.prototype.toString.call(one));
        const found = { plain: isFrame(type) || !own.length, hears: texts.some((text) => HEARS.test(text)), reacts: !!(type.watch || type.setup || type.updated || type.mixins || type.extends || type.beforeUpdate),
            computed: Object.keys(type.computed || {}) };
        scripts.set(type, found);
        return found;
    };

    // The vnodes from the app to the one that drew el, the last of them; null when Vue did not draw it (text of a record, a script's).
    const drawnBy = (el) => {
        const path = [];
        const visit = (vnode) => {
            if (!vnode || typeof vnode !== "object") return false;
            if (Array.isArray(vnode)) return vnode.some(visit);
            path.push(vnode);
            let found = false;
            if (vnode.component) found = visit(vnode.component.subTree);
            else if (vnode.suspense) found = visit(vnode.suspense.activeBranch);
            else if (vnode.el === el && typeof vnode.type === "string") found = true;
            else if (Array.isArray(vnode.children)) found = vnode.children.some(visit);
            if (!found) path.pop();
            return found;
        };
        const top = assist.vm && assist.vm.$;
        return top && visit(top.subTree) ? path : null;
    };

    const VIEW = '[data-ai-act="view"]';
    const UNKNOWN = (what) => ({ problem: "unknown", detail: what });
    const PRESS = /^on(Click|Change|Input|Submit)/, PUT = /^on(Input|Change|Blur|Focusout)/, ROLL = /^onScroll/;
    const DOM_EVENT = /^on(Click|Aux|Mouse|Pointer|Touch|Key|Focus|Blur|Input|Change|Drag|Drop|Scroll|Wheel|Paste|Copy|Cut|Contextmenu|Dblclick|Submit|Reset|Composition|Load|Error|Select|Invalid|Animation|Transition|Vnode)/;

    // Whether a handler only sets something, for what the element is (field: what it sets is the point, and may be saved by itself)
    const harmless = (handler, author, path, field) => [].concat(handler).every((one) => {
        if (one === null || one === undefined) return true;
        if (typeof one !== "function") return false;
        const fn = plain(one);
        if (path.some((vnode) => vnode.component && (trusted(vnode.component) || isFrame(vnode.component.type)) && !!vnode.component.proxy && SAFE_METHODS.some((name) => vnode.component.proxy[name] === fn))) return true;
        if (!author) return false;
        const script = scriptOf(author.type);
        const text = Function.prototype.toString.call(fn).trim();
        if (script.plain && TEMPLATE_CALLS.some((call) => call.test(text))) return true;
        const set = ASSIGNS.exec(text);
        if (!set) return false;
        const name = set[1].replace(/^(_ctx|\$data|\$setup|_unref)\./, "").split(/[.[]/)[0];
        if (script.plain) return true;
        // a name of the screen's own state: what its script does when that changes is not known
        const mine = name.charAt(0) !== "$" && !!author.proxy && name in author.proxy;
        return !mine || (!field && !script.reacts && script.computed.indexOf(name) < 0);
    });

    // Why an act on el cannot be told to be harmless from what drew it, or null. kind: press, put (into a field) or roll.
    const judge = (el, path, kind, field) => {
        const heard = kind === "roll" ? ROLL : kind === "put" ? PUT : PRESS;
        for (let at = el; at; at = at.parentElement) {
            if (Array.from(at.attributes).some((one) => /^on[a-z]/.test(one.name) && typeof at[one.name] === "function")) return UNKNOWN("it runs a script of the page");
            if (at.isContentEditable && kind !== "roll") return UNKNOWN("it is in an editor that may save by itself");
        }
        // a part whose screen says that its controls only change what is shown: what is in it is taken at its word
        // (by the vnode's props: one that a later drawing did not change has no element to compare)
        const from = path.findIndex((vnode) => typeof vnode.type === "string" && !!vnode.props && vnode.props["data-ai-act"] === "view");
        const sayer = from >= 0 ? path[from].ctx : null;
        const authors = new Set();
        for (let at = path.length - 1; at >= 0; at--) {
            const vnode = path[at], instance = vnode.component, author = vnode.ctx;
            const covered = from >= 0 && at >= from;
            if (instance && !trusted(instance) && !isFrame(instance.type)) {
                const name = ownName(instance.type);
                if (name) return UNKNOWN("what " + name + " does is not known");
                if (instance !== sayer && !covered && scriptOf(instance.type).hears) return UNKNOWN("the screen's own script may hear it");
            }
            if (covered) continue;
            authors.add(author);
            const props = vnode.props || {};
            if (!trusted(author)) {
                const bad = Object.keys(props).find((key) => {
                    if (!/^on[A-Z]/.test(key) || !props[key]) return false;
                    // an event of the browser counts when the act makes it; one of a component always may be made
                    if (DOM_EVENT.test(key) ? !heard.test(key) : !instance || key === "onSubmitted") return false;
                    return !harmless(props[key], author, path, field);
                });
                if (bad) return UNKNOWN("it runs the screen's own script");
            }
            const all = root.Quasar || {}, vue = root.Vue || {};
            const strange = (vnode.dirs || []).some((one) => ![all.ClosePopup, all.Ripple, all.TouchHold, all.TouchPan, all.TouchRepeat, all.TouchSwipe, all.Intersection, all.Mutation, all.Morph, all.Scroll,
                all.ScrollFire, vue.vShow, vue.vModelText, vue.vModelCheckbox, vue.vModelRadio, vue.vModelSelect, vue.vModelDynamic, (assist.vm.$.appContext.directives || {})["m-columns"]].some((known) => known && known === one.dir) && !trusted(author));
            if (strange) return UNKNOWN("it has a directive of the screen's own");
        }
        // an inline script of a screen this is in may hear anything in it
        let script = false;
        const look = (vnode) => {
            if (script || !vnode || typeof vnode !== "object") return;
            if (Array.isArray(vnode)) { vnode.forEach(look); return; }
            if (vnode.component) { if (ownName(vnode.component.type) === "m-script" && authors.has(vnode.ctx) && vnode.ctx !== sayer && !isRoot(vnode.ctx)) script = true; else look(vnode.component.subTree); return; }
            if (Array.isArray(vnode.children)) vnode.children.forEach(look);
        };
        const screens = path.filter((vnode) => vnode.component && !trusted(vnode.component));
        if (screens.length) look(screens[0].component.subTree);
        return script ? UNKNOWN("the screen has an inline script, which may hear it") : null;
    };
    // what opens from el (a menu or a date picker in a button) and tells its own events to the screen
    const opens = (vnode, path) => {
        let bad = null;
        const look = (one) => {
            if (bad || !one || typeof one !== "object") return;
            if (Array.isArray(one)) { one.forEach(look); return; }
            if (one.component) {
                const name = ownName(one.component.type);
                if (one !== vnode && !trusted(one.component) && name) { bad = UNKNOWN("what " + name + " does is not known"); return; }
                if (!trusted(one.ctx) && Object.keys(one.props || {}).some((key) => /^on[A-Z]/.test(key) && !DOM_EVENT.test(key) && !harmless(one.props[key], one.ctx, path, false))) { bad = UNKNOWN("what it opens runs the screen's own script"); return; }
                look(one.component.subTree);
                return;
            }
            if (Array.isArray(one.children)) one.children.forEach(look);
        };
        look(vnode);
        return bad;
    };

    const WRITES = (detail) => ({ problem: "write", detail });
    const shellPath = (url) => page.pathOf(url).replace(/^\/qapps(?=\/|$)/, "/apps");
    const here = (url) => { const path = shellPath(url); return !!path && path === shellPath(page.pagePath()); };
    // a link: this screen again with other parameters (a sort, a page of a list), or away from it
    const linkOf = (link, path) => {
        const made = comp(path, "mLink");
        const props = made ? made.props : {};
        const url = made ? String(made.proxy.linkHref || props.href || "") : link.getAttribute("href") || "";
        if (link.hasAttribute("download") || (link.target && link.target !== "_self") || (made && made.proxy.external)) return { problem: "leave", detail: "a link to another window, a file or another site" };
        if (made && props.loadId) return props.loadMethod === "post" ? WRITES(shellPath(url)) : props.confirmation ? UNKNOWN("it asks for a confirmation") : { how: "press" };
        if (url === "#" || url === "") return { how: "press" };
        const to = shellPath(url);
        if (!to) return { problem: "leave", detail: "a link out of the application" };
        if (made && !props.confirmation && here(url)) return { how: "go" };
        const at = url.indexOf("?");
        return { problem: "link", path: to + (at > 0 ? url.slice(at) : "") };
    };
    const formOf = (path) => { for (let at = path.length - 1; at >= 0; at--) { const one = path[at].component; if (one && FORMS.indexOf(one.type.name) >= 0 && trusted(one)) return one; } return null; };
    // a form's submit: the find of this screen goes to it again with other parameters; any other may write
    const submits = (form) => {
        if (!form) return UNKNOWN("it submits a form of the screen's own");
        if (form.type.name === "mFormGoPage") return { how: "go" };
        if (form.type.name !== "mFormLink") return WRITES(shellPath(form.props.action) || oneLine(form.props.action));
        if (form.props.target && form.props.target !== "_self") return { problem: "leave", detail: "a find in another window" };
        return here(form.props.action) ? { how: "go" } : { problem: "link", path: shellPath(form.props.action) };
    };
    const TEXTS = ["text", "search", "email", "url", "tel", "number", "date", "time", "datetime-local", "month", "week"];
    const isField = (el) => /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName);
    // the name of the form's field that el puts its value in: its own, else that of the component around it (a select, a box)
    const fieldName = (el, told) => {
        const fields = (told.form && told.form.proxy && told.form.proxy.fields) || {};
        const named = [el.getAttribute("name")].concat(told.path.slice().reverse().map((vnode) => vnode.component && vnode.component.props && vnode.component.props.name));
        return named.find((name) => typeof name === "string" && name in fields) || "";
    };
    const dropSubmits = (path) => {
        const drop = comp(path, "mDropDown");
        if (!drop) return null;
        if (drop.props.onSelectGoTo) return { problem: "leave", detail: "a choice that goes to another screen" };
        return drop.props.submitOnSelect ? submits(formOf(path)) : null;
    };

    // What an act does: {how: press | put | go | roll, path, form} when it stays in the page, else {problem, detail, path}.
    page.tell = (el, kind) => {
        const role = page.roleOf(el);
        if (el.disabled === true || el.getAttribute("aria-disabled") === "true" || el.closest("fieldset[disabled]")) return { problem: "disabled" };
        const path = drawnBy(el);
        if (kind === "scroll") {
            // text that Vue did not draw scrolls with what it is in
            let around = path;
            for (let at = el.parentElement; !around && at; at = at.parentElement) around = drawnBy(at);
            return around ? judge(el, around, "roll", false) || { how: "roll", path: around } : UNKNOWN("no component of the page drew it");
        }
        // a fold of the page's own text does nothing else
        if (!path && el.tagName === "SUMMARY" && kind === "click" && !el.closest("[onclick]")) return { how: "press", path: [] };
        if (!path) {
            const link = kind === "click" ? el.closest("a[href]") : null;
            const told = link ? linkOf(link, []) : null;
            return told && told.problem ? told : UNKNOWN("no component of the page drew it");
        }
        // what stands in a secret field (the eye that shows it) is as out of reach as the field
        const box = el.closest(".q-field");
        const own = box ? box.querySelector("input, textarea") : null;
        if (own && kind !== "scroll" && page.secret(own, page.nameOf(own, "textbox"))) return { problem: "secret" };
        const type = String(el.type || "").toLowerCase();
        if (type === "file" || comp(path, "QFile") || comp(path, "QUploader")) return WRITES("an upload");
        const choice = ["checkbox", "radio", "switch"].indexOf(role) >= 0;
        if (kind === "type" || kind === "select" || (kind === "check" && choice)) {
            if (kind === "type" && !(el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && TEXTS.indexOf(type) >= 0))) return el.isContentEditable ? UNKNOWN("it is an editor that may save by itself") : { problem: "kind", detail: role || "element" };
            if (kind === "select" && !(el.tagName === "SELECT" || comp(path, "QSelect"))) return { problem: "kind", detail: role || "element" };
            if (el.readOnly === true && role !== "combobox") return { problem: "disabled" };
            if (isField(el) && page.secret(el, page.nameOf(el, role))) return { problem: "secret" };
            const form = formOf(path);
            const said = !!el.closest(VIEW);
            // in a form nothing is sent before its submit; a field in none may save as it changes. A box to choose rows with is of a list
            if (!form && !said && !(choice && (comp(path, "mCheckboxSet") || comp(path, "mFormList")))) return UNKNOWN("a field in no form may save by itself");
            const drop = dropSubmits(path);
            if (drop && drop.problem) return drop;
            const why = judge(el, path, "put", !form);
            return why || { how: drop ? "go" : "put", path, form };
        }
        if (kind !== "click") return { problem: "kind", detail: role || "element" };
        if (isField(el) && ["button", "checkbox", "radio", "switch", "combobox"].indexOf(role) < 0) return { problem: "kind", detail: role || "element" };
        if (choice) return page.tell(el, "check");
        if (page.controls.indexOf(role) < 0) return { problem: "kind", detail: role || "element" };
        const tabs = comp(path, "mSubscreensTabs"), tab = comp(path, "QTab");
        if (tabs && tab) {
            const to = (tabs.proxy.subscreens || []).find((one) => one.name === tab.props.name);
            return to ? { problem: "link", path: shellPath(to.pathWithParams) } : UNKNOWN("a tab to another screen");
        }
        let how = "press";
        const link = el.closest("a[href]");
        if (link) {
            const told = linkOf(link, path);
            if (told.problem) return told;
            how = told.how;
        }
        const button = el.closest("button, input");
        if (button && /^(submit|image)$/.test(button.type) && (button.form || button.getAttribute("form"))) {
            const by = button.getAttribute("form");
            const told = submits(by && !formOf(path) ? (drawnBy(root.document.getElementById(by)) || []).map((vnode) => vnode.component).filter((one) => one && FORMS.indexOf(one.type.name) >= 0 && trusted(one)).pop() : formOf(path));
            if (told.problem) return told;
            how = told.how;
        }
        if (button && button.type === "reset") return UNKNOWN("it puts a form back");
        const drop = dropSubmits(path);
        if (drop) { if (drop.problem) return drop; how = "go"; }
        const last = path.slice().reverse().find((vnode) => vnode.component && vnode.el === el) || path[path.length - 1];
        const why = judge(el, path, "press", role === "option" && !formOf(path)) || opens(last, path);
        if (why) return why;
        if (comp(path, "mFormPaginate") && !comp(path, "mFormList") && !comp(path, "mStaticFormList")) how = "go";
        return { how, path, closes: path.some((vnode) => (vnode.dirs || []).some((one) => root.Quasar && one.dir === root.Quasar.ClosePopup)) };
    };

    /* ========== doing it ========== */

    // the value of a field as the user's typing sets it: the element's own setter, which Vue's does not see, then its events
    const put = (el, value) => {
        const proto = el.tagName === "TEXTAREA" ? root.HTMLTextAreaElement : el.tagName === "SELECT" ? root.HTMLSelectElement : root.HTMLInputElement;
        Object.getOwnPropertyDescriptor(proto.prototype, "value").set.call(el, value);
        el.dispatchEvent(new root.Event("input", { bubbles: true }));
        el.dispatchEvent(new root.Event("change", { bubbles: true }));
    };
    const same = (one, other) => oneLine(one).toLowerCase() === oneLine(other).toLowerCase();
    const CHOICES = 20;
    const noChoice = (labels) => ({ problem: "choice", detail: labels.slice(0, CHOICES).map((label) => oneLine(label).slice(0, 60)).filter((label) => label).join("; ") + (labels.length > CHOICES ? "; and " + (labels.length - CHOICES) + " more" : "") });
    // choose an option of a field by its text or its value; a select of Quasar's may ask for its options as it opens
    const choose = (el, path, value) => {
        if (el.tagName === "SELECT") {
            const options = Array.from(el.options);
            const found = options.find((one) => same(one.textContent, value)) || options.find((one) => one.value === value);
            return found ? Promise.resolve(net.begin(() => put(el, found.value))) : Promise.resolve(noChoice(options.map((one) => one.textContent)));
        }
        const select = comp(path, "QSelect").proxy;
        const label = (one) => String(select.getOptionLabel(one));
        const find = () => { const options = Array.from(select.options || []); return options.find((one) => same(label(one), value)) || options.find((one) => String(select.getOptionValue(one)) === value); };
        const act = net.begin(() => select.showPopup());
        return net.settled(act, 2500).then(() => {
            const found = find();
            if (found === undefined) {
                const labels = Array.from(select.options || []).map(label);
                select.hidePopup();
                return noChoice(labels);
            }
            const chosen = net.begin(() => { if (!select.isOptionSelected(found)) select.toggleOption(found, true); select.hidePopup(); });
            chosen.refused = chosen.refused || act.refused;
            chosen.held = act.held.concat(chosen.held);
            return chosen;
        });
    };
    const scrollerOf = (el) => {
        for (let at = el; at && at !== root.document.body; at = at.parentElement) {
            if (at.scrollHeight > at.clientHeight + 4 && /(auto|scroll)/.test(root.getComputedStyle(at).overflowY)) return at;
        }
        return root.document.scrollingElement;
    };
    const roll = (el, value) => {
        const box = scrollerOf(el);
        const by = box.clientHeight * 0.8;
        const top = value === "top" ? 0 : value === "bottom" ? box.scrollHeight : value === "up" ? box.scrollTop - by : box.scrollTop + by;
        box.scrollTo({ top, behavior: "instant" });
    };
    const checkedNow = (el) => (el.tagName === "INPUT" ? el.checked : el.getAttribute("aria-checked") === "true");
    const DONE = { click: "clicked", type: "typed in", select: "chose in", check: "set", scroll: "scrolled" };
    const SAYS = { click: "Click", type: "Type here", select: "Choose here", check: "Check", scroll: "Scroll" };

    // An act the server asked for ({kind, ref, value, label, maxChars}): {ok: true, text, elements, screens} or {ok: false, problem}.
    // It is shown first, as point does; the user's own click, key or scroll before it is done stops it.
    page.perform = (p) => {
        const began = Date.now();
        const no = (told) => Object.assign({ ok: false }, { problem: told.problem, detail: told.detail, path: told.path });
        const el = page.elementOf(p.ref);
        // whether it may be done, looked at before it is shown and again as it is done
        const look = () => {
            if (!el || !el.isConnected) return { problem: "gone" };
            if (page.reader().why(el)) return { problem: "closed" };
            if (!page.shown(el) || assist.canvasShown()) return { problem: "hidden" };
            const told = page.tell(el, p.kind);
            if (told.problem) return told;
            if (told.how === "go") {
                const forms = page.unsaved();
                if (forms.length) return { problem: "unsaved", forms };
            }
            // closing a dialog loses what was typed in it
            const dialog = told.closes && p.kind === "click" ? el.closest(".q-dialog") : null;
            if (dialog && page.unsaved(dialog).length) return { problem: "unsaved", forms: page.unsaved(dialog) };
            // the user's own text in a field stays
            const name = told.form && told.form.type.name === "mForm" && fieldName(el, told);
            if (name && page.typed(told.form.proxy, name)) return { problem: "unsaved", forms: [page.nameOf(el, page.roleOf(el)) || name] };
            return told;
        };
        const refuse = (told) => Object.assign(no(told), told.forms ? { forms: told.forms } : null);
        const first = look();
        if (first.problem) {
            // the press is the user's: the button is shown to them
            if (first.problem !== "write" || p.kind !== "click") return Promise.resolve(refuse(first));
            return page.point(p.ref, T("This one is for you to press")).then((shown) => Object.assign(refuse(first), { pointed: !!shown.ok }));
        }
        if (began - page.workedAt() < 1500) return Promise.resolve({ ok: false, problem: "busy" });
        return Promise.all([net.prove(), page.allowed(p, el), stillFor(2500)]).then(([proved, allowed, still]) => {
            if (!still) return { ok: false, problem: "busy" };
            if (!proved) return { ok: false, problem: "net" };
            if (!allowed) return { ok: false, problem: "withheld" };
            return page.point(p.ref, p.label || T(SAYS[p.kind])).then((shown) => {
                if (!shown.ok) return shown;
                return new Promise((resolve) => net.later(resolve, page.reduced() ? Math.min(100, net.shown) : net.shown)).then(() => {
                    if (page.workedAt() > began) return { ok: false, problem: "busy" };
                    const told = look();
                    if (told.problem) return refuse(told);
                    return done(p, el, told, shown);
                });
            });
        });
    };
    // Whether the user lets agents work the screens el is in: the server tells, when they turned anything off.
    page.allowed = (p, el) => {
        if (!p.guarded) return Promise.resolve(true);
        const area = page.areas().filter((one) => one.el.contains(el)).sort((one, other) => (one.el.contains(other.el) ? 1 : -1))[0];
        const params = Object.assign({}, p.asked, { may: [page.pathOf(page.pagePath())].concat(area ? area.screens : [""]) });
        return assist.call("page", params, "POST").then((json) => json.may === true, () => false);
    };
    // An act may take the focus (a dialog, a menu), so it waits for the end of what the user types, in Assist too: true once
    // they have stopped for a moment, false when they go on for ms.
    const stillFor = (ms) => new Promise((resolve) => {
        const began = Date.now();
        const look = () => { if (Date.now() - (assist.lastInputAt || 0) > 1000) resolve(true); else if (Date.now() - began > ms) resolve(false); else net.later(look, 100); };
        look();
    });
    // the focus back where the user had it in Assist, unless a menu is open, which would close
    const refocus = (was) => {
        const doc = root.document;
        if (!was || !was.isConnected || doc.activeElement === was || !was.closest("[data-assist-self]") || Array.from(doc.querySelectorAll(".q-menu")).some((one) => one.offsetHeight > 0)) return;
        was.focus({ preventScroll: true });
    };
    const done = (p, el, told, shown) => {
        const was = root.document.activeElement;
        // a navigation the page makes because of this is not the user's (assist.onUrl)
        assist.agentNavAt = Date.now();
        const value = p.value === undefined || p.value === null ? "" : String(p.value);
        let acted;
        if (p.kind === "type") acted = Promise.resolve(net.begin(() => put(el, value)));
        else if (p.kind === "select") acted = choose(el, told.path, value);
        else if (p.kind === "check" && checkedNow(el) === (value !== "false")) return Promise.resolve({ ok: true, text: "it is " + (value === "false" ? "not checked" : "checked") + " already", elements: 1 });
        else if (p.kind === "scroll") acted = Promise.resolve(net.begin(() => roll(el, value)));
        else acted = Promise.resolve(net.begin(() => el.click()));
        return acted.then((act) => {
            if (act.problem) return { ok: false, problem: act.problem, detail: act.detail };
            return net.settled(act).then(() => {
                const name = told.form && fieldName(el, told);
                if (name) {
                    page.filled(told.form.proxy, name);
                    assist.markField(told.form.subTree.el, name, "ui.fill");
                }
                return told.how === "go" ? page.ready(WAIT) : "still";
            }).then((at) => {
                if (!at) return { ok: false, problem: "loading" };
                const found = page.outline({ maxChars: p.maxChars });
                if (!found.ok) return found;
                // nothing was saved, whatever the page tried
                const stopped = act.refused ? "the page tried to write because of this, and the server refused it: nothing was saved\n" : act.held.length ? "held back, not sent: " + Array.from(new Set(act.held)).join(", ") + "\n" : "";
                refocus(was);
                // what was done is seen in the page now, and the words would cover what stands above
                page.unmark(el);
                const line = p.kind !== "click" && page.shown(el) ? page.lineFor(el) : shown.text.replace(/^shown to the user: /, "");
                return Object.assign(found, { text: DONE[p.kind] + " " + line + "\n" + stopped + found.text });
            });
        });
    };
})(typeof window !== "undefined" ? window : globalThis);
