/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The document that holds the pages of an e-book (GET /bookFrame; docs/interfaces/Books.md, "The frames"), on this site's
 * origin and framed by m-book-reader (js/WebrootBookReader.js). It makes a frame for each page of the book: srcdoc in
 * sandbox="allow-scripts", so of an opaque origin that reaches nothing of this one, and with the policy of this document,
 * by which it can ask for nothing. js/WebrootBookPage.js, with js/WebrootBookBounds.js, is the only script in it. With ?kind=pdf the one
 * frame is of a whole PDF, by js/WebrootPdfPage.js, and the policy lets it make workers of bytes.
 *
 * It takes a port from the page around it, once. Over it come open {id, title} with a port for the new frame, place {list:
 * [{id, x, y, width, height, scale, isShown}]}, focus {id} and close {id}; it says left {id} when a frame went elsewhere,
 * which its policy stops, and then the frame is gone. What a frame shows or says passes by here unseen.
 */
(function () {
    "use strict";
    const nonce = document.currentScript.nonce;
    const version = (/[?&]v=([\w.-]{1,40})/.exec(window.location.search) || [])[1];
    const query = version ? "?v=" + version : "";
    const isPdf = /[?&]kind=pdf(&|$)/.test(window.location.search);
    const source = '<!doctype html><html><head><meta charset="utf-8">' + (isPdf ? ["/js/WebrootPdfPage.js"] : ["/libs/foliate/foliate.min.js", "/js/WebrootBookBounds.js", "/js/WebrootBookPage.js"])
        .map((src) => '<script nonce="' + nonce + '" src="' + src + query + '"></' + "script>").join("") + "</head><body></body></html>";
    const frames = new Map();
    let port = null;

    function open(id, title, given) {
        const frame = document.createElement("iframe");
        frame.setAttribute("sandbox", "allow-scripts");
        frame.setAttribute("referrerpolicy", "no-referrer");
        frame.setAttribute("allow", "");
        frame.setAttribute("title", String(title || ""));
        frame.style.visibility = "hidden";
        frame.inert = true;
        let loads = 0;
        frame.addEventListener("load", () => {
            loads += 1;
            if (loads === 1) { frame.contentWindow.postMessage({ t: "port" }, "*", [given]); return; }
            close(id);
            port.postMessage({ t: "left", id });
        });
        frame.srcdoc = source;
        frames.set(id, frame);
        document.body.appendChild(frame);
    }
    function close(id) {
        const frame = frames.get(id);
        if (frame) frame.remove();
        frames.delete(id);
    }
    function place(list) {
        list.forEach((one) => {
            const frame = frames.get(one.id);
            if (!frame) return;
            Object.assign(frame.style, { left: one.x + "px", top: one.y + "px", width: one.width + "px", height: one.height + "px",
                transform: one.scale && one.scale !== 1 ? "scale(" + one.scale + ")" : "none", visibility: one.isShown ? "visible" : "hidden" });
            frame.inert = !one.isShown;
            if (one.title) frame.title = one.title;
        });
    }

    window.addEventListener("message", (event) => {
        if (port || event.source !== window.parent || event.origin !== window.location.origin || !event.data || event.data.t !== "book" || !event.ports[0]) return;
        port = event.ports[0];
        port.onmessage = ({ data, ports }) => {
            if (data.t === "open") open(data.id, data.title, ports[0]);
            else if (data.t === "place") place(data.list);
            else if (data.t === "close") close(data.id);
            else if (data.t === "focus" && frames.has(data.id)) {
                // one that had the focus before the person was elsewhere is still the active element here, and to focus that does nothing
                if (document.activeElement) document.activeElement.blur();
                frames.get(data.id).focus();
            }
        };
    });
})();
