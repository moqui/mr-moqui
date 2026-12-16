/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * Pictures of the user's page taken in the user's own browser (docs/ai/Assist.md "Pictures of the user's page"), with what is
 * kept from AI covered first by the page's one answer to that (js/WebrootAssistPage.js page.reader):
 *
 *   - page.picture: for the agent's `page` tool, in the Desktop app alone, which captures its own window without a prompt
 *     (window.moquiDesktop.capturePage). The answer names the image, kept with the conversation first. Elsewhere it answers
 *     "failed", and the server draws the page itself.
 *   - assist.share: "Share this tab with Assist" in the composer's attach menu, always the user's own click: one frame of what they
 *     pick in the browser's prompt, or of the Desktop app's window, shown to them before it is attached to their message.
 *
 * Loaded after WebrootAssistPage.js (qapps.xml).
 */
(function (root) {
    "use strict";
    const moqui = root.moqui || {};
    const assist = moqui.assist || {};
    const page = assist.page;
    if (!page) return;
    const h = function () { return root.Vue.h.apply(null, arguments); };
    const R = (name) => root.Vue.resolveComponent(name);
    const T = (text) => (moqui.l10n && typeof moqui.l10n.localize === "function" ? moqui.l10n.localize(String(text)) : String(text));
    const COVER = "data-ai-covered";
    const MARKED = '[data-ai-opt-out], [data-ai-field], [data-assist-self="terminal"], iframe, frame, object, embed, portal, fencedframe';
    const SECRET_TEXT = /\b(pass(word|wd|code)|token|secret|api.?key|access.?key|private.?key)\b\s*[:=]\s*\S+|\b(sk-|gh[pousr]_|xox[abprs]-|AKIA|eyJ)[\w.-]{12,}/i;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    // the page drawn again, or a moment: a tab out of sight draws nothing
    const drawnAgain = () => Promise.race([new Promise((resolve) => root.requestAnimationFrame(() => root.requestAnimationFrame(resolve))), wait(400)]);

    // ---- covering ----

    // The elements a picture may not show: what is marked, the secret fields, the parts whose screen is not known, the dialogs and menus
    // of such places, and a vault's page whole. For the agent Assist itself too, which may stand over the page.
    page.hiddenParts = (forAgent) => {
        const doc = root.document;
        const reader = page.reader();
        const out = new Set(doc.querySelectorAll(MARKED + (forAgent ? ', [data-assist-self]:not(.m-assist-point)' : "")));
        doc.querySelectorAll("input, textarea").forEach((el) => { if (page.secret(el, page.nameOf(el, "textbox"))) out.add(el.closest(".q-field") || el); });
        reader.known.containers.forEach((one) => { if (!one.dialog && one.els.some((el) => page.closed(el))) one.els.forEach((el) => out.add(el)); });
        reader.reach.forEach((el) => { if (reader.why(el)) out.add(el); });
        doc.querySelectorAll(".q-dialog, .q-menu").forEach((el) => {
            if (!el.querySelector("[data-assist-self], #m-palette") && !el.matches(".m-assist-popup") && reader.why(el)) out.add(el);
        });
        // and text that names a secret, or has the shape of a token, which the server takes out of what is read as text
        const texts = doc.createTreeWalker(doc.body, root.NodeFilter.SHOW_TEXT);
        for (let node = texts.nextNode(); node; node = texts.nextNode()) if (SECRET_TEXT.test(node.data) && node.parentElement) out.add(node.parentElement);
        // and the same in a field, whatever its name
        doc.querySelectorAll("input, textarea, select").forEach((el) => {
            const value = el.tagName === "SELECT" ? Array.from(el.selectedOptions || []).map((one) => one.textContent).join(" ") : el.value;
            if (SECRET_TEXT.test(value || "")) out.add(el.closest(".q-field") || el);
        });
        // a wrapper with no box of its own is covered by what is in it, or by what it is in when it holds text itself
        const boxes = new Set();
        const add = (el) => {
            if (root.getComputedStyle(el).display !== "contents") { boxes.add(el); return; }
            if (Array.from(el.childNodes).some((node) => node.nodeType === 3 && node.data.trim())) { if (el.parentElement) add(el.parentElement); return; }
            Array.from(el.children).forEach(add);
        };
        out.forEach(add);
        return boxes;
    };
    // take() with those parts covered: what it gives, or null when the page showed more of them meanwhile, twice
    page.covered = (take, forAgent) => {
        const once = () => {
            const boxes = page.hiddenParts(forAgent);
            boxes.forEach((el) => el.setAttribute(COVER, ""));
            const off = () => boxes.forEach((el) => el.removeAttribute(COVER));
            return drawnAgain().then(take).then((taken) => {
                const missed = Array.from(page.hiddenParts(forAgent)).some((el) => !el.hasAttribute(COVER));
                off();
                return missed ? null : taken;
            }, (err) => { off(); throw err; });
        };
        return once().then((taken) => (taken === null ? once() : taken));
    };

    // ---- the Desktop app's window ----

    const host = () => { const app = root.moquiDesktop; return app && typeof app.capturePage === "function" ? app : null; };
    const bytesOf = (data) => { const text = root.atob(data); const out = new Uint8Array(text.length); for (let at = 0; at < text.length; at++) out[at] = text.charCodeAt(at); return out; };
    // the part of the window the page has: without the shell's header and menu and Assist beside it, but with the dialogs
    const pageClip = () => {
        const doc = root.document.documentElement;
        const rects = page.areas().filter((area) => !area.left && area.el.getClientRects().length).map((area) => {
            if (area.popup) return (area.el.querySelector(".q-dialog__inner > *") || area.el).getBoundingClientRect();
            const rect = area.el.getBoundingClientRect(), within = page.pageArea();
            return { left: Math.max(rect.left, within.left), top: Math.max(rect.top, within.top), right: Math.min(rect.right, within.right), bottom: Math.min(rect.bottom, within.bottom) };
        }).filter((rect) => rect.right > rect.left && rect.bottom > rect.top);
        if (!rects.length) return null;
        const left = Math.max(0, Math.min(...rects.map((one) => one.left))), top = Math.max(0, Math.min(...rects.map((one) => one.top)));
        return { x: left, y: top, width: Math.min(doc.clientWidth, Math.max(...rects.map((one) => one.right))) - left, height: Math.min(root.innerHeight, Math.max(...rects.map((one) => one.bottom))) - top };
    };
    // clip is in the window, and the app takes it in the page
    const captured = (clip, forAgent) => page.covered(() => host().capturePage(clip ? Object.assign({}, clip, { x: clip.x + root.scrollX, y: clip.y + root.scrollY }) : null), forAgent)
        .then((taken) => (taken && taken.data ? new root.File([bytesOf(taken.data)], "page." + (taken.type === "image/jpeg" ? "jpg" : "png"), { type: taken.type || "image/png" }) : null));

    // The picture the agent asked for (a ref, or what is in the window): {ok: true, image, screens}, else {ok: false, problem}, "failed" where
    // the server is to draw it.
    page.picture = (p) => {
        const failed = { ok: false, problem: "failed" };
        const convo = assist.state.convo;
        if (!host() || !convo.conversationId) return Promise.resolve(failed);
        if (assist.canvasShown()) return Promise.resolve({ ok: false, problem: "hidden" });
        let clip = null;
        if (p.ref) {
            const el = page.elementOf(p.ref);
            if (!el) return Promise.resolve({ ok: false, problem: "gone" });
            if (page.reader().why(el)) return Promise.resolve({ ok: false, problem: "closed" });
            if (!page.shown(el)) return Promise.resolve({ ok: false, problem: "hidden" });
            const rect = el.getBoundingClientRect();
            const left = Math.max(0, rect.left), top = Math.max(0, rect.top);
            clip = { x: left, y: top, width: Math.min(root.innerWidth, rect.right) - left, height: Math.min(root.innerHeight, rect.bottom) - top };
        } else clip = pageClip();
        if (!clip) return Promise.resolve({ ok: false, problem: "closed" });
        if (clip.width < 2 || clip.height < 2) return Promise.resolve({ ok: false, problem: "hidden" });
        const screens = Array.from(new Set(page.areas().filter((area) => !area.left).flatMap((area) => area.screens)));
        return captured(clip, true).then((file) => {
            if (!file) return failed;
            const form = new root.FormData();
            form.append("file", file, file.name);
            form.append("conversationId", convo.conversationId);
            return assist.upload("attachments", form).then((json) => (json.ref ? { ok: true, text: "", image: json.ref, screens } : failed));
        }).catch((err) => { console.info("The app took no picture of the page", err); return failed; });
    };

    // ---- the user shares what they see ----

    // {open, url, file, own}: the picture the user is shown before it goes to their message
    const share = assist.share = { state: root.Vue ? root.Vue.reactive({ url: "", busy: false, own: false }) : { url: "", busy: false, own: false }, file: null };
    const media = () => (root.navigator && root.navigator.mediaDevices) || null;
    share.available = () => !!host() || !!(media() && typeof media().getDisplayMedia === "function");
    // one frame of a stream, as a PNG file
    const frameOf = (stream) => {
        const video = root.document.createElement("video");
        video.muted = true;
        video.playsInline = true;
        video.srcObject = stream;
        return video.play().then(() => wait(250)).then(() => {
            const canvas = root.document.createElement("canvas");
            canvas.width = video.videoWidth;
            canvas.height = video.videoHeight;
            if (!canvas.width || !canvas.height) throw new Error("the capture has no picture");
            canvas.getContext("2d").drawImage(video, 0, 0);
            video.srcObject = null;
            return new Promise((resolve, reject) => canvas.toBlob((blob) => (blob ? resolve(new root.File([blob], "shared-tab.png", { type: "image/png" })) : reject(new Error("the picture was not made"))), "image/png"));
        });
    };
    // the longest a share goes on, whatever becomes of its one frame
    const SHARED_FOR = 6000;
    const shared = () => media().getDisplayMedia({ video: { displaySurface: "browser" }, audio: false, preferCurrentTab: true, selfBrowserSurface: "include", surfaceSwitching: "exclude" }).then((stream) => {
        const stop = () => stream.getTracks().forEach((track) => track.stop());
        const limit = new Promise((resolve, reject) => setTimeout(() => { stop(); reject(new Error("the share gave no picture in time")); }, SHARED_FOR));
        // the browser's own bar for a shared tab moves the page as it comes
        return Promise.race([wait(300).then(() => page.covered(() => wait(150).then(() => frameOf(stream)))), limit]).finally(stop);
    });
    // From the user's click: take the picture and show it. A prompt they cancelled says nothing.
    share.start = () => {
        if (!share.available() || share.state.busy || share.state.url) return Promise.resolve(false);
        share.state.busy = true;
        assist.state.error = "";
        return Promise.resolve().then(() => (host() ? captured(null, false) : shared())).then((file) => {
            if (!file) throw new Error("the page showed more of what is kept from AI as the picture was taken");
            share.file = file;
            share.state.url = root.URL.createObjectURL(file);
            return true;
        }).catch((err) => {
            if (!err || err.name !== "NotAllowedError") { console.info("No picture was shared with Assist", err); assist.state.error = T("The picture was not taken. Try again, or attach one as a file."); }
            return false;
        }).then((done) => { share.state.busy = false; return done; });
    };
    // the user's answer to the picture they see: attached to the message as any file, or gone
    share.end = (attach) => {
        const file = share.file;
        if (share.state.url) root.URL.revokeObjectURL(share.state.url);
        share.state.url = "";
        share.file = null;
        if (attach && file) assist.addFiles([file]);
    };

    const components = {};
    components["m-assist-share"] = {
        name: "mAssistShare",
        render() {
            if (!share.state.url) return null;
            return h(R("q-dialog"), { modelValue: true, "onUpdate:modelValue": (open) => { if (!open) share.end(false); }, class: "m-assist-popup", "aria-label": T("Share this picture with Assist?"),
                maximized: !!(this.$q && this.$q.screen && this.$q.screen.lt.sm) }, () => h(R("q-card"), { class: "m-assist-image-dialog column no-wrap", "data-assist-share": "" }, () => [
                h(R("q-card-section"), { class: "q-py-sm" }, () => [
                    h("div", { class: "text-subtitle1" }, T("Share this picture with Assist?")),
                    h("div", { class: "text-caption m-muted" }, T("It goes with your next message. What this page keeps from AI is left blank; another tab or window is shown as it is."))
                ]),
                h("div", { class: "col scroll text-center" }, h("img", { src: share.state.url, alt: T("The picture to share"), style: { maxWidth: "100%" } })),
                h(R("q-card-actions"), { align: "right" }, () => [
                    h(R("q-btn"), { flat: true, noCaps: true, label: T("Cancel"), "data-assist-action": "share-cancel", onClick: () => share.end(false) }),
                    h(R("q-btn"), { unelevated: true, noCaps: true, color: "primary", label: T("Attach"), autofocus: true, "data-assist-action": "share-attach", onClick: () => share.end(true) })
                ])
            ]));
        }
    };
    const qvt = moqui.qvt;
    if (qvt && qvt.registerLate) Object.keys(components).forEach((name) => qvt.registerLate(name, components[name]));
    else moqui.qvtComponents = Object.assign(moqui.qvtComponents || {}, components);
})(typeof window !== "undefined" ? window : globalThis);
