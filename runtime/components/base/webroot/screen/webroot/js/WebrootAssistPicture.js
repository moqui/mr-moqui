/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * Pictures of the user's page taken in the user's own browser (docs/ai/Assist.md "Pictures of the user's page"), with what is
 * kept from AI covered first as the server covers it in the pictures it takes itself (js/WebrootAssistCover.js: all is hidden but what may go to AI):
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
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    // the page drawn again, or a moment: a tab out of sight draws nothing
    const drawnAgain = () => Promise.race([new Promise((resolve) => root.requestAnimationFrame(() => root.requestAnimationFrame(resolve))), wait(400)]);

    // ---- covering ----

    // the covers of the server's own pictures (js/WebrootAssistCover.js), and as there the most rounds for the secrets of a text
    const TRIES = 3, ROUNDS = 12;
    // where the secrets are in the text that shows: the server's one rule for what an agent reads of a page
    const secretsIn = (found) => (found.text ? assist.call("page", { secrets: { text: found.text } }, "POST").then((json) => json.secrets || []) : Promise.resolve([]));
    // take() with all covered but what may go to AI (frame: the header and the menu of the app may be seen too): {taken, screens}, or
    // {none}, why the page has no picture at all. It is looked at again after, and taken again when it came to show more.
    page.covered = async (take, frame) => {
        const cover = root.moquiPicture;
        // the covers hide Assist, and a hidden field has no focus
        const was = root.document.activeElement;
        try {
            for (let tries = 0, rounds = 0; tries < TRIES && rounds < ROUNDS; rounds++) {
                const before = cover.cover(!!frame);
                if (before.none) return { none: before.none };
                const spans = await secretsIn(before);
                if (spans.length) {
                    if (!cover.hold(spans)) break;
                    continue;
                }
                tries++;
                if (!before.ok) continue;
                await drawnAgain();
                const taken = await take();
                const after = cover.check(!!frame);
                if (after.none) return { none: after.none };
                if (after.ok && after.path === before.path && !(await secretsIn(after)).length) return { taken, screens: after.screens };
            }
            throw new Error("what of this page may be shown could not be told");
        } finally {
            cover.uncover();
            if (was && was !== root.document.body && was.isConnected && root.document.activeElement !== was && was.focus) was.focus({ preventScroll: true });
        }
    };

    // ---- the Desktop app's window ----

    const host = () => { const app = root.moquiDesktop; return app && typeof app.capturePage === "function" ? app : null; };
    const bytesOf = (data) => { const text = root.atob(data); const out = new Uint8Array(text.length); for (let at = 0; at < text.length; at++) out[at] = text.charCodeAt(at); return out; };
    const fileOf = (taken) => { if (!taken || !taken.data) throw new Error("the app gave no picture"); return new root.File([bytesOf(taken.data)], "page." + (taken.type === "image/jpeg" ? "jpg" : "png"), { type: taken.type || "image/png" }); };

    // The picture the agent asked for (a ref, or what is in the window): {ok: true, image, screens}, else {ok: false, problem}, "failed" where
    // the server is to draw it.
    page.picture = async (p) => {
        const failed = { ok: false, problem: "failed" };
        const convo = assist.state.convo;
        if (!host() || !convo.conversationId) return failed;
        if (assist.canvasShown()) return { ok: false, problem: "hidden" };
        const el = p.ref ? page.elementOf(p.ref) : null;
        if (p.ref && !el) return { ok: false, problem: "gone" };
        if (el && page.reader().why(el)) return { ok: false, problem: "closed" };
        if (el && !page.shown(el)) return { ok: false, problem: "hidden" };
        // the covers take the page from their hands for a moment, so not in the middle of a word
        if (Date.now() - (assist.lastInputAt || 0) < 1000) await wait(1000);
        try {
            const { clip } = await root.moquiPicture.frame(el ? page.placeOf(el) : null);
            // the part is of the window, and the app takes it of the page
            const found = await page.covered(() => host().capturePage(Object.assign({}, clip, { x: clip.x + root.scrollX, y: clip.y + root.scrollY })));
            if (found.none) return { ok: false, problem: "closed" };
            const file = fileOf(found.taken), form = new root.FormData();
            form.append("file", file, file.name);
            form.append("conversationId", convo.conversationId);
            const kept = await assist.upload("attachments", form);
            return kept.ref ? { ok: true, text: "", image: kept.ref, screens: found.screens } : failed;
        } catch (err) { console.info("The app took no picture of the page", err); return failed; }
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
        return Promise.race([wait(300).then(() => page.covered(() => wait(150).then(() => frameOf(stream)), true)), limit]).finally(stop);
    });
    // From the user's click: take the picture and show it. A prompt they cancelled says nothing.
    share.start = () => {
        if (!share.available() || share.state.busy || share.state.url) return Promise.resolve(false);
        share.state.busy = true;
        assist.state.error = "";
        return Promise.resolve().then(() => (host() ? root.moquiPicture.frame(null).then(() => page.covered(() => host().capturePage(null).then(fileOf), true)) : shared())).then((found) => {
            if (found.none) throw new Error("this page is kept from AI");
            const file = found.taken;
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
