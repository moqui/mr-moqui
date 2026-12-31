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

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::need::{
    device_class, need_of_files, weight_bytes, weight_bytes_on, weight_bytes_with, HeldOn, LoadOn, Quantized,
};
use super::scratch::Scratch;
use super::*;
use crate::catalog::Catalog;
use crate::catalog::FileLoad;

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A safetensors file with the given tensors (name, dtype, shape), zero filled.
fn safetensors(tensors: &[(&str, &str, &[u64])]) -> Vec<u8> {
    let mut header = serde_json::Map::new();
    let mut offset = 0u64;
    for (name, dtype, shape) in tensors {
        let size: u64 = shape.iter().product::<u64>()
            * match *dtype {
                "F32" => 4,
                "BF16" | "F16" => 2,
                _ => 8,
            };
        header.insert(
            (*name).to_string(),
            serde_json::json!({"dtype": dtype, "shape": shape, "data_offsets": [offset, offset + size]}),
        );
        offset += size;
    }
    header.insert("__metadata__".to_string(), serde_json::json!({"format": "pt"}));
    let header = serde_json::Value::Object(header).to_string();
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header.as_bytes());
    bytes.resize(bytes.len() + offset as usize, 0);
    bytes
}

/// A catalog entry `id` over `files` (relative path, bytes), served by [`FakeFetch`] at `https://models.test/<path>`.
fn entry(id: &str, files: &[(&str, &[u8])]) -> CatalogEntry {
    let files: Vec<serde_json::Value> = files
        .iter()
        .map(|(path, bytes)| {
            serde_json::json!({"path": path, "url": format!("https://models.test/{path}"),
                               "sha256": sha(bytes), "size": bytes.len()})
        })
        .collect();
    let text = serde_json::json!({"models": [{
        "id": id, "mode": "chat", "script": "component://test/ml/x.js", "files": files,
        "licence": {"code": "MIT", "weights": "MIT"}, "attribution": "test", "working_memory_mb": 1
    }]})
    .to_string();
    let catalog = Catalog::parse(&text, "test").expect("catalog");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    catalog.models.into_iter().next().expect("an entry")
}

/// Serves bytes by URL; honours ranges unless told not to, and can fail after a number of bytes.
struct FakeFetch {
    files: HashMap<String, Vec<u8>>,
    ranges: bool,
    fail_after: RefCell<Option<usize>>,
    requests: RefCell<Vec<(String, u64)>>,
}

impl FakeFetch {
    fn new(files: &[(&str, &[u8])]) -> FakeFetch {
        FakeFetch {
            files: files
                .iter()
                .map(|(path, bytes)| (format!("https://models.test/{path}"), bytes.to_vec()))
                .collect(),
            ranges: true,
            fail_after: RefCell::new(None),
            requests: RefCell::new(Vec::new()),
        }
    }
}

impl Fetch for FakeFetch {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        self.requests.borrow_mut().push((url.to_string(), offset));
        let body = self.files.get(url).ok_or_else(|| format!("404 {url}"))?;
        let from = if self.ranges { offset as usize } else { 0 };
        sink.begin(from as u64).map_err(|e| e.to_string())?;
        let mut sent = 0;
        for chunk in body[from..].chunks(7) {
            if let Some(limit) = *self.fail_after.borrow() {
                if sent + chunk.len() > limit {
                    sink.write(&chunk[..limit - sent]).map_err(|e| e.to_string())?;
                    return Err("connection reset".to_string());
                }
            }
            sink.write(chunk).map_err(|e| e.to_string())?;
            sent += chunk.len();
        }
        Ok(())
    }
}

/// A files location that is no mount point.
fn at(dir: &Path) -> OwnLocation {
    OwnLocation {
        dir: dir.to_path_buf(),
        mount: false,
    }
}

fn store(scratch: &Scratch) -> Store {
    Store::new(scratch.path().join("models"), vec![scratch.path().join("extra")])
}

#[test]
fn a_fetch_lays_out_files_reports_progress_and_verifies() {
    let scratch = Scratch::new("fetch");
    let store = store(&scratch);
    let weights = safetensors(&[("w", "BF16", &[4, 8])]);
    let files: [(&str, &[u8]); 2] = [("model.safetensors", &weights), ("tok/merges.txt", b"a b\nab c\n")];
    let model = entry("tiny", &files);
    assert_eq!(store.status(&model), Status::Missing);
    let fake = FakeFetch::new(&files);
    let mut reports = Vec::new();
    store
        .fetch(&model, &fake, &mut |p| {
            reports.push(p.clone());
            true
        })
        .expect("fetches");
    let last = reports.last().expect("progress");
    assert_eq!(
        (last.done, last.total),
        (model.download_bytes(), model.download_bytes())
    );
    assert_eq!(last.file, "tok/merges.txt");
    assert!(reports.windows(2).all(|w| w[0].done <= w[1].done));
    assert_eq!(store.status(&model), Status::Present);
    store.verify(&model).expect("verifies");
    let listed = store.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, "tiny");
    let paths: Vec<&str> = listed[0].files.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, ["model.safetensors", "tok/merges.txt"]);
    assert!(!listed[0].partial);
    // A second fetch finds everything right and asks for nothing.
    fake.requests.borrow_mut().clear();
    store.fetch(&model, &fake, &mut |_| true).expect("again");
    assert!(fake.requests.borrow().is_empty());
    // The memory need: the bf16 weights at f32 on a CPU, at bf16 when asked, plus the working memory.
    let need = store.need(&model, HeldOn::Cpu);
    assert_eq!(need.weights_bytes, 4 * 8 * 4);
    assert_eq!(need.working_bytes, 1024 * 1024);
    assert!(need.exact);
    // with `quantize`, a matrix of 8 features is not whole blocks of 32: at f32 still; nothing changes on a GPU
    let mut quantized = model.clone();
    quantized.settings = serde_json::json!({"quantize": "q8_0"});
    assert_eq!(store.need(&quantized, HeldOn::Cpu).weights_bytes, 4 * 8 * 4);
    assert_eq!(
        store.need(&quantized, HeldOn::Gpu).weights_bytes,
        store.need(&model, HeldOn::Gpu).weights_bytes
    );
    let path = store.file_path("tiny", "model.safetensors").expect("path");
    // read-only once checked (Unix), so a copy over a loaded model's mapped file fails rather than faulting it; the
    // store still removes it (an unlink)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o444);
        // a file fetched before the store did this is made read-only when it verifies
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("writable");
        store.verify(&model).expect("verifies");
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o444);
    }
    assert_eq!(weight_bytes(&path, Some("bf16"), true).expect("bf16"), 4 * 8 * 2);
    assert_eq!(weight_bytes(&path, None, false).expect("own"), 4 * 8 * 2);
    store.remove("tiny").expect("removes");
    assert!(store.list().is_empty());
    assert!(!store.need(&model, HeldOn::Cpu).exact);
}

/// With `quantize` on candle's CPU a linear weight is held only at q8_0 (34 bytes a block of 32), a token or codec
/// table at the file's dtype, a table that is also the output head (no `lm_head` beside it) at both, and the rest at
/// the load's; on a GPU nothing changes. A file's `only` and `quantize: false`
/// count it as its script loads it.
#[test]
fn a_quantized_need_counts_what_the_scripts_hold() {
    let scratch = Scratch::new("need-q8");
    let q8 = |n: u64| n / 32 * 34;
    let measure = |file: &str, tensors: &[(&str, &str, &[u64])], on: HeldOn, quantize: bool, load: &FileLoad| {
        let path = scratch.path().join(file);
        std::fs::write(&path, safetensors(tensors)).expect("writes");
        weight_bytes_with(&path, None, on, quantize, load).expect("measures")
    };
    let all = FileLoad::default();
    // only the CPU quantizes
    assert!(HeldOn::Cpu.quantizes() && !HeldOn::Gpu.quantizes() && HeldOn::Cpu.is_cpu());
    // a head of its own: the table at bf16, the head and the linear at q8_0, the norm at f32
    let headed: &[(&str, &str, &[u64])] = &[
        ("model.layers.0.mlp.up_proj.weight", "BF16", &[4, 64]),
        ("model.embed_tokens.weight", "BF16", &[8, 64]),
        ("lm_head.weight", "BF16", &[8, 64]),
        ("model.norm.weight", "BF16", &[64]),
    ];
    let candle = measure("headed.safetensors", headed, HeldOn::Cpu, true, &all);
    assert_eq!(candle, q8(256) + 512 * 2 + q8(512) + 64 * 4);
    let f32 = (256 + 512 + 512 + 64) * 4;
    assert_eq!(
        measure("headed.safetensors", headed, HeldOn::Cpu, false, &all),
        f32,
        "not asked"
    );
    assert_eq!(
        measure("headed.safetensors", headed, HeldOn::Gpu, true, &all),
        f32 / 2,
        "a GPU: the file's"
    );
    // `quantize_gpu` is the GPU's alone, and a row that is not whole blocks of 256 stays dense
    let path = scratch.path().join("headed.safetensors");
    let gpu = |blocks: &str| Quantized::of(&serde_json::json!({"quantize_gpu": blocks}));
    let held = |on: HeldOn, blocks: &str| weight_bytes_with(&path, None, on, gpu(blocks), &all).expect("measures");
    assert_eq!(held(HeldOn::Gpu, "q8_0"), q8(256) + 512 * 2 + q8(512) + 64 * 2);
    assert_eq!(held(HeldOn::Cpu, "q8_0"), f32);
    assert_eq!(held(HeldOn::Gpu, "q4_k"), f32 / 2);
    let wide: &[(&str, &str, &[u64])] = &[("a.weight", "BF16", &[4, 256])];
    std::fs::write(&path, safetensors(wide)).expect("writes");
    assert_eq!(held(HeldOn::Gpu, "q4_k"), 4 * 144);
    // a GPU without bf16 holds a table at f32, or at the f16 its script loads it at there
    let table: &[(&str, &str, &[u64])] = &[("model.embed_tokens.weight", "BF16", &[8, 64])];
    std::fs::write(&path, safetensors(table)).expect("writes");
    let vulkan = LoadOn {
        held: HeldOn::Gpu,
        class: Some("vulkan"),
        bf16: false,
    };
    let half = FileLoad {
        dtype_on: [("vulkan".to_string(), "f16".to_string())].into(),
        ..FileLoad::default()
    };
    let on_vulkan = |load: &FileLoad| weight_bytes_on(&path, None, vulkan, gpu("q8_0"), load).expect("measures");
    assert_eq!(on_vulkan(&all), 512 * 4 + q8(512));
    assert_eq!(on_vulkan(&half), 512 * 2 + q8(512));
    // tied: the table at bf16 and the head made of it at q8_0
    let tied: &[(&str, &str, &[u64])] = &[
        ("thinker.model.embed_tokens.weight", "BF16", &[8, 64]),
        ("thinker.model.norm.weight", "BF16", &[64]),
    ];
    assert_eq!(
        measure("tied.safetensors", tied, HeldOn::Cpu, true, &all),
        512 * 2 + q8(512) + 64 * 4
    );
    // the TTS's tables, held at bf16; an "embed" that is no table (a codebook) is a matrix as any other
    let tables: &[(&str, &str, &[u64])] = &[
        ("talker.model.text_embedding.weight", "BF16", &[4, 64]),
        ("talker.code_predictor.model.codec_embedding.3.weight", "BF16", &[4, 64]),
        ("quantizer.codebook.embed_sum", "BF16", &[4, 64]),
        ("talker.codec_head.weight", "BF16", &[4, 64]),
    ];
    assert_eq!(
        measure("tables.safetensors", tables, HeldOn::Cpu, true, &all),
        256 * 2 * 2 + q8(256) * 2
    );
    // a codec loaded dense and only its decoder
    let codec: &[(&str, &str, &[u64])] = &[
        ("decoder.proj.weight", "F32", &[4, 64]),
        ("decoder.codebook.embedding_sum", "F32", &[4, 64]),
        ("encoder.proj.weight", "F32", &[4, 64]),
    ];
    let decoder = FileLoad {
        only: Some("decoder.".to_string()),
        quantize: false,
        ..FileLoad::default()
    };
    assert_eq!(
        measure("codec.safetensors", codec, HeldOn::Cpu, true, &decoder),
        512 * 4
    );
    assert_eq!(
        measure("codec.safetensors", codec, HeldOn::Cpu, true, &all),
        q8(256) * 3,
        "as a quantizing load of it all would hold it"
    );
}

/// On a GPU a file counts at the dtype its script loads it at there (plans/archive/ML-Helper.md H-6): the file's own,
/// its rules' (an f16 asked loaded at f32, f32 on a device class with none asked, a codec always at f32), and f32 for
/// bf16 on a GPU without it.
#[test]
fn a_gpu_need_counts_the_dtype_the_script_loads_at() {
    let scratch = Scratch::new("need-gpu");
    let talker: &[(&str, &str, &[u64])] = &[
        ("talker.model.layers.0.mlp.up_proj.weight", "BF16", &[4, 64]),
        ("talker.model.norm.weight", "BF16", &[64]),
    ];
    let path = scratch.path().join("talker.safetensors");
    std::fs::write(&path, safetensors(talker)).expect("writes");
    let numel = 256 + 64;
    let rules = FileLoad {
        dtype_instead: [("f16".to_string(), "f32".to_string())].into(),
        dtype_on: [("vulkan-integrated".to_string(), "f32".to_string())].into(),
        ..FileLoad::default()
    };
    let gpu = |class: &'static str, bf16: bool| LoadOn {
        held: HeldOn::Gpu,
        class: Some(class),
        bf16,
    };
    let measure = |dtype: Option<&str>, on: LoadOn<'_>, load: &FileLoad| {
        weight_bytes_on(&path, dtype, on, false, load).expect("measures")
    };
    assert_eq!(measure(None, gpu("cuda", true), &rules), numel * 2, "the file's bf16");
    assert_eq!(
        measure(None, gpu("vulkan-integrated", true), &rules),
        numel * 4,
        "f32 on the class's rule"
    );
    assert_eq!(
        measure(Some("f16"), gpu("cuda", true), &rules),
        numel * 4,
        "f16 asked, f32 loaded"
    );
    assert_eq!(measure(Some("f16"), gpu("cuda", true), &FileLoad::default()), numel * 2);
    assert_eq!(
        measure(Some("bf16"), gpu("vulkan-integrated", true), &rules),
        numel * 2,
        "asked wins"
    );
    assert_eq!(
        measure(None, gpu("vulkan", false), &rules),
        numel * 4,
        "no bf16 on the GPU"
    );
    assert_eq!(measure(None, gpu("vulkan", true), &rules), numel * 2);
    let codec = FileLoad {
        dtype: Some("f32".to_string()),
        ..FileLoad::default()
    };
    assert_eq!(
        measure(Some("bf16"), gpu("cuda", true), &codec),
        numel * 4,
        "always f32"
    );
    assert_eq!(
        measure(None, HeldOn::Cpu.into(), &rules),
        numel * 4,
        "the CPU at f32 as before"
    );
    assert_eq!(device_class(crate::device::DeviceKind::Cuda(1), false), Some("cuda"));
    assert_eq!(
        device_class(crate::device::DeviceKind::Vulkan(0), false),
        Some("vulkan")
    );
    assert_eq!(
        device_class(crate::device::DeviceKind::Vulkan(1), true),
        Some("vulkan-integrated")
    );
    assert_eq!(device_class(crate::device::DeviceKind::Auto, false), None);
}

#[test]
fn a_stopped_fetch_resumes_where_it_stopped() {
    let scratch = Scratch::new("resume");
    let store = store(&scratch);
    let big: Vec<u8> = (0..200u8).collect();
    let files: [(&str, &[u8]); 1] = [("model.gguf", &big)];
    let model = entry("resume", &files);
    let fake = FakeFetch::new(&files);
    *fake.fail_after.borrow_mut() = Some(50);
    let err = store.fetch(&model, &fake, &mut |_| true).expect_err("reset");
    assert!(err.to_string().contains("connection reset"), "{err}");
    assert_eq!(store.status(&model), Status::Partial { have: 50, need: 200 });
    assert!(store.list()[0].partial);
    *fake.fail_after.borrow_mut() = None;
    store.fetch(&model, &fake, &mut |_| true).expect("resumes");
    assert_eq!(fake.requests.borrow().last().map(|r| r.1), Some(50));
    store.verify(&model).expect("whole");
    // A server that ignores the range sends it all again, and the part starts over.
    std::fs::remove_file(store.file_path("resume", "model.gguf").expect("path")).expect("rm");
    scratch.write("models/resume/model.gguf.part", &big[..120]);
    let mut whole = FakeFetch::new(&files);
    whole.ranges = false;
    store.fetch(&model, &whole, &mut |_| true).expect("refetches");
    assert_eq!(whole.requests.borrow()[0].1, 120);
    store.verify(&model).expect("whole again");
    // Stopping from the progress callback keeps what arrived.
    store.remove("resume").expect("rm");
    let err = store
        .fetch(&model, &fake, &mut |p| p.file_done < 30)
        .expect_err("stopped");
    assert!(matches!(err, StoreError::Cancelled { .. }), "{err}");
    assert!(matches!(store.status(&model), Status::Partial { have, .. } if have >= 30));
}

#[test]
fn a_mismatch_is_removed_and_refused() {
    let scratch = Scratch::new("mismatch");
    let store = store(&scratch);
    let good = b"{\"a\": 1}".to_vec();
    let files: [(&str, &[u8]); 1] = [("config.json", &good)];
    let model = entry("bad", &files);
    let evil: [(&str, &[u8]); 1] = [("config.json", b"{\"a\": 2}")];
    let fake = FakeFetch::new(&evil);
    let err = store.fetch(&model, &fake, &mut |_| true).expect_err("mismatch");
    assert!(matches!(err, StoreError::Mismatch { .. }), "{err}");
    assert!(err.to_string().contains("removed"), "{err}");
    let dir = store.model_dir("bad").expect("dir");
    assert!(!dir.join("config.json").exists() && !dir.join("config.json.part").exists());
    // Verify removes a file changed in place and names one missing.
    let weights = safetensors(&[("w", "F32", &[2])]);
    let files: [(&str, &[u8]); 3] = [("a.safetensors", &weights), ("b.json", b"{}"), ("c.txt", b"c")];
    let model = entry("changed", &files);
    store
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect("fetch");
    scratch.write("models/changed/a.safetensors", &vec![1u8; weights.len()]);
    scratch.write("models/changed/b.json", b"{ }");
    std::fs::remove_file(store.file_path("changed", "c.txt").expect("c")).expect("rm");
    let StoreError::Verify { missing, removed, .. } = store.verify(&model).expect_err("changed") else {
        panic!("a verify error");
    };
    assert_eq!(missing, ["c.txt"]);
    assert_eq!(removed.len(), 2);
    assert!(
        removed[0].1.contains("SHA-256") && removed[1].1.contains("bytes"),
        "{removed:?}"
    );
    assert!(!store.file_path("changed", "a.safetensors").expect("a").exists());
}

#[test]
fn a_fetch_needs_the_disk_space_first() {
    let scratch = Scratch::new("space");
    let store = store(&scratch).with_free_space(Arc::new(|_| Some(100)));
    let big = vec![7u8; 1000];
    let files: [(&str, &[u8]); 1] = [("model.gguf", &big)];
    let model = entry("big", &files);
    let fake = FakeFetch::new(&files);
    let err = store.fetch(&model, &fake, &mut |_| true).expect_err("no space");
    assert!(
        matches!(
            err,
            StoreError::DiskSpace {
                need: 1000,
                free: 100,
                ..
            }
        ),
        "{err}"
    );
    assert!(
        err.to_string()
            .starts_with("model 'big': not enough disk space: the fetch needs"),
        "{err}"
    );
    assert!(fake.requests.borrow().is_empty());
    // A part already there counts toward what is needed.
    scratch.write("models/big/model.gguf.part", &big[..950]);
    store.fetch(&model, &fake, &mut |_| true).expect("50 bytes fit");
    assert!(free_space(scratch.path()).is_some_and(|free| free > 0));
}

/// A catalog model with a files location of its own is read, checked, fetched and removed there in place of its
/// directory in the store, held to it as the store's are to the store, and never made; only the catalog's files are
/// listed or removed there, and a file there that is not the catalog's is never replaced or removed. The store's clones
/// see it.
#[test]
fn a_files_location_of_its_own_takes_the_place_of_the_store() {
    let scratch = Scratch::new("own-files");
    let store = store(&scratch);
    let weights = safetensors(&[("w", "F32", &[2, 2])]);
    let files: [(&str, &[u8]); 2] = [("model.safetensors", &weights), ("tok/vocab.txt", b"a\nb\n")];
    let model = entry("big", &files);
    let own = scratch.path().join("disk/big-model");
    // a location not there is not made by a fetch (a disk not mounted)
    assert!(store.set_files_location(&model, Some(Ok(at(&own)))));
    assert!(
        !store.set_files_location(&model, Some(Ok(at(&own)))),
        "the same again changes nothing"
    );
    let refused = store
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect_err("not there");
    assert!(refused.to_string().contains("not a directory"), "{refused}");
    assert!(!own.exists());
    std::fs::create_dir_all(&own).expect("own");
    std::fs::write(own.join("notes.txt"), "the owner's").expect("notes");
    let clone = store.clone();
    assert_eq!(clone.model_dir("big").expect("dir"), own, "clones share the locations");
    assert_eq!(clone.files_locations(), std::slice::from_ref(&own));
    clone
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect("fetches into its own location");
    assert!(own.join("tok/vocab.txt").is_file());
    assert!(!scratch.path().join("models/big").exists(), "nothing in the store");
    assert_eq!(store.status(&model), Status::Present);
    store.verify(&model).expect("verifies there");
    let listed = store.list();
    assert_eq!((listed.len(), listed[0].id.as_str(), &listed[0].dir), (1, "big", &own));
    let names: Vec<&str> = listed[0].files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        ["model.safetensors", "tok/vocab.txt"],
        "the catalog's files alone"
    );
    // a file there that is not the catalog's is the admin's: reported by verify, never removed or replaced
    // replaced, as an admin replaces a file the store made read-only
    std::fs::remove_file(own.join("tok/vocab.txt")).expect("replace");
    std::fs::write(own.join("tok/vocab.txt"), b"a\nc\n").expect("changed");
    let Err(StoreError::Verify { kept, removed, .. }) = store.verify(&model) else {
        panic!("not the catalog's");
    };
    assert_eq!((kept.len(), removed.len()), (1, 0));
    assert!(own.join("tok/vocab.txt").is_file(), "left in place");
    let refused = store
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect_err("not replaced");
    assert!(refused.to_string().contains("not replaced"), "{refused}");
    assert_eq!(std::fs::read(own.join("tok/vocab.txt")).unwrap(), b"a\nc\n");
    // Remove takes the catalog's files alone: the changed one stays, as does the directory and what else is in it
    assert!(store.remove("big").is_err(), "not a directory of the store");
    let kept = store.remove_entry(&model).expect("removes");
    assert_eq!(
        kept.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        ["tok/vocab.txt"]
    );
    assert!(!own.join("model.safetensors").exists() && !own.join(FETCH_LOCK).exists());
    assert!(own.join("tok/vocab.txt").is_file() && own.join("notes.txt").is_file());
    std::fs::remove_file(own.join("tok/vocab.txt")).expect("the admin moves it");
    store
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect("again");
    // a directory inside it linked elsewhere is not followed
    #[cfg(unix)]
    {
        scratch.write("elsewhere/tok/vocab.txt", b"a\nb\n");
        std::fs::remove_dir_all(own.join("tok")).expect("tok");
        std::os::unix::fs::symlink(scratch.path().join("elsewhere/tok"), own.join("tok")).expect("link");
        assert!(matches!(store.verify(&model), Err(StoreError::Outside { .. })));
        assert_ne!(store.status(&model), Status::Present, "not present through the link");
        let listed = store.list();
        assert!(
            listed[0].files.iter().all(|(name, _)| !name.starts_with("tok/")),
            "{listed:?}"
        );
        assert!(store.fetch(&model, &FakeFetch::new(&files), &mut |_| true).is_err());
        std::fs::remove_file(own.join("tok")).expect("unlink");
        store
            .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
            .expect("again");
    }
    // a catalog file there that is a link is none of its files: not present, not verified, not replaced
    #[cfg(unix)]
    {
        scratch.write("elsewhere/vocab.txt", b"a\nb\n");
        std::fs::remove_file(own.join("tok/vocab.txt")).expect("rm");
        std::os::unix::fs::symlink(scratch.path().join("elsewhere/vocab.txt"), own.join("tok/vocab.txt")).expect("ln");
        assert_ne!(store.status(&model), Status::Present);
        let Err(StoreError::Verify { kept, .. }) = store.verify(&model) else {
            panic!("a link");
        };
        assert!(kept[0].1.contains("symbolic link"), "{kept:?}");
        assert!(store.fetch(&model, &FakeFetch::new(&files), &mut |_| true).is_err());
        std::fs::remove_file(own.join("tok/vocab.txt")).expect("unlink");
        store
            .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
            .expect("again");
    }
    // set as a mount point, and nothing mounted on it now: nothing is downloaded into it
    assert!(!is_mount_point(&own));
    std::fs::remove_file(own.join("model.safetensors")).expect("rm");
    store.set_files_location(
        &model,
        Some(Ok(OwnLocation {
            dir: own.clone(),
            mount: true,
        })),
    );
    let unmounted = store
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect_err("not mounted");
    assert!(unmounted.to_string().contains("nothing is mounted"), "{unmounted}");
    assert!(!own.join("model.safetensors").exists());
    #[cfg(target_os = "linux")]
    assert!(is_mount_point(Path::new("/proc")));
    // refused: no files at all, never the store's; what is left in the store is still seen and removed
    scratch.write("models/big/model.safetensors", &weights);
    assert!(store.set_files_location(&model, Some(Err("not mounted".to_string()))));
    assert_eq!(store.files_refused("big").as_deref(), Some("not mounted"));
    assert!(matches!(store.model_dir("big"), Err(StoreError::FilesLocation { .. })));
    assert_eq!(store.status(&model), Status::Missing);
    assert!(store.fetch(&model, &FakeFetch::new(&files), &mut |_| true).is_err());
    assert!(store.files_locations().is_empty());
    assert!(matches!(store.status_in_store(&model), Status::Partial { .. }));
    assert_eq!(
        store.list().iter().map(|model| model.id.as_str()).collect::<Vec<_>>(),
        ["big"]
    );
    store.remove("big").expect("what is left in the store");
    assert_eq!(store.status_in_store(&model), Status::Missing);
    // cleared, it is the store's directory again
    assert!(store.set_files_location(&model, None));
    assert_eq!(clone.model_dir("big").expect("dir"), scratch.path().join("models/big"));
}

/// What the store needs of a model's own files location: not the store or above it, not in another model's directory
/// there or its `.kernels`, not another model's location (in one or holding one); one already in the store or a model
/// root is nothing more for the helper to read.
#[test]
fn a_files_location_keeps_clear_of_the_store_and_the_other_models() {
    let scratch = Scratch::new("own-use");
    for dir in [
        "models/other/sub",
        "models/.kernels",
        "models/big-disk",
        "extra/big",
        "disk/a/b",
    ] {
        std::fs::create_dir_all(scratch.path().join(dir)).unwrap();
    }
    let store = store(&scratch);
    let real = |path: &str| scratch.path().join(path).canonicalize().unwrap();
    let is_model = |id: &str| id == "other";
    let refused = |path: &str, why: &str| {
        let error = store.check_files_use("big", &real(path), is_model).expect_err(path);
        assert!(error.contains(why), "{path}: {error}");
    };
    refused("models", "models location");
    refused(".", "models location");
    refused("models/other/sub", "models location's other");
    refused("models/.kernels", "models location's .kernels");
    store
        .check_files_use("big", &real("models/big-disk"), is_model)
        .expect("a directory of its own there");
    store
        .check_files_use("big", &real("disk/a"), is_model)
        .expect("elsewhere");
    let other = entry("other", &[("model.safetensors", b"x")]);
    store.set_files_location(&other, Some(Ok(at(&real("disk/a")))));
    refused("disk/a", "model other");
    refused("disk/a/b", "model other");
    refused("disk", "model other");
    // in the store or a model root, the helper reads it already
    let big = entry("big", &[("model.safetensors", b"x")]);
    store.set_files_location(&big, Some(Ok(at(&real("extra/big")))));
    assert_eq!(store.files_locations(), [real("disk/a")]);
}

#[test]
fn pickles_and_paths_outside_the_roots_are_refused() {
    let scratch = Scratch::new("outside");
    let store = store(&scratch);
    let mut model = entry("pickle", &[("model.safetensors", b"x")]);
    model.files[0].path = "pytorch_model.bin".to_string();
    let err = store
        .fetch(&model, &FakeFetch::new(&[]), &mut |_| true)
        .expect_err("pickle");
    assert!(err.to_string().contains("pickle"), "{err}");
    let mut model = entry("escape", &[("model.safetensors", b"x")]);
    model.files[0].path = "../../escape.safetensors".to_string();
    assert!(store.fetch(&model, &FakeFetch::new(&[]), &mut |_| true).is_err());
    assert!(store.model_dir("../x").is_err() && store.remove("..").is_err());
    // A directory linked out of the store is not followed.
    scratch.write("elsewhere/model.safetensors", &safetensors(&[("w", "F32", &[1])]));
    std::fs::create_dir_all(scratch.path().join("models")).expect("models");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(scratch.path().join("elsewhere"), scratch.path().join("models/linked"))
            .expect("link");
        let err = store
            .inspect_hand_model(&scratch.path().join("models/linked"))
            .expect_err("linked out");
        assert!(matches!(err, StoreError::Outside { .. }), "{err}");
        let linked = entry("linked", &[("model.safetensors", b"x")]);
        assert!(matches!(store.verify(&linked), Err(StoreError::Outside { .. })));
    }
    assert!(store.allowed(&scratch.path().join("elsewhere")).is_err());
    assert!(store.allowed(Path::new("/etc")).is_err());
}

#[test]
fn a_model_added_by_hand_and_its_script_confirmed() {
    let scratch = Scratch::new("hand");
    let store = store(&scratch);
    scratch.write(
        "extra/mine/model-00001-of-00002.safetensors",
        &safetensors(&[("a", "F32", &[3])]),
    );
    scratch.write(
        "extra/mine/model-00002-of-00002.safetensors",
        &safetensors(&[("b", "F16", &[5])]),
    );
    scratch.write(
        "extra/mine/model.safetensors.index.json",
        br#"{"weight_map": {"a": "model-00001-of-00002.safetensors", "b": "model-00002-of-00002.safetensors"}}"#,
    );
    scratch.write("extra/mine/run.js", b";({load: (w, c) => ({}), embed: () => []})");
    scratch.write("extra/mine/training_args.bin", b"pickle");
    let found = store
        .inspect_hand_model(&scratch.path().join("extra/mine"))
        .expect("a model");
    assert_eq!(found.dir, scratch.path().join("extra/mine"));
    let names = |paths: &[PathBuf]| -> Vec<String> {
        paths
            .iter()
            .map(|p| p.file_name().expect("name").to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(names(&found.weights), ["model.safetensors.index.json"]);
    assert_eq!(names(&found.refused), ["training_args.bin"]);
    assert_eq!(found.scripts.len(), 1);
    let need = need_of_files(&found.weights, None, true, 10).expect("need");
    assert_eq!((need.weights_bytes, need.total()), (3 * 4 + 5 * 4, 3 * 4 + 5 * 4 + 10));
    let script = &found.scripts[0];
    assert_eq!(store.hash_script(&script.path).expect("hash"), script.sha256);
    store
        .check_confirmed(&script.path, &script.sha256)
        .expect("as confirmed");
    scratch.write("extra/mine/run.js", b";({load: () => fetch('http://x')})");
    let err = store
        .check_confirmed(&script.path, &script.sha256)
        .expect_err("changed");
    assert!(err.to_string().contains("confirm it again"), "{err}");
    // A single weight file is a model too; a directory with none is not.
    let one = store
        .inspect_hand_model(&scratch.path().join("extra/mine/model-00001-of-00002.safetensors"))
        .expect("a file");
    assert_eq!(names(&one.weights), ["model-00001-of-00002.safetensors"]);
    scratch.write("extra/empty/readme.txt", b"x");
    assert!(matches!(
        store.inspect_hand_model(&scratch.path().join("extra/empty")),
        Err(StoreError::NoModel { .. })
    ));
    assert!(store
        .hash_script(&scratch.path().join("extra/empty/readme.txt"))
        .is_err());
}

/// The model directories `hf download --local-dir` made in the main checkout, found from this crate upward (a worktree
/// is inside the main checkout).
fn find_up(rel: &str) -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join(rel))
        .find(|p| p.exists())
}

#[test]
#[ignore = "needs runtime/models/qwen3-embedding-0.6b and target/ml-ref/model-files.txt"]
fn the_hf_layout_verifies_against_a_catalog_entry() {
    let listing =
        std::fs::read_to_string(find_up("target/ml-ref/model-files.txt").expect("model-files.txt")).expect("read");
    let models = find_up("runtime/models/qwen3-embedding-0.6b").expect("the model");
    let location = models.parent().expect("models").to_path_buf();
    let files: Vec<serde_json::Value> = listing
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (sha, size, path) = (parts.next()?, parts.next()?, parts.next()?);
            let path = path.strip_prefix("./qwen3-embedding-0.6b/")?;
            Some(serde_json::json!({"path": path, "sha256": sha, "size": size.parse::<u64>().ok()?}))
        })
        .collect();
    assert!(files.len() >= 10, "{files:?}");
    let text = serde_json::json!({"format": 1, "models": [{
        "id": "qwen3-embedding-0.6b", "mode": "embed", "script": "component://framework/ml/qwen3_embed.js",
        "repository": "Qwen/Qwen3-Embedding-0.6B", "revision": "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3",
        "files": files, "licence": {"code": "Apache-2.0", "weights": "Apache-2.0"},
        "attribution": "Qwen3-Embedding, the Qwen team (Apache-2.0)", "embedding": {"dims": 1024}
    }]})
    .to_string();
    let catalog = Catalog::parse(&text, "model-files.txt").expect("catalog");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let model = &catalog.models[0];
    let store = Store::new(location, Vec::new());
    assert_eq!(store.status(model), Status::Present);
    store.verify(model).expect("the hf layout verifies");
    let listed = store.list();
    let mine = listed.iter().find(|m| m.id == model.id).expect("listed");
    assert!(
        mine.files.iter().all(|(p, _)| !p.starts_with(".cache")),
        "{:?}",
        mine.files
    );
    // bf16 on disk, f32 on a CPU: twice the file.
    let need = store.need(model, HeldOn::Cpu);
    assert!(need.exact);
    let file = model.weight_files().next().expect("weights").size;
    assert!(
        need.weights_bytes > file * 19 / 10,
        "{} for a file of {file}",
        need.weights_bytes
    );
}

/// The framework's catalog against the models downloaded here (`hf download` into the main checkout's
/// `runtime/models`): `MOQUI_ML_VERIFY_MODELS` (comma separated ids; the 1.7B speech models when unset) each present
/// and checked by size and SHA-256 as `moqui models verify` does, changing nothing (`Store::verify` would remove a file
/// that does not match).
#[test]
#[ignore = "needs the models in runtime/models; reads every byte of them"]
fn the_framework_catalog_verifies_against_the_downloaded_models() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml/catalog.json");
    let catalog = Catalog::parse(&std::fs::read_to_string(path).expect("the catalog"), "framework").expect("parses");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let ids = std::env::var("MOQUI_ML_VERIFY_MODELS")
        .unwrap_or_else(|_| "qwen3-asr-1.7b,qwen3-tts-1.7b-customvoice".to_string());
    for id in ids.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        let model = catalog.get(id).unwrap_or_else(|| panic!("{id} is in the catalog"));
        let dir = find_up(&format!("runtime/models/{id}")).unwrap_or_else(|| panic!("runtime/models/{id}"));
        let store = Store::new(dir.parent().expect("models").to_path_buf(), Vec::new());
        assert_eq!(store.status(model), Status::Present, "{id}");
        for file in &model.files {
            let path = store.file_path(id, &file.path).expect("inside the store");
            assert_eq!(
                std::fs::metadata(&path).expect("there").len(),
                file.size,
                "{id} {}",
                file.path
            );
            assert_eq!(sha256_file(&path).expect("read"), file.sha256, "{id} {}", file.path);
        }
        println!(
            "{id}: {} files, {} bytes, verified",
            model.files.len(),
            model.download_bytes()
        );
    }
}

/// A fetch that tries to fetch the same model again from inside its own body.
struct Reentrant<'a> {
    store: &'a Store,
    entry: &'a CatalogEntry,
    inner: FakeFetch,
    second: RefCell<Option<String>>,
}

impl Fetch for Reentrant<'_> {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        if self.second.borrow().is_none() {
            let again = self.store.fetch(self.entry, &self.inner, &mut |_| true);
            *self.second.borrow_mut() = Some(again.map_or_else(|e| e.to_string(), |()| "fetched".to_string()));
        }
        self.inner.get(url, offset, sink)
    }
}

#[test]
fn a_part_that_is_a_link_is_replaced_and_one_model_fetches_once_at_a_time() {
    let scratch = Scratch::new("partlink");
    let store = store(&scratch);
    let body = b"merges".to_vec();
    let files: [(&str, &[u8]); 1] = [("merges.txt", &body)];
    let model = entry("linked-part", &files);
    let target = scratch.write("outside.txt", b"keep me");
    std::fs::create_dir_all(scratch.path().join("models/linked-part")).expect("dir");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, scratch.path().join("models/linked-part/merges.txt.part")).expect("link");
    store
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect("fetches");
    assert_eq!(
        std::fs::read(&target).expect("target"),
        b"keep me",
        "the link was not written through"
    );
    store.verify(&model).expect("verifies");
    store.remove("linked-part").expect("rm");
    // a directory at the part's name is not the store's to remove: the fetch is refused, the directory kept
    std::fs::create_dir_all(scratch.path().join("models/linked-part/merges.txt.part/inside")).expect("part dir");
    let refused = store
        .fetch(&model, &FakeFetch::new(&files), &mut |_| true)
        .expect_err("a directory");
    assert!(refused.to_string().contains("is not a file"), "{refused}");
    assert!(scratch
        .path()
        .join("models/linked-part/merges.txt.part/inside")
        .is_dir());
    store.remove("linked-part").expect("rm");
    let reentrant = Reentrant {
        store: &store,
        entry: &model,
        inner: FakeFetch::new(&files),
        second: RefCell::new(None),
    };
    store.fetch(&model, &reentrant, &mut |_| true).expect("the first fetch");
    let second = reentrant.second.borrow().clone().expect("tried");
    assert!(second.contains("already running"), "{second}");
    // A file's hash is memoized by its identity, and a change of it is seen.
    let path = store.file_path("linked-part", "merges.txt").expect("path");
    assert_eq!(sha256_memo(&path).expect("memo"), sha(&body));
    std::thread::sleep(std::time::Duration::from_millis(5));
    // written in place (the store left it read-only)
    let mut writable = std::fs::metadata(&path).expect("meta").permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    writable.set_readonly(false);
    std::fs::set_permissions(&path, writable).expect("writable");
    std::fs::write(&path, b"MERGES").expect("changed");
    assert_eq!(sha256_memo(&path).expect("memo"), sha(b"MERGES"));
}

#[test]
#[cfg(unix)]
fn a_duplicate_descriptor_does_not_extend_a_store_lock() {
    let scratch = Scratch::new("store-duplicate");
    let store = store(&scratch);
    let model = entry("locked", &[("config.json", b"{}")]);
    let dir = store.model_dir(&model.id).unwrap();
    fs::create_dir_all(&dir).unwrap();

    // A concurrent process launch can hold the same open file description between fork and exec.
    // Keep a duplicate open past the guard's lifetime without depending on process timing.
    let check = |take: &dyn Fn() -> Result<StoreLock, StoreError>| {
        let guard = take().unwrap();
        let duplicate = guard.0.try_clone().unwrap();
        assert!(matches!(
            take(),
            Err(StoreError::Busy { .. } | StoreError::Cancelled { .. })
        ));
        drop(guard);
        let _next = take().expect("the store operation released its lock");
        drop(duplicate);
    };
    check(&|| shared::model_lock(&store, &model.id));
    check(&|| lock_fetch(&dir, &model.id));
    check(&|| shared::hash_lock(&store, &model.files[0], &model.id, || false));
}

#[test]
fn a_fetch_another_process_holds_is_busy_and_the_lock_is_left_out_of_the_listing() {
    let scratch = Scratch::new("store-lock");
    let store = store(&scratch);
    let bytes: &[u8] = b"{\"a\": 1}";
    let model = entry("locked", &[("config.json", bytes)]);
    let fetch = FakeFetch::new(&[("config.json", bytes)]);
    // another process's lock: a second open file description of the lock file, as moqui models fetch would hold it
    let dir = store.model_dir("locked").expect("dir");
    fs::create_dir_all(&dir).expect("mkdir");
    let other = File::create(dir.join(FETCH_LOCK)).expect("lock file");
    other.try_lock().expect("the other holder takes the lock");
    let busy = store.fetch(&model, &fetch, &mut |_| true).unwrap_err();
    assert!(matches!(busy, StoreError::Busy { .. }), "{busy}");
    assert!(
        fetch.requests.borrow().is_empty(),
        "nothing was fetched while it was held"
    );
    other.unlock().expect("unlock");
    store
        .fetch(&model, &fetch, &mut |_| true)
        .expect("fetches once the lock is free");
    let listed = store.list();
    assert_eq!(
        listed[0].files,
        [("config.json".to_string(), bytes.len() as u64)],
        "the lock file is hidden"
    );
}

#[test]
fn a_vision_tower_is_fetched_only_when_asked_for_and_goes_with_the_model() {
    let scratch = Scratch::new("vision");
    let store = store(&scratch);
    let body = b"GGUF, as far as the store looks";
    let mut model = entry("sees", &[("m.gguf", body), ("mmproj-F16.gguf", body)]);
    assert!(model.of_vision().is_none());
    model.vision = model.files.pop();
    let fetch = FakeFetch::new(&[("m.gguf", body), ("mmproj-F16.gguf", body)]);
    store.fetch(&model, &fetch, &mut |_| true).unwrap();
    // the model is whole without it, and it is not here
    assert_eq!(store.status(&model), Status::Present);
    assert!(!store.has_vision(&model));
    assert_eq!(fetch.requests.borrow().len(), 1);
    store.verify(&model).unwrap();
    let tower = model.of_vision().unwrap();
    store.fetch(&tower, &fetch, &mut |_| true).unwrap();
    assert!(store.has_vision(&model));
    // what is wrong with it is found with the model's files, and it is removed with them
    let path = store.file_path("sees", "mmproj-F16.gguf").unwrap();
    fs::remove_file(&path).unwrap();
    fs::write(&path, vec![1; body.len()]).unwrap();
    assert!(store.verify(&model).is_err());
    assert!(!store.has_vision(&model));
}

#[test]
fn two_variants_share_one_transfer_and_can_be_removed_independently() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let scratch = Scratch::new("variants");
    let store = store(&scratch);
    let part = b"shared weights" as &[u8];
    let one = entry("large", &[("shard.gguf", part)]);
    let two = entry("small", &[("shards/other.gguf", part)]);
    let requests = AtomicUsize::new(0);
    let both = std::sync::Barrier::new(2);
    std::thread::scope(|threads| {
        for model in [&one, &two] {
            let (requests, both, store) = (&requests, &both, &store);
            threads.spawn(move || {
                let fake = FakeFetch::new(&[("shard.gguf", part), ("shards/other.gguf", part)]);
                both.wait();
                store
                    .fetch(model, &fake, &mut |_| {
                        assert!(matches!(store.remove(&model.id), Err(StoreError::Busy { .. })));
                        true
                    })
                    .unwrap();
                requests.fetch_add(fake.requests.borrow().len(), Ordering::Relaxed);
            });
        }
    });
    assert_eq!(requests.load(Ordering::Relaxed), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = store.file_path("large", "shard.gguf").unwrap().metadata().unwrap();
        assert_eq!(meta.nlink(), 2);
    }
    store.remove_entry(&one).unwrap();
    store.verify(&two).unwrap();
    let fake = FakeFetch::new(&[]);
    let tight = Store::new(store.location(), vec![]).with_free_space(Arc::new(|_| Some(0)));
    tight.fetch(&one, &fake, &mut |_| true).expect("no bytes to download");
    store.remove_entry(&two).unwrap();
    store.verify(&one).unwrap();
    // The hint is not authority. Even replacing with a file of the same length forces a fresh transfer.
    scratch.write("models/large/shard.gguf", &vec![0; part.len()]);
    let fake = FakeFetch::new(&[("shards/other.gguf", part)]);
    store.fetch(&two, &fake, &mut |_| true).unwrap();
    assert_eq!(fake.requests.borrow().len(), 1);
    store.verify(&two).unwrap();
    assert!(store.verify(&one).is_err());
}

#[test]
fn files_used_in_place_are_never_changed_or_shared() {
    let scratch = Scratch::new("in-place");
    let store = store(&scratch);
    let files: [(&str, &[u8]); 1] = [("weights.gguf", b"test")];
    let source = scratch.write("external/weights.gguf", files[0].1);
    let mode = source.metadata().unwrap().permissions();
    let one = entry("first", &files);
    let two = entry("other", &files);
    let fake = FakeFetch::new(&files);
    store.set_files_in_place(&one, Some(Ok(at(source.parent().unwrap()))));
    assert!(store.is_in_place(&one.id));
    store.verify(&one).unwrap();
    assert_eq!(source.metadata().unwrap().permissions(), mode);
    assert!(store.fetch(&one, &fake, &mut |_| true).is_err());
    assert!(store.remove_entry(&one).is_err());
    assert_eq!(source.parent().unwrap().read_dir().unwrap().count(), 1);
    assert_eq!(fs::read(&source).unwrap(), files[0].1);
    store.fetch(&two, &fake, &mut |_| true).unwrap();
    assert_eq!(fake.requests.borrow().len(), 1);
    scratch.write("external/weights.gguf", b"oops");
    assert!(store.verify(&one).is_err());
    store.set_files_in_place(&one, None);
    assert_eq!(store.status(&one), Status::Missing);
    assert_eq!(fs::read(&source).unwrap(), b"oops");
}

#[test]
fn a_transfer_waiting_for_a_shared_file_can_be_cancelled() {
    let scratch = Scratch::new("variant-cancel");
    let store = store(&scratch);
    let model = entry("next", &[("shard.gguf", b"test")]);
    let _locked = shared::hash_lock(&store, &model.files[0], &model.id, || false).unwrap();
    let err = store.fetch(&model, &FakeFetch::new(&[]), &mut |_| false).unwrap_err();
    assert!(matches!(err, StoreError::Cancelled { .. }));
}

/// A file whose setting keeps it on the CPU takes nothing of the GPU, and is counted on a CPU as any other.
#[test]
fn a_gpu_need_leaves_out_a_file_kept_on_the_cpu() {
    let encoder = FileLoad {
        device_setting: Some("encoder_device".to_string()),
        ..FileLoad::default()
    };
    assert!(encoder.on_cpu(&serde_json::json!({"encoder_device": "cpu"})));
    assert!(!encoder.on_cpu(&serde_json::json!({"encoder_device": "cuda:1"})));
    assert!(!encoder.on_cpu(&serde_json::json!({})));
    assert!(!FileLoad::default().on_cpu(&serde_json::json!({"encoder_device": "cpu"})));
}
