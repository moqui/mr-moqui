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

// The qvt render mode, server-merged: the Vue 3 template of the target screen, with the request's values
// expanded into it and the fields of each form seeded through the fields-initial of its m-form. This follows
// DefaultScreenMacros.qvt.ftl for Vue 3.5 and Quasar 2.35. The page shell (WebrootVue.qvt.js) fetches the
// screen as <path>.qvt, wraps the text in a component, and compiles it in the browser.
//
// The elements the macros write are the m-* wrappers of js/WebrootVue.qvt.js, listed in docs/ui/Qvt-Client.md. A macro
// writes q-btn, q-tooltip and the like for buttons and layout, and never a raw q-input, q-select or q-date: the
// wrappers carry the model, the remote options, the depends-on fields and the change highlight. A wrapper
// binds with v-model (modelValue), and a widget outside a form gives its value as model-value.
//
// Differences from the FreeMarker macros:
//  - Text from the request is encoded and its opening braces are written as character references, so no data
//    is read as a Vue interpolation. The macros did that with v-pre.
//  - The wrappers get dense, outlined and stack-label themselves, and the change highlight from their form.
//  - A text-line with ac-transition is an m-drop-down with server-search over the same transition. The Java
//    macro wrote an error message.
//  - A confirmation is a data-confirm attribute the shell answers, not an inline onclick.
//  - The background-message of a form is text. The Java client evaluated it as a JavaScript string.
//  - An editor-type html or md text-area is an m-text-area (QEditor, or a textarea with a Marked preview); rich and rich-light are
//    the Tiptap editor m-rich-text inside it, with mentions over the mention-transition and record links over the record-transition;
//    code is the CodeMirror editor m-code-editor (js/WebrootCode.js) in the text-area's language.
//  - lookup is a text line. The Java macros had it commented out.
//  - Each order-by arrow of a form-list header asks for its own direction, named in its label; the active one is marked
//    (aria-current). The FreeMarker macro made the active arrow reverse the sort instead.
//  - The navigation bar sits above the table of a form-list and not in a table row.
//  - The mask of a text-line is converted from the Inputmask patterns (9, a, *) to Quasar mask tokens.
//  - In fields-initial a link does not replace the _display text of a display or display-entity before it in the same field.
//  - A form-list with views (view-board, view-calendar, view-tree, view-lanes; not in Java) or a peek-url is in an m-list-views with its rows'
//    values, a card slot per row and, for a tree, a tree row slot per row.
(function (T, S) {
    "use strict";

    const { attr, has, jsString, child, childrenNamed, js, raw, stmt, noops } = T;
    const { bareLit, fieldChain, widgetsSource, setCode, titleText } = S;

    const MODE = "qvt";

    const lit = jsString;
    const dynamic = (text) => text.indexOf("${") >= 0;
    const noL10n = (text) => (dynamic(text) ? S.expandNoL10nExpr(text) : lit(text));
    const expandCode = (text) => (dynamic(text) ? S.expandExpr(text) : lit(text));

    // A visible-when or require-when as a literal, with the visible-when of the field that it names as its child, and so on: a hidden field
    // counts as empty for the rules that name it (docs/ui/Db-Forms.md). Of a field with several sub-nodes only where each that shows something has one.
    const whenLit = (when, below = []) => {
        const form = when.parent && when.parent.parent && when.parent.parent.parent;
        const named = form && form.children ? form.children.find((kid) => kid.name === "field" && attr(kid, "name") === attr(when, "field")) : null;
        const subs = named ? named.children.filter((sub) => ["conditional-field", "default-field", "header-field"].includes(sub.name) && !S.widgetless(sub)) : [];
        const above = subs.length && subs.every((sub) => child(sub, "visible-when")) ? child(subs[0], "visible-when") : null;
        const kids = above && above !== when && !below.includes(above) ? `,"children":[${whenLit(above, [...below, when])}]` : "";
        return `{"name":${lit(when.name)},"attrs":${JSON.stringify(when.attrs || {})}${kids}}`;
    };

    const childLit = (node) => {
        if (node.name === "visible-when" || node.name === "require-when") return whenLit(node);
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
    // A field's attributes for the runtime, with its column's alignment as the macros resolve it (S.columnAlign), so a widget
    // reads the same align as the column's head and cells; with the old answers that is the written one.
    const fieldAttrs = (field) => {
        const align = S.columnAlign(field);
        return align && align !== attr(field, "align") ? Object.assign({}, field.attrs, { align }) : field.attrs || {};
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
            // the field's require-when and visible-when, which a widget's required prop reads
            const whens = (sub.children || []).filter((kid) => kid.name === "require-when" || kid.name === "visible-when");
            const whenLit = whens.some((kid) => kid.name === "require-when") ? `,"children":[${whens.map(childLit).join(",")}]` : "";
            parts.push(`"parent":{"name":${lit(sub.name)},"attrs":${JSON.stringify(sub.attrs || {})}${whenLit},"parent":{"name":"field","attrs":${JSON.stringify(fieldAttrs(field))}${formLit}}}`);
        }
        return `{${parts.join(",")}}`;
    };
    // The field of a sub-node, with its form, for the calls that read a field's value.
    const fieldLitOf = (field) => {
        const form = field.parent;
        const formLit = form ? `,"parent":{"name":${lit(form.name)},"attrs":${JSON.stringify(pick(form.attrs, ["name", "map"]))}}` : "";
        return S.hoist(`{"name":"field","attrs":${JSON.stringify(fieldAttrs(field))}${formLit}}`);
    };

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

    // The runtime. Its source is run once for each script engine, and every unit reads it as $v.
    // parseOrder and stepLinks are ScreenSupport's, given to the runtime as source (the runtime is run from its own source), and so is
    // $F, the form defaults in force (S.formDefaults).
    const runtimeFunction = function (parseOrder, $F, stepLinks) {
        "use strict";

        const ENT = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
        // Attribute text, every attribute is double quoted. A bound attribute holds an expression and is encoded the same
        // way: the template parser decodes it.
        // A test before each replace: most values have nothing to replace, and a replace makes a new string anyway. One regular
        // expression test is cheaper in QuickJS than an indexOf for each character, whose indexOf compares at every position.
        // The patterns are made once: a regular expression literal in the function is a new object at each call. A string
        // value is not converted again.
        const ESC_ANY = /[&<>"]/, ESC_ALL = /[&<>"]/g, NL_ANY = /\n/, NL_ALL = /\n/g, BRACE_ANY = /\{/, BRACE_ALL = /\{/g;
        const escChar = (ch) => ENT[ch];
        const e = (value) => {
            if (value === null || value === undefined) return "";
            const text = typeof value === "string" ? value : String(value);
            return ESC_ANY.test(text) ? text.replace(ESC_ALL, escChar) : text;
        };
        const br = (text) => (NL_ANY.test(text) ? text.replace(NL_ALL, "<br>") : text);
        // Text between tags: an opening brace is a character reference so that two of them are not an interpolation.
        const t = (value) => {
            const text = e(value);
            return BRACE_ANY.test(text) ? text.replace(BRACE_ALL, "&#123;") : text;
        };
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
        // A field's source stamp, for the next tag written. The render puts it on the first tag of the next sri.write, so a
        // buffered row writes what it holds first: each cell's stamp then lands on its own cell, not all on the row's first tag.
        const stamp = (src) => {
            if (rowBuf) {
                sri.write(rowBuf);
                rowBuf = "";
            }
            sri.stamp(src);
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
        const ctx = (name) => {
            const value = ec.context.get(name);
            return value === null || value === undefined ? "" : value;
        };
        const param = (key) => {
            const map = ec.web.parameters;
            const value = map ? map[key] : null;
            return value === null || value === undefined ? "" : String(value);
        };
        const blank = (value) => value === null || value === undefined || value === "";
        // A JavaScript string literal in single quotes, and a value as a JavaScript literal (JSON is also one, but its
        // double quotes would be character references in every attribute).
        const SQ = { "\\": "\\\\", "'": "\\'", "\n": "\\n", "\r": "\\r", "\u2028": "\\u2028", "\u2029": "\\u2029" };
        const sq = (value) => {
            const text = String(value);
            return "'" + (/[\\'\n\r\u2028\u2029]/.test(text) ? text.replace(/[\\'\n\r\u2028\u2029]/g, (ch) => SQ[ch]) : text) + "'";
        };
        const js_ = (value) => {
            if (value === null || value === undefined) return "null";
            if (typeof value === "string") return sq(value);
            if (typeof value === "number" || typeof value === "boolean") return String(value);
            if (Array.isArray(value)) return "[" + value.map(js_).join(",") + "]";
            return "{" + Object.keys(value).map((key) => sq(key) + ":" + js_(value[key])).join(",") + "}";
        };
        const arr = (list) => js_(list.map(String));
        // js_ escaped for a double-quoted attribute, as A would escape it, in one pass: the attribute's characters (& < > ")
        // and a string literal's (\\ ' and line ends) are apart, so each string is tested once for both and the whole text is
        // not scanned again. A key is a name and comes again on every row, so its text is kept.
        const SQA = Object.assign({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }, SQ);
        const sqa = (value) => {
            const text = String(value);
            return "'" + (/[\\'\n\r\u2028\u2029&<>"]/.test(text) ? text.replace(/[\\'\n\r\u2028\u2029&<>"]/g, (ch) => SQA[ch]) : text) + "'";
        };
        const keyTexts = new Map();
        const keyText = (key) => {
            let text = keyTexts.get(key);
            if (text === undefined) {
                if (keyTexts.size >= 4096) keyTexts.clear();
                text = sqa(key);
                keyTexts.set(key, text);
            }
            return text;
        };
        // Indexed loops, not map and join: this writes every row's fields-initial, and each callback is a call in the interpreter.
        const jsAttr = (value) => {
            if (value === null || value === undefined) return "null";
            const type = typeof value;
            if (type === "string") return sqa(value);
            if (type === "number" || type === "boolean") return String(value);
            if (Array.isArray(value)) {
                let out = "[";
                for (let i = 0; i < value.length; i++) out += (i ? "," : "") + jsAttr(value[i]);
                return out + "]";
            }
            const keys = Object.keys(value);
            let out = "{";
            for (let i = 0; i < keys.length; i++) out += (i ? "," : "") + keyText(keys[i]) + ":" + jsAttr(value[keys[i]]);
            return out + "}";
        };
        const quasarColor = (color) => (color === "success" ? "positive" : color === "danger" ? "negative" : color === "default" ? "" : color || "");
        // An icon attribute: a value with a space or a Font Awesome prefix (fa fa-plus, fa-plus) is a class list on an i element; any
        // other value is an icon name (Material Icons today, sym_o_* later) on a q-icon. left puts the on-left margin before a text.
        const iconIsClass = (name) => /\s/.test(name) || /^fa[\s-]/.test(name);
        const iconTag = (name, left) => (iconIsClass(name) ?
            '<i class="' + e(cls(name, "q-icon", left ? "on-left" : null)) + '"></i>' :
            '<q-icon name="' + e(name) + '" size="sm"' + (left ? ' class="on-left"' : "") + "></q-icon>");
        const icon = (name, text) => (name ? iconTag(name, text) + " " : "");
        const tooltipTag = (text) => (text ? "<q-tooltip>" + t(text) + "</q-tooltip>" : "");
        // The classes of a tonal (soft tinted) button, the secondary kind: the macros write unelevated primary for a submit, tonal for
        // a secondary action (a link outside a list cell, a dialog, a tool of a list), and flat for a minor one (reset, page size, icons).
        const tonal = (color, ...extra) => cls("m-btn-tonal", color && color !== "default" ? "text-" + color : null, ...extra);
        // The color and class of a link or menu button by its btn-type: an explicit primary is the filled primary button (the one main
        // action of a title row), and any other value, or none, is a tonal button tinted with that color.
        const btnKind = (btnType, ...extra) => (btnType === "primary" ?
            { color: "primary", class: cls(...extra) } :
            { class: tonal(quasarColor(btnType || "primary") || null, ...extra) });

        const OUTLINE_BG = ":bg-color";

        // A screen action's key (shortcut on a link, a dialog or a submit; docs/ui/Qvt-Client.md, Keys): one character that is not
        // a space, as ScreenSupport's shortcutOf reads it, and none in a list cell, where every row would have it. The element that
        // has it carries data-shortcut, which the shell's keymap presses (moqui.keymap.screenBindings), and shows it in an m-kbd.
        const KEY_BAD = /[\s\x00-\x1f\x7f-\x9f]/;
        const keyOf = (n) => {
            if (st.inList) return "";
            const chars = Array.from(String(at(n, "shortcut") || "").trim());
            return chars.length === 1 && !KEY_BAD.test(chars[0]) ? chars[0] : "";
        };
        const keyAttrs = (key) => (key ? { "data-shortcut": key, "aria-keyshortcuts": key !== key.toLowerCase() ? "Shift+" + key : key } : {});
        const keyHint = (key) => (key ? '<span class="m-kbd m-shortcut" aria-hidden="true">' + e(key) + "</span>" : "");

        // Per-unit state of the form being written. A form inside a form (a row action in a list) saves and restores it.
        const st = {};
        const saved = [];
        const reset = () => {
            Object.assign(st, {
                formName: "", fieldForm: "", owner: "", entry: "", multi: false, skipForm: false, inForm: false, inList: false, rowTexts: null,
                accordion: "", accIndex: 0, accActive: "", disabled: false, selectedForm: false, textLinks: false, menuItems: false, openDialog: null
            });
            saved.length = 0;
        };
        reset();
        const push = () => { saved.push(Object.assign({}, st)); };
        const pop = () => { const old = saved.pop(); if (old) Object.assign(st, old); };

        // A unit inside another (a section in a form-list cell, an included screen) starts from the state of the one around it, so
        // its links are the list's in-cell links with the row's ids, and gives that state back when it ends, so the rows after it
        // render as before. The outermost unit ($depth 0) starts afresh.
        const units = [];
        // A section, loop or include in a button-menu stands for its widgets: each link, label and dialog it writes is an
        // item of the menu. st.menuItems holds in the units it renders, and not in the body of a dialog among them.
        const menuSection = (render) => {
            const outer = st.menuItems;
            st.menuItems = true;
            try { render(); } finally { st.menuItems = outer; }
        };
        const menuItem = (text) => (st.menuItems ? '<q-item class="m-button-menu-item"><q-item-section>' + text + "</q-item-section></q-item>" : text);
        // Around the body of a container-dialog: its button is the menu's item, and what the body holds is not.
        const dialogStart = () => {
            st.openDialog = { menuItems: st.menuItems, outer: st.openDialog };
            st.menuItems = false;
            return st.openDialog.menuItems ? '<q-item class="m-button-menu-item"><q-item-section>' : "";
        };
        const containerDialogEnd = () => {
            const dialog = st.openDialog;
            st.openDialog = dialog.outer;
            st.menuItems = dialog.menuItems;
            w("</m-container-dialog>\n" + (st.menuItems ? "</q-item-section></q-item>" : ""));
        };

        // the outermost unit of a render ($depth 0) starts afresh and gives back the state of a render it ran inside
        const enter = (depth) => {
            secText = null;
            units.push({ st: Object.assign({}, st), saved: saved.slice(), displays, renderTexts, renderIcons, linkFormIds });
            if (!depth) {
                reset();
                displays = new WeakMap();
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
            saved.length = 0;
            outer.saved.forEach((item) => saved.push(item));
            displays = outer.displays;
            renderTexts = outer.renderTexts;
            renderIcons = outer.renderIcons;
            linkFormIds = outer.linkFormIds;
        };

        // Texts that come out the same on every row of a render: a text with no ${ expanded and localized, and the theme's
        // icon for a link text. New at each render's outermost unit, as displays is. A text whose localization holds a ${
        // (a LocalizedMessage template such as ProductNameTemplate) is expanded on each row: cached, every row of a list
        // showed the first row's.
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
        const nodeId = (n) => {
            const id = xn(at(n, "id"));
            return id ? id + entry() + sec() : "";
        };
        const fieldOf = (n) => n.parent.parent;
        const fname = (n) => at(fieldOf(n), "name");
        const formName = (n) => at(fieldOf(n).parent, "name");
        const fid = (n) => (st.fieldForm || xn(formName(n))) + "_" + fname(n) + entry() + sec();
        // The name of a field, and of a companion entry of it (name_display): in a row of a multi form the row index comes last, as the
        // fields-initial of the form names them (id_0, id_display_0).
        const fnmWith = (n, suffix) => fname(n) + suffix + (st.multi && st.entry !== "" && /^\d+$/.test(st.entry) ? "_" + st.entry : "");
        const fnm = (n) => fnmWith(n, "");
        const owner = () => st.owner || null;
        const tip = (n) => (at(n.parent, "tooltip") ? x(at(n.parent, "tooltip")) : null);
        const label = (n) => titleOf(n.parent);

        // The localized title of a field sub-node.
        const titleOf = (sub) => {
            let holder = sub;
            if (sub.name === "header-field" && sub.parent) {
                const header = first(sub.parent, "header-field");
                const dflt = first(sub.parent, "default-field");
                if (header?.attrs?.title !== undefined) holder = header;
                else if (dflt?.attrs?.title !== undefined) holder = dflt;
            }
            if (holder.attrs?.title !== undefined) return L(x(at(holder, "title")));
            const name = holder.parent ? at(holder.parent, "name") : "";
            return L(name.split(/(?=[A-Z])/).map((word) => (word.charAt(0).toUpperCase() + word.slice(1)).replace("Id", "ID")).join(" "));
        };

        // How a field binds. In a form the model is formProps.fields.name; outside one the value is given as model-value.
        const fieldRef = (name) => (/^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name) ? "formProps.fields." + name : "formProps.fields[" + sq(name) + "]");
        const bind = (name, value) => (st.inForm ? { "v-model": fieldRef(name), ":fields": "formProps.fields" } : { "model-value": value });
        const bindOnly = (name, value) => (st.inForm ? { "v-model": fieldRef(name) } : { "model-value": value });

        // A field the user may edit in a form others may fill in with them (sri.coEditForm): its name, and how its value is written,
        // which their browsers read it by (WebrootTogether.js). Not a hidden, password, file or find field, nor one that says so.
        const together = (n, kind, disabled) => {
            const field = fieldOf(n);
            if (!st.coEdit || disabled || st.disabled || at(field, "co-edit") === "false" || at(field, "ai-opt-out") === "true") return;
            st.coEdit.push([fnm(n), kind]);
        };

        const validation = (sub) => (at(sub, "validate-service") || at(sub, "validate-entity") ? sri.getFieldValidation(sub) : { classes: "" });
        const validate = (sub) => {
            const v = validation(sub);
            const has = (name) => v.classes.indexOf(name) >= 0;
            return { required: has("required") || at(sub, "required") === "true", email: has("email"), url: has("url"), number: has("number"), digits: has("digits"), v };
        };
        // The required prop of a widget: required by its validation or its required attribute, else bound to its require-when;
        // each while its visible-when, if any, holds: a hidden field is not required.
        const requiredAttrs = (n, check) => {
            const sub = n.parent;
            const requireWhen = sub && !check.required ? first(sub, "require-when") : null;
            if (!check.required && !requireWhen) return {};
            const shown = sub ? whenExpr(first(sub, "visible-when")) : "";
            if (check.required) return shown ? { ":required": shown } : { required: true };
            const holds = whenExpr(requireWhen) || "true";
            return { ":required": shown ? "(" + holds + ")&&(" + shown + ")" : holds };
        };
        // The rules of a field as the template array of functions, the messages localized here.
        const rulesOf = (n, check) => {
            const rules = [];
            if (at(n, "rules")) rules.push(at(n, "rules"));
            // getFieldValidationJsRules; a required field is the widget's required prop.
            const sub = n.parent;
            const js = at(sub, "validate-service") || at(sub, "validate-entity") ? sri.getFieldValidationJsRules(sub, isNumberInput(n)) : [];
            js.forEach((rule) => { if (rule.expr !== "!!value") rules.push("value => (" + rule.expr + ") || " + sq(rule.message)); });
            return rules.length ? "[" + rules.join(",") + "]" : null;
        };
        // Inputmask patterns (9 digit, a letter, * any) to the tokens Quasar's mask uses.
        const quasarMask = (mask) => mask.replace(/9/g, "#").replace(/a/g, "S").replace(/\*/g, "N");

        // Remote options: the URL, its fixed parameters, and the fields it depends on as {parameter: field}.
        // The fields it depends on are the row's own in a multi form-list, whose fields are named name_N (fnmWith).
        const remote = (holder, transition) => {
            const url = sri.makeUrlByType(transition, "transition", holder, "false");
            const params = Object.assign({}, url.getParameterMap());
            const deps = kids(holder, "depends-on");
            const dependsOn = {};
            const row = st.multi && st.entry !== "" && /^\d+$/.test(st.entry) ? "_" + st.entry : "";
            deps.forEach((dep) => { dependsOn[at(dep, "parameter") || at(dep, "field")] = at(dep, "field") + row; delete params[at(dep, "parameter") || at(dep, "field")]; });
            const clean = {};
            Object.keys(params).forEach((key) => { if (params[key] !== null && params[key] !== undefined && params[key] !== "") clean[key] = params[key]; });
            // a transition declared method="get" answers GET alone (any other method is a 405), so the drop-down asks with GET
            const method = typeof url.getTransitionMethod === "function" && url.getTransitionMethod() === "get" ? "get" : null;
            return { url: url.url, params: clean, dependsOn, hasDepends: deps.length > 0, method };
        };

        // ---- values of the fields of a form, for fields-initial ----

        const display = (n, field) => {
            const unit = at(n, "currency-unit-field");
            const hideSymbol = at(n, "currency-hide-symbol") === "true";
            const currency = (value) => (hideSymbol ? ec.l10n.formatCurrencyNoSymbol(value, ec.resource.expression(unit, "")) : ec.l10n.formatCurrency(value, ec.resource.expression(unit, "")));
            if (at(n, "text")) {
                const map = at(n, "text-map") ? ec.resource.expression(at(n, "text-map"), "") : null;
                const text = map ? ec.resource.expand(at(n, "text"), "", map) : ec.resource.expand(at(n, "text"), "");
                return unit ? currency(text) : text;
            }
            if (unit) return currency(sri.getFieldValue(field, ""));
            return sri.getFieldValueString(n);
        };

        // The text of a text-line. A browser's number input takes and sends a plain number alone (65000.5, in every locale), and shows
        // an empty field for one with the user's separators, so that has the value without them, the zeros after its fraction or
        // its format (docs/ui/Qvt-Client.md, Number fields).
        const isNumberInput = (n) => n.name === "text-line" && at(n, "input-type") === "number";
        const inputText = (n) => {
            if (!isNumberInput(n)) return sri.getFieldValueString(n);
            const plain = sri.getFieldValuePlainString(fieldOf(n), at(n, "default-value"));
            return /^-?\d+\.\d+$/.test(plain) ? plain.replace(/\.?0+$/, "") : plain;
        };

        // What addValue reads of a widget, once for each widget: a list row asks it of every field on every row.
        const valueWidgets = new WeakMap();
        const valueWidgetOf = (widget) => {
            let v = valueWidgets.get(widget);
            if (!v) {
                const kind = widget.name;
                v = {
                    kind, plainDisplay: kind === "display" && !at(widget, "text") && !at(widget, "currency-unit-field"),
                    noCurrent: at(widget, "no-current-selected-key"),
                    alsoHidden: !at(widget, "also-hidden") || at(widget, "also-hidden") === "true",
                    entityName: at(widget, "entity-name"), text: at(widget, "text")
                };
                valueWidgets.set(widget, v);
            }
            return v;
        };

        // The widget's contribution to the values of its field: the named values of ScreenRenderImpl.addFormFieldValue.
        const addValue = (out, widget, field, name, plainSub) => {
            const v = valueWidgetOf(widget);
            // a display's value string comes with its plain value, from one lookup of the field; in a list row whose field part
            // sets nothing, the display's cell reads the same values in the same frame, so it takes them from rowTexts
            const shown = v.plainDisplay ? sri.getFieldValueTexts(widget, true) : null;
            if (shown && plainSub && st.rowTexts) st.rowTexts.set(widget, shown);
            let plain = shown ? shown[1] : sri.getFieldValuePlainString(field, "", true);
            if (blank(plain)) plain = xn(v.noCurrent);
            if (plain && plain.charAt(0) === "[") plain = plain.substring(1, plain.length - 1).replace(/ /g, "");
            const kind = v.kind;
            // the two kinds of a list's cells first, with no list of the plain value's parts
            if (kind === "display") {
                if (v.alsoHidden) out[name] = plain;
                out[name + "_display"] = shown ? shown[0] : display(widget, field);
                return;
            }
            if (kind === "link") {
                if (blank(plain)) return;
                out[name] = plain;
                let text = null;
                if (v.entityName) {
                    try { text = sri.getFieldEntityValue(widget); } catch (err) { text = null; }
                } else if (v.text) text = xc(v.text);
                if (text !== null && text !== undefined) {
                    text = String(text).trim();
                    // A display or display-entity before the link in the same field keeps its text (Java let the link replace it, so
                    // `display-entity` + `link` showed the id twice).
                    if (text && text !== "null" && text.indexOf("null:") !== 0 && !(name + "_display" in out)) out[name + "_display"] = text;
                }
                return;
            }
            const current = plain ? plain.split(",") : null;
            if (kind === "drop-down") {
                if (xn(at(widget, "allow-multiple")) === "true") {
                    out[name] = current;
                    out[name + "_op"] = "in";
                } else out[name] = current && current.length ? current[0] : null;
                if (xn(at(widget, "show-not")) === "true") out[name + "_not"] = ctx(name + "_not") || "N";
            } else if (kind === "text-line" || kind === "text-area" || kind === "lookup") {
                out[name] = inputText(widget);
            } else if (kind === "scan-input") {
                // the id a scan resolves to and its companions, which m-scan-input fills for each scan
                out[name] = sri.getFieldValueString(widget);
                out[name + "_type"] = "";
                out[name + "_scanText"] = "";
                out[at(widget, "scan-id-field") || "scanId"] = "";
            } else if (kind === "check") {
                const keys = Array.from(sri.getFieldOptions(widget).keys());
                if (xn(at(widget, "all-checked")) === "true") out[name] = keys;
                else out[name] = (current || []).filter((value) => keys.includes(value));
            } else if (kind === "date-find") {
                const type = at(widget, "type");
                const format = type === "date" ? "yyyy-MM-dd" : type === "time" ? "HH:mm" : "yyyy-MM-dd HH:mm";
                const fmt = (value) => { if (blank(value)) return ""; try { return ec.l10n.format(value, format); } catch (err) { return String(value); } };
                out[name + "_from"] = fmt(ctx(name + "_from") || at(widget, "default-value-from"));
                out[name + "_thru"] = fmt(ctx(name + "_thru") || at(widget, "default-value-thru"));
            } else if (kind === "date-period") {
                ["_poffset", "_period", "_pdate", "_from", "_thru"].forEach((suffix) => { out[name + suffix] = blank(ctx(name + suffix)) ? null : String(ctx(name + suffix)); });
            } else if (kind === "time-range") {
                Object.assign(out, timeRangeValues(widget));
            } else if (kind === "date-time") {
                const type = at(widget, "type");
                const format = at(widget, "format") || (type === "date" ? "yyyy-MM-dd" : type === "time" ? "HH:mm" : "yyyy-MM-dd HH:mm");
                out[name] = sri.getFieldValueString(field, at(widget, "default-value"), format, type || "date-time");
            } else if (kind === "display-entity") {
                if (!at(widget, "also-hidden") || at(widget, "also-hidden") === "true") out[name] = plain;
                out[name + "_display"] = sri.getFieldEntityValue(widget) || "";
            } else if (kind === "hidden") {
                out[name] = sri.getFieldValuePlainString(field, at(widget, "default-value"), true);
            } else if (kind === "file" || kind === "ignored" || kind === "password") {
                // nothing to seed
            } else if (kind === "radio") {
                out[name] = sri.getFieldValueString(field, at(widget, "no-current-selected-key"), "");
            } else if (kind === "range-find") {
                out[name + "_from"] = blank(ctx(name + "_from")) ? null : ctx(name + "_from");
                out[name + "_thru"] = blank(ctx(name + "_thru")) ? null : ctx(name + "_thru");
            } else if (kind === "text-find") {
                out[name] = sri.getFieldValueString(widget);
                out[name + "_op"] = ctx(name + "_op") || at(widget, "default-operator") || "contains";
                out[name + "_not"] = ctx(name + "_not") || "N";
                let ic = ctx(name + "_ic");
                if (blank(ic) && (!at(widget, "ignore-case") || at(widget, "ignore-case") === "true")) ic = "Y";
                out[name + "_ic"] = ic || "N";
            } else if (kind !== "submit" && kind !== "reset" && kind !== "label" && kind !== "image" && kind !== "visible-when" && kind !== "require-when") {
                out[name] = plain;
            }
        };

        // descs: [{name, field, subs: [{cond, sets, widgets}]}]. Row kind r picks the first conditional-field that holds
        // and else the default-field. The other kinds have one sub-node.
        // Indexed loops: this runs for every row of a list, and each forEach callback is a call in the interpreter.
        const fieldValues = (out, descs) => {
            for (let d = 0; d < descs.length; d++) {
                const desc = descs[d];
                const subs = desc.subs;
                let active = null;
                for (let s = 0; s < subs.length; s++) {
                    const sub = subs[s];
                    if (sub.cond === null || sub.cond === undefined) { if (!active) active = sub; continue; }
                    try { if (ec.resource.condition(sub.cond, "")) { active = sub; break; } } catch (err) { /* a bad condition does not hold */ }
                }
                if (!active) continue;
                const sets = active.sets;
                const pushed = sets && sets.length;
                if (pushed) { sri.pushContext(); for (let i = 0; i < sets.length; i++) sri.setInContext(sets[i]); }
                try {
                    const widgets = active.widgets;
                    for (let i = 0; i < widgets.length; i++) addValue(out, widgets[i], desc.field, desc.name, !pushed);
                } finally {
                    if (pushed) sri.popContext();
                }
            }
            return out;
        };

        // What the app's page was opened for (docs/ui/Qvt-Client.md, Page parameters), which the forms of the page have under their
        // own fields.
        const pageParams = () => sri.getScreenUrlInstance().getPageParameterMap();
        const pageQuery = () => {
            const params = pageParams();
            return Object.keys(params).map((key) => "&" + encodeURIComponent(key) + "=" + encodeURIComponent(params[key])).join("");
        };
        const hiddenParams = (n) => Object.assign(pageParams(), sri.getFormHiddenParameters(n));
        const orderList = () => { const text = ctx("orderByField"); return text ? String(text).split(",") : []; };

        const descNames = (descs) => descs.map((desc) => desc.name);
        // In a row also what the page itself was opened with (moquiPageValues, which the answer url="." goes by): names are those that
        // the form has fields or hidden parameters for, ofList a list's row form.
        const pageValues = (out, url, names, ofList) => {
            const said = url.getFormPageValues(names, ofList);
            if (said) out.moquiPageValues = said;
            return out;
        };

        const singleValues = (n, descs, url) => {
            const out = pageValues(url.getPageParameterMap(), url, descNames(descs), false);
            if (at(n, "pass-through-parameters") === "true") Object.assign(out, sri.getScreenUrlInstance().getPassThroughParameterMap());
            out.moquiFormName = at(n, "name");
            const stamp = sri.getNamedValuePlain("lastUpdatedStamp", n);
            if (stamp) out.lastUpdatedStamp = stamp;
            return fieldValues(out, descs);
        };

        const headerValues = (n, descs) => {
            const out = Object.assign({}, hiddenParams(n));
            fieldValues(out, descs);
            out.orderByField = orderList();
            if (ctx("formListFindId")) out.formListFindId = ctx("formListFindId");
            const size = ctx(at(n, "list") + "PageSize") || ctx("pageSize");
            if (size) out.pageSize = String(size);
            return out;
        };

        // params: the url's parameter map, when the caller has read it already (a list's url, the same for each row)
        const rowValues = (n, descs, url, params) => {
            const out = {};
            Object.assign(out, params || url.getParameterMap(), sri.getFormHiddenParameters(n));
            fieldValues(out, descs);
            out.moquiFormName = at(n, "name");
            out.pageIndex = String(ctx("pageIndex") || "0");
            const orderBy = ctx("orderByField");
            if (orderBy) out.orderByField = String(orderBy);
            return out;
        };

        const initial = (values) => js_(values);

        // The validation errors a redirect saved for this form, which m-form shows by their fields. None writes no attribute.
        const savedErrors = (formName) => {
            const saved = (ec.web && ec.web.savedValidationErrors) || [];
            const mine = [];
            for (const ve of saved) if (ve && ve.field && (!ve.form || ve.form === formName)) mine.push(ve);
            return mine.length ? js_(mine) : null;
        };

        // ---- inputs ----

        const colorClass = (check) => null;

        const textLine = (n) => {
            const id = fid(n);
            const name = fnm(n);
            const value = inputText(n);
            const check = validate(n.parent);
            if (at(n, "ac-transition")) {
                const remoteInfo = remote(n, at(n, "ac-transition"));
                const initialText = at(n, "ac-initial-text") ? x(at(n, "ac-initial-text"))
                    : (sri.getFieldTransitionValue(at(n, "ac-transition"), n, value, "label", false) || value);
                w("<m-drop-down" + A(Object.assign({
                    name, id, label: label(n), form: owner(), disable: st.disabled || null, "allow-empty": true, "server-search": true,
                    // ac-min-length unset is 1, as the XSD, html and tui have it; the browser's own default is the dynamic-options rule
                    ":server-min-length": /^\s*\d+\s*$/.test(at(n, "ac-min-length")) ? at(n, "ac-min-length").trim() : "1", "server-delay": at(n, "ac-delay") || null, combo: at(n, "ac-use-actual") === "true" ? true : null,
                    "options-url": remoteInfo.url, "options-method": remoteInfo.method, ":options-parameters": js_(remoteInfo.params), ":depends-on": js_(remoteInfo.dependsOn),
                    "depends-optional": at(n, "depends-optional") === "true" ? true : null, tooltip: tip(n),
                    ":options": value ? js_([{ value, label: initialText || value }]) : "[]", "options-load-init": value ? true : null
                }, bind(name, value))) + "></m-drop-down>");
                together(n, "choice");
                return;
            }
            const align = at(fieldOf(n), "align");
            const mask = xn(at(n, "mask"));
            const disabled = st.disabled || cond(at(n, "disabled"));
            const attrs = {
                id, type: at(n, "input-type") || (check.email ? "email" : check.url ? "url" : "text"), name, label: label(n),
                prefix: at(n, "prefix") ? x(at(n, "prefix")) : null, size: at(n, "size") || null, style: at(n, "size") ? null : "width:100%;",
                maxlength: at(n, "maxlength") || null, disable: disabled || null,
                class: cls(check.v.classes || null, align === "center" ? "text-center" : align === "right" ? "text-right" : null),
                ...requiredAttrs(n, check), mask: mask ? quasarMask(mask) : null, "fill-mask": mask ? "_" : null,
                "reverse-fill-mask": mask && check.number ? true : null, ":rules": rulesOf(n, check), form: owner(), tooltip: tip(n),
                // m-text-line hands it on to its input
                inputmode: at(n, "input-mode") || null
            };
            Object.assign(attrs, defaultAttrs(n));
            w("<m-text-line" + A(Object.assign(attrs, bind(name, value))) + "></m-text-line>");
            // the browser's own number input has one form for all; a text with a mask is another's when it is whole
            if (attrs.type !== "password") together(n, attrs.type === "number" ? "plain" : check.number ? "number" : mask ? "masked" : "text", disabled);
        };

        // The default-transition of a text line or a text area.
        const defaultAttrs = (n) => {
            if (!at(n, "default-transition")) return {};
            const remoteInfo = remote(n, at(n, "default-transition"));
            return {
                "default-url": remoteInfo.url, "default-load-init": true, "depends-optional": at(n, "depends-optional") === "true" ? true : null,
                ":depends-on": js_(remoteInfo.dependsOn), ":default-parameters": js_(remoteInfo.params)
            };
        };

        // A scan field (scan-input): m-scan-input posts the text to the scanResolve transition of this screen, which runs the
        // resolver the screen names for this form and field, with the parameter children (the screen's context) and the
        // depends-on fields. It fills the field with the id of one match and its companions (name_type, name_scanText and the
        // scan-id-field), and submits the form; several matches open its chooser.
        const scanInput = (n) => {
            const name = fnm(n);
            const remoteInfo = remote(n, "scanResolve");
            const params = Object.assign({ scanForm: at(fieldOf(n).parent, "name"), scanField: fname(n) }, remoteInfo.params);
            const placeholder = at(n, "placeholder") ? L(x(at(n, "placeholder"))) : null;
            w("<m-scan-input" + A(Object.assign({
                name, id: fid(n), label: label(n), form: owner(), disable: st.disabled || null, tooltip: tip(n),
                "resolve-url": remoteInfo.url, ":resolve-parameters": js_(params), ":depends-on": remoteInfo.hasDepends ? js_(remoteInfo.dependsOn) : null,
                "allowed-types": at(n, "allowed-types") || null, "scan-id-field": at(n, "scan-id-field") || null,
                ":auto-submit": at(n, "auto-submit") === "false" ? "false" : null, confirm: at(n, "confirm") === "true" ? true : null,
                placeholder, size: at(n, "size") || null, maxlength: at(n, "maxlength") || null
            }, bindOnly(name, sri.getFieldValueString(n)))) + "></m-scan-input>");
        };

        // A text area; editor-type rich or rich-light is the Tiptap editor of m-rich-text (inside m-text-area), whose mentions
        // search the mention-transition and whose record links search the record-transition (each its URL and fixed parameters).
        const textArea = (n) => {
            const check = validate(n.parent);
            const name = fnm(n);
            const editorType = x(at(n, "editor-type")) || null;
            const rich = /^rich/.test(editorType || "");
            const mention = at(n, "mention-transition") && rich ? remote(n, at(n, "mention-transition")) : null;
            const record = at(n, "record-transition") && rich ? remote(n, at(n, "record-transition")) : null;
            w("<m-text-area" + A(Object.assign({
                name, id: fid(n), label: label(n), "editor-type": editorType, language: editorType === "code" ? at(n, "language") || null : null,
                rows: at(n, "rows") || "3",
                cols: at(n, "cols") || null, style: at(n, "cols") ? null : "width:100%;", readonly: at(n, "read-only") === "true",
                autogrow: at(n, "autogrow") === "true", maxlength: at(n, "maxlength") || null, ...requiredAttrs(n, check),
                disable: st.disabled || null, form: owner(), tooltip: tip(n),
                "mention-url": mention ? mention.url : null, ":mention-parameters": mention && Object.keys(mention.params).length ? js_(mention.params) : null,
                "record-url": record ? record.url : null, ":record-parameters": record && Object.keys(record.params).length ? js_(record.params) : null
            }, defaultAttrs(n), (at(n, "default-transition") ? bind : bindOnly)(name, sri.getFieldValueString(n)))) + "></m-text-area>");
            // the changes several people make in a plain text are merged; in a formatted one the last text set stands
            together(n, rich || editorType === "html" ? "text" : "long", at(n, "read-only") === "true");
        };

        const password = (n) => {
            const check = validate(n.parent);
            const name = fnm(n);
            w("<m-text-line" + A(Object.assign({
                id: fid(n), type: "password", name, label: label(n), size: at(n, "size") || "25", maxlength: at(n, "maxlength") || null,
                autocomplete: xn(at(n, "autocomplete")) || "new-password",
                ...requiredAttrs(n, check), disable: st.disabled || null, form: owner(), tooltip: tip(n)
            }, bindOnly(name, ""))) + "></m-text-line>");
        };

        const file = (n) => {
            const name = fnm(n);
            w("<m-file" + A(Object.assign({
                name, id: fid(n), label: label(n), size: at(n, "size") || "30", multiple: at(n, "multiple") === "true",
                accept: at(n, "accept") ? x(at(n, "accept")) : null, maxlength: at(n, "maxlength") || null, disable: st.disabled || null,
                form: owner(), tooltip: tip(n)
            }, bindOnly(name, null))) + "></m-file>");
        };

        const hidden = (n) => {
            if (st.inForm) return;
            w("<input" + A({
                type: "hidden", name: fnm(n), id: fid(n), value: sri.getFieldValuePlainString(fieldOf(n), at(n, "default-value"), true), form: owner()
            }) + ">\n");
        };

        const reset_ = (n) => {
            w("<q-btn" + A({
                dense: true, flat: true, "no-caps": true, type: "reset", name: fnm(n), id: fid(n), form: owner()
            }) + ">" + tooltipTag(tip(n)) + t(label(n)) + "</q-btn>");
        };

        const submit = (n) => {
            const title = label(n);
            const text = at(n, "text") ? x(at(n, "text")) : title;
            const confirmation = x(at(n, "confirmation"));
            const iconClass = xn(at(n, "icon")) || sri.getThemeIconClass(text) || "";
            const image = first(n, "image");
            let body = tooltipTag(tip(n)) + (iconClass ? iconTag(iconClass, !image) : "");
            if (image) {
                const src = sri.makeUrlByType(at(image, "url"), at(image, "url-type") || "content", null, "true");
                body += "<img" + A({ src: src.url, alt: at(image, "alt") || title, width: at(image, "width") || null, height: at(image, "height") || null }) + ">";
            } else body += t(text);
            const key = st.disabled ? "" : keyOf(n);
            w("<q-btn" + A(Object.assign({
                dense: true, ":outline": st.inForm ? "!formProps.hasFieldsChanged" : null, ":unelevated": st.inForm ? "formProps.hasFieldsChanged" : null,
                unelevated: st.inForm ? null : true, "no-caps": true, type: "submit",
                name: fnm(n), value: fnm(n), id: fid(n), color: quasarColor(xn(at(n, "type")) || "primary") || null, disabled: st.disabled || null,
                "data-confirm": confirmation || null, form: owner()
            }, keyAttrs(key))) + ">" + body + keyHint(key) + "</q-btn>");
        };

        // ---- dates ----

        const dateDefault = (n) => (at(n, "type") === "time" ? "HH:mm" : at(n, "type") === "date" ? "yyyy-MM-dd" : "yyyy-MM-dd HH:mm");
        // Java date patterns to the tokens of the Quasar date mask: a is AM/PM, d is the day and y the year.
        const maskFormat = (format) => format.replace(/a/g, "A").replace(/d/g, "D").replace(/y/g, "Y");

        const dateTime = (n) => {
            const format = at(n, "format") || dateDefault(n);
            const name = fnm(n);
            const check = validate(n.parent);
            const value = sri.getFieldValueString(fieldOf(n), at(n, "default-value"), format, at(n, "type") || "date-time");
            w("<m-date-time" + A(Object.assign({
                id: fid(n), name, type: at(n, "type") || null, size: at(n, "size") || null, label: label(n), disable: st.disabled || null,
                format: maskFormat(format), ...requiredAttrs(n, check), ":rules": at(n, "rules") ? "[" + at(n, "rules") + "]" : null,
                "auto-year": at(n, "auto-year") || "true", ":minute-step": at(n, "minute-stepping") || "5", form: owner(), tooltip: tip(n)
            }, bindOnly(name, value))) + "></m-date-time>");
            // a date and time is another text in another time zone; a date or a time alone is sent as its text, when it is whole. (What
            // a time stamp shows as at first may be another day east of UTC: sri.getFieldValueString.)
            together(n, (/^(date|time)$/.test(at(n, "type")) ? "date " : "instant ") + maskFormat(format));
        };

        const timeRangeNames = (n) => [at(n, "from-name") || "from", at(n, "thru-name") || "thru"];
        const timeRangeValues = (n) => {
            const names = timeRangeNames(n);
            const value = (name, fallback) => (blank(ctx(name)) ? x(fallback) : String(ctx(name)));
            return { [names[0]]: value(names[0], at(n, "default-from") || "now-7d"), [names[1]]: value(names[1], at(n, "default-thru") || "now") };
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
            const title = label(n);
            const one = (suffix, text, def) => '<span class="form-date-find"><m-date-time' + A(Object.assign({
                id: id + suffix, name: name + suffix, type: at(n, "type") || null, size: at(n, "size") || null, label: title + " " + L(text),
                format: maskFormat(format), form: owner(), tooltip: tip(n)
            }, bindOnly(name + suffix, formatted(ctx(name + suffix) || def, format)))) + "></m-date-time></span>";
            w(one("_from", "From", at(n, "default-value-from")) + one("_thru", "Thru", at(n, "default-value-thru")));
        };

        const datePeriod = (n) => {
            const name = fnm(n);
            const values = {};
            ["_poffset", "_period", "_pdate", "_from", "_thru"].forEach((suffix) => {
                const value = ctx(name + suffix);
                values[name + suffix] = suffix === "_period" ? String(value).toLowerCase() : String(value);
            });
            w("<m-date-period" + A({
                name, id: fid(n), "allow-empty": at(n, "allow-empty") !== "false", "from-thru-type": at(n, "time") === "true" ? "date-time" : "date",
                label: label(n), ":fields": st.inForm ? "formProps.fields" : js_(values), form: owner(), tooltip: tip(n)
            }) + "></m-date-period>");
        };

        // A time-range: the from and thru texts (date math) it posts, as asked for, else its defaults.
        const timeRange = (n) => {
            const names = timeRangeNames(n);
            w("<m-time-range" + A({
                name: fnm(n), id: fid(n), "from-name": names[0], "thru-name": names[1], label: label(n),
                ":fields": st.inForm ? "formProps.fields" : js_(timeRangeValues(n)), form: owner(), tooltip: tip(n)
            }) + "></m-time-range>");
        };

        const rangeFind = (n) => {
            const name = fnm(n);
            w("<m-range-find" + A({
                name, id: fid(n), label: label(n), size: at(n, "size") || "10", maxlength: at(n, "maxlength") || null, form: owner(), tooltip: tip(n),
                ":fields": st.inForm ? "formProps.fields" : js_({ [name + "_from"]: ctx(name + "_from") || at(n, "default-value-from"), [name + "_thru"]: ctx(name + "_thru") || at(n, "default-value-thru") })
            }) + "></m-range-find>");
        };

        const textFind = (n) => {
            const name = fnm(n);
            const hide = at(n, "hide-options") || "false";
            const ic = param(name + "_ic") === "Y" || !at(n, "ignore-case") || at(n, "ignore-case") === "true";
            w("<m-text-find" + A({
                name, id: fid(n), label: label(n), size: at(n, "size") || "30", maxlength: at(n, "maxlength") || null, "hide-options": hide, form: owner(), tooltip: tip(n),
                ":fields": st.inForm ? "formProps.fields" : js_({
                    [name]: sri.getFieldValueString(n), [name + "_op"]: param(name + "_op") || at(n, "default-operator") || "contains",
                    [name + "_not"]: param(name + "_not") === "Y" ? "Y" : "N", [name + "_ic"]: ic ? "Y" : "N"
                })
            }) + "></m-text-find>");
        };

        // ---- options ----

        const optionList = (options, current, multiple) => {
            const out = [];
            options.forEach((text, key) => out.push({ value: key, label: text }));
            return out;
        };

        const dropDown = (n) => {
            const id = fid(n);
            const name = fnm(n);
            const multiple = xn(at(n, "allow-multiple")) === "true";
            const allowEmpty = $F.allowEmpty(xn(at(n, "allow-empty")), !!n.parent && n.parent.name === "header-field");
            const dyn = first(n, "dynamic-options");
            const options = sri.getFieldOptions(n);
            let current = sri.getFieldValuePlainString(fieldOf(n), "");
            if (!current) current = xn(at(n, "no-current-selected-key"));
            if (current.indexOf("[") === 0) current = current.substring(1, current.length - 1).replace(/ /g, "");
            const currentList = current ? current.split(",") : [];
            if (multiple) current = "";
            else current = currentList[0] || "";
            // with an empty value not allowed the first option is the value, as m-drop-down's mount gives it: but with
            // required-manual-select only for one option that does not submit on select, so the user chooses among more
            const manual = at(n, "required-manual-select") === "true" && (at(n, "submit-on-select") === "true" || options.size !== 1);
            if (!multiple && !allowEmpty && !current && options.size > 0 && !manual) current = options.keys().next().value;
            let description = options.get(current);
            const optionsHasCurrent = !!description;
            if (!optionsHasCurrent && at(n, "current-description")) description = x(at(n, "current-description"));
            // the current value of a remote list shows its label when the page is written
            if (!description && dyn && current && !multiple) {
                description = sri.getFieldTransitionValue(at(dyn, "transition"), dyn, current, at(dyn, "label-field") || "label", false);
            }
            const check = validate(n.parent);
            const list = optionList(options);
            if (current && !multiple && !optionsHasCurrent) list.unshift({ value: current, label: description || current });
            const attrs = {
                name, id, label: label(n), disable: st.disabled || null, form: owner(), size: at(n, "size") || null,
                class: cls(dyn ? "dynamic-options" : null, xn(at(n, "style")) || null, check.v.classes || null),
                multiple: multiple || null, "allow-empty": allowEmpty || null, combo: at(n, "combo-box") === "true" ? true : null,
                "required-manual-select": at(n, "required-manual-select") === "true" ? true : null,
                "submit-on-select": at(n, "submit-on-select") === "true" ? true : null, ...requiredAttrs(n, check), tooltip: tip(n), ":options": js_(list)
            };
            if (dyn) {
                const remoteInfo = remote(dyn, at(dyn, "transition"));
                const serverSearch = $F.serverSearch(at(dyn, "server-search"));
                Object.assign(attrs, {
                    "options-url": remoteInfo.url, "options-method": remoteInfo.method, "value-field": at(dyn, "value-field") || "value", "label-field": at(dyn, "label-field") || "label",
                    "depends-optional": at(dyn, "depends-optional") === "true" ? true : null, ":depends-on": js_(remoteInfo.dependsOn),
                    ":options-parameters": js_(remoteInfo.params), "server-search": serverSearch || null,
                    ":server-delay": at(dyn, "delay") || null,
                    // with the new answers the resolved length, always (min-length unset is 0, as the browser's own default); with the old, as written
                    ":server-min-length": $F.v2 && serverSearch ? String($F.minLength(at(dyn, "min-length"))) : at(dyn, "min-length") || null,
                    // A single dependency still needs its initial options before form validation.
                    "options-load-init": remoteInfo.hasDepends || (dyn.children || []).length > 1 || undefined
                });
                if (!attrs["options-load-init"]) delete attrs["options-load-init"];
            }
            const model = multiple ? bind(name, currentList.filter((item) => item)) : bind(name, current);
            if (!st.inForm && multiple) { delete model["model-value"]; model[":model-value"] = js_(currentList.filter((item) => item)); }
            let out = "<m-drop-down" + A(Object.assign(attrs, model)) + ">";
            if (xn(at(n, "show-not")) === "true") {
                out += "<template v-slot:after><m-check" + A(Object.assign({
                    name: name + "_not", id: id + "_not", toggle: true, "true-value": "Y", "false-value": "N", "single-label": L("Not"), form: owner()
                }, st.inForm ? { "v-model": fieldRef(name + "_not") } : { "model-value": param(name + "_not") === "Y" ? "Y" : "N" })) + "></m-check></template>";
            }
            w(out + "</m-drop-down>");
            together(n, multiple ? "choices" : "choice");
        };

        const checkOrRadio = (n, kind) => {
            const options = sri.getFieldOptions(n);
            let current = sri.getFieldValueString(n);
            if (!current) current = xn(at(n, "no-current-selected-key"));
            const name = fnm(n);
            const list = optionList(options);
            const allChecked = xn(at(n, "all-checked"));
            const tag = kind === "checkbox" ? "m-check" : "m-radio";
            let value;
            if (kind === "checkbox") {
                value = allChecked === "true" ? list.map((item) => item.value) : current ? current.split(",").filter((item) => item && list.some((o) => o.value === item)) : [];
            } else value = current;
            const attrs = {
                name, id: fid(n), label: label(n), ":options": js_(list), disable: st.disabled || null, form: owner(), tooltip: tip(n),
                class: kind === "checkbox" ? xn(at(n, "container-style")) || null : null, "no-wrapper": kind === "checkbox" && at(n, "no-wrapper") === "true" ? true : null
            };
            const model = st.inForm ? { "v-model": fieldRef(name) } : kind === "checkbox" ? { ":model-value": js_(value) } : { "model-value": value };
            w("<" + tag + A(Object.assign(attrs, model)) + "></" + tag + ">");
            together(n, kind === "checkbox" ? "choices" : "choice");
        };

        // ---- display ----

        // The tags a label or an editable's text is written in, the XSD's list: another type is a span, so a type is never
        // markup of its own (`type="img src=x @error=..."`).
        const LABEL_TAGS = new Set(["p", "pre", "code", "div", "span", "strong", "i", "h1", "h2", "h3", "h4", "h5", "h6", "dt", "dd"]);
        const labelTag = (n) => (LABEL_TAGS.has(at(n, "type")) ? at(n, "type") : "span");
        // encode="false" writes text as markup, but not while the screen stands at a preview's proposed text
        // (sri.isOverlaid()): the model's markup does not run in the application's origin (SEC-AI-82).
        const rawText = (n) => at(n, "encode") === "false" && !sri.isOverlaid();

        // The attributes of a display element and its label, read once a render for each element: a unit's elements are made
        // once and frozen, and a form-list row reads every one of its cells again. The label is localized, so it is kept for
        // the render only (enter clears these at a render's outermost unit), and a title with an expression is not kept.
        let displays = new WeakMap();
        const displayOf = (n) => {
            let d = displays.get(n);
            if (!d) {
                const field = fieldOf(n);
                const sub = n.parent;
                const alsoHidden = at(n, "also-hidden");
                // the column's, which the field literal carries (fieldAttrs)
                const align = at(field, "align");
                const titled = [sub, first(field, "header-field"), first(field, "default-field")]
                    .some((holder) => holder && holder.attrs && String(holder.attrs.title ?? "").indexOf("${") >= 0);
                d = {
                    field, alsoHidden: !alsoHidden || alsoHidden === "true", dyn: !!at(n, "dynamic-transition"),
                    alignClass: align === "center" ? "text-center" : align === "right" ? "text-right" : null,
                    labelWrapper: !!(field.parent && field.parent.name === "form-single"), unit: at(n, "currency-unit-field"),
                    text: at(n, "text"), encode: at(n, "encode") !== "false", style: at(n, "style"), tooltip: at(sub, "tooltip"),
                    label: titled ? null : label(n), fieldName: fname(n), formName: formName(n)
                };
                // the field's own value (no text, no currency) of an id field: m-id, drawn in the mono font as text
                d.id = !d.text && !d.unit && /I[dD]$/.test(d.fieldName);
                displays.set(n, d);
            }
            return d;
        };

        const displayWidget = (n) => {
            const d = displayOf(n);
            const field = d.field;
            // fid and fnm of n, from the names read once for the element
            const id = (st.fieldForm || xn(d.formName)) + "_" + d.fieldName + entry() + sec();
            const name = d.fieldName + (st.multi && st.entry !== "" && /^\d+$/.test(st.entry) ? "_" + st.entry : "");
            const alsoHidden = d.alsoHidden && !st.skipForm;
            const dyn = d.dyn;
            const labelWrapper = d.labelWrapper;
            // the value string, the plain value and its type (BigDecimal, Long...) of the field, from one lookup of it
            const texts = (st.rowTexts && st.rowTexts.get(n)) || sri.getFieldValueTexts(n, !d.text && !d.unit);
            let value = !d.text && !d.unit ? texts[0] : display(n, field);
            // The attributes in A's order, written one by one: an object for A costs more than the text in every cell of a list.
            // The value's type, currency and the alignment are class names that need no escaping.
            const style = d.style ? xn(d.style) : "";
            let attrs = a1("name", name) + a1("id", id + "_display") + a1("label", d.label === null ? label(n) : d.label) +
                a1("label-wrapper", labelWrapper || null) + (labelWrapper && st.textBox ? " compact-text" : "") + (d.tooltip ? a1("tooltip", xc(d.tooltip)) : "") +
                ' class="' + texts[2] + (d.unit ? " currency" : "") + (d.id ? " m-id" : "") + (d.alignClass ? " " + d.alignClass : "") + (style ? " " + e(style) : "") + '"';
            if (dyn) {
                const remoteInfo = remote(n, at(n, "dynamic-transition"));
                attrs += A({
                    "value-url": remoteInfo.url, "depends-optional": at(n, "depends-optional") === "true" ? true : null,
                    ":depends-on": js_(remoteInfo.dependsOn), ":value-parameters": js_(remoteInfo.params)
                });
            }
            let out;
            if (st.inForm) {
                out = "<m-display" + attrs + a1("v-model", fieldRef(name)) + a1(":display", fieldRef(fnmWith(n, "_display"))) + ' :fields="formProps.fields"></m-display>';
            } else {
                if (labelWrapper && value) attrs += a1("display", value);
                const text = !labelWrapper && value ? (d.encode || sri.isOverlaid() ? br(t(value)) : value) : "";
                out = "<m-display" + attrs + ">" + (text ? "<template v-slot:default>" + text + "</template>" : "") + "</m-display>";
                if (alsoHidden) out += '<input type="hidden"' + a1("id", id) + a1("name", name) + a1("value", dyn ? "" : texts[1]) + a1("form", owner()) + ">";
            }
            w(out);
        };

        const displayEntity = (n) => {
            const field = fieldOf(n);
            const id = fid(n);
            const name = fnm(n);
            const alsoHidden = (!at(n, "also-hidden") || at(n, "also-hidden") === "true") && !st.skipForm;
            const align = at(field, "align");
            const formKind = field.parent ? field.parent.name : "";
            const attrs = {
                name, id: id + "_display", label: formKind === "form-single" ? label(n) : null, "label-wrapper": formKind === "form-single" || null,
                "compact-text": (formKind === "form-single" && st.textBox) || null, tooltip: tip(n),
                // a status word (m-status), which a list cell keeps on its line
                class: cls(/(^|\.)StatusItem$/.test(at(n, "entity-name")) ? "m-status" : null, align === "center" ? "text-center" : align === "right" ? "text-right" : null,
                    xn(at(n, "style")) || null)
            };
            if (st.inForm) {
                Object.assign(attrs, { "v-model": fieldRef(name), ":display": fieldRef(fnmWith(n, "_display")) });
                w("<m-display" + A(attrs) + "></m-display>");
                return;
            }
            const value = sri.getFieldEntityValue(n) || "";
            if (formKind === "form-single") attrs.display = value;
            const text = formKind !== "form-single" ? (value ? (rawText(n) ? value : t(value).replace(/\n/g, "<br>")) : "&nbsp;") : "";
            w("<m-display" + A(attrs) + ">" + (text ? "<template v-slot:default>" + text + "</template>" : "") + "</m-display>");
            if (alsoHidden) w("<input" + A({ type: "hidden", id, name, value: sri.getFieldValuePlainString(field, "", true), form: owner() }) + ">");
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
            w(at(n, "hover") === "true" ? '<span class="hover-image-container">' + tag + tag.replace("<img", '<img class="hover-image"') + "</span>" : tag);
        };

        const labelWidget = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const type = labelTag(n);
            const map = at(n, "text-map") ? ec.resource.expression(at(n, "text-map"), "") : null;
            // an attribute written over several lines is one line of words, as its translations have it: a line end before an indent is
            // a space. A break that is meant (&#10;) stays, and so does a line end of a value.
            const words = type === "pre" || type === "code" ? at(n, "text") : (at(n, "text") || "").replace(/\n(?=[ \t])/g, " ");
            let text = map ? ec.resource.expand(words, "", map) : ec.resource.expand(words, "");
            if (!(String(text).trim() || at(n, "condition"))) return;
            if (!rawText(n)) {
                text = t(text);
                if (type !== "code" && type !== "pre") text = text.replace(/\n/g, "<br>");
            }
            // a space, not a newline: Vue drops whitespace with a newline between tags, and an inline label then touches its field
            w(menuItem("<" + type + A({
                id: nodeId(n) || null, class: cls("text-inline", xn(at(n, "style")) || null), title: at(n, "tooltip") ? x(at(n, "tooltip")) : null
            }) + ">" + text + "</" + type + "> "));
        };

        // The attributes of a link element, read once for each element: a form-list row reads its links again on every row.
        const links = new WeakMap();
        const linkOf = (n) => {
            let l = links.get(n);
            if (!l) {
                l = {
                    condition: at(n, "condition"), entityName: at(n, "entity-name"), textMap: at(n, "text-map"), text: at(n, "text"),
                    image: first(n, "image"), icon: at(n, "icon"), encode: at(n, "encode") !== "false", url: at(n, "url"),
                    urlType: at(n, "url-type") || "transition", expand: at(n, "expand-transition-url") || "true",
                    passThrough: at(n, "pass-through-parameters") === "true", badge: at(n, "badge"), tooltip: at(n, "tooltip"),
                    confirmation: at(n, "confirmation"), style: at(n, "style"), linkType: at(n, "link-type"), btnType: at(n, "btn-type"),
                    noParam: at(n, "url-noparam") === "true", target: at(n, "target-window"), load: at(n, "dynamic-load-id"),
                    recentAuth: at(n, "recent-auth"),
                    disableCondition: at(n, "disable-condition"), disableMessage: at(n, "disable-message")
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
            if (l.encode || sri.isOverlaid()) text = t(text);
            let url = sri.makeUrlByType(l.url, l.urlType, n, l.expand);
            if (l.passThrough) url = url.addParameters(sri.getScreenUrlInstance().getPassThroughParameterMap());
            // link-type anchor and anchor-button are anchors whatever the URL (sri.isAnchorLink's first rule)
            const anchor = l.linkType === "anchor" || l.linkType === "anchor-button" || sri.isAnchorLink(n, url);
            // disable-condition: shown, not followed, with disable-message as the reason (as a link the user may not reach)
            const unavailable = !!l.disableCondition && cond(l.disableCondition);
            return { text, url, img, anchor, disabled: unavailable || url.getDisableLink(), reason: unavailable ? x(l.disableMessage) || null : null };
        };

        const linkBody = (n, text, img) => {
            const l = linkOf(n);
            let iconClass = l.icon;
            if (!iconClass && l.text) iconClass = themeIcon(l.text);
            iconClass = xn(iconClass);
            const badge = xc(l.badge);
            const tooltip = l.tooltip ? tooltipTag(xc(l.tooltip)) : "";
            const hasText = !!String(text).trim();
            return tooltip + (iconClass ? icon(iconClass, hasText) : "") +
                (img ? imageTag(img) : text) + (badge ? ' <q-badge class="on-right" transparent>' + t(badge) + "</q-badge>" : "");
        };

        // The wrapper of an action shown disabled for a reason (disable-message): the reason as its tooltip, and the wrapper a
        // focusable note that names the action and the reason, since the disabled button itself takes no focus or pointer.
        const unavailableReason = (reason, name) => (reason ? {
            tip: tooltipTag(reason),
            attrs: { tabindex: "0", role: "note", "aria-label": (name ? name + ": " : "") + reason }
        } : { tip: "", attrs: {} });

        // A link with no text or image (an icon only) is named by its tooltip.
        const iconOnlyLabel = (n, parts) => (!parts.text && !parts.img ? xc(linkOf(n).tooltip) || null : null);
        const linkElement = (n, parts, formId) => {
            const l = linkOf(n);
            const style = xn(l.style) || null;
            const accessibleLabel = iconOnlyLabel(n, parts);
            const linkType = l.linkType;
            const btnType = xn(l.btnType);
            // A screen link in a form-list cell is text (as is link-type anchor anywhere, and every link of a nav-card); the others
            // are tonal buttons, or the filled primary button with btn-type="primary".
            const textLink = st.textLinks || linkType === "anchor" || (st.inList && linkType !== "anchor-button");
            if (parts.disabled) {
                const reason = unavailableReason(parts.reason, accessibleLabel || (l.text ? x(l.text) : ""));
                // muted, not disabled grey: the value still has to be read (#bdbdbd measured 1.73:1 on a light surface)
                if (parts.anchor && textLink) return "<span" + A(Object.assign({ class: "m-muted" }, reason.attrs)) + ">" +
                    linkBody(n, parts.text, parts.img) + reason.tip + "</span>";
                return "<span" + A(reason.attrs) + "><q-btn" + A({
                    dense: true, "no-caps": true, disabled: true, flat: true, class: cls("m-link", style), id: formId || null,
                    label: parts.text || null, "aria-label": accessibleLabel
                }) + ">" + (xn(l.icon) ? iconTag(xn(l.icon), false) : "") + "</q-btn>" + reason.tip + "</span>";
            }
            const confirmation = xc(l.confirmation);
            if (parts.anchor) {
                const screen = parts.url.isScreenUrl();
                const noParam = l.noParam;
                const href = screen ? (noParam ? parts.url.path : parts.url.pathWithParams) : (noParam ? parts.url.url : parts.url.getUrlWithParams());
                const tag = screen ? "m-link" : "a";
                const key = keyOf(n);
                const inner = linkBody(n, parts.text, parts.img) + keyHint(key);
                // a transition that answers no screen (a download) is the browser's to follow: the shell takes the other
                // plain links to its screens (onScreenAnchorClick)
                return "<" + tag + A(Object.assign({
                    href, id: formId || null, target: xn(l.target) || null, "load-id": xn(l.load) || null,
                    "data-confirm": confirmation || null, "aria-label": accessibleLabel, class: textLink ? cls("m-link-text", style) : null,
                    "data-browser-navigation": !screen && parts.url.isTransition(),
                    "data-recent-auth": !screen && asksFirst(l) ? true : null
                }, keyAttrs(key))) + ">" + (textLink ? inner : "<q-btn" + A(Object.assign({ dense: true, unelevated: true, "no-caps": true,
                    "aria-label": accessibleLabel }, btnKind(btnType, "m-link", style))) + ">" + inner + "</q-btn>") + "</" + tag + ">";
            }
            if (!formId) return "";
            const key = keyOf(n);
            // hidden-form-link is the flat (minor) button in its color, its text at the left as a text link's (m-link-left)
            if (linkType === "hidden-form-link") {
                const color = quasarColor(btnType || "primary") || null;
                return "<q-btn" + A(Object.assign({
                    dense: true, flat: true, "no-caps": true, type: "submit", form: formId, id: formId + "_button", "aria-label": accessibleLabel,
                    class: cls("m-link", "m-link-left", color ? "text-" + color : null, style), "data-confirm": confirmation || null
                }, keyAttrs(key))) + ">" + linkBody(n, parts.text, parts.img) + keyHint(key) + "</q-btn>";
            }
            return "<q-btn" + A(Object.assign({
                dense: true, unelevated: true, "no-caps": true, type: "submit", form: formId, id: formId + "_button", "aria-label": accessibleLabel
            }, btnKind(btnType, style), { "data-confirm": confirmation || null }, keyAttrs(key))) + ">" + linkBody(n, parts.text, parts.img) + keyHint(key) + "</q-btn>";
        };

        // The background-* attributes of a link that posts through a form, as a form-single's: the m-form's submit-* properties.
        const linkBackground = (n, isForm) => (isForm ? {
            "submit-stay": at(n, "background-submit") === "true" ? true : null,
            "submit-message": at(n, "background-message") ? x(at(n, "background-message")) : null,
            "submit-reload-id": xn(at(n, "background-reload-id")) || null, "submit-hide-id": xn(at(n, "background-hide-id")) || null
        } : {});

        const hiddenInput = (name, value, form) => "<input" + A({ type: "hidden", name, value, form: form || null }) + ">";

        // The form a transition link posts: an m-form for a transition, an m-form-link for a screen. With a form id it
        // holds only the hidden fields and a button elsewhere points to it.
        const linkForm = (n, parts, formId) => {
            if (parts.disabled || parts.anchor) return "";
            const isForm = parts.url.isTransition();
            const tag = isForm ? "m-form" : "m-form-link";
            // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
            const params = parts.url.getPostParameterMap();
            let out = "<" + tag + A(Object.assign({
                // m-link-form: a link's own hidden form, never the step a wizard submits
                action: parts.url.path, name: formId || null, id: formId || null, class: isForm ? "m-link-form" : null,
                method: isForm && parts.url.getTransitionMethod() === "get" ? "GET" : null,
                "read-only": isForm && parts.url.isReadOnly() ? true : null, target: xn(at(n, "target-window")) || null,
                "recent-auth": isForm && xn(at(n, "recent-auth")) === "true" ? true : null
            }, linkBackground(n, isForm))) + ">";
            Object.keys(params).forEach((key) => { out += hiddenInput(key, params[key] === null || params[key] === undefined ? "" : params[key]); });
            if (!formId) {
                const confirmation = x(at(n, "confirmation"));
                const img = first(n, "image");
                if (img) {
                    out += "<input" + A({ type: "image", src: sri.makeUrlByType(at(img, "url"), at(img, "url-type") || "content", null, "true").url, alt: at(img, "alt") || null, "data-confirm": confirmation || null }) + ">";
                } else {
                    const linkType = at(n, "link-type");
                    const btnType = xn(at(n, "btn-type"));
                    const color = quasarColor(btnType || "primary") || null;
                    const style = xn(at(n, "style")) || null;
                    // hidden-form-link is the flat (minor) button in its color; the others are tonal, or filled with btn-type="primary"
                    const flat = linkType === "hidden-form-link";
                    const key = keyOf(n);
                    out += "<q-btn" + A(Object.assign({
                        dense: true, "no-caps": true, type: "submit", flat: flat ? true : null, unelevated: flat ? null : true,
                        "aria-label": iconOnlyLabel(n, parts)
                    }, flat ? { class: cls("m-link", "m-link-left", color ? "text-" + color : null, style) } : btnKind(btnType, "m-link", style), { "data-confirm": confirmation || null }, keyAttrs(key))) + ">" + linkBody(n, parts.text, null) + keyHint(key) + "</q-btn>";
                }
            }
            return out + "</" + tag + ">";
        };

        const link = (n, inField) => {
            const parts = linkParts(n);
            if (!parts) {
                if (inField) w("&nbsp;");
                return;
            }
            const labelWrapper = at(n, "link-type") === "anchor" && inField && n.parent && n.parent.parent && n.parent.parent.parent && n.parent.parent.parent.name === "form-single";
            const open = labelWrapper ? "<m-field" + A({ label: label(n), "compact-text": st.textBox || null }) + ">" : "";
            const close = labelWrapper ? "</m-field>" : "";
            if (inField) {
                const id = linkFormId(linkFieldId(n));
                const form = linkForm(n, parts, id);
                if (form) sri.appendToAfterScreenWriter(form);
                w(open + linkElement(n, parts, id) + close);
                return;
            }
            const id = nodeId(n);
            w(menuItem(linkForm(n, parts, id) + open + linkElement(n, parts, id) + close + "\n"));
        };

        // Click to edit. An empty text writes nothing unless display-if-empty, which shows the placeholder to click; a select takes
        // its options as a drop-down does (option, list-options, entity-options) or from the editable-load transition, and date
        // and date-time edit with the date (and time) picker.
        const editable = (n) => {
            const url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true");
            let text = ec.resource.expand(at(n, "text"), "");
            if (text === null || text === undefined || text === "null") text = "";
            const empty = !String(text).trim();
            if (empty && xn(at(n, "display-if-empty")) !== "true") return;
            const load = first(n, "editable-load");
            let loadUrl = null;
            if (load) loadUrl = sri.makeUrlByType(at(load, "transition"), "transition", load, "true");
            const widgetType = at(n, "widget-type") || "textarea";
            const options = widgetType === "select" ? optionList(sri.getFieldOptions(n)) : null;
            const value = n.attrs && n.attrs.value !== undefined ? xn(at(n, "value")) : null;
            w("<m-editable" + A({
                id: nodeId(n), "label-type": labelTag(n), "label-value": empty ? "" : rawText(n) ? text : e(text).replace(/\n/g, "<br>"),
                url: url.url, ":url-parameters": js_(url.getParameterMap()), "parameter-name": at(n, "parameter-name") || "value",
                "widget-type": widgetType, indicator: L("Saving"), tooltip: L("Click to edit"), cancel: L("Cancel"), submit: L("Save"),
                placeholder: empty ? L("Click to edit") : null, value: value === null || value === "null" ? null : value,
                ":options": options && options.length ? js_(options) : null,
                "load-url": loadUrl ? loadUrl.url : null, ":load-parameters": loadUrl ? js_(loadUrl.getParameterMap()) : null
            }) + "></m-editable>");
        };

        // ---- containers ----

        // The button of a dialog is the component's tonal button with the icon attribute as its button-icon (the component's default is
        // open_in_new). In a form-list cell it is flat and dense like the other in-cell links: a container-dialog gets that button through
        // the component's button slot, and a dynamic-dialog, which has no slot, the button-class m-btn-flat.
        const containerDialog = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return false;
            const buttonText = x(at(n, "button-text"));
            const id = nodeId(n);
            const buttonIcon = xn(at(n, "icon")) || null;
            const buttonStyle = xn(at(n, "button-style")) || null;
            const inCell = st.inList;
            // disable-condition: the button shown disabled with its reason, and no dialog
            if (at(n, "disable-condition") && cond(at(n, "disable-condition"))) {
                const reason = unavailableReason(x(at(n, "disable-message")) || null, buttonText);
                w(menuItem("<span" + A(reason.attrs) + "><q-btn" + A({
                    id: id + "_button", disabled: true, dense: inCell || null, flat: inCell || null, unelevated: inCell ? null : true,
                    "no-caps": true, icon: buttonIcon, label: buttonText || null, class: cls(inCell ? "m-link" : null, buttonStyle)
                }) + "></q-btn>" + reason.tip + "</span>\n"));
                return false;
            }
            w(dialogStart() + "<m-container-dialog" + A({
                id, color: quasarColor(xn(at(n, "type") || "primary")) || null, width: at(n, "width") || null, "button-text": buttonText,
                "button-icon": inCell ? null : buttonIcon, "button-class": inCell ? null : buttonStyle, title: x(at(n, "title")) || buttonText,
                tooltip: x(at(n, "tooltip")) || null, "open-dialog": ctx("_openDialog") === id ? true : null, shortcut: keyOf(n) || null,
                "keep-open": at(n, "keep-open") === "true" ? true : null, "keep-values": at(n, "keep-open") === "true" ? xn(at(n, "keep-values")) || null : null
            }) + ">");
            if (inCell) w("<template v-slot:button><q-btn" + A({ dense: true, flat: true, "no-caps": true, class: cls("m-link", buttonStyle), icon: buttonIcon, label: buttonText }) + "></q-btn></template>");
            return true;
        };

        const dynamicDialog = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const buttonText = x(at(n, "button-text"));
            const id = nodeId(n);
            const url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true");
            const color = quasarColor(xn(at(n, "type") || "primary")) || null;
            const buttonIcon = xn(at(n, "icon")) || null;
            const buttonStyle = xn(at(n, "button-style")) || null;
            if (url.getDisableLink()) {
                w(menuItem("<q-btn" + A({ disabled: true, dense: true, flat: true, "no-caps": true, icon: buttonIcon || "open_in_new", label: buttonText, class: buttonStyle }) + "></q-btn>"));
                return;
            }
            w(menuItem("<m-dynamic-dialog" + A({
                id, url: url.getUrlWithParams(), color, width: at(n, "width") || null, "button-text": buttonText, "button-icon": buttonIcon,
                "button-class": cls(st.inList ? "m-btn-flat" : null, buttonStyle), title: x(at(n, "title")) || buttonText,
                tooltip: x(at(n, "tooltip")) || null, "open-dialog": ctx("_openDialog") === id ? true : null, shortcut: keyOf(n) || null, "keep-open": at(n, "keep-open") === "true" ? true : null,
                "keep-values": at(n, "keep-open") === "true" ? xn(at(n, "keep-values")) || null : null
            }) + "></m-dynamic-dialog>"));
        };

        const dynamicContainer = (n) => {
            const id = nodeId(n);
            const url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true").addParameter("_dynamic_container_id", id);
            w("<m-dynamic-container" + A({ id, url: url.getUrlWithParams() }) + "></m-dynamic-container>\n");
        };

        const tree = (n) => {
            let url;
            let items;
            if (at(n, "transition")) {
                url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true");
                items = url.path;
            } else {
                url = sri.makeUrlByType("actions", "transition", n, "true");
                items = url.path + "/" + at(n, "name");
            }
            w("<m-tree-top" + A({
                id: at(n, "name"), items, "open-path": xn(at(n, "open-path")), ":parameters": js_(Object.assign({}, url.getParameterMap()))
            }) + "></m-tree-top>\n");
        };

        const subscreensTabs = (n) => {
            if (ctx("hideNav") === "true") return;
            if (at(n, "type") === "popup") return;
            w("<m-subscreens-tabs></m-subscreens-tabs>");
        };

        // A wizard is an m-subscreens-wizard (a step per subscreen, docs/ui/Qvt-Client.md) and a stack an m-subscreens-stack; both read the
        // subscreens from the menu data in the browser, so the render holds only the labels.
        const subscreensPanel = (n) => {
            const type = at(n, "type");
            if (type === "popup") { w("<m-subscreens-active></m-subscreens-active>"); return; }
            if (type === "wizard") {
                w("<m-subscreens-wizard" + A({ id: at(n, "id") || null, "finish-text": at(n, "finish-text") ? x(at(n, "finish-text")) : null,
                    "draft-form": at(n, "draft-form") || null, "draft-fields": at(n, "draft-fields") || null,
                    "draft-parameter": at(n, "draft-parameter") || null }) + "></m-subscreens-wizard>");
                return;
            }
            if (type === "stack") { w("<m-subscreens-stack" + A({ id: at(n, "id") || null }) + "></m-subscreens-stack>"); return; }
            w("<div" + A({ id: at(n, "id") ? at(n, "id") + "-tabpanel" : null }) + ">" + (ctx("hideNav") === "true" ? "" : "<m-subscreens-tabs></m-subscreens-tabs>") + "<m-subscreens-active></m-subscreens-active></div>");
        };

        // container-split (style-guide §3.8): an m-container-split, its panes as the side and main slots.
        const splitOpen = (n) => {
            w("<m-container-split" + A({
                id: nodeId(n) || null, "side-width": at(n, "side-width") || null, "min-main": at(n, "min-main") || null,
                "side-position": at(n, "side-position") === "right" ? "right" : null, "select-parameter": at(n, "select-parameter") || null,
                "back-text": at(n, "back-text") ? x(at(n, "back-text")) : null, height: at(n, "height") || null, class: xn(at(n, "style")) || null
            }) + ">");
        };

        // ---- forms ----

        const paginateProps = (listName) => "{count:" + Number(ctx(listName + "Count") || 0) + ",pageIndex:" + Number(ctx(listName + "PageIndex") || 0) +
            ",pageSize:" + Number(ctx(listName + "PageSize") || 0) + ",pageMaxIndex:" + Number(ctx(listName + "PageMaxIndex") || 0) +
            ",pageRangeLow:" + Number(ctx(listName + "PageRangeLow") || 0) + ",pageRangeHigh:" + Number(ctx(listName + "PageRangeHigh") || 0) + "}";

        // section-iterate and section-include with paginate: the page keys of the list and the paginate control.
        const sectionPaginate = (listName) => {
            const list = ec.context.get(listName);
            const size = list && list.length !== undefined ? list.length : list && list.size ? list.size() : 0;
            const target = { pageIndex: ctx("pageIndex"), pageSize: ctx("pageSize") };
            if (!blank(ctx(listName + "Count"))) {
                ["Count", "PageIndex", "PageSize", "PageMaxIndex", "PageRangeLow", "PageRangeHigh"].forEach((suffix) => { target[listName + suffix] = ctx(listName + suffix); });
            } else CollectionUtilities.paginateParameters(size, listName, target);
            const count = Number(target[listName + "Count"] || 0);
            const props = "{count:" + count + ",pageIndex:" + Number(target[listName + "PageIndex"] || 0) + ",pageSize:" + Number(target[listName + "PageSize"] || 0) +
                ",pageMaxIndex:" + Number(target[listName + "PageMaxIndex"] || 0) + ",pageRangeLow:" + Number(target[listName + "PageRangeLow"] || 0) +
                ",pageRangeHigh:" + Number(target[listName + "PageRangeHigh"] || 0) + "}";
            w("<m-form-paginate" + A({ ":paginate": props }) + "></m-form-paginate>");
        };

        // A visible-when or require-when as a template expression: whether it holds for the form's value now (the
        // operators of mr-xml-form.xsd WhenAttributes); null for an equals with no value, which always holds. A field that its own
        // visible-when hides (the child of when, whenLit) counts as empty.
        const whenExpr = (when) => {
            if (!when) return null;
            const own = ownExpr(when);
            const above = whenExpr(first(when, "visible-when"));
            if (!above || !own) return own || above;
            return ["empty", "not-equals"].includes(at(when, "operator")) ? "(!" + above + "||" + own + ")" : "(" + above + "&&" + own + ")";
        };
        const ownExpr = (when) => {
            const operator = at(when, "operator") || "equals";
            const target = fieldRef(at(when, "field"));
            const empty = "(" + target + "==null||" + target + "===''||(Array.isArray(" + target + ")&&!" + target + ".length))";
            if (operator === "empty") return empty;
            if (operator === "not-empty") return "!" + empty;
            let value = "";
            if (at(when, "from")) value = ec.resource.expression(at(when, "from"), "");
            else value = ec.resource.expandNoL10n(at(when, "value"), "");
            if (blank(value)) return null;
            // the values trimmed, and a multiple field's value (a list) meets equals when any one of it is in them
            const list = (typeof value === "string" ? value.split(",") : Array.isArray(value) || (value && typeof value === "object" && value.length !== undefined)
                ? Array.from(value) : [value]).map((part) => String(part).trim());
            const equal = list.length === 1
                ? "(Array.isArray(" + target + ")?" + target + ".map(String).includes(" + sq(list[0]) + "):" + sq(list[0]) + "==" + target + ")"
                : "(Array.isArray(" + target + ")?" + target + ":[" + target + "]).some(($p)=>" + arr(list) + ".includes(String($p)))";
            return operator === "not-equals" ? "!" + equal : equal;
        };
        const visibleStyle = (when) => {
            const holds = whenExpr(when);
            return holds ? "(" + holds + "?{}:{display:'none','--m-when':'none'})" : null;
        };

        const formOpen = (n, formAttrs) => {
            push();
            st.formName = at(n, "name");
            st.owner = at(n, "owner-form");
            st.skipForm = false;
            st.inList = false;
            const ownerForm = !!st.owner;
            const skipStart = at(n, "skip-start") === "true" || ownerForm;
            const url = sri.makeUrlByType(at(n, "transition"), "transition", null, "true");
            const formId = xn(at(n, "name")) + sec();
            st.fieldForm = formId;
            st.inForm = true;
            st.textBox = false;
            st.disabled = url.getDisableLink();
            const isForm = !url.isScreenUrl() || url.isTransition();
            const tag = isForm ? "m-form" : "m-form-link";
            // for the others who have this form of this record open (docs/logic/Entity-Watch.md, Editing a form together)
            const shared = isForm && !skipStart && !st.disabled ? sri.coEditForm(at(n, "name"), at(n, "co-edit")) : null;
            st.coEdit = shared ? [] : null;
            const bodyParameters = at(n, "body-parameters") ? at(n, "body-parameters").split(",").map((item) => item.trim()).filter((item) => item) : null;
            const attrs = {
                name: formId, id: formId, action: url.path,
                method: isForm && url.getTransitionMethod() === "get" ? "GET" : null, "read-only": isForm && url.isReadOnly() ? true : null,
                "focus-field": xn(at(n, "focus-field")) || null, ":body-parameter-names": bodyParameters ? arr(bodyParameters) : null,
                "submit-stay": isForm && at(n, "background-submit") === "true" ? true : null,
                "submit-message": isForm && at(n, "background-message") ? at(n, "background-message") : null,
                "submit-reload-id": isForm ? xn(at(n, "background-reload-id")) || null : null,
                "submit-hide-id": isForm ? xn(at(n, "background-hide-id")) || null : null,
                "exclude-empty-fields": at(n, "exclude-empty-fields") === "true" ? true : null,
                "recent-auth": isForm && xn(at(n, "recent-auth")) === "true" ? true : null,
                ":parent-checkbox-set": st.selectedForm ? "formProps" : null, "co-edit": shared || null,
                "v-slot:default": "formProps", ":fields-initial": initial(singleValues(n, formAttrs, url)),
                ":validation-errors-initial": isForm ? savedErrors(at(n, "name")) : null
            };
            w((skipStart ? "" : '<div class="q-my-md"><' + tag + A(attrs) + ">"));
            // A form the user may not submit says why its fields are disabled, rather than open with nothing to do.
            if (isForm && st.disabled && !skipStart) w('<p class="m-muted" role="note">' + t(L("You do not have permission to submit this form, so its fields are read-only.")) + "</p>");
            return { skipStart, tag, shared };
        };

        const formClose = (n, opened) => {
            if (!opened.skipStart) w("</" + opened.tag + "></div>\n");
            // a form that names no record of its own shares the fields of the record its map is
            if (opened.shared) sri.coEditFields(opened.shared, !at(n, "co-edit") || at(n, "co-edit") === "true", st.coEdit);
            pop();
        };

        // aiOff: the name of an ai-opt-out field, so the page's Assist leaves it alone (m-rich-text's text actions, the page state)
        const aiOffAttrs = (aiOff) => (aiOff ? { "data-ai-opt-out": "field", "data-ai-field": String(aiOff) } : {});
        // shows: the field only shows a value (S.showsOnly), m-field-ro, which compact density flows into columns of label and value text
        const fieldBox = (when, containerStyle, big, aiOff, shows) => {
            // the widgets of an m-field-ro box draw as text under compact (compact-text); a field-row-big's box never does
            st.textBox = !!shows && !big;
            const style = visibleStyle(when);
            const box = big ? "big-row-item" : cls("q-ma-sm", shows ? "m-field-ro" : null, containerStyle || null);
            w("<div" + A(Object.assign({ class: box, ":style": style }, aiOffAttrs(aiOff))) + ">");
        };
        // the box closes: a widget after it, outside any box, never draws as text
        const fieldBoxClose = () => {
            st.textBox = false;
            w("</div>");
        };

        const rowOpen = (kind, style, n) => w("<div" + A({ id: n ? nodeId(n) || null : null, class: cls(kind, xn(style) || null) }) + ">");
        // the sizes may be expressions (lg="${wide}"); an empty one is not given
        const colOpen = (n, plain) => {
            const size = (key) => { const value = xn(at(n, key)); return value && value !== "null" ? value : ""; };
            const lg = size("lg");
            const md = size("md");
            const sm = size("sm");
            const xs = size("xs");
            const hasLg = !!lg;
            const hasMd = !!md;
            const hasSm = !!sm;
            const classes = [
                plain ? null : "q-px-xs", hasLg ? "col-lg-" + lg : null, hasMd ? "col-md-" + md : hasLg && !plain ? "col-md-12" : null,
                hasSm ? "col-sm-" + sm : (hasLg || hasMd) && !plain ? "col-sm-12" : null,
                xs ? "col-xs-" + xs : (hasLg || hasMd || hasSm) && !plain ? "col-xs-12" : null, xn(at(n, "style")) || null
            ];
            w("<div" + A({ id: nodeId(n) || null, class: cls(...classes) }) + ">");
        };

        const fieldGroup = (n) => {
            const title = L(at(n, "title") || "") || "";
            if (st.accordion) {
                st.accIndex++;
                const active = String(st.accIndex) === st.accActive;
                w("<q-expansion-item" + A({ dense: true, "expand-separator": true, "switch-toggle-side": true, "header-class": "text-weight-medium", group: st.accordion, label: title || L("Fields"), "default-opened": active ? true : null }) +
                    '><div class="' + cls("q-pa-sm", at(n, "style") || null) + '">');
            } else if (at(n, "box") === "true") {
                w("<m-container-box" + A({ type: "default", title: title || L("Fields") }) + "><div" + A({ class: at(n, "style") || null }) + ">");
            } else {
                w('<div class="' + cls("form-single-field-group", at(n, "style") || null) + '">' + (title ? '<div class="text-subtitle1 text-weight-medium q-px-xs q-pt-xs">' + t(title) + "</div>" : ""));
            }
        };
        const fieldGroupClose = (n) => {
            w(st.accordion ? "</div></q-expansion-item>\n" : at(n, "box") === "true" ? "</div></m-container-box>\n" : "</div>\n");
        };

        // ---- form-list ----

        const pageUrl = (name, value) => sri.getScreenUrlInstance().cloneUrlInstance().addParameter(name, value).getUrlWithParams();
        const pathUrl = (name, value) => sri.getScreenUrlInstance().cloneUrlInstance().addParameter(name, value).pathWithParams;
        const pageSizes = [10, 20, 50, 100, 200, 500];

        const pageSizeMenu = (listName) => {
            let out = '<span class="q-my-auto"><q-btn-dropdown dense flat no-caps label="' + e(ctx(listName + "PageSize")) + '"><q-tooltip>' + t(L("Page Size")) + '</q-tooltip><q-list dense>';
            pageSizes.forEach((size) => { out += '<q-item clickable v-close-popup><q-item-section><m-link href="' + e(pathUrl("pageSize", size)) + '">' + size + "</m-link></q-item-section></q-item>"; });
            return out + "</q-list></q-btn-dropdown></span>";
        };

        const isPaginated = (n) => {
            const listName = at(n, "list");
            const count = ctx(listName + "Count");
            const maxIndex = ctx(listName + "PageMaxIndex");
            // paginate and paginate-always-show expanded, as in every renderer (Big-Reviews1 4.5)
            const alwaysShow = xn(at(n, "paginate-always-show"));
            return xn(at(n, "paginate")) !== "false" && count !== "" && count > 0 && (!alwaysShow || alwaysShow === "true" || maxIndex > 0);
        };

        // The page tools of a list, right-aligned in a row: the page size menu, the jump to a page and the page buttons. The nav row above
        // the table and the one below it (bottomNav) both hold them.
        const pageTools = (n, listName, formId) => {
            let out = '<div class="row"><q-space></q-space>';
            if (at(n, "show-all-button") === "true" || at(n, "show-page-size") === "true") out += pageSizeMenu(listName);
            const maxIndex = Number(ctx(listName + "PageMaxIndex"));
            if (maxIndex > 4) out += '<m-form-go-page id-val="' + e(formId) + '" :max-index="' + maxIndex + '"></m-form-go-page>';
            return out + '<m-form-paginate :paginate="' + e(paginateProps(listName)) + '"></m-form-paginate></div>';
        };
        const bottomNav = (n, formId) => {
            if (!isPaginated(n) || ctx("hideNav") === "true") return;
            w('<div class="form-list-nav-row row items-center"><div class="col-xs-12">' + pageTools(n, at(n, "list"), formId) + "</div></div>\n");
        };

        const nav = (n, cols, cfg) => {
            const listName = at(n, "list");
            const formId = cfg.formId;
            const paginated = isPaginated(n);
            // an export alone is a tool too: an unpaginated list with only show-csv-button has its Export menu (COM-UI-006), as
            // ScreenQvtStatic.js navSlot counts it
            const exports = ["show-csv-button", "show-text-button", "show-pdf-button"].some((name) => at(n, name) === "true") ||
                (at(n, "show-xlsx-button") === "true" && ec.screen.isRenderModeValid("xlsx"));
            if (!(cfg.headerDialog || cfg.savedFinds || cfg.selectColumns || paginated || exports) || ctx("hideNav") === "true") return;
            let out = '<div class="form-list-nav-row row items-center"><div class="col-xs-12 col-sm-6"><div class="row items-center">';
            const flush = () => { if (out) { w(out); out = ""; } };
            const tool = (icon, text) => '<q-btn dense unelevated no-caps class="m-btn-tonal" icon="' + icon + '" label="' + e(text) + '"></q-btn>';
            if (cfg.headerDialog) {
                out += '<m-container-dialog id="' + e(formId) + '_hdialog" width="960" title="' + e(L("Find Options")) + '"><template v-slot:button>' + tool("search", L("Find Options")) + "</template>";
                flush();
                findDialogBody(n, cols, cfg);
                w("</m-container-dialog>");
            }
            if (cfg.selectColumns) {
                out += '<m-container-dialog id="' + e(formId) + '_SelColsDialog" title="' + e(L("Column Fields")) + '"><template v-slot:button>' + tool("view_column", L("Columns")) + "</template>";
                flush();
                columnsDialogBody(n, cols, cfg);
                w("</m-container-dialog>");
            }
            if (cfg.savedFinds) {
                out += '<m-container-dialog id="' + e(formId) + '_sfdialog" title="' + e(L("Saved Finds")) + '"><template v-slot:button>' + tool("find_in_page", L("Saved Finds")) + "</template>";
                flush();
                savedFindsDialogBody(n, cfg);
                w("</m-container-dialog>");
            }
            // the exports in one menu: csv, xlsx, the text dialog (its button is the item), and print
            const exportUrl = (mode, filename) => sri.getScreenUrlInstance().cloneUrlInstance().addParameter("renderMode", mode).addParameter("pageNoLimit", "true").addParameter("lastStandalone", "true").addParameter("saveFilename", filename).getUrlWithParams();
            const asks = xn(at(n, "recent-auth")) === "true";
            const exportItem = (href, text, target) => '<q-item clickable v-close-popup tag="a"' + (target ? "" : " download") + A({ href, target: target || null, "data-recent-auth": asks && !target ? true : null }) + "><q-item-section>" + t(text) + "</q-item-section></q-item>";
            const csv = at(n, "show-csv-button") === "true";
            const xlsx = at(n, "show-xlsx-button") === "true" && ec.screen.isRenderModeValid("xlsx");
            const text = at(n, "show-text-button") === "true";
            const pdf = at(n, "show-pdf-button") === "true";
            if (csv || xlsx || text || pdf) {
                out += '<q-btn-dropdown dense flat no-caps icon="download" label="' + e(L("Export")) + '"><q-list dense>';
                if (csv) out += exportItem(exportUrl("csv", at(n, "name") + ".csv"), L("CSV"));
                if (xlsx) out += exportItem(exportUrl("xlsx", at(n, "name") + ".xlsx"), L("XLSX"));
                if (text) {
                    flush();
                    textDialog(n, cfg);
                }
                if (pdf) {
                    // the page as a PDF: /fop renders the screen at the rest of the path as html-print and sends the PDF
                    const print = sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("renderMode").removeParameter("lastStandalone").addParameter("pageNoLimit", "true");
                    out += exportItem("/fop" + print.pathWithParams, L("Print"), "_blank");
                }
                out += "</q-list></q-btn-dropdown>";
            }
            // a list with no <list>Count (an unpaginated list from a service) counts its own rows
            const rows = ctx(listName);
            const listed = rows === "" ? 0 : typeof rows.size === "function" ? rows.size() : rows.length || 0;
            const count = ctx(listName + "Count");
            if ((count === "" ? listed : count) === 0) {
                out += '<span class="text-warning text-weight-medium q-ml-sm q-my-auto">' + t(L(ec.context.sharedMap._entityListNoSearchParms ? "Find Options required to view results" : "No results found")) + "</span>";
            }
            out += "</div></div>";
            if (paginated) out += '<div class="col-xs-12 col-sm-6">' + pageTools(n, listName, formId) + "</div>";
            w(out + "</div>\n");
            if (cfg.headerDialog) {
                const summaries = (cfg.summaryFields || []).map((field) => {
                    const value = field.summary ? field.summary() : "";
                    return value ? "<span" + A(Object.assign({ style: "white-space:nowrap;" }, aiOffAttrs(field.aiOff ? field.name : null))) + "><strong>" + t(field.title()) + ':</strong> <span class="text-positive">' + t(value) + '</span></span>' : "";
                }).filter(Boolean);
                w('<div class="form-list-filter-summary text-center q-pa-sm" style="font-weight:normal;">' + summaries.join(" "));
                if (summaries.length) {
                    w("<m-form-link" + A({ name: cfg.headerFormId + "_clr", id: cfg.headerFormId + "_clr", action: sri.getCurrentScreenUrl().path, ":fields-initial": initial(hiddenParams(n)) }) +
                        '><q-btn flat round dense size="sm" type="submit" icon="clear" color="negative" aria-label="' + e(L("Reset filters to default")) + '"><q-tooltip>' + t(L("Reset filters to default")) + '</q-tooltip></q-btn></m-form-link>');
                }
                w("</div>");
            }
        };

        // Saved finds have their own dialog, as in Java, separate from the search parameters.
        const savedFindsDialogBody = (n, cfg) => {
            const formId = cfg.formId;
            if (cfg.savedFinds) {
                const current = sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("pageIndex").removeParameter("moquiFormName").removeParameter("moquiSessionToken").removeParameter("lastStandalone").removeParameter("formListFindId");
                const params = current.getParameterMap();
                const saveUrl = sri.buildUrl("formSaveFind").path;
                // The user's saved finds: a link that applies one, and buttons that update it to the current parameters,
                // make it the screen's default or no longer, or delete it.
                const finds = sri.getUserFormListFinds(at(n, "name"));
                const base = sri.getScreenUrlInstance().path;
                const activeId = ctx("formListFindId") || "";
                const defaultId = finds.length ? sri.getUserDefaultFormListFindId() || "" : "";
                const active = finds.find((find) => find.formListFind.formListFindId === activeId);
                w('<div class="m-saved-finds"><section class="m-saved-find-section">');
                if (active) w('<p class="m-saved-find-active"><strong>' + t(L("Active Saved Find:")) + "</strong> " + t(active.description || activeId) +
                    (activeId === defaultId ? ' <span class="text-info">(' + t(L("My Default")) + ")</span>" : "") + "</p>");
                // Clear Current Find goes to the screen with formListFindId=_clear, which drops an applied find and does not put the user default back.
                w('<p class="m-muted">' + t(L("Apply a saved find below. Updating replaces its filters with the current search.")) + '</p><q-list dense separator class="q-my-sm m-saved-find-list">');
                w("<q-item><q-item-section><m-link" + A({ href: base + "?formListFindId=_clear" + pageQuery() }) + ">" + t(L("Clear Current Find")) + "</m-link></q-item-section></q-item>");
                if (finds.length) {
                    finds.forEach((find) => {
                        const id = find.formListFind.formListFindId;
                        const label = (find.description || id) + (id === defaultId ? " (" + L("Default") + ")" : "");
                        const fields = Object.assign({ formLocation: sri.getSavedFindFullLocation(at(n, "name")), formListFindId: id }, params);
                        const button = (name, text, color) => '<q-btn dense flat no-caps class="m-saved-find-action"' + A({ type: "submit", name, value: name ? "Y" : null, color: color || "primary", label: text, "data-confirm": name === "DeleteFind" ? L("Delete saved find") + " “" + (find.description || id) + "”?" : null }) + "></q-btn>";
                        w("<q-item" + A({ active: id === activeId ? true : null }) + "><q-item-section><m-link" + A({ href: base + "?formListFindId=" + encodeURIComponent(id) + pageQuery() }) + ">" + t(label) + "</m-link></q-item-section>" +
                            "<q-item-section side><m-form" + A({ class: "m-saved-find-actions", action: saveUrl, ":fields-initial": js_(fields) }) + ">" +
                            (find.isByUserId === "true" && Object.keys(params).length ? button(null, L("Update to Current")) : "") +
                            (id === defaultId ? button("ClearDefault", L("Clear Default")) : button("MakeDefault", L("Make Default"))) +
                            (find.isByUserId === "true" ? button("DeleteFind", L("Delete"), "negative") : "") +
                            "</m-form></q-item-section></q-item>");
                    });
                }
                w('</q-list></section><section class="m-saved-find-section"><h6 class="m-saved-find-heading">' + t(L("Save current filters")) + '</h6>');
                if (Object.keys(params).length) {
                    w("<m-form" + A({
                        class: "form-inline", id: formId + "_NewFind", action: saveUrl, "v-slot:default": "formProps",
                        ":fields-initial": js_(Object.assign({ formLocation: sri.getSavedFindFullLocation(at(n, "name")), _findDescription: "" }, params))
                    }) + '><div class="m-saved-find-new"><m-text-line' + A({
                        "v-model": "formProps.fields._findDescription", name: "_findDescription", id: formId + "_NewFind_description", label: L("Description"), size: "30", required: true
                    }) + '></m-text-line><q-btn dense unelevated no-caps color="primary" type="submit" label="' + e(L("Save New Find")) + '"></q-btn></div></m-form>');
                } else w('<p class="m-muted">' + t(L("Choose filters in Find Options to save a new find or update an existing one.")) + '</p>');
                w('</section>');
                // Email scheduling is optional; keep it after applying and saving filters.
                if (active) {
                    w('<details class="m-saved-find-section m-saved-find-schedule"><summary>' + t(L("Email schedule")) + '</summary>');
                    const scheduled = sri.getFormListFindScreenScheduled(activeId);
                    if (scheduled) {
                        const mode = scheduled.renderMode === "xsl-fo" ? "PDF" : String(scheduled.renderMode || "csv").toUpperCase();
                        w("<p>(" + t(L("Scheduled for")) + " " + t(mode) + " " + t(scheduled.cronDescription) + ")</p>");
                    } else {
                        const modes = [{ value: "xlsx", label: "XLSX" }, { value: "csv", label: "CSV" }, { value: "xsl-fo", label: "PDF" }];
                        const crons = [{ value: "0 0 6 ? * MON-FRI", label: L("Monday-Friday") }, { value: "0 0 6 ? * *", label: L("Every Day") },
                            { value: "0 0 6 ? * MON", label: L("Monday Only") }, { value: "0 0 6 1 * ?", label: L("Monthly") }];
                        w('<p class="m-muted">' + t(L("Send the active saved find to your email.")) + '</p><m-form' + A({
                            class: "m-saved-find-fields", id: formId + "_SCHED", action: saveUrl, "v-slot:default": "formProps",
                            ":fields-initial": js_({ ...pageParams(), formListFindId: activeId, screenPath: base, renderMode: "", cronSelected: "" })
                        }) + "><m-drop-down" + A({
                            "v-model": "formProps.fields.renderMode", name: "renderMode", label: L("Format"), id: formId + "_SCHED_renderMode", ":options": js_(modes)
                        }) + "></m-drop-down><m-drop-down" + A({
                            "v-model": "formProps.fields.cronSelected", name: "cronSelected", label: L("Frequency"), id: formId + "_SCHED_cronSelected", ":options": js_(crons)
                        }) + '></m-drop-down><div class="m-saved-find-schedule-action"><q-btn dense outline no-caps color="primary"' + A({
                            type: "submit", name: "ScheduleFind", value: "Y", label: L("Schedule"),
                            "data-confirm": L("Setup a schedule to send this saved find to you by email?")
                        }) + "></q-btn></div></m-form>");
                    }
                    w('</details>');
                }
                w('</div>');
            }
        };

        const findDialogBody = (n, cols, cfg) => {
            const headerId = cfg.headerFormId;
            if (!cfg.headerDialog) return;
            const headerFields = cfg.headerFields || [];
            // a field its hide condition hides is not offered to order by either, nor to find by
            const shownFields = headerFields.filter((f) => !(f.hide && f.hide()));
            const orderable = shownFields.filter((f) => f.orderBy);
            const orderOptions = [];
            orderable.forEach((f) => {
                const ci = f.orderBy === "case-insensitive" ? "^" : "";
                orderOptions.push({ value: ci + f.name, label: f.title() + " " + L("(Asc)") }, { value: "-" + ci + f.name, label: f.title() + " " + L("(Desc)") });
            });
            push();
            st.owner = headerId;
            st.fieldForm = headerId;
            st.inForm = true;
            w('<div class="m-find-options"><m-form-link' + A({
                name: headerId, id: headerId, action: sri.getCurrentScreenUrl().path, "v-slot:default": "formProps",
                ":fields-initial": initial(headerValues(n, cfg.valueDescs.h))
            }) + '><div class="m-find-fields">');
            sri.pushSingleFormMapContext("");
            try {
                shownFields.forEach((f) => { if (f.dialogField && !f.dialogAction) f.dialogField(); });
                w('</div><div class="m-find-sort"><m-drop-down' + A({
                    name: "orderByField", id: headerId + "_orderByField", label: L("Order By"), multiple: true,
                    "allow-empty": true, ":options": js_(orderOptions), "v-model": "formProps.fields.orderByField"
                }) + '></m-drop-down></div><div class="m-dialog-actions">');
                w('<q-btn dense flat no-caps class="m-find-clear" type="button" name="clearParameters" @click.prevent="formProps.clearForm" label="' + e(L("Clear Parameters")) + '"></q-btn>');
                shownFields.forEach((f) => { if (f.dialogField && f.dialogAction) f.dialogField(); });
                // find fields and no header-field submit: a Find submit of its own, styled as a declared one, or the dialog
                // could not be applied (Java writes none; plans/Parity-Diffs.md)
                if (!headerFields.some((f) => f.dialogAction) && headerFields.some((f) => f.findField)) {
                    w('<q-btn dense :outline="!formProps.hasFieldsChanged" :unelevated="formProps.hasFieldsChanged" no-caps color="primary" class="m-find-submit" type="submit" label="' + e(L("Find")) + '"></q-btn>');
                }
                w('</div>');
            } finally {
                sri.popContext();
            }
            w("</m-form-link></div>");
            pop();
        };

        const columnsDialogBody = (n, cols, cfg) => {
            const inColumns = new Set(cols.flat().map((f) => f.name));
            // a field its hide condition hides is not offered either, as its column is not shown
            const notIn = cfg.allFields.filter((f) => !inColumns.has(f.name) && !(f.hide && f.hide()));
            const columns = [{ id: "hidden", label: L("Do Not Display"), children: notIn.map((f) => ({ id: f.name, label: f.title() })) }];
            cols.forEach((col, index) => columns.push({ id: "column_" + index, label: L("Column") + " " + (index + 1), children: col.map((f) => ({ id: f.name, label: f.title() })) }));
            const current = sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("pageIndex").removeParameter("moquiFormName").removeParameter("moquiSessionToken").removeParameter("lastStandalone").removeParameter("formListFindId");
            w("<m-form-column-config" + A({
                id: cfg.formId + "_SelColsForm", action: sri.buildUrl("formSelectColumns").path, ":find-parameters": js_(current.getParameterMap()),
                ":columns-initial": js_(columns), "form-location": at(n, "name")
            }) + "></m-form-column-config>");
        };

        const textDialog = (n, cfg) => {
            const formId = cfg.formId;
            const url = sri.getScreenUrlInstance();
            const params = url.getParameterMap();
            const row = (title, name, value, extra) => '<div class="q-my-sm"><m-text-line' + A(Object.assign({ name, id: formId + "_Text_" + name, label: L(title), "model-value": value, form: formId + "_Text" }, extra || {})) + "></m-text-line></div>";
            w('<m-container-dialog id="' + e(formId) + '_TextDialog" button-text="' + e(L("Text")) + '" title="' + e(L("Export Fixed-Width Plain Text")) + '"><template v-slot:button><q-item clickable v-close-popup><q-item-section>' + t(L("Text")) + "</q-item-section></q-item></template><form" +
                A({ id: formId + "_Text", method: "post", action: url.url }) + ">" + hiddenInput("renderMode", "text") + hiddenInput("pageNoLimit", "true") + hiddenInput("lastStandalone", "true") +
                Object.keys(params).map((key) => hiddenInput(key, params[key])).join("") +
                row("Line Characters", "lineCharacters", "132", { size: "4" }) + row("Page Lines", "pageLines", "88", { size: "4" }) +
                row("Line Wrap?", "lineWrap", "true", { size: "5" }) + row("Save to Filename", "saveFilename", at(n, "name") + ".txt", { size: "40" }) +
                '<q-btn dense unelevated no-caps color="primary" type="submit" label="' + e(L("Export Text")) + '"></q-btn></form></m-container-dialog>');
        };

        // The head of one column: for each field the title with its order-by links, and the find widgets of its header-field.
        const headerCell = (column, cfg) => {
            w('<div role="columnheader" class="th text-left">');
            column.forEach((f) => {
                const align = f.align && f.align !== "left" ? f.align : null;
                // the name of a column kept from AI, so that the page's Assist knows it with no row or find field there
                let out = "<div" + (f.aiOff ? ' data-ai-name="' + e(f.name) + '"' : "") + '><div class="' + cls("form-title", f.headerStyle || null, align === "center" ? "text-center" : align === "right" ? "text-right" : null) + '">' + t(f.submit ? "" : f.title());
                if (f.orderBy) {
                    const insensitive = f.orderBy === "case-insensitive";
                    const current = String(ctx("orderByField") || "").split(",").map(parseOrder)
                        .find((part) => part && part.name === f.name);
                    const asc = !!current && !current.descending;
                    const desc = !!current && current.descending;
                    const ascUrl = pathUrl("orderByField", (insensitive ? "^" : "") + f.name);
                    const descUrl = pathUrl("orderByField", "-" + (insensitive ? "^" : "") + f.name);
                    const ascLabel = L("Sort {field} ascending").replace("{field}", () => f.title());
                    const descLabel = L("Sort {field} descending").replace("{field}", () => f.title());
                    out += ' <span class="form-order-by"><m-link' + A({ href: ascUrl, "aria-label": ascLabel, title: ascLabel,
                        class: asc ? "active" : null, "aria-current": asc ? "true" : null }) + '><q-icon name="arrow_drop_up" aria-hidden="true"></q-icon></m-link> <m-link' +
                        A({ href: descUrl, "aria-label": descLabel, title: descLabel, class: desc ? "active" : null, "aria-current": desc ? "true" : null }) +
                        '><q-icon name="arrow_drop_down" aria-hidden="true"></q-icon></m-link></span>';
                }
                out += "</div>";
                w(out);
                if (f.find && !cfg.headerDialog) {
                    w("<div" + A(Object.assign({ class: cls("form-header-field", f.headerStyle || null) }, aiOffAttrs(f.aiOff ? f.name : null))) + ">");
                    f.find();
                    w("</div>");
                }
                w("</div>");
            });
            w("</div>");
        };

        const selectedRowCard = (cfg) => {
            if (!cfg.rowSelection) return;
            w('<q-card flat><q-card-section class="row q-pa-sm">');
            cfg.rowSelection.actions.forEach((action) => {
                if (action.dialog) {
                    const d = action.dialog;
                    const buttonText = x(at(d, "button-text"));
                    w('<span class="q-my-md"><div class="q-ma-sm"><m-container-dialog' + A({
                        color: quasarColor(xn(at(d, "button-type") || "primary")) || null, width: at(d, "width") || null, title: x(at(d, "title")) || buttonText,
                        "button-text": buttonText, "button-class": xn(at(d, "button-style")) || null
                    }) + ">");
                }
                const wasSelected = st.selectedForm;
                st.selectedForm = true;
                action.render();
                st.selectedForm = wasSelected;
                if (action.dialog) w("</m-container-dialog></div></span>");
            });
            w("</q-card-section></q-card>");
        };

        const formList = (info, n, cols, cfg) => {
            push();
            st.inList = true;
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
            // the list url's parameters, read once for the rows' fields-initial: nothing changes the url meanwhile
            let listParamMap = null;
            const listParams = () => listParamMap || (listParamMap = pageValues(listUrl.getParameterMap(), listUrl,
                descNames(cfg.valueDescs.r).concat(Object.keys(sri.getFormHiddenParameters(n))), true));
            const rowSel = cfg.rowSelection;
            const hidden = hiddenParams(n);
            const disabledList = listUrl.getDisableLink();
            st.multi = multi;
            st.skipForm = skipForm;
            st.fieldForm = formId;
            st.disabled = disabledList;
            let ids = [];
            if (rowSel) {
                for (let i = 0; i < info.count; i++) {
                    sri.startFormListRow(info, i);
                    try {
                        const id = ec.context.get(rowSel.idField);
                        ids.push(id === null || id === undefined ? "" : String(id));
                    } finally {
                        sri.endFormListRow();
                    }
                }
            }
            // the list's focus-field (docs/ui/Qvt-Client.md, Keys): the first row that draws it takes the cursor as the page is drawn,
            // a first or second row with a transition of its own, else the first data row, else such a last row; an add row (a row
            // with its transition) puts the cursor back in it, or in the row's first field, after its own save (refocus-field)
            const focusName = at(n, "focus-field") || "";
            const rowDraws = (suffix) => !!focusName && visible.some((col) => col.some((f) => f.name === focusName && (suffix === "r" ? f.input : f.inputRows.includes(suffix))));
            const specialForm = (suffix, has) => has && !!at(n, "transition-" + suffix + "-row") && rowDraws(suffix);
            const focusRow = !focusName ? "" : specialForm("first", cfg.hasFirst) ? "first" : specialForm("second", cfg.hasSecond) ? "second"
                : info.count > 0 && !skipForm && rowDraws("r") ? "r" : specialForm("last", cfg.hasLast) ? "last" : "";
            const checkboxAttrs = rowSel ? {
                "checkbox-parameter": rowSel.parameter || rowSel.idField, ":checkbox-list-mode": rowSel.listMode || "false", ":checkbox-values": arr(ids)
            } : {};
            // the board, calendar, tree and lanes views and the peek pane around the list (a list split in parts with skip-start or skip-end has none)
            const views = cfg.views && !skipStart && !skipEnd ? Object.assign({ valueDescs: cfg.valueDescs.r }, cfg.views) : null;
            // a request for the rows of one of the views: they are the answer, and there is no list to write (viewsOpen)
            const rowsAsked = sri.getListRows();
            if (views && (!rowsAsked || rowsAsked.formId === formId)) viewsOpen(info, n, views, formId, { visible, listUrl, listParams, multi, skipForm });
            if (rowsAsked) {
                sri.safeCloseList(info);
                pop();
                return;
            }

            if (!skipStart) {
                if (multi) {
                    w("<m-form" + A(Object.assign({
                        name: formId, id: formId, action: listUrl.path, "v-slot:default": "formProps",
                        "focus-field": focusRow === "r" ? focusName + "_0" : null,
                        ":fields-initial": initial(Object.assign({}, (() => {
                            const out = {};
                            Object.assign(out, listUrl.getParameterMap(), hidden);
                            for (let i = 0; i < info.count; i++) {
                                sri.startFormListRow(info, i);
                                try {
                                    st.entry = String(i);
                                    const row = fieldValues({}, cfg.valueDescs.r);
                                    Object.keys(row).forEach((key) => { out[key + "_" + i] = row[key]; });
                                } finally {
                                    st.entry = "";
                                    sri.endFormListRow();
                                }
                            }
                            out.moquiFormName = at(n, "name");
                            out.pageIndex = String(ctx("pageIndex") || "0");
                            if (ctx("orderByField")) out.orderByField = String(ctx("orderByField"));
                            out._isMulti = "true";
                            return out;
                        })()))
                    }, checkboxAttrs)) + ">");
                } else if (rowSel) {
                    w("<m-checkbox-set" + A(Object.assign({ ":checkbox-count": String(info.count), "v-slot:default": "formProps" }, checkboxAttrs)) + ">");
                }
                w('<div class="q-my-sm q-table__container q-table__card q-table--horizontal-separator q-table--dense q-table--flat" :class="{\'q-table--dark\':$q.dark.isActive, \'q-table__card--dark\':$q.dark.isActive, \'q-dark\':$q.dark.isActive}">');
                if (!skipHeader) nav(n, shown, cfg);
                // the list's count and page, by which a record opened from a row shows where it is in the whole list ("3 of 212", F5)
                // (none for a list that is not paginated: its count and page are not in the context)
                const pageOf = (suffix) => {
                    const raw = ctx(at(n, "list") + suffix);
                    const value = raw === "" || raw === null || raw === undefined ? NaN : Number(raw);
                    return Number.isFinite(value) && value >= 0 ? String(value) : null;
                };
                // a grid (role="grid", rows and cells by their roles): a focused row is aria-selected, the one the row keys act on
                // v-m-columns: the columns that fit the list's width (moqui.listColumns): the field names of each column, by which a find
                // parameter keeps it, and the priority each column's fields declare (the smallest; 0 for none) when any does
                const priorities = visible.map((col) => col.reduce((least, f) => (f.priority && (!least || f.priority < least) ? f.priority : least), 0));
                const columnsInfo = "{fields:[" + visible.map((col) => "[" + col.map((f) => sq(f.name)).join(",") + "]").join(",") + "]" +
                    (priorities.some((p) => p > 0) ? ",priorities:[" + priorities.join(",") + "]" : "") + "}";
                // with selection the grid is aria-multiselectable: its checked rows are aria-selected (listKeys.mark leaves them)
                w(' <div role="grid" class="' + cls("table q-table", xn(at(n, "style")) || null) + '" id="' + e(formId) + '_table"' +
                    A({ "aria-multiselectable": rowSel ? "true" : null, "data-count": pageOf("Count"), "data-page-index": pageOf("PageIndex"), "data-page-size": pageOf("PageSize"),
                        // what is typed in a row stays with its record, which the client knows by them (moqui.watch.rowKey)
                        "data-key-fields": skipForm ? null : Array.from(sri.formListKeyFields(info)).join(" ") || null, "v-m-columns": columnsInfo }) + ">");
                if (!skipHeader) {
                    w('<div role="rowgroup" class="thead"><div role="row" class="tr">');
                    if (rowSel) {
                        w('<div role="columnheader" class="th m-sel"><span class="q-my-auto"><q-checkbox dense size="sm" v-model="formProps.checkboxAllState" @update:model-value="formProps.setCheckboxAllState"><q-tooltip>{{formProps.checkboxAllState ? ' + sq(L("Unselect All")) + " : " + sq(L("Select All")) +
                            '}}</q-tooltip></q-checkbox><q-btn flat round dense size="sm" icon="more_vert" :color="formProps.checkboxStates && formProps.checkboxStates.includes(true) ? \'primary\' : \'grey-7\'" aria-label="' + e(L("Row Actions")) + '"><q-tooltip>' + t(L("Row Actions")) + '</q-tooltip><q-menu anchor="top left" self="bottom left">');
                        selectedRowCard(cfg);
                        w("</q-menu></q-btn></span></div>");
                    }
                    if (needHeaderForm && !cfg.headerDialog) {
                        push();
                        st.owner = cfg.headerFormId;
                        st.fieldForm = cfg.headerFormId;
                        st.inForm = true;
                        w("<m-form-link" + A({
                            name: cfg.headerFormId, id: cfg.headerFormId, action: sri.getCurrentScreenUrl().path, "v-slot:default": "formProps",
                            ":fields-initial": initial(headerValues(n, cfg.valueDescs.h))
                        }) + ">");
                        visible.forEach((col) => headerCell(col, cfg));
                        w("</m-form-link>");
                        pop();
                    } else {
                        push();
                        st.inForm = false;
                        visible.forEach((col) => headerCell(col, cfg));
                        pop();
                    }
                    w("</div>");
                    // as Java: the titles of the sub-list columns once in the head, over the sub-rows of every row
                    if (subCols.length) {
                        w('<div role="row" class="tr sub-header">' + (rowSel ? '<div role="columnheader" class="th">&nbsp;</div>' : "") + '<div role="columnheader" class="th"><div class="q-pl-lg"><div class="row no-wrap q-col-gutter-sm text-weight-bold">');
                        subCols.forEach((col) => w('<div class="col">' + col.map((f) => t(f.title())).join(" ") + "</div>"));
                        w("</div></div></div></div>");
                    }
                    w("</div>\n");
                }
                w('<div role="rowgroup" class="tbody">\n');
                st.owner = formId;
            }

            const specialRow = (kind, suffix, mapName, transition, has) => {
                if (!has) return;
                const rowForm = !!transition;
                const rowUrl = rowForm ? sri.makeUrlByType(transition, "transition", null, "false") : null;
                sri.pushSingleFormMapContext(mapName || "");
                try {
                    push();
                    st.entry = suffix;
                    st.owner = formId + "_" + suffix;
                    st.inForm = rowForm;
                    if (rowForm) {
                        w("<m-form" + A({
                            name: formId + "_" + suffix, id: formId + "_" + suffix, action: rowUrl.path, "v-slot:default": "formProps",
                            ":fields-initial": initial(rowValues(n, cfg.valueDescs[suffix], rowUrl)),
                            "focus-field": focusRow === suffix ? focusName : null, "refocus-field": focusRow === suffix ? null : focusName || "*"
                        }) + ">");
                    }
                    w('<div role="row" class="tr ' + suffix + '">');
                    if (rowSel) w('<div role="gridcell" class="td">&nbsp;</div>');
                    visible.forEach((col) => {
                        w('<div role="gridcell" class="td">');
                        col.forEach((f) => { if (f[suffix]) f[suffix](); });
                        w("</div>");
                    });
                    w("</div>");
                    if (rowForm) w("</m-form>");
                    pop();
                } finally {
                    sri.popContext();
                }
            };
            specialRow("first", "first", at(n, "map-first-row"), at(n, "transition-first-row"), cfg.hasFirst);
            specialRow("second", "second", at(n, "map-second-row"), at(n, "transition-second-row"), cfg.hasSecond);

            // the rows' roving tabindex (moqui.listKeys): the list's first row is where Tab lands, the others are focused by the row keys
            let roving = false;
            for (let i = 0; i < info.count; i++) {
                sri.startFormListRow(info, i);
                if (cfg.bufferRows) rowBuf = "";
                try {
                    st.entry = String(i);
                    const total = ctx("_moquiRowType") === "total";
                    // in a list with a peek-url the row's index, by which the peek pane finds its key
                    // the row the keys act on is aria-selected; with selection the checked rows are, and that row is aria-current
                    const aria = total ? "" : rowSel ? ' :aria-selected="formProps.checkboxStates[' + i + '] ? \'true\' : \'false\'"' + (roving ? "" : ' aria-current="true"')
                        : ' aria-selected="' + (roving ? "false" : "true") + '"';
                    w('<div role="row" class="tr' + (total ? " text-weight-bold m-total-row" : "") + '"' + (views && at(n, "peek-url") ? ' data-row="' + i + '"' : "") +
                        (total ? "" : ' tabindex="' + (roving ? "-1" : "0") + '"' + aria) + ">");
                    if (!total) roving = true;
                    if (rowSel) {
                        w('<div role="gridcell" class="td">' + (ids[i] ? '<q-checkbox dense size="sm" :model-value="formProps.checkboxStates[' + i + ']" @update:model-value="(value, event) => { formProps.clickCheckbox(event || {}, ' + i + '); formProps.checkboxStates[' + i + '] = value; }"></q-checkbox>' : "") + "</div>");
                    }
                    if (!(multi || skipForm)) {
                        st.owner = formId + "_" + i;
                        st.inForm = true;
                        st.rowTexts = new Map();
                        // as A writes name, id, action, v-slot:default and :fields-initial
                        w("<m-form" + a1("name", formId + "_" + i) + a1("id", formId + "_" + i) + a1("action", listUrl.path) +
                            (i === 0 && focusRow === "r" ? a1("focus-field", focusName) : "") + (xn(at(n, "recent-auth")) === "true" ? " recent-auth" : "") +
                            ' v-slot:default="formProps" :fields-initial="' + jsAttr(rowValues(n, cfg.valueDescs.r, listUrl, listParams())) + '">');
                    } else if (multi) {
                        st.owner = formId;
                        st.inForm = true;
                    } else st.inForm = false;
                    const mode = multi ? 1 : 0;
                    for (let c = 0; c < visible.length; c++) {
                        const col = visible[c];
                        w('<div role="gridcell" class="td">');
                        for (let k = 0; k < col.length; k++) col[k].cell(mode);
                        w("</div>");
                    }
                    st.rowTexts = null;
                    if (!(multi || skipForm)) w("</m-form>");
                    w("</div>\n");
                    const subRows = subCols.length ? sri.formListSubRowCount(info, i) : 0;
                    if (subRows) {
                        const was = st.inForm;
                        st.inForm = false;
                        w('<div role="row" class="tr sub-rows">' + (rowSel ? '<div role="gridcell" class="td">&nbsp;</div>' : "") + '<div role="gridcell" class="td"><div class="q-pl-lg">');
                        for (let j = 0; j < subRows; j++) {
                            sri.startFormListSubRow(info, i, j);
                            try {
                                st.entry = i + "_" + j;
                                w('<div class="row no-wrap q-col-gutter-sm">');
                                subCols.forEach((col) => {
                                    w('<div class="col">');
                                    col.forEach((f) => f.cell(0));
                                    w("</div>");
                                });
                                w("</div>");
                            } finally {
                                sri.endFormListSubRow();
                            }
                            st.entry = String(i);
                        }
                        w("</div></div></div>\n");
                        st.inForm = was;
                    }
                } finally {
                    if (rowBuf !== null) flushRow();
                    st.entry = "";
                    sri.endFormListRow();
                }
            }
            st.entry = "";
            st.owner = skipStart ? "" : formId;
            st.inForm = multi;
            sri.safeCloseList(info);
            specialRow("last", "last", at(n, "map-last-row"), at(n, "transition-last-row"), cfg.hasLast);

            if (!skipEnd) {
                if (multi && info.count > 0) {
                    w('<div role="row" class="tr"><div role="gridcell" class="td">');
                    st.owner = formId;
                    st.inForm = true;
                    cfg.finalCells.forEach((cell) => cell(2));
                    w("</div></div>");
                }
                // the body and the table close, then the bottom nav row sits in the table container as a full-width row like the top one
                w("</div></div>");
                if (!skipHeader) bottomNav(n, formId);
                w("</div>\n");
                if (multi) w("</m-form>\n");
                else if (rowSel && !skipStart) w("</m-checkbox-set>\n");
                if (views) w("</m-list-views>\n");
            }
            pop();
        };

        // A list cell for one field. The final row of a multi form has none.
        // open: the field is the list's row-open-field, whose link Enter on the row follows (data-row-open, moqui.listKeys)
        const rowCellOpen = (style, align, final, aiOff, open) => {
            if (!final) w('<div class="form-group' + (style ? " " + e(style) : "") + (align === "right" ? " text-right" : align === "center" ? " text-center" : "") + '"' +
                A(aiOffAttrs(aiOff)) + (open ? " data-row-open" : "") + ">");
        };
        const rowCellClose = (final) => {
            if (!final) w("</div>");
        };

        const valueText = (n) => {
            const type = n.name;
            const name = fnm(n);
            // Java's widgetTextValue took display and display-entity out of this list, so the summary shows their values.
            if (["hidden", "ignored", "password", "reset", "submit", "text-area", "link", "label", "status-chip"].indexOf(type) >= 0) return "";
            if (type === "display") {
                // the field's value (not the display's text), or the label a dynamic-transition gives it
                const value = sri.getFieldValueString(n);
                const transition = at(n, "dynamic-transition");
                return transition ? sri.getFieldTransitionValue(transition, n, value, "label", false) || "" : value;
            }
            if (type === "display-entity") return sri.getFieldEntityValue(n) || "";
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
                const period = String(ctx(name + "_period") || "").toLowerCase();
                if (period) {
                    const offset = String(ec.context.get(name + "_poffset") ?? "0");
                    const date = ctx(name + "_pdate") || "";
                    // "Last 90 Days (2026-07-20 to 2026-10-17)": the label and its dates, the end date inclusive
                    return ec.user.getPeriodDescription(period, offset, date);
                }
            }
            if (type === "date-find" || type === "date-period" || type === "range-find") {
                const format = type === "date-find" ? dateDefault(n) : "yyyy-MM-dd";
                const from = type === "range-find" ? ctx(name + "_from") : formatted(ctx(name + "_from"), format);
                const thru = type === "range-find" ? ctx(name + "_thru") : formatted(ctx(name + "_thru"), format);
                return (from ? L("From") + " " + from : "") + (thru ? " " + L("to") + " " + thru : "");
            }
            return sri.getFieldValueString(n);
        };

        // ---- form-list views ----

        // The views of a form-list (views, view-board, view-calendar; style-guide §3.6, §3.7, §8.2): an m-list-views around the list, with the
        // fields of each row the views read (the key fields, the group, sum, times, color and resource, the title and card fields) as plain
        // values and their _display text, the board's columns and the calendar's colors, and a card_{index} slot per row: the title, badge and
        // card fields written as the list writes their cells (outside the row's form), so a card reads as its row does and its title link
        // opens the record. A column of a status board is each status of its type in sequence order (get#ListViewColumns), and the flow's
        // transitions tell the board where a card may go. A view-tree (style-guide §3.15) has a tree_{index} slot per row: the row's cells in
        // a form of the row, as the list writes them, the first with the tree's indent; a view-lanes has a lane_{index} slot per row, a card
        // as the board's with its own title, badge and fields, and the steps each row leads to as a list; a peek-url is the detail the peek
        // pane loads.
        // The list is always written; the cards (of the board and the calendar, or of the lanes) and the tree rows only for the view shown. For another
        // view the client asks for its rows when it is chosen (sri.getListRows): the same rows as an m-list-view-rows, and nothing else.
        // the key of the user's choice of view (the LIST_VIEW_ preference): the screen's path and the form's name
        const viewsKey = (n) => String(sri.getScreenUrlInstance().path || "").replace(/^\/(apps|qapps)(?=\/|$)/, "") + "#" + at(n, "name");
        const listOf = (text) => idList(text) || [];
        const viewTransition = (name) => {
            if (!name) return null;
            const url = sri.makeUrlByType(name, "transition", null, "false");
            return url.getDisableLink() ? null : url;
        };
        const colorMap = (text) => {
            const out = {};
            String(text || "").split(",").forEach((pair) => {
                const cut = pair.lastIndexOf(":");
                if (cut > 0) out[pair.slice(0, cut).trim()] = pair.slice(cut + 1).trim();
            });
            return out;
        };
        const listViewColumns = (values, statusTypeId, status, statusFlowId) => {
            const out = ((b) => ec.artifactExecution.authzLocked() ? b : b.disableAuthz())(ec.service.sync().name("org.moqui.ui.StatusServices.get#ListViewColumns").parameters({
                values, statusTypeId: statusTypeId || null, status: !!status, statusFlowId: statusFlowId || null
            })).call() || {};
            const columns = Array.from(out.columns || []).map((column) => ({
                value: String(column.value), label: String(column.label || column.value), color: column.color ? String(column.color) : ""
            }));
            const flow = {};
            Array.from(out.flow || []).forEach((step) => { const from = String(step.statusId); (flow[from] = flow[from] || []).push(String(step.toStatusId)); });
            return { columns, flow };
        };
        // the views offered, as moqui.listViews.views gives them, and the one of them the page opens with: the list's own parameter
        // {form id}_view (the client's, on a page with more lists), else the view parameter (a view of the list; a screen may have a
        // parameter of that name for a choice of its own), else the user's last choice, else the first
        const viewNames = (n, v) => {
            const has = { list: true, board: !!v.board, calendar: !!v.calendar, tree: !!v.tree, lanes: !!v.lanes };
            const named = listOf(at(n, "views")).filter((name, index, all) => has[name] === true && all.indexOf(name) === index);
            return named.length ? named : Object.keys(has).filter((name) => has[name]);
        };
        const viewsOpen = (info, n, v, formId, list) => {
            const names = viewNames(n, v);
            const rowsAsked = sri.getListRows();
            if (rowsAsked && !names.includes(rowsAsked.view)) return;
            const chosen = [formId + "_view", "view"].map((name) => String(ctx(name) || "")).find((name) => names.includes(name)) || null;
            // a page looking for changes (WebrootWatch.js, viewsIn) is written at the view it was, whatever is preferred by now
            const checked = String(ec.web?.request?.getHeader("X-Moqui-Watch-Check") || "").split("&").map((pair) => pair.split("="))
                .find((pair) => pair.length === 2 && pair[0] === encodeURIComponent(formId));
            const kept = rowsAsked || chosen ? null : checked ? checked[1] : ec.user.getPreference("LIST_VIEW_" + viewsKey(n));
            const shown = rowsAsked ? rowsAsked.view : chosen || (names.includes(kept) ? kept : names[0]);
            const board = v.board;
            const calendar = v.calendar;
            const tree = v.tree;
            const lanes = v.lanes;
            const ab = (name) => (board ? at(board, name) : "");
            const ac = (name) => (calendar ? at(calendar, name) : "");
            const atr = (name) => (tree ? at(tree, name) : "");
            const al = (name) => (lanes ? at(lanes, name) : "");
            const rollupNames = v.rollups.map((part) => part.name);
            const groupNames = v.groups.map((part) => part.name);
            const needed = [];
            const need = (name) => { if (name && needed.indexOf(name) < 0) needed.push(name); };
            v.keys.board.concat(v.keys.calendar, v.keys.tree, at(n, "peek-url") ? v.keys.peek : []).forEach(need);
            need(v.title.name);
            if (v.badge) need(v.badge.name);
            v.fields.forEach((f) => need(f.name));
            ["group-field", "sum-field"].forEach((name) => need(ab(name)));
            groupNames.forEach(need);
            ["start-field", "end-field", "title-field", "color-field", "all-day-field", "resource-field"].forEach((name) => need(ac(name)));
            ["parent-field", "child-count-field"].forEach((name) => need(atr(name)));
            rollupNames.forEach(need);
            if (lanes) {
                v.keys.lanes.concat(v.step.title.name, v.step.badge ? v.step.badge.name : "", v.step.fields.map((f) => f.name), al("lane-field"), al("divider-field"), al("number-field")).forEach(need);
            }
            const linkNames = [al("next-field"), al("previous-field")].filter((name) => name);
            const plain = (value) => (value === null || value === undefined ? null : typeof value === "object" ? String(value) : value);
            const rows = [];
            for (let i = 0; i < info.count; i++) {
                sri.startFormListRow(info, i);
                try {
                    if (ctx("_moquiRowType") === "total") { rows.push({ _moquiRowType: "total" }); continue; }
                    const shown = fieldValues({}, v.valueDescs);
                    const row = {};
                    needed.forEach((name) => {
                        row[name] = plain(ec.context.get(name));
                        const display = shown[name + "_display"];
                        if (display !== undefined && display !== null && display !== "" && String(display) !== String(row[name] === null ? "" : row[name])) row[name + "_display"] = String(display);
                    });
                    linkNames.forEach((name) => { row[name] = stepLinks(ec.context.get(name)); });
                    rows.push(row);
                } finally {
                    sri.endFormListRow();
                }
            }
            const distinct = (list) => list.map((value) => (value === null || value === undefined ? "" : String(value))).filter((value, index, all) => value && all.indexOf(value) === index);
            const hidden = hiddenParams(n);
            // the screen's form request, which answers the list's find (range-find, all-rows, and the tree's children by default)
            const formRequest = () => {
                const actions = sri.makeUrlByType("actions", "transition", null, "false");
                return actions && !actions.getDisableLink() ? actions.path + "/" + encodeURIComponent(at(n, "name")) : null;
            };
            let boardCfg = null;
            if (board) {
                const group = ab("group-field") || groupNames[0] || "";
                const order = listOf(ab("column-order"));
                const statusTypeId = xn(ab("status-type-id"));
                const statusFlowId = xn(ab("status-flow-id"));
                const isStatus = !!statusTypeId || /^statusId$|StatusId$/.test(group);
                const url = viewTransition(v.moves.board && !v.moves.board() ? "" : ab("transition"));
                boardCfg = {
                    groupField: group, titleField: v.title.name, sumField: ab("sum-field") || null, sumFormat: ab("sum-format") || null,
                    parameterName: ab("parameter-name") || null, keyFields: v.keys.board, columnOrder: order, statusTypeId: statusTypeId || null,
                    statusFlowId: statusFlowId || null,
                    transition: url ? url.path : null, parameters: url ? Object.assign({}, url.getParameterMap(), hidden) : null, columns: [], flow: {}
                };
                if (isStatus || order.length) {
                    const known = listViewColumns(distinct(order.concat(rows.map((row) => row[group]))), statusTypeId, isStatus, statusFlowId);
                    boardCfg.columns = known.columns;
                    boardCfg.flow = known.flow;
                }
                // column-labels: the app's titles of the columns it names, over their descriptions; columnLabels for a column the
                // server did not list (a value of all-rows' rows)
                const labels = v.labels ? v.labels() : {};
                if (Object.keys(labels).length) {
                    boardCfg.columns.forEach((column) => { if (Object.prototype.hasOwnProperty.call(labels, column.value)) column.label = labels[column.value]; });
                    boardCfg.columnLabels = labels;
                }
                // group-fields: the Group by choice, each field with its title and, for a status field, its statuses and flow
                if (v.groups.length) {
                    boardCfg.groups = v.groups.map((part) => {
                        const out = { field: part.name, label: String(part.label() || part.name) };
                        if (part.name === group) Object.assign(out, { columns: boardCfg.columns, flow: boardCfg.flow });
                        else if (/^statusId$|StatusId$/.test(part.name)) Object.assign(out, listViewColumns(distinct(rows.map((row) => row[part.name])), null, true, null));
                        return out;
                    });
                }
                // all-rows: every row of the find from the screen's form request (no paging, up to max-rows)
                if (ab("all-rows") === "true") {
                    const rowsUrl = formRequest();
                    if (rowsUrl) Object.assign(boardCfg, { allRows: true, rowsUrl, listName: at(n, "list") || null, maxRows: Number(ab("max-rows")) > 0 ? Number(ab("max-rows")) : 500 });
                }
            }
            let calendarCfg = null;
            if (calendar) {
                const url = viewTransition(ac("transition"));
                const create = viewTransition(ac("create-transition"));
                const screen = ac("create-screen") ? sri.makeUrlByType(ac("create-screen"), "transition", null, "false") : null;
                const colorField = ac("color-field");
                const colors = colorMap(ac("color-map"));
                if (colorField && /^statusId$|StatusId$/.test(colorField)) {
                    const known = listViewColumns(distinct(rows.map((row) => row[colorField])), null, true);
                    known.columns.forEach((column) => { if (column.color && !colors[column.value]) colors[column.value] = column.color; });
                }
                calendarCfg = {
                    startField: ac("start-field"), endField: ac("end-field") || null, titleField: ac("title-field") || v.title.name, colorField: colorField || null,
                    allDayField: ac("all-day-field") || null, resourceField: ac("resource-field") || null, keyFields: v.keys.calendar, modes: listOf(ac("modes")),
                    transition: url ? url.path : null, parameters: url ? Object.assign({}, url.getParameterMap(), hidden) : null,
                    createTransition: create ? create.path : null, createParameters: create ? Object.assign({}, create.getParameterMap(), hidden) : null,
                    createScreen: screen && !screen.getDisableLink() ? screen.getUrlWithParams() : null, colors
                };
                // range-find: the rows of the dates shown, from the screen's form request with the range added (no paging)
                if (ac("range-find") === "true") {
                    const rangeUrl = formRequest();
                    if (rangeUrl) Object.assign(calendarCfg, { rangeFind: true, rangeUrl, listName: at(n, "list") || null });
                }
            }
            // the tree's columns: the list's, less the roll-up fields, which are columns of their own at the right
            const treeCols = tree ? list.visible.map((col) => col.filter((f) => rollupNames.indexOf(f.name) < 0)).filter((col) => col.length > 0) : [];
            let treeCfg = null;
            if (tree) {
                const url = viewTransition(v.moves.tree && !v.moves.tree() ? "" : atr("transition"));
                const children = viewTransition(atr("children-transition"));
                const ancestors = viewTransition(atr("ancestor-transition"));
                treeCfg = {
                    parentField: atr("parent-field"), keyFields: v.keys.tree, childCountField: atr("child-count-field") || null,
                    rollups: v.rollups.map((part) => ({ name: part.name, label: String(part.label() || part.name) })),
                    columns: treeCols.map((col) => ({ fields: col.map((f) => f.name), label: col.map((f) => f.title()).filter((text) => text).join(" / "), align: col[0].align || "" })),
                    childrenUrl: children ? children.path : formRequest(), childrenParameters: children ? children.getParameterMap() : {},
                    ancestorUrl: ancestors ? ancestors.path : null, listName: at(n, "list") || null,
                    transition: url ? url.path : null, parameters: url ? Object.assign({}, url.getParameterMap(), hidden) : null
                };
                if (atr("confirm-move") === "true") treeCfg.confirmMove = true;
                if (Number(atr("max-level")) > 0) treeCfg.maxLevel = Number(atr("max-level"));
            }
            // the lanes: the known ones in order as a board's columns, and what a move, an arrow and a new step post (none when
            // move-condition is false)
            let lanesCfg = null;
            if (lanes) {
                const changes = !v.moves.lanes || v.moves.lanes();
                const use = (name) => (changes ? viewTransition(al(name)) : null);
                const move = use("transition");
                const link = use("link-transition");
                const create = use("create-transition");
                const screenOf = (name) => {
                    const screen = changes && al(name) ? sri.makeUrlByType(al(name), "transition", null, "false") : null;
                    return screen && !screen.getDisableLink() ? screen.getUrlWithParams() : null;
                };
                const createScreen = screenOf("create-screen");
                const linkScreen = screenOf("link-screen");
                const posts = (url) => (url ? Object.assign({}, url.getParameterMap(), hidden) : null);
                const laneField = al("lane-field");
                const order = listOf(al("lane-order"));
                const isStatus = /^statusId$|StatusId$/.test(laneField);
                lanesCfg = {
                    laneField: laneField || null, titleField: v.step.title.name, keyFields: v.keys.lanes, nextField: al("next-field") || null, previousField: al("previous-field") || null,
                    dividerField: al("divider-field") || null, numberField: al("number-field") || null, laneOrder: order, parameterName: al("parameter-name") || null,
                    columns: laneField && (isStatus || order.length) ? listViewColumns(distinct(order.concat(rows.map((row) => row[laneField]))), null, isStatus, null).columns : [],
                    transition: move ? move.path : null, parameters: posts(move),
                    linkTransition: link ? link.path : null, linkParameters: posts(link), linkParameterName: al("link-parameter-name") || null, linkLabelName: al("link-label-name") || null,
                    linkScreen, linkScreenParameters: linkScreen ? hidden : null,
                    createTransition: create ? create.path : null, createScreen, createParameters: create ? posts(create) : createScreen ? hidden : null,
                    createTitle: al("create-title") ? x(al("create-title")) : null
                };
                const labels = v.laneLabels ? v.laneLabels() : {};
                if (Object.keys(labels).length) lanesCfg.laneLabels = labels;
            }
            // peek-url: a row's detail, with its key and peek=true, in a pane beside the list
            let peekCfg = null;
            const peek = viewTransition(at(n, "peek-url"));
            if (peek && v.keys.peek.length) peekCfg = { url: peek.path, parameters: peek.getParameterMap(), keyField: v.keys.peek[0] };
            const settings = {
                ":rows": js_(rows), ":board": boardCfg ? js_(boardCfg) : null, ":calendar": calendarCfg ? js_(calendarCfg) : null,
                ":tree": treeCfg ? js_(treeCfg) : null, ":lanes": lanesCfg ? js_(lanesCfg) : null
            };
            if (rowsAsked) {
                sri.startListRows();
                w("<m-list-view-rows" + A(Object.assign({ view: shown }, settings)) + ">\n");
            } else {
                w("<m-list-views" + A(Object.assign({
                    id: formId + "_views", "form-name": at(n, "name"), "form-location": viewsKey(n), ":views": js_(listOf(at(n, "views")))
                }, settings, {
                    ":peek": peekCfg ? js_(peekCfg) : null, shown, chosen, "rows-url": names.length > 1 ? sri.getCurrentScreenUrl().path : null, "rows-form": formId
                })) + ">\n");
            }
            const text = (value) => (value === null || value === undefined ? "" : String(value));
            // a card per row, outside the row's form: its cells show their text, links and dialogs as in the list
            push();
            Object.assign(st, { inForm: false, skipForm: true, multi: false, owner: "" });
            const cell = (part) => {
                if (part && part.cell) part.cell();
            };
            // the slot's name and the card's parts: the board's and the calendar's card, or the lanes' step
            const cards = shown === "board" || shown === "calendar" ? { slot: "card_", title: v.title, badge: v.badge, fields: v.fields }
                : shown === "lanes" ? Object.assign({ slot: "lane_" }, v.step) : null;
            for (let i = 0; i < info.count && cards; i++) {
                if (rows[i] && rows[i]._moquiRowType) continue;
                // a row with no key, or a line across the lanes, is no step
                if (lanes && shown === "lanes" && (!text(rows[i][v.keys.lanes[0]]) || text(rows[i][al("divider-field")]))) continue;
                sri.startFormListRow(info, i);
                try {
                    st.entry = "c" + i;
                    w("<template v-slot:" + cards.slot + i + '><div class="m-card-head row no-wrap"><div class="m-card-title">');
                    if (cards.title.cell) cell(cards.title);
                    else w(t(rows[i][cards.title.name + "_display"] || rows[i][cards.title.name] || ""));
                    w("</div>");
                    if (cards.badge) { w('<div class="m-card-badge">'); cell(cards.badge); w("</div>"); }
                    w("</div>");
                    cards.fields.forEach((f) => {
                        w('<div class="m-card-field"><span class="m-card-label m-muted">' + t(f.label()) + '</span><span class="m-card-value">');
                        cell(f);
                        w("</span></div>");
                    });
                    w("</template>\n");
                } finally {
                    st.entry = "";
                    sri.endFormListRow();
                }
            }
            // a tree row per row of the page: its cells as the list writes them, in a form of the row as the list's (none in a multi or
            // skip-form list), the first with the tree's indent and chevron (m-tree-lead, from the slot's props)
            const rowForm = !(list.multi || list.skipForm);
            for (let i = 0; i < info.count && shown === "tree"; i++) {
                if (rows[i] && rows[i]._moquiRowType) continue;
                sri.startFormListRow(info, i);
                try {
                    st.entry = "t" + i;
                    Object.assign(st, { inForm: rowForm, skipForm: !rowForm, owner: rowForm ? formId + "_t" + i : "" });
                    w('<template v-slot:tree_' + i + '="mqTree">');
                    if (rowForm) {
                        w("<m-form" + A({
                            name: formId + "_t" + i, id: formId + "_t" + i, action: list.listUrl.path, "v-slot:default": "formProps",
                            ":fields-initial": initial(rowValues(n, v.valueDescs, list.listUrl, list.listParams()))
                        }) + ">");
                    }
                    treeCols.forEach((col, c) => {
                        w('<div role="gridcell" class="td">');
                        if (c === 0) w('<div class="m-tree-cell row no-wrap items-center"><m-tree-lead :t="mqTree.t"></m-tree-lead><div class="m-tree-label">');
                        col.forEach((f) => f.cell(0));
                        if (c === 0) w("</div></div>");
                        w("</div>");
                    });
                    if (rowForm) w("</m-form>");
                    w("</template>\n");
                } finally {
                    st.entry = "";
                    sri.endFormListRow();
                }
            }
            pop();
            if (rowsAsked) {
                w("</m-list-view-rows>\n");
                sri.endListRows();
            }
        };

        // markdown-view: an m-markdown with the markdown as an attribute value (never template text, so nothing in it is compiled), the
        // base path, the heading options and the copy button. Nothing for a false condition.
        const markdownView = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const value = (text) => (text && text !== "null" ? text : null);
            w("<m-markdown" + A({
                id: nodeId(n) || null, text: value(xn(at(n, "text"))) || "", "base-path": value(xn(at(n, "base-path"))),
                "heading-prefix": at(n, "heading-prefix") && at(n, "heading-prefix") !== "md-" ? xn(at(n, "heading-prefix")) : null,
                "strip-title": value(x(at(n, "strip-title"))), ":wiki-links": at(n, "wiki-links") === "true" ? "true" : null,
                ":copyable": at(n, "copy") === "true" ? "true" : null, class: value(xn(at(n, "style")))
            }) + "></m-markdown>\n");
        };

        // code-view: an m-code with the code as an attribute value (never template text, so nothing in it is compiled), its language or
        // file name and the line options. Nothing for a false condition.
        const codeView = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const value = (text) => (text && text !== "null" ? text : null);
            w("<m-code" + A({
                id: nodeId(n) || null, text: value(xn(at(n, "text"))) || "", language: value(xn(at(n, "language"))),
                "file-name": value(xn(at(n, "file-name"))), ":line-numbers": at(n, "line-numbers") === "false" ? "false" : null,
                "highlight-lines": value(xn(at(n, "highlight-lines"))), class: value(xn(at(n, "style")))
            }) + "></m-code>\n");
        };

        // ---- the shell ----

        // The screen context of the suite shell (the context element): m-screen-context registers it with the root while the
        // screen is shown. The title is localized; an expression that comes to nothing (or null) leaves its attribute out.
        // state: what the state expression gave, null without one
        const screenContext = (n, state) => {
            const value = (text) => (text && text !== "null" ? text : null);
            const entity = value(xn(at(n, "record-entity"))), id = value(xn(at(n, "record-id")));
            if (entity && id) sri.watchRecord(entity, id, at(n, "viewers") !== "false");
            w("<m-screen-context" + A({
                "record-entity": entity, "record-id": id,
                title: value(at(n, "title") ? x(at(n, "title")) : ""), "selection-form": value(xn(at(n, "selection-form"))),
                ":state": state ? js_(state) : null
            }) + "></m-screen-context>\n");
        };

        // The record panels (IronStone R5): an m-chatter or m-record-files, which loads the subscreen of the current app root that
        // the theme names (STRT_CHATTER_SCREEN, STRT_RECORD_FILES_SCREEN) with the record, so the client finds the app root and the
        // name and the render holds only the record and the hints. An expression that comes to nothing leaves its attribute out;
        // nothing for a false condition.
        const recordPanel = (tag, n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const value = (text) => (text && text !== "null" ? text : null);
            w("<" + tag + A({
                id: nodeId(n) || null, "record-entity": value(xn(at(n, "record-entity"))), "record-id": value(xn(at(n, "record-id"))),
                "default-tab": value(xn(at(n, "default-tab"))), hide: value(xn(at(n, "hide"))), class: value(xn(at(n, "style")))
            }) + "></" + tag + ">\n");
        };
        const chatter = (n) => recordPanel("m-chatter", n);
        const recordFiles = (n) => recordPanel("m-record-files", n);

        // An email or HTML body (html-view): an m-html-view, which cleans the HTML in the browser and shows it in a sandboxed
        // frame. The html and text are attribute values (never template text, so nothing in them is compiled); allow-remote
        // is a condition, cid-map an expression of a map. Nothing for a false condition.
        const htmlView = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const value = (text) => (text && text !== "null" ? text : null);
            const map = at(n, "cid-map") ? ec.resource.expression(at(n, "cid-map"), "") : null;
            const cids = {};
            if (map && typeof map === "object") for (const key of Object.keys(map)) if (map[key] !== null && map[key] !== undefined) cids[key] = String(map[key]);
            w("<m-html-view" + A({
                id: nodeId(n) || null, html: value(xn(at(n, "html"))), text: value(xn(at(n, "text"))),
                ":allow-remote": at(n, "allow-remote") && cond(at(n, "allow-remote")) ? "true" : null,
                ":cid-map": Object.keys(cids).length ? js_(cids) : null,
                ":collapse-quotes": at(n, "collapse-quotes") === "false" ? "false" : null,
                dark: at(n, "dark") && at(n, "dark") !== "auto" ? at(n, "dark") : null, class: value(xn(at(n, "style")))
            }) + "></m-html-view>\n");
        };

        // ---- dashboards ----

        // A list attribute of status ids: a comma list, or one ${} expression of a list; null when the attribute is not given.
        const idList = (text) => {
            if (text === null || text === undefined || text === "") return null;
            const whole = /^\s*\$\{([\s\S]*)\}\s*$/.exec(text);
            let value = whole ? ec.resource.expression(whole[1], "") : null;
            if (value === null || value === undefined) value = whole ? [] : xn(text);
            if (typeof value === "string") value = value.split(",");
            return Array.from(value || []).map((id) => (id === null || id === undefined ? "" : String(id).trim())).filter((id) => id && id !== "null");
        };
        // The status flow of a record as get#StatusBar answers it (StatusServices.xml), for the status-bar element; labels, the
        // code of its labels (S.statusLabelsCode) as a function, gives the stages' titles by status id over their descriptions.
        const statusBarData = (n, labels) => {
            const statusId = xn(at(n, "status-id"));
            if (!statusId || statusId === "null") return null;
            const readOnly = xn(at(n, "read-only")) === "true";
            const out = ((b) => ec.artifactExecution.authzLocked() ? b : b.disableAuthz())(ec.service.sync().name("org.moqui.ui.StatusServices.get#StatusBar").parameters({
                statusId, statusTypeId: xn(at(n, "status-type-id")) || null, statusFlowId: xn(at(n, "status-flow-id")) || null,
                stageStatusIds: idList(at(n, "stages")), allowedToStatusIds: readOnly ? [] : idList(at(n, "allowed-status-ids")),
                statusLabels: labels ? labels() : null
            })).call() || {};
            const stages = Array.from(out.stages || []).map((stage) => ({ statusId: stage.statusId, label: stage.label, color: stage.color, state: stage.state }));
            const transitions = readOnly ? [] : Array.from(out.transitions || []).map((tr) => ({
                toStatusId: tr.toStatusId, label: tr.label, color: tr.color, isNext: !!tr.isNext, isDanger: !!tr.isDanger
            }));
            const current = out.current ? { statusId: out.current.statusId, label: out.current.label, color: out.current.color } : null;
            return { current, stages, transitions, readOnly };
        };
        // status-bar: the stage chips and the transition buttons of m-status-bar, the data written in (no request from the browser).
        const statusBar = (n, labels) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const bar = statusBarData(n, labels);
            if (!bar) return;
            let url = null;
            if (at(n, "transition") && !bar.readOnly && bar.transitions.length) {
                url = sri.makeUrlByType(at(n, "transition"), "transition", n, "true");
                if (url.getDisableLink()) url = null;
            }
            w("<m-status-bar" + A({
                id: nodeId(n) || null, class: xn(at(n, "style")) || null, ":bar": js_({ current: bar.current, stages: bar.stages, transitions: url ? bar.transitions : [] }),
                action: url ? url.path : null, ":parameters": url ? js_(url.getParameterMap()) : null,
                "parameter-name": at(n, "parameter-name") && at(n, "parameter-name") !== "statusId" ? at(n, "parameter-name") : null,
                title: at(n, "title") ? x(at(n, "title")) : null, ":confirm": xn(at(n, "confirm")) === "false" ? "false" : null,
                shortcuts: url && !st.inList && at(n, "shortcuts") ? at(n, "shortcuts") : null
            }) + "></m-status-bar>\n");
        };

        // A number-card (style-guide §8.2): an m-number-card with the title localized, the value and delta as expanded, and the
        // link as a screen link resolves (a path or transition of this screen, with its query); a link to something other than a
        // screen is a plain anchor (external). Nothing for a false condition.
        const cardLink = (n) => {
            let href = null;
            let external = null;
            if (at(n, "link")) {
                const url = sri.makeUrlByType(at(n, "link"), "transition", n, "true");
                if (!url.getDisableLink()) {
                    const screen = url.isScreenUrl();
                    href = screen ? url.pathWithParams : url.getUrlWithParams();
                    external = screen ? null : true;
                }
            }
            return { href, external };
        };
        const numberCard = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return;
            const value = (text) => (text && text !== "null" ? text : null);
            const { href, external } = cardLink(n);
            w("<m-number-card" + A({
                id: nodeId(n) || null, title: value(x(at(n, "title"))), value: value(xn(at(n, "value"))), delta: value(xn(at(n, "delta"))),
                "delta-good": at(n, "delta-good") || null, icon: value(xn(at(n, "icon"))), href, external, size: at(n, "size") || null,
                sparkline: value(xn(at(n, "sparkline"))), class: xn(at(n, "style")) || null
            }) + "></m-number-card>\n");
        };
        // A nav-card (plans/archive/Tools-Fancy.md B6): an m-nav-card with the title and the text localized and the link as a number-card's;
        // its child links follow in the default slot, each a text link (st.textLinks). False, and nothing, for a false condition.
        const navCardOpen = (n) => {
            if (at(n, "condition") && !cond(at(n, "condition"))) return false;
            const value = (text) => (text && text !== "null" ? text : null);
            const { href, external } = cardLink(n);
            w("<m-nav-card" + A({
                id: nodeId(n) || null, title: value(x(at(n, "title"))), text: value(x(at(n, "text"))), icon: value(xn(at(n, "icon"))),
                href, external, size: at(n, "size") || null, class: xn(at(n, "style")) || null
            }) + ">");
            st.textLinks = true;
            return true;
        };
        const navCardClose = () => {
            st.textLinks = false;
            w("</m-nav-card>\n");
        };

        // A status-chip (Big-Reviews1 5.1): a q-chip, tonal in its color (or filled, Quasar's own grey), dense unless its size is md, with the status id as
        // data-status, the icon (an icon name, never an img: or svguse: url) and the tooltip; c is what S.statusChipFn gave, its text encoded here and its color a checked name.
        const statusChip = (n, c) => {
            const icon = xn(at(n, "icon"));
            const tooltip = at(n, "tooltip") ? x(at(n, "tooltip")) : "";
            w("<q-chip" + A({
                id: nodeId(n) || null, dense: at(n, "size") !== "md" || null, square: true,
                class: cls(at(n, "look") === "filled" ? "q-ma-none" : "q-ma-none m-tonal text-" + c.color, xn(at(n, "style")) || null), "data-status": c.statusId || null,
                icon: /^[a-z0-9_-]+$/.test(icon || "") ? icon : null
            }) + ">" + t(c.text) + tooltipTag(tooltip && tooltip !== "null" ? tooltip : "") + "</q-chip>");
        };

        // The key a box's open or closed state is remembered by in the browser (moqui.boxMemory): the screen that holds the box,
        // the one rendering now and not the leaf, so a record header's box is remembered across the record's subscreens; a short
        // hash of its location, which the page need not see.
        const screenKey = () => {
            const location = String((sri.getActiveScreenDef() || {}).location || "");
            let hash = 0x811c9dc5;
            for (let i = 0; i < location.length; i++) hash = Math.imul(hash ^ location.charCodeAt(i), 0x01000193) >>> 0;
            return location ? "s" + hash.toString(36) : null;
        };

        const h = {
            reset, enter, leave, push, pop, e, t, A, cls, at, x, xn, nodeId, cond, fid, fnm, fieldRef, st, screenKey,
            textLine, scanInput, textArea, password, file, hidden, reset_, submit, dateTime, dateFind, datePeriod, timeRange, rangeFind, textFind,
            dropDown, check: (n) => checkOrRadio(n, "checkbox"), radio: (n) => checkOrRadio(n, "radio"), display: displayWidget, displayEntity,
            image, label: labelWidget, link, editable, containerDialog, containerDialogEnd, menuSection, dynamicDialog, dynamicContainer, tree,
            subscreensTabs, subscreensPanel, formOpen, formClose, fieldBox, fieldBoxClose, rowOpen, colOpen, fieldGroup, fieldGroupClose,
            formList, rowCellOpen, rowCellClose, valueText, sectionPaginate, headerCell, stamp,
            accordion: (id, active) => { st.accordion = id; st.accIndex = 0; st.accActive = active; },
            endAccordion: () => { st.accordion = ""; },
            quasarColor, icon, iconTag, tooltipTag, tonal, btnKind, js: js_, screenContext, numberCard, navCardOpen, navCardClose, chatter, recordFiles, splitOpen, htmlView, statusBar,
            statusChip, markdownView,
            codeView
        };
        Object.defineProperty(globalThis, "$mqQvt", { value: h, configurable: true });
    };

    const runtime = "(" + runtimeFunction.toString() + ")(" + S.parseOrder.toString() + ", " + S.formDefaultsSource() + ", " + S.stepLinks.toString() + ");";
    // a unit keeps the render state of the unit around it and gives it back when it ends (enter and leave above)
    const prelude = "const $v = globalThis.$mqQvt;\n$v.enter($depth);\ntry {\n";
    const epilogue = "} finally {\n$v.leave($depth);\n}\n";

    // ---- macros ----

    const widgetCall = (name, node, withChildren) => `$v.${name}(${wlit(node, withChildren)});\n`;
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

    const subWidgets = (sub) => widgetsSource(sub);

    // The descriptors of the values of a field, for the fields-initial of its form. kind r picks among the
    // conditional-field elements and the default-field, and the other kinds name the one sub-node.
    const valueDesc = (field, kind) => {
        const subs = [];
        const make = (sub, condition) => {
            const widgets = sub.children.filter((widget) => widget.name !== "set");
            const sets = sub.children.filter((widget) => widget.name === "set");
            subs.push(`{"cond": ${condition === null ? "null" : lit(condition)}, "sets": [${sets.map(bareLit).join(",")}], "widgets": [${widgets.map((widget) => wlit(widget, true)).join(",")}]}`);
        };
        if (kind === "r") {
            childrenNamed(field, "conditional-field").forEach((sub) => { if (attr(sub, "condition")) make(sub, attr(sub, "condition")); });
            const dflt = child(field, "default-field");
            if (dflt) make(dflt, null);
        } else {
            const tag = { h: "header-field", first: "first-row-field", second: "second-row-field", last: "last-row-field" }[kind];
            const sub = child(field, tag);
            if (sub) make(sub, null);
        }
        if (!subs.length) return null;
        return `{"name": ${lit(attr(field, "name"))}, "field": ${fieldLitOf(field)}, "subs": [${subs.join(",")}]}`;
    };
    const valueDescs = (fields, kind) => `[${fields.map((field) => valueDesc(field, kind)).filter((text) => text).join(",\n")}]`;

    // The code of one field of a form-single.
    // A field's source stamp (dev instances, plans/archive/design-dev-aide.md F10): the form macros write a field's box or
    // cell themselves, so the field names its source to the render just before it.
    const stampCode = (node) => (node.src ? `$v.stamp(${lit(node.src)});\n` : "");

    // ai-opt-out (design-people PE-21): a field's box and cell carry data-ai-opt-out="field", a section and a screen are in a
    // display:contents div with data-ai-opt-out="section" or "screen"; m-rich-text offers no text actions inside one, and
    // Assist's page state leaves their values out (docs/ai/Assist.md "AI opt-out").
    const aiOff = (node) => !!node && attr(node, "ai-opt-out") === "true";
    const aiOffArg = (field) => (aiOff(field) ? ", " + lit(attr(field, "name") || "field") : "");
    const aiOffWrap = (node, kind, code) => (aiOff(node) && code
        ? `sri.write('<div class="m-ai-opt-out" data-ai-opt-out="${kind}">');\n${code}\nsri.write("</div>");\n` : code);

    const singleFieldCode = (field, bigRow) => {
        const code = fieldChain(field, (sub) => {
            if (child(sub, "ignored")) return "";
            if (child(sub, "hidden")) return subWidgets(sub);
            const style = attr(sub, "container-style");
            const when = child(sub, "visible-when");
            const shows = S.showsOnly(sub) ? (aiOff(field) ? "" : ", null") + ", true" : "";
            return stampCode(field) + js`
                $v.fieldBox(${when ? S.hoist(whenLit(when)) : "null"}, ${style ? noL10n(style) : '""'}, ${!!bigRow}${aiOffArg(field)}${shows});
                sri.pushContext();
                try {
                    ${setCode(sub)}
                    ${subWidgets(sub)}
                } finally {
                    sri.popContext();
                }
                $v.fieldBoxClose();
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

    // The column classes of a field-row cell: full width below 600px, then half the row for one or two cells, a third for three and a
    // quarter for four or more.
    const fieldRowCellClass = (count) => "col-xs-12 col-sm-" + (count <= 2 ? 6 : count === 3 ? 4 : 3);

    const layoutCode = (node, fields, referenced, big) => node.children.map((kid) => {
        const name = kid.name;
        if (name === "field-ref") {
            const field = fields[attr(kid, "name")];
            if (!field) return `sri.write(${lit(`<div>Error: could not find field with name ${attr(kid, "name")} referred to in a field-ref.name attribute.</div>\n`)});\n`;
            return singleFieldCode(field, big);
        }
        if (name === "fields-not-referenced") {
            return Object.keys(fields).filter((fieldName) => !referenced.has(fieldName)).map((fieldName) => singleFieldCode(fields[fieldName], big)).join("");
        }
        if (name === "field-row") {
            // two cells side by side from 600px (three or four in narrower columns), stacked below that
            const cells = childrenNamed(kid, "field-ref");
            const col = `<div class="${fieldRowCellClass(cells.length)}">`;
            return js`
                sri.write("<div class=\\"row\\">");
                ${cells.map((cell) => `sri.write(${lit(col)});\n` + layoutCode({ children: [cell] }, fields, referenced, false) + `sri.write("</div>");\n`).join("")}
                sri.write("</div>\\n");
            `;
        }
        if (name === "field-row-big") {
            const title = attr(kid, "title");
            const justify = attr(kid, "justify");
            return js`
                sri.write("<div class=\\"q-my-sm big-row\\"" + ${justify ? lit(` style="justify-content:${justify};"`) : '""'} + ">");
                ${title ? `sri.write("<div class=\\"big-row-item\\">" + $v.t(ec.resource.expand(${lit(title)}, "")) + "</div>");` : ""}
                ${layoutCode(kid, fields, referenced, true)}
                sri.write("</div>\\n");
            `;
        }
        if (name === "field-group") {
            return js`
                $v.fieldGroup(${bareLit(kid)});
                ${layoutCode(kid, fields, referenced, big)}
                $v.fieldGroupClose(${bareLit(kid)});
            `;
        }
        if (name === "field-accordion") {
            const id = attr(kid, "id");
            return js`
                $v.accordion(${id ? lit(id) : `$v.st.fieldForm + "_accordion"`}, ${lit(attr(kid, "active") || "1")});
                sri.write("<q-list bordered class=\\"rounded-borders q-my-sm\\">");
                ${layoutCode(kid, fields, referenced, big)}
                sri.write("</q-list>\\n");
                $v.endAccordion();
            `;
        }
        if (name === "field-col-row") {
            return js`
                $v.rowOpen("row", ${lit(attr(kid, "style"))});
                ${childrenNamed(kid, "field-col").map((col) => js`
                    $v.colOpen(${bareLit(col)}, true);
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
                {
                    const $form = $v.formOpen(${bareLit(node)}, ${valueDescs(childrenNamed(node, "field"), "r")});
                    ${body}
                    $v.formClose(${bareLit(node)}, $form);
                }
            } finally {
                sri.popContext();
            }
            if (sri.doBoundaryComments()) sri.write(${lit(`<!-- END   form-single[@name=${attr(node, "name")}] -->\n`)});
        `;
    });

    // A list cell for one field: the widgets of the first conditional-field that holds, else the default-field.
    // $m is 0 for a row, 1 for a row of a form that posts all rows, and 2 for the final row, which holds the
    // submit widgets of such a form.
    const cellCode = (field) => fieldChain(field, (sub) => {
        if (child(sub, "ignored")) return "";
        const hide = attr(field, "hide");
        const isSubmit = !!child(sub, "submit");
        const isHidden = !!child(sub, "hidden");
        const style = attr(sub, "container-style");
        const align = S.columnAlign(field);
        // the list's row-open-field: its cell is marked, so Enter on the row follows its link (moqui.listKeys)
        const list = field.parent;
        const openArg = list && list.name === "form-list" && attr(list, "row-open-field") && attr(list, "row-open-field") === attr(field, "name")
            ? (aiOff(field) ? "" : ", null") + ", true" : "";
        const inner = isHidden ? subWidgets(sub) : !S.cellNeedsContext(sub) ? stampCode(field) + js`
            $v.rowCellOpen(${style ? noL10n(style) : '""'}, ${lit(align)}, $m === 2${aiOffArg(field)}${openArg});
            ${subWidgets(sub)}
            $v.rowCellClose($m === 2);
        ` : stampCode(field) + js`
            $v.rowCellOpen(${style ? noL10n(style) : '""'}, ${lit(align)}, $m === 2${aiOffArg(field)}${openArg});
            sri.pushContext();
            try {
                ${setCode(sub)}
                ${subWidgets(sub)}
            } finally {
                sri.popContext();
            }
            $v.rowCellClose($m === 2);
        `;
        const guard = isSubmit ? "$m !== 1" : "$m !== 2";
        return js`
            if (${guard}${hide ? ` && !ec.resource.condition(${lit(hide)}, "")` : ""}) {
                ${inner}
            }
        `;
    });

    const sideCode = (field, tag) => {
        const sub = child(field, tag);
        if (!sub || !sub.children.length) return null;
        if (child(sub, "hidden") || child(sub, "ignored")) return null;
        const hide = attr(field, "hide");
        const body = js`
            $v.rowCellOpen("", ${lit(S.columnAlign(field))}, false);
            sri.pushContext();
            try {
                ${setCode(sub)}
                ${subWidgets(sub)}
            } finally {
                sri.popContext();
            }
            $v.rowCellClose(false);
        `;
        return `() => {\n${hide ? `if (ec.resource.condition(${lit(hide)}, "")) return;\n` : ""}${body}}`;
    };

    const dialogFieldCode = (field) => {
        const sub = child(field, "header-field");
        if (!sub || !sub.children.length || child(sub, "ignored")) return null;
        const isHidden = !!child(sub, "hidden");
        const style = attr(sub, "container-style");
        const when = child(sub, "visible-when");
        const body = isHidden ? subWidgets(sub) : js`
            $v.fieldBox(${when ? S.hoist(whenLit(when)) : "null"}, ${style ? noL10n(style) : '""'}, false${aiOffArg(field)});
            sri.pushContext();
            try {
                ${setCode(sub)}
                ${subWidgets(sub)}
            } finally {
                sri.popContext();
            }
            $v.fieldBoxClose();
        `;
        return `() => {\n${body}}`;
    };

    const summaryCode = (field) => {
        const header = child(field, "header-field");
        if (!header || !header.children.length || child(header, "hidden") || child(header, "ignored")) return "null";
        const hide = attr(field, "hide");
        return `() => { ${hide ? `if (${hide}) return "";` : ""} let $t = ""; sri.pushContext(); try { ${setCode(header)} ${header.children.filter((w) => w.name !== "set" && w.name !== "link").map((w) => `$t += $v.valueText(${wlit(w, true)});`).join(" ")} } finally { sri.popContext(); } return $t.trim(); }`;
    };

    const columnField = (field) => {
        const header = S.headerSub(field);
        const headerField = child(field, "header-field");
        const hide = attr(field, "hide");
        const orderBy = header && (attr(header, "show-order-by") === "true" || attr(header, "show-order-by") === "case-insensitive") ? attr(header, "show-order-by") : "";
        const find = sideCode(field, "header-field");
        const first = sideCode(field, "first-row-field");
        const second = sideCode(field, "second-row-field");
        const last = sideCode(field, "last-row-field");
        const summary = summaryCode(field);
        return js`
            {
                "name": ${lit(attr(field, "name"))},
                "align": ${lit(S.columnAlign(field))},
                "headerStyle": ${noL10n(headerField ? attr(headerField, "container-style") : "")},
                "orderBy": ${lit(orderBy)},
                "sub": ${attr(field, "aggregate") === "sub-list"},
                ${aiOff(field) ? '"aiOff": true,' : ""}
                ${Number(attr(field, "priority")) > 0 ? `"priority": ${Number(attr(field, "priority"))},` : ""}
                "input": ${S.takesInput(field)},
                "inputRows": ${JSON.stringify(["first", "second", "last"].filter((kind) => S.takesInput(field, kind + "-row-field")))},
                "submit": ${!!(header && child(header, "submit"))},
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

    // The views of a form-list for the runtime (viewsOpen): the view-board, view-calendar, view-tree and view-lanes elements, the key fields of each
    // (key-fields, else the fields whose widget is hidden, else the row-selection id-field) and of the peek-url, the cards' title, badge
    // and fields with the code of their cells, as the list writes them, and the titles of the board's group fields and the tree's roll-up
    // fields; the lanes' own title, badge and fields as step, the board's when it names none; null without a view element or a peek-url.
    const viewsConfig = (node, fields) => {
        const board = child(node, "view-board");
        const calendar = child(node, "view-calendar");
        const tree = child(node, "view-tree");
        const lanes = child(node, "view-lanes");
        if (!board && !calendar && !tree && !lanes && !attr(node, "peek-url")) return "null";
        const of = (el, name) => (el ? attr(el, name) : "");
        const names = (text) => String(text || "").split(",").map((name) => name.trim()).filter((name) => name);
        const byName = {};
        fields.forEach((field) => { byName[attr(field, "name")] = field; });
        const firstShown = fields.find((field) => !S.listFieldHiddenWidget(field));
        const titleName = of(board, "card-title-field") || of(calendar, "title-field") || (firstShown ? attr(firstShown, "name") : "");
        const cardNames = names(of(board, "card-fields")).length ? names(of(board, "card-fields")) : names(of(calendar, "card-fields"));
        const hiddenKeys = fields.filter((field) => { const dflt = child(field, "default-field"); return dflt && child(dflt, "hidden"); }).map((field) => attr(field, "name"));
        const selection = child(node, "row-selection");
        const keyFields = (el) => {
            if (!el) return [];
            const given = names(attr(el, "key-fields"));
            if (given.length) return given;
            if (hiddenKeys.length) return hiddenKeys;
            if (selection && attr(selection, "id-field")) return [attr(selection, "id-field")];
            return titleName ? [titleName] : [];
        };
        const cellOf = (name) => (byName[name] ? `() => {\nconst $m = 0;\n${cellCode(byName[name])}}` : "null");
        const labelOf = (name) => { const sub = byName[name] ? S.headerSub(byName[name]) : null; return sub ? `() => ${titleCode(sub)}` : `() => ec.l10n.localize(${lit(name)})`; };
        const part = (name) => `{"name": ${lit(name)}, "label": ${labelOf(name)}, "cell": ${cellOf(name)}}`;
        const label = (name) => `{"name": ${lit(name)}, "label": ${labelOf(name)}}`;
        const badge = of(board, "badge-field");
        const stepBadge = of(lanes, "badge-field") || badge;
        const stepNames = names(of(lanes, "card-fields")).length ? names(of(lanes, "card-fields")) : cardNames;
        const parts = (list) => list.filter((name) => byName[name]).map(part).join(",\n");
        const labelsCode = (el, what, name, kept) => (el && attr(el, name) ? `() => (${S.columnLabelsCode(attr(el, name), `${what} of form-list ${attr(node, "name")}`, name, kept)})` : "null");
        const groupNames = [of(board, "group-field")].concat(names(of(board, "group-fields"))).filter((name, index, all) => name && all.indexOf(name) === index);
        // move-condition: whether the view's transition is offered for this render; null when the view has none. column-labels: the
        // board's titles by column value (labels), null when not given
        const moveCode = (el, what) => (el && attr(el, "move-condition") ? `() => ${S.heldCode(attr(el, "move-condition"), `moves of the ${what} of form-list ${attr(node, "name")}`)}` : "null");
        return `{"board": ${board ? bareLit(board) : "null"}, "calendar": ${calendar ? bareLit(calendar) : "null"}, "tree": ${tree ? bareLit(tree) : "null"},
            "lanes": ${lanes ? bareLit(lanes) : "null"},
            "keys": {"board": ${JSON.stringify(keyFields(board))}, "calendar": ${JSON.stringify(keyFields(calendar))}, "tree": ${JSON.stringify(keyFields(tree))},
                "lanes": ${JSON.stringify(keyFields(lanes))}, "peek": ${JSON.stringify(keyFields(tree || board || calendar || lanes || node))}},
            "title": ${part(titleName)}, "badge": ${badge ? part(badge) : "null"},
            "fields": [${parts(cardNames)}],
            "step": ${lanes ? `{"title": ${part(of(lanes, "card-title-field") || titleName)}, "badge": ${stepBadge ? part(stepBadge) : "null"}, "fields": [${parts(stepNames)}]}` : "null"},
            "groups": [${groupNames.length > 1 ? groupNames.map(label).join(", ") : ""}],
            "rollups": [${names(of(tree, "rollup-fields")).map(label).join(", ")}],
            "moves": {"board": ${moveCode(board, "view-board")}, "tree": ${moveCode(tree, "view-tree")}, "lanes": ${moveCode(lanes, "view-lanes")}},
            "labels": ${labelsCode(board, "view-board", "column-labels", "columns")}, "laneLabels": ${labelsCode(lanes, "view-lanes", "lane-labels", "lanes")}}`;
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
        // The final row of a multi form holds the submit widget of every field, in the order of the form, whether or
        // not a form-list-column shows the field: a submit no column lists (AddShipment's "Add to Picklist") is still there.
        const hasSubmit = (field) => [...childrenNamed(field, "conditional-field"), child(field, "default-field")].some((sub) => sub && child(sub, "submit"));
        const finalCells = fields.filter(hasSubmit).map((field) => `($m) => {\n${cellCode(field)}}`);
        const selection = child(node, "row-selection");
        let rowSelection = "null";
        if (selection) {
            const actions = childrenNamed(selection, "action").map((action) => {
                const dialog = child(action, "dialog");
                const form = S.actionForm(action);
                const rendered = `{"dialog": ${dialog ? bareLit(dialog) : "null"}, "render": () => {\n${form ? form.source : ""}}}`;
                const condition = attr(action, "condition");
                return condition ? `(${S.heldCode(condition, `action of form-list ${attr(node, "name")}`)} ? ${rendered} : null)` : rendered;
            });
            const filtered = childrenNamed(selection, "action").some((action) => attr(action, "condition")) ? ".filter(Boolean)" : "";
            rowSelection = `{"idField": ${lit(attr(selection, "id-field"))}, "parameter": ${lit(attr(selection, "parameter"))}, "listMode": ${lit(attr(selection, "list-mode"))}, "actions": [${actions.join(",\n")}]${filtered}}`;
            // condition: checked each render; when it does not hold the list is written as one without row-selection
            if (attr(selection, "condition")) rowSelection = `(${S.heldCode(attr(selection, "condition"), `row-selection of form-list ${attr(node, "name")}`)} ? ${rowSelection} : null)`;
        }
        const cfg = js`
            {
                "views": ${viewsConfig(node, fields)},
                "bufferRows": ${S.bufferedListRows(fields)},
                "hasFirst": ${hasRow("first-row-field")},
                "hasSecond": ${hasRow("second-row-field")},
                "hasLast": ${hasRow("last-row-field")},
                "headerForm": ${fields.some((field) => { const sub = child(field, "header-field"); return sub && sub.children.length > 0; })},
                "rowSelection": ${rowSelection},
                "valueDescs": {
                    "r": ${valueDescs(fields, "r")},
                    "h": ${valueDescs(fields, "h")},
                    "first": ${valueDescs(fields, "first")},
                    "second": ${valueDescs(fields, "second")},
                    "last": ${valueDescs(fields, "last")}
                },
                "headerFields": [
                    ${fields.filter((field) => child(field, "header-field")).map((field) => {
                        const header = child(field, "header-field");
                        const orderBy = attr(header, "show-order-by");
                        const hide = attr(field, "hide");
                        return `{"name": ${lit(attr(field, "name"))}, "title": () => ${titleCode(header)},${hide ? ` "hide": () => (${raw(hide)}),` : ""}
                            "orderBy": ${lit(orderBy === "false" ? "" : orderBy)}, "dialogAction": ${!!child(header, "submit")}, "findField": ${S.headerFindField(field)}, "dialogField": ${dialogFieldCode(field) || "null"}}`;
                    }).join(",\n")}
                ],
                "allFields": [
                    ${fields.filter((field) => !S.listFieldHiddenWidget(field)).map((field) => `{"name": ${lit(attr(field, "name"))}, "title": () => ${titleCode(S.headerSub(field))}, "summary": ${summaryCode(field)}${attr(field, "hide") ? `, "hide": () => (${raw(attr(field, "hide"))})` : ""}}`).join(",\n")}
                ],
                "summaryFields": [
                    ${fields.map((field) => `{"name": ${lit(attr(field, "name"))}, "title": () => ${titleCode(S.headerSub(field))}, ${aiOff(field) ? '"aiOff": true, ' : ""}"summary": ${summaryCode(field)}}`).join(",\n")}
                ],
                "finalCells": [
                    ${finalCells.join(",\n")}
                ]
            }
        `.replace(/\n$/, "");
        // A field with only a hidden widget has no column, and its value goes in the fields-initial of the row.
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
                $v.formList($info, ${listLit(node)}, [
                    ${cols}
                ], ${cfg});
            }
            if (sri.doBoundaryComments()) sri.write(${lit(`<!-- END   form-list[@name=${attr(node, "name")}] -->\n`)});
        `;
    });

    const widget = (name, withChildren) => stmt((node) => widgetCall(name, node, withChildren));

    const nodeIdCode = (node) => (attr(node, "id") ? `$v.nodeId(${bareLit(node)})` : "null");

    const containerMacro = stmt((node, children) => {
        const type = attr(node, "type") || "div";
        const style = attr(node, "style");
        return js`
            sri.write("<" + ${lit(type)} + $v.A({id: ${nodeIdCode(node)}, class: ${style ? noL10n(style) : "null"}}) + ">");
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
        return S.conditionGuard(node, js`
            {
                const $type = ${noL10n(attr(node, "type") || "default")} || "default";
                sri.write("<m-container-box" + $v.A({id: ${nodeIdCode(node)}, type: $type, title: ${title ? `ec.resource.expand(${lit(title)}, "")` : "null"},
                    ":initial-open": ${noL10n(attr(node, "initial") || "")} === "closed" ? "false" : null, "memory-key": ${attr(node, "id") ? "$v.screenKey()" : "null"}}) + ">");
            }
            ${header ? `sri.write("<template v-slot:header>");\n${header.source}sri.write("</template>");` : ""}
            ${toolbar ? `sri.write("<template v-slot:toolbar>");\n${toolbar.source}sri.write("</template>");` : ""}
            ${body ? `sri.write(${lit(`<m-box-body${attr(body, "height") ? ` height="${attr(body, "height")}"` : ""}>`)});\n${body.source}sri.write("</m-box-body>");` : ""}
            ${nopad ? nopad.source : ""}
            sri.write("</m-container-box>\\n");
        `);
    });

    // A container-row writes its children in order: each row-col its column, and a section or section-iterate the row-col
    // elements of its widgets (a column per entry). m-row-gutter cancels the columns' q-px-xs on the outside (the Quasar
    // gutter pattern; this build's q-gutter-x-* rules are left-only, so the row margin is the one rule in the style sheet),
    // keeping the boxes in the columns flush with the full-width boxes above and below.
    const containerRowMacro = stmt((node, children) => js`
        $v.rowOpen("row m-row-gutter", ${lit(attr(node, "style"))}${attr(node, "id") ? ", " + bareLit(node) : ""});
        ${children}
        sri.write("</div>\\n");
    `);
    const rowColMacro = stmt((node, children) => js`
        $v.colOpen(${bareLit(node)}, false);
        ${children}
        sri.write("</div>");
    `);

    // A dashboard: its children in a responsive grid (m-dashboard: CSS grid columns of at least min-width px, as many as fit),
    // each in a cell of its own; a cell whose child wrote nothing is hidden by the style sheet. The cell of a section-iterate
    // is m-dashboard-each, which the style sheet takes out of the grid (display: contents), so each row's widget is a cell.
    const reportWidget = stmt((node) => {
        const tag = node.name === "report-panel" ? "m-report-panel" : "m-dashboard";
        // A report-embed the viewer may not see has no props, and writes nothing.
        const body = `{ const $reportProps = ${S.reportPropsExpr(node)};\nif ($reportProps) sri.write("<${tag}" + $v.A({id:${nodeIdCode(node)}, "v-bind":JSON.stringify($reportProps)}) + "></${tag}>");\n}\n`;
        return attr(node, "condition") ? `if (${attr(node, "condition")}) {\n${body}}\n` : body;
    });

    // map-view (plans/archive/Maps.md §3.2): an m-map with its configuration (ScreenSupport's mapViewExpr, checked: WGS84, longitude first)
    // as the value of a bound attribute, JSON, never template text, so nothing in a label is compiled; the effective
    // configuration's transition as config-url, the height and the class. Nothing for a false condition.
    const mapViewWidget = stmt((node) => {
        const transition = attr(node, "config-transition");
        const url = transition ? `((u) => (u.getDisableLink() ? null : u.path))(sri.makeUrlByType(${lit(transition)}, "transition", ${bareLit(node)}, "true"))` : "null";
        const style = attr(node, "style");
        const body = `{ const $map = ${S.mapViewExpr(node, false)};\nsri.write("<m-map" + $v.A({id: ${nodeIdCode(node)}, ":config": $v.js($map.config), ` +
            `"config-url": ${url}, height: $map.height, class: ${style ? noL10n(style) : "null"}}) + "></m-map>\\n");\n}\n`;
        return attr(node, "condition") ? `if (${attr(node, "condition")}) {\n${body}}\n` : body;
    });

    const dashboardMacro = stmt((node) => {
        const minWidth = parseInt(attr(node, "min-width") || "", 10);
        const gridStyle = minWidth > 0 ? `--m-dashboard-min:${minWidth}px` : "";
        const style = attr(node, "style");
        return js`
            // q-mx-sm: the 8px sides that keep the cards flush with the boxes (which carry q-ma-sm)
            sri.write("<div" + $v.A({id: ${nodeIdCode(node)}, class: $v.cls("m-dashboard", "q-mx-sm", ${style ? noL10n(style) : "null"}), style: ${gridStyle ? lit(gridStyle) : "null"}}) + ">");
            ${node.children.map((kid) => js`
                sri.write(${lit(`<div class="m-dashboard-item${kid.name === "section-iterate" ? " m-dashboard-each" : ""}">`)});
                ${kid.source || ""}
                sri.write("</div>");
            `).join("")}
            sri.write("</div>\\n");
        `;
    });

    const containerSplitMacro = stmt((node) => {
        const part = (name) => { const kid = child(node, name); return kid ? kid.source || "" : ""; };
        return js`
            $v.splitOpen(${bareLit(node)});
            sri.write("<template v-slot:side>");
            ${part("split-side")}
            sri.write("</template><template v-slot:main>");
            ${part("split-main")}
            sri.write("</template></m-container-split>\\n");
        `;
    });

    const containerPanelMacro = stmt((node) => {
        const part = (name) => { const kid = child(node, name); return kid ? kid.source : ""; };
        const id = attr(node, "id");
        const sized = (name, cls) => {
            const kid = child(node, name);
            return kid ? `sri.write(${lit(`<div class="${cls}" style="width:${attr(kid, "size") || "180"}px;">`)});\n${kid.source}sri.write("</div>");\n` : "";
        };
        const centerClass = child(node, "panel-left") ? (child(node, "panel-right") ? "container-panel-center-both" : "container-panel-center-left") :
            (child(node, "panel-right") ? "container-panel-center-right" : "container-panel-center-only");
        return js`
            sri.write("<div" + $v.A({id: ${nodeIdCode(node)}, class: "container-panel-outer"}) + ">");
            ${child(node, "panel-header") ? `sri.write("<div class=\\"container-panel-header\\">");\n${part("panel-header")}sri.write("</div>");` : ""}
            sri.write("<div class=\\"container-panel-middle\\">");
            ${sized("panel-left", "container-panel-left")}
            sri.write("<div class=\\"${centerClass}\\">");
            ${part("panel-center")}
            sri.write("</div>");
            ${sized("panel-right", "container-panel-right")}
            sri.write("</div>");
            ${child(node, "panel-footer") ? `sri.write("<div class=\\"container-panel-footer\\">");\n${part("panel-footer")}sri.write("</div>");` : ""}
            sri.write("</div>\\n");
        `;
    });

    const containerDialogMacro = stmt((node, children) => js`
        if ($v.containerDialog(${bareLit(node)})) {
            ${children}
            $v.containerDialogEnd();
        }
    `);

    // A button-menu item does not use v-close-popup: that closes an enclosing dialog as well as the menu. An item is a plain
    // row around its own button or link, the one entry of the action (ACC-UI-041): a clickable row was a second button of
    // the same name that Enter did nothing on. The menu's content class, m-button-menu, gives it the keyboard of a menu
    // (qvt.onButtonMenuKeydown: ArrowDown and ArrowUp move between the items' controls). A section, loop or include among
    // them has no row of its own: each widget it writes has one (menuSection), so one that writes nothing leaves none.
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
                    // the menu's name for assistive technology: its text (Quasar names a slot-labelled dropdown "Expand")
                    const $name = String($text || ${attr(node, "tooltip") ? `ec.resource.expand(${lit(attr(node, "tooltip"))}, "")` : '""'} || ec.l10n.localize("Menu"));
                    if (${lit(attr(node, "encode"))} !== "false" || sri.isOverlaid()) $text = $v.t($text);
                    let $icon = ${attr(node, "icon") ? noL10n(attr(node, "icon")) : '""'};
                    if (!$icon && $text) $icon = sri.getThemeIconClass($text) || "";
                    const $badge = ec.resource.expand(${lit(attr(node, "badge"))}, "");
                    sri.write("<q-btn-dropdown" + $v.A(Object.assign({dense: true, unelevated: true, "no-caps": true, "toggle-aria-label": $name, "content-class": "m-button-menu"}, $v.btnKind(${attr(node, "btn-type") ? noL10n(attr(node, "btn-type")) : "null"}, ${attr(node, "style") ? noL10n(attr(node, "style")) : "null"}))) + "><template v-slot:label>" +
                        ${attr(node, "tooltip") ? `$v.tooltipTag(ec.resource.expand(${lit(attr(node, "tooltip"))}, "")) + ` : ""}
                        ($icon ? $v.iconTag($icon, !!$text) : ""));
                    // as Java: the image child in the place of the text
                    ${image ? image.source : "sri.write($text);"}
                    sri.write(($badge ? "<q-badge class=\\"on-right\\" transparent>" + $v.t($badge) + "</q-badge>" : "") + "</template><q-list>");
                    ${linkItems.map((kid) => S.menuSectionNames.includes(kid.name) ? `$v.menuSection(() => {\n${kid.source}});\n` : condGuard(attr(kid, "condition"), `sri.write("<q-item class=\\"m-button-menu-item\\"><q-item-section>");\n${kid.source}sri.write("</q-item-section></q-item>");\n`)).join("")}
                    sri.write("</q-list></q-btn-dropdown>\\n");
                }
            }
        `);
    });

    const linkMacro = stmt((node) => {
        const inField = node.parent && node.parent.name.endsWith("-field");
        return `$v.link(${wlit(node, true)}, ${inField});\n`;
    });
    // A nav-card: the card, then its child links in its default slot.
    const navCardMacro = stmt((node, children) => js`
        if ($v.navCardOpen(${wlit(node, false)})) {
            ${children}
            $v.navCardClose();
        }
    `);

    const submitMacro = stmt((node) => `$v.submit(${wlit(node, true)});\n`);
    const resetMacro = stmt((node) => `$v.reset_(${wlit(node, false)});\n`);

    const sectionIterateMacro = stmt((node) => {
        const name = attr(node, "name");
        const code = aiOffWrap(node, "section", `sri.renderSection(${lit(name)});\n`);
        const paginate = S.attrFlag(node, "paginate", false);
        if (paginate === "false") return code;
        const bar = `$v.sectionPaginate(${lit(attr(node, "list"))});\n`;
        return (paginate === "true" ? bar : `if (${paginate}) ${bar}`) + code;
    });
    const sectionMacro = stmt((node) => aiOffWrap(node, "section", `sri.renderSection(${lit(attr(node, "name"))});`));

    const sectionIncludeMacro = stmt((node) => js`
        {
            const $included = sri.getSectionIncludedNode(${bareLit(node)});
            if (String(ec.resource.expandNoL10n($included.attrs.paginate || "")) === "true") $v.sectionPaginate($included.attrs.list);
            sri.renderSectionInclude(${bareLit(node)});
        }
    `);

    const tableOfFormNoops = noops(S.allElements);

    const macros = Object.assign({}, tableOfFormNoops, S.anyMacros(MODE), {
        "screen": stmt((node, children) => aiOffWrap(node, "screen", children)),
        "widgets": widgetsMacro("widgets"),
        "fail-widgets": widgetsMacro("fail-widgets"),
        "dynamic-form": stmt((node, children) => children),
        "subscreens-menu": widget("subscreensTabs", false),
        "subscreens-panel": widget("subscreensPanel", false),
        "subscreens-active": stmt(() => `sri.write("<m-subscreens-active></m-subscreens-active>");\n`),
        "section": sectionMacro,
        "section-iterate": sectionIterateMacro,
        "section-include": sectionIncludeMacro,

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
        "context": stmt((node) => `$v.screenContext(${wlit(node, false)}, ${attr(node, "state") ? `(${attr(node, "state")})` : "null"});\n`),
        "report-panel": reportWidget,
        "report-dashboard": reportWidget,
        "map-view": mapViewWidget,
        "report-embed": reportWidget,
        "dashboard": dashboardMacro,
        "number-card": widget("numberCard", false),
        "nav-card": navCardMacro,
        // status-chip: the chip's text and color worked out here, the q-chip written by the runtime (a buffered row's writer)
        "status-chip": stmt((node) => S.statusChipCode(node, `$v.statusChip(${wlit(node, false)}, $chip);`)),
        "chatter": widget("chatter", false),
        "record-files": widget("recordFiles", false),
        "html-view": widget("htmlView", false),
        "markdown-view": widget("markdownView", false),
        "code-view": widget("codeView", false),
        // status-bar: the node and its labels' code, run when the bar has a status
        "status-bar": stmt((node) => `$v.statusBar(${wlit(node, true)}, ${attr(node, "labels") ? `() => (${S.statusLabelsCode(node)})` : "null"});\n`),

        "form-single": formSingleMacro,
        "form-list": formListMacro,
        "field": stmt((node, children) => children),
        "conditional-field": stmt((node, children) => children),
        "default-field": stmt((node, children) => children),
        "header-field": stmt((node, children) => children),
        "first-row-field": stmt((node, children) => children),
        "second-row-field": stmt((node, children) => children),
        "last-row-field": stmt((node, children) => children),
        "row-selection": stmt(() => ""),
        "action": stmt((node, children) => children),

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

    // button-menu hands the macros of its items to its own macro. The row-selection actions are forms whose code
    // the form-list macro places inside its menu, so they are generated.
    const opaque = S.opaqueElements.filter((name) => !["button-menu", "row-selection", "action"].includes(name));

    return { macros, opaque, prelude, epilogue, runtime };
})
