/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// moqui-highlight.js in the page, on the vendored highlight.js: a block marks its code lines (data-code) and names its file
// (data-highlight-file); a whole file keeps a token's color over several lines, a diff's lines are each alone and a line with
// marks keeps them, and a file of no known language stays as it is.
"use strict";

const block = (mode, file, lines) => {
    const element = document.createElement("pre");
    element.setAttribute("data-highlight", mode);
    element.setAttribute("data-highlight-file", file);
    element.innerHTML = lines.map((line, i) => '<span id="L' + (i + 1) + '"><a class="n">' + (i + 1) + "</a><span data-code>" + line + "</span></span>").join("\n");
    document.body.appendChild(element);
    return element;
};
const codeOf = element => Array.from(element.querySelectorAll("[data-code]")).map(line => line.innerHTML);

test("a whole file is highlighted together, each line in its own element, its numbers left alone", () => {
    const element = block("file", "src/Example.java", ["/* one", "   two */", "int x = 1 &lt; 2;"]);
    moquiHighlight.highlightAll();
    const lines = codeOf(element);
    assert.equal(lines.length, 3);
    assert.equal(lines[0], '<span class="hljs-comment">/* one</span>');
    assert.equal(lines[1], '<span class="hljs-comment">   two */</span>');
    assert.match(lines[2], /<span class="hljs-type">int<\/span>/);
    // escaped text stays text
    assert.match(lines[2], /&lt;/);
    assert.equal(element.querySelector("#L2 a.n").textContent, "2");
    assert.equal(element.dataset.highlighted, "true");
});

test("a diff's lines are each alone, and a line with changed words marked keeps its marks", () => {
    const element = block("lines", "lib.rs", ["fn main() {}", 'let <span class="x">a</span> = 1;']);
    moquiHighlight.highlightAll();
    const lines = codeOf(element);
    assert.match(lines[0], /<span class="hljs-keyword">fn<\/span>/);
    assert.equal(lines[1], 'let <span class="x">a</span> = 1;');
});

test("a file of no known language stays as the page wrote it", () => {
    const element = block("file", "notes", ["int x = 1;"]);
    moquiHighlight.highlightAll();
    assert.deepEqual(codeOf(element), ["int x = 1;"]);
});
