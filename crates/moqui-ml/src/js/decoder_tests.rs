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

//! `ec.ml.nn.DecoderLayer` from a script: lib/transformer.js with the fused layers against its separate calls, on tiny
//! random weights (a left-padded prefill, decode steps over the cache, per-head norms and grouped-query heads), the
//! layer's declared size and its errors.

use std::path::PathBuf;

use super::test_util::runtime_with_libs;

/// The framework's model scripts, whose lib/transformer.js is under test.
fn framework_ml() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml")
}

/// A state dict of two Qwen3-like layers (heads 4, key/value heads 2, head size 8, hidden 16), `T` and `json`.
const SETUP: &str = r#"
ec.ml.manual_seed(7)
globalThis.T = ec.ml.require('lib/transformer.js')
globalThis.json = {hidden_size: 16, num_attention_heads: 4, num_key_value_heads: 2, head_dim: 8, num_hidden_layers: 2,
    intermediate_size: 24, rms_norm_eps: 1e-6, vocab_size: 50, model_type: 'qwen3', tie_word_embeddings: true}
const r = (...shape) => ec.ml.randn(...shape).mul(0.2)
const w = {'model.embed_tokens.weight': ec.ml.randn(50, 16), 'model.norm.weight': r(16).add(1)}
for (let i = 0; i < 2; i++) {
    const p = `model.layers.${i}.`
    w[p + 'input_layernorm.weight'] = r(16).add(1)
    w[p + 'post_attention_layernorm.weight'] = r(16).add(1)
    w[p + 'self_attn.q_proj.weight'] = r(32, 16)
    w[p + 'self_attn.k_proj.weight'] = r(16, 16)
    w[p + 'self_attn.v_proj.weight'] = r(16, 16)
    w[p + 'self_attn.o_proj.weight'] = r(16, 32)
    w[p + 'self_attn.q_norm.weight'] = r(8).add(1)
    w[p + 'self_attn.k_norm.weight'] = r(8).add(1)
    w[p + 'mlp.gate_proj.weight'] = r(24, 16)
    w[p + 'mlp.up_proj.weight'] = r(24, 16)
    w[p + 'mlp.down_proj.weight'] = r(16, 24)
}
globalThis.sd = ec.ml.state_dict(w)
"#;

#[test]
fn transformer_js_with_fused_layers_matches_its_separate_calls() {
    let js = runtime_with_libs(vec![framework_ml()]);
    js.eval(SETUP).unwrap();
    let worst = js.number(
        r#"
        const fused = T.load(sd, T.config(json, {}))
        const plain = T.load(sd, T.config(json, {fused: false}))
        if (!fused.layers[0].fused || plain.layers[0].fused) throw new Error('the fused setting is not followed')
        function run(model) {
            const {ids, attention_mask} = T.pad([Int32Array.from([1, 2, 3, 4, 5]), Int32Array.from([6, 7, 8])])
            const cache = T.new_cache(model, 16)
            let mask = attention_mask
            const outs = []
            const first = T.forward(model, ids, {attention_mask: mask, cache, logits_at: 'last'})
            outs.push(first.hidden, first.logits)
            // decode steps of one, two and one tokens per row
            for (const n of [1, 2, 1]) {
                const next = ec.ml.randn(2, n).abs().mul(5).clamp(0, 49).to('uint32')
                mask = ec.ml.cat([mask, ec.ml.ones(2, n, {dtype: 'uint32'})], 1)
                const o = T.forward(model, next, {attention_mask: mask, cache, logits_at: 'last'})
                outs.push(o.hidden, o.logits)
            }
            if (cache.length !== 9) throw new Error(`the cache holds ${cache.length}`)
            return outs
        }
        ec.ml.manual_seed(1)
        const a = run(fused)
        ec.ml.manual_seed(1)
        const b = run(plain)
        Math.max(...a.map((x, i) => x.sub(b[i]).abs().max().item()))
        "#,
    );
    let tol = 1e-4;
    assert!(tol > worst, "fused and separate differ by {worst}");
}

#[test]
fn a_layer_declares_no_bytes_of_its_own_and_sizes_the_cache() {
    let js = runtime_with_libs(vec![framework_ml()]);
    js.eval(SETUP).unwrap();
    let out = js.text(
        r#"
        (() => {
        const layer = new ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2, eps: 1e-6})
        const cache = new ec.ml.KVCache({dim: 2, max_len: 8})
        const [cos, sin] = ec.ml.F.rope_cos_sin([0, 1, 2], 8)
        const before = ec.ml.memory().tensors
        for (let i = 0; i < 2; i++) {
            ec.ml.scope(() => {
                layer.forward(ec.ml.randn(1, 3, 16), {cos, sin, cache})
            })
            cache.reset()
        }
        const h = layer.forward(ec.ml.randn(1, 3, 16), {cos, sin, cache})
        return `${h.shape} ${cache.length} ${ec.ml.memory().tensors - before} ${layer.weight}`
        })()
        "#,
    );
    // the last input and its result are the live tensors left
    assert_eq!(out, "1,3,16 3 2 null");
}

#[test]
fn a_layer_names_what_is_wrong() {
    let js = runtime_with_libs(vec![framework_ml()]);
    js.eval(SETUP).unwrap();
    for (source, want) in [
        ("ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {})", "heads"),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.9', {heads: 4})",
            "model.layers.9.self_attn.q_proj.weight",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 3})",
            "not a multiple",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 0})",
            "RangeError: DecoderLayer: kv_heads 0",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2, sliding_window: 1})",
            "sliding_window",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2, names: {wq: 'attn.wq'}})",
            "no part 'wq'",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2}).forward(ec.ml.zeros(1, 1, 16), \
             {cos: ec.ml.zeros(1, 4), sin: ec.ml.zeros(1, 4), layout: 'wide'})",
            "layout 'wide'",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2, act: 'relu'})",
            "relu",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2, names: {q_proj: 'attn.wq'}})",
            "model.layers.0.attn.wq.weight",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2}).forward(ec.ml.zeros(1, 1, 16), {})",
            "cos, sin",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2}).forward(ec.ml.zeros(1, 1, 16), \
             {cos: ec.ml.zeros(1, 4), sin: ec.ml.zeros(1, 4), cache: 3})",
            "KVCache",
        ),
        (
            "ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 4, kv_heads: 2, head_dim: 8, gated: true})",
            "q_proj gives 32 features, not 64",
        ),
        ("ec.ml.nn.DeltaLayer(sd, 'model.layers.0', {})", "k_heads"),
        (
            "ec.ml.nn.DeltaLayer(sd, 'model.layers.0', {k_heads: 2, v_heads: 3, head_dim: 8})",
            "not a multiple",
        ),
        (
            "ec.ml.nn.DeltaLayer(sd, 'model.layers.0', {k_heads: 2, v_heads: 4, head_dim: 8})",
            "model.layers.0.linear_attn.conv1d.weight",
        ),
    ] {
        let e = js.error(source);
        assert!(e.contains(want), "{source}: {e}");
    }
}
