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

//! The rest of `ec.ml`'s surface: errors that name the operation, shapes and dtypes and are catchable; members and
//! conversions out; weights inside the model's directory only; tokenizers; `require`; seeded sampling; the logger.

use std::path::PathBuf;

use super::test_util::{js, runtime_with};
use super::LogLevel;

fn testdata(area: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata").join(area)
}

#[test]
fn a_shape_mismatch_names_the_op_shapes_and_dtypes_and_is_catchable() {
    let js = js();
    let message = js.text(
        "try { ec.ml.ones(2, 3).matmul(ec.ml.ones([4, 5], {dtype: 'float16'})); 'no error' } catch (e) { e.message }",
    );
    assert!(
        message.starts_with("matmul (input [2, 3] f32, other [4, 5] f16)"),
        "{message}"
    );
    let add = js.error("ec.ml.ones(2, 3).add(ec.ml.ones(4))");
    assert!(add.starts_with("Error: add (input [2, 3] f32, other [4] f32)"), "{add}");
    let conv = js.error("ec.ml.F.conv1d(ec.ml.ones(1, 3, 8), ec.ml.ones(2, 4, 3))");
    assert!(
        conv.contains("conv1d (input [1, 3, 8] f32, weight [2, 4, 3] f32)"),
        "{conv}"
    );
    assert!(js.error("ec.ml.ones(2).add('x')").starts_with("TypeError: add"));
    assert!(js
        .error("ec.ml.ones(2, 3).transpose(0, 5)")
        .starts_with("RangeError: transpose: dim 5"));
    assert!(js.error("ec.ml.ones(2).to('float8')").contains("unknown device"));
    let einsum = js.error("ec.ml.einsum('ij,jk->ik', ec.ml.ones(2, 3), ec.ml.ones(4, 5))");
    assert!(
        einsum.contains("einsum 'ij,jk->ik'") && einsum.contains("[2, 3] f32"),
        "{einsum}"
    );
}

#[test]
fn members_and_data_out() {
    let js = js();
    assert_eq!(js.text("JSON.stringify(ec.ml.zeros(2, 3).shape)"), "[2,3]");
    assert_eq!(
        js.text("ec.ml.zeros(2).dtype + ' ' + ec.ml.arange(3).dtype + ' ' + ec.ml.zeros(1).device"),
        format!("float32 int64 {}", test_device_name())
    );
    assert_eq!(
        js.number("ec.ml.zeros(2, 3, 4).size(-1) + ec.ml.zeros(2, 3).dim() * 10 + ec.ml.zeros(5).numel() * 100"),
        524.0
    );
    assert_eq!(
        js.text("String(ec.ml.zeros(2, 2).to('float16'))"),
        format!("Tensor(shape=[2, 2], dtype=float16, device={})", test_device_name())
    );
    assert_eq!(
        js.text(
            "[ec.ml.ones(2).to_array(), ec.ml.arange(2).to_array(), ec.ml.ones(1, {dtype: 'int32'}).to_array(),
              ec.ml.ones(1).bool().to_array(), ec.ml.ones(1).half().to_array()]
              .map(a => a.constructor.name).join()"
        ),
        "Float32Array,BigInt64Array,Int32Array,Uint8Array,Float32Array"
    );
    // a GPU without f64 (Metal) refuses it
    if crate::testdata::test_device().supports_dtype(crate::tensor::DType::F64) {
        assert_eq!(
            js.text("ec.ml.ones(1).double().to_array().constructor.name"),
            "Float64Array"
        );
    }
    assert_eq!(
        js.number("ec.ml.tensor(new Float32Array([1, 2, 3, 4]), {shape: [2, 2]}).sum().item()"),
        10.0
    );
    assert_eq!(
        js.text("JSON.stringify(ec.ml.arange(4).view(2, 2).tolist())"),
        "[[0,1],[2,3]]"
    );
    assert_eq!(
        js.text("JSON.stringify(Array.from(ec.ml.tensor(new Float32Array([1.5, -2])).mul(2).to_array()))"),
        "[3,-4]"
    );
    // a sliced typed array crosses with its own offset and length
    assert_eq!(
        js.text("JSON.stringify(ec.ml.tensor(new Float32Array([9, 1, 2, 9]).subarray(1, 3)).tolist())"),
        "[1,2]"
    );
    assert!(js.error("ec.ml.ones(3).item()").contains("one element"));
    assert_eq!(
        js.text("typeof ec.ml.devices()[0].name + ec.ml.devices().some(d => d.default)"),
        "stringtrue"
    );
    // a NaN fill of an integer dtype is candle's 0 on every device (made on the host and converted there)
    assert_eq!(
        js.text(
            "JSON.stringify(['uint8', 'int32', 'int64'].map(d => [ec.ml.full([2], NaN, {dtype: d}).tolist(),
                                                                  ec.ml.full([1], NaN, {dtype: d}).tolist()]))"
        ),
        "[[[0,0],[0]],[[0,0],[0]],[[0,0],[0]]]"
    );
    // fills made on the device right after an operation over no elements read what they were filled with (Burn's
    // fusion on a GPU would join them to the empty block and never write them)
    assert_eq!(
        js.text(
            "const m = ec.ml.ones(2, 4), e = () => m.narrow(0, 0, 0).mul(3);
             JSON.stringify([[e(), ec.ml.ones([1, 4]).tolist()], [e(), ec.ml.zeros([1]).tolist()],
                             [e(), ec.ml.full([1, 4], 5).tolist()], [e(), ec.ml.ones([1, 4]).mul(2).tolist()]]
                            .map(p => p[1]))"
        ),
        "[[[1,1,1,1]],[0],[[5,5,5,5]],[[2,2,2,2]]]"
    );
}

#[test]
fn seeded_random_and_sampling_repeat() {
    let js = js();
    let same = js.text(
        "const a = ec.ml.randn(50, {seed: 3}), b = ec.ml.randn(50, {seed: 3});
         ec.ml.manual_seed(5); const c = ec.ml.rand(4); ec.ml.manual_seed(5); const d = ec.ml.rand(4);
         const m = ec.ml.tensor([0, 0, 1, 3]).multinomial(3, true, {seed: 1});
         const s = ec.ml.tensor([[0, 0, 5], [9, 0, 0]]);
         JSON.stringify([a.eq(b).sum().item(), c.eq(d).sum().item(), m.tolist().every(i => i >= 2),
                         ec.ml.sample(s, {temperature: 0}), ec.ml.sample(s.select(0, 0), {seed: 2}),
                         Math.abs(a.mean().item()) < 0.5, a.std().item() > 0.5 && a.std().item() < 1.5,
                         ec.ml.tensor([1, 1, 0]).multinomial(2).sort().values.tolist()])",
    );
    assert_eq!(same, "[50,4,true,[2,0],2,true,true,[0,1]]");
    assert!(js
        .error("ec.ml.tensor([1, 0, 0]).multinomial(2)")
        .contains("without replacement"));
}

#[test]
fn weights_load_inside_the_model_directory_only() {
    let dir = testdata("weights");
    let js = runtime_with(64 * 1024 * 1024, Some(dir.clone()));
    let report = js.text(
        "const sd = ec.ml.load('tiny.safetensors');
         const layer = sd.prefix('model.layers.0');
         const lin = new ec.ml.nn.Linear(sd, 'model.layers.0');
         JSON.stringify([sd.format, sd.has('model.norm.weight'), layer.keys(), sd.shape('model.layers.0.weight'),
                         lin.forward(ec.ml.tensor([[1, 0, 0]])).tolist(), layer.get('bias').tolist()])",
    );
    assert_eq!(
        report,
        "[\"safetensors\",true,[\"bias\",\"weight\"],[2,3],[[2,-0.5]],[1.5,-2.5]]"
    );
    let absolute = dir.join("tiny.safetensors");
    assert_eq!(
        js.number(&format!(
            "ec.ml.load({:?}).keys().length",
            absolute.display().to_string()
        )),
        4.0
    );
    let outside = js.error(&format!(
        "ec.ml.load({:?})",
        testdata("tokenizer").join("tiny.json").display().to_string()
    ));
    assert!(
        outside.contains("outside the model's directory") || outside.contains("refused"),
        "{outside}"
    );
    assert!(
        js.error("ec.ml.load('../tokenizer/tiny.json')").contains("outside"),
        "escaping by .."
    );
    assert!(js
        .error("ec.ml.load('tiny.safetensors').get('nope')")
        .contains("no tensor named 'nope'"));
}

/// The test device's name, as a tensor's `device` gives it.
fn test_device_name() -> String {
    crate::device::device_name(&crate::testdata::test_device())
}

/// The load options a script's `ec.ml.load(files)` has on the test device.
fn test_load() -> crate::weights::LoadOptions {
    crate::weights::LoadOptions {
        device: crate::testdata::test_device(),
        ..Default::default()
    }
}

/// A safetensors file of one linear layer, `lin`, in a fresh directory of its own (the weight cache is the process's,
/// so a test of its sharing reads a file no other test reads).
fn one_layer(name: &str) -> (crate::store::scratch::Scratch, PathBuf) {
    use crate::tensor::{Device, Tensor};
    let scratch = crate::store::scratch::Scratch::new(name);
    let path = scratch.path().join("m.safetensors");
    let weight = Tensor::new(&[[1f32, 2.0], [3.0, 4.0]], &Device::Cpu).unwrap();
    crate::tensor::save_safetensors(&std::collections::HashMap::from([("lin.weight", weight)]), &path).unwrap();
    (scratch, path)
}

#[test]
fn a_runtime_holds_the_weights_it_loaded_after_the_script_drops_its_state_dict() {
    use crate::weights::{is_cached, reads};
    let (scratch, path) = one_layer("hold");
    let files = [path.clone()];
    let cached = || is_cached(&files, &test_load());
    let first = runtime_with(64 * 1024 * 1024, Some(scratch.path().to_path_buf()));
    // as a model script does: keep the modules, drop the state dict, and the collector runs
    first
        .eval("let sd = ec.ml.load('m.safetensors'); globalThis.lin = new ec.ml.nn.Linear(sd, 'lin'); sd = null")
        .unwrap();
    first.runtime.run_gc().unwrap();
    assert!(cached(), "the weights a live runtime's modules use stay the cache's");
    let second = runtime_with(64 * 1024 * 1024, Some(scratch.path().to_path_buf()));
    assert_eq!(second.number("ec.ml.load('m.safetensors').keys().length"), 1.0);
    second.runtime.run_gc().unwrap();
    assert_eq!(reads(&path), 1, "the second runtime's load is the first one's");
    assert_eq!(
        first.text("JSON.stringify(lin.forward(ec.ml.tensor([[1, 1]])).tolist())"),
        "[[3,7]]"
    );
    drop(first);
    assert!(cached(), "the second runtime still holds them");
    drop(second);
    assert!(!cached(), "freed when the last runtime holding them is dropped");
}

#[test]
fn a_runtime_holds_one_load_of_its_files_the_latest() {
    use crate::weights::is_cached;
    let (scratch, path) = one_layer("latest");
    let files = [path.clone()];
    let js = runtime_with(64 * 1024 * 1024, Some(scratch.path().to_path_buf()));
    js.eval("ec.ml.load('m.safetensors'); ec.ml.load('m.safetensors'); 1")
        .unwrap();
    // the two state dict objects go; the runtime's hold stays
    js.runtime.run_gc().unwrap();
    let old = crate::weights::load(&files, &test_load()).unwrap();
    assert_eq!(
        old.holders(),
        2,
        "the runtime holds its two loads of the files once, beside this handle"
    );
    let wider = crate::tensor::Tensor::new(&[[1f32, 2.0, 3.0]], &crate::tensor::Device::Cpu).unwrap();
    crate::tensor::save_safetensors(&std::collections::HashMap::from([("lin.weight", wider)]), &path).unwrap();
    assert_eq!(
        js.text("JSON.stringify(ec.ml.load('m.safetensors').shape('lin.weight'))"),
        "[1,3]"
    );
    js.runtime.run_gc().unwrap();
    assert!(is_cached(&files, &test_load()), "the new load is held");
    assert!(
        crate::weights::load(&files, &test_load()).is_ok_and(|now| !now.same_load(&old)),
        "the files changed"
    );
    // the runtime let the old load go: only this test's handle has it
    assert_eq!(old.holders(), 1);
}

/// A quantizing load in a script (D40): `sd.quantize`, a Linear held at q8_0 and its `rows`, an Embedding held at the
/// file's bf16 giving f32 rows, and `only`.
#[test]
fn a_quantizing_load_holds_linears_at_8_bits_and_tables_at_the_files_dtype() {
    use crate::tensor::{DType, Device, Tensor};
    if !matches!(test_load().device, Device::Cpu) {
        return; // quantize is candle's CPU's
    }
    let scratch = crate::store::scratch::Scratch::new("js-quantize");
    let path = scratch.path().join("m.safetensors");
    let lin: Vec<f32> = (0..4 * 32).map(|i| ((i * 7 % 13) as f32 - 6.0) / 6.0).collect();
    let emb = Tensor::from_vec(
        (0..3 * 32).map(|i| i as f32 / 4.0).collect::<Vec<f32>>(),
        (3, 32),
        &Device::Cpu,
    )
    .unwrap()
    .to_dtype(DType::BF16)
    .unwrap();
    crate::tensor::save_safetensors(
        &std::collections::HashMap::from([
            ("lin.weight", Tensor::from_vec(lin, (4, 32), &Device::Cpu).unwrap()),
            ("emb.weight", emb),
            ("other.weight", Tensor::new(&[1f32], &Device::Cpu).unwrap()),
        ]),
        &path,
    )
    .unwrap();
    let js = runtime_with(64 * 1024 * 1024, Some(scratch.path().to_path_buf()));
    let r = js.text(
        "const sd = ec.ml.load('m.safetensors', {quantize: 'q8_0'});
         const lin = ec.ml.nn.Linear(sd, 'lin');
         const x = ec.ml.ones(2, 32);
         const all = lin.forward(x);
         const rows = lin.rows([3, 0]).forward(x);
         const emb = ec.ml.nn.Embedding(sd, 'emb', {hold: 'file'});
         const e = emb.forward(ec.ml.tensor(new Uint32Array([2, 0])));
         const dense = ec.ml.load('m.safetensors');
         JSON.stringify([sd.quantize, dense.quantize, sd.is_quantized('lin.weight'), lin.weight,
             rows.shape, rows.sub(ec.ml.cat([all.narrow(1, 3, 1), all.narrow(1, 0, 1)], 1)).abs().max().item() < 1e-5,
             emb.weight.dtype, e.dtype, e.shape, e.select(0, 0).select(0, 1).item(),
             ec.ml.load('m.safetensors', {only: 'lin.'}).keys()])",
    );
    assert_eq!(
        r, r#"["q8_0",null,true,null,[2,2],true,"bfloat16","float32",[2,32],16.25,["lin.weight"]]"#,
        "the rows taken alone are the whole product's to an ulp (macOS sums them in another order)"
    );
    assert!(js
        .error("ec.ml.nn.Embedding(ec.ml.load('m.safetensors'), 'emb', {hold: 'gpu'})")
        .contains("hold"));
    // the rows of a quantized layer are the new layer's own: it declares their q8_0 blocks (2 rows of one block)
    let rows = js
        .eval("ec.ml.nn.Linear(ec.ml.load('m.safetensors', {quantize: 'q8_0'}), 'lin').rows([3, 0])")
        .unwrap();
    assert_eq!(
        js.context.host_object_size(rows.as_object().unwrap()).unwrap(),
        Some(2 * 34)
    );
    // get of a weight held quantized is a copy for the call, and declares its bytes
    assert_eq!(
        js.text(
            "const q = ec.ml.load('m.safetensors', {quantize: 'q8_0'}); ec.ml.nn.Linear(q, 'lin');
             const m0 = ec.ml.memory().bytes; const w = q.get('lin.weight');
             JSON.stringify([q.is_quantized('lin.weight'), ec.ml.memory().bytes - m0])"
        ),
        "[true,512]"
    );
}

/// A GGUF's quantized table, tied as an output head: the Embedding stays quantized whatever its `hold` (rows
/// dequantized as looked up), and the head's `rows` copy its k-quant blocks as `Linear.rows` copies a q8_0 weight's.
#[test]
fn a_gguf_table_stays_quantized_as_an_embedding_and_a_head() {
    use candle_core::quantized::{gguf_file, GgmlDType, QTensor};
    if !matches!(test_load().device, crate::tensor::Device::Cpu)
        || crate::testdata::test_engine() != crate::device::Engine::Candle
    {
        return; // a GGUF's quantized weights are candle's
    }
    let scratch = crate::store::scratch::Scratch::new("js-gguf-table");
    let values: Vec<f32> = (0..4 * 256).map(|i| ((i * 7 % 23) as f32 - 11.0) / 11.0).collect();
    let table = candle_core::Tensor::from_vec(values, (4, 256), &candle_core::Device::Cpu).unwrap();
    let q = QTensor::quantize(&table, GgmlDType::Q4K).unwrap();
    let mut file = std::fs::File::create(scratch.path().join("m.gguf")).unwrap();
    gguf_file::write(&mut file, &[], &[("emb.weight", &q)]).unwrap();
    drop(file);
    let js = runtime_with(64 * 1024 * 1024, Some(scratch.path().to_path_buf()));
    let r = js.text(
        "const sd = ec.ml.load('m.gguf');
         const emb = ec.ml.nn.Embedding(sd, 'emb', {hold: 'file'});
         const plain = ec.ml.nn.Embedding(sd, 'emb');
         const ids = ec.ml.tensor(new Uint32Array([3, 1]));
         const e = emb.forward(ids);
         const dense = sd.get('emb.weight').index_select(0, ids);
         const head = ec.ml.nn.Linear(sd, 'emb');
         const x = ec.ml.ones(1, 256);
         const all = head.forward(x);
         const rows = head.rows([3, 1]).forward(x);
         JSON.stringify([sd.is_quantized('emb.weight'), emb.weight, e.shape, e.dtype,
             e.sub(dense).abs().max().item(), plain.forward(ids).sub(e).abs().max().item(), head.weight, rows.shape,
             rows.sub(ec.ml.cat([all.narrow(1, 3, 1), all.narrow(1, 1, 1)], 1)).abs().max().item()])",
    );
    assert_eq!(r, r#"[true,null,[2,256],"float32",0,0,null,[1,2],0]"#);
}

/// `Linear.rows` on the test device (Burn's too): the rows selected where the weight is, with the bias's.
#[test]
fn linear_rows_select_on_the_test_device() {
    let js = js();
    let r = js.text(
        "const lin = ec.ml.nn.Linear(ec.ml.state_dict({weight: ec.ml.tensor([[1, 2], [3, 4], [5, 6]]),
                                                         bias: ec.ml.tensor([0.5, 1, 1.5])}));
         const x = ec.ml.tensor([[1, 1]]);
         const rows = lin.rows([2, 0]);
         JSON.stringify([rows.weight.device === lin.weight.device, rows.forward(x).flatten().tolist(),
             lin.forward(x).flatten().tolist()])",
    );
    let device = test_device_name();
    assert_eq!(r, "[true,[12.5,3.5],[3.5,8,12.5]]", "on {device}");
}

#[test]
fn tokenizers_encode_and_decode() {
    let fx: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(testdata("tokenizer").join("tiny.json")).unwrap()).unwrap();
    let js = runtime_with(64 * 1024 * 1024, Some(testdata("tokenizer")));
    let case = &fx["cases"][0];
    let ids = js.text(&format!(
        "const t = ec.ml.tokenizer('tiny'); const ids = t.encode({});
         JSON.stringify([ids.constructor.name, Array.from(ids), t.decode(ids), t.decode(ec.ml.tensor(ids)), t.vocab_size])",
        case["text"]
    ));
    let vocab = crate::tokenizer::Tokenizer::from_dir(&testdata("tokenizer").join("tiny"))
        .unwrap()
        .vocab_size();
    let expect = serde_json::json!(["Int32Array", case["ids"], case["decoded"], case["decoded"], vocab]);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&ids).unwrap(), expect);
    assert_eq!(
        js.number("const tk = ec.ml.tokenizer('tiny'); tk.token_to_id(tk.id_to_token(348))"),
        348.0
    );
    assert_eq!(
        js.text("String(ec.ml.tokenizer('tiny').token_to_id('no such token here'))"),
        "null"
    );
    // split_special_tokens: <|im_end|> in a document is ordinary text, not the special token
    let split = js.text(
        "const s = ec.ml.tokenizer('tiny.tokenizer.json'); const end = s.token_to_id('<|im_end|>');
         const doc = 'a document<|im_end|>more';
         const plain = Array.from(s.encode(doc, {add_special_tokens: false}));
         const lit = Array.from(s.encode(doc, {add_special_tokens: false, split_special_tokens: true}));
         JSON.stringify([plain.includes(end), lit.includes(end), lit.every(id => id < 420), s.decode(lit)])",
    );
    assert_eq!(split, r#"[true,false,true,"a document<|im_end|>more"]"#);
}

#[test]
fn require_loads_libraries_once_from_the_lib_roots() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-require-{}", std::process::id()));
    let lib = dir.join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(
        lib.join("twice.js"),
        "({ twice: (x) => x.mul(2), count: (globalThis.loads = (globalThis.loads || 0) + 1) })",
    )
    .unwrap();
    std::fs::write(
        lib.join("uses.js"),
        "({ four: (x) => ec.ml.require('lib/twice.js').twice(ec.ml.require('lib/twice.js').twice(x)) })",
    )
    .unwrap();
    std::fs::write(lib.join("loop.js"), "({ x: ec.ml.require('lib/loop.js') })").unwrap();
    std::fs::write(lib.join("plain.js"), "42").unwrap();
    let options = quickjs_oxide::engine::api::core::RuntimeOptions::default();
    let runtime =
        quickjs_oxide::engine::api::core::Runtime::with_host(quickjs_oxide::engine::api::core::SystemHost, options);
    let mut context = runtime.context();
    let mut env = super::MlEnv::new(crate::tensor::Device::Cpu);
    env.lib_roots = vec![dir.join("missing"), dir.clone()];
    super::install(&mut context, env).unwrap();
    let eval = |s: &str| context.eval(s);
    let v = eval("ec.ml.require('lib/uses.js').four(ec.ml.ones(2)).tolist().join() + ' ' + globalThis.loads").unwrap();
    assert_eq!(context.print_value(&v).unwrap(), "\"4,4 1\"");
    for (source, want) in [
        ("ec.ml.require('../etc/passwd')", "plain names"),
        ("ec.ml.require('lib/none.js')", "no library"),
        ("ec.ml.require('lib/loop.js')", "requires itself"),
        ("ec.ml.require('lib/plain.js')", "does not give an object"),
    ] {
        let message = context
            .eval(&format!("try {{ {source} }} catch (e) {{ e.message }}"))
            .map(|v| context.print_value(&v).unwrap())
            .unwrap();
        assert!(message.contains(want), "{source}: {message}");
    }
    drop(context);
    drop(runtime);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pinned root named through a link: once the link points elsewhere, nothing of the root runs, even a library whose
/// bytes there are the pinned ones, nor one a later root has (fails closed, at once).
#[cfg(unix)]
#[test]
fn require_refuses_a_pinned_root_that_resolves_elsewhere_now() {
    use sha2::Digest;
    let dir = std::env::temp_dir().join(format!("moqui-ml-require-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let good = "({ name: 'good' })";
    for copy in ["first", "second", "later"] {
        std::fs::create_dir_all(dir.join(copy).join("lib")).unwrap();
        std::fs::write(dir.join(copy).join("lib/good.js"), good).unwrap();
    }
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    let link = dir.join("copy");
    std::os::unix::fs::symlink(dir.join("first"), &link).unwrap();
    let hex: String = sha2::Sha256::digest(good).iter().map(|b| format!("{b:02x}")).collect();
    super::pin_libraries(
        &link,
        std::collections::BTreeMap::from([("lib/good.js".to_string(), hex)]),
    )
    .unwrap();
    let options = quickjs_oxide::engine::api::core::RuntimeOptions::default();
    let runtime =
        quickjs_oxide::engine::api::core::Runtime::with_host(quickjs_oxide::engine::api::core::SystemHost, options);
    let mut context = runtime.context();
    let mut env = super::MlEnv::new(crate::tensor::Device::Cpu);
    env.lib_roots = vec![link.clone()];
    super::install(&mut context, env).unwrap();
    let run = |context: &mut quickjs_oxide::engine::api::core::Context, source: &str| {
        context
            .eval(&format!("try {{ {source} }} catch (e) {{ e.message }}"))
            .map(|v| context.print_value(&v).unwrap())
            .unwrap()
    };
    assert!(run(&mut context, "ec.ml.require('lib/good.js').name").contains("good"));
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(dir.join("second"), &link).unwrap();
    // the root is resolved at each require, before the runtime's cache: refused at once
    let refused = run(&mut context, "ec.ml.require('lib/good.js').name");
    assert!(refused.contains("resolves to"), "{refused}");
    // and in a fresh runtime
    drop(context);
    let mut context = runtime.context();
    let mut env = super::MlEnv::new(crate::tensor::Device::Cpu);
    env.lib_roots = vec![link.clone(), dir.join("later")];
    super::install(&mut context, env).unwrap();
    let refused = run(&mut context, "ec.ml.require('lib/good.js').name");
    assert!(refused.contains("resolves to"), "{refused}");
    // pointed at a directory without the library, it still refuses rather than taking the later root's
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(dir.join("empty"), &link).unwrap();
    let refused = run(&mut context, "ec.ml.require('lib/good.js').name");
    assert!(refused.contains("resolves to"), "{refused}");
    drop(context);
    drop(runtime);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pinned root (the standalone helper's carried scripts) runs a library only when its bytes are the pinned ones, and
/// refuses a name it has no pin for; another root is not held to them.
#[test]
fn require_runs_a_pinned_roots_libraries_only_as_pinned() {
    use sha2::Digest;
    let dir = std::env::temp_dir().join(format!("moqui-ml-require-pinned-{}", std::process::id()));
    let lib = dir.join("pinned/lib");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir_all(dir.join("free/lib")).unwrap();
    let good = "({ name: 'good' })";
    std::fs::write(lib.join("good.js"), good).unwrap();
    std::fs::write(lib.join("changed.js"), "({ name: 'planted' })").unwrap();
    std::fs::write(lib.join("extra.js"), "({ name: 'extra' })").unwrap();
    std::fs::write(dir.join("free/lib/free.js"), "({ name: 'free' })").unwrap();
    let hex = |text: &str| -> String { sha2::Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect() };
    let pins = std::collections::BTreeMap::from([
        ("lib/good.js".to_string(), hex(good)),
        ("lib/changed.js".to_string(), hex("({ name: 'original' })")),
    ]);
    super::pin_libraries(&dir.join("pinned"), pins).unwrap();
    let options = quickjs_oxide::engine::api::core::RuntimeOptions::default();
    let runtime =
        quickjs_oxide::engine::api::core::Runtime::with_host(quickjs_oxide::engine::api::core::SystemHost, options);
    let mut context = runtime.context();
    let mut env = super::MlEnv::new(crate::tensor::Device::Cpu);
    env.lib_roots = vec![dir.join("pinned"), dir.join("free")];
    super::install(&mut context, env).unwrap();
    for (source, want) in [
        ("ec.ml.require('lib/good.js').name", "good"),
        ("ec.ml.require('lib/free.js').name", "free"),
        ("ec.ml.require('lib/changed.js').name", "not the library pinned"),
        ("ec.ml.require('lib/extra.js').name", "not one of the libraries pinned"),
    ] {
        let message = context
            .eval(&format!("try {{ {source} }} catch (e) {{ e.message }}"))
            .map(|v| context.print_value(&v).unwrap())
            .unwrap();
        assert!(message.contains(want), "{source}: {message}");
    }
    drop(context);
    drop(runtime);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_logger_joins_its_arguments() {
    let js = js();
    js.eval("ec.logger.info('loaded', 3, ec.ml.ones(1)); ec.logger.warn('slow')")
        .unwrap();
    let logs = js.logs.lock().unwrap().clone();
    assert_eq!(
        logs,
        vec![
            (
                LogLevel::Info,
                format!(
                    "loaded 3 Tensor(shape=[1], dtype=float32, device={})",
                    test_device_name()
                )
            ),
            (LogLevel::Warn, "slow".to_string())
        ]
    );
    assert_eq!(js.text("Object.keys(ec).join()"), "ml,logger");
    let _ = &js.runtime;
}

#[test]
fn kv_cache_grows_and_truncates() {
    let js = js();
    let r = js.text(
        "const c = new ec.ml.KVCache({dim: 2, max_len: 8});
         let kv; for (let i = 0; i < 3; i++) kv = c.append(ec.ml.full([1, 2, 1, 4], i), ec.ml.full([1, 2, 1, 4], -i));
         const copy = c.clone(); c.truncate(1);
         JSON.stringify([kv[0].shape, c.length, copy.length, copy.v.select(2, 2).sum().item(), c.max_len,
           copy.capacity, copy.bytes])",
    );
    // the buffers' room (the first length, held to the maximum) and their bytes, keys and values
    assert_eq!(r, "[[1,2,3,4],1,3,-16,8,8,512]");
}

#[test]
fn a_huge_tensor_is_refused_before_it_is_allocated() {
    let js = js();
    for make in [
        "ec.ml.zeros([100000, 100000])",
        "ec.ml.ones(1).repeat(1e6, 1e5)",
        "ec.ml.randn(50000, 50000)",
        "ec.ml.zeros(1, 1000).expand(100000, 1000).add(ec.ml.zeros(100000, 1, 1000))",
        "ec.ml.F.pad(ec.ml.ones(1, 4), [1e9, 1e9])",
        "ec.ml.audio.decode(new Uint8Array(4), {rate: 48000, max_seconds: 1e6})",
    ] {
        let message = js.error(make);
        assert!(
            message.starts_with("RangeError: ") && message.contains("memory cap"),
            "{make}: {message}"
        );
    }
    assert!(js
        .error("ec.ml.audio.decode(new Uint8Array(4), {rate: 5e6})")
        .contains("rate"));
}

#[test]
fn loaded_weights_declare_nothing_and_what_is_made_from_them_does() {
    let js = runtime_with(64 * 1024 * 1024, Some(testdata("weights")));
    let r = js.text(
        "const sd = ec.ml.load('tiny.safetensors', {dtype: 'float32'}); const b0 = ec.ml.memory().bytes;
         const w = sd.get('model.layers.0.weight'); const view = w.t();
         const lin = new ec.ml.nn.Linear(sd, 'model.layers.0'); const lw = lin.weight;
         const b1 = ec.ml.memory().bytes;
         const made = w.mul(2);
         JSON.stringify([b0, b1 - b0, ec.ml.memory().bytes - b1])",
    );
    assert_eq!(r, "[0,0,24]");
}

#[test]
fn caches_dicts_and_layers_declare_what_they_hold() {
    let js = js();
    let size = |source: &str| -> usize {
        let value = js.eval(source).unwrap();
        js.context
            .host_object_size(value.as_object().unwrap())
            .unwrap()
            .unwrap()
    };
    js.eval("globalThis.c = new ec.ml.KVCache({dim: 2, max_len: 64}); c.append(ec.ml.zeros(1, 2, 3, 4), ec.ml.zeros(1, 2, 3, 4))")
        .unwrap();
    assert!(size("c") >= 2 * 2 * 3 * 4 * 4, "a cache declares its buffers");
    js.eval("c.reset()").unwrap();
    assert_eq!(size("c"), 0);
    assert_eq!(size("ec.ml.state_dict({w: ec.ml.zeros(10, 10)})"), 400);
    // a folded weight is the layer's own; a weight read as it is stays the state dict's
    assert_eq!(
        size("new ec.ml.nn.Linear(ec.ml.state_dict({weight_g: ec.ml.ones(4, 1), weight_v: ec.ml.ones(4, 4)}))"),
        64
    );
    assert_eq!(
        size("new ec.ml.nn.Linear(ec.ml.state_dict({weight: ec.ml.ones(4, 4)}))"),
        0
    );
}

#[test]
fn without_a_model_directory_no_file_opens() {
    let js = runtime_with(64 * 1024 * 1024, None);
    assert!(js.error("ec.ml.load('/etc/hosts')").contains("no model directory"));
    assert!(js.error("ec.ml.tokenizer('/etc')").contains("no model directory"));
}

// A symlink needs a privilege on Windows, so the test runs on Unix only.
#[cfg(unix)]
#[test]
fn a_tokenizer_directory_cannot_reach_outside_by_a_symlink() {
    let root = std::env::temp_dir().join(format!("moqui-ml-tok-{}", std::process::id()));
    let dir = root.join("tok");
    std::fs::create_dir_all(&dir).unwrap();
    let outside = testdata("tokenizer").join("tiny.tokenizer.json");
    let _ = std::fs::remove_file(dir.join("tokenizer.json"));
    std::os::unix::fs::symlink(&outside, dir.join("tokenizer.json")).unwrap();
    let js = runtime_with(64 * 1024 * 1024, Some(root.clone()));
    let message = js.error("ec.ml.tokenizer('tok')");
    assert!(message.contains("outside the model's directory"), "{message}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn integer_reductions_and_powers_follow_pytorch() {
    let js = js();
    assert_eq!(
        js.text(
            "const i = ec.ml.tensor([1, 2, 3], {dtype: 'int32'}), b = ec.ml.tensor([true, true, false]);
             JSON.stringify([i.sum().dtype, b.sum().dtype, b.sum().item(), i.pow(2).dtype, i.pow(2).tolist(),
                             i.pow(ec.ml.tensor([0, 1, 2], {dtype: 'int32'})).tolist(), i.pow(0.5).dtype])"
        ),
        "[\"int64\",\"int64\",2,\"int32\",[1,4,9],[1,2,9],\"float32\"]"
    );
    assert!(js.error("ec.ml.arange(3).mean()").contains("floating point"));
    assert!(js.error("ec.ml.arange(3).pow(-1)").contains("negative integer powers"));
}

#[test]
fn small_refusals() {
    let js = js();
    assert!(js
        .error("ec.ml.F.batch_norm(ec.ml.ones(2, 3), ec.ml.zeros(3), ec.ml.ones(3), null, null, true)")
        .contains("training"));
    assert!(js
        .error("ec.ml.ones(3).masked_fill(ec.ml.ones(2, 3).bool(), 0)")
        .contains("broadcast to the input"));
    assert!(js
        .error("ec.ml.F.interpolate(ec.ml.ones(1, 1, 0), {size: 4})")
        .contains("above 0"));
    // int64 order is exact past float32's integers
    assert_eq!(
        js.text(
            "JSON.stringify(ec.ml.tensor([16777216, 16777217, 16777215], {dtype: 'int64'}).topk(1).indices.tolist())"
        ),
        "[1]"
    );
    // a structure past the walk's bounds fails rather than leave tensors behind
    let deep = js.error("let v = ec.ml.ones(1); for (let i = 0; i < 100; i++) v = [v]; ec.ml.scope(() => v)");
    assert!(deep.contains("nests deeper"), "{deep}");
}

#[test]
fn an_unknown_device_is_a_catchable_error() {
    let js = runtime_with(64 * 1024 * 1024, None);
    // on either engine: a name of no device, a GPU past the ones there are, and the other engine's GPU (Burn has
    // Metal too in a burn-metal build)
    let mut names = vec!["opencl", "metal:99", "cuda:7", "vulkan:9", "cpu:x"];
    match crate::testdata::test_engine() {
        // candle has a Vulkan of its own in a build with its vulkan feature
        crate::device::Engine::Candle if !crate::device::built_with().candle_vulkan() => names.push("vulkan"),
        crate::device::Engine::Candle => {}
        crate::device::Engine::Burn if !crate::device::built_with().burn_metal => names.push("metal"),
        crate::device::Engine::Burn => {}
    }
    for name in names {
        let message = js.text(&format!(
            "try {{ ec.ml.zeros([2], {{device: '{name}'}}); 'made' }} catch (e) {{ e.message }}"
        ));
        assert!(message != "made", "{name}: {message}");
    }
}

/// A Metal tensor's `device` names its device so that passing it back gives the same one (candle's Metal `gpu_id` is
/// a registry id, not the ordinal).
#[test]
#[ignore = "needs --features metal and a Metal GPU"]
fn a_metal_tensors_device_name_round_trips() {
    let Ok(gpu) = crate::device::device(crate::device::Engine::Candle, crate::device::DeviceKind::Metal(0)) else {
        return;
    };
    let runtime = quickjs_oxide::engine::api::core::Runtime::with_host(
        quickjs_oxide::engine::api::core::SystemHost,
        quickjs_oxide::engine::api::core::RuntimeOptions::default(),
    );
    let mut context = runtime.context();
    super::install(&mut context, super::MlEnv::new(gpu)).unwrap();
    let v = context
        .eval(
            "const x = ec.ml.ones([2]); const y = ec.ml.zeros([2], {device: x.device});
             const z = ec.ml.zeros([2], {device: 'cpu'}).to(x.device);
             [x.device, y.device, x.add(y).add(z).tolist().join()].join(' ')",
        )
        .unwrap();
    assert_eq!(context.print_value(&v).unwrap(), "\"metal:0 metal:0 1,1\"");
}
