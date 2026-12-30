/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// What the page specs of the player (js/WebrootMediaPlayer.js) have in common: sounds made here, and a page with its bar. The first play loads its file, as in the shell.
const media = moqui.media, state = media.state;
Quasar.QDialog.props.transitionDuration.default = 0;

const $ = (selector) => document.querySelector(selector);
const until = async (check, what) => {
    for (let n = 0; n < 1000; n++) { const value = check(); if (value) return value; await new Promise((resolve) => setTimeout(resolve, 5)); }
    assert.fail("waited for " + what + ": " + JSON.stringify([state.index, state.status, state.message, state.position]));
};
// a quiet tone of some seconds, as a WAV of 8 bits
const RATE = 8000;
const tone = (seconds) => {
    const count = Math.round(seconds * RATE), bytes = new Uint8Array(44 + count), view = new DataView(bytes.buffer);
    const text = (at, letters) => Array.from(letters).forEach((letter, n) => { bytes[at + n] = letter.charCodeAt(0); });
    text(0, "RIFF"); view.setUint32(4, 36 + count, true); text(8, "WAVEfmt "); view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
    view.setUint32(24, RATE, true); view.setUint32(28, RATE, true); view.setUint16(32, 1, true); view.setUint16(34, 8, true); text(36, "data"); view.setUint32(40, count, true);
    for (let i = 0; i < count; i++) bytes[44 + i] = 128 + 8 * Math.sin(i / 3);
    return URL.createObjectURL(new Blob([bytes], { type: "audio/wav" }));
};
const short = tone(0.9), long = tone(60);
const tracks = (count, source) => Array.from({ length: count }, (none, n) => ({ id: "t" + n, title: "Track " + n, line: "Carol Jones", source: source || (() => long) }));
const ids = () => state.items.map((entry) => entry.id).join(" ");
const audios = () => Array.from(document.querySelectorAll("#m-media-elements audio"));

let told = [];
media.watch((event) => told.push(event));
const app = Vue.createApp({ data: () => ({ state }), template: '<q-layout view="hHh LpR fFf"><q-page-container><q-page></q-page></q-page-container><m-media-bar v-if="state.on"></m-media-bar></q-layout>' });
app.use(Quasar);
["m-media-bar", "m-media-queue"].forEach((name) => app.component(name, moqui.qvt.components[name]));
const host = document.createElement("div");
document.body.appendChild(host);
moqui.claimUnsent("BOB");
media.bindAccount("BOB");
app.mount(host);

const fresh = async () => {
    await media.ready();
    media.clear();
    Object.assign(media.TIMES, { retryMs: 20, skipMs: 20, prepareMs: 60000, ahead: 20, sleepBack: 30 });
    media.setRepeat("off");
    told = [];
};
