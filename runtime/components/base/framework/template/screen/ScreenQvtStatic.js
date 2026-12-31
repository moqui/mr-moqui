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

// The qvt render mode when the screen is server-static (plans/QvtServerStatic.md): a Vue template that holds no request
// data. It is the transcription of the screen. An expression is not evaluated here: it is written into the template and
// the browser evaluates it against the scope chain, which is the screen package, the map of a form-single, the entry of a
// section-iterate and the row of a form-list. The generated units run once when the template is cached, with no actions,
// and the text they write is compiled by the server into a render function.
//
// What the template does with the scope chain:
//  - a bare name in an expression is a name of the chain (the compiler writes _ctx.name, and an m-scope or the row slot of
//    an m-static-form-list declares its own _ctx, so the innermost scope wins as the context stack does on the server);
//  - ec is the restricted browser host (docs/ui/Qvt-Client.md): localize, format, formatCurrency, formatCurrencyNoSymbol, a snapshot
//    of the user, and resource.expand, which takes the table of the expressions of its text so no eval is needed;
//  - $scope is the chain itself, for a name that is not an identifier, and $mq holds the few helpers the template calls.
//
// Differences from ScreenQvt.js (the server-merged module):
//  - nothing is expanded or evaluated: conditions are v-if, section-iterate is v-for, text is v-text of a localized call;
//  - a form starts from fields-initial expressions over the scope and a form-list rows come from /actions/{form};
//  - display-entity, entity-options, list-options and dynamic-options (without server-search) read keys the package
//    holds: name_display, and mqOpt_{form}_{field}_{sub}_{widget} for the options of a widget;
//  - a link that the user may not use is still written (the server refuses the request), and no icon comes from the theme;
//  - include-screen is written inline. A form-list writes the find dialog, saved finds, the exports, a multi form, the column picker,
//    row-selection, the first/second/last rows, aggregated sub-rows, the board, calendar and lanes views (a card or lane slot over the row's scope),
//    the tree view (a tree slot over the row's scope) and the peek pane; their data comes with the form request.
(function (T, S) {
    "use strict";

    const { attr, jsString, child, childrenNamed, stmt, noops } = T;

    const MODE = "qvt";
    const lit = jsString;

    // A visible-when or require-when as a literal, with the visible-when of the field that it names as its child, and so on: a hidden field
    // counts as empty for the rules that name it (docs/ui/Db-Forms.md); as ScreenQvt.js has it. Of a field with several sub-nodes only where each that shows something has one.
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
    const parentChain = (node) => {
        if (!node.parent) return "";
        const parts = [`"name":${lit(node.parent.name)}`, `"attrs":${JSON.stringify(node.parent.attrs || {})}`];
        const up = parentChain(node.parent);
        if (up) parts.push(up);
        return `"parent":{${parts.join(",")}}`;
    };
    // Whether the element is below a field, whose name and form the runtime reads through the chain of parents.
    const inField = (node) => {
        let up = node.parent;
        for (let depth = 0; up && depth < 6; depth++) {
            if (up.name === "field") return true;
            up = up.parent;
        }
        return false;
    };
    // The element with its subtree, and for a widget of a field the chain of parents (attributes only).
    const wlit = (node, withChildren) => {
        const parts = [`"name":${lit(node.name)}`, `"attrs":${JSON.stringify(node.attrs || {})}`];
        if (node.text) parts.push(`"text":${lit(node.text)}`);
        if (withChildren !== false && node.children.length) parts.push(`"children":[${node.children.map(childLit).join(",")}]`);
        const up = inField(node) ? parentChain(node) : "";
        if (up) parts.push(up);
        return `{${parts.join(",")}}`;
    };

    // The runtime. Its source is run once for each script engine, and every unit reads it as $s. $F is the form defaults in
    // force (S.formDefaults), given as source.
    const runtimeFunction = function (renderModes, statusChipFn, $F) {
        "use strict";

        const ENT = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
        // The patterns are made once: a regular expression literal in the function is a new object at each call. A string
        // value is not converted again.
        const ESC_ANY = /[&<>"]/, ESC_ALL = /[&<>"]/g, NL_ANY = /\n/, NL_ALL = /\n/g;
        const escChar = (ch) => ENT[ch];
        const e = (value) => {
            if (value === null || value === undefined) return "";
            const text = typeof value === "string" ? value : String(value);
            return ESC_ANY.test(text) ? text.replace(ESC_ALL, escChar) : text;
        };
        // Attributes: a key starting with ":" holds an expression, any other key holds text. null, undefined and false leave it out.
        const A = (map) => {
            let out = "";
            for (const key of Object.keys(map)) {
                const value = map[key];
                if (value === null || value === undefined || value === false) continue;
                out += value === true ? " " + key : " " + key + '="' + e(value) + '"';
            }
            return out;
        };
        const cls = (...parts) => parts.filter((part) => part).join(" ") || null;
        const w = (text) => sri.write(text);
        const at = (n, key) => {
            const value = n && n.attrs ? n.attrs[key] : null;
            return value === null || value === undefined ? "" : String(value);
        };
        const kids = (n, name) => (n.children || []).filter((kid) => kid.name === name);
        const first = (n, name) => kids(n, name)[0] || null;
        const sq = (text) => "'" + String(text).replace(/[\\'\n\r\u2028\u2029]/g, (ch) => ({ "\\": "\\\\", "'": "\\'", "\n": "\\n", "\r": "\\r", "\u2028": "\\u2028", "\u2029": "\\u2029" })[ch]) + "'";
        const js_ = (value) => {
            if (value === null || value === undefined) return "null";
            if (typeof value === "string") return sq(value);
            if (typeof value === "number" || typeof value === "boolean") return String(value);
            if (Array.isArray(value)) return "[" + value.map(js_).join(",") + "]";
            return "{" + Object.keys(value).map((key) => sq(key) + ":" + js_(value[key])).join(",") + "}";
        };
        const quasarColor = (color) => (color === "success" ? "positive" : color === "danger" ? "negative" : color === "default" ? "" : color || "");
        // An icon attribute, as ScreenQvt.js writes it: a class list (a space, or a Font Awesome prefix) on an i element, else an icon name
        // on a q-icon. left adds the on-left margin before a text.
        const iconIsClass = (name) => /\s/.test(name) || /^fa[\s-]/.test(name);
        const iconTag = (name, left) => (iconIsClass(name) ?
            '<i class="' + e(cls(name, "q-icon", left ? "on-left" : null)) + '"></i>' :
            '<q-icon name="' + e(name) + '" size="sm"' + (left ? ' class="on-left"' : "") + "></q-icon>");
        const icon = (name, text) => (name ? iconTag(name, text) + " " : "");
        // The column classes of a field-row cell, as ScreenQvt.js writes them.
        const fieldRowCellClass = (count) => "col-xs-12 col-sm-" + (count <= 2 ? 6 : count === 3 ? 4 : 3);
        const blank = (text) => text === null || text === undefined || text === "";
        const IDENT = /^[A-Za-z_$][A-Za-z0-9_$]*$/;
        const scopeRef = (name) => "$scope[" + sq(name) + "]";

        // ---- expressions ----

        // An expression the template will evaluate. The host parses it and reports what a browser cannot do. The text is
        // written in parentheses so it is one operand wherever it lands. The render mode is known here, so a part for the
        // terminal or for print, which a screen includes from a shared file, does not keep the screen from being static.
        const X = (expr, n, attrName) => {
            const text = String(expr).trim().replace(/\bsri\.getRenderMode\(\)/g, "'qvt'");
            sri.staticCheck(JSON.stringify([{ expr: text, element: n ? n.name : "", attr: attrName || "" }]));
            return "(" + text + ")";
        };

        // A condition that turns a part off (row-selection condition, a view's move-condition): an expression of true when it holds, and
        // false when it fails to evaluate, so the part is left out.
        const held = (expr, n, attrName) => "(() => { try { return !!" + X(expr, n, attrName) + "; } catch { return false; } })()";

        // The ${...} parts of a text: [{text}, {expr}].
        const split = (text) => {
            const out = [];
            let literal = "";
            let i = 0;
            while (i < text.length) {
                if (text.charAt(i) === "$" && text.charAt(i + 1) === "{") {
                    const end = renderModes.exprEnd(text, i + 2);
                    if (end >= 0) {
                        if (literal) out.push({ text: literal });
                        literal = "";
                        out.push({ expr: text.slice(i + 2, end) });
                        i = end + 1;
                        continue;
                    }
                }
                literal += text.charAt(i);
                i++;
            }
            if (literal) out.push({ text: literal });
            return out;
        };
        const isDynamic = (text) => text.indexOf("${") >= 0;

        // An expression of a text whose element has text-map: Java expands the text with the map's entries over the context, so a name or a path
        // that starts at a key of the map reads the map. Any other expression reads the scope. The map expression is evaluated on each read.
        const PATH = /^([A-Za-z_$][A-Za-z0-9_$]*)((?:\.[A-Za-z_$][A-Za-z0-9_$]*)*)$/;
        const textMapped = (key, n, attrName, shown) => {
            const map = attrName === "text" && n && n.attrs ? n.attrs["text-map"] : "";
            const found = map ? PATH.exec(key) : null;
            // the words a localized text shows in an expression are localized each on their own, as the server does
            if (!found) return X(shown ? sri.staticShownWords(key, shown) : key, n, attrName);
            const mapExpr = X(map, n, "text-map");
            const rest = found[2] ? found[2].split(".").slice(1).map((part) => "?." + part).join("") : "";
            return "($mq.inMap(" + mapExpr + "," + sq(found[1]) + ")?$mq.inMap(" + mapExpr + "," + sq(found[1]) + ",true)" + rest + ":" + X(key, n, attrName) + ")";
        };
        // A string expression for a text with ${} in it. localize says whether the pattern is localized first, as
        // ec.resource.expand does. The table maps each expression text to a function over the scope, so the browser never
        // compiles code, and a localized pattern can use the expressions the original has.
        // A text with no ${} whose localization has them (a LocalizedMessage template such as ProductNameTemplate, "${pseudoId||
        // productId}: ${productName||name||''}") is expanded as such, its table made of the localized pattern's expressions (in
        // the locale the template is built in), so each row shows its own values; ec.l10n.localize alone left the ${} as text.
        const localizedPattern = (text) => {
            try { return typeof ec !== "undefined" && ec && ec.l10n ? String(ec.l10n.localize(text) || "") : text; } catch (err) { return text; }
        };
        const exp = (text, n, attrName, localize) => {
            let pattern = text;
            if (!isDynamic(text)) {
                if (!localize) return sq(text);
                pattern = localizedPattern(text);
                if (!isDynamic(pattern)) return "ec.l10n.localize(" + sq(text) + ")";
            }
            const seen = {};
            const entries = [];
            split(pattern).forEach((part) => {
                if (part.expr === undefined) return;
                const key = part.expr.trim();
                if (seen[key]) return;
                seen[key] = true;
                entries.push(sq(key) + ":()=>" + textMapped(key, n, attrName, localize ? pattern : null));
            });
            return "ec.resource." + (localize ? "expand" : "expandNoL10n") + "(" + sq(text) + ",{" + entries.join(",") + "})";
        };
        // Set an attribute from a text: plain when it holds no ${}, else bound.
        const textAttr = (map, key, text, n, localize) => {
            if (blank(text)) return;
            if (isDynamic(text)) map[":" + key] = exp(text, n, key, localize);
            else if (localize) map[":" + key] = exp(text, n, key, true);
            else map[key] = text;
        };
        // A text with no ${} stays as it is (a class, an id), a dynamic one is bound without localization.
        const plainAttr = (map, key, text, n) => {
            if (blank(text)) return;
            if (isDynamic(text)) map[":" + key] = exp(text, n, key, false);
            else map[key] = text;
        };
        // A widget's style as [the static class, the bound :class]: a style that is an expression (${offered ? 'a' : 'b'}) is bound
        // over the scope, beside the widget's own classes (Vue merges class and :class), never written as class text.
        const styleOf = (n) => {
            const style = at(n, "style") || null;
            return style && isDynamic(style) ? [null, exp(style, n, "style", false)] : [style, null];
        };
        // A boolean attribute every renderer expands (Big-Reviews1 4.5, Framework B1-1): [the literal, or null when it holds
        // ${}, and the browser expression of it]. With dflt false it holds for "true", with dflt true unless "false".
        const flagOf = (n, key, dflt) => {
            const text = at(n, key);
            if (!isDynamic(text)) {
                const value = text ? (dflt ? text !== "false" : text === "true") : !!dflt;
                return [value, String(value)];
            }
            return [null, "(" + exp(text, n, key, false) + (dflt ? "!=='false')" : "==='true')")];
        };
        // A color-context attribute (a button's or a dialog's type), bound when it holds ${}: the attributes for its color.
        const colorOf = (n, key) => {
            const text = at(n, key);
            return isDynamic(text) ? { ":color": "$mq.color(" + exp(text, n, key, false) + ")" } : { color: quasarColor(text || "primary") || null };
        };
        // The value of a Moqui expression attribute, or null when it is empty.
        const expAttr = (n, key) => (at(n, key) ? X(at(n, key), n, key) : null);

        // The text of an element as a v-text bound to a localized expansion.
        const textOf = (n, key) => exp(at(n, key || "text"), n, key || "text", true);

        const note = (kind, n, detail) => sri.staticNote(kind, n ? n.name : "", detail || "");

        // ---- scope helpers in the template ----

        // The parameters of a link or lookup as an object expression: its parameter elements and the extra entries (expressions by name).
        const paramsOf = (n, extra) => {
            const params = [];
            kids(n, "parameter").forEach((p) => {
                const name = at(p, "name");
                let value;
                if (at(p, "value")) value = exp(at(p, "value"), p, "value", true);
                else value = at(p, "from") ? X(at(p, "from"), p, "from") : scopeRef(name);
                params.push(sq(name) + ":" + value);
            });
            Object.keys(extra || {}).forEach((key) => params.push(sq(key) + ":" + extra[key]));
            return "{" + params.join(",") + "}";
        };
        const mapOf = (n) => (at(n, "parameter-map") ? X(at(n, "parameter-map"), n, "parameter-map") : "null");
        // The parameters a link's target gives it (sri.staticUrl's parameters), as an object expression, or null when there
        // are none. The server render reads the same ones for a link (UrlInstance.getParameterMap).
        const targetOf = (n, target) => {
            if (!target || !target.length) return null;
            return "{" + target.map((p) => {
                let value;
                if (p.literal !== undefined) value = sq(p.literal);
                else if (p.from) value = X(p.from, n, "url");
                else if (p.value) value = exp(p.value, n, "url", true);
                else value = scopeRef(p.name);
                return sq(p.name) + ":" + value;
            }).join(",") + "}";
        };
        // The parameters with the map of parameter-map, as one object. The target's parameters come first, and only those
        // with a value, as the server writes them.
        const allParams = (n, extra, target) => {
            const given = targetOf(n, target);
            const pass = passThroughOf(n);
            return "$mq.merge(" + (given ? "$mq.given(" + given + ")," : "") + mapOf(n) + "," + paramsOf(n, extra) + (pass ? "," + pass : "") + ")";
        };
        // A path with the query string the parameters make. The query leaves out a parameter with no value.
        // $mq.url lets the parameter object win over the map, so pass-through is merged into the parameters.
        const urlOf = (n, path, extra, target) => {
            const given = targetOf(n, target);
            const map = given ? "$mq.merge(" + given + "," + mapOf(n) + ")" : mapOf(n);
            return "$mq.url(" + sq(path) + "," + linkParams(n, extra) + "," + map + ")";
        };
        // The screen package's pass-through map, when this element asks for it. Later maps win in $mq.merge.
        const passThroughOf = (n) => (at(n, "pass-through-parameters") === "true" ? "(" + scopeRef("mqPassThrough") + "||{})" : null);
        const linkParams = (n, extra) => {
            const own = paramsOf(n, extra);
            const pass = passThroughOf(n);
            return pass ? "$mq.merge(" + own + "," + pass + ")" : own;
        };
        // One parameter as an expression: its value, else its from, else the name on the scope.
        const paramExpr = (p) => {
            const name = at(p, "name");
            if (at(p, "value")) return exp(at(p, "value"), p, "value", true);
            return at(p, "from") ? X(at(p, "from"), p, "from") : scopeRef(name);
        };
        // The form's hidden-parameters as an object expression, or null. Read while the template is written, not from the render context.
        const hiddenEntries = (n) => {
            const holder = first(n, "hidden-parameters");
            if (!holder) return null;
            const params = [];
            kids(holder, "parameter").forEach((p) => {
                const name = at(p, "name");
                if (name) params.push(sq(name) + ":" + paramExpr(p));
            });
            return params.length ? "{" + params.join(",") + "}" : null;
        };
        // Later objects win, so field values and the form's own names override hidden parameters, which override pass-through.
        const layeredInitial = (parts) => {
            const present = parts.filter((part) => part);
            if (present.length <= 1) return present[0] || "{}";
            return "$mq.merge(" + present.join(",") + ")";
        };

        // Inline URL parameters precede the element's own parameters, as in makeUrlByType.
        const withInline = (found, target, alias) => {
            const literals = Object.assign({}, alias && found ? found.screenInlineParameters : {}, found && found.inlineParameters || {});
            return (target || []).filter((p) => !Object.prototype.hasOwnProperty.call(literals, p.name)).concat(Object.keys(literals).map((name) => ({name, literal:literals[name]})));
        };

        // ---- state of the form being written ----

        const st = {};
        const saved = [];
        const reset = () => {
            Object.assign(st, { formName: "", fieldForm: "", owner: "", inForm: false, inRow: false, inCard: false, inList: false, listName: "", multi: false, accordion: "", accIndex: 0, accActive: "", selectedForm: false, textLinks: false });
            saved.length = 0;
        };
        reset();
        const push = () => { saved.push(Object.assign({}, st)); };
        const pop = () => { const old = saved.pop(); if (old) Object.assign(st, old); };

        // A unit inside another (a section in a form-list cell, an included screen) starts from the state of the one around it, so
        // its links are the list's in-cell links with the row's ids, and gives that state back when it ends, so the rows after it
        // render as before. The outermost unit ($depth 0) starts afresh.
        const units = [];
        // the outermost unit of a render ($depth 0) starts afresh and gives back the state of a render it ran inside
        const enter = (depth) => {
            units.push({ st: Object.assign({}, st), saved: saved.slice() });
            if (!depth) reset();
        };
        const leave = (depth) => {
            const outer = units.pop();
            if (!outer) return;
            Object.keys(st).forEach((key) => { delete st[key]; });
            Object.assign(st, outer.st);
            saved.length = 0;
            outer.saved.forEach((item) => saved.push(item));
        };

        const fieldOf = (n) => n.parent.parent;
        const fname = (n) => at(fieldOf(n), "name");
        const formOf = (n) => fieldOf(n).parent;
        const rowSuffix = () => (st.inRow ? "+'_'+rowIndex" : "");
        // The id of a widget: static in a form-single, a bound id with the row number in a list.
        const idAttrs = (n, suffix) => {
            const base = (st.fieldForm || at(formOf(n), "name")) + "_" + fname(n) + (suffix || "");
            return st.inRow ? { ":id": sq(base) + "+'_'+rowIndex" } : { id: base };
        };
        const nameOf = (n) => fname(n);
        const owner = () => st.owner || null;
        const tipOf = (n, out) => { if (at(n.parent, "tooltip")) textAttr(out, "tooltip", at(n.parent, "tooltip"), n.parent, true); };
        const titleExpr = (sub) => {
            let holder = sub;
            if (sub.name === "header-field" && sub.parent) {
                const header = first(sub.parent, "header-field");
                const dflt = first(sub.parent, "default-field");
                if (header && at(header, "title")) holder = header;
                else if (dflt && at(dflt, "title")) holder = dflt;
            }
            if (at(holder, "title")) return exp(at(holder, "title"), holder, "title", true);
            const name = holder.parent ? at(holder.parent, "name") : "";
            return "ec.l10n.localize(" + sq(name.split(/(?=[A-Z])/).map((word) => (word.charAt(0).toUpperCase() + word.slice(1)).replace("Id", "ID")).join(" ")) + ")";
        };
        const labelAttr = (n, out) => { out[":label"] = titleExpr(n.parent); };

        // How a field binds. In a form the model is formProps.fields.name; outside one the value is given as model-value.
        const fieldRef = (name) => (IDENT.test(name) ? "formProps.fields." + name : "formProps.fields[" + sq(name) + "]");

        // The value of a field: its from expression, else the name in the scope chain (the map of the form, then the screen), else the default.
        const baseValue = (field, defaultValue) => {
            const from = at(field, "from") || at(field, "entry-name");
            const base = from ? X(from, field, "from") : scopeRef(at(field, "name"));
            if (defaultValue) return "$mq.dflt(" + base + "," + exp(defaultValue, field, "default-value", false) + ")";
            return base;
        };
        const bindAttrs = (n, field, value) => {
            const name = at(field, "name");
            return st.inForm ? { "v-model": fieldRef(name), ":fields": "formProps.fields" } : { ":model-value": value };
        };
        const bindOnly = (n, field, value) => {
            const name = at(field, "name");
            return st.inForm ? { "v-model": fieldRef(name) } : { ":model-value": value };
        };

        // Rules the field's validation hints give.
        // The element and its parents for a host call. Parents are linked back from their children here, so the host is given a copy without the cycle.
        const hostLit = (node) => {
            const out = { name: node.name, attrs: node.attrs || {} };
            if (node.parent) out.parent = hostLit(node.parent);
            return out;
        };
        const validation = (sub) => (at(sub, "validate-service") || at(sub, "validate-entity") ? sri.getFieldValidation(hostLit(sub)) : { classes: "" });
        const validate = (sub) => {
            const v = validation(sub);
            const has = (name) => v.classes.indexOf(name) >= 0;
            return { required: has("required") || at(sub, "required") === "true", email: has("email"), url: has("url"), number: has("number"), digits: has("digits"), v };
        };
        // The host's rules, as ScreenQvt.js rulesOf writes them. The message is already localized. A class-derived
        // number or digits rule would be a second check of the same field, so those are not added here.
        const ruleList = (n, _check) => {
            const rules = [];
            if (at(n, "rules")) rules.push(at(n, "rules"));
            const sub = n.parent;
            const js = at(sub, "validate-service") || at(sub, "validate-entity") ? sri.getFieldValidationJsRules(hostLit(sub), n.name === "text-line" && at(n, "input-type") === "number") : [];
            (js || []).forEach((rule) => { if (rule.expr !== "!!value") rules.push("value => (" + rule.expr + ") || " + sq(rule.message)); });
            return rules.length ? "[" + rules.join(",") + "]" : null;
        };
        const quasarMask = (mask) => mask.replace(/9/g, "#").replace(/a/g, "S").replace(/\*/g, "N");

        // The options a widget takes from the package, by the key the host reserves for it, else the option elements it holds.
        const optionKey = (n) => {
            const sub = n.parent;
            const field = sub.parent;
            const subIndex = field.children.indexOf(sub);
            return "mqOpt_" + at(field.parent, "name") + "_" + at(field, "name") + "_" + subIndex + "_" + sub.children.indexOf(n);
        };
        const hasLookup = (n) => kids(n, "entity-options").length > 0 || kids(n, "list-options").length > 0 || (first(n, "dynamic-options") && !$F.serverSearch(at(first(n, "dynamic-options"), "server-search")));
        const optionsExpr = (n) => {
            const fixed = kids(n, "option").map((o) => {
                const key = at(o, "key");
                const label = o.attrs && o.attrs.text !== undefined ? exp(at(o, "text"), o, "text", true) : "ec.l10n.localize(" + (isDynamic(key) ? exp(key, o, "key", false) : sq(key)) + ")";
                return "{value:" + (isDynamic(key) ? exp(key, o, "key", false) : sq(key)) + ",label:" + label + "}";
            });
            if (hasLookup(n)) {
                const found = "$scope[" + sq(optionKey(n)) + "]||[]";
                return fixed.length ? "[" + fixed.join(",") + "].concat(" + found + ")" : "(" + found + ")";
            }
            return "[" + fixed.join(",") + "]";
        };

        // A remote lookup of a widget: the url of its transition and the parameters the page can give, with the fields it depends on.
        const remote = (holder, transition) => {
            const found = sri.staticUrl(transition, "transition");
            const deps = {};
            kids(holder, "depends-on").forEach((dep) => { deps[at(dep, "parameter") || at(dep, "field")] = at(dep, "field"); });
            // a transition declared method="get" answers GET alone, so the drop-down asks with GET (ScreenQvt.js remote)
            return { url: found.path, params: allParams(holder, null, withInline(found, found.parameters)), dependsOn: js_(deps),
                method: found.method === "get" ? "get" : null };
        };

        // ---- the values a field starts with ----

        const checkValue = (widget, field) => {
            const none = at(widget, "no-current-selected-key") ? exp(at(widget, "no-current-selected-key"), widget, "no-current-selected-key", false) : "''";
            // A stored off sentinel is not a selected checkbox option, as in the merged renderer.
            return "$mq.cur(" + baseValue(field, "") + ",true," + none + ").filter((value) => (" + optionsExpr(widget) + ").some((item) => item.value === value))";
        };

        // The text the server makes of a value (statics.rs widget_text) where the page cannot: it gets a decimal as text, and a date.
        const plainValue = (widget, field, fallback) => {
            const key = sri.staticDisableKey(hostLit(widget)).replace("mqDisable_", "mqPlain_");
            return "$mq.dflt(" + scopeRef(key) + ",$mq.str(" + baseValue(field, fallback) + "))";
        };

        // The entries of fields-initial that one widget gives: [name, expression]. They follow ScreenRenderImpl.addFormFieldValue.
        const entriesOf = (widget, field) => {
            const name = at(field, "name");
            const base = baseValue(field, at(widget, "default-value"));
            const kind = widget.name;
            const out = [];
            const plain = plainValue(widget, field, "");
            if (kind === "display") {
                if (!at(widget, "also-hidden") || at(widget, "also-hidden") === "true") out.push([name, plain]);
                out.push([name + "_display", displayText(widget, field)]);
            } else if (kind === "display-entity") {
                if (!at(widget, "also-hidden") || at(widget, "also-hidden") === "true") out.push([name, plain]);
                out.push([name + "_display", "$mq.str(" + scopeRef(name + "_display") + ")"]);
            } else if (kind === "drop-down") {
                const [multiple, multipleExpr] = flagOf(widget, "allow-multiple", false);
                const none = at(widget, "no-current-selected-key") ? exp(at(widget, "no-current-selected-key"), widget, "no-current-selected-key", false) : "''";
                out.push([name, "$mq.cur(" + baseValue(field, "") + "," + multipleExpr + "," + none + ")"]);
                // an expression's list is found as a list is, with no operator of its own
                if (multiple) out.push([name + "_op", "'in'"]);
                if (at(widget, "show-not") === "true") out.push([name + "_not", "(" + scopeRef(name + "_not") + "||'N')"]);
            } else if (kind === "hidden") {
                out.push([name, plainValue(widget, field, at(widget, "default-value"))]);
            } else if ((kind === "text-line" || kind === "lookup") && !at(widget, "ac-transition")) {
                out.push([name, plainValue(widget, field, at(widget, "default-value"))]);
            } else if (kind === "text-line" || kind === "text-area" || kind === "lookup") {
                out.push([name, "$mq.str(" + base + ")"]);
            } else if (kind === "scan-input") {
                out.push([name, "$mq.str(" + base + ")"]);
                out.push([name + "_type", "''"]);
                out.push([name + "_scanText", "''"]);
                out.push([at(widget, "scan-id-field") || "scanId", "''"]);
            } else if (kind === "check") {
                // all-checked seeds every option key, ignoring the field's current value, as the merged mode does.
                if (at(widget, "all-checked") === "true") out.push([name, "(" + optionsExpr(widget) + ").map((item) => item.value)"]);
                else out.push([name, checkValue(widget, field)]);
            } else if (kind === "radio") {
                out.push([name, "$mq.cur(" + baseValue(field, "") + ",false," + (at(widget, "no-current-selected-key") ? exp(at(widget, "no-current-selected-key"), widget, "no-current-selected-key", false) : "''") + ")"]);
            } else if (kind === "date-time") {
                const format = at(widget, "format") || dateDefault(widget);
                out.push([name, "$mq.fmt(" + base + "," + sq(format) + "," + sq(at(widget, "type") || "date-time") + ")"]);
            } else if (kind === "date-find") {
                const format = dateDefault(widget);
                const type = sq(at(widget, "type") || "date-time");
                out.push([name + "_from", "$mq.fmt(" + scopeRef(name + "_from") + "||" + (at(widget, "default-value-from") ? exp(at(widget, "default-value-from"), widget, "default-value-from", false) : "''") + "," + sq(format) + "," + type + ")"]);
                out.push([name + "_thru", "$mq.fmt(" + scopeRef(name + "_thru") + "||" + (at(widget, "default-value-thru") ? exp(at(widget, "default-value-thru"), widget, "default-value-thru", false) : "''") + "," + sq(format) + "," + type + ")"]);
            } else if (kind === "date-period") {
                ["_poffset", "_period", "_pdate", "_from", "_thru"].forEach((suffix) => out.push([name + suffix, "$mq.nul(" + scopeRef(name + suffix) + ")"]));
            } else if (kind === "time-range") {
                timeRangeValues(widget).forEach((pair) => out.push(pair));
            } else if (kind === "range-find") {
                out.push([name + "_from", "$mq.nul(" + scopeRef(name + "_from") + ")"]);
                out.push([name + "_thru", "$mq.nul(" + scopeRef(name + "_thru") + ")"]);
            } else if (kind === "text-find") {
                out.push([name, "$mq.str(" + base + ")"]);
                out.push([name + "_op", "(" + scopeRef(name + "_op") + "||" + sq(at(widget, "default-operator") || "contains") + ")"]);
                out.push([name + "_not", "(" + scopeRef(name + "_not") + "||'N')"]);
                const ignore = !at(widget, "ignore-case") || at(widget, "ignore-case") === "true";
                out.push([name + "_ic", "(" + scopeRef(name + "_ic") + "||" + sq(ignore ? "Y" : "N") + ")"]);
            } else if (kind === "link") {
                if (at(widget, "entity-name")) out.push([name + "_display", "$mq.str(" + scopeRef(name + "_display") + ")"]);
            } else if (kind === "file" || kind === "ignored" || kind === "password" || kind === "submit" || kind === "reset" || kind === "label" || kind === "image") {
                // nothing to start with
            } else out.push([name, plain]);
            return out;
        };

        // The fields-initial of the fields of a form, as an object expression. A field with conditional-field gives each key
        // the value of the branch that holds.
        const initialOf = (fields, branchKind, extraEntries) => {
            const keys = [];
            const byKey = {};
            const add = (key, condition, expression) => {
                if (!byKey[key]) { byKey[key] = []; keys.push(key); }
                byKey[key].push({ condition, expression });
            };
            fields.forEach((field) => {
                const subs = [];
                if (branchKind === "r") {
                    kids(field, "conditional-field").forEach((sub) => { if (at(sub, "condition")) subs.push({ sub, condition: at(sub, "condition") }); });
                    const dflt = first(field, "default-field");
                    if (dflt) subs.push({ sub: dflt, condition: null });
                } else {
                    const sub = first(field, branchKind);
                    if (sub) subs.push({ sub, condition: null });
                }
                subs.forEach(({ sub, condition }) => {
                    sub.children.filter((widget) => widget.name !== "set").forEach((widget) => {
                        entriesOf(widget, field).forEach(([key, expression]) => add(key, condition, expression));
                    });
                });
            });
            const parts = keys.map((key) => {
                let chain = "undefined";
                const branches = byKey[key];
                for (let i = branches.length - 1; i >= 0; i--) {
                    chain = branches[i].condition ? "(" + X(branches[i].condition, null, "condition") + "?" + branches[i].expression + ":" + chain + ")" : branches[i].expression;
                }
                return sq(key) + ":" + chain;
            });
            (extraEntries || []).forEach(([key, expression]) => parts.push(sq(key) + ":" + expression));
            return "{" + parts.join(",") + "}";
        };

        // ---- inputs ----

        const textLine = (n) => {
            const field = fieldOf(n);
            const name = nameOf(n);
            const out = {};
            Object.assign(out, idAttrs(n));
            if (at(n, "ac-transition")) {
                const info = remote(n, at(n, "ac-transition"));
                Object.assign(out, {
                    name, form: owner(), "allow-empty": true, "server-search": true,
                    // ac-min-length unset is 1, as the XSD, html and tui have it; the browser's own default is the dynamic-options rule
                    ":server-min-length": /^\s*\d+\s*$/.test(at(n, "ac-min-length")) ? at(n, "ac-min-length").trim() : "1",
                    "server-delay": at(n, "ac-delay") || null, combo: at(n, "ac-use-actual") === "true" ? true : null, "options-url": info.url,
                    "options-method": info.method, ":options-parameters": info.params, ":depends-on": info.dependsOn, "depends-optional": at(n, "depends-optional") === "true" ? true : null
                });
                labelAttr(n, out);
                tipOf(n, out);
                const value = "$mq.str(" + baseValue(field, at(n, "default-value")) + ")";
                out[":options"] = value + "?[{value:" + value + ",label:" + (at(n, "ac-initial-text") ? exp(at(n, "ac-initial-text"), n, "ac-initial-text", true) : value) + "}]:[]";
                Object.assign(out, bindAttrs(n, field, value));
                w("<m-drop-down" + A(out) + "></m-drop-down>");
                return;
            }
            const check = validate(n.parent);
            const align = at(field, "align");
            Object.assign(out, {
                type: at(n, "input-type") || (check.email ? "email" : check.url ? "url" : "text"), name, size: at(n, "size") || null,
                style: at(n, "size") ? null : "width:100%;", maxlength: at(n, "maxlength") || null,
                class: cls(check.v.classes || null, align === "center" ? "text-center" : align === "right" ? "text-right" : null),
                ...requiredAttrs(n, check), ":rules": ruleList(n, check), form: owner(), inputmode: at(n, "input-mode") || null
            });
            labelAttr(n, out);
            if (at(n, "prefix")) textAttr(out, "prefix", at(n, "prefix"), n, true);
            if (at(n, "mask")) {
                out.mask = quasarMask(at(n, "mask"));
                out["fill-mask"] = "_";
                if (check.number) out["reverse-fill-mask"] = true;
            }
            if (at(n, "disabled")) out[":disable"] = X(at(n, "disabled"), n, "disabled");
            tipOf(n, out);
            Object.assign(out, defaultAttrs(n), bindAttrs(n, field, plainValue(n, field, at(n, "default-value"))));
            w("<m-text-line" + A(out) + "></m-text-line>");
        };

        // The default-transition of a text line or a text area.
        const defaultAttrs = (n) => {
            if (!at(n, "default-transition")) return {};
            const info = remote(n, at(n, "default-transition"));
            return {
                "default-url": info.url, "default-load-init": true, "depends-optional": at(n, "depends-optional") === "true" ? true : null,
                ":depends-on": info.dependsOn, ":default-parameters": info.params
            };
        };

        // A scan field (scan-input), as ScreenQvt.js writes it: the scanResolve transition with the form and field names and the
        // parameter children, and the depends-on fields.
        const scanInput = (n) => {
            const field = fieldOf(n);
            const name = nameOf(n);
            const found = sri.staticUrl("scanResolve", "transition");
            const deps = {};
            kids(n, "depends-on").forEach((dep) => { deps[at(dep, "parameter") || at(dep, "field")] = at(dep, "field"); });
            const out = Object.assign({ name, form: owner() }, idAttrs(n), {
                "resolve-url": found.path,
                ":resolve-parameters": allParams(n, { scanForm: sq(at(formOf(n), "name")), scanField: sq(fname(n)) }, withInline(found, found.parameters)),
                ":depends-on": Object.keys(deps).length ? js_(deps) : null, "allowed-types": at(n, "allowed-types") || null,
                "scan-id-field": at(n, "scan-id-field") || null, ":auto-submit": at(n, "auto-submit") === "false" ? "false" : null,
                confirm: at(n, "confirm") === "true" ? true : null, size: at(n, "size") || null, maxlength: at(n, "maxlength") || null
            });
            labelAttr(n, out);
            if (at(n, "placeholder")) textAttr(out, "placeholder", at(n, "placeholder"), n, true);
            tipOf(n, out);
            Object.assign(out, bindOnly(n, field, "$mq.str(" + baseValue(field, "") + ")"));
            w("<m-scan-input" + A(out) + "></m-scan-input>");
        };

        const textArea = (n) => {
            const field = fieldOf(n);
            const out = Object.assign({ name: nameOf(n) }, idAttrs(n), {
                rows: at(n, "rows") || "3", cols: at(n, "cols") || null, style: at(n, "cols") ? null : "width:100%;", readonly: at(n, "read-only") === "true",
                autogrow: at(n, "autogrow") === "true", maxlength: at(n, "maxlength") || null, form: owner()
            });
            labelAttr(n, out);
            if (at(n, "editor-type")) plainAttr(out, "editor-type", at(n, "editor-type"), n);
            // the mentions and record links of a rich editor search their transitions, as ScreenQvt.js writes them
            const richEditor = isDynamic(at(n, "editor-type") || "") || /^rich/.test(at(n, "editor-type") || "");
            if (at(n, "mention-transition") && richEditor) {
                const found = sri.staticUrl(at(n, "mention-transition"), "transition");
                if (found) {
                    out["mention-url"] = found.path;
                    out[":mention-parameters"] = allParams(n, null, withInline(found, []));
                } else note("mention-transition", n, at(n, "mention-transition"));
            }
            if (at(n, "record-transition") && richEditor) {
                const found = sri.staticUrl(at(n, "record-transition"), "transition");
                if (found) {
                    out["record-url"] = found.path;
                    out[":record-parameters"] = allParams(n, null, withInline(found, []));
                } else note("record-transition", n, at(n, "record-transition"));
            }
            tipOf(n, out);
            const bound = at(n, "default-transition") ? bindAttrs : bindOnly;
            Object.assign(out, defaultAttrs(n), bound(n, field, "$mq.str(" + baseValue(field, at(n, "default-value")) + ")"));
            w("<m-text-area" + A(out) + "></m-text-area>");
        };

        const password = (n) => {
            const check = validate(n.parent);
            const field = fieldOf(n);
            const out = Object.assign({ type: "password", name: nameOf(n), size: at(n, "size") || "25", maxlength: at(n, "maxlength") || null, ...requiredAttrs(n, check), form: owner() }, idAttrs(n));
            if (at(n, "autocomplete")) plainAttr(out, "autocomplete", at(n, "autocomplete"), n);
            else out.autocomplete = "new-password";
            labelAttr(n, out);
            tipOf(n, out);
            Object.assign(out, bindOnly(n, field, "''"));
            w("<m-text-line" + A(out) + "></m-text-line>");
        };

        const file = (n) => {
            const field = fieldOf(n);
            const out = Object.assign({ name: nameOf(n), size: at(n, "size") || "30", multiple: at(n, "multiple") === "true", maxlength: at(n, "maxlength") || null, form: owner() }, idAttrs(n));
            labelAttr(n, out);
            if (at(n, "accept")) textAttr(out, "accept", at(n, "accept"), n, false);
            tipOf(n, out);
            Object.assign(out, bindOnly(n, field, "null"));
            w("<m-file" + A(out) + "></m-file>");
        };

        const hidden = (n) => {
            if (st.inForm) return;
            const field = fieldOf(n);
            w("<input" + A(Object.assign({ type: "hidden", name: nameOf(n), ":value": plainValue(n, field, at(n, "default-value")), form: owner() }, idAttrs(n))) + ">\n");
        };

        // The classes of a tonal (soft tinted) button, the secondary kind, as ScreenQvt.js writes them, and the color and class of a link
        // or menu button by its btn-type: an explicit primary is the filled primary button, anything else a tonal one in its color.
        const tonal = (color, ...extra) => cls("m-btn-tonal", color && color !== "default" ? "text-" + color : null, ...extra);
        const btnKind = (btnType, ...extra) => (btnType === "primary" ?
            { color: "primary", class: cls(...extra) } :
            { class: tonal(quasarColor(btnType || "primary") || null, ...extra) });
        // A screen action's key (shortcut; docs/ui/Qvt-Client.md, Keys), as ScreenQvt.js writes it: data-shortcut on the element the
        // shell's keymap clicks, and an m-kbd hint; none in a list cell.
        const KEY_BAD = /[\s\x00-\x1f\x7f-\x9f]/;
        const keyOf = (n) => {
            if (st.inList) return "";
            const chars = Array.from(String(at(n, "shortcut") || "").trim());
            return chars.length === 1 && !KEY_BAD.test(chars[0]) ? chars[0] : "";
        };
        const keyAttrs = (key) => (key ? { "data-shortcut": key, "aria-keyshortcuts": key !== key.toLowerCase() ? "Shift+" + key : key } : {});
        const keyHint = (key) => (key ? '<span class="m-kbd m-shortcut" aria-hidden="true">' + e(key) + "</span>" : "");
        // The same for the btn-type of an element, which may be a ${} expression: then the browser picks the kind ($mq.btnKind) in
        // each row or entry, as the server render does.
        const btnKindOf = (n, ...extra) => {
            const btnType = at(n, "btn-type") || "";
            if (!isDynamic(btnType)) return btnKind(btnType, ...extra);
            return { "v-bind": "$mq.btnKind(" + exp(btnType, n, "btn-type", false) + "," + sq(cls(...extra) || "") + ")" };
        };
        // The text color class of a flat button (hidden-form-link) by its btn-type, bound when that is an expression.
        const btnTextOf = (n, ...extra) => {
            const btnType = at(n, "btn-type") || "";
            if (!isDynamic(btnType)) {
                const color = quasarColor(btnType || "primary") || null;
                return { class: cls(...extra.slice(0, 2), color ? "text-" + color : null, ...extra.slice(2)) };
            }
            return { class: cls(...extra), ":class": "$mq.btnText(" + exp(btnType, n, "btn-type", false) + ")" };
        };

        const reset_ = (n) => {
            const out = Object.assign({ dense: true, flat: true, "no-caps": true, type: "reset", name: nameOf(n), form: owner() }, idAttrs(n));
            w("<q-btn" + A(out) + ">" + "<span v-text=\"" + e(titleExpr(n.parent)) + "\"></span></q-btn>");
        };

        const submit = (n) => {
            const out = Object.assign({
                dense: true, ":outline": st.inForm ? "!formProps.hasFieldsChanged" : null, ":unelevated": st.inForm ? "formProps.hasFieldsChanged" : null,
                unelevated: st.inForm ? null : true, "no-caps": true, type: "submit",
                name: nameOf(n), value: nameOf(n), ...colorOf(n, "type"), form: owner()
            }, idAttrs(n), keyAttrs(keyOf(n)));
            if (at(n, "confirmation")) textAttr(out, "data-confirm", at(n, "confirmation"), n, true);
            const image = first(n, "image");
            const iconClass = at(n, "icon");
            let body = iconClass ? iconTag(iconClass, !image) : "";
            if (image) {
                body += "<img" + A({ ":src": exp(at(image, "url"), image, "url", false), ":alt": exp(at(image, "alt") || "image", image, "alt", true), width: at(image, "width") || null, height: at(image, "height") || null }) + ">";
            } else body += "<span v-text=\"" + e(at(n, "text") ? exp(at(n, "text"), n, "text", true) : titleExpr(n.parent)) + "\"></span>";
            w("<q-btn" + A(out) + ">" + body + keyHint(keyOf(n)) + "</q-btn>");
        };

        // ---- dates ----

        const dateDefault = (n) => (at(n, "type") === "time" ? "HH:mm" : at(n, "type") === "date" ? "yyyy-MM-dd" : "yyyy-MM-dd HH:mm");
        const maskFormat = (format) => format.replace(/a/g, "A").replace(/d/g, "D").replace(/y/g, "Y");

        const dateTime = (n) => {
            const field = fieldOf(n);
            const format = at(n, "format") || dateDefault(n);
            const check = validate(n.parent);
            const out = Object.assign({
                name: nameOf(n), type: at(n, "type") || null, size: at(n, "size") || null, format: maskFormat(format), ...requiredAttrs(n, check),
                ":rules": at(n, "rules") ? "[" + at(n, "rules") + "]" : null, "auto-year": at(n, "auto-year") || "true", ":minute-step": at(n, "minute-stepping") || "5", form: owner()
            }, idAttrs(n));
            labelAttr(n, out);
            if (at(n, "disabled")) out[":disable"] = X(at(n, "disabled"), n, "disabled");
            tipOf(n, out);
            Object.assign(out, bindOnly(n, field, "$mq.fmt(" + baseValue(field, at(n, "default-value")) + "," + sq(format) + "," + sq(at(n, "type") || "date-time") + ")"));
            w("<m-date-time" + A(out) + "></m-date-time>");
        };

        // A time-range's from and thru (date math) as [name, expression], as asked for, else its defaults.
        const timeRangeNames = (n) => [at(n, "from-name") || "from", at(n, "thru-name") || "thru"];
        const timeRangeValues = (n) => {
            const names = timeRangeNames(n);
            const value = (name, attrName, fallback) => "$mq.str(" + scopeRef(name) + "||" + exp(at(n, attrName) || fallback, n, attrName, false) + ")";
            return [[names[0], value(names[0], "default-from", "now-7d")], [names[1], value(names[1], "default-thru", "now")]];
        };
        const timeRange = (n) => {
            const names = timeRangeNames(n);
            const out = Object.assign({ name: nameOf(n), "from-name": names[0], "thru-name": names[1], form: owner() }, idAttrs(n));
            labelAttr(n, out);
            tipOf(n, out);
            out[":fields"] = st.inForm ? "formProps.fields" : "{" + timeRangeValues(n).map((pair) => sq(pair[0]) + ":" + pair[1]).join(",") + "}";
            w("<m-time-range" + A(out) + "></m-time-range>");
        };

        const dateFind = (n) => {
            const field = fieldOf(n);
            const name = nameOf(n);
            const format = dateDefault(n);
            const one = (suffix, text, def) => {
                const out = Object.assign({ name: name + suffix, type: at(n, "type") || null, size: at(n, "size") || null, format: maskFormat(format), form: owner() }, idAttrs(n, suffix));
                out[":label"] = titleExpr(n.parent) + "+' '+ec.l10n.localize(" + sq(text) + ")";
                tipOf(n, out);
                const fallback = "$mq.fmt(" + scopeRef(name + suffix) + "||" + (def ? exp(def, n, "default-value" + suffix, false) : "''") + "," + sq(format) + "," + sq(at(n, "type") || "date-time") + ")";
                Object.assign(out, st.inForm ? { "v-model": fieldRef(name + suffix) } : { ":model-value": fallback });
                return '<span class="form-date-find"><m-date-time' + A(out) + "></m-date-time></span>";
            };
            w(one("_from", "From", at(n, "default-value-from")) + one("_thru", "Thru", at(n, "default-value-thru")));
        };

        const datePeriod = (n) => {
            const name = nameOf(n);
            const values = {};
            ["_poffset", "_period", "_pdate", "_from", "_thru"].forEach((suffix) => { values[name + suffix] = "$mq.nul(" + scopeRef(name + suffix) + ")"; });
            const out = Object.assign({ name, "allow-empty": at(n, "allow-empty") !== "false", "from-thru-type": at(n, "time") === "true" ? "date-time" : "date", form: owner() }, idAttrs(n));
            labelAttr(n, out);
            tipOf(n, out);
            out[":fields"] = st.inForm ? "formProps.fields" : "{" + Object.keys(values).map((key) => sq(key) + ":" + values[key]).join(",") + "}";
            w("<m-date-period" + A(out) + "></m-date-period>");
        };

        const rangeFind = (n) => {
            const name = nameOf(n);
            const out = Object.assign({ name, size: at(n, "size") || "10", maxlength: at(n, "maxlength") || null, form: owner() }, idAttrs(n));
            labelAttr(n, out);
            tipOf(n, out);
            out[":fields"] = st.inForm ? "formProps.fields" : "{" + sq(name + "_from") + ":" + scopeRef(name + "_from") + "," + sq(name + "_thru") + ":" + scopeRef(name + "_thru") + "}";
            w("<m-range-find" + A(out) + "></m-range-find>");
        };

        const textFind = (n) => {
            const name = nameOf(n);
            const out = Object.assign({ name, size: at(n, "size") || "30", maxlength: at(n, "maxlength") || null, "hide-options": at(n, "hide-options") || "false", form: owner() }, idAttrs(n));
            labelAttr(n, out);
            tipOf(n, out);
            const ignore = !at(n, "ignore-case") || at(n, "ignore-case") === "true";
            out[":fields"] = st.inForm ? "formProps.fields" : "{" + sq(name) + ":$mq.str(" + baseValue(fieldOf(n), "") + ")," + sq(name + "_op") + ":(" + scopeRef(name + "_op") + "||" + sq(at(n, "default-operator") || "contains") + ")," +
                sq(name + "_not") + ":(" + scopeRef(name + "_not") + "||'N')," + sq(name + "_ic") + ":(" + scopeRef(name + "_ic") + "||" + sq(ignore ? "Y" : "N") + ")}";
            w("<m-text-find" + A(out) + "></m-text-find>");
        };

        // ---- options widgets ----

        const dropDown = (n) => {
            const field = fieldOf(n);
            const name = nameOf(n);
            const [multiple, multipleExpr] = flagOf(n, "allow-multiple", false);
            const [allowEmpty, allowEmptyExpr] = flagOf(n, "allow-empty", $F.allowEmpty("", !!n.parent && n.parent.name === "header-field"));
            const dyn = first(n, "dynamic-options");
            const check = validate(n.parent);
            const [style, boundStyle] = styleOf(n);
            const out = Object.assign({
                name, form: owner(), size: at(n, "size") || null, class: cls(dyn ? "dynamic-options" : null, style, check.v.classes || null), ":class": boundStyle,
                multiple: multiple || null, ":multiple": multiple === null ? multipleExpr : null,
                "allow-empty": allowEmpty || null, ":allow-empty": allowEmpty === null ? allowEmptyExpr : null, combo: at(n, "combo-box") === "true" ? true : null,
                "required-manual-select": at(n, "required-manual-select") === "true" ? true : null, "submit-on-select": at(n, "submit-on-select") === "true" ? true : null,
                ...requiredAttrs(n, check)
            }, idAttrs(n));
            labelAttr(n, out);
            tipOf(n, out);
            const none = at(n, "no-current-selected-key") ? exp(at(n, "no-current-selected-key"), n, "no-current-selected-key", false) : "''";
            const current = "$mq.cur(" + baseValue(field, "") + "," + multipleExpr + "," + none + ")";
            out[":options"] = optionsExpr(n);
            // As in the server-merged renderer, a selected remote value can supply its authorized label
            // before the user searches. Keep an existing option's label authoritative.
            if (multiple === false && at(n, "current-description")) {
                const description = exp(at(n, "current-description"), n, "current-description", false);
                out[":options"] = "((options,current,label)=>current&&!options.some(option=>$mq.str(option.value)===current)?" +
                    "[{value:current,label:label||current}].concat(options):options)(" + out[":options"] + "," + current + "," + description + ")";
            }
            if (dyn) {
                const info = remote(dyn, at(dyn, "transition"));
                const serverSearch = $F.serverSearch(at(dyn, "server-search"));
                Object.assign(out, {
                    "options-url": info.url, "options-method": info.method, "value-field": at(dyn, "value-field") || "value", "label-field": at(dyn, "label-field") || "label",
                    "depends-optional": at(dyn, "depends-optional") === "true" ? true : null, ":depends-on": info.dependsOn, ":options-parameters": info.params,
                    "server-search": serverSearch || null, ":server-delay": at(dyn, "delay") || null,
                    // with the new answers the resolved length, always (min-length unset is 0, as the browser's own default); with the old, as written
                    ":server-min-length": $F.v2 && serverSearch ? String($F.minLength(at(dyn, "min-length"))) : at(dyn, "min-length") || null,
                    "options-load-init": dyn.children.length > 1 || undefined
                });
                if (!out["options-load-init"]) delete out["options-load-init"];
            }
            Object.assign(out, st.inForm ? { "v-model": fieldRef(name) } : { ":model-value": current });
            let body = "<m-drop-down" + A(out) + ">";
            if (at(n, "show-not") === "true") {
                body += "<template v-slot:after><m-check" + A(Object.assign({
                    name: name + "_not", toggle: true, "true-value": "Y", "false-value": "N", ":single-label": "ec.l10n.localize('Not')", form: owner()
                }, idAttrs(n, "_not"), st.inForm ? { "v-model": fieldRef(name + "_not") } : { ":model-value": "(" + scopeRef(name + "_not") + "||'N')" })) + "></m-check></template>";
            }
            w(body + "</m-drop-down>");
        };

        const checkOrRadio = (n, kind) => {
            const field = fieldOf(n);
            const name = nameOf(n);
            const tag = kind === "checkbox" ? "m-check" : "m-radio";
            const out = Object.assign({ name, form: owner(), class: kind === "checkbox" ? at(n, "container-style") || null : null, "no-wrapper": kind === "checkbox" && at(n, "no-wrapper") === "true" ? true : null }, idAttrs(n));
            labelAttr(n, out);
            tipOf(n, out);
            out[":options"] = optionsExpr(n);
            const none = at(n, "no-current-selected-key") ? exp(at(n, "no-current-selected-key"), n, "no-current-selected-key", false) : "''";
            const current = kind === "checkbox" ? checkValue(n, field) : "$mq.cur(" + baseValue(field, "") + ",false," + none + ")";
            Object.assign(out, st.inForm ? { "v-model": fieldRef(name) } : { ":model-value": current });
            w("<" + tag + A(out) + "></" + tag + ">");
        };

        // ---- display ----

        const displayText = (n, field) => {
            const unit = at(n, "currency-unit-field");
            const hideSymbol = at(n, "currency-hide-symbol") === "true";
            const currency = (value) => "ec.l10n." + (hideSymbol ? "formatCurrencyNoSymbol" : "formatCurrency") + "(" + value + "," + X(unit, n, "currency-unit-field") + ")";
            if (at(n, "text")) {
                const text = exp(at(n, "text"), n, "text", true);
                return unit ? currency(text) : text;
            }
            const base = baseValue(field, "");
            if (unit) return currency(base);
            if (at(n, "format")) return "$mq.fmt(" + base + "," + sq(at(n, "format")) + ")";
            return "$mq.str(" + base + ")";
        };

        // a format of a date or a time (yyyy-MM-dd HH:mm), not of a number (#,##0.00)
        const dateFormat = (format) => !!format && /[yMdHhms]/.test(format) && !/[#0]/.test(format);
        const displayWidget = (n) => {
            const field = fieldOf(n);
            const name = nameOf(n);
            const align = columnAlign(field);
            const labelWrapper = field.parent && field.parent.name === "form-single";
            const dyn = !!at(n, "dynamic-transition");
            const [style, boundStyle] = styleOf(n);
            const out = Object.assign({
                name, "label-wrapper": labelWrapper || null,
                // an id (m-id, in the mono font) and a date or time by its format (m-date), which a list cell keeps on their line
                class: cls(at(n, "currency-unit-field") ? "currency" : null, !at(n, "text") && !at(n, "currency-unit-field") && /I[dD]$/.test(name) ? "m-id" : null,
                    dateFormat(at(n, "format")) ? "m-date" : null, align === "center" ? "text-center" : align === "right" ? "text-right" : null, style), ":class": boundStyle
            }, st.inRow ? { ":id": sq((st.fieldForm || at(formOf(n), "name")) + "_" + name) + "+'_'+rowIndex+'_display'" } : { id: (st.fieldForm || at(formOf(n), "name")) + "_" + name + "_display" });
            if (labelWrapper) labelAttr(n, out);
            if (labelWrapper && st.textBox) out["compact-text"] = true;
            tipOf(n, out);
            if (dyn) {
                const info = remote(n, at(n, "dynamic-transition"));
                Object.assign(out, { "value-url": info.url, "depends-optional": at(n, "depends-optional") === "true" ? true : null, ":depends-on": info.dependsOn, ":value-parameters": info.params });
            }
            if (st.inForm) {
                Object.assign(out, { "v-model": fieldRef(name), ":display": fieldRef(name + "_display"), ":fields": "formProps.fields" });
                w("<m-display" + A(out) + "></m-display>");
                return;
            }
            const text = displayText(n, field);
            if (labelWrapper) {
                out[":display"] = text;
                w("<m-display" + A(out) + "></m-display>");
            } else {
                w("<m-display" + A(out) + '><span v-text="' + e(text) + '"></span></m-display>');
            }
            if ((!at(n, "also-hidden") || at(n, "also-hidden") === "true") && !dyn && !st.inCard) {
                w("<input" + A({ type: "hidden", name, ":value": plainValue(n, field, ""), form: owner() }) + ">");
            }
        };

        const displayEntity = (n) => {
            const field = fieldOf(n);
            const name = nameOf(n);
            const align = at(field, "align");
            const formKind = field.parent ? field.parent.name : "";
            const [style, boundStyle] = styleOf(n);
            const out = Object.assign({
                name, "label-wrapper": formKind === "form-single" || null,
                // a status word (m-status), which a list cell keeps on its line
                class: cls(/(^|\.)StatusItem$/.test(at(n, "entity-name")) ? "m-status" : null, align === "center" ? "text-center" : align === "right" ? "text-right" : null, style),
                ":class": boundStyle
            }, st.inRow ? { ":id": sq((st.fieldForm || at(formOf(n), "name")) + "_" + name) + "+'_'+rowIndex+'_display'" } : { id: (st.fieldForm || at(formOf(n), "name")) + "_" + name + "_display" });
            if (formKind === "form-single") labelAttr(n, out);
            if (formKind === "form-single" && st.textBox) out["compact-text"] = true;
            tipOf(n, out);
            const text = "$mq.str(" + scopeRef(name + "_display") + ")";
            if (st.inForm) {
                Object.assign(out, { "v-model": fieldRef(name), ":display": fieldRef(name + "_display") });
                w("<m-display" + A(out) + "></m-display>");
                return;
            }
            if (formKind === "form-single") {
                out[":display"] = text;
                w("<m-display" + A(out) + "></m-display>");
            } else w("<m-display" + A(out) + '><span v-text="' + e(text) + '"></span></m-display>');
            if ((!at(n, "also-hidden") || at(n, "also-hidden") === "true") && !st.inCard) {
                w("<input" + A({ type: "hidden", name, ":value": plainValue(n, field, ""), form: owner() }) + ">");
            }
        };

        // ---- links, images, labels ----

        const imageTag = (img) => {
            const type = at(img, "url-type") || "content";
            const target = type === "content" || type === "plain" ? null : sri.staticUrl(at(img, "url"), type);
            const src = target ? urlOf(img, target.path, null, withInline(target, target.parameters)) : exp(at(img, "url"), img, "url", false);
            const out = { ":src": src, ":alt": exp(at(img, "alt") || "image", img, "alt", true), width: at(img, "width") || null, height: at(img, "height") || null };
            plainAttr(out, "id", at(img, "id"), img);
            plainAttr(out, "class", at(img, "style"), img);
            return "<img" + A(out) + ">";
        };
        const withCondition = (n, body) => {
            if (!at(n, "condition")) return body;
            return '<template v-if="' + e(X(at(n, "condition"), n, "condition")) + '">' + body + "</template>";
        };
        const image = (n) => {
            const tag = imageTag(n);
            w(withCondition(n, at(n, "hover") === "true" ? '<span class="hover-image-container">' + tag + tag.replace("<img", '<img class="hover-image"') + "</span>" : tag));
        };

        // The tags a label or an editable's text is written in, the XSD's list, as ScreenQvt.js: another type is a span.
        const LABEL_TAGS = new Set(["p", "pre", "code", "div", "span", "strong", "i", "h1", "h2", "h3", "h4", "h5", "h6", "dt", "dd"]);
        const labelTag = (n) => (LABEL_TAGS.has(at(n, "type")) ? at(n, "type") : "span");

        const labelWidget = (n) => {
            const type = labelTag(n);
            const [style, boundStyle] = styleOf(n);
            const out = { class: cls("text-inline", style), ":class": boundStyle, ":v-text": null };
            plainAttr(out, "id", at(n, "id"), n);
            if (at(n, "tooltip")) textAttr(out, "title", at(n, "tooltip"), n, true);
            delete out[":v-text"];
            out["v-text"] = textOf(n);
            if (at(n, "encode") === "false") note("encode-false", n, "label with encode=false writes text as html");
            // a space, not a newline: Vue drops whitespace with a newline between tags, and an inline label then touches its field
            w(withCondition(n, "<" + type + A(out) + "></" + type + "> "));
        };

        // A url that a ${} expression makes is known only in the browser: it is bound over the scope as other expressions are, and
        // $mq.link resolves a relative path in it against this screen's path, as the server render resolves a link's url.
        const dynamicPath = (n, attr) => {
            const base = sri.staticUrl(".", "transition").path;
            return "$mq.link(" + exp(at(n, attr), n, attr, false) + "," + sq(base && base !== "#" ? base : "") + ")";
        };
        const urlOfPath = (n, pathExpr, extra, target) => {
            const given = targetOf(n, target);
            const map = given ? "$mq.merge(" + given + "," + mapOf(n) + ")" : mapOf(n);
            return "$mq.url(" + pathExpr + "," + linkParams(n, extra) + "," + map + ")";
        };

        // The way a link is written: a screen link, a plain link, or a form that posts a transition.
        const disableKeyOf = (n) => {
            const literal = hostLit(n);
            literal.children = kids(n, "parameter").map((child) => ({ name: child.name, attrs: child.attrs || {} }));
            return sri.staticDisableKey(literal);
        };
        const disableOf = (n, found) => {
            if (found && !found.exists && !isDynamic(at(n, "url") || at(n, "transition"))) return "true";
            return scopeRef(disableKeyOf(n)) + "!==false";
        };
        const link = (n, inField) => {
            const urlType = at(n, "url-type") || "transition";
            const found = urlType === "transition" || urlType === "screen" ? sri.staticUrl(at(n, "url"), urlType) : null;
            // disable-condition: shown, not followed, with disable-message as the reason (ScreenQvt.js linkParts)
            const unavailable = at(n, "disable-condition") ? held(at(n, "disable-condition"), n, "disable-condition") : null;
            const disable = unavailable ? "(" + unavailable + "||" + disableOf(n, found) + ")" : disableOf(n, found);
            const img = first(n, "image");
            const linkType = at(n, "link-type");
            // read-only="true" overrides hasActions: the target is a GET anchor (Parity-Diffs P3-03).
            const anchor = linkType === "anchor" || linkType === "anchor-button" ||
                ((!linkType || linkType === "auto") && ((urlType && urlType !== "transition") || (found ? found.readOnly : true)));
            const style = at(n, "style") || null;
            const iconClass = at(n, "icon");
            let label = "";
            if (at(n, "entity-name")) label = "$mq.str(" + scopeRef(fieldName(n) + "_display") + ")";
            else label = at(n, "text") ? exp(at(n, "text"), n, "text", true) : "''";
            const body = (iconClass ? icon(iconClass, !!(at(n, "text") || at(n, "entity-name"))) : "") +
                (img ? imageTag(img) : '<span v-text="' + e(label) + '"></span>') +
                (at(n, "badge") ? ' <q-badge class="on-right" transparent><span v-text="' + e(exp(at(n, "badge"), n, "badge", true)) + '"></span></q-badge>' : "");
            const tooltip = at(n, "tooltip") ? '<q-tooltip><span v-text="' + e(exp(at(n, "tooltip"), n, "tooltip", true)) + '"></span></q-tooltip>' : "";
            const accessibleLabel = !at(n, "text") && !at(n, "entity-name") && !img && at(n, "tooltip")
                ? exp(at(n, "tooltip"), n, "tooltip", true) : null;
            const confirmation = at(n, "confirmation");
            const confirmAttr = {};
            if (confirmation) textAttr(confirmAttr, "data-confirm", confirmation, n, true);
            const noParam = at(n, "url-noparam") === "true";
            // An alias transition's screenPath is the screen it names. A form still posts found.path.
            const toAlias = !!(found && at(n, "expand-transition-url") !== "false" && found.screenPath);
            const navPath = toAlias ? found.screenPath : (found ? found.path : "");
            const navParams = withInline(found, toAlias ? found.screenParameters : (found ? found.parameters : null), toAlias);
            // A ${} url: the expression over the scope, resolved in the browser (m-link follows an external one as a plain anchor).
            const dynamic = !!found && isDynamic(at(n, "url") || "");
            let out = "";
            if (anchor) {
                // A type=none or plain-response transition is not a screen URL, so the anchor is <a> and the client
                // does not setUrl it. An unresolved ${} target stays an m-link.
                const toScreen = !!(found && found.screenUrl);
                const href = dynamic ? (noParam ? dynamicPath(n, "url") : urlOfPath(n, dynamicPath(n, "url"), null, null)) :
                    found ? (noParam ? sq(navPath) : urlOf(n, navPath, null, navParams)) : exp(at(n, "url"), n, "url", false);
                const tag = toScreen ? "m-link" : "a";
                // A screen link in a form-list cell is text (as is link-type anchor anywhere, and every link of a nav-card); the
                // others are tonal buttons.
                const textLink = st.textLinks || linkType === "anchor" || (st.inList && linkType !== "anchor-button");
                const attrs = Object.assign({ ":href": href, ":disable": disable, ":aria-label": accessibleLabel, target: at(n, "target-window") || null, "load-id": at(n, "dynamic-load-id") || null, class: textLink ? cls("m-link-text", style) : null }, confirmAttr);
                if (!toScreen) {
                    // a transition (a download) is the browser's to follow, as in ScreenQvt
                    if (found && found.isTransition) {
                        attrs["data-browser-navigation"] = true;
                        if (at(n, "recent-auth") === "true") attrs["data-recent-auth"] = true;
                    }
                    attrs[":href"] = "(" + disable + ")?undefined:(" + href + ")";
                    attrs[":aria-disabled"] = disable;
                    attrs[":tabindex"] = "(" + disable + ")?-1:undefined";
                    attrs["@click"] = "(" + disable + ") && $event.preventDefault()";
                }
                plainAttr(attrs, "id", at(n, "id"), n);
                const key = keyOf(n);
                Object.assign(attrs, keyAttrs(key));
                out = "<" + tag + A(attrs) + ">" + (textLink ? tooltip + body + keyHint(key) : "<q-btn" + A(Object.assign({ dense: true, unelevated: true, "no-caps": true, ":disable": disable, ":aria-label": accessibleLabel }, btnKindOf(n, "m-link", style))) + ">" + tooltip + body + keyHint(key) + "</q-btn>") + "</" + tag + ">";
            } else {
                const fieldsInitial = allParams(n, null, found && !noParam ? withInline(found, found.parameters) : null);
                const isForm = found ? !found.isScreen : true;
                const tag = isForm ? "m-form" : "m-form-link";
                const hiddenLink = linkType === "hidden-form-link";
                const button = img ?
                    "<input" + A({ type: "image", ":disabled": disable, ":src": exp(at(img, "url"), img, "url", false), ":alt": exp(at(img, "alt") || "image", img, "alt", true) }) + ">" :
                    "<q-btn" + A(Object.assign({ dense: true, "no-caps": true, type: "submit", ":disable": disable, ":aria-label": accessibleLabel, flat: hiddenLink ? true : null, unelevated: hiddenLink ? null : true },
                        hiddenLink ? btnTextOf(n, "m-link", "m-link-left", style) : btnKindOf(n, "m-link", style), confirmAttr, keyAttrs(keyOf(n)))) + ">" + tooltip + body + keyHint(keyOf(n)) + "</q-btn>";
                const attrs = { ":disable": disable, action: found && !dynamic ? found.path : at(n, "url"), ":fields-initial": fieldsInitial, "v-slot:default": "formProps", "read-only": isForm && found && found.readOnly ? true : null, target: at(n, "target-window") || null,
                    "recent-auth": isForm && at(n, "recent-auth") === "true" ? true : null };
                if (dynamic) {
                    delete attrs.action;
                    attrs[":action"] = dynamicPath(n, "url");
                }
                if (isForm && found && found.method === "get") attrs.method = "GET";
                // the background-* attributes of a form-single, as the m-form's submit-* properties (ScreenQvt.js linkBackground)
                if (isForm) {
                    if (at(n, "background-submit") === "true") attrs["submit-stay"] = true;
                    if (at(n, "background-message")) textAttr(attrs, "submit-message", at(n, "background-message"), n, true);
                    plainAttr(attrs, "submit-reload-id", at(n, "background-reload-id"), n);
                    plainAttr(attrs, "submit-hide-id", at(n, "background-hide-id"), n);
                }
                out = "<" + tag + A(attrs) + ">" + button + "</" + tag + ">";
            }
            if (unavailable) out = unavailableWrap(n, unavailable, out, at(n, "text") ? exp(at(n, "text"), n, "text", true) : accessibleLabel);
            const wrapper = inField && linkType === "anchor" && n.parent && n.parent.parent && n.parent.parent.parent && n.parent.parent.parent.name === "form-single";
            if (wrapper) out = "<m-field" + A({ ":label": titleExpr(n.parent), "compact-text": st.textBox || null }) + ">" + out + "</m-field>";
            w(withCondition(n, out + (inField ? "" : "\n")));
        };
        const fieldName = (n) => (n.parent && n.parent.parent ? at(n.parent.parent, "name") : "");

        // As ScreenQvt.js: an empty text is not written unless display-if-empty (then the placeholder shows); a select takes the
        // option elements it holds and the options of its list-options and entity-options, which the package holds by its id
        // (mqOpt_editable_{id}: the screen's, or a form-single's extras; not in a form-list row), date and date-time the date picker.
        const editable = (n) => {
            const found = sri.staticUrl(at(n, "transition"), "transition");
            const load = first(n, "editable-load");
            const widgetType = at(n, "widget-type") || "textarea";
            const labelValue = exp(at(n, "text"), n, "text", true);
            // escaped unless encode="false", as the server's templates (SEC-SCR-08): m-editable shows its label as HTML
            const out = Object.assign({
                "label-type": labelTag(n), ":label-value": at(n, "encode") === "false" ? labelValue : "$mq.enc(" + labelValue + ")", url: found.path, ":url-parameters": allParams(n, null, withInline(found, [])),
                "parameter-name": at(n, "parameter-name") || "value", "widget-type": widgetType, ":indicator": "ec.l10n.localize('Saving')",
                ":tooltip": "ec.l10n.localize('Click to edit')", ":cancel": "ec.l10n.localize('Cancel')", ":submit": "ec.l10n.localize('Save')"
            });
            if (at(n, "display-if-empty") === "true") out[":placeholder"] = "ec.l10n.localize('Click to edit')";
            else out["v-if"] = "$mq.str(" + labelValue + ").trim()";
            if (n.attrs && n.attrs.value !== undefined) plainAttr(out, "value", at(n, "value"), n);
            if (widgetType === "select") {
                const fixed = kids(n, "option").map((o) => {
                    const key = at(o, "key");
                    const label = o.attrs && o.attrs.text !== undefined ? exp(at(o, "text"), o, "text", true) : "ec.l10n.localize(" + (isDynamic(key) ? exp(key, o, "key", false) : sq(key)) + ")";
                    return "{value:" + (isDynamic(key) ? exp(key, o, "key", false) : sq(key)) + ",label:" + label + "}";
                });
                const id = at(n, "id");
                const looked = kids(n, "list-options").length || kids(n, "entity-options").length;
                if (looked && (st.inList || !id || isDynamic(id))) {
                    note("editable-options", n, "an editable select takes its list-options and entity-options by a plain id, outside a form-list row; else its option elements or editable-load");
                }
                if (looked && id && !isDynamic(id) && !st.inList) out[":options"] = "[" + fixed.join(",") + "].concat($scope[" + sq("mqOpt_editable_" + id) + "]||[])";
                else if (fixed.length) out[":options"] = "[" + fixed.join(",") + "]";
            }
            plainAttr(out, "id", at(n, "id"), n);
            if (load) {
                const loadUrl = sri.staticUrl(at(load, "transition"), "transition");
                out["load-url"] = loadUrl.path;
                out[":load-parameters"] = allParams(load, null, withInline(loadUrl, []));
            }
            w("<m-editable" + A(out) + "></m-editable>");
        };

        // ---- containers ----

        // The dialogs as ScreenQvt.js writes them: the icon attribute is the button-icon, and in a form-list cell the button is flat and
        // dense (the button slot of a container-dialog, the button-class m-btn-flat of a dynamic-dialog).
        // An action shown disabled by its disable-condition (the expression `unavailable`): wrapped in a note that, while it holds,
        // is focusable, names the action and its reason (disable-message), and shows the reason as its tooltip, since the
        // disabled button takes no focus or pointer (ScreenQvt.js unavailableReason).
        const unavailableWrap = (n, unavailable, inner, nameExpr) => {
            const message = at(n, "disable-message");
            const reason = message ? exp(message, n, "disable-message", true) : null;
            const attrs = { ":tabindex": unavailable + "?0:undefined", ":role": unavailable + "?'note':undefined" };
            if (reason) attrs[":aria-label"] = unavailable + "?(" + (nameExpr ? "(" + nameExpr + ")+': '+" : "") + "(" + reason + ")):undefined";
            return "<span" + A(attrs) + ">" + inner + (reason ? '<q-tooltip v-if="' + e(unavailable) + '"><span v-text="' + e(reason) + '"></span></q-tooltip>' : "") + "</span>";
        };

        // The dialog's opening, and the closing it needs after </m-container-dialog>: the condition's template, and with a
        // disable-condition the disabled button in its place while it holds.
        const containerDialog = (n) => {
            const inCell = st.inList;
            const out = { ...colorOf(n, "type"), width: at(n, "width") || null, "button-icon": inCell ? null : at(n, "icon") || null, "button-class": inCell ? null : at(n, "button-style") || null,
                shortcut: keyOf(n) || null, "keep-open": at(n, "keep-open") === "true" ? true : null };
            plainAttr(out, "id", at(n, "id"), n);
            // keep-values: a ${} is bound over the scope, as ScreenQvt.js expands it
            if (at(n, "keep-open") === "true") plainAttr(out, "keep-values", at(n, "keep-values"), n);
            textAttr(out, "button-text", at(n, "button-text"), n, true);
            if (at(n, "title")) textAttr(out, "title", at(n, "title"), n, true);
            else if (at(n, "button-text")) textAttr(out, "title", at(n, "button-text"), n, true);
            if (at(n, "tooltip")) textAttr(out, "tooltip", at(n, "tooltip"), n, true);
            const open = at(n, "condition") ? '<template v-if="' + e(X(at(n, "condition"), n, "condition")) + '">' : "";
            let slot = "";
            if (inCell) {
                const btn = { dense: true, flat: true, "no-caps": true, class: cls("m-link", at(n, "button-style") || null), icon: at(n, "icon") || null };
                textAttr(btn, "label", at(n, "button-text"), n, true);
                slot = "<template v-slot:button><q-btn" + A(btn) + "></q-btn></template>";
            }
            let unavailableOpen = "";
            if (at(n, "disable-condition")) {
                const unavailable = held(at(n, "disable-condition"), n, "disable-condition");
                const btn = { disable: true, dense: inCell || null, flat: inCell || null, unelevated: inCell ? null : true, "no-caps": true,
                    icon: at(n, "icon") || null, class: cls(inCell ? "m-link" : null, at(n, "button-style") || null) };
                textAttr(btn, "label", at(n, "button-text"), n, true);
                unavailableOpen = '<template v-if="' + e(unavailable) + '">' +
                    unavailableWrap(n, unavailable, "<q-btn" + A(btn) + "></q-btn>", at(n, "button-text") ? exp(at(n, "button-text"), n, "button-text", true) : null) +
                    "</template><template v-else>";
            }
            w(open + unavailableOpen + "<m-container-dialog" + A(out) + ">" + slot);
            return (unavailableOpen ? "</template>" : "") + (open ? "</template>" : "");
        };

        const dynamicDialog = (n) => {
            const found = sri.staticUrl(at(n, "transition"), "transition");
            const out = { ":url": urlOf(n, found.screenPath || found.path, null, withInline(found, [], !!found.screenPath)), ...colorOf(n, "type"), width: at(n, "width") || null,
                "button-icon": at(n, "icon") || null, "button-class": cls(st.inList ? "m-btn-flat" : null, at(n, "button-style") || null), shortcut: keyOf(n) || null,
                "keep-open": at(n, "keep-open") === "true" ? true : null };
            plainAttr(out, "id", at(n, "id"), n);
            if (at(n, "keep-open") === "true") plainAttr(out, "keep-values", at(n, "keep-values"), n);
            textAttr(out, "button-text", at(n, "button-text"), n, true);
            if (at(n, "title")) textAttr(out, "title", at(n, "title"), n, true);
            else if (at(n, "button-text")) textAttr(out, "title", at(n, "button-text"), n, true);
            if (at(n, "tooltip")) textAttr(out, "tooltip", at(n, "tooltip"), n, true);
            w(withCondition(n, "<m-dynamic-dialog" + A(out) + "></m-dynamic-dialog>"));
        };

        const dynamicContainer = (n) => {
            const found = sri.staticUrl(at(n, "transition"), "transition");
            const id = at(n, "id");
            const out = { ":url": urlOf(n, found.screenPath || found.path, { _dynamic_container_id: sq(id) }, withInline(found, [], !!found.screenPath)) };
            plainAttr(out, "id", id, n);
            w("<m-dynamic-container" + A(out) + "></m-dynamic-container>\n");
        };

        const tree = (n) => {
            let items;
            let found;
            if (at(n, "transition")) {
                found = sri.staticUrl(at(n, "transition"), "transition");
                items = found.path;
            } else {
                found = sri.staticUrl("actions", "transition");
                items = found.path + "/" + at(n, "name");
            }
            const out = { id: at(n, "name"), items, ":parameters": allParams(n, null, withInline(found, [])) };
            plainAttr(out, "open-path", at(n, "open-path"), n);
            w("<m-tree-top" + A(out) + "></m-tree-top>\n");
        };

        const subscreensPanel = (n) => {
            const type = at(n, "type");
            if (type === "popup") { w("<m-subscreens-active></m-subscreens-active>"); return; }
            // as ScreenQvt.js writes them: the steps or the stack come from the menu data in the browser
            if (type === "wizard") {
                const out = {};
                plainAttr(out, "id", at(n, "id"), n);
                textAttr(out, "finish-text", at(n, "finish-text"), n, true);
                ["draft-form", "draft-fields", "draft-parameter"].forEach((name) => { if (at(n, name)) out[name] = at(n, name); });
                w("<m-subscreens-wizard" + A(out) + "></m-subscreens-wizard>");
                return;
            }
            if (type === "stack") {
                const out = {};
                plainAttr(out, "id", at(n, "id"), n);
                w("<m-subscreens-stack" + A(out) + "></m-subscreens-stack>");
                return;
            }
            w("<div" + A({ id: at(n, "id") ? at(n, "id") + "-tabpanel" : null }) + ">" + navGuard("<m-subscreens-tabs></m-subscreens-tabs>") + "<m-subscreens-active></m-subscreens-active></div>");
        };
        const subscreensTabs = (n) => {
            if (at(n, "type") === "popup") return;
            w(navGuard("<m-subscreens-tabs></m-subscreens-tabs>"));
        };
        // hideNav is a context value, so the cached template compares it in the browser. "true" hides the nav.
        const navShown = () => scopeRef("hideNav") + "!=='true'";
        const navGuard = (inner) => '<template v-if="' + e(navShown()) + '">' + inner + "</template>";

        // ---- conditions and loops ----

        const vIf = (n, expression, attrName) => '<template v-if="' + e(X(expression, n, attrName || "condition")) + '">';
        const vFor = (n) => {
            const entry = at(n, "entry");
            const key = at(n, "key");
            const list = X(at(n, "list"), n, "list");
            const idx = entry + "_index";
            const head = key ? "(" + entry + ", " + key + ", " + idx + ")" : "(" + entry + ", " + idx + ")";
            return '<template v-for="' + e(head + " in " + list) + '" :key="' + idx + '">';
        };
        // A list row is a slot scope. Vue injection crosses the slot to the screen, so give a scope opened in the row its lexical parent.
        const rowScopeParent = () => st.inRow ? ' :parent-scope="$scope"' : "";
        const sectionIterateOpen = (n) => {
            const scopes = scopeRef("mqSection_" + at(n, "name"));
            const extra = "(" + scopes + "||[])[" + at(n, "entry") + "_index]";
            return vFor(n) + '<m-scope' + rowScopeParent() + ' :extra="' + e(extra) + '" v-slot="_ctx">';
        };

        // ---- forms ----

        // The form around the fields of a form-single: the scope of its map, then the m-form that holds the values.
        const formSingleOpen = (n) => {
            const parent = rowScopeParent();
            push();
            st.formName = at(n, "name");
            st.fieldForm = at(n, "name");
            st.owner = at(n, "owner-form");
            st.inForm = true;
            st.textBox = false;
            st.inRow = false;
            st.inList = false;
            const skipStart = at(n, "skip-start") === "true" || !!st.owner;
            const found = sri.staticUrl(at(n, "transition"), "transition");
            const isForm = !found.isScreen;
            const tag = isForm ? "m-form" : "m-form-link";
            const map = at(n, "map") || "fieldValues";
            const fields = kids(n, "field");
            const initial = layeredInitial([targetOf(n, withInline(found, [])), passThroughOf(n), hiddenEntries(n), initialOf(fields, "r", [["moquiFormName", sq(at(n, "name"))]])]);
            const attrs = {
                name: at(n, "name"), id: at(n, "name"), action: found.path, ":disable": disableOf(n, found), method: isForm && found.method === "get" ? "GET" : null, "read-only": isForm && found.readOnly ? true : null,
                [isDynamic(at(n, "focus-field")) ? ":focus-field" : "focus-field"]: at(n, "focus-field") ? isDynamic(at(n, "focus-field")) ? exp(at(n, "focus-field"), n, "focus-field", false) : at(n, "focus-field") : null,
                "exclude-empty-fields": at(n, "exclude-empty-fields") === "true" ? true : null,
                "submit-stay": isForm && at(n, "background-submit") === "true" ? true : null,
                "submit-message": isForm && at(n, "background-message") ? at(n, "background-message") : null,
                "submit-reload-id": isForm ? at(n, "background-reload-id") || null : null, "submit-hide-id": isForm ? at(n, "background-hide-id") || null : null,
                "recent-auth": isForm && at(n, "recent-auth") === "true" ? true : null,
                ":fields-initial": initial, "v-slot:default": "formProps"
            };
            if (at(n, "body-parameters")) attrs[":body-parameter-names"] = js_(at(n, "body-parameters").split(",").map((item) => item.trim()).filter((item) => item));
            // a row action of a form-list with row-selection posts the selected rows: the checkbox set is the selection slot's mqSelSet
            if (st.selectedForm && isForm) attrs[":parent-checkbox-set"] = "mqSelSet";
            w('<m-scope' + parent + ' :value="' + e(X(map, n, "map")) + '" :extra="' + e("$scope[" + sq("mqExtra_" + at(n, "name")) + "]") + '" v-slot="_ctx">');
            w(skipStart ? "" : '<div class="q-my-md"><' + tag + A(attrs) + ">");
            return { skipStart, tag };
        };
        const formSingleClose = (opened) => {
            w((opened.skipStart ? "" : "</" + opened.tag + "></div>") + "</m-scope>\n");
            pop();
        };

        // A visible-when or require-when as the arguments of $mq.shown and $mq.holds: value, the field, the operator. A field that its own
        // visible-when hides (the child of when, whenLit) counts as empty.
        const whenArgs = (when) => {
            const above = first(when, "visible-when");
            const target = above ? "($mq.holds(" + whenArgs(above) + ")?" + fieldRef(at(when, "field")) + ":null)" : fieldRef(at(when, "field"));
            const value = at(when, "from") ? X(at(when, "from"), when, "from") : exp(at(when, "value") || "", when, "value", false);
            const operator = at(when, "operator");
            return value + "," + target + (operator && operator !== "equals" ? "," + sq(operator) : "");
        };
        // The required prop of a widget: by its validation or its required attribute, else bound to its require-when; each while its
        // visible-when, if any, holds (a hidden field is not required).
        const requiredAttrs = (n, check) => {
            const shown = n.parent ? first(n.parent, "visible-when") : null;
            if (check.required) return shown ? { ":required": "$mq.holds(" + whenArgs(shown) + ")" } : { required: true };
            const requireWhen = n.parent ? first(n.parent, "require-when") : null;
            if (!requireWhen) return {};
            return { ":required": "$mq.holds(" + whenArgs(requireWhen) + ")" + (shown ? "&&$mq.holds(" + whenArgs(shown) + ")" : "") };
        };
        // A field sub whose widgets only show a value, as TemplateSupport's showsOnly: this code builds the template when it is first
        // asked for, where neither T nor S is bound, so it keeps its own copy (display, display-entity, an anchor link).
        const showsOnly = (sub) => {
            const widgets = (sub.children || []).filter((kid) => kid.name && kid.name !== "set" && kid.name !== "visible-when" && kid.name !== "require-when");
            return widgets.length > 0 && widgets.every((kid) => kid.name === "display" || kid.name === "display-entity" || (kid.name === "link" && at(kid, "link-type") === "anchor"));
        };
        // shows: the field only shows a value (showsOnly): m-field-ro, as ScreenQvt.js writes it
        const fieldBox = (when, containerStyle, big, aiOff, shows) => {
            st.textBox = !!shows && !big;
            let style = null;
            if (when) style = "$mq.shown(" + whenArgs(when) + ")";
            const box = big ? "big-row-item" : cls("q-ma-sm", shows ? "m-field-ro" : null, containerStyle || null);
            const attrs = Object.assign({ class: box, ":style": style }, aiOff ? { "data-ai-opt-out": "field", "data-ai-field": String(aiOff) } : {});
            if (containerStyle && isDynamic(containerStyle)) { delete attrs.class; attrs[":class"] = "'q-ma-sm " + (shows ? "m-field-ro " : "") + "'+" + exp(containerStyle, null, "container-style", false); }
            w("<div" + A(attrs) + ">");
        };
        const rowOpen = (kind, style, n) => {
            const out = {};
            if (n) plainAttr(out, "id", at(n, "id"), n);
            w("<div" + A(Object.assign(out, { class: cls(kind, style || null) })) + ">");
        };
        const colOpen = (n, plain) => {
            const id = {};
            plainAttr(id, "id", at(n, "id"), n);
            // a size that is an expression (lg="${wide}") is bound: $mq.cols makes the classes in the browser
            if (["lg", "md", "sm", "xs"].some((key) => isDynamic(at(n, key)))) {
                const size = (key) => (!at(n, key) ? "''" : isDynamic(at(n, key)) ? exp(at(n, key), n, key, false) : sq(at(n, key)));
                w("<div" + A({ ...id, class: at(n, "style") || null, ":class": "$mq.cols(" + ["lg", "md", "sm", "xs"].map(size).join(",") + "," + !!plain + ")" }) + ">");
                return;
            }
            const hasLg = !!at(n, "lg");
            const hasMd = !!at(n, "md");
            const hasSm = !!at(n, "sm");
            const classes = [
                plain ? null : "q-px-xs", hasLg ? "col-lg-" + at(n, "lg") : null, hasMd ? "col-md-" + at(n, "md") : hasLg && !plain ? "col-md-12" : null,
                hasSm ? "col-sm-" + at(n, "sm") : (hasLg || hasMd) && !plain ? "col-sm-12" : null,
                at(n, "xs") ? "col-xs-" + at(n, "xs") : (hasLg || hasMd || hasSm) && !plain ? "col-xs-12" : null, at(n, "style") || null
            ];
            w("<div" + A({ ...id, class: cls(...classes) }) + ">");
        };
        const fieldGroup = (n) => {
            const title = at(n, "title");
            const heading = title ? '<div class="text-subtitle1 text-weight-medium q-px-xs q-pt-xs"><span v-text="' + e(exp(title, n, "title", true)) + '"></span></div>' : "";
            if (st.accordion) {
                st.accIndex++;
                w("<q-expansion-item" + A({ dense: true, "expand-separator": true, "switch-toggle-side": true, "header-class": "text-weight-medium", group: st.accordion, ":label": title ? exp(title, n, "title", true) : "ec.l10n.localize('Fields')",
                    "default-opened": String(st.accIndex) === st.accActive ? true : null }) + '><div class="' + cls("q-pa-sm", at(n, "style") || null) + '">');
            } else if (at(n, "box") === "true") w("<m-container-box" + A({ type: "default", ":title": title ? exp(title, n, "title", true) : "ec.l10n.localize('Fields')" }) + "><div" + A({ class: at(n, "style") || null }) + ">");
            else w('<div class="' + cls("form-single-field-group", at(n, "style") || null) + '">' + heading);
        };
        const fieldGroupClose = (n) => w(st.accordion ? "</div></q-expansion-item>\n" : at(n, "box") === "true" ? "</div></m-container-box>\n" : "</div>\n");

        // ---- form-list ----

        // The cells of one column header: the title and the links that sort by the field.
        const headerCell = (column, cfg) => {
            w('<div role="columnheader" class="th text-left">');
            column.forEach((f) => headerFieldCell(f, cfg));
            w("</div>");
        };
        const headerFieldCell = (f, cfg) => {
            {
                const align = f.align && f.align !== "left" ? f.align : null;
                let out = "<div" + (f.aiOff ? ' data-ai-name="' + e(f.name) + '"' : "") + '><div class="' + cls("form-title", f.headerStyle || null, align === "center" ? "text-center" : align === "right" ? "text-right" : null) + '">' +
                    (f.submit ? "" : '<span v-text="' + e(f.title) + '"></span>');
                if (f.orderBy) {
                    const insensitive = f.orderBy === "case-insensitive";
                    const ascName = (insensitive ? "^" : "") + f.name;
                    const ascState = "hs.orderBy(" + sq(ascName) + ") === 'asc'";
                    const descState = "hs.orderBy(" + sq("-" + ascName) + ") === 'desc'";
                    const ascLabel = "ec.l10n.localize('Sort {field} ascending').split('{field}').join(" + f.title + ")";
                    const descLabel = "ec.l10n.localize('Sort {field} descending').split('{field}').join(" + f.title + ")";
                    out += '<span class="form-order-by"><a' + A({ href: "#", "@click.prevent": "hs.sortBy(" + sq(ascName) + ")",
                        ":class": "{active: " + ascState + "}", ":aria-current": "(" + ascState + ") ? 'true' : null", ":aria-label": ascLabel, ":title": ascLabel }) +
                        '><q-icon name="arrow_drop_up" aria-hidden="true"></q-icon></a><a' + A({ href: "#", "@click.prevent": "hs.sortBy(" + sq("-" + ascName) + ")",
                        ":class": "{active: " + descState + "}", ":aria-current": "(" + descState + ") ? 'true' : null", ":aria-label": descLabel, ":title": descLabel }) +
                        '><q-icon name="arrow_drop_down" aria-hidden="true"></q-icon></a></span>';
                }
                out += "</div>";
                w(out);
                if (f.find && !cfg.headerDialog) {
                    w('<div class="' + cls("form-header-field", f.headerStyle || null) + '"' + (f.aiOff ? ' data-ai-opt-out="field" data-ai-field="' + e(f.name) + '"' : "") + ">");
                    f.find();
                    w("</div>");
                }
                w("</div>");
            }
        };

        const formListOpen = (n, cols, cfg) => {
            push();
            const name = at(n, "name");
            const skipForm = $F.skipForm(at(n, "skip-form"), !!at(n, "transition"));
            const found = sri.staticUrl(at(n, "transition"), "transition");
            st.formName = name;
            st.fieldForm = name;
            st.listName = at(n, "list");
            st.inList = true;
            const multi = !skipForm && at(n, "multi") === "true";
            st.multi = multi;
            const attrs = {
                name, id: name, action: found.path, ":disable": disableOf(n, found), "disable-key": disableKeyOf(n), "list-name": at(n, "list"), "skip-form": skipForm || null,
                "skip-header": at(n, "skip-header") === "true" || null, class: at(n, "style") || null, multi: multi || null
            };
            // A form that posts every row: the component makes one m-form, and each row's values start it under name_rowIndex.
            const columnsMode = at(n, "select-columns") === "true";
            st.columnsMode = columnsMode;
            // A multi form suffixes every key of row-initial, so hidden parameters are a separate map posted once, unsuffixed.
            const inline = targetOf(n, withInline(found, []));
            const hidden = inline ? layeredInitial([inline, hiddenEntries(n)]) : hiddenEntries(n);
            const rowFields = initialOf(kids(n, "field"), "r", []);
            if (multi || columnsMode) attrs[":row-initial"] = "(_ctx) => (" + (multi ? rowFields : layeredInitial([hidden, rowFields])) + ")";
            if (multi && hidden) attrs[":hidden-initial"] = "(_ctx) => (" + hidden + ")";
            if (columnsMode) {
                // The column picker: the component lays out the columns, the template's or the user's, from a slot for each field.
                attrs[":default-columns"] = js_(cols.map((fields) => fields.map((field) => at(field, "name"))));
                const listed = kids(n, "field").filter((field) => kids(field, "default-field").concat(kids(field, "conditional-field")).some((sub) => !kids(sub, "hidden").length && !kids(sub, "ignored").length));
                attrs[":column-fields"] = "[" + listed.map((field) => "{id:" + sq(at(field, "name")) + ",label:" + titleExpr(first(field, "header-field") || first(field, "default-field") || kids(field, "conditional-field")[0]) + "}").join(",") + "]";
                attrs["columns-action"] = sri.staticUrl("formSelectColumns", "transition").path;
                if (cfg.subFields && cfg.subFields.length) attrs[":sub-fields"] = js_(cfg.subFields);
                attrs["form-location"] = name;
                const headerFields = kids(n, "field").filter((f) => { const sub = first(f, "header-field"); return sub && sub.children.filter((x) => x.name !== "set").length; });
                if (headerFields.length && !$F.headerDialog(at(n, "header-dialog"))) attrs[":header-initial"] = "(_ctx, hs) => (" + layeredInitial([hidden, initialOf(headerFields, "header-field", [["orderByField", "hs.orderByField"]])]) + ")";
            }
            // the priorities the fields declare for the columns chosen by width (moqui.listColumns): by field for a list whose columns the
            // component lays out (the user's or the template's), else for each column, the smallest of its fields'
            const declared = (field) => (Number(at(field, "priority")) > 0 ? Number(at(field, "priority")) : 0);
            if (columnsMode) {
                const byField = {};
                kids(n, "field").forEach((field) => { if (declared(field)) byField[at(field, "name")] = declared(field); });
                if (Object.keys(byField).length) attrs[":column-priorities"] = js_(byField);
            } else {
                const list = cols.map((fields) => fields.reduce((least, field) => (declared(field) && (!least || declared(field) < least) ? declared(field) : least), 0));
                if (list.some((priority) => priority > 0)) attrs[":column-priorities"] = js_(list);
                // the field names of each column, by which a find parameter keeps it
                attrs[":column-names"] = js_(cols.map((fields) => fields.map((field) => at(field, "name"))));
            }
            if (cfg.selection) {
                if (cfg.selection.condition) attrs[":selection-id-field"] = held(cfg.selection.condition, cfg.selection.node, "condition") + " ? " + sq(cfg.selection.idField) + " : null";
                else attrs["selection-id-field"] = cfg.selection.idField;
                attrs["selection-parameter"] = cfg.selection.parameter || null;
                attrs[":selection-list-mode"] = cfg.selection.listMode ? "true" : "false";
            }
            // the focus-field and the rows that draw it (m-static-form-list picks the first that is there)
            if (cfg.focus) { attrs["focus-field"] = cfg.focus.name; attrs[":focus-rows"] = js_(cfg.focus.rows); }
            const kinds = Object.keys(cfg.special || {});
            if (kinds.length) {
                attrs[":special-rows"] = "{" + kinds.map((kind) => {
                    const { tag, transition } = cfg.special[kind];
                    const action = transition ? sq(sri.staticUrl(transition, "transition").path) : "null";
                    return kind + ":{action:" + action + ",initial:(_ctx) => (" + layeredInitial([hidden, initialOf(kids(n, "field"), tag, [])]) + ")}";
                }).join(",") + "}";
            }
            if (at(n, "saved-finds") === "true") {
                attrs["form-location"] = name;
                attrs["find-action"] = sri.staticUrl("formSaveFind", "transition").path;
            }
            // the views over the rows the list fetches
            const views = viewsOf(n, cols);
            if (views) Object.assign(attrs, views.attrs);
            w("<m-static-form-list" + A(attrs) + ">");
            return { found, views };
        };

        const rowFormOpen = (n, cfg, fields, opened) => {
            const name = at(n, "name");
            const skipForm = $F.skipForm(at(n, "skip-form"), !!at(n, "transition"));
            if (skipForm) { st.inForm = false; st.owner = ""; return false; }
            st.inForm = true;
            st.owner = "";
            // The rows of a multi form bind to the one m-form of the list; formProps in the row scope maps a name to name_rowIndex.
            if (st.multi) return false;
            const initial = layeredInitial([hiddenEntries(n), initialOf(fields, "r", [["moquiFormName", sq(name)], ["pageIndex", "$mq.str(" + scopeRef("pageIndex") + "||0)"]])]);
            w("<m-form" + A({ ":name": sq(name + "_") + "+rowIndex", ":id": sq(name + "_") + "+rowIndex", action: opened.found.path, ":disable": disableOf(n, opened.found), ":fields-initial": initial,
                ":focus-field": cfg.focus ? "rowFocusField" : null, "recent-auth": at(n, "recent-auth") === "true" ? true : null,
                "v-slot:default": "formProps" }) + ">");
            return true;
        };

        // a form-list field's column alignment, its head and its cells (ScreenSupport's columnAlign)
        const columnAlign = (field) => $F.align(at(field, "align"), !!field.parent && field.parent.name === "form-list" && $F.numberField(field));
        // a field with anything in its header-field, as the server-merged renderer's headerForm counts one
        const hasHeaderForm = (f) => { const sub = first(f, "header-field"); return !!sub && sub.children.length > 0; };
        // a field with find widgets in its header-field
        const hasHeaderWidgets = (f) => { const sub = first(f, "header-field"); return !!sub && sub.children.filter((x) => x.name !== "set").length > 0; };
        const cellStyle = (style, align) => cls("form-group", style || null, align === "right" ? "text-right" : align === "center" ? "text-center" : null);
        // a list cell's attributes: its classes, and data-ai-opt-out="field" for an ai-opt-out field (ScreenQvt.js rowCellOpen)
        // and data-row-open for the list's row-open-field, whose link Enter on the row follows (moqui.listKeys)
        const cellAttrs = (sub, field) => Object.assign({ class: cellStyle(at(sub, "container-style"), columnAlign(field)) },
            at(field, "ai-opt-out") === "true" ? { "data-ai-opt-out": "field", "data-ai-field": at(field, "name") || "field" } : {},
            field.parent && field.parent.name === "form-list" && at(field.parent, "row-open-field") && at(field.parent, "row-open-field") === at(field, "name") ? { "data-row-open": true } : {});

        // The widgets of the field in a cell: the branch that holds, as a chain of v-if templates.
        const cellBody = (field, emitSub) => {
            const hide = at(field, "hide");
            const conds = kids(field, "conditional-field");
            const dflt = first(field, "default-field");
            if (hide) w('<template v-if="!' + e(X(hide, field, "hide")) + '">');
            conds.forEach((sub, index) => {
                w("<template " + (index === 0 ? "v-if" : "v-else-if") + '="' + e(X(at(sub, "condition"), sub, "condition")) + '">');
                emitSub(sub);
                w("</template>");
            });
            if (dflt) {
                if (conds.length) w("<template v-else>");
                emitSub(dflt);
                if (conds.length) w("</template>");
            }
            if (hide) w("</template>");
        };

        const widgetFns = {
            "text-line": textLine, "lookup": textLine, "scan-input": scanInput, "text-area": textArea, "password": password, "file": file, "hidden": hidden, "reset": reset_, "submit": submit,
            "date-time": dateTime, "date-find": dateFind, "date-period": datePeriod, "time-range": timeRange, "range-find": rangeFind, "text-find": textFind, "drop-down": dropDown,
            "check": (n) => checkOrRadio(n, "checkbox"), "radio": (n) => checkOrRadio(n, "radio"), "display": displayWidget, "display-entity": displayEntity,
            "image": image, "label": labelWidget, "link": (n) => link(n, true), "editable": editable, "status-chip": (n) => statusChip(n)
        };
        // The page buttons of a section-iterate with paginate, over the page keys of its list in the package (ScreenSection paginates the
        // list the same way); a page goes to the screen with pageIndex. The list must be a name, which the keys are named after.
        // The page bar of a section-iterate whose paginate holds, or holds in the browser when it is an expression.
        const sectionPaginateOf = (n) => {
            const [paginate, paginateExpr] = flagOf(n, "paginate", false);
            if (paginate === false) return "";
            const bar = sectionPaginate(n);
            return paginate || !bar ? bar : '<template v-if="' + e(paginateExpr) + '">' + bar + "</template>";
        };
        const sectionPaginate = (n) => {
            const list = at(n, "list");
            if (!IDENT.test(list)) {
                note("section-paginate", n, "paginate of section-iterate " + at(n, "name") + " needs a list name, which the page keys are named after");
                return "";
            }
            const key = (suffix) => "Number(" + scopeRef(list + suffix) + ")";
            const props = "{count:" + key("Count") + ",pageIndex:" + key("PageIndex") + ",pageSize:" + key("PageSize") + ",pageMaxIndex:" + key("PageMaxIndex") +
                ",pageRangeLow:" + key("PageRangeLow") + ",pageRangeHigh:" + key("PageRangeHigh") + "}";
            return "<m-form-paginate" + A({ "v-if": scopeRef(list + "Count"), ":paginate": props }) + "></m-form-paginate>";
        };

        // A button-menu, as Java's: a q-btn-dropdown whose label has the tooltip, the icon (the attribute, else the theme's icon of the
        // text), the image child or the text, and the badge; each child is a q-item, shown by its own condition.
        const buttonMenuOpen = (n, img) => {
            const text = at(n, "text");
            const icon = at(n, "icon") || (text && !isDynamic(text) ? sri.getThemeIconClass(text) || "" : "");
            if (!text && !img && !icon) return "";
            if (at(n, "encode") === "false") note("encode-false", n, "button-menu with encode=false writes text as html");
            let out = (at(n, "condition") ? '<template v-if="' + e(X(at(n, "condition"), n, "condition")) + '">' : "") +
                // the menu's name for assistive technology: its text (Quasar names a slot-labelled dropdown "Expand"; ACC-UI-041)
                "<q-btn-dropdown" + A(Object.assign({ dense: true, unelevated: true, "no-caps": true, "content-class": "m-button-menu",
                    ":toggle-aria-label": text ? textOf(n) : at(n, "tooltip") ? exp(at(n, "tooltip"), n, "tooltip", true) : "ec.l10n.localize('Menu')" },
                    btnKindOf(n, at(n, "style") || null))) + "><template v-slot:label>";
            if (at(n, "tooltip")) out += '<q-tooltip><span v-text="' + e(exp(at(n, "tooltip"), n, "tooltip", true)) + '"></span></q-tooltip>';
            if (icon) out += iconTag(icon, !!text);
            out += img ? imageTag(img) : '<span v-text="' + e(textOf(n)) + '"></span>';
            if (at(n, "badge")) {
                const badge = exp(at(n, "badge"), n, "badge", false);
                out += '<q-badge class="on-right" transparent' + A({ "v-if": badge, "v-text": badge }) + "></q-badge>";
            }
            return out + "</template><q-list>";
        };
        // A button-menu item does not use v-close-popup: that closes an enclosing dialog as well as the menu.
        // The row is a plain one around its button or link, the one entry of the action, and the menu's keyboard moves
        // between those (ACC-UI-041, ScreenQvt.js buttonMenuMacro).
        const buttonMenuItem = (kid) => "<q-item class=\"m-button-menu-item\"" + (at(kid, "condition") ? ' v-if="' + e(X(at(kid, "condition"), kid, "condition")) + '"' : "") + "><q-item-section>";
        const buttonMenuClose = (n) => "</q-list></q-btn-dropdown>" + (at(n, "condition") ? "</template>" : "") + "\n";

        // An XML condition element as one expression, as XmlActions.js writes it for an if: and, or and not join their parts, an expression
        // is its text, and a compare is $mq.compare, the browser's copy of the server's compare. The value of a compare with ${} is expanded.
        const xmlCondExpr = (n) => {
            const parts = (kidsOf, joiner) => (kidsOf.length ? "(" + kidsOf.map(xmlCondExpr).join(joiner) + ")" : "true");
            switch (n.name) {
                case "and": return parts(n.children || [], " && ");
                case "or": return parts(n.children || [], " || ");
                case "not": return "!(" + ((n.children || []).length ? xmlCondExpr(n.children[0]) : "true") + ")";
                case "expression": return "(" + ((n.text || "").trim() || "true") + ")";
                case "compare": {
                    const value = n.attrs && n.attrs.value !== undefined && n.attrs.value !== null ? String(n.attrs.value) : null;
                    const valueExpr = value === null ? "null" : isDynamic(value) ? exp(value, n, "value", false) : sq(value);
                    return "$mq.compare(" + (at(n, "field") || "null") + "," + sq(at(n, "operator") || "equals") + "," + valueExpr + "," +
                        (at(n, "to-field") || "null") + "," + (at(n, "format") ? sq(at(n, "format")) : "null") + "," + sq(at(n, "type") || "Object") + ")";
                }
                default: throw new Error(n.name + " is not a condition element");
            }
        };
        // The condition element of a section or a section-iterate, or "" (with a note) when it does not compile.
        const xmlCondition = (element, owner) => {
            try {
                const kidsOf = element.children || [];
                return kidsOf.length ? kidsOf.map(xmlCondExpr).join(" && ") : "";
            } catch (err) {
                note("condition", owner, "section " + at(owner, "name") + ": " + err.message);
                return "";
            }
        };

        // The elements of a field's sub-node that are not field widgets: a container, a section, a loop. These are the same elements the
        // macros write for a screen, written here from the literal because a form is read whole.
        const sectionCondition = (n) => {
            if (at(n, "condition")) return at(n, "condition");
            const element = first(n, "condition");
            if (!element) return "";
            return xmlCondition(element, n);
        };
        const nodesOf = (n, name) => { const part = first(n, name); return part ? part.children : []; };
        const renderNode = (n) => {
            const name = n.name;
            if (widgetFns[name]) { widgetFns[name](n); return; }
            if (name === "set" || name === "visible-when" || name === "require-when" || name === "ignored") return;
            if (name === "container") {
                containerOpen(n);
                n.children.forEach(renderNode);
                w("</" + (at(n, "type") || "div") + ">\n");
            } else if (name === "section") {
                // an ai-opt-out section: in its display:contents div (aiOffWrap below)
                const off = at(n, "ai-opt-out") === "true";
                if (off) w('<div class="m-ai-opt-out" data-ai-opt-out="section">');
                const condition = sectionCondition(n);
                if (condition === null) note("condition", n, "section " + at(n, "name") + " has an XML condition that cannot be a v-if");
                if (condition) w(vIf(n, condition));
                nodesOf(n, "widgets").forEach(renderNode);
                if (condition) {
                    w("</template>");
                    if (first(n, "fail-widgets")) { w("<template v-else>"); nodesOf(n, "fail-widgets").forEach(renderNode); w("</template>"); }
                }
                if (off) w("</div>");
            } else if (name === "section-iterate") {
                const off = at(n, "ai-opt-out") === "true";
                if (off) w('<div class="m-ai-opt-out" data-ai-opt-out="section">');
                const condition = sectionCondition(n);
                w(sectionPaginateOf(n));
                w(sectionIterateOpen(n));
                if (condition) w(vIf(n, condition));
                nodesOf(n, "widgets").forEach(renderNode);
                if (condition) {
                    if (first(n, "fail-widgets")) { w("</template><template v-else>"); nodesOf(n, "fail-widgets").forEach(renderNode); }
                    w("</template>");
                }
                w("</m-scope></template>");
                if (off) w("</div>");
            } else if (name === "container-dialog") {
                const close = containerDialog(n);
                n.children.forEach(renderNode);
                w("</m-container-dialog>" + close + "\n");
            } else if (name === "dynamic-container") dynamicContainer(n);
            else if (name === "dynamic-dialog") dynamicDialog(n);
            else if (name === "tree") tree(n);
            else if (name === "form-single") formSingle(n);
            else if (name === "render-mode" || name === "text") {
                const chosen = name === "render-mode" ? renderModes.chooseRenderModeText(n, "qvt") : n;
                const texts = chosen ? [chosen] : [];
                const matches = (text) => !at(text, "type") || at(text, "type") === "any" || renderModes.renderModeTypeMatches(at(text, "type"), "qvt");
                texts.filter(matches).forEach((text) => {
                    const body = text.text || "";
                    if (at(text, "location") || at(text, "template") === "true" || body.indexOf("${") >= 0) note("text", text, "a text with request data or a file is not written");
                    else w(body);
                });
            } else note("widget", n, "the element " + name + " in a field is not written by the server-static macros");
        };
        const renderWidget = renderNode;
        // The widgets of a field sub-node. A set element is run on the server when the package is made (its result is in the package).
        const subWidgets = (sub) => {
            if (kids(sub, "ignored").length) return;
            sub.children.filter((widget) => widget.name !== "set" && widget.name !== "visible-when" && widget.name !== "require-when").forEach(renderWidget);
        };

        const singleField = (field, big) => {
            if (at(field, "hide")) w('<template v-if="!' + e(X(at(field, "hide"), field, "hide")) + '">');
            const conds = kids(field, "conditional-field");
            const dflt = first(field, "default-field");
            const box = (sub) => {
                if (kids(sub, "ignored").length) return;
                if (kids(sub, "hidden").length) { subWidgets(sub); return; }
                fieldBox(first(sub, "visible-when"), at(sub, "container-style"), big, at(field, "ai-opt-out") === "true" ? at(field, "name") || "field" : "", showsOnly(sub));
                subWidgets(sub);
                // the box closes: a widget after it, outside any box, never draws as text
                st.textBox = false;
                w("</div>");
            };
            conds.forEach((sub, index) => {
                w("<template " + (index === 0 ? "v-if" : "v-else-if") + '="' + e(X(at(sub, "condition"), sub, "condition")) + '">');
                box(sub);
                w("</template>");
            });
            if (dflt) {
                if (conds.length) w("<template v-else>");
                box(dflt);
                if (conds.length) w("</template>");
            }
            if (at(field, "hide")) w("</template>");
        };

        // The literal of a form comes down from the form, so each element gets its parent back for the field and form a widget reads.
        const relink = (node, parent) => {
            if (parent) node.parent = parent;
            if (!node.children) node.children = [];
            node.children.forEach((kid) => relink(kid, node));
            return node;
        };

        const formSingle = (n) => {
            relink(n, null);
            const fields = {};
            kids(n, "field").forEach((field) => { fields[at(field, "name")] = field; });
            const layout = first(n, "field-layout");
            const opened = formSingleOpen(n);
            const layoutCode = (node, big) => {
                node.children.forEach((kid) => {
                    const name = kid.name;
                    if (name === "field-ref") {
                        const field = fields[at(kid, "name")];
                        if (!field) w("<div>Error: could not find field with name " + e(at(kid, "name")) + " referred to in a field-ref.name attribute.</div>\n");
                        else singleField(field, big);
                    } else if (name === "fields-not-referenced") {
                        const referenced = {};
                        const collect = (item) => item.children.forEach((k) => { if (k.name === "field-ref") referenced[at(k, "name")] = true; collect(k); });
                        collect(layout);
                        Object.keys(fields).filter((fieldName) => !referenced[fieldName]).forEach((fieldName) => singleField(fields[fieldName], big));
                    } else if (name === "field-row") {
                        const cells = kids(kid, "field-ref");
                        w('<div class="row">');
                        cells.forEach((cell) => { w('<div class="' + fieldRowCellClass(cells.length) + '">'); layoutCode({ children: [cell] }, false); w("</div>"); });
                        w("</div>\n");
                    } else if (name === "field-row-big") {
                        w('<div class="q-my-sm big-row"' + (at(kid, "justify") ? ' style="justify-content:' + e(at(kid, "justify")) + ';"' : "") + ">");
                        if (at(kid, "title")) w('<div class="big-row-item"><span v-text="' + e(exp(at(kid, "title"), kid, "title", true)) + '"></span></div>');
                        layoutCode(kid, true);
                        w("</div>\n");
                    } else if (name === "field-group") {
                        fieldGroup(kid);
                        layoutCode(kid, big);
                        fieldGroupClose(kid);
                    } else if (name === "field-accordion") {
                        // Java's accordion: a q-list of groups, each a q-expansion-item of one group, the active one (1-based, "false" for none) open
                        const before = { accordion: st.accordion, accIndex: st.accIndex, accActive: st.accActive };
                        Object.assign(st, { accordion: at(kid, "id") || (st.fieldForm || at(n, "name")) + "_accordion", accIndex: 0, accActive: at(kid, "active") || "1" });
                        w('<q-list bordered class="rounded-borders q-my-sm">');
                        layoutCode(kid, big);
                        w("</q-list>\n");
                        Object.assign(st, before);
                    } else if (name === "field-col-row") {
                        rowOpen("row", at(kid, "style"));
                        kids(kid, "field-col").forEach((col) => { colOpen(col, true); layoutCode(col, false); w("</div>"); });
                        w("</div>\n");
                    }
                });
            };
            if (layout) layoutCode(layout, false);
            else Object.keys(fields).forEach((fieldName) => singleField(fields[fieldName], false));
            formSingleClose(opened);
        };

        const NOT_FIND_WIDGETS = new Set(["set", "hidden", "ignored", "submit", "reset", "label", "link", "image", "display", "display-entity"]);
        // A column: the fields it holds as {name, align, ...} with the pieces of the head and the cell.
        const columnOf = (n, fields) => fields.map((field) => {
            const header = first(field, "header-field") || first(field, "default-field") || kids(field, "conditional-field")[0];
            const headerField = first(field, "header-field");
            const orderBy = header && (at(header, "show-order-by") === "true" || at(header, "show-order-by") === "case-insensitive") ? at(header, "show-order-by") : "";
            const finds = headerField && headerField.children.filter((x) => x.name !== "set").length && !kids(headerField, "hidden").length && !kids(headerField, "ignored").length;
            // one the user fills in to find, as ScreenSupport's headerFindField
            const findField = !!finds && !kids(headerField, "submit").length && headerField.children.some((x) => !NOT_FIND_WIDGETS.has(x.name));
            return {
                name: at(field, "name"), align: columnAlign(field), headerStyle: headerField ? at(headerField, "container-style") : "", orderBy,
                submit: !!(header && kids(header, "submit").length), findField, title: titleExpr(header), field,
                aiOff: at(field, "ai-opt-out") === "true",
                find: finds ? () => { fieldBoxHeader(headerField); } : null
            };
        });
        const fieldBoxHeader = (sub) => {
            push();
            st.inRow = false;
            subWidgets(sub);
            pop();
        };

        // The tools above a form-list, as the server-merged nav row has them: separate find options and saved finds dialogs,
        // and the csv, xlsx, text and print exports. The component gives nv: the finds, the current parameters, and the URLs.
        const loc = (text) => "ec.l10n.localize(" + sq(text) + ")";
        const navSlot = (n, cols, headerFields, flags) => {
            if (!(flags.headerDialog || flags.savedFinds || flags.csv || flags.xlsx || flags.text || flags.pdf || flags.columns)) return;
            const name = at(n, "name");
            // The slot template is a direct child of the component. v-if wraps its contents, and the component also skips the whole nav row when hideNav is true.
            w('<template v-slot:nav="nv">');
            w('<template v-if="' + e(navShown()) + '">');
            const tool = (icon, text) => '<q-btn dense unelevated no-caps class="m-btn-tonal" icon="' + icon + '"' + A({ ":label": loc(text) }) + "></q-btn>";
            if (flags.headerDialog) {
                w("<m-container-dialog" + A({ id: name + "_hdialog", width: "960", ":title": loc("Find Options") }) + "><template v-slot:button>" + tool("search", "Find Options") + "</template>");
                findDialogForm(n, cols, headerFields);
                w("</m-container-dialog>");
            }
            if (flags.columns) {
                w("<m-container-dialog" + A({ id: name + "_SelColsDialog", ":title": loc("Column Fields") }) + "><template v-slot:button>" + tool("view_column", "Columns") + "</template>");
                w("<m-form-column-config" + A({ id: name + "_SelColsForm", ":action": "nv.columnsAction", ":find-parameters": "nv.params", ":columns-initial": "nv.columnsTree", "form-location": name }) + "></m-form-column-config>");
                w("</m-container-dialog>");
            }
            if (flags.savedFinds) {
                w("<m-container-dialog" + A({ id: name + "_sfdialog", ":title": loc("Saved Finds") }) + "><template v-slot:button>" + tool("find_in_page", "Saved Finds") + "</template>");
                savedFindsBody(name);
                w("</m-container-dialog>");
            }
            // the exports in one menu: csv, xlsx, the text dialog (its button is the item), and print
            const exportItem = (href, text, target) => '<q-item clickable v-close-popup tag="a"' + (target ? "" : " download") + A({ ":href": href, ":disable": disable, target: target || null, "data-recent-auth": flags.asks && !target ? true : null }) + '><q-item-section><span v-text="' + e(loc(text)) + '"></span></q-item-section></q-item>';
            if (flags.csv || flags.xlsx || flags.text || flags.pdf) {
                w('<q-btn-dropdown dense flat no-caps icon="download"' + A({ ":label": loc("Export") }) + "><q-list dense>");
                if (flags.csv) w(exportItem("nv.exportUrl('csv')", "CSV"));
                if (flags.xlsx) w(exportItem("nv.exportUrl('xlsx')", "XLSX"));
                if (flags.text) textExportDialog(name);
                if (flags.pdf) w(exportItem("nv.printUrl()", "Print", "_blank"));
                w("</q-list></q-btn-dropdown>");
            }
            w("</template></template>");
        };
        const savedFindsBody = (name) => {
            const button = (buttonName, text, extra) => '<q-btn dense flat no-caps class="m-saved-find-action" type="submit"' + A(Object.assign({ name: buttonName, value: buttonName ? "Y" : null, color: "primary", ":label": loc(text) }, extra || {})) + "></q-btn>";
            w('<div class="m-saved-finds"><section class="m-saved-find-section"><template v-if="nv.activeFind"><p class="m-saved-find-active"><strong' + A({ "v-text": loc("Active Saved Find:") }) + '></strong> <span v-text="nv.activeFind.description || nv.activeFind.formListFindId"></span>' +
                '<span v-if="nv.activeFind.formListFindId === nv.defaultFindId" class="text-info"' + A({ "v-text": "' (' + " + loc("My Default") + " + ')'" }) + "></span></p></template>");
            w('<p class="m-muted"' + A({ "v-text": loc("Apply a saved find below. Updating replaces its filters with the current search.") }) + '></p><q-list dense separator class="q-my-sm m-saved-find-list">');
            w('<q-item><q-item-section><m-link :href="nv.findUrl(\'_clear\')"><span v-text="' + e(loc("Clear Current Find")) + '"></span></m-link></q-item-section></q-item>');
            w('<q-item v-for="mqFind in nv.finds" :key="mqFind.formListFindId" :active="mqFind.formListFindId === nv.activeFindId">');
            w('<q-item-section><m-link :href="nv.findUrl(mqFind.formListFindId)"><span v-text="(mqFind.description || mqFind.formListFindId) + (mqFind.formListFindId === nv.defaultFindId ? \' (\' + ' + e(loc("Default")) + ' + \')\' : \'\')"></span></m-link></q-item-section>');
            w('<q-item-section side><m-form class="m-saved-find-actions" :action="nv.saveFindAction" :fields-initial="nv.findFields(mqFind.formListFindId)">');
            w(button(null, "Update to Current", { "v-if": "mqFind.isByUserId === 'true' && nv.hasParams" }));
            w(button("ClearDefault", "Clear Default", { "v-if": "mqFind.formListFindId === nv.defaultFindId" }));
            w(button("MakeDefault", "Make Default", { "v-else": true }));
            w(button("DeleteFind", "Delete", { "v-if": "mqFind.isByUserId === 'true'", color: "negative", ":data-confirm": loc("Delete saved find") + " + ' “' + (mqFind.description || mqFind.formListFindId) + '”?'" }));
            w('</m-form></q-item-section></q-item></q-list></section><section class="m-saved-find-section"><h6 class="m-saved-find-heading"' + A({ "v-text": loc("Save current filters") }) + '></h6>');
            w("<m-form" + A({ "v-if": "nv.hasParams", class: "form-inline", id: name + "_NewFind", ":action": "nv.saveFindAction", ":fields-initial": "nv.newFindFields()", "v-slot:default": "formProps" }) + '><div class="m-saved-find-new"><m-text-line' +
                A({ "v-model": "formProps.fields._findDescription", name: "_findDescription", id: name + "_NewFind_description", ":label": loc("Description"), size: "30", required: true }) +
                '></m-text-line><q-btn dense unelevated no-caps color="primary" type="submit"' + A({ ":label": loc("Save New Find") }) + "></q-btn></div></m-form>");
            w('<p v-else class="m-muted"' + A({ "v-text": loc("Choose filters in Find Options to save a new find or update an existing one.") }) + "></p></section>");
            // Email scheduling is optional; keep it after applying and saving filters.
            const modes = "[{value:'xlsx',label:'XLSX'},{value:'csv',label:'CSV'},{value:'xsl-fo',label:'PDF'}]";
            const crons = "[" + [["0 0 6 ? * MON-FRI", "Monday-Friday"], ["0 0 6 ? * *", "Every Day"], ["0 0 6 ? * MON", "Monday Only"], ["0 0 6 1 * ?", "Monthly"]]
                .map(([value, label]) => "{value:" + sq(value) + ",label:" + loc(label) + "}").join(",") + "]";
            w('<details v-if="nv.activeFind" class="m-saved-find-section m-saved-find-schedule"><summary' + A({ "v-text": loc("Email schedule") }) + '></summary>');
            w("<p" + A({ "v-if": "nv.activeScheduled", "v-text": "'(' + " + loc("Scheduled for") + " + ' ' + nv.activeScheduled.mode + ' ' + nv.activeScheduled.cronDescription + ')'" }) + "></p>");
            w('<template v-else><p class="m-muted"' + A({ "v-text": loc("Send the active saved find to your email.") }) + '></p><m-form' + A({ class: "m-saved-find-fields", id: name + "_SCHED", ":action": "nv.saveFindAction", ":fields-initial": "nv.scheduleFields()", "v-slot:default": "formProps" }) + "><m-drop-down" +
                A({ "v-model": "formProps.fields.renderMode", name: "renderMode", ":label": loc("Format"), id: name + "_SCHED_renderMode", ":options": modes }) + "></m-drop-down><m-drop-down" +
                A({ "v-model": "formProps.fields.cronSelected", name: "cronSelected", ":label": loc("Frequency"), id: name + "_SCHED_cronSelected", ":options": crons }) +
                '></m-drop-down><div class="m-saved-find-schedule-action"><q-btn dense outline no-caps color="primary" type="submit" name="ScheduleFind" value="Y"' +
                A({ ":label": loc("Schedule"), ":data-confirm": loc("Setup a schedule to send this saved find to you by email?") }) + "></q-btn></div></m-form></template></details></div>");
        };
        // The header fields as a find form in the dialog, with clear and order-by, which goes to the screen with the fields as parameters.
        const findDialogForm = (n, cols, headerFields) => {
            const name = at(n, "name");
            const orderOptions = [];
            columnOf(n, headerFields).filter((f) => f.orderBy).forEach((f) => {
                const ci = f.orderBy === "case-insensitive" ? "^" : "";
                const pair = ["{value:" + sq(ci + f.name) + ",label:" + f.title + "+' '+" + loc("(Asc)") + "}", "{value:" + sq("-" + ci + f.name) + ",label:" + f.title + "+' '+" + loc("(Desc)") + "}"];
                // a field its hide condition hides is not offered to order by either
                const hide = at(f.field, "hide");
                if (hide) orderOptions.push("...(" + X(hide, f.field, "hide") + "?[]:[" + pair.join(",") + "])");
                else orderOptions.push(...pair);
            });
            push();
            st.owner = name + "_header";
            st.fieldForm = name + "_header";
            st.inForm = true;
            st.inRow = false;
            w('<div class="m-find-options"><m-form-link' + A({ name: name + "_header", id: name + "_header", ":action": "nv.findAction", ":fields-initial": layeredInitial([hiddenEntries(n), initialOf(headerFields, "header-field", [["orderByField", "nv.orderByField"]])]), "v-slot:default": "formProps" }) + '><div class="m-find-fields">');
            const fields = columnOf(n, headerFields);
            fields.forEach((f) => {
                if (!f.find || f.submit) return;
                // nor to find by
                const hide = at(f.field, "hide");
                if (hide) w('<template v-if="!' + e(X(hide, f.field, "hide")) + '">');
                w('<div class="q-ma-sm">');
                f.find();
                w("</div>");
                if (hide) w("</template>");
            });
            w('</div><div class="m-find-sort"><m-drop-down' + A({ name: "orderByField", id: name + "_header_orderByField", ":label": loc("Order By"), multiple: true, "allow-empty": true, ":options": "[" + orderOptions.join(",") + "]", "v-model": "formProps.fields.orderByField" }) + '></m-drop-down></div><div class="m-dialog-actions">');
            w('<q-btn dense flat no-caps class="m-find-clear" type="button" name="clearParameters" @click.prevent="formProps.clearForm"' + A({ ":label": loc("Clear Parameters") }) + "></q-btn>");
            fields.forEach((f) => { if (f.find && f.submit) f.find(); });
            // find fields and no header-field submit: a Find submit of its own, styled as a declared one (plans/Parity-Diffs.md)
            if (!fields.some((f) => f.find && f.submit) && fields.some((f) => f.findField)) {
                w('<q-btn dense :outline="!formProps.hasFieldsChanged" :unelevated="formProps.hasFieldsChanged" no-caps color="primary" class="m-find-submit" type="submit"' + A({ ":label": loc("Find") }) + "></q-btn>");
            }
            w("</div></m-form-link></div>");
            pop();
        };
        // The fixed-width text export: a plain form posted to the screen with renderMode text, the current parameters, and the sizes.
        const textExportDialog = (name) => {
            const row = (title, fieldName, value, size) => '<div class="q-my-sm"><m-text-line' + A({ name: fieldName, id: name + "_Text_" + fieldName, ":label": loc(title), "model-value": value, form: name + "_Text", size }) + "></m-text-line></div>";
            w("<m-container-dialog" + A({ id: name + "_TextDialog", ":button-text": loc("Text"), ":title": loc("Export Fixed-Width Plain Text") }) + '><template v-slot:button><q-item clickable v-close-popup><q-item-section><span v-text="' + e(loc("Text")) + '"></span></q-item-section></q-item></template>');
            w("<form" + A({ id: name + "_Text", method: "post", ":action": "nv.screenPath" }) + '><input type="hidden" name="renderMode" value="text"><input type="hidden" name="pageNoLimit" value="true"><input type="hidden" name="lastStandalone" value="true">');
            w('<input v-for="(mqValue, mqKey) in nv.params" :key="mqKey" type="hidden" :name="mqKey" :value="mqValue">');
            w(row("Line Characters", "lineCharacters", "132", "4") + row("Page Lines", "pageLines", "88", "4") + row("Line Wrap?", "lineWrap", "true", "5") + row("Save to Filename", "saveFilename", name + ".txt", "40"));
            w('<q-btn dense unelevated no-caps color="primary" type="submit"' + A({ ":label": loc("Export Text") }) + "></q-btn></form></m-container-dialog>");
        };

        // The cells of a form-list with the column picker: a header slot (hc_) and a row slot (rc_) for each field, which the component places in
        // the columns the package names, or the template's own. The header slot gets hs and the formProps of the header find form; the row slot
        // the row's scope, whose formProps is the row form the component makes.
        const columnSlots = (n, cols, headerFields, flags, cfg) => {
            const name = at(n, "name");
            const skipForm = $F.skipForm(at(n, "skip-form"), !!at(n, "transition"));
            const headerForm = headerFields.length && !flags.headerDialog;
            if (at(n, "skip-header") !== "true") {
                cols.flat().forEach((f) => {
                    w("<template" + A({ ["v-slot:hc_" + f.name]: "{hs, formProps}" }) + ">");
                    push();
                    st.owner = headerForm ? name + "_header" : "";
                    st.fieldForm = name + "_header";
                    st.inForm = !!headerForm;
                    st.inRow = false;
                    headerFieldCell(f, cfg);
                    pop();
                    w("</template>");
                });
            }
            Object.keys(cfg.special || {}).forEach((kind) => {
                const { tag, transition } = cfg.special[kind];
                kids(n, "field").forEach((field) => {
                    const sub = first(field, tag);
                    if (!sub || !sub.children.length || kids(sub, "hidden").length) return;
                    w("<template" + A({ ["v-slot:rc" + kind.charAt(0) + "_" + at(field, "name")]: "_ctx" }) + ">");
                    push();
                    Object.assign(st, { inRow: false, inForm: !!transition, fieldForm: name + "_" + kind, owner: "" });
                    specialCell(field, tag);
                    pop();
                    w("</template>");
                });
            });
            kids(n, "field").forEach((field) => {
                const fieldName = at(field, "name");
                w("<template" + A({ ["v-slot:rc_" + fieldName]: "_ctx" }) + ">");
                push();
                st.inRow = true;
                // a sub-list field is a cell of a sub-row, which is outside the row's form
                st.inForm = !skipForm && at(field, "aggregate") !== "sub-list";
                st.owner = "";
                cellBody(field, (sub) => {
                    if (kids(sub, "ignored").length) return;
                    if (kids(sub, "hidden").length) { subWidgets(sub); return; }
                    w("<div" + A(cellAttrs(sub, field)) + ">");
                    subWidgets(sub);
                    w("</div>");
                });
                pop();
                w("</template>");
            });
        };

        // The checkbox of a row of a form-list with row-selection, bound to the checkbox set (mqSel in the row's scope), written when the row has
        // an id, as Java's.
        // With a condition the cell is there only when the list has its checkbox set (mqSel, which the row's scope has only then).
        const selectionCell = (selection) => '<div role="gridcell" class="td"' + (selection.condition ? ' v-if="mqSel"' : "") + '><q-checkbox dense size="sm"' + A({ "v-if": "$mq.str(" + scopeRef(selection.idField) + ")" }) +
            ' :model-value="!!mqSel.checkboxStates[rowIndex]" @update:model-value="(value, event) => { mqSel.clickCheckbox(event || {}, rowIndex); mqSel.checkboxStates[rowIndex] = value; }"></q-checkbox></div>';
        // The actions of the selected rows, in the menu of the head: each action's form-single, in a dialog when it has one, posting the
        // selected ids through the checkbox set (Java's formListSelectedRowCard).
        const selectionSlot = (selection) => {
            w('<template v-slot:selection="mqSelSet"><q-card flat><q-card-section class="row q-pa-sm">');
            kids(selection.node, "action").forEach((action) => {
                const dialog = first(action, "dialog");
                const form = first(action, "form-single");
                const condition = at(action, "condition");
                if (condition) w('<template' + A({ "v-if": held(condition, action, "condition") }) + '>');
                if (dialog) {
                    const out = { color: quasarColor(at(dialog, "button-type") || "primary") || null, width: at(dialog, "width") || null, "button-class": at(dialog, "button-style") || null };
                    textAttr(out, "button-text", at(dialog, "button-text"), dialog, true);
                    textAttr(out, "title", at(dialog, "title") || at(dialog, "button-text"), dialog, true);
                    w('<span class="q-my-md"><div class="q-ma-sm"><m-container-dialog' + A(out) + ">");
                }
                if (form) {
                    push();
                    st.selectedForm = true;
                    formSingle(form);
                    pop();
                }
                if (dialog) w("</m-container-dialog></div></span>");
                if (condition) w("</template>");
            });
            w("</q-card-section></q-card></template>");
        };
        // A cell of a first, second or last row: the field's *-row-field widgets. One that holds a hidden widget writes nothing; its value is
        // in the row form's starting values.
        const specialCell = (field, tag) => {
            const sub = first(field, tag);
            if (!sub || !sub.children.length || kids(sub, "hidden").length) return;
            w("<div" + A(cellAttrs(sub, field)) + ">");
            subWidgets(sub);
            w("</div>");
        };
        // The sub-rows of an aggregated list: the titles of the sub-list columns for the head, and the cells of one sub-row over its entry.
        const subSlots = (subLists) => {
            w("<template v-slot:subhead>");
            subLists.forEach((fields) => w('<div class="col">' + fields.map((field) => '<span v-text="' + e(titleExpr(first(field, "header-field") || first(field, "default-field") || kids(field, "conditional-field")[0])) + '"></span>').join(" ") + "</div>"));
            w("</template>");
            w('<template v-slot:subrow="_ctx">');
            push();
            st.inRow = true;
            st.inForm = false;
            subLists.forEach((fields) => {
                w('<div class="col">');
                fields.forEach((field) => cellBody(field, (sub) => {
                    if (kids(sub, "ignored").length || kids(sub, "hidden").length) return;
                    w("<div" + A(cellAttrs(sub, field)) + ">");
                    subWidgets(sub);
                    w("</div>");
                }));
                w("</div>");
            });
            pop();
            w("</template>");
        };

        // ---- form-list views ----

        // The views of a form-list, as ScreenQvt.js writes them, for m-static-form-list: the board's, calendar's, tree's and lanes' settings (the
        // transitions as paths of this screen, the key fields, color-map), the peek pane's, and a card slot over the row's scope with the
        // title, badge and card fields written as the row slot writes their cells. The rows are the ones the list fetches; the columns of a
        // status board and the colors of a status calendar are asked of the root screen's listViewColumns transition by the browser; a lane
        // takes its title from lane-labels or its rows. null without a view element or a peek-url.
        const viewsOf = (n, cols) => {
            const board = first(n, "view-board");
            const calendar = first(n, "view-calendar");
            const tree = first(n, "view-tree");
            const lanes = first(n, "view-lanes");
            if (!board && !calendar && !tree && !lanes && !at(n, "peek-url")) return null;
            const of = (el, name) => (el ? at(el, name) : "");
            const names = (text) => String(text || "").split(",").map((name) => name.trim()).filter((name) => name);
            const literal = (el, name) => {
                const text = of(el, name);
                if (text && isDynamic(text)) { note("view-expression", el, name + " of " + el.name + " is an expression, which a server-static list does not expand"); return ""; }
                return text;
            };
            const fields = kids(n, "field");
            const byName = {};
            fields.forEach((field) => { byName[at(field, "name")] = field; });
            // a field that has only a hidden widget is no column (ScreenSupport listFieldHiddenWidget)
            const hiddenOnly = (field) => {
                const dflt = first(field, "default-field");
                if (dflt && !first(dflt, "hidden") && !first(dflt, "ignored")) return false;
                return !kids(field, "conditional-field").some((sub) => !first(sub, "hidden") && !first(sub, "ignored"));
            };
            const firstShown = fields.find((field) => !hiddenOnly(field));
            const titleName = of(board, "card-title-field") || of(calendar, "title-field") || (firstShown ? at(firstShown, "name") : "");
            const cardNames = names(of(board, "card-fields")).length ? names(of(board, "card-fields")) : names(of(calendar, "card-fields"));
            const hiddenKeys = fields.filter((field) => { const dflt = first(field, "default-field"); return dflt && first(dflt, "hidden"); }).map((field) => at(field, "name"));
            const selection = first(n, "row-selection");
            const keyFields = (el) => {
                const given = names(of(el, "key-fields"));
                if (given.length) return given;
                if (hiddenKeys.length) return hiddenKeys;
                if (selection && at(selection, "id-field")) return [at(selection, "id-field")];
                return titleName ? [titleName] : [];
            };
            const path = (name) => (name ? sri.staticUrl(name, "transition").path : null);
            const colors = {};
            names(of(calendar, "color-map")).forEach((pair) => {
                const cut = pair.lastIndexOf(":");
                if (cut > 0) colors[pair.slice(0, cut).trim()] = pair.slice(cut + 1).trim();
            });
            // a title, the header's or the default's, as an expression the template evaluates: a placeholder in the literal, replaced after
            const exprs = [];
            const titleOf = (name) => {
                const field = byName[name];
                const sub = field ? first(field, "header-field") || first(field, "default-field") || kids(field, "conditional-field")[0] : null;
                exprs.push(sub ? titleExpr(sub) : "ec.l10n.localize(" + sq(name) + ")");
                return "@@" + (exprs.length - 1) + "@@";
            };
            const withTitles = (literal) => literal.replace(/'@@(\d+)@@'/g, (whole, index) => exprs[Number(index)]);
            // a view's transition: with move-condition an expression the template evaluates over the scope, the path when it holds, else null
            const movePath = (el, name = "transition") => {
                const found = path(of(el, name));
                if (!found || !of(el, "move-condition")) return found;
                exprs.push("(" + held(of(el, "move-condition"), el, "move-condition") + " ? " + sq(found) + " : null)");
                return "@@" + (exprs.length - 1) + "@@";
            };
            // an attribute that is one ${} expression, which the template evaluates over the scope (null when it fails); null for another text
            const wholeExpression = (el, name) => {
                const whole = /^\s*\$\{([\s\S]*)\}\s*$/.exec(of(el, name));
                if (!whole) return null;
                exprs.push("(() => { try { return " + X(whole[1], el, name) + "; } catch { return null; } })()");
                return "@@" + (exprs.length - 1) + "@@";
            };
            // a board's column-labels: value:title pairs with each title localized, or one ${} expression (of what the client's
            // moqui.listViews.labels reads) the template evaluates over the scope, no titles when it fails; pairs with a ${} in them
            // are not expanded (noted, as column-order's are); null when not given
            const columnLabels = (el, name = "column-labels") => {
                if (!of(el, name)) return null;
                const whole = wholeExpression(el, name);
                if (whole) return whole;
                const out = {};
                names(literal(el, name)).filter((pair) => pair.indexOf(":") > 0).forEach((pair) => {
                    const title = pair.slice(pair.indexOf(":") + 1).trim();
                    if (!title) return;
                    exprs.push("ec.l10n.localize(" + sq(title) + ")");
                    Object.defineProperty(out, pair.slice(0, pair.indexOf(":")).trim(),
                        { value: "@@" + (exprs.length - 1) + "@@", enumerable: true, writable: true, configurable: true });
                });
                return out;
            };
            const base = sri.staticUrl(".", "transition").path || "";
            const formRequest = base && base !== "#" ? base.replace(/\/$/, "") + "/actions/" + encodeURIComponent(at(n, "name")) : null;
            const groupNames = [of(board, "group-field")].concat(names(of(board, "group-fields"))).filter((name, index, all) => name && all.indexOf(name) === index);
            const boardCfg = board ? {
                groupField: groupNames[0] || "", titleField: titleName, sumField: of(board, "sum-field") || null, sumFormat: of(board, "sum-format") || null,
                parameterName: of(board, "parameter-name") || null, keyFields: keyFields(board), columnOrder: names(literal(board, "column-order")),
                statusTypeId: literal(board, "status-type-id") || null, statusFlowId: literal(board, "status-flow-id") || null,
                transition: movePath(board), parameters: {}
            } : null;
            if (boardCfg && of(board, "column-labels")) boardCfg.columnLabels = columnLabels(board);
            const calendarCfg = calendar ? {
                startField: at(calendar, "start-field"), endField: of(calendar, "end-field") || null, titleField: of(calendar, "title-field") || titleName,
                colorField: of(calendar, "color-field") || null, allDayField: of(calendar, "all-day-field") || null, resourceField: of(calendar, "resource-field") || null,
                keyFields: keyFields(calendar), modes: names(of(calendar, "modes")), transition: path(of(calendar, "transition")), parameters: {},
                createTransition: path(of(calendar, "create-transition")), createParameters: {}, createScreen: path(of(calendar, "create-screen")),
                colors: Object.keys(colors).length ? colors : null
            } : null;
            if (((board && of(board, "transition")) || (calendar && (of(calendar, "transition") || of(calendar, "create-transition")))) && first(n, "hidden-parameters")) {
                note("view-hidden-parameters", n, "the hidden-parameters of form-list " + at(n, "name") + " are not posted by its board or calendar in a server-static screen");
            }
            // what a change of the lanes or the tree posts too, over the scope: the parameters of its transition (or of its screen) that have
            // a value, and the list's hidden-parameters
            const hidden = lanes || tree ? hiddenEntries(n) : null;
            const posts = (el, name) => {
                const found = of(el, name) ? sri.staticUrl(of(el, name), "transition") : null;
                const given = found ? targetOf(el, withInline(found, found.parameters)) : null;
                if (!given && !hidden) return {};
                exprs.push(layeredInitial([given ? "$mq.given(" + given + ")" : null, hidden]));
                return "@@" + (exprs.length - 1) + "@@";
            };
            // range-find: the rows of the dates shown, from the screen's form request with the range added (no paging)
            if (calendarCfg && of(calendar, "range-find") === "true" && formRequest) {
                Object.assign(calendarCfg, { rangeFind: true, rangeUrl: formRequest, listName: at(n, "list") || null });
            }
            if (boardCfg) {
                // group-fields: the Group by choice; the client asks for the columns of a status field
                if (groupNames.length > 1) boardCfg.groups = groupNames.map((name) => ({ field: name, label: titleOf(name) }));
                // all-rows: every row of the find from the screen's form request (no paging, up to max-rows)
                if (of(board, "all-rows") === "true" && formRequest) {
                    Object.assign(boardCfg, { allRows: true, rowsUrl: formRequest, listName: at(n, "list") || null, maxRows: Number(of(board, "max-rows")) > 0 ? Number(of(board, "max-rows")) : 500 });
                }
            }
            // the tree: the list's columns less the roll-up fields, each titled as its head is; the rows fetched are drawn by the tree slot
            const rollupNames = names(of(tree, "rollup-fields"));
            const treeLists = tree ? (cols || []).map((fields) => fields.filter((field) => rollupNames.indexOf(at(field, "name")) < 0)).filter((fields) => fields.length) : [];
            const treeCfg = tree ? {
                parentField: at(tree, "parent-field"), keyFields: keyFields(tree), childCountField: of(tree, "child-count-field") || null,
                rollups: rollupNames.map((name) => ({ name, label: titleOf(name) })),
                columns: treeLists.map((fields) => ({ fields: fields.map((field) => at(field, "name")), label: titleOf(at(fields[0], "name")), align: columnAlign(fields[0]) })),
                childrenUrl: path(of(tree, "children-transition")) || formRequest, childrenParameters: {}, ancestorUrl: path(of(tree, "ancestor-transition")),
                listName: at(n, "list") || null, transition: movePath(tree), parameters: of(tree, "transition") ? posts(tree, "transition") : {}
            } : null;
            if (treeCfg && of(tree, "confirm-move") === "true") treeCfg.confirmMove = true;
            if (treeCfg && Number(of(tree, "max-level")) > 0) treeCfg.maxLevel = Number(of(tree, "max-level"));
            const stepTitle = of(lanes, "card-title-field") || titleName;
            const text = (name) => { if (!of(lanes, name)) return null; exprs.push(textOf(lanes, name)); return "@@" + (exprs.length - 1) + "@@"; };
            const lanesCfg = lanes ? {
                laneField: of(lanes, "lane-field") || null, titleField: stepTitle, keyFields: keyFields(lanes), nextField: of(lanes, "next-field") || null,
                previousField: of(lanes, "previous-field") || null, dividerField: of(lanes, "divider-field") || null, numberField: of(lanes, "number-field") || null,
                laneOrder: wholeExpression(lanes, "lane-order") || names(literal(lanes, "lane-order")),
                parameterName: of(lanes, "parameter-name") || null, transition: movePath(lanes), parameters: posts(lanes, "transition"),
                linkTransition: movePath(lanes, "link-transition"), linkParameters: posts(lanes, "link-transition"), linkParameterName: of(lanes, "link-parameter-name") || null, linkLabelName: of(lanes, "link-label-name") || null,
                linkScreen: movePath(lanes, "link-screen"), linkScreenParameters: of(lanes, "link-screen") ? posts(lanes, "link-screen") : null,
                createTransition: movePath(lanes, "create-transition"), createScreen: movePath(lanes, "create-screen"),
                createParameters: posts(lanes, of(lanes, "create-screen") ? "create-screen" : "create-transition"), createTitle: text("create-title")
            } : null;
            if (lanesCfg && of(lanes, "lane-labels")) lanesCfg.laneLabels = columnLabels(lanes, "lane-labels");
            const stepNames = names(of(lanes, "card-fields")).length ? names(of(lanes, "card-fields")) : cardNames;
            const peekKeys = keyFields(tree || board || calendar || lanes || n);
            const peekCfg = at(n, "peek-url") && peekKeys.length ? { url: path(at(n, "peek-url")), parameters: {}, keyField: peekKeys[0] } : null;
            return {
                attrs: { ":views": js_(names(of(n, "views"))), ":board": boardCfg ? withTitles(js_(boardCfg)) : null, ":calendar": calendarCfg ? js_(calendarCfg) : null,
                    ":tree": treeCfg ? withTitles(js_(treeCfg)) : null, ":lanes": lanesCfg ? withTitles(js_(lanesCfg)) : null, ":peek": peekCfg ? js_(peekCfg) : null,
                    "views-location": String(base === "#" ? "" : base).replace(/^\/(apps|qapps)(?=\/|$)/, "") + "#" + at(n, "name") },
                card: board || calendar ? { titleName, badgeName: of(board, "badge-field"), cardNames: cardNames.filter((name) => byName[name]) } : null,
                step: lanes ? { titleName: stepTitle, badgeName: of(lanes, "badge-field") || of(board, "badge-field"), cardNames: stepNames.filter((name) => byName[name]) } : null,
                byName, treeLists: tree ? treeLists : null
            };
        };
        // the tree slot (view-tree) over a row's scope, which holds mqTree, the tree's props: the row's cells as the row slot writes them, in
        // a form of the row (none in a multi list), the first cell with the tree's indent and chevron
        const treeSlot = (n, cfg, opened) => {
            const fieldLists = opened.views.treeLists;
            w('<template v-slot:tree="_ctx">');
            push();
            st.inRow = true;
            const multi = st.multi;
            if (multi) Object.assign(st, { inForm: false, multi: false, owner: "" });
            const formOpened = multi ? false : rowFormOpen(n, cfg, kids(n, "field"), opened);
            fieldLists.forEach((fields, index) => {
                w('<div role="gridcell" class="td">');
                if (index === 0) w('<div class="m-tree-cell row no-wrap items-center"><m-tree-lead :t="mqTree.t"></m-tree-lead><div class="m-tree-label">');
                fields.forEach((field) => cellBody(field, (sub) => {
                    if (kids(sub, "ignored").length) return;
                    if (kids(sub, "hidden").length) { subWidgets(sub); return; }
                    w("<div" + A(cellAttrs(sub, field)) + ">");
                    subWidgets(sub);
                    w("</div>");
                }));
                if (index === 0) w("</div></div>");
                w("</div>");
            });
            if (formOpened) w("</m-form>");
            pop();
            w("</template>");
        };
        // the card slot, and the lane slot of a view-lanes: each part of v the field's cell (as the row slot writes it, outside a form), else
        // its value
        const cardSlots = (n, views) => {
            if (views && views.card) cardSlot(n, "card", Object.assign({ byName: views.byName }, views.card));
            if (views && views.step) cardSlot(n, "lane", Object.assign({ byName: views.byName }, views.step));
        };
        const cardSlot = (n, slot, v) => {
            w("<template v-slot:" + slot + '="_ctx">');
            push();
            Object.assign(st, { inRow: true, inForm: false, inCard: true, fieldForm: at(n, "name") + "_card", owner: "" });
            const cell = (name) => {
                const field = v.byName[name];
                if (!field) { if (name) w('<span v-text="' + e("$mq.str(" + scopeRef(name + "_display") + " || " + scopeRef(name) + ")") + '"></span>'); return; }
                cellBody(field, (sub) => {
                    if (kids(sub, "ignored").length || kids(sub, "hidden").length) return;
                    w("<div" + A(cellAttrs(sub, field)) + ">");
                    subWidgets(sub);
                    w("</div>");
                });
            };
            w('<div class="m-card-head row no-wrap"><div class="m-card-title">');
            cell(v.titleName);
            w("</div>");
            if (v.badgeName) { w('<div class="m-card-badge">'); cell(v.badgeName); w("</div>"); }
            w("</div>");
            v.cardNames.forEach((name) => {
                const field = v.byName[name];
                const sub = first(field, "header-field") || first(field, "default-field") || kids(field, "conditional-field")[0];
                w('<div class="m-card-field"><span class="m-card-label m-muted" v-text="' + e(sub ? titleExpr(sub) : sq(name)) + '"></span><span class="m-card-value">');
                cell(name);
                w("</span></div>");
            });
            pop();
            w("</template>");
        };

        const formList = (n, columnFieldLists, allFields) => {
            const cfg = {};
            const name = at(n, "name");
            // the first, second and last rows: the fields' *-row-field widgets over the map-*-row map, in a form when transition-*-row names one
            cfg.special = {};
            ["first", "second", "last"].forEach((kind) => {
                const tag = kind + "-row-field";
                if (allFields.some((f) => { const sub = first(f, tag); return sub && sub.children.length; })) cfg.special[kind] = { tag, transition: at(n, "transition-" + kind + "-row") };
            });
            // focus-field (docs/ui/Qvt-Client.md, Keys): the rows that draw it, in order, a special row only when it is a form of its own
            const focusName = at(n, "focus-field");
            if (focusName) {
                // a sub-node with a widget that takes input (ScreenSupport takesInput; this file has no S)
                const INPUTS = ["text-line", "lookup", "scan-input", "text-area", "drop-down", "check", "radio", "date-time", "date-find", "date-period",
                    "time-range", "range-find", "text-find", "password", "file"];
                const takesInput = (sub) => !!sub && sub.children.some((widget) => INPUTS.includes(widget.name));
                const draws = (kind) => cfg.special[kind] && cfg.special[kind].transition &&
                    allFields.some((f) => at(f, "name") === focusName && takesInput(first(f, kind + "-row-field")));
                const inRows = columnFieldLists.some((fields) => fields.some((f) => at(f, "name") === focusName &&
                    [first(f, "default-field")].concat(kids(f, "conditional-field")).some(takesInput)));
                cfg.focus = { name: focusName, rows: ["first", "second"].filter(draws).concat(inRows ? ["r"] : [], draws("last") ? ["last"] : []) };
            }
            const selection = first(n, "row-selection");
            // condition: evaluated by the template over the scope, as a section's; when it does not hold the list has no selection column,
            // checkbox set or actions (the component has no selection-id-field)
            cfg.selection = selection ? { idField: at(selection, "id-field"), parameter: at(selection, "parameter"), listMode: at(selection, "list-mode") === "true", node: selection,
                condition: at(selection, "condition") } : null;
            const flags = {
                // with the new answers (header-dialog unset is true) only for a list with find widgets in its header fields, as in
                // the server-merged renderer (needHeaderForm), or a list with none would get an empty dialog
                headerDialog: $F.headerDialog(at(n, "header-dialog")) && (!$F.v2 || allFields.some(hasHeaderForm)), savedFinds: at(n, "saved-finds") === "true",
                csv: at(n, "show-csv-button") === "true", xlsx: at(n, "show-xlsx-button") === "true" && ec.screen.isRenderModeValid("xlsx"),
                text: at(n, "show-text-button") === "true", pdf: at(n, "show-pdf-button") === "true", columns: at(n, "select-columns") === "true",
                asks: at(n, "recent-auth") === "true"
            };
            cfg.headerDialog = flags.headerDialog;
            // An aggregated list's sub-list fields are not main columns: they are the columns of the sub-rows under each row (Java's subColInfo).
            const isSub = (field) => at(field, "aggregate") === "sub-list";
            const subLists = columnFieldLists.map((fields) => fields.filter(isSub)).filter((fields) => fields.length);
            columnFieldLists = columnFieldLists.map((fields) => fields.filter((field) => !isSub(field))).filter((fields) => fields.length);
            cfg.subFields = kids(n, "field").filter(isSub).map((field) => at(field, "name"));
            const opened = formListOpen(n, columnFieldLists, cfg);
            const cols = columnFieldLists.map((fields) => columnOf(n, fields));
            const skipHeader = at(n, "skip-header") === "true";
            const headerFields = allFields.filter(hasHeaderWidgets);
            if (!skipHeader) navSlot(n, cols, headerFields, flags);
            if (flags.columns) {
                columnSlots(n, cols, headerFields, flags, cfg);
                if (cfg.selection) selectionSlot(cfg.selection);
                cardSlots(n, opened.views);
                w("</m-static-form-list>\n");
                pop();
                return;
            }
            if (!skipHeader) {
                w('<template v-slot:header="hs">');
                if (headerFields.length && !flags.headerDialog) {
                    push();
                    st.owner = name + "_header";
                    st.fieldForm = name + "_header";
                    st.inForm = true;
                    w("<m-form-link" + A({ name: name + "_header", id: name + "_header", ":action": "hs.action", ":fields-initial": layeredInitial([hiddenEntries(n), initialOf(headerFields, "header-field", [["orderByField", "hs.orderByField"]])]), "v-slot:default": "formProps" }) + ">");
                    cols.forEach((col) => headerCell(col, cfg));
                    w("</m-form-link>");
                    pop();
                } else {
                    push();
                    st.inForm = false;
                    cols.forEach((col) => headerCell(col, cfg));
                    pop();
                }
                w("</template>");
            }
            w('<template v-slot:row="_ctx">');
            push();
            st.inRow = true;
            // the show-total row, which the component draws after the rows, is bold as the server-merged one is
            // in a list with a peek-url the row's index, by which the peek pane finds its key
            // the roving tabindex of the row keys (moqui.listKeys): the first row 0, the others -1, the total row none; the row they act on
            // is aria-selected, or with selection (the component's checkbox set, mqSel) the checked rows are and that row is aria-current
            const ariaSelected = cfg.selection
                ? ' :aria-selected="_moquiRowType === \'total\' ? undefined : (mqSel ? !!mqSel.checkboxStates[rowIndex] : rowIndex === 0) ? \'true\' : \'false\'"' +
                    ' :aria-current="_moquiRowType !== \'total\' && mqSel && rowIndex === 0 ? \'true\' : undefined"'
                : ' :aria-selected="_moquiRowType === \'total\' ? undefined : rowIndex === 0 ? \'true\' : \'false\'"';
            w('<div role="row" class="tr" :class="{\'text-weight-bold m-total-row\': _moquiRowType === \'total\'}"' + (opened.views && at(n, "peek-url") ? ' :data-row="rowIndex"' : "") +
                ' :tabindex="_moquiRowType === \'total\' ? undefined : rowIndex === 0 ? 0 : -1"' + ariaSelected + ">");
            if (cfg.selection) w(selectionCell(cfg.selection));
            const formOpened = rowFormOpen(n, cfg, kids(n, "field"), opened);
            columnFieldLists.forEach((fields) => {
                w('<div role="gridcell" class="td">');
                fields.forEach((field) => {
                    cellBody(field, (sub) => {
                        if (kids(sub, "ignored").length) return;
                        if (kids(sub, "hidden").length) { subWidgets(sub); return; }
                        w("<div" + A(cellAttrs(sub, field)) + ">");
                        subWidgets(sub);
                        w("</div>");
                    });
                });
                w("</div>");
            });
            if (formOpened) w("</m-form>");
            w("</div>");
            // fields with only a hidden widget are not in a column but their values still start the form
            pop();
            w("</template>");
            Object.keys(cfg.special).forEach((kind) => {
                const { tag, transition } = cfg.special[kind];
                w('<template v-slot:row_' + kind + '="_ctx">');
                push();
                Object.assign(st, { inRow: false, inForm: !!transition, fieldForm: name + "_" + kind, owner: "" });
                w('<div role="row" class="tr ' + kind + '">' + (!cfg.selection ? "" : cfg.selection.condition ?
                    '<div role="gridcell" class="td" v-if="' + e(held(cfg.selection.condition, cfg.selection.node, "condition")) + '">&nbsp;</div>' : '<div role="gridcell" class="td">&nbsp;</div>'));
                columnFieldLists.forEach((fields) => { w('<div role="gridcell" class="td">'); fields.forEach((field) => specialCell(field, tag)); w("</div>"); });
                w("</div>");
                pop();
                w("</template>");
            });
            if (subLists.length) subSlots(subLists);
            if (cfg.selection) selectionSlot(cfg.selection);
            cardSlots(n, opened.views);
            if (opened.views && opened.views.treeLists) treeSlot(n, cfg, opened);
            w("</m-static-form-list>\n");
            pop();
        };

        const containerOpen = (n) => {
            const out = { class: at(n, "style") || null };
            if (isDynamic(out.class || "")) { out[":class"] = exp(out.class, n, "style", false); delete out.class; }
            plainAttr(out, "id", at(n, "id"), n);
            w("<" + (at(n, "type") || "div") + A(out) + ">");
        };
        // The key a box's state is remembered by (ScreenQvt.js screenKey): the screen that holds it, as the template is built.
        const screenKey = () => {
            const location = String((sri.getActiveScreenDef() || {}).location || "");
            let hash = 0x811c9dc5;
            for (let i = 0; i < location.length; i++) hash = Math.imul(hash ^ location.charCodeAt(i), 0x01000193) >>> 0;
            return location ? "s" + hash.toString(36) : null;
        };
        const boxOpen = (n, header) => {
            const out = { ...(isDynamic(at(n, "type")) ? { ":type": exp(at(n, "type"), n, "type", false) } : { type: at(n, "type") || "default" }), ":initial-open": at(n, "initial") === "closed" ? "false" : null, "memory-key": at(n, "id") ? screenKey() : null };
            plainAttr(out, "id", at(n, "id"), n);
            if (header && at(header, "title")) out[":title"] = exp(at(header, "title"), header, "title", true);
            w("<m-container-box" + A(out) + ">");
        };
        // A form-list with its columns given as field names.
        const formListWith = (n, columnNames) => {
            relink(n, null);
            const fields = kids(n, "field");
            const byName = {};
            fields.forEach((field) => { byName[at(field, "name")] = field; });
            formList(n, columnNames.map((column) => column.map((name) => byName[name]).filter((field) => field)), fields);
        };

        // ---- the shell ----

        // The screen context of the suite shell (the context element): an m-screen-context whose attributes are bound over the
        // scope (R18), so the root registers the record of the data the screen loaded. The title is localized, as ScreenQvt.js does.
        const screenContext = (n) => {
            const out = {};
            plainAttr(out, "record-entity", at(n, "record-entity"), n);
            plainAttr(out, "record-id", at(n, "record-id"), n);
            textAttr(out, "title", at(n, "title"), n, true);
            plainAttr(out, "selection-form", at(n, "selection-form"), n);
            if (at(n, "state")) out[":state"] = X(at(n, "state"), n, "state");
            w("<m-screen-context" + A(out) + "></m-screen-context>\n");
        };

        // The record panels (IronStone R5) as ScreenQvt.js writes them, the record and the hints bound over the scope (R18), so
        // m-chatter and m-record-files load the theme's subscreen for the record of the data the screen loaded.
        const recordPanel = (tag, n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            plainAttr(out, "record-entity", at(n, "record-entity"), n);
            plainAttr(out, "record-id", at(n, "record-id"), n);
            plainAttr(out, "default-tab", at(n, "default-tab"), n);
            plainAttr(out, "hide", at(n, "hide"), n);
            plainAttr(out, "class", at(n, "style"), n);
            w(withCondition(n, "<" + tag + A(out) + "></" + tag + ">\n"));
        };
        const chatter = (n) => recordPanel("m-chatter", n);
        const recordFiles = (n) => recordPanel("m-record-files", n);

        // html-view as ScreenQvt.js writes it, the html and text bound over the scope (the screen's data), allow-remote and
        // cid-map expressions of it, the condition a v-if.
        const htmlView = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            plainAttr(out, "html", at(n, "html"), n);
            plainAttr(out, "text", at(n, "text"), n);
            if (at(n, "allow-remote")) out[":allow-remote"] = "!!" + X(at(n, "allow-remote"), n, "allow-remote");
            if (at(n, "cid-map")) out[":cid-map"] = X(at(n, "cid-map"), n, "cid-map");
            if (at(n, "collapse-quotes") === "false") out[":collapse-quotes"] = "false";
            if (at(n, "dark") && at(n, "dark") !== "auto") out.dark = at(n, "dark");
            plainAttr(out, "class", at(n, "style"), n);
            w(withCondition(n, "<m-html-view" + A(out) + "></m-html-view>\n"));
        };

        // A markdown-view as ScreenQvt.js writes it, the text and base path bound over the scope.
        const markdownView = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            plainAttr(out, "text", at(n, "text"), n);
            plainAttr(out, "base-path", at(n, "base-path"), n);
            if (at(n, "heading-prefix") && at(n, "heading-prefix") !== "md-") plainAttr(out, "heading-prefix", at(n, "heading-prefix"), n);
            if (at(n, "strip-title")) textAttr(out, "strip-title", at(n, "strip-title"), n, true);
            if (at(n, "wiki-links") === "true") out[":wiki-links"] = "true";
            plainAttr(out, "class", at(n, "style"), n);
            w(withCondition(n, "<m-markdown" + A(out) + "></m-markdown>\n"));
        };

        // A code-view as ScreenQvt.js writes it, the text, language and file name bound over the scope.
        const codeView = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            plainAttr(out, "text", at(n, "text"), n);
            plainAttr(out, "language", at(n, "language"), n);
            plainAttr(out, "file-name", at(n, "file-name"), n);
            if (at(n, "line-numbers") === "false") out[":line-numbers"] = "false";
            plainAttr(out, "highlight-lines", at(n, "highlight-lines"), n);
            plainAttr(out, "class", at(n, "style"), n);
            w(withCondition(n, "<m-code" + A(out) + "></m-code>\n"));
        };

        const reportWidget = (n) => {
            const dashboard = n.name === "report-dashboard", tag = dashboard ? "m-dashboard" : "m-report-panel";
            const out = {};
            plainAttr(out, "id", at(n,"id"), n);
            for (const name of dashboard ? ["dashboard","frames"] : ["frame","panel"]) {
                if (at(n,name)) out[":"+name] = X(at(n,name),n,name);
            }
            if (at(n,"title")) textAttr(out,"title",at(n,"title"),n,true);
            w(withCondition(n,"<"+tag+A(out)+"></"+tag+">"));
        };

        // A map-view as ScreenQvt.js writes it: its configuration an object of the attributes bound over the scope (texts as
        // expanded, record-key and points as expressions), which m-map checks as it does a server's (moqui.map.normalizeConfig:
        // WGS84, longitude first, a bad point left out); the condition a v-if.
        const mapView = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            const parts = [];
            const textPart = (into, key, name) => { if (!blank(at(n, name))) into.push(sq(key) + ":" + exp(at(n, name), n, name, false)); };
            const exprPart = (into, key, name) => { if (!blank(at(n, name))) into.push(sq(key) + ":" + X(at(n, name), n, name)); };
            [["profileId", "profile"], ["layers", "layers"], ["center", "center"], ["zoom", "zoom"], ["extent", "extent"], ["projection", "projection"],
                ["adapter", "adapter"], ["addressPurpose", "address-purpose"], ["pickForm", "pick-form"]].forEach(([key, name]) => textPart(parts, key, name));
            exprPart(parts, "recordKey", "record-key");
            exprPart(parts, "features", "features");
            const point = [];
            [["lon", "longitude"], ["lat", "latitude"], ["label", "label"], ["precision", "precision"], ["source", "source"]].forEach(([key, name]) => textPart(point, key, name));
            const plain = blank(at(n, "longitude")) && blank(at(n, "latitude")) ? "" : "{" + point.join(",") + "}";
            const list = blank(at(n, "points")) ? "" : "(" + X(at(n, "points"), n, "points") + "||[])";
            if (plain || list) parts.push(sq("points") + ":[" + plain + "]" + (list ? ".concat(" + list + ")" : ""));
            const pick = at(n, "pick");
            if (pick && isDynamic(pick)) parts.push(sq("pick") + ":String(" + exp(pick, n, "pick", false) + ")==='true'");
            else if (pick === "true") parts.push(sq("pick") + ":true");
            out[":config"] = "{" + parts.join(",") + "}";
            if (at(n, "config-transition")) {
                const found = sri.staticUrl(at(n, "config-transition"), "transition");
                if (found && found.path && found.path !== "#") out["config-url"] = found.path;
            }
            plainAttr(out, "height", at(n, "height"), n);
            plainAttr(out, "class", at(n, "style"), n);
            w(withCondition(n, "<m-map" + A(out) + "></m-map>\n"));
        };

        // ---- dashboards ----

        // A number-card as ScreenQvt.js writes it, its attributes bound over the scope as a label's text is: the title localized,
        // the value, delta and icon expanded, the link a screen link (a plain anchor, external, to something other than a screen).
        const cardLink = (out, n) => {
            if (at(n, "link") && isDynamic(at(n, "link"))) {
                // known only in the browser: resolved against this screen there; m-link follows an external one as an anchor
                out[":href"] = dynamicPath(n, "link");
            } else if (at(n, "link")) {
                const found = sri.staticUrl(at(n, "link"), "transition");
                const toAlias = !!(found && found.screenPath);
                const navPath = toAlias ? found.screenPath : (found ? found.path : "");
                const navParams = withInline(found, toAlias ? found.screenParameters : (found ? found.parameters : null), toAlias);
                out[":href"] = found ? urlOf(n, navPath, null, navParams) : exp(at(n, "link"), n, "link", false);
                if (!(found && found.screenUrl)) out.external = true;
            }
        };
        const numberCard = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            textAttr(out, "title", at(n, "title"), n, true);
            plainAttr(out, "value", at(n, "value"), n);
            plainAttr(out, "delta", at(n, "delta"), n);
            if (at(n, "delta-good")) out["delta-good"] = at(n, "delta-good");
            plainAttr(out, "icon", at(n, "icon"), n);
            cardLink(out, n);
            if (at(n, "size")) out.size = at(n, "size");
            plainAttr(out, "sparkline", at(n, "sparkline"), n);
            plainAttr(out, "class", at(n, "style"), n);
            w(withCondition(n, "<m-number-card" + A(out) + "></m-number-card>\n"));
        };
        // A status-chip as ScreenQvt.js writes it (Big-Reviews1 5.1), bound over the scope: the text as the q-chip's label, localized
        // as a label's text, the color a bound class beside the chip's own, checked against the color-name pattern in the browser
        // as the server checks it (grey-7 for anything else; a filled chip has none), the status id as data-status, an icon only when it is an icon name;
        // nothing when the text is empty. A literal status-id with no text or color is read as the template is made (StatusItem
        // is configuration, statusChipFn); a status-id expression with no text shows the id, and with no color is grey-7, as the
        // browser holds no StatusItem (noted).
        const COLOR_NAME = /^[a-z]+(?:-[a-z]+)*(?:-\d{1,2})?$/;
        const ICON_NAME = /^[a-z0-9_-]+$/;
        const statusChip = (n) => {
            const [style, boundStyle] = styleOf(n);
            const filled = at(n, "look") === "filled";
            const color = at(n, "color");
            const id = at(n, "status-id");
            let resolved = null;
            if (!blank(id) && !isDynamic(id) && (blank(at(n, "text")) || (blank(color) && !filled))) {
                try {
                    resolved = statusChipFn(ec, null, null, id);
                } catch (err) {
                    ec.logger.error("status-chip: status " + id + " was not read, its id is shown: " + err);
                }
            }
            let colorClass = null;
            let boundColor = null;
            if (filled) {
                // Quasar's own grey
            } else if (!blank(color) && isDynamic(color)) {
                boundColor = "((c)=>'text-'+(" + COLOR_NAME + ".test(c)?c:'grey-7'))(String(" + exp(color, n, "color", false) + "??'').trim())";
            } else colorClass = "text-" + (!blank(color) ? (COLOR_NAME.test(color) ? color : "grey-7") : resolved ? resolved.color : "grey-7");
            const out = { dense: at(n, "size") !== "md" || null, square: true, class: cls(filled ? "q-ma-none" : "q-ma-none m-tonal", colorClass, style),
                ":class": boundStyle && boundColor ? "[" + boundStyle + "," + boundColor + "]" : boundStyle || boundColor };
            plainAttr(out, "id", at(n, "id"), n);
            plainAttr(out, "data-status", id, n);
            const icon = at(n, "icon");
            if (!blank(icon) && isDynamic(icon)) out[":icon"] = "((i)=>" + ICON_NAME + ".test(i)?i:undefined)(String(" + exp(icon, n, "icon", false) + "??''))";
            else if (!blank(icon) && ICON_NAME.test(icon)) out.icon = icon;
            let text;
            if (!blank(at(n, "text"))) text = textOf(n);
            else if (resolved) text = sq(resolved.text);
            else if (!blank(id)) {
                note("status-chip-status", n, "status-chip with a status-id expression and no text shows the id");
                text = exp(id, n, "status-id", false);
            } else return;
            if (!blank(id) && isDynamic(id) && blank(color) && !filled) {
                note("status-chip-status", n, "status-chip with a status-id expression and no color is grey-7");
            }
            out[":label"] = text;
            const tooltip = {};
            if (at(n, "tooltip")) textAttr(tooltip, "text", at(n, "tooltip"), n, true);
            const tip = tooltip[":text"] ? '<q-tooltip v-text="' + e(tooltip[":text"]) + '"></q-tooltip>' : tooltip.text ? "<q-tooltip>" + e(tooltip.text) + "</q-tooltip>" : "";
            const shown = '<template v-if="' + e("String(" + text + "??'').trim()") + '"><q-chip' + A(out) + ">" + tip + "</q-chip></template>";
            w(withCondition(n, shown));
        };

        // A nav-card as ScreenQvt.js writes it, bound over the scope as a number-card: the title and the text localized, the link
        // a screen link; its child links follow in the default slot, each a text link (st.textLinks), and a condition is a v-if
        // around the card.
        const navCardOpen = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            textAttr(out, "title", at(n, "title"), n, true);
            textAttr(out, "text", at(n, "text"), n, true);
            plainAttr(out, "icon", at(n, "icon"), n);
            cardLink(out, n);
            if (at(n, "size")) out.size = at(n, "size");
            plainAttr(out, "class", at(n, "style"), n);
            w((at(n, "condition") ? '<template v-if="' + e(X(at(n, "condition"), n, "condition")) + '">' : "") + "<m-nav-card" + A(out) + ">");
            st.textLinks = true;
        };
        const navCardClose = (n) => {
            st.textLinks = false;
            w("</m-nav-card>" + (at(n, "condition") ? "</template>" : "") + "\n");
        };
        // status-bar as ScreenQvt.js writes it, the attributes bound over the scope; the browser asks the root screen's statusBar
        // transition for the flow of the status (m-status-bar barUrl), as the data is not in the template.
        const statusBar = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            plainAttr(out, "status-id", at(n, "status-id"), n);
            plainAttr(out, "status-type-id", at(n, "status-type-id"), n);
            plainAttr(out, "status-flow-id", at(n, "status-flow-id"), n);
            // a comma list, or one ${} expression of a list
            const listAttr = (key) => {
                const text = at(n, key);
                if (!text) return;
                const whole = /^\s*\$\{([\s\S]*)\}\s*$/.exec(text);
                if (whole) out[":" + key] = X(whole[1], n, key);
                else plainAttr(out, key, text, n);
            };
            listAttr("stages");
            listAttr("allowed-status-ids");
            // labels: one ${} expression over the scope (no titles when it fails), or value:title pairs, each title localized, as
            // [value, title] pairs m-status-bar reads with moqui.listViews.labels. Pairs with a ${} in them are expanded over the scope
            // as a whole first and then split, as the server does (ScreenSupport columnLabelsCode)
            const labels = at(n, "labels");
            if (labels) {
                const whole = /^\s*\$\{([\s\S]*)\}\s*$/.exec(labels);
                if (whole) out[":labels"] = "(() => { try { return " + X(whole[1], n, "labels") + "; } catch { return null; } })()";
                else if (isDynamic(labels)) {
                    out[":labels"] = "String(" + exp(labels, n, "labels", false) + ").split(',').filter((p) => p.indexOf(':') > 0)" +
                        ".map((p) => [p.slice(0, p.indexOf(':')).trim(), ec.l10n.localize(p.slice(p.indexOf(':') + 1).trim())])";
                } else {
                    const pairs = labels.split(",").map((pair) => pair.trim()).filter((pair) => pair.indexOf(":") > 0).map((pair) => {
                        const title = pair.slice(pair.indexOf(":") + 1).trim();
                        return title ? "[" + sq(pair.slice(0, pair.indexOf(":")).trim()) + ",ec.l10n.localize(" + sq(title) + ")]" : null;
                    }).filter((pair) => pair);
                    if (pairs.length) out[":labels"] = "[" + pairs.join(",") + "]";
                }
            }
            const readOnly = at(n, "read-only");
            if (readOnly && isDynamic(readOnly)) out[":read-only"] = "String(" + exp(readOnly, n, "read-only", false) + ")==='true'";
            else if (readOnly === "true") out["read-only"] = true;
            if (at(n, "transition")) {
                const found = sri.staticUrl(at(n, "transition"), "transition");
                if (found && found.path && found.path !== "#") {
                    out.action = found.path;
                    out[":parameters"] = allParams(n, null, withInline(found, []));
                }
            }
            if (at(n, "parameter-name") && at(n, "parameter-name") !== "statusId") out["parameter-name"] = at(n, "parameter-name");
            if (at(n, "title")) textAttr(out, "title", at(n, "title"), n, true);
            if (at(n, "confirm") && isDynamic(at(n, "confirm"))) out[":confirm"] = "String(" + exp(at(n, "confirm"), n, "confirm", false) + ") !== 'false'";
            else if (at(n, "confirm") === "false") out[":confirm"] = "false";
            // the keys of its buttons by status (fixed text, as a shortcut; m-status-bar reads the pairs)
            if (at(n, "shortcuts") && !st.inList) out.shortcuts = at(n, "shortcuts");
            plainAttr(out, "class", at(n, "style"), n);
            w(withCondition(n, "<m-status-bar" + A(out) + "></m-status-bar>\n"));
        };
        // container-split as ScreenQvt.js writes it; the selection is read from the URL in the browser, so nothing here is data.
        const splitOpen = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            ["side-width", "min-main", "select-parameter", "height"].forEach((name) => { if (at(n, name)) out[name] = at(n, name); });
            if (at(n, "side-position") === "right") out["side-position"] = "right";
            textAttr(out, "back-text", at(n, "back-text"), n, true);
            plainAttr(out, "class", at(n, "style"), n);
            w("<m-container-split" + A(out) + ">");
        };
        // The grid of a dashboard, as ScreenQvt.js writes it.
        const dashboardOpen = (n) => {
            const out = {};
            plainAttr(out, "id", at(n, "id"), n);
            const style = at(n, "style") || "";
            // q-mx-sm: the 8px sides that keep the cards flush with the boxes (which carry q-ma-sm)
            if (isDynamic(style)) out[":class"] = "'m-dashboard q-mx-sm '+" + exp(style, n, "style", false);
            else out.class = cls("m-dashboard", "q-mx-sm", style || null);
            const minWidth = parseInt(at(n, "min-width") || "", 10);
            if (minWidth > 0) out.style = "--m-dashboard-min:" + minWidth + "px";
            w("<div" + A(out) + ">");
        };

        const h = {
            containerOpen, boxOpen, formListWith, paramsOf, allParams,
            reset, enter, leave, push, pop, e, A, cls, at, X, exp, st, sq, w, note, vIf, vFor, withCondition, urlOf, textOf,
            containerDialog, dynamicDialog, dynamicContainer, tree, subscreensPanel, subscreensTabs, image, label: labelWidget,
            link: (n, inField) => link(n, inField), editable, formSingle, formList, rowOpen, colOpen, fieldGroup, fieldGroupClose, quasarColor,
            split, js: js_, widgetFns, imageTag, xmlCondition, sectionPaginateOf, sectionIterateOpen, buttonMenuOpen, buttonMenuItem, buttonMenuClose, screenContext,
            numberCard, navCardOpen, navCardClose, dashboardOpen, chatter, recordFiles, splitOpen, htmlView, markdownView, statusBar,
            statusChip, codeView, reportWidget, mapView
        };
        Object.defineProperty(globalThis, "$mqQvtS", { value: h, configurable: true });
    };

    const runtime = "(" + runtimeFunction.toString() + ")((" + S.renderModeHelpers.toString() + ")(), " + S.statusChipFn + ", " + S.formDefaultsSource() + ");";
    // a unit keeps the render state of the unit around it and gives it back when it ends, as ScreenQvt.js
    const prelude = "const $s = globalThis.$mqQvtS;\n$s.enter($depth);\ntry {\n";
    const epilogue = "} finally {\n$s.leave($depth);\n}\n";

    // ---- macros ----

    const call = (name, node, withChildren) => `$s.${name}(${wlit(node, withChildren)});\n`;
    const write = (text) => `sri.write(${lit(text)});\n`;

    // The condition of a section as code for the unit: the attribute, an expression element alone, or the condition element compiled at
    // render time by $s.xmlCondition (and, or, not, compare, expression). "" is no condition.
    const conditionCode = (node) => {
        if (attr(node, "condition")) return lit(attr(node, "condition"));
        const element = child(node, "condition");
        if (!element) return "";
        if (element.children.length === 1 && element.children[0].name === "expression" && !element.children[0].children.length) return lit((element.children[0].text || "").trim());
        return `$s.xmlCondition(${wlit(element)}, ${wlit(node, false)})`;
    };

    // Whether widgets are those of a section or loop in a button-menu: each of them is an item of the menu then.
    const menuWidgets = (node) => {
        let at = node.parent;
        while (at && ["section", "section-iterate", "widgets", "fail-widgets"].includes(at.name)) at = at.parent;
        return !!at && at.name === "button-menu";
    };
    const menuItems = (kids) => kids.map((kid) => S.menuSectionNames.includes(kid.name) ? kid.source || ""
        : `sri.write($s.buttonMenuItem(${wlit(kid, false)}));\n${kid.source || ""}sri.write("</q-item-section></q-item>");\n`).join("");
    const widgetsMacro = stmt((node, children) => (menuWidgets(node) ? menuItems(node.children) : children));

    const sectionMacro = stmt((node) => {
        const widgets = child(node, "widgets");
        const fail = child(node, "fail-widgets");
        const condition = conditionCode(node);
        const body = widgets ? widgets.source || "" : "";
        if (!condition) return aiOffWrap(node, "section", body);
        return aiOffWrap(node, "section", `{\nconst $cond = ${condition};\nif ($cond) sri.write($s.vIf(${wlit(node, false)}, $cond));\n${body}if ($cond) {\nsri.write("</template>");\n` +
            (fail ? `sri.write("<template v-else>");\n${fail.source || ""}sri.write("</template>");\n` : "") + "}\n}\n");
    });

    // ai-opt-out on a section or screen: its template in a display:contents div with data-ai-opt-out (ScreenQvt.js aiOffWrap)
    const aiOffWrap = (node, kind, code) => (attr(node, "ai-opt-out") === "true" && code
        ? `sri.write('<div class="m-ai-opt-out" data-ai-opt-out="${kind}">');\n${code}\nsri.write("</div>");\n` : code);

    const sectionIterateMacro = stmt((node) => {
        const widgets = child(node, "widgets");
        const fail = child(node, "fail-widgets");
        const condition = conditionCode(node);
        let code = "";
        if (attr(node, "paginate")) code += `sri.write($s.sectionPaginateOf(${wlit(node, false)}));\n`;
        code += `sri.write($s.sectionIterateOpen(${wlit(node, false)}));\n`;
        if (condition) code += `const $cond = ${condition};\nif ($cond) sri.write($s.vIf(${wlit(node, false)}, $cond));\n`;
        code += widgets ? widgets.source || "" : "";
        if (condition) {
            code += `if ($cond) {\n`;
            if (fail) code += `sri.write("</template><template v-else>");\n${fail.source || ""}`;
            code += `sri.write("</template>");\n}\n`;
        }
        return aiOffWrap(node, "section", "{\n" + code + `sri.write("</m-scope></template>");\n}\n`);
    });

    const containerMacro = stmt((node, children) => `$s.containerOpen(${wlit(node, false)});\n${children}sri.write(${lit(`</${attr(node, "type") || "div"}>\n`)});\n`);

    const containerBoxMacro = stmt((node) => {
        const header = child(node, "box-header");
        const body = child(node, "box-body");
        const nopad = child(node, "box-body-nopad");
        const toolbar = child(node, "box-toolbar");
        // a condition is a v-if over the box, as a section's (sectionMacro)
        const condition = attr(node, "condition");
        return (condition ? `sri.write($s.vIf(${wlit(node, false)}, ${lit(condition)}));\n` : "") + `$s.boxOpen(${wlit(node, false)}, ${header ? wlit(header, false) : "null"});\n` +
            (header ? `sri.write("<template v-slot:header>");\n${header.source || ""}sri.write("</template>");\n` : "") +
            (toolbar ? `sri.write("<template v-slot:toolbar>");\n${toolbar.source || ""}sri.write("</template>");\n` : "") +
            (body ? `sri.write(${lit(`<m-box-body${attr(body, "height") ? ` height="${attr(body, "height")}"` : ""}>`)});\n${body.source || ""}sri.write("</m-box-body>");\n` : "") +
            (nopad ? nopad.source || "" : "") + `sri.write("</m-container-box>\\n");\n` + (condition ? `sri.write("</template>");\n` : "");
    });

    // A dashboard's children each in a cell of the grid; a cell whose child is not shown is hidden by the style sheet.
    const dashboardMacro = stmt((node) => `$s.dashboardOpen(${wlit(node, false)});\n` +
        node.children.map((kid) => write(`<div class="m-dashboard-item${kid.name === "section-iterate" ? " m-dashboard-each" : ""}">`) +
            (kid.source || "") + write("</div>")).join("") + write("</div>\n"));

    // A container-row writes its children in order: each row-col its column, and a section-iterate the row-col elements of its
    // widgets (a column per entry), as ScreenQvt.js.
    // m-row-gutter cancels the columns' q-px-xs on the outside (the Quasar gutter pattern; this build's q-gutter-x-*
    // rules are left-only, so the row margin is the one rule in the style sheet), keeping the boxes flush with the
    // full-width boxes above and below.
    const containerRowMacro = stmt((node, children) => `$s.rowOpen("row m-row-gutter", ${lit(attr(node, "style"))}${attr(node, "id") ? ", " + wlit(node, false) : ""});\n${children}sri.write("</div>\\n");\n`);
    const rowColMacro = stmt((node, children) => `$s.colOpen(${wlit(node, false)}, false);\n${children}sri.write("</div>");\n`);

    const containerSplitMacro = stmt((node) => {
        const part = (name) => { const kid = child(node, name); return kid ? kid.source || "" : ""; };
        return `$s.splitOpen(${wlit(node, false)});\n` + write("<template v-slot:side>") + part("split-side") +
            write("</template><template v-slot:main>") + part("split-main") + write("</template></m-container-split>\n");
    });

    const containerPanelMacro = stmt((node) => {
        const part = (name) => { const kid = child(node, name); return kid ? kid.source || "" : ""; };
        const sized = (name, cls) => {
            const kid = child(node, name);
            return kid ? `sri.write(${lit(`<div class="${cls}" style="width:${attr(kid, "size") || "180"}px;">`)});\n${kid.source || ""}sri.write("</div>");\n` : "";
        };
        const centerClass = child(node, "panel-left") ? (child(node, "panel-right") ? "container-panel-center-both" : "container-panel-center-left") :
            (child(node, "panel-right") ? "container-panel-center-right" : "container-panel-center-only");
        return write(`<div${attr(node, "id") ? ` id="${attr(node, "id")}"` : ""} class="container-panel-outer">`) +
            (child(node, "panel-header") ? write('<div class="container-panel-header">') + part("panel-header") + write("</div>") : "") +
            write('<div class="container-panel-middle">') + sized("panel-left", "container-panel-left") + write(`<div class="${centerClass}">`) + part("panel-center") + write("</div>") +
            sized("panel-right", "container-panel-right") + write("</div>") +
            (child(node, "panel-footer") ? write('<div class="container-panel-footer">') + part("panel-footer") + write("</div>") : "") + write("</div>\n");
    });

    const containerDialogMacro = stmt((node, children) => `{\n    const $c = $s.containerDialog(${wlit(node, false)});\n${children}    sri.write("</m-container-dialog>" + $c + "\\n");\n}\n`);

    const buttonMenuMacro = stmt((node) => {
        const image = child(node, "image");
        const items = node.children.filter((kid) => kid.name !== "image" && kid.name !== "parameter");
        return `{\nconst $bm = $s.buttonMenuOpen(${wlit(node, false)}, ${image ? wlit(image) : "null"});\nif ($bm) {\nsri.write($bm);\n` +
            menuItems(items) +
            `sri.write($s.buttonMenuClose(${wlit(node, false)}));\n}\n}\n`;
    });

    const formSingleMacro = stmt((node) => `$s.formSingle(${wlit(node, true)});\n`);

    const formListMacro = stmt((node) => {
        // The columns are lists of field names, and the runtime finds the fields in the form it is given.
        const call = (type) => `$s.formListWith(${wlit(node, true)}, ${JSON.stringify(S.formListColumns(node, type).map((column) => column.map((field) => attr(field, "name"))))});\n`;
        const types = [];
        childrenNamed(node, "columns").forEach((columns) => { const type = attr(columns, "type"); if (type && !types.includes(type)) types.push(type); });
        if (!types.length) return call(null);
        // columns type="mobile": the template is the same for every request, so it holds the list of each type and the client shows the one
        // of the _uiType it asks with (moqui.loadComponent sends mobile below 600 px; the screen package has the parameter), as the merged
        // render picks it on the server
        let code = "";
        types.forEach((type, index) => {
            code += `sri.write(${lit(`<template v-${index ? "else-if" : "if"}="_uiType === ${JSON.stringify(type).replace(/"/g, "'")}">`)});\n${call(type)}sri.write("</template>");\n`;
        });
        return code + `sri.write("<template v-else>");\n${call(null)}sri.write("</template>");\n`;
    });

    const typeMatches = (type) => !type || type === "any" || S.renderModeTypeMatches(type, MODE);

    const textMacro = stmt((node) => {
        if (!typeMatches(attr(node, "type"))) return "";
        const inline = node.text || "";
        let code = "";
        if (attr(node, "location")) code += `sri.staticNote("text", "text", ${lit("text at " + attr(node, "location") + " is not written")});\n`;
        if (inline.trim() !== "") {
            const template = attr(node, "template");
            if (template === "true" || (template !== "false" && (inline.indexOf("${") >= 0 || inline.indexOf("<#") >= 0))) {
                code += `sri.staticNote("text", "text", "an inline text template has request data");\n`;
            } else code += `sri.write(${lit(inline)});\n`;
        }
        return code;
    });

    const renderModeMacro = stmt((node) => {
        const chosen = S.chooseRenderModeText(node, MODE);
        return chosen ? chosen.source || "" : "";
    });

    const linkMacro = stmt((node) => `$s.link(${wlit(node, true)}, ${!!(node.parent && node.parent.name.endsWith("-field"))});\n`);
    const widget = (name, withChildren) => stmt((node) => call(name, node, withChildren));
    // A nav-card: the card, then its child links in its default slot.
    const navCardMacro = stmt((node, children) => `$s.navCardOpen(${wlit(node, false)});\n${children}$s.navCardClose(${wlit(node, false)});\n`);
    const noteMacro = (kind, what) => stmt((node) => `sri.staticNote(${lit(kind)}, ${lit(node.name)}, ${lit(what + " " + (attr(node, "name") || attr(node, "location")) + " was not resolved")});\n`);

    const macros = Object.assign({}, noops(S.allElements), noops(["condition", "actions"]), {
        // an element no macro names: the walker logs it and writes Java's placeholder, as the merged qvt does
        "@element": stmt((node) => S.unknownElementCode(MODE, node.name)),
        "screen": stmt((node, children) => aiOffWrap(node, "screen", children)),
        "widgets": widgetsMacro,
        "fail-widgets": widgetsMacro,
        "dynamic-form": widgetsMacro,
        "subscreens-menu": widget("subscreensTabs", false),
        "subscreens-panel": widget("subscreensPanel", false),
        "subscreens-active": stmt(() => write("<m-subscreens-active></m-subscreens-active>")),
        "section": sectionMacro,
        "section-iterate": sectionIterateMacro,
        "section-include": noteMacro("section-include", "section-include"),
        "include-screen": noteMacro("include-screen", "include-screen"),
        "render-mode": renderModeMacro,
        "text": textMacro,
        "render-dynamic-form": noteMacro("dynamic-form", "form"),
        "form-for-user": stmt((node, children) => children),

        "container": containerMacro,
        "container-box": containerBoxMacro,
        "box-header": widgetsMacro,
        "box-toolbar": widgetsMacro,
        "box-body": widgetsMacro,
        "box-body-nopad": widgetsMacro,
        "container-row": containerRowMacro,
        "row-col": rowColMacro,
        "container-panel": containerPanelMacro,
        "container-split": containerSplitMacro,
        "split-side": widgetsMacro,
        "split-main": widgetsMacro,
        "panel-header": widgetsMacro,
        "panel-left": widgetsMacro,
        "panel-center": widgetsMacro,
        "panel-right": widgetsMacro,
        "panel-footer": widgetsMacro,
        "container-dialog": containerDialogMacro,
        "dynamic-container": widget("dynamicContainer", true),
        "dynamic-dialog": widget("dynamicDialog", true),
        "button-menu": buttonMenuMacro,
        "menu-item": stmt(() => ""),
        "tree": widget("tree", true),
        "link": linkMacro,
        "image": widget("image", true),
        "label": widget("label", false),
        "editable": widget("editable", true),
        "context": widget("screenContext", false),
        "report-panel": widget("reportWidget", false),
        "report-dashboard": widget("reportWidget", false),
        // Computed for the viewer on each request, so a screen with one is not a static template (it renders server-merged).
        "report-embed": stmt(() => { throw new Error("report-embed renders data for the viewer, which a static template does not hold"); }),
        "dashboard": dashboardMacro,
        "number-card": widget("numberCard", false),
        "nav-card": navCardMacro,
        "status-bar": widget("statusBar", true),
        "status-chip": widget("statusChip", false),
        "chatter": widget("chatter", false),
        "record-files": widget("recordFiles", false),
        "html-view": widget("htmlView", false),
        "markdown-view": widget("markdownView", false),
        "code-view": widget("codeView", false),
        "map-view": widget("mapView", false),
        "form-single": formSingleMacro,
        "form-list": formListMacro
    });

    // Forms, links and the like are read whole by the runtime, so the walker does not descend into them. A section and its
    // widgets are walked, so the template of a section is the code of its children.
    const opaque = S.opaqueElements
        .filter((name) => !["section", "section-iterate", "section-include", "button-menu", "row-selection", "action"].includes(name))
        .concat(["condition", "actions", "form-single", "form-list", "link", "image", "label", "status-chip", "editable", "dynamic-container", "dynamic-dialog", "row-selection"]);

    return { macros, opaque, prelude, epilogue, runtime };
})
