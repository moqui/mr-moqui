/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// moqui.speech (js/WebrootSpeech.js), in the page: a stand-in host's speech (window.moquiDesktop.speech) and a stand-in
// fetch for the server's gateway.
"use strict";
const speech = moqui.speech;

// the host's speech: its models, and what it was asked
const asked = [];
let deviceModels = [];
const device = {
    models: () => Promise.resolve({ built: true, models: deviceModels }),
    download: (id, wifiOnly) => { asked.push(["download", id, wifiOnly]); return Promise.resolve({ built: true, models: deviceModels }); },
    cancel: (id) => { asked.push(["cancel", id]); return Promise.resolve({}); },
    remove: (id) => { asked.push(["remove", id]); return Promise.resolve({}); },
    transcribe: (audio, language) => { asked.push(["transcribe", audio.length, language]); return Promise.resolve({ text: "heard on the device" }); },
    speak: (text, voice) => {
        asked.push(["speak", text, voice]);
        return Promise.resolve({ audio: speech.base64Of(speech.wav16(new Float32Array(240), 24000)), rate: 24000 });
    }
};
const model = (id, mode, state) => ({ id, mode, state, name: id, bytes: 10, done: 0, licence: { code: "Apache-2.0", weights: "Apache-2.0" }, attribution: "x" });

// the server's gateway: each request's path and body, answered by status
const fetched = [];
let gatewayStatus = 200;
const realFetch = window.fetch;
window.fetch = (path, init) => {
    fetched.push({ path: String(path), body: init && init.body });
    if (gatewayStatus !== 200) return Promise.resolve(new Response(JSON.stringify({ error: { message: "no alias speak" } }), { status: gatewayStatus }));
    if (String(path).endsWith("/transcriptions")) return Promise.resolve(new Response(JSON.stringify({ text: " heard on the server " }), { status: 200 }));
    return Promise.resolve(new Response(speech.wav16(new Float32Array(240), 24000), { status: 200 }));
};

// a recording the browser decodes: half a second of a 440 Hz tone at 48 kHz, as a WAV
const tone = () => {
    const samples = new Float32Array(24000);
    for (let i = 0; i < samples.length; i++) samples[i] = 0.3 * Math.sin((2 * Math.PI * 440 * i) / 48000);
    return new Blob([speech.wav16(samples, 48000)], { type: "audio/wav" });
};

test("the order of choice: the device's model, then the server's speech, then the browser's only where allowed", () => {
    assert.equal(speech.choose({ device: true, server: true, browser: true, browserAllowed: true }), "device");
    assert.equal(speech.choose({ device: false, server: true, browser: true, browserAllowed: true }), "server");
    assert.equal(speech.choose({ device: false, server: false, browser: true, browserAllowed: true }), "browser");
    assert.equal(speech.choose({ device: false, server: false, browser: true, browserAllowed: false }), null, "the browser's API only where the conf allows it");
    assert.equal(speech.choose({ device: false, server: false, browser: false, browserAllowed: true }), null);
    assert.equal(speech.choose(null), null);
    // a dictation stops under the device's 5 minutes, its WAV under the gateway's default max-audio-bytes (10 MiB)
    assert.ok(speech.maxDictationMs < 300000 && (speech.maxDictationMs / 1000) * 32000 + 44 < 10485760);
});

test("how each kind is done follows the device's models, the server's config and its refusals", async () => {
    delete window.moquiDesktop;
    speech.configure({ gateway: false, browserDictation: false });
    await speech.models();
    assert.equal(await speech.how("transcribe"), null, "no host, no gateway, no browser allowed");
    assert.equal(speech.onDevice(), false);
    speech.configure({ gateway: true });
    assert.equal(await speech.how("speak"), "server");

    window.moquiDesktop = { speech: device };
    deviceModels = [model("asr", "stt", "present"), model("tts", "tts", "missing")];
    await speech.models();
    assert.equal(speech.onDevice(), true);
    assert.equal(await speech.how("transcribe"), "device", "a model downloaded here comes first");
    assert.equal(await speech.how("speak"), "server", "not downloaded: the server's");

    // the server refuses (no alias): the browser's only where allowed, and the device's model still first
    speech.configure({ gateway: true, browserDictation: false });
    gatewayStatus = 404;
    await assert.rejects(() => speech.speak("Hello.").done);
    assert.equal(await speech.how("speak"), null, "refused this session, and the browser's is not allowed");
    speech.configure({ gateway: true, browserDictation: true });
    gatewayStatus = 200;
    assert.equal(await speech.how("speak"), "server", "a new config asks the server again");
});

test("a recording goes to the device as 16 kHz samples, or to the server as a WAV with the transcribe alias", async () => {
    window.moquiDesktop = { speech: device };
    speech.configure({ gateway: true });
    deviceModels = [model("asr", "stt", "present")];
    await speech.models();
    asked.length = 0;
    const local = await speech.transcribe(tone(), { language: "en" });
    assert.deepEqual(local, { text: "heard on the device", via: "device" });
    const [, length, language] = asked[0];
    // 0.5 s at 16 kHz, 16-bit, in base64
    assert.ok(Math.abs(length - Math.ceil((8000 * 2) / 3) * 4) <= 8, "base64 of 8,000 samples: " + length);
    assert.equal(language, "en");

    deviceModels = [model("asr", "stt", "partial")];
    await speech.models();
    fetched.length = 0;
    const remote = await speech.transcribe(tone(), {});
    assert.deepEqual(remote, { text: "heard on the server", via: "server" });
    assert.equal(fetched[0].path, "/llm/v1/audio/transcriptions");
    const form = fetched[0].body;
    assert.equal(form.get("model"), "transcribe");
    const file = form.get("file");
    assert.equal(file.type, "audio/wav");
    const head = new Uint8Array(await file.arrayBuffer());
    assert.equal(String.fromCharCode(...head.slice(0, 4)), "RIFF");
    assert.equal(new DataView(head.buffer).getUint32(24, true), 16000);
});

test("a silent recording is not sent: a microphone that gave no sound, or nothing loud enough to be a word", async () => {
    window.moquiDesktop = { speech: device };
    deviceModels = [model("asr", "stt", "present")];
    await speech.models();
    const recording = (level) => new Blob([speech.wav16(new Float32Array(24000).fill(level), 48000)], { type: "audio/wav" });
    asked.length = 0;
    const refusal = (blob) => speech.transcribe(blob, {}).then(() => null, (err) => err);
    const none = await refusal(recording(0));
    assert.equal(none && none.silent, "none");
    assert.match(none.message, /microphone gave no sound/);
    const quiet = await refusal(recording(0.003));
    assert.equal(quiet && quiet.silent, "quiet");
    assert.match(quiet.message, /Nothing was heard/);
    assert.deepEqual(asked, [], "neither reached the model");
    assert.equal(speech.silence(new Float32Array([0, 0.02, -0.4])), null, "speech is far over the floor");
});

test("a recording for a server's speech to text is a 16 kHz WAV, cut to fit, and a silent one is refused", async () => {
    const header = async (blob) => new DataView(await blob.arrayBuffer());
    const wav = await speech.prepare(tone(), 1000000);
    assert.equal(wav.type, "audio/wav");
    const view = await header(wav);
    assert.equal(view.getUint32(24, true), 16000);
    assert.equal(view.getUint32(40, true), 8000 * 2, "half a second at 16 kHz, 16-bit");
    const cut = await speech.prepare(tone(), 44 + 2000);
    assert.equal(cut.size, 44 + 2000, "cut to the bytes allowed");
    const silent = await speech.prepare(new Blob([speech.wav16(new Float32Array(24000), 48000)], { type: "audio/wav" }), 0).then(() => null, (err) => err);
    assert.equal(silent && silent.silent, "none");
    const odd = new Blob(["not audio"], { type: "audio/x-unknown" });
    assert.equal(await speech.prepare(odd, 0), odd, "what the browser cannot decode is sent as it is");
});

test("Assist's reading aloud, where the page has no device model or gateway: the drawer's speak call, with the session's token", async () => {
    delete window.moquiDesktop;
    speech.configure({ gateway: false, browserDictation: false });
    await speech.models();
    assert.equal(await speech.how("speak"), null, "nothing offered");
    speech.offer({ speak: true });
    assert.equal(await speech.how("speak"), "assist");
    assert.equal(await speech.how("transcribe"), null, "Assist sends its own dictation; only reading goes this way");
    speech.configure({ gateway: true });
    speech.offer({ speak: true });
    assert.equal(await speech.how("speak"), "server", "the gateway comes first");
    assert.equal(await speech.how("speak", { conversationId: "C1" }), "assist", "a private conversation is read by the call that keeps it where it may go");
    speech.configure({ gateway: false });
    speech.offer({ speak: true });

    // the page's audio stands in: buffers at the rate asked for, each start time kept
    const RealContext = window.AudioContext;
    const scheduled = [];
    window.AudioContext = function () {
        const context = {
            currentTime: 0,
            createBuffer: (channels, length, rate) => ({ length, rate, duration: length / rate, samples: null,
                copyToChannel(samples) { this.samples = Array.from(samples); } }),
            createBufferSource: () => {
                const source = { connect() {}, stop() { source.stopped = true; },
                    start(at) {
                        scheduled.push({ at, buffer: source.buffer, source });
                        // played at once, but while a reading is held (still playing when it is stopped)
                        if (!hold) setTimeout(() => source.onended && source.onended(), 0);
                    } };
                return source;
            },
            destination: {},
            close: () => Promise.resolve()
        };
        return context;
    };
    // the server's audio: 16-bit samples 1000, -1000, ... in chunks that split a sample between them
    const pcm = (count) => {
        const bytes = new Uint8Array(count * 2);
        const view = new DataView(bytes.buffer);
        for (let i = 0; i < count; i++) view.setInt16(i * 2, i % 2 ? -1000 : 1000, true);
        return bytes;
    };
    const streamOf = (bytes, sizes, hold) => new ReadableStream({
        start(controller) {
            let at = 0;
            for (const size of sizes) { controller.enqueue(bytes.slice(at, at + size)); at += size; }
            if (at < bytes.length) controller.enqueue(bytes.slice(at));
            if (!hold) controller.close();
        }
    });
    const savedFetch = window.fetch;
    const posted = [];
    let status = 200;
    let hold = false;
    window.fetch = (path, init) => {
        posted.push({ path: String(path), init });
        if (status !== 200) return Promise.resolve(new Response(JSON.stringify({ errors: "no speak model" }), { status }));
        return Promise.resolve(new Response(streamOf(pcm(2400), [3, 1001, 2], hold), { status: 200, headers: { "Content-Type": "audio/pcm;rate=24000" } }));
    };
    const savedToken = moqui.sessionToken;
    moqui.sessionToken = "token-1";
    try {
        const reading = speech.speak("One sentence. And another.", { language: "en", voice: "ryan" });
        await reading.done;
        assert.equal(reading.via, "assist");
        assert.equal(posted[0].path, "/assist/speak");
        assert.equal(posted[0].init.method, "POST");
        assert.equal(posted[0].init.headers["X-CSRF-Token"], "token-1");
        const form = posted[0].init.body;
        assert.deepEqual([form.get("text"), form.get("voice"), form.get("language"), form.get("stream")],
            ["One sentence. And another.", "ryan", "en", "true"], "one piece, streamed");
        // every sample played, in order, each chunk at 24 kHz right after the last
        const samples = scheduled.flatMap((one) => one.buffer.samples);
        assert.equal(samples.length, 2400);
        assert.ok(samples.every((sample, i) => Math.abs(sample - (i % 2 ? -1000 : 1000) / 32768) < 1e-9), "the samples as sent");
        assert.ok(scheduled.every((one) => one.buffer.rate === 24000));
        for (let i = 1; i < scheduled.length; i++) {
            assert.ok(Math.abs(scheduled[i].at - (scheduled[i - 1].at + scheduled[i - 1].buffer.duration)) < 1e-9, "back to back");
        }
        // stopped while the audio still comes: the request is cancelled and what was scheduled stops
        scheduled.length = 0;
        hold = true;
        const held = speech.speak("A reading that is stopped.");
        await new Promise((resolve) => setTimeout(resolve, 20));
        held.stop();
        await held.done;
        const last = posted[posted.length - 1].init.signal;
        assert.ok(last && last.aborted, "the request is cancelled");
        assert.ok(scheduled.length > 0 && scheduled.every((one) => one.source.stopped), "what was scheduled is stopped");
        hold = false;
        // not bound (501): the reading fails with the server's words, and the next one is not offered this way
        status = 501;
        await assert.rejects(() => speech.speak("Again.").done, /no speak model/);
        assert.equal(await speech.how("speak"), null);
        speech.offer({ speak: true });
        assert.equal(await speech.how("speak"), "assist", "a new bootstrap offers it again");
    } finally {
        window.fetch = savedFetch;
        window.AudioContext = RealContext;
        moqui.sessionToken = savedToken;
        speech.offer({});
    }
});

test("this device's reading, streamed: the host's audio played as it comes, and stopped on the host", async () => {
    const RealContext = window.AudioContext;
    const scheduled = [];
    window.AudioContext = function () {
        return {
            currentTime: 0,
            createBuffer: (channels, length, rate) => ({ length, rate, duration: length / rate, samples: null,
                copyToChannel(samples) { this.samples = Array.from(samples); } }),
            createBufferSource: () => {
                const source = { connect() {}, stop() { source.stopped = true; },
                    start(at) { scheduled.push({ at, buffer: source.buffer }); setTimeout(() => source.onended && source.onended(), 0); } };
                return source;
            },
            destination: {},
            close: () => Promise.resolve()
        };
    };
    // 16-bit samples 500, -500, ... in base64, as the host sends each piece of audio
    const piece = (count) => {
        const bytes = new Uint8Array(count * 2);
        const view = new DataView(bytes.buffer);
        for (let i = 0; i < count; i++) view.setInt16(i * 2, i % 2 ? -500 : 500, true);
        return speech.base64Of(bytes);
    };
    const streamed = [];
    let stops = 0;
    let hold = null;
    window.moquiDesktop = { speech: Object.assign({}, device, {
        speakStream: (text, voice, onAudio) => {
            streamed.push([text, voice]);
            const done = new Promise((resolve) => {
                onAudio(piece(240));
                onAudio(piece(480));
                if (hold) hold = resolve; else setTimeout(() => resolve({ model: "tts" }), 0);
            });
            return { done, stop: () => { stops += 1; if (typeof hold === "function") hold({ stopped: true }); } };
        }
    }) };
    deviceModels = [model("tts", "tts", "present")];
    await speech.models();
    try {
        const reading = speech.speak("Read on the device.", { voice: "ryan" });
        await reading.done;
        assert.equal(reading.via, "device");
        assert.deepEqual(streamed, [["Read on the device.", "ryan"]]);
        const samples = scheduled.flatMap((one) => one.buffer.samples);
        assert.equal(samples.length, 720, "both pieces played");
        assert.ok(Math.abs(samples[0] - 500 / 32768) < 1e-9 && Math.abs(samples[1] + 500 / 32768) < 1e-9);
        assert.ok(scheduled.every((one) => one.buffer.rate === 24000));
        // stopped while the host still reads: the host is told
        hold = true;
        const held = speech.speak("Stopped on the device.");
        await new Promise((resolve) => setTimeout(resolve, 20));
        held.stop();
        await held.done;
        assert.equal(stops, 1, "the host's reading stopped");
    } finally {
        window.AudioContext = RealContext;
        window.moquiDesktop = { speech: device };
    }
});

test("the name heard: the server's name::addressed rules (crates/moqui-llm/src/name_tests.rs), on the device", () => {
    const a = speech.addressed;
    assert.equal(a("Pip, open the orders", "Pip"), "open the orders");
    assert.equal(a("pip open the orders", "Pip"), "open the orders");
    assert.equal(a("Hey Pip: what's due today?", "Pip"), "what's due today?");
    assert.equal(a("Okay, hey, Pip. Show me Acme.", "Pip"), "Show me Acme.");
    assert.equal(a("  PIP!  ", "Pip"), "", "the name alone");
    assert.equal(a("Pip", "Pip"), "");
    assert.equal(a("Pip\u2026 who called?", "Pip"), "who called?");
    assert.equal(a("Pip - who called?", "Pip"), "who called?");
    assert.equal(a("Pipp, open the orders", "Pip"), "open the orders", "a doubled last letter");
    assert.equal(a("Pip, hello", "Pipp"), "hello");
    assert.equal(a("Jose, hello", "Jos\u00e9"), "hello", "accents");
    assert.equal(a("JOS\u00c9 hello", "Jose\u0301"), "hello", "a decomposed name");
    assert.equal(a("Mister-Pip, hello", "Mister Pip"), "hello", "words joined by a hyphen");
    assert.equal(a("mister pip hello", "Mister Pip"), "hello");
    assert.equal(a("Dr Pip, hello", "Dr. Pip"), "hello", "a period in the name");
    assert.equal(a("Jarvus, lights", "Jarvis"), "lights", "one letter changed in a long word");
    assert.equal(a("Jarvi, lights", "Jarvis"), "lights", "one letter dropped");
    assert.equal(a("O\u2019Neil, hello", "O'Neil"), "hello", "the typographic apostrophe");
    for (const heard of ["Pipeline review is done", "Pip's report is late", "Pip-line", "Pip2 go", "I will ask Pip later",
        "Pop, open the orders", "Tip: save often", "hey hey hey Pip", "", "hey"]) {
        assert.equal(a(heard, "Pip"), null, JSON.stringify(heard));
    }
    assert.equal(a("Jarvus, lights", "Jarvis2"), null);
    assert.equal(a("Jervus, lights", "Jarvis"), null, "two letters changed");
    assert.equal(a("Mister, hello", "Mister Pip"), null, "only part of the name");
    assert.equal(a("Pip, hello", ""), null, "no name");
    assert.equal(a("Assist, open the orders", "Assist"), "open the orders");
    assert.equal(a("Assist, open the orders", "Pip"), null);
    assert.equal(a("Assistance is on the way", "Assist"), null);
});

test("the listening gate: a turn opens at speech with what came just before, ends at a second's pause, and is dropped when too short", () => {
    const turns = [];
    const gate = speech.gateOf((turn) => turns.push(turn));
    const frame = (level) => new Float32Array(320).fill(level);
    const feed = (level, frames) => { for (let i = 0; i < frames; i++) gate.feed(frame(level)); };
    // quiet (-60 dB), then 0.5 s of speech (-20 dB), a pause of 800 ms that does not end it, more speech, then the second's pause
    feed(0.001, 50);
    feed(0.1, 25);
    feed(0.001, 40);
    assert.equal(turns.length, 0, "800 ms is a pause within the turn");
    feed(0.1, 10);
    feed(0.001, 50);
    assert.equal(turns.length, 1);
    assert.equal(turns[0].length, (15 + 25 + 40 + 10 + 50) * 320, "300 ms before it, the speech, its pause and the end");
    assert.ok(Math.abs(turns[0][0] - 0.001) < 1e-6 && Math.abs(turns[0][15 * 320] - 0.1) < 1e-6, "the pre-roll, then the speech");
    // a cough: 200 ms of speech is not a turn
    feed(0.1, 10);
    feed(0.001, 50);
    assert.equal(turns.length, 1, "too short");
    // speech that goes on is cut at 15 s
    feed(0.1, 760);
    assert.equal(turns.length, 2);
    assert.equal(turns[1].length, 750 * 320, "at the longest turn");
    // reset drops what was open
    feed(0.1, 20);
    gate.reset();
    feed(0.001, 60);
    assert.equal(turns.length, 2);
});

test("the gate tells as it goes: speech starting, the turn so far at one and two seconds, and a turn too short", () => {
    const told = [];
    const gate = speech.gateOf((turn) => told.push(["turn", turn.length / 320]), {
        onOpen: () => told.push(["open"]), onProgress: (samples) => told.push(["so far", samples.length / 320]), onDrop: () => told.push(["drop"])
    });
    const feed = (level, frames) => { for (let i = 0; i < frames; i++) gate.feed(new Float32Array(320).fill(level)); };
    feed(0.001, 20);
    feed(0.1, 120);
    feed(0.001, 50);
    assert.deepEqual(told, [["open"], ["so far", 50], ["so far", 100], ["turn", 15 + 120 + 50]], "the pre-roll counts in the turn's time");
    told.length = 0;
    feed(0.1, 5);
    feed(0.001, 50);
    assert.deepEqual(told, [["open"], ["drop"]], "a cough");
});

test("a long text is read a piece at a time, each made on the device while the one before plays", async () => {
    assert.deepEqual(speech.pieces("One. Two!  Three?", 8), ["One.", "Two!", "Three?"]);
    assert.deepEqual(speech.pieces("One. Two. Three.", 100), ["One. Two. Three."]);
    const long = speech.pieces("word ".repeat(100), 50);
    assert.ok(long.length >= 10 && long.every((piece) => piece.length <= 50), JSON.stringify(long));

    // the page's audio stands in: each buffer decodes and ends at once
    const RealContext = window.AudioContext;
    const played = [];
    window.AudioContext = function () {
        return {
            decodeAudioData: (buffer) => Promise.resolve({ length: buffer.byteLength }),
            createBufferSource: () => {
                const source = { connect() {}, start() { played.push(source.buffer.length); setTimeout(() => source.onended && source.onended(), 0); }, stop() {} };
                return source;
            },
            destination: {},
            close: () => Promise.resolve()
        };
    };
    try {
        window.moquiDesktop = { speech: device };
        deviceModels = [model("tts", "tts", "present")];
        await speech.models();
        asked.length = 0;
        const reading = speech.speak("First sentence here. " + "Second one follows it. ".repeat(20), { voice: "ryan" });
        await reading.done;
        assert.equal(reading.via, "device");
        const spoken = asked.filter((call) => call[0] === "speak");
        assert.ok(spoken.length >= 2, "pieces: " + spoken.length);
        assert.ok(spoken.every((call) => call[2] === "ryan" && call[1].length <= 280));
        assert.equal(played.length, spoken.length, "each piece played");

        // a piece the device fails ends the reading with its error, and the piece made ahead of it is no unhandled
        // rejection
        const unhandled = [];
        const note = (event) => { unhandled.push(String(event.reason && event.reason.message)); event.preventDefault(); };
        window.addEventListener("unhandledrejection", note);
        const realSpeak = device.speak;
        device.speak = () => Promise.reject(new Error("the model failed"));
        try {
            await assert.rejects(() => speech.speak("One sentence. " + "Another one here. ".repeat(40)).done, /the model failed/);
            await new Promise((resolve) => setTimeout(resolve, 50));
            assert.deepEqual(unhandled, []);
        } finally {
            device.speak = realSpeak;
            window.removeEventListener("unhandledrejection", note);
        }
    } finally {
        window.AudioContext = RealContext;
    }
});

test("the models' changes go to the host and are read again", async () => {
    window.moquiDesktop = { speech: device };
    asked.length = 0;
    await speech.download("asr");
    await speech.remove("tts");
    await speech.cancel("asr");
    // on the phone the person may keep a download to unmetered networks
    await speech.download("tts", { wifiOnly: true });
    assert.deepEqual(asked, [["download", "asr", false], ["remove", "tts"], ["cancel", "asr"], ["download", "tts", true]]);
    delete window.moquiDesktop;
    await assert.rejects(() => speech.download("asr"));
    window.fetch = realFetch;
});
