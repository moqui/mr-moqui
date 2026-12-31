// The pictures of a conversation in the drawer (js/WebrootAssistImages.js): asked for only with the conversation's id,
// opened larger in a dialog with their name as the text, and the note that the agent's model is not sent pictures.
const assist = moqui.assist;
const images = assist.images;
const state = assist.state;
moqui.appRootPath = "";

const PNG = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const url = images.url;

const mount = (name, props) => {
    const host = document.body.appendChild(document.createElement("div"));
    const app = Vue.createApp({ render: () => Vue.h(Vue.resolveComponent(name), props) });
    app.use(Quasar);
    Object.keys(images.components).forEach((key) => app.component(key, images.components[key]));
    app.mount(host);
    return host;
};
// dialogs open and close at once
Quasar.QDialog.props.transitionDuration.default = 0;
const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

test("a picture's address names its conversation, and a tool's result keeps its pictures on its step", () => {
    assert.equal(url({ attachmentId: "12" }, "C 1", "thumb"), "/assist/attachment?attachmentId=12&conversationId=C%201&image=thumb");
    const picture = { attachmentId: "12", name: "Order list", width: 1200, height: 800 };
    const convo = assist.snapshot(assist.emptyState(), { conversation: { conversationId: "C1" }, runs: [], items: [
        { messageId: "M1", role: "user", parts: [{ part: 1, kind: "text", text: "See" }, { part: 2, kind: "file", attachmentId: "9", fileName: "a.png", image: picture }] },
        { messageId: "M2", role: "assistant", parts: [{ part: 1, kind: "tool-call", toolCallId: "T1", name: "page", arguments: "{}" }] },
        { messageId: "M3", role: "tool", parts: [{ part: 1, kind: "tool-result", toolCallId: "T1", text: "Taken", images: [picture] }] }], pending: {} }, {});
    const rows = assist.threadRows(convo);
    assert.deepEqual(rows.filter((row) => row.images && row.images.length).map((row) => [row.kind, row.images[0].name]), [["user", "Order list"], ["step", "Order list"]]);
});

test("a picture is asked for with a conversation only, and opens larger with its name", async () => {
    images.url = (image, conversationId, size) => PNG + "#" + conversationId + size;
    state.convo.conversationId = null;
    const host = mount("m-assist-images", { images: [{ attachmentId: "12", name: "Order list", width: 1200, height: 800 }] });
    assert.equal(host.querySelector("img"), null, "nothing before the conversation has its id");
    state.convo.conversationId = "C1";
    await settle();
    const button = host.querySelector("button");
    assert.equal(button.querySelector("img").alt, "Order list");
    assert.match(button.getAttribute("aria-label"), /Order list/);
    button.focus();
    button.click();
    await settle();
    const large = document.querySelector("[data-assist-image-dialog] img");
    assert.equal(large.alt, "Order list");
    assert.match(large.src, /C1full$/);
    images.url = url;
});

test("the composer says it when the agent's model is not sent pictures", async () => {
    const agent = { agentId: "assist", name: "Pip", sees: false, seesByTier: { fast: false, thorough: true } };
    const png = [{ status: "ready", mediaType: "image/png" }];
    assert.match(images.note(png, agent, null), /Pip/);
    assert.equal(images.note(png, agent, "thorough"), "");
    assert.match(images.note(png, Object.assign({ tierFixed: true }, agent), "thorough"), /Pip/, "a fixed tier is the agent's own");
    assert.equal(images.note([{ status: "ready", mediaType: "text/csv" }], agent, null), "");
    assert.equal(images.note(png, { name: "Old" }, null), "", "not known: nothing said");
    const film = [{ status: "ready", document: { kind: "drive", driveId: "D", path: "a/Pump.MP4" } }];
    const seer = { name: "Pip", sees: true, outside: true, outsideByTier: { fast: false } };
    assert.match(images.note(film, seer, null), /8 at first, and up to 16.*leave this server/);
    assert.match(images.note(film, seer, "fast"), /up to 16 each time it looks closer\.$/, "a model of this server keeps them");
    assert.match(images.note([{ status: "ready", document: { kind: "media", mediaItemId: "1" } }], agent, null), /only what is said/);
    assert.equal(images.note([{ status: "ready", document: { kind: "drive", driveId: "D", path: "mp4.txt" } }], seer, null), "");
    Object.assign(state, { bootstrap: { agents: [agent] }, agentId: "assist", tier: null, attachments: [] });
    const host = mount("m-assist-image-note", {});
    const note = host.querySelector("[role=status]");
    assert.equal(note.textContent, "");
    state.attachments = png;
    await settle();
    assert.match(note.textContent, /Pip/);
});
