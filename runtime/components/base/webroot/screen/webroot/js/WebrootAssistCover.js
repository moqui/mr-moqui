/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * What a page is made ready with before its picture is taken (docs/ai/Assist.md "Screenshots"):
 * window.moquiPicture = {ready, restore, frame, cover, hold, check, uncover, mark, unmark}. The one way for every picture: the server's browser
 * runs it in the page it draws (crates/moqui-host/src/browser_worker/screenshot.rs and picture.rs have it in the binary), and the
 * user's own browser for the Desktop app's window and a tab they share (js/WebrootAssistPicture.js).
 *
 * What may go to AI is told by the page's own reader (moqui.assist.page, js/WebrootAssistPage.js), as for the outline. The
 * picture is made the other way about: everything is hidden, and what was looked at and may be seen is shown again, each
 * element by a mark of its own. So what comes into the page after that is hidden too, and what cannot be told is not in the
 * picture. The place of what is left out is a block of one flat color.
 *
 * Secrets that the page shows as text, or in a field of another name, are told by the server's one rule for the outline
 * (moqui_llm::picture::secret_spans): cover and check answer with all the text that shows, the server says which parts of it
 * are secrets, hold covers the elements that have them, and that goes on until the rule finds nothing.
 *
 * mark is the same for the presenter's read of the page as text (crates/moqui-host/src/browser_worker/reading.rs): each element
 * to leave out gets a mark in place of a cover, for the moment of the read, and nothing changes to the eye.
 */
(() => {
    "use strict";
    if (window.moquiPicture) return;
    const root = window, doc = document;
    const SHOWN = "data-picture-shown";
    const POPUPS = ".q-dialog, .q-menu";
    const SKIPPED = ["SCRIPT", "STYLE", "TEMPLATE", "NOSCRIPT", "LINK", "META", "HEAD"];
    const OUTSIDE = "a part of the page's frame";
    const WAY = "data-picture-way";
    // the place of what is covered, in the text: as the rule writes it, so that the words around it do not come together
    const REDACTED = "[redacted]";
    // the elements with a secret the server found, and the text it was given: {text, parts: [{from, to, el}]}
    let secrets = new WeakSet(), given = { text: "", parts: [] };
    let style = null, layer = null;
    // how often the page was drawn in place when it was covered (page.redrawn): what may be seen of an element is told by what it showed
    let draws = 0;
    const drawsNow = () => (page() && page().draws) || 0;
    // the elements whose own style would show them all the same, with what it said
    let forced = [];
    // the part of the window the picture is of (frame), the whole window without one
    let part = null;

    const assist = () => (root.moqui && root.moqui.assist) || null;
    const page = () => (assist() && assist().page) || null;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const drawn = (el) => { const css = getComputedStyle(el); return css.display !== "none" && css.visibility === "visible" && Number(css.opacity) !== 0; };
    // the page's reader works on the page's own client, which an account with no Assist did not start it on
    const withVm = (then) => {
        const one = assist();
        const had = one.vm;
        if (!had) one.vm = root.moqui.webrootVue || null;
        try { return then(); } finally { if (!had) one.vm = had; }
    };

    // The page once its screen is loaded and nothing more comes for a moment: {path, title} or {problem}.
    const ready = async (ms) => {
        const until = Date.now() + ms;
        // the client's scripts are there at the page's load, and its root soon after
        const started = Math.min(until, Date.now() + 3000);
        while (Date.now() < (page() ? until : started) && !(page() && page().reader && (assist().vm || root.moqui.webrootVue))) await wait(50);
        // the sign-in page, an error page, another site: not the app's client
        if (!assist()) return { problem: "elsewhere" };
        if (!page() || !page().reader) return { problem: "noScript" };
        if (!assist().vm) assist().vm = root.moqui.webrootVue || null;
        const path = await page().ready(Math.max(0, until - Date.now()));
        if (!path) return { problem: "loading" };
        let before = "", still = 0;
        while (Date.now() < until && still < 4) {
            const now = [performance.getEntriesByType("resource").length, doc.getElementsByTagName("*").length, doc.documentElement.scrollHeight].join(" ");
            still = now === before && !Array.from(doc.images).some((img) => !img.complete && img.getClientRects().length) ? still + 1 : 0;
            before = now;
            await wait(120);
        }
        await Promise.race([doc.fonts.ready, wait(2000)]);
        finish();
        return { path, title: assist().vm.ScreenTitle || doc.title };
    };
    // charts and transitions at their end
    const finish = () => {
        const charts = root.Chart && root.Chart.instances ? Object.values(root.Chart.instances) : [];
        charts.forEach((chart) => { try { chart.update("none"); } catch (err) { /* drawn as it is */ } });
        doc.getAnimations().forEach((one) => { try { one.finish(); } catch (err) { /* one with no end */ } });
    };

    // The user's page as their tab said it was: the place of the page in the window, the open dialogs, what they typed and did
    // not save, how far it was scrolled. {fields: [names put back], missing: [words]}. Nothing is sent: only fields are set.
    const restore = async (view) => {
        const one = assist(), vm = one.vm;
        const fields = [], missing = [];
        const canvas = doc.getElementById("m-canvas");
        if (canvas && view.right > 0) {
            // where Assist or another panel stood beside the page, so that the page is as wide as the user's
            const own = root.innerWidth - canvas.getBoundingClientRect().right + parseFloat(getComputedStyle(canvas).paddingRight || "0");
            if (view.right > own + 1) canvas.style.setProperty("padding-right", (view.right - own) + "px", "important");
        }
        for (const id of view.dialogs || []) {
            const found = vm.activeContainers && vm.activeContainers[id];
            if (found && found.show) { found.show(); await wait(400); }
            if (!one.openDialogs().includes(id)) missing.push("the open dialog " + id);
        }
        if ((view.dialogs || []).length) await ready(4000);
        // each form once, and one limit for all of them: a form this render does not have is not waited for field by field
        const until = Date.now() + 3000;
        for (const form of view.forms || []) {
            const names = form.dirty || [];
            const place = (field) => one.follow.locate({ domId: form.domId, form: form.domId, field }, one.gatherForms(), one.secretFields());
            while (names.length && place(names[0]).reason === "none" && Date.now() < until) await wait(100);
            for (const name of names) {
                const found = place(name);
                if (!found.ok || !(name in (found.form.vm.fields || {}))) { missing.push("the field " + name); continue; }
                const value = form.values[name], now = found.form.vm.fields[name];
                // what the page fills in by itself (a drop-down's first option) is none of the user's input
                if (one.valueText(now) === value) continue;
                found.form.vm.fields[name] = Array.isArray(now) ? (value === "" ? [] : String(value).split(",")) : typeof now === "boolean" ? value === "true" : value;
                fields.push(name);
            }
        }
        await wait(150);
        if (view.scroll > 0) { root.scrollTo({ top: view.scroll, behavior: "instant" }); await wait(150); }
        finish();
        return { fields, missing };
    };

    // ---- what may be seen ----

    const controlsOf = (el) => (el.matches(".q-field") ? Array.from(el.querySelectorAll("input, textarea, select")) : /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) ? [el] : []);
    const isSecret = (el) => controlsOf(el).some((one) => page().secret(one, page().nameOf(one, "textbox")));
    // All elements of a shadow root, those of the roots in it too. The browser's session opens every root (session.rs).
    const inRoot = (host) => (host.shadowRoot ? Array.from(host.shadowRoot.querySelectorAll("*")).flatMap((el) => [el].concat(inRoot(el))) : []);
    // one whose own root cannot be looked into
    const sealed = (el) => el.tagName.includes("-") && !el.shadowRoot && !!root.customElements && !!root.customElements.get(el.tagName.toLowerCase());
    const isPopup = (el) => el.matches(POPUPS);
    // What is shown and what is not: {shown: Set, closed: [{el, why, popup}], none, screens}. loose is the presenter's: the page's
    // frame may be seen too, as its text is read.
    const plan = (loose) => withVm(() => {
        const reader = page().reader();
        const areas = new Map(page().areas().map((area) => [area.el, area]));
        const shown = new Set(), closed = [];
        const screens = new Set();
        let none = "";
        const why = (left) => (left && !(loose && left === OUTSIDE) ? left : "");
        const visit = (el, open, popup) => {
            if (SKIPPED.includes(el.tagName) || el === layer) return false;
            const area = areas.get(el);
            let left = "";
            if (isPopup(el)) popup = el;
            if (area) {
                left = why(area.left);
                open = !left;
                if (open) area.screens.forEach((path) => screens.add(path));
                else if (el.id === "m-canvas" && !area.popup) none = none || left;
            } else if (isPopup(el)) {
                // one that holds an area of the page is only the way to it; Assist's own and one not drawn is neither
                open = loose && !reader.why(el);
                if (!open && !Array.from(areas.keys()).some((one) => one !== el && el.contains(one))) left = "a dialog or a menu that is not the page's";
            } else left = page().closed(el);
            if (!left && open) {
                // a field with its label, its value and what was chosen in it
                if (isSecret(el)) left = "a secret field";
                else if (secrets.has(el)) left = "a secret in the text";
                // the covers do not reach into a shadow root, so its host goes whole
                else if (sealed(el) || inRoot(el).some((one) => page().closed(one) || isSecret(one) || sealed(one))) left = "a part of the page, kept from AI";
                if (left && el.id === "m-canvas") none = none || left;
            }
            if (left) {
                if (el.getAttribute("data-ai-opt-out") === "screen" && !popup && !reader.known.containers.some((one) => one.els.some((at) => at.contains(el)))) none = none || left;
                closed.push({ el, why: left, popup });
                return true;
            }
            if (open) shown.add(el);
            Array.from(el.children).forEach((child) => visit(child, open, popup));
            // on the way to what is shown: its own background, when it has no text of its own
            if (!open && Array.from(el.children).some((child) => shown.has(child)) &&
                !Array.from(el.childNodes).some((node) => node.nodeType === 3 && node.data.trim())) shown.add(el);
            return false;
        };
        visit(doc.documentElement, !!loose, null);
        // a copy of a shape that is not shown shows it all the same
        Array.from(doc.querySelectorAll("use")).filter((el) => shown.has(el)).forEach((el) => {
            const of = doc.getElementById(String(el.getAttribute("href") || el.getAttribute("xlink:href") || "").replace(/^#/, ""));
            if (!of || [of].concat(Array.from(of.querySelectorAll("*"))).every((one) => shown.has(one))) return;
            shown.delete(el);
            closed.push({ el, why: "a part of the page, kept from AI", popup: null });
        });
        return { shown, closed, none, screens: Array.from(screens) };
    });

    // The text that shows, a line for each block and each field's value, and which element each piece is of. What is covered is
    // in it as REDACTED. all: a select's options that are not chosen too, which a read has and the eye does not.
    const gather = (found, all) => {
        const closed = new Set(found.closed.map((one) => one.el));
        const parts = [];
        let text = "";
        const add = (piece, el) => { if (piece) { parts.push({ from: text.length, to: text.length + piece.length, el }); text += piece; } };
        const line = () => { if (text && !text.endsWith("\n")) text += "\n"; };
        const alone = (piece, el) => { line(); add(piece, el); line(); };
        // owner: the host of a shadow root, which is covered whole for what is in it
        const visit = (el, owner) => {
            if (SKIPPED.includes(el.tagName) || el === layer || el.tagName === "OPTION") return;
            // an icon's text is the name of its drawing, which the eye does not see between a name and its value
            if (el.classList.contains("q-icon")) return;
            if (closed.has(el)) { text += REDACTED; return; }
            const css = getComputedStyle(el);
            if (css.display === "none") return;
            const own = owner || el, may = (owner || found.shown.has(el)) && css.visibility === "visible";
            const block = !/^(inline|contents)/.test(css.display);
            if (block) line();
            const drawnText = (which) => {
                const content = getComputedStyle(el, which).content;
                if (may && content && content !== "none" && content !== "normal" && /[A-Za-z0-9]/.test(content)) add(content.replace(/^"|"$/g, ""), own);
            };
            drawnText("::before");
            if (may && el.tagName === "SELECT") alone(Array.from((all ? el.options : el.selectedOptions) || []).map((option) => option.textContent).join(", "), own.closest(".q-field") || own);
            else if (may && /^(INPUT|TEXTAREA)$/.test(el.tagName)) {
                if (!/^(checkbox|radio|hidden|range|color|file)$/.test(el.type)) alone(String(el.value || el.getAttribute("placeholder") || ""), own.closest(".q-field") || own);
            // what a picture or a chart says of itself, which the outline reads
            } else if (may && /^(CANVAS|IMG)$/i.test(el.tagName)) alone(String(el.getAttribute("aria-label") || el.getAttribute("alt") || ""), own);
            if (el.tagName === "BR") line();
            if (el.tagName !== "TEXTAREA") {
                const kids = el.shadowRoot ? Array.from(el.shadowRoot.childNodes) : [];
                kids.forEach((node) => { if (node.nodeType === 1) visit(node, own); else if (node.nodeType === 3 && may) add(node.data, own); });
                Array.from(el.childNodes).forEach((node) => { if (node.nodeType === 1) visit(node, owner); else if (node.nodeType === 3 && may) add(node.data, own); });
            }
            drawnText("::after");
            if (block) line();
        };
        visit(doc.body, null);
        return { text, parts };
    };
    // What the server found in the text it was given, [[from, to]]: the elements with those pieces are covered from now on.
    // False when there is none for one of them.
    const hold = (spans) => spans.every(([from, to]) => {
        const held = given.parts.filter((part) => part.from < to && part.to > from);
        held.forEach((part) => secrets.add(part.el));
        return held.length > 0;
    });

    // ---- the marks of a read ----

    const KEPT = "data-picture-kept";
    // A page of this server without the app's client (a status page, a site's own): what is marked in its HTML, and its fields for
    // a password, a code or a card.
    const plain = () => {
        const shown = new Set(), closed = [];
        let none = "";
        const visit = (el) => {
            if (SKIPPED.includes(el.tagName)) return;
            const off = el.getAttribute("data-ai-opt-out"), field = el.getAttribute("data-ai-field");
            if (off === "screen") none = none || "this screen, kept from AI";
            const fills = String(el.getAttribute("autocomplete") || "").toLowerCase();
            const why = field ? "field " + field + ", kept from AI" : off !== null || field !== null ? "a part of the page, kept from AI" :
                el.tagName === "INPUT" && (el.type === "password" || /password|one-time-code|\bcc-/.test(fills)) ? "a secret field" :
                secrets.has(el) ? "a secret in the text" : "";
            if (why) { closed.push({ el, why, popup: null }); return; }
            shown.add(el);
            Array.from(el.children).concat(el.shadowRoot ? Array.from(el.shadowRoot.children) : []).forEach(visit);
        };
        visit(doc.documentElement);
        return { shown, closed, none };
    };
    // Each element that may not be read marked with its number in why: {why: [words], none, text}. It throws when that cannot be
    // told: on a page of the app whose client did not come within ms.
    const mark = async (ms) => {
        unmark();
        const until = Date.now() + ms;
        const app = () => !!assist() || !!doc.getElementById("apps-root");
        const told = () => page() && page().reader && (assist().vm || root.moqui.webrootVue);
        while (app() && !told()) {
            if (Date.now() >= until) throw new Error("the page's reader did not start");
            await wait(50);
        }
        const found = app() ? plan(true) : plain();
        if (found.none) return { none: found.none };
        found.closed.forEach((one, index) => one.el.setAttribute(KEPT, String(index)));
        return { why: found.closed.map((one) => one.why), none: "", text: read(found, true).text };
    };
    const unmark = () => doc.querySelectorAll("[" + KEPT + "]").forEach((el) => el.removeAttribute(KEPT));

    // ---- the covers ----

    const meet = (one, other) => ({ left: Math.max(one.left, other.left), top: Math.max(one.top, other.top), right: Math.min(one.right, other.right), bottom: Math.min(one.bottom, other.bottom) });
    // where an element is drawn: that of what is in it for one with no box of its own
    const boxes = (el) => {
        if (getComputedStyle(el).display === "contents") {
            const texts = Array.from(el.childNodes).filter((node) => node.nodeType === 3 && node.data.trim()).flatMap((node) => {
                const range = doc.createRange();
                range.selectNodeContents(node);
                return Array.from(range.getClientRects());
            });
            return texts.concat(Array.from(el.children).flatMap(boxes));
        }
        const rect = el.getBoundingClientRect();
        return rect.width > 1 && rect.height > 1 ? [rect] : [];
    };
    const within = (el) => {
        let area = { left: 0, top: -root.scrollY, right: root.innerWidth, bottom: doc.documentElement.scrollHeight - root.scrollY };
        for (let at = el.parentElement; at && at !== doc.body; at = at.parentElement) {
            const css = getComputedStyle(at);
            if (css.display !== "contents" && /auto|scroll|hidden|clip/.test(css.overflowX + css.overflowY)) area = meet(area, at.getBoundingClientRect());
        }
        return area;
    };
    const block = (closed, color) => boxes(closed.el).map((rect) => meet(rect, within(closed.el))).filter((rect) => rect.right - rect.left > 1 && rect.bottom - rect.top > 1).map((rect) => {
        const el = doc.createElement("div");
        el.setAttribute(SHOWN, "");
        el.style.cssText = "position:absolute;pointer-events:none;border-radius:3px;background:" + color + ";left:" + (rect.left + root.scrollX) + "px;top:" + (rect.top + root.scrollY) +
            "px;width:" + (rect.right - rect.left) + "px;height:" + (rect.bottom - rect.top) + "px;z-index:" + (closed.popup ? 2147483000 : 5000);
        return el;
    });
    const sheet = () => {
        const el = doc.createElement("style");
        // what is in a hidden element may say for itself that it is visible (what ::before and ::after draw, a shadow root), so it is
        // clear too, but for those that hold something shown
        el.textContent = "html:not([" + SHOWN + "]), html *:not([" + SHOWN + "]) { visibility: hidden !important; }\n" +
            "html *:not([" + SHOWN + "]):not([" + WAY + "]) { opacity: 0 !important; }\n" +
            "html *:not([" + SHOWN + "])::before, html *:not([" + SHOWN + "])::after { visibility: hidden !important; }\n" +
            "*, *::before, *::after { transition: none !important; caret-color: transparent !important; }";
        return el;
    };
    const uncover = () => { secrets = new WeakSet(); bare(); };
    const bare = () => {
        if (style) style.remove();
        if (layer) layer.remove();
        style = layer = null;
        forced.forEach(([el, value, priority]) => el.style.setProperty("visibility", value, priority));
        forced = [];
        doc.querySelectorAll("[" + SHOWN + "], [" + WAY + "]").forEach((el) => { el.removeAttribute(SHOWN); el.removeAttribute(WAY); });
    };
    const inPart = (rect) => !part || (rect.right > part.x && rect.left < part.x + part.width && rect.bottom > part.y && rect.top < part.y + part.height);
    const summary = (found) => ({
        // said to the model: what its gray blocks are, without the frame
        left: Array.from(new Set(found.closed.filter((one) => one.why !== OUTSIDE && one.why !== "Assist" && boxes(one.el).some(inPart)).map((one) => one.why))).slice(0, 20),
        screens: found.screens, none: found.none, path: page().screen ? withVm(() => page().screen()) : ""
    });
    // Everything hidden but what may be seen, and {left, screens, none, path, text}. With loose and nothing to hide the page is left as
    // it is, since people watch it.
    // With all it has its covers even so: for a page that may draw more than was looked at while its picture is taken.
    const cover = (loose, all) => {
        bare();
        draws = drawsNow();
        const found = plan(loose);
        if (found.none) return summary(found);
        if (all || !(loose && !found.closed.length)) {
            found.shown.forEach((el) => {
                el.setAttribute(SHOWN, "");
                for (let at = el.parentElement; at && !found.shown.has(at) && !at.hasAttribute(WAY); at = at.parentElement) at.setAttribute(WAY, "");
            });
            style = sheet();
            layer = doc.createElement("div");
            layer.setAttribute(SHOWN, "");
            layer.setAttribute("data-picture-layer", "");
            const color = doc.body.classList.contains("body--dark") ? "#4a4f57" : "#c7ccd4";
            found.closed.filter((one) => one.why !== OUTSIDE).forEach((one) => block(one, color).forEach((el) => layer.appendChild(el)));
            doc.head.appendChild(style);
            doc.body.appendChild(layer);
            seen(found).filter((el) => !el.hasAttribute(SHOWN) && el.style).forEach((el) => {
                forced.push([el, el.style.getPropertyValue("visibility"), el.style.getPropertyPriority("visibility")]);
                el.style.setProperty("visibility", "hidden", "important");
            });
        }
        return Object.assign(summary(found), proof(found), read(found));
    };
    const read = (found, all) => { given = gather(found, all); return { text: given.text }; };
    // {ok}: whether nothing shows that may not, each element that may not be seen being hidden as the browser computes it; else
    // what is wrong, for the server's log.
    const proof = (found) => {
        if (!style) return found.closed.length ? { ok: false, wrong: "what came to be kept" } : { ok: true };
        if (!style.isConnected || !layer.isConnected) return { ok: false, wrong: "the covers are gone" };
        const el = seen(found)[0];
        return el ? { ok: false, wrong: "shown: " + el.tagName + " " + el.id + " " + el.className } : { ok: true };
    };
    // the elements that show and may not
    const seen = (found) => Array.from(doc.querySelectorAll("body, body *")).filter((el) => el !== layer && !layer.contains(el) && !SKIPPED.includes(el.tagName) &&
        (el.hasAttribute(SHOWN) ? !found.shown.has(el) : getComputedStyle(el).visibility === "visible"));
    // Asked again after the picture: {ok} false when the page changed to what it may not show.
    const check = (loose) => {
        const found = plan(loose);
        const told = found.none ? { ok: false } : drawsNow() !== draws ? { ok: false, wrong: "drawn again in place" } : proof(found);
        return Object.assign(summary(found), found.none ? told : Object.assign(told, read(found)));
    };

    // ---- what is in the picture ----

    // The part of the window that holds what is shown, {x, y, width, height}; with target (page.placeOf) that element, brought
    // into the window, and found false when it is not on this page.
    const frame = async (target, whole) => {
        const framed = await framing(target, whole);
        part = framed.clip;
        return framed;
    };
    const framing = async (target, whole) => {
        const all = { x: 0, y: 0, width: root.innerWidth, height: root.innerHeight };
        const box = (rect, pad) => {
            const at = meet({ left: rect.left - pad, top: rect.top - pad, right: rect.right + pad, bottom: rect.bottom + pad }, { left: 0, top: 0, right: root.innerWidth, bottom: root.innerHeight });
            return at.right - at.left > 8 && at.bottom - at.top > 8 ? { x: at.left, y: at.top, width: at.right - at.left, height: at.bottom - at.top } : null;
        };
        if (target) {
            const el = withVm(() => page().elementAt(target));
            if (el) {
                const field = el.closest(".q-field") || el;
                field.scrollIntoView({ block: field.getBoundingClientRect().height > root.innerHeight * 0.8 ? "start" : "center", behavior: "instant" });
                await wait(200);
                finish();
                return { clip: box(field.getBoundingClientRect(), 16) || all, found: true };
            }
        }
        const areas = withVm(() => page().areas()).filter((area) => !area.left);
        if (areas.some((area) => area.popup)) return { clip: all, found: !target };
        const rects = areas.filter((area) => drawn(area.el)).map((area) => {
            const rect = area.el.getBoundingClientRect(), css = getComputedStyle(area.el);
            return { left: rect.left + parseFloat(css.paddingLeft), top: Math.max(0, rect.top) + parseFloat(css.paddingTop),
                right: rect.right - parseFloat(css.paddingRight), bottom: rect.bottom };
        });
        if (!rects.length) return { clip: all, found: !target };
        const union = rects.reduce((one, other) => ({ left: Math.min(one.left, other.left), top: Math.min(one.top, other.top), right: Math.max(one.right, other.right), bottom: Math.max(one.bottom, other.bottom) }));
        const clip = box(union, 0) || all;
        // whole: down to where the page ends, not where the window does
        if (whole) clip.height = Math.max(clip.height, Math.min(union.bottom, doc.documentElement.scrollHeight - root.scrollY) - clip.y);
        return { clip, found: !target };
    };

    // Light or dark, whatever the user chose: for pictures of one page in both. Nothing is kept of it.
    const paint = async (dark) => {
        const vm = root.moqui.webrootVue || (assist() && assist().vm);
        if (vm && vm.$q && vm.$q.dark) vm.$q.dark.set(!!dark);
        await wait(200);
        finish();
    };

    root.moquiPicture = { ready, restore, paint, frame, cover, hold, check, uncover, mark, unmark };
})();
