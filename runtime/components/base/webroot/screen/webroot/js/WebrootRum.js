/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Real-user monitoring of a signed-in qvt page (plans/archive/Monitoring.md, Later: Browser RUM; <telemetry><browser> in the conf):
 *   - a documentLoad span from Navigation Timing, with its web vitals (FCP, LCP, CLS, INP, TTFB) and a child span for
 *     each slow resource,
 *   - a navigation span for each in-app page change ($root.setUrl), whose requests are its children,
 *   - a CLIENT span for each moqui.request to this site, which sends a W3C traceparent, so the server's request span
 *     joins the trace as the browser span's child (X-Moqui-Page-Trace still names the page's own request),
 *   - the page's JavaScript errors (window error, unhandledrejection, Vue's errorHandler) as OTLP logs,
 * batched as OTLP/JSON and posted to /rum/traces and /rum/logs every 10 seconds and when the page is hidden, with the
 * session's CSRF token. The server replaces the page's identity with the session's (moqui.monitor receive#BrowserTelemetry).
 * With replay on and this tab session sampled, rrweb (libs/rrweb) records a replay with every input and all text masked,
 * posted in chunks to /rum/replay until its time or size limit. qapps.xml loads this only when RUM is on for a signed-in
 * user, right after MoquiLib.js. Nothing here may break the page: every hook catches its own errors, and a failed post
 * is dropped. The pure builders are moqui.rum.otlp, for the specs (test/client/WebrootRum.spec.js).
 *
 * Client events (docs/tools/Monitoring.md, Client events) follow the session's client telemetry level, which the page
 * config gives as clientTelemetry.level (get#BrowserSettings): with it below error and RUM off this script is not
 * loaded, and it creates nothing. At error the page's errors and failed attempts are sent; at interaction also each
 * attempt (a moqui.attempt span from the first input in a form, or a click on a link or button, to the settled
 * answer), clicks (browser.user_action.click), frustration (moqui.user_action.frustration: rage, dead, error) and
 * abandoned forms (moqui.form.abandon). What is read of an input is its type, the names of its form and field, and a
 * pointer's position: never a value, a key or a text.
 *
 * On a private page (docs/tools/Monitoring.md, Private paths; the conf's telemetry/private-path, clientTelemetry.privatePaths in
 * the page config) nothing at all is recorded, and nothing elsewhere that names one: see onPrivate. The server drops what
 * would come of one too (telemetry/private_path.rs, which has the same rule as privatePages here).
 *
 * The level only falls while a page is open: by the answer to each post, by the user's own choice when a request of the page made
 * it (moqui.preferenceAppliers), or by another tab of this browser. At off everything stops, tracing and replay included, and
 * what was not sent is dropped; when the user chose it, the records of this browser's deletion token are asked to be deleted. The token is
 * random, kept in localStorage for the user who is signed in, and sent with each batch (moqui.deletion.id); the next one that is
 * collected with is a new one.
 */
(function (root) {
    "use strict";
    // Standalone pages opt into task spans only. Do not install generic DOM, network or error listeners.
    const taskLevel = root.document?.currentScript?.getAttribute("data-attempts");
    const moqui = root.moqui || (taskLevel ? (root.moqui = {}) : null);
    if (!moqui) return;

    const hex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    const randomHex = (length) => {
        const bytes = new Uint8Array(length / 2);
        if (root.crypto && root.crypto.getRandomValues) root.crypto.getRandomValues(bytes);
        else for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
        return /^0+$/.test(hex(bytes)) ? randomHex(length) : hex(bytes);
    };
    // Epoch milliseconds (fractional) as the decimal nanoseconds OTLP/JSON takes; past 2^53, so through BigInt.
    const nanos = (ms) => (BigInt(Math.floor(ms)) * 1000000n + BigInt(Math.round((ms - Math.floor(ms)) * 1e6))).toString();
    const attribute = (key, value) => {
        if (typeof value === "boolean") return { key, value: { boolValue: value } };
        if (typeof value === "number") return Number.isInteger(value) ? { key, value: { intValue: String(value) } } : { key, value: { doubleValue: value } };
        return { key, value: { stringValue: String(value) } };
    };
    const attributes = (values) => Object.keys(values || {}).filter((key) => values[key] !== undefined && values[key] !== null && values[key] !== "")
        .map((key) => attribute(key, values[key]));
    // The path only: a query or fragment can carry what the page was given.
    const pathOf = (url) => {
        try { const parsed = new URL(url, root.location.href); return parsed.origin === root.location.origin ? parsed.pathname : parsed.origin + parsed.pathname; } catch (_) { return ""; }
    };
    // The private paths, as PrivatePaths of telemetry/private_path.rs: whether an address is one or below one, by whole segments,
    // under any render mount and with a render extension or without, or as the page whose menu is asked for; and whether a
    // text (an error's message or stack) names one.
    const privatePages = (list) => {
        const segmentsOf = (path) => path.split("/").filter((segment) => segment && segment !== ".");
        const isMount = (segment) => /^[a-z]?apps$/.test(segment);
        const paths = Array.from(list || [], (path) => segmentsOf(String(path).trim())).filter((segments) => segments.length);
        for (const segments of paths) if (isMount(segments[0])) segments[0] = "apps";
        const inText = paths.map((segments) => new RegExp("/" + (segments[0] === "apps" ? "[a-z]?" : "") +
            segments.join("/").replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "(?![A-Za-z0-9_~%-])"));
        return {
            any: paths.length > 0,
            has(url) {
                if (!paths.length) return false;
                let path;
                try { path = new URL(url, root.location.href).pathname; } catch (_) { return false; }
                try { path = decodeURIComponent(path); } catch (_) { /* as it is written */ }
                const at = segmentsOf(path);
                if (at[0] === "menuData") at.shift();
                return paths.some((segments) => at.length >= segments.length && segments.every((name, index) => at[index] === name ||
                    (index === 0 && name === "apps" && isMount(at[0])) ||
                    (index === segments.length - 1 && at[index].startsWith(name) && /^[.;]/.test(at[index].slice(name.length)))));
            },
            named(text) { return !!text && inText.some((pattern) => pattern.test(String(text))); }
        };
    };
    // A share of sessions, decided from an id so one tab session is in or out for all its signals.
    const sampled = (id, ratio) => ratio >= 1 || (ratio > 0 && parseInt(String(id).slice(0, 8), 16) / 0xffffffff < ratio);

    const utf8Length = (text) => new root.TextEncoder().encode(text).byteLength;
    // One in-flight request and one bounded pending chunk. Serialized events are immutable snapshots; never split one.
    const replayQueue = (options) => {
        const cap = (value, fallback) => {
            if (value == null) return fallback;
            const number = Number(value);
            return Number.isFinite(number) ? Math.max(0, Math.floor(number)) : 0;
        };
        const bodyLimit = cap(options.bodyLimit, 1048576), maxBytes = cap(options.maxBytes, 5242880);
        const clock = options.now || Date.now, started = clock(), maxMs = cap(options.maxMinutes, 30) * 60000;
        let parts = [], partBytes = 0, reservedBytes = 0, inFlight = false, inFlightBytes = 0, seq = 0;
        let accepting = true, failed = false, reason = '', chunkStart = started, chunkUrl = '', traces = new Set();
        const arrayBytes = (count = parts.length, bytes = partBytes) => 2 + bytes + Math.max(0, count - 1);
        const header = (reserve, url = chunkUrl, ids = Array.from(traces)) => JSON.stringify({ replayId: options.replayId,
            seq: reserve ? 999999 : seq, start: reserve ? Number.MAX_SAFE_INTEGER : chunkStart,
            end: reserve ? Number.MAX_SAFE_INTEGER : clock(), url, traceIds: ids, events: [] });
        const requestBytes = (count, bytes) => utf8Length(header(true)) + bytes + Math.max(0, count - 1);
        const clear = () => { parts = []; partBytes = 0; traces.clear(); };
        const stop = (why, discard = true) => {
            const firstFailure = discard && !failed;
            if (discard) { failed = true; clear(); }
            if (accepting || firstFailure) { accepting = false; reason = why; options.onStop && options.onStop(why); }
            if (!discard) flush();
        };
        const flush = () => {
            if (failed || inFlight) return false;
            if (accepting && clock() - started >= maxMs) { stop('time limit reached', false); return false; }
            if (!parts.length || (options.ready && !options.ready())) return false;
            if (seq >= 1000000) { stop('chunk limit reached'); return false; }
            const eventsBytes = arrayBytes(), body = header(false).slice(0, -3) + '[' + parts.join(',') + ']}';
            const bytes = utf8Length(body);
            if (bytes > bodyLimit) { stop('request size limit reached'); return false; }
            if (reservedBytes + eventsBytes > maxBytes) { stop('event size limit reached'); return false; }
            // Reserve before fetch: a slow response must not permit more than the cumulative budget.
            reservedBytes += eventsBytes; inFlight = true; inFlightBytes = bytes; seq++; clear();
            let sent;
            try { sent = options.send(body); } catch (_) { sent = Promise.reject(); }
            Promise.resolve(sent).then((result) => {
                inFlight = false; inFlightBytes = 0;
                if (!result || !result.ok) {
                    const status = Number(result && result.status) || 0;
                    stop(status ? 'request rejected (HTTP ' + status + ')' : 'request failed');
                } else flush();
            }, () => { inFlight = false; inFlightBytes = 0; stop('request failed'); });
            return true;
        };
        return {
            get accepting() { return accepting; },
            get status() { return { accepting, reason, queuedBytes: parts.length ? arrayBytes() : 0, reservedBytes, inFlightBytes }; },
            add(event) {
                if (!accepting) return false;
                if (clock() - started >= maxMs) { stop('time limit reached', false); return false; }
                let encoded;
                try { encoded = JSON.stringify(event); } catch (_) { stop('event could not be encoded'); return false; }
                if (typeof encoded !== 'string') { stop('event could not be encoded'); return false; }
                const bytes = utf8Length(encoded);
                const nextUrl = String(options.url()).slice(0, 2048);
                if (!parts.length) { chunkStart = clock(); chunkUrl = nextUrl; }
                if (requestBytes(parts.length + 1, partBytes + bytes) > bodyLimit) {
                    // An event may fit a fresh envelope even when the preceding chunk has many optional traces.
                    if (utf8Length(header(true, nextUrl, [])) + bytes > bodyLimit) {
                        stop('one event exceeds the request size limit'); return false;
                    }
                    if (parts.length && !flush()) { stop('pending replay buffer is full', false); return false; }
                    chunkStart = clock(); chunkUrl = nextUrl; traces.clear();
                }
                if (reservedBytes + arrayBytes(parts.length + 1, partBytes + bytes) > maxBytes) {
                    stop('event size limit reached', false); return false;
                }
                parts.push(encoded); partBytes += bytes;
                if (parts.length >= 300) flush();
                return true;
            },
            trace(id) {
                if (!accepting || !/^[0-9a-f]{32}$/i.test(String(id)) || traces.size >= 200 || traces.has(id)) return;
                traces.add(id);
                // Trace context is optional; do not make an already queued event exceed the request cap.
                if (requestBytes(parts.length, partBytes) > bodyLimit) traces.delete(id);
            },
            flush,
            stop
        };
    };

    // ---- client events (telemetry/client) ----
    const LEVELS = { off: 0, crash: 1, error: 2, interaction: 3 };
    const levelOf = (text) => LEVELS[String(text || "off")] || 0;
    // A control's id: its form's name and its field's name, else the last path step of a link to a screen of the apps when
    // it is shaped as a screen's name (any other link's path may be all it takes to open what it names, and another step an id
    // or a page's title); never a label or a text.
    const clip = (text) => String(text || "").slice(0, 64);
    const nameOf = (element) => (element && element.getAttribute ? element.getAttribute("name") || element.getAttribute("id") || "" : "");
    const controlOf = (element) => {
        try {
            if (!element || !element.closest) return "";
            const form = element.closest("form");
            const formName = nameOf(form);
            const field = element.closest("[name]");
            const fieldName = field && field !== form ? field.getAttribute("name") || "" : "";
            if (formName) return clip(fieldName ? formName + "." + fieldName : formName);
            const link = element.closest("a[href]");
            if (link) {
                const step = (/^\/[a-z]?apps\/(?:.*\/)?([A-Za-z][A-Za-z_]*\d{0,2})\/?$/.exec(pathOf(link.getAttribute("href"))) || [])[1];
                return clip(step);
            }
            return clip(fieldName);
        } catch (_) { return ""; }
    };
    const ACTIONABLE = "a[href],button,summary,select,label,[role=button],[role=link],[role=menuitem],[role=tab],[role=checkbox]," +
        "[role=switch],input[type=submit],input[type=button],input[type=checkbox],input[type=radio]";
    // Text fields, sliders and lists are no taps to count as rage or dead (PostHog's exclusions).
    const EXCLUDED = "input:not([type=submit]):not([type=button]):not([type=checkbox]):not([type=radio]),textarea," +
        "[contenteditable=true],[role=slider],[role=listbox],[role=textbox],[data-no-analytics]";
    // A secret's field: how much was typed there is not counted, also while the page shows what it holds (type text then).
    const SECRET = "input[type=password],[autocomplete=current-password],[autocomplete=new-password],[autocomplete=one-time-code]";
    const within = (element, selector) => { try { return !!(element && element.closest && element.closest(selector)); } catch (_) { return false; } };
    // The attempts, inputs, wait and frustration of a page (C3.3), apart from the page so the specs drive it: now(),
    // later(fn, ms) and cancel(id) are its clock, emit(name, attributes) writes an event, finish(span) ends an attempt,
    // path() is the screen's path, timeoutMs ends an attempt left open, paused() says that nothing is measured now and
    // aside(href) that a link leads where nothing is.
    const measure = (options) => {
        const now = options.now, later = options.later, cancel = options.cancel;
        const timeoutMs = options.timeoutMs || 600000;
        let attempt = null, open = 0, settle = null, lastClick = null, clickWait = null, taps = [], round = 0;
        const dirty = new Map();
        const listening = [];
        const screen = () => { try { return options.path() || undefined; } catch (_) { return undefined; } };
        const aside = (target) => {
            try {
                const link = options.aside && target.closest("a[href]");
                return !!link && options.aside(link.getAttribute("href"));
            } catch (_) { return false; }
        };
        const frustration = (type, control) => options.emit("moqui.user_action.frustration",
            { "moqui.frustration.type": type, "moqui.ui.control": control || undefined, "moqui.screen.path": screen() });
        // an attempt with nothing but its click so far
        const idle = () => attempt && !attempt.count && !attempt.keys && !attempt.steps;
        const unsettle = () => { if (settle !== null) { cancel(settle); settle = null; } };
        const drop = () => { if (attempt) cancel(attempt.timer); attempt = null; unsettle(); };
        // a click whose answer may be a change of the page alone: one that made no request, and in a form no input either
        const shown = () => attempt && attempt.clicked && open === 0 && !attempt.steps && (!attempt.form || idle());
        const start = (task, form, clicked) => {
            attempt = { path: screen(), clicked: !!clicked, traceId: randomHex(32), spanId: randomHex(16), task: clip(task) || "unknown", form: form || "", start: now(),
                count: 0, keys: 0, pointer: 0, steps: 0, backtracks: 0, wait: 0, waitFrom: 0, open: 0, failed: "" };
            attempt.timer = later(() => end("timeout"), timeoutMs);
        };
        const end = (outcome) => {
            const done = attempt;
            if (!done) return;
            attempt = null;
            cancel(done.timer);
            if (settle !== null) { cancel(settle); settle = null; }
            const at = now();
            if (done.open > 0) done.wait += at - done.waitFrom;
            const elapsed = Math.max(0, at - done.start);
            options.finish({ traceId: done.traceId, spanId: done.spanId, name: "moqui.attempt", start: done.start, end: at,
                attributes: { "moqui.attempt.task": done.task, "moqui.screen.path": done.path, "moqui.attempt.outcome": outcome, "moqui.attempt.reason": done.failed || undefined,
                    "moqui.attempt.steps": done.steps, "moqui.attempt.backtracks": done.backtracks, "moqui.input.count": done.count,
                    "moqui.input.keys": done.keys, "moqui.input.pointer": done.pointer, "moqui.wait.ms": Math.round(done.wait),
                    "moqui.active.ms": Math.round(Math.max(0, elapsed - done.wait)) } });
        };
        // the answer has settled: no request open and no change to the page for 300 ms
        const settled = () => {
            if (settle !== null) cancel(settle);
            settle = later(() => {
                settle = null;
                if (!attempt || open > 0) return;
                // a click in a form that only changed the page is no attempt at the form: its first input begins one
                if (idle() && attempt.form) drop();
                else end(attempt.failed ? "failed" : "ok");
            }, 300);
        };
        const changed = () => { if (clickWait) clickWait.changed = true; };
        const abandon = () => {
            for (const [form, item] of dirty) options.emit("moqui.form.abandon", { "moqui.form.name": form, "moqui.screen.path": item.path, "moqui.input.count": item.count,
                "moqui.attempt.elapsed_ms": Math.round(Math.max(0, now() - item.start)) });
            dirty.clear();
        };
        const api = {
            current: () => attempt,
            // input, change and keydown are counted: the event's type and its target's form are all that is read
            input(type, target) {
                if (within(target, SECRET)) return;
                const formName = clip(nameOf(target && target.closest ? target.closest("form") : null));
                // input in a form is an attempt at that form, not at what was clicked to come to it
                if (formName && idle()) { if (attempt.form === formName) unsettle(); else drop(); }
                if (!attempt && formName) start(formName, formName);
                if (attempt) { if (type === "keydown") attempt.keys++; else attempt.count++; }
                if (formName && type !== "keydown") {
                    // its page is the one it was filled in on: with Back the address is another one before it is told
                    const item = dirty.get(formName) || { path: screen(), count: 0, start: now() };
                    item.count++;
                    dirty.set(formName, item);
                }
            },
            // rage: 4 presses on one element within 1 s and 24 px
            pointer(target, x, y) {
                if (aside(target)) return;
                if (attempt) attempt.pointer++;
                if (within(target, EXCLUDED)) { taps = []; return; }
                const at = now();
                taps = taps.filter((tap) => tap.target === target && at - tap.at <= 1000 && Math.hypot(tap.x - x, tap.y - y) <= 24);
                taps.push({ target, at, x, y });
                if (taps.length >= 4) { taps = []; frustration("rage", controlOf(target)); }
            },
            // dead: a click on a control that changes nothing, starts no request and goes nowhere within 1 s
            click(target) {
                if (!within(target, ACTIONABLE) || within(target, EXCLUDED) || aside(target)) return;
                const control = controlOf(target);
                lastClick = { at: now(), control };
                if (control) options.emit("browser.user_action.click", { "moqui.ui.control": control, "moqui.screen.path": screen() });
                if (!attempt) {
                    const formName = clip(nameOf(target.closest("form")));
                    start(formName || control, formName, true);
                }
                const waiting = clickWait = { changed: false }, clickedIn = round;
                later(() => {
                    if (clickWait === waiting) clickWait = null;
                    if (waiting.changed || clickedIn !== round) return;
                    frustration("dead", control);
                    if (idle() && open === 0) drop();
                }, 1000);
            },
            submit(target) {
                const formName = clip(nameOf(target));
                if (formName) dirty.delete(formName);
            },
            requestStart(method) {
                changed();
                if (settle !== null) { cancel(settle); settle = null; }
                open++;
                if (!attempt) return;
                attempt.steps++;
                if (method && method !== "GET" && attempt.form) dirty.delete(attempt.form);
                if (attempt.open++ === 0) attempt.waitFrom = now();
            },
            requestEnd(status, failed) {
                open = Math.max(0, open - 1);
                if (!attempt) return;
                if (attempt.open > 0 && --attempt.open === 0) attempt.wait += now() - attempt.waitFrom;
                if (failed) attempt.failed = Number(status) > 0 ? "http." + status : "network";
                if (open === 0) settled();
            },
            mutation() {
                changed();
                // the answer still draws, or the answer of a click is a change of the page with no request
                if (settle !== null || shown()) settled();
            },
            // error: an uncaught error within 1 s of a click
            error() {
                if (lastClick && now() - lastClick.at <= 1000) { frustration("error", lastClick.control); lastClick = null; }
            },
            // the page answers in a way that is not counted
            changed,
            // everything held open is forgotten and told to nobody. The requests that still run stay counted, as they end later
            discard() {
                drop();
                dirty.clear();
                taps = [];
                lastClick = clickWait = null;
                round++;
            },
            // a route change in the app: a form left with input and no submit is abandoned
            navigated() { changed(); abandon(); },
            // the page hidden or left, or Back
            leave(why) {
                changed();
                if (attempt && why === "back") attempt.backtracks++;
                if (attempt) end(open > 0 ? "cancelled" : attempt.steps ? (attempt.failed ? "failed" : "ok") : "abandoned");
                abandon();
            },
            // nothing more is measured: the open attempt is dropped and the listeners are taken off
            stop() {
                drop();
                dirty.clear();
                for (const off of listening.splice(0)) off();
            },
            listen(target) {
                const on = (type, handle) => {
                    const listener = (event) => {
                        try { if (!options.paused || !options.paused()) handle(event); } catch (_) { /* never in the page's way */ }
                    };
                    target.addEventListener(type, listener, true);
                    listening.push(() => target.removeEventListener(type, listener, true));
                };
                on("input", (event) => api.input("input", event.target));
                on("change", (event) => api.input("change", event.target));
                on("keydown", (event) => api.input("keydown", event.target));
                on("pointerdown", (event) => api.pointer(event.target, event.clientX || 0, event.clientY || 0));
                on("click", (event) => api.click(event.target));
                on("submit", (event) => api.submit(event.target));
            }
        };
        return api;
    };

    const otlp = {
        nanos, pathOf, privatePages, sampled, randomHex, replayQueue, levelOf, controlOf, measure,
        // a client event: a log record with its event name, also as otel.event.name, and no body
        event(item) {
            const record = { timeUnixNano: nanos(item.time), eventName: item.name, severityNumber: 9, severityText: "INFO",
                attributes: attributes(Object.assign({}, item.attributes, { "otel.event.name": item.name })) };
            if (item.traceId) record.traceId = item.traceId;
            if (item.spanId) record.spanId = item.spanId;
            return record;
        },
        span(item) {
            const span = { traceId: item.traceId, spanId: item.spanId, name: item.name, kind: item.kind === "client" ? 3 : 1,
                startTimeUnixNano: nanos(item.start), endTimeUnixNano: nanos(Math.max(item.end, item.start)), attributes: attributes(item.attributes) };
            if (item.parentSpanId) span.parentSpanId = item.parentSpanId;
            if (item.error) span.status = { code: 2, message: String(item.error).slice(0, 500) };
            return span;
        },
        log(item) {
            const record = { timeUnixNano: nanos(item.time), severityNumber: 17, severityText: "ERROR", body: { stringValue: String(item.message).slice(0, 2000) },
                attributes: attributes(item.attributes) };
            if (item.traceId) record.traceId = item.traceId;
            if (item.spanId) record.spanId = item.spanId;
            return record;
        },
        traces(spans, resource) {
            return { resourceSpans: [{ resource: { attributes: attributes(resource) }, scopeSpans: [{ scope: { name: "moqui-rum" }, spans }] }] };
        },
        logs(records, resource) {
            return { resourceLogs: [{ resource: { attributes: attributes(resource) }, scopeLogs: [{ scope: { name: "moqui-rum" }, logRecords: records }] }] };
        },
        // rrweb's masking: all text masked unless an element matches unmask; inputs always.
        replayOptions(settings, emit) {
            const unmask = settings.replayUnmaskSelector || "";
            const block = ["[data-moqui-block]", "canvas", "video", "iframe"].concat(settings.replayBlockSelector ? [settings.replayBlockSelector] : []).join(", ");
            return { emit, maskAllInputs: true, maskTextSelector: "*", blockSelector: block, recordCanvas: false, collectFonts: false,
                inlineImages: false, inlineStylesheet: true, recordCrossOriginIframes: false, checkoutEveryNms: 5 * 60 * 1000,
                maskTextFn: (text, element) => {
                    try { if (unmask && element && element.closest && element.closest(unmask)) return text; } catch (_) { /* a bad selector masks */ }
                    return String(text).replace(/\S/g, "*");
                } };
        }
    };
    // endReplay() ends the session's replay for the rest of this page load; what was recorded until then is sent
    const rum = moqui.rum = { otlp, endReplay() { /* set below where one is recorded */ } };

    let settings = null, client = null, userId = "";
    try {
        const block = root.document && root.document.getElementById("moqui-config");
        const config = block ? JSON.parse(block.textContent || "{}") : {};
        settings = config.rum || null;
        client = config.clientTelemetry || null;
        userId = String(config.userId || "");
    } catch (_) { settings = null; client = null; }
    if (taskLevel) {
        client = {level: taskLevel, privatePaths: client?.privatePaths};
        settings = null;
        moqui.sessionToken = root.document.querySelector('meta[name="moquiSessionToken"]')?.content;
    }
    // the session's client level; the page has no crash events of its own, so its events start at error
    let level = levelOf(client && client.level);
    const nameLevel = () => { rum.level = Object.keys(LEVELS).find((name) => LEVELS[name] === level); };
    nameLevel();
    if ((!settings && level < LEVELS.error) || !root.fetch || !root.performance) return;
    let rumOn = !!settings;
    settings = settings || {};

    // the tab session's id, for RUM only: client events alone carry none
    let sessionId = "";
    if (rumOn) {
        try { sessionId = root.sessionStorage.getItem("moqui.rum.session") || ""; } catch (_) { /* storage blocked */ }
        if (!/^[0-9a-f]{32}$/.test(sessionId)) {
            sessionId = randomHex(32);
            try { root.sessionStorage.setItem("moqui.rum.session", sessionId); } catch (_) { /* storage blocked */ }
        }
    }
    let traced = rumOn && sampled(sessionId, Number(settings.sampleRatio));
    const errorsKept = () => rumOn ? sampled(sessionId.slice(8), Number(settings.errorSampleRatio)) : level >= LEVELS.error;
    const nav = taskLevel ? {} : root.navigator || {};
    const resource = { "session.id": sessionId || undefined, "user_agent.original": nav.userAgent, "browser.language": nav.language,
        "browser.platform": nav.userAgentData ? nav.userAgentData.platform : nav.platform, "telemetry.sdk.name": "moqui-rum" };
    const now = () => root.performance.timeOrigin + root.performance.now();
    // The token the records of this browser are deleted by, the user's own in a browser that several sign in with. A page that
    // does not know its user (data-attempts) sends none: the server deletes what a user sent by the user too.
    const DELETION_ID = "moqui.deletion.id";
    const tokenKey = userId ? DELETION_ID + "." + userId : "";
    const deletionToken = (create) => {
        if (!tokenKey) return undefined;
        try {
            let token = root.localStorage.getItem(tokenKey) || "";
            if (!/^[0-9a-f]{32}$/.test(token)) {
                if (!create) return undefined;
                token = randomHex(32);
                root.localStorage.setItem(tokenKey, token);
            }
            return token;
        } catch (_) { return undefined; }
    };
    // read for each batch: another tab may have had the token's records deleted
    const described = () => Object.assign({ [DELETION_ID]: deletionToken(true) }, resource);
    const spans = [];
    const logs = [];
    // the sampled tab session's replay recorder, set below, and the in-app navigation that is open
    let replay = null, current = null;
    const MAX_QUEUE = 500;
    // ---- private pages ----
    // Whether the page is a private one now: by its address, or as it is on its way to one, whose requests go before the
    // address changes. Each part below puts what forgets its open work in discards, which run as the page comes to one, so
    // nothing of it is told afterwards either. privateVisits counts how often it came to one: a request that was sent before
    // is of no use to a trace that was forgotten.
    const secluded = privatePages(client && client.privatePaths);
    const here = () => { try { return pathOf(root.location.href); } catch (_) { return ""; } };
    const discards = [];
    let heading = null, isInside = false, privateVisits = 0, address = null, isPrivateAddress = false;
    const onPrivate = () => {
        if (!secluded.any) return false;
        const at = root.location.href;
        if (at !== address) { address = at; isPrivateAddress = secluded.has(at); }
        if (heading !== null && heading !== root.location.pathname) heading = null;
        const isPrivate = isPrivateAddress || heading !== null;
        if (isPrivate && !isInside) {
            isInside = true;
            privateVisits++;
            for (const discard of discards) try { discard(); } catch (_) { /* the others still are */ }
        } else if (!isPrivate) isInside = false;
        return isPrivate;
    };
    const queue = (list, item) => { if (list.length < MAX_QUEUE && (rumOn || level >= LEVELS.error) && !onPrivate()) list.push(item); };
    rum.sessionId = sessionId;

    // ---- client events and attempts ----
    // each event's level, as the conf's registry declares it (MoquiDefaultConf.xml <telemetry><client>)
    const EVENT_LEVELS = { "browser.user_action.click": LEVELS.interaction, "moqui.user_action.frustration": LEVELS.interaction,
        "moqui.form.abandon": LEVELS.interaction };
    let eventCount = 0, measured = null, observer = null;
    rum.event = (name, attributesOf) => {
        try {
            if (level < (EVENT_LEVELS[name] || LEVELS.interaction) || eventCount >= 1000 || onPrivate()) return false;
            if (Object.values(attributesOf || {}).some((value) => typeof value === "string" && secluded.named(value))) return false;
            eventCount++;
            const attempt = measured && measured.current();
            queue(logs, otlp.event({ time: now(), name, attributes: attributesOf, traceId: attempt ? attempt.traceId : undefined,
                spanId: attempt ? attempt.spanId : undefined }));
            return true;
        } catch (_) { return false; }
    };
    // Callers pass literal registry IDs. Only the fields below enter the span.
    if (level >= LEVELS.error) {
        const running = new Set();
        discards.push(() => { for (const finish of running) finish(null); });
        rum.beginTask = (task, reasonCodes = []) => {
            if (typeof task !== "string" || task.length > 64 || !/^[a-z][a-z0-9-]*:[A-Za-z][A-Za-z0-9]*\/[a-z][a-z0-9]{2,12}$/.test(task)
                    || running.size >= 32 || spans.length >= MAX_QUEUE || !moqui.sessionToken || onPrivate()) return;
            // Ignore unregistered detail, even if it looks like a short code.
            const reasons = new Set(Array.isArray(reasonCodes) ? reasonCodes.slice(0, 64) : []);
            reasons.add("timeout");
            const start = now(), path = here();
            let waitFrom = start, wait = 0, steps = 1, pointers = 0, keys = 0, otherInputs = 0, backtracks = 0;
            const ready = () => {
                if (waitFrom !== null) wait += Math.max(0, now() - waitFrom);
                waitFrom = null;
            };
            const finish = (outcome, reason) => {
                if (!running.delete(finish)) return;
                root.clearTimeout(timer);
                if (!["ok", "failed", "cancelled", "abandoned", "timeout", "unknown"].includes(outcome)) return;
                if (level < LEVELS.error || (level < LEVELS.interaction && outcome !== "failed" && outcome !== "timeout")) return;
                ready();
                const end = now(), elapsed = Math.max(0, Math.round(end - start));
                const blocked = Math.min(elapsed, Math.round(wait));
                const attrs = {
                    "moqui.attempt.task": task, "moqui.screen.path": path, "moqui.attempt.outcome": outcome, "moqui.attempt.revision": "1",
                    "moqui.attempt.steps": steps, "moqui.attempt.backtracks": backtracks,
                    "moqui.input.count": pointers + keys + otherInputs, "moqui.input.pointer": pointers, "moqui.input.keys": keys,
                    "moqui.wait.ms": blocked, "moqui.active.ms": elapsed - blocked
                };
                if (reasons.has(reason) && typeof reason === "string" && /^[a-z][a-z_.0-9]{0,47}$/.test(reason)) attrs["moqui.attempt.reason"] = reason;
                queue(spans, otlp.span({ traceId: randomHex(32), spanId: randomHex(16), name: "moqui.attempt", start, end, attributes: attrs }));
            };
            const timer = root.setTimeout(() => finish("timeout", "timeout"), (Number(client.attemptTimeoutSeconds) || 600) * 1000);
            running.add(finish);
            return { finish, ready, discard() { finish(null); }, input() { otherInputs++; },
                wait() { if (waitFrom === null) waitFrom = now(); },
                step() { steps++; }, pointer() { pointers++; }, key() { keys++; }, back() { backtracks++; } };
        };
        root.addEventListener("pagehide", () => { for (const finish of running) finish("abandoned"); });
    }
    if (!taskLevel && level >= LEVELS.error) {
        measured = measure({ now, later: (fn, ms) => root.setTimeout(fn, ms), cancel: (id) => root.clearTimeout(id),
            timeoutMs: (Number(client.attemptTimeoutSeconds) || 600) * 1000, path: here,
            emit: rum.event, paused: onPrivate, aside: secluded.has,
            // a failed or timed-out attempt is an error; the others are interactions
            finish(item) {
                const outcome = item.attributes["moqui.attempt.outcome"];
                if (level >= LEVELS.interaction || outcome === "failed" || outcome === "timeout") queue(spans, otlp.span(item));
            } });
        rum.measure = measured;
        discards.push(measured.discard);
        measured.listen(root.document);
        try {
            observer = new root.MutationObserver(() => { if (measured && !onPrivate()) measured.mutation(); });
            observer.observe(root.document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true });
        } catch (_) { /* no observer: dead clicks are not told */ }
        root.addEventListener("pagehide", () => { if (measured && !onPrivate()) measured.leave("pagehide"); flush(); });
        root.addEventListener("popstate", () => { if (measured && !onPrivate()) measured.leave("back"); });
    }

    // ---- posting ----
    const post = (path, body, details = false) => {
        const token = moqui.sessionToken;
        if (!token) return Promise.resolve(details ? { ok: false, status: 0 } : false);
        return root.fetch(path, { method: "POST", keepalive: utf8Length(body) < 60000, credentials: "same-origin",
            headers: { "Content-Type": "application/json", "X-CSRF-Token": token }, body })
            .then((response) => {
                if (!details && response.ok) heard(response);
                return details ? { ok: response.ok, status: response.status } : response.ok;
            }, () => details ? { ok: false, status: 0 } : false);
    };
    // The answer to a batch says what holds for the user now: turned off by the user, in this browser (a form of a screen posts
    // past moqui.request, so its answer does not tell) or in another, or turned down by an administrator.
    const heard = (response) => {
        if (typeof response.json !== "function") return;
        response.json().then((answer) => {
            if (answer && answer.optedOut === true) rum.choose("off");
            else if (answer && typeof answer.level === "string") lower(answer.level, answer.tracing !== false);
        }).catch(() => { /* no answer to read */ });
    };
    // Collect at `name` from now on, when that is less than before; tracing false ends RUM and its replay. Never more: a
    // higher level holds from the next page on.
    const lower = (name, tracing) => {
        const wanted = LEVELS[name];
        if (wanted === undefined) return;
        if (!tracing && rumOn) {
            rumOn = traced = false;
            if (current) { root.clearTimeout(current.timer); current = null; }
            if (replay) { replay.stop("turned off"); replay = null; }
            spans.splice(0, spans.length, ...spans.filter((span) => span.name === "moqui.attempt"));
        }
        if (wanted < level) { level = wanted; nameLevel(); }
        if (level >= LEVELS.error) return;
        if (measured) { measured.stop(); measured = null; }
        if (observer) { observer.disconnect(); observer = null; }
        if (rumOn) return;
        // the page has nothing left to send
        spans.length = logs.length = 0;
        root.clearInterval(flushing);
    };
    // The user's own choice of a level. off has the records of the token deleted; its removal tells the other tabs.
    rum.choose = (name) => {
        const off = LEVELS[name] === LEVELS.off;
        const token = off ? deletionToken(false) : undefined;
        lower(name, !off);
        if (!token) return;
        try { root.localStorage.removeItem(tokenKey); } catch (_) { /* storage blocked */ }
        const request = otlp.event({ time: now(), name: "moqui.telemetry.deletion_request", attributes: { [DELETION_ID]: token } });
        post("/rum/logs", JSON.stringify(otlp.logs([request], { "telemetry.sdk.name": "moqui-rum" })));
    };
    root.addEventListener("storage", (event) => {
        if (event && tokenKey && event.key === tokenKey && event.newValue === null) lower("off", false);
    });
    // Batches small enough for a keepalive post.
    const batches = (items, build) => {
        const out = [];
        let size = 100;
        for (let at = 0; at < items.length;) {
            const part = items.slice(at, at + size);
            const body = JSON.stringify(build(part));
            if (body.length > 60000 && size > 1) { size = Math.max(1, Math.floor(size / 2)); continue; }
            out.push(body);
            at += part.length;
        }
        return out;
    };
    const flush = () => {
        try {
            if (!moqui.sessionToken) return;
            if (spans.length) for (const body of batches(spans.splice(0), (part) => otlp.traces(part, described()))) post("/rum/traces", body);
            if (logs.length) for (const body of batches(logs.splice(0), (part) => otlp.logs(part, described()))) post("/rum/logs", body);
            if (replay) replay.flush();
        } catch (error) { console.info("RUM flush failed", error); }
    };
    rum.flush = flush;
    const flushing = root.setInterval(flush, 10000);
    // the shell applies the preferences that a request set (moqui.applyPreference), once it is there
    const attach = () => {
        if (moqui.preferenceAppliers) moqui.preferenceAppliers["telemetry.client.level"] = (value) => { if (value) rum.choose(value); };
    };
    // the shell's scripts are deferred, and come after this one
    if (root.document.readyState === "complete") attach();
    else root.addEventListener("load", attach);
    if (taskLevel) {
        root.addEventListener("visibilitychange", () => { if (root.document.visibilityState === "hidden") flush(); });
        root.addEventListener("pagehide", flush);
        return;
    }
    root.addEventListener("visibilitychange", () => { if (root.document.visibilityState === "hidden") { finishLoad(); flush(); } });
    root.addEventListener("pagehide", () => { finishLoad(); flush(); });

    // ---- the page load and its vitals ----
    const vitals = { lcp: 0, cls: 0, inp: 0, fcp: 0 };
    const observe = (type, handle) => {
        try { new root.PerformanceObserver((list) => list.getEntries().forEach(handle)).observe({ type, buffered: true }); } catch (_) { /* not supported */ }
    };
    observe("largest-contentful-paint", (entry) => { vitals.lcp = entry.startTime; });
    observe("paint", (entry) => { if (entry.name === "first-contentful-paint") vitals.fcp = entry.startTime; });
    observe("layout-shift", (entry) => { if (!entry.hadRecentInput) vitals.cls += entry.value; });
    observe("event", (entry) => { if (entry.interactionId && entry.duration > vitals.inp) vitals.inp = entry.duration; });
    const loadTrace = randomHex(32);
    const loadSpan = randomHex(16);
    // The load of a private page is told nowhere, also not from the page that is gone to afterwards; nor is one that ends in one.
    let loadDone = onPrivate();
    discards.push(() => { loadDone = true; });
    const finishLoad = () => {
        if (loadDone || !traced) return;
        const entry = root.performance.getEntriesByType ? root.performance.getEntriesByType("navigation")[0] : null;
        if (!entry || !entry.loadEventEnd) return;
        loadDone = true;
        const origin = root.performance.timeOrigin;
        queue(spans, otlp.span({ traceId: loadTrace, spanId: loadSpan, name: "documentLoad", start: origin, end: origin + entry.loadEventEnd,
            attributes: { "url.path": pathOf(root.location.href), "moqui.page.trace_id": moqui.pageTraceId || undefined,
                "browser.web_vital.ttfb": Math.round(entry.responseStart), "browser.web_vital.fcp": Math.round(vitals.fcp),
                "browser.web_vital.lcp": Math.round(vitals.lcp), "browser.web_vital.cls": Math.round(vitals.cls * 1000) / 1000,
                "browser.web_vital.inp": Math.round(vitals.inp), "browser.dom_content_loaded": Math.round(entry.domContentLoadedEventEnd),
                "http.response.body.size": entry.transferSize || undefined } }));
        const slow = (root.performance.getEntriesByType("resource") || []).filter((item) => item.duration > 1000 && !secluded.has(item.name)).slice(0, 20);
        for (const item of slow) {
            queue(spans, otlp.span({ traceId: loadTrace, spanId: randomHex(16), parentSpanId: loadSpan, name: "resource " + item.initiatorType,
                start: origin + item.startTime, end: origin + item.responseEnd, attributes: { "url.path": pathOf(item.name), "http.response.body.size": item.transferSize || undefined } }));
        }
    };
    // LCP settles once the user acts or the page has shown for a while.
    root.addEventListener("load", () => root.setTimeout(finishLoad, 5000));

    // ---- in-app navigation ----
    const endNavigation = (navigation) => {
        if (current !== navigation || navigation.pending > 0) return;
        current = null;
        root.clearTimeout(navigation.timer);
        queue(spans, otlp.span({ traceId: navigation.traceId, spanId: navigation.spanId, name: "navigation", start: navigation.start, end: now(),
            attributes: { "url.path": navigation.path, "moqui.navigation.requests": navigation.requests } }));
    };
    discards.push(() => {
        if (current) root.clearTimeout(current.timer);
        current = null;
    });
    rum.navigate = (url) => {
        try {
            heading = secluded.has(url) ? root.location.pathname : null;
            if (onPrivate()) return;
            if (measured) measured.navigated();
            if (!traced) return;
            if (current) { current.pending = 0; endNavigation(current); }
            const navigation = { traceId: randomHex(32), spanId: randomHex(16), start: now(), path: pathOf(url), pending: 0, requests: 0 };
            navigation.timer = root.setTimeout(() => { navigation.pending = 0; endNavigation(navigation); }, 30000);
            current = navigation;
            // a navigation with no request ends after the next frame
            root.setTimeout(() => endNavigation(navigation), 0);
            if (replay) replay.trace(navigation.traceId);
        } catch (error) { console.info("RUM navigation not recorded", error); }
    };

    // ---- requests ----
    const request = moqui.request;
    moqui.request = (url, options) => {
        let item = null, step = false;
        try {
            // on a private page, or to one that lies behind this page's: no trace is begun and nothing is counted
            const isAside = onPrivate() || secluded.has(url);
            if (isAside && measured) measured.changed();
            const own = !isAside && new URL(url, root.location.href).origin === root.location.origin;
            const attempt = own && measured ? measured.current() : null;
            if (own && measured) { measured.requestStart(((options && options.method) || "GET").toUpperCase()); step = true; }
            // the server's request joins the attempt's trace when no RUM navigation takes it
            if (attempt && !(traced && current)) {
                options = Object.assign({}, options, { headers: Object.assign({}, options && options.headers,
                    { traceparent: "00-" + attempt.traceId + "-" + attempt.spanId + "-01" }) });
            }
            if (traced && own) {
                const navigation = current;
                item = { traceId: navigation ? navigation.traceId : randomHex(32), spanId: randomHex(16), parentSpanId: navigation ? navigation.spanId : undefined,
                    start: now(), navigation, visits: privateVisits, method: ((options && options.method) || "GET").toUpperCase(), path: pathOf(url) };
                if (navigation) { navigation.pending++; navigation.requests++; }
                options = Object.assign({}, options, { headers: Object.assign({}, options && options.headers, { traceparent: "00-" + item.traceId + "-" + item.spanId + "-01" }) });
                if (replay && !navigation) replay.trace(item.traceId);
            }
        } catch (_) { item = null; }
        const done = (status, error) => {
            if (step) {
                step = false;
                try { measured.requestEnd(status, !!error || Number(status) >= 400); } catch (_) { /* never in the page's way */ }
            }
            if (!item || !traced || onPrivate() || item.visits !== privateVisits) return;
            try {
                queue(spans, otlp.span({ traceId: item.traceId, spanId: item.spanId, parentSpanId: item.parentSpanId, name: item.method, kind: "client",
                    start: item.start, end: now(), error, attributes: { "http.request.method": item.method, "url.path": item.path, "http.response.status_code": status || undefined } }));
                if (item.navigation) { item.navigation.pending--; root.setTimeout(() => endNavigation(item.navigation), 0); }
            } catch (_) { /* never in the page's way */ }
        };
        return request(url, options).then((result) => { done(result.status); return result; },
            (failure) => { done(failure && failure.status, failure && failure.aborted ? "aborted" : "status " + ((failure && failure.status) || "network")); throw failure; });
    };

    // ---- errors ----
    let errorCount = 0;
    const seen = new Set();
    // the town may lie behind the page of an app, and its scripts still run
    const isOfPrivate = (error) => secluded.named((error && error.message) || error) || secluded.named(error && error.stack);
    rum.error = (error, where) => {
        try {
            if (!errorsKept() || errorCount >= 50 || onPrivate() || isOfPrivate(error)) return;
            const message = (error && error.message) || String(error);
            const stack = (error && error.stack) ? String(error.stack).slice(0, 8000) : "";
            const key = message + "\n" + stack.slice(0, 500);
            if (seen.has(key)) return;
            seen.add(key);
            errorCount++;
            const navigation = current;
            queue(logs, otlp.log({ time: now(), message, traceId: navigation ? navigation.traceId : undefined, spanId: navigation ? navigation.spanId : undefined,
                attributes: { "exception.type": (error && error.name) || "Error", "exception.message": message, "exception.stacktrace": stack,
                    "url.path": pathOf(root.location.href), "moqui.error.where": where } }));
        } catch (_) { /* never in the page's way */ }
    };
    root.addEventListener("error", (event) => {
        if (onPrivate() || (event && (isOfPrivate(event.error || event.message) || secluded.named(event.filename)))) return;
        if (measured) measured.error();
        if (event && (event.error || event.message)) rum.error(event.error || event.message, "window");
    });
    root.addEventListener("unhandledrejection", (event) => rum.error(event && event.reason, "promise"));

    // ---- replay ----
    // It does not begin on a private page, and ends for good as the page comes to one: begun again, it could show the
    // private page where that lies behind another. A page that is loaded with a private one behind it says so itself, by
    // endReplay, before it draws anything of that: its address does not tell.
    if (rumOn && settings.replay && !onPrivate() && sampled(sessionId.slice(16), Number(settings.replaySampleRatio))) {
        const replayId = sessionId.slice(0, 8) + "-" + randomHex(24);
        let dispose = null, reported = false;
        const recorder = otlp.replayQueue({ replayId, bodyLimit: settings.replayBodyLimit,
            maxBytes: settings.replayMaxBytes, maxMinutes: settings.replayMaxMinutes,
            url: () => pathOf(root.location.href), ready: () => !!moqui.sessionToken,
            send: (body) => post("/rum/replay", body, true),
            onStop(reason) {
                if (dispose) { try { dispose(); } catch (_) { /* gone */ } dispose = null; }
                rum.replayStatus = { state: "stopped", reason };
                // Fixed reasons/status only: never report a captured event or a server response body.
                if (!reported) { console.info("Session replay stopped: " + reason); reported = true; }
            }
        });
        replay = recorder;
        rum.replayId = replayId;
        rum.endReplay = () => recorder.stop("private page", false);
        discards.push(rum.endReplay);
        rum.replayStatus = { state: "starting" };
        moqui.loadScript("/libs/rrweb/rrweb.umd.min.js", null, () => !!root.rrweb).then(() => {
            if (!recorder.accepting) return;
            // record() can synchronously emit a FullSnapshot that stops capture before it returns its disposer.
            const stop = root.rrweb.record(otlp.replayOptions(settings, (event) => { if (!onPrivate()) recorder.add(event); }));
            if (typeof stop !== "function") { recorder.stop("recorder could not start"); return; }
            if (!recorder.accepting) { stop(); }
            else { dispose = stop; rum.replayStatus = { state: "recording" }; }
        }).catch(() => recorder.stop("recorder could not start"));
    }
})(typeof window !== "undefined" ? window : globalThis);
