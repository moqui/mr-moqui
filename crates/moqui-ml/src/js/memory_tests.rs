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

//! A model script's memory (plans/archive/Machine-Learning.md §2.1.4): a tiny transformer block written in JavaScript
//! on random weights with real names decodes 50 steps with `scope` around each and its live tensors do not grow;
//! without `scope` the tensors' declared bytes make the collector run under a small heap cap (D25), while holding them
//! hits the cap;
//! `scope`, `keep` and `dispose` free what they should, and a disposed tensor says so; with the count of calls on,
//! `memory()` gives the bindings called and the time in them; `synchronize` waits and gives nothing.

use super::test_util::{js, runtime_with};

/// A Qwen3-style decoder layer (grouped-query attention with q/k norms, RoPE, a key/value cache, a SwiGLU MLP, tied
/// embeddings) over weights made in the script.
const BLOCK: &str = r#"
const H = 32, NH = 4, NKV = 2, HD = 8, FF = 64, V = 50;
ec.ml.manual_seed(7);
const r = (...d) => ec.ml.randn(...d).mul(0.2);
const p = 'model.layers.0.';
const sd = ec.ml.state_dict({
  'model.embed_tokens.weight': r(V, H),
  [p + 'input_layernorm.weight']: ec.ml.ones(H),
  [p + 'self_attn.q_proj.weight']: r(NH * HD, H),
  [p + 'self_attn.k_proj.weight']: r(NKV * HD, H),
  [p + 'self_attn.v_proj.weight']: r(NKV * HD, H),
  [p + 'self_attn.o_proj.weight']: r(H, NH * HD),
  [p + 'self_attn.q_norm.weight']: ec.ml.ones(HD),
  [p + 'self_attn.k_norm.weight']: ec.ml.ones(HD),
  [p + 'post_attention_layernorm.weight']: ec.ml.ones(H),
  [p + 'mlp.gate_proj.weight']: r(FF, H),
  [p + 'mlp.up_proj.weight']: r(FF, H),
  [p + 'mlp.down_proj.weight']: r(H, FF),
  'model.norm.weight': ec.ml.ones(H),
});
const L = (s) => new ec.ml.nn.Linear(sd, p + s);
const N = (s) => new ec.ml.nn.RMSNorm(sd, s, {eps: 1e-6});
const m = {
  embed: new ec.ml.nn.Embedding(sd, 'model.embed_tokens'),
  ln1: N(p + 'input_layernorm'), ln2: N(p + 'post_attention_layernorm'), norm: N('model.norm'),
  q: L('self_attn.q_proj'), k: L('self_attn.k_proj'), v: L('self_attn.v_proj'), o: L('self_attn.o_proj'),
  qn: N(p + 'self_attn.q_norm'), kn: N(p + 'self_attn.k_norm'),
  gate: L('mlp.gate_proj'), up: L('mlp.up_proj'), down: L('mlp.down_proj'),
};
const cache = new ec.ml.KVCache({dim: 2, max_len: 256});
function step(token, pos) {
  return ec.ml.scope(() => {
    const x = m.embed.forward(ec.ml.tensor([[token]], {dtype: 'int64'}));
    const h = m.ln1.forward(x);
    let q = m.qn.forward(m.q.forward(h).view(1, 1, NH, HD).transpose(1, 2));
    let k = m.kn.forward(m.k.forward(h).view(1, 1, NKV, HD).transpose(1, 2));
    const v = m.v.forward(h).view(1, 1, NKV, HD).transpose(1, 2);
    const [cos, sin] = ec.ml.F.rope_cos_sin([pos], HD, {theta: 1e6});
    q = ec.ml.F.rope(q, cos, sin);
    k = ec.ml.F.rope(k, cos, sin);
    const [ka, va] = cache.append(k, v);
    const a = ec.ml.F.scaled_dot_product_attention(q, ka, va, {causal: 'bottom_right'});
    const x2 = x.add(m.o.forward(a.transpose(1, 2).reshape(1, 1, NH * HD)));
    const h2 = m.ln2.forward(x2);
    const ff = m.down.forward(ec.ml.F.silu(m.gate.forward(h2)).mul(m.up.forward(h2)));
    const logits = ec.ml.F.linear(m.norm.forward(x2.add(ff)), m.embed.weight).view(-1);
    return ec.ml.sample(logits, {temperature: 0.8, top_k: 10, seed: pos});
  });
}
"#;

#[test]
fn a_transformer_block_decodes_fifty_steps_without_growing() {
    let js = js();
    js.eval(BLOCK).expect("the block builds");
    let report = js.text(
        "let token = 1; const counts = [], bytes = [], tokens = [];
         for (let i = 0; i < 51; i++) {
           token = step(token, i); tokens.push(token);
           counts.push(ec.ml.memory().tensors); bytes.push(ec.ml.memory().bytes);
         }
         JSON.stringify({counts, bytes, tokens, length: cache.length, scopes: ec.ml.memory().scopes})",
    );
    let r: serde_json::Value = serde_json::from_str(&report).unwrap();
    let counts: Vec<u64> = r["counts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_u64().unwrap())
        .collect();
    // the collector may free the weights' first tensor objects (the state dict holds the weights natively): never more
    assert!(
        counts.iter().all(|&c| c <= counts[0]),
        "live tensors grew per step: {counts:?}"
    );
    assert_eq!(r["length"], 51);
    assert_eq!(r["scopes"], 0);
    assert!(
        r["tokens"].as_array().unwrap().iter().all(|t| t.as_u64().unwrap() < 50),
        "{report}"
    );
}

/// `synchronize` waits for the devices of the tensors it is given, or the session's, and gives nothing; a value with no
/// tensors in it is the session's device.
#[test]
fn synchronize_waits_and_gives_nothing() {
    let js = js();
    let r = js.text(
        "const a = ec.ml.ones(8, 8).matmul(ec.ml.ones(8, 8));
         const got = [ec.ml.synchronize(a), ec.ml.synchronize([a, {b: a}]), ec.ml.synchronize(), ec.ml.synchronize(3)];
         JSON.stringify({got: got.map(String), sum: a.sum().item()})",
    );
    assert_eq!(
        r,
        r#"{"got":["undefined","undefined","undefined","undefined"],"sum":512}"#
    );
}

#[test]
fn counted_calls_give_the_bindings_called_and_the_time_in_them() {
    // the count is process-wide; another test turning it off at the same time is not a case (only this one sets it)
    super::count_calls(true);
    let js = js();
    let r: serde_json::Value = serde_json::from_str(&js.text(
        "const before = ec.ml.memory();
         ec.ml.scope(() => { const a = ec.ml.ones(64, 64); for (let i = 0; i < 10; i++) a.matmul(a); });
         const after = ec.ml.memory();
         JSON.stringify({calls: after.calls - before.calls, ms: after.native_ms - before.native_ms})",
    ))
    .unwrap();
    super::count_calls(false);
    // scope, ones, ten matmuls (each `a.matmul` a binding) and the second memory (a call counts itself)
    assert_eq!(r["calls"], 13, "{r}");
    assert!(r["ms"].as_f64().unwrap() > 0.0, "{r}");
}

#[test]
fn dropped_tensors_are_collected_under_a_small_heap_cap() {
    // 400 tensors of 1 MiB under a 16 MiB cap: only the collector, pressed by the declared bytes, makes this fit
    let js = runtime_with(16 * 1024 * 1024, None);
    let live =
        js.number("for (let i = 0; i < 400; i++) { const t = ec.ml.zeros(262144); t.add(1); } ec.ml.memory().tensors");
    assert!(live < 400.0, "{live} tensors still live");
    // holding them is refused at the cap, catchably
    let held = js.text(
        "const held = []; let message = 'none';
         try { for (let i = 0; i < 400; i++) held.push(ec.ml.zeros(262144)); } catch (e) { message = String(e); }
         message",
    );
    assert!(held.contains("memory cap") || held.contains("out of memory"), "{held}");
}

#[test]
fn scope_frees_all_but_what_it_returns_and_keep_and_dispose_work() {
    let js = js();
    let report = js.text(
        "const before = ec.ml.memory().tensors;
         let kept;
         const out = ec.ml.scope(() => {
           const a = ec.ml.ones(4), b = a.add(1);
           kept = ec.ml.keep(b.mul(3));
           const inner = ec.ml.scope(() => ({pair: [a.mul(2), 7], other: 'x'}));
           return {result: inner.pair[0].add(b), also: [inner.pair[0]]};
         });
         const after = ec.ml.memory().tensors - before;
         let thrown = '';
         const lost = [];
         try { ec.ml.scope(() => { lost.push(ec.ml.ones(2)); throw new Error('boom'); }); } catch (e) { thrown = e.message; }
         let disposed = '';
         try { lost[0].add(1); } catch (e) { disposed = e.message; }
         const d = ec.ml.ones(3); ec.ml.dispose([d, {d}]);
         let gone = '';
         try { d.sum(); } catch (e) { gone = e.message; }
         JSON.stringify({after, result: out.result.tolist(), also: out.also[0].tolist(), kept: kept.tolist(), thrown, disposed, gone})",
    );
    let r: serde_json::Value = serde_json::from_str(&report).unwrap();
    // left: kept, out.result, out.also[0]
    assert_eq!(r["after"], 3, "{report}");
    assert_eq!(r["result"], serde_json::json!([4, 4, 4, 4]));
    assert_eq!(r["also"], serde_json::json!([2, 2, 2, 2]));
    assert_eq!(r["kept"], serde_json::json!([6, 6, 6, 6]));
    assert_eq!(r["thrown"], "boom");
    assert_eq!(r["disposed"], "add: the tensor was disposed");
    assert_eq!(r["gone"], "sum: the tensor was disposed");
}

#[test]
fn every_tensor_object_over_a_storage_declares_it() {
    let js = js();
    let r = js.text(
        "const a = ec.ml.zeros(256, 4); const before = ec.ml.memory().bytes;
         const v = a.narrow(0, 0, 10); const t = a.transpose(0, 1);
         JSON.stringify([before, ec.ml.memory().bytes - before])",
    );
    // each view keeps the whole storage alive however it was made, so each declares it; on Metal, whose storage's
    // size candle does not say, a view declares what its layout reaches (the narrow its 10 rows, the transpose all)
    let views = if crate::testdata::test_device().is_metal() {
        10 * 4 * 4 + 4096
    } else {
        8192
    };
    assert_eq!(r, format!("[4096,{views}]"));
}

#[test]
fn views_that_outlive_their_base_still_count_toward_the_cap() {
    // the base dies at the end of each scope; the view it returns holds the whole storage
    for make in [
        "ec.ml.zeros(262144).reshape(512, 512)",
        "ec.ml.zeros(262144).contiguous()",
        "ec.ml.zeros(2, 262144).select(0, 1)",
        "ec.ml.zeros(262144).float()",
    ] {
        let js = runtime_with(16 * 1024 * 1024, None);
        let message = js.text(&format!(
            "const held = []; let message = 'none';
             try {{ for (let i = 0; i < 64; i++) held.push(ec.ml.scope(() => {make})); }} catch (e) {{ message = String(e); }}
             message"
        ));
        assert!(
            message.contains("memory cap") || message.contains("out of memory"),
            "{make}: {message}"
        );
    }
}
