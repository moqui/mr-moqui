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

// The streaming speech encoder of NVIDIA's Nemotron 3.5 ASR (0.6B, OpenMDW-1.1), a cache-aware FastConformer: 16 kHz
// sound to a row of 1024 for each 80 ms, two rows at a time (docs/dev/JS-ML.md, Libraries). Ported from transformers'
// Nemotron3_5AsrForRNNT encoder, whose tensor names it reads, and AmphionLive's use of it. Only the encoder: the
// transducer that writes text is not here.
//
// - Features: a pre-emphasis of 0.97, a 512-point spectrum over a symmetric Hann window of 400 every 160 samples, 128 Slaney
//   mels, `ln(power + 2^-24)`, no normalization, so a frame does not depend on later sound. They are computed on the CPU.
// - Three causal 3x3 convolutions of stride 2 take 16 feature frames to two rows. 24 layers follow: half a feed-forward,
//   attention with Transformer-XL's relative positions, a causal depthwise convolution over 9 rows, half a feed-forward.
// - A row attends to 56 rows before its chunk and to its chunk (`[56, 1]` in NeMo's words): the first row of a chunk hears
//   80 ms ahead of itself.
// - A stream starts as if after `prime_frames` rows of silence, which run once for the model, and `lag_frames` blocks late.
//
// const enc = ec.ml.require("lib/nemotron_encoder.js").load(sd, config, {prime_frames: 76, lag_frames: 1})
// const stream = enc.open()
// stream.push(pcm16k)      // a Float32Array of any length: the rows it completes, each a tensor (1024,) the caller owns
// stream.close()
(() => {
    const ml = ec.ml
    const F = ml.F

    const RATE = 16000
    const FRAME_SAMPLES = 1280
    const HOP = 160
    const N_FFT = 512
    const WIN = 400
    const PREEMPHASIS = 0.97
    const LOG_GUARD = Math.pow(2, -24)
    // feature frames computed again before a chunk, so that its first ones have their whole window
    const MEL_OVERLAP = 4
    const CHUNK_ROWS = 2

    function build(sd, config, opts) {
        const c = (config && config.encoder_config) || config || {}
        const o = opts || {}
        if (o.prefix !== undefined) sd = sd.prefix(o.prefix)
        else if (sd.has("encoder.layers.0.norm_out.weight")) sd = sd.prefix("encoder.")
        const device = sd.device
        const dim = c.hidden_size || 1024
        const heads = c.num_attention_heads || 8
        const head_dim = dim / heads
        const n_layers = c.num_hidden_layers || 24
        const kernel = c.conv_kernel_size || 9
        const history = (c.sliding_window || 57) - 1
        const channels = c.subsampling_conv_channels || 256
        const n_mels = c.num_mel_bins || 128
        const keys = history + CHUNK_ROWS
        if (c.scale_input) throw new Error("nemotron_encoder: scale_input is not supported")
        if (history % CHUNK_ROWS !== 0) throw new Error(`nemotron_encoder: ${history} rows of history are not whole chunks`)

        const linear = (name) => ml.nn.Linear(sd, name)
        const norm = (name) => ml.nn.LayerNorm(sd, name, {eps: 1e-5})
        const dtype = sd.get("layers.0.norm_out.weight").dtype

        // the sinusoids of the distances `keys - 1` to `-(keys - 1)`, sine and cosine in turn
        const positions = ml.scope(() => {
            const inv = ml.arange(0, dim, 2, {dtype: "float32"}).mul(-Math.log(10000) / dim).exp()
            const t = ml.arange(keys - 1, -keys, -1, {dtype: "float32"}).unsqueeze(1).mul(inv.unsqueeze(0))
            return ml.stack([t.sin(), t.cos()], -1).reshape(2 * keys - 1, dim).to(device).to(dtype)
        })

        const layers = []
        for (let i = 0; i < n_layers; i++) {
            const p = `layers.${i}.`
            const u = sd.get(p + "self_attn.bias_u").view(1, heads, 1, head_dim)
            const v = sd.get(p + "self_attn.bias_v").view(1, heads, 1, head_dim)
            layers.push({
                ff1_norm: norm(p + "norm_feed_forward1"),
                ff1_a: linear(p + "feed_forward1.linear1"),
                ff1_b: linear(p + "feed_forward1.linear2"),
                att_norm: norm(p + "norm_self_att"),
                q: linear(p + "self_attn.q_proj"),
                k: linear(p + "self_attn.k_proj"),
                v: linear(p + "self_attn.v_proj"),
                o: linear(p + "self_attn.o_proj"),
                bias_u: u,
                bias_v: v,
                // the distances' keys, the same for every chunk: (1, heads, head_dim, 2 * keys - 1), scaled as the scores
                rel: ml.scope(() =>
                    linear(p + "self_attn.relative_k_proj")
                        .forward(positions)
                        .view(1, 2 * keys - 1, heads, head_dim)
                        .permute(0, 2, 3, 1)
                        .mul(1 / Math.sqrt(head_dim))
                        .contiguous()
                ),
                conv_norm: norm(p + "norm_conv"),
                // the pointwise convolutions are linear layers over a row
                point1: ml.scope(() => sd.get(p + "conv.pointwise_conv1.weight").squeeze(2).contiguous()),
                depth: ml.scope(() => sd.get(p + "conv.depthwise_conv.weight").squeeze(1).t().contiguous()),
                depth_norm: norm(p + "conv.norm"),
                point2: ml.scope(() => sd.get(p + "conv.pointwise_conv2.weight").squeeze(2).contiguous()),
                ff2_norm: norm(p + "norm_feed_forward2"),
                ff2_a: linear(p + "feed_forward2.linear1"),
                ff2_b: linear(p + "feed_forward2.linear2"),
                out_norm: norm(p + "norm_out")
            })
        }
        const stem = {
            conv_in: {weight: sd.get("subsampling.conv_in.weight"), bias: sd.get("subsampling.conv_in.bias")},
            layers: [],
            linear: linear("subsampling.linear")
        }
        for (let i = 0; sd.has(`subsampling.layers.${i}.depthwise_conv.weight`); i++) {
            const p = `subsampling.layers.${i}.`
            stem.layers.push({
                // (channels, 1, 3, 1, 3), to multiply a map's windows
                depth: ml.scope(() => sd.get(p + "depthwise_conv.weight").reshape(channels, 1, 3, 1, 3).contiguous()),
                depth_bias: sd.get(p + "depthwise_conv.bias").view(channels, 1, 1),
                point: ml.scope(() => sd.get(p + "pointwise_conv.weight").reshape(channels, channels).contiguous()),
                point_bias: sd.get(p + "pointwise_conv.bias")
            })
        }
        const window = ml.hann_window(WIN, {periodic: false, device: "cpu"})
        const filters = ml.scope(() =>
            ml.audio
                .mel_filterbank({n_freqs: N_FFT / 2 + 1, f_min: 0, f_max: RATE / 2, n_mels, sample_rate: RATE, norm: "slaney", mel_scale: "slaney"})
                .to("cpu")
        )
        // the functions below hold these, which a scope does not see
        ml.keep([layers, stem, window, filters])

        /** The log-mel features (frames, mels) of `x`, a Float32Array padded with zeros at both ends. */
        function features(x) {
            const s = ml.tensor(x, {device: "cpu"})
            const e = ml.cat([s.narrow(0, 0, 1), s.narrow(0, 1, x.length - 1).sub(s.narrow(0, 0, x.length - 1).mul(PREEMPHASIS))], 0)
            const z = ml.audio.stft(e, {n_fft: N_FFT, hop_length: HOP, win_length: WIN, window, center: true, pad_mode: "constant"})
            const power = z.real.square().add(z.imag.square()).transpose(0, 1)
            return power.matmul(filters).add(LOG_GUARD).log()
        }

        /** The rows and columns of a causal 3x3 convolution's windows of stride 2 over `n`, one window after another. */
        const windows = new Map()
        function windows_of(n) {
            if (!windows.has(n)) {
                const count = Math.floor((n - 3) / 2) + 1
                const at = new Int32Array(count * 3)
                for (let i = 0; i < at.length; i++) at[i] = 2 * Math.floor(i / 3) + (i % 3)
                windows.set(n, {count, at: ml.keep(ml.tensor(at, {device}).to("int64"))})
            }
            return windows.get(n)
        }

        /** A map (channels, time, mels) after the time rows it needs from before it, and zeros beside its mels. */
        function causal(x, before, state) {
            const padded = ml.cat([before, F.pad(x, [2, 1])], 1)
            state.push(padded.narrow(1, padded.shape[1] - 1, 1).contiguous())
            return padded
        }

        /** Feature frames (time, mels) to rows (rows, dim). `before` is each convolution's last row, of the stream so far. */
        function subsample(mel, before, state, first) {
            // the stream's first chunk has a second row of zeros before it
            const lead = (x) => (first ? F.pad(x, [0, 0, 1, 0]) : x)
            let x = lead(causal(mel.unsqueeze(0), before[0], state))
            x = F.relu(F.conv2d(x.unsqueeze(0), stem.conv_in.weight, stem.conv_in.bias, {stride: 2}).squeeze(0))
            stem.layers.forEach((l, i) => {
                x = lead(causal(x, before[i + 1], state))
                const t = windows_of(x.shape[1])
                const f = windows_of(x.shape[2])
                x = x.index_select(1, t.at).index_select(2, f.at).reshape(channels, t.count, 3, f.count, 3)
                x = x.mul(l.depth).sum([2, 4]).add(l.depth_bias)
                x = F.relu(F.linear(x.permute(1, 2, 0), l.point.contiguous(), l.point_bias)).permute(2, 0, 1)
            })
            const t = x.shape[1]
            return stem.linear.forward(x.transpose(0, 1).reshape(t, channels * x.shape[2]))
        }

        /** Which of the `keys` positions a chunk that starts at row `seen` may attend to; null when all of them. */
        function mask_of(seen) {
            if (seen >= history) return null
            const m = new Float32Array(keys)
            for (let j = 0; j < keys; j++) m[j] = seen - history + j >= 0 ? 0 : -Infinity
            return ml.tensor(m, {device}).to(dtype)
        }

        function layer_forward(l, x, before, mask) {
            const t = x.shape[0]
            const half = (n, a, b, y) => y.add(b.forward(F.silu(a.forward(n.forward(y)))).mul(0.5))
            x = half(l.ff1_norm, l.ff1_a, l.ff1_b, x)

            const y = l.att_norm.forward(x)
            const split = (z) => z.view(1, t, heads, head_dim).transpose(1, 2)
            const q = split(l.q.forward(y))
            const k = ml.cat([before.k, split(l.k.forward(y))], 2)
            const v = ml.cat([before.v, split(l.v.forward(y))], 2)
            // Row i's distances to the keys start at `t - 1 - i` of the distances' scores.
            const by_distance = q.add(l.bias_v).matmul(l.rel)
            const rows = []
            for (let i = 0; i < t; i++) rows.push(by_distance.narrow(2, i, 1).narrow(3, t - 1 - i, keys))
            let bias = ml.cat(rows, 2)
            if (mask) bias = bias.add(mask)
            const a = F.scaled_dot_product_attention(q.add(l.bias_u), k, v, {attn_mask: bias})
            x = x.add(l.o.forward(a.transpose(1, 2).reshape(t, dim)))

            const h = F.glu(F.linear(l.conv_norm.forward(x), l.point1), -1)
            const wide = ml.cat([before.conv, h], 0)
            const conv = []
            for (let i = 0; i < t; i++) conv.push(wide.narrow(0, i, kernel).mul(l.depth).sum(0))
            x = x.add(F.linear(F.silu(l.depth_norm.forward(ml.stack(conv, 0))), l.point2))

            x = half(l.ff2_norm, l.ff2_a, l.ff2_b, x)
            return {
                x: l.out_norm.forward(x),
                state: {
                    k: k.narrow(2, t, history).contiguous(),
                    v: v.narrow(2, t, history).contiguous(),
                    conv: wide.narrow(0, t, kernel - 1).contiguous()
                }
            }
        }

        /** A stream's state before any sound. */
        function empty() {
            return ml.scope(() => {
                const zeros = (...size) => ml.zeros(size, {dtype, device})
                const stems = []
                let f = n_mels
                for (let i = 0; i <= stem.layers.length; i++) {
                    stems.push(zeros(i === 0 ? 1 : channels, 1, f + 3))
                    f = Math.floor(f / 2) + 1
                }
                return {
                    stems,
                    layers: layers.map(() => ({
                        k: zeros(1, heads, history, head_dim),
                        v: zeros(1, heads, history, head_dim),
                        conv: zeros(kernel - 1, dim)
                    }))
                }
            })
        }

        /** Feature frames to rows, and the state after them. The state given stays as it is. */
        function encode(mel, state, seen) {
            return ml.scope(() => {
                const stems = []
                let x = subsample(mel.to(device).to(dtype), state.stems, stems, seen === 0)
                if (x.shape[0] !== CHUNK_ROWS) throw new Error(`nemotron_encoder: ${mel.shape[0]} feature frames gave ${x.shape[0]} rows`)
                const mask = mask_of(seen)
                const after = []
                layers.forEach((l, i) => {
                    const next = ml.scope(() => layer_forward(l, x, state.layers[i], mask))
                    x = next.x
                    after.push(next.state)
                })
                return {rows: x, state: {stems, layers: after}}
            })
        }

        /** The samples up to which a chunk that ends before feature frame `mel_end` needs the sound. */
        const samples_for = (mel_end) => (mel_end - 1) * HOP + N_FFT / 2

        /** A stream over `at`: its state, the sound it still needs and where that starts, its feature frames and rows. */
        function stream(at) {
            const s = Object.assign({}, at)
            let shared = at.shared
            const free = () => {
                if (!shared) ml.dispose(s.state)
                shared = false
            }
            return {
                push(pcm) {
                    if (pcm.length > 0) {
                        const joined = new Float32Array(s.sound.length + pcm.length)
                        joined.set(s.sound)
                        joined.set(pcm, s.sound.length)
                        s.sound = joined
                    }
                    const out = []
                    for (;;) {
                        const mel_end = s.mels + (s.mels === 0 ? 8 * (CHUNK_ROWS - 1) + 1 : 8 * CHUNK_ROWS)
                        const need = samples_for(mel_end)
                        if (s.base + s.sound.length < need) return out
                        const from = Math.max(0, s.mels - MEL_OVERLAP)
                        const next = ml.scope(() => {
                            const mel = features(s.sound.slice(from * HOP - s.base, need - s.base))
                            const {rows, state} = encode(mel.narrow(0, s.mels - from, mel_end - s.mels), s.state, s.rows)
                            const each = []
                            for (let i = 0; i < CHUNK_ROWS; i++) each.push(rows.select(0, i).contiguous())
                            return {each, state}
                        })
                        free()
                        s.state = ml.keep(next.state)
                        for (const row of next.each) out.push(ml.keep(row))
                        s.rows += CHUNK_ROWS
                        s.mels = mel_end
                        const keep = Math.max(0, s.mels - MEL_OVERLAP) * HOP
                        if (keep > s.base) {
                            s.sound = s.sound.slice(keep - s.base)
                            s.base = keep
                        }
                    }
                },
                close: free,
                at: () => s
            }
        }

        const prime = o.prime_frames === undefined ? 0 : o.prime_frames
        const lag = o.lag_frames || 0
        if (prime % CHUNK_ROWS !== 0) throw new Error(`nemotron_encoder: prime_frames ${prime} is not a multiple of ${CHUNK_ROWS}`)
        const start = {state: ml.keep(empty()), sound: new Float32Array(0), base: 0, mels: 0, rows: 0, shared: true}
        let primed = start
        if (prime > 0) {
            const quiet = stream(start)
            const rows = quiet.push(new Float32Array(prime * FRAME_SAMPLES))
            if (rows.length !== prime) throw new Error(`nemotron_encoder: ${prime} frames of silence gave ${rows.length} rows`)
            ml.dispose(rows)
            primed = Object.assign({}, quiet.at(), {shared: true})
        }
        const late = new Float32Array(primed.sound.length + lag * FRAME_SAMPLES)
        late.set(primed.sound)

        return {
            dim,
            frame_samples: FRAME_SAMPLES,
            rate: RATE,
            features: (pcm) => ml.scope(() => features(pcm)),
            /** A stream of its own. */
            open: () => stream(Object.assign({}, primed, {sound: late}))
        }
    }

    const load = (sd, config, opts) => ml.scope(() => build(sd, config, opts))

    return {load}
})()
