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

//! Models making room for each other on GPUs, opened as callers open them: the GPUs pretended by name (each with the
//! bytes free the test sets), the models scripts on the CPU.

use super::*;
use crate::store::scratch::Scratch;

type Free = Arc<Mutex<BTreeMap<String, u64>>>;

/// An engine whose models load on the GPUs `gpus`, in name, each with so much free; a line their scripts log as
/// `<gpu> freed <GiB>` frees more.
fn pretending(gpus: &[(&str, u64)], config: EngineConfig) -> (Engine, Free) {
    let free: BTreeMap<String, u64> = gpus.iter().map(|(name, free)| (name.to_string(), *free)).collect();
    let free = Arc::new(Mutex::new(free));
    let (reads, freed) = (Arc::clone(&free), Arc::clone(&free));
    let hooks = EngineHooks {
        logger: Arc::new(move |_, _, text| {
            if let Some((gpu, gib)) = text.split_once(" freed ") {
                let gib: u64 = gib.parse().expect("a number");
                *freed.lock().expect("free").entry(gpu.to_string()).or_default() += gib * GIB;
            }
        }),
        memory: Arc::new(|_| Memory {
            total_bytes: Some(64 * GIB),
            available_bytes: Some(60 * GIB),
        }),
        device_memory: Arc::new(move |gpu, _| {
            Some(Memory {
                total_bytes: Some(16 * GIB),
                available_bytes: reads.lock().expect("free").get(gpu).copied(),
            })
        }),
    };
    let engine = Engine::new(
        EngineConfig {
            threads: 2,
            stop_grace: Duration::from_millis(100),
            ..config
        },
        hooks,
    );
    *lock_map(&engine.inner.pretend_gpus) = gpus.iter().map(|(name, _)| name.to_string()).collect();
    (engine, free)
}

impl Inner {
    /// `spec` on the GPUs the test pretends, none for a model that places itself.
    pub(in crate::session::engine) fn pretended(&self, spec: &ModelSpec) -> Vec<Candidate> {
        if places_itself(spec) {
            return Vec::new();
        }
        let on = |gpu: &String| Candidate {
            device: Device::Cpu,
            place: Placement {
                small: spec.mode != Mode::Chat,
                ..on_gpu(gpu, spec.need.weights_bytes, spec.need.working_bytes)
            },
            weights_key: format!("{} {gpu}", spec.id),
        };
        lock_map(&self.pretend_gpus).iter().map(on).collect()
    }
}

/// A script's model, 2 GiB of weights and 1 of working memory.
fn scripted(scratch: &Scratch, id: &str, mode: Mode, script: &str) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        mode,
        script: scratch.write(&format!("{id}.js"), script.as_bytes()),
        script_sha256: None,
        settings: serde_json::json!({}),
        dir: scratch.path().to_path_buf(),
        files: Vec::new(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(2 * GIB, GIB),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    }
}

const SMALL: &str = "({load() { return {} }, embed(m, texts) { return texts.map(() => new Float32Array(1)) }})";

/// A large model that steps aside, its load under way on `cuda:0`.
fn loading(id: u64) -> Slot {
    let (mut large, _) = placed(id, "cuda:0", 13 * GIB, 0, MakeRoom::StepAside);
    (large.loading, large.busy) = (true, true);
    large
}

fn open(engine: &Engine, spec: &ModelSpec) -> Session {
    engine.open(spec, &spec.id, serde_json::json!({})).expect("opens")
}

fn open_within(engine: &Engine, spec: &ModelSpec, wait: u64) -> Result<Session, SessionError> {
    let bounds = OpenBounds {
        wait: Some(Duration::from_millis(wait)),
        ..OpenBounds::default()
    };
    engine.open_bounded(spec, &spec.id, serde_json::json!({}), bounds)
}

/// Small models opened while a large one that steps aside loads on their GPU wait for that load, each with its thread
/// held, so no more are in than there are threads; a chat model is refused at once, a small one past its wait is told the
/// GPU is busy, and one that waits as the engine shuts down is told so.
#[test]
fn a_small_model_waits_for_a_large_ones_load() {
    let scratch = Scratch::new("waits-for-load");
    let config = EngineConfig {
        max_concurrent: 3,
        caller_session_share: 3,
        ..EngineConfig::default()
    };
    let (engine, free) = pretending(&[("cuda:0", 14 * GIB)], config);
    engine.inner.lock().slots.push(loading(1000));
    let small: Vec<ModelSpec> = (0..5)
        .map(|n| scripted(&scratch, &format!("small-{n}"), Mode::Embed, SMALL))
        .collect();
    let refused = |open: Result<Session, SessionError>| open.is_err_and(|e| matches!(e.kind, ErrorKind::Admission(_)));
    let started = Instant::now();
    let chat = scripted(&scratch, "chat", Mode::Chat, "({load() { return {} }})");
    assert!(refused(open_within(&engine, &chat, 5000)) && started.elapsed() < Duration::from_secs(2));
    let busy = open_within(&engine, &small[0], 50).expect_err("past its wait");
    assert!(matches!(busy.kind, ErrorKind::Busy(_)) && started.elapsed() >= Duration::from_millis(50));
    std::thread::scope(|scope| {
        let engine = &engine;
        let waiting: Vec<_> = small
            .iter()
            .map(|spec| scope.spawn(move || open_within(engine, spec, 10_000).map(drop)))
            .collect();
        let mut most = 0;
        for _ in 0..40 {
            let st = engine.inner.lock();
            most = most.max(st.busy() + st.reserved);
            drop(st);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(waiting.iter().all(|open| !open.is_finished()), "they wait");
        assert_eq!(most, 3, "two have their threads beside the load's");
        // it ends, with room for them
        free.lock().expect("free").insert("cuda:0".to_string(), 15 * GIB);
        let mut st = engine.inner.lock();
        (st.slots[0].loading, st.slots[0].placed[0].bytes) = (false, GIB);
        drop(st);
        engine.inner.changed.notify_all();
        for open in waiting {
            assert!(open.join().expect("opens").is_ok());
        }
    });
    engine.inner.lock().slots = vec![loading(1001)];
    free.lock().expect("free").insert("cuda:0".to_string(), 14 * GIB);
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| open_within(&engine, &small[0], 10_000).map(drop));
        std::thread::sleep(Duration::from_millis(50));
        engine.shutdown();
        let refused = waiting.join().expect("ends").expect_err("shut down");
        assert!(matches!(refused.kind, ErrorKind::Closed(_)), "{refused}");
    });
}

/// One that waits for a load takes an idle session of its own model that came meanwhile, rather than load another.
#[test]
fn one_that_waited_takes_an_idle_session_of_its_model() {
    let scratch = Scratch::new("waited-idle");
    let (engine, _) = pretending(&[("cuda:0", 14 * GIB)], EngineConfig::default());
    let small = scripted(&scratch, "small", Mode::Embed, SMALL);
    let first = open(&engine, &small);
    engine.inner.lock().slots.push(loading(1000));
    std::thread::scope(|scope| {
        let second = scope.spawn(|| drop(open(&engine, &small)));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!second.is_finished(), "it waits for the load");
        drop(first);
        second.join().expect("opens");
    });
    let st = engine.inner.lock();
    assert_eq!(st.slots.iter().filter(|s| s.model == "small").count(), 1);
}

/// A model that places itself waits for the loads under way on the GPUs, and its plan leaves out what the loaded models'
/// calls take, and a load under way all the same.
#[test]
fn a_model_that_places_itself_leaves_others_their_room() {
    let scratch = Scratch::new("leaves-others");
    let (engine, _) = pretending(&[("cuda:0", 14 * GIB)], EngineConfig::default());
    let mut large = scripted(&scratch, "qwen4", Mode::Chat, "({load() { return {} }})");
    large.settings = serde_json::json!({"places_itself": true});
    let places = [engine.inner.place(&large, any_device())];
    let mut st = engine.inner.lock();
    st.slots.push(slot(1, "asr", Some("cuda:0"), need(2 * GIB, GIB), false));
    st.slots.push(slot(2, "tts", Some("cuda:1"), need(3 * GIB, GIB), true));
    let choice = engine.inner.choose(&st, &large, &places, true);
    assert!(matches!(choice, Choice::Wait), "a load is under way");
    let named = |list: &[(&str, i64)]| -> Vec<(String, i64)> {
        let gib = GIB as i64;
        list.iter().map(|(gpu, n)| (gpu.to_string(), n * gib)).collect()
    };
    assert_eq!(st.others(&[]), named(&[("cuda:0", 1), ("cuda:1", 4)]));
    assert_eq!(st.others(&[0]), named(&[("cuda:0", -3), ("cuda:1", 4)]), "asr unloaded");
    st.slots[1].loading = false;
    let choice = engine.inner.choose(&st, &large, &places, true);
    assert!(matches!(choice, Choice::Load(0, _)));
    let config = crate::ops::qwen4::PlacementConfig {
        others: named(&[("cuda:0", 1), ("cuda:1", -1)]),
        ..Default::default()
    };
    let left = |gpu: &str| config.left_of(gpu, 4 * GIB) / GIB;
    assert_eq!((left("cuda:0"), left("cuda:1"), left("cuda:2")), (3, 5, 4));
}

/// Where too little comes of stepping aside the idle model is unloaded for the load, not left there with the load
/// refused.
#[test]
fn a_model_that_frees_too_little_is_unloaded() {
    let scratch = Scratch::new("frees-too-little");
    let (engine, free) = pretending(&[("cuda:0", 0)], EngineConfig::default());
    let roomy = ROOMY.replace("\"freed\"", "\"cuda:0 freed 1\"");
    let mut large = scripted(&scratch, "qwen4", Mode::Chat, &roomy);
    large.settings = serde_json::json!({"places_itself": true, "batches": true, "make_room": "step-aside"});
    drop(open(&engine, &large));
    let deadline = Instant::now() + Duration::from_secs(10);
    while engine.loaded()[0].idle == 0 {
        assert!(Instant::now() < deadline, "let go");
        std::thread::sleep(Duration::from_millis(2));
    }
    let session = open(&engine, &scripted(&scratch, "small", Mode::Embed, SMALL));
    assert_eq!(
        free.lock().expect("free")["cuda:0"],
        2 * GIB,
        "it was asked, and freed 2 of the 3"
    );
    let loaded: Vec<String> = engine.loaded().into_iter().map(|m| m.id).collect();
    assert_eq!(loaded, ["small"]);
    drop(session);
}

/// A part on its way back to a GPU has its place there: none goes while a load is under way, and a load meanwhile sees
/// the place taken, until the model says what it holds.
#[test]
fn a_part_that_goes_back_takes_its_place_first() {
    let engine = engine_with(60 * GIB);
    let room = |_: &str| Some(4 * GIB);
    let (mut large, _inbox) = placed(1, "cuda:0", 9 * GIB, 5 * GIB, MakeRoom::StepAside);
    large.placed[0].back = 2 * GIB;
    engine.inner.lock().slots = vec![large, slot(2, "tts", Some("cuda:0"), need(GIB, 0), true)];
    let asks = |gpu: &str| engine.inner.may_go_back(1, gpu, &room);
    assert_eq!(asks("cuda:0"), None, "a load is under way");
    engine.inner.lock().slots[1].loading = false;
    assert_eq!(asks("cuda:1"), None, "nothing is to go there");
    assert_eq!(asks("cuda:0"), Some(0));
    let mut st = engine.inner.lock();
    assert_eq!(st.gpu_loading("cuda:0"), 2 * GIB, "its place is taken");
    assert!(st.loads_on(Some(&["cuda:0"])));
    st.slots[0].holds(Held::default(), true);
    assert_eq!(st.gpu_loading("cuda:0"), 0);
}

/// Where a model set to no device goes: the first GPU while it has room; the one that holds its weights; another with
/// room rather than move or unload anything; with room on none, where the least has to move.
#[test]
fn a_model_set_to_no_device_goes_where_there_is_room() {
    let scratch = Scratch::new("chooses");
    let (engine, free) = pretending(&[("cuda:0", 8 * GIB), ("cuda:1", 12 * GIB)], EngineConfig::default());
    let small = scripted(&scratch, "small", Mode::Tts, SMALL);
    let places = engine.inner.pretended(&small);
    let set = |gpu: &str, gib: u64| {
        free.lock().expect("free").insert(gpu.to_string(), gib * GIB);
    };
    let mut st = engine.inner.lock();
    let choose = |st: &State| match engine.inner.choose(st, &small, &places, true) {
        Choice::Load(index, _) => ("load", index),
        Choice::Make(index, made) if made.aside.is_empty() => ("unload", index),
        Choice::Make(index, _) => ("aside", index),
        Choice::Wait => ("wait", 9),
        Choice::Refuse(_) => ("refuse", 9),
    };
    assert_eq!(choose(&st), ("load", 0), "the first, with room on both");
    let mut own = slot(1, "small", Some("cuda:1"), need(2 * GIB, GIB), false);
    own.weights_key.clone_from(&places[1].weights_key);
    own.busy = true;
    st.slots = vec![own];
    assert_eq!(choose(&st), ("load", 1), "its weights are there");

    let (mut large, _inbox) = placed(2, "cuda:0", 13 * GIB, 11 * GIB, MakeRoom::StepAside);
    large.placed.push(GpuHeld {
        device: "cuda:1".to_string(),
        bytes: 2 * GIB,
        movable: GIB,
        ..GpuHeld::default()
    });
    st.slots = vec![large];
    set("cuda:0", 1);
    assert_eq!(choose(&st), ("load", 1), "nothing moves");
    set("cuda:1", 1);
    assert_eq!(
        choose(&st),
        ("aside", 0),
        "2 GiB move there, where the other can free 1"
    );
    st.slots[0].placed[1].movable = 8 * GIB;
    set("cuda:1", 2);
    assert_eq!(choose(&st), ("aside", 1), "less moves there");
    st.slots.push(slot(3, "asr", Some("cuda:1"), need(GIB, GIB), true));
    assert_eq!(choose(&st), ("wait", 9), "for the load there");
    st.slots.clear();
    assert_eq!(choose(&st), ("refuse", 9));
    drop(st);

    // only with no device of its own or of ml@device, and not for one that places itself
    let may = |engine: &Engine, spec: &ModelSpec| engine.inner.may_go_elsewhere(spec, &places[0]);
    assert!(may(&engine, &small));
    let mut set_to = small.clone();
    set_to.device = Some(DeviceKind::Cuda(0));
    assert!(!may(&engine, &set_to));
    set_to.settings = serde_json::json!({"other_gpus": true});
    assert!(may(&engine, &set_to));
    let mut itself = small.clone();
    itself.settings = serde_json::json!({"places_itself": true});
    assert!(!may(&engine, &itself));
    let named = EngineConfig {
        device: DeviceKind::Cpu,
        ..EngineConfig::default()
    };
    assert!(!may(&pretending(&[], named).0, &small));
}

/// Opened with the first GPU full, a model loads on the other, as its fit says, and its next session shares it there
/// though the first has room by then.
#[test]
fn a_model_opens_on_the_gpu_with_room() {
    let scratch = Scratch::new("opens-elsewhere");
    let (engine, free) = pretending(&[("cuda:0", GIB), ("cuda:1", 12 * GIB)], EngineConfig::default());
    let small = scripted(&scratch, "small", Mode::Embed, SMALL);
    let report = engine.fit_spec(&small);
    assert_eq!(
        (report.device.as_deref(), report.free),
        (Some("cuda:1"), Some(12 * GIB))
    );
    let first = open(&engine, &small);
    free.lock().expect("free").insert("cuda:0".to_string(), 12 * GIB);
    let second = open(&engine, &small);
    let gpus: Vec<Option<String>> = engine.inner.lock().slots.iter().map(|s| s.gpu.clone()).collect();
    assert_eq!(gpus, [Some("cuda:1".to_string()), Some("cuda:1".to_string())]);
    let report = engine.fit_spec(&small);
    assert_eq!(report.device.as_deref(), Some("cuda:1"), "where its weights are");
    drop((first, second));
}

/// A caller that goes while it waits for loads under way, or whose wait is spent, loads nothing and is told it is busy
/// (not that the model does not fit, which would have a family try its next variant): the small model and the large one.
#[test]
fn a_caller_that_stops_waiting_loads_nothing() {
    let scratch = Scratch::new("stops-waiting");
    let (engine, _) = pretending(&[("cuda:0", 14 * GIB)], EngineConfig::default());
    engine.inner.lock().slots.push(loading(1000));
    let small = scripted(&scratch, "small", Mode::Embed, SMALL);
    let mut large = scripted(&scratch, "large", Mode::Chat, "({load() { return {} }})");
    large.settings = serde_json::json!({"places_itself": true});
    for spec in [&small, &large] {
        let started = Instant::now();
        let give_up = || started.elapsed() > Duration::from_millis(60);
        let bounds = OpenBounds {
            give_up: Some(&give_up),
            ..OpenBounds::default()
        };
        let gone = engine.open_bounded(spec, "a", serde_json::json!({}), bounds);
        assert!(
            matches!(gone.expect_err("it went").kind, ErrorKind::Busy(_)),
            "{}",
            spec.id
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        let spent = open_within(&engine, spec, 50).expect_err("its wait is spent");
        assert!(matches!(spent.kind, ErrorKind::Busy(_)), "{}: {spent}", spec.id);
    }
    let st = engine.inner.lock();
    assert_eq!(
        (st.slots.len(), st.reserved, st.held.len()),
        (1, 0, 0),
        "nothing loaded or held"
    );
}

/// What a model that placed itself holds is what it says, not what it may park; and what it would move to RAM counts
/// toward `ml@max-memory-mb` with the experts there.
#[test]
fn what_a_placed_model_holds_in_ram_counts() {
    let tts = on_gpu("cuda:0", 2 * GIB, GIB);
    // 10 GiB held, 2 in RAM, 1 of the load's and 2 to move
    for (gib, fits) in [(15, true), (14, false)] {
        let config = EngineConfig {
            max_memory_mb: gib * 1024,
            ..EngineConfig::default()
        };
        let (engine, _) = pretending(&[("cuda:0", GIB)], config);
        let (mut large, _inbox) = placed(1, "cuda:0", 13 * GIB, 9 * GIB, MakeRoom::StepAside);
        large.need = need(0, 10 * GIB);
        (large.busy, large.mapped, large.parked) = (true, 2 * GIB, GIB);
        engine.inner.lock().slots.push(large);
        assert_eq!(engine.loaded()[0].bytes, 16 * GIB);
        let mut st = engine.inner.lock();
        let admitted = engine.inner.admit(&mut st, &tts, &any_device(), "tts");
        assert_eq!(admitted.is_ok(), fits, "{gib} GiB: {admitted:?}");
    }
}

/// A GPU is charged what a model says its calls take there, where that is less than its working memory.
#[test]
fn a_models_own_figure_for_its_calls_on_a_gpu() {
    let scratch = Scratch::new("gpu-working");
    let mut small = scripted(&scratch, "small", Mode::Stt, SMALL);
    let working = |spec: &ModelSpec| gpu_need(spec, spec.need).working_bytes;
    assert_eq!(working(&small), GIB);
    small.settings = serde_json::json!({"gpu_working_mb": 512});
    assert_eq!(working(&small), GIB / 2);
    small.settings = serde_json::json!({"gpu_working_mb": 4096});
    assert_eq!(working(&small), GIB);
}

/// A model on `cuda:0` whose calls have a prompt of some pieces, 20 ms each, then tokens.
const PROMPTS: &str = r#"({
    load() { return {contexts: 2} },
    held(m) { return {gpus: [{device: "cuda:0", bytes: 1}]} },
    start(m, messages, o, onToken) { return {pieces: o.pieces, left: o.steps, prompting: o.pieces > 0, onToken, ran: 0} },
    step(m, jobs) {
        return jobs.map(j => {
            if (j.onToken() === false) return {text: "", finish: "stop", ran: j.ran}
            if (j.prompting) {
                const t = Date.now()
                while (Date.now() - t < 20) {}
                j.ran++
                j.prompting = j.ran < j.pieces
                return null
            }
            j.onToken("x")
            return --j.left > 0 ? null : {text: "", finish: "length", ran: j.ran}
        })
    }
})"#;

/// While speech runs on its GPU a call's prompt is held back and another's reply goes on; the prompt still ends where it
/// is stopped, and runs once the speech has ended.
#[test]
fn speech_holds_a_prompt_back_and_no_reply() {
    let scratch = Scratch::new("holds-prompts");
    let (engine, _) = pretending(&[("cuda:0", 14 * GIB)], EngineConfig::default());
    let mut model = scripted(&scratch, "prompts", Mode::Chat, PROMPTS);
    model.settings = serde_json::json!({"places_itself": true, "batches": true});
    let (a, b) = (open(&engine, &model), open(&engine, &model));
    let call = |pieces: usize, steps: usize| Request::Generate {
        messages: serde_json::json!([]),
        options: serde_json::json!({"pieces": pieces, "steps": steps}),
        images: Vec::new(),
    };
    let ran = |result: Result<Response, SessionError>| match result {
        Ok(Response::Generated { result, .. }) => result["ran"].as_u64().expect("a number"),
        other => panic!("{other:?}"),
    };
    let speaking = engine.inner.speech.begin(Mode::Tts, Some("cuda:0"));
    let started = Instant::now();
    let stopped = a.send(call(100, 1));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(ran(b.call(call(0, 60))), 0);
    let took = started.elapsed();
    assert!(took < Duration::from_millis(900), "the reply did not wait: {took:?}");
    stopped.stop();
    assert_eq!(ran(stopped.wait()), 0, "no piece ran");
    let prompt = a.send(call(3, 1));
    std::thread::sleep(Duration::from_millis(50));
    drop(speaking);
    assert_eq!(ran(prompt.wait()), 3);
    assert!(started.elapsed() < Duration::from_secs(2), "it ran as the speech ended");
}

/// An image's next step waits while speech runs on its GPU.
#[test]
fn an_image_gives_way_to_speech_between_its_steps() {
    let scratch = Scratch::new("image-waits");
    let (engine, _) = pretending(&[("cuda:0", 14 * GIB)], EngineConfig::default());
    let script = "({load() { return {} }, generate_image(m, p, o, onStep) { onStep({step: 0}); \
                  return {width: 1, height: 1, pixels: new Uint8Array(3)} }})";
    let session = open(&engine, &scripted(&scratch, "painter", Mode::Image, script));
    let speaking = engine.inner.speech.begin(Mode::Tts, Some("cuda:0"));
    let started = Instant::now();
    let image = session.send(Request::GenerateImage {
        prompt: String::new(),
        options: serde_json::json!({}),
        images: Vec::new(),
    });
    std::thread::sleep(Duration::from_millis(100));
    drop(speaking);
    assert!(matches!(image.wait(), Ok(Response::Image { .. })));
    let took = started.elapsed();
    assert!((100..4000).contains(&took.as_millis()), "{took:?}");
}
