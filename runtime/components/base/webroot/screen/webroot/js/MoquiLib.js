/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The helpers the qvt client and the screens' own scripts use through the moqui global. No library is needed: this is plain
 * ES2020 over fetch, and the functions that touch no document run under Node (MoquiLib.test.js). The Select2, jQuery Validate,
 * Bootstrap Notify and Inputmask setup of the Java file is gone with those libraries.
 */
(function (root, factory) {
    "use strict";
    const node = typeof module === "object" && module.exports;
    const moqui = node ? {} : (root.moqui = root.moqui || {});
    // $mq is the name the server's field rules use ($mq.isStringNumber and the rest). Scripts see this
    // page global. A merged qvt template does not: Vue resolves $mq on app.config.globalProperties,
    // which qvt.start sets. A server-static template resolves it on the scope host.
    root.$mq = moqui;
    factory(root, moqui);
    if (node) module.exports = moqui;
})(globalThis, function (root, moqui) {
    "use strict";

    // Which of the user's browser tabs this page is in: {id: 12 random hexadecimal digits, label: its first four, which people
    // are shown}. The server tells the tabs of a user apart by it (a call's legs, who is typing), so the whole id goes only to
    // the server, in a request's body: never in an address, which is logged. A page of the tab loaded within ten seconds has the
    // id of the one before (a reload, a link). The id is in the tab's storage only while no page is there: a copy of an open
    // tab, whose storage is copied with it, gets an id of its own. Without storage it lasts as long as the page.
    const TAB_KEY = "moqui.tab";
    const TAB_KEPT = 10000;
    moqui.tabOf = (page, now = Date.now) => {
        const keep = (change) => {
            try { return change(page.sessionStorage); } catch (err) { return null; }
        };
        const take = () => keep((store) => {
            const [id, at] = (store.getItem(TAB_KEY) || "").split(" ");
            store.removeItem(TAB_KEY);
            return Math.abs(now() - at) < TAB_KEPT ? id : null;
        });
        const kept = take();
        const id = /^[0-9a-f]{12}$/.test(kept || "") ? kept
            : Array.from(page.crypto.getRandomValues(new Uint8Array(6)), (byte) => byte.toString(16).padStart(2, "0")).join("");
        page.addEventListener("pagehide", () => keep((store) => store.setItem(TAB_KEY, id + " " + now())));
        // one the browser brings back as it was left is there again
        page.addEventListener("pageshow", (event) => { if (event.persisted) take(); });
        return { id, label: id.slice(0, 4) };
    };
    if (root.document && root.addEventListener && root.crypto) moqui.tab = moqui.tabOf(root);

    // One sound at a time, on a page and across the tabs of an account (docs/ui/Qvt-Client.md, One sound at a time). Who starts to
    // sound claims it, and who sounded is paused:
    //     const sound = moqui.sound.claim({ kind, pause(by), resume() });    kind: "music", "video", "voice", "ring" or "call"
    //     sound.release();                                               it ended; release(false): the person stopped it
    // Music that a voice message or a ring paused comes back by resume() when that ends, if nothing else sounded meanwhile. A
    // call wins: what is claimed while one goes on is paused at once, by "call", and what a call paused does not come back.
    // An element with data-sound="<kind>" (<audio>, <video>) needs no script.
    const BRIEF = ["voice", "ring"];
    const SOUND_LEFT = 10000;
    moqui.soundOf = (channel, page = root) => {
        // the claims of this page that sound, or wait for a brief one of any tab to end
        const claims = new Set();
        // brief ones that another sound took the turn of, as the rings of one call in two tabs do from each other: each still says when
        // it is over, as music may wait for it
        const displaced = new Set();
        const say = (message) => { if (channel) channel.postMessage(message); };
        const end = (claim) => { claim.isHeld = false; claim.waitsFor.clear(); claims.delete(claim); };
        const other = (kind, id) => {
            const others = Array.from(claims).filter((claim) => claim.id !== id);
            const comesBack = (claim) => BRIEF.includes(kind) && !!claim.resume;
            // who waits does so for every brief sound it hears of, before one that is paused below says that it is over
            others.filter((claim) => claim.waitsFor.size).forEach((claim) => { if (comesBack(claim)) claim.waitsFor.add(id); else end(claim); });
            others.filter((claim) => claim.isHeld).forEach((claim) => {
                // a call is not paused, and it tells the claimer, in whatever tab, that it goes on
                if (claim.kind === "call") { if (kind !== "call") say({ id: claim.id, kind: "call" }); return; }
                claim.isHeld = false;
                if (comesBack(claim)) claim.waitsFor.add(id); else end(claim);
                if (BRIEF.includes(claim.kind)) displaced.add(claim);
                claim.pause(kind);
            });
        };
        const ended = (id) => claims.forEach((claim) => {
            if (!claim.waitsFor.delete(id) || claim.waitsFor.size) return;
            claim.isHeld = true;
            say({ id: claim.id, kind: claim.kind });
            claim.resume();
        });
        const sound = {
            claim({ kind = "music", pause = () => null, resume = null } = {}) {
                const claim = { id: Array.from(page.crypto.getRandomValues(new Uint32Array(2)), String).join("."), kind, pause, resume, isHeld: true, waitsFor: new Set(),
                    release(comesBack = true) {
                        const isBrief = displaced.delete(claim) || (claim.isHeld && BRIEF.includes(kind));
                        end(claim);
                        if (!isBrief) return;
                        if (comesBack) { ended(claim.id); say({ id: claim.id, ended: true }); }
                        else { stopped(claim.id); say({ id: claim.id, stopped: true }); }
                    } };
                const isInCall = kind !== "call" && Array.from(claims).some((one) => one.kind === "call");
                if (isInCall) { claim.isHeld = false; pause("call"); return claim; }
                other(kind, claim.id);
                claims.add(claim);
                say({ id: claim.id, kind });
                return claim;
            },
            // The claims of an element: from when it is heard until it ended. Paused by the person for a while, nothing comes back.
            watch(el) {
                if (el.moquiSound) return;
                const its = el.moquiSound = { claim: null, timer: 0 };
                const heard = () => !el.paused && !el.muted;
                const take = () => {
                    page.clearTimeout(its.timer);
                    if (!heard() || (its.claim && its.claim.isHeld)) return;
                    const kind = el.dataset.sound, began = Date.now();
                    if (its.claim) its.claim.release(false);
                    its.claim = sound.claim({ kind, resume: kind === "music" ? () => { const played = el.play(); if (played) played.catch(() => null); } : null,
                        pause: (by) => {
                            el.pause();
                            // a voice message that another sound took the turn of does not go on
                            if (its.claim && its.claim.kind === "voice") its.claim.release();
                            if (by === "call" && Date.now() - began < 1000 && moqui.notifyMessages) moqui.notifyMessages([{ message: moqui.t("This does not play during a call"), type: "info" }]);
                        } });
                };
                const left = (comesBack) => { page.clearTimeout(its.timer); if (its.claim) its.claim.release(comesBack); its.claim = null; };
                el.addEventListener("play", take);
                el.addEventListener("volumechange", take);
                el.addEventListener("ended", () => left(true));
                el.addEventListener("pause", () => {
                    page.clearTimeout(its.timer);
                    // a pause while the person moves along the bar is short, and one by another sound is no end
                    if (!el.ended && its.claim && its.claim.isHeld) its.timer = page.setTimeout(() => { if (el.paused) left(false); }, SOUND_LEFT);
                });
                take();
            }
        };
        const stopped = (id) => claims.forEach((claim) => { if (claim.waitsFor.has(id)) end(claim); });
        if (channel) {
            channel.onmessage = ({ data }) => {
                if (!data || !data.id) return;
                if (data.ended) ended(data.id);
                else if (data.stopped) stopped(data.id);
                else other(data.kind, data.id);
            };
        }
        // a page that goes sounds no more
        page.addEventListener("pagehide", () => [...claims, ...displaced].forEach((claim) => claim.release()));
        return sound;
    };

    // Why an <audio> or <video> did not play (its error event says no status): its address is asked once more, by a request.
    //     const { reason, text } = await moqui.whyNoMedia(el, { signal, onPreparing() });
    // A file that is still being made (503, as a copy of /apps/mediaFile is on its first play) is told to onPreparing, and asked for
    // again until it is there; with { fraction, isWaiting } of a film under conversion (the header Media-Progress). reason: "ready" (play it again: it was being made, or the connection broke; and once for an element that never
    // had its metadata, as the file may have been ready since), "unreadable" (it is
    // there, and this browser does not play it), "missing" (text has the server's words, or none), "busy" (it took too long) or "network", for
    // which Try again helps, or "stopped" (by signal). docs/ui/Qvt-Client.md, A file that does not play
    const MEDIA_WAIT_MOST = 600000;
    // a copy of a song takes a moment, that of a film minutes: the first time it is asked for again soon, and then as the server says
    const MEDIA_WAIT_FIRST = 300;
    // the addresses that were told to be played again without a sign that it helps
    const playedAgain = new Set();
    moqui.whyNoMedia = async (el, { signal, onPreparing = () => null } = {}) => {
        const url = el.currentSrc || el.src;
        // what the browser says of a connection that broke while it played
        let isReady = !!el.error && el.error.code === 2;
        const why = (reason, text = "") => ({ reason, text });
        if (!url || /^(data|blob):/.test(url) || moqui.isOtherSite(url)) return why("unreadable");
        const until = Date.now() + MEDIA_WAIT_MOST;
        let isFirst = true;
        try {
            for (;;) {
                const answer = await root.fetch(url, { signal, credentials: "same-origin", headers: { Range: "bytes=0-0" } });
                const isBusy = answer.status === 503 || answer.status === 429, progress = answer.headers.get("Media-Progress");
                if (answer.ok || isBusy) { if (answer.body) answer.body.cancel().catch(() => null); }
                if (answer.ok) {
                    if (!isReady && !(el.readyState > 0) && !playedAgain.has(url)) { playedAgain.add(url); return why("ready"); }
                    playedAgain.delete(url);
                    return why(isReady ? "ready" : "unreadable");
                }
                if (!isBusy) {
                    const type = answer.headers.get("Content-Type") || "";
                    let text = "";
                    if (moqui.isJsonAnswer(answer.headers)) text = (await answer.json()).errors;
                    else if (/^text\/plain/i.test(type)) text = await answer.text();
                    return why("missing", typeof text === "string" && text.length <= 300 ? text : "");
                }
                // a film that is being converted takes as long as it takes, and says how far it is
                if (Date.now() > until && !progress) return why("busy");
                isReady = true;
                onPreparing(progress ? { fraction: Number(progress) || 0, isWaiting: progress === "waiting" } : null);
                const header = answer.headers.get("Retry-After"), seconds = header ? Number(header) : NaN;
                const wait = 1000 * (seconds >= 0 ? Math.min(30, seconds) : 2);
                await new Promise((resolve) => root.setTimeout(resolve, isFirst ? Math.min(MEDIA_WAIT_FIRST, wait) : wait));
                isFirst = false;
            }
        } catch (err) { return why(signal && signal.aborted ? "stopped" : "network"); }
    };

    // Full-height screens fill from their own top to the bottom of the page or floating screen. Measure as
    // if scrolled to the start. A float, a reserved page or a framed one scrolls locally, independently of the document.
    // The page as its own scroller: room reserved for windows beside it (floats.layout), or framed over what a
    // component draws behind the shell (body.m-page-framed).
    moqui.scrollingPage = ".m-layout-open .m-layout-page, .m-page-framed .m-layout-page";
    // The height of the shell's foot (the player's bar), which is --m-foot in the styles; what measures the page is told as by a resize.
    moqui.footHeight = 0;
    moqui.setFootHeight = (height) => {
        const rounded = Math.ceil(height);
        if (rounded === moqui.footHeight) return;
        moqui.footHeight = rounded;
        root.document.body.style.setProperty("--m-foot", rounded + "px");
        root.dispatchEvent(new root.Event("resize"));
    };
    const contentParent = (el) => el.closest && el.closest(".m-float-screen, .m-float-body, .q-page");
    moqui.contentHeight = (el, minimum = 0, bottom = root.innerHeight) => {
        const parent = contentParent(el);
        const local = parent && parent.matches(".m-float-screen, .m-float-body, " + moqui.scrollingPage);
        const top = el.getBoundingClientRect().top + (local ? parent.scrollTop : root.scrollY || 0);
        bottom = Math.min(bottom, root.innerHeight - moqui.footHeight);
        if (local) bottom = Math.min(bottom, parent.getBoundingClientRect().bottom);
        return Math.max(local ? 0 : minimum, bottom - top);
    };
    moqui.observeContent = (el, measure) => {
        if (!root.ResizeObserver) return null;
        const observer = new root.ResizeObserver(measure);
        const header = root.document.getElementById("top");
        if (header) observer.observe(header);
        const parent = contentParent(el);
        if (parent) observer.observe(parent);
        return observer;
    };

    const toString = Object.prototype.toString;
    // WebSocket's readyState values, which the host's socket in its place (moqui.openSocket) has too
    const SOCKET_OPEN = 1;
    const SOCKET_CLOSING = 2;
    const SOCKET_CLOSED = 3;

    // The SVG path of a sparkline in a box 100 wide and 24 high (viewBox "0 0 100 24"): a line through the numbers of
    // `values`, left to right, lowest at the bottom, broken where a value is not a number. A report's stat panel and
    // table cells draw it (WebrootReport.js), and a number-card's sparkline (WebrootVue.qvt.js).
    const finiteNumber = (v) => v !== null && v !== undefined && v !== "" && Number.isFinite(Number(v));
    // The quick ranges of a time range (date math, crates/moqui-core/src/search/time.rs): the dashboard's time picker
    // (WebrootReport.js) and a form's m-time-range (WebrootVue.qvt.js) list these, and the terminal the same
    // (ScreenTui.js $timeChoices). Hours, days and minutes stay separate texts: Spanish gender follows the unit. Last 1
    // hour stays singular.
    moqui.timeRanges = [
        ["now-5m", "now", "Last {0} minutes", 5], ["now-15m", "now", "Last {0} minutes", 15], ["now-30m", "now", "Last {0} minutes", 30], ["now-1h", "now", "Last 1 hour"],
        ["now-3h", "now", "Last {0} hours", 3], ["now-6h", "now", "Last {0} hours", 6], ["now-12h", "now", "Last {0} hours", 12], ["now-24h", "now", "Last {0} hours", 24],
        ["now-2d", "now", "Last {0} days", 2], ["now-7d", "now", "Last {0} days", 7], ["now-30d", "now", "Last {0} days", 30], ["now-90d", "now", "Last {0} days", 90],
        ["now/d", "now/d", "Today"], ["now/d", "now", "Today so far"], ["now-1d/d", "now-1d/d", "Yesterday"], ["now/w", "now/w", "This week"],
        ["now/w", "now", "This week so far"], ["now-1w/w", "now-1w/w", "Previous week"], ["now/M", "now/M", "This month"], ["now-1M/M", "now-1M/M", "Previous month"],
        ["now/y", "now/y", "This year"], ["now-1y/y", "now-1y/y", "Previous year"]
    ].map(([from, thru, label, count]) => ({ from, thru, label, count }));
    // The text in the viewer's language, as ec.l10n.localize gives it on the server: from the catalog the page loaded
    // (moqui.l10n, MoquiL10n.js), else the text itself, so a page without MoquiL10n shows it as written. With values,
    // each {name} in the result is then filled from them ({0} from an array), one they do not have left empty:
    // moqui.t("{count} members", { count: 3 }).
    moqui.t = (text, values) => {
        const localized = moqui.l10n && moqui.l10n.localize ? moqui.l10n.localize(text) : text;
        if (values === undefined || values === null) return localized;
        return String(localized).replace(/\{(\w+)\}/g, (match, key) => (!Object.prototype.hasOwnProperty.call(values, key) || values[key] == null ? "" : String(values[key])));
    };
    // An agent and whom it works for, as the user here is told: by name (null for one they may not see), or themself (own).
    // agentParts has the agent's own name, which it gave itself, apart from what the server says around it.
    moqui.agentParts = (agent, name, own) => {
        const mark = "\u0000";
        const text = own ? moqui.t("{agent} for you", { agent: mark }) : name ? moqui.t("{agent} for {name}", { agent: mark, name }) : mark;
        const at = text.indexOf(mark);
        return at < 0 ? ["", agent, " " + text] : [text.slice(0, at), agent, text.slice(at + 1)];
    };
    moqui.agentLabel = (agent, name, own) => moqui.agentParts(agent, name, own).join("");

    // A quick range's name in the viewer's language ("Last 7 days"), or null for a range that is not one; a missing
    // thru is now.
    moqui.timeRangeName = (range) => {
        if (!range || !range.from) return null;
        const quick = moqui.timeRanges.find((item) => item.from === range.from && item.thru === (range.thru || "now"));
        if (!quick) return null;
        const text = moqui.t(quick.label);
        return quick.count == null ? text : text.split("{0}").join(String(quick.count));
    };

    moqui.sparklinePath = (values) => {
        const nums = (values || []).filter(finiteNumber).map(Number);
        if (!nums.length) return "";
        const min = Math.min(...nums), max = Math.max(...nums), length = values.length;
        let open = false;
        return values.map((value, at) => {
            if (!finiteNumber(value)) { open = false; return ""; }
            const point = (100 * at / Math.max(1, length - 1)).toFixed(2) + "," + (max === min ? 12 : 22 - 20 * (Number(value) - min) / (max - min)).toFixed(2);
            const command = open ? "L" : "M"; open = true; return command + point;
        }).join(" ");
    };

    // A drag by any pointer, mouse, touch or pen (the floating windows' bars and grips, WebrootFloats.js; m-dialog's header).
    // primary(event): a mouse's left button, any touch or pen contact. track(event, gesture, after): from a pointerdown, the
    // pointer's moves until it is up, captured to the element it went down on (a synthetic event has no pointer to capture:
    // its moves come to the element anyway): gesture.move(x, y) for each, then gesture.end(x, y), or gesture.cancel() when the
    // pointer is lost; after(gesture) once it ended.
    moqui.pointer = {
        primary: (event) => event.pointerType !== "mouse" || event.button === 0,
        track(event, gesture, after) {
            const el = event.currentTarget;
            const pointerId = event.pointerId;
            try { el.setPointerCapture(pointerId); } catch (err) { /* not an active pointer */ }
            const move = (e) => { if (e.pointerId === pointerId) gesture.move(e.clientX, e.clientY); };
            const done = (e, cancel) => {
                if (e.pointerId !== pointerId) return;
                el.removeEventListener("pointermove", move);
                el.removeEventListener("pointerup", up);
                el.removeEventListener("pointercancel", lost);
                try { el.releasePointerCapture(pointerId); } catch (err) { /* released */ }
                if (cancel) gesture.cancel(); else gesture.end(e.clientX, e.clientY);
                if (after && !cancel) after(gesture);
            };
            const up = (e) => done(e, false);
            const lost = (e) => done(e, true);
            el.addEventListener("pointermove", move);
            el.addEventListener("pointerup", up);
            el.addEventListener("pointercancel", lost);
        }
    };

    Object.assign(moqui, {
        // Quasar language packs by language, for the locale of the user. The page loads the pack that matches.
        quasarLangs: ["en-US", "de", "es", "fr", "it", "pt-BR", "ja", "zh-CN", "ru", "nl"],

        isString: (obj) => typeof obj === "string",
        isBoolean: (obj) => typeof obj === "boolean",
        isNumber: (obj) => typeof obj === "number",
        isArray: (obj) => Array.isArray(obj),
        isFunction: (obj) => typeof obj === "function",
        isPlainObject: (obj) => obj !== null && typeof obj === "object" && toString.call(obj) === "[object Object]",
        isEmptyObject: (obj) => !obj || (typeof obj === "object" && Object.keys(obj).length === 0),

        deepCopy: (value) => {
            if (typeof value !== "object" || value === null) return value;
            if (Array.isArray(value)) return value.map(moqui.deepCopy);
            const out = {};
            Object.keys(value).forEach((key) => { out[key] = moqui.deepCopy(value[key]); });
            return out;
        },

        arraysEqual: (array1, array2, ignoreOrder) => {
            if (!array1 && !array2) return true;
            if (!array1 && array2 && !array2.length) return true;
            if (!array2 && array1 && !array1.length) return true;
            if (!Array.isArray(array1)) return array1 === array2;
            if (!Array.isArray(array2) || array1.length !== array2.length) return false;
            for (let i = 0; i < array1.length; i++) {
                if (ignoreOrder) {
                    if (array2.indexOf(array1[i]) === -1) return false;
                } else if (array2[i] !== array1[i]) return false;
            }
            return true;
        },

        // Two values are equal when both are empty, or when one is empty and the other is the placeholder of an unfilled mask.
        equalsOrPlaceholder: (obj1, obj2) => {
            if (!obj1 && (!obj2 || !obj2.length)) return true;
            if (!obj2 && (!obj1 || !obj1.length)) return true;
            if ((!obj1 || !obj1.length) && obj2 && obj2.length >= 2 && obj2.slice(0, 2) === "__") return true;
            if ((!obj2 || !obj2.length) && obj1 && obj1.length >= 2 && obj1.slice(0, 2) === "__") return true;
            return obj1 === obj2;
        },

        fieldChanged: (fields, original, name) => {
            const current = fields[name];
            const was = original[name];
            return Array.isArray(current) ? !moqui.arraysEqual(current, was, true) : !moqui.equalsOrPlaceholder(current, was);
        },

        fieldValuesDiff: (fields, fieldsOriginal) => Object.keys(fields).some((name) => moqui.fieldChanged(fields, fieldsOriginal, name)),

        // Whether a field that a form sends by that name has a value made anew each time the page is drawn (against a double post), which says
        // nothing of the record. In an address an operationId is a record's.
        isOneTime: (name) => /operationKey|^(?:operationId|createFormKey|bulkKey)(?:_\d+)?$/i.test(name),

        // ---- URLs ----

        // A list becomes repeated names. Names and values are encoded, and null and undefined are left out.
        objToSearch: (obj) => {
            if (!moqui.isPlainObject(obj)) return "";
            const parts = [];
            Object.keys(obj).forEach((key) => {
                const value = obj[key];
                (Array.isArray(value) ? value : [value]).forEach((item) => {
                    if (item === null || item === undefined) return;
                    parts.push(encodeURIComponent(key) + "=" + encodeURIComponent(moqui.sentNumber(item)));
                });
            });
            return parts.join("&");
        },

        searchToObj: (search) => {
            if (!search || search.length === 0) return {};
            const decode = (text) => {
                try { return decodeURIComponent(text.replace(/\+/g, " ")); } catch (err) { return text; }
            };
            const out = {};
            search.split("&").forEach((parm) => {
                const eq = parm.indexOf("=");
                if (eq < 1) return;
                const key = decode(parm.slice(0, eq));
                const value = decode(parm.slice(eq + 1));
                const existing = out[key];
                if (existing === undefined) out[key] = value;
                else if (Array.isArray(existing)) existing.push(value);
                else out[key] = [existing, value];
            });
            return out;
        },

        parseHref: (href) => {
            const result = { protocol: "", host: "", path: "/", query: {}, search: "", hash: "", name: "" };
            const ssIdx = href.indexOf("://");
            if (ssIdx >= 0) {
                result.protocol = href.slice(0, ssIdx);
                const slIdx = href.indexOf("/", ssIdx + 3);
                if (slIdx === -1) {
                    if (href.length > ssIdx + 3) result.host = href.slice(ssIdx + 3);
                    return result;
                }
                result.host = href.slice(ssIdx + 3, slIdx);
                href = href.slice(slIdx);
            }
            const splitHash = href.split("#");
            if (splitHash.length > 1 && splitHash[1].length) {
                result.hash = splitHash[1];
                href = splitHash[0];
            }
            const splitQuery = href.split("?");
            if (splitQuery.length > 1 && splitQuery[1].length) {
                result.search = splitQuery.slice(1).join("?");
                result.query = moqui.searchToObj(result.search);
            }
            result.path = splitQuery[0];
            if (result.path.length) {
                const lslIdx = result.path.lastIndexOf("/");
                result.name = lslIdx === -1 ? result.path : result.path.slice(lslIdx + 1);
            }
            return result;
        },

        makeHref: (urlInfo) => {
            let href = "";
            if (urlInfo.protocol && urlInfo.protocol.length) href += urlInfo.protocol + "://";
            if (urlInfo.host && urlInfo.host.length) href += urlInfo.host;
            href += urlInfo.path || "/";
            if (urlInfo.search && urlInfo.search.length) href += "?" + urlInfo.search;
            else if (urlInfo.query) {
                const queryStr = moqui.objToSearch(urlInfo.query);
                if (queryStr && queryStr.length) href += "?" + queryStr;
            }
            if (urlInfo.hash && urlInfo.hash.length) href += "#" + urlInfo.hash;
            return href;
        },

        // ---- text ----

        htmlEncode: (value) => String(value === null || value === undefined ? "" : value)
            .replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;"),

        htmlDecode: (value) => {
            const text = String(value === null || value === undefined ? "" : value);
            if (typeof root.DOMParser === "function") {
                return new root.DOMParser().parseFromString("<!doctype html><body>" + text, "text/html").body.textContent;
            }
            return text.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&");
        },

        // ---- numbers ----

        decimalSeparator: ".",
        thousandSeparator: ",",
        isStringInteger: (value) => {
            if (!moqui.isString(value)) return false;
            for (let i = 0; i < value.length; i++) {
                const ch = value[i];
                if (ch >= "0" && ch <= "9") continue;
                if (i === 0 && ch === "-") continue;
                if (ch === moqui.thousandSeparator) continue;
                return false;
            }
            return true;
        },
        isStringNumber: (value) => {
            if (!moqui.isString(value)) return false;
            for (let i = 0; i < value.length; i++) {
                const ch = value[i];
                if (ch >= "0" && ch <= "9") continue;
                if (i === 0 && ch === "-") continue;
                if (ch === moqui.thousandSeparator || ch === moqui.decimalSeparator) continue;
                return false;
            }
            return true;
        },
        // A number as the user's locale writes it, or as a program does (65000.5) where that is not one the locale groups, as the
        // server reads it (moqui_lib::format::parse_decimal).
        parseNumber: (value) => {
            const text = String(value).trim();
            if (/^[-+]?\d*\.\d+$/.test(text) && !(moqui.thousandSeparator === "." && /^[-+]?[1-9]\d{0,2}\.\d{3}$/.test(text))) return parseFloat(text);
            const replValue = String(value).split(moqui.thousandSeparator).join("");
            return replValue.indexOf(moqui.decimalSeparator) === -1 ? parseInt(replValue, 10) : parseFloat(replValue.replace(moqui.decimalSeparator, "."));
        },
        // The values of a form's number inputs as they are sent, which is 65000.5 in every locale. Where the user's numbers have a
        // decimal comma the server would read 1.234 as 1,234, so that is sent as 1.2340. moqui-html.js does the same.
        sendNumbers: (form, data) => {
            if (moqui.decimalSeparator === ".") return;
            Array.from((form && form.elements) || []).forEach((field) => {
                const value = field.type === "number" && field.name ? data.get(field.name) : null;
                if (moqui.isString(value) && /^-?\d{1,3}\.\d{3}$/.test(value)) data.set(field.name, value + "0");
            });
        },
        // Whether a number input would lose a comma of what is typed or pasted into it (a beforeinput event): a browser whose numbers have
        // a decimal point drops it without a word, so 1,5 becomes 15. Not where the user's numbers, or the browser's, have a decimal comma.
        losesComma: (event, language = root.navigator && root.navigator.language) => {
            const field = event.target;
            if (moqui.decimalSeparator !== "." || !field || field.tagName !== "INPUT" || field.type !== "number") return false;
            const text = event.data || (event.dataTransfer && event.dataTransfer.getData("text/plain")) || "";
            return text.includes(",") && new Intl.NumberFormat(language || "en").format(0.5).includes(".");
        },
        // After a refused comma a number input is invalid and its form does not go, since what is typed on makes 15 of 1,5: until a point is
        // typed, what came after the comma is deleted, or the field is emptied, typed over or set. An arrow's step changes nothing in that.
        // `words` gives what to say; `tell` shows it. moqui-html.js has the same.
        // Returns what finds such a field of a form, and shows it there, for a form that a script sends.
        holdCommas: (doc, loses, words, tell) => {
            const isHidden = (field) => root.getComputedStyle(field).getPropertyValue("--m-when").trim() === "none";
            // by field: its text where the comma was refused, and as it was last seen
            const held = new Map();
            const free = (field) => { held.delete(field); field.setCustomValidity(""); };
            // an empty field can go, and so can one the user cannot correct: disabled, or hidden by its visible-when. That one is invalid
            // again when it can be corrected
            const mark = (field) => field.setCustomValidity(field.value && field.willValidate && !isHidden(field) ? words() : "");
            const look = () => held.forEach((text, field) => { if (!field.isConnected || field.value !== text.now) free(field); else mark(field); });
            const hold = (field) => { if (!held.has(field)) held.set(field, { at: field.value, now: field.value }); mark(field); };
            // whether one text is the other with letters taken out of it
            const isOf = (part, whole) => {
                let at = 0;
                for (const letter of whole) if (letter === part[at]) at++;
                return at === part.length;
            };
            const nameOf = (field) => field.getAttribute("aria-label") || (field.labels && field.labels[0] && field.labels[0].textContent.trim()) || field.name;
            doc.addEventListener("beforeinput", (event) => {
                if (!loses(event)) return;
                const field = event.target;
                // an input method's text cannot be refused, and comes again with each key
                if (event.cancelable) event.preventDefault();
                else if (held.has(field)) return;
                // a pasted text is refused whole, so there is nothing of it in an empty field
                if (field.value || !/Paste|Drop/.test(event.inputType)) hold(field);
                tell(words());
            }, true);
            doc.addEventListener("input", (event) => {
                const field = event.target;
                const text = held.get(field);
                if (!text) return;
                const data = event.data || "";
                // all of it typed or pasted over
                const isAnew = !!text.now && field.value === data && !/Composition/.test(event.inputType);
                text.now = field.value;
                if (!data.includes(",") && (data.includes(".") || isAnew || isOf(field.value, text.at))) free(field); else mark(field);
            }, true);
            // before the browser validates the form for a button or Enter, and after a choice hid or disabled a field
            ["click", "keydown"].forEach((type) => doc.addEventListener(type, look, true));
            doc.addEventListener("change", () => setTimeout(look), true);
            // the browser cannot show its words at a field in a closed part of the page
            doc.addEventListener("invalid", (event) => {
                if (held.has(event.target) && !event.target.getClientRects().length) tell(nameOf(event.target) + ": " + words());
            }, true);
            return (form) => {
                look();
                const field = Array.from(held.keys()).find((one) => one.form === form && one.validity.customError);
                if (field) field.reportValidity();
                return !!field;
            };
        },
        // A value as a request sends it: a number (not a text) of a script or of a screen's data written as sendNumbers writes one.
        sentNumber: (value) => (moqui.decimalSeparator !== "." && typeof value === "number" && /^-?\d{1,3}\.\d{3}$/.test(String(value)) ? value + "0" : value),
        // The separators the server writes and reads numbers with (MoquiL10n.js), which are not the browser's own in every locale:
        // it groups with a space in de_AT and pt_PT, and gives none for 1000.5 in Spanish. Without that file, the browser's.
        setNumberSeparators: (locale) => {
            if (moqui.l10n && moqui.l10n.separators) {
                [moqui.thousandSeparator, moqui.decimalSeparator] = moqui.l10n.separators(locale);
                return;
            }
            try {
                const parts = new Intl.NumberFormat(locale).formatToParts(1234567.5);
                parts.forEach((part) => {
                    if (part.type === "group") moqui.thousandSeparator = part.value;
                    if (part.type === "decimal") moqui.decimalSeparator = part.value;
                });
            } catch (err) { /* the defaults stay */ }
        },

        // Format with the formatter of MoquiL10n.js, when it is loaded. The Java pattern subset, not moment tokens.
        format: (value, format, type) => (moqui.l10n ? moqui.l10n.format(value, format, type) : value === null || value === undefined ? "" : String(value)),

        debounce: (func, wait) => {
            let timeout;
            return function (...args) {
                clearTimeout(timeout);
                timeout = setTimeout(() => { timeout = null; func.apply(this, args); }, wait);
            };
        },

        // ---- scripts and styles ----

        // The version a script or style sheet of this server loaded later (loadScript, loadStylesheet) carries as ?v=: the one
        // the page's client has (WebrootVue.qvt.js, else the page's last script with one; Header.html.fancy and Footer.html.fancy
        // give each file its content's, sri.assetVersion), read at the first load. A file loaded later ships with the client,
        // so after an upgrade its URL is new and the browser does not run its day-old copy beside the new page; the server
        // keeps a v that is not the file's own for a day only. Null until read; empty in a page without one.
        assetVersion: null,
        pageAssetVersion: () => {
            const doc = root.document;
            const scripts = doc ? Array.from(doc.querySelectorAll("script[src]")) : [];
            const versionOf = (script) => { try { return new URL(script.src, root.location.href).searchParams.get("v") || ""; } catch (err) { return ""; } };
            const client = scripts.find((script) => /\/js\/WebrootVue\.qvt\.js\?/.test(script.getAttribute("src") || ""));
            const versioned = scripts.filter((script) => versionOf(script));
            return client ? versionOf(client) : versioned.length ? versionOf(versioned[versioned.length - 1]) : "";
        },
        // A path of this server to a script or a style sheet with the page's version, when it has no query of its own.
        versionedAsset: (src) => {
            if (typeof src !== "string" || !/^\/(?!\/)[^?#]*\.(?:m?js|css)$/.test(src)) return src;
            if (moqui.assetVersion === null) moqui.assetVersion = moqui.pageAssetVersion();
            return moqui.assetVersion ? src + "?v=" + encodeURIComponent(moqui.assetVersion) : src;
        },

        // A fetch whose answer must come from the very address asked, so it follows no redirect. One redirect is asked again:
        // a request on its way while the browser got a new session cookie is sent round with that cookie, to the same
        // address (moqui-core user/session.rs). A second one is an error, as with redirect: "error". To this site it has the
        // headers of the page's own requests (tabHeaders) beside those given, which stay as they are.
        fetchHere: async (url, options) => {
            const init = Object.assign({}, options);
            const own = moqui.isOtherSite(url) ? [] : Object.entries(moqui.tabHeaders());
            if (own.length) {
                init.headers = new root.Headers(init.headers);
                own.forEach(([name, value]) => { if (!init.headers.has(name)) init.headers.set(name, value); });
            }
            const answer = await root.fetch(url, Object.assign({}, init, { redirect: "manual" }));
            if (answer.type !== "opaqueredirect") return answer;
            return root.fetch(url, Object.assign({}, init, { redirect: "error" }));
        },

        // Load a script once. The callback gets (error, script) as in the Java client, and a promise is returned too. A validate
        // function says whether the library has set its global yet; it is retried with a growing wait, and the promise rejects
        // when it never does. One load runs per src (moqui.scriptLoads): a call while it runs waits for it, and when it fails
        // (the script does not load) every waiter is rejected and the failed element removed, so a later call tries again.
        loadScript: (src, callback, validate) => {
            const doc = root.document;
            let load = moqui.scriptLoads.get(src);
            if (!load) {
                load = new Promise((resolve, reject) => {
                    // a script the page wrote itself (not one of these loads) has run before the client starts
                    const present = Array.from(doc.querySelectorAll("script[src]")).find((item) =>
                        item.getAttribute("src").indexOf(src) !== -1 && !item.dataset.mqState);
                    if (present) {
                        resolve(present);
                        return;
                    }
                    const script = doc.createElement("script");
                    script.src = moqui.versionedAsset(src);
                    script.async = false;
                    script.dataset.mqState = "loading";
                    script.onload = () => { script.dataset.mqState = "loaded"; script.onerror = script.onload = null; resolve(script); };
                    script.onerror = () => {
                        script.onerror = script.onload = null;
                        script.dataset.mqState = "failed";
                        if (script.parentNode) script.parentNode.removeChild(script);
                        reject(new Error("Error loading script " + src));
                    };
                    doc.head.appendChild(script);
                });
                moqui.scriptLoads.set(src, load);
                load.catch((error) => {
                    console.error(error);
                    if (moqui.scriptLoads.get(src) === load) moqui.scriptLoads.delete(src);
                });
            }
            const ready = validate ? load.then((script) => new Promise((resolve, reject) => moqui.retryValidateCallback(() => resolve(script), validate, 1,
                () => reject(new Error("Script " + src + " loaded but its library is not there"))))) : load;
            if (callback) ready.then((script) => callback(null, script), (error) => callback(error, null));
            return ready;
        },
        // src -> the promise of its load, while it runs or once it loaded
        scriptLoads: new Map(),

        // Call callback once validate() is true, trying again with a growing wait; after the last try (about 20 s) call onFail.
        retryValidateCallback: (callback, validate, count, onFail) => {
            if (!validate || validate()) callback();
            else {
                const attempt = count || 1;
                if (attempt <= 8) setTimeout(moqui.retryValidateCallback, attempt * attempt * 100, callback, validate, attempt + 1, onFail);
                else if (onFail) onFail();
            }
        },

        loadStylesheet: (href, rel, type) => {
            const doc = root.document;
            const loaded = Array.from(doc.querySelectorAll("link[href]")).some((item) => item.getAttribute("href").indexOf(href) !== -1);
            if (loaded) return;
            const link = doc.createElement("link");
            link.href = moqui.versionedAsset(href);
            link.rel = rel || "stylesheet";
            link.type = type || "text/css";
            doc.head.appendChild(link);
        },

        // Run the text of an m-script. A script that needs a library that is still loading is tried again a few times.
        retryInlineScript: (src, count) => {
            try {
                (0, eval)(src);
            } catch (e) {
                const text = src.trim();
                const retryTime = count <= 5 ? count * count * 100 : -1;
                console.warn("inline script error " + count + " retry " + retryTime + " script: " + text.slice(0, 80) + "...");
                console.warn(e);
                if (count <= 5) setTimeout(moqui.retryInlineScript, retryTime, text, count + 1);
            }
        },

        // ---- requests ----

        sessionToken: "",
        appRootPath: "",
        // What browser storage keys of a server's data are put under (scopedKey): none on the web, where the page's origin is
        // the server's; in the desktop client, whose pages of every server and account share the app's origin, the account
        // (window.moquiDesktop.storageScope, plans/archive/Mobile-Desktop.md §6), read at each use. A string here is used instead.
        storageScope: null,
        scopedKey(key) {
            const host = root.moquiDesktop;
            const scope = typeof moqui.storageScope === "string" ? moqui.storageScope : (host && host.storageScope) || "";
            return scope ? scope + ":" + key : key;
        },
        // The host's outbox in the desktop client (window.moquiDesktop.outbox: add, list, retry, discard, on), which keeps
        // what a page sends offline and sends it itself (WebrootChat.js's chat outbox, Compose's queued mail); null on the
        // web, where a page keeps its own.
        hostOutbox() {
            const host = root.moquiDesktop;
            return host && host.outbox && typeof host.outbox.add === "function" ? host.outbox : null;
        },
        // Whether the host refused something for a reason that may pass (its outbox full, the account's data not open, no
        // account): kept to try again; another reason (too large, not valid) will not pass.
        hostBusy(err) { return /full|not open|signed in|client of a server/i.test(String((err && err.message) || err || "")); },
        // Whether the desktop client's server can be reached, as its answers say (moqui.request notes each): offline while the
        // host answers from the account's store (X-Moqui-Offline: 1) or says it cannot reach the server (its 502 marked
        // X-Moqui-Offline: unreachable), or no answer comes; online again at the server's own answer (a 502 of the server's
        // too), and when its socket opens or brings a message. Never offline on the web, which has no host outbox.
        // Reactive (the screens show it: the offline chip, "needs a connection"); onConnection(fn) hears each change, fn(offline).
        // lan: the last answer came over the LAN, the server's name out of reach (the host's X-Moqui-Path: lan;
        // plans/archive/Chat-Mesh.md §4.8).
        connection: root.Vue && root.Vue.reactive ? root.Vue.reactive({ offline: false, lan: false })
            : { offline: false, lan: false },
        connectionListeners: [],
        onConnection(fn) {
            if (typeof fn !== "function") return () => {};
            moqui.connectionListeners.push(fn);
            return () => { const at = moqui.connectionListeners.indexOf(fn); if (at >= 0) moqui.connectionListeners.splice(at, 1); };
        },
        setOffline(offline) {
            const value = !!offline && !!moqui.hostOutbox();
            if (moqui.connection.offline === value) return;
            moqui.connection.offline = value;
            moqui.connectionListeners.slice().forEach((fn) => {
                try { fn(value); } catch (err) { console.error("connection listener failed", err); }
            });
        },
        // an answer of the host's, not the server's (X-Moqui-Offline: from the store, or the server out of reach)
        hostAnswered(headers) { return !!(headers && typeof headers.get === "function" && headers.get("X-Moqui-Offline")); },
        // what an answer says of the connection (status 0 for none), in the desktop client only
        noteAnswer(status, headers) {
            if (!moqui.hostOutbox()) return;
            if (status === 0 || moqui.hostAnswered(headers)) moqui.setOffline(true);
            else if (status > 0) {
                moqui.setOffline(false);
                moqui.connection.lan = !!(headers && typeof headers.get === "function"
                    && headers.get("X-Moqui-Path") === "lan");
            }
        },
        // an error of moqui.request that says the desktop client's server cannot be reached: the host's marked answer or
        // none at all (never on the web)
        unreachable(err) {
            if (!moqui.hostOutbox() || !err || err.aborted) return false;
            const status = err.status != null ? Number(err.status) : 0;
            return status === 0 || moqui.hostAnswered(err.headers);
        },
        // Drafts by key (Chat's composers, Compose's internal and offline messages): the host's store in the desktop client
        // (window.moquiDesktop.drafts, kept with the account's data and its files), else this browser's (localStorage under
        // scopedKey), each sealed with a key no script can read out (draftSeal), so neither a copy of the storage nor the
        // browser's tools show the text; a page with no Web Crypto (plain http) keeps them for its tab (sessionStorage). get
        // and keys answer at once from what is read, nothing until ready() resolves: callers wait for it. ready() resolves
        // once the store is read; in the desktop client the drafts this browser kept before (the prefixes of IMPORTED) are
        // dropped (dropLocal). put and remove resolve when kept. A sign-out, and a sign-in as another user, forgets the
        // browser's (forgetUnsent, claimUnsent), and a page of the user before keeps none from then on (keepsUnsent). Each
        // draft names its user, in the seal or beside a text kept in the clear, and opens for no other.
        drafts: {
            IMPORTED: ["boss.chat.draft.", "ironstone.compose.", "home.book.note."],
            // what pages keep in the same way that nobody typed: a sign-out removes it with the rest, and is not held up by it
            NOTES: ["home.photos."],
            prefixes() { return moqui.drafts.IMPORTED.concat(moqui.drafts.NOTES); },
            cache: null,
            loading: null,
            host() {
                const host = root.moquiDesktop;
                return host && host.drafts && typeof host.drafts.put === "function" ? host.drafts : null;
            },
            local() { try { return (moqui.draftSeal.able() ? root.localStorage : root.sessionStorage) || null; } catch (err) { return null; } },
            localKeys(prefix) {
                const out = [];
                const storage = moqui.drafts.local();
                if (!storage) return out;
                const scoped = moqui.scopedKey(prefix);
                try {
                    for (let i = 0; i < storage.length; i++) {
                        const key = storage.key(i);
                        if (key && key.indexOf(scoped) === 0) out.push(prefix + key.slice(scoped.length));
                    }
                } catch (err) { /* no storage */ }
                return out;
            },
            // The browser's drafts, opened; one kept in the clear before they were sealed is sealed now, and one this
            // browser's key does not open (the key was forgotten) is removed. One is never removed for want of the key:
            // with the key out of reach (IndexedDB failed) it stays, and the next ready() tries it again.
            readLocal() {
                const storage = moqui.drafts.local();
                const cache = moqui.drafts.cache = moqui.drafts.cache || new Map();
                // what is there is another user's once this page's has signed out: neither read nor removed
                const keeps = moqui.keepsUnsent();
                const keys = keeps ? [].concat(...moqui.drafts.prefixes().map((prefix) => moqui.drafts.localKeys(prefix))) : [];
                if (!moqui.drafts.listening && root.addEventListener) {
                    moqui.drafts.listening = true;
                    root.addEventListener("storage", moqui.drafts.onStorage);
                }
                let asked = null, waiting = keeps ? 0 : 1;
                const keyed = () => asked || (asked = moqui.draftSeal.keyTried());
                return Promise.all(keys.map((key) => {
                    let text = null;
                    try { text = storage.getItem(moqui.scopedKey(key)); } catch (err) { return null; }
                    if (text === null || cache.has(key)) return null;
                    const drop = (why) => {
                        console.info("draft " + key + " " + why + ": removed");
                        try { if (storage.getItem(moqui.scopedKey(key)) === text) storage.removeItem(moqui.scopedKey(key)); } catch (err) { /* no storage */ }
                    };
                    if (!moqui.draftSeal.isSealed(text)) {
                        const value = moqui.clearUnsent(text);
                        if (value === null) return drop("is not this user's");
                        cache.set(key, { value, files: [], updatedMs: 0 });
                        return null;
                    }
                    return keyed().then(() => moqui.openUnsent(text)).then((value) => { if (!cache.has(key)) cache.set(key, { value, files: [], updatedMs: 0 }); },
                        (err) => {
                            if (err && err.notThisKey) return drop("does not open with this browser's key for this user");
                            waiting++;
                            console.info("draft " + key + " not opened now: kept", err);
                        });
                })).then(() => { if (waiting && moqui.drafts.cache === cache) moqui.drafts.loading = null; });
            },
            // another tab kept or removed a draft
            onStorage(event) {
                const scope = moqui.scopedKey(""), cache = moqui.drafts.cache;
                if (!event.key || !cache || moqui.drafts.host() || event.key.indexOf(scope) !== 0 || !moqui.keepsUnsent()) return;
                const key = event.key.slice(scope.length);
                if (!moqui.drafts.prefixes().some((prefix) => key.indexOf(prefix) === 0)) return;
                if (event.newValue === null) { cache.delete(key); return; }
                moqui.openUnsent(event.newValue).then((value) => {
                    if (moqui.drafts.cache === cache) cache.set(key, { value, files: [], updatedMs: Date.now() });
                }, () => null);
            },
            ready() {
                const host = moqui.drafts.host();
                if (!host) {
                    if (!moqui.drafts.loading) moqui.drafts.loading = moqui.drafts.readLocal();
                    return moqui.drafts.loading;
                }
                if (!moqui.drafts.loading) {
                    moqui.drafts.loading = host.list("").then((list) => {
                        const cache = new Map();
                        (Array.isArray(list) ? list : []).forEach((draft) => cache.set(draft.key, { value: draft.value, files: draft.files || [],
                            updatedMs: Number(draft.updatedMs) || 0 }));
                        moqui.drafts.cache = cache;
                        moqui.drafts.dropLocal();
                    }).catch((err) => {
                        console.info("drafts not read from the app", err);
                        if (!moqui.drafts.cache) moqui.drafts.cache = new Map();
                    });
                }
                return moqui.drafts.loading;
            },
            // The drafts this browser kept (IMPORTED, under the scope) are dropped, never moved into the host: in the apps every
            // server's pages share one origin, so another server's page may have written them under this account's key and
            // Compose would show them as the user's own (plans/archive/Security-Review-Medium.md SEC-CLI-81). Answers how many.
            dropLocal() {
                const storage = moqui.drafts.local();
                if (!storage) return 0;
                const keys = [].concat(...moqui.drafts.prefixes().map((prefix) => moqui.drafts.localKeys(prefix)));
                keys.forEach((key) => { try { storage.removeItem(moqui.scopedKey(key)); } catch (err) { /* no storage */ } });
                if (keys.length) console.warn("drafts of this browser dropped, not moved to the app: " + keys.join(", "));
                return keys.length;
            },
            get(key) {
                const cache = moqui.drafts.cache;
                return cache && cache.has(key) ? cache.get(key).value : null;
            },
            // A draft read again from the host, for one it kept itself since the page read them (a conflict's copy of a mail
            // send): resolves to its text, or null; on the web as get.
            fetch(key) {
                const host = moqui.drafts.host();
                if (!host || typeof host.get !== "function") return Promise.resolve(moqui.drafts.get(key));
                return Promise.resolve(host.get(key)).then((draft) => {
                    if (!draft || draft.value == null) return null;
                    if (moqui.drafts.cache) moqui.drafts.cache.set(key, { value: String(draft.value), files: draft.files || [], updatedMs: draft.updatedMs || Date.now() });
                    return String(draft.value);
                }, (err) => { console.info("draft " + key + " not read from the app", err); return moqui.drafts.get(key); });
            },
            // the store's files kept with a draft (the host only)
            files(key) {
                const cache = moqui.drafts.host() ? moqui.drafts.cache : null;
                return cache && cache.has(key) ? cache.get(key).files.slice() : [];
            },
            keys(prefix) {
                const cache = moqui.drafts.cache;
                return cache ? Array.from(cache.keys()).filter((key) => key.indexOf(prefix) === 0) : [];
            },
            // value: text, or empty to remove it. Always resolves: true when persisted, false on failure, so a caller
            // closing an editor can keep it open without making fire-and-forget draft updates reject.
            // The host cache reflects current UI intent immediately; it is not proof that the host saved it.
            put(key, value, files) {
                if (value === null || value === undefined || value === "") return moqui.drafts.remove(key);
                const text = String(value);
                const host = moqui.drafts.host();
                if (host) {
                    if (moqui.drafts.cache) moqui.drafts.cache.set(key, { value: text, files: files || [], updatedMs: Date.now() });
                    return Promise.resolve().then(() => host.put(key, text, files || [])).then(() => true,
                        (err) => { console.info("draft " + key + " not kept", err); return false; });
                }
                const storage = moqui.drafts.local();
                if (!storage || !moqui.keepsUnsent()) return Promise.resolve(false);
                if (!moqui.drafts.cache) moqui.drafts.ready();
                const draft = { value: text, files: [], updatedMs: Date.now() };
                const cache = moqui.drafts.cache;
                cache.set(key, draft);
                return moqui.sealUnsent(text).then((kept) => {
                    // the user signed out, here or in another tab, while it was sealed
                    if (!moqui.keepsUnsent()) return false;
                    // removed or written again while it was sealed: that one stands
                    if (moqui.drafts.cache !== cache || cache.get(key) !== draft) return true;
                    storage.setItem(moqui.scopedKey(key), kept);
                    return true;
                }).catch((err) => { console.info("draft " + key + " not kept", err); return false; });
            },
            remove(key) {
                const host = moqui.drafts.host();
                if (host) {
                    if (moqui.drafts.cache) moqui.drafts.cache.delete(key);
                    return Promise.resolve().then(() => host.remove(key)).then(() => true,
                        (err) => { console.info("draft " + key + " not removed", err); return false; });
                }
                if (moqui.drafts.cache) moqui.drafts.cache.delete(key);
                const storage = moqui.drafts.local();
                if (!storage) return Promise.resolve(false);
                // none of this page's user is left; another's is not this page's to remove
                if (!moqui.keepsUnsent()) return Promise.resolve(true);
                try { storage.removeItem(moqui.scopedKey(key)); return Promise.resolve(true); }
                catch (err) { return Promise.resolve(false); }
            },
            // a File kept by the host for a draft or a queued send: resolves to its name in the store, or null on the web
            saveFile(file) {
                const host = moqui.drafts.host();
                return host && typeof host.saveFile === "function" ? host.saveFile(file, file && file.name) : Promise.resolve(null);
            }
        },
        // The key this browser seals its drafts with: AES-GCM, made at the first draft and kept in IndexedDB, where a script can
        // use it and never read it. Every user of the browser has the same key; the user is each seal's associated data, so what
        // one wrote does not open for the next, whichever page wrote it and when. forget() deletes it, so a sealed text left
        // anywhere no longer opens, and marks the turn in localStorage, by which every other tab drops the key it still holds: a
        // draft sealed with it would be lost.
        draftSeal: {
            TURN: "moqui.drafts.turn",
            RETRIES_MS: [250, 1000],
            making: null,
            turn: null,
            turnNow() { try { return root.localStorage.getItem(moqui.scopedKey(moqui.draftSeal.TURN)) || ""; } catch (err) { return ""; } },
            able() { return !!(root.crypto && root.crypto.subtle && root.indexedDB); },
            dbName() { return moqui.scopedKey("moqui-drafts"); },
            isSealed(text) { return /^\{"v":1,"iv":"/.test(String(text)); },
            request(req) { return new Promise((resolve, reject) => { req.onsuccess = () => resolve(req.result); req.onerror = () => reject(req.error); }); },
            async key() {
                const open = root.indexedDB.open(moqui.draftSeal.dbName(), 1);
                open.onupgradeneeded = () => open.result.createObjectStore("keys");
                const db = await moqui.draftSeal.request(open);
                try {
                    const kept = await moqui.draftSeal.request(db.transaction("keys").objectStore("keys").get("draft"));
                    if (kept) return kept;
                    const made = await root.crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
                    // another tab may have made one in between: the one kept first is every tab's
                    const store = db.transaction("keys", "readwrite").objectStore("keys");
                    const first = await moqui.draftSeal.request(store.get("draft"));
                    if (first) return first;
                    await moqui.draftSeal.request(store.put(made, "draft"));
                    return made;
                } finally { db.close(); }
            },
            keyNow() {
                const seal = moqui.draftSeal, turn = seal.turnNow();
                if (seal.turn !== turn) { seal.turn = turn; seal.making = null; }
                if (!seal.making) {
                    const making = seal.making = seal.key();
                    making.catch(() => { if (seal.making === making) seal.making = null; });
                }
                return seal.making;
            },
            // keyNow, asked again a little later when IndexedDB fails: the page waits for its drafts that long
            async keyTried() {
                for (const wait of moqui.draftSeal.RETRIES_MS) {
                    try { return await moqui.draftSeal.keyNow(); } catch (err) { await new Promise((resolve) => root.setTimeout(resolve, wait)); }
                }
                return moqui.draftSeal.keyNow();
            },
            async seal(text) {
                for (;;) {
                    const turn = moqui.draftSeal.turnNow(), sealed = await moqui.draftSeal.sealWith(await moqui.draftSeal.keyNow(), text);
                    // the key was forgotten by another tab meanwhile: sealed again with the next
                    if (turn === moqui.draftSeal.turnNow()) return sealed;
                }
            },
            owner() { return new root.TextEncoder().encode(moqui.unsentOwner || ""); },
            async sealWith(key, text) {
                const iv = root.crypto.getRandomValues(new Uint8Array(12));
                const data = new Uint8Array(await root.crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: moqui.draftSeal.owner() }, key, new root.TextEncoder().encode(text)));
                const text64 = (bytes) => { let out = ""; for (let i = 0; i < bytes.length; i++) out += String.fromCharCode(bytes[i]); return root.btoa(out); };
                return JSON.stringify({ v: 1, iv: text64(iv), data: text64(data) });
            },
            // Rejects with notThisKey when the key is at hand and does not open the text (another key's, or another user's), and
            // otherwise for want of the key.
            async open(text) {
                const key = await moqui.draftSeal.keyNow();
                try {
                    const sealed = JSON.parse(text);
                    const bytes = (text64) => Uint8Array.from(root.atob(text64), (ch) => ch.charCodeAt(0));
                    return new root.TextDecoder().decode(await root.crypto.subtle.decrypt({ name: "AES-GCM", iv: bytes(sealed.iv), additionalData: moqui.draftSeal.owner() }, key, bytes(sealed.data)));
                } catch (err) { throw Object.assign(new Error("not sealed with this key"), { notThisKey: true, cause: err }); }
            },
            async forget() {
                moqui.draftSeal.making = null;
                if (!moqui.draftSeal.able()) return;
                try { await moqui.draftSeal.request(root.indexedDB.deleteDatabase(moqui.draftSeal.dbName())); } catch (err) { /* its texts are removed anyway */ }
                // last, so a tab that sees the turn does not read the old key again
                try { root.localStorage.setItem(moqui.scopedKey(moqui.draftSeal.TURN), Date.now().toString(36) + root.Math.random().toString(36).slice(2)); } catch (err) { /* no storage */ }
            }
        },

        // What this browser holds of its user that was never sent: drafts (above), the chat outbox (WebrootChat.js, an entry
        // for each message, UNSENT_OUTBOX with <userId>/<clientRef>) and the changes that wait in a page (UNSENT_CHANGES), all as sealUnsent makes them. In the desktop client the host keeps both with the account, and its own sign-out decides. A sign-out removes
        // them (forgetUnsent; the shell asks first when unsentCount is not 0), and a session that ended another way leaves
        // them for the same user's next sign-in: a sign-in as another user removes them (claimUnsent, as the shell starts).
        // UNSENT_USER holds the user they are of: empty after a sign-out.
        UNSENT_OUTBOX: "moqui.chat.outbox.",
        // where the person is in a video or a book, not sent for want of a connection (WebrootMediaProgress.js), with <userId>/: no loss worth a question at a sign-out
        UNSENT_PLACES: "moqui.mediaProgress.",
        // the changes made in a page that wait for a network (WebrootPageQueue.js), with <userId>/<clientRef>
        UNSENT_CHANGES: "moqui.pageQueue.",
        UNSENT_USER: "moqui.unsent.user",
        // this page's user, whoever signs in elsewhere later
        unsentOwner: null,
        // Whether this browser still keeps unsent text of this page's user: not once they signed out or another user signed in,
        // in any tab. Asked before every write, read and removal: a page left open is not the browser's user any more.
        keepsUnsent() {
            try { return !!moqui.unsentOwner && root.localStorage.getItem(moqui.scopedKey(moqui.UNSENT_USER)) === moqui.unsentOwner; }
            catch (err) { return false; }
        },
        // Text as this browser keeps it, and back: sealed (draftSeal), or in the clear with its user in a page with no Web Crypto
        // (plain http). openUnsent rejects as draftSeal.open does, with notThisKey for what is another user's too, and for text
        // in the clear in a page that seals, which keeps none so.
        sealUnsent(text) { return moqui.draftSeal.able() ? moqui.draftSeal.seal(text) : Promise.resolve(JSON.stringify({ v: 1, user: moqui.unsentOwner, text })); },
        openUnsent(kept) {
            if (moqui.draftSeal.isSealed(kept)) return moqui.draftSeal.open(kept);
            const text = moqui.clearUnsent(kept);
            return text === null ? Promise.reject(Object.assign(new Error("not this user's"), { notThisKey: true })) : Promise.resolve(text);
        },
        clearUnsent(record) {
            if (moqui.draftSeal.able()) return null;
            let kept = null;
            try { kept = JSON.parse(record); } catch (err) { return null; }
            return kept && kept.v === 1 && kept.user === moqui.unsentOwner && typeof kept.text === "string" ? kept.text : null;
        },
        storageKeys(storage, prefix) {
            const out = [], scoped = moqui.scopedKey(prefix);
            for (let i = 0; i < storage.length; i++) { const key = storage.key(i); if (key && key.indexOf(scoped) === 0) out.push(key); }
            return out;
        },
        unsentCount() {
            // the changes that wait in this page alone, as all do in the desktop client
            let count = moqui.pageQueue && moqui.pageQueue.unkept ? moqui.pageQueue.unkept().length : 0;
            if (moqui.drafts.host() || moqui.hostOutbox()) return count;
            try {
                const drafts = moqui.drafts.local();
                if (drafts) moqui.drafts.IMPORTED.forEach((prefix) => { count += moqui.storageKeys(drafts, prefix).length; });
                [moqui.UNSENT_OUTBOX, moqui.UNSENT_CHANGES].forEach((prefix) => { count += moqui.storageKeys(root.localStorage, prefix).length; });
            } catch (err) { /* no storage */ }
            // and the messages the storage did not take, which wait in this page alone
            return count + (moqui.chat && moqui.chat.unkeptOutbox ? moqui.chat.unkeptOutbox().length : 0);
        },
        removeUnsent(keepOutboxOf) {
            [() => root.localStorage, () => root.sessionStorage].forEach((storageOf) => {
                try {
                    const storage = storageOf(), unsent = [moqui.UNSENT_OUTBOX, moqui.UNSENT_PLACES, moqui.UNSENT_CHANGES], kept = keepOutboxOf ? unsent.map((prefix) => moqui.scopedKey(prefix + keepOutboxOf + "/")) : [];
                    [].concat(...moqui.drafts.prefixes().concat(unsent).map((prefix) => moqui.storageKeys(storage, prefix)))
                        .filter((key) => !kept.some((prefix) => key.indexOf(prefix) === 0)).forEach((key) => storage.removeItem(key));
                } catch (err) { /* no storage */ }
            });
            moqui.drafts.cache = null;
            moqui.drafts.loading = null;
        },
        // For a sign-out the server has answered: resolves once all is gone; no page of the user keeps anything after it.
        forgetUnsent() {
            if (moqui.drafts.host() || moqui.hostOutbox()) return Promise.resolve();
            try { root.localStorage.setItem(moqui.scopedKey(moqui.UNSENT_USER), ""); } catch (err) { /* no storage: nothing kept */ }
            moqui.removeUnsent();
            return moqui.draftSeal.forget();
        },
        claimUnsent(userId) {
            if (!userId || moqui.drafts.host() || moqui.hostOutbox()) return;
            if (moqui.unsentOwner !== userId) { moqui.unsentOwner = userId; moqui.drafts.cache = null; moqui.drafts.loading = null; }
            try {
                const key = moqui.scopedKey(moqui.UNSENT_USER), before = root.localStorage.getItem(key);
                if (before === userId) return;
                // first, so a page of the user before keeps nothing while theirs goes
                root.localStorage.setItem(key, userId);
                moqui.removeUnsent(userId);
            } catch (err) { /* no storage: nothing kept */ }
        },

        // A WebSocket to url, or the host's in its place: a page of the desktop client cannot open one to its server, whose
        // socket needs the device key, so the host holds it (window.moquiDesktop.socket returns an object with the same
        // readyState, send, close and onopen/onmessage/onclose/onerror). The NotificationClient and the call guest use it.
        openSocket(url) {
            const host = root.moquiDesktop;
            if (host && typeof host.socket === "function") return host.socket(url);
            return new root.WebSocket(url);
        },
        // the trace id of the page's own request: each later request is a trace of its own that names it
        pageTraceId: "",
        // the preview token of a page that previews proposed screen text (a dev instance's change set or canvas)
        previewToken: (() => {
            try { return new URL(root.location.href).searchParams.get("moquiPreview") || ""; } catch (_) { return ""; }
        })(),
        // the screen builder's canvas asks for each widget's source stamped on it (moquiAide=source, F10)
        aideMode: (() => {
            try { return new URL(root.location.href).searchParams.get("moquiAide") || ""; } catch (_) { return ""; }
        })(),

        // ---- a load that an act of Assist's causes (js/WebrootAssistAct.js; docs/ai/Assist.md "Acts in the page") ----

        // The act whose own event runs now, else null: {live, open, mounting, pending, refused}. What loads because of it takes it
        // along (the load of setUrl, loadComponent and request), and its requests carry the mark that lets them only read on the server.
        actLoad: null,
        ACT_MARK: "X-Moqui-Assist-Act",
        // a request of such a load: marked, and what the server said of it kept
        askForLoad(load, headers, ask) {
            headers[moqui.ACT_MARK] = "1";
            load.pending++;
            const answer = ask();
            answer.then((one) => { load.pending--; if (one.headers.get(moqui.ACT_MARK) === "refused") load.refused = true; }, () => { load.pending--; });
            return answer;
        },

        // Whether an answer's Content-Type (headers: a Headers or a Map) says it is JSON: application/json, text/json or a +json
        // type. A client acts on what a JSON answer says (a screenUrl, a redirectUrl) only then: the text of another answer,
        // a merged qvt render, may be all of it what the request sent.
        isJsonAnswer: (headers) => {
            const type = headers && moqui.isFunction(headers.get) ? String(headers.get("Content-Type") || "") : "";
            const media = type.split(";")[0].trim().toLowerCase();
            return media === "application/json" || media === "text/json" || media.endsWith("+json");
        },

        // The most characters of a path and query the server takes (its max-uri-length, which the page's config gives); a
        // longer one is answered 414.
        maxUriLength: () => Number(moqui.config && moqui.config.maxUriLength) || 8192,
        uriTooLong: (url) => {
            const max = moqui.maxUriLength();
            // a character is at most nine once it is percent-encoded
            if (url.length * 9 <= max) return false;
            try { const at = new URL(url, root.location.href); return at.pathname.length + at.search.length > max; } catch (_) { return url.length > max; }
        },

        // The header that says which tab of the browser a request to this server is of (WebrootWatch.js), for a fetch of one's own.
        // With it go the page parameters and the suite, as moqui.request sends them.
        tabHeaders: () => Object.assign(moqui.watch ? moqui.watch.headers() : {}, moqui.pageHeaders(), moqui.suiteHeaders()),

        // The suite of apps the page is of (docs/ui/Qvt-Client.md, "Suites"), which the shell of WebrootVue.qvt.js keeps: for a request
        // to this site whose path says none (the palette's search, an app of every suite). None where no app says one.
        PAGE_SUITE: "X-Moqui-Suite",
        pageSuite: "",
        suiteHeaders: () => (moqui.pageSuite ? { [moqui.PAGE_SUITE]: moqui.pageSuite } : {}),
        // the suite this tab was last in, else the browser's last (a new tab); a user with no app of it has it left out
        keptSuite() {
            try { return root.sessionStorage.getItem("moqui.suite") || root.localStorage.getItem(moqui.scopedKey("moqui.suite")) || ""; } catch (err) { return ""; }
        },
        keepSuite(suite) {
            if (!suite) return;
            try {
                root.sessionStorage.setItem("moqui.suite", suite);
                root.localStorage.setItem(moqui.scopedKey("moqui.suite"), suite);
            } catch (err) { /* no storage */ }
        },

        // ---- page parameters (docs/ui/Qvt-Client.md, "Page parameters") ----

        // What this page was opened for, as the parameters an app's root declares ({householdPartyId: "100001"}): the first value the
        // server answers is this page's until it is loaded anew, so two tabs on two values each stay on theirs.
        PAGE_PARAMETERS: "X-Moqui-Page-Parameters",
        pageParameters: {},
        // the names each app root declares, as the shell data and the menu data's answers say them ({home: ["householdPartyId"]})
        pageParameterNames: {},
        isOtherSite: (url) => { try { return new URL(url, root.location.href).origin !== root.location.origin; } catch (_) { return true; } },
        // for a request to this site: the server reads them only for a path under a root that declares them
        pageHeaders(parameters) {
            const text = moqui.objToSearch(parameters || moqui.pageParameters);
            return text ? { [moqui.PAGE_PARAMETERS]: text } : {};
        },
        // the names the app of a url of this site declares, the page's own address (/qapps/...) or the screens' (/apps/...)
        pageParametersNamedFor(url) {
            let path = String(url || "").replace(/[?#].*$/, "");
            const origin = root.location.origin;
            if (origin && path.indexOf(origin + "/") === 0) path = path.slice(origin.length);
            if (moqui.appRootPath && path.indexOf(moqui.appRootPath + "/") === 0) path = path.slice(moqui.appRootPath.length);
            const at = /^\/q?apps\/([^/]+)/.exec(path);
            const names = at && Object.prototype.hasOwnProperty.call(moqui.pageParameterNames, at[1]) ? moqui.pageParameterNames[at[1]] : null;
            return names || [];
        },
        // the page's values of those names
        pageParametersFor(url) {
            const out = {};
            moqui.pageParametersNamedFor(url).forEach((name) => { if (moqui.pageParameters[name]) out[name] = moqui.pageParameters[name]; });
            return out;
        },
        // A url of this site with the page's values of the names its app declares and it does not say itself: for a link, and for
        // what the browser fetches by itself (a download, an image), whose request has no header of ours.
        withPageParameters(url) {
            const values = moqui.pageParametersFor(url);
            const names = Object.keys(values);
            if (!names.length) return url;
            const [, address, hash] = /^([^#]*)(#.*)?$/.exec(url);
            const query = address.indexOf("?") < 0 ? "" : address.slice(address.indexOf("?") + 1);
            const said = moqui.searchToObj(query);
            const missing = names.filter((name) => said[name] === undefined || String(said[name]) === "");
            if (!missing.length) return url;
            missing.forEach((name) => { delete said[name]; values[name] = moqui.pageParameters[name]; });
            const kept = query.split("&").filter((part) => part && !missing.some((name) => part === encodeURIComponent(name) || part.indexOf(encodeURIComponent(name) + "=") === 0));
            missing.forEach((name) => kept.push(encodeURIComponent(name) + "=" + encodeURIComponent(values[name])));
            return address.replace(/\?.*$/, "") + "?" + kept.join("&") + (hash || "");
        },
        // whether a url names another value of a page parameter than the page has: it is another page's, in a document of its own
        ofOtherPage(url) {
            const values = moqui.pageParametersFor(url);
            const names = Object.keys(values);
            if (!names.length) return false;
            const said = moqui.parseHref(url).query;
            return names.some((name) => said[name] !== undefined && [].concat(said[name]).some((value) => String(value) !== "" && String(value) !== values[name]));
        },
        // Read what an answer about the page at url (the menu data's) says of its page parameters: their names are kept, and their
        // values come back, "" for one that has none; null when its app declares none.
        toldPageParameters(url, headers) {
            const text = headers && moqui.isFunction(headers.get) ? headers.get(moqui.PAGE_PARAMETERS) : null;
            if (!text) return null;
            const told = moqui.searchToObj(text);
            const at = /\/q?apps\/([^/?#]+)/.exec(url);
            if (at) moqui.pageParameterNames[at[1]] = Object.keys(told);
            return told;
        },

        // load (options): the act that this request is made for. watch: the part of the page it loads (WebrootWatch.js). fetch with the session cookie and token. params is an object (a FormData, a string or a plain object). Resolves to
        // { ok, status, headers, text, json } and rejects with the same shape plus error on a network failure.
        // reauth (options): an answer refused for want of a recent sign-in (X-Moqui-Reauth, docs/security/Recent-Auth.md) asks the
        // user to confirm who they are and the same request is sent once more, as a form is; a cancel gives the refusal.
        request: (url, options) => {
            const opts = options || {};
            const method = (opts.method || "GET").toUpperCase();
            const headers = Object.assign({ Accept: opts.accept || "application/json" }, opts.headers);
            if (moqui.pageTraceId) {
                try {
                    const targetOrigin = new URL(url, root.location.href).origin;
                    if (targetOrigin === root.location.origin) headers["X-Moqui-Page-Trace"] = moqui.pageTraceId;
                } catch (_) { /* the ordinary fetch path reports malformed URLs */ }
            }
            // what the page was opened for, or pageParameters (options) for a request that is not of the page as it is now
            const pageParameters = Object.assign({}, opts.pageParameters || moqui.pageParameters);
            const pageHeaders = Object.assign(moqui.pageHeaders(pageParameters), moqui.suiteHeaders());
            if (Object.keys(pageHeaders).length && !moqui.isOtherSite(url)) Object.assign(headers, pageHeaders);
            if (method !== "GET" && moqui.sessionToken && !headers["X-CSRF-Token"]) headers["X-CSRF-Token"] = moqui.sessionToken;
            // a page opened as a preview of proposed screen text (moquiPreview in its URL, a dev instance) asks for every
            // part of itself the same way (plans/archive/design-dev-aide.md F14)
            if (moqui.previewToken) headers["X-Moqui-Preview"] = moqui.previewToken;
            if (moqui.aideMode) headers["X-Moqui-Aide"] = moqui.aideMode;
            // keepalive: the request outlives the page (a save as it is left), its body at most about 64 KB
            const init = { method, headers, credentials: "same-origin", signal: opts.signal };
            if (opts.keepalive) init.keepalive = true;
            let target = url;
            const data = opts.params;
            if (data instanceof root.FormData) init.body = data;
            else if (typeof data === "string") {
                init.body = data;
                headers["Content-Type"] = "application/x-www-form-urlencoded";
            } else if (moqui.isPlainObject(data)) {
                const search = moqui.objToSearch(data);
                if (method === "GET") target = url + (search ? (url.indexOf("?") > 0 ? "&" : "?") + search : "");
                else {
                    init.body = search;
                    headers["Content-Type"] = "application/x-www-form-urlencoded";
                }
            }
            // not sent only to be refused (OWASP ASVS 4.2.5); a caller handles it as the server's own 414
            if (moqui.uriTooLong(target)) {
                return Promise.reject({ ok: false, status: 414, statusText: "URI Too Long", headers: new root.Headers(), text: "",
                    error: new Error("The address is longer than the server takes") });
            }
            const watched = moqui.watch ? moqui.watch.asks(target, method, opts, headers) : null;
            const load = opts.load || moqui.actLoad;
            return (load ? moqui.askForLoad(load, headers, () => root.fetch(target, init)) : root.fetch(target, init)).then((response) => response.text().then((text) => ({ response, text }))).then(({ response, text }) => {
                let json;
                if (text && /^\s*[[{]/.test(text)) {
                    try { json = JSON.parse(text); } catch (err) { json = undefined; }
                }
                const result = { ok: response.ok, status: response.status, statusText: response.statusText, headers: response.headers, text, json, response };
                moqui.noteAnswer(response.status, response.headers);
                const token = response.headers.get("X-CSRF-Token");
                if (token && moqui.onSessionToken) moqui.onSessionToken(token, json);
                // the user preferences the request set (percent-encoded JSON), which the page applies (moqui.applyPreference)
                const preferences = response.headers.get("X-Moqui-Preferences");
                if (preferences && moqui.onPreferences) {
                    try { moqui.onPreferences(JSON.parse(decodeURIComponent(preferences))); } catch (err) { console.info("X-Moqui-Preferences not read", err); }
                }
                // the saved find that the request names is not one to use here: the page says so (moqui.onSavedFindNotUsed)
                if (moqui.onSavedFindNotUsed && response.headers.get("X-Moqui-Saved-Find") === "not-used") moqui.onSavedFindNotUsed();
                if (watched) {
                    if (response.ok) moqui.watch.answered(watched, result);
                    else moqui.watch.failed(watched, result);
                }
                const settle = () => { if (!response.ok) throw result; return result; };
                if (opts.reauth && moqui.reauth && response.headers.get("X-Moqui-Reauth") === "required")
                    return moqui.reauth.confirm().then(() => true, () => false)
                        .then((confirmed) => (confirmed ? moqui.request(target, Object.assign({}, opts, { reauth: false, params: init.body, pageParameters })) : settle()));
                return settle();
            }, (error) => {
                // no answer, or one that was given up or broke off as it came
                if (watched) moqui.watch.failed(watched, error || {});
                if (error && error.name === "AbortError") throw { aborted: true, status: 0, error };
                moqui.noteAnswer(0, null);
                throw { ok: false, status: 0, error, text: "" };
            });
        },

        // ---- misc DOM ----

        // Set the columns of the tables under an element to the same widths, as a share of the widest cells.
        makeColumnsConsistent: (outerId) => {
            const doc = root.document;
            const tables = Array.from(doc.querySelectorAll("#" + outerId + " table"));
            const firstRow = (table) => {
                if (!table.rows || table.rows.length === 0) return null;
                let index = 0;
                let row = table.rows[0];
                while (index < 5 && index < table.rows.length) {
                    if ((!row.cells || row.cells.length <= 1) && table.rows.length > index + 1) {
                        index++;
                        row = table.rows[index];
                    } else break;
                }
                return row.cells && row.cells.length ? row : null;
            };
            const maxWidths = [];
            tables.forEach((table) => {
                const row = firstRow(table);
                if (!row) return;
                Array.from(row.cells).forEach((cell, j) => {
                    const width = cell.getBoundingClientRect().width;
                    if (!maxWidths[j] || maxWidths[j] < width) maxWidths[j] = width;
                });
            });
            const total = maxWidths.reduce((sum, width) => sum + width, 0);
            if (!total) return;
            tables.forEach((table) => {
                const row = firstRow(table);
                if (!row) return;
                Array.from(row.cells).forEach((cell, j) => { cell.style.width = (maxWidths[j] * 100 / total) + "%"; });
            });
        },

        downloadData: (data, filename, type) => moqui.saveBlob(filename, new root.Blob([data], { type })),

        // Save a blob as a file named name: through the host when one defines window.moquiDesktop with saveFile (an app
        // around the page, plans/archive/Mobile-Desktop.md), else a download link.
        saveBlob: (name, blob) => {
            const host = root.moquiDesktop;
            if (host && host.saveFile) return host.saveFile({ name, blob });
            const doc = root.document;
            const url = root.URL.createObjectURL(blob);
            const a = doc.createElement("a");
            a.href = url;
            a.download = name;
            doc.body.appendChild(a);
            a.click();
            setTimeout(() => { doc.body.removeChild(a); root.URL.revokeObjectURL(url); }, 0);
        },

        // A stand-in for the define of a module loader, as the Java client had: the last function or value is the module.
        define: (name, deps, callback) => {
            let cb = callback;
            if (!moqui.isString(name)) cb = deps === undefined ? name : deps;
            if (!moqui.isArray(cb) && !moqui.isFunction(cb)) return cb;
            return moqui.isFunction(cb) ? cb() : undefined;
        },

        // The component object a qjs response holds: an object expression, define(...), or statements that return one.
        evalComponentJs: (text) => {
            const source = String(text).trim().replace(/;\s*$/, "");
            try {
                return new Function("define", "return (" + source + "\n);")(moqui.define);
            } catch (err) {
                if (!(err instanceof SyntaxError)) throw err;
                return new Function("define", source)(moqui.define);
            }
        },

        // The parts of a component file: template, script and style. The script is the body of a function that assigns
        // module.exports, or says export default, or returns the object; define(...) is also understood. Style is added to the page once.
        parseVue: (text, styleSink) => {
            const part = (tag) => {
                const open = new RegExp("<" + tag + "(\\s[^>]*)?>", "i").exec(text);
                if (!open) return null;
                const start = open.index + open[0].length;
                const close = tag === "template" ? text.lastIndexOf("</template>") : text.toLowerCase().indexOf("</" + tag + ">", start);
                if (close < start) return null;
                return { attrs: open[1] || "", body: text.slice(start, close) };
            };
            const out = {};
            const template = part("template");
            if (template) out.template = template.body;
            const script = part("script");
            if (script && script.body.trim()) {
                let source = script.body.trim();
                source = source.replace(/^export\s+default\s+/, "return ").replace(/^define\s*\(/, "return define(");
                const define = moqui.define;
                const module = { exports: {} };
                const returned = new Function("module", "exports", "define", source)(module, module.exports, define);
                const exported = returned !== undefined ? returned : module.exports;
                if (moqui.isPlainObject(exported)) Object.assign(out, exported);
            }
            const style = part("style");
            if (style && style.body.trim() && styleSink) styleSink(style.body, /\bscoped\b/.test(style.attrs));
            return out;
        },

        // ---- notifications ----

        // A link a message or notification may follow, the spaces around it cut: a path, or an http, https, mailto or
        // tel URL; else null, never javascript:, data: or another scheme that runs script or carries a document
        // (SEC-CLU-06), nor a link with a control character anywhere, which each reader treats in its own way.
        followableLink: (link) => {
            const given = String(link == null ? "" : link), text = given.trim();
            if (!text || /[\u0000-\u001f\u007f-\u009f]/.test(given)) return null;
            const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(text);
            return !scheme || ["http", "https", "mailto", "tel"].includes(scheme[1].toLowerCase()) ? text : null;
        },

        // A desktop notification when the user allowed them (from the account menu's Notifications, js/WebrootPush.js), else the
        // fallback (the page toast). Permission is only asked from a user's click. A stored notification is tagged with its id,
        // as its Web Push is, so the browser shows it once when both arrive. An app around the page (window.moquiDesktop)
        // shows it as a native notification instead.
        notifyNotification: (jsonObj, fallback) => {
            if (!jsonObj) return;
            const Notification = root.Notification;
            const options = {};
            if (jsonObj.notificationMessageId) options.tag = jsonObj.notificationMessageId;
            else if (jsonObj.topic && jsonObj.topic.length) options.tag = jsonObj.topic;
            const host = root.moquiDesktop;
            if (host && host.notify) {
                host.notify({ title: jsonObj.title, link: jsonObj.link || null, tag: options.tag || null });
                if (moqui.webrootVue) moqui.webrootVue.addNotify(jsonObj.title, jsonObj.type);
                return;
            }
            const show = () => {
                const notif = new Notification(jsonObj.title, options);
                const link = moqui.followableLink(jsonObj.link);
                const open = () => root.open(link, "_blank", "noopener");
                // a guarded account is asked before another site, in the page (WebrootVue.qvt.js)
                if (link) notif.onclick = () => { if (moqui.askOutside) moqui.askOutside(link, open); else open(); };
                if (moqui.webrootVue) moqui.webrootVue.addNotify(jsonObj.title, jsonObj.type);
            };
            if (Notification && Notification.permission === "granted") show();
            else fallback(jsonObj);
        },

        // Overridden by WebrootVue.qvt.js with a Quasar notify.
        notifyGrowl: (jsonObj) => {
            if (!jsonObj) return;
            console.info((jsonObj.type || "info") + ": " + jsonObj.title);
        },

        // A WebSocket for the topics a page listens to. It connects when the first listener is registered, and
        // only when an endpoint is configured: the object is not made without one. onState(fn) calls fn("open") or
        // fn("closed") as the socket opens and closes (a chat store sends what waited, and reads what it missed); the
        // browser coming back online reopens a closed socket at once, with its tries counted again. send(message)
        // writes an object as JSON (the frames of m-coedit); while the socket is not open it waits, the last 200 of
        // them, and goes after the subscribe of the next open.
        NotificationClient: function (webSocketUrl) {
            this.displayEnable = true;
            this.webSocketUrl = webSocketUrl;
            this.topicListeners = {};
            this.stateListeners = [];
            this.sendQueue = [];
            this.tryReopenCount = 0;
            this.disableDisplay = () => { this.displayEnable = false; };
            this.enableDisplay = () => { this.displayEnable = true; };
            this.isOpen = () => !!this.webSocket && this.webSocket.readyState === SOCKET_OPEN;
            // Calls fn(state) for each change, "open" or "closed"; returns a function that removes it.
            this.onState = (fn) => {
                this.stateListeners.push(fn);
                return () => { const index = this.stateListeners.indexOf(fn); if (index >= 0) this.stateListeners.splice(index, 1); };
            };
            const tellState = (state) => this.stateListeners.slice().forEach((fn) => {
                try { fn(state, this); } catch (err) { console.error("notification state listener failed", err); }
            });
            this.initWebSocket = () => {
                const socket = moqui.openSocket(this.webSocketUrl);
                this.webSocket = socket;
                socket.onopen = () => {
                    this.tryReopenCount = 0;
                    socket.send("subscribe:" + Object.keys(this.topicListeners).join(","));
                    this.sendQueue.splice(0).forEach((text) => socket.send(text));
                    tellState("open");
                };
                socket.onmessage = (event) => {
                    let jsonObj;
                    try { jsonObj = JSON.parse(event.data); } catch (err) { return; }
                    // copies, so a listener that unregisters itself (or another) while called skips none
                    (this.topicListeners[jsonObj.topic] || []).slice().forEach((callback) => callback(jsonObj, this));
                    (this.topicListeners.ALL || []).slice().forEach((callback) => callback(jsonObj, this));
                };
                socket.onclose = () => {
                    // a socket replaced by a reopen is not the client's state
                    if (this.webSocket === socket) tellState("closed");
                    setTimeout(() => this.tryReopen(), 30 * 1000);
                };
                socket.onerror = (event) => { console.log(event); };
            };
            this.tryReopen = () => {
                const socket = this.webSocket;
                if ((!socket || socket.readyState === SOCKET_CLOSED || socket.readyState === SOCKET_CLOSING) && this.tryReopenCount < 6) {
                    this.tryReopenCount++;
                    this.initWebSocket();
                }
            };
            // a socket that was made and closed opens now, with its six tries again: the browser is back online, or the user is
            // back at the page (WebrootWatch.js)
            this.wake = () => {
                if (!this.webSocket) return;
                this.tryReopenCount = 0;
                this.tryReopen();
            };
            if (root.addEventListener) root.addEventListener("online", this.wake);
            // Another socket in place of the one there is, which is of a session that ended: the user signed in again on the page. The
            // listeners are told "closed" before the new one is made, as by a lost connection, so each of them starts anew with it.
            this.renew = () => {
                const socket = this.webSocket;
                if (!socket) return;
                const wasTold = socket.readyState === SOCKET_CLOSED;
                // nothing more is heard of it
                socket.onopen = socket.onmessage = socket.onclose = () => {};
                socket.close();
                this.tryReopenCount = 0;
                if (!wasTold) tellState("closed");
                // unless a listener had one made already
                if (this.webSocket === socket) this.initWebSocket();
            };
            this.displayNotify = (jsonObj) => {
                if (!this.displayEnable) return;
                if (jsonObj.title && jsonObj.showAlert === true) moqui.notifyNotification(jsonObj, moqui.notifyGrowl);
            };
            // Sends message as JSON text; true when it went now, false when it waits for the socket to open (the oldest
            // of more than 200 waiting is dropped). The first send without a socket opens one.
            this.send = (message) => {
                const text = JSON.stringify(message);
                if (this.isOpen()) { this.webSocket.send(text); return true; }
                this.sendQueue.push(text);
                if (this.sendQueue.length > 200) this.sendQueue.shift();
                if (!this.webSocket) this.initWebSocket();
                return false;
            };
            // Calls callback(message, client) for each message of the topic (ALL: every message); no callback is the
            // alert display. Returns a function that unregisters it, as unregisterListener(topic, callback) does.
            this.registerListener = (topic, callback) => {
                if (!this.webSocket) this.initWebSocket();
                const listener = callback || this.displayNotify;
                let list = this.topicListeners[topic];
                if (!list) {
                    list = [];
                    this.topicListeners[topic] = list;
                    if (this.webSocket.readyState === SOCKET_OPEN) this.webSocket.send("subscribe:" + topic);
                }
                if (list.indexOf(listener) < 0) list.push(listener);
                return () => this.unregisterListener(topic, listener);
            };
            // Removes a listener registerListener added (the same function; none is the alert display). With the topic's
            // last listener gone the socket stops asking for the topic. True when the listener was there.
            this.unregisterListener = (topic, callback) => {
                const listener = callback || this.displayNotify;
                const list = this.topicListeners[topic];
                const index = list ? list.indexOf(listener) : -1;
                if (index < 0) return false;
                list.splice(index, 1);
                if (!list.length) {
                    delete this.topicListeners[topic];
                    const socket = this.webSocket;
                    if (socket && socket.readyState === SOCKET_OPEN) socket.send("unsubscribe:" + topic);
                }
                return true;
            };
        },

        BasicWebSocketClient: function (webSocketUrl, onDataFunction) {
            this.webSocketUrl = webSocketUrl;
            this.onDataFunction = onDataFunction;
            this.tryReopenCount = 0;
            this.initWebSocket = () => {
                const socket = moqui.openSocket(this.webSocketUrl);
                this.webSocket = socket;
                socket.onopen = () => { this.tryReopenCount = 0; };
                socket.onmessage = (event) => { this.onDataFunction(event.data); };
                socket.onclose = () => { setTimeout(() => this.tryReopen(), 30 * 1000); };
                socket.onerror = (event) => { console.log(event); };
            };
            this.tryReopen = () => {
                const socket = this.webSocket;
                if ((!socket || socket.readyState === SOCKET_CLOSED || socket.readyState === SOCKET_CLOSING) && this.tryReopenCount < 6) {
                    this.tryReopenCount++;
                    this.initWebSocket();
                }
            };
            this.initWebSocket();
        },

        // ---- Work in a window of its own ----

        // Work that is finished in another window: a provider's sign-in (oauthPopup), a payment gateway's card page. Call it
        // in the click handler: the window opens at once, so a popup blocker lets it through, then start() (a promise of
        // {id, url, fields} or {message}) sends it on: to url, or with fields (a map) by a form's POST to url. The result
        // is the first of: what heard(data, id) makes of a message from this page's own origin and from that window, or of
        // the same on the BroadcastChannel (a page there can cut window.opener); what status(id, seen) answers that is not
        // null, asked every statusPollMs while the window is open, and at once when it closes; or ends.
        //   heard answers a result, null for a message that is not this work's, or what is true of the window: {seen:
        //     "shown"} (its page is there: only now can it be cut off or closed), {seen: "returned"} or {seen: "closed"}
        //     (it is done there), which status is then asked with, once.
        //   ends: the results of blocked(), failed(message), cancelled(id), closed(id) and timedOut(id).
        // A window whose page cuts it off from this one (Cross-Origin-Opener-Policy) reads as closed at once: closed within
        // cutOffMs of its opening it counts as cut off, onCutOff() is called, and it is waited for cutOffWaitMs at most.
        // Resolves with the result. The promise has show(), which brings the window to the front, close(), which closes it and
        // has status asked as when the user closed it, and cancel(), which closes it and resolves with ends.cancelled (as an
        // aborted signal does).
        // task: name (the window's), channel, start, heard, status, ends, onCutOff, waitsForPage (the page says when it is
        // shown; closed before that, it is waited for pageWaitMs), width, height, pollMs (the check of the window),
        // statusPollMs, closedWaitMs (how long status is asked once it closed), cutOffMs, cutOffWaitMs, signal, closes (the window
        // is closed when status ends the work, for a page that could go on working in it).
        windowTask: (task) => {
            const { start, heard, status, ends } = task;
            const width = task.width || 520, height = task.height || 680;
            const left = Math.max(0, Math.round((root.screenX || 0) + ((root.outerWidth || width) - width) / 2));
            const top = Math.max(0, Math.round((root.screenY || 0) + ((root.outerHeight || height) - height) / 2));
            const popup = root.open("", task.name, "popup=yes,width=" + width + ",height=" + height + ",left=" + left + ",top=" + top);
            const origin = root.location && root.location.origin;
            let cancel = () => {}, close = () => {};
            const promise = new Promise((resolve) => {
                let id = null, done = false, timer = null, channel = null, openedAt = 0, closedAt = 0, asking = false, askedAt = 0;
                let cutOff = false, shown = !task.waitsForPage, seen = null, over = false;
                const statusPollMs = task.statusPollMs ?? 2000;
                const closedWaitMs = task.closedWaitMs ?? 3000;
                const finish = (result, closeWindow) => {
                    if (done) return;
                    done = true;
                    if (timer) root.clearInterval(timer);
                    root.removeEventListener("message", onMessage);
                    if (channel) { try { channel.close(); } catch (err) { /* closed already */ } }
                    if (closeWindow && popup) { try { popup.close(); } catch (err) { /* gone */ } }
                    resolve(result);
                };
                const setCutOff = () => {
                    if (cutOff) return;
                    cutOff = true;
                    if (task.onCutOff) task.onCutOff();
                };
                const accept = (data) => {
                    const result = done || !id || !data ? null : heard(data, id);
                    if (!result) return;
                    if (!result.seen) { finish(result, false); return; }
                    if (result.seen === "shown") {
                        shown = true;
                        openedAt = Date.now();
                        // it read as closed before its page said that it is there
                        if (closedAt) setCutOff();
                        return;
                    }
                    ended(result.seen);
                };
                const ended = (how) => {
                    over = true;
                    seen = how;
                    check();
                };
                const onMessage = (event) => {
                    if (!origin || event.origin !== origin) return;
                    if (popup && event.source !== popup) return;
                    accept(event.data);
                };
                root.addEventListener("message", onMessage);
                if (typeof root.BroadcastChannel === "function") {
                    try {
                        channel = new root.BroadcastChannel(task.channel);
                        channel.onmessage = (event) => accept(event.data);
                    } catch (err) { channel = null; }
                }
                cancel = () => finish(ends.cancelled(id), true);
                close = () => {
                    if (!id || !popup) { cancel(); return; }
                    try { popup.close(); } catch (err) { /* cut off or gone */ }
                    ended("closed");
                };
                if (task.signal) task.signal.addEventListener("abort", cancel);
                if (!popup) {
                    finish(ends.blocked(), false);
                    return;
                }
                const check = () => {
                    if (done || asking) return;
                    let closed;
                    try { closed = popup.closed; } catch (err) { closed = true; }
                    const now = Date.now();
                    if ((closed || over) && !closedAt) {
                        closedAt = now;
                        // a window cut off from this page reads as closed at once; then only the status says when it ends
                        if (closed && !over && shown && now - openedAt < (task.cutOffMs ?? 2000)) setCutOff();
                    }
                    // before its page is there it may be closed or cut off: the page says which, or nothing does
                    const unsure = !shown && now - closedAt < (task.pageWaitMs ?? 3000);
                    if (closed && !over && !cutOff && !unsure) { over = true; seen = "closed"; }
                    // the status every statusPollMs while the work runs, at each check once the window closed
                    if (!over && askedAt && now - askedAt < statusPollMs) return;
                    if (!over && !askedAt && now - openedAt < statusPollMs) return;
                    asking = true;
                    askedAt = now;
                    const asked = seen;
                    // no answer that ends it (nothing yet, or the request failed): the waits
                    const waited = () => {
                        if (done) return;
                        if (over && Date.now() - closedAt > closedWaitMs) finish(ends.closed(id), false);
                        else if (cutOff && Date.now() - openedAt > (task.cutOffWaitMs ?? 180000)) finish(ends.timedOut(id), true);
                    };
                    Promise.resolve().then(() => status(id, asked)).then((answer) => {
                        asking = false;
                        if (done) return;
                        if (answer) { finish(answer, !!task.closes); return; }
                        if (seen === asked) seen = null;
                        waited();
                    }, () => { asking = false; waited(); });
                };
                Promise.resolve().then(start).then((started) => {
                    if (done) return;
                    const url = started && started.url ? String(started.url) : "";
                    if (!started || !started.id || !(started.fields || /^https?:\/\//i.test(url))) {
                        finish(ends.failed(started && started.message), true);
                        return;
                    }
                    id = String(started.id);
                    openedAt = Date.now();
                    if (started.fields) moqui.postForm(url, started.fields, task.name);
                    else popup.location.href = url;
                    timer = root.setInterval(check, task.pollMs || 1000);
                }).catch((err) => finish(ends.failed((err && err.message) || String(err)), true));
            });
            promise.cancel = () => cancel();
            promise.close = () => close();
            promise.show = () => { try { popup.focus(); } catch (err) { /* cut off or gone */ } };
            return promise;
        },
        // Sends fields (a map; an empty value is left out) to a page of this server with a form's POST, shown in the window named.
        postForm: (url, fields, windowName) => {
            const form = root.document.createElement("form");
            form.method = "post";
            form.action = url;
            form.target = windowName;
            form.hidden = true;
            for (const [name, value] of Object.entries(fields)) {
                if (value == null || value === "") continue;
                const input = root.document.createElement("input");
                input.type = "hidden";
                input.name = name;
                input.value = String(value);
                form.appendChild(input);
            }
            root.document.body.appendChild(form);
            form.submit();
            form.remove();
        },

        // A mail account's sign-in with Google or Microsoft in a popup (org.moqui.mail.EmailClientServices
        // start#OAuthSignIn, docs/interfaces/Mail-OAuth.md), a windowTask: start() is the app's request to
        // start#OAuthSignIn, a promise of {authUrl, signInId}, and status(signInId) its request to get#OAuthStatus: the
        // first answer that is not pending ends the wait. A window cut off from this page (Google's page does it) is waited
        // for cutOffWaitMs at most (3 minutes; maxWaitMs is the older name), then the result is cancelled with errorCode
        // timedOut and the window is closed. Resolves with {status: "success" | "error" | "cancelled", errorCode,
        // message, emailAccountId, emailAddress, expectedAddress, signInId}; no token ever reaches the page. options:
        // windowTask's width, height, pollMs, statusPollMs, closedWaitMs, cutOffMs, cutOffWaitMs, signal.
        oauthPopup: (start, status, options) => {
            const opts = options || {};
            const FIELDS = ["status", "errorCode", "message", "emailAccountId", "emailAddress", "expectedAddress", "signInId"];
            const pick = (data) => {
                const out = {};
                FIELDS.forEach((name) => { out[name] = data && data[name] != null && data[name] !== "" ? String(data[name]) : null; });
                if (!["success", "error", "cancelled"].includes(out.status)) out.status = "error";
                return out;
            };
            const failed = (message) => pick({ status: "error", errorCode: "startFailed", message: message || "The sign-in could not start." });
            return moqui.windowTask({
                width: opts.width, height: opts.height, pollMs: opts.pollMs, statusPollMs: opts.statusPollMs,
                closedWaitMs: opts.closedWaitMs, cutOffMs: opts.cutOffMs, signal: opts.signal,
                cutOffWaitMs: opts.cutOffWaitMs ?? opts.maxWaitMs,
                name: "moquiOAuth", channel: "moqui-email-oauth",
                start: () => Promise.resolve().then(start).then((started) => {
                    const url = started && started.authUrl ? String(started.authUrl) : "";
                    if (started && started.signInId && /^https?:\/\//i.test(url)) return { id: started.signInId, url };
                    return { message: started && (started.errors || started.message) };
                }),
                heard: (data, id) => (data.type === "moqui-email-oauth" && data.signInId === id ? pick(data) : null),
                status: (id) => Promise.resolve(status(id)).then((answer) =>
                    (answer && answer.status && answer.status !== "pending" ? pick(answer) : null)),
                ends: {
                    failed,
                    blocked: () => pick({ status: "error", errorCode: "popupBlocked", message: "The browser blocked the sign-in window. Allow pop-ups for this site and try again." }),
                    cancelled: (id) => pick({ status: "cancelled", errorCode: "cancelled", signInId: id }),
                    closed: (id) => pick({ status: "cancelled", errorCode: "closed", message: "The sign-in window was closed.", signInId: id }),
                    timedOut: (id) => pick({ status: "cancelled", errorCode: "timedOut", signInId: id,
                        message: "The sign-in window did not answer in time. If you finished signing in, check the account; else try again." })
                }
            });
        },

        // ---- source code ----

        // Source code shown with line numbers and highlight.js (m-code in WebrootVue.qvt.js, moqui-highlight.js on html pages): the
        // language of a file is the one given, else its name's extension, else plain text, never guessed. Pure helpers.
        code: {
            // file extensions (and whole names) to highlight.js languages
            extensions: {
                java: "java", groovy: "groovy", gradle: "groovy", gvy: "groovy", kt: "kotlin", kts: "kotlin",
                xml: "xml", xsd: "xml", xsl: "xml", xslt: "xml", html: "xml", htm: "xml", xhtml: "xml", svg: "xml", ftl: "xml", qvt: "xml", qvue: "xml", vue: "xml",
                js: "javascript", mjs: "javascript", cjs: "javascript", jsx: "javascript", ts: "typescript", mts: "typescript", tsx: "typescript",
                rs: "rust", py: "python", sql: "sql", yml: "yaml", yaml: "yaml", json: "json", md: "markdown", markdown: "markdown",
                css: "css", scss: "css", sh: "bash", bash: "bash", zsh: "bash", diff: "diff", patch: "diff", txt: "plaintext"
            },
            // the highlight.js language of a file name or path; plaintext when the extension is not known
            languageOf(fileName) {
                const name = String(fileName || "").split("/").pop().toLowerCase();
                if (!name) return "plaintext";
                if (name === "dockerfile" || name === "makefile") return "bash";
                const dot = name.lastIndexOf(".");
                return (dot >= 0 && moqui.code.extensions[name.slice(dot + 1)]) || "plaintext";
            },
            // "3,5-7" as the set of those line numbers
            parseLines(text) {
                const lines = new Set();
                String(text || "").split(",").forEach((part) => {
                    const match = /^\s*(\d+)\s*(?:-\s*(\d+)\s*)?$/.exec(part);
                    if (!match) return;
                    const from = Number(match[1]), to = match[2] ? Number(match[2]) : from;
                    for (let line = Math.min(from, to); line <= Math.max(from, to) && line - Math.min(from, to) < 100000; line++) lines.add(line);
                });
                return lines;
            },
            // highlighted HTML split into lines, each with its own spans: a span open at a line's end is closed there and opened again on the
            // next line, so a comment or string over several lines keeps its color on each
            splitLines(html) {
                const lines = [];
                const open = [];
                let current = "";
                const re = /(<span[^>]*>)|(<\/span>)|(\n)|([^<\n]+|<)/g;
                let match;
                while ((match = re.exec(String(html || ""))) !== null) {
                    if (match[1]) { open.push(match[1]); current += match[1]; }
                    else if (match[2]) { open.pop(); current += match[2]; }
                    else if (match[3]) { lines.push(current + "</span>".repeat(open.length)); current = open.join(""); }
                    else current += match[4];
                }
                lines.push(current + "</span>".repeat(open.length));
                return lines;
            },
            // plain lines, escaped
            plainLines(text) { return String(text === null || text === undefined ? "" : text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").split("\n"); },
            // text without the trailing newline a file ends with
            trimEnd(text) { return String(text === null || text === undefined ? "" : text).replace(/\r\n?/g, "\n").replace(/\n+$/, ""); }
        },

        // A map that keeps the most recently used entries. The end of the list is the least recently used.
        LruMap: function (limit) {
            this.limit = limit;
            this.valueMap = new Map();
            this.lruList = [];
            const used = (key) => {
                const index = this.lruList.indexOf(key);
                if (index >= 0) this.lruList.splice(index, 1);
                this.lruList.unshift(key);
            };
            this.put = (key, value) => {
                this.valueMap.set(key, value);
                used(key);
                while (this.lruList.length > this.limit) this.valueMap.delete(this.lruList.pop());
            };
            this.get = (key) => {
                const value = this.valueMap.get(key);
                if (value) used(key);
                return value;
            };
            this.remove = (key) => {
                this.valueMap.delete(key);
                const index = this.lruList.indexOf(key);
                if (index >= 0) this.lruList.splice(index, 1);
            };
            this.containsKey = (key) => !!this.valueMap.get(key);
        }
    });

    // such a comma is refused, and the user told, on every page with a number input. moqui-html.js does the same
    if (root.document && root.addEventListener) moqui.holdsComma = moqui.holdCommas(root.document, moqui.losesComma,
        () => moqui.t("Write the number without a comma, and with a point before its decimals, as in 1.5"),
        (message) => { if (moqui.notifyMessages) moqui.notifyMessages([{ type: "warning", message }]); });
    if (root.document && root.addEventListener && root.crypto) {
        moqui.sound = moqui.soundOf(root.BroadcastChannel ? new root.BroadcastChannel(moqui.scopedKey("moqui.sound")) : null);
        root.document.addEventListener("play", (event) => { if (event.target.dataset && event.target.dataset.sound) moqui.sound.watch(event.target); }, true);
    }
});
