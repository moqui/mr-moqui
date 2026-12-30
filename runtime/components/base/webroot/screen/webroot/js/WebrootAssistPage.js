/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * moqui.assist.page: the user's page for the agent's `page` tool (docs/ai/Assist.md "The user's page").
 *
 *   - outline: the page as text, one indented line for each element that matters, in the format of the presenter's browser
 *     (crates/moqui-host/src/browser_worker/axtree.rs): [e<id>] role "name" value="…" states, with a * before what is in the
 *     window now. The open dialogs and menus come first, then what Assist may reach of the page (the root's assistReach).
 *     Over its budget the parts are cut evenly, each with how many lines it has more, to be read by its ref.
 *   - refs: an element keeps its number while it stays in the page; an element drawn again has another, and the old one
 *     answers "gone", also when the page was drawn in place and the element is the same. The numbers go on after a reload, so an
 *     old ref never names another element, nor what is another record's by now.
 *   - never read, only named as left out: Assist and terminals (data-assist-self), what is opted out of AI
 *     (data-ai-opt-out: confidential text, encrypted rooms, vaults, a secret shown once), the vault screens, secret fields, and
 *     frames. What the page does not show is not read either. The rule is that what cannot be told is left out: a dialog or a
 *     menu whose owner is not found, a part of the page whose screen is not known, a page that still loads.
 *   - point: a pointer that moves to an element, a ring around it and a few words, gone with the user's own click, key
 *     or scroll, or after a while.
 *   - pictures of the page are in js/WebrootAssistPicture.js.
 *   - acts in the page (click, type, select, check, scroll) are in js/WebrootAssistAct.js.
 *   - answer: what the server asked of this tab (page.request, crates/moqui-llm/src/tools/page.rs), by POST /assist/page.
 *
 * Loaded after WebrootAssist.js (qapps.xml); without it the tool is not offered (pageView).
 */
(function (root) {
    "use strict";
    const moqui = root.moqui = root.moqui || {};
    const assist = moqui.assist = moqui.assist || {};
    // the version of what this tab answers, sent with each turn (pageView): 1 reads, points and goes
    const page = assist.page = { version: 1 };
    // (reader, near the end, is the one answer to "may this go to AI": the outline, the page state of a turn and the fills ask it)
    const T = (text) => (moqui.l10n && typeof moqui.l10n.localize === "function" ? moqui.l10n.localize(String(text)) : String(text));

    const MAX_CHARS = 12000;
    // the longest name or text of a line, of a row's line, and of a line in a part read by its ref
    const MAX_NAME = 200, MAX_ROW = 400, MAX_LONG = 2000;
    const MAX_DEPTH = 24;
    // the most elements looked at for one outline
    const MAX_ELEMENTS = 20000;
    const REF_KEY = "moqui.assist.pageRef";

    const SELF = "[data-assist-self]";
    // Assist's and the terminals' own menus and dialogs, which Quasar puts at the end of the body
    const OWN = '.m-assist-popup, #m-palette, #m-keys-help, ' + SELF;
    const OWN_PARTS = '[id^="m-assist"], [data-assist-action], [data-assist-mode], [class*="m-term-"], #m-palette, #m-keys-help, ' + SELF;
    // the most children of one element that are looked at, beside those in the window: the rest of a long table is counted
    const MAX_CHILDREN = 300;
    const FIRST_CHILDREN = 150;
    // what is drawn as a card: a part of its own, with the card's title for its name
    const CARD = ".q-card, .m-board-card, .m-record-card";
    const SKIPPED_TAGS = ["SCRIPT", "STYLE", "TEMPLATE", "NOSCRIPT", "LINK", "META", "HEAD", "SOURCE", "TRACK", "WBR", "PARAM", "DATALIST"];
    // what Quasar puts at the end of the body, or at the end of the dialog it was opened in, away from where it was made
    const POPUPS = ".q-dialog, .q-menu";
    const FRAMES = ["IFRAME", "FRAME", "OBJECT", "EMBED", "PORTAL", "FENCEDFRAME"];
    // what a person works: shown in a row or an item whose own line has its text
    const CONTROLS = ["link", "button", "checkbox", "radio", "switch", "textbox", "searchbox", "combobox", "spinbutton", "slider", "tab", "menuitem",
        "menuitemcheckbox", "menuitemradio", "option", "treeitem"];
    // named by their text
    const NAMED_BY_TEXT = ["link", "button", "heading", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "checkbox", "radio", "switch",
        "treeitem", "tooltip", "row", "listitem", "columnheader", "rowheader", "cell", "gridcell", "caption"];
    const FIELDS = ["textbox", "searchbox", "combobox", "spinbutton", "slider"];
    // only its children: an element with no meaning of its own
    const LIFTED = ["none", "presentation", "generic", "paragraph", "rowgroup", "term", "definition", "strong", "emphasis", "code", "time", "document", "application",
        "status", "log", "timer"];
    const TAG_ROLES = { A: "link", BUTTON: "button", SUMMARY: "button", TEXTAREA: "textbox", NAV: "navigation", MAIN: "main", ASIDE: "complementary", TABLE: "table",
        TR: "row", TH: "columnheader", TD: "cell", UL: "list", OL: "list", LI: "listitem", DIALOG: "dialog", FIELDSET: "group", FIGURE: "figure", PROGRESS: "progressbar",
        METER: "meter", OPTION: "option", ARTICLE: "article", H1: "heading", H2: "heading", H3: "heading", H4: "heading", H5: "heading", H6: "heading",
        VIDEO: "video", AUDIO: "audio" };
    const INPUT_ROLES = { checkbox: "checkbox", radio: "radio", number: "spinbutton", range: "slider", button: "button", submit: "button", reset: "button", image: "button",
        search: "searchbox" };
    const SECRET_AUTOCOMPLETE = ["current-password", "new-password", "one-time-code", "cc-number", "cc-csc", "cc-exp", "webauthn"];
    const SECRET_PARTS = ["passwd", "passcode", "cardnumber", "securitycode", "pairingcode", "recoverycode", "singleusecode", "onetimecode"];
    const SECRET_WORDS = /^(otp|totp|cvv\d?|cvc\d?|pin)$/;
    // a field named code is mostly an ordinary one; in these forms (the account's authenticators, a password's change) it is typed
    // from an authenticator or a message
    const CODE_FORMS = /(AuthcFactor|ChangePassword|SecondFactor|ReAuth)/i;

    // ---- refs ----

    const numbers = new WeakMap();
    const elements = new Map();
    let last = 0;
    const store = () => { try { return root.sessionStorage || null; } catch (err) { return null; } };
    // the number after which this page's begin: past any that a page before a reload gave
    const begin = () => {
        if (last) return;
        try { last = Number(store() && store().getItem(REF_KEY)) || 0; } catch (err) { last = 0; }
    };
    const keepLast = () => { try { if (store()) store().setItem(REF_KEY, String(last)); } catch (err) { /* the numbers begin again after a reload */ } };
    const refOf = (el) => {
        let id = numbers.get(el);
        if (!id) {
            begin();
            id = ++last;
            numbers.set(el, id);
            elements.set(id, new root.WeakRef(el));
        }
        return "e" + id;
    };
    // the element of a ref while it is in the page, else null
    page.elementOf = (ref) => {
        const match = /^\[?e(\d+)\]?$/.exec(String(ref || "").trim());
        const held = match ? elements.get(Number(match[1])) : null;
        const el = held ? held.deref() : null;
        return el && el.isConnected ? el : null;
    };
    // A part of the page was drawn in place (WebrootVue.qvt.js, inPlace.put): its elements, and those of the open dialogs and menus, which may be
    // of it, are the same and may show another record. All that is held here by an element or a form goes, as if they had been made again: the
    // numbers, the pointer and its rings, the marks on fields and buttons, and what Assist filled in, which counts as the user's then.
    page.draws = 0;
    page.redrawn = (part) => {
        const of = (el) => !!el && !!((part && part.contains && part.contains(el)) || (el.closest && el.closest(POPUPS)));
        page.draws++;
        elements.forEach((held, id) => {
            const el = held.deref();
            if (!of(el)) return;
            elements.delete(id);
            numbers.delete(el);
        });
        fills.forEach((put, form) => { if (of(form.$el)) fills.delete(form); });
        docOf().querySelectorAll(TOUCHED.map((name) => "[" + name + "]").join(", ")).forEach((el) => { if (of(el)) TOUCHED.forEach((name) => el.removeAttribute(name)); });
        marks.list.filter((mark) => of(mark.el)).forEach((mark) => page.unmark(mark.el));
        if (marks.layer && !marks.list.length) page.clear();
        // the pointer goes to what is still marked
        else if (marks.layer && !marks.list.includes(marks.at)) { marks.at = marks.list[marks.list.length - 1]; Object.assign(marks.at, { key: "", was: "" }); }
    };
    const prune = () => elements.forEach((held, id) => { const el = held.deref(); if (!el || !el.isConnected) { elements.delete(id); if (el) numbers.delete(el); } });

    // ---- what is out of reach ----

    const oneLine = (text) => String(text || "").replace(/\s+/g, " ").trim();
    const clip = (text, max) => {
        const line = oneLine(text);
        return (line.length > max ? line.slice(0, max).trimEnd() + "…" : line).replace(/"/g, '\\"');
    };
    // the elements of parts whose screen is not known, as the last outline found them (screensIn)
    let unknown = new WeakSet();
    const UNKNOWN = "a part whose screen is not known";
    // Why an element and all in it is never read, in words for its place; "" for one that may be.
    page.closed = (el) => {
        if (unknown.has(el)) return UNKNOWN;
        const self = el.getAttribute("data-assist-self");
        if (self !== null) return self === "terminal" ? "a terminal" : "Assist";
        const off = el.getAttribute("data-ai-opt-out");
        if (off !== null || el.hasAttribute("data-ai-field")) {
            const field = el.getAttribute("data-ai-field");
            return (field ? "field " + oneLine(field) : off === "screen" ? "this screen" : "a part of the page") + ", kept from AI";
        }
        if (FRAMES.indexOf(el.tagName) >= 0) return "a frame" + (oneLine(el.getAttribute("title")) ? " \"" + clip(el.getAttribute("title"), 80) + '"' : "");
        return "";
    };
    // what an element is in, also out of a shadow root
    const outer = (el) => el.parentElement || (el.getRootNode && el.getRootNode().host) || null;
    const holds = (area, el) => { for (let at = el; at; at = outer(at)) if (at === area) return true; return false; };
    // the same of an element by what it is in
    const closedIn = (el) => {
        for (let at = el; at; at = outer(at)) {
            const why = page.closed(at);
            if (why) return why;
        }
        return "";
    };
    // Whether a field's value never leaves the browser: a password, a code or a card by its type, what it is filled with or
    // how it is drawn, or a secret by its name or its label.
    page.secret = (el, label) => {
        if (String(el.type || "").toLowerCase() === "password") return true;
        const fills = String(el.getAttribute("autocomplete") || "").toLowerCase().split(/\s+/);
        if (fills.some((token) => SECRET_AUTOCOMPLETE.indexOf(token) >= 0)) return true;
        const drawn = root.getComputedStyle(el).webkitTextSecurity;
        if (drawn && drawn !== "none") return true;
        if (el.getAttribute("name") === "code") {
            const form = el.closest("form");
            if (CODE_FORMS.test([el.id, form && form.id, form && form.getAttribute("name")].join(" ")) || /authenticat|single.use|one.time|verification/i.test(label || page.nameOf(el, "textbox"))) return true;
        }
        const secrets = assist.secretFields ? assist.secretFields() : null;
        return [el.getAttribute("name"), el.id, el.getAttribute("data-field"), label].some((name) => {
            const words = String(name || "").replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase().split(/[^a-z0-9]+/).filter((word) => word);
            const plain = words.join("");
            return !!plain && (assist.isSecret(plain, secrets) || words.some((word) => SECRET_WORDS.test(word)) || SECRET_PARTS.some((part) => plain.indexOf(part) >= 0));
        });
    };

    // ---- what is shown ----

    // Whether an element is drawn: 2 it and its text, 1 only what is in it (visibility, which a child may set again), 0 nothing.
    const drawn = (el, style) => {
        if (style.display === "none" || Number(style.opacity) === 0) return 0;
        if (style.display !== "contents" && typeof el.checkVisibility === "function" && !el.checkVisibility()) return 0;
        return style.visibility === "visible" ? 2 : 1;
    };
    const offscreen = (rect, style) => {
        if (style.position !== "absolute" && style.position !== "fixed") return false;
        // drawn for screen readers alone, or moved off the page
        return (rect.width <= 1 && rect.height <= 1) || rect.right + root.scrollX < 0 || rect.bottom + root.scrollY < 0;
    };
    // whether the element and all it is in are drawn
    page.shown = (el) => {
        if (!el || !el.isConnected) return false;
        for (let at = el; at && at.nodeType === 1; at = outer(at)) {
            const how = drawn(at, root.getComputedStyle(at));
            if (!how || (at === el && how !== 2)) return false;
        }
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
    };
    const childrenOf = (el) => {
        if (el.shadowRoot) return Array.from(el.shadowRoot.childNodes);
        if (el.tagName === "SLOT" && el.assignedNodes) { const given = el.assignedNodes(); if (given.length) return given; }
        return Array.from(el.childNodes);
    };

    // ---- names (the accessible name in practice) ----

    // The text an element shows, on one line: no icons, nothing hidden or out of reach. Text for screen readers alone counts
    // in a name (spoken).
    const textOf = (el, spoken, max) => {
        let out = "";
        const limit = max || 1000;
        const add = (node) => {
            if (out.length > limit) return;
            if (node.nodeType === 3) { out += node.data; return; }
            if (node.nodeType !== 1 || SKIPPED_TAGS.indexOf(node.tagName) >= 0) return;
            if (node.getAttribute("aria-hidden") === "true" || node.classList.contains("q-icon") || node.matches(POPUPS) || page.closed(node)) return;
            const style = root.getComputedStyle(node);
            const how = drawn(node, style);
            if (!how || (!spoken && offscreen(node.getBoundingClientRect(), style))) return;
            if (node.tagName === "IMG" || node.tagName.toLowerCase() === "svg") { out += " " + (node.getAttribute("alt") || node.getAttribute("aria-label") || "") + " "; return; }
            if (/^(INPUT|SELECT|TEXTAREA)$/.test(node.tagName)) return;
            const apart = style.display.indexOf("inline") !== 0 && style.display !== "contents";
            if (apart) out += " ";
            if (how === 2) childrenOf(node).forEach(add);
            else Array.from(node.children).forEach(add);
            if (apart) out += " ";
        };
        childrenOf(el).forEach(add);
        return oneLine(out);
    };
    const byIds = (el, ids) => oneLine(String(ids || "").split(/\s+/).map((id) => {
        const other = id ? (el.getRootNode().getElementById ? el.getRootNode().getElementById(id) : root.document.getElementById(id)) : null;
        return other && !closedIn(other) ? textOf(other, true) : "";
    }).join(" "));
    const iconOf = (el) => {
        const icon = el.classList.contains("q-icon") ? el : el.querySelector(".q-icon");
        const name = icon ? oneLine(icon.textContent).replace(/^sym_[ors]_/, "") : "";
        return /^[a-z0-9_]{2,40}$/.test(name) ? "icon " + name.replace(/_/g, " ") : "";
    };
    page.nameOf = (el, role) => {
        const field = FIELDS.indexOf(role) >= 0;
        const given = byIds(el, el.getAttribute("aria-labelledby")) || oneLine(el.getAttribute("aria-label"));
        if (given) return given;
        const labels = el.labels ? Array.from(el.labels).filter((label) => !closedIn(label)) : [];
        if (field) {
            // Quasar's field is a label around all it has: its name is the label's own element
            const box = el.closest(".q-field");
            const own = box ? box.querySelector(".q-field__label") : null;
            if (own && oneLine(own.textContent)) return oneLine(own.textContent);
        }
        const label = oneLine(labels.filter((one) => !one.classList.contains("q-field")).map((one) => textOf(one, true)).join(" "));
        if (label) return label;
        if (el.tagName === "IMG" || (el.tagName === "INPUT" && el.type === "image")) return oneLine(el.getAttribute("alt") || el.getAttribute("title"));
        if (el.tagName === "INPUT" && /^(button|submit|reset)$/.test(el.type)) return oneLine(el.value || el.getAttribute("title") || el.type);
        if (el.tagName === "FIELDSET" || el.tagName === "TABLE" || el.tagName === "FIGURE") {
            const head = Array.from(el.children).find((one) => /^(LEGEND|CAPTION|FIGCAPTION)$/.test(one.tagName));
            if (head && textOf(head, true)) return textOf(head, true);
        }
        if (NAMED_BY_TEXT.indexOf(role) >= 0) {
            const text = textOf(el, true);
            if (text) return text;
        }
        const held = oneLine(el.getAttribute("title") || el.getAttribute("placeholder") || el.getAttribute("alt"));
        if (held) return held;
        if (field) return oneLine(el.getAttribute("name") || "");
        return CONTROLS.indexOf(role) >= 0 ? iconOf(el) : "";
    };

    // ---- roles, values and states ----

    const roleOf = (el) => {
        const given = oneLine(el.getAttribute("role")).toLowerCase().split(" ")[0];
        const clickable = el.classList.contains("q-item--clickable") || (el.classList.contains("cursor-pointer") && el.getAttribute("tabindex") === "0");
        if (given && LIFTED.indexOf(given) < 0) return clickable && given === "listitem" ? (el.tagName === "A" ? "link" : "button") : given;
        if (el.tagName === "INPUT") {
            const type = String(el.type || "text").toLowerCase();
            if (type === "hidden") return "";
            return INPUT_ROLES[type] || (el.getAttribute("list") ? "combobox" : "textbox");
        }
        if (el.tagName === "SELECT") return el.multiple || el.size > 1 ? "listbox" : "combobox";
        if (el.tagName === "A") return el.hasAttribute("href") || el.getAttribute("tabindex") === "0" ? "link" : "";
        if (el.tagName === "IMG") return oneLine(el.getAttribute("alt")) ? "img" : "";
        if (el.tagName === "SECTION") return oneLine(el.getAttribute("aria-label") || el.getAttribute("aria-labelledby")) ? "region" : "";
        if (el.tagName === "FORM") return "form";
        if (el.matches(CARD)) return "group";
        if (given) return "";
        if (TAG_ROLES[el.tagName]) return TAG_ROLES[el.tagName];
        if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return "textbox";
        return clickable ? "button" : "";
    };
    page.roleOf = roleOf;
    page.controls = CONTROLS;
    // the title a card has: a box's own, else the first that is drawn as one
    const titleOf = (card) => Array.from(card.querySelectorAll(".m-box-title, h1, h2, h3, h4, h5, h6, .text-h4, .text-h5, .text-h6, .text-subtitle1, .text-subtitle2"))
        .find((one) => one.closest(CARD) === card && !one.closest("form, table") && page.shown(one) && !closedIn(one)) || null;
    const valueOf = (el, role, max) => {
        if (el.tagName === "SELECT") return Array.from(el.selectedOptions || []).map((option) => oneLine(option.textContent)).join(", ");
        if (role === "combobox") {
            // Quasar's select shows what is chosen beside its input
            const box = el.closest(".q-field");
            const native = box ? box.querySelector(".q-field__native") : null;
            const chosen = native ? Array.from(native.children).filter((one) => one !== el && !one.contains(el)).map((one) => textOf(one)).filter((text) => text).join(", ") : "";
            return chosen || oneLine(el.value || "");
        }
        if (el.isContentEditable) return textOf(el, false, max);
        if (FIELDS.indexOf(role) >= 0 || role === "progressbar" || role === "meter") {
            const told = el.getAttribute("aria-valuetext") || el.getAttribute("aria-valuenow");
            return String((el.value !== undefined && el.value !== null && el.value !== "" ? el.value : told) || "");
        }
        return "";
    };
    const statesOf = (el, role) => {
        const out = [];
        const flag = (name) => el.getAttribute("aria-" + name);
        const checks = ["checkbox", "radio", "switch", "menuitemcheckbox", "menuitemradio"].indexOf(role) >= 0;
        const checked = checks ? (el.tagName === "INPUT" ? String(el.checked) : flag("checked")) : null;
        if (checked) out.push(checked === "true" ? "checked" : checked === "mixed" ? "checked=mixed" : "unchecked");
        if (flag("selected") === "true" || (el.tagName === "OPTION" && el.selected)) out.push("selected");
        const expanded = el.tagName === "SUMMARY" ? String(!!(el.parentElement && el.parentElement.open)) : flag("expanded");
        if (expanded) out.push(expanded === "true" ? "expanded" : "collapsed");
        if (el.disabled === true || flag("disabled") === "true" || el.classList.contains("disabled")) out.push("disabled");
        if (el.required === true || flag("required") === "true") out.push("required");
        if ((el.readOnly === true && role !== "combobox") || flag("readonly") === "true") out.push("readonly");
        if (root.document.activeElement === el) out.push("focused");
        if (role === "heading") out.push("level=" + (flag("level") || (/^H\d$/.test(el.tagName) ? el.tagName.slice(1) : "2")));
        if (flag("invalid") && flag("invalid") !== "false") out.push("invalid");
        if (flag("pressed") === "true") out.push("pressed");
        if (flag("current") && flag("current") !== "false") out.push("current");
        return out;
    };

    // ---- the tree ----

    const inside = (rect, area) => Math.min(rect.right, area.right) - Math.max(rect.left, area.left) > 1 && Math.min(rect.bottom, area.bottom) - Math.max(rect.top, area.top) > 1;
    const meet = (one, other) => ({ left: Math.max(one.left, other.left), top: Math.max(one.top, other.top), right: Math.min(one.right, other.right), bottom: Math.min(one.bottom, other.bottom) });
    const windowArea = () => ({ left: 0, top: 0, right: root.document.documentElement.clientWidth || root.innerWidth, bottom: root.innerHeight });
    // the window without the shell's header and reserved space, which the page scrolls under, or the page's frame
    const pageArea = () => {
        const area = windowArea();
        const bar = (selector) => { const el = root.document.querySelector(selector); return el && page.shown(el) ? el.getBoundingClientRect() : null; };
        const header = bar(".q-header");
        if (header) area.top = Math.max(area.top, header.bottom);
        const reserved = bar(moqui.scrollingPage);
        if (reserved) return meet(area, reserved);
        return area;
    };
    page.pageArea = pageArea;
    // where an element can be seen now: within what scrolls it, and the window
    const areaOf = (el) => {
        const body = root.document.body;
        let area = el.closest(".q-dialog, .q-menu, dialog, .m-float-body") ? windowArea() : pageArea();
        for (let at = el.parentElement; at && at !== body; at = at.parentElement) {
            const style = root.getComputedStyle(at);
            if (style.position === "fixed") break;
            if (style.display !== "contents" && (style.overflowX !== "visible" || style.overflowY !== "visible")) area = meet(area, at.getBoundingClientRect());
        }
        return area;
    };

    // A number or a text of a chart's data.
    const point = (value) => {
        if (value === null || value === undefined) return "";
        if (typeof value === "number") return String(Math.round(value * 100) / 100);
        if (typeof value === "object") return value.x !== undefined ? point(value.x) + ": " + point(value.y) : point(value.y !== undefined ? value.y : value.r);
        return oneLine(value);
    };
    // What a chart draws, as lines of text: Chart.js keeps its data beside the canvas.
    const chartLines = (canvas) => {
        const chart = root.Chart && root.Chart.getChart ? root.Chart.getChart(canvas) : null;
        if (!chart || !chart.data) return null;
        const options = chart.options || {};
        const title = options.plugins && options.plugins.title && options.plugins.title.display ? options.plugins.title.text : "";
        const labels = (chart.data.labels || []).map(point);
        const lines = (chart.data.datasets || []).slice(0, 20).filter((set, index) => !chart.isDatasetVisible || chart.isDatasetVisible(index)).map((set) => {
            const data = Array.isArray(set.data) ? set.data : [];
            const shown = data.slice(0, 60).map((value, at) => (labels[at] ? labels[at] + ": " : "") + point(value)).join(", ");
            return (set.label ? point(set.label) + ": " : "") + shown + (data.length > 60 ? ", and " + (data.length - 60) + " more" : "");
        });
        return { title: oneLine(Array.isArray(title) ? title.join(" ") : title), type: oneLine(chart.config && chart.config.type), lines };
    };

    // The tree of what is in el: nodes of an element ({el, role, name, value, states, seen, kids}), of text ({text, seen}) and of a
    // part left out ({left, seen}).
    const tree = (el, options) => {
        const opts = options || {};
        let count = 0;
        // what a long list is looked at: its first children and those in the window, the rest counted where they are missing
        const kidsOf = (node, how, ctx) => {
            const all = how === 2 ? childrenOf(node) : Array.from(node.children);
            if (all.length <= MAX_CHILDREN) return all;
            const out = [];
            let seen = 0, missing = 0;
            const said = () => { if (missing) out.push({ missing }); missing = 0; };
            all.forEach((child) => {
                if (child.nodeType !== 1) { if (seen < FIRST_CHILDREN) out.push(child); return; }
                if (++seen > FIRST_CHILDREN && !inside(child.getBoundingClientRect(), ctx.area)) { missing++; return; }
                said();
                out.push(child);
            });
            said();
            return out;
        };
        const addText = (out, text, ctx, node) => {
            if (ctx.quiet || !text.trim()) { if (out.length && out[out.length - 1].open && /\s/.test(text)) out[out.length - 1].text += " "; return; }
            const before = out[out.length - 1];
            if (before && before.open) { before.text += text; return; }
            const rect = node.getBoundingClientRect();
            out.push({ text, open: true, seen: inside(rect.width ? rect : node.parentElement ? node.parentElement.getBoundingClientRect() : rect, ctx.area), kids: [] });
        };
        const end = (out) => { if (out.length) out[out.length - 1].open = false; };
        const walk = (node, ctx, out) => {
            if (node.nodeType === 3) { addText(out, node.data, ctx, node.parentElement || node.parentNode.host); return; }
            if (node.missing) { end(out); out.push({ note: node.missing + " more here, not looked at: a search or a filter shows them", seen: false, kids: [] }); return; }
            if (node.nodeType !== 1 || SKIPPED_TAGS.indexOf(node.tagName) >= 0) return;
            if (++count > MAX_ELEMENTS) {
                if (count === MAX_ELEMENTS + 1) { end(out); out.push({ note: "not read from here on: the page is too large; read a part of it by its ref", seen: false, kids: [] }); }
                return;
            }
            // a menu or a dialog opened in another is put in its element; it is read, or left out, as one of its own
            if (node !== el && node.matches(POPUPS)) return;
            const style = root.getComputedStyle(node);
            const how = drawn(node, style);
            if (!how) return;
            const rect = node.getBoundingClientRect();
            const area = style.position === "fixed" ? windowArea() : ctx.area;
            const seen = inside(rect, area);
            const why = page.closed(node);
            if (why) { end(out); if (!out.some((one) => one.left === why)) out.push({ left: why, seen, kids: [] }); return; }
            if (node.getAttribute("aria-hidden") === "true" && !node.contains(root.document.activeElement)) return;
            if (offscreen(rect, style) && !ctx.spoken) return;
            const apart = style.display.indexOf("inline") !== 0 && style.display !== "contents";
            const clips = style.overflowX !== "visible" || style.overflowY !== "visible";
            const inner = Object.assign({}, ctx, { area: clips && style.display !== "contents" ? meet(area, rect) : area });
            const into = (next, list) => {
                if (apart) end(list);
                kidsOf(node, how, next).forEach((child) => walk(child, next, list));
                if (apart) end(list);
            };
            if (node.tagName === "CANVAS" || node.tagName.toLowerCase() === "svg") { end(out); picture(node, seen, ctx, out); return; }
            if (node.classList.contains("q-icon") && roleOf(node) !== "button") return;
            // a box's title is its name, and an open box needs no word of its fold
            if (ctx.titles && ctx.titles.has(node)) return;
            if (node.classList.contains("m-box-toggle") && node.getAttribute("aria-expanded") === "true") return;
            // a field's label is the name of the field
            if (node.classList.contains("q-field__label") || (node.tagName === "LABEL" && node.control && !node.classList.contains("q-field") && node.control !== node.querySelector("input, select, textarea"))) return;
            const role = roleOf(node);
            if (ctx.quiet && CONTROLS.indexOf(role) < 0) { into(inner, out); return; }
            if (!role) {
                // what a field shows of its value is read with its control
                into(node.classList.contains("q-field__native") && node.querySelector("input, textarea, select, [contenteditable], [role=combobox]") ? Object.assign(inner, { quiet: true }) : inner, out);
                return;
            }
            if (LIFTED.indexOf(role) >= 0 || role === "tooltip") { if (role !== "tooltip") into(inner, out); return; }
            end(out);
            const made = { el: node, role, name: page.nameOf(node, role), value: "", states: [], seen, kids: [] };
            if (role === "textbox" || role === "combobox" || role === "searchbox" || role === "spinbutton") {
                if (page.secret(node, made.name)) { out.push({ left: "field \"" + clip(made.name || "secret", 80) + "\", a secret", seen, kids: [] }); return; }
                if (String(node.type || "").toLowerCase() === "file") made.states.push("file");
            }
            made.value = made.states.indexOf("file") >= 0 ? "" : valueOf(node, role, opts.long ? MAX_LONG : MAX_NAME);
            made.states = made.states.concat(statesOf(node, role));
            out.push(made);
            if (FIELDS.indexOf(role) >= 0 || role === "video" || role === "audio" || (role === "img" && made.name)) return;
            if (role === "row") {
                const cells = Array.from(node.children).filter((cell) => drawn(cell, root.getComputedStyle(cell)));
                const texts = cells.map((cell) => textOf(cell));
                // the empty cells at its end left out
                while (texts.length && !texts[texts.length - 1].trim()) texts.pop();
                made.name = texts.join(" | ");
                if (cells.length && cells.every((cell) => roleOf(cell) === "columnheader")) made.states.push("header");
                made.long = true;
                into(Object.assign(inner, { quiet: true }), made.kids);
                return;
            }
            if (role === "listitem" || role === "cell" || role === "gridcell") {
                // a long item is no line of its own but a place of what is in it
                if (made.name.length > MAX_NAME || node.querySelector("table, ul, ol, p, h1, h2, h3, h4, h5, h6, [role=list], [role=table]")) { made.name = ""; into(inner, made.kids); return; }
                into(Object.assign(inner, { quiet: true }), made.kids);
                return;
            }
            if (role === "group" && node.matches(CARD) && !made.name) {
                // a small card (of a board, say) is one line with what can be pressed in it
                const text = node.querySelector(CARD + ", table, form, ul, ol, canvas") ? "" : textOf(node);
                if (text && text.length <= MAX_NAME) { made.name = text; into(Object.assign(inner, { quiet: true }), made.kids); return; }
                const title = titleOf(node);
                if (title) { made.name = textOf(title); inner.titles = new Set(ctx.titles || []).add(title); }
            }
            into(NAMED_BY_TEXT.indexOf(role) >= 0 ? Object.assign(inner, { quiet: true }) : inner, made.kids);
        };
        const picture = (node, seen, ctx, out) => {
            if (ctx.quiet) return;
            const name = oneLine(node.getAttribute("aria-label")) || byIds(node, node.getAttribute("aria-labelledby"));
            const map = node.tagName === "CANVAS" && !name && !!node.closest(".maplibregl-map");
            const chart = node.tagName === "CANVAS" && !map ? chartLines(node) : null;
            const made = { el: node, role: "img", name: map ? "map" : name, value: "", states: [], seen, kids: [] };
            if (chart) {
                made.role = "figure";
                made.name = name || chart.title;
                made.states.push("chart" + (chart.type ? "=" + chart.type : ""));
                made.kids = chart.lines.map((text) => ({ text, seen, kids: [] }));
            } else if (node.tagName !== "CANVAS") {
                const words = Array.from(node.querySelectorAll("text, foreignObject")).map((one) => oneLine(one.textContent)).filter((text) => text);
                if (!name && !words.length) return;
                made.name = name || oneLine((node.querySelector("title") || {}).textContent);
                if (words.length) made.kids = [{ text: words.join("; "), seen, kids: [] }];
            }
            out.push(made);
        };
        const out = [];
        const start = opts.area || windowArea();
        (opts.whole ? [el] : childrenOf(el)).forEach((node) => walk(node, { area: start, quiet: false }, out));
        return tidy(out);
    };
    // without empty texts, the groups that hold nothing or say nothing, and a button drawn within a link of the same name
    const lifts = (node) => {
        if (node.role === "group" || node.role === "form") return !node.name && (node.role === "group" || node.kids.length < 2);
        return node.role === "listitem" && node.kids.length === 1 && node.kids[0].name === node.name;
    };
    const tidy = (nodes) => nodes.flatMap((node) => (lifts(node) ? tidy(node.kids) : [node])).filter((node) => {
        node.kids = tidy(node.kids);
        if (node.name && CONTROLS.indexOf(node.role) >= 0) node.kids = node.kids.filter((kid) => kid.name !== node.name || kid.kids.length);
        if (node.text !== undefined) { node.text = oneLine(node.text); return !!node.text; }
        if (node.left || node.note || node.name || node.kids.length || node.value) return true;
        return CONTROLS.indexOf(node.role) >= 0 || node.role === "img" || node.role === "figure";
    });

    // ---- the text ----

    // while an outline is written: its controls that an act may not press are said to be the user's (js/WebrootAssistAct.js)
    let marking = false;
    const lineOf = (node, long) => {
        if (node.left) return "(left out: " + node.left + ")";
        if (node.note) return "(" + node.note + ")";
        if (node.text !== undefined) return 'text "' + clip(node.text, long ? MAX_LONG : MAX_NAME) + '"';
        const name = clip(node.name, long && !node.long ? MAX_LONG : node.long ? MAX_ROW : MAX_NAME);
        const value = clip(node.value, long ? MAX_LONG : MAX_NAME);
        return "[" + refOf(node.el) + "] " + node.role + (name ? ' "' + name + '"' : "") + (value && value !== name ? ' value="' + value + '"' : "") +
            (node.states.length ? " " + node.states.join(" ") : "") + (marking && CONTROLS.indexOf(node.role) >= 0 && page.userOnly(node.el, node.role) ? " user-only" : "");
    };
    // the line of each node and the characters it takes with all it has
    const measure = (node, depth, long) => {
        node.line = "  ".repeat(Math.min(depth, MAX_DEPTH)) + (node.seen ? "* " : "") + lineOf(node, long);
        node.lines = 1;
        node.size = node.line.length + 1;
        node.kids.forEach((kid) => { measure(kid, depth + 1, long); node.lines += kid.lines; node.size += kid.size; });
    };
    const NOTE = 70;
    // Nodes within budget characters: all when they fit; else the same share to each that is larger than it, those in the
    // window first, with what is left out said at its place.
    const write = (nodes, budget, depth, out, ref) => {
        const whole = (node) => { out.push(node.line); node.kids.forEach(whole); };
        const total = nodes.reduce((sum, node) => sum + node.size, 0);
        if (total <= budget) { nodes.forEach(whole); return; }
        const least = (node) => Math.min(node.size, node.line.length + 1 + (node.kids.length ? NOTE : 0));
        // those that get a line: the ones in the window, then the others as they come
        let left = budget - NOTE;
        const kept = new Set();
        nodes.filter((node) => node.seen).concat(nodes.filter((node) => !node.seen)).some((node) => {
            if (least(node) > left) return true;
            left -= least(node);
            kept.add(node);
            return false;
        });
        // what is over goes round, the smallest needs first
        const share = new Map();
        const wanting = Array.from(kept).sort((one, other) => (one.size - least(one)) - (other.size - least(other)));
        wanting.forEach((node, index) => {
            const more = Math.min(node.size - least(node), Math.floor(left / (wanting.length - index)));
            left -= more;
            share.set(node, least(node) + more);
        });
        const indent = "  ".repeat(Math.min(depth, MAX_DEPTH));
        let missing = 0;
        const said = () => {
            if (missing) out.push(indent + "… " + missing + " more lines" + (ref ? " in " + ref : "") + (ref ? "; read ref " + ref + " for more" : "; read with a larger max_chars"));
            missing = 0;
        };
        nodes.forEach((node) => {
            if (!kept.has(node)) { missing += node.lines; return; }
            said();
            if (share.get(node) >= node.size) { whole(node); return; }
            out.push(node.line);
            write(node.kids, share.get(node) - node.line.length - 1, depth + 1, out, node.el ? refOf(node.el) : ref);
        });
        said();
    };

    // ---- the page ----

    const docOf = () => root.document;

    // What Vue knows of the page that its elements do not say: where in the page each dialog and menu was made (Quasar puts them
    // at the end of the body), and the screen each container shows. {portals: [{els, at, owner}], containers: [{url, els, made}]}
    const elementsOf = (vnode) => {
        if (!vnode || typeof vnode !== "object") return [];
        if (Array.isArray(vnode)) return vnode.flatMap(elementsOf);
        if (vnode.component) return elementsOf(vnode.component.subTree);
        if (vnode.suspense) return elementsOf(vnode.suspense.activeBranch);
        if (vnode.el && vnode.el.nodeType === 1) return [vnode.el];
        return Array.isArray(vnode.children) && !(vnode.props && vnode.props.to) ? vnode.children.flatMap(elementsOf) : [];
    };
    const TELEPORT = 64;
    const made = () => {
        const out = { portals: [], containers: [] };
        const visit = (vnode, owner) => {
            if (!vnode || typeof vnode !== "object") return;
            if (Array.isArray(vnode)) { vnode.forEach((one) => visit(one, owner)); return; }
            if (vnode.component) {
                const instance = vnode.component;
                const name = instance.type && instance.type.name;
                if (name === "mDynamicContainer" || name === "mDynamicDialog") {
                    // one that shows nothing yet (a dialog not opened) has no screen to know
                    const proxy = instance.proxy;
                    const empty = !proxy.shownUrl && proxy.curComponent === moqui.EmptyComponent;
                    // the elements of a dialog's component are its button, in the page; its content is a popup's
                    out.containers.push({ made: instance, url: proxy.shownUrl, empty, dialog: name === "mDynamicDialog", els: elementsOf(instance.subTree) });
                }
                visit(instance.subTree, instance);
                return;
            }
            if (vnode.suspense) { visit(vnode.suspense.activeBranch, owner); return; }
            if (vnode.shapeFlag & TELEPORT && vnode.el) out.portals.push({ els: elementsOf(vnode.children), at: vnode.el, owner });
            if (Array.isArray(vnode.children)) vnode.children.forEach((one) => visit(one, owner));
        };
        const top = assist.vm && assist.vm.$;
        if (top) visit(top.subTree, top);
        return out;
    };
    // a screen's path as the server has it, "" for what is none
    const screenPath = (url) => {
        const appRoot = (assist.vm && assist.vm.appRootPath) || "";
        let path = String(url || "").split(/[?#]/)[0];
        if (path.indexOf(root.location.origin + "/") === 0) path = path.slice(root.location.origin.length);
        if (appRoot && path.indexOf(appRoot + "/") === 0) path = path.slice(appRoot.length);
        return /^\/q?apps(\/|$)/.test(path) ? path : "";
    };
    // the screens of vaults and recovery keys (vault@screen-names): what they decrypt in the page is no one else's
    const vaultPath = (path) => !!(moqui.isVaultPath && moqui.isVaultPath(path)) || /\/(Vaults?|VaultKey|VaultContacts|RecoveryKeys)(\/|$)/.test(String(path || ""));
    const pagePath = () => String((assist.vm && assist.vm.currentPath) || root.location.pathname || "");
    page.pathOf = screenPath;
    page.pagePath = pagePath;

    // the areas the root names, those in a dialog (quick create) first
    const reached = () => ((assist.vm && assist.vm.assistReach) || []).map((id) => docOf().getElementById(id)).filter((el) => el)
        .sort((one, other) => (other.closest(POPUPS) ? 1 : 0) - (one.closest(POPUPS) ? 1 : 0));
    // The one answer to whether an element may go to AI: for the outline, the pointer, the forms of the page state and the fills.
    // It is asked of the page as it is now: {why(el), screens(el), reach, known}. why is "" for one that may, else what its place
    // is left out as. An element is followed to the top of the page, and from a dialog or a menu to the place that was made
    // in; on the way nothing may be closed, and the way must lead through an area the root names.
    const OUTSIDE = "a part of the page's frame";
    page.reader = () => {
        const known = made();
        const reach = reached();
        const sealed = vaultPath(pagePath());
        unknown = new WeakSet();
        known.containers.forEach((one) => {
            one.path = screenPath(one.url);
            if (!one.dialog && !one.empty && (!one.path || vaultPath(one.path))) one.els.forEach((el) => unknown.add(el));
        });
        // its own one, not that of a dialog it was put in
        const portalOf = (el) => known.portals.find((one) => one.els.some((top) => top === el || el.contains(top)));
        // the containers that a portal was made in, whose screens it is of
        const above = (portal) => { const out = []; for (let at = portal.owner; at; at = at.parent) { const one = known.containers.find((other) => other.made === at); if (one && !one.empty) out.push(one); } return out; };
        const way = (el) => {
            const screens = [];
            let named = false, moved = 0;
            for (let at = el; at;) {
                const why = page.closed(at);
                if (why) return { why, screens };
                if (reach.indexOf(at) >= 0) { named = true; if (sealed && at.id === "m-canvas") return { why: "encrypted content", screens }; }
                if (!at.matches(POPUPS)) { at = outer(at); continue; }
                if (named) return { why: "", screens };
                const portal = portalOf(at);
                const place = portal && portal.at.isConnected ? portal.at.parentElement || (portal.at.parentNode && portal.at.parentNode.host) : null;
                if (!place || ++moved > 8) return { why: "a dialog or a menu that is not known to be the page's", screens };
                if (sealed) return { why: "encrypted content", screens };
                // what a secret field offers is as secret as its value
                const field = place.closest(".q-field");
                const control = field ? field.querySelector("input, textarea, select") : null;
                if (control && page.secret(control, page.nameOf(control, "combobox"))) return { why: "the choices of a secret field", screens };
                const containers = above(portal);
                if (containers.some((one) => !one.path)) return { why: UNKNOWN, screens };
                if (containers.some((one) => vaultPath(one.path))) return { why: "encrypted content", screens };
                containers.forEach((one) => screens.push(one.path));
                at = place;
            }
            return { why: named ? "" : OUTSIDE, screens };
        };
        return { known, reach, sealed, why: (el) => way(el).why, screens: (el) => way(el).screens };
    };
    // the fields kept from AI that the page names, also where none of their values shows
    page.offNames = () => Array.from(new Set(Array.from(docOf().querySelectorAll("[data-ai-field], [data-ai-name]")).map((el) => el.getAttribute("data-ai-field") || el.getAttribute("data-ai-name"))));

    const visible = (el) => el.getClientRects().length > 0;
    // What is read of the page: [{el, popup, left, screens}], left why one is not: the open dialogs and menus, the last opened
    // first (never Assist's or a terminal's own; one that holds an area the root names is read as that), then those areas. The
    // screens loaded in parts of an area come from the containers in it that show, and a whole area but the page's own canvas
    // needs one that is known.
    page.areas = () => {
        const reader = page.reader();
        const list = Array.from(docOf().querySelectorAll(POPUPS)).filter((el) => !el.matches(OWN) && !el.querySelector(OWN_PARTS) &&
            !reader.reach.some((area) => el.contains(area)) && drawn(el, root.getComputedStyle(el)) && el.getBoundingClientRect().height > 0).reverse()
            .map((el) => ({ el, popup: true, left: reader.why(el), screens: reader.screens(el) }))
            .concat(reader.reach.map((el) => ({ el, popup: !!el.closest(POPUPS), left: reader.why(el), screens: [] })));
        list.forEach((area) => {
            if (area.left) return;
            const inIt = reader.known.containers.filter((one) => !one.dialog && one.els.some((el) => holds(area.el, el) && visible(el)));
            area.screens = Array.from(new Set(area.screens.concat(inIt.map((one) => one.path).filter((path) => path))));
            if (!area.el.matches(POPUPS) && area.el.id !== "m-canvas" && !area.screens.length) area.left = UNKNOWN;
        });
        return list;
    };
    // The path of the screen the page shows, "" while it is not that of the address yet: its menu not answered, or a level of it
    // still loading. The old screen stays in place until then.
    page.screen = () => {
        const vm = assist.vm;
        if (!vm || vm.loading || vm.currentLoadRequest || vm.menuAnswered !== vm.menuLoadGeneration) return "";
        const names = vm.currentPathList || [], levels = vm.activeSubscreens || [];
        return levels.length >= names.length && names.every((name, index) => levels[index].pathName === name) ? pagePath() : "";
    };
    // that path once it has stood for a moment, or "" after ms
    page.ready = (ms) => {
        const started = Date.now();
        return new Promise((resolve) => {
            let before = "";
            const look = () => {
                const now = page.screen();
                if (now && now === before) { resolve(now); return; }
                before = now;
                if (Date.now() - started > ms) resolve(""); else setTimeout(look, 60);
            };
            look();
        });
    };

    // The outline: {ok, text, elements, screens}, or {ok: false, problem}. options: ref (only that part), maxChars, marked (say user-only). screens are
    // the paths of the screens loaded in what was read, beside the page's own.
    page.outline = (options) => {
        const opts = options || {};
        const budget = Math.max(200, Number(opts.maxChars) || MAX_CHARS);
        const areas = page.areas();
        let screens = [];
        prune();
        begin();
        let nodes = [];
        let long = false;
        if (opts.ref) {
            const el = page.elementOf(opts.ref);
            if (!el) return { ok: false, problem: "gone" };
            // the innermost: a menu in a dialog is an area of its own
            const area = areas.filter((one) => holds(one.el, el)).sort((one, other) => (holds(one.el, other.el) ? 1 : -1))[0];
            if (!area || area.left || page.reader().why(el)) return { ok: false, problem: "closed" };
            if (!page.shown(el)) return { ok: false, problem: "hidden" };
            long = true;
            screens = area.screens;
            nodes = tree(el, { whole: true, long: true, area: areaOf(el) });
        } else {
            areas.forEach((area) => {
                if (area.left) { if (!nodes.some((node) => node.left === area.left)) nodes.push({ left: area.left, seen: true, kids: [] }); return; }
                screens = screens.concat(area.screens);
                const start = area.popup ? windowArea() : pageArea();
                nodes = nodes.concat(area.el.classList.contains("q-menu") ? menu(area.el) : tree(area.el, { area: start }));
            });
        }
        const lines = () => nodes.forEach((node) => measure(node, 0, long));
        marking = !!page.userOnly && !!opts.marked;
        try { if (marking) page.looking(lines); else lines(); } finally { marking = false; }
        const out = [];
        write(nodes, budget, 0, out, "");
        keepLast();
        const text = out.join("\n");
        return { ok: true, text: text || "(nothing is shown here)", elements: (text.match(/^\s*(\* )?\[e\d+\] /gm) || []).length, screens: Array.from(new Set(screens)) };
    };
    // a menu of Quasar's has no role: what it holds is put under one
    const menu = (el) => {
        const kids = tree(el);
        return el.getAttribute("role") ? tree(el, { whole: true }) : [{ el, role: "menu", name: page.nameOf(el, "menu"), value: "", states: [], seen: true, kids }];
    };

    // ---- what the user has not saved ----

    // the values Assist put in fields, by form: they are not the user's to lose
    const fills = new Map();
    // the marks that WebrootAssist.js sets on elements of the page (markField, markSave)
    const TOUCHED = ["data-assist-touched", "data-assist-highlight", "data-assist-save"];
    page.filled = (form, name) => {
        fills.forEach((put, one) => { if (one.$ && one.$.isUnmounted) fills.delete(one); });
        if (!fills.has(form)) fills.set(form, {});
        fills.get(form)[name] = assist.valueText(form.fields[name]);
    };
    // whether a field holds what the user typed and did not save
    const changedBy = (now, before, put, name) => {
        const text = (value) => { const out = assist.valueText(value); return out === null ? JSON.stringify(value) : out; };
        return text(now[name]) !== text(before[name]) && text(now[name]) !== put[name];
    };
    page.typed = (form, name) => changedBy(form.fields || {}, form.fieldsOriginal || {}, fills.get(form) || {}, name);
    // The forms of the page (or of one dialog) that hold what the user typed and did not save, in words: the form's name and the
    // fields', without those that are secret or kept from AI. A find's fields are no loss.
    page.unsaved = (area) => assist.gatherForms().filter((form) => form.kind !== "link" && !form.el.closest(SELF) && (area ? area.contains(form.el) : form.el.closest("#m-canvas, " + POPUPS))).map((form) => {
        const now = form.values || {}, before = form.original || {}, put = fills.get(form.vm) || {};
        const changed = Object.keys(now).filter((name) => !/^(moqui|_)/.test(name) && changedBy(now, before, put, name));
        if (!changed.length) return "";
        const named = changed.filter((name) => !assist.isSecret(name, assist.secretFields()) && !assist.isAiOff(form, name));
        return form.name + (named.length ? ": " + named.slice(0, 5).join(", ") : "");
    }).filter((words) => words);

    // ---- pointing ----

    // how long what was pointed at stays marked, and the most marks at once (each a row or a part an answer refers to)
    const SHOWN_FOR = 8000;
    const MAX_MARKS = 5;
    // When the user last worked on the page itself, not in Assist beside it: their typing and scrolling come before a pointer
    let workedAt = 0;
    const MIND_FOR = 1500;
    if (root.document && root.document.addEventListener) ["pointerdown", "keydown", "wheel", "touchmove"].forEach((kind) => root.document.addEventListener(kind, (event) => {
        const target = event.target && event.target.closest ? event.target : null;
        if (!target || !target.closest(SELF)) workedAt = Date.now();
    }, { capture: true, passive: true }));
    // the marks on the page: one layer over it, which takes no clicks, and the words for a screen reader
    const marks = { layer: null, live: null, pointer: null, at: null, list: [], timer: null, frame: null, off: null };
    page.workedAt = () => workedAt;
    const reduced = page.reduced = () => !!(root.matchMedia && root.matchMedia("(prefers-reduced-motion: reduce)").matches);
    const make = (cls, parent, tag) => {
        const el = docOf().createElement(tag || "div");
        el.className = cls;
        if (parent) parent.appendChild(el);
        return el;
    };
    // The pointer and every mark taken away, and nothing of them left in the page.
    page.clear = () => {
        clearTimeout(marks.timer);
        root.cancelAnimationFrame(marks.frame);
        if (marks.off) marks.off();
        if (marks.layer) marks.layer.remove();
        if (marks.live) marks.live.remove();
        Object.assign(marks, { layer: null, live: null, pointer: null, at: null, list: [], timer: null, frame: null, off: null });
    };
    const begun = () => {
        if (marks.layer) return;
        const body = docOf().body;
        marks.layer = make("m-assist-point", null);
        marks.layer.setAttribute("data-assist-self", "assist");
        marks.layer.setAttribute("aria-hidden", "true");
        body.appendChild(marks.layer);
        marks.live = make("m-visually-hidden", null);
        marks.live.setAttribute("data-assist-self", "assist");
        marks.live.setAttribute("role", "status");
        marks.live.setAttribute("aria-live", "polite");
        body.appendChild(marks.live);
        // the user's own click, key or scroll takes them away; reading on in Assist beside the page does not
        const user = (event) => {
            const target = event.target && event.target.closest ? event.target : null;
            if (event.key !== "Escape" && target && target.closest(SELF)) return;
            page.clear();
        };
        const kinds = ["pointerdown", "keydown", "wheel", "touchmove"];
        kinds.forEach((kind) => docOf().addEventListener(kind, user, { capture: true, passive: true }));
        // another screen takes them away too (a listener that stays, as they are called in turn)
        if (assist.vm && assist.vm.addUrlListener && !page.heeds) { page.heeds = true; assist.vm.addUrlListener(() => page.clear()); }
        marks.off = () => kinds.forEach((kind) => docOf().removeEventListener(kind, user, { capture: true }));
    };
    // Each mark where its element is now, for as long as they show: the page may scroll, load more or be drawn again.
    const place = () => {
        marks.frame = root.requestAnimationFrame(place);
        marks.list = marks.list.filter((mark) => {
            if (mark.box.isConnected && mark.box.getBoundingClientRect().width > 0) return true;
            mark.ring.remove();
            if (mark.tag) mark.tag.remove();
            return false;
        });
        if (!marks.list.length) { page.clear(); return; }
        const width = docOf().documentElement.clientWidth, height = root.innerHeight;
        marks.list.forEach((mark) => {
            const rect = mark.box.getBoundingClientRect();
            // looked at again when it moved, and now and then for what changed around it
            const at = [rect.left, rect.top, rect.width, rect.height].join(" ");
            if (at === mark.was && ++mark.rest % 15) return;
            Object.assign(mark, { was: at, rest: 0 });
            const area = areaOf(mark.box);
            // within where it can be seen, so that a part larger than that keeps an edge
            const left = Math.max(rect.left - 4, area.left - 4, 2), top = Math.max(rect.top - 4, area.top + 2);
            const right = Math.min(rect.right + 4, area.right + 4, width - 2), bottom = Math.min(rect.bottom + 4, area.bottom - 2);
            const away = right <= left || bottom <= top;
            const key = [left, top, right, bottom].map(Math.round).join(" ");
            if (key === mark.key) return;
            mark.key = key;
            mark.ring.style.display = mark.tag.style.display = away ? "none" : "";
            if (away) return;
            Object.assign(mark.ring.style, { left: left + "px", top: top + "px", width: (right - left) + "px", height: (bottom - top) + "px" });
            const box = mark.tag.getBoundingClientRect();
            // over the ring where there is room, else under it, else in it
            const over = top - box.height - 2 >= 2 ? top - box.height - 2 : bottom + box.height + 4 <= height ? bottom + 2 : top + 4;
            Object.assign(mark.tag.style, { left: Math.max(2, Math.min(left, width - box.width - 2)) + "px", top: over + "px" });
            if (mark === marks.at) Object.assign(marks.pointer.style, { transform: "translate(" + Math.round(Math.min(left + Math.min((right - left) / 2, 120), width - 24)) + "px," +
                Math.round(Math.min((top + bottom) / 2, top + 60)) + "px)" });
        });
    };
    const within = (el, rect) => { const area = areaOf(el); return rect.top >= area.top + 4 && rect.bottom <= area.bottom - 4 && inside(rect, area); };
    // The element scrolled to the middle of the window when it is not in it, true once it has come to rest. False when the user
    // works on the page: it is not moved while they type, and stops where it is at their key, click or scroll.
    const broughtIn = (el) => new Promise((resolve) => {
        const rect = el.getBoundingClientRect();
        if (within(el, rect)) { resolve(true); return; }
        const started = Date.now();
        if (started - workedAt < MIND_FOR) { resolve(false); return; }
        const before = workedAt;
        el.scrollIntoView({ block: rect.height > root.innerHeight * 0.8 ? "start" : "center", inline: "nearest", behavior: reduced() ? "auto" : "smooth" });
        let last = null, still = 0;
        const look = () => {
            if (workedAt !== before) {
                for (let at = outer(el); at; at = outer(at)) if (at.scrollHeight > at.clientHeight) at.scrollTo({ top: at.scrollTop, left: at.scrollLeft, behavior: "instant" });
                resolve(false);
                return;
            }
            const top = el.getBoundingClientRect().top;
            still = top === last ? still + 1 : 0;
            last = top;
            if (still >= 3 || Date.now() - started > 1500) resolve(true); else setTimeout(look, 40);
        };
        look();
    });
    // an element as the outline has it, without what is in it
    const nodeOf = (el) => Object.assign(tree(el, { whole: true }).find((one) => one.el === el) || { el, role: roleOf(el) || "element", name: "", value: "", states: [] }, { kids: [] });
    page.lineFor = (el) => lineOf(nodeOf(el), false);
    // the mark of one element taken away, the others left
    page.unmark = (el) => marks.list.filter((mark) => mark.el === el).forEach((mark) => {
        mark.ring.remove();
        mark.tag.remove();
        marks.list = marks.list.filter((one) => one !== mark);
    });
    // Show the user an element with a few words: {ok: true, text, elements} once the pointer is there, or {ok: false, problem}.
    page.point = (ref, label) => {
        const el = page.elementOf(ref);
        if (!el) return Promise.resolve({ ok: false, problem: "gone" });
        if (page.reader().why(el)) return Promise.resolve({ ok: false, problem: "closed" });
        if (!page.shown(el) || assist.canvasShown()) return Promise.resolve({ ok: false, problem: "hidden" });
        // on a phone the drawer is over the page: it folds to its bar, as when the agent opens a screen
        if (assist.isPhone() && assist.state.open && !assist.floatOf()) assist.fold();
        const agent = assist.agentName();
        const words = oneLine(label);
        const node = nodeOf(el);
        const line = lineOf(node, false);
        return broughtIn(el).then((there) => {
            if (!there) return { ok: false, problem: "busy" };
            // drawn in place on the way to it, it may be another record's
            if (page.elementOf(ref) !== el) return { ok: false, problem: "gone" };
            begun();
            const first = !marks.pointer;
            if (first) {
                marks.pointer = make("m-assist-point-arrow", marks.layer);
                marks.pointer.innerHTML = '<svg viewBox="0 0 24 24" width="28" height="28"><path d="M3 2l7.5 19 2.6-7.9L21 10.5z"></path></svg>';
                marks.pointer.style.transform = "translate(" + Math.round(root.innerWidth / 2) + "px," + Math.round(root.innerHeight - 40) + "px)";
                // where it starts is drawn first, so that it moves from there
                marks.pointer.getBoundingClientRect();
            }
            marks.list.filter((mark) => mark.el === el).concat(marks.list.slice(0, Math.max(0, marks.list.length - MAX_MARKS + 1))).forEach((mark) => {
                mark.ring.remove();
                mark.tag.remove();
                marks.list = marks.list.filter((one) => one !== mark);
            });
            // a field is marked with the box and the label it is drawn with
            const mark = { el, box: (FIELDS.indexOf(node.role) >= 0 && el.closest(".q-field")) || el, ring: make("m-assist-point-ring", marks.layer), tag: make("m-assist-point-tag", marks.layer), key: "" };
            make("m-assist-point-agent", mark.tag, "span").textContent = agent;
            if (words) make("", mark.tag, "span").textContent = words;
            marks.list.push(mark);
            marks.at = mark;
            root.cancelAnimationFrame(marks.frame);
            place();
            const live = marks.live;
            setTimeout(() => { if (marks.list.includes(mark)) live.textContent = T("{name} points at {what}").replace("{name}", agent).replace("{what}", clip(node.name || node.role, 120)) + (words ? ": " + words : ""); }, 60);
            clearTimeout(marks.timer);
            marks.timer = setTimeout(page.clear, SHOWN_FOR);
            return new Promise((resolve) => setTimeout(() => resolve({ ok: true, text: "shown to the user: " + line, elements: 1 }), reduced() ? 0 : 450));
        });
    };

    // ---- a picture of the page ----

    // An element as another render of the page has it: its role and name, and which one of those that are alike. elementAt is the
    // element that has them there, or null.
    const alike = (role, name) => page.areas().filter((area) => !area.left).flatMap((area) => [area.el].concat(Array.from(area.el.querySelectorAll("*"))))
        .filter((el) => (roleOf(el) || el.tagName) === role && page.shown(el) && clip(page.nameOf(el, role), MAX_NAME) === name && !closedIn(el));
    page.placeOf = (el) => {
        const role = roleOf(el) || el.tagName, name = clip(page.nameOf(el, role), MAX_NAME);
        return { role, name, nth: Math.max(0, alike(role, name).indexOf(el)) };
    };
    page.elementAt = (place) => { const found = alike(String(place.role || ""), String(place.name || "")); return found[Number(place.nth) || 0] || null; };
    // What the server draws the page again by, to take its picture (crates/moqui-host/src/browser_worker/picture.rs): the window, the
    // page's place in it, and what the user typed and opened (state, as a turn has it). The one place to hand in a picture that
    // was taken here instead: image, the name (F12) of one the conversation has.
    page.view = (p) => {
        const el = p.ref ? page.elementOf(p.ref) : null;
        if (p.ref && !el) return { ok: false, problem: "gone" };
        if (el && page.reader().why(el)) return { ok: false, problem: "closed" };
        if (el && !page.shown(el)) return { ok: false, problem: "hidden" };
        const canvas = docOf().getElementById("m-canvas");
        const quasar = assist.vm && assist.vm.$q;
        return { ok: true, text: "", elements: 0, view: {
            width: root.innerWidth, height: root.innerHeight, scale: root.devicePixelRatio || 1, dark: !!(quasar && quasar.dark && quasar.dark.isActive),
            locale: (root.navigator && root.navigator.language) || "", timeZone: root.Intl ? root.Intl.DateTimeFormat().resolvedOptions().timeZone : "",
            right: canvas ? Math.max(0, Math.round(root.innerWidth - canvas.getBoundingClientRect().right + (parseFloat(root.getComputedStyle(canvas).paddingRight) || 0))) : 0,
            scroll: Math.round(root.scrollY || 0), target: el ? page.placeOf(el) : null, state: assist.currentPageState() } };
    };

    // ---- answering the agent ----

    // a page.request for this tab, and not from before it was loaded
    page.mine = (state, runId, event, ctx) => {
        const p = (event && event.payload) || {};
        return !!(ctx && ctx.clientId && p.clientId === ctx.clientId && Number(event.seq) > (Number(state.floor[runId]) || 0));
    };
    const about = (found) => Object.assign({ path: screenPath(pagePath()), title: (assist.vm && assist.vm.ScreenTitle) || docOf().title }, found, { parts: found.screens || [], screens: undefined });
    // how long a screen may take to load, within the server's 10 seconds
    const READ_WAIT = 6000, GO_WAIT = 8000, ACT_WAIT = 2000;
    const read = page.read = (p) => {
        if (assist.canvasShown()) return { ok: true, text: "(the canvas that Assist shows is over the page, so the user does not see it)", elements: 0 };
        // what the controls would load is asked of the server first, to say which are the user's alone
        return Promise.resolve(page.learn ? page.learn() : null).then(() => page.outline({ ref: p.ref, maxChars: p.maxChars, marked: true }));
    };
    // what a request comes to: {ok: true, text, elements, screens} or {ok: false, problem, forms}. Nothing is read while the
    // screen shown is not the address's: an old one would pass for the new.
    page.act = (p) => {
        const loaded = (ms, then) => page.ready(ms).then((path) => (path ? then() : { ok: false, problem: "loading" }));
        if (p.action === "read") return loaded(READ_WAIT, () => read(p));
        // the Desktop app's own capture when it is there (js/WebrootAssistPicture.js), else what the server draws the page by
        if (p.action === "screenshot") return loaded(READ_WAIT, () => (page.picture ? page.picture(p) : Promise.resolve({ ok: false, problem: "failed" })).then((found) => (found.problem === "failed" ? page.view(p) : found)));
        // a screen's tool takes Mermaid, which only a browser lays out: nothing of the page is read or changed
        if (p.action === "mermaid") return moqui.loadScript("/js/WebrootWhiteboard.js", null, () => !!moqui.whiteboard)
            .then(() => moqui.whiteboard.shapesOf(p.source)).then((shapes) => ({ ok: true, shapes }), (err) => ({ ok: false, problem: "mermaid", detail: String((err && err.message) || err).slice(0, 600) }));
        // the user's page is moved and marked only while it follows
        if (!assist.state.followOn) return Promise.resolve({ ok: false, problem: "off" });
        if (p.action === "point") return loaded(READ_WAIT, () => page.point(p.ref, p.label));
        // js/WebrootAssistAct.js
        if (p.action === "act" && page.perform) return loaded(ACT_WAIT, () => page.perform(p));
        if (p.action !== "go") return Promise.resolve({ ok: false, problem: "failed" });
        const checked = assist.safePath(p.path, null, { linkBase: (assist.vm && assist.vm.linkBasePath) || "/qapps" });
        if (!checked.ok) return Promise.resolve({ ok: false, problem: "path" });
        // a vault screen loads the page anew, and would not be read
        if (vaultPath(checked.url)) return Promise.resolve({ ok: false, problem: "closed" });
        const forms = p.discard ? [] : page.unsaved();
        if (forms.length) return Promise.resolve({ ok: false, problem: "unsaved", forms });
        assist.applyFollow({ type: "ui.navigate", payload: { path: p.path }, agreed: true });
        return loaded(GO_WAIT, () => read({ maxChars: p.maxChars }));
    };
    // Answer a request the run still waits on; one that is over (no answer came in time, the user wrote) does nothing to the page.
    page.answer = (runId, event) => {
        const p = event.payload || {};
        const convo = assist.state.convo;
        const run = convo.runs[runId];
        if (!run || !assist.isPaused(run.state) || run.pauseRef !== p.requestId) return Promise.resolve(null);
        const version = Number(convo.contextVersion);
        const asked = version === Number(p.contextVersion);
        return (asked ? Promise.resolve().then(() => page.act(Object.assign({ asked: { runId, requestId: p.requestId, clientId: assist.clientId, contextVersion: version } }, p))) : Promise.resolve({ ok: false, problem: "failed" })).catch((err) => {
            console.warn("Assist's request to the page failed", err);
            return { ok: false, problem: "failed" };
        }).then((found) => {
            const params = { runId, requestId: p.requestId, clientId: assist.clientId, contextVersion: Number(convo.contextVersion), answer: found.ok ? about(found) : found };
            if ((p.action === "go" || p.action === "act") && found.ok) params.state = assist.currentPageState();
            // a request that is over is refused, and nothing is to be done about it
            return assist.call("page", params, "POST").catch((err) => { if (err.status !== 409) console.info("Assist's page was not answered for", err.errors); });
        });
    };
})(typeof window !== "undefined" ? window : globalThis);
