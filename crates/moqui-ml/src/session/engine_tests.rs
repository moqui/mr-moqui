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

//! Admission on a GPU (plans/archive/ML-Helper.md H-6): the arithmetic on the engine's own state, with a GPU's
//! placement made here (the GPU itself is the CUDA check at the end, opt-in).

use super::*;

const GIB: u64 = 1 << 30;

fn engine_with(host_available: u64) -> Engine {
    engine_on(host_available, &Arc::new(AtomicU64::new(0)))
}

/// An engine whose host has `host_available` free, and whose GPUs (any device it reads) have `gpu_free` of 16 GiB free
/// as the test sets it.
fn engine_on(host_available: u64, gpu_free: &Arc<AtomicU64>) -> Engine {
    let gpu_free = Arc::clone(gpu_free);
    let config = EngineConfig {
        max_concurrent: 4,
        threads: 2,
        device: DeviceKind::Cpu,
        idle_unload_minutes: 0,
        ..EngineConfig::default()
    };
    let hooks = EngineHooks {
        // as /proc/meminfo's MemAvailable reads with no cgroup limit: mapped pages are counted free there
        memory: Arc::new(move |mapped| Memory {
            total_bytes: Some(64 * GIB),
            available_bytes: Some(host_available.saturating_sub(mapped)),
        }),
        device_memory: Arc::new(move |_| {
            Some(Memory {
                total_bytes: Some(16 * GIB),
                available_bytes: Some(gpu_free.load(Ordering::SeqCst)),
            })
        }),
        ..EngineHooks::default()
    };
    Engine::new(config, hooks)
}

/// The device admission reads a GPU's memory of: the test's hook answers for any.
fn any_device() -> Device {
    device::device(DeviceKind::Cpu).expect("the CPU opens")
}

fn on_gpu(gpu: &str, weights: u64, working: u64) -> Placement {
    Placement {
        gpu: Some(gpu.to_string()),
        need: Need {
            weights_bytes: weights,
            working_bytes: working,
            exact: true,
        },
        mapped: 0,
    }
}

fn on_cpu(weights: u64, working: u64) -> Placement {
    Placement {
        gpu: None,
        need: need(weights, working),
        mapped: 0,
    }
}

/// A slot as admission left it: `loading`, or idle and loaded.
fn slot(id: u64, model: &str, gpu: Option<&str>, need: Need, loading: bool) -> Slot {
    let charged = if gpu.is_some() {
        need.working_bytes
    } else {
        need.total()
    };
    Slot {
        id,
        key: model.to_string(),
        weights_key: model.to_string(),
        model: model.to_string(),
        mode: Mode::Tts,
        busy: loading,
        loading,
        releasing: false,
        caller: None,
        last_used: Instant::now(),
        need,
        charged,
        gpu: gpu.map(str::to_string),
        gpu_charged: if gpu.is_some() { need.total() } else { 0 },
        mapped: 0,
        control: Arc::new(Control::new(Duration::from_millis(10))),
        tx: None,
        affinities: VecDeque::new(),
        capacity: 0,
        holders: 0,
    }
}

fn need(weights: u64, working: u64) -> Need {
    Need {
        weights_bytes: weights,
        working_bytes: working,
        exact: true,
    }
}

/// A load past the GPU's free memory is refused naming the GPU and its numbers, however much the host has; within it,
/// the GPU is charged the whole need and the host the working memory.
#[test]
fn a_gpu_load_is_checked_against_the_gpus_free_memory() {
    let free = Arc::new(AtomicU64::new(2 * GIB));
    let engine = engine_on(60 * GIB, &free);
    let device = any_device();
    let mut st = engine.inner.lock();
    let refused = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 3 * GIB, GIB), &device, "tts")
        .expect_err("past the GPU's free memory");
    assert_eq!(
        refused.gpu.as_deref(),
        Some(&OnGpu {
            device: "cuda:0".to_string(),
            available: Some(2 * GIB)
        })
    );
    let text = refused.to_string();
    assert!(
        text.starts_with("does not fit on cuda:0: it needs 4096.0 MiB"),
        "{text}"
    );
    assert!(text.contains("2048.0 MiB of cuda:0's memory is free"), "{text}");
    assert!(text.contains("of the host's memory is available"), "{text}");
    free.store(8 * GIB, Ordering::SeqCst);
    let charged = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 3 * GIB, GIB), &device, "tts")
        .expect("fits the GPU");
    assert_eq!(
        charged,
        (GIB, 4 * GIB),
        "the host the working memory, the GPU all of it"
    );
    // the host still covers the working memory
    drop(st);
    let short = engine_on(GIB / 2, &free);
    let mut st = short.inner.lock();
    let refused = short
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 3 * GIB, GIB), &device, "tts")
        .expect_err("the host is short of the working memory");
    assert_eq!(refused.available, Some(GIB / 2));
}

/// What loads under way on the GPU will take is not free; an idle session on that GPU is unloaded for room and counts
/// as freed there, one on another GPU is left loaded.
#[test]
fn loads_under_way_and_idle_sessions_on_the_gpu_count() {
    let free = Arc::new(AtomicU64::new(8 * GIB));
    let engine = engine_on(60 * GIB, &free);
    let device = any_device();
    let mut st = engine.inner.lock();
    st.slots.push(slot(1, "asr", Some("cuda:0"), need(4 * GIB, GIB), true));
    let refused = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 3 * GIB, GIB), &device, "tts")
        .expect_err("5 GiB of the 8 is the load under way's");
    assert_eq!(refused.gpu.and_then(|gpu| gpu.available), Some(3 * GIB));
    // the same load on the other GPU is not counted there
    assert!(engine
        .inner
        .admit(&mut st, &on_gpu("cuda:1", 3 * GIB, GIB), &device, "tts")
        .is_ok());
    st.slots.clear();
    st.slots
        .push(slot(2, "other-gpu", Some("cuda:1"), need(6 * GIB, GIB), false));
    st.slots
        .push(slot(3, "embed", Some("cuda:0"), need(2 * GIB, GIB), false));
    free.store(2 * GIB, Ordering::SeqCst);
    let charged = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 3 * GIB, GIB), &device, "tts")
        .expect("room made on cuda:0");
    assert_eq!(charged.1, 4 * GIB);
    let left: Vec<&str> = st.slots.iter().map(|s| s.model.as_str()).collect();
    assert_eq!(left, ["other-gpu"], "only cuda:0's idle session was unloaded");
    // shared weights on the GPU: only the working memory is new
    st.slots.push(slot(4, "tts", Some("cuda:0"), need(3 * GIB, GIB), false));
    st.slots[1].busy = true;
    let charged = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 3 * GIB, GIB), &device, "tts")
        .expect("its weights are there");
    assert_eq!(charged, (GIB, GIB));
}

/// The GPU's free memory is read at admission, not when the open placed the model: a load that finished while this
/// open waited for a thread has taken what was free, and the open is refused, not admitted against memory gone.
#[test]
fn the_gpus_memory_is_read_at_admission_not_at_placement() {
    let free = Arc::new(AtomicU64::new(8 * GIB));
    let engine = engine_on(60 * GIB, &free);
    let device = any_device();
    let place = on_gpu("cuda:0", 3 * GIB, GIB);
    let mut st = engine.inner.lock();
    // another model loaded meanwhile (outside this engine, or its load finished): 1 GiB is left
    free.store(GIB, Ordering::SeqCst);
    let refused = engine
        .inner
        .admit(&mut st, &place, &device, "tts")
        .expect_err("the memory is gone");
    assert_eq!(refused.gpu.and_then(|gpu| gpu.available), Some(GIB));
    assert!(st.slots.is_empty());
    free.store(8 * GIB, Ordering::SeqCst);
    assert!(engine.inner.admit(&mut st, &place, &device, "tts").is_ok());
}

/// An idle session is unloaded only when unloading the idle sessions makes the load fit: a load too large for the GPU
/// even with them gone leaves them loaded (a chat model kept warm is not evicted for a variant that falls back anyway).
#[test]
fn idle_sessions_are_unloaded_only_when_that_makes_room() {
    let free = Arc::new(AtomicU64::new(2 * GIB));
    let engine = engine_on(60 * GIB, &free);
    let device = any_device();
    let mut st = engine.inner.lock();
    st.slots
        .push(slot(1, "chat", Some("cuda:0"), need(3 * GIB, GIB), false));
    st.slots
        .push(slot(2, "embed", Some("cuda:0"), need(GIB, GIB / 2), false));
    // 2 GiB free and 5.5 GiB the idle sessions would free: 7.5 GiB, short of the 8 GiB asked
    let refused = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 6 * GIB, 2 * GIB), &device, "large")
        .expect_err("does not fit even with the idle sessions gone");
    assert_eq!(refused.gpu.and_then(|gpu| gpu.available), Some(2 * GIB));
    assert_eq!(st.slots.len(), 2, "nothing unloaded");
    // 7 GiB fits once both go; the least recently used goes first, and only as many as it takes
    if let Some(earlier) = Instant::now().checked_sub(Duration::from_secs(60)) {
        st.slots[0].last_used = earlier;
    }
    let charged = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 4 * GIB, GIB), &device, "medium")
        .expect("fits with the chat model gone");
    assert_eq!(charged.1, 5 * GIB);
    let left: Vec<&str> = st.slots.iter().map(|s| s.model.as_str()).collect();
    assert_eq!(left, ["embed"], "the embedder was not needed gone");
    // on the host, under ml@max-memory-mb, the same
    drop(st);
    let capped = Engine::new(
        EngineConfig {
            max_memory_mb: 4 * 1024,
            device: DeviceKind::Cpu,
            threads: 2,
            idle_unload_minutes: 0,
            ..EngineConfig::default()
        },
        EngineHooks {
            memory: Arc::new(|_| Memory {
                total_bytes: Some(64 * GIB),
                available_bytes: Some(60 * GIB),
            }),
            ..EngineHooks::default()
        },
    );
    let mut st = capped.inner.lock();
    st.slots.push(slot(3, "idle", None, need(GIB, GIB), false));
    assert!(capped
        .inner
        .admit(&mut st, &on_cpu(3 * GIB, 2 * GIB), &device, "big")
        .is_err());
    assert_eq!(st.slots.len(), 1, "5 GiB is past the 4 allowed with it gone too");
    assert!(capped
        .inner
        .admit(&mut st, &on_cpu(2 * GIB, GIB), &device, "fits")
        .is_ok());
    assert!(st.slots.is_empty(), "unloaded for the 3 GiB that fits without it");
}

/// A loaded model's weights mapped from its file are the page cache's, which the system counts available: admission
/// takes them out of its free figure (each set of weights once), as it would the process's own memory, so a load does
/// not push them out; unloaded, they are free again.
#[test]
fn mapped_weights_of_loaded_models_are_not_free() {
    let engine = engine_with(10 * GIB);
    let device = any_device();
    let mut st = engine.inner.lock();
    for id in [1, 2] {
        let mut chat = slot(id, "chat", None, need(4 * GIB, GIB), false);
        chat.mapped = 4 * GIB;
        chat.busy = true;
        st.slots.push(chat);
    }
    assert_eq!(st.mapped_held(), 4 * GIB, "one set of weights");
    let refused = engine
        .inner
        .admit(&mut st, &on_cpu(5 * GIB, 2 * GIB), &device, "other")
        .expect_err("7 GiB past the 6 left once the mapped 4 are taken out");
    assert_eq!(refused.available, Some(6 * GIB));
    assert!(engine
        .inner
        .admit(&mut st, &on_cpu(4 * GIB, 2 * GIB), &device, "other")
        .is_ok());
    // idle, the mapped model is unloaded for room: its pages count free once (in the system's 10), not twice, and its
    // working memory (the process's own) is freed besides
    st.slots.clear();
    let mut idle = slot(3, "chat", None, need(4 * GIB, GIB), false);
    idle.mapped = 4 * GIB;
    st.slots.push(idle);
    assert!(engine
        .inner
        .admit(&mut st, &on_cpu(10 * GIB, 2 * GIB), &device, "other")
        .is_err());
    let charged = engine
        .inner
        .admit(&mut st, &on_cpu(10 * GIB, GIB), &device, "other")
        .expect("fits once the idle model is unloaded");
    assert_eq!(charged.0, 11 * GIB);
    assert!(st.slots.is_empty());
    // a load under way is charged whole, not as mapped
    let mut loading = slot(4, "chat", None, need(4 * GIB, GIB), true);
    loading.mapped = 4 * GIB;
    st.slots.push(loading);
    assert_eq!(st.mapped_held(), 0);
}

/// `ml@max-memory-mb` bounds the host: a GPU session's weights are the GPU's and do not count against it.
#[test]
fn the_memory_cap_counts_the_hosts_part_alone() {
    let free = Arc::new(AtomicU64::new(15 * GIB));
    let engine = Engine::new(
        EngineConfig {
            max_memory_mb: 3 * 1024,
            device: DeviceKind::Cpu,
            threads: 2,
            idle_unload_minutes: 0,
            ..EngineConfig::default()
        },
        EngineHooks {
            memory: Arc::new(|_| Memory {
                total_bytes: Some(64 * GIB),
                available_bytes: Some(60 * GIB),
            }),
            device_memory: {
                let free = Arc::clone(&free);
                Arc::new(move |_| {
                    Some(Memory {
                        total_bytes: Some(16 * GIB),
                        available_bytes: Some(free.load(Ordering::SeqCst)),
                    })
                })
            },
            ..EngineHooks::default()
        },
    );
    let device = any_device();
    let mut st = engine.inner.lock();
    let mut held = slot(1, "chat", Some("cuda:0"), need(6 * GIB, GIB), true);
    held.busy = true;
    st.slots.push(held);
    assert_eq!(st.host_held(), GIB, "its working memory alone");
    let charged = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 4 * GIB, GIB), &device, "tts")
        .expect("1 + 1 GiB of the host's 3");
    assert_eq!(charged, (GIB, 5 * GIB));
}

/// `auto` of the legs and the session threads: two legs per 16 GB of a GPU, their sessions and two more.
#[test]
fn the_auto_defaults_follow_the_gpus_memory() {
    use crate::hardware::legs_per_gpu;
    assert_eq!(legs_per_gpu(16_303 << 20), 2, "an RTX 5070 Ti's 16 GB");
    assert_eq!(legs_per_gpu(8 << 30), 1);
    assert_eq!(legs_per_gpu(24 << 30), 3);
    assert_eq!(legs_per_gpu(2 << 30), 1, "at least one");
    let cpu = EngineConfig {
        max_concurrent: 0,
        device: DeviceKind::Cpu,
        threads: 2,
        ..EngineConfig::default()
    };
    assert_eq!(auto_concurrent(&cpu, &EngineHooks::default()), 4);
    assert_eq!(engine_with_config(cpu).config().max_concurrent, 4, "0 is auto");
}

fn engine_with_config(config: EngineConfig) -> Engine {
    Engine::new(config, EngineHooks::default())
}

/// The fit mark on a GPU: past the GPU's whole memory too large, past 80% of what is free tight.
#[test]
fn a_gpu_fit_is_measured_against_its_memory() {
    assert_eq!(
        gpu_fit(20 * GIB, 20 * GIB, Some(15 * GIB), Some(16 * GIB)),
        Fit::TooLarge
    );
    assert_eq!(gpu_fit(13 * GIB, 13 * GIB, Some(15 * GIB), Some(16 * GIB)), Fit::Tight);
    assert_eq!(gpu_fit(4 * GIB, 4 * GIB, Some(15 * GIB), Some(16 * GIB)), Fit::Fits);
    assert_eq!(
        gpu_fit(13 * GIB, GIB, Some(15 * GIB), Some(16 * GIB)),
        Fit::Fits,
        "its weights loaded"
    );
    assert_eq!(gpu_fit(4 * GIB, 4 * GIB, None, None), Fit::Fits, "nothing known");
    assert!(Fit::Fits < Fit::Tight && Fit::Tight < Fit::TooLarge);
    // a CPU spec's report is the host's
    let engine = engine_with(60 * GIB);
    let scratch = crate::store::scratch::Scratch::new("fit-cpu");
    let script = scratch.write("m.js", b"({load() { return {} }})");
    let report = engine.fit_spec(&ModelSpec {
        id: "m".to_string(),
        mode: Mode::Embed,
        script,
        script_sha256: None,
        settings: serde_json::json!({}),
        dir: scratch.path().to_path_buf(),
        files: Vec::new(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(GIB, GIB),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    });
    assert_eq!(report.device, None);
    assert_eq!(report.fit, Fit::Fits);
    assert_eq!(report.free, Some(60 * GIB));
}

/// A model that places itself (`places_itself`, Qwen4's) is charged its working memory on the host and nothing on a
/// GPU, whatever its weights' size: its own plan reads the GPUs.
#[test]
fn a_model_that_places_itself_is_charged_its_working_memory_and_parking() {
    let engine = engine_with(60 * GIB);
    let scratch = crate::store::scratch::Scratch::new("places-itself");
    let script = scratch.write("m.js", b"({load() { return {} }})");
    let mut spec = ModelSpec {
        id: "m".to_string(),
        mode: Mode::Chat,
        script,
        script_sha256: None,
        settings: serde_json::json!({"places_itself": true}),
        dir: scratch.path().to_path_buf(),
        files: Vec::new(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(36 * GIB, 8 * GIB),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    };
    let place = engine.inner.placement(&spec, &any_device());
    assert_eq!(place.gpu, None);
    assert_eq!(place.need, need(0, 8 * GIB));
    // and the RAM it parks conversations in
    spec.settings = serde_json::json!({"places_itself": true, "parked_mb": 2048});
    assert_eq!(engine.inner.placement(&spec, &any_device()).need, need(0, 10 * GIB));
    // and its engram's row cache in RAM
    spec.settings = serde_json::json!({"places_itself": true, "parked_mb": 2048, "engram_cache_mb": 1024});
    assert_eq!(engine.inner.placement(&spec, &any_device()).need, need(0, 11 * GIB));
    spec.settings = serde_json::json!({});
    assert_eq!(
        engine.inner.placement(&spec, &any_device()).need,
        need(36 * GIB, 8 * GIB)
    );
}

/// On candle's CUDA, a model whose weights would not fit the GPU's free memory now is refused by admission with the
/// GPU's numbers, not by an out-of-memory in the load: most of the GPU is taken first, then a model whose header claims
/// more than is left is opened. Opt-in (it takes most of a GPU, which other tests on it would miss):
/// `MOQUI_ML_TEST_DEVICE=cuda cargo test -p moqui-ml --features cuda --lib -- --ignored --exact
/// session::engine::tests::cuda_refuses_a_load_past_the_free_memory`.
#[test]
#[ignore = "takes most of a CUDA GPU's memory; run alone with MOQUI_ML_TEST_DEVICE=cuda"]
fn cuda_refuses_a_load_past_the_free_memory() {
    let device = crate::testdata::test_device();
    if !device.is_cuda() {
        eprintln!("not a CUDA device: passed over");
        return;
    }
    let free = |device: &Device| {
        device::gpu_memory(device)
            .and_then(|m| m.available_bytes)
            .expect("cuMemGetInfo answers")
    };
    let before = free(&device);
    // all but about 2 GiB taken
    let take = before.saturating_sub(2 * GIB) / 4;
    let filler = crate::tensor::Tensor::zeros(
        usize::try_from(take).expect("fits usize"),
        crate::tensor::DType::F32,
        &device,
    )
    .expect("allocates");
    let after = free(&device);
    assert!(after < 3 * GIB, "{after} free after taking {} bytes", take * 4);
    // a weight file whose header claims 3 GiB at f32 (its data is not there: admission reads the header)
    let scratch = crate::store::scratch::Scratch::new("cuda-refusal");
    let header =
        serde_json::json!({"w.weight": {"dtype": "F32", "shape": [3 * 256, 1024 * 1024], "data_offsets": [0, 0]}})
            .to_string();
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header.as_bytes());
    scratch.write("big/model.safetensors", &bytes);
    let script = scratch.write("big.js", b"({load() { return {} }, embed(m, t) { return [] }})");
    let engine = Engine::new(
        EngineConfig {
            device: DeviceKind::Cuda(0),
            threads: 2,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let spec = ModelSpec {
        id: "big".to_string(),
        mode: Mode::Embed,
        script,
        script_sha256: None,
        settings: serde_json::json!({}),
        dir: scratch.path().join("big"),
        files: vec!["model.safetensors".to_string()],
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(GIB, 256 << 20),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    };
    let report = engine.fit_spec(&spec);
    eprintln!("fit on cuda:0 with {after} bytes free: {report:?}");
    assert_eq!(report.device.as_deref(), Some("cuda:0"));
    assert_eq!(
        report.need.weights_bytes,
        3 * GIB,
        "measured from the header on the GPU"
    );
    let error = engine.open(&spec, "a", serde_json::json!({})).expect_err("refused");
    eprintln!("{error}");
    let ErrorKind::Admission(refusal) = &error.kind else {
        panic!("not an admission refusal: {error}");
    };
    assert_eq!(refusal.gpu.as_ref().map(|gpu| gpu.device.as_str()), Some("cuda:0"));
    assert!(error.to_string().contains("does not fit on cuda:0"), "{error}");
    drop(filler);
}

/// An unloaded model's CUDA memory is the driver's again when `unload` answers, not kept in its pool (which admission and
/// Qwen4's plan read as taken, so that the next load was refused), with another model still loaded: opt-in, as the one
/// above, `session::engine::tests::cuda_gives_back_an_unloaded_models_memory`.
#[test]
#[ignore = "reads a CUDA GPU's free memory, which other tests move; run alone with MOQUI_ML_TEST_DEVICE=cuda"]
fn cuda_gives_back_an_unloaded_models_memory() {
    let device = crate::testdata::test_device();
    if !device.is_cuda() {
        eprintln!("not a CUDA device: passed over");
        return;
    }
    let free = || {
        device::gpu_memory(&device)
            .and_then(|m| m.available_bytes)
            .expect("cuMemGetInfo answers")
    };
    let scratch = crate::store::scratch::Scratch::new("cuda-unload");
    // a GiB at f32, and what a call gives of it
    let script = scratch.write(
        "gib.js",
        b"({load() { return ec.ml.ones([256, 1024, 1024]) }, reset() {},
            embed(m, t) { return t.map(() => new Float32Array([m.narrow(0, 0, 1).mean().item()])) }})",
    );
    scratch.write("gib/config.json", b"{}");
    let spec = |id: &str| ModelSpec {
        id: id.to_string(),
        mode: Mode::Embed,
        script: script.clone(),
        script_sha256: None,
        settings: serde_json::json!({}),
        dir: scratch.path().join("gib"),
        files: vec!["config.json".to_string()],
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(GIB, 1 << 20),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    };
    let engine = Engine::new(
        EngineConfig {
            device: DeviceKind::Cuda(0),
            threads: 2,
            // the cap on what a script's tensors take
            heap_floor_mb: 2048,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let ask = |session: &Session| {
        let request = Request::Embed {
            texts: vec!["a".to_string()],
            kind: crate::session::EmbedKind::Query,
        };
        match session.call(request) {
            Ok(Response::Embeddings(vectors)) => assert_eq!(vectors, [[1.0]]),
            other => panic!("{other:?}"),
        }
    };
    let before = free();
    let stays = engine.open(&spec("stays"), "a", serde_json::json!({})).expect("opens");
    let goes = engine.open(&spec("goes"), "a", serde_json::json!({})).expect("opens");
    ask(&stays);
    ask(&goes);
    let both = free();
    assert!(both + 2 * GIB <= before, "{before} free before, {both} with two loaded");
    drop(goes);
    while engine.unload("goes") == 0 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let one = free();
    assert!(
        one >= both + GIB,
        "{both} free with two loaded, {one} with one unloaded"
    );
    ask(&stays);
    drop(stays);
    while engine.unload("stays") == 0 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(free() >= one + GIB, "{one} free with one loaded, {} with none", free());
}

/// On candle's Metal, admission reads the working set left (`recommendedMaxWorkingSetSize` less what the device has
/// allocated, plans/archive/ML-Helper.md H-6): a GiB taken shows in it, and a model whose header claims more than is left
/// is refused with the GPU's numbers rather than failing in the load. Opt-in, as the CUDA one (another test's
/// allocations on the device would move the reading): `MOQUI_ML_TEST_DEVICE=metal cargo test -p moqui-ml --features
/// metal --lib -- --ignored --exact session::engine::tests::metal_refuses_a_load_past_its_working_set`.
#[test]
#[ignore = "reads the Metal device's allocations, which other tests move; run alone with MOQUI_ML_TEST_DEVICE=metal"]
fn metal_refuses_a_load_past_its_working_set() {
    let device = crate::testdata::test_device();
    if !device.is_metal() {
        eprintln!("not a Metal device: passed over");
        return;
    }
    let memory = |device: &Device| device::gpu_memory(device).expect("Metal's working set is read");
    let before = memory(&device);
    let total = before.total_bytes.expect("its working set");
    let free_before = before.available_bytes.expect("what is left of it");
    assert!(free_before <= total, "{before:?}");
    let filler = crate::tensor::Tensor::zeros(
        usize::try_from(GIB / 4).expect("fits usize"),
        crate::tensor::DType::F32,
        &device,
    )
    .expect("allocates");
    let free = memory(&device).available_bytes.expect("what is left of it");
    assert!(
        free_before.saturating_sub(free) >= GIB * 9 / 10,
        "a GiB taken shows: {free_before} free before, {free} after"
    );
    // a weight file whose header claims a GiB more than is left at f32 (its data is not there: admission reads the
    // header)
    let rows = (free + GIB) / (4 << 20) + 1;
    let scratch = crate::store::scratch::Scratch::new("metal-refusal");
    let header =
        serde_json::json!({"w.weight": {"dtype": "F32", "shape": [rows, 1024 * 1024], "data_offsets": [0, 0]}})
            .to_string();
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header.as_bytes());
    scratch.write("big/model.safetensors", &bytes);
    let script = scratch.write("big.js", b"({load() { return {} }, embed(m, t) { return [] }})");
    let engine = Engine::new(
        EngineConfig {
            device: DeviceKind::Metal(0),
            threads: 2,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let spec = ModelSpec {
        id: "big".to_string(),
        mode: Mode::Embed,
        script,
        script_sha256: None,
        settings: serde_json::json!({}),
        dir: scratch.path().join("big"),
        files: vec!["model.safetensors".to_string()],
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(GIB, 256 << 20),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    };
    let report = engine.fit_spec(&spec);
    eprintln!("fit on metal:0 with {free} of {total} bytes free: {report:?}");
    assert_eq!(report.device.as_deref(), Some("metal:0"));
    let error = engine.open(&spec, "a", serde_json::json!({})).expect_err("refused");
    eprintln!("{error}");
    let ErrorKind::Admission(refusal) = &error.kind else {
        panic!("not an admission refusal: {error}");
    };
    assert_eq!(refusal.gpu.as_ref().map(|gpu| gpu.device.as_str()), Some("metal:0"));
    assert!(error.to_string().contains("does not fit on metal:0"), "{error}");
    drop(filler);
}
