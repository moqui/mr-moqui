/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * moqui.speech: dictation and reading aloud for the apps' shell (plans/archive/Machine-Learning.md §2.10, M9;
 * docs/ui/Desktop-Client.md "Speech"). Each call picks, in order:
 *   1. the device's model: the desktop app's speech on this computer, or the Android app's on the phone in a build
 *      with it (window.moquiDesktop.speech, the host's speech_transcribe, speech_speak and speech_models), when a model
 *      of the kind is downloaded;
 *   2. the server's speech: its gateway's /llm/v1/audio/transcriptions and /llm/v1/audio/speech (the aliases transcribe
 *      and speak; the app's host adds the account's key as the bearer), when the server's client config says its
 *      gateway is on and takes this account's key, and the server has not refused it this session;
 *   3. the browser's or the platform's speech API (SpeechRecognition, speechSynthesis), only where the server's conf
 *      allows it (llm-facade/assist@browser-dictation, off by default: the audio may go to the vendor).
 *
 * The shell sets what the server offers with configure(clientConfig.server.features.speech). A recording is decoded
 * and resampled here to 16 kHz mono (16-bit samples in base64 for the device, a WAV for the server), so no format the
 * engine does not read leaves the page. A long text is spoken a sentence or so at a time, the next made while one plays.
 * Nothing here touches the page until it is called (test/client/WebrootSpeech.spec.js).
 */
(function () {
    "use strict";
    const root = window;
    const moqui = root.moqui = root.moqui || {};

    // the catalog modes of the kinds
    const MODE = { transcribe: "stt", speak: "tts" };
    // the gateway's aliases an admin names for the client devices' speech (docs/ai/Gateway.md)
    const ALIAS = { transcribe: "transcribe", speak: "speak" };
    const PATH = { transcribe: "/llm/v1/audio/transcriptions", speak: "/llm/v1/audio/speech" };
    // the longest piece one speak sends: a sentence or a few, so the first audio comes soon
    const PIECE_CHARS = 280;
    // the longest dictation a page records: under the device's 5 minutes (moqui_client::speech::MAX_TRANSCRIBE_SECONDS),
    // with room for the recorder's stop; its WAV (9.4 MB) is also under the gateway's default max-audio-bytes
    const MAX_DICTATION_MS = 295 * 1000;
    // the loudest sample of a recording with no word in it: -40 dBFS, which room noise stays under and speech is far over
    const QUIET_PEAK = 0.01;

    // what the server offers (configure): its gateway's speech, and whether the browser's API may stand in; and Assist's
    // own reading aloud (offer: the drawer's POST speak, by the session, where the page has no device model or gateway)
    const settings = { server: false, browserDictation: false, assistSpeak: false };
    // a kind the server refused this session (not bound, no alias, no permission): not asked again until configure
    const refused = {};

    // The order of choice, given what is there: {device, server, assist, browser, browserAllowed} (each a boolean);
    // "device", "server", "assist", "browser" or null.
    const choose = (have) => {
        if (!have) return null;
        if (have.device) return "device";
        if (have.server) return "server";
        if (have.assist) return "assist";
        if (have.browserAllowed && have.browser) return "browser";
        return null;
    };

    // the host's speech on this device, where the app has it
    const host = () => (root.moquiDesktop && root.moquiDesktop.speech) || null;

    // the device's models ({built, models}), asked of the host once and again after a change (refresh)
    let asked = null;
    const models = (refresh) => {
        const device = host();
        if (!device) return Promise.resolve({ built: false, models: [] });
        if (!asked || refresh) {
            asked = Promise.resolve(device.models()).then((answer) => (answer && Array.isArray(answer.models) ? answer : { built: false, models: [] }),
                () => ({ built: false, models: [] }));
        }
        return asked;
    };
    // whether the device has a downloaded model of kind (transcribe or speak)
    const deviceHas = (kind) => models().then((list) => !!list.built && list.models.some((model) => model.mode === MODE[kind] && model.state === "present"));
    // whether this browser has the kind's speech API
    const browserHas = (kind) => (kind === "transcribe" ? !!(root.SpeechRecognition || root.webkitSpeechRecognition)
        : !!(root.speechSynthesis && root.SpeechSynthesisUtterance));
    // how a kind would be done now: "device", "server", "browser" or null
    // held: what is said of a private conversation of Assist, whose words go to this device or to Assist's own call, which
    // keeps them where they may go, and not to the gateway or the browser's vendor
    const how = (kind, held) => deviceHas(kind).then((device) => choose({
        device, server: settings.server && !refused[kind] && !held, assist: kind === "speak" && settings.assistSpeak && !refused.assistSpeak,
        browser: browserHas(kind), browserAllowed: settings.browserDictation && !held
    }));

    // ---- audio ----
    const base64Of = (bytes) => {
        let text = "";
        for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
        return root.btoa(text);
    };
    const bytesOf = (base64) => {
        const text = root.atob(String(base64 || ""));
        const bytes = new Uint8Array(text.length);
        for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
        return bytes;
    };
    // samples in [-1, 1] as 16-bit little-endian bytes
    const pcm16 = (samples) => {
        const out = new DataView(new ArrayBuffer(samples.length * 2));
        for (let i = 0; i < samples.length; i++) {
            const s = Math.max(-1, Math.min(1, samples[i]));
            out.setInt16(i * 2, Math.round(s * 32767), true);
        }
        return new Uint8Array(out.buffer);
    };
    // samples as a 16-bit mono WAV at rate
    const wav16 = (samples, rate) => {
        const data = pcm16(samples);
        const out = new Uint8Array(44 + data.length);
        const view = new DataView(out.buffer);
        const ascii = (at, text) => { for (let i = 0; i < text.length; i++) out[at + i] = text.charCodeAt(i); };
        ascii(0, "RIFF"); view.setUint32(4, 36 + data.length, true); ascii(8, "WAVEfmt ");
        view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
        view.setUint32(24, rate, true); view.setUint32(28, rate * 2, true); view.setUint16(32, 2, true); view.setUint16(34, 16, true);
        ascii(36, "data"); view.setUint32(40, data.length, true);
        out.set(data, 44);
        return out;
    };
    // a recording (a Blob of any type the browser decodes) as 16 kHz mono samples
    const toPcm16k = (blob) => blob.arrayBuffer().then((buffer) => {
        const Context = root.AudioContext || root.webkitAudioContext;
        const context = new Context();
        return context.decodeAudioData(buffer).finally(() => context.close());
    }).then((decoded) => {
        const frames = Math.max(1, Math.ceil(decoded.duration * 16000));
        const offline = new root.OfflineAudioContext(1, frames, 16000);
        const source = offline.createBufferSource();
        source.buffer = decoded;
        source.connect(offline.destination);
        source.start();
        return offline.startRendering();
    }).then((rendered) => rendered.getChannelData(0));

    // a text in pieces of at most max characters, at sentence ends where it can, else at spaces
    const pieces = (text, max) => {
        const limit = max || PIECE_CHARS;
        const sentences = String(text || "").replace(/\s+/g, " ").trim().match(/[^.!?。！？]+[.!?。！？]*["')\]]*\s*/g) || [];
        const out = [];
        let current = "";
        const flush = () => { if (current.trim()) out.push(current.trim()); current = ""; };
        for (const sentence of sentences) {
            if ((current + sentence).length <= limit) { current += sentence; continue; }
            flush();
            let rest = sentence;
            while (rest.length > limit) {
                const cut = rest.lastIndexOf(" ", limit);
                const at = cut > limit / 2 ? cut : limit;
                out.push(rest.slice(0, at).trim());
                rest = rest.slice(at);
            }
            current = rest;
        }
        flush();
        return out;
    };

    // ---- the server's speech, through the gateway ----
    const serverRefused = (kind, status) => {
        // not bound, no alias, the gateway off or not this user's: the next call goes past it
        if ([401, 403, 404, 501, 503].indexOf(status) >= 0) refused[kind] = true;
    };
    const serverError = (kind, response) => response.text().then((text) => {
        serverRefused(kind, response.status);
        let message = "";
        try { message = (JSON.parse(text).error || {}).message || ""; } catch (err) { /* not JSON */ }
        throw Object.assign(new Error(message || ("The server's speech answered " + response.status)), { status: response.status });
    });
    const serverTranscribe = (samples, language) => {
        const form = new root.FormData();
        form.append("model", ALIAS.transcribe);
        form.append("file", new root.Blob([wav16(samples, 16000)], { type: "audio/wav" }), "dictation.wav");
        if (language) form.append("language", language);
        return root.fetch(PATH.transcribe, { method: "POST", body: form, credentials: "same-origin" })
            .then((response) => (response.ok ? response.json() : serverError("transcribe", response)))
            .then((json) => String((json && json.text) || "").trim());
    };
    const serverSpeak = (text, voice) => root.fetch(PATH.speak, {
        method: "POST", credentials: "same-origin", headers: { "Content-Type": "application/json" },
        body: JSON.stringify(Object.assign({ model: ALIAS.speak, input: text, response_format: "wav" }, voice ? { voice } : {}))
    }).then((response) => (response.ok ? response.arrayBuffer() : serverError("speak", response)));

    // A recording with nothing to transcribe: "none" when every sample is 0 (the microphone gave no sound: not allowed to
    // this app or site, or muted), "quiet" when its loudest is under QUIET_PEAK (no word reached it), else null. A model
    // given silence makes words up (Qwen3-ASR answers "The."), so neither is sent.
    const silence = (samples) => {
        let peak = 0;
        for (let i = 0; i < samples.length; i++) {
            const level = Math.abs(samples[i]);
            if (level > peak) peak = level;
        }
        return peak === 0 ? "none" : peak < QUIET_PEAK ? "quiet" : null;
    };
    const SILENCE_SAID = {
        none: "The microphone gave no sound: check that it may be used here (the system's privacy settings for an app) and is not muted",
        quiet: "Nothing was heard: speak closer to the microphone, or check its input level"
    };

    // A recording for a server's speech to text: a 16 kHz mono WAV, which every engine reads (the built-in one reads WAV or
    // Ogg Opus, and no browser's recorder makes Ogg: Chrome's WebM, Safari's MP4), cut to fit maxBytes when given; a
    // silent one rejected as transcribe rejects it. A recording the browser cannot decode is sent as it is.
    const prepare = (blob, maxBytes) => toPcm16k(blob).then((samples) => {
        const silent = silence(samples);
        if (silent) throw Object.assign(new Error(SILENCE_SAID[silent]), { silent });
        const fits = maxBytes > 44 ? Math.floor((maxBytes - 44) / 2) : samples.length;
        return new root.Blob([wav16(samples.length > fits ? samples.subarray(0, fits) : samples, 16000)], { type: "audio/wav" });
    }, () => blob);

    // ---- Assist's reading aloud: the drawer's POST speak, as the signed-in user (its session and token) ----
    // its audio, streamed: raw 16-bit mono PCM at this rate, played as it comes
    const STREAM_RATE = 24000;
    // the longest piece one streamed reading asks for (the server takes 2,000 characters): the first words play as soon as
    // the model makes them, so a piece is only how far ahead the model reads
    const STREAM_PIECE_CHARS = 1500;
    // the response of the speak call for text: streamed (stream: raw PCM as it is made) or a whole WAV
    const assistSpeech = (text, voice, language, stream, signal, held) => {
        const form = new root.FormData();
        form.append("text", text);
        if (voice) form.append("voice", voice);
        if (language) form.append("language", language);
        if (stream) form.append("stream", "true");
        Object.keys(held || {}).forEach((name) => form.append(name, String(held[name])));
        const headers = moqui.sessionToken ? { "X-CSRF-Token": moqui.sessionToken } : {};
        return root.fetch("/assist/speak", { method: "POST", body: form, headers, credentials: "same-origin", signal }).then((response) => {
            if (response.ok) return response;
            // not bound or not this user's: the next reading goes past it
            if ([401, 403, 404, 501].indexOf(response.status) >= 0) refused.assistSpeak = true;
            return response.json().then((json) => json && json.errors, () => null).then((said) => {
                throw Object.assign(new Error(said || ("Assist's reading answered " + response.status)), { status: response.status });
            });
        });
    };
    // 16-bit little-endian samples as samples in -1..1 (an odd last byte left out)
    const pcm16Of = (bytes) => {
        const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength - (bytes.byteLength % 2));
        const samples = new Float32Array(view.byteLength / 2);
        for (let i = 0; i < samples.length; i++) samples[i] = view.getInt16(i * 2, true) / 32768;
        return samples;
    };
    const assistSpeak = (text, voice, language, held) => assistSpeech(text, voice, language, false, undefined, held).then((response) => response.arrayBuffer());
    // A response's bytes as they come, as samples in -1..1 to onSamples: 16-bit little-endian, a byte split between two
    // chunks carried to the next. Resolves when the response ends, or its reader (given to onReader) is cancelled.
    const readPcm = (response, onSamples, onReader) => {
        const reader = response.body.getReader();
        if (onReader) onReader(reader);
        let carry = null;
        const pump = () => reader.read().then(({ done, value }) => {
            if (done) return;
            let bytes = value;
            if (carry) {
                const joined = new Uint8Array(carry.length + bytes.length);
                joined.set(carry);
                joined.set(bytes, carry.length);
                bytes = joined;
                carry = null;
            }
            if (bytes.length % 2) {
                carry = bytes.slice(bytes.length - 1);
                bytes = bytes.subarray(0, bytes.length - 1);
            }
            if (bytes.length) {
                const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
                const samples = new Float32Array(bytes.length / 2);
                for (let i = 0; i < samples.length; i++) samples[i] = view.getInt16(i * 2, true) / 32768;
                if (onSamples(samples) === false) { reader.cancel().catch(() => {}); return; }
            }
            return pump();
        });
        return pump();
    };

    // ---- dictation ----
    // A recording's text: {text, via}. The browser's API takes no recording (listen is its way); with neither a model
    // nor the server it rejects.
    const transcribe = (blob, options) => {
        const language = (options && options.language) || null;
        return how("transcribe").then((via) => {
            if (via !== "device" && via !== "server") throw Object.assign(new Error("No speech to text is set up here"), { via });
            return toPcm16k(blob).then((samples) => {
                const silent = silence(samples);
                if (silent) throw Object.assign(new Error(SILENCE_SAID[silent]), { via, silent });
                return samples;
            }).then((samples) => (via === "device"
                ? Promise.resolve(host().transcribe(base64Of(pcm16(samples)), language)).then((answer) => String((answer && answer.text) || ""))
                : serverTranscribe(samples, language)).then((text) => ({ text, via })));
        });
    };
    // The browser's recognizer, where allowed: {stop}. onText gets each final piece of text.
    const listen = (options) => {
        const opts = options || {};
        const Recognition = root.SpeechRecognition || root.webkitSpeechRecognition;
        if (!settings.browserDictation || !Recognition) throw new Error("The browser's speech is not allowed here");
        const recognition = new Recognition();
        recognition.continuous = true;
        recognition.interimResults = false;
        if (opts.language) recognition.lang = opts.language;
        recognition.onresult = (event) => {
            for (let i = event.resultIndex; i < event.results.length; i++) {
                if (event.results[i].isFinal && opts.onText) opts.onText(event.results[i][0].transcript);
            }
        };
        recognition.onerror = (event) => { if (opts.onError) opts.onError(event && event.error); };
        recognition.onend = () => { if (opts.onEnd) opts.onEnd(); };
        recognition.start();
        return { stop: () => { try { recognition.stop(); } catch (err) { /* ended */ } } };
    };

    // ---- the assistant's name in what was heard: the rules of crates/moqui-llm/src/name.rs addressed, on the device ----
    // the words heard before a name that are skipped ("hey Pip, ..."), at most MAX_FILLERS of them
    const FILLERS = ["hey", "hi", "ok", "okay", "so", "um", "uh", "oh"];
    const MAX_FILLERS = 2;
    const isMark = (ch) => ch >= "\u0300" && ch <= "\u036f";
    const wordChar = (ch) => /[\p{L}\p{N}]/u.test(ch) || isMark(ch);
    // a word for comparison: lower case, diacritics taken off, the typographic apostrophe as the plain one
    const fold = (word) => word.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase().replace(/\u2019/g, "'");
    // the words of a text, each with where it ends in the text: runs of letters, digits, marks and apostrophes within a word
    const tokens = (text) => {
        const out = [];
        let start = -1;
        const charAt = (at) => (at < text.length ? String.fromCodePoint(text.codePointAt(at)) : null);
        for (let at = 0; at < text.length;) {
            const ch = charAt(at);
            const after = at + ch.length;
            const next = charAt(after);
            const inside = wordChar(ch) || (start >= 0 && (ch === "'" || ch === "\u2019") && next !== null && wordChar(next));
            if (inside) { if (start < 0) start = at; } else if (start >= 0) { out.push({ end: at, folded: fold(text.slice(start, at)) }); start = -1; }
            at = after;
        }
        if (start >= 0) out.push({ end: text.length, folded: fold(text.slice(start)) });
        return out;
    };
    const doubledLast = (long, short) => long.length === short.length + 1 && short.every((ch, i) => long[i] === ch) && short[short.length - 1] === long[long.length - 1];
    const oneEdit = (one, other) => {
        const [short, long] = one.length <= other.length ? [one, other] : [other, one];
        if (long.length === short.length) return short.filter((ch, i) => ch !== long[i]).length === 1;
        if (long.length !== short.length + 1) return false;
        let same = 0;
        while (same < short.length && short[same] === long[same]) same++;
        return short.slice(same).join("") === long.slice(same + 1).join("");
    };
    const sameWord = (heard, wanted) => {
        if (heard === wanted) return true;
        const h = Array.from(heard);
        const w = Array.from(wanted);
        return doubledLast(h, w) || doubledLast(w, h) || (w.length >= 5 && oneEdit(h, w));
    };
    // The request in heard when it is addressed to name, "" for the name alone, else null: it begins with the name (after
    // up to two words like "hey"), in any case, with accents or without, its words joined by any space, hyphen or period, a
    // doubled last letter, one letter off in a word of five or more; a word that only begins with it does not wake.
    const addressed = (heard, name) => {
        const wanted = tokens(String(name || "")).map((token) => token.folded);
        if (!wanted.length) return null;
        const text = String(heard || "");
        const words = tokens(text);
        for (let skip = 0; skip <= MAX_FILLERS; skip++) {
            if (skip > words.length || !words.slice(0, skip).every((token) => FILLERS.indexOf(token.folded) >= 0)) break;
            const said = words.slice(skip, skip + wanted.length);
            if (said.length < wanted.length) break;
            if (!said.every((token, i) => sameWord(token.folded, wanted[i]))) continue;
            const rest = text.slice(said[said.length - 1].end);
            const first = rest.length ? String.fromCodePoint(rest.codePointAt(0)) : null;
            if (first !== null && !(/\s/.test(first) || ",:;.!?\u2026".indexOf(first) >= 0)) return null;
            return rest.replace(/^[\s,:;.!?\u2026\-\u2013\u2014]+/u, "");
        }
        return null;
    };

    // ---- listening: turns of speech cut by their level, as calls' voice gate (crates/moqui-host/src/rtc/voice.rs) ----
    const HEAR_RATE = 16000;
    const FRAME_SAMPLES = 320; // 20 ms
    // calls' levels, but a second's pause ends a turn (calls take 600 ms): a spoken request has its pauses for thought
    const GATE = { speechDb: -50, pauseMs: 1000, minSpeechMs: 300, preRollMs: 300, longestMs: 15000 };
    // after a reading the room's echo of it is not heard as a turn either
    const ECHO_TAIL_MS = 400;
    let speakingEndedAt = 0;
    // a frame's level, dB below a full-scale square wave (calls' level_dbov)
    const levelDb = (frame) => {
        let energy = 0;
        for (let i = 0; i < frame.length; i++) energy += frame[i] * frame[i];
        const rms = Math.sqrt(energy / Math.max(1, frame.length));
        return rms > 0 ? 20 * Math.log10(rms) : -Infinity;
    };
    // The gate over 20 ms frames: a frame at the speech level opens it (with the frames just before it, so a soft first
    // sound is not cut off), a pause or the longest turn closes it, and a turn with enough speech goes to onTurn. Its
    // options' callbacks hear it as it goes: onOpen as speech starts, onProgress(samples) with the turn so far at each of
    // progressMs (so a name at its start can be heard before the turn ends), onDrop when a turn closes too short.
    const gateOf = (onTurn, options) => {
        const o = Object.assign({ progressMs: [1000, 2000] }, GATE, options || {});
        const joined = (list) => {
            const turn = new Float32Array(list.length * FRAME_SAMPLES);
            list.forEach((frame, i) => turn.set(frame, i * FRAME_SAMPLES));
            return turn;
        };
        const per = (ms) => Math.round(ms / 20);
        const before = [];
        let frames = [];
        let open = false;
        let speech = 0;
        let quiet = 0;
        const reset = () => { before.length = 0; frames = []; open = false; speech = 0; quiet = 0; };
        const close = () => {
            const enough = speech >= per(o.minSpeechMs);
            const taken = frames;
            reset();
            if (!enough) { if (o.onDrop) o.onDrop(); return; }
            onTurn(joined(taken));
        };
        const feed = (frame) => {
            const loud = levelDb(frame) >= o.speechDb;
            if (!open) {
                if (!loud) { before.push(frame); if (before.length > per(o.preRollMs)) before.shift(); return; }
                open = true;
                frames = before.splice(0);
                speech = 0;
                quiet = 0;
                if (o.onOpen) o.onOpen();
            }
            frames.push(frame);
            if (loud) { speech += 1; quiet = 0; } else quiet += 1;
            // the turn so far, once it has as much speech as a turn needs
            if (o.onProgress && o.progressMs.indexOf(frames.length * 20) >= 0 && speech >= per(o.minSpeechMs)) o.onProgress(joined(frames));
            if (quiet >= per(o.pauseMs) || frames.length >= per(o.longestMs)) close();
        };
        return { feed, reset };
    };
    // The microphone's sound as it comes, with the browser's echo cancellation: onSamples(16 kHz mono samples) some 60 ms at a
    // time. Resolves to {stop}.
    const microphone = (onSamples) => {
        const Context = root.AudioContext || root.webkitAudioContext;
        return root.navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 } })
            .then((stream) => {
                let context;
                try { context = new Context({ sampleRate: HEAR_RATE }); } catch (err) { context = new Context(); }
                const source = context.createMediaStreamSource(stream);
                const node = context.createScriptProcessor(1024, 1, 1);
                // the context's samples at 16 kHz, where the browser would not take that rate
                const step = context.sampleRate / HEAR_RATE;
                let position = 0;
                let stopped = false;
                node.onaudioprocess = (event) => {
                    if (stopped) return;
                    const input = event.inputBuffer.getChannelData(0);
                    if (step === 1) { onSamples(input); return; }
                    const samples = new Float32Array(Math.max(0, Math.floor((input.length - position) / step)));
                    for (let i = 0; i < samples.length; i++) {
                        const at = position + i * step;
                        const low = Math.floor(at);
                        const high = Math.min(input.length - 1, low + 1);
                        samples[i] = input[low] + (input[high] - input[low]) * (at - low);
                    }
                    position = position + samples.length * step - input.length;
                    onSamples(samples);
                };
                source.connect(node);
                node.connect(context.destination);
                return {
                    stop: () => {
                        stopped = true;
                        try { node.disconnect(); source.disconnect(); } catch (err) { /* gone */ }
                        stream.getTracks().forEach((track) => track.stop());
                        context.close().catch(() => {});
                    }
                };
            });
    };
    // Listen on the microphone for turns of speech ({onTurn(samples), onSpeech, onProgress(samples), onDrop}): each turn
    // 16 kHz mono samples, to onTurn; onSpeech as one starts, onProgress with it so far, onDrop when it was too short.
    // Nothing is heard while something is read aloud and just after (its echo): the listening's first pass at not hearing
    // itself, with the browser's echo cancellation as well. Resolves to {pause, resume, stop}.
    const hear = (options) => {
        const opts = options || {};
        const state = { paused: false };
        const heard = (callback) => (...args) => { if (callback && !state.paused) callback(...args); };
        const gate = gateOf((turn) => { if (!state.paused) opts.onTurn(turn); },
            Object.assign({}, opts.gate, { onOpen: heard(opts.onSpeech), onProgress: heard(opts.onProgress), onDrop: heard(opts.onDrop) }));
        let held = new Float32Array(0);
        return microphone((samples) => {
            if (state.paused || speaking || Date.now() - speakingEndedAt < ECHO_TAIL_MS) { gate.reset(); held = new Float32Array(0); return; }
            const joined = new Float32Array(held.length + samples.length);
            joined.set(held);
            joined.set(samples, held.length);
            let at = 0;
            for (; at + FRAME_SAMPLES <= joined.length; at += FRAME_SAMPLES) gate.feed(joined.slice(at, at + FRAME_SAMPLES));
            held = joined.slice(at);
        }).then((mic) => ({
            pause: () => { state.paused = true; gate.reset(); },
            resume: () => { state.paused = false; gate.reset(); },
            stop: mic.stop
        }));
    };
    // A turn's text by this device's model (16 kHz samples, as hear gives them), refused when it is silent as transcribe
    // refuses a recording.
    const transcribeSamples = (samples, options) => {
        const silent = silence(samples);
        if (silent) return Promise.reject(Object.assign(new Error(SILENCE_SAID[silent]), { silent }));
        const language = (options && options.language) || null;
        return Promise.resolve(host().transcribe(base64Of(pcm16(samples)), language)).then((answer) => String((answer && answer.text) || ""));
    };

    // ---- reading aloud ----
    let speaking = null;
    // Samples at STREAM_RATE played one after the other as they come: {play(samples), left() (the seconds not played yet),
    // silence() (what plays now and what waits is dropped), close()}.
    const player = () => {
        const context = new (root.AudioContext || root.webkitAudioContext)();
        const live = new Set();
        let at = 0;
        return {
            context,
            play: (samples) => {
                if (!samples.length) return;
                const buffer = context.createBuffer(1, samples.length, STREAM_RATE);
                buffer.copyToChannel(samples, 0);
                const playing = context.createBufferSource();
                playing.buffer = buffer;
                playing.connect(context.destination);
                // a little lead so the first samples are not cut, then each right after the last
                at = Math.max(at, context.currentTime + 0.05);
                playing.start(at);
                at += buffer.duration;
                live.add(playing);
                playing.onended = () => live.delete(playing);
            },
            left: () => Math.max(0, at - context.currentTime),
            silence: () => {
                live.forEach((playing) => { try { playing.stop(); } catch (err) { /* ended */ } });
                live.clear();
                at = 0;
            },
            close: () => { if (context.state !== "closed") context.close().catch(() => {}); }
        };
    };
    // Stop what is being read.
    const stop = () => { if (speaking) speaking.stop(); };
    // Read text aloud ({voice, language, held}, as how has held): {via, done (resolves when it ends or stops), stop}. One reading at a time: a new
    // one stops the last.
    const speak = (text, options) => {
        stop();
        const opts = options || {};
        const list = pieces(text);
        let stopped = false;
        let context = null;
        let source = null;
        const handle = { via: null, stop: () => {
            stopped = true;
            if (source) { try { source.stop(); } catch (err) { /* ended */ } }
            if (handle.via === "browser" && root.speechSynthesis) root.speechSynthesis.cancel();
        } };
        speaking = handle;
        // the audio of piece i as a WAV's bytes
        const make = (via, piece) => (via === "device"
            ? Promise.resolve(host().speak(piece, opts.voice || null)).then((answer) => bytesOf(answer && answer.audio).buffer)
            : via === "assist" ? assistSpeak(piece, opts.voice || null, opts.language || null, opts.held)
                : serverSpeak(piece, opts.voice || null));
        const play = (buffer) => new Promise((resolve, reject) => {
            if (stopped) { resolve(); return; }
            if (!context) context = new (root.AudioContext || root.webkitAudioContext)();
            context.decodeAudioData(buffer).then((decoded) => {
                if (stopped) { resolve(); return; }
                source = context.createBufferSource();
                source.buffer = decoded;
                source.connect(context.destination);
                source.onended = () => resolve();
                source.start();
            }, reject);
        });
        const browser = () => new Promise((resolve) => {
            const utterance = new root.SpeechSynthesisUtterance(list.join(" "));
            if (opts.language) utterance.lang = opts.language;
            utterance.onend = () => resolve();
            utterance.onerror = () => resolve();
            root.speechSynthesis.speak(utterance);
        });
        // A reading streamed: each piece's samples scheduled one after the other as they come, the next piece asked for once
        // the last one's audio has all come. ask(piece, schedule, onStop) asks for a piece, giving its samples to schedule
        // (false once stopped) and what stops it to onStop, and resolves once it has all come.
        const streamed = (ask) => {
            const out = player();
            context = out.context;
            const stops = new Set();
            let woken = null;
            const stopStream = handle.stop;
            handle.stop = () => {
                stopStream();
                stops.forEach((stopIt) => { try { stopIt(); } catch (err) { /* ended */ } });
                out.silence();
                if (woken) woken();
            };
            const schedule = (samples) => {
                if (stopped) return false;
                out.play(samples);
                return true;
            };
            const one = (piece) => {
                const mine = new Set();
                const onStop = (stopIt) => { mine.add(stopIt); stops.add(stopIt); };
                return Promise.resolve(ask(piece, schedule, onStop)).finally(() => mine.forEach((stopIt) => stops.delete(stopIt)));
            };
            const list = pieces(text, STREAM_PIECE_CHARS);
            const step = (i) => (stopped || i >= list.length ? Promise.resolve() : one(list[i]).then(() => step(i + 1)));
            // until the last of the audio has played, or the reading is stopped
            return step(0).then(() => new Promise((resolve) => {
                woken = resolve;
                root.setTimeout(resolve, stopped ? 0 : out.left() * 1000);
            }), (err) => { if (!stopped) throw err; });
        };
        // Assist's reading: the drawer's speak call, streamed
        const askAssist = (piece, schedule, onStop) => {
            const controller = new root.AbortController();
            onStop(() => controller.abort());
            return assistSpeech(piece, opts.voice || null, opts.language || null, true, controller.signal, opts.held)
                .then((response) => readPcm(response, schedule, (reader) => onStop(() => reader.cancel().catch(() => {}))));
        };
        // this device's model, as it makes the audio (the host's speakStream)
        const askDevice = (piece, schedule, onStop) => {
            const reading = host().speakStream(piece, opts.voice || null, (audio) => schedule(pcm16Of(bytesOf(audio))));
            onStop(() => reading.stop());
            return reading.done;
        };
        handle.done = how("speak", opts.held).then((via) => {
            handle.via = via;
            if (!via) throw new Error("No reading aloud is set up here");
            if (via === "browser") return browser();
            if (via === "assist" && root.ReadableStream) return streamed(askAssist);
            if (via === "device" && host().speakStream) return streamed(askDevice);
            // each piece made while the one before plays; one made ahead and never played (a piece before it failed, or
            // the reading stopped) is not an unhandled rejection
            const ahead = (promise) => { promise.catch(() => {}); return promise; };
            let next = ahead(list.length ? make(via, list[0]) : Promise.resolve(null));
            const step = (i) => {
                if (stopped || i >= list.length) return Promise.resolve();
                const made = next;
                next = i + 1 < list.length ? ahead(made.then(() => make(via, list[i + 1]))) : null;
                return made.then(play).then(() => step(i + 1));
            };
            return step(0);
        }).finally(() => {
            if (speaking === handle) speaking = null;
            speakingEndedAt = Date.now();
            if (context) context.close().catch(() => {});
        });
        return handle;
    };

    // What the server offers ({gateway, browserDictation} of clientConfig.server.features.speech: gateway is true only
    // when the gateway is on and takes this account's key, so a server whose require-client refuses the key is skipped
    // without a refused call); a new account's config clears the refusals.
    const configure = (features) => {
        const given = features || {};
        settings.server = given.gateway === true;
        settings.browserDictation = given.browserDictation === true;
        Object.keys(refused).forEach((kind) => delete refused[kind]);
    };
    // What Assist offers this user (its bootstrap's features): reading aloud through the drawer's speak call.
    const offer = (features) => {
        settings.assistSpeak = !!(features && features.speak === true);
        delete refused.assistSpeak;
    };

    moqui.speech = Object.freeze({
        choose, how, configure, offer, transcribe, transcribeSamples, hear, microphone, player, addressed, gateOf, listen, speak, stop, pieces, wav16, pcm16, base64Of, toPcm16k, silence, prepare,
        // the longest recording transcribe takes: a page's dictation stops there
        maxDictationMs: MAX_DICTATION_MS,
        // the device's models and their changes (the shell's Speech dialog): a download is the person's choice
        models: (refresh) => models(refresh !== false),
        // options.wifiOnly: on the phone, the download waits for Wi-Fi or another unmetered network (as a map package's)
        download: (id, options) => (host() ? Promise.resolve(host().download(id, !!(options && options.wifiOnly === true))).finally(() => models(true))
            : Promise.reject(new Error("No speech on this device"))),
        cancel: (id) => (host() ? Promise.resolve(host().cancel(id)).finally(() => models(true)) : Promise.resolve(null)),
        remove: (id) => (host() ? Promise.resolve(host().remove(id)).finally(() => models(true)) : Promise.resolve(null)),
        // the device has speech in this build
        onDevice: () => !!host()
    });
})();
