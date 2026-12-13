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

// Qwen3-ASR's audio encoder (plans/archive/Machine-Learning.md §2.1.3 Shared libraries, §2.3; docs/dev/JS-ML.md): the
// "audio tower" from Whisper's 128 log-mel features to the embeddings the language model takes in place of its
// <|audio_pad|> tokens, ported from the reference's Qwen3ASRAudioEncoder (qwen_asr, modeling_qwen3_asr.py).
//
// - The features are cut into chunks of 2 * n_window frames (100, one second); each chunk goes through three
//   stride-2 3x3 convolutions with GELU (128 mels by 100 frames to 480 channels by 16 by 13), a linear layer to d_model
//   and a sinusoidal position per token within its chunk (0 to 12). A last, shorter chunk is zero-padded to the full
//   chunk's length when the audio has a full chunk, as the reference pads all chunks to the longest.
// - Attention is bidirectional within windows of n_window_infer frames (800, eight chunks, 104 tokens) and never
//   across them, so the encoder runs one window at a time, and a window's tokens do not depend on any other window:
//   encode(features, {start}) from a window boundary gives the same rows as the whole audio's from that window on.
// - After the 18 pre-norm layers: a layer norm, then proj1, GELU and proj2 to the language model's hidden size (1024).
//   There is no other projector: the tower's output is the language model's input.
//
// const enc = ec.ml.require("lib/audio_encoder.js").load(weights, config)   // the checkpoint and its config.json
// const feats = enc.features(pcm16k)          // (128, frames), ec.ml.audio.whisper_log_mel
// const emb = enc.encode(feats)               // (enc.tokens_for(frames), 1024)
//
// load(sd, config, {prefix}): sd is the model's state dict ("thinker.audio_tower." is the default prefix, used when sd
// has it), config is config.json's value or its thinker_config.audio_config.
(() => {
    const ml = ec.ml
    const F = ml.F

    /** A stride-2, kernel-3, padding-1 convolution's output length. */
    const halve = (n) => (n <= 0 ? 0 : Math.floor((n - 1) / 2) + 1)

    /** The sinusoidal position embedding of the reference (SinusoidsPositionEmbedding): (length, channels). */
    function sinusoids(length, channels) {
        const half = channels / 2
        const inc = Math.log(10000) / (half - 1)
        const inv = ml.arange(half).float().mul(-inc).exp()
        const t = ml.arange(length).float().unsqueeze(1).mul(inv.unsqueeze(0))
        return ml.cat([t.sin(), t.cos()], 1)
    }

    function audioConfig(config) {
        if (config && config.thinker_config) return config.thinker_config.audio_config
        if (config && config.audio_config) return config.audio_config
        return config || {}
    }

    function build(sd, config, opts) {
        const c = audioConfig(config)
        const prefix = (opts && opts.prefix) || "thinker.audio_tower."
        if (sd.has(prefix + "conv2d1.weight")) sd = sd.prefix(prefix)
        const dModel = c.d_model || 896
        const heads = c.encoder_attention_heads || 14
        const nLayers = c.encoder_layers || c.num_hidden_layers || 18
        const chunk = 2 * (c.n_window || 50)
        const windowFrames = c.n_window_infer || 800
        if (windowFrames % chunk !== 0) throw new Error(`audio_encoder: n_window_infer ${windowFrames} is not a whole number of ${chunk}-frame chunks`)
        const chunkTokens = halve(halve(halve(chunk)))
        const conv = (name) => ml.nn.Conv2d(sd, name, {stride: 2, padding: 1})
        const layers = []
        for (let i = 0; i < nLayers; i++) {
            const p = `layers.${i}.`
            layers.push({
                ln1: ml.nn.LayerNorm(sd, p + "self_attn_layer_norm", {eps: 1e-5}),
                q: ml.nn.Linear(sd, p + "self_attn.q_proj"),
                k: ml.nn.Linear(sd, p + "self_attn.k_proj"),
                v: ml.nn.Linear(sd, p + "self_attn.v_proj"),
                o: ml.nn.Linear(sd, p + "self_attn.out_proj"),
                ln2: ml.nn.LayerNorm(sd, p + "final_layer_norm", {eps: 1e-5}),
                fc1: ml.nn.Linear(sd, p + "fc1"),
                fc2: ml.nn.Linear(sd, p + "fc2"),
            })
        }
        const m = {
            conv1: conv("conv2d1"),
            conv2: conv("conv2d2"),
            conv3: conv("conv2d3"),
            convOut: ml.nn.Linear(sd, "conv_out"),
            pos: ml.keep(sinusoids(chunkTokens, dModel)),
            layers,
            lnPost: ml.nn.LayerNorm(sd, "ln_post", {eps: 1e-5}),
            proj1: ml.nn.Linear(sd, "proj1"),
            proj2: ml.nn.Linear(sd, "proj2"),
        }
        const outputDim = sd.shape("proj2.weight")[0]
        const hop = (opts && opts.hop_length) || 160
        const nMels = c.num_mel_bins || 128

        /** Audio tokens for `n` feature frames: 13 per full chunk and the convolutions' length of the rest. */
        function tokensFor(n) {
            n = Math.max(0, Math.floor(n))
            return Math.floor(n / chunk) * chunkTokens + halve(halve(halve(n % chunk)))
        }

        /** The conv stem of chunks (b, mels, frames): (b, tokens, d_model) with each token's position added. */
        function stem(x) {
            let h = F.gelu(m.conv1.forward(x.unsqueeze(1)))
            h = F.gelu(m.conv2.forward(h))
            h = F.gelu(m.conv3.forward(h))
            const [b, ch, f, t] = h.shape
            h = m.convOut.forward(h.permute(0, 3, 1, 2).reshape(b, t, ch * f))
            return h.add(m.pos.narrow(0, 0, t))
        }

        /** One attention window: `len` frames of x (mels, frames) from `w0`, the last chunk padded to `padTo`. */
        function encodeWindow(x, w0, len, padTo) {
            const full = Math.floor(len / chunk)
            const rest = len % chunk
            const parts = []
            if (full > 0) {
                const body = x.narrow(1, w0, full * chunk).reshape(nMels, full, chunk).permute(1, 0, 2)
                parts.push(stem(body).reshape(full * chunkTokens, dModel))
            }
            if (rest > 0) {
                const tail = F.pad(x.narrow(1, w0 + full * chunk, rest), [0, padTo - rest]).unsqueeze(0)
                parts.push(stem(tail).squeeze(0).narrow(0, 0, tokensFor(rest)))
            }
            let h = parts.length === 1 ? parts[0] : ml.cat(parts, 0)
            const n = h.shape[0]
            const hd = dModel / heads
            for (const l of m.layers) {
                const a = l.ln1.forward(h)
                const q = l.q.forward(a).reshape(n, heads, hd).transpose(0, 1)
                const k = l.k.forward(a).reshape(n, heads, hd).transpose(0, 1)
                const v = l.v.forward(a).reshape(n, heads, hd).transpose(0, 1)
                const o = F.scaled_dot_product_attention(q, k, v).transpose(0, 1).reshape(n, dModel)
                h = h.add(l.o.forward(o))
                h = h.add(l.fc2.forward(F.gelu(l.fc1.forward(l.ln2.forward(h)))))
            }
            h = m.lnPost.forward(h)
            return m.proj2.forward(F.gelu(m.proj1.forward(h)))
        }

        /**
         * The embeddings of features (mels, frames) or (1, mels, frames): (tokens_for(frames), output_dim).
         * `start` (a multiple of window_frames) encodes only the windows from there: the whole audio's rows from
         * tokens_for(start) on.
         */
        function encode(features, options) {
            return ml.scope(() => {
                let x = features.ndim === 3 ? features.squeeze(0) : features
                if (x.shape[0] !== nMels) throw new Error(`audio_encoder.encode: expected (${nMels}, frames), got (${x.shape})`)
                if (x.dtype !== "float32") x = x.float()
                const n = x.shape[1]
                const start = (options && options.start) || 0
                if (start % windowFrames !== 0) throw new Error(`audio_encoder.encode: start ${start} is not a multiple of ${windowFrames}`)
                const padTo = n >= chunk ? chunk : n
                const outs = []
                for (let w0 = start; w0 < n; w0 += windowFrames) {
                    outs.push(ml.scope(() => encodeWindow(x, w0, Math.min(windowFrames, n - w0), padTo)))
                }
                if (outs.length === 0) return ml.zeros(0, outputDim)
                return outs.length === 1 ? outs[0] : ml.cat(outs, 0)
            })
        }

        return {
            encode,
            tokens_for: tokensFor,
            /** Feature frames of `n` samples at 16 kHz (Whisper's: one per hop, the last dropped). */
            frames_for: (n) => Math.floor(Math.max(0, n) / hop),
            tokens_for_samples: (n) => tokensFor(Math.floor(Math.max(0, n) / hop)),
            /** Whisper's log-mel features of a 16 kHz signal (samples,): (mels, frames). */
            features: (pcm) => ml.audio.whisper_log_mel(pcm, {n_mels: nMels}),
            chunk_frames: chunk,
            chunk_tokens: chunkTokens,
            window_frames: windowFrames,
            window_tokens: (windowFrames / chunk) * chunkTokens,
            output_dim: outputDim,
            n_mels: nMels,
        }
    }

    /** The model; what it holds is kept, the temporaries of making it freed. */
    const load = (sd, config, opts) => ml.scope(() => build(sd, config, opts))

    return {load}
})()
