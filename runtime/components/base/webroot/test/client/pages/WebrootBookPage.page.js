/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// A page of a book in its frame, by the messages of its port: what it asks for, holds and says.
"use strict";
const COLORS = { ground: "#ffffff", text: "#1b1b1b", link: "#1a5fb4", isOwn: true, marks: { yellow: "#ffd54f" }, find: "#ffb74d", found: "#ffb300", selection: "#6496f0" };
const VIEW = { isPaged: true, columns: 1, size: 100, family: "book", line: 0, margin: "normal", isHyphenated: false, isMoving: false, colors: COLORS };

// a frame with `body`, whose members are given by `member(path)`; said has all that it said
async function open(body, { head = "", member = () => null, view = {}, marks = {}, at = { edge: "start" } } = {}) {
    const frame = document.createElement("iframe"), channel = new MessageChannel(), said = [], waits = [];
    frame.style.cssText = "position:fixed;left:0;top:0;border:0;width:500px;height:400px";
    frame.srcdoc = '<!doctype html><html><head><script src="/libs/foliate/foliate.min.js"></script><script src="/js/WebrootBookPage.js"></script></head><body></body></html>';
    const loaded = new Promise((resolve) => { frame.onload = resolve; });
    document.body.appendChild(frame);
    await loaded;
    const port = channel.port1, say = (message) => port.postMessage(message);
    const heard = (check, what) => { const found = said.find(check); if (found) return Promise.resolve(found); return new Promise((resolve, reject) => { waits.push({ check, resolve }); setTimeout(() => reject(new Error("waited for " + (what || check))), 8000); }); };
    port.onmessage = ({ data }) => {
        said.push(data);
        if (data.t === "need") say(Object.assign({ t: "member", id: data.id }, member(data.path)));
        waits.forEach((one) => { if (one.check(data)) one.resolve(data); });
    };
    frame.contentWindow.postMessage({ t: "port" }, "*", [channel.port2]);
    await heard((one) => one.t === "ready", "ready");
    say({ t: "show", page: { text: '<html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title>' + head + "</head><body>" + body + "</body></html>", path: "one.xhtml", base: "epubcfi(/6/2)", language: "en", ids: [] }, view: Object.assign({}, VIEW, view), at, marks });
    await heard((one) => one.t === "place" || one.t === "failed", "a place");
    return { frame, say, said, heard, document: frame.contentDocument, window: frame.contentWindow, close() { port.close(); frame.remove(); } };
}
const words = (count) => Array.from({ length: count }, (none, n) => "<p>Paragraph " + n + " of the lane behind the house, that runs down to the water.</p>").join("");

test("each style sheet is taken in once, and only the sizes of its fonts grow with the reader's", async () => {
    const asked = [];
    // each of these has the two after it
    const sheet = (n) => '@import url("book:' + (n + 1) + '.css"); @import url("book:' + (n + 2) + '.css"); p { width: ' + "1".repeat(20000) + 'px }';
    const member = (path) => { asked.push(path); return path === "0.css" ? { text: sheet(0) + 'p { font: 10px/1.5 serif; margin-left: 10px } p::after { content: "font-size:10px" /* font-size:10px */ }' } : { text: sheet(parseInt(path, 10)) }; };
    const page = await open("<p>One</p>", { head: '<link rel="stylesheet" href="book:0.css"/>'.repeat(3), member, view: { size: 200 } });
    assert.ok(asked.length <= 64 && new Set(asked).size === asked.length, asked.length + " sheets");
    const p = page.document.querySelector("p"), look = page.window.getComputedStyle(p);
    assert.equal([look.fontSize, look.marginLeft, page.window.getComputedStyle(p, "::after").content].join(" "), '20px 10px "font-size:10px"');
    page.close();
});

test("a script of a page is not there to run", async () => {
    const page = await open('<p onclick="top.ran = 1">Words</p><script>top.ran = 1</script><svg xmlns="http://www.w3.org/2000/svg" onload="top.ran = 1"><script>top.ran = 1</script></svg><img src="/none.png" onerror="top.ran = 1"/>', { head: "<script>top.ran = 1</script>" });
    page.document.querySelector("p").click();
    assert.equal([page.document.querySelectorAll("script, [onload], [onerror], [onclick], img[src]").length, page.document.body.children.length, window.ran].join(" "), "0 4 ");
    page.close();
});

test("what would load or lead somewhere by itself is empty in its place, and an area is followed by the reader", async () => {
    const outer = ['<iframe srcdoc="x" src="/x"><p>in</p></iframe>', '<object data="/x"><embed src="/x"/></object>', '<template><img src="/x"/></template>', '<meta http-equiv="refresh" content="0;url=/x"/>', '<link rel="prerender" href="/x"/>', '<base href="/x"/>', '<form action="/x" ping="/x"><input name="attributes"/><input name="localName"/></form>'];
    const page = await open('<p>Words</p>' + outer.join("") + '<svg xmlns="http://www.w3.org/2000/svg"><g><foreignObject><iframe xmlns="http://www.w3.org/1999/xhtml" src="/x"/></foreignObject></g></svg>' +
        '<map name="m"><area shape="rect" coords="0,0,9,9" href="book:two.xhtml#a"/><area shape="rect" coords="9,9,18,18" href="/x"/></map><a href="/x" ping="/x">a</a><p id="last">Last</p>', { head: '<link rel="preconnect" href="/x"/><link rel="dns-prefetch stylesheet" href="/x"/>' });
    const { document: held } = page;
    assert.equal(held.querySelectorAll("iframe, object, embed, template, meta, link, base, [href^='/'], [src^='/'], [ping], [action], area[href]").length, 0);
    assert.equal([page.window.length, Array.from(held.body.children).indexOf(held.getElementById("last"))].join(" "), "0 " + (outer.length + 4));
    held.querySelector("area").click();
    const link = await page.heard((one) => one.t === "link", "the area");
    assert.equal(link.path + "#" + link.fragment, "two.xhtml#a");
    page.close();
});

test("a place is said to be the person's own only when they went there", async () => {
    const page = await open(words(60) + '<p><img src="book:late.png" alt=""/></p>', { at: { edge: "end" }, view: { isPaged: false } });
    const last = () => page.said.filter((one) => one.t === "place").pop();
    assert.ok(last().isWhole);
    // larger letters, a narrower page, and a text that got shorter under the reader's hands
    page.say({ t: "view", view: Object.assign({}, VIEW, { isPaged: false, size: 150 }) });
    await page.heard((one) => one.t === "place" && one.screens > last().screens - 1 && one.reason === "layout", "larger letters");
    page.frame.style.width = "300px";
    await new Promise((resolve) => setTimeout(resolve, 250));
    Array.from(page.document.querySelectorAll("p")).slice(20).forEach((p) => { p.style.display = "none"; });
    await new Promise((resolve) => setTimeout(resolve, 300));
    assert.equal(page.said.filter((one) => one.t === "place" && ["turn", "go"].includes(one.reason)).length, 0);
    page.say({ t: "turn", by: -1, reason: "button" });
    await page.heard((one) => one.t === "place" && one.reason === "turn", "a turn");
    page.close();
});
