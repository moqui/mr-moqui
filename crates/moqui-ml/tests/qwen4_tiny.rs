/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! What a Qwen4 context holds when its prompt has images, on a tiny model of made-up weights (`common/qwen4.rs`): the
//! same answer however a prompt gets in, and never one image's answer for another's, though the two have the same
//! tokens. First the contexts themselves, then `ml/qwen4.js` through the session engine.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_ml::ops::qwen4::vision::{EncodedImage, ImageSpan};
use moqui_ml::ops::qwen4::{Context, Placement, Qwen4};
use moqui_ml::ops::SampleOptions;
use moqui_ml::session::{Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Request, Response, Session};
use moqui_ml::store::need::Need;
use moqui_ml::tensor::{Device, Tensor};
use serde_json::{json, Value};

mod common;
#[path = "common/qwen4.rs"]
mod tiny;

use tiny::IMAGE;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("qwen4-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    tiny::write_model(&dir);
    dir
}

fn model(dir: &Path) -> Qwen4 {
    let placement = Placement {
        mtp: true,
        ..Placement::cpu()
    };
    Qwen4::load_on(&dir.join(tiny::FILES[0]), Some(&dir.join(tiny::FILES[1])), &placement).unwrap()
}

/// An image of made-up embeddings, `name` its identity.
fn image(name: &str, rows: usize, cols: usize) -> Arc<EncodedImage> {
    let embeds = Tensor::from_vec(
        tiny::values(name, rows * cols * tiny::D),
        (rows * cols, tiny::D),
        &Device::Cpu,
    )
    .unwrap();
    let mut hash = [0; 32];
    hash[..name.len()].copy_from_slice(name.as_bytes());
    Arc::new(EncodedImage::new(hash, (rows, cols), embeds).unwrap())
}

/// Text, the image and text after it.
fn prompt(image: &Arc<EncodedImage>) -> (Vec<u32>, Vec<ImageSpan>) {
    let mut ids: Vec<u32> = "look at this:".bytes().map(u32::from).collect();
    let start = ids.len();
    ids.extend(std::iter::repeat_n(IMAGE, image.tokens()));
    ids.extend("what is it?".bytes().map(u32::from));
    let span = ImageSpan {
        start,
        image: Arc::clone(image),
    };
    (ids, vec![span])
}

fn answer(model: &Qwen4, context: &mut Context, drafts: usize) -> Vec<u32> {
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    let mut out = Vec::new();
    while out.len() < 12 {
        out.extend(context.step(model, &greedy, drafts).unwrap());
    }
    out.truncate(12);
    out
}

#[test]
fn a_prompt_with_an_image_answers_the_same_however_it_gets_in() {
    let dir = scratch("in");
    let mut model = model(&dir);
    let (ids, images) = prompt(&image("a", 5, 7));
    let mut whole = model.context(128, 0).unwrap();
    whole.prefill_images(&model, &ids, &images).unwrap();
    let want = answer(&model, &mut whole, 0);
    let (text, none) = (prompt(&image("b", 5, 7)).0, []);
    assert_eq!(text, ids, "the tokens say nothing of which image it is");
    assert!(
        whole.prefill_images(&model, &text, &none).is_err(),
        "nor that one is there"
    );

    // in pieces that begin and end inside the image, then with drafts stepped back from
    for (chunk, drafts) in [(9, 0), (13, 3), (1, 2)] {
        model.prefill_chunk = chunk;
        let mut pieces = model.context(128, 0).unwrap();
        pieces.prefill_images(&model, &ids, &images).unwrap();
        assert_eq!(
            answer(&model, &mut pieces, drafts),
            want,
            "pieces of {chunk}, {drafts} drafts"
        );
    }

    // queued beside a conversation that decodes, after tokens and a pending one of its own
    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    model.prefill_chunk = 10;
    let (mut queued, mut other) = (model.context(128, 0).unwrap(), model.context(128, 0).unwrap());
    other.prefill(&model, &ids[..5]).unwrap();
    queued.queue_images(&ids, &images).unwrap();
    while queued.queued() > 0 {
        Context::step_many(&model, &mut [(&mut other, &greedy, 2), (&mut queued, &greedy, 2)]).unwrap();
    }
    assert_eq!(answer(&model, &mut queued, 2), want);

    // a second turn with an image of its own, after a token decided and not run
    let mut turn = model.context(256, 0).unwrap();
    turn.prefill_images(&model, &ids, &images).unwrap();
    let said = turn.step(&model, &greedy, 0).unwrap();
    let (more, next) = prompt(&image("c", 3, 2));
    turn.queue_images(&more, &next).unwrap();
    let got = {
        while turn.queued() > 0 {
            turn.step(&model, &greedy, 0).unwrap();
        }
        answer(&model, &mut turn, 2)
    };
    let mut at_once = model.context(256, 0).unwrap();
    let all = [ids.clone(), said, more].concat();
    let second = ImageSpan {
        start: ids.len() + 1 + next[0].start,
        image: Arc::clone(&next[0].image),
    };
    at_once
        .prefill_images(&model, &all, &[images[0].clone(), second.clone()])
        .unwrap();
    assert_eq!(answer(&model, &mut at_once, 0), got);
    assert_eq!(turn.images(), at_once.images());
    assert_eq!(turn.images()[1].start, second.start);
}

#[test]
fn an_image_is_never_another_of_its_size() {
    let dir = scratch("which");
    let model = model(&dir);
    let (ids, of_a) = prompt(&image("a", 5, 7));
    let (_, of_b) = prompt(&image("b", 5, 7));
    let start = of_a[0].start;
    let run = |images: &[ImageSpan]| {
        let mut c = model.context(128, 0).unwrap();
        c.prefill_images(&model, &ids, images).unwrap();
        c
    };
    let (mut a, mut b) = (run(&of_a), run(&of_b));
    assert_eq!(a.tokens(), b.tokens());
    assert_eq!(a.common(&ids, &of_a), ids.len());
    assert_eq!(a.common(&ids, &of_b), start);
    assert_eq!(a.common(&ids[..start + 4], &[]), start, "no part of an image");

    // parked, a context lends its caches to its own snapshot and not to the other image's, whatever caches they are in
    let parked = a.park(&model, None).unwrap();
    assert_eq!(
        (parked.common(&ids, &of_a), parked.common(&ids, &of_b)),
        (ids.len(), start)
    );
    assert!(a
        .snapshot()
        .unwrap()
        .park(&model, Some(&parked))
        .unwrap()
        .shares_caches(&parked));
    let (root, snapshot) = (model.context(128, 0).unwrap(), a.snapshot().unwrap());
    let mut first = root.snapshot().unwrap();
    first.prefill_images(&model, &ids, &of_a).unwrap();
    let first = first.park(&model, None).unwrap();
    let mut second = root.snapshot().unwrap();
    second.prefill_images(&model, &ids, &of_b).unwrap();
    assert!(!second.park(&model, Some(&first)).unwrap().shares_caches(&first));

    // and each answers for its own image, on from a snapshot, parked and resumed, or as it stands
    let (says_a, says_b) = (answer(&model, &mut a, 2), answer(&model, &mut b, 2));
    assert_ne!(says_a, says_b);
    let mut resumed = parked.resume(&model, &second).unwrap();
    assert_eq!(answer(&model, &mut resumed, 2), says_a);
    let mut again = snapshot;
    assert_eq!(answer(&model, &mut again, 0), says_a);
}

#[test]
fn a_prompt_dropped_inside_an_image_goes_no_further() {
    let dir = scratch("dropped");
    let mut model = model(&dir);
    model.prefill_chunk = 16;
    let (ids, images) = prompt(&image("a", 5, 7));
    let mut c = model.context(128, 0).unwrap();
    let step = |c: &mut Context| c.step(&model, &SampleOptions::default(), 2);
    c.queue_images(&ids, &images).unwrap();
    assert!(step(&mut c).unwrap().is_empty());
    c.drop_queued();
    assert!(c.inside_image());
    assert!(c.common(&ids, &images) < c.tokens().len(), "no prompt goes on from it");
    for refused in [
        c.queue(&[1]).unwrap_err(),
        c.logits(&model).unwrap_err(),
        step(&mut c).unwrap_err(),
    ] {
        assert!(refused.to_string().contains("inside an image"), "{refused}");
    }

    // and a prompt whose images do not match its tokens does not begin
    let mut c = model.context(128, 0).unwrap();
    assert!(c.queue(&ids).is_err(), "image tokens with no image");
    assert!(c.queue_images(&ids[..20], &images).is_err(), "an image cut off");
    assert_eq!((c.queued(), c.tokens().len()), (0, 0));
}

/// `ml/qwen4.js`, whose call with a `stop_after` ends at that step, as a caller that goes away does. With `beside` another
/// conversation runs with the call, whose later piece has an object that only looks like an image; with `wrote`, tokens
/// the model is made to write before `next` is asked in the same conversation, and alone; with `thought_end`, the token
/// that ends the thought its reply begins in, and with `seeds` too, a call for each of them, all in the same steps, with the
/// tokens of each that were chosen by themselves.
const SCRIPT: &str = r#"
return Object.assign({}, M, {
    start: undefined,
    step: undefined,
    generate(model, messages, opts, onToken) {
        const say = value => ({text: JSON.stringify(value), finish: "stop", usage: {cached: 0}})
        if (opts.beside) {
            const first = M.start(model, messages, opts, () => true)
            const second = M.start(model, opts.beside, Object.assign({}, opts, {cache: "beside"}), () => true)
            // the script's own hold on the contexts, which the collector would let go at some later time
            const contexts = [first.ctx, second.ctx]
            second.images = [{start: second.marks[0].end, image: {tokens: 4, rows: 2, cols: 2}}]
            let got = []
            while (!got[0]) got = M.step(model, [first, second]).map((r, i) => r || got[i])
            return say({first: got[0].text, second: got[1], running: model.slots.filter(s => s.running).length,
                held: contexts.filter(ctx => ctx.max_len > 0).length})
        }
        if (opts.wrote) {
            const job = M.start(model, messages, {cache: "w", max_tokens: 64}, () => true)
            while (job.prompting) M.step(model, [job])
            for (const id of opts.wrote) { job.ctx.logits(); job.ctx.accept(id) }
            model.slots[job.slot].running = false
            model.slots[job.slot].key = "w"
            model.conversations.set("w", {key: "w", live: job.ctx, base: job.base, slot: job.slot, parked: null, used: 0})
            const next = Object.assign({}, opts, {cache: "w", wrote: null})
            const went_on = M.generate(model, opts.next, next, () => true)
            const alone = M.generate(model, opts.next, Object.assign({}, next, {cache: null}), () => true)
            return say({went_on: went_on.text, cached: went_on.usage.cached, alone: alone.text})
        }
        // a thought that the prompt opens and this token ends, as the tiny vocabulary has no think tokens
        if (opts.thought_end) Object.assign(model, {think_open: 256, think_close: opts.thought_end})
        if (opts.seeds) {
            const jobs = opts.seeds.map(seed => M.start(model, messages, Object.assign({}, opts, {seed}), () => true))
            const alone = jobs.map(() => 0)
            jobs.forEach((job, i) => {
                const logits = job.ctx.logits
                job.ctx.logits = function () {
                    alone[i]++
                    return logits.call(this)
                }
            })
            const got = jobs.map(() => null)
            while (got.includes(null)) M.step(model, jobs).forEach((r, i) => (got[i] = got[i] || r))
            return say(got.map((r, i) => Object.assign({alone: alone[i]}, r)))
        }
        let steps = 0
        const stop = opts.stop_after
        const job = M.start(model, messages, opts, t => (stop && steps >= stop ? false : onToken(t)))
        for (;;) {
            const [result] = M.step(model, [job])
            steps++
            if (result && result.error) throw new Error(result.error)
            if (result) return result
        }
    }
})
})()"#;

fn session(dir: &Path) -> (Engine, Session) {
    session_of(dir, 1)
}

fn session_of(dir: &Path, contexts: usize) -> (Engine, Session) {
    let ml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let source = std::fs::read_to_string(ml_dir.join("qwen4.js")).unwrap();
    let (header, body) = source.split_once("\n;(() => {").unwrap();
    let script = dir.join("images.js");
    std::fs::write(
        &script,
        format!("{header}\n;(() => {{\nconst M = (() => {{{body}{SCRIPT}"),
    )
    .unwrap();
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            device: common::tiny_device(),
            heap_floor_mb: 64,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let spec = ModelSpec {
        id: "tiny-qwen4".to_string(),
        mode: Mode::Chat,
        script,
        script_sha256: None,
        settings: json!({"max_tokens": 4096, "contexts": contexts, "prefill_chunk": 64, "temperature": 0,
            "presence_penalty": 0, "engram_cache_mb": 0}),
        dir: dir.to_path_buf(),
        files: [tiny::FILES[0], tiny::FILES[1], tiny::TOWER].map(String::from).to_vec(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 1 << 20,
            working_bytes: 256 << 20,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![ml_dir],
    };
    let session = engine.open(&spec, "test", json!({})).expect("open");
    (engine, session)
}

/// A reply's text, the tokens it took from what was kept, and its result; or why it was refused. A part of `messages`
/// that is a picture ([`picture`]) goes as its file.
fn try_ask(session: &Session, messages: &Value, options: Value) -> Result<(String, u64, Value), String> {
    let mut options = options;
    options["max_tokens"] = json!(12);
    let (mut messages, mut images) = (messages.clone(), Vec::new());
    for part in messages.as_array_mut().unwrap().iter_mut().flat_map(|m| {
        let parts = m["content"].as_array_mut();
        parts.into_iter().flatten()
    }) {
        if let Some([seed, rows, cols]) = part["picture"]
            .as_array()
            .map(|p| [0, 1, 2].map(|i| p[i].as_u64().unwrap() as usize))
        {
            *part = moqui_ml_proto::image::part(images.len());
            images.push(tiny::png(seed as u8, rows, cols));
        }
    }
    for event in session.send(Request::Generate {
        messages,
        options,
        images,
    }) {
        if let Event::Done(done) = event {
            return match done {
                Ok(Response::Generated { result, .. }) => {
                    let text = result["text"].as_str().unwrap().to_string();
                    Ok((text, result["usage"]["cached"].as_u64().unwrap(), result))
                }
                other => Err(format!("{other:?}")),
            };
        }
    }
    panic!("no reply")
}

fn ask(session: &Session, messages: &Value, options: Value) -> (String, u64, Value) {
    try_ask(session, messages, options).unwrap()
}

fn picture(name: &str, rows: usize, cols: usize) -> Value {
    json!({"picture": [name.as_bytes()[0], rows, cols]})
}

#[test]
fn a_conversation_goes_on_only_with_its_own_images() {
    let dir = scratch("turns");
    let (_engine, session) = session(&dir);
    let about =
        |name: &str| json!({"role": "user", "content": [{"type": "text", "text": "this "}, picture(name, 8, 10)]});
    let alone = |messages: &Value| ask(&session, messages, json!({})).0;
    let (first, of_b) = (json!([about("a")]), json!([about("b")]));
    let (said, none, result) = ask(&session, &first, json!({"cache": "k"}));
    assert_eq!(none, 0);
    assert!(
        result["usage"]["input"].as_u64().unwrap() > 80,
        "its image's tokens: {result}"
    );
    assert_eq!(said, alone(&first));
    assert_ne!(said, alone(&of_b), "another picture of the size, another reply");

    // the next turn goes on past the image, also where its own words name one
    let turn = |messages: &Value, said: &str| {
        let mut next = messages.as_array().unwrap().clone();
        next.push(json!({"role": "assistant", "content": said}));
        next.push(json!({"role": "user", "content": [picture("c", 3, 4), {"type": "text", "text": "and this?"}]}));
        Value::Array(next)
    };
    let second = turn(&first, "an <|image_pad|> of it");
    let (text, kept, _) = ask(&session, &second, json!({"cache": "k"}));
    assert!(kept > 80, "{kept}");
    assert_eq!(text, alone(&second));

    // the same key with another picture in the first's place: nothing from the picture on
    let other = turn(&of_b, "an <|image_pad|> of it");
    let (text, kept, _) = ask(&session, &other, json!({"cache": "k"}));
    assert_eq!(kept, 0);
    assert_eq!(text, alone(&other));
    // parked for another conversation and come back to
    ask(&session, &first, json!({"cache": "l"}));
    let third = turn(&other, &text);
    let (text, kept, result) = ask(&session, &third, json!({"cache": "k"}));
    assert!(kept > 160 && result["timings"]["resume_ms"].is_number(), "{result}");
    assert_eq!(text, alone(&third));

    // stopped inside its picture a call keeps nothing of it, and the next is right
    let large = json!([{"role": "user", "content": [picture("d", 20, 20)]}]);
    let (_, _, stopped) = ask(&session, &large, json!({"cache": "m", "stop_after": 3}));
    assert_eq!(
        (&stopped["finish"], &stopped["usage"]["output"]),
        (&json!("stop"), &json!(0))
    );
    let (text, kept, _) = ask(&session, &large, json!({"cache": "m"}));
    assert_eq!((text, kept), (alone(&large), 0));
}

#[test]
fn an_opening_is_shared_with_its_images_or_not_at_all() {
    let dir = scratch("opening");
    let (_engine, session) = session(&dir);
    let opening = |name: &str, question: &str| {
        json!([{"role": "system", "content": [{"type": "text", "text": "our plan: "}, picture(name, 30, 40)]},
            {"role": "user", "content": question}])
    };
    let mine = |cache: &str| json!({"cache": cache, "cache_prefix": "ann"});
    ask(&session, &opening("a", "one"), mine("1"));
    let (text, shared, _) = ask(&session, &opening("a", "two"), mine("2"));
    assert!(shared > 1200, "{shared}");
    assert_eq!(text, ask(&session, &opening("a", "two"), json!({})).0);
    let (text, shared, _) = ask(&session, &opening("b", "two"), mine("3"));
    assert_eq!(shared, 0);
    assert_eq!(text, ask(&session, &opening("b", "two"), json!({})).0);
}

/// An image that is none, or none the request has, refuses its own request, saying which it is; the next goes on.
#[test]
fn a_bad_image_refuses_its_request_alone() {
    let dir = scratch("bad");
    let (_engine, session) = session(&dir);
    let info = session.call(Request::Info).unwrap();
    assert!(
        matches!(&info, Response::Info(info) if info["vision"].is_string()),
        "{info:?}"
    );
    let good = json!([{"role": "user", "content": [picture("a", 4, 4)]}]);
    let said = ask(&session, &good, json!({"cache": "k"})).0;
    let send = |images: Vec<Vec<u8>>| {
        let content: Vec<Value> = (0..2).map(moqui_ml_proto::image::part).collect();
        let events = session.send(Request::Generate {
            messages: json!([{"role": "user", "content": content}]),
            options: json!({"max_tokens": 4}),
            images,
        });
        match events.last() {
            Some(Event::Done(Err(error))) => error.to_string(),
            other => panic!("{other:?}"),
        }
    };
    let refused = |error: String| moqui_ml_proto::image::refusal(&error).map(str::to_string);
    let not = refused(send(vec![tiny::png(1, 2, 2), b"GIF89a, they said".to_vec()])).unwrap();
    assert!(not.starts_with("image 2: "), "{not}");
    let huge = {
        // a PNG's header of 60,000 by 60,000 pixels and nothing after it
        let mut png = tiny::png(1, 1, 1);
        png[16..24].copy_from_slice(&[0, 0, 0xea, 0x60, 0, 0, 0xea, 0x60]);
        png
    };
    assert!(refused(send(vec![huge, tiny::png(1, 2, 2)]))
        .unwrap()
        .starts_with("image 1: "));
    let missing = refused(send(vec![tiny::png(1, 2, 2)])).unwrap();
    assert!(missing.contains("none of the request's 1 images"), "{missing}");
    assert_eq!(ask(&session, &good, json!({})).0, said);
}

/// A caller's JSON is no image whatever its shape, in the messages or the options; only its own request is refused.
#[test]
fn json_that_looks_like_an_image_is_none() {
    let dir = scratch("shape");
    let (_engine, session) = session(&dir);
    let look = json!({"tokens": 4, "rows": 2, "cols": 2, "hash": "00".repeat(32)});
    let send = |content: Value, options: Value| {
        let events = session.send(Request::Generate {
            messages: json!([{"role": "user", "content": content}]),
            options,
            images: Vec::new(),
        });
        match events.last() {
            Some(Event::Done(Err(error))) => error.to_string(),
            other => panic!("{other:?}"),
        }
    };
    for (content, options) in [
        (json!([{"type": "image", "image": look}]), json!({})),
        (json!([{"type": "image", "image": 0}]), json!({"images": [look]})),
        (
            json!([{"type": "image", "image": 0}]),
            json!({"images": [[137, 80, 78, 71]]}),
        ),
        (json!([{"type": "text", "text": "x", "image": look}]), json!({})),
        (json!([{"type": "image"}]), json!({})),
    ] {
        let error = send(content, options);
        assert!(moqui_ml_proto::image::refusal(&error).is_some(), "{error}");
    }
}

/// A call whose prompt's later piece cannot be queued ends with its error, and the call beside it goes on as alone.
#[test]
fn a_call_that_fails_in_its_prompt_fails_alone() {
    let dir = scratch("alone");
    let (_engine, session) = session_of(&dir, 2);
    let messages = json!([{"role": "user", "content": "a question of some length"}]);
    let alone = ask(&session, &messages, json!({})).0;
    let beside = json!([{"role": "user", "content": "another"}]);
    let got = ask(&session, &messages, json!({"beside": beside})).0;
    let got: Value = serde_json::from_str(&got).unwrap();
    assert_eq!((&got["first"], &got["running"]), (&json!(alone), &json!(0)));
    assert!(got["second"]["error"].as_str().unwrap().contains("Qwen4Image"), "{got}");
    // a call that is over holds no context, whose memory on a GPU the script's collector does not see
    assert_eq!(got["held"], 0, "{got}");
    assert_eq!(ask(&session, &messages, json!({})).0, alone);
}

/// A prompt of more tokens than a JavaScript array's first 65,536 slots is queued whole (and stopped, as it would run for
/// long).
#[test]
fn a_prompt_past_65536_tokens_is_queued() {
    let dir = scratch("long");
    let engine = shared_engine();
    let mut spec = shared_spec(&dir, 1);
    spec.settings["max_tokens"] = json!(80_000);
    let session = engine.open(&spec, "test", json!({})).unwrap();
    let pending = session.send(Request::Generate {
        messages: json!([{"role": "user", "content": "a".repeat(70_000)}]),
        options: json!({"max_tokens": 1}),
        images: Vec::new(),
    });
    std::thread::sleep(std::time::Duration::from_millis(500));
    pending.stop();
    match pending.wait() {
        Ok(Response::Generated { result, .. }) => {
            assert_eq!(result["finish"], "stop", "{result}");
            assert!(result["usage"]["input"].as_u64().unwrap() > 70_000, "{result}");
        }
        other => panic!("{other:?}"),
    }
}

/// `held` says what the model's replies slowed to since layers went to RAM: the speed of a reply that ran alone with the
/// fewest there, and of one since; nothing while only one of them is known. `info` answers it after each reply, with as
/// many layers there as `AT` says.
const RATES: &str = r#"(() => {
const M = ec.ml.require("qwen4.js")
const AT = [1, 1, 3, 3, 1]
return Object.assign({}, M, {
    load(weights, conf) {
        const model = M.load(weights, conf)
        const q = model.q
        model.at = 0
        model.q = {mtp: q.mtp, image_token: q.image_token, plan: q.plan, step: (c, o) => q.step(c, o),
            make_room: () => 0, held: () => ({gpus: [], aside: {layers: AT[model.at], of: 4}})}
        return model
    },
    info(model) {
        const run = jobs => { while (M.step(model, jobs).some(r => !r)) {} }
        const ask = text => M.start(model, [{role: "user", content: text}], {max_tokens: 40}, () => true)
        const out = []
        for (model.at = 0; model.at < AT.length; model.at++) {
            if (model.at === 2) M.make_room(model, "cuda:0", 1)
            else run([ask("a question")])
            out.push(M.held(model).aside)
            if (model.at === 3) { model.rates.now = null; run([ask("one"), ask("another")]); out.push(M.held(model).aside) }
        }
        return {asides: out}
    }
})
})()"#;

#[test]
fn held_says_what_layers_in_ram_cost() {
    let dir = scratch("rates");
    let mut spec = shared_spec(&dir, 2);
    spec.script = dir.join("rates.js");
    std::fs::write(&spec.script, RATES).unwrap();
    let engine = shared_engine();
    let session = engine.open(&spec, "test", json!({})).unwrap();
    let Ok(Response::Info(info)) = session.call(Request::Info) else {
        panic!("{:?}", session.call(Request::Info))
    };
    let asides = info["asides"].as_array().unwrap();
    let rates = |n: usize| (asides[n]["rate"].is_number(), asides[n]["rate_before"].is_number());
    let got: Vec<_> = (0..asides.len()).map(rates).collect();
    let (no, both) = ((false, false), (true, true));
    // as loaded, twice; moved and no reply since; a reply since; two at once, which say nothing; back
    assert_eq!(got, [no, no, no, both, no, no], "{info}");
}

/// An image token the model wrote as its reply's last is not the next prompt's image, which is read whole.
#[test]
fn a_written_image_token_is_no_image() {
    let dir = scratch("wrote");
    let (_engine, session) = session(&dir);
    let first = json!({"role": "user", "content": "draw"});
    for grid in [(1, 1), (2, 3)] {
        // the assistant's image after the vision start it wrote
        let mut images = Vec::new();
        let next = json!([first, {"role": "assistant", "content": [moqui_ml_proto::image::part(0)]}, {"role": "user", "content": "and?"}]);
        images.push(tiny::png(1, grid.0, grid.1));
        let request = Request::Generate {
            messages: json!([first]),
            options: json!({"wrote": [259, tiny::IMAGE], "next": next, "max_tokens": 12}),
            images,
        };
        let Some(Event::Done(Ok(Response::Generated { result, .. }))) = session.send(request).last() else {
            panic!("{grid:?}: no reply")
        };
        let got: Value = serde_json::from_str(result["text"].as_str().unwrap()).unwrap();
        assert_eq!(got["went_on"], got["alone"], "{grid:?}");
        assert!(got["cached"].as_u64().unwrap() > 0, "{got}");
    }
}

/// A reply that begins in a thought is held to its schema from the token after the thought's end on. (That the thought is
/// taken without drafts, which could go past its end, is not shown: the tiny model's are hardly ever kept.)
#[test]
fn a_schema_holds_from_the_thoughts_end() {
    let dir = scratch("thought");
    let (_engine, session) = session(&dir);
    let messages = json!([{"role": "user", "content": "classify"}]);
    // the tiny model writes the token by chance
    let mut ended = 0;
    for seed in 0..60 {
        let request = Request::Generate {
            messages: messages.clone(),
            options: json!({"thought_end": u32::from(b'A'), "seed": seed, "temperature": 1.5, "max_tokens": 600,
                "schema": {"enum": ["spam", "ham"]}}),
            images: Vec::new(),
        };
        let Some(Event::Done(Ok(Response::Generated { result, .. }))) = session.send(request).last() else {
            panic!("no reply")
        };
        let text = result["text"].as_str().unwrap();
        let Some((_, after)) = text.split_once('A') else {
            continue;
        };
        assert!(["\"spam\"", "\"ham\""].contains(&after.trim_start()), "{text:?}");
        assert_eq!(result["finish"], "stop", "{result}");
        ended += 1;
        if ended == 3 {
            return;
        }
    }
    panic!("{ended} thoughts ended");
}

/// Calls held to a schema think in the same steps, none of it drafted, and each one's reply is held to the schema by itself
/// from its own thought's end on.
#[test]
fn schemas_replies_think_together() {
    let dir = scratch("thoughts");
    let (_engine, session) = session_of(&dir, 3);
    let mut ended = 0;
    for round in 0..20 {
        let options = json!({"thought_end": u32::from(b'A'), "seeds": [round * 3, round * 3 + 1, round * 3 + 2],
            "temperature": 1.5, "max_tokens": 600, "mtp_drafts": 2, "schema": {"enum": ["spam", "ham"]}});
        let request = Request::Generate {
            messages: json!([{"role": "user", "content": "classify"}]),
            options,
            images: Vec::new(),
        };
        let Some(Event::Done(Ok(Response::Generated { result, .. }))) = session.send(request).last() else {
            panic!("no reply")
        };
        let replies: Vec<Value> = serde_json::from_str(result["text"].as_str().unwrap()).unwrap();
        assert_eq!(replies.len(), 3);
        for reply in replies {
            let count = |field: &str| reply["usage"][field].as_u64().unwrap();
            // the thought's tokens came from the shared step, the schema's each from its own mask
            assert_eq!(reply["alone"], count("output") - count("reasoning"), "{reply}");
            assert_eq!(reply["mtp"]["drafted"], 0, "{reply}");
            let text = reply["text"].as_str().unwrap();
            if let Some((_, after)) = text.split_once('A') {
                assert!(["\"spam\"", "\"ham\""].contains(&after.trim_start()), "{text:?}");
                assert_eq!(reply["finish"], "stop", "{reply}");
                ended += 1;
            }
        }
        if ended >= 3 {
            return;
        }
    }
    panic!("{ended} thoughts ended");
}

/// The text of an assistant's parts has no media token, as its text alone has none.
#[test]
fn an_assistants_parts_hold_no_media_token() {
    let dir = scratch("parts");
    let (_engine, session) = session(&dir);
    let said = |content: Value| {
        let messages = json!([{"role": "user", "content": "a"}, {"role": "assistant", "content": content},
            {"role": "user", "content": "b"}]);
        ask(&session, &messages, json!({})).0
    };
    let text = "the <|image_pad|> token";
    assert_eq!(said(json!([{"type": "text", "text": text}])), said(json!(text)));
}

/// The catalog's own script with its model shared, as the engine runs it for several callers.
fn shared_spec(dir: &Path, contexts: usize) -> ModelSpec {
    let ml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    ModelSpec {
        id: "tiny-qwen4".to_string(),
        mode: Mode::Chat,
        script: ml_dir.join("qwen4.js"),
        script_sha256: None,
        settings: json!({"max_tokens": 4096, "contexts": contexts, "batches": true, "prefill_chunk": 64, "temperature": 0,
            "presence_penalty": 0, "engram_cache_mb": 0}),
        dir: dir.to_path_buf(),
        files: [tiny::FILES[0], tiny::FILES[1], tiny::TOWER].map(String::from).to_vec(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 1 << 20,
            working_bytes: 256 << 20,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![ml_dir],
    }
}

fn shared_engine() -> Engine {
    Engine::new(
        EngineConfig {
            max_concurrent: 1,
            device: common::tiny_device(),
            heap_floor_mb: 64,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    )
}

fn seeing(images: Vec<Vec<u8>>, options: Value) -> Request {
    let content: Vec<Value> = (0..images.len()).map(moqui_ml_proto::image::part).collect();
    Request::Generate {
        messages: json!([{"role": "user", "content": content}]),
        options,
        images,
    }
}

fn text_of(session: &Session) -> Result<Response, moqui_ml::session::SessionError> {
    session.call(Request::Generate {
        messages: json!([{"role": "user", "content": "hello"}]),
        options: json!({"max_tokens": 4}),
        images: Vec::new(),
    })
}

/// A context lent to a conversation is no call's until it is given back, and one is always kept for the calls.
#[test]
fn a_model_keeps_a_context_for_its_calls() {
    let dir = scratch("lend");
    let js = common::js::runtime_of(&dir, moqui_ml::tensor::Device::Cpu, 512);
    let files = json!({tiny::FILES[0]: dir.join(tiny::FILES[0]), tiny::FILES[1]: dir.join(tiny::FILES[1])});
    let said = js.json(&format!(
        "const Q = ec.ml.require('qwen4.js');
         const model = Q.load({{files: {files}}}, {{device: 'cpu', max_tokens: 512, contexts: 3, engram_cache_mb: 0}});
         const running = () => model.slots.filter((slot) => slot.running).length;
         const [one, two] = [Q.lend(model), Q.lend(model)];
         const out = [running()];
         try {{ Q.lend(model) }} catch (e) {{ out.push(e.message) }}
         two.back(); two.back(); out.push(running());
         const again = Q.lend(model); out.push(running(), again.ctx.length);
         one.back(); again.back(); out.push(running());
         return out"
    ));
    let refused = "request refused: the model holds 2 other conversations, as many as it can beside its chats";
    assert_eq!(said, json!([2, refused, 1, 2, 0, 0]));
}

/// While a caller's images are read and encoded the others' tokens go on, and a stop reaches it between them.
#[test]
fn many_images_hold_no_one_up_and_stop_when_asked() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let dir = scratch("turns");
    let engine = shared_engine();
    let spec = shared_spec(&dir, 2);
    let a = engine.open(&spec, "a", json!({})).unwrap();
    let b = engine.open(&spec, "b", json!({})).unwrap();
    let (tokens, over) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let long = Request::Generate {
                messages: json!([{"role": "user", "content": "hello"}]),
                options: json!({"max_tokens": 3000, "mtp_drafts": 0}),
                images: Vec::new(),
            };
            for event in a.send(long) {
                tokens.fetch_add(usize::from(matches!(event, Event::Chunk(_))), SeqCst);
                if over.load(SeqCst) == 1 {
                    a.ask_stop();
                }
            }
        });
        while tokens.load(SeqCst) == 0 {
            std::thread::yield_now();
        }
        // each a turn of reading and one at least of encoding: the other has a token at each
        let images: Vec<Vec<u8>> = (1..=8).map(|seed| tiny::png(seed, 3, 4)).collect();
        let before = tokens.load(SeqCst);
        let got = b.call(seeing(images, json!({"max_tokens": 1})));
        let between = tokens.load(SeqCst) - before;
        assert!(got.is_ok(), "{got:?}");
        // 16 turns at the least; its events are read on a thread of their own, so a few may not be counted yet
        assert!(between >= 6, "{between} tokens of the other's while 8 images were seen");
        // stopped at its first images: it ends with most of them not looked at
        let images: Vec<Vec<u8>> = (10..90).map(|seed| tiny::png(seed, 20, 30)).collect();
        let pending = b.send(seeing(images, json!({"max_tokens": 1})));
        b.ask_stop();
        match pending.wait() {
            Ok(Response::Generated { result, .. }) => {
                assert_eq!(
                    (&result["finish"], &result["usage"]["input"]),
                    (&json!("stop"), &json!(0))
                );
            }
            // stopped before it started
            other => assert!(format!("{other:?}").contains("stopped"), "{other:?}"),
        }
        over.store(1, SeqCst);
    });
}

/// More images than a tower on the CPU has time for are refused as the call starts to see them, not when its time is over.
#[test]
fn images_past_a_calls_time_are_refused_at_once() {
    if common::tiny_device() != moqui_ml::device::DeviceKind::Cpu {
        // a GPU's tower has the time for these
        return;
    }
    let dir = scratch("time");
    let engine = shared_engine();
    let session = engine.open(&shared_spec(&dir, 1), "a", json!({})).unwrap();
    // by the pace of a real tower, some 30 s for these four
    let images: Vec<Vec<u8>> = (1..=4).map(|seed| tiny::png(seed, 30, 30)).collect();
    let pending = session.send_within(
        seeing(images, json!({"max_tokens": 1})),
        std::time::Duration::from_secs(9),
    );
    let error = pending.wait().unwrap_err().to_string();
    let why = moqui_ml_proto::image::refusal(&error).unwrap_or_else(|| panic!("{error}"));
    assert!(
        why.contains("4 images take about") && why.contains("fewer or smaller"),
        "{why}"
    );
    text_of(&session).unwrap();
}

/// A tower that is not the catalog's, or cannot be read, is left out: text loads, and an image is refused.
#[test]
fn a_damaged_tower_leaves_the_model_to_text() {
    let dir = scratch("damaged");
    for damage in [Some("00".repeat(32)), None] {
        let mut spec = shared_spec(&dir, 1);
        match damage {
            Some(sha256) => spec.file_sha256 = vec![(tiny::TOWER.to_string(), sha256)],
            None => std::fs::write(dir.join(tiny::TOWER), b"GGUF and no more").unwrap(),
        }
        let engine = shared_engine();
        let session = engine.open(&spec, "a", json!({})).expect("text loads");
        text_of(&session).unwrap();
        let Response::Info(info) = session.call(Request::Info).unwrap() else {
            panic!("info")
        };
        assert!(
            info["vision"].is_null() && !info["plan"].as_str().unwrap().contains("vision"),
            "{info}"
        );
        let refused = session.call(seeing(vec![tiny::png(1, 2, 2)], json!({}))).unwrap_err();
        assert!(refused.to_string().contains("no vision tower"), "{refused}");
    }
}

/// A tower that comes while the model is loaded: the next session of the model with it is not the loaded one.
#[test]
fn a_tower_that_comes_later_is_used() {
    let dir = scratch("later");
    let engine = shared_engine();
    let mut blind = shared_spec(&dir, 1);
    blind.files.pop();
    text_of(&engine.open(&blind, "a", json!({})).unwrap()).unwrap();
    let session = engine.open(&shared_spec(&dir, 1), "a", json!({})).unwrap();
    session
        .call(seeing(vec![tiny::png(1, 2, 2)], json!({"max_tokens": 1})))
        .unwrap();
}

/// Calls of one conversation's key at once, or of the namespace of callers who name none: each ends well, a place is
/// always free again after, and a conversation of the namespace goes on from its own words alone.
#[test]
fn calls_of_one_key_at_once_take_no_place_of_each_other() {
    let dir = scratch("overlap");
    let engine = shared_engine();
    let spec = shared_spec(&dir, 2);
    let sessions = [(); 2].map(|()| engine.open(&spec, "a", json!({})).unwrap());
    let ask = |session: &Session, messages: &Value, whole: bool| {
        let request = Request::Generate {
            messages: messages.clone(),
            options: json!({"max_tokens": 6, "cache": "one", "cache_whole": whole}),
            images: Vec::new(),
        };
        match session.call(request) {
            Ok(Response::Generated { result, .. }) => result,
            other => panic!("{other:?}"),
        }
    };
    let user = |text: &str| json!([{"role": "user", "content": text}]);
    for whole in [false, true] {
        for round in 0..6 {
            std::thread::scope(|scope| {
                for (i, session) in sessions.iter().enumerate() {
                    scope.spawn(move || {
                        ask(
                            session,
                            &user(&format!("question {i} of round {round} {}", "x".repeat(40 * i))),
                            whole,
                        )
                    });
                }
            });
        }
        // both places are free for two calls at once, whatever the rounds left
        std::thread::scope(|scope| {
            for session in &sessions {
                scope.spawn(move || ask(session, &user("and after"), whole));
            }
        });
    }
    // two conversations of callers who name none, turn about: each turn goes on from its own
    let mut talks = [user("the first talk"), user("another one")];
    for turn in 0..3 {
        for talk in &mut talks {
            let said = ask(&sessions[0], talk, true);
            assert!(
                turn == 0 || said["usage"]["cached"].as_u64().unwrap() > 0,
                "turn {turn}: {said}"
            );
            let talk = talk.as_array_mut().unwrap();
            talk.push(json!({"role": "assistant", "content": said["text"]}));
            talk.push(json!({"role": "user", "content": "go on"}));
        }
    }
}
