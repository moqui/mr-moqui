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

// The decoder of Qwen3-TTS's 12 Hz speech tokenizer (plans/archive/Machine-Learning.md §2.1.3 Shared libraries, §2.3;
// docs/dev/JS-ML.md): 16 codebooks at 12.5 frames a second to a 24 kHz waveform, 1920 samples a frame, ported from the
// reference's Qwen3TTSTokenizerV2Decoder (qwen_tts, tokenizer_12hz/modeling_qwen3_tts_tokenizer_v2.py).
//
// - Dequantize: the first (semantic) codebook and the 15 acoustic ones are two residual quantizers, each a sum of its
//   codebooks' vectors (embedding_sum / cluster_usage) through a 1x1 output projection to 512 channels.
// - A causal convolution to 1024 channels, a transformer of 8 layers (RoPE, causal attention over a sliding window of
//   72 frames, layer scale), two x2 upsamplings each a causal transposed convolution and a ConvNeXt block, then the
//   vocoder: a causal convolution to 1536 channels, four blocks (SnakeBeta, a causal transposed convolution upsampling
//   by 8, 5, 4 and 3, three residual units with dilations 1, 3 and 9), SnakeBeta, a causal convolution to one channel,
//   clamped to [-1, 1].
// - Everything is causal, so the stream carries each layer's left context (a convolution's last (k - 1) * dilation
//   inputs, a transposed convolution's last input frame, the transformer's last 71 keys and values per layer, kept
//   before RoPE and rotated at positions counted from the oldest kept, so positions stay below 72 however long the
//   stream) and nothing is held back: push(codes) gives 1920 samples a frame and finish() gives none. Its output is
//   one causal pass over everything pushed: seamless at any length.
// - decode(codes) is the reference's: chunks of 300 frames, each with the 25 frames before it as context, the context's
//   samples dropped. Up to 300 frames (chunk_size) that is one pass, and the stream equals it; past that decode()
//   restarts each chunk with only 25 frames of context, as the reference's chunked_decode does, where the stream does
//   not. A chunk goes through in slices of 25 frames carrying the causal state, the same output in a slice's memory
//   (a 300-frame pass at 24 kHz would hold tensors of 221 MB).
//
// const codec = ec.ml.require("lib/codec/qwen3_tts_tokenizer.js").load(weights, config)  // speech_tokenizer/
// const pcm = codec.decode(codes)            // codes (16, frames) int: a Float32Array of frames * 1920 samples
// const s = codec.stream(); s.push(frame)    // a frame (16,) or frames (16, n): their samples; s.finish()
//
// load(sd, config, {prefix}): sd is the speech tokenizer's state dict ("decoder." is the default prefix, used when sd
// has it), config is its config.json's value or that file's decoder_config.
(() => {
    const ml = ec.ml
    const F = ml.F

    function decoderConfig(config) {
        if (config && config.decoder_config) return config.decoder_config
        return config || {}
    }

    /** Replaces st[key] by t, kept out of every scope. The old value is freed, or put aside in st._replaced while a
     *  push may still fail (it is freed when the push succeeds, and the stream keeps it when the push fails). */
    function carry(st, key, t) {
        const old = st[key]
        st[key] = ml.keep(t)
        if (!old) return
        if (st._replaced) st._replaced.push(old)
        else old.dispose()
    }

    /** Zeros like x's (batch, channels) and `n` positions, in x's dtype and on its device (zeros_like: a Metal
     *  tensor's device name does not name it back). */
    const zerosLike = (x, n) => ml.zeros_like(x.narrow(2, 0, 1)).repeat(1, 1, n)

    /** A causal convolution (stride 1): left padding of (k - 1) * dilation, carried in a stream. */
    function causalConv(sd, name, opts) {
        const w = sd.get(name + ".weight")
        const b = sd.has(name + ".bias") ? sd.get(name + ".bias") : null
        ml.keep([w, b])
        const dilation = (opts && opts.dilation) || 1
        const groups = (opts && opts.groups) || 1
        const pad = (w.shape[2] - 1) * dilation
        return {
            forward: (x, st, key) =>
                ml.scope(() => {
                    let xin
                    if (!st || pad === 0) {
                        xin = pad > 0 ? F.pad(x, [pad, 0]) : x
                    } else {
                        const ctx = st[key] || zerosLike(x, pad)
                        xin = ml.cat([ctx, x], 2)
                        carry(st, key, xin.narrow(2, xin.shape[2] - pad, pad).contiguous())
                    }
                    return F.conv1d(xin, w, b, 1, 0, dilation, groups)
                }),
        }
    }

    /** A causal transposed convolution: (k - s) samples trimmed on the right; a stream carries the input frames that
     *  still reach its next outputs, ceil(k / s) - 1. */
    function causalTransConv(sd, name, stride) {
        const w = sd.get(name + ".weight")
        const b = sd.get(name + ".bias")
        ml.keep([w, b])
        const k = w.shape[2]
        const ctxFrames = Math.ceil(k / stride) - 1
        return {
            forward: (x, st, key) =>
                ml.scope(() => {
                    const n = x.shape[2]
                    if (!st || ctxFrames === 0) {
                        return F.conv_transpose1d(x, w, b, stride).narrow(2, 0, n * stride).contiguous()
                    }
                    const ctx = st[key] || zerosLike(x, ctxFrames)
                    const xin = ml.cat([ctx, x], 2)
                    carry(st, key, xin.narrow(2, xin.shape[2] - ctxFrames, ctxFrames).contiguous())
                    return F.conv_transpose1d(xin, w, b, stride).narrow(2, ctxFrames * stride, n * stride).contiguous()
                }),
        }
    }

    /** SnakeBeta: x + sin(x * exp(alpha))^2 / (exp(beta) + 1e-9), per channel of (b, c, t), fused (F.snake_beta). */
    function snake(sd, name) {
        const alpha = ml.keep(sd.get(name + ".alpha"))
        const beta = ml.keep(sd.get(name + ".beta"))
        return {forward: (x) => F.snake_beta(x, alpha, beta)}
    }

    function convNext(sd, p) {
        const dw = causalConv(sd, p + ".dwconv.conv", {groups: sd.shape(p + ".dwconv.conv.weight")[0]})
        const norm = ml.nn.LayerNorm(sd, p + ".norm", {eps: 1e-6})
        const pw1 = ml.nn.Linear(sd, p + ".pwconv1")
        const pw2 = ml.nn.Linear(sd, p + ".pwconv2")
        const gamma = ml.keep(sd.get(p + ".gamma"))
        return {
            forward: (x, st, key) =>
                ml.scope(() => {
                    let h = dw.forward(x, st, key).transpose(1, 2)
                    h = pw2.forward(F.gelu(pw1.forward(norm.forward(h)))).mul(gamma)
                    return x.add(h.transpose(1, 2))
                }),
        }
    }

    function residualUnit(sd, p, dilation) {
        const act1 = snake(sd, p + ".act1")
        const conv1 = causalConv(sd, p + ".conv1.conv", {dilation})
        const act2 = snake(sd, p + ".act2")
        const conv2 = causalConv(sd, p + ".conv2.conv")
        return {
            forward: (x, st, key) =>
                ml.scope(() => {
                    const h = conv2.forward(act2.forward(conv1.forward(act1.forward(x), st, key)), st, key + "b")
                    return h.add(x)
                }),
        }
    }

    function build(sd, config, opts) {
        const c = decoderConfig(config)
        const prefix = (opts && opts.prefix) || "decoder."
        if (sd.has(prefix + "pre_conv.conv.weight")) sd = sd.prefix(prefix)
        const nq = c.num_quantizers || 16
        const nSemantic = c.num_semantic_quantizers || 1
        if (nSemantic !== 1) throw new Error(`qwen3_tts_tokenizer: ${nSemantic} semantic quantizers (only 1 is built)`)
        const window = c.sliding_window || 72
        const heads = c.num_attention_heads || 16
        const kvHeads = c.num_key_value_heads || heads
        const headDim = c.head_dim || (c.hidden_size || 512) / heads
        const theta = c.rope_theta || 10000
        const eps = c.rms_norm_eps || 1e-5
        const upsampleRates = c.upsample_rates || [8, 5, 4, 3]
        const upsamplingRatios = c.upsampling_ratios || [2, 2]
        const hop = [...upsampleRates, ...upsamplingRatios].reduce((a, r) => a * r, 1)

        // dequantize: each codebook's vectors, the acoustic ones stacked as one table indexed with offsets
        const book = (q, i) => {
            const p = `quantizer.${q}.vq.layers.${i}._codebook.`
            return sd.get(p + "embedding_sum").div(sd.get(p + "cluster_usage").clamp(1e-5, null).unsqueeze(1))
        }
        const bins = sd.shape("quantizer.rvq_first.vq.layers.0._codebook.embedding_sum")[0]
        const restBins = sd.shape("quantizer.rvq_rest.vq.layers.0._codebook.embedding_sum")[0]
        const rest = []
        for (let i = 0; i < nq - 1; i++) rest.push(book("rvq_rest", i))
        const q = {
            first: ml.keep(book("rvq_first", 0)),
            rest: ml.keep(ml.cat(rest, 0)),
            offsets: ml.keep(ml.arange(nq - 1).mul(restBins).unsqueeze(1)),
            firstOut: ml.keep(sd.get("quantizer.rvq_first.output_proj.weight").squeeze(2)),
            restOut: ml.keep(sd.get("quantizer.rvq_rest.output_proj.weight").squeeze(2)),
        }
        ml.dispose(rest)

        const preConv = causalConv(sd, "pre_conv.conv")
        const t = {
            inputProj: ml.nn.Linear(sd, "pre_transformer.input_proj"),
            outputProj: ml.nn.Linear(sd, "pre_transformer.output_proj"),
            norm: ml.nn.RMSNorm(sd, "pre_transformer.norm", {eps}),
            layers: [],
        }
        for (let i = 0; i < (c.num_hidden_layers || 8); i++) {
            const p = `pre_transformer.layers.${i}.`
            t.layers.push({
                ln1: ml.nn.RMSNorm(sd, p + "input_layernorm", {eps}),
                q: ml.nn.Linear(sd, p + "self_attn.q_proj"),
                k: ml.nn.Linear(sd, p + "self_attn.k_proj"),
                v: ml.nn.Linear(sd, p + "self_attn.v_proj"),
                o: ml.nn.Linear(sd, p + "self_attn.o_proj"),
                attnScale: ml.keep(sd.get(p + "self_attn_layer_scale.scale")),
                ln2: ml.nn.RMSNorm(sd, p + "post_attention_layernorm", {eps}),
                gate: ml.nn.Linear(sd, p + "mlp.gate_proj"),
                up: ml.nn.Linear(sd, p + "mlp.up_proj"),
                down: ml.nn.Linear(sd, p + "mlp.down_proj"),
                mlpScale: ml.keep(sd.get(p + "mlp_layer_scale.scale")),
            })
        }
        const upsample = upsamplingRatios.map((r, i) => ({
            conv: causalTransConv(sd, `upsample.${i}.0.conv`, r),
            block: convNext(sd, `upsample.${i}.1`),
        }))
        const conv0 = causalConv(sd, "decoder.0.conv")
        const blocks = upsampleRates.map((r, i) => {
            const p = `decoder.${i + 1}.block.`
            return {
                act: snake(sd, p + "0"),
                up: causalTransConv(sd, p + "1.conv", r),
                units: [1, 3, 9].map((d, j) => residualUnit(sd, p + (j + 2), d)),
            }
        })
        const n = upsampleRates.length
        const finalAct = snake(sd, `decoder.${n + 1}`)
        const finalConv = causalConv(sd, `decoder.${n + 2}.conv`)

        /** codes (16, frames) or (1, 16, frames), any integer dtype: (1, 512, frames). A negative code (the
         *  reference's padding) counts as 0, as there; one past its codebook is an error. */
        function dequantize(codes) {
            let x = codes.ndim === 3 ? codes.squeeze(0) : codes
            if (x.ndim === 1) x = x.unsqueeze(1)
            if (x.shape[0] !== nq) throw new Error(`qwen3_tts_tokenizer: expected ${nq} codebooks, got (${x.shape})`)
            x = x.long().clamp(0, null)
            const frames = x.shape[1]
            const top = [x.select(0, 0).max().item(), x.narrow(0, 1, nq - 1).max().item()]
            if (top[0] >= bins || top[1] >= restBins) {
                throw new Error(`qwen3_tts_tokenizer: a code past its codebook (largest ${top}, sizes ${bins} and ${restBins})`)
            }
            const first = F.embedding(x.select(0, 0), q.first)
            const ids = x.narrow(0, 1, nq - 1).add(q.offsets).flatten()
            const sum = F.embedding(ids, q.rest).reshape(nq - 1, frames, -1).sum(0)
            const h = F.linear(first, q.firstOut).add(F.linear(sum, q.restOut))
            return h.t().unsqueeze(0)
        }

        /** The transformer over (1, frames, 1024); a stream carries positions and the last window - 1 keys and
         *  values of each layer. */
        function transformer(x, st) {
            let h = t.inputProj.forward(x)
            const len = h.shape[1]
            const past = st && st.k0 ? st.k0.shape[2] : 0
            // RoPE is relative, so the keys are kept unrotated and the oldest kept is position 0: keys at
            // [0, past + len), queries at [past, past + len), the scores those of absolute positions
            const [cos, sin] = F.rope_cos_sin(past + len, headDim, {theta})
            const [qcos, qsin] = past > 0 ? [cos.narrow(0, past, len), sin.narrow(0, past, len)] : [cos, sin]
            // query i (absolute pos + i) sees key j (absolute pos - past + j) when 0 <= i - j + past < window: with at
            // most window - 1 keys carried and no more than a window in all, causal (bottom right) is that already
            let attn = {causal: "bottom_right"}
            if (len === 1) attn = {}
            else if (past + len > window) {
                const d = ml.arange(len).unsqueeze(1).add(past).sub(ml.arange(past + len).unsqueeze(0))
                attn = {attn_mask: ml.where(d.ge(0).mul(d.lt(window)), 0, -Infinity)}
            }
            for (let i = 0; i < t.layers.length; i++) {
                const l = t.layers[i]
                const a = l.ln1.forward(h)
                const qh = F.rope(l.q.forward(a).reshape(1, len, heads, headDim).transpose(1, 2), qcos, qsin)
                let kh = l.k.forward(a).reshape(1, len, kvHeads, headDim).transpose(1, 2)
                let vh = l.v.forward(a).reshape(1, len, kvHeads, headDim).transpose(1, 2)
                if (st) {
                    if (past > 0) {
                        kh = ml.cat([st["k" + i], kh], 2)
                        vh = ml.cat([st["v" + i], vh], 2)
                    }
                    const keepLen = Math.min(window - 1, kh.shape[2])
                    carry(st, "k" + i, kh.narrow(2, kh.shape[2] - keepLen, keepLen).contiguous())
                    carry(st, "v" + i, vh.narrow(2, vh.shape[2] - keepLen, keepLen).contiguous())
                }
                const o = F.scaled_dot_product_attention(qh, F.rope(kh, cos, sin), vh, attn).transpose(1, 2).reshape(1, len, heads * headDim)
                h = h.add(l.o.forward(o).mul(l.attnScale))
                const b = l.ln2.forward(h)
                h = h.add(l.down.forward(F.silu(l.gate.forward(b)).mul(l.up.forward(b))).mul(l.mlpScale))
            }
            if (st) st.frames = (st.frames || 0) + len
            return t.outputProj.forward(t.norm.forward(h))
        }

        /** codes to samples (1, 1, frames * 1920); `st` a stream's state, or none for a whole pass. */
        function forward(codes, st) {
            // each stage's input is freed once the next is made: a pass holds a stage or two, not all of them
            const next = (h, y) => {
                h.dispose()
                return y
            }
            let h = ml.scope(() => preConv.forward(dequantize(codes), st, "pre"))
            h = next(h, ml.scope(() => transformer(h.transpose(1, 2), st).transpose(1, 2).contiguous()))
            upsample.forEach((u, i) => {
                h = next(h, u.conv.forward(h, st, "up" + i))
                h = next(h, u.block.forward(h, st, "upb" + i))
            })
            h = next(h, conv0.forward(h, st, "c0"))
            blocks.forEach((blk, i) => {
                h = next(h, blk.act.forward(h))
                h = next(h, blk.up.forward(h, st, "b" + i))
                blk.units.forEach((u, j) => {
                    h = next(h, u.forward(h, st, `b${i}u${j}`))
                })
            })
            h = next(h, finalAct.forward(h))
            return next(h, ml.scope(() => finalConv.forward(h, st, "out").clamp(-1, 1)))
        }

        /** Frees a stream state's tensors. */
        function release(st) {
            for (const [k, v] of Object.entries(st)) if (k !== "_replaced" && v && typeof v === "object") v.dispose()
        }

        const asCodes = (codes) => (codes.ndim === 3 ? codes.squeeze(0) : codes.ndim === 1 ? codes.unsqueeze(1) : codes)

        /**
         * The waveform of codes (16, frames) as the reference decodes it: chunks of `chunk_size` frames (300), each
         * with `left_context` frames (25) before it, whose samples are dropped. Each chunk goes through in slices of
         * `slice` frames (25) carrying the causal state, which is the one pass's output in a slice's memory; `slice`
         * 0 makes one pass of the chunk. A Float32Array, or the tensor (frames * 1920,) with {tensor: true}.
         */
        function decode(codes, options) {
            const o = options || {}
            const chunkSize = o.chunk_size || 300
            const context = o.left_context != null ? o.left_context : 25
            const slice = o.slice != null ? o.slice : 25
            const out = ml.scope(() => {
                const x = asCodes(codes)
                const frames = x.shape[1]
                const parts = []
                for (let s = 0; s < frames; s += chunkSize) {
                    const e = Math.min(s + chunkSize, frames)
                    const ctx = s - context > 0 ? context : s
                    parts.push(
                        ml.scope(() => {
                            const part = x.narrow(1, s - ctx, e - s + ctx)
                            const n = part.shape[1]
                            let wav
                            if (!slice || slice >= n) {
                                wav = forward(part, null).flatten()
                            } else {
                                const st = {}
                                const pieces = []
                                for (let a = 0; a < n; a += slice) {
                                    pieces.push(ml.scope(() => forward(part.narrow(1, a, Math.min(slice, n - a)), st).flatten()))
                                }
                                release(st)
                                wav = ml.cat(pieces, 0)
                            }
                            return wav.narrow(0, ctx * hop, (e - s) * hop)
                        }),
                    )
                }
                if (parts.length === 0) return ml.zeros(0)
                return parts.length === 1 ? parts[0].contiguous() : ml.cat(parts, 0)
            })
            if (o.tensor) return out
            const pcm = out.to_array()
            out.dispose()
            return pcm
        }

        /**
         * A stream: push(codes) gives the new frames' samples, one causal pass over everything pushed (decode()'s up to
         * chunk_size frames, seamless past it); no frames give an empty result. A push that throws leaves the stream as
         * it was before it. finish() gives an empty array (nothing is held back) and resets the stream. With
         * {tensor: true} they give tensors.
         */
        function stream(options) {
            const asTensor = options && options.tensor
            let st = {}
            const out = (y) => {
                if (asTensor) return y
                const pcm = y.to_array()
                y.dispose()
                return pcm
            }
            return {
                push(codes) {
                    const work = Object.assign({}, st, {_replaced: []})
                    let y
                    try {
                        y = ml.scope(() => {
                            const x = asCodes(codes)
                            return x.shape[1] === 0 ? ml.zeros(0) : forward(x, work).flatten()
                        })
                    } catch (e) {
                        for (const [k, v] of Object.entries(work)) {
                            if (k !== "_replaced" && v !== st[k] && v && typeof v === "object") v.dispose()
                        }
                        throw e
                    }
                    for (const v of work._replaced) v.dispose()
                    delete work._replaced
                    st = work
                    return out(y)
                },
                finish() {
                    this.reset()
                    return out(ml.zeros(0))
                },
                reset() {
                    release(st)
                    st = {}
                },
                /** Frames pushed so far. */
                get frames() {
                    return st.frames || 0
                },
            }
        }

        return {
            decode,
            stream,
            dequantize,
            sample_rate: 24000,
            hop,
            num_quantizers: nq,
            codebook_size: bins,
        }
    }

    /** The model; what it holds is kept, the temporaries of making it freed. */
    const load = (sd, config, opts) => ml.scope(() => build(sd, config, opts))

    return {load}
})()
