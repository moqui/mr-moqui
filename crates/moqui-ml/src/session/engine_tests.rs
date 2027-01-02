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
        device_memory: Arc::new(move |_, _| {
            Some(Memory {
                total_bytes: Some(16 * GIB),
                available_bytes: Some(gpu_free.load(Ordering::SeqCst)),
            })
        }),
        ..EngineHooks::default()
    };
    Engine::new(config, hooks)
}

/// What [`Inner::admit`] counted, and who steps aside for it.
#[derive(Debug)]
struct Admitted {
    charged: (u64, u64),
    aside: Vec<u64>,
}

impl Inner {
    /// The admission of a load placed as `place`, carried out but for its own slot.
    fn admit(&self, st: &mut State, place: &Placement, device: &Device, key: &str) -> Result<Admitted, Refusal> {
        let admission = self.admission(st, &candidate(place, device, key), true);
        let Admission {
            charged, aside, gone, ..
        } = admission.map_err(|no| no.refusal)?;
        st.unload(gone);
        Ok(Admitted { charged, aside })
    }
}

fn candidate(place: &Placement, device: &Device, key: &str) -> Candidate {
    Candidate {
        device: device.clone(),
        place: place.clone(),
        weights_key: key.to_string(),
    }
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
        host_weights: 0,
        mapped: 0,
        small: true,
    }
}

fn on_cpu(weights: u64, working: u64) -> Placement {
    Placement {
        gpu: None,
        need: need(weights, working),
        host_weights: 0,
        mapped: 0,
        small: true,
    }
}

/// The host takes the working memory of a model on a GPU, and with its load the weights its script keeps on the CPU
/// where they are not mapped; a model that shares loaded weights takes neither again.
#[test]
fn weights_kept_on_the_cpu_are_the_hosts() {
    let place = Placement {
        host_weights: 3 * GIB,
        ..on_gpu("cuda:0", 4 * GIB, GIB)
    };
    assert_eq!(place.split(5 * GIB), (4 * GIB, 5 * GIB));
    assert_eq!(place.split(GIB), (GIB, GIB));
    assert_eq!(on_gpu("cuda:0", 4 * GIB, GIB).split(5 * GIB), (GIB, 5 * GIB));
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
        repacked: 0,
        placed: Vec::new(),
        aside: None,
        aside_at_load: 0,
        make_room: MakeRoom::Unload,
        room_since: None,
        returning: None,
        parked: 0,
        control: Arc::new(Control::new(Duration::from_millis(10))),
        tx: None,
        affinities: VecDeque::new(),
        capacity: 0,
        holders: Vec::new(),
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
        .expect("fits the GPU")
        .charged;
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
        .expect("room made on cuda:0")
        .charged;
    assert_eq!(charged.1, 4 * GIB);
    let left: Vec<&str> = st.slots.iter().map(|s| s.model.as_str()).collect();
    assert_eq!(left, ["other-gpu"], "only cuda:0's idle session was unloaded");
    // shared weights on the GPU: only the working memory is new
    st.slots.push(slot(4, "tts", Some("cuda:0"), need(3 * GIB, GIB), false));
    st.slots[1].busy = true;
    let charged = engine
        .inner
        .admit(&mut st, &on_gpu("cuda:0", 3 * GIB, GIB), &device, "tts")
        .expect("its weights are there")
        .charged;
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
        .expect("fits with the chat model gone")
        .charged;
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
        .expect("fits once the idle model is unloaded")
        .charged;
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
                Arc::new(move |_, _| {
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
        .expect("1 + 1 GiB of the host's 3")
        .charged;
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

/// On the CPU a mapped GGUF needs its matrices' tiles in place of their blocks, and beside them where it is not mapped;
/// what a loaded one says it maps is less those blocks.
#[test]
fn a_cpu_models_repacked_matrices_are_counted() {
    use candle_core::quantized::{gguf_file, repack::repacked_size, GgmlDType, QTensor};
    use candle_core::{DType, Tensor};
    let dir = std::env::temp_dir().join(format!("moqui-ml-engine-repack-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let q = |n: usize, k: usize, dtype| {
        let zeros = Tensor::zeros((n, k), DType::F32, &candle_core::Device::Cpu).unwrap();
        QTensor::quantize(&zeros, dtype).unwrap()
    };
    // one the CPU repacks where it repacks any, and one it never does
    let (packed, kept) = (q(64, 1024, GgmlDType::Q4K), q(64, 1024, GgmlDType::Q3K));
    let tensors = [("blk.0.attn_q.weight", &packed), ("blk.0.attn_k.weight", &kept)];
    let mut file = std::fs::File::create(dir.join("m.gguf")).unwrap();
    gguf_file::write(&mut file, &[], &tensors).unwrap();
    drop(file);
    let size = std::fs::metadata(dir.join("m.gguf")).unwrap().len();
    let spec = ModelSpec {
        id: "m".to_string(),
        mode: Mode::Chat,
        script: dir.join("m.js"),
        script_sha256: None,
        settings: serde_json::json!({}),
        dir: dir.clone(),
        files: vec!["m.gguf".to_string()],
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(size, GIB),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    };
    let tiles = repacked_size(GgmlDType::Q4K, 64, 1024) as u64;
    let blocks = if tiles > 0 {
        packed.storage_size_in_bytes() as u64
    } else {
        0
    };
    let both = blocks + kept.storage_size_in_bytes() as u64;
    let device = any_device();
    for map in [true, false] {
        let config = EngineConfig {
            map_weights: map,
            threads: 2,
            device: DeviceKind::Cpu,
            ..EngineConfig::default()
        };
        let engine = Engine::new(config, EngineHooks::default());
        let place = engine.inner.placement(&spec, &device);
        let maps = crate::weights::gguf::maps(map);
        let (gone, mapped) = if maps { (blocks, both - blocks) } else { (0, 0) };
        assert_eq!(place.need, need(size - gone + tiles, GIB), "mapped {maps}");
        assert_eq!(place.mapped, mapped);
    }
    let mut loaded = slot(1, "m", None, need(size, GIB), false);
    loaded.repacked = blocks;
    let held = Held {
        mapped_bytes: Some(both),
        ..Held::default()
    };
    loaded.holds(held, true);
    assert_eq!(loaded.mapped, both - blocks);
    let _ = std::fs::remove_dir_all(&dir);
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

/// A model that places itself, loaded and idle: `bytes` on `gpu`, of which it can free `movable`; its inbox.
fn placed(id: u64, gpu: &str, bytes: u64, movable: u64, make_room: MakeRoom) -> (Slot, Receiver<ToWorker>) {
    let (tx, inbox) = mpsc::channel();
    let mut slot = slot(id, "qwen4", None, need(0, GIB), false);
    slot.mode = Mode::Chat;
    slot.placed = vec![GpuHeld {
        device: gpu.to_string(),
        bytes,
        movable,
        steps: 0,
        back: 0,
    }];
    slot.make_room = make_room;
    slot.capacity = 2;
    slot.tx = Some(tx);
    (slot, inbox)
}

fn models(st: &State) -> Vec<&str> {
    st.slots.iter().map(|s| s.model.as_str()).collect()
}

/// What a model that places itself holds on a GPU counts there: it is unloaded for another's room when it is idle, the
/// one idle the longest first, and while it loads its part is not free. One that is running, or is to stay, is left.
#[test]
fn an_idle_model_that_placed_itself_is_unloaded_for_room() {
    let free = Arc::new(AtomicU64::new(GIB));
    let engine = engine_on(60 * GIB, &free);
    let device = any_device();
    let mut st = engine.inner.lock();
    let admit = |st: &mut State, gpu: &str| {
        let place = on_gpu(gpu, 8 * GIB, GIB);
        engine.inner.admit(st, &place, &device, "qwen3-8b").map(|a| a.charged.1)
    };
    let (qwen4, _inbox) = placed(1, "cuda:0", 13 * GIB, 9 * GIB, MakeRoom::Unload);
    st.slots.push(qwen4);
    st.slots.push(slot(2, "embed", Some("cuda:0"), need(GIB, GIB), false));
    assert!(admit(&mut st, "cuda:1").is_err(), "it has nothing on the other GPU");
    assert_eq!(models(&st), ["qwen4", "embed"]);
    if let Some(earlier) = Instant::now().checked_sub(Duration::from_secs(60)) {
        st.slots[0].last_used = earlier;
    }
    assert_eq!(admit(&mut st, "cuda:0").expect("room"), 9 * GIB);
    assert_eq!(models(&st), ["embed"], "the one idle the longest went, and was enough");

    let (mut qwen4, _inbox) = placed(3, "cuda:0", 13 * GIB, 9 * GIB, MakeRoom::Unload);
    qwen4.busy = true;
    st.slots = vec![qwen4];
    assert!(admit(&mut st, "cuda:0").is_err(), "it runs");
    st.slots[0].busy = false;
    st.slots[0].make_room = MakeRoom::Stay;
    assert!(admit(&mut st, "cuda:0").is_err(), "it stays");
    // loading, its part of the free memory is taken
    st.slots[0].loading = true;
    st.slots[0].busy = true;
    free.store(15 * GIB, Ordering::SeqCst);
    let refused = admit(&mut st, "cuda:0").expect_err("13 of the 15 GiB are the load's");
    assert!(
        refused.to_string().contains("2048.0 MiB of cuda:0's memory is free"),
        "{refused}"
    );
}

/// A model that stays takes no thread from the others, which would otherwise be refused with every place idle.
#[test]
fn a_model_that_stays_holds_no_thread() {
    let engine = engine_with(60 * GIB);
    let mut st = engine.inner.lock();
    for id in 0..4 {
        let mut stays = slot(id, "stays", None, need(GIB, GIB), false);
        stays.make_room = MakeRoom::Stay;
        st.slots.push(stays);
    }
    let admitted = engine.inner.admit(&mut st, &on_cpu(GIB, GIB), &any_device(), "new");
    assert!(admitted.is_ok(), "{admitted:?}");
    assert_eq!(st.slots.len(), 4);
}

/// For a small model a large one that may steps aside, running too, rather than any being unloaded; for a large one, or
/// where what it can move is too little or the RAM has no room for it, the idle are unloaded as ever.
#[test]
fn a_large_model_steps_aside_for_a_small_one() {
    let free = Arc::new(AtomicU64::new(GIB));
    let engine = engine_on(8 * GIB, &free);
    let device = any_device();
    let mut st = engine.inner.lock();
    let tts = on_gpu("cuda:0", 2 * GIB, GIB);
    let (mut qwen4, _inbox) = placed(1, "cuda:0", 13 * GIB, 9 * GIB, MakeRoom::StepAside);
    qwen4.busy = true;
    st.slots.push(qwen4);
    st.slots
        .push(slot(2, "embed", Some("cuda:0"), need(2 * GIB, GIB), false));
    let admitted = engine.inner.admit(&mut st, &tts, &device, "tts").expect("room");
    assert_eq!((admitted.charged.1, &admitted.aside[..]), (3 * GIB, &[1][..]));
    assert_eq!(models(&st), ["qwen4", "embed"], "none was unloaded");

    // the load fits in what is free, and would leave the embedder's calls and the large model's steps no memory
    free.store(4 * GIB, Ordering::SeqCst);
    st.slots[0].placed[0].steps = GIB;
    let admitted = engine.inner.admit(&mut st, &tts, &device, "tts").expect("fits");
    assert_eq!(admitted.aside, [1]);
    free.store(5 * GIB, Ordering::SeqCst);
    let admitted = engine.inner.admit(&mut st, &tts, &device, "tts").expect("fits");
    assert!(admitted.aside.is_empty(), "with room for them, none moves");
    st.slots[0].placed[0].steps = 0;
    free.store(GIB, Ordering::SeqCst);

    // a session's own call would keep it waiting
    st.slots[0].capacity = 0;
    let admitted = engine.inner.admit(&mut st, &tts, &device, "tts").expect("room");
    assert!(admitted.aside.is_empty());
    assert_eq!(models(&st), ["qwen4"], "the idle one went instead");
    st.slots[0].capacity = 2;

    // a chat model is not a small one
    let chat = Placement {
        small: false,
        ..tts.clone()
    };
    assert!(engine.inner.admit(&mut st, &chat, &device, "chat").is_err());
    st.slots[0].busy = false;
    let admitted = engine.inner.admit(&mut st, &chat, &device, "chat").expect("unloaded");
    assert!(admitted.aside.is_empty() && st.slots.is_empty());

    // 10 GiB short, 9 to move: it is unloaded
    let (qwen4, _inbox) = placed(3, "cuda:0", 13 * GIB, 9 * GIB, MakeRoom::StepAside);
    st.slots.push(qwen4);
    let large = on_gpu("cuda:0", 10 * GIB, GIB);
    let admitted = engine.inner.admit(&mut st, &large, &device, "asr").expect("unloaded");
    assert!(admitted.aside.is_empty() && st.slots.is_empty());

    // the RAM has the 1 GiB of working memory and not the 2 GiB that would move there
    let short = engine_on(2 * GIB, &free);
    let mut st = short.inner.lock();
    let (mut qwen4, _inbox) = placed(4, "cuda:0", 13 * GIB, 9 * GIB, MakeRoom::StepAside);
    qwen4.busy = true;
    st.slots.push(qwen4);
    assert!(short.inner.admit(&mut st, &tts, &device, "tts").is_err());
}

/// The model a part moved for is named until only what the load had no room for is in RAM.
#[test]
fn the_model_it_made_room_for_is_named_while_layers_are_aside() {
    let (mut slot, _inbox) = placed(1, "cuda:0", 9 * GIB, 5 * GIB, MakeRoom::StepAside);
    slot.aside_at_load = 8;
    let named = |slot: &mut Slot, layers: usize| {
        let aside = Aside {
            layers,
            of: 40,
            ..Aside::default()
        };
        slot.holds(
            Held {
                aside: Some(aside),
                ..Held::default()
            },
            true,
        );
        slot.aside.as_ref().and_then(|aside| aside.model.clone())
    };
    assert_eq!(named(&mut slot, 12), None);
    slot.aside.as_mut().expect("aside").model = Some("tts".to_string());
    assert_eq!(named(&mut slot, 10).as_deref(), Some("tts"));
    assert_eq!(named(&mut slot, 8), None);
}

/// What is aside goes back once its GPU has had the room for a while, none loading there; a load or another's use
/// meanwhile starts the while again.
#[test]
fn what_is_aside_goes_back_after_a_while() {
    let mut st = State::default();
    let (mut qwen4, _inbox) = placed(1, "cuda:0", 9 * GIB, 5 * GIB, MakeRoom::StepAside);
    qwen4.placed[0].back = GIB;
    st.slots.push(qwen4);
    let start = Instant::now();
    let after = |seconds: u64| start + Duration::from_secs(seconds);
    let room = |_: &str| Some(2 * GIB);
    let none = |_: &str| Some(GIB - 1);
    assert!(st.going_back(after(0), &room).is_empty(), "it has the room first now");
    assert!(st.going_back(after(30), &none).is_empty());
    assert!(st.going_back(after(70), &room).is_empty(), "the room went between");
    assert!(st.going_back(after(100), &room).is_empty());
    let going = st.going_back(after(130), &room);
    assert_eq!(going.len(), 1);
    assert_eq!(going[0].1, "cuda:0");
    st.slots.push(slot(2, "tts", Some("cuda:0"), need(GIB, GIB), true));
    assert!(st.going_back(after(160), &room).is_empty(), "a load is under way there");
    // loaded, what its calls take is not room to go back to
    st.slots[1].loading = false;
    assert!(st.going_back(after(400), &room).is_empty());
    let little = |_: &str| Some(5 * GIB / 2);
    assert!(st.going_back(after(430), &little).is_empty());
    assert!(
        st.going_back(after(495), &little).is_empty(),
        "nor the margin beside them"
    );
    let more = |_: &str| Some(3 * GIB);
    assert!(st.going_back(after(500), &more).is_empty());
    let going = st.going_back(after(600), &more);
    assert_eq!(going.len(), 1);
    let (_, keep) = st.room_to_go_back(0, &more).expect("room");
    assert_eq!(keep, GIB + BACK_MARGIN_SHARED, "and stays free");
    st.slots.pop();
    st.slots[0].placed[0].back = 0;
    assert!(st.going_back(after(400), &room).is_empty(), "nothing is aside");
}

/// For a load that places itself idle chat models go while its plan leaves layers in RAM, the small ones only where it
/// refuses, and none where that betters nothing.
#[test]
fn idle_models_go_for_a_better_plan() {
    use moqui_ml_proto::types::PlanReport;
    let plan = |cpu_layers: usize, refused: bool| {
        Some(PlanReport {
            cpu_layers,
            refused: refused.then(|| "no room".to_string()),
            ..PlanReport::default()
        })
    };
    let idle = [(4, true), (2, true), (7, false)];
    let gone = |by: &dyn Fn(usize) -> Option<PlanReport>| {
        let (gone, plan) = unloads_for_plan(&idle, false, |gone| by(gone.len()));
        (gone, plan.is_some_and(|plan| plan.refused.is_none()))
    };
    assert_eq!(gone(&|_| plan(0, false)), (vec![], true), "whole as it is");
    assert_eq!(gone(&|n| plan(if n == 0 { 8 } else { 0 }, false)), (vec![4], true));
    assert_eq!(gone(&|n| plan(8 - n, false)), (vec![4, 2], true), "not the small one");
    assert_eq!(gone(&|n| plan(8, n < 3)), (vec![4, 2, 7], true), "the small one too");
    assert_eq!(gone(&|_| plan(8, false)), (vec![], true), "no better without them");
    assert_eq!(gone(&|_| plan(0, true)), (vec![], false), "refused all the same");
    let (chosen, _) = unloads_for_plan(&idle, true, |_| plan(8, false));
    assert!(chosen.is_empty(), "its settings keep them in RAM");
}

/// A script that holds 13 GiB of a GPU and moves a GiB at a time, saying what it frees in its log.
const ROOMY: &str = r#"({
    load() { return {on: 13, aside: 0, contexts: 2} },
    held(m) {
        const gib = 1024 * 1024 * 1024
        return {
            mapped_bytes: m.aside * gib,
            gpus: [{device: "cuda:0", bytes: m.on * gib, movable: 9 * gib, back: m.aside ? gib : 0}],
            aside: {layers: m.aside, of: 13}
        }
    },
    make_room(m, device, bytes) {
        ec.logger.info(`${device} ${bytes}`)
        for (let n = 0; n < 2; n++) { m.on--; m.aside++; ec.logger.info("freed") }
    },
    move_back(m) {
        if (!m.aside) return false
        m.on++; m.aside--; ec.logger.info("back")
        return true
    },
    info(m) { return {aside: m.aside} },
    start(m, messages, o) { return {left: o.steps} },
    step(m, jobs) {
        const t = Date.now()
        while (Date.now() - t < 2) {}
        return jobs.map(j => --j.left > 0 ? null : {text: "", finish: "stop", aside: m.aside})
    }
})"#;

/// Asked while it runs a call, a model moves between two steps: the GPU's memory is freed, its slot says what it holds
/// and for whom, the call goes on; what comes to too little is a refusal; and it goes back when told.
#[test]
fn a_running_model_makes_room_between_its_steps() {
    let free = Arc::new(AtomicU64::new(GIB));
    let lines = Arc::new(Mutex::new(Vec::new()));
    let (seen, freed) = (Arc::clone(&lines), Arc::clone(&free));
    let reads = Arc::clone(&free);
    let engine = Engine::new(
        EngineConfig {
            device: DeviceKind::Cpu,
            threads: 2,
            ..EngineConfig::default()
        },
        EngineHooks {
            logger: Arc::new(move |_, _, text| {
                match text {
                    "freed" => drop(freed.fetch_add(GIB, Ordering::SeqCst)),
                    "back" => drop(freed.fetch_sub(GIB, Ordering::SeqCst)),
                    _ => seen.lock().expect("lines").push(text.to_string()),
                };
            }),
            memory: Arc::new(|_| Memory {
                total_bytes: Some(64 * GIB),
                available_bytes: Some(60 * GIB),
            }),
            device_memory: Arc::new(move |_, _| {
                Some(Memory {
                    total_bytes: Some(16 * GIB),
                    available_bytes: Some(reads.load(Ordering::SeqCst)),
                })
            }),
        },
    );
    let scratch = crate::store::scratch::Scratch::new("makes-room");
    let spec = ModelSpec {
        id: "qwen4".to_string(),
        mode: Mode::Chat,
        script: scratch.write("roomy.js", ROOMY.as_bytes()),
        script_sha256: None,
        settings: serde_json::json!({"places_itself": true, "batches": true, "make_room": "step-aside"}),
        dir: scratch.path().to_path_buf(),
        files: Vec::new(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: need(GIB, GIB),
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    };
    let session = engine.open(&spec, "a", serde_json::json!({})).expect("opens");
    let loaded = engine.loaded();
    assert_eq!(loaded[0].gpus[0].bytes, 13 * GIB);
    assert_eq!((loaded[0].bytes, &loaded[0].aside), (13 * GIB, &None));

    let device = any_device();
    let tts = on_gpu("cuda:0", 2 * GIB, GIB);
    let load = |id: u64| {
        let mut st = engine.inner.lock();
        let admitted = engine
            .inner
            .admit(&mut st, &tts, &device, "tts")
            .expect("room to be made");
        st.slots.push(slot(id, "tts", Some("cuda:0"), need(2 * GIB, GIB), true));
        drop(st);
        engine.inner.step_aside(&admitted.aside, "tts", id, "cuda:0", &device)
    };
    let calls = Request::Generate {
        messages: serde_json::json!([]),
        options: serde_json::json!({"steps": 100}),
        images: Vec::new(),
    };
    let running = session.send(calls);
    assert!(load(90), "2 GiB freed beside the 1 there was");
    assert_eq!(free.load(Ordering::SeqCst), 3 * GIB);
    match running.wait() {
        Ok(Response::Generated { result, .. }) => assert_eq!(result["aside"], 2, "moved during the call"),
        other => panic!("{other:?}"),
    }
    assert_eq!(lines.lock().expect("lines")[0], format!("cuda:0 {}", 3 * GIB));
    let loaded = engine.loaded();
    let qwen4 = loaded.iter().find(|m| m.id == "qwen4").expect("loaded");
    assert_eq!(qwen4.gpus[0].bytes, 11 * GIB);
    let aside = qwen4.aside.clone().expect("aside");
    assert_eq!((aside.layers, aside.of, aside.model.as_deref()), (2, 13, Some("tts")));

    // a second load beside the first's: 6 GiB wanted, and the script comes to 2 more
    free.store(0, Ordering::SeqCst);
    assert!(!load(91), "2 of the 3 GiB");

    *lock_map(&engine.inner.pretend_gpus) = vec!["cuda:0".to_string()];
    free.store(16 * GIB, Ordering::SeqCst);
    let mut st = engine.inner.lock();
    st.slots.retain(|s| s.model == "qwen4");
    let tx = st.slots[0].tx.clone().expect("loaded");
    drop(st);
    tx.send(ToWorker::MoveBack {
        device: "cuda:0".to_string(),
    })
    .expect("told");
    let deadline = Instant::now() + Duration::from_secs(10);
    while engine.loaded()[0].aside.is_some() {
        assert!(Instant::now() < deadline, "{:?}", engine.loaded());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(engine.loaded()[0].gpus[0].bytes, 13 * GIB);
    drop(session);
}

/// A prompt's piece waits while a speech call runs on its GPU, until the last ends or its longest wait; not for speech
/// on another GPU or on the CPU, nor for a model that is none of speech.
#[test]
fn a_prompt_gives_way_to_speech_on_its_gpu() {
    let speech = Arc::new(worker::Speech::default());
    let gpus = ["cuda:0".to_string()];
    let long = Duration::from_secs(20);
    let others = (
        speech.begin(Mode::Tts, Some("cuda:1")),
        speech.begin(Mode::Embed, Some("cuda:0")),
        speech.begin(Mode::Stt, None),
    );
    let started = Instant::now();
    speech.give_way(&gpus, long);
    assert!(started.elapsed() < Duration::from_secs(5), "none of them is in its way");
    let heard = speech.begin(Mode::Stt, Some("cuda:0"));
    speech.give_way(&gpus, Duration::from_millis(30));
    assert!(started.elapsed() >= Duration::from_millis(30), "it waited its longest");
    let spoken = speech.begin(Mode::Tts, Some("cuda:0")).expect("speech");
    drop(heard);
    assert!(speech.running(&gpus));
    spoken.waits(true);
    assert!(!speech.running(&gpus), "it waits for its caller, and nothing runs");
    spoken.waits(false);
    std::thread::scope(|scope| {
        let piece = scope.spawn(|| {
            speech.give_way(&gpus, long);
            started.elapsed()
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!piece.is_finished(), "the second call still runs");
        drop(spoken);
        assert!(piece.join().expect("goes on") < long);
    });
    drop(others);
}

#[path = "engine_room_tests.rs"]
mod room;
