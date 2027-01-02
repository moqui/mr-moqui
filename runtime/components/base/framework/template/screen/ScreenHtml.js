/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

// The html render mode: terse semantic HTML and a few data attributes, bound by the one shared script
// /js/moqui-html.js. This follows DefaultScreenMacros.html.ftl without its Bootstrap classes, jQuery
// calls or per-widget scripts. The attributes the script reads are in
// runtime/components/base/webroot/screen/webroot/js/README.md.
//
// A macro here builds the code of its element. A widget calls a function of the runtime object, which is
// installed once for each script engine (the module's runtime property) and read by every unit as $h.
// The runtime holds the markup of each widget, so a form-list of many rows runs plain functions and
// the generated unit stays short. The elements a unit needs from the layout of its form (title, field
// chain, columns) are decided here, when the code is made.
//
// Differences from the FreeMarker macros:
//  - Option text, labels and display values are always encoded.
//  - The text-line ac-transition is a select that Tom Select fills from the transition, so the typed text
//    is not posted as name_ac.
//  - A form-list with sub-list fields (aggregate="sub-list") draws them in a table under each main row, and its
//    show-total row is the last row, with data-total. The saved finds and
//    column dialogs post to the implicit formSaveFind and formSelectColumns transitions. Saved finds post
//    sri.getSavedFindFullLocation (the form location, plus #entity or #service when the form is dynamic). The column
//    dialog posts the form's name; the server strips a '#' and keeps columns on the bare location.
//  - lookup is a text line. The Java macros had it commented out.
//  - Each order-by arrow of a form-list header asks for its own direction, named in its label; the active one is marked
//    (aria-current). The FreeMarker macro made the active arrow reverse the sort instead.
//  - A show-pdf-button is a link to the page as a PDF, under /fop as Java's MoquiFopServlet, with no page-layout dialog.
(function (T, S) {
    "use strict";

    const { attr, has, jsString, child, childrenNamed, js, raw, stmt, noops } = T;
    const { bareLit, fieldChain, widgetsSource, setCode, titleText } = S;

    const MODE = "html";

    const lit = jsString;
    const dynamic = (text) => text.indexOf("${") >= 0;
    const noL10n = (text) => (dynamic(text) ? S.expandNoL10nExpr(text) : lit(text));
    const expandCode = (text) => (dynamic(text) ? S.expandExpr(text) : lit(text));

    // The element as the runtime and the host read it. A widget in a field carries the field and the name and map of
    // its form, which is all they use of the elements above it, so a form-list does not repeat its attributes in each widget.
    const childLit = (node) => {
        const parts = [`"name":${lit(node.name)}`, `"attrs":${JSON.stringify(node.attrs || {})}`];
        if (node.text) parts.push(`"text":${lit(node.text)}`);
        if (node.children.length) parts.push(`"children":[${node.children.map(childLit).join(",")}]`);
        return `{${parts.join(",")}}`;
    };
    const pick = (attrs, names) => {
        const out = {};
        names.forEach((name) => { if (attrs && attrs[name] !== undefined) out[name] = attrs[name]; });
        return out;
    };
    // A widget literal is made once for its unit (S.hoist), so a form-list row passes the same object to every call.
    const wlit = (node, withChildren) => S.hoist(wlitText(node, withChildren));
    const wlitText = (node, withChildren) => {
        const parts = [`"name":${lit(node.name)}`, `"attrs":${JSON.stringify(node.attrs || {})}`];
        if (node.text) parts.push(`"text":${lit(node.text)}`);
        if (withChildren !== false && node.children.length) parts.push(`"children":[${node.children.map(childLit).join(",")}]`);
        const sub = node.parent;
        if (sub && sub.name.endsWith("-field") && sub.parent && sub.parent.name === "field") {
            const field = sub.parent;
            const form = field.parent;
            const formLit = form ? `,"parent":{"name":${lit(form.name)},"attrs":${JSON.stringify(pick(form.attrs, ["name", "map"]))}}` : "";
            parts.push(`"parent":{"name":${lit(sub.name)},"attrs":${JSON.stringify(sub.attrs || {})},"parent":{"name":"field","attrs":${JSON.stringify(field.attrs || {})}${formLit}}}`);
        }
        return `{${parts.join(",")}}`;
    };

    // The code that gives the localized title of a field: its title, else the words of its name. A
    // header-field takes the title of the default-field when it has none.
    const titleCode = (sub) => {
        let holder = sub;
        if (sub.name === "header-field" && sub.parent) {
            const header = child(sub.parent, "header-field");
            const dflt = child(sub.parent, "default-field");
            if (header?.attrs?.title !== undefined) holder = header;
            else if (dflt?.attrs?.title !== undefined) holder = dflt;
        }
        const title = attr(holder, "title");
        if (holder.attrs?.title !== undefined) return `ec.l10n.localize(${expandCode(title)})`;
        return `ec.l10n.localize(${lit(titleText(holder))})`;
    };

    // The runtime. It is source text: the body of this function is run once for each script engine. It
    // reads sri, ec and the context by bare name, so nothing here belongs to one request.
    // parseOrder is ScreenSupport's, given to the runtime as source (the runtime is run from its own source), and so is $F,
    // the form defaults in force (S.formDefaults).
    const runtimeFunction = function (parseOrder, $F) {
        "use strict";

        const ENT = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
        // A test before each replace: most values have nothing to replace, and a replace makes a new string anyway. One regular
        // expression test is cheaper in QuickJS than an indexOf for each character, whose indexOf compares at every position.
        // The patterns are made once: a regular expression literal in the function is a new object at each call. A string
        // value is not converted again.
        const ESC_ANY = /[&<>"']/, ESC_ALL = /[&<>"']/g, NL_ANY = /\n/, NL_ALL = /\n/g;
        const escChar = (ch) => ENT[ch];
        const e = (value) => {
            if (value === null || value === undefined) return "";
            const text = typeof value === "string" ? value : String(value);
            return ESC_ANY.test(text) ? text.replace(ESC_ALL, escChar) : text;
        };
        const br = (text) => (NL_ANY.test(text) ? text.replace(NL_ALL, "<br>") : text);
        // Attributes from an object. A null, undefined or false value is left out and true is a bare attribute.
        const A = (map) => {
            let out = "";
            for (const key of Object.keys(map)) {
                const value = map[key];
                if (value === null || value === undefined || value === false) continue;
                out += value === true ? " " + key : " " + key + '="' + e(value) + '"';
            }
            return out;
        };
        // One attribute as A writes it, for the code of every form-list cell, where an object for A costs more than the text.
        const a1 = (key, value) => (value === null || value === undefined || value === false ? "" : value === true ? " " + key : " " + key + '="' + e(value) + '"');
        const cls = (...parts) => parts.filter((part) => part).join(" ") || null;
        // While a form-list row is buffered (bufferRows), its writes gather here and go out once at the row's end.
        let rowBuf = null;
        const w = (text) => {
            if (rowBuf !== null) rowBuf += text;
            else sri.write(text);
        };
        const flushRow = () => {
            const text = rowBuf;
            rowBuf = null;
            if (text) sri.write(text);
        };
        const at = (n, key) => {
            const value = n && n.attrs ? n.attrs[key] : null;
            return value === null || value === undefined ? "" : String(value);
        };
        const kids = (n, name) => (n.children || []).filter((kid) => kid.name === name);
        const first = (n, name) => kids(n, name)[0] || null;
        const x = (text) => ec.resource.expand(text === null || text === undefined ? "" : String(text), "");
        const xn = (text) => (text && text.indexOf("${") >= 0 ? ec.resource.expandNoL10n(text, "") : text || "");
        const cond = (expr) => (expr ? !!ec.resource.condition(expr, "") : false);
        const L = (text) => ec.l10n.localize(text);
        const param = (key) => {
            const map = ec.web.parameters;
            const value = map ? map[key] : null;
            return value === null || value === undefined ? "" : String(value);
        };
        const token = () => ec.web.sessionToken || "";
        const json = (map) => {
            const out = {};
            for (const key of Object.keys(map)) if (map[key] !== null && map[key] !== undefined && map[key] !== "") out[key] = map[key];
            return Object.keys(out).length ? JSON.stringify(out) : null;
        };

        // Texts that come out the same on every row of a render: a text with no ${ expanded and localized, and the theme's
        // icon for a link text. New at each render's outermost unit, so a later render sees its own locale and theme. A text
        // whose localization holds a ${ (a LocalizedMessage template such as ProductNameTemplate) is expanded on each row.
        let renderTexts = new Map();
        let renderIcons = new Map();
        // by the id of a field's link, how many of it a render has (linkFormId)
        let linkFormIds = new Map();
        const PER_ROW = {};
        const xc = (text) => {
            if (!text) return "";
            if (text.indexOf("${") >= 0) return x(text);
            let found = renderTexts.get(text);
            if (found === PER_ROW) return x(text);
            if (found === undefined) {
                if (String(L(text) || "").indexOf("${") >= 0) {
                    renderTexts.set(text, PER_ROW);
                    return x(text);
                }
                found = x(text);
                renderTexts.set(text, found);
            }
            return found;
        };
        const themeIcon = (text) => {
            let found = renderIcons.get(text);
            if (found === undefined) {
                found = sri.getThemeIconClass(text) || "";
                renderIcons.set(text, found);
            }
            return found;
        };

        // Per-unit state of the form being written.
        const st = {};
        const reset = () => {
            Object.assign(st, {
                formName: "", fieldForm: "", owner: "", entry: "", multi: false, skipForm: false,
                labelCols: "", accordion: "", accIndex: 0, accActive: "", inRow: false, bigRow: false
            });
        };
        reset();
        // The button-menu and the container-dialog a widget is in: a form, which starts afresh (reset), leaves them.
        const resetMenu = () => { Object.assign(st, { menuItems: false, openDialog: null }); };
        resetMenu();
        // As ScreenQvt.js: a section, loop or include in a button-menu stands for its widgets, each an item of the menu.
        const menuSection = (render) => {
            const outer = st.menuItems;
            st.menuItems = true;
            try { render(); } finally { st.menuItems = outer; }
        };
        const menuItem = (text) => (st.menuItems ? "<li>" + text + "</li>" : text);
        const dialogStart = () => {
            st.openDialog = { menuItems: st.menuItems, outer: st.openDialog };
            st.menuItems = false;
            return st.openDialog.menuItems ? "<li>" : "";
        };
        const containerDialogEnd = () => {
            const dialog = st.openDialog;
            st.openDialog = dialog.outer;
            st.menuItems = dialog.menuItems;
            w("</div></dialog>\n" + (st.menuItems ? "</li>" : ""));
        };

        // A unit inside another (a section in a form-list cell) starts from the state of the one around it and gives it back
        // when it ends, as ScreenQvt.js; the outermost unit of a render ($depth 0) starts afresh, and gives back the state
        // of a render it ran inside (a screen rendered by a service a unit called, in the thread's one script engine).
        const units = [];
        const enter = (depth) => {
            secText = null;
            units.push({ st: Object.assign({}, st), renderTexts, renderIcons, linkFormIds });
            if (!depth) {
                reset();
                resetMenu();
                renderTexts = new Map();
                renderIcons = new Map();
                linkFormIds = new Map();
            }
        };
        const leave = (depth) => {
            secText = null;
            const outer = units.pop();
            if (!outer) return;
            Object.keys(st).forEach((key) => { delete st[key]; });
            Object.assign(st, outer.st);
            renderTexts = outer.renderTexts;
            renderIcons = outer.renderIcons;
            linkFormIds = outer.linkFormIds;
        };

        // The id suffix of a section-iterate entry, read once a unit: each entry is a unit of its own (enter and leave
        // clear it), and nothing else sets sectionEntryIndex.
        let secText = null;
        const sec = () => {
            if (secText === null) {
                const value = ec.context.get("sectionEntryIndex");
                secText = value === null || value === undefined || value === "" ? "" : "_" + value;
            }
            return secText;
        };
        const entry = () => (st.entry !== "" ? "_" + st.entry : "");
        // A screen action's key (shortcut; docs/ui/Qvt-Client.md, Keys) as the browser's own accesskey, and none in a list row,
        // where every row would have it: one character that is not a space, as ScreenSupport's shortcutOf reads it.
        const KEY_BAD = /[\s\x00-\x1f\x7f-\x9f]/;
        const accessKey = (n) => {
            if (st.entry !== "") return null;
            const chars = Array.from(String(at(n, "shortcut") || "").trim());
            return chars.length === 1 && !KEY_BAD.test(chars[0]) ? chars[0] : null;
        };
        const nodeId = (n) => {
            const id = xn(at(n, "id"));
            return id ? id + entry() + sec() : "";
        };
        const fieldOf = (n) => n.parent.parent;
        const fname = (n) => at(fieldOf(n), "name");
        const formName = (n) => at(fieldOf(n).parent, "name");
        const fid = (n) => (st.fieldForm || xn(formName(n))) + "_" + fname(n) + entry() + sec();
        const fidByName = (name) => (st.fieldForm || xn(st.formName)) + "_" + name + entry() + sec();
        const fnm = (n) => fname(n) + (st.multi && st.entry !== "" && /^\d+$/.test(st.entry) ? "_" + st.entry : "");
        const owner = () => st.owner || null;
        const tip = (n) => (at(n.parent, "tooltip") ? x(at(n.parent, "tooltip")) : null);
        // An icon attribute or menu image: CSS classes (a space, or a Font Awesome prefix such as fa fa-plus) on an i element; a
        // Quasar icon name, Material Symbols (sym_o_add, any sym_ style drawn outlined) or Material Icons (add, edit), as the
        // Material Symbols font the theme loads (libs/material-symbols/outlined.css), as the qvt mode shows them.
        const iconName = (name) => /^(sym_[ors]_)?[a-z0-9_]+$/.test(name);
        const icon = (name) => {
            if (!name) return "";
            if (iconName(name)) return '<span class="material-symbols-outlined icon" aria-hidden="true">' + e(name.replace(/^sym_[ors]_/, "")) + "</span> ";
            return '<i class="' + e(name) + '"></i> ';
        };

        // The libraries a page loads for widgets that need them. footer_scripts and footer_stylesheets
        // are sets the root screen makes; a render without them leaves the client to load the library.
        const LIBS = {
            "tom-select": { js: "/libs/tom-select/tom-select.complete.min.js", css: "/libs/tom-select/tom-select.css" },
            sortable: { js: "/libs/sortablejs/Sortable.min.js" }
        };
        const lib = (key) => {
            const item = LIBS[key];
            if (item.js && footer_scripts) footer_scripts.add(item.js);
            if (item.css && footer_stylesheets) footer_stylesheets.add(item.css);
        };

        // Remote options: the URL, its fixed parameters, and the fields it depends on as [field id, parameter].
        const remote = (holder, transition) => {
            const url = sri.makeUrlByType(transition, "transition", holder, "false");
            const params = Object.assign({}, url.getParameterMap());
            const deps = kids(holder, "depends-on").map((dep) => [at(dep, "field"), at(dep, "parameter") || at(dep, "field")]);
            deps.forEach((dep) => { delete params[dep[1]]; });
            return {
                "data-url": url.url,
                // a transition declared method="get" answers GET alone, so moqui-html.js asks it with GET
                "data-method": typeof url.getTransitionMethod === "function" && url.getTransitionMethod() === "get" ? "get" : null,
                "data-params": json(params),
                "data-depends": deps.length ? JSON.stringify(deps.map((dep) => [fidByName(dep[0]), dep[1]])) : null,
                "data-optional": at(holder, "depends-optional") === "true" ? true : null
            };
        };

        const validation = (sub) => (at(sub, "validate-service") || at(sub, "validate-entity") ? sri.getFieldValidation(sub) : { classes: "" });
        const validate = (sub) => {
            const v = validation(sub);
            const has = (name) => v.classes.indexOf(name) >= 0;
            return { required: has("required") || at(sub, "required") === "true", email: has("email"), url: has("url"), number: has("number"), digits: has("digits"), v };
        };

        // ---- inputs ----

        // The text of a text-line, for a number input the plain number, as ScreenQvt.js has it.
        const inputText = (n) => {
            if (n.name !== "text-line" || at(n, "input-type") !== "number") return sri.getFieldValueString(n);
            const plain = sri.getFieldValuePlainString(fieldOf(n), at(n, "default-value"));
            return /^-?\d+\.\d+$/.test(plain) ? plain.replace(/\.?0+$/, "") : plain;
        };

        const textLine = (n) => {
            const id = fid(n);
            const name = fnm(n);
            const value = inputText(n);
            const check = validate(n.parent);
            const pattern = check.v.regexp ? { pattern: check.v.regexp, "data-msg-pattern": check.v.message || L("Invalid format") } : {};
            const type = at(n, "input-type") || (check.email ? "email" : check.url ? "url" : "text");
            const disabled = cond(at(n, "disabled"));
            if (at(n, "ac-transition")) {
                lib("tom-select");
                const remoteAttrs = remote(n, at(n, "ac-transition"));
                const initial = at(n, "ac-initial-text") ? x(at(n, "ac-initial-text")) : value;
                w("<select" + A(Object.assign({
                    name, id, "data-ts": "ac", "data-search": true, "data-min": at(n, "ac-min-length") || null,
                    "data-delay": at(n, "ac-delay") || null, "data-use-actual": at(n, "ac-use-actual") === "true" ? true : null,
                    "data-label": at(n, "ac-initial-text") ? null : "load", disabled: disabled || null, required: check.required || null,
                    title: tip(n), form: owner()
                }, remoteAttrs)) + ">" + (value ? "<option" + A({ value, selected: true }) + ">" + e(initial) + "</option>" : "") + "</select>");
                if (at(n, "ac-show-value") === "true") w('<span class="ac-value" id="' + e(id) + '_value">' + e(initial) + "</span>");
                return;
            }
            const align = at(fieldOf(n), "align");
            const attrs = Object.assign({
                type, id, name, value, step: type === "number" ? (check.digits ? "1" : "any") : null,
                size: at(n, "size") || null, maxlength: at(n, "maxlength") || null,
                disabled: disabled || null, required: check.required || null, "data-align": align && align !== "left" ? align : null,
                "data-wide": at(n, "size") ? null : true, "data-mask": xn(at(n, "mask")) || null,
                inputmode: at(n, "input-mode") || (check.number ? "decimal" : check.digits ? "numeric" : null), title: tip(n), form: owner()
            }, pattern);
            if (at(n, "default-transition")) {
                const remoteAttrs = remote(n, at(n, "default-transition"));
                w("<input" + A(Object.assign(attrs, remoteAttrs, { "data-default": true })) + ">");
                return;
            }
            w("<input" + A(attrs) + ">");
        };

        // A scan field (scan-input): a text input that moqui-html.js posts to the scanResolve transition of this screen on Enter
        // (or a scanner's quick Tab). One match fills the hidden id, type and scan id inputs and submits the form; several are
        // offered as buttons in the result line; none is named there and the input keeps the focus. Without JavaScript the
        // text posts as name_scanText.
        const scanInput = (n) => {
            const id = fid(n);
            const name = fnm(n);
            const remoteAttrs = remote(n, "scanResolve");
            const params = Object.assign({ scanForm: at(fieldOf(n).parent, "name"), scanField: fname(n) }, JSON.parse(remoteAttrs["data-params"] || "{}"));
            const scanIdField = at(n, "scan-id-field") || "scanId";
            w("<span" + A({
                class: "scan-input", "data-scan-url": remoteAttrs["data-url"], "data-params": json(params), "data-depends": remoteAttrs["data-depends"],
                "data-allowed": at(n, "allowed-types") || null, "data-scan-id-field": scanIdField,
                "data-no-submit": at(n, "auto-submit") === "false" ? true : null, "data-confirm-scan": at(n, "confirm") === "true" ? true : null
            }) + ">");
            w("<input" + A({
                type: "text", id, name: name + "_scanText", value: "", size: at(n, "size") || null, maxlength: at(n, "maxlength") || null,
                "data-wide": at(n, "size") ? null : true, placeholder: at(n, "placeholder") ? L(x(at(n, "placeholder"))) : L("Scan or type"),
                autocomplete: "off", autocapitalize: "off", spellcheck: "false", "data-scan": true, title: tip(n), form: owner()
            }) + ">");
            w("<input" + A({ type: "hidden", name, value: sri.getFieldValueString(n), form: owner() }) + ">");
            w("<input" + A({ type: "hidden", name: name + "_type", value: "", form: owner() }) + ">");
            w("<input" + A({ type: "hidden", name: scanIdField, value: "", form: owner() }) + ">");
            w('<span class="scan-result" aria-live="polite"></span></span>');
        };

        const textArea = (n) => {
            const editor = at(n, "editor-type");
            // rich and rich-light have no Tiptap here: the note is the cleaned HTML, edited in the div. moqui-html.js copies
            // it into the hidden input. editor-type html and md, and a text-area with no editor type, stay a textarea.
            if (editor === "rich" || editor === "rich-light") {
                const html = StringUtilities.cleanHtml(String(sri.getFieldValueString(n) || ""));
                const readOnly = at(n, "read-only") === "true";
                w("<div" + A({
                    id: fid(n), class: "m-rich-text-content", contenteditable: readOnly ? null : "true",
                    "data-rich-text": readOnly ? null : "true"
                }) + ">" + html + "</div>");
                if (!readOnly) w("<input" + A({ type: "hidden", name: fnm(n), value: html, form: owner() }) + ">");
                return;
            }
            const byDefault = at(n, "default-transition") ? Object.assign(remote(n, at(n, "default-transition")), { "data-default": true }) : null;
            w("<textarea" + A(Object.assign({
                name: fnm(n), id: fid(n), cols: at(n, "cols") || null, rows: at(n, "rows") || "3", "data-wide": at(n, "cols") ? null : true,
                readonly: at(n, "read-only") === "true", maxlength: at(n, "maxlength") || null, required: validate(n.parent).required || null,
                title: tip(n), form: owner()
            }, byDefault)) + ">" + e(sri.getFieldValueString(n)) + "</textarea>");
        };

        const password = (n) => {
            const check = validate(n.parent);
            w("<input" + A({
                type: "password", name: fnm(n), id: fid(n), size: at(n, "size") || "25", maxlength: at(n, "maxlength") || null,
                autocomplete: xn(at(n, "autocomplete")) || "new-password", required: check.required || null, title: tip(n), form: owner()
            }) + ">");
        };

        const file = (n) => {
            w("<input" + A({
                type: "file", name: fnm(n), id: fid(n), multiple: at(n, "multiple") === "true", accept: at(n, "accept") || null,
                title: tip(n), form: owner()
            }) + ">");
        };

        const hidden = (n) => {
            const field = fieldOf(n);
            w("<input" + A({
                type: "hidden", name: fnm(n), id: fid(n), value: sri.getFieldValuePlainString(field, at(n, "default-value"), true), form: owner()
            }) + ">\n");
        };

        const reset_ = (n, title) => {
            w("<input" + A({ type: "reset", name: fnm(n), value: title, id: fid(n), title: tip(n), form: owner() }) + ">");
        };

        const submit = (n, title) => {
            const text = at(n, "text") ? x(at(n, "text")) : title;
            const confirmation = x(at(n, "confirmation"));
            const iconClass = at(n, "icon") || sri.getThemeIconClass(text) || "";
            const image = first(n, "image");
            let body = icon(iconClass);
            if (image) {
                const src = sri.makeUrlByType(at(image, "url"), at(image, "url-type") || "content", null, "true");
                body += "<img" + A({ src: src.url, alt: at(image, "alt") || title, width: at(image, "width") || null, height: at(image, "height") || null }) + ">";
            } else body += e(text);
            w("<button" + A({
                type: "submit", name: fnm(n), value: fnm(n), id: fid(n), "data-confirm": confirmation || null, title: tip(n),
                "data-btn": "primary", form: owner(), accesskey: accessKey(n)
            }) + ">" + body + "</button>");
        };

        // ---- dates ----

        const dateDefault = (n) => (at(n, "type") === "time" ? "HH:mm" : at(n, "type") === "date" ? "yyyy-MM-dd" : "yyyy-MM-dd HH:mm");
        // The native input type for a widget, or null when its format is not the default one.
        const nativeType = (n) => {
            if (at(n, "format") && at(n, "format") !== dateDefault(n)) return null;
            return at(n, "type") === "time" ? "time" : at(n, "type") === "date" ? "date" : "datetime-local";
        };
        // A native date-time or time input with a step takes only a time on that step: 10:01 with a step of 5 minutes is
        // invalid and the form would not submit. The value starts at the nearest step (10:00), the hour or day rolling
        // over when needed, so the form posts the time it shows.
        const stepped = (value, minutes) => {
            const parts = /^(?:(\d{4})-(\d\d)-(\d\d)[T ])?(\d\d):(\d\d)$/.exec(value || "");
            if (!parts || !(minutes > 1)) return value;
            const [, year, month, day, hour, minute] = parts.map(Number);
            const two = (number) => String(number).padStart(2, "0");
            if (!parts[1]) {
                const total = (hour * 60 + Math.round(minute / minutes) * minutes) % 1440;
                return two(Math.floor(total / 60)) + ":" + two(total % 60);
            }
            const time = new Date(Date.UTC(year, month - 1, day, hour, Math.round(minute / minutes) * minutes));
            return time.getUTCFullYear() + "-" + two(time.getUTCMonth() + 1) + "-" + two(time.getUTCDate()) + " " +
                two(time.getUTCHours()) + ":" + two(time.getUTCMinutes());
        };
        const nativeValue = (type, value) => (type === "datetime-local" && value ? value.replace(" ", "T") : value);
        const dateInput = (n, name, id, value, check) => {
            const kind = nativeType(n);
            const step = kind === "datetime-local" || kind === "time" ? Number(at(n, "minute-stepping") || 5) : null;
            return "<input" + A({
                type: kind || "text", name, id, value: nativeValue(kind, step ? stepped(value, step) : value),
                required: check && check.required ? true : null,
                step: step ? String(step * 60) : null,
                placeholder: kind ? null : at(n, "format"), "data-format": kind ? null : at(n, "format"),
                "data-step": kind ? null : at(n, "minute-stepping") || null, title: tip(n), form: owner()
            }) + ">";
        };

        const dateTime = (n) => {
            const format = at(n, "format") || dateDefault(n);
            const value = sri.getFieldValueString(fieldOf(n), at(n, "default-value"), format, at(n, "type") || "date-time");
            w(dateInput(n, fnm(n), fid(n), value, validate(n.parent)));
        };

        const formatted = (value, format) => {
            if (value === null || value === undefined || value === "") return "";
            try {
                return ec.l10n.format(value, format);
            } catch (err) {
                return String(value);
            }
        };

        const dateFind = (n) => {
            const name = fnm(n);
            const id = fid(n);
            const format = dateDefault(n);
            const from = formatted(ec.context.get(name + "_from") || at(n, "default-value-from"), format);
            const thru = formatted(ec.context.get(name + "_thru") || at(n, "default-value-thru"), format);
            w('<span class="find date-find"><label><span>' + e(L("From")) + "</span> " + dateInput(n, name + "_from", id + "_from", from) +
                "</label> <label><span>" + e(L("Thru")) + "</span> " + dateInput(n, name + "_thru", id + "_thru", thru) + "</label></span>");
        };

        const datePeriod = (n) => {
            const name = fnm(n);
            const id = fid(n);
            const offset = String(ec.context.get(name + "_poffset") === null || ec.context.get(name + "_poffset") === undefined ? "" : ec.context.get(name + "_poffset"));
            const period = String(ec.context.get(name + "_period") || "").toLowerCase();
            const date = String(ec.context.get(name + "_pdate") || "");
            const empty = at(n, "allow-empty") !== "false" ? "<option value=\"\"></option>" : "";
            const option = (value, text, current) => "<option" + A({ value, selected: current === value ? true : null }) + ">" + e(text) + "</option>";
            const common = { title: tip(n), form: owner() };
            // Each offset reads as the range it gives with the period ("Last 90 Days" for -3 with 30 Days); the period select carries the
            // labels for every period, and moqui-html.js relabels the offsets when it changes.
            const offsetValues = ["0", "-1", "1", "-2", "2", "-3", "-4", "-6", "-12"];
            const offsetWord = (value) => { const count = Number(value); return Math.abs(count) <= 1 ? L(["Last", "This", "Next"][count + 1]) :
                L(count < 0 ? "{0} Back" : "{0} Ahead").split("{0}").join(String(Math.abs(count))); };
            const periods = [["day", L("Day")], ["7d", L("7 Days")], ["30d", L("30 Days")], ["week", L("Week")], ["weeks", L("Weeks")],
                ["month", L("Month")], ["months", L("Months")], ["quarter", L("Quarter")], ["year", L("Year")], ["7r", L("±7 Days")], ["30r", L("±30 Days")]];
            const offsetLabels = { "": offsetValues.map(offsetWord) };
            periods.forEach((item) => { offsetLabels[item[0]] = offsetValues.map((value) => ec.user.getPeriodLabel(item[0], value)); });
            const offsets = offsetValues.map((value, index) => [value, (offsetLabels[period] || offsetLabels[""])[index]]);
            w('<span class="find date-period"><select' + A(Object.assign({ name: name + "_poffset", id: id + "_poffset" }, common)) + ">" + empty +
                offsets.map((item) => option(item[0], item[1], offset)).join("") + "</select><select" +
                A(Object.assign({ name: name + "_period", id: id + "_period", "data-offset-labels": JSON.stringify(offsetLabels) }, common)) + ">" + empty +
                periods.map((item) => option(item[0], item[1], period)).join("") + "</select><input" +
                A({ type: "date", name: name + "_pdate", id: id + "_pdate", value: date, form: owner() }) + "></span>");
        };

        // A time-range: a from and a through text of date math, each offered the common times by a datalist.
        const timeRange = (n) => {
            const id = fid(n);
            const names = [at(n, "from-name") || "from", at(n, "thru-name") || "thru"];
            const value = (name, fallback) => { const v = ec.context.get(name); return v === null || v === undefined || v === "" ? x(fallback) : String(v); };
            const list = id + "_times";
            const hint = tip(n) || L("A time such as now-7d, now/d or 2026-11-01");
            const common = { type: "text", size: "16", list, title: hint, form: owner(), autocomplete: "off" };
            // each text named with the field's title, so two ranges on a form read apart ("First range From")
            const title = at(n.parent, "title") ? x(at(n.parent, "title")) + " " : "";
            const times = [["now", L("Now")], ["now-1h", L("1 hour ago")], ["now-24h", L("24 hours ago")], ["now-7d", L("7 days ago")],
                ["now-30d", L("30 days ago")], ["now-90d", L("90 days ago")], ["now/d", L("Today")], ["now-1d/d", L("Yesterday")],
                ["now/w", L("This week")], ["now/M", L("This month")], ["now/y", L("This year")]];
            w('<span class="find time-range"><datalist' + A({ id: list }) + ">" + times.map((time) => "<option" + A({ value: time[0], label: time[1] }) + "></option>").join("") +
                "</datalist><label><span>" + e(L("From")) + "</span> <input" + A(Object.assign({ name: names[0], id: id + "_from", "aria-label": title + L("From"), value: value(names[0], at(n, "default-from") || "now-7d") }, common)) +
                "></label> <label><span>" + e(L("Through")) + "</span> <input" + A(Object.assign({ name: names[1], id: id + "_thru", "aria-label": title + L("Through"), value: value(names[1], at(n, "default-thru") || "now") }, common)) +
                "></label></span>");
        };

        const rangeFind = (n) => {
            const name = fnm(n);
            const id = fid(n);
            const common = { type: "text", size: at(n, "size") || "10", maxlength: at(n, "maxlength") || null, title: tip(n), form: owner() };
            const from = ec.context.get(name + "_from") || at(n, "default-value-from");
            const thru = ec.context.get(name + "_thru") || at(n, "default-value-thru");
            w('<span class="find range-find"><label><span>' + e(L("From")) + "</span> <input" + A(Object.assign({ name: name + "_from", id: id + "_from", value: from }, common)) +
                "></label> <label><span>" + e(L("Thru")) + "</span> <input" + A(Object.assign({ name: name + "_thru", id: id + "_thru", value: thru }, common)) + "></label></span>");
        };

        const textFind = (n) => {
            const name = fnm(n);
            const operator = at(n, "default-operator") || "contains";
            const hide = at(n, "hide-options");
            let out = '<span class="find text-find">';
            if (hide === "true" || hide === "operator") out += "<input" + A({ type: "hidden", name: name + "_op", value: operator, form: owner() }) + ">";
            else {
                out += '<label class="inline"><input' + A({ type: "checkbox", name: name + "_not", value: "Y", checked: param(name + "_not") === "Y" ? true : null, form: owner() }) + "> " + e(L("Not")) + "</label>";
                out += "<select" + A({ name: name + "_op", form: owner() }) + ">" + [["equals", "Equals"], ["like", "Like"], ["contains", "Contains"], ["begins", "Begins With"], ["empty", "Empty"]]
                    .map((item) => "<option" + A({ value: item[0], selected: operator === item[0] ? true : null }) + ">" + e(L(item[1])) + "</option>").join("") + "</select>";
            }
            out += "<input" + A({ type: "text", name, value: sri.getFieldValueString(n), size: at(n, "size") || "30", maxlength: at(n, "maxlength") || null, id: fid(n), title: tip(n), form: owner() }) + ">";
            const ignoreCase = param(name + "_ic") === "Y" || !at(n, "ignore-case") || at(n, "ignore-case") === "true";
            if (hide === "true" || hide === "ignore-case") out += "<input" + A({ type: "hidden", name: name + "_ic", value: "Y", form: owner() }) + ">";
            else out += '<label class="inline"><input' + A({ type: "checkbox", name: name + "_ic", value: "Y", checked: ignoreCase ? true : null, form: owner() }) + "> " + e(L("Ignore Case")) + "</label>";
            w(out + "</span>");
        };

        // ---- options ----

        const dropDown = (n) => {
            const id = fid(n);
            const name = fnm(n);
            const multiple = xn(at(n, "allow-multiple")) === "true";
            const dyn = first(n, "dynamic-options");
            const serverSearch = !!dyn && $F.serverSearch(at(dyn, "server-search"));
            const allowEmpty = $F.allowEmpty(xn(at(n, "allow-empty")), !!n.parent && n.parent.name === "header-field");
            const combo = at(n, "combo-box") === "true";
            const options = sri.getFieldOptions(n);
            let current = sri.getFieldValuePlainString(fieldOf(n), "");
            if (!current) current = xn(at(n, "no-current-selected-key"));
            if (current.indexOf("[") === 0) current = current.substring(1, current.length - 1).replace(/ /g, "");
            const currentList = current.split(",");
            if (multiple) current = "";
            else current = currentList[0];
            let description = options.get(current);
            const optionsHasCurrent = !!description;
            if (!optionsHasCurrent && at(n, "current-description")) description = x(at(n, "current-description"));
            else if (!optionsHasCurrent && dyn && current && !multiple) {
                description = sri.getFieldTransitionValue(at(dyn, "transition"), dyn, current, at(dyn, "label-field") || "label", false);
            }
            const check = validate(n.parent);
            const enhance = dyn || multiple || combo;
            if (enhance) lib("tom-select");
            let attrs = {
                name, id, class: xn(at(n, "style")) || null, multiple: multiple || null, size: at(n, "size") || null, required: check.required || null,
                title: tip(n), form: owner(), "data-ts": enhance ? (dyn ? "remote" : "select") : null, "data-combo": combo ? true : null,
                "data-search": serverSearch ? true : null
            };
            if (dyn) {
                attrs = Object.assign(attrs, remote(dyn, at(dyn, "transition")), {
                    "data-min": serverSearch ? String($F.minLength(at(dyn, "min-length"))) : null, "data-delay": at(dyn, "delay") || null,
                    "data-label": at(dyn, "label-field") || null, "data-value": at(dyn, "value-field") || null,
                    "data-empty": allowEmpty ? true : null
                });
            }
            let out = "<select" + A(attrs) + ">";
            const option = (value, text, selected) => "<option" + A({ value, selected: selected ? true : null }) + ">" + e(text) + "</option>";
            if (!multiple) {
                if (current) {
                    if (at(n, "current") === "first-in-list") out += option(current, description || current, true) + option(current, "---", false);
                    else if (!optionsHasCurrent) out += option(current, description || current, true);
                }
                if (allowEmpty || options.size === 0) out += '<option value=""></option>';
            }
            options.forEach((text, key) => {
                const selected = multiple && currentList.length ? currentList.indexOf(key) >= 0 : current !== "" && current === key;
                out += option(key, text, selected);
            });
            out += "</select>";
            if (xn(at(n, "show-not")) === "true") {
                out += '<label class="inline"><input' + A({ type: "checkbox", name: name + "_not", value: "Y", checked: param(name + "_not") === "Y" ? true : null, form: owner() }) + "> " + e(L("Not")) + "</label>";
            }
            if (multiple) out += "<input" + A({ type: "hidden", id: id + "_op", name: name + "_op", value: "in" }) + ">";
            w(out);
        };

        const checkOrRadio = (n, kind) => {
            const options = sri.getFieldOptions(n);
            let current = sri.getFieldValueString(n);
            if (!current) current = xn(at(n, "no-current-selected-key"));
            const id = fid(n);
            const name = fnm(n);
            const style = xn(at(n, "container-style"));
            const allChecked = xn(at(n, "all-checked"));
            let index = 0;
            options.forEach((text, key) => {
                const fullId = index > 0 ? id + "_" + index : id;
                index++;
                const checked = kind === "checkbox" ?
                    allChecked === "true" || (current !== "" && (current === key || current.indexOf(key) >= 0)) :
                    current !== "" && current === key;
                w("<span" + A({ id: fullId, class: kind === "checkbox" && style ? style : null }) + "><label><input" +
                    A({ type: kind, name, value: key, checked: checked || null, title: tip(n), form: owner() }) + ">" +
                    (text ? " <span>" + e(text) + "</span>" : "") + "</label></span>\n");
            });
        };

        // ---- display ----

        const currencyText = (value, unit, hideSymbol) =>
            hideSymbol ? ec.l10n.formatCurrencyNoSymbol(value, unit) : ec.l10n.formatCurrency(value, unit);

        // The tags a label or an editable's text is written in, the XSD's list: another type is a span, so a type is never
        // markup of its own (`type="img src=x @error=..."`).
        const LABEL_TAGS = new Set(["p", "pre", "code", "div", "span", "strong", "i", "h1", "h2", "h3", "h4", "h5", "h6", "dt", "dd"]);
        const labelTag = (n) => (LABEL_TAGS.has(at(n, "type")) ? at(n, "type") : "span");
        // encode="false" writes text as markup, but not while the screen stands at a preview's proposed text
        // (sri.isOverlaid()): the model's markup does not run in the application's origin (SEC-AI-82).
        const rawText = (n) => at(n, "encode") === "false" && !sri.isOverlaid();

        // The attributes of a display element, read once for each element: a unit's elements are made once and frozen, and
        // a form-list row reads every one of its cells again.
        const displays = new WeakMap();
        const displayOf = (n) => {
            let d = displays.get(n);
            if (!d) {
                const alsoHidden = at(n, "also-hidden");
                d = {
                    field: fieldOf(n), text: at(n, "text"), textMap: at(n, "text-map"), unit: at(n, "currency-unit-field"),
                    hideSymbol: at(n, "currency-hide-symbol") === "true", dyn: !!at(n, "dynamic-transition"),
                    alsoHidden: !alsoHidden || alsoHidden === "true", encode: at(n, "encode") !== "false", style: at(n, "style"),
                    tooltip: at(n.parent, "tooltip")
                };
                displays.set(n, d);
            }
            return d;
        };

        const display = (n) => {
            const d = displayOf(n);
            const alsoHidden = d.alsoHidden && !st.skipForm;
            const id = alsoHidden || d.dyn ? fid(n) : "";
            const dyn = d.dyn;
            const unit = d.unit;
            let value = "";
            if (d.text) {
                const map = d.textMap ? ec.resource.expression(d.textMap, "") : null;
                value = map ? ec.resource.expand(d.text, "", map) : ec.resource.expand(d.text, "");
                if (unit) value = currencyText(value, ec.resource.expression(unit, ""), d.hideSymbol);
            } else if (unit) {
                value = currencyText(sri.getFieldValue(d.field, ""), ec.resource.expression(unit, ""), d.hideSymbol);
            }
            // the value string, the plain value and its type (BigDecimal, Long...) of the field, from one lookup of it
            const texts = sri.getFieldValueTexts(n, !d.text && !unit);
            if (!d.text && !unit) value = texts[0];
            const body = value ? (d.encode || sri.isOverlaid() ? br(e(value)) : value) : "";
            // the value's type as a class, as Java's html display writes sri.getFieldValueClass; a class name needs no escaping
            const style = d.style ? xn(d.style) : "";
            let out = '<span class="display ' + texts[2] + (unit ? " currency" : "") + (style ? " " + e(style) : "") + '"' +
                (d.tooltip ? a1("title", xc(d.tooltip)) : "") + (dyn ? a1("id", id + "_display") : "") + ">" + body + "</span>";
            if (alsoHidden) {
                out += '<input type="hidden"' + a1("id", id) + a1("name", fnm(n)) + a1("value", dyn ? "" : texts[1]) + a1("form", owner()) + ">";
            }
            if (dyn) {
                const remoteAttrs = remote(n, at(n, "dynamic-transition"));
                out += "<span" + A(Object.assign({ hidden: true, "data-dynamic": id, "data-hidden": alsoHidden ? true : null }, remoteAttrs)) + "></span>";
            }
            w(out);
        };

        const displayEntity = (n) => {
            const value = sri.getFieldEntityValue(n) || "";
            const alsoHidden = (!at(n, "also-hidden") || at(n, "also-hidden") === "true") && !st.skipForm;
            const body = value ? (rawText(n) ? value : e(value).replace(/\n/g, "<br>")) : "";
            // a status word (m-status), which a list cell keeps on its line
            w("<span" + A({ class: cls("display", /(^|\.)StatusItem$/.test(at(n, "entity-name")) ? "m-status" : null, xn(at(n, "style"))) }) + ">" + body + "</span>" +
                (alsoHidden ? "<input" + A({ type: "hidden", id: fid(n), name: fnm(n), value: sri.getFieldValuePlainString(fieldOf(n), "", true), form: owner() }) + ">" : ""));
        };

        // ---- links, images, labels ----

        const imageTag = (img) => {
            const src = sri.makeUrlByType(at(img, "url"), at(img, "url-type") || "content", img, "true").getUrlWithParams();
            return "<img" + A({
                src, alt: x(at(img, "alt") || "image"), id: at(img, "id") || null, width: at(img, "width") || null,
                height: at(img, "height") || null, class: xn(at(img, "style")) || null
            }) + ">";
        };

        const image = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const tag = imageTag(n);
            w(at(n, "hover") === "true" ? '<span class="hover-image">' + tag + tag.replace("<img", '<img class="hover"') + "</span>" : tag);
        };

        const label = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const type = labelTag(n);
            const map = at(n, "text-map") ? ec.resource.expression(at(n, "text-map"), "") : null;
            // an attribute written over several lines is one line of words, as its translations have it: a line end before an indent is
            // a space. A break that is meant (&#10;) stays, and so does a line end of a value.
            const words = type === "pre" || type === "code" ? at(n, "text") : (at(n, "text") || "").replace(/\n(?=[ \t])/g, " ");
            let text = map ? ec.resource.expand(words, "", map) : ec.resource.expand(words, "");
            if (!(String(text).trim() || at(n, "condition"))) return;
            if (!rawText(n)) {
                text = e(text);
                if (type !== "code" && type !== "pre") text = text.replace(/\n/g, "<br>");
            }
            w(menuItem("<" + type + A({ id: nodeId(n) || null, class: xn(at(n, "style")) || null, title: at(n, "tooltip") ? x(at(n, "tooltip")) : null }) + ">" + text + "</" + type + ">\n"));
        };

        // The attributes of a link element, read once for each element, as displayOf does: a form-list row reads its links
        // again on every row.
        const links = new WeakMap();
        const linkOf = (n) => {
            let l = links.get(n);
            if (!l) {
                l = {
                    condition: at(n, "condition"), entityName: at(n, "entity-name"), textMap: at(n, "text-map"), text: at(n, "text"),
                    image: first(n, "image"), icon: at(n, "icon"), encode: at(n, "encode") !== "false", url: at(n, "url"),
                    urlType: at(n, "url-type") || "transition", expand: at(n, "expand-transition-url") || "true",
                    passThrough: at(n, "pass-through-parameters") === "true", badge: at(n, "badge"), tooltip: at(n, "tooltip"),
                    confirmation: at(n, "confirmation"), style: at(n, "style"), urlNoparam: at(n, "url-noparam") === "true",
                    load: at(n, "dynamic-load-id"), target: at(n, "target-window"), btnType: at(n, "btn-type"), linkType: at(n, "link-type"),
                    recentAuth: at(n, "recent-auth"),
                    disableCondition: at(n, "disable-condition"), disableMessage: at(n, "disable-message"),
                    // a btn-type with ${ can differ by row, so it is expanded each time
                    btn: at(n, "btn-type").indexOf("${") >= 0 ? undefined : btnAttr(n)
                };
                links.set(n, l);
            }
            return l;
        };
        // an expression is this page's and this row's own, never the one kept with the element
        const asksFirst = (l) => xn(l.recentAuth) === "true";

        // The id of a link in a field: fid's, then the url, its parts read once for each element (a list asks it on every row).
        const linkFieldId = (n) => {
            const l = linkOf(n);
            if (l.fieldName === undefined) {
                l.fieldName = fname(n);
                l.formName = formName(n);
                // an expression url has no fixed text, so its id is the expression's names (`${fixUrl}` is `_fixUrl`)
                l.urlId = l.url.indexOf("${") >= 0 ? "_" + l.url.replace(/[^\w-]+/g, "_").replace(/^_+|_+$/g, "")
                    : "_" + l.url.replace(/\./g, "_");
            }
            return (st.fieldForm || xn(l.formName)) + "_" + l.fieldName + entry() + sec() + l.urlId;
        };

        // The id of one link of a field: the second link of a cell to one transition (Up and Down, Approve and Reject) has a number.
        // A button finds the form it posts by the id, so with one id for both the second would post what the first one does. A
        // disabled link and an anchor have the id too and count: Down's form is not looked for in a disabled Up. New at each
        // render's outermost unit, as renderTexts is, so a page has the same ids each time (Entity Watch compares its text).
        const linkFormId = (id) => {
            const count = (linkFormIds.get(id) || 0) + 1;
            linkFormIds.set(id, count);
            return count === 1 ? id : id + "_" + count;
        };

        // The link text and URL of a link element, or null when the link shows nothing; whether the link is disabled is asked
        // once, for the element and its form.
        const linkParts = (n) => {
            const l = linkOf(n);
            if (l.condition && !cond(l.condition)) return null;
            let text;
            if (l.entityName) text = sri.getFieldEntityValue(n);
            else {
                const map = l.textMap ? ec.resource.expression(l.textMap, "") : null;
                text = map ? ec.resource.expand(l.text, "", map) : xc(l.text);
            }
            if (text === "null" || text === null || text === undefined) text = "";
            const img = l.image;
            if (!(text || img || l.icon)) return null;
            if (l.encode || sri.isOverlaid()) text = e(text);
            let url = sri.makeUrlByType(l.url, l.urlType, n, l.expand);
            if (l.passThrough) url = url.addParameters(sri.getScreenUrlInstance().getPassThroughParameterMap());
            // link-type anchor and anchor-button are anchors whatever the URL (sri.isAnchorLink's first rule)
            const anchor = l.linkType === "anchor" || l.linkType === "anchor-button" || sri.isAnchorLink(n, url);
            // disable-condition: shown, not followed, with disable-message as the reason (as a link the user may not reach)
            const unavailable = !!l.disableCondition && cond(l.disableCondition);
            return { text, url, img, anchor, disabled: unavailable || url.getDisableLink(), reason: unavailable ? x(l.disableMessage) || null : null };
        };

        const linkContent = (n, text, img) => {
            const l = linkOf(n);
            let iconClass = l.icon;
            if (!iconClass && l.text) iconClass = themeIcon(l.text);
            iconClass = xn(iconClass);
            const badge = xc(l.badge);
            return icon(iconClass) + (img ? imageTag(img) : text) + (badge ? ' <span class="badge">' + e(badge) + "</span>" : "");
        };

        const btnAttr = (n) => (at(n, "link-type") === "anchor" ? null : at(n, "link-type") === "hidden-form-link" ? "plain" : xn(at(n, "btn-type")) || "primary");

        // The element that follows the link: an anchor, or for a transition with actions a button for its form.
        const linkElement = (n, parts, formId) => {
            const l = linkOf(n);
            const body = linkContent(n, parts.text, parts.img);
            const tooltip = l.tooltip ? xc(l.tooltip) : null;
            const confirmation = xc(l.confirmation);
            const style = xn(l.style) || null;
            if (parts.disabled) {
                // the reason (disable-message) is its title and part of its name
                return "<a" + A({ href: "#", id: formId || null, class: cls("disabled", style), "data-btn": l.btn === undefined ? btnAttr(n) : l.btn, "aria-disabled": "true",
                    title: parts.reason, "aria-label": parts.reason ? (l.text ? x(l.text) + ": " : "") + parts.reason : null }) + ">" + body + "</a>";
            }
            if (parts.anchor) {
                const href = l.urlNoparam ? parts.url.url : parts.url.getUrlWithParams();
                const load = l.load;
                return "<a" + A({
                    href: load ? parts.url.getUrlWithParams() : href, id: formId || null, target: l.target || null,
                    "data-confirm": confirmation || null, class: style, "data-btn": st.textLinks ? null : l.btn === undefined ? btnAttr(n) : l.btn, title: tooltip, "data-load-into": load || null,
                    "data-recent-auth": asksFirst(l) && parts.url.isTransition() ? true : null, accesskey: accessKey(n)
                }) + ">" + body + "</a>";
            }
            if (!formId) return "";
            return "<button" + A({
                type: "submit", form: formId, id: formId + "_button", "data-btn": xn(l.btnType) || "primary", class: style,
                "data-confirm": confirmation || null, title: tooltip, accesskey: accessKey(n)
            }) + ">" + body + "</button>";
        };

        // The form a transition link posts. With a form id it holds only the hidden fields and a button elsewhere points to it.
        const linkForm = (n, parts, formId) => {
            if (parts.disabled || parts.anchor) return "";
            // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
            const params = parts.url.getPostParameterMap();
            // the background-* attributes of a form-single; any of them posts the link in the background
            const reload = at(n, "background-reload-id") || null;
            const hide = at(n, "background-hide-id") || null;
            const message = at(n, "background-message") ? x(at(n, "background-message")) : null;
            const background = at(n, "background-submit") === "true" || !!(reload || hide || message);
            let out = "<form" + A({
                method: "post", action: parts.url.url, name: formId || null, id: formId || null, target: at(n, "target-window") || null,
                "data-bg": background ? true : null, "data-reload": reload, "data-msg": message, "data-hide": hide,
                "data-recent-auth": asksFirst(linkOf(n)) ? true : null
            }) + ">" +
                "<input" + A({ type: "hidden", name: "moquiSessionToken", value: token() }) + ">";
            Object.keys(params).forEach((key) => { out += "<input" + A({ type: "hidden", name: key, value: params[key] === null || params[key] === undefined ? "" : params[key] }) + ">"; });
            if (!formId) {
                const confirmation = x(at(n, "confirmation"));
                const img = first(n, "image");
                if (img) {
                    out += "<input" + A({ type: "image", src: sri.makeUrlByType(at(img, "url"), at(img, "url-type") || "content", null, "true").url, alt: at(img, "alt") || null, "data-confirm": confirmation || null }) + ">";
                } else {
                    out += "<button" + A({
                        type: "submit", "data-btn": btnAttr(n) || "plain", class: xn(at(n, "style")) || null, "data-confirm": confirmation || null,
                        title: at(n, "tooltip") ? x(at(n, "tooltip")) : null, accesskey: accessKey(n)
                    }) + ">" + linkContent(n, parts.text, null) + "</button>";
                }
            }
            return out + "</form>";
        };

        const link = (n, inField) => {
            const parts = linkParts(n);
            if (!parts) {
                if (inField) w("&nbsp;");
                return;
            }
            if (inField) {
                const id = linkFormId(linkFieldId(n));
                const form = linkForm(n, parts, id);
                if (form) sri.appendToAfterScreenWriter(form);
                w(linkElement(n, parts, id));
                return;
            }
            const id = nodeId(n);
            const form = linkForm(n, parts, id);
            w(menuItem(form + linkElement(n, parts, id) + "\n"));
        };

        // As ScreenQvt.js: display-if-empty shows the placeholder to click, a select has its options in data-options (or from
        // the editable-load transition), and date and date-time edit in a date input.
        const editable = (n) => {
            const url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true");
            let text = ec.resource.expand(at(n, "text"), "");
            if (text === null || text === undefined || text === "null") text = "";
            const empty = !String(text).trim();
            if (empty && xn(at(n, "display-if-empty")) !== "true") return;
            const load = first(n, "editable-load");
            let loadUrl = null;
            if (load) loadUrl = sri.makeUrlByType(at(load, "transition"), "transition", load, "true");
            const type = labelTag(n);
            const widget = at(n, "widget-type") || "textarea";
            const options = [];
            if (widget === "select") sri.getFieldOptions(n).forEach((label, key) => options.push({ value: key, label }));
            w("<" + type + A({
                id: nodeId(n) || null, class: cls("editable", empty ? "editable-empty" : null), "data-url": url.url, "data-params": json(url.getParameterMap()), "data-name": at(n, "parameter-name") || "value",
                "data-widget": widget, "data-load-url": loadUrl ? loadUrl.url : null,
                "data-load-params": loadUrl ? json(loadUrl.getParameterMap()) : null, "data-options": options.length ? json(options) : null,
                "data-value": n.attrs && n.attrs.value !== undefined ? xn(at(n, "value")) : null, "data-empty": empty ? "true" : null, title: L("Click to edit")
            }) + ">" + (empty ? '<span class="muted">' + e(L("Click to edit")) + "</span>" : rawText(n) ? text : e(text).replace(/\n/g, "<br>")) + "</" + type + ">");
        };

        // ---- containers ----

        const dialogOpen = (n, id, text, extra) => {
            const iconClass = at(n, "icon") || "fa fa-share";
            // a dialog's tooltip is the button's title
            const tooltip = at(n, "tooltip") ? x(at(n, "tooltip")) : "";
            return "<button" + A({
                type: "button", id: id + "-button", "data-dialog": id, "data-btn": xn(at(n, "type")) || "primary", class: xn(at(n, "button-style")) || null,
                title: tooltip || text, "aria-label": text, accesskey: accessKey(n)
            }) + ">" + icon(iconClass) + e(text) + "</button>";
        };
        const dialogShell = (n, id, text, bodyAttrs, body, extra) =>
            "<dialog" + A(Object.assign({ id, class: extra, style: "--w:" + (at(n, "width") || "760") + "px" }, bodyAttrs.dialog || {})) + "><header><h4>" + e(text) +
            '</h4><button type="button" class="close" data-close aria-label="Close">&times;</button></header><div' + A(Object.assign({ class: "body" }, bodyAttrs.body || {})) + ">" + body;

        const containerDialog = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return false;
            const text = x(at(n, "button-text"));
            const id = nodeId(n);
            // disable-condition: the button shown disabled with its reason as its title, and no dialog
            if (at(n, "disable-condition") && cond(at(n, "disable-condition"))) {
                const reason = x(at(n, "disable-message"));
                w(menuItem("<button" + A({
                    type: "button", id: id + "-button", disabled: true, "data-btn": xn(at(n, "type")) || "primary", class: xn(at(n, "button-style")) || null,
                    title: reason || text, "aria-label": reason ? text + ": " + reason : text
                }) + ">" + icon(at(n, "icon") || "fa fa-share") + e(text) + "</button>\n"));
                return false;
            }
            w(dialogStart() + dialogOpen(n, id, text));
            w(dialogShell(n, id, text, { dialog: { "data-open": ec.context.get("_openDialog") === id ? true : null } }, "", "container-dialog") + "\n");
            return true;
        };

        const dynamicDialog = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const text = x(at(n, "button-text"));
            const id = nodeId(n);
            const url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true");
            w(menuItem(dialogOpen(n, id, text)));
            sri.appendToAfterScreenWriter(dialogShell(n, id, text, {
                dialog: { "data-load": url.getUrlWithParams(), "data-open": ec.context.get("_openDialog") === id ? true : null }
            }, '<span class="loading">' + e(L("Loading")) + "...</span>", "dynamic-dialog") + "</div></dialog>\n");
        };

        const dynamicContainer = (n) => {
            const id = nodeId(n);
            const url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true").addParameter("_dynamic_container_id", id);
            w("<div" + A({ id, "data-load": url.getUrlWithParams() }) + '><span class="loading">' + e(L("Loading")) + "...</span></div>\n");
        };

        const tree = (n) => {
            let url;
            let items;
            if (at(n, "transition")) {
                url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true");
                items = url.url;
            } else {
                url = sri.makeUrlByType("actions", "transition", n, "true");
                items = url.url + "/" + at(n, "name");
            }
            const params = Object.assign({}, url.getParameterMap());
            if (at(n, "open-path")) params.treeOpenPath = xn(at(n, "open-path"));
            w("<div" + A({ id: at(n, "name"), class: "tree", "data-url": items, "data-params": json(params) }) + "></div>\n");
        };

        const menuLink = (item) => {
            const title = ec.resource.expand(item.title, "");
            let img = '<i class="fa fa-link"></i> ';
            if (item.image) {
                if (item.imageType === "icon") img = icon(item.image);
                else if (item.imageType === "url-plain") img = '<img src="' + e(item.image) + '" alt="' + e(title) + '" width="18"> ';
                else img = '<img src="' + e(sri.buildUrl(item.image).url) + '" alt="' + e(title) + '" height="18"> ';
            }
            return { title, html: "<a" + A({ href: item.disabled ? "#" : item.url }) + ">" + img + e(title) + "</a>" };
        };

        // a menu group (the item's group, a menu-group): the first of a run of items that share one is preceded by a caption, as the
        // browser's and the terminal's drawers draw it; a plain list item with no link (a list's items stay list items)
        const groupCaption = (items, index) => {
            const group = items[index].group;
            if (!group || (index > 0 && items[index - 1].group === group)) return "";
            return '<li class="menu-group">' + e(group) + "</li>";
        };

        const popupMenu = (n, moveTo) => {
            const menuId = at(n, "id") || "subscreensMenu";
            const title = ec.resource.expand(at(n, "title") || sri.getActiveScreenDef().getDefaultMenuName() || "Menu", "");
            let out = "<details" + A({ id: menuId, class: "menu", "data-move-to": at(n, "header-menus-id") || moveTo }) + "><summary>" + e(title) + " <i class=\"fa fa-chevron-right\"></i></summary><ul>";
            sri.getMenuItems().forEach((item, index, items) => {
                out += groupCaption(items, index) + "<li" + A({ class: item.inPath ? "active" : null }) + ">" + menuLink(item).html + "</li>";
            });
            w(out + "</ul></details>\n");
        };

        const crumb = (n, menuId) => {
            const title = ec.resource.expand(at(n, "title") || sri.getActiveScreenDef().getDefaultMenuName() || "Menu", "");
            w("<a" + A({ id: menuId + "-crumb", class: "crumb", href: sri.buildUrl(".").url, "data-move-to": "navbar-menu-crumbs" }) + ">" + e(title) + ' <i class="fa fa-chevron-right"></i></a>\n');
        };

        const subscreensMenu = (n) => {
            if (ec.context.get("hideNav") === "true") return;
            const type = at(n, "type");
            if (type === "popup") return popupMenu(n, "header-menus");
            if (type === "popup-tree") return;
            if (sri.activeInCurrentMenu) {
                const items = sri.getMenuItems();
                let out = "<nav" + A({ id: at(n, "id") || null, class: "tabs" }) + "><ul>";
                items.forEach((item, index) => {
                    const title = ec.resource.expand(item.title, "");
                    out += groupCaption(items, index) + "<li" + A({ class: item.disabled ? "disabled" : item.inPath ? "active" : null }) + ">" +
                        (item.disabled ? e(title) : '<a href="' + e(item.url) + '">' + e(title) + "</a>") + "</li>";
                });
                w(out + "</ul></nav>\n");
            }
            crumb(n, at(n, "id") || "subscreensMenu");
        };

        const subscreensPanel = (n) => {
            const isDynamic = at(n, "dynamic") === "true" && !!at(n, "id");
            const hideNav = ec.context.get("hideNav") === "true";
            const menuId = at(n, "id") ? at(n, "id") + "-menu" : "subscreensPanelMenu";
            const type = at(n, "type");
            if (type === "popup") {
                if (!hideNav) popupMenu(n, "header-menus");
                sri.renderSubscreen();
                return;
            }
            // the html fallback of a wizard: its steps as a numbered sequence of links, the active step, and Back and Next links (the
            // step's own form posts to its transition); of a stack: a breadcrumb back to its first subscreen
            if (type === "wizard" || type === "stack") {
                const items = sri.getMenuItems().filter((item) => !item.disabled);
                const active = Math.max(0, items.findIndex((item) => item.inPath));
                const title = (item) => e(ec.resource.expand(item.title, ""));
                if (type === "wizard") {
                    w("<nav" + A({ id: at(n, "id") || null, class: "wizard" }) + "><ol>");
                    items.forEach((item, index) => {
                        const state = index < active ? "done" : index === active ? "active" : null;
                        w("<li" + A({ class: state }) + ">" + (index === active ? "<span>" + title(item) + "</span>" : '<a href="' + e(item.url) + '">' + title(item) + "</a>") + "</li>");
                    });
                    w("</ol></nav>\n");
                } else if (items.length && active > 0) {
                    w("<nav" + A({ id: at(n, "id") || null, class: "stack-crumbs" }) + '><a href="' + e(items[0].url) + '">' + title(items[0]) + "</a> &rsaquo; <span>" +
                        title(items[active]) + "</span></nav>\n");
                }
                w('<div class="' + (type === "wizard" ? "wizard-step" : "stack-active") + '">');
                sri.renderSubscreen();
                w("</div>\n");
                if (type === "wizard" && items.length) {
                    w('<nav class="wizard-nav">' + (active > 0 ? '<a data-btn="default" href="' + e(items[active - 1].url) + '">' + e(L("Back")) + "</a>" : "<span></span>") +
                        (active < items.length - 1 ? '<a data-btn="primary" href="' + e(items[active + 1].url) + '">' + e(L("Next")) + "</a>" : "") + "</nav>\n");
                }
                return;
            }
            const items = sri.getMenuItems();
            const displayMenu = sri.activeInCurrentMenu && !hideNav;
            w("<div" + A({ id: at(n, "id") ? at(n, "id") + "-tabpanel" : null, class: "tabpanel" }) + ">");
            if (items.length > 1 && displayMenu) {
                w("<nav" + A({ id: at(n, "id") ? menuId : null, class: "tabs", "data-dynamic": isDynamic ? at(n, "id") + "-active" : null }) + "><ul>");
                items.forEach((item, index) => {
                    const title = ec.resource.expand(item.title, "");
                    w(groupCaption(items, index));
                    const url = isDynamic ? sri.buildUrl(item.name).addParameter("lastStandalone", "true").getUrlWithParams() : null;
                    w("<li" + A({ class: item.disabled ? "disabled" : item.inPath ? "active" : null }) + "><a" + A({ href: item.disabled ? "#" : item.url, "data-load-url": isDynamic ? url : null }) + ">" + e(title) + "</a></li>");
                });
                w("</ul></nav>");
            }
            if (!hideNav) crumb(n, menuId);
            w(isDynamic ? '<div id="' + e(at(n, "id")) + '-active">' : "");
            sri.renderSubscreen();
            w(isDynamic ? "</div>" : "");
            w("</div>\n");
        };

        // ---- forms ----

        // What the app's page was opened for, as the end of a url that has a parameter before it (a saved find's).
        const pageQuery = () => {
            const params = sri.getScreenUrlInstance().getPageParameterMap();
            return Object.keys(params).map((key) => "&" + encodeURIComponent(key) + "=" + encodeURIComponent(params[key])).join("");
        };

        const hiddenInput = (name, value, form) => "<input" + A({ type: "hidden", name, value, form: form || null }) + ">";

        // fieldNames: the form's fields, as the node arrives bare, without its children.
        const formOpen = (n, upload, fieldNames) => {
            st.formName = at(n, "name");
            // Read again for each form: the runtime outlives a render.
            st.validationErrors = undefined;
            st.owner = at(n, "owner-form");
            st.skipForm = false;
            const skipStart = at(n, "skip-start") === "true" || !!st.owner;
            const url = sri.makeUrlByType(at(n, "transition"), "transition", null, "true");
            const formId = xn(at(n, "name")) + sec();
            st.fieldForm = formId;
            let out = "";
            if (!skipStart) {
                out += "<form" + A({
                    name: formId, id: formId, method: "post", action: url.url, enctype: upload ? "multipart/form-data" : null,
                    "data-bg": at(n, "background-submit") === "true" ? true : null, "data-reload": xn(at(n, "background-reload-id")) || null,
                    "data-msg": at(n, "background-message") || null, "data-hide": xn(at(n, "background-hide-id")) || null,
                    "data-exclude-empty-fields": at(n, "exclude-empty-fields") === "true" ? "true" : null,
                    "data-focus": xn(at(n, "focus-field")) || null, "data-recent-auth": xn(at(n, "recent-auth")) === "true" ? true : null
                }) + ">" + hiddenInput("moquiFormName", at(n, "name")) + hiddenInput("moquiSessionToken", token());
                const stamp = sri.getNamedValuePlain("lastUpdatedStamp", n);
                if (stamp) out += hiddenInput("lastUpdatedStamp", stamp);
            }
            // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
            const said = skipStart ? null : url.getFormPageValues(fieldNames || [], false);
            if (said) out += hiddenInput("moquiPageValues", said);
            // what the app's page was opened for goes with every form (docs/ui/Qvt-Client.md, Page parameters)
            const params = Object.assign(url.getPageParameterMap(), at(n, "pass-through-parameters") === "true" ? sri.getScreenUrlInstance().getPassThroughParameterMap() : null);
            Object.keys(params).forEach((key) => {
                // a parameter the form has a field for is posted by the field, not twice
                if (!(fieldNames || []).includes(key)) out += hiddenInput(key, params[key] === null || params[key] === undefined ? "" : params[key]);
            });
            out += "<fieldset" + A({ disabled: url.getDisableLink() ? true : null }) + ">";
            // A form the user may not submit says why its fields are disabled.
            if (url.getDisableLink()) out += '<p class="text-muted" role="note">' + e(L("You do not have permission to submit this form, so its fields are read-only.")) + "</p>";
            w(out);
        };

        const formClose = (n) => {
            w("</fieldset>" + (at(n, "skip-end") === "true" || at(n, "owner-form") ? "" : "</form>") + "\n");
            reset();
        };

        // What the last submit left for a field of this form, as Java's form macros show a validation error: each, once.
        const fieldError = (name) => {
            if (st.validationErrors === undefined) st.validationErrors = (ec.web && ec.web.savedValidationErrors) || [];
            const found = st.validationErrors.filter((v) => v.field === name && (!v.form || v.form === st.formName)).map((v) => v.message);
            return found.length ? Array.from(new Set(found)).join("; ") : null;
        };
        // A visible-when or require-when as the JSON moqui-form-when.js reads: the form, the field, the operator and the
        // values (mr-xml-form.xsd WhenAttributes).
        const whenData = (when) => {
            if (!when) return null;
            let value = at(when, "from") ? ec.resource.expression(at(when, "from"), "") : ec.resource.expandNoL10n(at(when, "value"), "");
            if (value === null || value === undefined) value = "";
            const values = typeof value === "string" ? value.split(",").map((part) => part.trim()) : Array.from(value).map(String);
            return JSON.stringify({ form: st.owner || st.fieldForm, field: at(when, "field"), operator: at(when, "operator") || "equals", values });
        };
        const whenAttrs = (whens) => {
            if (!whens || (!whens.v && !whens.r)) return "";
            if (footer_scripts) footer_scripts.add("/js/moqui-form-when.js");
            return A({ "data-visible-when": whenData(whens.v), "data-require-when": whenData(whens.r) });
        };
        // A form-single field: the label and a box for the widgets. Returns what to close. whens: its visible-when and
        // require-when ({v, r}), written on the box for moqui-form-when.js.
        const fieldOpen = (name, title, isSubmit, containerStyle, big, whens) => {
            st.fieldForm = st.fieldForm || xn(st.formName);
            const forId = st.fieldForm + "_" + name + entry() + sec();
            const style = cls(containerStyle || null);
            const lc = st.labelCols ? " style=\"--lc:" + e(st.labelCols) + '"' : "";
            const error = isSubmit ? null : fieldError(name);
            const invalid = error ? " data-invalid" : "";
            const when = whenAttrs(whens);
            if (big) {
                w('<div class="big-item"><div class="field"' + when + invalid + lc + ">" + (title && !isSubmit ? '<label for="' + e(forId) + '">' + e(title) + "</label>" : "") + "<div" + A({ class: cls("widget", style) }) + ">");
                return { error };
            }
            if (isSubmit) {
                w('<div class="field" data-submit' + when + lc + '><span class="label"></span><div' + A({ class: cls("widget", style) }) + ">");
                return { error };
            }
            if (title || when) {
                w('<div class="field"' + when + invalid + lc + ">" + (title ? '<label for="' + e(forId) + '">' + e(title) + "</label>" : '<span class="label"></span>') + "<div" + A({ class: cls("widget", style) }) + ">");
                return { error };
            }
            if (error) w('<div class="field-error" role="alert">' + e(error) + "</div>");
            return 0;
        };
        const fieldClose = (opened, big) => {
            if (!opened) return;
            if (opened.error) w('<div class="field-error" role="alert">' + e(opened.error) + "</div>");
            w(big ? "</div></div></div>\n" : "</div></div>\n");
        };

        const rowOpen = (kind, style, n) => w("<div" + A({ id: n ? nodeId(n) || null : null, class: cls(kind, xn(style) || null) }) + ">");
        const colOpen = (n) => w("<div" + A({
            id: nodeId(n) || null, class: cls("col", xn(at(n, "style")) || null), style: ["lg", "md", "sm", "xs"].filter((k) => xn(at(n, k)) && xn(at(n, k)) !== "null").map((k) => "--" + k + ":" + xn(at(n, k))).concat(at(n, "label-cols") ? ["--lc:" + at(n, "label-cols")] : []).join(";") || null
        }) + ">");

        const fieldGroup = (n) => {
            const title = L(at(n, "title") || "") || "";
            if (st.accordion) {
                st.accIndex++;
                const active = String(st.accIndex) === st.accActive;
                w("<details" + A({ class: "panel", name: st.accordion, open: active ? true : null }) + "><summary>" + e(title || "Fields") + '</summary><div class="body' + (at(n, "style") ? " " + e(at(n, "style")) : "") + '">');
            } else if (at(n, "box") === "true") {
                w('<section class="box" data-type="default"><header><h5>' + e(title || "Fields") + '</h5></header><div class="body' + (at(n, "style") ? " " + e(at(n, "style")) : "") + '">');
            } else {
                w('<div class="field-group' + (at(n, "style") ? " " + e(at(n, "style")) : "") + '">' + (title ? "<h5>" + e(title) + "</h5>" : ""));
            }
        };
        const fieldGroupClose = (n) => {
            w(st.accordion ? "</div></details>\n" : at(n, "box") === "true" ? "</div></section>\n" : "</div>\n");
        };

        // ---- form-list ----

        const pageUrl = (name, value) => sri.getScreenUrlInstance().cloneUrlInstance().addParameter(name, value).getUrlWithParams();

        const nav = (n, cols, cfg) => {
            const listName = at(n, "list");
            const formId = cfg.formId;
            const countValue = ec.context.get(listName + "Count");
            const maxIndex = ec.context.get(listName + "PageMaxIndex");
            // paginate and paginate-always-show expanded, as in every renderer (Big-Reviews1 4.5)
            const alwaysShow = xn(at(n, "paginate-always-show"));
            const paginated = xn(at(n, "paginate")) !== "false" && countValue !== null && countValue !== undefined && countValue > 0 &&
                (!alwaysShow || alwaysShow === "true" || maxIndex > 0);
            const savedFinds = cfg.savedFinds;
            const selectColumns = cfg.selectColumns;
            // an export alone is a tool too (COM-UI-006, as ScreenQvt.js nav)
            const exports = ["show-csv-button", "show-text-button", "show-pdf-button"].some((name) => at(n, name) === "true") ||
                (at(n, "show-xlsx-button") === "true" && ec.screen.isRenderModeValid("xlsx"));
            if (!(cfg.headerDialog || savedFinds || selectColumns || paginated || exports) || ec.context.get("hideNav") === "true") return;
            let out = '<tr class="nav-row"><th colspan="' + Math.max(cols.length, 1) + '"><nav>';
            if (savedFinds) {
                const finds = sri.getUserFormListFinds(at(n, "name"));
                if (finds.length) {
                    const active = ec.context.get("formListFindId") || "";
                    const base = sri.getScreenUrlInstance().url.split("?")[0];
                    out += "<select" + A({ class: "saved-find", id: formId + "_QuickSavedFind", "data-saved-finds": true, "aria-label": L("Saved Finds") }) +
                        "><option" + A({ value: "", disabled: true, selected: !finds.some((find) => find.formListFind.formListFindId === active) ? true : null }) + ">" + e(L("Saved Finds")) + "</option>" +
                        "<option" + A({ value: "_clear", "data-url": base + "?formListFindId=_clear" + pageQuery() }) + ">" + e(L("Clear Current Find")) + "</option>";
                    finds.forEach((find) => {
                        const id = find.formListFind.formListFindId;
                        out += "<option" + A({ value: id, "data-url": base + "?formListFindId=" + encodeURIComponent(id) + pageQuery(), selected: id === active ? true : null }) + ">" + e(find.description || id) + "</option>";
                    });
                    out += "</select>";
                }
            }
            if (cfg.headerDialog || savedFinds) {
                out += "<button" + A({ type: "button", "data-dialog": formId + "_hdialog", title: L("Find Options") }) + '><i class="fa fa-share"></i> ' + e(L("Find Options")) + "</button>";
            }
            if (selectColumns) {
                out += "<button" + A({ type: "button", "data-dialog": formId + "_SelColsDialog", title: L("Columns") }) + '><i class="fa fa-share"></i> ' + e(L("Columns")) + "</button>";
            }
            if (paginated) {
                const index = ec.context.get(listName + "PageIndex");
                const lowLink = Math.max(index - 3, 0);
                const highLink = Math.min(index + 3, maxIndex);
                out += '<ul class="pagination">';
                const arrow = (target, icon_, on) => (on ? '<li><a href="' + e(pageUrl("pageIndex", target)) + '"><i class="fa ' + icon_ + '"></i></a></li>' : '<li><span><i class="fa ' + icon_ + '"></i></span></li>');
                out += arrow(0, "fa-fast-backward", index > 0) + arrow(index - 1, "fa-backward", index > 0);
                for (let i = lowLink; i < index; i++) out += '<li><a href="' + e(pageUrl("pageIndex", i)) + '">' + (i + 1) + "</a></li>";
                const pageText = ec.resource.expand(L("PaginationTemplate"), "", { curPageIndex: index, curPageMaxIndex: maxIndex, listName });
                out += '<li class="current"><a href="' + e(sri.getScreenUrlInstance().getUrlWithParams()) + '">' + e(pageText) + "</a></li>";
                for (let i = index + 1; i <= highLink; i++) out += '<li><a href="' + e(pageUrl("pageIndex", i)) + '">' + (i + 1) + "</a></li>";
                out += arrow(index + 1, "fa-forward", index < maxIndex) + arrow(maxIndex, "fa-fast-forward", index < maxIndex) + "</ul>";
                if (maxIndex > 4) {
                    const go = sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("pageIndex").removeParameter("moquiFormName").removeParameter("moquiSessionToken");
                    const goParams = go.getParameterMap();
                    out += "<form" + A({ id: formId + "_GoPage", method: "post", action: go.url, "data-gopage": maxIndex + 1 }) + ">" +
                        Object.keys(goParams).map((key) => hiddenInput(key, goParams[key])).join("") +
                        "<input" + A({ type: "number", name: "pageIndex", id: formId + "_GoPage_pageIndex", min: 1, max: maxIndex + 1, required: true, placeholder: L("Page #"), "aria-label": "Page Number" }) + ">" +
                        "<button type=\"submit\">" + e(L("Go##Page").replace(/##.*$/, "")) + "</button></form>";
                }
                if (at(n, "show-all-button") === "true" && countValue < 500) {
                    if (ec.context.get("pageNoLimit")) out += '<a data-btn="default" href="' + e(sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("pageNoLimit").getUrlWithParams()) + '">' + e(L("Paginate")) + "</a>";
                    else out += '<a data-btn="default" href="' + e(pageUrl("pageNoLimit", "true")) + '">' + e(L("Show All")) + "</a>";
                }
            }
            const asks = xn(at(n, "recent-auth")) === "true" ? " data-recent-auth" : "";
            if (at(n, "show-csv-button") === "true") {
                const csv = sri.getScreenUrlInstance().cloneUrlInstance().addParameter("renderMode", "csv").addParameter("pageNoLimit", "true").addParameter("lastStandalone", "true").addParameter("saveFilename", at(n, "name") + ".csv");
                out += '<a data-btn="default" href="' + e(csv.getUrlWithParams()) + '"' + asks + '>' + e(L("CSV")) + "</a>";
            }
            if (at(n, "show-xlsx-button") === "true" && ec.screen.isRenderModeValid("xlsx")) {
                const xlsx = sri.getScreenUrlInstance().cloneUrlInstance().addParameter("renderMode", "xlsx").addParameter("pageNoLimit", "true").addParameter("lastStandalone", "true").addParameter("saveFilename", at(n, "name") + ".xlsx");
                out += '<a data-btn="default" href="' + e(xlsx.getUrlWithParams()) + '"' + asks + '>' + e(L("XLSX")) + "</a>";
            }
            if (at(n, "show-text-button") === "true") {
                out += "<button" + A({ type: "button", "data-dialog": formId + "_TextDialog", title: L("Text") }) + '><i class="fa fa-share"></i> ' + e(L("Text")) + "</button>";
            }
            if (at(n, "show-pdf-button") === "true") {
                // the page as a PDF: /fop renders the screen at the rest of the path as html-print and sends the PDF
                const print = sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("renderMode").removeParameter("lastStandalone").addParameter("pageNoLimit", "true");
                out += '<a data-btn="default" target="_blank" href="' + e("/fop" + print.pathWithParams) + '">' + e(L("Print")) + "</a>";
            }
            w(out + "</nav></th></tr>\n");
        };

        // What every form of a list posts: what the app's page was opened for, but for the names in own (the fields that post
        // it themselves), and the list's hidden parameters.
        const hiddenParams = (n, own) => {
            const out = sri.getScreenUrlInstance().getPageParameterMap();
            (own || []).forEach((name) => { delete out[name]; });
            return Object.assign(out, sri.getFormHiddenParameters(n));
        };
        const inputsOf = (map) => Object.keys(map).map((key) => hiddenInput(key, map[key])).join("");
        const namesOf = (fields, part) => (fields || []).filter((f) => f[part]).map((f) => f.name);

        const findDialog = (n, cols, cfg) => {
            const formId = cfg.formId;
            const savedFinds = cfg.savedFinds;
            const hiddenMap = hiddenParams(n, namesOf(cfg.summaryFields || cols.flat(), "find"));
            let out = '<dialog id="' + e(formId) + '_hdialog" style="--w:800px"><header><h4>' + e(L("Find Options")) + '</h4><button type="button" class="close" data-close aria-label="Close">&times;</button></header><div class="body">';
            w(out);
            if (savedFinds) {
                const current = sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("pageIndex").removeParameter("moquiFormName").removeParameter("moquiSessionToken").removeParameter("formListFindId");
                const params = current.getParameterMap();
                const saveUrl = sri.buildUrl("formSaveFind").url;
                w("<h4>" + e(L("Saved Finds")) + "</h4>");
                // The user's saved finds: a link that applies one, and a form that updates it to the current parameters,
                // makes it the default of the screen or no longer, or deletes it.
                const finds = sri.getUserFormListFinds(at(n, "name"));
                if (finds.length) {
                    const activeId = ec.context.get("formListFindId") || "";
                    const defaultId = sri.getUserDefaultFormListFindId() || "";
                    const base = sri.getScreenUrlInstance().url.split("?")[0];
                    w('<ul class="saved-finds">');
                    finds.forEach((find) => {
                        const id = find.formListFind.formListFindId;
                        const label = (find.description || id) + (id === defaultId ? " (" + L("Default") + ")" : "");
                        w("<li" + A({ "data-active": id === activeId ? "" : null }) + "><a" + A({ href: base + "?formListFindId=" + encodeURIComponent(id) + pageQuery() }) + ">" + e(label) + "</a>" +
                            "<form" + A({ method: "post", action: saveUrl }) + ">" + hiddenInput("moquiSessionToken", token()) + hiddenInput("formLocation", sri.getSavedFindFullLocation(at(n, "name"))) +
                            hiddenInput("formListFindId", id) + Object.keys(params).map((key) => hiddenInput(key, params[key])).join("") +
                            (find.isByUserId === "true" && Object.keys(params).length ? '<button type="submit" data-btn="default">' + e(L("Update to Current")) + "</button>" : "") +
                            (id === defaultId ? '<button type="submit" name="ClearDefault" value="Y" data-btn="default">' + e(L("Clear Default")) + "</button>"
                                : '<button type="submit" name="MakeDefault" value="Y" data-btn="default">' + e(L("Make Default")) + "</button>") +
                            (find.isByUserId === "true" ? '<button type="submit" name="DeleteFind" value="Y" data-btn="danger" data-confirm="' + e(L("Delete") + " " + label + "?") + '">' + e(L("Delete")) + "</button>" : "") +
                            "</form></li>");
                    });
                    w("</ul>");
                }
                if (Object.keys(params).length) {
                    w("<form" + A({ id: formId + "_NewFind", method: "post", action: saveUrl }) + ">" + hiddenInput("moquiSessionToken", token()) + hiddenInput("formLocation", sri.getSavedFindFullLocation(at(n, "name"))) +
                        Object.keys(params).map((key) => hiddenInput(key, params[key])).join("") +
                        "<input" + A({ type: "text", name: "_findDescription", size: 40, placeholder: L("Description"), "aria-label": L("Description") }) + "><button type=\"submit\" data-btn=\"primary\">" + e(L("Save New Find")) + "</button></form>");
                } else w("<p>" + e(L("No find parameters, choose some to save a new find or update existing")) + "</p>");
            }
            if (cfg.headerDialog) {
                w("<h4>" + e(L("Find Parameters")) + '</h4><form name="' + e(cfg.headerFormId) + '" id="' + e(cfg.headerFormId) + '" method="post" action="' + e(sri.getCurrentScreenUrl().url) + '">' +
                    hiddenInput("moquiSessionToken", token()) + (ec.context.get("formListFindId") ? hiddenInput("formListFindId", ec.context.get("formListFindId")) : "") +
                    Object.keys(hiddenMap).map((key) => hiddenInput(key, hiddenMap[key])).join("") + "<fieldset>");
                w('<div class="field"><span class="label"></span><div class="widget"><button type="button" data-clear="' + e(cfg.headerFormId) + '">' + e(L("Clear Parameters")) + "</button></div></div>");
                // a field its hide condition hides is not offered to order by either
                const orderable = (cfg.summaryFields || cols.flat()).filter((f) => f.orderBy && !(f.hide && f.hide()));
                if (orderable.length) {
                    lib("tom-select");
                    w('<div class="field"><label for="' + e(cfg.headerFormId) + '_orderBySelect">' + e(L("Order By")) + '</label><div class="widget"><select multiple id="' + e(cfg.headerFormId) + '_orderBySelect" data-ts="select" data-orderby="' + e(cfg.headerFormId) + '_orderByField">' +
                        orderable.map((f) => {
                            const ci = f.orderBy === "case-insensitive" ? "^" : "";
                            return '<option value="' + e(ci + f.name) + '">' + e(f.title()) + " " + e(L("(Asc)")) + '</option><option value="' + e("-" + ci + f.name) + '">' + e(f.title()) + " " + e(L("(Desc)")) + "</option>";
                        }).join("") + "</select>" + hiddenInput("orderByField", ec.context.get("orderByField") || "").replace("<input", '<input id="' + e(cfg.headerFormId) + '_orderByField"') + "</div></div>");
                }
                st.owner = cfg.headerFormId;
                st.fieldForm = cfg.headerFormId;
                // nor to find by
                (cfg.summaryFields || cols.flat()).forEach((f) => { if (f.find && !(f.hide && f.hide())) f.dialogField(); });
                // find fields and no header-field submit: a Find submit of its own, as a declared one (plans/Parity-Diffs.md).
                // headerSubmit is the header-field's alone: submit falls back to the default-field, a row's submit.
                const findFields = cfg.summaryFields || cols.flat();
                if (!findFields.some((f) => f.headerSubmit) && findFields.some((f) => f.findField)) {
                    w('<div class="field"><span class="label"></span><div class="widget"><button type="submit" data-btn="primary">' + e(L("Find")) + "</button></div></div>");
                }
                st.owner = "";
                st.fieldForm = "";
                w("</fieldset></form>");
            }
            w("</div></dialog>\n");
        };

        const columnsDialog = (n, cols, allFields, cfg) => {
            lib("sortable");
            const formId = cfg.formId;
            const inColumns = new Set(cols.flat().map((f) => f.name));
            // a field its hide condition hides is not offered either, as its column is not shown
            const notIn = allFields.filter((f) => !inColumns.has(f.name) && !(f.hide && f.hide()));
            const item = (f) => '<li id="' + e(f.name) + '"><div>' + e(f.title()) + "</div></li>";
            let out = '<dialog id="' + e(formId) + '_SelColsDialog" style="--w:600px"><header><h4>' + e(L("Column Fields")) + '</h4><button type="button" class="close" data-close aria-label="Close">&times;</button></header><div class="body"><p>' +
                e(L("Drag fields to the desired column or do not display")) + '</p><ul id="' + e(formId) + '_SelColsSortable" data-sortable-tree="' + e(formId) + '_SelColsForm_columnsTree">' +
                '<li id="hidden"><div>' + e(L("Do Not Display")) + "</div>" + (notIn.length ? "<ul>" + notIn.map(item).join("") + "</ul>" : "<ul></ul>") + "</li>";
            cols.forEach((col, index) => { out += '<li id="column_' + index + '"><div>' + e(L("Column")) + " " + (index + 1) + "</div><ul>" + col.map(item).join("") + "</ul></li>"; });
            for (let i = cols.length; i < cols.length + 3; i++) out += '<li id="column_' + i + '"><div>' + e(L("Column")) + " " + (i + 1) + "</div><ul></ul></li>";
            out += "</ul><form" + A({ id: formId + "_SelColsForm", method: "post", action: sri.buildUrl("formSelectColumns").url }) + ">" + hiddenInput("moquiSessionToken", token()) + inputsOf(sri.getScreenUrlInstance().getPageParameterMap()) + hiddenInput("formLocation", at(n, "name")) +
                '<input type="hidden" id="' + e(formId) + '_SelColsForm_columnsTree" name="columnsTree" value="">' +
                '<button type="submit" name="SaveColumns" data-btn="primary">' + e(L("Save Columns")) + '</button> <button type="submit" name="ResetColumns" data-btn="primary">' + e(L("Reset to Default")) + "</button></form></div></dialog>\n";
            w(out);
        };

        const textDialog = (n, cfg) => {
            const formId = cfg.formId;
            const url = sri.getScreenUrlInstance();
            const params = url.getParameterMap();
            const row = (label, input) => '<div class="field"><label for="' + e(formId) + "_Text_" + input.name + '">' + e(L(label)) + '</label><div class="widget"><input' + A(Object.assign({ id: formId + "_Text_" + input.name }, input)) + "></div></div>";
            w('<dialog id="' + e(formId) + '_TextDialog" style="--w:600px"><header><h4>' + e(L("Export Fixed-Width Plain Text")) + '</h4><button type="button" class="close" data-close aria-label="Close">&times;</button></header><div class="body"><form' +
                A({ id: formId + "_Text", method: "post", action: url.url }) + ">" + hiddenInput("renderMode", "text") + hiddenInput("pageNoLimit", "true") + hiddenInput("lastStandalone", "true") +
                Object.keys(params).map((key) => hiddenInput(key, params[key])).join("") + "<fieldset>" +
                row("Line Characters", { type: "text", name: "lineCharacters", size: 4, value: "132" }) + row("Page Lines", { type: "text", name: "pageLines", size: 4, value: "88" }) +
                row("Line Wrap?", { type: "checkbox", name: "lineWrap", value: "true" }) + row("Save to Filename", { type: "text", name: "saveFilename", size: 40, value: at(n, "name") + ".txt" }) +
                '</fieldset><button type="submit" data-btn="default">' + e(L("Export Text")) + "</button></form></div></dialog>\n");
        };

        const th = (f, cfg) => {
            let out = "<th>";
            f.forEach((field) => {
                const sub = field.headerStyle;
                const align = field.align && field.align !== "left" ? field.align : null;
                out += "<div" + A({ class: cls("title", sub), "data-align": align }) + ">" + e(field.submit ? "" : field.title());
                if (field.orderBy) {
                    const insensitive = field.orderBy === "case-insensitive";
                    const current = String(ec.context.get("orderByField") || "").split(",").map(parseOrder)
                        .find((part) => part && part.name === field.name);
                    const asc = !!current && !current.descending;
                    const desc = !!current && current.descending;
                    const ascUrl = pageUrl("orderByField", (insensitive ? "^" : "") + field.name);
                    const descUrl = pageUrl("orderByField", "-" + (insensitive ? "^" : "") + field.name);
                    const ascLabel = L("Sort {field} ascending").replace("{field}", () => field.title());
                    const descLabel = L("Sort {field} descending").replace("{field}", () => field.title());
                    out += ' <span class="order-by"> <a' + A({ href: ascUrl, "aria-label": ascLabel, title: ascLabel,
                        class: asc ? "active" : null, "aria-current": asc ? "true" : null }) + '><i class="fa fa-caret-up" aria-hidden="true"></i></a> <a' +
                        A({ href: descUrl, "aria-label": descLabel, title: descLabel, class: desc ? "active" : null, "aria-current": desc ? "true" : null }) +
                        '><i class="fa fa-caret-down" aria-hidden="true"></i></a> </span>';
                }
                out += "</div>";
                if (field.find && !cfg.headerDialog) {
                    w(out);
                    out = "";
                    w("<div" + A({ class: cls("find-field", sub), "data-align": align }) + ">");
                    field.find();
                    w("</div>");
                }
            });
            w(out + "</th>");
        };

        // Runs a field's hidden widgets: one chain per field.
        const hiddenRows = (fields) => fields.forEach((cell) => cell());

        // view-tree when the tree is the view chosen (the view parameter, else the user's LIST_VIEW_ choice as qvt keeps it, else the first
        // of the views): the page's rows depth first under their parents (a row whose parent is not on the page at the top) and each one's
        // level from 0, a show-total row last; null otherwise
        const treeOrder = (info, n, tree) => {
            if (!tree) return null;
            const key = String(sri.getScreenUrlInstance().path || "").replace(/^\/(apps|qapps)(?=\/|$)/, "") + "#" + at(n, "name");
            const asked = String(ec.context.get("view") || "");
            const kept = String(ec.user.getPreference("LIST_VIEW_" + key) || "");
            const chosen = tree.views.includes(asked) ? asked : tree.views.includes(kept) ? kept : tree.views[0];
            if (chosen !== "tree") return null;
            const text = (value) => (value === null || value === undefined ? "" : String(value));
            const keys = [];
            const parents = [];
            const totals = [];
            for (let i = 0; i < info.count; i++) {
                sri.startFormListRow(info, i);
                try {
                    if (ec.context.get("_moquiRowType") === "total") totals.push(i);
                    keys.push(text(ec.context.get(tree.keyField)));
                    parents.push(text(ec.context.get(tree.parentField)));
                } finally {
                    sri.endFormListRow();
                }
            }
            const byKey = {};
            keys.forEach((rowKey, i) => { if (rowKey && !totals.includes(i)) byKey[rowKey] = i; });
            const kids = {};
            keys.forEach((rowKey, i) => {
                if (totals.includes(i)) return;
                const parent = parents[i] && parents[i] !== rowKey && byKey[parents[i]] !== undefined ? parents[i] : "";
                (kids[parent] = kids[parent] || []).push(i);
            });
            const order = [];
            const depth = [];
            const walk = (parent, level) => (kids[parent] || []).forEach((i) => {
                if (depth[i] !== undefined) return;
                order.push(i);
                depth[i] = level;
                if (keys[i]) walk(keys[i], level + 1);
            });
            walk("", 0);
            // a row in a loop of parents, and the totals, last
            keys.forEach((rowKey, i) => { if (depth[i] === undefined) { order.push(i); depth[i] = 0; } });
            return { order, depth };
        };

        const formList = (info, n, cols, cfg) => {
            const formId = xn(at(n, "name")) + sec();
            Object.assign(cfg, { formId, headerFormId: formId + "_header" });
            st.formName = at(n, "name");
            const skipStart = at(n, "skip-start") === "true";
            const skipEnd = at(n, "skip-end") === "true";
            const skipForm = $F.skipForm(at(n, "skip-form"), !!at(n, "transition"));
            const skipHeader = !skipStart && at(n, "skip-header") === "true";
            const needHeaderForm = !skipHeader && cfg.headerForm;
            cfg.headerDialog = needHeaderForm && $F.headerDialog(at(n, "header-dialog"));
            const multi = !skipForm && at(n, "multi") === "true";
            cfg.savedFinds = at(n, "saved-finds") === "true" && !sri.buildUrl("formSaveFind").getDisableLink();
            cfg.selectColumns = at(n, "select-columns") === "true" && !sri.buildUrl("formSelectColumns").getDisableLink();
            const shown = cols.map((col) => col.filter((f) => !f.hide || !f.hide())).filter((col) => col.length > 0);
            // The sub-list fields of an aggregated form-list have rows of their own under each main row.
            const visible = shown.map((col) => col.filter((f) => !f.sub)).filter((col) => col.length > 0);
            const subCols = shown.map((col) => col.filter((f) => f.sub)).filter((col) => col.length > 0);
            const listUrl = sri.makeUrlByType(at(n, "transition"), "transition", null, "false");
            // the rows' own forms: a field of the list may be what the page was opened for
            const hidden = hiddenParams(n, (cfg.allFields || []).map((f) => f.name));
            const hiddenInputs = () => inputsOf(hidden);
            const orderField = ec.context.get("orderByField");
            const orderInput = () => (orderField ? hiddenInput("orderByField", orderField) : "");
            st.multi = multi;
            st.skipForm = skipForm;
            st.fieldForm = formId;

            // The row forms sit outside the table and the inputs of a row point to its form.
            if (!(multi || skipForm) && info.count > 0) {
                // the inputs every row's form has, written once (the token and the list's hidden parameters do not change)
                // and what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
                const said = listUrl.getFormPageValues(cfg.rowFields.concat(Object.keys(hidden)), true);
                const rowInputs = hiddenInput("moquiSessionToken", token()) + hiddenInputs() + (said ? hiddenInput("moquiPageValues", said) : "");
                const rowAction = a1("method", "post") + a1("action", listUrl.url);
                for (let i = 0; i < info.count; i++) {
                    sri.startFormListRow(info, i);
                    try {
                        st.entry = String(i);
                        // as A writes name, id, method and action
                        w("<form" + a1("name", formId + "_" + i) + a1("id", formId + "_" + i) + rowAction +
                            (xn(at(n, "recent-auth")) === "true" ? " data-recent-auth" : "") + ">" + rowInputs);
                        hiddenRows(cfg.hiddenCells);
                        w("</form>\n");
                        st.entry = "";
                    } finally {
                        sri.endFormListRow();
                    }
                }
            }
            if (!skipStart) {
                if (needHeaderForm && !cfg.headerDialog) {
                    w("<form" + A({ name: cfg.headerFormId, id: cfg.headerFormId, method: "post", action: sri.getCurrentScreenUrl().url }) + ">" + hiddenInput("moquiSessionToken", token()) + orderInput() + inputsOf(hiddenParams(n, namesOf(cfg.allFields, "find"))));
                    st.owner = cfg.headerFormId;
                    cfg.hiddenHeaderCells.forEach((cell) => cell());
                    st.owner = "";
                    w("</form>\n");
                }
                const rowForm = (suffix, has, transition, mapName, cells) => {
                    if (!has || !transition) return;
                    const url = sri.makeUrlByType(transition, "transition", null, "false");
                    sri.pushSingleFormMapContext(mapName || "");
                    try {
                        st.entry = suffix;
                        w("<form" + A({ name: formId + "_" + suffix, id: formId + "_" + suffix, method: "post", action: url.url }) + ">" + hiddenInput("moquiSessionToken", token()) + orderInput() + hiddenInputs());
                        cells.forEach((cell) => cell());
                        w("</form>\n");
                        st.entry = "";
                    } finally {
                        sri.popContext();
                    }
                };
                rowForm("first", cfg.hasFirst, at(n, "transition-first-row"), at(n, "map-first-row"), cfg.hiddenFirstCells);
                rowForm("second", cfg.hasSecond, at(n, "transition-second-row"), at(n, "map-second-row"), cfg.hiddenSecondCells);
                rowForm("last", cfg.hasLast, at(n, "transition-last-row"), at(n, "map-last-row"), cfg.hiddenLastCells);
                if (multi) {
                    w("<form" + A({ name: formId, id: formId, method: "post", action: listUrl.url }) + ">" + hiddenInput("moquiFormName", at(n, "name")) + hiddenInput("moquiSessionToken", token()) + hiddenInput("_isMulti", "true") + hiddenInputs());
                    for (let i = 0; i < info.count; i++) {
                        sri.startFormListRow(info, i);
                        try {
                            st.entry = String(i);
                            hiddenRows(cfg.hiddenCells);
                            st.entry = "";
                        } finally {
                            sri.endFormListRow();
                        }
                    }
                    w("</form>\n");
                }
                if (!skipHeader) {
                    if (cfg.headerDialog || cfg.savedFinds) findDialog(n, shown, cfg);
                    if (cfg.selectColumns) columnsDialog(n, shown, cfg.allFields, cfg);
                    if (at(n, "show-text-button") === "true") textDialog(n, cfg);
                }
                w('<div class="table-wrap"><table' + A({ class: cls("form-list", xn(at(n, "style")) || null), id: formId + "_table" }) + ">");
                if (!skipHeader) {
                    w("<thead>");
                    nav(n, visible, cfg);
                    if (cfg.headerDialog && ec.context.get("hideNav") !== "true") {
                        // Java retains the summary header row even when no filters are active.
                        w('<tr><th colspan="' + Math.max(visible.length, 1) + '" style="font-weight: normal">');
                        let summary = "";
                        cfg.summaryFields.forEach((f) => {
                            if (!f.summary || (f.hide && f.hide())) return;
                            const text = f.summary();
                            if (text) summary += '<span class="filter"><strong>' + e(f.title()) + ":</strong> " + e(text) + "</span> ";
                        });
                        if (summary) {
                            w(summary + "<form" + A({ method: "post", action: sri.getCurrentScreenUrl().url }) + ">" + inputsOf(hiddenParams(n)) +
                                '<button type="submit" name="clearParameters" title="' + e(L("Clear")) + '"><i class="fa fa-remove"></i></button></form>');
                        }
                        w("</th></tr>");
                    }
                    st.owner = cfg.headerFormId;
                    w("<tr>");
                    visible.forEach((col) => th(col, cfg));
                    w("</tr>");
                    if (subCols.length) {
                        w('<tr class="sub-header"><td colspan="' + Math.max(visible.length, 1) + '"><table class="form-list-sub"><thead><tr>');
                        subCols.forEach((col) => th(col, cfg));
                        w("</tr></thead></table></td></tr>");
                    }
                    w("</thead>\n");
                    st.owner = "";
                }
                w("<tbody>\n");
                st.owner = formId;
            }
            const cells = (kind, suffix, mapName) => {
                sri.pushSingleFormMapContext(mapName || "");
                try {
                    st.owner = formId + "_" + suffix;
                    st.entry = suffix;
                    w('<tr class="' + suffix + '">');
                    visible.forEach((col) => {
                        w("<td>");
                        col.forEach((f) => { if (f[kind]) f[kind](); });
                        w("</td>");
                    });
                    w("</tr>\n");
                    st.entry = "";
                    st.owner = formId;
                } finally {
                    sri.popContext();
                }
            };
            if (cfg.hasFirst) cells("first", "first", at(n, "map-first-row"));
            if (cfg.hasSecond) cells("second", "second", at(n, "map-second-row"));
            const tree = treeOrder(info, n, cfg.tree);
            for (let place = 0; place < info.count; place++) {
                const i = tree ? tree.order[place] : place;
                sri.startFormListRow(info, i);
                if (cfg.bufferRows) rowBuf = "";
                try {
                    st.entry = String(i);
                    if (!(multi || skipForm)) st.owner = formId + "_" + i;
                    w("<tr" + a1("data-total", ec.context.get("_moquiRowType") === "total" ? "" : null) + a1("data-level", tree ? String(tree.depth[i] + 1) : null) + ">");
                    // indexed loops: each forEach callback is a call in the interpreter, for every cell of every row
                    const mode = multi ? 1 : 0;
                    for (let c = 0; c < visible.length; c++) {
                        const col = visible[c];
                        w(tree && c === 0 && tree.depth[i] ? '<td style="padding-left:' + (tree.depth[i] * 20 + 4) + 'px">' : "<td>");
                        for (let k = 0; k < col.length; k++) col[k].cell(mode);
                        w("</td>");
                    }
                    w("</tr>\n");
                    const subRows = subCols.length ? sri.formListSubRowCount(info, i) : 0;
                    if (subRows) {
                        w('<tr class="sub-rows"><td colspan="' + Math.max(visible.length, 1) + '"><table class="form-list-sub"><tbody>');
                        for (let j = 0; j < subRows; j++) {
                            sri.startFormListSubRow(info, i, j);
                            try {
                                st.entry = i + "_" + j;
                                w("<tr>");
                                subCols.forEach((col) => {
                                    w("<td>");
                                    col.forEach((f) => f.cell(multi ? 1 : 0));
                                    w("</td>");
                                });
                                w("</tr>");
                            } finally {
                                sri.endFormListSubRow();
                            }
                            st.entry = String(i);
                        }
                        w("</tbody></table></td></tr>\n");
                    }
                } finally {
                    if (rowBuf !== null) flushRow();
                    sri.endFormListRow();
                }
            }
            st.entry = "";
            st.owner = skipStart ? "" : formId;
            sri.safeCloseList(info);
            if (cfg.hasLast) cells("last", "last", at(n, "map-last-row"));
            if (!skipEnd) {
                if (multi && info.count > 0) {
                    w('<tr><td colspan="' + Math.max(visible.length, 1) + '">');
                    st.owner = formId;
                    cfg.finalCells.forEach((cell) => cell(2));
                    w("</td></tr>");
                }
                w("</tbody></table></div>\n");
            }
            st.owner = "";
            reset();
        };

        // A list cell for one field: a block with the container style and alignment of the field. The final row
        // of a multi form has none.
        const rowCellOpen = (style, align, final) => {
            if (final) return;
            // most cells have neither, and their div is the same text every time
            if (!style && (!align || align === "left")) w("<div>");
            else w("<div" + a1("class", style || null) + a1("data-align", align && align !== "left" ? align : null) + ">");
        };
        const rowCellClose = (final) => {
            if (!final) w("</div>");
        };

        // The text of a find widget for the line of active filters above a list.
        const valueText = (n) => {
            const type = n.name;
            const name = fnm(n);
            if (["display", "display-entity", "hidden", "ignored", "password", "reset", "submit", "text-area", "link", "label"].indexOf(type) >= 0) return "";
            if (type === "drop-down") {
                let current = sri.getFieldValuePlainString(fieldOf(n), "") || xn(at(n, "no-current-selected-key"));
                if (current.indexOf("[") === 0) current = current.substring(1, current.length - 1).replace(/ /g, "");
                if (!current) return "";
                const multiple = xn(at(n, "allow-multiple")) === "true";
                const values = current.split(",");
                if (!multiple) values.length = 1;
                const options = sri.getFieldOptions(n);
                const dynamic = first(n, "dynamic-options");
                const text = values.map((value) => {
                    if (dynamic && !first(n, "list-options")) {
                        return sri.getFieldTransitionValue(at(dynamic, "transition"), dynamic, value,
                            at(dynamic, "label-field") || "label", false) || value;
                    }
                    return options.get(value) || (!multiple && at(n, "current-description") ? x(at(n, "current-description")) : "") || value;
                }).join(", ");
                return text + (param(name + "_not") === "Y" ? " (" + L("Not") + ")" : "");
            }
            if (type === "check" || type === "radio") {
                const current = sri.getFieldValueString(n);
                if (!current) return "";
                const options = sri.getFieldOptions(n);
                const text = current.split(",").map((part) => options.get(part) || part).join(", ");
                return text + (param(name + "_not") === "Y" ? " (" + L("Not") + ")" : "");
            }
            if (type === "date-period") {
                const period = String(ec.context.get(name + "_period") || "").toLowerCase();
                if (period) {
                    const offset = String(ec.context.get(name + "_poffset") ?? "0");
                    const date = ec.context.get(name + "_pdate") || "";
                    // "Last 90 Days (2026-07-20 to 2026-10-17)": the label and its dates, the end date inclusive
                    return ec.user.getPeriodDescription(period, offset, date);
                }
            }
            if (type === "date-find" || type === "date-period" || type === "range-find") {
                const format = type === "date-find" ? dateDefault(n) : "yyyy-MM-dd";
                const from = type === "range-find" ? ec.context.get(name + "_from") : formatted(ec.context.get(name + "_from"), format);
                const thru = type === "range-find" ? ec.context.get(name + "_thru") : formatted(ec.context.get(name + "_thru"), format);
                return (from ? L("From") + " " + from : "") + (thru ? " " + L("to") + " " + thru : "");
            }
            return sri.getFieldValueString(n);
        };

        // ---- dashboards ----

        // The tone of a number-card's delta: good, bad or neutral, by its sign (a leading + or -, else the number's) and
        // delta-good (up, the default: a rise is good; down: a fall is). The qvt client's m-number-card reads it the same way.
        const deltaTone = (delta, good) => {
            const text = String(delta || "").trim();
            const number = parseFloat(text.replace(/[^0-9.\-+]/g, ""));
            const sign = /^[-\u2212]/.test(text) ? -1 : /^\+/.test(text) ? 1 : (isNaN(number) ? 0 : Math.sign(number));
            if (sign === 0) return "neutral";
            return (good === "down" ? sign < 0 : sign > 0) ? "good" : "bad";
        };
        // A number-card's sparkline as an inline svg, decoration beside the value it shows (aria-hidden): the numbers with commas, a
        // place that is empty, null or not a number a gap that keeps its position (as the qvt m-number-card reads them), the path as
        // moqui.sparklinePath draws it in a box 100 wide and 24 high (MoquiLib.js); nothing under two numbers.
        const sparkline = (text) => {
            if (!text) return "";
            const values = String(text).split(",").map((part) => (part.trim() === "" || part.trim() === "null" ? null : Number(part)))
                .map((value) => (value !== null && Number.isFinite(value) ? value : null));
            const numbers = values.filter((value) => value !== null);
            if (numbers.length < 2) return "";
            const min = Math.min(...numbers), max = Math.max(...numbers);
            let open = false;
            const path = values.map((value, index) => {
                if (value === null) { open = false; return ""; }
                const point = (100 * index / Math.max(1, values.length - 1)).toFixed(2) + "," + (max === min ? 12 : 22 - 20 * (value - min) / (max - min)).toFixed(2);
                const command = open ? "L" : "M";
                open = true;
                return command + point;
            }).join(" ");
            return '<svg class="number-card-spark" viewBox="0 0 100 24" preserveAspectRatio="none" aria-hidden="true" focusable="false">' +
                '<path d="' + path + '" fill="none" stroke="currentColor" stroke-width="1.5" vector-effect="non-scaling-stroke"></path></svg>';
        };
        // status-bar: the stages as chips (moqui-html.css .status-bar, the color of each in data-color) and each transition the
        // user may take as a form that posts it with the new status, the next stage the primary button, as ScreenQvt.js.
        const idList = (text) => {
            if (text === null || text === undefined || text === "") return null;
            const whole = /^\s*\$\{([\s\S]*)\}\s*$/.exec(text);
            let value = whole ? ec.resource.expression(whole[1], "") : null;
            if (value === null || value === undefined) value = whole ? [] : xn(text);
            if (typeof value === "string") value = value.split(",");
            return Array.from(value || []).map((id) => (id === null || id === undefined ? "" : String(id).trim())).filter((id) => id && id !== "null");
        };
        // labels: the code of the bar's labels (S.statusLabelsCode) as a function, the stages' titles by status id
        const statusBar = (n, labels) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const statusId = xn(at(n, "status-id"));
            if (!statusId || statusId === "null") return;
            const readOnly = xn(at(n, "read-only")) === "true";
            const bar = ((b) => ec.artifactExecution.authzLocked() ? b : b.disableAuthz())(ec.service.sync().name("org.moqui.ui.StatusServices.get#StatusBar").parameters({
                statusId, statusTypeId: xn(at(n, "status-type-id")) || null, statusFlowId: xn(at(n, "status-flow-id")) || null,
                stageStatusIds: idList(at(n, "stages")), allowedToStatusIds: readOnly ? [] : idList(at(n, "allowed-status-ids")),
                statusLabels: labels ? labels() : null
            })).call() || {};
            let out = "<div" + A({ id: nodeId(n) || null, class: cls("status-bar", xn(at(n, "style")) || null), "data-status": statusId }) + '><span class="status-stages">';
            Array.from(bar.stages || []).forEach((stage, index) => {
                out += (index ? '<span class="status-sep" aria-hidden="true">&rsaquo;</span>' : "") + "<span" + A({
                    class: "status-chip", "data-state": stage.state, "data-color": stage.color, "data-stage": stage.statusId,
                    "aria-current": stage.state === "current" ? "step" : null
                }) + ">" + (stage.state === "done" ? "&check; " : "") + e(stage.label) + "</span>";
            });
            out += "</span>";
            const transitions = readOnly ? [] : Array.from(bar.transitions || []);
            const url = at(n, "transition") && transitions.length ? sri.makeUrlByType(at(n, "transition"), "transition", n, "true") : null;
            if (url && !url.getDisableLink()) {
                const params = url.getParameterMap();
                const name = at(n, "parameter-name") || "statusId";
                const title = at(n, "title") ? x(at(n, "title")) : "";
                // shortcuts: each button's key by its status ("OrderApproved:a"), as a shortcut's accesskey
                const keys = {};
                if (st.entry === "") String(at(n, "shortcuts") || "").split(",").forEach((pair) => {
                    const colon = pair.indexOf(":");
                    const chars = colon > 0 ? Array.from(pair.slice(colon + 1).trim()) : [];
                    if (chars.length === 1 && !KEY_BAD.test(chars[0])) keys[pair.slice(0, colon).trim()] = chars[0];
                });
                out += '<span class="status-actions">';
                transitions.forEach((tr) => {
                    out += "<form" + A({ method: "post", action: url.url, class: "status-form" }) + ">" + "<input" + A({ type: "hidden", name: "moquiSessionToken", value: token() }) + ">";
                    Object.keys(params).forEach((key) => { if (key !== name) out += "<input" + A({ type: "hidden", name: key, value: params[key] === null || params[key] === undefined ? "" : params[key] }) + ">"; });
                    out += "<input" + A({ type: "hidden", name, value: tr.toStatusId }) + ">" + "<button" + A({
                        type: "submit", "data-btn": tr.isNext ? "primary" : tr.isDanger ? "danger" : "default", "data-to-status": tr.toStatusId,
                        "data-confirm": xn(at(n, "confirm")) === "false" ? null : tr.label + (title ? ": " + title : "") + "?",
                        accesskey: Object.prototype.hasOwnProperty.call(keys, tr.toStatusId) ? keys[tr.toStatusId] : null
                    }) + ">" + e(tr.label) + "</button></form>";
                });
                out += "</span>";
            }
            w(out + "</div>\n");
        };

        // A number-card as plain markup: the title, the value, the delta and the sparkline, the whole card a link when it has one. The icon is
        // CSS classes, or a Quasar icon name in the Material Symbols font (icon above).
        const numberCard = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const value = (text) => (text && text !== "null" ? text : "");
            const delta = value(xn(at(n, "delta")));
            let href = null;
            if (at(n, "link")) {
                const url = sri.makeUrlByType(at(n, "link"), "transition", n, "true");
                if (!url.getDisableLink()) href = url.getUrlWithParams();
            }
            const cardIcon = xn(at(n, "icon"));
            const tag = href ? "a" : "div";
            w("<" + tag + A({ id: nodeId(n) || null, href, class: cls("number-card", xn(at(n, "style")) || null), "data-size": at(n, "size") || null }) + ">" +
                icon(cardIcon) +
                '<span class="number-card-title">' + e(value(x(at(n, "title")))) + "</span>" +
                '<strong class="number-card-value">' + e(value(xn(at(n, "value")))) + "</strong>" +
                (delta ? '<span class="number-card-delta" data-tone="' + deltaTone(delta, at(n, "delta-good")) + '">' + e(delta) + "</span>" : "") +
                sparkline(value(xn(at(n, "sparkline")))) +
                "</" + tag + ">\n");
        };

        // A status-chip (Big-Reviews1 5.1) as a span.status-chip with its color in data-color (moqui-html.css, the stage chips' look
        // without a state), or data-look="filled" and no color, and the status id in data-status; c is what S.statusChipFn gave.
        const statusChip = (n, c) => {
            const filled = at(n, "look") === "filled";
            const tooltip = at(n, "tooltip") ? x(at(n, "tooltip")) : "";
            w("<span" + A({
                id: nodeId(n) || null, class: cls("status-chip", xn(at(n, "style")) || null), "data-look": filled ? "filled" : null,
                "data-color": filled ? null : c.color,
                "data-status": c.statusId || null, title: tooltip && tooltip !== "null" ? tooltip : null
            }) + ">" + e(c.text) + "</span>\n");
        };

        // A nav-card as plain markup: the icon, the title (the card's anchor when it has a link) and the text; its child links
        // follow in div.nav-card-links as plain anchors (st.textLinks). False, and nothing, for a false condition.
        const navCardOpen = (n, hasLinks) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return false;
            const value = (text) => (text && text !== "null" ? text : "");
            let href = null;
            if (at(n, "link")) {
                const url = sri.makeUrlByType(at(n, "link"), "transition", n, "true");
                if (!url.getDisableLink()) href = url.getUrlWithParams();
            }
            const text = value(x(at(n, "text")));
            const tag = href ? "a" : "span";
            w("<div" + A({ id: nodeId(n) || null, class: cls("nav-card", xn(at(n, "style")) || null), "data-size": at(n, "size") || null }) + ">" +
                icon(xn(at(n, "icon"))) +
                "<" + tag + A({ href, class: "nav-card-title" }) + ">" + e(value(x(at(n, "title")))) + "</" + tag + ">" +
                (text ? '<span class="nav-card-text">' + e(text) + "</span>" : "") +
                (hasLinks ? '<div class="nav-card-links">' : ""));
            st.textLinks = true;
            return true;
        };
        const navCardClose = (hasLinks) => {
            st.textLinks = false;
            w((hasLinks ? "</div>" : "") + "</div>\n");
        };

        // ---- container-split ----

        // Two columns from 1024 px and stacked below (moqui-html.css .split); a selection in the URL (select-parameter) shows only the
        // main pane on a narrow screen, with a link back to the list without it.
        const splitSelected = (n) => !!at(n, "select-parameter") && param(at(n, "select-parameter")) !== "";
        const splitOpen = (n) => {
            const width = parseInt(at(n, "side-width") || "320", 10) || 320;
            w("<div" + A({
                id: nodeId(n) || null, class: cls("split", at(n, "side-position") === "right" ? "split-right" : null, xn(at(n, "style")) || null),
                style: "--split-side:" + width + "px", "data-select": at(n, "select-parameter") || null, "data-selected": splitSelected(n) ? true : null
            }) + '><div class="split-side">');
        };
        const splitMain = (n) => {
            w('</div><div class="split-main">');
            if (!splitSelected(n)) return;
            const back = sri.getScreenUrlInstance().cloneUrlInstance().removeParameter(at(n, "select-parameter")).removeParameter("moquiSessionToken");
            w('<a class="split-back" href="' + e(back.getUrlWithParams()) + '">&larr; ' + e(at(n, "back-text") ? x(at(n, "back-text")) : L("Back")) + "</a>");
        };

        // ---- record panels ----

        // chatter and record-files (IronStone R5): an html page has no shell to load the theme's panel into, so the element is a
        // plain link to that subscreen of the current app root (the first two names of the path, /apps/<app>) with the record,
        // when this render's theme names one (STRT_CHATTER_SCREEN, STRT_RECORD_FILES_SCREEN; BOSS seeds them on the Quasar
        // themes only) and the user may open it; nothing otherwise.
        const recordPanel = (n, themeType, text) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const name = String(sri.getThemeValues(themeType)[0] || "").trim();
            const value = (text) => (text && text !== "null" ? text : "");
            const entity = value(xn(at(n, "record-entity")));
            const id = value(xn(at(n, "record-id")));
            const names = name && entity && id ? (sri.getScreenUrlInfo().fullPathNameList || []) : [];
            if (names.length < 2) return;
            let url;
            try {
                url = sri.buildUrl("/" + names.slice(0, 2).join("/") + "/" + name);
            } catch (err) {
                return;
            }
            if (url.getDisableLink()) return;
            url.addParameter("recordEntity", entity).addParameter("recordId", id);
            w("<a" + A({ id: nodeId(n) || null, href: url.getUrlWithParams(), class: cls("record-panel-link", xn(at(n, "style")) || null) }) + ">" +
                e(L(text)) + "</a>\n");
        };
        const chatter = (n) => recordPanel(n, "STRT_CHATTER_SCREEN", "Chatter");
        const recordFiles = (n) => recordPanel(n, "STRT_RECORD_FILES_SCREEN", "Files");

        // html-view: the html mode has no cleaner in the page, so the HTML is cleaned here (StringUtilities.cleanHtml: the safe
        // set, no styles) and shown in a frame sandboxed without scripts whose policy loads no image but data: (no remote
        // image, no tracking), or the text escaped; links open in a new window. The frame is a fixed height the reader can
        // resize (no script measures it). Nothing for a false condition.
        const htmlView = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const html = xn(at(n, "html"));
            const text = xn(at(n, "text"));
            if ((!html || html === "null") && (!text || text === "null")) return;
            const content = html && html !== "null" ? StringUtilities.cleanHtml(html) :
                '<div style="white-space:pre-wrap">' + e(text) + "</div>";
            const doc = '<!DOCTYPE html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src &#39;none&#39;; img-src data:; style-src &#39;unsafe-inline&#39;; base-uri &#39;none&#39;; form-action &#39;none&#39;">' +
                '<meta name="referrer" content="no-referrer"><base target="_blank"><style>body{margin:0;font-family:sans-serif;font-size:14px;line-height:1.5;overflow-wrap:anywhere}img{max-width:100%}</style></head><body>' +
                content + "</body></html>";
            w("<iframe" + A({ id: nodeId(n) || null, class: cls("html-view", xn(at(n, "style")) || null), title: "Message",
                sandbox: "allow-popups allow-popups-to-escape-sandbox", referrerpolicy: "no-referrer", srcdoc: doc }) + "></iframe>\n");
        };

        // markdown-view: the page has no markdown renderer, so the markdown as it is, escaped, its lines kept. Nothing for a false condition.
        const markdownView = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const text = xn(at(n, "text"));
            if (!text || text === "null") return;
            w("<div" + A({ id: nodeId(n) || null, class: cls("markdown-view", xn(at(n, "style")) || null), style: "white-space:pre-wrap" }) + ">" + e(text.trim()) + "</div>\n");
        };

        // code-view: the page has no highlighter, so a pre of the code, escaped. Nothing for a false condition.
        const codeView = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const text = xn(at(n, "text"));
            if (!text || text === "null") return;
            w("<pre" + A({ id: nodeId(n) || null, class: cls("code-view", xn(at(n, "style")) || null) }) + "><code>" + e(text.replace(/\s+$/, "")) + "</code></pre>\n");
        };

        const h = {
            reset, enter, leave, e, lib, fid, fnm,
            textLine, scanInput, textArea, password, file, hidden, reset_, submit, dateTime, dateFind, datePeriod, timeRange, rangeFind, textFind,
            dropDown, check: (n) => checkOrRadio(n, "checkbox"), radio: (n) => checkOrRadio(n, "radio"), display, displayEntity,
            image, label, link, editable, containerDialog, containerDialogEnd, menuSection, dynamicDialog, dynamicContainer, tree,
            subscreensMenu, subscreensPanel, formOpen, formClose, fieldOpen, fieldClose, rowOpen, colOpen, fieldGroup, fieldGroupClose,
            formList, st, x, xn, nodeId, cond, token, A, cls, at,
            valueText, rowCellOpen, rowCellClose,
            accordion: (id, active) => { st.accordion = id; st.accIndex = 0; st.accActive = active; },
            endAccordion: () => { st.accordion = ""; },
            labelCols: (value) => { st.labelCols = value || ""; },
            numberCard, navCardOpen, navCardClose, chatter, recordFiles, splitOpen, splitMain, htmlView, markdownView, statusBar, statusChip,
            codeView
        };
        Object.defineProperty(globalThis, "$mqHtml", { value: h, configurable: true });
    };

    const runtime = "(" + runtimeFunction.toString() + ")(" + S.parseOrder.toString() + ", " + S.formDefaultsSource() + ");";
    // a unit keeps the render state of the unit around it and gives it back when it ends, as ScreenQvt.js
    const prelude = "const $h = globalThis.$mqHtml;\n$h.enter($depth);\ntry {\n";
    const epilogue = "} finally {\n$h.leave($depth);\n}\n";

    // ---- macros ----

    const widgetCall = (name, node, withChildren) => `$h.${name}(${wlit(node, withChildren)});\n`;
    const write = (text) => `sri.write(${lit(text)});\n`;
    const condGuard = (condition, body) => (condition ? js`
        if (${raw(condition)}) {
            ${body}
        }
    ` : body);

    const widgetsMacro = (what) => stmt((node, children) => js`
        if (sri.doBoundaryComments()) sri.write("<!-- BEGIN screen[@location=" + sri.getActiveScreenDef().location + "].${what} -->\\n");
        ${children}
        if (sri.doBoundaryComments()) sri.write("<!-- END   screen[@location=" + sri.getActiveScreenDef().location + "].${what} -->\\n");
    `);

    // A field sub-node of a form-single or the header of a form-list: its widgets, which are links or
    // other macros, after the set elements.
    const subWidgets = (sub) => widgetsSource(sub);

    // The visible-when and require-when of a field sub-node as the last argument of $h.fieldOpen, or nothing.
    const whensLit = (sub) => {
        const pick = (name) => {
            const found = child(sub, name);
            return found ? JSON.stringify({ name: found.name, attrs: found.attrs || {} }) : "null";
        };
        return child(sub, "visible-when") || child(sub, "require-when") ? `, {v:${pick("visible-when")},r:${pick("require-when")}}` : "";
    };

    // The code of one field of a form-single.
    const singleFieldCode = (field, bigRow) => {
        const code = fieldChain(field, (sub) => {
            if (child(sub, "ignored")) return "";
            if (child(sub, "hidden")) return subWidgets(sub);
            const isSubmit = !!child(sub, "submit");
            const style = attr(sub, "container-style");
            return js`
                {
                    const $title = ${titleCode(sub)};
                    const $open = $h.fieldOpen(${lit(attr(field, "name"))}, $title, ${isSubmit}, ${style ? noL10n(style) : '""'}, ${!!bigRow}${whensLit(sub)});
                    sri.pushContext();
                    try {
                        ${setCode(sub)}
                        ${subWidgets(sub)}
                    } finally {
                        sri.popContext();
                    }
                    $h.fieldClose($open, ${!!bigRow});
                }
            `;
        });
        const hide = attr(field, "hide");
        if (!hide || !code) return code;
        return js`
            if (!ec.resource.condition(${lit(hide)}, "")) {
                ${code}
            }
        `;
    };

    // The code for the children of a field-layout element. The fields are by name.
    const layoutCode = (node, fields, referenced, big) => node.children.map((kid) => {
        const name = kid.name;
        if (name === "field-ref") {
            const field = fields[attr(kid, "name")];
            if (!field) return write(`<div>Error: could not find field with name ${attr(kid, "name")} referred to in a field-ref.name attribute.</div>\n`);
            return singleFieldCode(field, big);
        }
        if (name === "fields-not-referenced") {
            return Object.keys(fields).filter((fieldName) => !referenced.has(fieldName)).map((fieldName) => singleFieldCode(fields[fieldName], big)).join("");
        }
        if (name === "field-row") {
            return js`
                $h.rowOpen("field-row", "");
                ${kid.children.map((cell) => write("<div>") + layoutCode({ children: [cell] }, fields, referenced, false) + write("</div>")).join("")}
                sri.write("</div>\\n");
            `;
        }
        if (name === "field-row-big") {
            const title = attr(kid, "title");
            // justify: how the fields sit on the row, a CSS justify-content value (as qvt's big-row)
            const justify = attr(kid, "justify");
            return js`
                sri.write("<div class=\\"field big-row\\">");
                ${title ? `sri.write("<label>" + ec.resource.expand(${lit(title)}, "") + "</label>");` : ""}
                ${justify ? `sri.write(${lit(`<div class="widget" style="display:flex;flex-wrap:wrap;justify-content:${justify};">`)});` : 'sri.write("<div class=\\"widget\\">");'}
                ${layoutCode(kid, fields, referenced, true)}
                sri.write("</div></div>\\n");
            `;
        }
        if (name === "field-group") {
            return js`
                $h.fieldGroup(${bareLit(kid)});
                ${layoutCode(kid, fields, referenced, big)}
                $h.fieldGroupClose(${bareLit(kid)});
            `;
        }
        if (name === "field-accordion") {
            const id = attr(kid, "id");
            return js`
                $h.accordion(${id ? lit(id) : `$h.st.fieldForm + "_accordion"`}, ${lit(attr(kid, "active") || "1")});
                sri.write("<div class=\\"accordion\\">");
                ${layoutCode(kid, fields, referenced, big)}
                sri.write("</div>\\n");
                $h.endAccordion();
            `;
        }
        if (name === "field-col-row") {
            return js`
                $h.rowOpen("row", ${lit(attr(kid, "style"))});
                ${childrenNamed(kid, "field-col").map((col) => js`
                    $h.colOpen(${bareLit(col)});
                    ${layoutCode(col, fields, referenced, false)}
                    sri.write("</div>");
                `).join("")}
                sri.write("</div>\\n");
            `;
        }
        return "";
    }).join("");

    const collectRefs = (node, set) => {
        node.children.forEach((kid) => {
            if (kid.name === "field-ref") set.add(attr(kid, "name"));
            collectRefs(kid, set);
        });
        return set;
    };

    const hasFile = (node) => node.name === "file" || node.children.some(hasFile);

    const formSingleMacro = stmt((node) => {
        const map = attr(node, "map") || "fieldValues";
        const fields = {};
        childrenNamed(node, "field").forEach((field) => { fields[attr(field, "name")] = field; });
        const layout = child(node, "field-layout");
        const body = layout ?
            layoutCode(layout, fields, collectRefs(layout, new Set()), false) :
            Object.keys(fields).map((name) => singleFieldCode(fields[name], false)).join("");
        return js`
            if (sri.doBoundaryComments()) sri.write(${lit(`<!-- BEGIN form-single[@name=${attr(node, "name")}] -->\n`)});
            sri.pushSingleFormMapContext(${raw(map)});
            try {
                $h.formOpen(${bareLit(node)}, ${hasFile(node)}, ${JSON.stringify(Object.keys(fields))});
                ${body}
                $h.formClose(${bareLit(node)});
            } finally {
                sri.popContext();
            }
            if (sri.doBoundaryComments()) sri.write(${lit(`<!-- END   form-single[@name=${attr(node, "name")}] -->\n`)});
        `;
    });

    // The code of a list cell for one field: the widgets of the first conditional-field that holds,
    // else the default-field. $m is 0 for a row, 1 for a row of a form that posts all rows, and 2 for the
    // final row, which holds the submit widgets of such a form.
    const cellCode = (field) => {
        const code = fieldChain(field, (sub) => {
            if (child(sub, "ignored")) return "";
            const hide = attr(field, "hide");
            const isSubmit = !!child(sub, "submit");
            const isHidden = !!child(sub, "hidden");
            const style = attr(sub, "container-style");
            const align = S.columnAlign(field);
            const inner = isHidden ? subWidgets(sub) : !S.cellNeedsContext(sub) ? js`
                $h.rowCellOpen(${style ? noL10n(style) : '""'}, ${lit(align)}, $m === 2);
                ${subWidgets(sub)}
                $h.rowCellClose($m === 2);
            ` : js`
                $h.rowCellOpen(${style ? noL10n(style) : '""'}, ${lit(align)}, $m === 2);
                sri.pushContext();
                try {
                    ${setCode(sub)}
                    ${subWidgets(sub)}
                } finally {
                    sri.popContext();
                }
                $h.rowCellClose($m === 2);
            `;
            const guard = isSubmit ? "$m !== 1" : "$m !== 2";
            return js`
                if (${guard}${hide ? ` && !ec.resource.condition(${lit(hide)}, "")` : ""}) {
                    ${inner}
                }
            `;
        });
        return code;
    };

    // The code of a header, first-row, second-row or last-row field. Hidden widgets are written by the form of the row.
    const sideCode = (field, tag, withHidden) => {
        const sub = child(field, tag);
        if (!sub || !sub.children.length) return null;
        if (!withHidden && child(sub, "hidden")) return null;
        if (child(sub, "ignored")) return null;
        const hide = attr(field, "hide");
        const body = child(sub, "hidden") ? subWidgets(sub) : js`
            sri.pushContext();
            try {
                ${setCode(sub)}
                ${subWidgets(sub)}
            } finally {
                sri.popContext();
            }
        `;
        return `() => {\n${hide ? `if (ec.resource.condition(${lit(hide)}, "")) return;\n` : ""}${body}}`;
    };

    const dialogFieldCode = (field) => {
        const sub = child(field, "header-field");
        if (!sub || !sub.children.length || child(sub, "ignored")) return null;
        const isHidden = !!child(sub, "hidden");
        const style = attr(sub, "container-style");
        const body = isHidden ? subWidgets(sub) : js`
            {
                const $title = ${titleCode(sub)};
                const $open = $h.fieldOpen(${lit(attr(field, "name"))}, $title, ${!!child(sub, "submit")}, ${style ? noL10n(style) : '""'}, false);
                sri.pushContext();
                try {
                    ${setCode(sub)}
                    ${subWidgets(sub)}
                } finally {
                    sri.popContext();
                }
                $h.fieldClose($open, false);
            }
        `;
        return `() => {\n${body}}`;
    };

    const columnField = (field, fieldIndex) => {
        const header = S.headerSub(field);
        const headerField = child(field, "header-field");
        const hide = attr(field, "hide");
        const orderBy = header && (attr(header, "show-order-by") === "true" || attr(header, "show-order-by") === "case-insensitive") ? attr(header, "show-order-by") : "";
        const find = sideCode(field, "header-field", false);
        const first = sideCode(field, "first-row-field", false);
        const second = sideCode(field, "second-row-field", false);
        const last = sideCode(field, "last-row-field", false);
        const summary = headerField && headerField.children.length && !child(headerField, "hidden") && !child(headerField, "ignored") ?
            `() => { let $v = ""; sri.pushContext(); try { ${setCode(headerField)} ${headerField.children.filter((w) => w.name !== "set" && w.name !== "link").map((w) => `$v += $h.valueText(${wlit(w, true)});`).join(" ")} } finally { sri.popContext(); } return $v.trim(); }` : "null";
        return js`
            {
                "name": ${lit(attr(field, "name"))},
                "align": ${lit(S.columnAlign(field))},
                "headerStyle": ${noL10n(headerField ? attr(headerField, "container-style") : "")},
                "orderBy": ${lit(orderBy)},
                "submit": ${!!(header && child(header, "submit"))},
                "headerSubmit": ${!!(headerField && child(headerField, "submit"))},
                "findField": ${S.headerFindField(field)},
                "sub": ${attr(field, "aggregate") === "sub-list"},
                ${hide ? `"hide": () => (${raw(hide)}),` : ""}
                "title": () => ${titleCode(header)},
                "find": ${find || "null"},
                "dialogField": ${dialogFieldCode(field) || "() => {}"},
                "summary": ${summary},
                ${first ? `"first": ${first},` : ""}
                ${second ? `"second": ${second},` : ""}
                ${last ? `"last": ${last},` : ""}
                "cell": ($m) => {
                    ${cellCode(field)}
                }
            }
        `.replace(/\n$/, "");
    };

    // A form-list for the runtime: its attributes and its hidden-parameters, which every form of the list posts
    // (sri.getFormHiddenParameters reads them from the literal).
    const listLit = (node) => {
        const hidden = child(node, "hidden-parameters");
        return hidden ? `{"name":${lit(node.name)},"attrs":${JSON.stringify(node.attrs || {})},"children":[${childLit(hidden)}]}` : bareLit(node);
    };

    const formListMacro = stmt((node) => {
        const fields = childrenNamed(node, "field");
        const columns = S.formListColumns(node);
        const hasRow = (tag) => fields.some((field) => { const row = child(field, tag); return row && row.children.length > 0; });
        const hiddenOf = (tag) => fields.filter((field) => { const sub = child(field, tag); return sub && child(sub, "hidden"); });
        const hiddenCell = (field, tag) => {
            const sub = child(field, tag);
            return `() => {\n${subWidgets(sub)}}`;
        };
        // The final row of a multi form holds the submit widget of every field, in the order of the form, whether or
        // not a form-list-column shows the field: a submit no column lists (AddShipment's "Add to Picklist") is still there.
        const hasSubmit = (field) => [...childrenNamed(field, "conditional-field"), child(field, "default-field")].some((sub) => sub && child(sub, "submit"));
        const finalCells = fields.filter(hasSubmit).map((field) => `($m) => {\n${cellCode(field)}}`);
        const hiddenDefault = fields.filter(S.listFieldHiddenWidget).map((field) => `() => {\nconst $m = 0;\n${cellCode(field)}}`);
        // view-tree: the views offered (as qvt's m-list-views reads them), the parent field and the key field (key-fields, else the first
        // field whose widget is hidden, else the row-selection id-field, else the first field shown)
        const viewTree = child(node, "view-tree");
        const treeCfg = (() => {
            if (!viewTree) return "null";
            const names = (text) => String(text || "").split(",").map((name) => name.trim()).filter((name) => name);
            const known = { list: true, board: !!child(node, "view-board"), calendar: !!child(node, "view-calendar"), tree: true, lanes: !!child(node, "view-lanes") };
            const named = names(attr(node, "views")).filter((kind, index, all) => known[kind] && all.indexOf(kind) === index);
            const views = named.length ? named : ["list"].concat(known.board ? ["board"] : [], known.calendar ? ["calendar"] : [], ["tree"], known.lanes ? ["lanes"] : []);
            const hiddenKey = fields.find((field) => { const dflt = child(field, "default-field"); return dflt && child(dflt, "hidden"); });
            const selection = child(node, "row-selection");
            const firstShown = fields.find((field) => !S.listFieldHiddenWidget(field));
            const keyField = names(attr(viewTree, "key-fields"))[0] || (hiddenKey ? attr(hiddenKey, "name") : "") ||
                (selection ? attr(selection, "id-field") : "") || (firstShown ? attr(firstShown, "name") : "");
            return JSON.stringify({ views, parentField: attr(viewTree, "parent-field"), keyField });
        })();
        const cfg = js`
            {
                "tree": ${treeCfg},
                "bufferRows": ${S.bufferedListRows(fields)},
                "hasFirst": ${hasRow("first-row-field")},
                "hasSecond": ${hasRow("second-row-field")},
                "hasLast": ${hasRow("last-row-field")},
                "headerForm": ${fields.some((field) => { const sub = child(field, "header-field"); return sub && sub.children.length > 0; })},
                "hiddenCells": [
                    ${hiddenDefault.join(",\n")}
                ],
                "hiddenHeaderCells": [
                    ${hiddenOf("header-field").map((field) => hiddenCell(field, "header-field")).join(",\n")}
                ],
                "hiddenFirstCells": [
                    ${hiddenOf("first-row-field").map((field) => hiddenCell(field, "first-row-field")).join(",\n")}
                ],
                "hiddenSecondCells": [
                    ${hiddenOf("second-row-field").map((field) => hiddenCell(field, "second-row-field")).join(",\n")}
                ],
                "hiddenLastCells": [
                    ${hiddenOf("last-row-field").map((field) => hiddenCell(field, "last-row-field")).join(",\n")}
                ],
                "finalCells": [
                    ${finalCells.join(",\n")}
                ],
                "rowFields": ${JSON.stringify(fields.filter((field) => child(field, "default-field") || child(field, "conditional-field")).map((field) => attr(field, "name")))},
                "allFields": [
                    ${fields.filter((field) => !S.listFieldHiddenWidget(field)).map((field) => `{"name": ${lit(attr(field, "name"))}, "title": () => ${titleCode(S.headerSub(field))}${attr(field, "hide") ? `, "hide": () => (${raw(attr(field, "hide"))})` : ""}}`).join(",\n")}
                ],
                "summaryFields": [
                    ${fields.map(columnField).join(",\n")}
                ]
            }
        `.replace(/\n$/, "");
        // the columns of each type (columns type="mobile"), chosen by the request's _uiType as Java does; the untyped ones otherwise
        const colsOf = (set) => set.map((column) => "[" + column.map(columnField).join(",\n") + "]").join(",\n");
        const types = childrenNamed(node, "columns").map((kid) => attr(kid, "type")).filter((type, index, all) => type && all.indexOf(type) === index);
        // with typed columns the list is spread from the set of the request's type: ...(_uiType is mobile ? [mobile] : [default])
        const cols = !types.length ? colsOf(columns) : "..." + types.reduceRight((rest, type) =>
            `(String(ec.context.get("_uiType") || "") === ${lit(type)} ? [\n${colsOf(S.formListColumns(node, type))}\n] : ${rest})`, `[\n${colsOf(columns)}\n]`);
        return js`
            if (sri.doBoundaryComments()) sri.write(${lit(`<!-- BEGIN form-list[@name=${attr(node, "name")}] -->\n`)});
            {
                const $info = sri.openFormList(${lit(attr(node, "name"))});
                $h.formList($info, ${listLit(node)}, [
                    ${cols}
                ], ${cfg});
            }
            if (sri.doBoundaryComments()) sri.write(${lit(`<!-- END   form-list[@name=${attr(node, "name")}] -->\n`)});
        `;
    });

    const widget = (name, withChildren) => stmt((node) => widgetCall(name, node, withChildren));

    const containerMacro = stmt((node, children) => {
        const type = attr(node, "type") || "div";
        const id = attr(node, "id");
        const style = attr(node, "style");
        return js`
            sri.write("<" + ${lit(type)} + $h.A({id: ${id ? "$h.nodeId(" + bareLit(node) + ")" : "null"}, class: ${style ? noL10n(style) : "null"}}) + ">");
            ${children}
            sri.write(${lit(`</${type}>\n`)});
        `;
    });

    const containerBoxMacro = stmt((node) => {
        const header = child(node, "box-header");
        const body = child(node, "box-body");
        const nopad = child(node, "box-body-nopad");
        const toolbar = child(node, "box-toolbar");
        const title = header ? attr(header, "title") : "";
        const height = body ? attr(body, "height") : "";
        return S.conditionGuard(node, js`
            sri.write("<section" + $h.A({id: ${attr(node, "id") ? "$h.nodeId(" + bareLit(node) + ")" : "null"}, class: "box", "data-type": ${noL10n(attr(node, "type") || "default")}}) + "><header>");
            ${title ? `sri.write("<h5>" + $h.e(ec.resource.expand(${lit(title)}, "")) + "</h5>");` : ""}
            ${header ? header.source : ""}
            ${toolbar ? `sri.write("<div class=\\"toolbar\\">");\n${toolbar.source}sri.write("</div>");` : ""}
            sri.write("</header>");
            ${body ? `sri.write(${lit(`<div class="body"${height ? ` style="max-height:${height}px;overflow-y:auto"` : ""}>`)});\n${body.source}sri.write("</div>");` : ""}
            ${nopad ? `sri.write("<div class=\\"body-nopad\\">");\n${nopad.source}sri.write("</div>");` : ""}
            sri.write("</section>\\n");
        `);
    });

    // A container-row writes its children in order: each row-col its column, and a section or section-iterate the row-col
    // elements of its widgets (a column per entry), as ScreenQvt.js.
    const containerRowMacro = stmt((node, children) => js`
        $h.rowOpen("row", ${lit(attr(node, "style"))}${attr(node, "id") ? ", " + bareLit(node) : ""});
        ${children}
        sri.write("</div>\\n");
    `);
    const rowColMacro = stmt((node, children) => js`
        $h.colOpen(${bareLit(node)});
        ${children}
        sri.write("</div>");
    `);

    // A nav-card: the card, then its child links.
    const navCardMacro = stmt((node, children) => {
        const hasLinks = node.children.some((kid) => kid.name === "link");
        return js`
            if ($h.navCardOpen(${wlit(node, false)}, ${hasLinks})) {
                ${children}
                $h.navCardClose(${hasLinks});
            }
        `;
    });

    // A dashboard: its children in a grid of columns at least min-width px wide (moqui-html.css), each in a cell.
    const dashboardMacro = stmt((node) => {
        const minWidth = parseInt(attr(node, "min-width") || "", 10);
        const style = attr(node, "style");
        return js`
            sri.write("<div" + $h.A({id: ${attr(node, "id") ? "$h.nodeId(" + bareLit(node) + ")" : "null"}, class: $h.cls("dashboard", ${style ? noL10n(style) : "null"}),
                style: ${minWidth > 0 ? lit(`--dashboard-min:${minWidth}px`) : "null"}}) + ">");
            ${node.children.map((kid) => `sri.write(${lit(`<div class="dashboard-item${kid.name === "section-iterate" ? " dashboard-each" : ""}">`)});\n${kid.source || ""}sri.write("</div>");\n`).join("")}
            sri.write("</div>\\n");
        `;
    });

    const containerSplitMacro = stmt((node) => {
        const part = (name) => { const kid = child(node, name); return kid ? kid.source || "" : ""; };
        return js`
            $h.splitOpen(${bareLit(node)});
            ${part("split-side")}
            $h.splitMain(${bareLit(node)});
            ${part("split-main")}
            sri.write("</div></div>\\n");
        `;
    });

    const containerPanelMacro = stmt((node) => {
        const part = (name) => { const kid = child(node, name); return kid ? kid.source : ""; };
        const sized = (name) => {
            const kid = child(node, name);
            return kid ? `sri.write(${lit(`<aside class="${name === "panel-left" ? "left" : "right"}" style="width:${attr(kid, "size") || "180"}px">`)});\n${kid.source}sri.write("</aside>");\n` : "";
        };
        const id = attr(node, "id");
        return js`
            sri.write("<div" + $h.A({id: ${id ? "$h.nodeId(" + bareLit(node) + ")" : "null"}, class: "panel-layout"}) + ">");
            ${child(node, "panel-header") ? `sri.write("<header>");\n${part("panel-header")}sri.write("</header>");` : ""}
            sri.write("<div class=\\"panel-middle\\">");
            ${sized("panel-left")}
            sri.write("<main>");
            ${part("panel-center")}
            sri.write("</main>");
            ${sized("panel-right")}
            sri.write("</div>");
            ${child(node, "panel-footer") ? `sri.write("<footer>");\n${part("panel-footer")}sri.write("</footer>");` : ""}
            sri.write("</div>\\n");
        `;
    });

    const containerDialogMacro = stmt((node, children) => condGuard("", js`
        if ($h.containerDialog(${bareLit(node)})) {
            ${children}
            $h.containerDialogEnd();
        }
    `));

    const buttonMenuMacro = stmt((node) => {
        const condition = attr(node, "condition");
        const image = child(node, "image");
        const linkItems = node.children.filter((kid) => kid.name !== "image" && kid.name !== "parameter");
        return condGuard(condition, js`
            {
                const $map = ${attr(node, "text-map") ? `ec.resource.expression(${lit(attr(node, "text-map"))}, "")` : "null"};
                let $text = $map ? ec.resource.expand(${lit(attr(node, "text"))}, "", $map) : ec.resource.expand(${lit(attr(node, "text"))}, "");
                if ($text === "null") $text = "";
                if ($text || ${!!image} || ${!!attr(node, "icon")}) {
                    if (${lit(attr(node, "encode"))} !== "false" || sri.isOverlaid()) $text = $h.e($text);
                    let $icon = ${lit(attr(node, "icon"))};
                    if (!$icon && $text) $icon = sri.getThemeIconClass($text) || "";
                    const $badge = ec.resource.expand(${lit(attr(node, "badge"))}, "");
                    sri.write("<details class=\\"menu\\"" + $h.A({id: ${attr(node, "id") ? lit(attr(node, "id")) : "null"}}) + "><summary" + $h.A({"data-btn": ${(attr(node, "btn-type") || "").includes("${") ? `(${S.attrText(node, "btn-type")} || "primary")` : lit(attr(node, "btn-type") || "primary")}, class: ${attr(node, "style") ? noL10n(attr(node, "style")) : "null"}}) + ">" +
                        ($icon ? "<i class=\\"" + $h.e($icon) + "\\"></i> " : "") + $text + ($badge ? " <span class=\\"badge\\">" + $h.e($badge) + "</span>" : "") + "</summary><ul>");
                    ${linkItems.map((kid) => S.menuSectionNames.includes(kid.name) ? `$h.menuSection(() => {\n${kid.source}});\n` : `sri.write("<li>");\n${kid.source}sri.write("</li>");\n`).join("")}
                    sri.write("</ul></details>\\n");
                }
            }
        `);
    });

    const linkMacro = stmt((node) => {
        const inField = node.parent && node.parent.name.endsWith("-field");
        return `$h.link(${wlit(node, true)}, ${inField});\n`;
    });

    const submitMacro = stmt((node) => `$h.submit(${wlit(node, true)}, ${titleCode(node.parent)});\n`);
    const resetMacro = stmt((node) => `$h.reset_(${wlit(node, false)}, ${titleCode(node.parent)});\n`);

    const tableOfFormNoops = noops(S.allElements);

    // map-view (plans/archive/Maps.md §3.2): the page draws no map, so its places as text (ScreenSupport's mapViewHtmlFn: label,
    // coordinates as latitude, longitude, precision, source; the center or area when there is no place; the attribution),
    // every value escaped. Nothing for a false condition.
    const mapViewWidget = stmt((node) => {
        const style = attr(node, "style");
        const id = attr(node, "id") ? "$h.nodeId(" + bareLit(node) + ")" : "null";
        const body = `sri.write((${S.mapViewHtmlFn})(${S.mapViewExpr(node, true)}, $h.e, ec.l10n, ${id}, ${style ? noL10n(style) : "null"}));\n`;
        return attr(node, "condition") ? `if (${attr(node, "condition")}) {\n${body}}\n` : body;
    });

    const reportWidget = stmt((node) => {
        const body = `sri.write(${S.reportRenderExpr(node, "html")});\n`;
        return attr(node, "condition") ? `if (${attr(node, "condition")}) {\n${body}}\n` : body;
    });

    const macros = Object.assign({}, tableOfFormNoops, S.anyMacros(MODE), {
        "report-panel": reportWidget,
        "report-dashboard": reportWidget,
        "report-embed": reportWidget,
        "map-view": mapViewWidget,
        "screen": stmt((node, children) => children),
        "widgets": widgetsMacro("widgets"),
        "fail-widgets": widgetsMacro("fail-widgets"),
        "dynamic-form": stmt((node, children) => children),
        "subscreens-menu": widget("subscreensMenu", false),
        "subscreens-panel": widget("subscreensPanel", false),
        "section-include": stmt((node) => `sri.renderSectionInclude(${S.bareLit(node)});`),

        "container": containerMacro,
        "container-box": containerBoxMacro,
        "box-header": stmt((node, children) => children),
        "box-toolbar": stmt((node, children) => children),
        "box-body": stmt((node, children) => children),
        "box-body-nopad": stmt((node, children) => children),
        "container-row": containerRowMacro,
        "row-col": rowColMacro,
        "container-panel": containerPanelMacro,
        "container-split": containerSplitMacro,
        "split-side": stmt((node, children) => children),
        "split-main": stmt((node, children) => children),
        "panel-header": stmt((node, children) => children),
        "panel-left": stmt((node, children) => children),
        "panel-center": stmt((node, children) => children),
        "panel-right": stmt((node, children) => children),
        "panel-footer": stmt((node, children) => children),
        "container-dialog": containerDialogMacro,
        "dynamic-container": widget("dynamicContainer"),
        "dynamic-dialog": widget("dynamicDialog"),
        "button-menu": buttonMenuMacro,
        "menu-item": stmt(() => ""),
        "tree": widget("tree"),
        "link": linkMacro,
        "image": widget("image", true),
        "label": widget("label", false),
        "editable": widget("editable"),
        // the shell's screen context (m-screen-context in qvt): the html pages have no shell, so nothing
        "context": stmt(() => ""),
        "dashboard": dashboardMacro,
        "number-card": widget("numberCard", false),
        "nav-card": navCardMacro,
        // status-chip: the text and color worked out here, the span written by the runtime (a buffered row's writer)
        "status-chip": stmt((node) => S.statusChipCode(node, `$h.statusChip(${wlit(node, false)}, $chip);`)),
        // status-bar: the node and its labels' code, run when the bar has a status
        "status-bar": stmt((node) => `$h.statusBar(${wlit(node, true)}, ${attr(node, "labels") ? `() => (${S.statusLabelsCode(node)})` : "null"});\n`),
        "chatter": widget("chatter", false),
        "record-files": widget("recordFiles", false),
        "html-view": widget("htmlView", false),
        "markdown-view": widget("markdownView", false),
        "code-view": widget("codeView", false),

        "form-single": formSingleMacro,
        "form-list": formListMacro,
        "field": stmt((node, children) => children),
        "conditional-field": stmt((node, children) => children),
        "default-field": stmt((node, children) => children),
        "header-field": stmt((node, children) => children),
        "first-row-field": stmt((node, children) => children),
        "second-row-field": stmt((node, children) => children),
        "last-row-field": stmt((node, children) => children),

        "check": widget("check"),
        "date-find": widget("dateFind", false),
        "date-period": widget("datePeriod", false),
        "time-range": widget("timeRange", false),
        "date-time": widget("dateTime", false),
        "display": widget("display", true),
        "display-entity": widget("displayEntity", false),
        "drop-down": widget("dropDown"),
        "file": widget("file", false),
        "hidden": widget("hidden", false),
        "lookup": widget("textLine", false),
        "password": widget("password", false),
        "radio": widget("radio"),
        "range-find": widget("rangeFind", false),
        "reset": resetMacro,
        "submit": submitMacro,
        "text-area": widget("textArea", true),
        "text-find": widget("textFind", false),
        "text-line": widget("textLine", true),
        "scan-input": widget("scanInput", true)
    });

    // button-menu hands the macros of its items to its own macro, which writes them in list items.
    const opaque = S.opaqueElements.filter((name) => name !== "button-menu");

    return { macros, opaque, prelude, epilogue, runtime };
})
