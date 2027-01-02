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

// The tui render mode: one JSON array per section. A parent puts a nested section in a value
// (`"c":` and then the child array). Exit widgets are real nodes. Anything else is a structural
// node or a placeholder, still valid JSON. A form macro writes its fields; widget macros do not
// also write them.
(function (T, S) {
    "use strict";

    const { attr, has, jsString, child, childrenNamed, stmt } = T;

    // Field and parameter names never written, compared without case: CREDENTIAL_PARAMETER_NAMES in
    // crates/moqui-core/src/web/mod.rs. Field names are checked as the code is made, hidden parameter names as it runs.
    const SECRET = new Set(["password", "oldpassword", "newpassword", "newpasswordverify", "currentpassword", "resetpassword", "authpassword", "api_key", "login_key", "passwordsalt", "passwordhashtype", "passwordbase64", "passwordverify"]);
    const prelude = `
let $comma = false;
const $stack = [];
// Within a dialog: its focus-field is for when it opens (focusField of the form node), and not where the page starts.
// No variable of its own: quickjs-oxide fails at exactly 247 parameters and locals (no register is left for temporaries; with
// one fewer, or with more, which spill, it compiles), and with one variable more here Commons Home has that many.
$stack.inDialog = false;
// While $captured runs, the writes go to its array rather than the output: a node a list cell holds as a value.
let $sink = null;
const $w = (text) => { if ($sink) $sink.push(text); else sri.write(text); };
const $sep = () => { if ($comma) $w(","); $comma = true; };
// A value as JSON, by the engine's JSON.stringify: undefined is null (an object keeps its key), and a function, symbol or
// bigint is its text. A value with toJSON (a decimal, a date) is what that gives.
const $plain = (key, value) => {
    if (value === undefined) return null;
    const type = typeof value;
    return type === "function" || type === "symbol" || type === "bigint" ? String(value) : value;
};
// Control characters but tab and line feed are dropped (C0, DEL and C1), in keys and values, as JSON.stringify writes them:
// an escape (\\b, \\f, \\r or \\u00XX) or, for DEL and C1, the character itself. Every other escape is matched whole, so
// a scan never starts inside one.
const $jsonControl = /\\\\u00(?:0[0-8bcef]|1[0-9a-f])|\\\\[bfr]|[\\x7F-\\x9F]/;
const $jsonEscapes = /\\\\u00(?:0[0-8bcef]|1[0-9a-f])|\\\\[\\s\\S]|[\\x7F-\\x9F]/g;
const $keepEscape = (match) => (match.length === 2 && match !== "\\\\b" && match !== "\\\\f" && match !== "\\\\r" ? match : "");
const $scrub = (value) => {
    const json = JSON.stringify(value, $plain);
    return $jsonControl.test(json) ? json.replace($jsonEscapes, $keepEscape) : json;
};
const $emit = (value) => { $sep(); $w($scrub(value)); };
// A text with no \${ expanded once a unit, as expandExpr does: a list's link text is the same on every row. A text whose
// localized form holds \${ (WorkEffortNameTemplate) is expanded on every row, as it reads the row's values.
const $texts = new Map();
const $xc = (text) => {
    let found = $texts.get(text);
    if (found === undefined) {
        const $dynamic = String(ec.l10n.localize(text) ?? "").indexOf("\${") >= 0;
        found = ec.resource.expand(text);
        $texts.set(text, $dynamic ? null : found);
        return found;
    }
    return found === null ? ec.resource.expand(text) : found;
};
// Text with markup (encode="false") as plain text: the blocks of sri.htmlText, one a line (or joined by a space), so
// <strong> and &nbsp; are not drawn as they are written.
const $htmlPlain = (value, oneLine) => {
    const $text = value == null ? "" : String(value);
    if ($text.indexOf("<") < 0 && $text.indexOf("&") < 0) return $text;
    const $blocks = Array.from(JSON.parse(sri.htmlText($text)).blocks || []).map(($block) => String($block.text || ""));
    return $blocks.join(oneLine ? " " : "\\n");
};
// Text that is only spaces, no-break spaces included.
const $blank = (text) => !/[^\\s\\u00a0]/.test(String(text ?? ""));
// A list attribute of values: a comma list, or one \${} expression of a list, as qvt's idList (a board's column-order).
const $idList = (text) => {
    if (!text) return [];
    const $trimmed = String(text).trim();
    const $one = $trimmed.startsWith("\${") && $trimmed.endsWith("}") && $trimmed.indexOf("\${", 2) < 0;
    let $value = $one ? ec.resource.expression($trimmed.slice(2, -1), "") : ec.resource.expandNoL10n(text);
    if ($value == null) $value = [];
    if (typeof $value === "string") $value = $value.split(",");
    return Array.from($value).map(($id) => ($id == null ? "" : String($id).trim())).filter(($id) => $id && $id !== "null");
};
const $openRender = (fields) => {
    // A nested render writes to the output itself, so it cannot be captured (a section is taken as a value instead).
    if ($sink) throw new Error("an include or subscreen in a list cell's dialog is not supported");
    $sep();
    $w($scrub(fields).slice(0, -1) + ',"c":');
};
const $closeRender = () => { $w("}"); };
const $openChildren = (fields) => {
    $sep();
    $w($scrub(fields).slice(0, -1) + ',"c":[');
    $stack.push([$comma, $stack.inDialog]);
    $comma = false;
    if (fields.t === "dialog") $stack.inDialog = true;
};
const $closeChildren = () => {
    $w("]");
    [$comma, $stack.inDialog] = $stack.pop();
    $w("}");
};
// The nodes the statements of body write, as values: a container-dialog of a list row. A failure is an error node in
// their place, and the document stays whole.
const $captured = (body, failure) => {
    const $was = {sink: $sink, comma: $comma, depth: $stack.length, inDialog: $stack.inDialog};
    $sink = [];
    $comma = false;
    let $nodes;
    try {
        $w("[");
        body();
        $w("]");
        $nodes = JSON.parse($sink.join(""));
    } catch ($err) {
        $nodes = [{t: "error", text: (failure || "A dialog of a list row did not render") + ": " + String($err && $err.message || $err)}];
    } finally {
        $sink = $was.sink;
        $comma = $was.comma;
        $stack.length = $was.depth;
        $stack.inDialog = $was.inDialog;
    }
    return $nodes;
};
// A field-row-big with a title: the title labels its row, so it is drawn only when a field of the row is (a row of
// ignored or hidden fields, an address's in a form showing only a phone, draws no title of nothing).
const $titledRow = (row, title, titleId, body) => {
    const $nodes = $captured(body, "A field row did not render");
    $openChildren(row);
    const $shown = $nodes.some(($node) => !($node && $node.t === "field" && $node.w && $node.w.kind === "hidden"));
    if ($shown && title.trim()) $emit({t: "text", id: $uid(titleId), text: title + ":"});
    $nodes.forEach(($node) => $emit($node));
    $closeChildren();
};
const $whole = (value) => {
    const n = Number(value);
    return Number.isFinite(n) && n >= 0 ? Math.trunc(n) : 0;
};
const $uid = (id) => sri.uniqueId(String(id));
// The key a box's open or closed state is remembered by (ScreenQvt.js screenKey): the screen rendering now, which holds the box,
// not the leaf; a short hash of its location.
const $screenKey = () => {
    const $location = String((sri.getActiveScreenDef() || {}).location || "");
    let $hash = 0x811c9dc5;
    for (let $i = 0; $i < $location.length; $i++) $hash = Math.imul($hash ^ $location.charCodeAt($i), 0x01000193) >>> 0;
    return $location ? "s" + $hash.toString(36) : "";
};
// What an icon-only link or button is called in a terminal, where an icon cannot be drawn: its tooltip, else a word for the
// icon (fa-trash is Delete), else the icon's last name.
const $iconLabel = (icon, tooltip) => {
    if (tooltip) return String(tooltip);
    const $skip = new Set(["fa", "fas", "far", "fab", "fal", "fa-fw", "fa-lg", "fa-2x", "icon", "material-icons"]);
    const $names = String(icon || "").split(" ").filter(($n) => $n && !$skip.has($n)).map(($n) => $n.replace(/^fa-/, ""));
    const $name = $names.length ? $names[$names.length - 1] : "";
    const $words = {trash: "Delete", "trash-o": "Delete", delete: "Delete", times: "Remove", remove: "Remove", close: "Close", pencil: "Edit", edit: "Edit", "pencil-square-o": "Edit", plus: "Add", add: "Add", "plus-circle": "Add", check: "OK", search: "Find", refresh: "Refresh", download: "Download", upload: "Upload", copy: "Copy", eye: "View", "external-link": "Open"};
    return ec.l10n.localize($words[$name] || $name.replace(/[-_]+/g, " ").replace(/^./, ($c) => $c.toUpperCase()));
};
// The section entry index a qvt form id ends with inside a section-iterate (ScreenQvt.js sec()), so a form's domId is the
// id qvt gives the same form.
const $sec = () => {
    const $index = ec.context.get("sectionEntryIndex");
    return $index === null || $index === undefined || $index === "" ? "" : "_" + $index;
};
// A url that runs a transition which is not read-only (the read-only attribute qvt writes, ScreenQvt.js): an agent's
// press of it waits for the user's approval; the server's gate decides.
const $writes = ($made) => !!$made && $made.isTransition() && !$made.isReadOnly();
const $secret = new Set(${JSON.stringify([...SECRET])});
// A map of strings: null values out, and empty ones too unless kept.
const $strMap = ($map, $keepEmpty) => {
    const $out = {};
    if (!$map) return $out;
    for (const $key of Object.keys($map)) {
        const $value = $map[$key];
        if ($value == null || (!$keepEmpty && $value === "")) continue;
        $out[String($key)] = String($value);
    }
    return $out;
};
// As qvt's remote(): the URL without its query, its fixed parameters less the depends-on ones, and {parameter: field}.
const $remote = ($made, $depends) => {
    const $params = {};
    const $map = $made ? ($made.getParameterMap() || {}) : {};
    for (const $key of Object.keys($map)) {
        const $fixed = $map[$key];
        if ($depends[$key] === undefined && $fixed != null && $fixed !== "") $params[$key] = String($fixed);
    }
    return {url: $made ? ($made.url || "") : "", params: $params, dependsOn: $depends};
};
const $withRemote = ($w, $r, $urlKey, $paramsKey) => {
    if ($r.url) $w[$urlKey] = $r.url;
    if (Object.keys($r.dependsOn).length) $w.dependsOn = $r.dependsOn;
    if (Object.keys($r.params).length) $w[$paramsKey] = $r.params;
    return $w;
};
// A list cell: its parts, a field's texts joined on one line and a node a part of its own; one part is the cell itself.
// A text of several lines (a score per line) is one part that is the array of its lines, which the client draws a line
// each, as a stacked column; $cellOf keeps a cell to $cellLines lines.
const $cellLines = 4;
const $addPart = ($parts, $start, $piece) => {
    if ($piece == null) return;
    if (Array.isArray($piece)) {
        for (const $part of $piece) $addPart($parts, $start, $part);
        return;
    }
    // a container that a section of the cell wrote (a line for each row of a section-iterate), or a section in it (a row's
    // actions, included): its widgets, as those of one that stands in the cell by itself. The client draws no text for the node
    // and finds no dialog of the row in it.
    if ($piece.t === "container" || $piece.t === "section") {
        $addPart($parts, $start, $piece.c);
        return;
    }
    if (typeof $piece === "object") {
        $parts.push($piece);
        return;
    }
    const $text = String($piece);
    // a blank text (a display text=" " between a cell's links) adds no line of its own
    if (!$text.trim()) return;
    const $lines = $text.includes("\\n") ? $text.split("\\n").map(($line) => $line.trim()).filter(($line) => $line) : [$text];
    if (!$lines.length) return;
    // the field's text before this joins its last line, as one line of text did
    const $last = $parts.length > $start ? $parts[$parts.length - 1] : null;
    if (typeof $last === "string" || Array.isArray($last)) {
        $parts.pop();
        const $before = typeof $last === "string" ? [$last] : $last;
        $lines.splice(0, 1, ...$before.slice(0, -1), $before[$before.length - 1] + " " + $lines[0]);
    }
    $parts.push($lines.length === 1 ? $lines[0] : $lines);
};
// The links of a form-list's row-open-field, its parts from $start: marked as what opens the row (the client's
// row_link_target and a card's _open take a marked link before any other).
const $markOpen = ($parts, $start) => {
    const $mark = ($node) => {
        if (Array.isArray($node)) {
            $node.forEach($mark);
            return;
        }
        if (!$node || typeof $node !== "object") return;
        if ($node.t === "link") $node.open = true;
        if (Array.isArray($node.c)) $node.c.forEach($mark);
    };
    for (let $at = $start; $at < $parts.length; $at++) $mark($parts[$at]);
};
// A cell of its parts, at most $cellLines lines: the lines of a text past them join its last line kept.
const $cellOf = ($parts) => {
    let $room = $cellLines - $parts.filter(($part) => !Array.isArray($part)).length;
    for (let $at = 0; $at < $parts.length; $at++) {
        const $lines = $parts[$at];
        if (!Array.isArray($lines)) continue;
        const $keep = Math.max(1, $room);
        if ($lines.length > $keep) $lines.splice($keep - 1, $lines.length, $lines.slice($keep - 1).join(" "));
        $room -= $lines.length;
        if ($lines.length === 1) $parts[$at] = $lines[0];
    }
    return $parts.length === 0 ? "" : $parts.length === 1 ? $parts[0] : $parts;
};
// A cell of a list's show-total row as text: a link is its text, and an input or a button is left out.
const $plainCell = ($cell) => {
    if (Array.isArray($cell)) return $cell.map($plainCell).filter(($part) => $part !== "");
    if ($cell && typeof $cell === "object") return $cell.t === "link" || $cell.t === "text" ? String($cell.text || "") : "";
    return $cell == null ? "" : $cell;
};
const $range = ($from, $thru) => ($from && $thru ? $from + " – " + $thru : $from ? $from + " –" : $thru ? "– " + $thru : "");
// A date period's choices: the common periods, each period:offset with the range it names ("Last 30 Days"), and the
// field's own when it is another. The empty choice is a range of dates (from and thru).
const $periodChoices = ($period, $poffset) => {
    const $common = ["day:0", "day:-1", "weeks:0", "week:-1", "7d:-1", "30d:-1", "month:0", "month:-1", "30d:-3", "months:-3",
        "quarter:0", "quarter:-1", "year:0", "year:-1", "7d:0", "30d:0"];
    const $own = $period ? String($period).toLowerCase() + ":" + ($poffset || "0") : "";
    if ($own && !$common.includes($own)) $common.push($own);
    return [{ value: "", label: ec.l10n.localize("Range") }].concat($common.map(($value) => {
        const [$p, $o] = $value.split(":");
        return { value: $value, label: ec.user.getPeriodLabel($p, $o) };
    }));
};
// A time range's quick ranges, each from|thru with its name, as the browser's (moqui.timeRanges in WebrootVue.qvt.js).
const $timeChoices = () => [
    ["now-15m", "now", "Last {0} minutes", 15], ["now-1h", "now", "Last 1 hour"], ["now-6h", "now", "Last {0} hours", 6],
    ["now-24h", "now", "Last {0} hours", 24], ["now-7d", "now", "Last {0} days", 7], ["now-30d", "now", "Last {0} days", 30],
    ["now-90d", "now", "Last {0} days", 90], ["now/d", "now/d", "Today"], ["now-1d/d", "now-1d/d", "Yesterday"],
    ["now/w", "now/w", "This week"], ["now-1w/w", "now-1w/w", "Previous week"], ["now/M", "now/M", "This month"],
    ["now-1M/M", "now-1M/M", "Previous month"], ["now/y", "now/y", "This year"]
].map(($r) => ({ value: $r[0] + "|" + $r[1], label: ec.l10n.localize($r[2]).split("{0}").join(String($r[3] ?? "")) }));
// A date period's text: the period's description, else its range of dates.
const $periodText = ($period, $poffset, $pdate, $from, $thru) =>
    ($period ? ec.user.getPeriodDescription(String($period).toLowerCase(), String($poffset || "0"), $pdate || "") : $range($from, $thru));
// A list of ids: an array, a list, or a comma list.
const $ids = ($value) => {
    if ($value == null) return [];
    const $list = typeof $value === "string" ? $value.split(",") : Array.from($value);
    return $list.map(($id) => ($id == null ? "" : String($id).trim())).filter(($id) => $id && $id !== "null");
};
// The current screen's parameters a saved find or a column choice keeps.
const $findParameters = () => {
    const $url = sri.getScreenUrlInstance().cloneUrlInstance();
    for (const $name of ["pageIndex", "moquiFormName", "moquiSessionToken", "lastStandalone", "formListFindId", "renderMode"]) $url.removeParameter($name);
    return $strMap($url.getParameterMap(), true);
};
// The screen as a PDF under /fop, Java's MoquiFopServlet, with every row.
const $fopUrl = () => "/fop" + sri.getScreenUrlInstance().cloneUrlInstance().removeParameter("renderMode")
    .removeParameter("lastStandalone").addParameter("pageNoLimit", "true").pathWithParams;
const $screenUrlWith = ($pairs, $remove) => {
    const $url = sri.getScreenUrlInstance().cloneUrlInstance();
    if ($remove) $url.removeParameter($remove);
    for (const $pair of $pairs) $url.addParameter($pair[0], $pair[1]);
    return $url.getUrlWithParams();
};
// An agent's render (an Assist screen session, the data tool, agent-apps: sri.isAgentRender()) writes this in place of the
// text of an ai-opt-out field, section or screen, so that text reaches no model (design-people PE-21, docs/ai/Assist.md).
let $agentRender = null;
const $isAgent = () => ($agentRender === null ? ($agentRender = !!sri.isAgentRender()) : $agentRender);
const $aiOffText = () => String(ec.l10n.localize("Not shared with AI"));
$w("[");
`;
    const epilogue = `
$w("]");
`;

    const typeNames = (type) => (type || "").split(",").map((name) => name.trim()).filter((name) => name);
    // ai-opt-out on a field, section or screen: in an agent's render its text is $aiOffText() (design-people PE-21)
    const aiOff = (node) => !!node && attr(node, "ai-opt-out") === "true";
    const inAiOff = (node) => !!node && (aiOff(node) || inAiOff(node.parent));
    const aiOffNames = (fields) => fields.filter(aiOff).map((field) => attr(field, "name")).filter((name) => name);
    const aiOffBranch = (node, placeholder, code) => (aiOff(node) && code ? `if ($isAgent()) ${placeholder}\nelse {\n${code}}\n` : code);
    const exprOf = (text) => (text && String(text).includes("${") ? S.expandExpr(text) : jsString(text || ""));
    const exprNoL10n = (text) => (text && String(text).includes("${") ? S.expandNoL10nExpr(text) : jsString(text || ""));
    // A title as the other modes show it: expanded and localized.
    const titleOf = (text) => (text ? S.expandExpr(text) : '""');
    // A field's label: title="" (or blank) is no title, as qvt's titleCode reads it (DatasetDetail's note under the form),
    // where the other modes' titleText falls back to the field name.
    const fieldTitleOf = (sub) => (sub && has(sub, "title") && !attr(sub, "title").trim() ? '""' : S.localizedTitle(sub));
    const guarded = (node, code) => {
        const condition = attr(node, "condition");
        if (!condition || !code) return code;
        return `if (${condition}) {\n${code}}\n`;
    };

    const elementPath = (node) => {
        const parts = [];
        let current = node;
        while (current && current.name !== "screen") {
            const siblings = current.parent ? current.parent.children.filter((kid) => kid.name === current.name) : [current];
            const label = attr(current, "id") || attr(current, "name") || current.name;
            const index = siblings.indexOf(current);
            const numbered = siblings.length > 1 && !attr(current, "id") && !attr(current, "name");
            parts.push(numbered ? label + "[" + index + "]" : label);
            current = current.parent;
        }
        return parts.reverse().join("/");
    };
    const idOf = (node) => attr(node, "id") || attr(node, "name") || elementPath(node);
    // The id as code: one with ${} (a dialog per entry of a section-iterate: ReplyComment${index}) is expanded as it renders.
    const idLit = (node) => (idOf(node).includes("${") ? S.expandNoL10nExpr(idOf(node)) : jsString(idOf(node)));
    const formNodeOf = (node) => {
        let current = node;
        while (current) {
            if (current.name === "form-single" || current.name === "form-list") return current;
            current = current.parent;
        }
        return null;
    };
    const fieldNodeOf = (node) => {
        let current = node;
        while (current) {
            if (current.name === "field") return current;
            current = current.parent;
        }
        return null;
    };
    const formNameOf = (node) => attr(node, "name") || (node.name === "form-list" ? "list" : "form");
    // The id qvt gives a form: its name, expanded when it holds ${}, and the section entry index (ScreenQvt.js formOpen and
    // formList).
    const domIdExpr = (node) => `(String(${exprNoL10n(attr(node, "name"))} ?? "") + $sec())`;
    const fieldIdOf = (field) => {
        if (attr(field, "id")) return attr(field, "id");
        const form = field.parent;
        const formName = form ? formNameOf(form) : "form";
        return formName + "." + (attr(field, "name") || "field");
    };
    const inHeader = (node) => {
        let current = node;
        while (current) {
            if (current.name === "header-field") return true;
            if (current.name === "form-single" || current.name === "form-list") return false;
            current = current.parent;
        }
        return false;
    };
    const maxlengthOf = (sub, widget) => {
        const text = attr(widget, "maxlength") || attr(sub, "maxlength") || "";
        return /^\d+$/.test(text) ? text : "0";
    };
    const fallbackKey = (widget) => {
        if (!has(widget, "no-current-selected-key")) return '""';
        if (widget.name === "check") return S.expandNoL10nExpr(attr(widget, "no-current-selected-key"));
        // an expression (a widget template's `${noCurrentSelectedKey || ''}`) is expanded, as the other renderers do
        return exprNoL10n(attr(widget, "no-current-selected-key"));
    };
    const screenUrlExpr = `(() => { const $info = sri.getScreenUrlInfo(); const $names = $info && $info.fullPathNameList; if ($names && $names.length) return "/" + $names.join("/"); const $screen = sri.getActiveScreenDef(); return ($screen && $screen.location) || ""; })()`;

    // A screen action's key (shortcut), as a property of its node: `,shortcut:"h"`, or nothing; none in a form-list, where
    // every row (or the find) would have it.
    const inFormList = (node) => {
        for (let up = node.parent; up; up = up.parent) if (up.name === "form-list") return true;
        return false;
    };
    const keyOfNode = (node) => (inFormList(node) ? "" : S.shortcutOf(node));
    const shortcutProp = (node) => (keyOfNode(node) ? `,shortcut:${jsString(keyOfNode(node))}` : "");
    // a widget's tooltip as code, "" without one: the name of a button that has only an icon
    const tooltipText = (node) => (attr(node, "tooltip") ? `String(${S.expandExpr(attr(node, "tooltip"))} || "")` : '""');
    // keep-open on a dialog: it stays open after a good submit, its form started again but for the keep-values fields
    // (plans/archive/MR-Upgrade-Framework.md F7)
    const keepProp = (node) => {
        if (attr(node, "keep-open") !== "true") return "";
        const names = String(attr(node, "keep-values") || "").split(",").map((name) => name.trim()).filter((name) => name);
        return `,keepOpen:true${names.length ? `,keepValues:${JSON.stringify(names)}` : ""}`;
    };
    const linkIdExpr = (node, inList) => {
        if (attr(node, "id")) return jsString(attr(node, "id"));
        const field = fieldNodeOf(node);
        if (field) {
            const base = fieldIdOf(field);
            if (inList) return jsString(base + ".") + " + $rowKey";
            return jsString(base);
        }
        return jsString(idOf(node));
    };
    // A link to a transition that runs actions posts, as qvt's m-form and Java's hidden form do: the server refuses its
    // parameters on a GET url.
    const linkExpr = (node, inList) => {
        const kind = attr(node, "link-type") || "";
        const confirm = attr(node, "confirmation") || "";
        return `(() => {
            let $text = ${!attr(node, "entity-name") && !attr(node, "text-map") && (attr(node, "text") || "").indexOf("${") < 0 ? `$xc(${jsString(attr(node, "text") || "")})` : S.linkTextExpr(node)};
            if ($text == null || $text === "null") $text = "";${attr(node, "encode") === "false" ? " $text = $htmlPlain($text, true);" : ""}
            ${attr(node, "icon") ? `if (!String($text).trim()) $text = $iconLabel(${jsString(attr(node, "icon"))}, ${tooltipText(node)});` : ""}
            const $made = sri.makeUrlByType(${jsString(attr(node, "url") || "")}, ${jsString(attr(node, "url-type") || "transition")}, ${S.nodeLit(node, true)}, ${jsString(attr(node, "expand-transition-url") || "true")});
            const $link = {t:"link",id:$uid(${linkIdExpr(node, inList)}),text:String($text),url:$made ? ($made.getUrlWithParams() || "") : ""};
            ${attr(node, "target-window") ? `if (String(${S.expandNoL10nExpr(attr(node, "target-window"))} || "") === "_blank") $link.browser = true;` : ""}
            if ($made && $made.getDisableLink()) $link.disabled = true;
            // asked once: whether the URL is a transition decides writes and the method
            const $isTransition = !!$made && $made.isTransition();
            if ($isTransition && !$made.isReadOnly()) $link.writes = true;
            ${kind ? `$link.kind = ${jsString(kind)};` : ""}
            ${attr(node, "btn-type") ? `$link.btnType = ${S.attrText(node, "btn-type")};` : ""}${keyOfNode(node) ? `$link.shortcut = ${jsString(keyOfNode(node))};` : ""}
            ${attr(node, "icon") ? `$link.icon = String(${S.expandExpr(attr(node, "icon"))} || "");` : ""}
            ${attr(node, "badge") ? `$link.badge = String(${S.expandNoL10nExpr(attr(node, "badge"))} || "");` : ""}
            ${attr(node, "tooltip") ? `$link.tooltip = String(${S.expandExpr(attr(node, "tooltip"))} || "");` : ""}
            ${attr(node, "disable-condition") ? `if (${attr(node, "disable-condition")}) { $link.disabled = true; $link.reason = String(${titleOf(attr(node, "disable-message"))} || ""); }` : ""}
            ${kind === "hidden-form-link" ? `$link.method = "post";` : ""}
            ${kind === "anchor" || kind === "anchor-button" ? "" : `if ($isTransition && !$link.method && !sri.isAnchorLink(${S.nodeLit(node, true)}, $made)
                && $made.getTransitionMethod() !== "get") $link.method = "post";`}
            ${/^anchor(-button)?$/.test(kind) ? "" : `// in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
            if ($isTransition${/^hidden-form/.test(kind) ? "" : ` && $link.method === "post"`}) $link.url = $made.getPostUrlWithParams() || "";`}
            ${confirm ? `$link.confirm = String(${titleOf(confirm)} || "");` : ""}
            return $link;
        })()`;
    };
    // a link with no text, icon or tooltip draws nothing, as html's does (an entity link whose key is empty: Transaction Entries' Product)
    const linkStatement = (node, inList) => guarded(node, `{\n    const $l = ${linkExpr(node, inList)};\n    if ($l.text || $l.icon || $l.tooltip) $emit($l);\n}\n`);

    const valueCall = (widget) => `sri.getFieldValueString(${S.nodeLit(widget, false)}) || ${fallbackKey(widget)}`;
    // current-description labels a value the options do not hold (a status the transitions do not lead back to). Checks offer
    // declared options only: a saved N means unchecked, not an additional checkbox, so their code has no such option.
    const inlineOptions = (widget, kind) => `(() => {
        const $value = String(${valueCall(widget)} || "");
        const $options = [];
        const $map = sri.getFieldOptions(${S.nodeLit(widget, true)});
        if ($map && $map.forEach) $map.forEach(($label, $key) => $options.push({value:String($key),label:String($label == null ? "" : $label)}));
${kind === "check" ? "" : `        if ($value && !$options.some(($opt) => $opt.value === $value)) $options.push({value:$value,label:${attr(widget, "current-description") ? `ec.resource.expand(${jsString(attr(widget, "current-description"))}, "") || $value` : "$value"}});
`}        return {kind:${jsString(kind)},value:$value,options:$options};
    })()`;
    // As qvt's remote(): the URL without its query, its fixed parameters, and {parameter: field} for depends-on.
    const remoteExpr = (holder, transition) => {
        const depends = {};
        childrenNamed(holder, "depends-on").forEach((dep) => {
            const field = attr(dep, "field");
            if (field) depends[attr(dep, "parameter") || field] = field;
        });
        return `$remote(sri.makeUrlByType(${jsString(transition || "")}, "transition", ${S.nodeLit(holder, true)}, "false"), ${JSON.stringify(depends)})`;
    };
    const digits = (text) => (/^\d+$/.test(text || "") ? String(Number(text)) : "");
    const dynamicOptions = (widget) => {
        const dynamic = child(widget, "dynamic-options");
        const labelField = attr(dynamic, "label-field") || "label";
        const extra = [];
        const defaults = S.formDefaults();
        const serverSearch = defaults.serverSearch(attr(dynamic, "server-search"));
        if (serverSearch) extra.push("$w.serverSearch = true;");
        if (attr(dynamic, "depends-optional") === "true") extra.push("$w.dependsOptional = true;");
        // with the new answers the resolved length, always: the client's own default is 1
        if (defaults.v2 && serverSearch) extra.push(`$w.minLength = ${defaults.minLength(attr(dynamic, "min-length"))};`);
        else if (digits(attr(dynamic, "min-length"))) extra.push(`$w.minLength = ${digits(attr(dynamic, "min-length"))};`);
        // the client reads the options by these names (it does not send them)
        const fieldNames = {};
        if (attr(dynamic, "value-field")) fieldNames._valueField = attr(dynamic, "value-field");
        if (attr(dynamic, "label-field")) fieldNames._labelField = attr(dynamic, "label-field");
        if (Object.keys(fieldNames).length) extra.push(`$w.optionsParameters = Object.assign({}, $w.optionsParameters || {}, ${JSON.stringify(fieldNames)});`);
        // current-description, when given, is the selected value's label; otherwise the transition looks it up
        const lookup = `const $found = sri.getFieldTransitionValue(${jsString(attr(dynamic, "transition") || "")}, ${S.nodeLit(dynamic, true)}, $value, ${jsString(labelField)}, false);
                if ($found) $label = String($found);`;
        const description = attr(widget, "current-description");
        return `(() => {
            const $value = String(${valueCall(widget)} || "");
            let $label = $value;
            if ($value) {
                ${description ? `const $description = ${S.expandExpr(description)};
                if ($description) $label = String($description);
                else {
                    ${lookup}
                }` : lookup}
            }
            const $w = $withRemote({kind:"dropDown",value:$value,options:$value ? [{value:$value,label:$label}] : []}, ${remoteExpr(dynamic, attr(dynamic, "transition"))}, "optionsUrl", "optionsParameters");
            ${extra.map((line) => line + "\n            ").join("")}return $w;
        })()`;
    };
    // A text-line with ac-transition is a drop-down that searches the transition, as qvt writes it.
    const acDropDown = (widget) => {
        const transition = attr(widget, "ac-transition");
        const initial = attr(widget, "ac-initial-text");
        const extra = [];
        if (attr(widget, "ac-use-actual") === "true") extra.push("$w.combo = true;");
        if (digits(attr(widget, "ac-min-length"))) extra.push(`$w.minLength = ${digits(attr(widget, "ac-min-length"))};`);
        if (attr(widget, "depends-optional") === "true") extra.push("$w.dependsOptional = true;");
        const found = initial
            ? `ec.resource.expand(${jsString(initial)}, "")`
            : `sri.getFieldTransitionValue(${jsString(transition)}, ${S.nodeLit(widget, true)}, $value, "label", false)`;
        return `(() => {
            const $value = String(${valueCall(widget)} || "");
            let $label = $value;
            if ($value) {
                const $found = ${found};
                if ($found != null && $found !== "" && $found !== "null") $label = String($found);
            }
            const $w = $withRemote({kind:"dropDown",value:$value,options:$value ? [{value:$value,label:$label}] : [],serverSearch:true,allowEmpty:true}, ${remoteExpr(widget, transition)}, "optionsUrl", "optionsParameters");
            ${extra.map((line) => line + "\n            ").join("")}return $w;
        })()`;
    };
    // A scan-input is a drop-down that searches the screen's scanResolve transition, which runs the resolver the screen names
    // for this form and field and answers the matches as options: what is typed (or scanned) is the search, and the choice
    // posts the id. emitWidget adds the scan id as a hidden field.
    const scanDropDown = (widget) => {
        const field = fieldNodeOf(widget);
        const names = { scanForm: attr(field && field.parent, "name") || "", scanField: attr(field, "name") || "" };
        return `(() => {
            const $value = String(${valueCall(widget)} || "");
            const $w = $withRemote({kind:"dropDown",value:$value,options:$value ? [{value:$value,label:$value}] : [],serverSearch:true,allowEmpty:true,dependsOptional:true}, ${remoteExpr(widget, "scanResolve")}, "optionsUrl", "optionsParameters");
            $w.optionsParameters = Object.assign({}, $w.optionsParameters || {}, ${JSON.stringify(names)});
            return $w;
        })()`;
    };
    // Click to edit (qvt's m-editable): nothing for an empty text unless display-if-empty.
    const editableExpr = (widget) => {
        const widgetType = attr(widget, "widget-type") || "textarea";
        const ifEmpty = attr(widget, "display-if-empty");
        const ifEmptyExpr = ifEmpty.includes("${") ? `String(${S.expandNoL10nExpr(ifEmpty)}) === "true"` : String(ifEmpty === "true");
        const value = has(widget, "value")
            ? `const $value = ${exprNoL10n(attr(widget, "value"))};\n            if ($value != null && $value !== "null") $w.value = String($value);\n            `
            : "";
        const options = widgetType === "select"
            ? `const $map = sri.getFieldOptions(${S.nodeLit(widget, true)});
            const $options = [];
            if ($map && $map.forEach) $map.forEach(($label, $key) => $options.push({value:String($key),label:String($label == null ? "" : $label)}));
            if ($options.length) $w.options = $options;
            `
            : "";
        return `(() => {
            let $text = ec.resource.expand(${jsString(attr(widget, "text"))}, "");
            $text = $text == null || $text === "null" ? "" : String($text);
            if (!$text.trim() && !(${ifEmptyExpr})) return null;
            const $made = sri.makeUrlByType(${jsString(attr(widget, "transition"))}, "transition", ${S.nodeLit(widget, true)}, "true");
            const $w = {kind:"editable",text:$text,url:$made ? ($made.url || "") : "",parameterName:${jsString(attr(widget, "parameter-name") || "value")},widgetType:${jsString(widgetType)}};
            const $params = $strMap($made ? $made.getParameterMap() : null, true);
            if (Object.keys($params).length) $w.parameters = $params;
            ${value}${options}return $w;
        })()`;
    };
    // A find value from the request: `name` plus a suffix (`_from`, `_op`), else the default, as qvt's fields-initial.
    const findValue = (field, suffix, fallback) =>
        `(() => { const $v = ec.context.get(${jsString((attr(field, "name") || "") + suffix)}); return $v == null || $v === "" || $v === "null" ? String(${fallback || '""'}) : String($v); })()`;
    const dateDefault = (widget) => (attr(widget, "type") === "time" ? "HH:mm" : attr(widget, "type") === "date" ? "yyyy-MM-dd" : "yyyy-MM-dd HH:mm");
    const flag = (widget, name) => attr(widget, name) === "true";
    const widgetExpr = (widget) => {
        const field = fieldNodeOf(widget);
        const secret = field && SECRET.has((attr(field, "name") || "").toLowerCase());
        if (widget.name === "password") return '{kind:"password"}';
        if (secret) {
            if (widget.name === "display" || widget.name === "display-entity") return '{kind:"display",text:""}';
            const kind = widget.name === "text-find" ? "textFind" : widget.name === "hidden" ? "hidden" : "textLine";
            return `{kind:${jsString(kind)},value:""}`;
        }
        if (widget.name === "text-line" || widget.name === "lookup") {
            if (attr(widget, "ac-transition")) return acDropDown(widget);
            const extra = [
                attr(widget, "input-type") ? `inputType:${jsString(attr(widget, "input-type"))}` : "",
                attr(widget, "mask") ? `mask:${jsString(attr(widget, "mask"))}` : "",
                /^\d+$/.test(attr(widget, "size")) ? `size:${attr(widget, "size")}` : ""
            ].filter(Boolean).map((part) => "," + part).join("");
            // a number input has the plain number, as in ScreenQvt.js, and the client sends it as one
            const value = attr(widget, "input-type") === "number"
                ? `sri.getFieldValuePlainString(${S.fieldLit(widget)}, ${jsString(attr(widget, "default-value"))}).replace(/^(-?\\d+)(?:\\.0+|(\\.\\d*?[1-9])0+)$/, "$1$2")`
                : `String(${valueCall(widget)} || "")`;
            const base = `{kind:"textLine",value:${value}${extra}}`;
            const steps = [];
            if (attr(widget, "prefix")) steps.push(`$w.prefix = String(${S.expandExpr(attr(widget, "prefix"))} || "");`);
            // disabled is a condition, as qvt's cond(); written as a ${} text it is that text being "true"
            const disabled = attr(widget, "disabled");
            if (disabled) steps.push(`if (${disabled.includes("${") ? `String(${S.expandNoL10nExpr(disabled)}) === "true"` : `(${disabled})`}) $w.disabled = true;`);
            if (attr(widget, "default-transition")) {
                steps.push(`$withRemote($w, ${remoteExpr(widget, attr(widget, "default-transition"))}, "defaultUrl", "defaultParameters");`);
            }
            if (!steps.length) return base;
            return `(() => { const $w = ${base}; ${steps.join(" ")} return $w; })()`;
        }
        if (widget.name === "scan-input") return scanDropDown(widget);
        if (widget.name === "text-area") {
            // D12: rich text is shown, never posted, so the stored HTML is not overwritten from the terminal.
            // Its HTML is shown as text (the blocks of sri.htmlText, a line each), not as its tags; the client's hint
            // says to edit it in the browser.
            const editor = attr(widget, "editor-type");
            const rich = ["html", "rich", "rich-light"].includes(editor);
            const readOnly = flag(widget, "read-only") || rich;
            const rows = /^\d+$/.test(attr(widget, "rows")) ? attr(widget, "rows") : "0";
            const value = rich ? `$htmlPlain(${valueCall(widget)}, false)` : `${valueCall(widget)} || ""`;
            const area = `{kind:"textArea",value:String(${value}),rows:${rows}${flag(widget, "autogrow") ? ",autogrow:true" : ""},editorType:${jsString(editor)}${readOnly ? ",readOnly:true" : flag(widget, "merge") ? ",merge:true" : ""}}`;
            if (readOnly || !attr(widget, "default-transition")) return area;
            return `$withRemote(${area}, ${remoteExpr(widget, attr(widget, "default-transition"))}, "defaultUrl", "defaultParameters")`;
        }
        if (widget.name === "text-find") {
            const ignoreCase = !attr(widget, "ignore-case") || flag(widget, "ignore-case");
            return `{kind:"textFind",value:String(${valueCall(widget)} || ""),op:${findValue(field, "_op", jsString(attr(widget, "default-operator") || "contains"))},not:${findValue(field, "_not", '"N"')} === "Y",ic:${findValue(field, "_ic", jsString(ignoreCase ? "Y" : "N"))} === "Y"${flag(widget, "hide-options") ? ",hideOptions:true" : ""}}`;
        }
        if (widget.name === "drop-down") {
            const base = child(widget, "dynamic-options") ? dynamicOptions(widget) : inlineOptions(widget, "dropDown");
            // a widget-template-include passes its flags as expressions (allow-multiple="${allowMultiple || 'false'}"), tested at run time
            // with dflt true (allow-empty in a find field, S.formDefaults) anything but false holds
            const flagStmt = (name, stmt, dflt) => {
                const value = attr(widget, name);
                if (dflt ? value !== "false" && !value.includes("${") : value === "true") return stmt;
                return String(value).includes("${") ? `if (String(${S.expandNoL10nExpr(value)}) ${dflt ? '!== "false"' : '=== "true"'}) { ${stmt} }` : "";
            };
            const emptyDefault = S.formDefaults().allowEmpty("", !!widget.parent && widget.parent.name === "header-field");
            const flags = [["allow-multiple", "multiple"], ["combo-box", "combo"], ["submit-on-select", "submitOnSelect"], ["allow-empty", "allowEmpty", emptyDefault], ["required-manual-select", "requiredManualSelect"]]
                .map(([name, key, dflt]) => flagStmt(name, `$w.${key} = true;`, dflt))
                .concat(flagStmt("show-not", `$w.showNot = true; $w.not = ${findValue(field, "_not", '"N"')} === "Y";`))
                .filter((stmt) => stmt);
            if (!flags.length) return base;
            return `(() => { const $w = ${base}; ${flags.join(" ")} return $w; })()`;
        }
        if (widget.name === "radio") return inlineOptions(widget, "radio");
        if (widget.name === "check") return inlineOptions(widget, "check");
        if (widget.name === "date-time") {
            const type = attr(widget, "type") || "date-time";
            return `{kind:"dateTime",value:String(sri.getFieldValueString(${S.fieldLit(widget)}, ${jsString(attr(widget, "default-value"))}, ${jsString(S.dateTimeFormat(widget))}, ${jsString(type)}) || ""),type:${jsString(type)},format:${jsString(S.dateTimeFormat(widget))}}`;
        }
        if (widget.name === "date-find") {
            const format = dateDefault(widget);
            const formatted = (suffix, fallback) => `(() => { const $raw = ${findValue(field, suffix, jsString(fallback))}; if (!$raw) return ""; try { return String(ec.l10n.format($raw, ${jsString(format)})); } catch ($err) { return $raw; } })()`;
            return `{kind:"dateFind",type:${jsString(attr(widget, "type") || "timestamp")},format:${jsString(format)},from:${formatted("_from", attr(widget, "default-value-from"))},thru:${formatted("_thru", attr(widget, "default-value-thru"))}}`;
        }
        if (widget.name === "date-period") {
            return `{kind:"datePeriod",choices:$periodChoices(${findValue(field, "_period")}, ${findValue(field, "_poffset")}),period:${findValue(field, "_period")}.toLowerCase(),poffset:${findValue(field, "_poffset")},pdate:${findValue(field, "_pdate")},from:${findValue(field, "_from")},thru:${findValue(field, "_thru")},allowEmpty:${attr(widget, "allow-empty") !== "false"},time:${flag(widget, "time")}}`;
        }
        if (widget.name === "time-range") {
            const fromName = attr(widget, "from-name") || "from", thruName = attr(widget, "thru-name") || "thru";
            const time = (name, fallback) => `(() => { const $v = ec.context.get(${jsString(name)}); return $v == null || $v === "" || $v === "null" ? String(${exprNoL10n(fallback)} || "") : String($v); })()`;
            return `{kind:"timeRange",fromName:${jsString(fromName)},thruName:${jsString(thruName)},from:${time(fromName, attr(widget, "default-from") || "now-7d")},thru:${time(thruName, attr(widget, "default-thru") || "now")},choices:$timeChoices()}`;
        }
        if (widget.name === "range-find") {
            return `{kind:"rangeFind",from:${findValue(field, "_from", jsString(attr(widget, "default-value-from")))},thru:${findValue(field, "_thru", jsString(attr(widget, "default-value-thru")))}}`;
        }
        if (widget.name === "file") return `{kind:"file"${flag(widget, "multiple") ? ",multiple:true" : ""}${attr(widget, "accept") ? `,accept:${jsString(attr(widget, "accept"))}` : ""}}`;
        if (widget.name === "display" || widget.name === "display-entity") {
            const text = widget.name === "display" ? S.displayValueExpr(widget) : `sri.getFieldEntityValue(${S.nodeLit(widget, false)})`;
            // also-hidden (the default) posts the plain value with the form, as qvt's display does.
            const alsoHidden = !attr(widget, "also-hidden") || flag(widget, "also-hidden");
            const base = `{kind:"display",text:String(${text} || "")${alsoHidden ? `,value:String(sri.getFieldValuePlainString(${S.fieldLit(widget)}, "", true) || "")` : ""}}`;
            // dynamic-transition: the text and value asked for again when a depends-on field changes, as qvt's m-display.
            if (!attr(widget, "dynamic-transition")) return base;
            return `$withRemote(${base}, ${remoteExpr(widget, attr(widget, "dynamic-transition"))}, "valueUrl", "valueParameters")`;
        }
        if (widget.name === "editable") return editableExpr(widget);
        // a hidden value is posted back whole, as html's: a Timestamp key keeps its seconds and milliseconds, which a formatted value loses
        if (widget.name === "hidden") return `{kind:"hidden",value:String(sri.getFieldValuePlainString(${S.fieldLit(widget)}, ${jsString(attr(widget, "default-value"))}, true) || "")}`;
        if (widget.name === "submit" || widget.name === "reset") {
            // a submit's own text wins over the field's title, as html's
            // an icon button whose field says title="" has no text (not the field name), so it is labelled from its icon
            const emptyTitle = has(widget.parent, "title") && !attr(widget.parent, "title");
            const buttonText = attr(widget, "text") ? `String(${S.expandExpr(attr(widget, "text"))} || "")` : emptyTitle ? '""' : `String(${S.localizedTitle(widget.parent)} || "")`;
            return `{kind:${jsString(widget.name)},text:${attr(widget, "icon") ? `(${buttonText}.trim() ? ${buttonText} : $iconLabel(${jsString(attr(widget, "icon"))}, ""))` : buttonText}${widget.name === "submit" && attr(widget, "confirmation") ? `,confirm:String(${titleOf(attr(widget, "confirmation"))} || "")` : ""}${widget.name === "submit" ? shortcutProp(widget) : ""}}`;
        }
        // a status-chip in a field is a strong label of its text (a form's label has no tone)
        if (widget.name === "status-chip") return `((c) => ({kind:"label",text:c ? c.text : "",style:"strong"}))(${chipValue(widget)})`;
        if (widget.name === "label") {
            // a label whose condition fails shows nothing
            const text = `String(${S.labelTextExpr(widget)} || "")`;
            const condition = attr(widget, "condition");
            return `{kind:"label",text:${condition ? `(${condition}) ? ${text} : ""` : text},style:${jsString(attr(widget, "type") || "span")}}`;
        }
        if (widget.name === "image") {
            return `{kind:"image",alt:String(${S.expandExpr(attr(widget, "alt") || "")} || ""),url:String(${S.expandNoL10nExpr(attr(widget, "url") || "")} || "")}`;
        }
        return "";
    };
    // A field node; an editable with nothing to show is null. opts gives a list row's id and name: idExpr, nameExpr, and
    // suffixExpr for the visible-when field of a multi row.
    const fieldObject = (field, sub, widget, opts) => {
        const w = widgetExpr(widget);
        if (!w) return "";
        const o = opts || {};
        const when = child(sub, "visible-when");
        const requireWhen = child(sub, "require-when");
        const required = attr(sub, "required") === "true";
        const nullable = widget.name === "editable";
        const idExpr = o.idExpr || `$uid(${jsString(fieldIdOf(field))})`;
        const nameExpr = o.nameExpr || jsString(attr(field, "name") || "field");
        // a list row's field with no title of its own is titled as its column (the row editor's labels)
        const titleExpr = o.listTitle && !has(sub, "title") ? fieldTitleExpr(field) : `String(${fieldTitleOf(sub)} || "")`;
        // a visible-when or require-when: the field (with a multi row's suffix), its value and an operator other than equals
        const whenObject = (rule) => {
            const operator = attr(rule, "operator");
            return `{field:${jsString(attr(rule, "field")) + (o.suffixExpr ? " + " + o.suffixExpr : "")},value:String(${exprOf(attr(rule, "value"))} || "")${operator && operator !== "equals" ? `,operator:${jsString(operator)}` : ""}}`;
        };
        return `(() => {
            ${nullable ? `const $w = ${w};\n            if ($w == null) return null;\n            ` : ""}let $required = ${required ? "true" : "false"};
            const $max = ${maxlengthOf(sub, widget)};
            const $hint = sri.getFieldValidation(${S.nodeLit(sub, false)});
            if ($hint && String($hint.classes || "").split(/\\s+/).indexOf("required") >= 0) $required = true;
            const $rules = [];
            const $found = sri.getFieldValidationRules(${S.nodeLit(sub, false)}) || [];
            for (let $ri = 0; $ri < $found.length; $ri++) {
                if ($found[$ri].kind === "required") $required = true;
                else $rules.push($found[$ri]);
            }
            const $field = {t:"field",id:${idExpr},name:${nameExpr},title:${titleExpr},w:${nullable ? "$w" : w}};
            if ($required) $field.required = true;
            if ($max > 0) $field.maxlength = $max;
            if ($rules.length) $field.rules = $rules;
            ${attr(sub, "tooltip") ? `$field.tooltip = String(${S.expandExpr(attr(sub, "tooltip"))} || "");` : ""}
            ${when ? `$field.visibleWhen = ${whenObject(when)};` : ""}${requireWhen ? `\n            $field.requireWhen = ${whenObject(requireWhen)};` : ""}
            return $field;
        })()`;
    };
    // Children of a field sub-node that are not drawn: set, ignored, and the visible-when rule the field carries.
    const notWidget = (widget) => widget.name === "set" || widget.name === "ignored" || widget.name === "visible-when" || widget.name === "require-when";
    const placeholderEmit = (id, text, url) =>
        `$emit({t:"placeholder",id:$uid(${jsString(id)}),text:${jsString(text)}${url ? `,url:${url}` : ""}});\n`;
    // A field the user may edit in a form others may fill in with them (sri.coEditForm): how its value is written, the same
    // as in ScreenQvt.js's together, as those at a browser and those at a terminal share one form. "" for one that is left
    // out: also a formatted text, which the terminal shows and does not edit.
    const coEditKind = (field, sub, widget) => {
        if (!field || attr(field, "co-edit") === "false" || attr(field, "ai-opt-out") === "true" || SECRET.has((attr(field, "name") || "").toLowerCase())) return "";
        if (widget.name === "text-line" || widget.name === "lookup") {
            if (attr(widget, "ac-transition")) return '"choice"';
            if (attr(widget, "input-type") === "password") return "";
            if (attr(widget, "input-type") === "number") return '"plain"';
            const validated = attr(sub, "validate-service") || attr(sub, "validate-entity");
            const text = attr(widget, "mask") ? '"masked"' : '"text"';
            return validated ? `/\\bnumber\\b/.test(String((sri.getFieldValidation(${S.nodeLit(sub, false)}) || {}).classes || "")) ? "number" : ${text}` : text;
        }
        if (widget.name === "text-area") {
            return flag(widget, "read-only") || ["html", "rich", "rich-light"].includes(attr(widget, "editor-type")) ? "" : '"long"';
        }
        if (widget.name === "drop-down") {
            const multiple = attr(widget, "allow-multiple");
            return multiple.includes("${") ? `String(${S.expandNoL10nExpr(multiple)}) === "true" ? "choices" : "choice"` : multiple === "true" ? '"choices"' : '"choice"';
        }
        if (widget.name === "check") return '"choices"';
        if (widget.name === "radio") return '"choice"';
        if (widget.name === "date-time") {
            return jsString((/^(date|time)$/.test(attr(widget, "type")) ? "date " : "instant ") + S.dateTimeFormat(widget).replace(/a/g, "A").replace(/d/g, "D").replace(/y/g, "Y"));
        }
        return "";
    };
    const emitWidget = (field, sub, widget) => {
        // a link whose field has a title is the field's value: the title goes with it, drawn as its label, as a display's
        // is (MaintenanceRequestParts' "Equipment or facility"); a link in an untitled field stays one of the form's buttons
        if (widget.name === "link") {
            if (!(attr(sub, "title") || "").trim()) return linkStatement(widget, false);
            return guarded(widget, `{\n    const $l = ${linkExpr(widget, false)};\n    $l.label = String(${S.localizedTitle(sub)} || "");\n    if ($l.text || $l.icon || $l.tooltip) $emit($l);\n}\n`);
        }
        // a section-iterate, section or container in a field (MoveAsset's Pick Location(s)) draws its widgets in place
        if (["section-iterate", "section", "container"].includes(widget.name) && widget.source) {
            const title = attr(sub, "title") ? `$emit({t:"text",id:$uid(${jsString(fieldIdOf(field) + ".title")}),text:String(${S.localizedTitle(sub)} || "") + ":"});\n` : "";
            return title + widget.source;
        }
        const expr = fieldObject(field, sub, widget);
        if (!expr) return placeholderEmit(fieldIdOf(field) + "." + widget.name, widget.name);
        // the scan intent of a terminal scan: an id made when the screen renders, so a second submit of the same render answers once
        if (widget.name === "scan-input") {
            const scanIdField = attr(widget, "scan-id-field") || "scanId";
            return `$emit(${expr});
$emit({t:"field",id:$uid(${jsString(fieldIdOf(field) + "." + scanIdField)}),name:${jsString(scanIdField)},title:"",w:{kind:"hidden",value:String(ec.user.randomString(20))}});
`;
        }
        if (widget.name === "editable") return `{\n    const $node = ${expr};\n    if ($node) $emit($node);\n}\n`;
        // a label whose condition fails beside another widget of its field (the link it stands in for) is not a second,
        // empty line of the field
        if (widget.name === "label" && sub.children.some((other) => other !== widget && !notWidget(other))) {
            return guarded(widget, `$emit(${expr});\n`);
        }
        const kind = coEditKind(field, sub, widget);
        if (!kind) return `$emit(${expr});\n`;
        return `{\n    const $node = ${expr};\n    $emit($node);\n    if ($coEdit && !$node.w.disabled) $coEdit.push([${jsString(attr(field, "name"))}, ${kind}]);\n}\n`;
    };
    const emitSub = (field, sub) => {
        let code = S.setCode(sub);
        sub.children.forEach((widget) => {
            if (notWidget(widget)) return;
            code += emitWidget(field, sub, widget);
        });
        return code;
    };
    // The code of a field in a context of its own when it has set elements (a widget-template-include's
    // noCurrentSelectedKey or allowEmpty), so they are its own and not the next field's.
    const ownContext = (hasSet, code) => (hasSet ? `sri.pushContext();\ntry {\n${code}} finally { sri.popContext(); }\n` : code);
    const fieldHasSet = (field) => childrenNamed(field, "default-field").concat(childrenNamed(field, "conditional-field")).some((sub) => child(sub, "set"));
    const emitField = (field) => {
        if (!field || attr(field, "hide") === "true") return "";
        const code = ownContext(fieldHasSet(field), S.fieldChain(field, (sub) => emitSub(field, sub)));
        // an agent's render: the field's title with the placeholder as a display, never its value
        const sub = child(field, "default-field") || child(field, "conditional-field");
        const placeholder = `$emit({t:"field",id:$uid(${jsString(fieldIdOf(field))}),name:${jsString(attr(field, "name") || "field")},title:String(${sub ? fieldTitleOf(sub) : '""'} || ""),w:{kind:"display",text:$aiOffText()}});`;
        // a hide expression is checked when the form renders, as qvt does: a field the screen hides was drawn and
        // took input the transition never read (ACC-UI-023, Insights' report options)
        return S.hideGuard(field, aiOffBranch(field, placeholder, code));
    };
    const layoutCode = (form) => {
        const fields = childrenNamed(form, "field");
        const layout = child(form, "field-layout");
        if (!layout) return fields.map(emitField).join("");
        const byName = {};
        fields.forEach((field) => { byName[attr(field, "name")] = field; });
        const used = new Set();
        // fields-not-referenced leaves out every field the layout refers to, wherever, as html's: not only those before it
        const referenced = new Set();
        const collect = (node) => node.children.forEach((kid) => {
            if (kid.name === "field-ref") referenced.add(attr(kid, "name"));
            else collect(kid);
        });
        collect(layout);
        let seq = 0;
        const walk = (node) => {
            let code = "";
            node.children.forEach((kid) => {
                if (kid.name === "field-ref") {
                    const name = attr(kid, "name");
                    used.add(name);
                    code += emitField(byName[name]);
                } else if (kid.name === "fields-not-referenced") {
                    fields.forEach((field) => {
                        const name = attr(field, "name");
                        if (!used.has(name) && !referenced.has(name)) {
                            used.add(name);
                            code += emitField(field);
                        }
                    });
                } else if (kid.name === "field-row" || kid.name === "field-row-big" || kid.name === "field-col-row") {
                    const id = formNameOf(form) + ".l" + seq++;
                    // a field-row-big's title is the label of its row (Edit Payment Method's card, address and phone rows,
                    // whose fields have no titles of their own), as the browser's title column
                    const inner = walk(kid);
                    if (kid.name === "field-row-big" && (attr(kid, "title") || "").trim()) {
                        // its title only when a field of the row shows ($titledRow)
                        code += `$titledRow({t:"row",id:$uid(${jsString(id)})}, String(${titleOf(attr(kid, "title"))} || ""), ${jsString(id + ".title")}, () => {\n${inner}});\n`;
                    } else {
                        code += `$openChildren({t:"row",id:$uid(${jsString(id)})});\n${inner}$closeChildren();\n`;
                    }
                } else if (kid.name === "field-col") {
                    const inner = walk(kid);
                    code += `$openChildren({t:"col",id:$uid(${jsString(formNameOf(form) + ".l" + seq++)}),xs:${jsString(attr(kid, "xs"))},sm:${jsString(attr(kid, "sm"))},md:${jsString(attr(kid, "md"))},lg:${jsString(attr(kid, "lg"))}});\n${inner}$closeChildren();\n`;
                } else if (kid.name === "field-group" || kid.name === "field-accordion") {
                    const inner = walk(kid);
                    code += `$openChildren({t:"box",id:$uid(${jsString(formNameOf(form) + ".l" + seq++)}),title:${titleOf(attr(kid, "title"))},type:${jsString(kid.name)}});\n${inner}$closeChildren();\n`;
                }
            });
            return code;
        };
        return walk(layout);
    };

    // A status-chip's {text, color, statusId} as an expression, null when its condition fails or it has no text (Big-Reviews1 5.1).
    const chipValue = (widget) => S.statusChipValue(widget);
    // A status-chip's tone as a property of its text node: its color, none for a filled one (a record's key).
    const chipTone = (widget, chip) => (S.statusChipFilled(widget) ? "" : `,tone:${chip}.color`);
    // A status-chip as a text node: strong, its color the tone the terminal draws it in (an older terminal ignores the tone).
    const chipNode = (widget, idExpr) => `((c) => (c ? {t:"text"${idExpr ? `,id:${idExpr}` : ""},text:c.text,style:"strong"${chipTone(widget, "c")}} : ""))(${chipValue(widget)})`;

    const cellText = (widget) => {
        if (widget.name === "password") return '""';
        if (widget.name === "status-chip") return `((c) => (c ? c.text : ""))(${chipValue(widget)})`;
        const field = fieldNodeOf(widget);
        if (field && SECRET.has((attr(field, "name") || "").toLowerCase())) return '""';
        if (widget.name === "link") {
            // a link with no text, icon or tooltip draws nothing, as html's does
            const expr = `(() => { const $l = ${linkExpr(widget, true)}; return $l.text || $l.icon || $l.tooltip ? $l : ""; })()`;
            const condition = attr(widget, "condition");
            return condition ? `(() => { if (!(${condition})) return ""; return ${expr}; })()` : expr;
        }
        if (widget.name === "hidden" || widget.name === "ignored") return '""';
        if (widget.name === "drop-down" && child(widget, "dynamic-options")) {
            const dynamic = child(widget, "dynamic-options");
            return `(() => {
                const $value = String(${valueCall(widget)} || "");
                if (!$value) return "";
                const $found = sri.getFieldTransitionValue(${jsString(attr(dynamic, "transition") || "")}, ${S.nodeLit(dynamic, true)}, $value, ${jsString(attr(dynamic, "label-field") || "label")}, false);
                return $found ? String($found) : $value;
            })()`;
        }
        if (widget.name === "drop-down" || widget.name === "radio" || widget.name === "check") {
            return `(() => {
                const $value = String(${valueCall(widget)} || "");
                const $map = sri.getFieldOptions(${S.nodeLit(widget, true)});
                const $label = $map && $map.get ? $map.get($value) : null;
                return $label != null ? String($label) : $value;
            })()`;
        }
        if (widget.name === "date-time") {
            return `String(sri.getFieldValueString(${S.fieldLit(widget)}, ${jsString(attr(widget, "default-value"))}, ${jsString(S.dateTimeFormat(widget))}, ${jsString(attr(widget, "type") || "date-time")}) || "")`;
        }
        if (widget.name === "display") return `String(${S.displayValueExpr(widget)} || "")`;
        if (widget.name === "display-entity") return `String(sri.getFieldEntityValue(${S.nodeLit(widget, false)}) || "")`;
        if (widget.name === "text-line" && attr(widget, "ac-transition")) {
            return `(() => {
                const $value = String(${valueCall(widget)} || "");
                if (!$value) return "";
                const $found = sri.getFieldTransitionValue(${jsString(attr(widget, "ac-transition"))}, ${S.nodeLit(widget, true)}, $value, "label", false);
                return $found ? String($found) : $value;
            })()`;
        }
        if (["text-line", "lookup", "text-area", "text-find"].includes(widget.name)) {
            return `String(${valueCall(widget)} || "")`;
        }
        if (widget.name === "submit" || widget.name === "reset") return attr(widget, "text") ? `String(${S.expandExpr(attr(widget, "text"))} || "")` : `String(${S.localizedTitle(widget.parent)} || "")`;
        if (widget.name === "date-find") {
            const format = dateDefault(widget);
            const formatted = (suffix) => `(() => { const $raw = ${findValue(field, suffix)}; if (!$raw) return ""; try { return String(ec.l10n.format($raw, ${jsString(format)})); } catch ($err) { return $raw; } })()`;
            return `$range(${formatted("_from")}, ${formatted("_thru")})`;
        }
        if (widget.name === "date-period") return `$periodText(${findValue(field, "_period")}, ${findValue(field, "_poffset")}, ${findValue(field, "_pdate")}, ${findValue(field, "_from")}, ${findValue(field, "_thru")})`;
        if (widget.name === "range-find") return `$range(${findValue(field, "_from")}, ${findValue(field, "_thru")})`;
        if (widget.name === "label") {
            const condition = attr(widget, "condition");
            return condition ? `((${condition}) ? String(${S.labelTextExpr(widget)} || "") : "")` : `String(${S.labelTextExpr(widget)} || "")`;
        }
        if (widget.name === "image") return `String(${S.expandExpr(attr(widget, "alt") || "")} || "")`;
        // file, and anything else: no text (never the element's name)
        return '""';
    };
    // The widgets of a row form: an input posts with its row, as qvt's row m-form or the multi m-form.
    const ROW_INPUTS = ["text-line", "lookup", "text-area", "drop-down", "check", "radio", "date-time", "text-find", "password"];
    const rowFieldOpts = (field, multi) => {
        const name = attr(field, "name") || "field";
        return {
            idExpr: `$uid(${jsString(fieldIdOf(field) + ".")} + $rowKey)`,
            nameExpr: multi ? `${jsString(name + "_")} + $index` : jsString(name),
            suffixExpr: multi ? `"_" + $index` : "",
            listTitle: true
        };
    };
    // A section or section-iterate: rendered in place, or, inside a captured list row dialog, as the value of its node.
    const sectionCode = (node, extra) => {
        const fields = `t:"section",id:$uid(${jsString(idOf(node))}),name:${jsString(attr(node, "name") || "")}${extra}`;
        const name = jsString(attr(node, "name") || "");
        const code = `if ($sink) $emit({${fields},c:JSON.parse(sri.renderSectionValue(${name}))});\nelse { $openRender({${fields}});\nsri.renderSection(${name});\n$closeRender(); }\n`;
        // an agent's render runs nothing of an ai-opt-out section: its placeholder in place of it
        return aiOffBranch(node, `$emit({${fields},c:[{t:"text",id:$uid(${jsString(idOf(node) + ".aiOff")}),text:$aiOffText()}]});`, code);
    };
    // One widget of a list cell: a text, a link, or a field node (an editable; an input or a button of a row form).
    const cellPiece = (field, sub, widget, list) => {
        if (widget.name === "section" || widget.name === "section-iterate") {
            const value = `JSON.parse(sri.renderSectionValue(${jsString(attr(widget, "name") || "")}))`;
            return aiOff(widget) ? `($isAgent() ? $aiOffText() : ${value})` : value;
        }
        if (["container", "container-row", "row-col"].includes(widget.name)) {
            const pieces = widget.children.filter((kid) => !notWidget(kid)).map((kid) => cellPiece(field, sub, kid, list));
            return `[${pieces.join(", ")}]`;
        }
        // A row's button-menu (More): its items as the row's own, each with its condition, so the client offers them on F10
        // as it does a row's links and dialogs; the menu was dropped, and its actions with it (ACC-UI-036)
        if (widget.name === "button-menu") {
            const pieces = widget.children
                .filter((kid) => !notWidget(kid) && !["image", "parameter"].includes(kid.name))
                .map((kid) => cellPiece(field, sub, kid, list));
            const items = `[${pieces.join(", ")}]`;
            const condition = attr(widget, "condition");
            return condition ? `((${condition}) ? ${items} : "")` : items;
        }
        if (widget.name === "render-mode") {
            const chosen = S.chooseRenderModeText(widget, "tui");
            // Only an authored terminal representation belongs in a cell; browser markup is not a cell value.
            const body = chosen && typeNames(attr(chosen, "type")).includes("tui") ? tuiText(chosen, true) : "";
            return body ? `(() => {\n${body}})()` : '""';
        }
        if (widget.name === "editable") return fieldObject(field, sub, widget, rowFieldOpts(field, false)) || '""';
        // a status-chip is a text in its tone
        if (widget.name === "status-chip") return chipNode(widget, null);
        // A container-dialog of a row (an Edit per row): the dialog node its statements write, with the row's values,
        // its id made the row's; the client offers it on F10 and Enter.
        if (widget.name === "container-dialog") {
            if (!widget.source) return '""';
            return `(() => {
                const $dialog = $captured(() => {\n${widget.source}})[0];
                if (!$dialog) return "";
                // a disabled one (disable-condition) is its button as a link, its id the row's too
                if ($dialog.t === "dialog" || $dialog.t === "link") $dialog.id = $uid(${jsString(idOf(widget) + ".")} + $rowKey);
                return $dialog;
            })()`;
        }
        // A dynamic-dialog of a row (a View per row): its url with the row's parameters; the client offers it on F10.
        if (widget.name === "dynamic-dialog") {
            const condition = attr(widget, "condition");
            return `(() => {
                ${condition ? `if (!(${condition})) return "";` : ""}
                const $made = sri.makeUrlByType(${jsString(attr(widget, "transition") || "")}, "transition", ${S.nodeLit(widget, true)}, "true");
                let $button = String(${S.expandExpr(attr(widget, "button-text") || "")} || "");${attr(widget, "icon") ? `
                if (!$button.trim()) $button = $iconLabel(${jsString(attr(widget, "icon"))}, ${tooltipText(widget)});` : ""}
                return {t:"dynamicDialog",id:$uid(${jsString(idOf(widget) + ".")} + $rowKey),url:$made ? ($made.getUrlWithParams() || "") : "",button:$button,title:${attr(widget, "title") ? `String(${S.expandExpr(attr(widget, "title"))} || "") || $button` : "$button"}${keepProp(widget)}};
            })()`;
        }
        if (list.hasForm) {
            if (ROW_INPUTS.includes(widget.name)) {
                return `($listForm ? ${fieldObject(field, sub, widget, rowFieldOpts(field, list.multi))} : ${cellText(widget)})`;
            }
            if (widget.name === "submit" || widget.name === "reset") {
                // a multi form has its buttons once, in the list's buttons
                if (list.multi) return `($listForm ? "" : ${cellText(widget)})`;
                return `($listForm ? ${fieldObject(field, sub, widget, rowFieldOpts(field, false))} : ${cellText(widget)})`;
            }
        }
        return cellText(widget);
    };
    // A column whose fields all have a hide condition (not the literal true) is left out, header and cells, when they all hold.
    // The condition is tested once, with the titles before the rows, into $colHide by the column's number, so a row cannot
    // drop a cell its header kept.
    const columnHidden = (column) => {
        const conditions = column.map((field) => attr(field, "hide"));
        if (!conditions.length || conditions.some((hide) => !hide || hide === "true" || hide === "false")) return "";
        return conditions.map((hide) => `(${hide})`).join(" && ");
    };
    const columnNumbers = new Map();
    const columnNumber = (column) => {
        if (!columnNumbers.has(column)) columnNumbers.set(column, columnNumbers.size);
        return columnNumbers.get(column);
    };
    const columnCells = (columns, list) => {
        let code = `let $parts = [];\nlet $start = 0;\n`;
        const isTotal = (field) => attr(field, "show-total") && attr(field, "show-total") !== "false";
        // a list with a show-total field has a total row (_moquiRowType total), with a value only in a total field's column
        const listTotals = columns.some((column) => column.some(isTotal));
        columns.forEach((column) => {
            const hidden = columnHidden(column);
            if (hidden) code += `if (!$colHide[${columnNumber(column)}]) {\n`;
            const totals = !listTotals || column.some(isTotal);
            code += totals ? `$parts = [];\n` : `if ($totalRow) $cells.push("");\nelse {\n$parts = [];\n`;
            column.forEach((field) => {
                if (attr(field, "hide") === "true") return;
                const body = S.fieldChain(field, (sub) => {
                    let inner = S.setCode(sub);
                    sub.children.forEach((widget) => {
                        if (notWidget(widget)) return;
                        inner += `$addPart($parts, $start, ${cellPiece(field, sub, widget, list)});\n`;
                    });
                    return inner;
                });
                // the field the list names to open its rows (row-open-field): its links are marked to open the row
                const opens = !!list.openField && attr(field, "name") === list.openField;
                if (body) code += S.hideGuard(field, `$start = $parts.length;\n${aiOffBranch(field, "$addPart($parts, $start, $aiOffText());", ownContext(fieldHasSet(field), body))}${opens ? "$markOpen($parts, $start);\n" : ""}`);
            });
            code += !listTotals ? `$cells.push($cellOf($parts));\n`
                : totals ? `$cells.push($totalRow ? $plainCell($cellOf($parts)) : $cellOf($parts));\n` : `$cells.push($cellOf($parts));\n}\n`;
            if (hidden) code += `}\n`;
        });
        return code;
    };
    // The values a row form posts that it does not show: its hidden fields, and the also-hidden values of its displays.
    const rowSubs = (field) => field.children.filter((sub) => sub.name === "default-field" || sub.name === "conditional-field");
    const postsHidden = (widget) => widget.name === "hidden" ||
        ((widget.name === "display" || widget.name === "display-entity") && (!attr(widget, "also-hidden") || flag(widget, "also-hidden")));
    const isButton = (widget) => widget.name === "submit" || widget.name === "reset";
    const rowHiddenCode = (fields, multi) => fields.map((field) => {
        const name = attr(field, "name");
        if (!name || SECRET.has(name.toLowerCase())) return "";
        if (!rowSubs(field).some((sub) => sub.children.some(postsHidden))) return "";
        const nameExpr = multi ? `${jsString(name + "_")} + $index` : jsString(name);
        const code = S.fieldChain(field, (sub) => {
            const kept = sub.children.filter(postsHidden);
            if (!kept.length) return "";
            return S.setCode(sub) + kept.map((widget) =>
                `$rowHidden.push({name:${nameExpr},value:String(sri.getFieldValuePlainString(${S.fieldLit(widget)}, ${jsString(widget.name === "hidden" ? attr(widget, "default-value") : "")}, true) || "")});\n`).join("");
        });
        return aiOff(field) && code ? `if (!$isAgent()) {\n${code}}\n` : code;
    }).join("");
    // The submit and reset buttons of a multi form, once for the list.
    const listButtonsCode = (fields) => fields.map((field) => {
        if (attr(field, "hide") === "true") return "";
        if (!rowSubs(field).some((sub) => sub.children.some(isButton))) return "";
        const code = S.fieldChain(field, (sub) => {
            const buttons = sub.children.filter(isButton);
            if (!buttons.length) return "";
            return S.setCode(sub) + buttons.map((widget) => `$buttons.push(${fieldObject(field, sub, widget)});\n`).join("");
        });
        return S.hideGuard(field, code);
    }).join("");
    const headerFields = (form) => {
        let code = "";
        childrenNamed(form, "field").forEach((field) => {
            const sub = child(field, "header-field");
            if (!sub || attr(field, "hide") === "true") return;
            let own = S.setCode(sub);
            const hasSet = !!own;
            sub.children.forEach((widget) => {
                if (notWidget(widget)) return;
                if (widget.name === "link") {
                    own += `$headerFields.push(${linkExpr(widget, false)});\n`;
                    return;
                }
                const expr = fieldObject(field, sub, widget);
                if (expr && widget.name === "editable") {
                    own += `{\n    const $node = ${expr};\n    if ($node) $headerFields.push($node);\n}\n`;
                    return;
                }
                own += expr
                    ? `$headerFields.push(${expr});\n`
                    : `$headerFields.push({t:"placeholder",id:$uid(${jsString(fieldIdOf(field) + "." + widget.name)}),text:${jsString(widget.name)}});\n`;
            });
            // an agent finds by no ai-opt-out field: its find field is left out of an agent's render
            const finds = aiOff(field) && own ? `if (!$isAgent()) {\n${ownContext(hasSet, own)}}\n` : ownContext(hasSet, own);
            // a field its hide condition hides is not offered to find by either
            code += S.hideGuard(field, finds);
        });
        return code;
    };

    const formSingle = stmt((node) => {
        const name = formNameOf(node);
        const id = attr(node, "id") || name;
        const transition = attr(node, "transition") || "";
        const map = attr(node, "map") || "fieldValues";
        const focus = attr(node, "focus-field") || "";
        const body = layoutCode(node);
        const transitionCode = transition
            ? `const $made = sri.makeUrlByType(${jsString(transition)}, "transition", ${S.nodeLit(node, false)}, "true");\n$transitionUrl = $made ? ($made.url || "") : "";\n$formWrites = !!$made && (!$made.isScreenUrl() || $made.isTransition()) && !$made.isReadOnly();\nif ($made && $made.isScreenUrl() && !$made.isTransition()) $formMethod = "get";\n`
            : "";
        const focusCode = focus
            ? `const $focusName = ec.resource.expandNoL10n(${jsString(focus)}, "");\nif ($focusName && $focusName !== "null" && !$stack.inDialog) sri.setFocusField(${jsString(name)} + "." + $focusName);\n`
            : "";
        // A form with a file field posts as multipart.
        const multipart = childrenNamed(node, "field").some((field) => field.children.some((sub) => !!child(sub, "file")));
        // pass-through-parameters: the request's own parameters (a find's filters) go with the post, as the html form's hidden inputs
        const passCode = attr(node, "pass-through-parameters") === "true"
            ? `{
        const $pass = sri.getScreenUrlInstance().getPassThroughParameterMap() || {};
        const $passOwn = ${JSON.stringify(childrenNamed(node, "field").map((field) => attr(field, "name")))};
        for (const $key of Object.keys($pass)) {
            const $value = $pass[$key];
            if ($value == null || $value === "" || typeof $value === "object" || $passOwn.includes($key) || $secret.has(String($key).toLowerCase())) continue;
            $hidden.push({name:String($key),value:String($value)});
        }
    }
    `
            : "";
        // the hidden values of ai-opt-out fields are not in an agent's render
        const offNames = aiOffNames(childrenNamed(node, "field"));
        const offCode = offNames.length ? `const $aiOffNames = $isAgent() ? ${JSON.stringify(offNames)} : [];\n    ` : "";
        return `sri.pushSingleFormMapContext(${map});
try {
    const $hidden = [];
    ${offCode}${passCode}const $hiddenMap = sri.getFormHiddenParameters(${S.nodeLit(node, true)}) || {};
    const $hiddenKeys = Object.keys($hiddenMap);
    for (let $hi = 0; $hi < $hiddenKeys.length; $hi++) {
        const $key = $hiddenKeys[$hi];
        const $value = $hiddenMap[$key];
        if ($value == null || $value === ""${offNames.length ? " || $aiOffNames.includes($key)" : ""}) continue;
        if ($secret.has(String($key).toLowerCase()) || $hidden.some(($h) => $h.name === $key)) continue;
        $hidden.push({name:String($key),value:String($value)});
    }
    let $transitionUrl = "";
    let $formWrites = false;
    ${transition ? `// a form that goes to a screen, not a transition, opens that screen with its fields as parameters
    let $formMethod = "post";
    ` : ""}${transitionCode}${transition ? `{
        // the transition's service in-parameters that are parameters of the current screen (EditBudget's budgetId for
        // update#Budget) go with the post, unless the form has a field of that name; another context value that only
        // shares a parameter's name (a statusId the form leaves out) is not posted over the record
        const $own = ${JSON.stringify(childrenNamed(node, "field").map((field) => attr(field, "name")))};
        const $given = $made ? ($made.getParameterMap() || {}) : {};
        const $screenKeys = sri.getScreenUrlInstance().getParameterMap() || {};
        for (const $key of Object.keys($given)) {
            const $value = $given[$key];
            if (!Object.prototype.hasOwnProperty.call($screenKeys, $key)) continue;
            if ($value == null || $value === "" || $own.includes($key) || $secret.has(String($key).toLowerCase()) || $hidden.some(($h) => $h.name === $key)) continue;
            $hidden.push({name:String($key),value:String($value)});
        }
        // in a row, also what the page itself was opened with (moquiPageValues, which the answer url="." goes by)
        const $said = $made ? $made.getFormPageValues($own.concat($hidden.map(($h) => $h.name)), false) : null;
        if ($said) $hidden.push({name:"moquiPageValues",value:$said});
    }
    ` : ""}${focusCode}// for the others who have this form of this record open (docs/logic/Entity-Watch.md, Editing a form together)
    const $shared = ${transition ? "$formMethod" : '""'} === "post" && $made && !$made.getDisableLink() ? sri.coEditForm(${jsString(attr(node, "name") || "")}, ${jsString(attr(node, "co-edit") || "")}) : null;
    const $coEdit = $shared ? [] : null;
    $openChildren({t:"form",id:$uid(${jsString(id)}),name:${jsString(name)},kind:"single",excludeEmptyFields:${attr(node, "exclude-empty-fields") === "true"},${multipart ? "multipart:true," : ""}transitionUrl:$transitionUrl,domId:${domIdExpr(node)},writes:$formWrites,method:${transition ? "$formMethod" : '""'},hidden:$hidden,submitMessage:${attr(node, "submit-message") ? S.expandExpr(attr(node, "submit-message")) : '""'},${attr(node, "background-submit") === "true" ? "backgroundSubmit:true," : ""}backgroundReloadId:${exprOf(attr(node, "background-reload-id") || "")},backgroundHideId:${exprOf(attr(node, "background-hide-id") || "")}${focus ? ",focusField:($focusName && $focusName !== \"null\" ? $focusName : \"\")" : ""},...($shared ? {coEdit:$shared} : {})});
    ${body}$closeChildren();
    // a form that names no record of its own shares the fields of the record its map is
    if ($shared) sri.coEditFields($shared, ${!attr(node, "co-edit") || attr(node, "co-edit") === "true"}, $coEdit);
} finally {
    sri.popContext();
}
`;
    });

    // A column of numbers: a currency or number-formatted display, or a number input.
    const numeric = (field) => {
        const sub = child(field, "default-field");
        if (!sub) return false;
        return sub.children.some((widget) =>
            (widget.name === "display" && (attr(widget, "currency-unit-field") || /[#0]/.test(attr(widget, "format")))) ||
            (widget.name === "text-line" && attr(widget, "input-type") === "number"));
    };
    // A list field's title, as its column's: a title the field gives, even an empty one, the header-field's, else the
    // default-field's, else that of the part the header is drawn from (so a conditional-field with no title of its own is
    // not labelled by the field's name when its default-field has a title: the row editor's "Type", not "Item Type Enum ID")
    const fieldTitleExpr = (field) => {
        const sub = S.headerSub(field);
        const holder = [child(field, "header-field"), child(field, "default-field"), sub].find((part) => part?.attrs?.title !== undefined);
        if (holder) return attr(holder, "title") ? `String(${S.localizedTitle(holder)} || "")` : '""';
        return sub ? `String(${S.localizedTitle(sub)} || "")` : jsString(attr(field, "name") || "");
    };
    // a column's choice in the select-columns dialog: its title, else (a column titled "") its field's name as a title
    const columnChoice = (field) => {
        const name = attr(field, "name") || "";
        const named = name.split(/(?=[A-Z])/).map((word) => (word.charAt(0).toUpperCase() + word.slice(1)).replace("Id", "ID")).join(" ");
        return `{name:${jsString(name)},title:(${fieldTitleExpr(field)}) || String(ec.l10n.localize(${jsString(named)}) || "")}`;
    };
    // The form-list as the host reads its hidden-parameters: its attributes and only that child.
    const listLit = (node) => {
        const hidden = child(node, "hidden-parameters");
        return hidden
            ? `{"name":"form-list","attrs":${JSON.stringify(node.attrs || {})},"children":[${S.nodeLit(hidden, true, false)}]}`
            : S.bareLit(node);
    };
    const exportCode = (node) => {
        const formName = attr(node, "name") || "list";
        const push = (kind, label, pairs) =>
            `$exports.push({kind:${jsString(kind)},label:String(ec.l10n.localize(${jsString(label)})),url:$screenUrlWith(${JSON.stringify(pairs)})});\n`;
        let code = "";
        if (flag(node, "show-csv-button")) {
            code += push("csv", "CSV", [["renderMode", "csv"], ["pageNoLimit", "true"], ["lastStandalone", "true"], ["saveFilename", formName + ".csv"]]);
        }
        if (flag(node, "show-xlsx-button")) {
            code += `if (ec.screen.isRenderModeValid("xlsx")) ${push("xlsx", "XLSX", [["renderMode", "xlsx"], ["pageNoLimit", "true"], ["lastStandalone", "true"], ["saveFilename", formName + ".xlsx"]])}`;
        }
        if (flag(node, "show-text-button")) {
            code += push("text", "Text", [["renderMode", "text"], ["pageNoLimit", "true"], ["lastStandalone", "true"], ["lineCharacters", "132"],
                ["pageLines", "88"], ["lineWrap", "true"], ["saveFilename", formName + ".txt"]]);
        }
        if (flag(node, "show-pdf-button")) code += `$exports.push({kind:"pdf",label:String(ec.l10n.localize("Print")),url:$fopUrl()});\n`;
        if (flag(node, "show-all-button")) {
            code += `{
    const $noLimit = ec.context.get("pageNoLimit");
    const $all = $noLimit != null && $noLimit !== "" && String($noLimit) !== "false";
    $exports.push({kind:"all",label:String(ec.l10n.localize($all ? "Paginate" : "Show All")),url:$all ? $screenUrlWith([], "pageNoLimit") : $screenUrlWith([["pageNoLimit", "true"]])});
}
`;
        }
        return code;
    };
    // A form-list's first, second and last row with a transition of its own (an add row): a form after the list, its fields
    // on one row under their column titles, posting to that transition with the map-*-row values, as qvt's <list>_last form.
    // focusRow names the row the list's focus-field is in (the cursor goes there as the screen is drawn); after its own save
    // the cursor comes back to that field, else to the row's first field (focusField of the form node).
    const specialRowCode = (node, kind, focusRow) => {
        const tag = kind + "-row-field";
        const transition = attr(node, "transition-" + kind + "-row");
        const rowFields = childrenNamed(node, "field").filter((field) => attr(field, "hide") !== "true" &&
            (child(field, tag) || { children: [] }).children.some((widget) => !notWidget(widget)));
        if (!transition || !rowFields.length) return "";
        const listName = formNameOf(node);
        const formName = (attr(node, "name") || listName) + "_" + kind;
        const focusName = attr(node, "focus-field") || "";
        const firstInput = rowFields.find((field) => child(field, tag).children.some((widget) => !notWidget(widget) &&
            !["hidden", "display", "display-entity", "label", "link", "image", "submit", "reset"].includes(widget.name)));
        const backTo = focusName && rowFields.some((field) => attr(field, "name") === focusName) ? focusName : firstInput ? attr(firstInput, "name") : "";
        let fieldsCode = "";
        let hiddenCode = "";
        rowFields.forEach((field) => {
            const sub = child(field, tag);
            const name = attr(field, "name") || "field";
            let own = S.setCode(sub);
            let hidden = "";
            sub.children.forEach((widget) => {
                if (notWidget(widget)) return;
                if (widget.name === "hidden") {
                    if (!SECRET.has(name.toLowerCase())) hidden += `$hidden.push({name:${jsString(name)},value:String(sri.getFieldValuePlainString(${S.fieldLit(widget)}, ${jsString(attr(widget, "default-value"))}, true) || "")});\n`;
                    return;
                }
                const expr = fieldObject(field, sub, widget, { idExpr: `$uid(${jsString(fieldIdOf(field) + "." + kind)})` });
                own += expr ? `{
    const $f = ${expr};
    if ($f) {
        ${has(sub, "title") ? "" : `$f.title = ${fieldTitleExpr(field)};`}
        $emit($f);
        if (!$focusId && $f.name === ${jsString(focusName)}) $focusId = $f.id;
    }
}
` : emitWidget(field, sub, widget);
            });
            fieldsCode += ownContext(fieldHasSet(field), own);
            if (hidden) hiddenCode += ownContext(fieldHasSet(field), S.setCode(sub) + hidden);
        });
        return `{
    sri.pushSingleFormMapContext(${jsString(attr(node, "map-" + kind + "-row") || "")});
    try {
        const $made = sri.makeUrlByType(${jsString(transition)}, "transition", null, "false");
        if ($made && !$made.getDisableLink()) {
            const $hidden = [];
            const $hiddenMap = Object.assign({}, $made.getParameterMap() || {}, sri.getFormHiddenParameters(${listLit(node)}) || {});
            $hiddenMap.moquiFormName = ${jsString(attr(node, "name") || "")};
            $hiddenMap.pageIndex = String(ec.context.get("pageIndex") || "0");
            for (const $key of Object.keys($hiddenMap)) {
                const $value = $hiddenMap[$key];
                if ($value == null || $value === "" || $secret.has(String($key).toLowerCase())) continue;
                $hidden.push({name:String($key),value:String($value)});
            }
            ${hiddenCode}let $focusId = "";
            $openChildren({t:"form",id:$uid(${jsString(listName + "." + kind)}),name:${jsString(formName)},kind:"row",excludeEmptyFields:false,transitionUrl:$made.url || "",domId:(String(${exprNoL10n(attr(node, "name"))} ?? "") + $sec() + ${jsString("_" + kind)}),writes:$writes($made),method:"post",hidden:$hidden,submitMessage:"",backgroundReloadId:"",backgroundHideId:""${backTo ? `,focusField:${jsString(backTo)}` : ""}});
            $openChildren({t:"row",id:$uid(${jsString(listName + "." + kind + ".row")})});
            ${fieldsCode}$closeChildren();
            $closeChildren();
            ${focusRow === kind ? "if ($focusId && !$stack.inDialog) sri.setFocusField($focusId);\n            " : ""}}
    } finally {
        sri.popContext();
    }
}
`;
    };

    const formList = stmt((node) => {
        const name = formNameOf(node);
        const formName = attr(node, "name");
        const id = attr(node, "id") || name;
        const listName = attr(node, "list") || "";
        const listKey = /^[A-Za-z_][A-Za-z0-9_]*$/.test(listName) ? listName : "";
        const idField = attr(node, "id-field") || "";
        const fields = childrenNamed(node, "field");
        // The columns of each type (columns type="mobile"), chosen by the request's _uiType as qvt does; the untyped ones otherwise.
        const types = childrenNamed(node, "columns").map((kid) => attr(kid, "type")).filter((type, index, all) => type && all.indexOf(type) === index);
        const sets = [S.formListColumns(node)].concat(types.map((type) => S.formListColumns(node, type)));
        const setChoice = types.length
            ? `const $uiType = String(ec.context.get("_uiType") || "");\n        const $set = ${types.map((type, index) => `$uiType === ${jsString(type)} ? ${index + 1} : `).join("")}0;\n        `
            : "";
        const bySet = (make) => {
            if (!types.length) return make(sets[0]);
            let code = "";
            types.forEach((type, index) => {
                code += `${index === 0 ? "if" : "} else if"} ($set === ${index + 1}) {\n${make(sets[index + 1])}`;
            });
            return code + `} else {\n${make(sets[0])}}\n`;
        };
        const bySetExpr = (make) => (types.length
            ? `(${types.map((type, index) => `$set === ${index + 1} ? ${make(sets[index + 1])} : `).join("")}${make(sets[0])})`
            : make(sets[0]));
        // A row form for each row, or one multi form of every row, when the list has a transition.
        const hasForm = !!attr(node, "transition") && !S.formDefaults().skipForm(attr(node, "skip-form"), true);
        const multi = hasForm && attr(node, "multi") === "true";
        const list = { hasForm, multi, openField: attr(node, "row-open-field") };
        const rowFieldNames = fields.filter((field) => child(field, "default-field") || child(field, "conditional-field")).map((field) => attr(field, "name"));
        // the focus-field's row: a first or second add row that draws it, else the list (its rows are edited in their own
        // scope, so the cursor goes to the list), else a last add row; the add rows are forms after the list
        const focusName = attr(node, "focus-field") || "";
        const drawsIn = (kind) => !!attr(node, "transition-" + kind + "-row") && fields.some((field) => attr(field, "name") === focusName && S.takesInput(field, kind + "-row-field"));
        const inRows = fields.some((field) => attr(field, "name") === focusName && S.takesInput(field));
        const focusRow = !focusName ? "" : drawsIn("first") ? "first" : drawsIn("second") ? "second" : inRows ? "r" : drawsIn("last") ? "last" : "";
        const focusListCode = focusRow === "r" ? `        if ($info.count > 0 && !$stack.inDialog) sri.setFocusField($list.id);
` : "";
        const specialRows = ["first", "second", "last"].map((kind) => specialRowCode(node, kind, focusRow)).filter((code) => code)
            .map((code) => code.replace(/^/gm, "        ")).join("");
        const formCode = hasForm ? `let $listForm = false;
        let $transitionUrl = "";
        let $listWrites = false;
        const $listHidden = [];
        {
            const $made = sri.makeUrlByType(${jsString(attr(node, "transition"))}, "transition", null, "false");
            if ($made && !$made.getDisableLink()) {
                $listForm = true;
                $transitionUrl = $made.url || "";
                $listWrites = $writes($made);
                const $listParams = sri.getFormHiddenParameters(${listLit(node)}) || {};
                const $hiddenMap = Object.assign({}, $made.getParameterMap() || {}, $listParams);
                $hiddenMap.moquiFormName = ${jsString(formName)};
                ${multi ? `$hiddenMap._isMulti = "true";\n                ` : `// what the page itself was opened with (which the answer url="." goes by)
                $hiddenMap.moquiPageValues = $made.getFormPageValues(${JSON.stringify(rowFieldNames)}.concat(Object.keys($listParams)), true);
                `}$hiddenMap.pageIndex = String(ec.context.get("pageIndex") || "0");
                const $order = ec.context.get("orderByField");
                if ($order != null && $order !== "") $hiddenMap.orderByField = String($order);
                for (const $key of Object.keys($hiddenMap)) {
                    const $value = $hiddenMap[$key];
                    if ($value == null || $value === "" || $secret.has(String($key).toLowerCase())) continue;
                    $listHidden.push({name:String($key),value:String($value)});
                }
            }
        }
        ` : "";
        const rowHidden = hasForm ? rowHiddenCode(fields, multi) : "";
        const rowHiddenBlock = rowHidden ? `if ($listForm) {
                    const $rowHidden = [];
                    ${rowHidden}if ($rowHidden.length) $row.hidden = $rowHidden;
                }
                ` : "";
        const buttons = multi ? listButtonsCode(fields) : "";
        const listFormBlock = hasForm ? `if ($listForm) {
            $list.transitionUrl = $transitionUrl;
            if ($listWrites) $list.writes = true;
            ${multi ? "$list.multi = true;\n            " : ""}if ($listHidden.length) $list.hidden = $listHidden;
            // what is typed in a row stays with its record, which the client knows by them
            const $keyFields = Array.from(sri.formListKeyFields($info));
            if ($keyFields.length) $list.keyFields = $keyFields;
            ${buttons ? `if ($info.count > 0) {
                const $buttons = [];
                ${buttons}if ($buttons.length) $list.buttons = $buttons;
            }
            ` : ""}}
        ` : "";
        const fail = (what) => `ec.logger.error(${jsString(`Leaving the ${what} of form-list ${formName} out: `)} + $err);`;
        const savedFindsBlock = attr(node, "saved-finds") === "true" ? `try {
            const $saveUrl = sri.buildUrl("formSaveFind");
            if ($saveUrl && !$saveUrl.getDisableLink()) {
                const $base = sri.getScreenUrlInstance().path;
                const $pageParams = sri.getScreenUrlInstance().getPageParameterMap();
                const $pageQuery = Object.keys($pageParams).map(($key) => "&" + encodeURIComponent($key) + "=" + encodeURIComponent($pageParams[$key])).join("");
                const $active = String(ec.context.get("formListFindId") || "");
                const $default = String(sri.getUserDefaultFormListFindId() || "");
                const $finds = [];
                for (const $find of Array.from(sri.getUserFormListFinds(${jsString(formName)}) || [])) {
                    const $id = String(($find.formListFind && $find.formListFind.formListFindId) || "");
                    if (!$id) continue;
                    $finds.push({id:$id,name:String($find.description || $id),url:$base + "?formListFindId=" + encodeURIComponent($id) + $pageQuery,active:$id === $active,default:$id === $default,mine:String($find.isByUserId) === "true"});
                }
                $list.savedFinds = {saveUrl:$saveUrl.path,formLocation:String(sri.getSavedFindFullLocation(${jsString(formName)}) || ""),parameters:$findParameters(),clearUrl:$base + "?formListFindId=_clear" + $pageQuery,finds:$finds};
            }
        } catch ($err) {
            ${fail("saved finds")}
        }
        ` : "";
        const shownExpr = (columns) => `[${columns.map((column) => `[${column.map((field) =>
            (attr(field, "hide") ? `((${attr(field, "hide")}) ? null : ${columnChoice(field)})` : columnChoice(field))).join(",")}]`).join(",")}].map(($col) => $col.filter(($choice) => $choice)).filter(($col) => $col.length)`;
        const notShownExpr = (columns) => {
            const shown = new Set(columns.flat().map((field) => attr(field, "name")));
            // a field its hide condition hides is not offered either, as shownExpr leaves its column out
            return `[${fields.filter((field) => !S.listFieldHiddenWidget(field) && !shown.has(attr(field, "name"))).map((field) =>
                (attr(field, "hide") ? `((${attr(field, "hide")}) ? null : ${columnChoice(field)})` : columnChoice(field))).join(",")}].filter(($choice) => $choice)`;
        };
        const selectColumnsBlock = attr(node, "select-columns") === "true" ? `try {
            const $columnsUrl = sri.buildUrl("formSelectColumns");
            if ($columnsUrl && !$columnsUrl.getDisableLink()) {
                $list.selectColumns = {url:$columnsUrl.path,formLocation:${jsString(formName)},parameters:$findParameters(),shown:${bySetExpr(shownExpr)},hidden:${bySetExpr(notShownExpr)}};
            }
        } catch ($err) {
            ${fail("column choice")}
        }
        ` : "";
        const exports = exportCode(node);
        // a list's exports render it in another mode (text, csv, xlsx, pdf), which writes every field's value: an agent's
        // render of a list with an ai-opt-out field offers none but Show all (design-people PE-21)
        const exportsOff = aiOffNames(fields).length ? `if ($isAgent()) $exports.splice(0, $exports.length, ...$exports.filter(($e) => $e.kind === "all"));\n            ` : "";
        const exportsBlock = exports ? `try {
            const $exports = [];
            ${exports}${exportsOff}if ($exports.length) $list.exports = $exports;
        } catch ($err) {
            ${fail("exports")}
        }
        ` : "";
        // The row-selection actions, after the list they act on: each with a dialog a dialog of its form, and one with none
        // its form as it is, which names the list (`list`) so its submit posts the selected rows as a dialog's does.
        const selection = child(node, "row-selection");
        const actionDialogs = selection ? childrenNamed(selection, "action").map((action, index) => {
            const dialog = child(action, "dialog");
            const form = S.actionForm(action);
            if (!form) return "";
            if (!dialog) {
                const open = '$openChildren({t:"form",';
                const source = form.source || "";
                if (!source.includes(open)) return source;
                const rendered = source.replace(open, () => open + "list:$list.id,");
                const condition = attr(action, "condition");
                return condition ? `if (${S.heldCode(condition, `action of form-list ${formName}`)}) {\n${rendered}}\n` : rendered;
            }
            const button = attr(dialog, "button-text");
            const dialogId = attr(dialog, "id") || id + ".action" + index;
            const rendered = `$openChildren({t:"dialog",id:$uid(${jsString(dialogId)}),title:String(${titleOf(attr(dialog, "title") || button)} || ""),button:String(${titleOf(button)} || ""),list:$list.id});
        {
        ${form.source || ""}}
        $closeChildren();
        `;
            const condition = attr(action, "condition");
            return condition ? `if (${S.heldCode(condition, `action of form-list ${formName}`)}) {\n${rendered}}\n` : rendered;
        }).join("") : "";
        const titles = (columns) => columns.map((column) => {
            const parts = column.map((field) => {
                // a title the field gives, even an empty one (a column of Remove links), is the header, as qvt's titleCode:
                // the header-field's, else the default-field's, else that of the part the header is drawn from
                const sub = S.headerSub(field);
                // a column of submit buttons has no title, as qvt's header and Java's leave it blank
                if (sub && child(sub, "submit")) return '""';
                // a field its hide condition hides says nothing in the header of a column it shares, as its cell
                const hide = attr(field, "hide");
                return column.length > 1 && hide && hide !== "true" && hide !== "false" ? `((${hide}) ? "" : ${fieldTitleExpr(field)})` : fieldTitleExpr(field);
            });
            // orderBy is the orderByField value for the column's first field with show-order-by, as the html header links send it
            const showOrderBy = (field) => {
                const header = child(field, "header-field");
                return header ? attr(header, "show-order-by") : "";
            };
            const sortFields = column.filter((field) => showOrderBy(field) === "true" || showOrderBy(field) === "case-insensitive");
            // a field its hide condition hides is not offered to order by: the next of the column's is, or none
            const orderExpr = sortFields.reduceRight((rest, field) => {
                const orderBy = jsString((showOrderBy(field) === "case-insensitive" ? "^" : "") + attr(field, "name"));
                return attr(field, "hide") ? `((${attr(field, "hide")}) ? ${rest} : ${orderBy})` : orderBy;
            }, "undefined");
            const orderCode = sortFields.length ? `,orderBy:${orderExpr}` : "";
            // The client sizes columns from print-width as the text mode does, against the canvas it has.
            const sized = column.find((field) => attr(field, "print-width"));
            const widthCode = sized ? `,printWidth:${jsString(attr(sized, "print-width"))},printWidthType:${jsString(attr(sized, "print-width-type") || "characters")}` : "";
            // align="right" on a field (a money column), else a column of numbers, is drawn right-aligned; an explicit left or
            // center keeps a numeric column where it is
            const alignCode = column.some((field) => S.columnAlign(field) === "right" || (!attr(field, "align") && numeric(field))) ? `,align:"right"` : "";
            // the names of the fields the column's cell shows, in its parts' order: the keys of a canvas read's rows
            const names = column.filter((field) => attr(field, "hide") !== "true").map((field) => attr(field, "name")).filter((name) => name);
            const fieldsCode = names.length ? `,fields:${JSON.stringify(names)}` : "";
            const hidden = columnHidden(column);
            return `${hidden ? `$colHide[${columnNumber(column)}] = !!(${hidden});\nif (!$colHide[${columnNumber(column)}]) ` : ""}$columns.push({title:[${parts.join(",")}].filter(($part) => $part).join(" / ")${orderCode}${widthCode}${alignCode}${fieldsCode}});\n`;
        }).join("");
        const rowKey = idField
            ? `String(sri.getNamedValuePlain(${jsString(idField)}, ${S.nodeLit(node, false)}) || $index)`
            : "String($index)";
        const pageName = (suffix) => (listKey ? jsString(listKey + suffix) : '""');
        const selectIdField = selection ? attr(selection, "id-field") : "";
        // row-selection condition: checked once a render; when it does not hold the list is written as one without row-selection
        const selectCondition = selection ? attr(selection, "condition") : "";
        const selectOn = selectCondition ? `const $selOn = ${S.heldCode(selectCondition, `row-selection of form-list ${formName}`)};
        ` : "";
        const ifSelOn = (code) => (selectCondition && code ? `if ($selOn) {\n${code}}\n` : code);
        // The list views (views, view-board, view-calendar, view-tree, view-lanes; style-guide §8.2), as qvt's m-list-views reads them:
        // the client draws the chosen one with its board, calendar, tree or lanes component, from the page's rows as props.
        const viewBoard = child(node, "view-board");
        const viewCalendar = child(node, "view-calendar");
        const viewTree = child(node, "view-tree");
        const viewLanes = child(node, "view-lanes");
        const namesOf = (text) => String(text || "").split(",").map((part) => part.trim()).filter((part) => part);
        const viewKinds = (() => {
            const known = { list: true, board: !!viewBoard, calendar: !!viewCalendar, tree: !!viewTree, lanes: !!viewLanes };
            const named = namesOf(attr(node, "views")).filter((kind, index, all) => known[kind] && all.indexOf(kind) === index);
            return named.length ? named : ["list"].concat(viewBoard ? ["board"] : [], viewCalendar ? ["calendar"] : [], viewTree ? ["tree"] : [], viewLanes ? ["lanes"] : []);
        })();
        const hasViews = viewKinds.length > 1;
        const vb = (name) => (viewBoard ? attr(viewBoard, name) : "");
        const vc = (name) => (viewCalendar ? attr(viewCalendar, name) : "");
        const fieldByName = {};
        fields.forEach((field) => { fieldByName[attr(field, "name")] = field; });
        const firstShown = fields.find((field) => !S.listFieldHiddenWidget(field));
        const viewTitle = vb("card-title-field") || vc("title-field") || (firstShown ? attr(firstShown, "name") : "");
        const hiddenKeys = fields.filter((field) => { const dflt = child(field, "default-field"); return dflt && child(dflt, "hidden"); })
            .map((field) => attr(field, "name"));
        const viewKey = (el) => namesOf(el ? attr(el, "key-fields") : "")[0] || hiddenKeys[0] || selectIdField || viewTitle;
        // A field's text as the list shows it: its default widget's cell text, a link's text, else the plain value.
        const viewText = (name) => {
            const field = fieldByName[name];
            const dflt = field ? child(field, "default-field") : null;
            const widget = dflt ? dflt.children.find((kid) => kid.name && kid.name !== "hidden" && kid.name !== "ignored") : null;
            const text = !widget ? `String(ec.context.get(${jsString(name)}) ?? "")`
                : widget.name === "link" ? `String(${S.linkTextExpr(widget)} ?? "")` : `String(${cellText(widget)} ?? "")`;
            return aiOff(field) ? `($isAgent() ? $aiOffText() : ${text})` : text;
        };
        const boardFields = namesOf(vb("card-fields"));
        const calendarFields = namesOf(vc("card-fields"));
        // the board's default grouping: group-field, else the first of group-fields
        const boardGroup = vb("group-field") || namesOf(vb("group-fields"))[0] || "";
        // the tree (view-tree): the first field of each column shown, less the roll-ups, the first the outline's label; the roll-ups
        const vt = (name) => (viewTree ? attr(viewTree, name) : "");
        const treeRollups = namesOf(vt("rollup-fields"));
        const treeColumns = S.formListColumns(node).map((column) => column.find((field) => !S.listFieldHiddenWidget(field) && !treeRollups.includes(attr(field, "name"))))
            .filter((field) => field).map((field) => attr(field, "name"));
        const treeTitle = (name) => {
            const sub = fieldByName[name] ? S.headerSub(fieldByName[name]) : null;
            return sub ? `String(${S.localizedTitle(sub)} || "")` : jsString(name);
        };
        // the lanes (view-lanes): the steps with their lane, their own title, badge and fields (the board's when it names none), the keys a move
        // posts and the steps each leads to; a row with no key is no step
        const vl = (name) => (viewLanes ? attr(viewLanes, name) : "");
        // a link that asks first (a Remove) does something and says nothing of the step: it is in the list view
        const asksFirst = (name) => {
            const dflt = fieldByName[name] ? child(fieldByName[name], "default-field") : null;
            const link = dflt ? child(dflt, "link") : null;
            return !!link && !!attr(link, "confirmation");
        };
        const stepFields = (namesOf(vl("card-fields")).length ? namesOf(vl("card-fields")) : boardFields.length ? boardFields : calendarFields).filter((name) => !asksFirst(name));
        const stepBadge = vl("badge-field") || vb("badge-field");
        const stepKeys = namesOf(vl("key-fields")).length ? namesOf(vl("key-fields")) : hiddenKeys.length ? hiddenKeys : [selectIdField || viewTitle];
        const laneField = vl("lane-field");
        const laneStatus = /^statusId$|StatusId$/.test(laneField);
        const viewRowCode = hasViews ? `{
                    const $value = ($name) => { const $v = ec.context.get($name); return $v == null ? "" : String($v); };
                    const $stamp = ($name) => { const $v = ec.context.get($name); return $v == null || $v === "" ? "" : String(ec.l10n.format($v, "yyyy-MM-dd HH:mm") || ""); };
                    const $v = {id:$value(${jsString(viewKey(viewBoard || viewCalendar || viewTree || viewLanes))}) || $rowKey,title:${viewText(viewTitle)},_open:$firstLink($cells)};
                    ${viewTree ? `$v.key = $value(${jsString(viewKey(viewTree))});
                    $v.parent = $value(${jsString(vt("parent-field"))});
                    $v.label = ${viewText(treeColumns[0] || viewTitle)};
                    $v.tc = [${treeColumns.slice(1).map(viewText).join(", ")}];
                    $v.tr = [${treeRollups.map(viewText).join(", ")}];
                    ` : ""}${viewBoard ? `$v.group = $value(${jsString(boardGroup)});
                    $v.groupText = ${viewText(boardGroup)};
                    ${boardFields.map((name, index) => `$v.f${index} = ${viewText(name)};
                    `).join("")}${vb("badge-field") ? `$v.badge = ${viewText(vb("badge-field"))};
                    ` : ""}` : ""}${viewCalendar ? `$v.start = $stamp(${jsString(vc("start-field"))});
                    $v.end = $stamp(${jsString(vc("end-field"))});
                    ${calendarFields.map((name, index) => `$v.c${index} = ${viewText(name)};
                    `).join("")}` : ""}$viewRows.push($v);
                    ${viewLanes ? `if ($value(${jsString(stepKeys[0])})) {
                        const $s = {id:$value(${jsString(stepKeys[0])}),keys:{},_open:$v._open};
                        ${vl("divider-field") ? `$s.divider = $value(${jsString(vl("divider-field"))}) && ${viewText(vl("divider-field"))};
                        ` : ""}if (!$s.divider) {
                            $s.title = ${viewText(vl("card-title-field") || viewTitle)};
                            ${vl("number-field") ? `$s.number = ${viewText(vl("number-field"))};
                            ` : ""}${laneField ? `$s.lane = $value(${jsString(laneField)});
                            $s.laneText = ${viewText(laneField)};
                            ` : ""}${stepBadge ? `$s.badge = ${viewText(stepBadge)};
                            ` : ""}${stepFields.map((name, index) => `$s.f${index} = ${viewText(name)};
                            `).join("")}for (const $name of ${JSON.stringify(stepKeys)}) $s.keys[$name] = $value($name);
                            $s.next = $stepLinks(${vl("next-field") ? `ec.context.get(${jsString(vl("next-field"))})` : "null"});
                            ${vl("previous-field") ? `$s.previous = $stepLinks(ec.context.get(${jsString(vl("previous-field"))}));
                            ` : ""}
                        }
                        $laneRows.push($s);
                    }
                    ` : ""}
                }
            ` : "";
        const boardFieldNames = JSON.stringify(boardFields.map((name, index) => "f" + index).concat(vb("badge-field") ? ["badge"] : []));
        const viewsBlock = hasViews ? `try {
            let $formKey = String(sri.getScreenUrlInstance().path || "");
            for (const $root of ["/apps", "/qapps"]) {
                if ($formKey === $root || $formKey.startsWith($root + "/")) { $formKey = $formKey.slice($root.length); break; }
            }
            $formKey += "#" + ${jsString(formName)};
            const $prefKey = "LIST_VIEW_" + $formKey;
            const $kinds = ${JSON.stringify(viewKinds)};
            const $asked = String(ec.context.get("view") || "");
            const $kept = String(ec.user.getPreference($prefKey) || "");
            $list.views = {kinds:$kinds,key:$prefKey,chosen:$kinds.includes($asked) ? $asked : ($kinds.includes($kept) ? $kept : $kinds[0])};
            ${viewBoard ? `{
                const $group = ${jsString(boardGroup)};
                const $statusTypeId = ${jsString(vb("status-type-id"))};
                const $order = ${vb("column-order").includes("${") ? `$idList(${jsString(vb("column-order"))})` : JSON.stringify(namesOf(vb("column-order")))};
                const $isStatus = !!$statusTypeId || /^statusId$|StatusId$/.test($group);
                let $groups = [];
                if ($isStatus || $order.length) {
                    const $values = $order.concat($viewRows.map(($row) => $row.group)).filter(($g, $i, $all) => $g && $all.indexOf($g) === $i);
                    const $out = ((b) => ec.artifactExecution.authzLocked() ? b : b.disableAuthz())(ec.service.sync().name("org.moqui.ui.StatusServices.get#ListViewColumns").parameters({
                        values:$values,statusTypeId:$statusTypeId || null,status:$isStatus,statusFlowId:${jsString(vb("status-flow-id"))} || null
                    })).call() || {};
                    $groups = Array.from($out.columns || []).map(($c) => ({value:String($c.value),label:String($c.label || $c.value),color:$c.color ? String($c.color) : ""}));
                }
                if (!$groups.length) {
                    for (const $row of $viewRows) {
                        if ($row.group && !$groups.some(($g) => $g.value === $row.group)) $groups.push({value:$row.group,label:$row.groupText || $row.group,color:""});
                    }
                }
                ${vb("column-labels") ? `// column-labels: the app's titles of the columns it names, over their descriptions
                const $labels = ${S.columnLabelsCode(vb("column-labels"), `view-board of form-list ${formName}`)};
                for (const $g of $groups) if (Object.prototype.hasOwnProperty.call($labels, $g.value)) $g.label = $labels[$g.value];
                ` : ""}const $move = ${vb("transition") ? `${vb("move-condition") ? `!${S.heldCode(vb("move-condition"), `moves of the view-board of form-list ${formName}`)} ? null : ` : ""}sri.makeUrlByType(${jsString(vb("transition"))}, "transition", null, "false")` : "null"};
                $list.views.board = {groups:$groups,rows:$viewRows,groupId:"value",groupLabel:"label",groupColor:"color",groupOf:"group",id:"id",title:"title",
                    fields:${boardFieldNames},open:"{_open}",move:$move && !$move.getDisableLink() ? ($move.getUrlWithParams() || "") : "",
                    moveId:${jsString(viewKey(viewBoard))},moveGroup:${jsString((boardGroup === vb("group-field") && vb("parameter-name")) || boardGroup)}};
            }
            ` : ""}${viewCalendar ? `$list.views.calendar = {events:$viewRows.filter(($row) => $row.start),start:"start",end:"end",title:"title"};
            ` : ""}${viewLanes ? `{
                const $order = ${vl("lane-order").includes("${") ? `$idList(${jsString(vl("lane-order"))}) || []` : JSON.stringify(namesOf(vl("lane-order")))};
                const $steps = $laneRows.filter(($s) => !$s.divider);
                const $lanes = [];
                ${laneField ? `const $values = $order.concat($steps.map(($s) => $s.lane)).filter(($g, $i, $all) => $g && $all.indexOf($g) === $i);
                // the descriptions of the lanes in order, a status's or an enumeration's, else a row's text
                const $known = ${laneStatus} || $order.length ? ((b) => ec.artifactExecution.authzLocked() ? b : b.disableAuthz())(ec.service.sync().name("org.moqui.ui.StatusServices.get#ListViewColumns").parameters({
                    values:$values,statusTypeId:null,status:${laneStatus},statusFlowId:null
                })).call() || {} : {};
                const $lane = ($value, $label) => {
                    if ($lanes.some(($l) => $l.value === $value)) return;
                    const $of = $steps.find(($s) => $s.lane === $value);
                    $lanes.push({value:$value,label:$label && $label !== $value ? $label : ($of && $of.laneText) || $value || String(ec.l10n.localize("None"))});
                };
                const $columns = Array.from($known.columns || []);
                for (const $value of $order.length ? $order : $columns.map(($c) => String($c.value))) {
                    const $c = $columns.find(($c) => String($c.value) === $value);
                    $lane($value, $c && $c.label ? String($c.label) : "");
                }
                for (const $s of $steps) $lane($s.lane, "");
                ${vl("lane-labels") ? `const $labels = ${S.columnLabelsCode(vl("lane-labels"), `view-lanes of form-list ${formName}`, "lane-labels", "lanes")};
                for (const $l of $lanes) if (Object.prototype.hasOwnProperty.call($labels, $l.value)) $l.label = $labels[$l.value];
                ` : ""}` : ""}// a step that comes after others (previous-field): each of those leads to it
                for (const $s of $steps) for (const $link of $s.previous || []) {
                    const $from = $steps.find(($f) => $f.id === $link.id);
                    if ($from && !$from.next.some(($n) => $n.id === $s.id)) $from.next.push(Object.assign({}, $link, {id:$s.id}));
                }
                for (const $s of $steps) delete $s.previous;
                const $move = ${vl("transition") ? `${vl("move-condition") ? `!${S.heldCode(vl("move-condition"), `moves of the view-lanes of form-list ${formName}`)} ? null : ` : ""}sri.makeUrlByType(${jsString(vl("transition"))}, "transition", null, "false")` : "null"};
                $list.views.lanes = {rows:$laneRows,lanes:$lanes,fields:${JSON.stringify(stepFields.map((name, index) => "f" + index))},open:"{_open}",
                    move:$move && !$move.getDisableLink() ? ($move.getUrlWithParams() || "") : "",moveFields:Object.assign({}, sri.getFormHiddenParameters(${listLit(node)}) || {}),
                    moveLane:${jsString(laneField ? vl("parameter-name") || laneField : "")},moveAfter:"previousSiblingId"};
            }
            ` : ""}${viewTree ? `$list.views.tree = {rows:$viewRows,columns:[${treeColumns.map(treeTitle).join(", ")}],rollups:[${treeRollups.map(treeTitle).join(", ")}]};
            ` : ""}
        } catch ($err) {
            ${fail("views")}
        }
        ` : "";
        return `{
    const $info = sri.openFormList(${jsString(name)});
    try {
        ${setChoice}${formCode}const $columns = [];
        const $colHide = {};
        ${bySet(titles)}const $headerFields = [];
        ${headerFields(node)}const $rows = [];
        ${selectOn}${hasViews ? `const $viewRows = [];
        ${viewLanes ? `const $laneRows = [];
        const $stepLinks = ${S.stepLinks.toString()};
        ` : ""}        // a card opens the link the list names (row-open-field), else its first navigation link to another screen, else its
        // first back to this one, as the client's row_link_target: a link to the screen shown is often a filter or a toggle
        const $here = String(sri.getScreenUrlInstance().path || "").replace(/\\/+$/, "");
        const $links = ($cells, $out, $opens) => {
            for (const $cell of $cells || []) {
                if (Array.isArray($cell)) $links($cell, $out, $opens);
                else if ($cell && typeof $cell === "object" && $cell.t === "link" && $cell.url && !$cell.disabled && (!$opens || $cell.open)
                    && !$cell.writes && $cell.kind !== "hidden-form" && $cell.kind !== "hidden-form-link"
                    && String($cell.method || "").toLowerCase() !== "post") $out.push(String($cell.url));
            }
            return $out;
        };
        const $firstLink = ($cells) => {
            const $open = $links($cells, [], true);
            if ($open.length) return $open[0];
            const $all = $links($cells, []);
            const $path = ($url) => $url.split(/[?#]/)[0];
            return $all.find(($url) => $path($url) !== "." && $path($url).replace(/\\/+$/, "") !== $here) || $all[0] || "";
        };
        ` : ""}for (let $index = 0; $index < $info.count; $index++) {
            sri.startFormListRow($info, $index);
            try {
                const $rowKey = ${rowKey};
                const $totalRow = ec.context.get("_moquiRowType") === "total";
                const $cells = [];
                ${bySet((columns) => columnCells(columns, list))}const $row = {id:$rowKey,cells:$cells};
                // the show-total row: drawn bold, with nothing to select, open or post
                if ($totalRow) {
                    $row.total = true;
                    $rows.push($row);
                    continue;
                }
                ${rowHiddenBlock}${selectIdField ? (selectCondition ? `if ($selOn) {
                    const $selectId = ec.context.get(${jsString(selectIdField)});
                    if ($selectId != null && $selectId !== "") $row.selectId = String($selectId);
                }
                ` : `const $selectId = ec.context.get(${jsString(selectIdField)});
                if ($selectId != null && $selectId !== "") $row.selectId = String($selectId);
                `) : ""}$rows.push($row);
            ${viewRowCode}} finally {
                sri.endFormListRow();
            }
        }
        const $indexValue = ${pageName("PageIndex")} ? ec.context.get(${pageName("PageIndex")}) : null;
        const $pageIndex = $indexValue == null || $indexValue === "" ? $whole(ec.context.get("pageIndex")) : $whole($indexValue);
        const $sizeValue = ${pageName("PageSize")} ? ec.context.get(${pageName("PageSize")}) : null;
        const $pageSize = $sizeValue == null || $sizeValue === "" ? $whole(ec.context.get("pageSize")) : $whole($sizeValue);
        const $total = ${pageName("Count")} ? ec.context.get(${pageName("Count")}) : null;
        // the rows less a show-total row
        const $shown = $info.count - $rows.filter(($r) => $r.total).length;
        const $count = $total == null || $total === "" ? $shown : $whole($total);
        const $size = $pageSize > 0 ? $pageSize : $shown;
        const $paging = {index:$pageIndex,size:$size,count:$count};
        for (const [$key, $suffix] of [["maxIndex", "PageMaxIndex"], ["rangeLow", "PageRangeLow"], ["rangeHigh", "PageRangeHigh"]]) {
            const $value = ${listKey ? `ec.context.get(${jsString(listKey)} + $suffix)` : "null"};
            if ($value != null && $value !== "") $paging[$key] = $whole($value);
        }
        const $list = {t:"formList",id:$uid(${jsString(id)}),name:${jsString(name)},domId:${domIdExpr(node)},columns:$columns,rows:$rows,paging:$paging,headerFields:$headerFields${attr(node, "skip-header") === "true" ? ",skipHeader:true" : ""}};
        ${aiOffNames(fields).length ? `if ($isAgent()) $list.aiOff = ${JSON.stringify(aiOffNames(fields))};
        ` : ""}${selection ? `${selectCondition ? "if ($selOn) " : ""}$list.rowSelection = {idField:${jsString(selectIdField)},parameter:${jsString(attr(selection, "parameter") || selectIdField)}${attr(selection, "list-mode") ? `,listMode:${jsString(attr(selection, "list-mode"))}` : ""}};
        ` : ""}${listFormBlock}${savedFindsBlock}${selectColumnsBlock}${exportsBlock}${viewsBlock}$emit($list);
${focusListCode}${specialRows}${actionDialogs ? "        " + ifSelOn(actionDialogs) : ""}    } finally {
        sri.safeCloseList($info);
    }
}
`;
    });

    const rawText = (node) => {
        if (attr(node, "location")) {
            return `sri.renderTextValue(${S.expandNoL10nExpr(attr(node, "location"))}, ${jsString(attr(node, "template") || "true")})`;
        }
        const inline = node.text || "";
        const template = attr(node, "template");
        return !template || template === "true" ? `sri.renderInlineText(${jsString(inline)})` : jsString(inline);
    };
    // A tui text is one node or an array of nodes. Text that is not JSON, or JSON of another shape, becomes an
    // error node naming the screen and the text, and the rest of the page is kept.
    const tuiText = (node, cell = false) => {
        if (!attr(node, "location") && !(node.text || "").trim()) return "";
        const where = `String((sri.getActiveScreenDef() && sri.getActiveScreenDef().location) || "") + " " + ${jsString(attr(node, "location") || "inline")}`;
        return `{
    const $rawValue = ${rawText(node)};
    const $raw = String($rawValue == null ? "" : $rawValue);
    let $parsed;
    let $problem = "";
    try { $parsed = JSON.parse($raw); } catch ($parseError) { $problem = " is not JSON: " + $parseError.message; }
    if (!$problem && $parsed && typeof $parsed === "object" && !Array.isArray($parsed)) $parsed = [$parsed];
    if (!$problem && !(Array.isArray($parsed) && $parsed.every(($item) => $item && typeof $item === "object" && !Array.isArray($item) && typeof $item.t === "string"))) {
        $problem = " is not a node or an array of nodes";
    }
    // A component names its client widget, and its transitions are under the screen's path unless it gives a base.
    if (!$problem) {
        const $baseUrl = sri.getScreenUrlInstance();
        const $base = ($baseUrl && $baseUrl.path) || "/";
        const $components = ($items, $path) => {
            for (let $at = 0; $at < $items.length; $at++) {
                const $item = $items[$at];
                if ($problem) return;
                if (!$item || typeof $item !== "object" || Array.isArray($item)) continue;
                ${cell ? `// a cell repeats on every row: each id is made unique under the row's key, an authored one kept in it
                $item.id = $uid($path + "." + $at + ($item.id ? ":" + $item.id : ""));
                ` : ""}if ($item.t === "component") {
                    if (typeof $item.name !== "string" || !$item.name.trim()) {
                        $problem = " has a component with no name";
                        return;
                    }
                    if (typeof $item.base !== "string" || !$item.base) $item.base = $base;
                }
                if (Array.isArray($item.c)) $components($item.c, $path + "." + $at);
            }
        };
        $components($parsed, ${cell ? `${jsString(idOf(node) + ".")} + $rowKey` : '""'});
    }
    if ($problem) {
        const $text = ${where} + $problem;
        ec.logger.warn("tui text in " + $text);
        ${cell ? `return [{t:"error",id:$uid(${jsString(idOf(node))}),text:$text}];` : `$emit({t:"error",id:$uid(${jsString(idOf(node))}),text:$text});`}
    } else {
        ${cell ? "return $parsed;" : `$emit({t:"fragment",id:$uid(${jsString(idOf(node))}),c:$parsed});`}
    }
}
`;
    };
    // HTML as blocks and numbered links (sri.htmlText); text without markup is the same blocks.
    const htmlNode = (idExpr, htmlExpr) => `$emit(Object.assign({t:"html",id:$uid(${idExpr})}, JSON.parse(sri.htmlText(String(${htmlExpr} == null ? "" : ${htmlExpr})))));\n`;
    // An `any` text is written for the browser, so it is read as HTML.
    const anyText = (node) => {
        if (!attr(node, "location") && !(node.text || "").trim()) return "";
        return `{
    const $rawValue = ${rawText(node)};
    ${htmlNode(jsString(idOf(node)), "$rawValue")}}
`;
    };
    const textCode = (node) => {
        const type = attr(node, "type");
        if (typeNames(type).includes("tui")) return tuiText(node);
        if (!type || type === "any") return anyText(node);
        return `$emit({t:"placeholder",id:$uid(${jsString(idOf(node))}),text:"text",url:${screenUrlExpr}});\n`;
    };
    const menuItems = `const $menu = sri.getMenuItems() || [];
        const $items = [];
        for (let $mi = 0; $mi < $menu.length; $mi++) {
            const $item = $menu[$mi];
            // as qvt's tabs (getMenuData): an item whose screen's required parameter has no value here is left out
            if ($item.parameterMissing && !$item.inPath) continue;
            $items.push({title:$item.title || "",url:$item.url || "",active:!!$item.inPath,disabled:!!$item.disabled});
        }
`;

    // A status id list attribute: a comma list, or one ${} expression of a list; null when it is not given (qvt's idList).
    const idListExpr = (text) => {
        if (!text) return "null";
        const whole = /^\s*\$\{([\s\S]*)\}\s*$/.exec(text);
        if (whole) return `$ids(ec.resource.expression(${jsString(whole[1])}, ""))`;
        return `$ids(${exprNoL10n(text)})`;
    };
    // status-bar: the stages and transitions of org.moqui.ui.StatusServices.get#StatusBar, as qvt's statusBarData, and a
    // link per transition that posts the new status. Without a status, or when the service fails, the status's text alone. The
    // labels (S.statusLabelsCode) are the stages' titles by status id, evaluated once for the service and the text.
    const statusBarCode = (node) => {
        const labels = attr(node, "labels");
        const transition = attr(node, "transition");
        const title = attr(node, "title") ? `String(${S.expandExpr(attr(node, "title"))} || "")` : '""';
        const links = transition ? `if ($bar && !$bar.readOnly && $bar.transitions.length) {
        const $made = sri.makeUrlByType(${jsString(transition)}, "transition", ${S.nodeLit(node, true)}, "true");
        if ($made && !$made.getDisableLink()) {
            const $title = ${title};
            const $confirm = String(${exprNoL10n(attr(node, "confirm"))}) !== "false";
            const $barKeys = ${JSON.stringify(inFormList(node) ? {} : S.statusShortcutsOf(node))};
            for (const $tr of $bar.transitions) {
                const $to = $tr.toStatusId == null ? "" : String($tr.toStatusId);
                if (!$to) continue;
                const $label = $tr.label == null || $tr.label === "" ? $to : String($tr.label);
                const $link = {t:"link",id:$uid($barId + "." + $to),text:$label,url:$made.cloneUrlInstance().addParameter(${jsString(attr(node, "parameter-name") || "statusId")}, $to).getUrlWithParams() || "",method:"post",kind:"hidden-form-link",btnType:$tr.isNext ? "primary" : ($tr.isDanger ? "danger" : "")};
                if ($confirm) $link.confirm = $label + ($title ? ": " + $title : "") + "?";
                if (Object.prototype.hasOwnProperty.call($barKeys, $to)) $link.shortcut = $barKeys[$to];
                if ($writes($made)) $link.writes = true;
                $emit($link);
            }
        }
    }
    ` : "";
        return `{
    const $barId = $uid(${jsString(idOf(node))});
    const $rawStatus = ${exprNoL10n(attr(node, "status-id"))};
    const $statusId = $rawStatus == null ? "" : String($rawStatus).trim();
    let $bar = null;
    const $barLabels = ${labels ? `$statusId && $statusId !== "null" ? ${S.statusLabelsCode(node)} : null` : "null"};
    if ($statusId && $statusId !== "null") {
        try {
            const $readOnly = String(${exprNoL10n(attr(node, "read-only"))}) === "true";
            const $out = ((b) => ec.artifactExecution.authzLocked() ? b : b.disableAuthz())(ec.service.sync().name("org.moqui.ui.StatusServices.get#StatusBar").parameters({statusId:$statusId,statusTypeId:${exprNoL10n(attr(node, "status-type-id"))} || null,statusFlowId:${exprNoL10n(attr(node, "status-flow-id"))} || null,stageStatusIds:${idListExpr(attr(node, "stages"))},allowedToStatusIds:$readOnly ? [] : ${idListExpr(attr(node, "allowed-status-ids"))},statusLabels:$barLabels})).call() || {};
            $bar = {readOnly:$readOnly,current:$out.current || null,stages:Array.from($out.stages || []),transitions:$readOnly ? [] : Array.from($out.transitions || [])};
        } catch ($err) {
            ec.logger.error(${jsString(`Leaving the stages of status-bar ${idOf(node)} out for status `)} + $statusId + ": " + $err);
        }
    }
    const $text = $bar && $bar.current && $bar.current.label != null && $bar.current.label !== "" ? String($bar.current.label) : String(${S.statusTextExpr(node, "() => $barLabels")} || "");
    const $stages = $bar ? $bar.stages.map(($stage) => ({statusId:$stage.statusId == null ? "" : String($stage.statusId),label:$stage.label == null ? "" : String($stage.label),state:$stage.state == null ? "" : String($stage.state)})) : [];
    $openChildren({t:"statusBar",id:$barId,text:$text,stages:$stages});
    ${links}$closeChildren();
}
`;
    };
    // tree: the URL its items load from (the transition, else the actions transition and the tree's name), as qvt's m-tree-top.
    const treeCode = (node) => {
        const name = attr(node, "name") || attr(node, "id") || "tree";
        const transition = attr(node, "transition");
        const items = transition ? `($made.path || "")` : `($made.path || "") + ${jsString("/" + (attr(node, "name") || ""))}`;
        return `{
    const $made = sri.makeUrlByType(${jsString(transition || "actions")}, "transition", ${S.nodeLit(node, true)}, "true");
    const $tree = {t:"tree",id:$uid(${jsString(name)}),url:$made ? ${items} : ""};
    const $open = ${exprNoL10n(attr(node, "open-path"))};
    if ($open != null && $open !== "" && $open !== "null") $tree.openPath = String($open);
    const $params = $strMap($made ? $made.getParameterMap() : null, true);
    if (Object.keys($params).length) $tree.parameters = $params;
    $emit($tree);
}
`;
    };

    const pass = stmt((node, children) => children);
    // A box toolbar, a panel side, a split side: a region node in place, so the client keeps where its nodes go.
    const regionCode = (owner, kid, name, extra) => kid && kid.source
        ? `$openChildren({t:"region",id:$uid(${jsString(idOf(owner) + "." + name)}),name:${jsString(name)}${extra || ""}});\n${kid.source}$closeChildren();\n`
        : "";
    const sizeOf = (kid, name) => (kid && /^\d+$/.test(attr(kid, name)) ? `,size:${attr(kid, name)}` : "");
    const group = (type, extra) => stmt((node, children) =>
        `$openChildren({t:${jsString(type)},id:$uid(${jsString(idOf(node))})${extra ? extra(node) : ""}});\n${children}$closeChildren();\n`);

    const overrides = {
        // an ai-opt-out screen: in an agent's render its placeholder in place of its widgets and the subscreens in them
        "screen": stmt((node, children) => aiOffBranch(node, `$emit({t:"text",id:$uid("aiOff"),text:$aiOffText()});`, children)),
        "widgets": pass,
        "fail-widgets": pass,
        "dynamic-form": pass,
        // The form with the user's columns or custom fields is a nested unit, so it and the form's own code both sit in one fragment's "c".
        "form-for-user": stmt((node, children) =>
            `$openRender({t:"fragment",id:$uid(${jsString((attr(node, "name") || "list") + ".columns")})});
if (!sri.renderFormForUser(${jsString(attr(node, "name") || "list")})) {
    $w("[");
    $stack.push($comma);
    $comma = false;
    ${children}$w("]");
    $comma = $stack.pop();
}
$closeRender();
`),
        "box-header": pass,
        "box-toolbar": pass,
        "box-body": pass,
        "box-body-nopad": pass,
        "panel-header": pass,
        "panel-left": pass,
        "panel-center": pass,
        "panel-right": pass,
        "panel-footer": pass,
        "split-side": pass,
        "split-main": pass,
        "field": pass,
        "header-field": pass,
        "first-row-field": pass,
        "second-row-field": pass,
        "last-row-field": pass,
        "default-field": pass,
        "conditional-field": pass,
        "field-group": pass,
        "field-accordion": pass,
        "field-row": pass,
        "field-row-big": pass,
        "field-col-row": pass,
        "field-col": pass,
        "fields-not-referenced": pass,
        // The separate active widget owns its content; the menu still provides the nearest terminal tabs.
        "subscreens-menu": stmt((node) => `{
            ${menuItems}$emit({t:"subscreens",id:$uid(${jsString(attr(node, "id") || "subscreens")}),kind:${jsString(attr(node, "type") || "tab")},items:$items,c:[]});
        }\n`),
        // a container whose style has the `row` class lays its children out in a row: the client flows the widgets of the
        // sections in it (a section-iterate of buttons) on one line, as the widgets of the container itself
        "container": group("container", (node) => ((attr(node, "style") || "").split(/\s+/).includes("row") ? ",row:true" : "")),
        "container-box": stmt((node) => {
            const header = child(node, "box-header");
            const title = header ? attr(header, "title") : "";
            const body = node.children.filter((kid) => kid.name !== "box-toolbar").map((kid) => kid.source || "").join("");
            const code = `$openChildren({t:"box",id:$uid(${jsString(idOf(node))}),title:${titleOf(title)},type:${S.attrText(node, "type")},initial:${jsString(attr(node, "initial"))}${attr(node, "initial") ? ",memory:$screenKey()" : ""}});
${regionCode(node, child(node, "box-toolbar"), "toolbar")}${body}$closeChildren();
`;
            // a condition is the host's, as a section's (sri.checkCondition); one that failed is an error node in the box's place
            if (!attr(node, "condition")) return code;
            return `{\nconst $held = sri.checkCondition(${S.bareLit(node)});\nif (typeof $held === "string") $emit({t:"error",text:$held});\nelse if ($held) {\n${code}}\n}\n`;
        }),
        "container-row": group("row"),
        "row-col": group("col", (node) =>
            `,xs:${jsString(attr(node, "xs"))},sm:${jsString(attr(node, "sm"))},md:${jsString(attr(node, "md"))},lg:${jsString(attr(node, "lg"))}`),
        "container-panel": stmt((node) => {
            const regions = ["header", "left", "center", "right", "footer"].map((name) => {
                const kid = child(node, "panel-" + name);
                return regionCode(node, kid, name, name === "left" || name === "right" ? sizeOf(kid, "size") : "");
            }).join("");
            return `$openChildren({t:"panel",id:$uid(${jsString(idOf(node))})});\n${regions}$closeChildren();\n`;
        }),
        "container-dialog": stmt((node, children) => {
            const button = attr(node, "button-text") || "";
            const title = attr(node, "title") || button;
            const dialog = `$openChildren({t:"dialog",id:$uid(${idLit(node)}),title:${titleOf(title)},button:${titleOf(button)}${shortcutProp(node)}${keepProp(node)}});\n${children}$closeChildren();\n`;
            const disable = attr(node, "disable-condition");
            if (!disable) return guarded(node, dialog);
            // disable-condition: its button as a disabled link with the reason (disable-message), and no dialog
            return guarded(node, `if (${disable}) $emit({t:"link",id:$uid(${idLit(node)}),text:String(${titleOf(button || title)} || ""),url:"",kind:"anchor-button",` +
                `disabled:true,reason:String(${titleOf(attr(node, "disable-message"))} || "")${shortcutProp(node)}});\nelse {\n${dialog}}\n`);
        }),
        "container-split": stmt((node) => {
            const width = /^\d+$/.test(attr(node, "side-width")) ? `,sideWidth:${attr(node, "side-width")}` : "";
            const regions = regionCode(node, child(node, "split-side"), "side") + regionCode(node, child(node, "split-main"), "main");
            // selected while the select parameter has a value: a terminal too narrow for both panes shows the main one first
            const select = attr(node, "select-parameter");
            const selectCode = select
                ? `,selectParameter:${jsString(select)},selected:(($v) => $v != null && $v !== "")(ec.context.get(${jsString(select)}))`
                : "";
            return `$openChildren({t:"split",id:$uid(${jsString(idOf(node))})${width}${selectCode}});\n${regions}$closeChildren();\n`;
        }),
        "report-panel": stmt((node) => guarded(node, `$emit({t:"component",id:$uid(${jsString(idOf(node))}),name:"report-panel",props:${S.reportPropsExpr(node)}});\n`)),
        "report-dashboard": stmt((node) => guarded(node, `$emit({t:"component",id:$uid(${jsString(idOf(node))}),name:"report-dashboard",props:${S.reportPropsExpr(node)}});\n`)),
        // A report-embed is a report-dashboard of the definition, or nothing when the viewer may not see it.
        "report-embed": stmt((node) => guarded(node, `{ const $reportProps = ${S.reportPropsExpr(node)};\nif ($reportProps) $emit({t:"component",id:$uid(${jsString(idOf(node))}),name:"report-dashboard",props:$reportProps});\n}\n`)),
        "dashboard": group("dashboard"),
        // A section in a list row's dialog (written while $captured runs) is its nodes as a value, as a section in a list cell
        // is (sri.renderSectionValue: its conditions, actions and fail-widgets); anywhere else it renders in place.
        "section": stmt((node) => sectionCode(node, "")),
        "section-iterate": stmt((node) => sectionCode(node, ",iterate:true")),
        "section-include": stmt((node) =>
            `$openRender({t:"section",id:$uid(${jsString(idOf(node))}),name:${jsString(attr(node, "name") || "")}});\nsri.renderSectionInclude(${S.bareLit(node)});\n$closeRender();\n`),
        "subscreens-active": stmt((node) =>
            `$openRender({t:"active",id:$uid(${jsString(attr(node, "id") || "subscreens")})});\nsri.renderSubscreen();\n$closeRender();\n`),
        "subscreens-panel": stmt((node) => {
            const type = attr(node, "type") || "tab";
            const id = attr(node, "id") || "subscreens";
            // A wizard's caption for its last step, as qvt's m-subscreens-wizard finish-text.
            const finish = type === "wizard" && attr(node, "finish-text") ? `,finishText:String(${S.expandExpr(attr(node, "finish-text"))} || "")` : "";
            return `{
                ${menuItems}$openRender({t:"subscreens",id:$uid(${jsString(id)}),kind:${jsString(type)},items:$items${finish}});
                sri.renderSubscreen();
                $closeRender();
            }
`;
        }),
        "include-screen": stmt((node) =>
            `$openRender({t:"section",id:$uid(${jsString(attr(node, "location") || "include")}),name:"include"});\nsri.renderIncludeScreen(${jsString(attr(node, "location"))}, ${jsString(attr(node, "share-scope"))});\n$closeRender();\n`),
        "render-dynamic-form": stmt((node) => {
            const name = attr(node, "name") || "form";
            return `$openRender({t:"fragment",id:$uid(${jsString(name)})});\nsri.renderDynamicForm(${jsString(name)});\n$closeRender();\n`;
        }),
        "render-mode": stmt((node) => {
            const chosen = S.chooseRenderModeText(node, "tui");
            if (chosen) return textCode(chosen);
            return `$emit({t:"placeholder",id:$uid(${jsString(idOf(node))}),text:"render-mode",url:${screenUrlExpr}});\n`;
        }),
        "text": stmt((node) => textCode(node)),
        // encode="false" text is markup: drawn as its plain text, and left out when that is only spaces (an &nbsp; spacer)
        "label": stmt((node) => guarded(node, attr(node, "encode") === "false"
            ? `{\n    const $text = $htmlPlain(${S.labelTextExpr(node)}, false);\n    if (!$blank($text)) $emit({t:"text",id:$uid(${jsString(idOf(node))}),text:$text${attr(node, "type") && attr(node, "type") !== "span" ? `,style:${jsString(attr(node, "type"))}` : ""}});\n}\n`
            : `$emit({t:"text",id:$uid(${jsString(idOf(node))}),text:${S.labelTextExpr(node)}${attr(node, "type") && attr(node, "type") !== "span" ? `,style:${jsString(attr(node, "type"))}` : ""}});\n`)),
        // a status-chip: a strong text in the chip's color as its tone (Big-Reviews1 5.1)
        "status-chip": stmt((node) => S.statusChipCode(node, `$emit({t:"text",id:$uid(${jsString(idOf(node))}),text:$chip.text,style:"strong"${chipTone(node, "$chip")}});`)),
        // a click-to-edit text in a container (Task Summary's status, name and description); in a field it is the field's widget
        "editable": stmt((node) => {
            if (fieldNodeOf(node)) return "";
            return guarded(node, `{
    const $w = ${editableExpr(node)};
    if ($w) $emit({t:"field",id:$uid(${jsString(idOf(node))}),name:${jsString(attr(node, "id") || "editable")},title:"",w:$w});
}
`);
        }),
        "link": stmt((node) => {
            if (fieldNodeOf(node) && formNodeOf(node)) return "";
            return linkStatement(node, inHeader(node) ? false : formNodeOf(node) && formNodeOf(node).name === "form-list");
        }),
        "form-single": formSingle,
        "form-list": formList,
        // A number-card's link is a screen link, as a nav-card's: no url for a card without one or one the user may not follow.
        "number-card": stmt((node) => guarded(node, `{
    const $made = ${attr(node, "link") ? `sri.makeUrlByType(${jsString(attr(node, "link"))}, "transition", ${S.nodeLit(node, false)}, "true")` : "null"};
    // the sparkline's numbers (an empty place is a gap), left out of the node when there is none
    const $sparkText = String(${S.expandNoL10nExpr(attr(node, "sparkline") || "")} || "");
    const $spark = $sparkText ? {spark: $sparkText.split(",").map((text) => text.trim() === "" || text.trim() === "null" ? null : Number(text)).filter((value) => value === null || Number.isFinite(value))} : {};
    $emit({t:"numberCard",id:$uid(${jsString(idOf(node))}),title:String(${S.expandExpr(attr(node, "title") || "")} || ""),value:String(${S.expandNoL10nExpr(attr(node, "value") || "")} || ""),...$spark,url:$made && !$made.getDisableLink() ? $made.getUrlWithParams() || "" : ""});
}
`)),
        // A nav-card is a container of a link (the title, the card's link; a text without one), the text and the child links.
        "nav-card": stmt((node, children) => guarded(node, `$openChildren({t:"container",id:$uid(${jsString(idOf(node))})});
{
    const $title = String(${S.expandExpr(attr(node, "title") || "")} || "");
    const $made = ${attr(node, "link") ? `sri.makeUrlByType(${jsString(attr(node, "link"))}, "transition", ${S.nodeLit(node, false)}, "true")` : "null"};
    if ($made && !$made.getDisableLink()) $emit({t:"link",id:$uid(${jsString(idOf(node) + ".link")}),text:$title,url:$made.getUrlWithParams() || "",kind:"anchor"});
    else if ($title) $emit({t:"text",id:$uid(${jsString(idOf(node) + ".title")}),text:$title});
    const $text = String(${S.expandExpr(attr(node, "text") || "")} || "");
    if ($text && $text !== "null") $emit({t:"text",id:$uid(${jsString(idOf(node) + ".text")}),text:$text});
}
${children}$closeChildren();
`)),
        "dynamic-dialog": stmt((node) => guarded(node, `{
    const $made = sri.makeUrlByType(${jsString(attr(node, "transition") || "")}, "transition", ${S.nodeLit(node, true)}, "true");
    let $button = String(${S.expandExpr(attr(node, "button-text") || "")} || "");${attr(node, "icon") ? `
    if (!$button.trim()) $button = $iconLabel(${jsString(attr(node, "icon"))}, ${tooltipText(node)});` : ""}
    $emit({t:"dynamicDialog",id:$uid(${idLit(node)}),url:$made ? ($made.getUrlWithParams() || "") : "",button:$button,title:${attr(node, "title") ? `String(${S.expandExpr(attr(node, "title"))} || "") || $button` : "$button"}${shortcutProp(node)}${keepProp(node)}});
}
`)),
        "dynamic-container": stmt((node) => `{
    const $made = sri.makeUrlByType(${jsString(attr(node, "transition") || "")}, "transition", ${S.nodeLit(node, true)}, "true");
    $emit({t:"dynamicContainer",id:$uid(${idLit(node)}),url:$made ? ($made.addParameter("_dynamic_container_id", ${idLit(node)}).getUrlWithParams() || "") : ""});
}
`),
        "image": stmt((node) =>
            `$emit({t:"image",id:$uid(${jsString(idOf(node))}),alt:String(${S.expandExpr(attr(node, "alt") || "")} || ""),url:String(${S.expandNoL10nExpr(attr(node, "url") || "")} || "")});\n`),
        // a code-view as a pre block of an html node, its lines kept
        "code-view": stmt((node) => guarded(node, `{
    const $code = ((t) => (t && t !== "null" ? String(t).replace(/\\s+$/, "") : ""))(ec.resource.expandNoL10n(${jsString(attr(node, "text") || "")}));
    if ($code) ${htmlNode(jsString(idOf(node)), '"<pre>" + $code.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;") + "</pre>"')}}
`)),
        // a map-view as the map component: its places as a list over a braille land mask, the attribution, and with pick a typed
        // latitude and longitude (ScreenSupport's mapViewExpr: WGS84, longitude first)
        "map-view": stmt((node) => guarded(node, `{ const $map = ${S.mapViewExpr(node, true)};
$emit({t:"component",id:$uid(${jsString(idOf(node))}),name:"map",props:Object.assign({}, $map.config, {attribution: $map.attribution})});
}
`)),
        "markdown-view": stmt((node) => guarded(node,
            `$emit({t:"markdown",id:$uid(${jsString(idOf(node))}),text:String(${S.markdownTextExpr(node)} || "")${flag(node, "live") ? ",live:true" : ""}});\n`)),
        "status-bar": stmt((node) => guarded(node, statusBarCode(node))),
        // The HTML when there is some, as blocks that keep its paragraphs and quotes, else the text.
        "html-view": stmt((node) => guarded(node, `{
    const $html = ec.resource.expandNoL10n(${jsString(attr(node, "html") || "")});
    if ($html && $html !== "null" && String($html).trim()) ${htmlNode(jsString(idOf(node)), "$html")}    else {
        const $text = ec.resource.expandNoL10n(${jsString(attr(node, "text") || "")});
        if ($text && $text !== "null") $emit({t:"text",id:$uid(${jsString(idOf(node))}),text:String($text).trim()});
        else ${htmlNode(jsString(idOf(node)), '""')}    }
}
`)),
        // Its items are compiled (button-menu is not opaque here) and are the menu's children: links, dialogs and the like.
        "button-menu": stmt((node) => {
            const items = node.children.filter((kid) => kid.name !== "image" && kid.name !== "parameter").map((kid) => kid.source || "").join("");
            return guarded(node, `{
    let $text = ${S.linkTextExpr(node)};
    if ($text == null || $text === "null") $text = "";
    $openChildren({t:"buttonMenu",id:$uid(${jsString(idOf(node))}),text:String($text)});
}
${items}$closeChildren();
`);
        }),
        // as qvt: a menu-item writes nothing
        "menu-item": stmt(() => ""),
        "tree": stmt(treeCode),
        // The row-selection actions are written by the form-list after the list, so nothing here; their forms are compiled.
        "row-selection": stmt(() => ""),
        "action": pass,
        "include-content": stmt((node) =>
            `$emit({t:"placeholder",id:$uid(${jsString(idOf(node))}),text:"include-content",url:String(${S.expandNoL10nExpr(attr(node, "location") || "")} || "")});\n`)
    };

    // Elements a form, link or list macro reads for itself, and elements the terminal does not draw.
    const formInternals = [
        "check", "date-find", "date-period", "time-range", "date-time", "display", "display-entity", "drop-down", "dynamic-options",
        "editable", "file", "hidden", "ignored", "lookup", "password", "radio", "range-find", "reset", "submit",
        "text-area", "text-find", "text-line", "scan-input", "entity-options", "list-options", "option", "depends-on", "field-layout",
        "field-ref", "form-list-column", "columns", "column", "auto-fields-entity", "auto-fields-service", "auto-fields-custom",
        "auto-widget-entity", "auto-widget-service", "exclude", "entity-find", "entity-find-one", "set",
        "hidden-parameters", "row-selection", "row-actions", "visible-when", "require-when", "editable-load", "action", "first-row",
        "second-row", "last-row", "parameter", "dialog", "tree-node", "tree-sub-node", "view-board", "view-calendar", "view-tree", "view-lanes"
    ];
    // chatter and record-files (IronStone R5), as the qvt client loads them: the subscreen the theme names
    // (STRT_CHATTER_SCREEN, STRT_RECORD_FILES_SCREEN) under the current app root, with the record, in a dynamic container,
    // whose own tui text gives the terminal view. The app root is the shortest start of this screen's path that mounts
    // the subscreen. The panels are the shell's, named by the /qapps theme: a terminal render under /apps has the internal
    // theme, so with no value there the shell's default theme names them. With no theme value, no record or no such
    // subscreen the user may open, a placeholder.
    const recordPanel = (themeType) => (node) => guarded(node, `{
    const $name = String(sri.getThemeValues(${jsString(themeType)})[0] || sri.getThemeValues(${jsString(themeType)}, "DEFAULT_QUASAR")[0] || "").trim();
    const $value = (text) => (text && text !== "null" ? String(text) : "");
    const $entity = $value(${S.expandNoL10nExpr(attr(node, "record-entity") || "")});
    const $record = $value(${S.expandNoL10nExpr(attr(node, "record-id") || "")});
    const $names = Array.from((sri.getScreenUrlInfo() || {}).fullPathNameList || []).map(String);
    let $panel = null;
    for (let $at = 0; $name && $entity && $record && !$panel && $at < $names.length; $at++) {
        try {
            const $url = sri.buildUrl("/" + $names.slice(0, $at).concat([$name]).join("/"));
            if (!$url.getDisableLink()) $panel = { url: $url, appRoot: $names[$at - 1] || "" };
        } catch (err) { /* not mounted at this depth */ }
    }
    if ($panel) {
        $panel.url.addParameter("recordEntity", $entity).addParameter("recordId", $record).addParameter("_dynamic_container_id", ${idLit(node)});
        if ($panel.appRoot) $panel.url.addParameter("appRoot", $panel.appRoot);
        $emit({t:"dynamicContainer",id:$uid(${idLit(node)}),url:$panel.url.getUrlWithParams() || ""});
    } else ${placeholderEmit(idOf(node), node.name, screenUrlExpr).trim()}
}
`);
    const macros = Object.assign({}, T.noops(formInternals), overrides);
    // The screen's record (the context element, as qvt's m-screen-context): not drawn; the terminal's quick create takes it,
    // as the browser's + menu does (recordEntity, recordId, recordTitle), and offers the kinds that need a record. Assist's
    // page state takes it and the state, up to 20 values by name, which an ai-opt-out section or screen does not send. With
    // no entity or id (an expression that comes to nothing) and no state nothing is sent.
    macros.context = stmt((node) => `{
    const $value = (text) => (text && text !== "null" ? String(text) : "");
    const $entity = $value(${S.expandNoL10nExpr(attr(node, "record-entity") || "")});
    const $record = $value(${S.expandNoL10nExpr(attr(node, "record-id") || "")});
    const $state = ${attr(node, "state") && !inAiOff(node) ? `Object.entries((${attr(node, "state")}) || {}).filter(([, $one]) => ["string", "number", "boolean"].includes(typeof $one)).slice(0, 20)` : "[]"};
    const $found = !!($entity && $record);
    if ($found) sri.watchRecord($entity, $record, ${attr(node, "viewers") !== "false"});
    if ($found || $state.length) $emit(Object.assign({t:"context",id:$uid(${jsString(idOf(node))}),entity:$found ? $entity : "",record:$found ? $record : "",title:${attr(node, "title") ? `$found ? $value(${S.expandExpr(attr(node, "title"))}) : ""` : '""'}},
        $state.length ? {state:Object.fromEntries($state.map(([$name, $one]) => [$name, String($one)]))} : {}));
}
`);
    macros.chatter = stmt(recordPanel("STRT_CHATTER_SCREEN"));
    macros["record-files"] = stmt(recordPanel("STRT_RECORD_FILES_SCREEN"));
    const unnamed = S.allElements.filter((name) => !macros[name]);
    if (unnamed.length) throw new Error("ScreenTui.js names no macro for " + unnamed.join(", "));

    // button-menu hands its items to its own macro, and the form-list places the forms of its row-selection actions, so
    // their children are generated, as in qvt.
    const opaque = S.opaqueElements.filter((name) => !["button-menu", "row-selection", "action"].includes(name));

    return { macros, opaque, prelude, epilogue };
})
