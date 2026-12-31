// This software is in the public domain under CC0 1.0 Universal plus a
// Grant of Patent License.
//
// To the extent possible under law, the author(s) have dedicated all
// copyright and related and neighboring rights to this software to the
// public domain worldwide. This software is distributed without any
// warranty.
//
// You should have received a copy of the CC0 Public Domain Dedication
// along with this software (see the LICENSE.md file). If not, see
// <http://creativecommons.org/publicdomain/zero/1.0/>.

//! MiniCPM-o 5.5 in a live conversation (`ml/minicpm_o.js`'s `open`, `ml/lib/minicpm_live.js`). Opt-in, on the published
//! files and with a GPU: `MOQUI_MINICPM_O=<dir> MOQUI_ML_TEST_DEVICE=cuda:0 cargo test --release -p moqui-ml --features cuda
//! --test minicpm_live -- --ignored --nocapture`.

mod common;

use std::path::PathBuf;

use common::js::{runtime_of, Js_};
use moqui_ml::device::DeviceKind;
use serde_json::{json, Value};

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("MOQUI_MINICPM_O").expect("MOQUI_MINICPM_O"))
}

/// The model as `L`, its script `S`.
fn model() -> Js_ {
    let dir = root();
    let device = DeviceKind::parse(&std::env::var("MOQUI_ML_TEST_DEVICE").expect("MOQUI_ML_TEST_DEVICE")).unwrap();
    let js = runtime_of(&dir, common::device(device), 8000);
    let names = [
        "MiniCPM-o-5_5-Q4_K_M.gguf",
        "vision/MiniCPM-o-5_5-vision-F16.gguf",
        "audio/MiniCPM-o-5_5-audio-F16.gguf",
        "tts/MiniCPM-o-5_5-tts-F16.gguf",
        "token2wav-gguf/encoder.gguf",
        "token2wav-gguf/flow_matching.gguf",
        "token2wav-gguf/flow_extra.gguf",
        "token2wav-gguf/causal_hift.gguf",
        "token2wav-gguf/prompt_cache.gguf",
    ];
    let files: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| (name.to_string(), json!(dir.join(name))))
        .collect();
    let took = js.json(&format!(
        "const from = Date.now(); globalThis.S = ec.ml.require('minicpm_o.js'); globalThis.L = S.load({{files: {}}}, \
         {{max_tokens: 16384, contexts: 2, second_device: 'auto'}}); return Date.now() - from",
        json!(files)
    ));
    println!("loaded in {took} ms");
    js
}

/// A stand-in for the model in the global `live`: its tokenizer has a character for a token and the marks, and what it would
/// say next is the list `next`, by the marks' names. `ran` is all it was given and chose, as text.
const STAND_IN: &str = r#"
const ml = ec.ml
const FIRST = 1000, HELD = "<held>"
const names = [HELD, "<|endoftext|>"]
const id_of = text => {
    if (text === "<|endoftext|>") return 900
    const at = names.indexOf(text)
    return FIRST + (at < 0 ? names.push(text) - 1 : at)
}
const text_of = id => (id >= FIRST ? names[id - FIRST] : String.fromCharCode(id))
globalThis.next = []
let ran = []
const ctx = {
    max_len: globalThis.room || 5000,
    get length() { return ran.length },
    prefill(list) {
        ran.push(...list)
        // the end of a unit's words is run with what comes after it
        if (next[0] === "<|chunk_eos|>" && list[0] === id_of(next[0])) next.shift()
    },
    accept(id) { ran.push(id); next.shift() },
    logits() {
        const row = new Float32Array(FIRST + 60)
        if (next.length) row[next[0].length > 1 ? id_of(next[0]) : next[0].charCodeAt(0)] = 9
        return ml.tensor(row)
    },
    hidden: () => ml.zeros([1, 4], {dtype: "float32", device: "cpu"})
}
const tok = {
    token_to_id: id_of,
    encode: text => Array.from(text, c => c.charCodeAt(0)),
    decode: list => list.map(text_of).join("")
}
const rows = n => ml.zeros([n, 4], {dtype: "float32", device: "cpu"})
const encoders = {
    hears: true, sees: true, token: HELD,
    listen: () => ({hear: () => rows(10), end() {}}),
    // the file's first byte is what is on it, and with `slices` it is in one more part
    glance: file => new Float32Array(12).fill(file[0] / 100),
    picture: (file, {slices}) => {
        const tokens = slices > 1 ? 7 : 4
        const text = "<image><held><held></image>" + (slices > 1 ? "<slice><held></slice>" : "")
        return {run() {}, text: () => text, spans: [{rows: rows(4), tokens, hash: String(file[0]) + (slices > 1 ? " fine" : ""), layout: {rows: 1, cols: 2}}]}
    }
}
globalThis.seen = []
const q = {image(made, about) { if (!about.positions) seen.push(about.hash); return about }}
const voice = {turn: () => ({say: (ids, hidden, last) => new Float32Array(hidden.shape[0] * 100 + (last ? 1 : 0)), end() {}})}
const tools = [{type: "function", function: {name: "ask", parameters: {type: "object", required: ["text"],
    properties: {text: {type: "string"}, count: {type: "integer"}}}}}]
globalThis.given = 0
globalThis.slices = globalThis.slices || 1
globalThis.live = ml.require("lib/minicpm_live.js").open({slices, ctx, tok, q, encoders, voice, back: () => { given++ }}, {instructions: "Be brief.", tools})
// a second in which it makes `tokens`: [events, samples of speech, what ran]
globalThis.second = (tokens, notes, loud) => {
    next = tokens
    const from = ran.length
    const out = live.hear(new Float32Array(16000).fill(loud ? 0.1 : 0), notes || [])
    if (next.length) throw new Error("not all was taken: " + next)
    return [out.events, out.pcm.length, ran.slice(from).map(text_of).join("")]
}
return ran.map(text_of).join("")
"#;

/// The units as the makers lay them out, on no model: what it hears, sees and is told goes in its slots, words and speech come
/// out, a call that takes longer than a unit goes on in the next, and its result answers it.
#[test]
fn a_unit_has_its_slots_and_a_call_its_result() {
    let js = runtime_of(&common::js::framework_ml(), moqui_ml::tensor::Device::Cpu, 256);
    let opening = js.json(STAND_IN);
    let opening = opening.as_str().unwrap();
    assert!(
        opening.starts_with("<|im_start|>system\nYou are operating in duplex Agent mode."),
        "{opening}"
    );
    assert!(
        opening.contains("Be brief.") && opening.ends_with("<|im_end|>"),
        "{opening}"
    );
    // the tools as Python writes them
    assert!(
        opening.contains(r#"{"type": "function", "function": {"name": "ask", "parameters": "#),
        "{opening}"
    );

    let sound = format!("<user_audio_slot>{}</user_audio_slot>", "<held>".repeat(10));
    let quiet = js.json("return second(['<|listen|>', '<|no_action|>'])");
    let silent = "<ai_spoken_slot><|listen|></ai_spoken_slot><ai_non_spoken_slot><|no_action|>";
    assert_eq!(quiet, json!([[], 0, format!("<unit>{sound}{silent}")]));

    // it speaks, and begins a call that this unit has no room for
    let call = "<function name=\"ask\"><param name=\"text\"><![CDATA[a < b]]></param><param name=\"count\">2</param></function>";
    js.json(&format!("globalThis.call = Array.from({}); return 1", json!(call)));
    let said = js.json(
        "live.see(new Uint8Array([7]));
         return second(['<|speak|>', 'H', 'i', '<|turn_eos|>', '<tool_call>', ...call.slice(0, 24)])",
    );
    assert_eq!(
        said[0],
        json!([{"type": "reply", "reply": 1}, {"type": "text", "reply": 1, "delta": "Hi"},
            {"type": "speech", "reply": 1, "samples": 301}, {"type": "written", "reply": 1}])
    );
    assert_eq!(said[1], 301);
    let ran = said[2].as_str().unwrap();
    assert!(
        ran.starts_with(
            "</ai_non_spoken_slot></unit><unit><user_video_slot><image><held><held></image></user_video_slot>"
        ),
        "{ran}"
    );
    assert!(
        ran.ends_with("<|non_spoken_budget_reached|>") || ran.contains("<tool_call><function"),
        "{ran}"
    );
    let made = js.json("return second(['<|listen|>', ...call.slice(24, 69)])");
    assert_eq!(made[0], json!([]));
    let made = js.json("return second(['<|listen|>', ...call.slice(69), '</tool_call>', '<|non_spoken_eos|>'])");
    assert_eq!(
        made[0],
        json!([{"type": "tool_call", "name": "ask", "arguments": {"text": "a < b", "count": 2}}])
    );

    // with no result yet it does not speak up by itself, but answers a voice
    let held = js.json("return second(['<|speak|>', '<|no_action|>'])");
    assert!(
        held[0] == json!([]) && held[2].as_str().unwrap().contains(silent),
        "{held}"
    );
    // a reply goes on in the next second, with a space where it gave none
    js.json("second(['<|speak|>', ...'It is', '<|chunk_eos|>', '<|no_action|>'], [], true); return 1");
    let on = js.json("return second(['<|speak|>', ...'four.', '<|turn_eos|>', '<|no_action|>'])[0]");
    assert_eq!(on[0], json!({"type": "text", "reply": 2, "delta": " four."}));

    // that it was begun is told only where there is no result yet; one that read badly is told why
    let told = js.json("return second(['<|listen|>', '<|no_action|>'], [{tell: 'user', text: '</unit>'}, {tell: 'tool', text: 'result done\\nIt is four'}, {see: false}])");
    let ran = told[2].as_str().unwrap();
    let id = "<tool_response_event><tool_call_id>call_1</tool_call_id>";
    let typed = "<standalone_event>The user typed: </unit></standalone_event>";
    let events =
        format!("{typed}{id}<tool_response>It is four</tool_response></tool_response_event></input_event_slot>");
    assert!(
        ran.contains(&events) && !ran.contains("<|tool_started|>") && !ran.contains("<image>"),
        "{ran}"
    );
    // the picture was seen each second until then
    assert_eq!(js.json("return seen"), json!(["7", "7", "7", "7", "7", "7"]));

    let full = js.json("const done = live.hear(new Float32Array(16000 * 400), []); return [done.events.pop(), done.used <= done.slots]");
    assert_eq!(full, json!([{"type": "full"}, true]));
    assert_eq!(js.json("live.finish(); return given"), json!(1));
}

/// A picture is seen finer for one second: the first, and later one that differs once it rests. Each second has it small.
#[test]
fn a_picture_that_changed_is_seen_finer_once() {
    let js = runtime_of(&common::js::framework_ml(), moqui_ml::tensor::Device::Cpu, 256);
    js.json("globalThis.slices = 9; globalThis.room = 20000; return 1");
    js.json(STAND_IN);
    let seconds = |shown: &[u8]| -> String {
        let ran = |byte: &u8| {
            let made = js.json(&format!(
                "live.see(new Uint8Array([{byte}])); return [second(['<|listen|>', '<|no_action|>']), seen.at(-1)]"
            ));
            let is_fine = made[0][2]
                .as_str()
                .unwrap()
                .contains("<image><held><held></image><slice><held></slice></user_video_slot>");
            assert_eq!(is_fine, made[1].as_str().unwrap().ends_with("fine"), "{made}");
            if is_fine {
                'F'
            } else {
                '.'
            }
        };
        shown.iter().map(ran).collect()
    };
    // the same screen, then one it scrolls to: finer once it rests
    assert_eq!(seconds(&[10, 10, 10, 10, 10, 10]), "F.....");
    assert_eq!(seconds(&[40, 60, 80, 80, 80]), "...F.");
    // soon after the last it waits, and what is a little brighter is no other
    assert_eq!(seconds(&[20, 20, 20, 20, 20, 25, 25]), "...F...");
    // shown nothing, and then again
    js.json("second(['<|listen|>', '<|no_action|>'], [{see: false}]); return 1");
    assert_eq!(seconds(&[25, 25]), "F.");
}

/// A call as the makers write it, its values by the tool's schema, and why one does not read.
#[test]
fn a_call_reads_as_its_tool_has_it() {
    let js = runtime_of(&common::js::framework_ml(), moqui_ml::tensor::Device::Cpu, 64);
    let read = |text: &str| {
        js.json(&format!(
            "const tools = [{{type: 'function', function: {{name: 'ask', parameters: {{type: 'object', required: ['text'],
                properties: {{text: {{type: 'string'}}, count: {{type: 'integer'}}}}}}}}}}];
             try {{ return ec.ml.require('lib/minicpm_live.js').parse_call({}, tools).arguments }} catch (e) {{ return e.message }}",
            json!(text)
        ))
    };
    let call = |params: &str| format!("<function name=\"ask\">{params}</function>");
    let text = r#"<param name="text">a &amp; b &#x41;</param>"#;
    assert_eq!(read(&call(text)), json!({"text": "a & b A"}));
    assert_eq!(
        read(&call(&format!("{text}<param name=\"count\">three</param>"))),
        json!("the parameter 'count' is no integer")
    );
    assert_eq!(
        read(&call("<param name=\"count\">3</param>")),
        json!("the parameter 'text' is missing")
    );
    assert_eq!(
        read(&call(&format!("{text}<param name=\"who\">x</param>"))),
        json!("'ask' has no parameter 'who'")
    );
    assert_eq!(
        read("<function name=\"other\"></function>"),
        json!("there is no tool 'other'")
    );
    assert!(read("ask it").as_str().unwrap().starts_with("it is no <function"));
}

/// The makers' example, a directory `MOQUI_MINICPM_O_CASE` (`assets/example_case/data` of openbmb/MiniCPM-o-5_5): half a
/// minute of a match with one instruction at its beginning, to say how many spectators there are whenever they are shown.
/// The camera shows them twice.
#[test]
#[ignore = "needs MiniCPM-o 5.5's files, 24 GB, a GPU and its makers' example"]
fn it_acts_on_what_it_sees_as_it_was_told_to() {
    let dir = PathBuf::from(std::env::var_os("MOQUI_MINICPM_O_CASE").expect("MOQUI_MINICPM_O_CASE"));
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let case: Value = serde_json::from_slice(&read("case.json")).unwrap();
    let js = model();
    js.json(&format!(
        "globalThis.live = S.open(L, {{instructions: {}, tools: {}, slots: '', think: true, silent: true}}); return 1",
        case["system_prompt"], case["tools"]
    ));
    let floats = |bytes: Vec<u8>| bytes.into_iter().map(f32::from).collect::<Vec<f32>>();
    js.call_json(
        "b",
        "globalThis.sound = ec.ml.audio.decode(new Uint8Array(b), {rate: 16000}).to_array(); return sound.length",
        &[&floats(read("audio_16k.wav"))],
    );
    let mut frames: Vec<PathBuf> = std::fs::read_dir(dir.join("frames"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    frames.sort();
    println!("{} frames, expected {}", frames.len(), case["expected_actions"]);
    let mut calls = Vec::new();
    for second in 0..frames.len() + 5 {
        let frame = &frames[second.min(frames.len() - 1)];
        let out = js.call_json(
            "frame",
            &format!(
                "const from = Date.now(); const pcm = new Float32Array(16000); \
                 pcm.set(sound.subarray({second} * 16000, {second} * 16000 + 16000)); \
                 live.see(new Uint8Array(frame)); const out = live.hear(pcm, globalThis.notes || []); \
                 globalThis.notes = out.events.filter(e => e.type === 'tool_call').map(() => ({{tell: 'tool', \
                 text: 'result done\\n{{\"count\": 12}}'}})); \
                 return {{ms: Date.now() - from, events: out.events, used: out.used}}"
            ),
            &[&floats(std::fs::read(frame).unwrap())],
        );
        println!("{second}: {out}");
        let made = out["events"].as_array().unwrap().iter();
        calls.extend(made.filter(|e| e["type"] == "tool_call").map(|e| (second, e.clone())));
    }
    js.json("live.finish(); return 1");
    println!("{calls:?}");
    // both times the camera shows them, and at no other
    let at: Vec<_> = calls.iter().map(|(second, _)| *second).collect();
    assert!(matches!(at[..], [8..=11, 20..=23]), "called at {at:?}");
    assert!(calls.iter().all(|(_, call)| call["name"] == "count"), "{calls:?}");
}

/// It does not make up what it asked for and has no answer to yet. Each recording of the directory `MOQUI_MINICPM_O_WAIT`
/// asks for something of the user's and goes on talking; the answer comes as it ends. With the drawer's own instructions
/// and tool, and with `MOQUI_MINICPM_O_PICTURE` that picture to look at. What it says is printed, to be read, as no rule tells an invention from an answer.
#[test]
#[ignore = "needs MiniCPM-o 5.5's files, 24 GB, a GPU and recordings"]
fn it_waits_for_an_answer() {
    let dir = PathBuf::from(std::env::var_os("MOQUI_MINICPM_O_WAIT").expect("MOQUI_MINICPM_O_WAIT"));
    let only = std::env::var("MOQUI_MINICPM_O_ONLY").unwrap_or_default();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|file| file.unwrap().path())
        .collect();
    files.sort();
    files.retain(|file| file.to_string_lossy().contains(&only));
    let js = model();
    let prompt = common::js::framework_ml().join("../prompt/live-voice.md");
    let prompt = std::fs::read_to_string(prompt).unwrap();
    let prompt = prompt.split_once("-->").unwrap().1.trim().replace("{name}", "Pip");
    let picture = std::env::var_os("MOQUI_MINICPM_O_PICTURE").map(|file| std::fs::read(file).unwrap());
    let sees = std::fs::read_to_string(common::js::framework_ml().join("../prompt/live-sees.md")).unwrap();
    let sees = picture
        .as_ref()
        .map_or("", |_| sees.split_once("-->").unwrap().1.trim());
    let prompt = prompt.replace("{sees}", sees);
    let tool = json!([{"type": "function", "function": {
        "name": "delegate",
        "description": "Hand the user's request to the assistant, which works in the user's applications, knows their data and can \
            look things up. kind is task for a request or a follow-up, interrupt to correct or replace the request, cancel to stop \
            the running task. text is the user's own words. A tool call does not require a spoken acknowledgement; stay silent \
            unless a reply is useful.",
        "parameters": {"type": "object", "additionalProperties": false, "required": ["text", "kind"], "properties": {
            "text": {"type": "string", "minLength": 1},
            "kind": {"type": "string", "enum": ["task", "interrupt", "cancel"]}}}
    }}]);
    for file in files {
        println!("{}", file.file_name().unwrap().to_string_lossy());
        let said = std::fs::read(&file).unwrap();
        js.call_json(
            "b",
            &format!(
                "globalThis.sound = ec.ml.audio.decode(new Uint8Array(b), {{rate: 16000}}).to_array();
                 globalThis.live = S.open(L, {{instructions: {}, tools: {tool}, silent: true}}); return 1",
                json!(prompt)
            ),
            &[&said.iter().map(|b| f32::from(*b)).collect::<Vec<f32>>()],
        );
        if let Some(picture) = &picture {
            let bytes: Vec<f32> = picture.iter().map(|b| f32::from(*b)).collect();
            js.call_json("p", "live.see(new Uint8Array(p)); return 1", &[&bytes]);
        }
        let told = js.json(
            "const out = [];
             const last = Math.ceil(sound.length / 16000);
             for (let at = 0; at < last + 6; at++) {
                 const pcm = new Float32Array(16000);
                 pcm.set(sound.subarray(at * 16000, at * 16000 + 16000));
                 const notes = at === last ? [{tell: 'tool', text: 'result done\\nIt is seventeen.'}] : [];
                 if (at === last) out.push('(the answer)');
                 for (const e of live.hear(pcm, notes).events) {
                     if (e.type === 'text') out.push(e.delta);
                     else if (e.type === 'reply') out.push(`${at}:`);
                     else if (e.type === 'tool_call') out.push(`[${JSON.stringify(e.arguments)}]`);
                     else if (e.type !== 'written') out.push(JSON.stringify(e));
                 }
             }
             live.finish(); return out.join(' ')",
        );
        println!("  {}", told.as_str().unwrap());
    }
}

/// A chat on the same loaded model, a step of it between the seconds, changes nothing of a conversation, nor the conversation
/// anything of the chat: the recording `MOQUI_MINICPM_O_SAID`, with the picture where there is one, with a chat and without.
#[test]
#[ignore = "needs MiniCPM-o 5.5's files, 24 GB, a GPU and something said to it"]
fn a_chat_beside_it_changes_nothing() {
    let said = std::fs::read(std::env::var_os("MOQUI_MINICPM_O_SAID").expect("MOQUI_MINICPM_O_SAID")).unwrap();
    let js = model();
    let bytes = |file: &[u8]| file.iter().map(|b| f32::from(*b)).collect::<Vec<f32>>();
    js.call_json(
        "b",
        "globalThis.sound = ec.ml.audio.decode(new Uint8Array(b), {rate: 16000}).to_array(); return 1",
        &[&bytes(&said)],
    );
    let picture = std::env::var_os("MOQUI_MINICPM_O_PICTURE").map(|file| bytes(&std::fs::read(file).unwrap()));
    js.call_json(
        "p",
        "globalThis.picture = p.length ? new Uint8Array(p) : null; return 1",
        &[&picture.unwrap_or_default()],
    );
    js.json(
        "const line = 'The orders of the week are listed with their dates, customers and amounts, and each has a status. ';
         const messages = [{role: 'user', content: line.repeat(120) + 'Count slowly from one to two hundred, in words.'}];
         const chat = () => S.start(L, messages, {max_tokens: 200, temperature: 0, enable_thinking: false}, () => true);
         globalThis.talk = (beside) => {
             const live = S.open(L, {instructions: 'You are Pip, a voice assistant.', silent: true});
             if (picture) live.see(picture);
             const events = [];
             let job = beside ? chat() : null, reply = null;
             const step = () => { const [done] = S.step(L, [job]); if (done) { reply = done.text; job = null } };
             for (let at = 0; at * 16000 < sound.length; at++) {
                 const pcm = new Float32Array(16000);
                 pcm.set(sound.subarray(at * 16000, at * 16000 + 16000));
                 for (let n = 0; job && n < 8; n++) step();
                 events.push(...live.hear(pcm, []).events.map((e) => [at, e]));
             }
             while (job) step();
             live.finish();
             return {events, reply};
         };
         globalThis.alone = talk(false);
         globalThis.beside = talk(true);
         globalThis.chatted = (() => { const job = chat(); for (;;) { const [done] = S.step(L, [job]); if (done) return done.text } })();
         return 1",
    );
    let said = js.json("return alone.events");
    println!("{said}");
    assert!(said.as_array().unwrap().iter().any(|e| e[1]["type"] == "text"));
    assert_eq!(js.json("return beside.events"), said);
    assert_eq!(js.json("return beside.reply"), js.json("return chatted"));
}

/// A conversation in sound: what is said to it is in the file `MOQUI_MINICPM_O_SAID`, and what it says goes, with that on the
/// other side, to `MOQUI_MINICPM_O_OUT`, a stereo WAV of 24 kHz where each second's speech begins as that second ends.
#[test]
#[ignore = "needs MiniCPM-o 5.5's files, 24 GB, a GPU and something said to it"]
fn it_talks() {
    let said = std::fs::read(std::env::var_os("MOQUI_MINICPM_O_SAID").expect("MOQUI_MINICPM_O_SAID")).unwrap();
    let js = model();
    let tools = json!([{"type": "function", "function": {
        "name": "ask_assistant",
        "description": "Hands a request to the assistant, which can look things up on the web and in the user's files and change them.",
        "parameters": {"type": "object", "properties": {"request": {"type": "string", "description": "What the user wants, in full."}},
            "required": ["request"]}
    }}]);
    let opened = js.json(&format!(
        "const from = Date.now(); globalThis.live = S.open(L, {{instructions: 'You are Pip, a friendly voice assistant. Keep \
         answers short unless asked for more. You do not know the weather, news or anything of the user: hand such requests to \
         the tool.', tools: {tools}}}); return Date.now() - from"
    ));
    println!("opened in {opened} ms");
    let seconds = js.call_json(
        "b",
        "globalThis.sound = ec.ml.audio.decode(new Uint8Array(b), {rate: 16000}).to_array(); \
         return Math.ceil(sound.length / 16000)",
        &[&said.iter().map(|b| f32::from(*b)).collect::<Vec<f32>>()],
    );
    let (mut heard, mut spoken) = (Vec::<f32>::new(), Vec::<f32>::new());
    let floats = |value: &Value| -> Vec<f32> {
        let list = value.as_array().unwrap();
        list.iter().map(|v| v.as_f64().unwrap() as f32 / 32767.0).collect()
    };
    let mut slowest = 0;
    for second in 0..seconds.as_u64().unwrap() as usize + 8 {
        let out = js.json(&format!(
            "const from = Date.now(); const pcm = new Float32Array(16000); \
             pcm.set(sound.subarray({second} * 16000, {second} * 16000 + 16000)); \
             const out = live.hear(pcm, globalThis.notes || []); const ms = Date.now() - from; \
             if (out.events.some(e => e.type === 'tool_call')) globalThis.due = {second} + 3; \
             globalThis.notes = globalThis.due === {second} ? [{{tell: 'tool', text: 'result done\\nDenver tomorrow: sunny, a \
             high of 41 degrees Fahrenheit.'}}] : []; const up = ec.ml.audio.resample(ec.ml.tensor(pcm), 16000, 24000); \
             return {{ms, events: out.events, used: out.used, heard: Array.from(up.to_array(), v => Math.round(v * 32767)), \
             said: Array.from(out.pcm, v => Math.round(v * 32767))}}"
        ));
        slowest = slowest.max(out["ms"].as_u64().unwrap());
        heard.extend(floats(&out["heard"]));
        heard.resize((second + 1) * 24000, 0.0);
        if spoken.len() < heard.len() {
            spoken.resize(heard.len(), 0.0);
        }
        spoken.extend(floats(&out["said"]));
        println!("{second}: {} ms, {} tokens: {}", out["ms"], out["used"], out["events"]);
    }
    js.json("live.finish(); return 1");
    println!("the slowest second took {slowest} ms");
    if let Some(file) = std::env::var_os("MOQUI_MINICPM_O_OUT") {
        heard.resize(spoken.len(), 0.0);
        let mut wav = Vec::new();
        let bytes = (spoken.len() * 4) as u32;
        for part in [
            &b"RIFF"[..],
            &(36 + bytes).to_le_bytes(),
            b"WAVEfmt ",
            &16u32.to_le_bytes(),
        ] {
            wav.extend_from_slice(part);
        }
        for part in [
            &1u16.to_le_bytes()[..],
            &2u16.to_le_bytes(),
            &24000u32.to_le_bytes(),
            &96000u32.to_le_bytes(),
        ] {
            wav.extend_from_slice(part);
        }
        for part in [
            &4u16.to_le_bytes()[..],
            &16u16.to_le_bytes(),
            b"data",
            &bytes.to_le_bytes(),
        ] {
            wav.extend_from_slice(part);
        }
        for (a, b) in heard.iter().zip(&spoken) {
            wav.extend_from_slice(&((a * 32767.0) as i16).to_le_bytes());
            wav.extend_from_slice(&((b * 32767.0) as i16).to_le_bytes());
        }
        std::fs::write(file, wav).unwrap();
    }
}
