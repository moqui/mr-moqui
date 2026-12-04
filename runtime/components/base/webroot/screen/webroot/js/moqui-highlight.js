/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Source code highlighted on an html page, with the vendored highlight.js (libs/highlightjs), loaded only when the page has
 * code. A page loads this file alone; it uses MoquiLib.js (moqui.code: the language of a file name, splitLines;
 * moqui.loadScript), loading it first when the page has not. It has no inline code, so a page under CSP script-src 'self'
 * loads it as it is. Without JavaScript the code shows as the page wrote it.
 *
 * An element with data-highlight-file="<file name or path>" holds code lines, each the text of an element with data-code
 * (the line's text alone: no line number, sign or anchor). Its data-highlight says how:
 *   file   the lines are one file in order: highlighted together, so a comment or string over several lines keeps its color
 *   lines  each line alone (a diff, whose lines come from two versions): a line whose element holds other elements (marks
 *          of changed words) is left as it is
 * A file over 512 KB, or of a language the bundle does not have, stays plain. The light and dark styles follow the page's
 * color scheme. README.md has the attributes.
 */
(function (root) {
    "use strict";
    const doc = root.document;
    if (!doc) return;
    const MAX_CHARS = 512 * 1024;
    const LIBRARY = "/libs/highlightjs/highlight.min.js";
    const STYLES = [
        ["/libs/highlightjs/styles/github.min.css", "(prefers-color-scheme: light), (prefers-color-scheme: no-preference)"],
        ["/libs/highlightjs/styles/github-dark.min.css", "(prefers-color-scheme: dark)"]
    ];

    // the code lines of a block, and the highlight.js language of its file (null: leave it plain)
    const languageOf = (block) => {
        const language = root.moqui.code.languageOf(block.getAttribute("data-highlight-file"));
        return language !== "plaintext" && root.hljs && root.hljs.getLanguage(language) ? language : null;
    };
    const highlight = (text, language) => root.hljs.highlight(text, { language, ignoreIllegals: true }).value;

    // a whole file: its lines' text together, the highlighted lines back into their elements
    function highlightFile(block, language) {
        const lines = Array.from(block.querySelectorAll("[data-code]"));
        const text = lines.map((line) => line.textContent).join("\n");
        if (!lines.length || text.length > MAX_CHARS) return;
        const html = root.moqui.code.splitLines(highlight(text, language));
        if (html.length !== lines.length) return;
        lines.forEach((line, i) => { line.innerHTML = html[i]; });
    }
    // a diff: each line alone; one with changed words marked keeps its marks
    function highlightLines(block, language) {
        let chars = 0;
        for (const line of block.querySelectorAll("[data-code]")) {
            if (line.children.length) continue;
            chars += line.textContent.length;
            if (chars > MAX_CHARS) return;
            line.innerHTML = highlight(line.textContent, language);
        }
    }
    function highlightAll() {
        for (const block of doc.querySelectorAll("[data-highlight-file]")) {
            if (block.dataset.highlighted) continue;
            block.dataset.highlighted = "true";
            const language = languageOf(block);
            if (!language) continue;
            try {
                if (block.getAttribute("data-highlight") === "lines") highlightLines(block, language);
                else highlightFile(block, language);
            } catch (error) {
                // a line the library cannot take leaves the block as the page wrote it
            }
        }
    }
    // MoquiLib.js, once: the page's own when it has one (an island's scripts), else loaded here
    function withLib(then) {
        if (root.moqui && root.moqui.code && root.moqui.loadScript) return then();
        const script = doc.createElement("script");
        script.src = "/js/MoquiLib.js";
        script.addEventListener("load", () => { if (root.moqui && root.moqui.code) then(); }, { once: true });
        doc.head.appendChild(script);
    }
    function start() {
        if (!doc.querySelector("[data-highlight-file]")) return;
        withLib(load);
    }
    function load() {
        for (const [href, media] of STYLES) {
            if (doc.querySelector('link[href="' + href + '"]')) continue;
            const link = doc.createElement("link");
            link.rel = "stylesheet";
            link.href = href;
            link.media = media;
            doc.head.appendChild(link);
        }
        root.moqui.loadScript(LIBRARY, null, () => !!root.hljs).then(highlightAll, () => {});
    }
    root.moquiHighlight = { start, highlightAll };
    if (doc.readyState === "loading") doc.addEventListener("DOMContentLoaded", start, { once: true });
    else start();
})(globalThis);
