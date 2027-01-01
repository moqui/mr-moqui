/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * moqui.assist.images: the pictures of a conversation in the Assist drawer (docs/ai/Assist.md, Images).
 *
 *   - m-assist-images: the small pictures of a message's files or of a tool's step, each a button that opens it larger in
 *     a dialog, with its name as the alternative text. The server gives one only to the conversation's user
 *     (GET /assist/attachment with image), so nothing is asked for before the conversation has its id.
 *   - m-assist-image-note: above the composer, when a picture is attached and the agent's model is not sent pictures, and
 *     when a video is, how many pictures of it a model looks at and whether they leave the server.
 *
 * Render functions only (no templates), so the runtime build of Vue draws them. Loaded after WebrootAssist.js and before
 * WebrootVue.qvt.js (qapps.xml): the components go in moqui.qvtComponents, or through qvt.registerLate later.
 */
(function (root) {
    "use strict";
    const moqui = root.moqui = root.moqui || {};
    const assist = moqui.assist = moqui.assist || {};
    const images = assist.images = {};
    const h = function () { return root.Vue.h.apply(null, arguments); };
    const R = (name) => root.Vue.resolveComponent(name);
    const T = (text) => (moqui.l10n && typeof moqui.l10n.localize === "function" ? moqui.l10n.localize(String(text)) : String(text));

    // where the server gives the image of a conversation: size thumb or full
    images.url = (image, conversationId, size) => assist.attachmentUrl(image.attachmentId) +
        "&conversationId=" + encodeURIComponent(conversationId) + "&image=" + size;
    // What the bootstrap says of the model that the agent would use at the tier; undefined when it does not
    const said = (agent, tier, key) => {
        const byTier = !agent.tierFixed && tier ? (agent[key + "ByTier"] || {})[tier] : undefined;
        return byTier === undefined ? agent[key] : byTier;
    };
    // Whether that model is sent images; true when the bootstrap does not say.
    images.sees = (agent, tier) => !agent || said(agent, tier, "sees") !== false;
    // A video of Media or of Files, by its name, as the document reader takes one by its type
    const FILM = /\.(mp4|m4v|mov|webm|mkv|avi|mpe?g|ogv|3gp|wmv|m2ts|mts)$/i;
    images.isFilm = (source) => !!source && (source.kind === "media" || (source.kind === "drive" && FILM.test(source.path || "")));
    const filmNote = (agent, tier) => {
        const name = agent.name || "Assist";
        if (!images.sees(agent, tier)) return T("The model of {name} is not known to see pictures, so it reads only what is said in the video, where that is in writing.").replace("{name}", name);
        const looks = T("{name} looks at a video as pictures of it: 8 at first, and up to 16 each time it looks closer.").replace("{name}", name);
        return said(agent, tier, "outside") ? looks + " " + T("They leave this server, as its model is outside of it.") : looks;
    };
    // What the composer says before it sends: of the attached files, with the agent and tier of the next turn; "" for nothing
    images.note = (attachments, agent, tier) => {
        const attached = (attachments || []).some((file) => file && file.status !== "failed" && /^image\//.test(file.mediaType || ""));
        const film = agent && (attachments || []).some((file) => file && file.status !== "failed" && images.isFilm(file.document));
        if (!attached || images.sees(agent, tier)) return film ? filmNote(agent, tier) : "";
        return T("The model of {name} is not known to see pictures, so it gets only the name of this one. Choose another tier, or ask an administrator to turn on vision for the model.")
            .replace("{name}", agent.name || "Assist");
    };

    const components = {};

    components["m-assist-images"] = {
        name: "mAssistImages",
        props: { images: { type: Array, default: () => [] } },
        data() { return { open: false, shown: null, failed: {} }; },
        computed: {
            conversationId() { return assist.state ? assist.state.convo.conversationId : null; },
            list() { return this.conversationId ? this.images.filter((image) => image && image.attachmentId && !this.failed[image.attachmentId]) : []; }
        },
        methods: {
            show(image) { this.shown = image; this.open = true; },
            size(image) { return image.width && image.height ? image.width + " × " + image.height : ""; },
            dialog() {
                const image = this.shown;
                return h(R("q-dialog"), {
                    modelValue: this.open,
                    "onUpdate:modelValue": (open) => { this.open = open; },
                    onHide: () => { this.shown = null; },
                    // over a floated Assist that is over a page's dialog (css/WebrootVue.qvt.css, m-float-over-modal)
                    class: "m-assist-popup",
                    "aria-label": image.name,
                    maximized: !!(this.$q && this.$q.screen && this.$q.screen.lt.sm)
                }, () => h(R("q-card"), { class: "m-assist-image-dialog column no-wrap", "data-assist-image-dialog": "" }, () => [
                    h(R("q-card-section"), { class: "row items-center no-wrap q-py-sm" }, () => [
                        h("div", { class: "col ellipsis", title: image.name }, [image.name, " ", h("span", { class: "m-muted text-caption" }, this.size(image))]),
                        h(R("q-btn"), { flat: true, round: true, dense: true, icon: "sym_o_close", autofocus: true, "aria-label": T("Close"), onClick: () => { this.open = false; } })
                    ]),
                    h("div", { class: "col scroll text-center" }, h("img", { src: images.url(image, this.conversationId, "full"), alt: image.name,
                        width: image.width, height: image.height }))
                ]));
            }
        },
        render() {
            if (!this.list.length) return null;
            return h("div", { class: "m-assist-images row q-gutter-xs q-mt-xs" }, this.list.map((image) => h("button", {
                key: image.attachmentId, type: "button", class: "m-assist-thumb", "data-assist-image": image.attachmentId, title: image.name,
                "aria-label": T("Open the picture {name}").replace("{name}", image.name), onClick: () => this.show(image)
            }, h("img", { src: images.url(image, this.conversationId, "thumb"), alt: image.name, loading: "lazy",
                onError: () => { this.failed = Object.assign({}, this.failed, { [image.attachmentId]: true }); } })))
                .concat(this.shown ? [this.dialog()] : []));
        }
    };

    components["m-assist-image-note"] = {
        name: "mAssistImageNote",
        computed: {
            note() {
                const state = assist.state;
                if (!state || !state.attachments.length) return "";
                const agentId = (state.convo && state.convo.agentId) || state.agentId;
                const agent = ((state.bootstrap && state.bootstrap.agents) || []).find((one) => one.agentId === agentId);
                return images.note(state.attachments, agent, state.tier);
            }
        },
        render() {
            // the region is there before its text, so a screen reader says it
            return h("div", { role: "status", id: "m-assist-image-note", class: this.note ? "text-caption text-warning q-mb-xs" : "" }, this.note);
        }
    };

    const qvt = moqui.qvt;
    if (qvt && qvt.registerLate) Object.keys(components).forEach((name) => qvt.registerLate(name, components[name]));
    else {
        const registry = moqui.qvtComponents = moqui.qvtComponents || {};
        Object.keys(components).forEach((name) => { registry[name] = components[name]; });
    }
    images.components = components;
})(globalThis);
