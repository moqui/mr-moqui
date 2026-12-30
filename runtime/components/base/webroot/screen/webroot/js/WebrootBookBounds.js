/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * How much a page of a book may come to once it is shown (docs/interfaces/Books.md, Limits), for js/WebrootBookPage.js in the frame
 * of a page. Some small things grow when a browser lays them out or draws them: what is named again each time, lengths, what is written before
 * every element, rules times elements. The browser does it all on one thread, in Firefox the one of the whole application, and nothing
 * stops it. The server holds what it cleans to the same limits by the same steps (crates/moqui-core/src/service/book/bounds.rs, whose tests
 * compare the lists here with its own); this is for a page that did not come by there, so it takes only what the server writes and is strict
 * about all else.
 *
 * window.MoquiBookBounds has
 *   sheet(css, place)   {parts, rules, tables, links} of a style sheet; place is "sheet", "page" or "drawing", and a part is a text or
 *                       {sheet, media}, one that it imports
 *   block(css, place)   the declarations of a style attribute
 *   attribute(el, name, text)   the value that an attribute keeps, or null
 *   settle(root, styles)   holds a whole page to the limits: 0 for one that is too much, else what it weighs, in elements
 */
(function () {
    "use strict";
    const MOST_ELEMENTS = 25000, MOST_DEPTH = 200, MOST_MATCHES = 40000000, MOST_DRAWN = 30000, MOST_LINKS_DEEP = 16;
    const MOST_CELLS = 400000, MOST_PLACES = 5000000, MOST_COLUMNS = 1000;
    const MOST_TEXT = 3000000, MOST_DRAWN_TEXT = 20000, MOST_LINES = 100000, MOST_TURNS = 2000, MOST_WORD = 20000, MOST_ACCENTS = 200;
    const MOST_NESTED = 24;
    const SVG = "http://www.w3.org/2000/svg", MATH = "http://www.w3.org/1998/Math/MathML", HTML = "http://www.w3.org/1999/xhtml";
    const PROPERTIES = new Set("align-content align-items align-self alignment-baseline background background-attachment background-clip background-color background-image \
        background-origin background-position background-repeat background-size baseline-shift block-size border border-block border-block-end \
        border-block-start border-bottom border-bottom-color border-bottom-left-radius border-bottom-right-radius border-bottom-style border-bottom-width \
        border-collapse border-color border-inline border-inline-end border-inline-end-color border-inline-end-style border-inline-end-width \
        border-inline-start border-inline-start-color border-inline-start-style border-inline-start-width border-left border-left-color border-left-style \
        border-left-width border-radius border-right border-right-color border-right-style border-right-width border-spacing border-style border-top \
        border-top-color border-top-left-radius border-top-right-radius border-top-style border-top-width border-width bottom box-decoration-break box-shadow \
        box-sizing break-after break-before break-inside caption-side clear clip clip-path clip-rule color color-interpolation color-interpolation-filters \
        color-scheme content counter-increment counter-reset counter-set cursor cx cy direction display dominant-baseline empty-cells fill fill-opacity \
        fill-rule filter flex flex-basis flex-direction flex-flow flex-grow flex-shrink flex-wrap float flood-color flood-opacity font font-family \
        font-feature-settings font-kerning font-language-override font-optical-sizing font-size font-size-adjust font-stretch font-style font-synthesis \
        font-variant font-variant-alternates font-variant-caps font-variant-east-asian font-variant-ligatures font-variant-numeric font-variant-position \
        font-variation-settings font-weight gap hanging-punctuation height hyphenate-character hyphenate-limit-chars hyphens image-rendering inline-size inset \
        inset-block inset-block-end inset-block-start inset-inline inset-inline-end inset-inline-start justify-content justify-items justify-self left \
        letter-spacing lighting-color line-break line-height list-style list-style-image list-style-position list-style-type margin margin-block \
        margin-block-end margin-block-start margin-bottom margin-inline margin-inline-end margin-inline-start margin-left margin-right margin-top marker \
        marker-end marker-mid marker-start mask max-block-size max-height max-inline-size max-width min-block-size min-height min-inline-size min-width \
        object-fit object-position opacity order orphans outline outline-color outline-offset outline-style outline-width overflow overflow-wrap overflow-x \
        overflow-y padding padding-block padding-block-end padding-block-start padding-bottom padding-inline padding-inline-end padding-inline-start \
        padding-left padding-right padding-top page-break-after page-break-before page-break-inside paint-order pointer-events position quotes r right row-gap \
        ruby-align ruby-position rx ry shape-rendering stop-color stop-opacity stroke stroke-dasharray stroke-dashoffset stroke-linecap stroke-linejoin \
        stroke-miterlimit stroke-opacity stroke-width tab-size table-layout text-align text-align-last text-anchor text-combine text-combine-upright \
        text-decoration text-decoration-color text-decoration-line text-decoration-skip-ink text-decoration-style text-decoration-thickness text-emphasis \
        text-emphasis-color text-emphasis-position text-emphasis-style text-fill-color text-indent text-justify text-orientation text-overflow text-rendering \
        text-shadow text-stroke text-stroke-color text-stroke-width text-transform text-underline-offset text-underline-position text-wrap top transform \
        transform-box transform-origin unicode-bidi user-select vector-effect vertical-align visibility white-space widows width word-break word-spacing \
        word-wrap writing-mode x y z-index ascent-override descent-override font-display line-gap-override size-adjust src unicode-range additive-symbols \
        fallback negative pad prefix range suffix symbols system".split(" "));
    const FUNCTIONS = new Set("abs annotation atan2 attr calc character-variant circle clamp color color-mix conic-gradient counter counters cos ellipse env fit-content format hsl \
        hsla hwb inset lab lch light-dark linear-gradient local matrix max min mod oklab oklch ornaments path polygon radial-gradient rect rem \
        repeating-conic-gradient repeating-linear-gradient repeating-radial-gradient rgb rgba rotate round scale scalex scaley sign sin skew skewx skewy \
        styleset stylistic swash symbols tan tech translate translatex translatey url var xywh".split(" "));
    const RECKONED = new Set(["calc", "min", "max", "clamp", "abs", "mod", "rem", "round"]);
    const PAINT = new Set(["clip-path", "fill", "filter", "marker", "marker-end", "marker-mid", "marker-start", "mask", "stroke"]);

    const plain = (name) => name.replace(/^-(webkit|moz|ms|o|epub)-/, "");
    const isDigit = (code) => code >= 48 && code <= 57;
    const isWord = (code) => (code >= 97 && code <= 122) || (code >= 65 && code <= 90) || isDigit(code) || code === 45 || code === 95 || code >= 128;
    // The end of the string that begins at `from`, and of a comment there
    const pastString = (text, from) => { let at = from + 1; while (at < text.length && text[at] !== text[from]) at += text[at] === "\\" ? 2 : 1; return Math.min(at + 1, text.length); };
    const pastComment = (text, from) => { const end = text.indexOf("*/", from + 2); return end < 0 ? text.length : end + 2; };

    // ---- styles ----

    // The largest number of `unit` that a property has. A drawing has units of its own, of which a page may be many
    function mostOf(property, unit, inDrawing, isUnder) {
        const isLetters = property === "font" || property === "font-size" || property === "line-height", isShadow = property === "box-shadow" || property === "text-shadow", isEdge = /^(border|outline)(?!.*(radius|spacing))/.test(property);
        const pixels = inDrawing ? 100000 : isLetters ? 400 : isShadow || isEdge ? 100 : 4000;
        switch (unit) {
            case "": return property === "line-height" || isUnder ? 10 : inDrawing ? 1000000 : 10000;
            case "fr": return 10000;
            case "%": return 1000;
            case "px": case "q": return pixels;
            case "pt": return pixels * 0.75;
            case "pc": return pixels / 16;
            case "in": return pixels / 100;
            case "cm": return pixels / 40;
            case "mm": return pixels / 4;
            case "deg": case "grad": case "rad": case "turn": return 36000;
            case "vw": case "vh": case "vmin": case "vmax": case "vi": case "vb": return 200;
            default: return isLetters || isEdge ? 10 : isShadow ? 5 : 200;
        }
    }
    // The value of a property with its numbers held to their ranges, or null for one that does not stay. With isGrowing a size of a font in
    // px or pt grows with the reader's, as one in em does by itself.
    function value(name, text, inDrawing, isGrowing) {
        const lower = name.toLowerCase(), isOwn = lower.startsWith("--"), property = plain(lower);
        if (!isOwn && !PROPERTIES.has(property)) return null;
        const grows = isGrowing && (property === "font" || property === "font-size");
        const { length } = text, open = [];
        let out = "", at = 0, isReckoned = false, variables = 0, products = 0, lists = 0, items = 1, words = 0, parts = 0, named = 0, isUnder = false;
        while (at < length) {
            const from = at, char = text[at], code = text.charCodeAt(at), isSigned = char === "+" || char === "-";
            const digit = text.charCodeAt(isSigned ? at + 1 : at), follows = text.charCodeAt(isSigned ? at + 2 : at + 1);
            if (char === '"' || char === "'") {
                at = pastString(text, at);
                if (!out.endsWith("url(")) words += at - from;
                // what is loaded is a member, or a picture or a font made of dots in the address itself
                else if (!/^["'](book:|#|data:(image\/(png|jpeg|gif|webp)|font\/(ttf|otf|woff2?));base64,)/.test(text.slice(from, from + 40))) return null;
                // a name that a browser would read as another one
                else if (text[from + 1] === "#") { named++; if (/[%\\]/.test(text.slice(from, at))) return null; }
            } else if (char === "#") {
                // a color, whatever digits it has
                at++;
                while (at < length && isWord(text.charCodeAt(at))) at++;
            } else if (char === "/" && text[at + 1] === "*") at = pastComment(text, at);
            else if (isDigit(digit) || (digit === 46 && isDigit(follows))) {
                if (isSigned) at++;
                while (at < length && (isDigit(text.charCodeAt(at)) || text[at] === ".")) at++;
                if ((text[at] === "e" || text[at] === "E") && isDigit(text.charCodeAt(at + (text[at + 1] === "+" || text[at + 1] === "-" ? 2 : 1)))) { at += 2; while (at < length && isDigit(text.charCodeAt(at))) at++; }
                const number = Number(text.slice(from, at)), start = at;
                if (text[at] === "%") at++; else while (at < length && isWord(text.charCodeAt(at))) at++;
                if (Number.isNaN(number) || (isUnder && open[open.length - 1] && Math.abs(number) < 1)) return null;
                const unit = text.slice(start, at).toLowerCase(), most = mostOf(property, unit, inDrawing, isUnder && !open.length);
                const written = Math.abs(number) > most ? Math.sign(number) * most + unit : text.slice(from, at);
                isUnder = false;
                parts++;
                out += grows && (unit === "px" || unit === "pt") ? "calc(" + written + "*var(--m-book-size,1))" : written;
                continue;
            } else if (isWord(code)) {
                while (at < length && isWord(text.charCodeAt(at))) at++;
                parts++;
                isUnder = false;
                if (text[at] === "(") {
                    const called = plain(text.slice(from, at).toLowerCase());
                    if (!FUNCTIONS.has(called) || (called === "url" && text[at + 1] !== '"' && text[at + 1] !== "'")) return null;
                    isReckoned = RECKONED.has(called);
                    if (called === "var") variables++;
                    if (called.endsWith("-gradient") || called === "attr" || called === "counters") lists++;
                }
            } else {
                if (char === "\\" || char === "{" || char === "}" || char === "@" || char === ";") return null;
                if (char === "(") { open.push(isReckoned || !!open[open.length - 1]); isReckoned = false; }
                else if (char === ")") open.pop();
                else if (char === "*") products++;
                else if (char === ",") items++;
                isUnder = char === "/" || (isUnder && char === " ");
                at++;
            }
            out += text.slice(from, at);
        }
        // a grid has as many places as its lines cross
        if (property === "display" && out.includes("grid")) return null;
        if (property === "src" || property === "unicode-range") return open.length ? null : out;
        const isOver = variables > 4 || named > 1 || (isOwn && (variables > 0 || out.includes("url(") || out.length > 1000)) || (property === "line-height" && variables > 0) || products > 1 || lists > 4
            || words > (property === "font-family" ? 2000 : 200) || items > 64 || (items > 8 && property.endsWith("-shadow")) || parts > 400 || open.length > 0;
        return isOver ? null : out;
    }
    // The parts of a text between those of `mark` that are in no string and no brackets
    function split(text, mark) {
        const parts = [];
        let from = 0, at = 0, depth = 0;
        while (at < text.length) {
            const char = text[at];
            if (char === '"' || char === "'") { at = pastString(text, at); continue; }
            if (char === "\\") at++;
            else if (char === "(" || char === "[") depth++;
            else if (char === ")" || char === "]") depth = Math.max(0, depth - 1);
            else if (char === mark && !depth) { parts.push(text.slice(from, at)); from = at + 1; }
            at++;
        }
        parts.push(text.slice(from));
        return parts;
    }
    const compounds = (selector) => split(selector, " ").flatMap((part) => split(part, ">")).flatMap((part) => split(part, "+")).filter(Boolean);
    // The selectors of a rule that stay, and how many rules they are to a browser: one that looks at what is around an element is as many as the
    // elements it looks at. Not those that look at all the elements before or after one.
    function selectors(head) {
        const kept = [];
        let count = 0;
        split(head.replace(/\s+/g, " "), ",").forEach((one) => {
            const short = one.trim(), selector = /(^|[^\\])(\\\\)*\\$/.test(short) ? short + " " : short, lower = selector.toLowerCase(), looks = compounds(selector).length;
            if (!looks || looks > 8 || selector.length > 1000 || [":has(", ":is(", ":where(", "-any(", ":matches(", ":host", " of "].some((word) => lower.includes(word))) return;
            if (lower.split(":not(").slice(1).some((inner) => /[ >+~]/.test(inner.split(")")[0])) || split(selector, "~").length > 1) return;
            count += looks > 3 ? 10 * looks : looks;
            kept.push(selector);
        });
        return kept.length ? { head: kept.join(","), count } : null;
    }
    // The parts of drawings that declarations name
    const linksOf = (selector, css) => (!css.includes('url("#') ? [] : split(css, ";").map((one) => /^\s*([\w-]+)\s*:[^]*?url\("#([^"]*)"/.exec(one)).filter(Boolean)
        .map(([, property, id]) => ({ selector, property: plain(property.toLowerCase()), id: id.replace(/\\/g, "") })));
    function block(css, place, isFont) {
        let out = "";
        split(css, ";").forEach((one) => {
            const at = one.indexOf(":"), said = one.slice(0, Math.max(0, at)), name = said.slice(said.includes("*/") ? said.lastIndexOf("*/") + 2 : 0).trim();
            if (at < 0 || !/^[\w-]+$/.test(name)) return;
            const given = value(name, one.slice(at + 1).trim(), place === "drawing", !isFont);
            if (given === null || (place === "sheet" && given.includes('url("#'))) return;
            out += name + ":" + given + ";";
        });
        return out;
    }
    // CSS is read once from its start to its end, past strings and comments, so its length is all that it costs
    function sheet(css, place) {
        const found = { parts: [], rules: 0, tables: false, links: [] };
        const { length } = css;
        let at = 0, text = "", ends = 0;
        // to the first of `marks` that is in no string, comment or brackets
        const upTo = (marks, isHead) => {
            let depth = 0, out = "", last = at;
            while (at < length) {
                const char = css[at];
                if (char === '"' || char === "'") { at = pastString(css, at); continue; }
                if (char === "/" && css[at + 1] === "*") { if (isHead) out += css.slice(last, at); at = pastComment(css, at); if (isHead) last = at; continue; }
                if (char === "\\") at++;
                else if (char === "(" || char === "[") depth++;
                else if (char === ")" || char === "]") depth = Math.max(0, depth - 1);
                else if ((!depth || char === "{" || char === "}") && marks.includes(char)) break;
                at++;
            }
            return out + css.slice(last, Math.min(at, length));
        };
        // past a block whose bracket is behind
        const skip = () => { for (let depth = 1; at < length && depth;) { upTo("{}"); depth += css[at] === "{" ? 1 : -1; at++; } };
        while (at < length) {
            const head = upTo("{};", true).trim(), end = css[at++], name = (/^@([\w-]+)/.exec(head) || [])[1];
            if (end === "}") { if (ends) { ends--; text += "}"; } continue; }
            if (end !== "{") {
                const given = name && name.toLowerCase() === "import" && head.length < 9000 ? /^@import\s+url\("([^"]*)"\)([^{}]*)$/i.exec(head) : null;
                if (given) { found.parts.push(text, { sheet: given[1], media: given[2].trim().slice(0, 1000) }); text = ""; }
                else if (name && name.toLowerCase() === "namespace" && /^@namespace\s+[\w-]*\s*"http:\/\/www\.(w3|idpf)\.org\/[\w/]+"$/i.test(head)) text += head + ";";
                continue;
            }
            const kind = name ? name.toLowerCase() : "";
            if (["media", "supports", "layer"].includes(kind) && !head.endsWith("\\") && head.length <= 1000 && ends < MOST_NESTED) { text += head + "{"; ends++; found.rules++; continue; }
            if (head.endsWith("\\") && kind) { skip(); continue; }
            if (kind && !["font-face", "page", "counter-style"].includes(kind)) { skip(); continue; }
            const from = at, inner = upTo("{}");
            if (css[at] === "{") { at = from; skip(); continue; }
            at++;
            const rule = kind ? { head, count: 1 } : selectors(head), given = rule && head.length <= 100000 ? block(inner, place, kind === "font-face") : "";
            if (!given) continue;
            found.rules += rule.count;
            if (given.includes("table")) found.tables = true;
            found.links.push(...linksOf(rule.head, given));
            text += rule.head + "{" + given + "}\n";
        }
        found.parts.push(text + "}".repeat(ends));
        return found;
    }

    // ---- attributes ----

    // The largest number in a text, whatever its sign, and how many there are
    function numbers(text) {
        let most = 0, count = 0;
        for (const [one] of text.matchAll(/\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|\.\d+(?:[eE][+-]?\d+)?/g)) { most = Math.max(most, Number(one)); count++; }
        return [most, count];
    }
    function attribute(el, name, text) {
        const first = (most) => { const number = parseFloat(text.trim().replace(/^\+/, "")); return number > most ? String(most) : text; };
        const space = el.namespaceURI, tag = String(el.localName);
        if (space === HTML || space === MATH) {
            if (["colspan", "rowspan", "columnspan", "span"].includes(name)) return first(100);
            if (space === HTML) return name === "width" || name === "height" ? first(tag === "img" ? 10000 : 4000) : ["border", "cellpadding", "cellspacing", "hspace", "vspace", "size"].includes(name) ? first(200) : text;
            if (name === "scriptlevel") return first(10);
            if (name === "scriptsizemultiplier") return null;
            if (name === "mathsize") return value("font-size", text);
            if (["width", "height", "depth", "lspace", "rspace", "voffset", "minsize", "maxsize", "linethickness", "columnspacing", "rowspacing", "framespacing", "columnwidth", "scriptminsize"].includes(name)) return value("width", text);
            return text;
        }
        if (space !== SVG || /^(class|id|result|in|in2|style|font-family|data-.*|aria-.*|title|lang|href|role)$/.test(name)) return text;
        if (PAINT.has(name)) return value(name, text, true);
        if (name === "pathLength") return null;
        if (name === "numOctaves") return first(8);
        const [most, count] = numbers(text);
        if (name === "stdDeviation") return most <= 20 ? text : null;
        if (["x", "y", "dx", "dy", "rotate"].includes(name) && count > 1000) return null;
        if (tag === "svg" && (name === "width" || name === "height")) return first(10000);
        return text.includes("#") || most <= 10000000 ? text : null;
    }

    // ---- a whole page ----

    const isTurn = (code) => (code >= 0x202a && code <= 0x202e) || (code >= 0x2066 && code <= 0x2069);
    const isAccent = (code) => (code >= 0x300 && code <= 0x36f) || (code >= 0x1ab0 && code <= 0x1aff) || (code >= 0x1dc0 && code <= 0x1dff) || (code >= 0x20d0 && code <= 0x20ff) || (code >= 0xfe20 && code <= 0xfe2f);
    const isBreak = (code) => code <= 32 || code === 0x85 || code === 0xa0 || (code >= 0x2000 && code <= 0x200a) || (code >= 0x2e80 && code <= 0xd7ff) || (code >= 0xf900 && code <= 0xfaff) || code >= 0xff00;
    // The length of the text of a page, or Infinity for one of a kind that takes a browser long: very much, or much of it one word, one
    // letter, or turned about
    function textOf(root) {
        const walker = root.ownerDocument.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_CDATA_SECTION);
        let all = 0, drawn = 0, lines = 0, turns = 0;
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
            const { data, parentElement: parent } = node;
            if (parent && parent.localName === "style") continue;
            all += data.length;
            if (parent && parent.namespaceURI === SVG) drawn += data.length;
            if (all > MOST_TEXT || drawn > MOST_DRAWN_TEXT) return Infinity;
            let word = 0, accents = 0;
            for (let at = 0; at < data.length; at++) {
                const code = data.charCodeAt(at);
                if (code === 10) lines++; else if (isTurn(code)) turns++;
                word = isBreak(code) ? 0 : word + 1;
                accents = isAccent(code) ? accents + 1 : 0;
                if (word > MOST_WORD || accents > MOST_ACCENTS) return Infinity;
            }
        }
        return lines > MOST_LINES || turns > MOST_TURNS ? Infinity : all;
    }
    const SPANS = ["colspan", "rowspan", "columnspan", "span"], TABLES = new Set(["table", "thead", "tbody", "tfoot", "mtable"]);
    const span = (el, name) => Math.max(1, parseInt(el.getAttribute(name), 10) || 1);
    const sum = (list) => list.reduce((all, one) => all + one, 0);
    // Whether the rows in a table or a part of one, or its columns as it names them, are more than a table has
    function isLarge(table) {
        let rows = 0, columns = 0, named = 0, places = 0;
        for (const child of table.children) {
            const cells = () => Array.from(child.children);
            if (child.localName === "tr" || child.localName === "mtr") {
                const wide = (cell) => Math.max(span(cell, "colspan"), span(cell, "columnspan"));
                rows++;
                columns = Math.max(columns, sum(cells().map(wide)));
                places += sum(cells().map((cell) => wide(cell) * span(cell, "rowspan")));
            }
            else if (child.localName === "col") named += span(child, "span");
            else if (child.localName === "colgroup") named += Math.max(span(child, "span"), sum(cells().map((col) => span(col, "span"))));
        }
        return named > MOST_COLUMNS || columns > MOST_COLUMNS || rows * columns > MOST_CELLS || places > MOST_CELLS;
    }
    // The most places that a table would have: the children of an element times the most of any of them; Infinity for a table that is over
    function cells(all) {
        let most = 0;
        for (const el of all) {
            if (TABLES.has(el.localName) && isLarge(el)) {
                el.querySelectorAll("*").forEach((one) => SPANS.forEach((name) => Element.prototype.removeAttribute.call(one, name)));
                if (isLarge(el)) return Infinity;
            }
            let longest = 0, count = 0;
            for (let child = el.firstElementChild; child; child = child.nextElementSibling) { count++; longest = Math.max(longest, child.childElementCount); }
            most = Math.max(most, count * longest);
        }
        return most;
    }
    // Whether the last compound of a selector may be of the element: its name, its id and its classes, whatever else it asks
    const mayBe = (selector, el) => selector.includes("\\") || split(selector, ",").some((one) => {
        const last = compounds(one.trim()).pop() || "", names = last.split(/[[:]/)[0];
        return (names.match(/[.#]?[^.#]+/g) || []).every((part) => part.includes("/*") || (part[0] === "." ? el.classList.contains(part.slice(1)) : part[0] === "#" ? el.getAttribute("id") === part.slice(1) : ["*", el.localName.toLowerCase()].includes(part.split("|").pop().toLowerCase())));
    });
    const wayOf = (name) => ({ href: "again", mask: "surface", "clip-path": "surface", filter: "filter", fill: "paint", stroke: "paint" }[name] || (/^marker(-start|-mid|-end)?$/.test(name) ? "marker" : null));
    // Count what the parts of drawings take in of each other, each time for all that is in it, and take away the names by which it would be too
    // much, those that go round in a circle, and those that follow each other too often. Answers how much is drawn again.
    function links(root, all, styles) {
        const named = new Map(), drawn = new Map(), open = new Set(), next = [root];
        for (const el of all) { const id = el.getAttribute("id"); if (id && !named.has(id)) named.set(id, el); }
        if (styles.length * all.length > 20000000) styles = [];
        const linked = (el) => {
            const found = new Map(), add = (name, id) => { if (wayOf(name) && (named.has(id) || id.includes("%")) && !found.has(name)) found.set(name, id.includes("%") ? el : named.get(id)); };
            linksOf("", el.getAttribute("style") || "").forEach((one) => add(one.property, one.id));
            styles.forEach((one) => { if (mayBe(one.selector, el)) add(one.property, one.id); });
            if (el.namespaceURI === SVG) for (const attr of el.attributes) {
                if (attr.localName === "href") { if (el.localName !== "a" && attr.value.startsWith("#")) add("href", attr.value.slice(1)); }
                else linksOf("", attr.localName + ":" + attr.value).forEach((one) => add(one.property, one.id));
            }
            // what is drawn again first: the others count for it too
            return new Map(Array.from(found).sort(([a], [b]) => (b === "href") - (a === "href")));
        };
        let left = MOST_DRAWN;
        while (next.length) {
            const el = next[next.length - 1];
            if (drawn.has(el)) { next.pop(); continue; }
            const found = linked(el);
            if (!open.has(el)) {
                open.add(el);
                for (const child of el.children) if (!drawn.has(child)) next.push(child);
                found.forEach((target) => { if (!drawn.has(target) && !open.has(target)) next.push(target); });
                continue;
            }
            next.pop();
            const line = el.getAttribute("d") || el.getAttribute("points"), sums = { elements: 1, points: line ? Math.floor(numbers(line)[1] / 2) + 1 : 2, deep: 0 };
            for (const child of el.children) { const one = drawn.get(child); if (one) { sums.elements += one.elements; sums.points += one.points; sums.deep = Math.max(sums.deep, one.deep); } }
            found.forEach((target, name) => {
                // none for one that is still open: it would be in itself
                const inner = drawn.get(target), way = wayOf(name);
                const cost = !inner || inner.deep >= MOST_LINKS_DEEP ? Infinity : way === "again" ? inner.elements : way === "marker" ? sums.points * inner.elements : way === "filter" ? inner.elements * 1500
                    : way === "surface" ? inner.elements + 20 : /Gradient$/.test(target.localName) ? Math.floor(inner.elements / 16) : (inner.elements + 20) * sums.elements;
                if (cost > left) {
                    Array.from(el.attributes).forEach((attr) => { if (attr.localName === name) el.removeAttributeNode(attr); });
                    if (name !== "href") el.setAttribute("style", (el.getAttribute("style") || "").replace(/;*$/, ";") + name + ":none!important;");
                    return;
                }
                left -= cost;
                sums.elements += cost;
                if (way === "again") sums.points += inner.points;
                sums.deep = Math.max(sums.deep, inner.deep + 1);
            });
            drawn.set(el, sums);
        }
        return MOST_DRAWN - left;
    }
    function settle(root, { rules, tables, links: named }) {
        const all = [root].concat(Array.from(root.querySelectorAll("*"))), text = textOf(root);
        if (rules * all.length > MOST_MATCHES || text === Infinity) return 0;
        const places = cells(all);
        if (places === Infinity || (tables && places > MOST_PLACES)) return 0;
        return all.length + Math.floor(text / 200) + (all.some((el) => el.namespaceURI === SVG) ? links(root, all, named) : 0);
    }
    // Before anything else is done with a page: how many elements it has, and how deep they go
    function isLargeTree(root) {
        const all = root.getElementsByTagName("*");
        if (all.length > MOST_ELEMENTS) return true;
        const deep = new Map([[root, 1]]);
        for (const el of all) { const depth = deep.get(el.parentElement) + 1; if (depth > MOST_DEPTH) return true; deep.set(el, depth); }
        return false;
    }

    window.MoquiBookBounds = { sheet, block, attribute, settle, isLargeTree, PAINT };
})();
