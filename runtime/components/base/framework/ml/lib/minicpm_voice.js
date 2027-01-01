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
// MiniCPM-o 5.5's voice (plans/ML-Helper-Initial.md, docs/dev/JS-ML.md): speech of the text its language model writes, as
// it writes it. Ported from its makers' modeling_minicpmo.py (MiniCPMTTS) and minicpmo-utils 2.0.7 (stepaudio2: the flow
// is Step-Audio 2's, the vocoder CosyVoice 3's), for the published GGUF files.
//
// 1. The speech decoder: a Llama of 20 layers that takes the written tokens, each its own embedding with the language
//    model's hidden state added, and gives 25 speech tokens a second.
// 2. The flow: a conformer over the speech tokens and a diffusion transformer of 16 layers that makes mel frames of
//    them, two a token, in 5 steps. The published cache of a voice is what it goes on from, so there is no other voice.
//    A token is heard with the three after it.
// 3. The vocoder: a pitch, an excitation of 9 harmonics and noise, and a HiFi-GAN of three stages that ends in an
//    inverse STFT. 24 kHz, 480 samples a frame, 8 frames behind.
//
// const v = ec.ml.require("lib/minicpm_voice.js").load({speech, encoder, flow, extra, vocoder, prompt}, {device, flow_dtype})
// const turn = v.turn({seed})                    // what it says until it is done, then another
// turn.say(ids, hidden, last)                    // written tokens and their hidden states (n, 2048): a Float32Array of 24 kHz
//                                                // sound, about a second for each call, empty while too little is there
// turn.end()                                     // stopped before its end
(() => {
    const ml = ec.ml
    const F = ml.F

    // ---- the speech decoder ----

    const TEXT_END = 248101
    const SPEECH_BEGINS = 248100
    const SPEECH_END = 6561
    // a call decides 26 and gives 25, as theirs: the last is decided again with the next text
    const DECIDED = 26
    const TEMPERATURE = 0.8
    const PENALTY = 1.05
    const LOOK_BACK = 16

    function speech_decoder(file, o) {
        const T = ml.require("lib/transformer.js")
        const sd = ml.load(file, {device: o.device, dtype: o.speech_dtype})
        const tf = T.load(sd, T.config(sd.config(), {embed: null, tie_word_embeddings: false, vocab_size: 1}))
        // only looked up, 380 MB: beside the host's other memory
        const text = ml.nn.Embedding(ml.load(file, {device: "cpu", dtype: "float16", only: "emb_text"}), "emb_text")
        const code = ml.nn.Embedding(sd, "emb_code.0")
        const head = ml.keep(sd.get("head_code.0.weight"))
        const one = ml.nn.Linear(sd, "projector_semantic.linear1")
        const two = ml.nn.Linear(sd, "projector_semantic.linear2")
        const {device, dtype} = tf.norm.weight

        const written = ids => text.forward(ml.tensor(Int32Array.from(ids), {device: "cpu"})).to(device).to(dtype)

        // What it goes on from: the text and its hidden states, and the mark that speech begins.
        function condition(ids, hidden, last) {
            const parts = []
            if (ids.length) {
                const said = two.forward(F.relu(one.forward(hidden.to(device).to(dtype))))
                parts.push(written(ids).add(F.normalize(said.float(), {dim: -1}).to(dtype)))
            }
            parts.push(written(last ? [TEXT_END, SPEECH_BEGINS] : [SPEECH_BEGINS]))
            return ml.cat(parts, 0).unsqueeze(0)
        }

        // The next speech token: `made` are this call's so far.
        function choose(state, made, open) {
            const logits = ml.scope(() => F.linear(state, head).float().div(TEMPERATURE).reshape(-1).to_array())
            const seen = new Map()
            for (const id of made.slice(-LOOK_BACK)) seen.set(id, (seen.get(id) || 0) + 1)
            for (const [id, times] of seen) {
                const by = PENALTY ** times
                logits[id] = logits[id] < 0 ? logits[id] * by : logits[id] / by
            }
            if (!open) logits[SPEECH_END] = -Infinity
            if (o.greedy) {
                let best = 0
                for (let i = 1; i < logits.length; i++) if (logits[i] > logits[best]) best = i
                return best
            }
            return ml.scope(() => o.sampler.sample(ml.tensor(logits, {device: "cpu"}), {temperature: 1}))
        }

        return {
            begin: () => ({cache: T.new_cache(tf, 4096)}),
            /** The speech tokens that go on for this text, at most 25. */
            speak(turn, ids, hidden, last) {
                const first = turn.cache.length === 0
                const made = []
                const step = embeds => ml.scope(() => ml.keep(T.forward(tf, null, {inputs_embeds: embeds, cache: turn.cache, hidden: false, hidden_at: "last"}).hidden_at))
                for (let i = 0; i < DECIDED; i++) {
                    const state = ml.scope(() =>
                        ml.keep(step(i ? code.forward(ml.tensor([made[i - 1]], {dtype: "uint32", device})).to(dtype).unsqueeze(0) : condition(ids, hidden, last)))
                    )
                    // it may end where the text does, and at its first words
                    const id = choose(state, made, last || first)
                    state.dispose()
                    if (id === SPEECH_END) return made
                    if (i + 1 < DECIDED) made.push(id)
                }
                return made
            },
            /** Whether the turn has room for another call's. */
            room: turn => turn.cache.length + 128 < 4096
        }
    }

    // ---- the flow: speech tokens to mel frames ----

    const WIDTH = 512
    const HEADS = 8
    const HEAD = WIDTH / HEADS
    const AHEAD = 3
    const STEPS = 5
    const GUIDANCE = 0.7
    const MELS = 80
    // what is heard back beside the voice's own sound, in mel frames
    const HISTORY = 100
    // positions either way that a conformer layer can tell
    const REACH = 512

    const split = x => x.reshape(x.shape[0], x.shape[1], HEADS, HEAD).transpose(1, 2)
    const joined = x => x.transpose(1, 2).reshape(x.shape[0], x.shape[2], WIDTH)
    const conv = (sd, name) => ({w: ml.keep(sd.get(name + ".weight")), b: ml.keep(sd.get(name + ".bias"))})
    const kept = (sd, name) => ml.keep(sd.get(name))

    /** The voice's own frames and the last `HISTORY` of the rest, as the makers cut a cache that grew past both. */
    function trimmed(x, dim, voice, history) {
        const n = x.shape[dim]
        if (n <= voice + history) return x
        return ml.cat([x.narrow(dim, 0, voice), x.narrow(dim, n - history, history)], dim)
    }

    function conformer(file, o) {
        const sd = ml.load(file, {device: o.device, dtype: o.flow_dtype})
        const linear = name => ml.nn.Linear(sd, name)
        // sines of how far a key is before its query, from REACH - 1 down to 1 - REACH
        const far = ml.scope(() => {
            const at = ml.arange(2 * REACH - 1, {device: "cpu"}).float().neg().add(REACH - 1).unsqueeze(1)
            const by = ml.arange(0, WIDTH, 2, {device: "cpu"}).float().mul(-Math.log(10000) / WIDTH).exp()
            const angles = at.mul(by)
            return ml.keep(ml.stack([angles.sin(), angles.cos()], 2).reshape(2 * REACH - 1, WIDTH))
        })
        const layer = p => ({
            ln1: ml.nn.LayerNorm(sd, p + "norm_mha", {eps: 1e-12}),
            ln2: ml.nn.LayerNorm(sd, p + "norm_ff", {eps: 1e-12}),
            q: linear(p + "self_attn.linear_q"),
            k: linear(p + "self_attn.linear_k"),
            v: linear(p + "self_attn.linear_v"),
            o: linear(p + "self_attn.linear_out"),
            fc1: linear(p + "feed_forward.w_1"),
            fc2: linear(p + "feed_forward.w_2"),
            by_content: ml.keep(sd.get(p + "self_attn.pos_bias_u").unsqueeze(1).contiguous()),
            by_place: ml.keep(sd.get(p + "self_attn.pos_bias_v").unsqueeze(1).contiguous()),
            // (1, heads, head, places)
            places: ml.scope(() => {
                const w = sd.get(p + "self_attn.linear_pos.weight")
                return ml.keep(split(F.linear(far.to(w.device).to(w.dtype), w).unsqueeze(0)).transpose(2, 3).contiguous())
            })
        })
        const embed = name => ({fc: linear(name + ".out.0"), ln: ml.nn.LayerNorm(sd, name + ".out.1", {eps: 1e-5})})
        const m = {
            embed: embed("embed"),
            again: embed("up_embed"),
            ahead: conv(sd, "pre_lookahead_layer.conv1"),
            back: conv(sd, "pre_lookahead_layer.conv2"),
            up: conv(sd, "up_layer.conv"),
            slow: [0, 1, 2, 3, 4, 5].map(i => layer(`encoders.${i}.`)),
            fast: [0, 1, 2, 3].map(i => layer(`up_encoders.${i}.`)),
            ln: ml.nn.LayerNorm(sd, "after_norm", {eps: 1e-5})
        }
        far.dispose()
        const into = (e, x) => e.ln.forward(e.fc.forward(x)).mul(Math.sqrt(WIDTH))

        function attend(l, x, past) {
            const n = x.shape[1]
            const q = split(l.q.forward(x))
            const k = ml.cat([past.k, split(l.k.forward(x))], 2)
            const v = ml.cat([past.v, split(l.v.forward(x))], 2)
            const all = k.shape[2]
            // each query's own row of places, shifted by one from the one before it
            const wide = 2 * all - 1
            const place = q.add(l.by_place).matmul(l.places.narrow(3, REACH - all, wide))
            const slid = F.pad(place, [1, 0]).reshape(1, HEADS, wide + 1, n).narrow(2, 1, wide).reshape(1, HEADS, n, wide).narrow(3, 0, all)
            const scores = q.add(l.by_content).matmul(k.transpose(2, 3)).add(slid).div(Math.sqrt(HEAD))
            return {y: l.o.forward(joined(scores.softmax(-1).matmul(v))), k, v}
        }

        function through(layers, x, past, next, voice, history) {
            layers.forEach((l, i) => {
                x = ml.scope(() => {
                    const a = attend(l, l.ln1.forward(x), past[i])
                    next.push(ml.keep({k: trimmed(a.k, 2, voice, history).contiguous(), v: trimmed(a.v, 2, voice, history).contiguous()}))
                    const y = x.add(a.y)
                    return y.add(l.fc2.forward(F.silu(l.fc1.forward(l.ln2.forward(y)))))
                })
            })
            return x
        }

        /** Of embedded speech tokens `(1, n, 512)`, the last three the ones ahead unless it is the end: `(1, 2 n, 512)`. */
        function forward(tokens, state, last, voice) {
            const next = {slow: [], fast: []}
            let x = into(m.embed, tokens)
            if (last) x = F.pad(x, [0, 0, 0, AHEAD])
            const ahead = F.leaky_relu(F.conv1d(x.transpose(1, 2), m.ahead.w, m.ahead.b))
            const heard = ml.cat([state.heard, ahead], 2)
            next.heard = ml.keep(heard.narrow(2, heard.shape[2] - 2, 2).contiguous())
            x = F.conv1d(heard, m.back.w, m.back.b).transpose(1, 2).add(x.narrow(1, 0, x.shape[1] - AHEAD))
            x = through(m.slow, x, state.slow, next.slow, voice / 2, HISTORY / 2)
            const doubled = ml.cat([state.doubled, F.interpolate(x.transpose(1, 2).contiguous(), {scale_factor: 2, mode: "nearest"})], 2)
            next.doubled = ml.keep(doubled.narrow(2, doubled.shape[2] - 4, 4).contiguous())
            x = into(m.again, F.conv1d(doubled, m.up.w, m.up.b).transpose(1, 2))
            x = through(m.fast, x, state.fast, next.fast, voice, HISTORY)
            return {x: m.ln.forward(x), next}
        }
        return {forward, dtype: m.ahead.w.dtype, device: m.ahead.w.device}
    }

    // x tanh(softplus(x)), with nothing in it that half precision cannot hold
    const mish = x => x.mul(x.relu().add(x.abs().neg().exp().add(1).log()).tanh())

    function diffusion(file, o) {
        const sd = ml.load(file, {device: o.device, dtype: o.flow_dtype})
        const p = "estimator."
        const linear = name => ml.nn.Linear(sd, p + name)
        const times = Array.from({length: STEPS + 1}, (_, i) => 1 - Math.cos((i / STEPS) * 0.5 * Math.PI))
        // what each step's time does to each layer never changes: made once
        const clock = ml.scope(() => {
            const half = 128
            const by = ml.arange(half, {device: "cpu"}).float().mul(-Math.log(10000) / half).exp()
            const angles = ml.tensor(times.slice(0, STEPS).map(t => t * 1000), {dtype: "float32", device: "cpu"}).unsqueeze(1).mul(by)
            const w = sd.get(p + "in_proj.weight")
            const wave = ml.cat([angles.cos(), angles.sin()], 1).to(w.device).to(w.dtype)
            return ml.keep(F.silu(linear("t_embedder.mlp.2").forward(F.silu(linear("t_embedder.mlp.0").forward(wave)))))
        })
        // for each step the `n` shifts, scales and gates, (1, 1, 512) each
        const turned = (name, n) =>
            ml.scope(() => {
                const all = linear(name).forward(clock).reshape(STEPS, n, 1, 1, WIDTH)
                return ml.keep(Array.from({length: STEPS}, (_, s) => Array.from({length: n}, (_, i) => all.select(0, s).select(0, i).contiguous())))
            })
        const blocks = []
        for (let i = 0; i < 16; i++) {
            const b = `blocks.${i}.`
            const norm = name => ml.nn.LayerNorm(sd, p + b + name, {eps: 1e-5})
            blocks.push({
                q: linear(b + "attn.to_q"),
                k: linear(b + "attn.to_k"),
                v: linear(b + "attn.to_v"),
                o: linear(b + "attn.proj"),
                qn: norm("attn.q_norm"),
                kn: norm("attn.k_norm"),
                fc1: linear(b + "mlp.fc1"),
                fc2: linear(b + "mlp.fc2"),
                one: conv(sd, p + b + "conv.block.1"),
                mid: norm("conv.block.3"),
                two: conv(sd, p + b + "conv.block.6"),
                by: turned(b + "adaLN_modulation.1", 9)
            })
        }
        const m = {into: linear("in_proj"), out: linear("final_layer.linear"), by: turned("final_layer.adaLN_modulation.1", 2)}
        clock.dispose()
        const plain = (x, shift, scale) => F.layer_norm(x, WIDTH, null, null, 1e-6).mul(scale.add(1)).add(shift)

        function block(l, x, by, past, voice) {
            const y = plain(x, by[0], by[1])
            const q = l.qn.forward(split(l.q.forward(y)))
            // the new before the old, which is what is cut away later
            const k = ml.cat([l.kn.forward(split(l.k.forward(y))), past.k], 2)
            const v = ml.cat([split(l.v.forward(y)), past.v], 2)
            x = x.add(by[2].mul(l.o.forward(joined(F.scaled_dot_product_attention(q, k, v)))))
            const seen = ml.cat([past.one, plain(x, by[6], by[7]).transpose(1, 2)], 2)
            const inner = mish(l.mid.forward(F.conv1d(seen, l.one.w, l.one.b).transpose(1, 2))).transpose(1, 2)
            const then = ml.cat([past.two, inner], 2)
            x = x.add(by[8].mul(F.conv1d(then, l.two.w, l.two.b).transpose(1, 2)))
            x = x.add(by[5].mul(l.fc2.forward(F.gelu(l.fc1.forward(plain(x, by[3], by[4])), {approximate: "tanh"}))))
            const tail = t => t.narrow(2, t.shape[2] - 2, 2).contiguous()
            const next = {k: trimmed(k, 2, voice, HISTORY).contiguous(), v: trimmed(v, 2, voice, HISTORY).contiguous(), one: tail(seen), two: tail(then)}
            return {x, next: ml.keep(next)}
        }

        /** Mel frames `(1, 80, n)` out of `x` noise, `mu` the conformer's (1, n, 80) and `speaker` (1, 80). */
        function forward(x, mu, speaker, state, voice) {
            const n = mu.shape[1]
            const none = ml.zeros_like(mu)
            const told = ml.cat([mu, speaker.unsqueeze(1).expand(1, n, MELS), none], 2)
            const both = ml.cat([told, ml.zeros_like(told)], 0)
            x = x.transpose(1, 2)
            const next = []
            for (let s = 0; s < STEPS; s++) {
                const old = x
                x = ml.scope(() => {
                    const pair = ml.cat([old, old], 0).to(both.dtype)
                    let h = m.into.forward(ml.cat([pair, both], 2))
                    const kept = []
                    blocks.forEach((l, i) => {
                        h = ml.scope(() => {
                            const made = block(l, h, l.by[s], state[s][i], voice)
                            kept.push(made.next)
                            return made.x
                        })
                    })
                    next.push(kept)
                    const way = m.out.forward(plain(h, m.by[s][0], m.by[s][1])).float()
                    const [given, free] = way.chunk(2, 0)
                    return old.add(given.mul(1 + GUIDANCE).sub(free.mul(GUIDANCE)).mul(times[s + 1] - times[s]))
                })
            }
            return {mel: x.transpose(1, 2).contiguous(), next}
        }
        return {forward}
    }

    function mel_maker(files, o) {
        const encoder = conformer(files.encoder, o)
        const maker = diffusion(files.flow, o)
        const sd = ml.load(files.extra, {device: o.device, dtype: o.flow_dtype})
        const tokens = ml.nn.Embedding(sd, "input_embedding")
        const project = ml.nn.Linear(sd, "encoder_proj")
        const {device, dtype} = encoder

        // The voice: where both parts are after its own sound. What a turn goes on from, and never lets go of.
        const c = ml.load(files.prompt, {device, dtype})
        const get = name => c.get("prompt_cache." + name)
        const whole = get("conformer_att_cache")
        const voice = whole.shape[2]
        const [speaker, start] = ml.scope(() => {
            const heard = get("conformer_cnn_cache").transpose(1, 2)
            const kv = (i, n) => ({k: whole.narrow(0, i, 1).narrow(2, 0, n).narrow(3, 0, HEAD).contiguous(), v: whole.narrow(0, i, 1).narrow(2, 0, n).narrow(3, HEAD, HEAD).contiguous()})
            const att = get("estimator_att_cache")
            const cnn = get("estimator_cnn_cache")
            const layers = cnn.shape[1] / STEPS
            if (cnn.shape[1] % STEPS) throw new Error("minicpm_voice: a voice's cache of another number of steps")
            const flow = Array.from({length: STEPS}, (_, s) =>
                Array.from({length: layers}, (_, i) => {
                    const at = s * layers + i
                    const mine = att.narrow(1, at * HEADS, HEADS)
                    const seen = cnn.select(1, at).transpose(1, 2)
                    return {
                        k: mine.narrow(3, 0, HEAD).contiguous(),
                        v: mine.narrow(3, HEAD, HEAD).contiguous(),
                        one: seen.narrow(1, 0, WIDTH).contiguous(),
                        two: seen.narrow(1, WIDTH, WIDTH).contiguous()
                    }
                })
            )
            const said = F.normalize(get("spk_cb").reshape(1, -1).float(), {dim: 1}).to(dtype)
            return ml.keep([
                ml.nn.Linear(sd, "spk_embed_affine_layer").forward(said),
                {
                    heard: heard.narrow(2, 0, 2).contiguous(),
                    doubled: heard.narrow(2, 2, 4).contiguous(),
                    slow: [0, 1, 2, 3, 4, 5].map(i => kv(i, voice / 2)),
                    fast: [6, 7, 8, 9].map(i => kv(i, voice)),
                    flow
                }
            ])
        })

        return {
            start,
            /** The mel frames of `ids`, two for each but the last three (all where they are the `last`). */
            forward(turn, ids, last) {
                const old = turn.flow
                const mel = ml.scope(() => {
                    const heard = encoder.forward(tokens.forward(ml.tensor(ids, {dtype: "uint32", device})).unsqueeze(0), old, last, voice)
                    const mu = project.forward(heard.x)
                    const noise = o.noise.flow(old.flow[0][0].k.shape[2], mu.shape[1]).to(device).to("float32")
                    const made = maker.forward(noise, mu, speaker, old.flow, voice)
                    turn.flow = Object.assign(heard.next, {flow: made.next})
                    return ml.keep(made.mel)
                })
                if (old !== start) ml.dispose(old)
                return mel
            }
        }
    }

    // ---- the vocoder: mel frames to sound ----

    const RATE = 24000
    const HOP = 480
    const HARMONICS = 9
    const LOUD = 0.1
    const VOICED = 10
    const HISS = 0.003
    const FFT = {n_fft: 16, hop_length: 4, win_length: 16}
    // frames a pitch looks back and ahead, frames the rest looks ahead, and frames before its own that still tell in one
    const PITCH_BACK = 8
    const PITCH_AHEAD = 3
    const SOUND_AHEAD = 5
    const SOUND_BACK = 31
    const BEHIND = PITCH_AHEAD + SOUND_AHEAD

    function vocoder(file, o) {
        const sd = ml.load(file, {device: o.device, dtype: "float32"})
        const device = sd.device
        const window = ml.keep(ml.hann_window(16, {device}))
        const stft = Object.assign({window}, FFT)
        // `n` before what is there
        const causal = (x, c, dilation) => F.conv1d(F.pad(x, [(c.w.shape[2] - 1) * (dilation || 1), 0]), c.w, c.b, {dilation: dilation || 1})
        const residual = p =>
            [1, 3, 5].map((dilation, i) => ({
                dilation,
                a1: kept(sd, `${p}activations1.${i}.alpha`),
                c1: conv(sd, `${p}convs1.${i}`),
                a2: kept(sd, `${p}activations2.${i}.alpha`),
                c2: conv(sd, `${p}convs2.${i}`)
            }))
        const bend = (x, a) => F.snake_beta(x, a, a, {logscale: false, eps: 1e-9})
        const around = (block, x) =>
            block.reduce((y, l) => ml.scope(() => y.add(causal(bend(causal(bend(y, l.a1), l.c1, l.dilation), l.a2), l.c2))), x)
        const m = {
            pitch: [0, 2, 4, 6, 8].map(i => conv(sd, `f0_predictor.condnet.${i}`)),
            tell: ml.nn.Linear(sd, "f0_predictor.classifier"),
            mix: sd.get("m_source.l_linear.weight").to("cpu").to_array(),
            bias: sd.get("m_source.l_linear.bias").to("cpu").to_array()[0],
            into: conv(sd, "conv_pre"),
            stages: [
                [8, 15],
                [5, 3],
                [3, 1]
            ].map(([up, down], i) => ({
                up,
                down,
                wide: conv(sd, `ups.${i}`),
                source: conv(sd, `source_downs.${i}`),
                beside: residual(`source_resblocks.${i}.`),
                around: [0, 1, 2].map(k => residual(`resblocks.${3 * i + k}.`))
            })),
            out: conv(sd, "conv_post")
        }
        const mix = ml.keep(ml.tensor(m.mix, {shape: [HARMONICS, 1], device}))

        // The pitch of each frame of `mel` but the last three, which are only heard (all where it is the end).
        function pitch(mel, last) {
            return ml.scope(() => {
                let x = last ? F.pad(mel, [0, PITCH_AHEAD]) : mel
                m.pitch.forEach((c, i) => {
                    x = F.elu(i ? causal(x, c) : F.conv1d(x, c.w, c.b))
                })
                return m.tell.forward(x.transpose(1, 2)).abs().reshape(-1).to("cpu").to_array()
            })
        }

        // What the throat gives: harmonics of the pitch whose phase goes on from frame to frame, and noise.
        function excitation(turn, f0) {
            const n = f0.length
            const [steady, hiss] = [new Float32Array(n), new Float32Array(n)]
            for (let f = 0; f < n; f++) {
                const voiced = f0[f] > VOICED
                let sum = m.bias
                for (let h = 0; h < HARMONICS; h++) {
                    turn.phase[h] = (turn.phase[h] + (((f0[f] * (h + 1)) / RATE) % 1) * HOP) % 1
                    if (voiced) sum += m.mix[h] * LOUD * Math.sin(2 * Math.PI * turn.phase[h])
                }
                steady[f] = sum
                hiss[f] = voiced ? HISS : LOUD / 3
            }
            const each = values => ml.tensor(values, {shape: [n, 1], device}).expand(n, HOP).reshape(1, 1, n * HOP)
            const noise = o.noise.throat(turn.pitched * HOP, n * HOP).to(device).matmul(mix).reshape(1, 1, n * HOP)
            return each(steady).add(each(hiss).mul(noise)).tanh()
        }

        // The sound of all of `mel` but its last five frames (all where it is the end).
        function sound(mel, source, last) {
            const frames = mel.shape[2]
            const told = last ? frames : frames - 4
            const {real, imag} = ml.audio.stft(source.reshape(1, frames * HOP), stft)
            const throat = ml.cat([real, imag], 1).narrow(2, 0, told * 120 + 1)
            let x = F.conv1d(last ? F.pad(mel, [0, 4]) : mel, m.into.w, m.into.b)
            m.stages.forEach((l, i) => {
                x = ml.scope(() => {
                    let y = causal(F.interpolate(F.leaky_relu(x, 0.1), {scale_factor: l.up, mode: "nearest"}), l.wide)
                    if (i === 2) y = ml.cat([y.narrow(2, 1, 1), y], 2)
                    const s = l.down === 1 ? F.conv1d(throat, l.source.w, l.source.b) : F.conv1d(F.pad(throat, [l.down - 1, 0]), l.source.w, l.source.b, {stride: l.down})
                    y = y.add(around(l.beside, s))
                    return l.around.map(block => around(block, y)).reduce((a, b) => a.add(b)).div(3)
                })
            })
            x = causal(F.leaky_relu(x), m.out)
            const loud = x.narrow(1, 0, 9).exp().clamp(null, 100)
            const turn = x.narrow(1, 9, 9).sin()
            const pcm = ml.audio.istft(loud.mul(turn.cos()), loud.mul(turn.sin()), stft).reshape(-1)
            return pcm.narrow(0, 0, (last ? told : told - 1) * HOP).clamp(-0.99, 0.99)
        }

        return {
            begin: () => ({mel: null, source: null, first: 0, pitched: 0, given: 0, phase: new Float64Array(HARMONICS)}),
            end: turn => ml.dispose([turn.mel, turn.source]),
            /** The samples that more mel frames make sure of, all that are left where it is the end. */
            forward(turn, mel, last) {
                const [had, before] = [turn.mel, turn.source]
                return ml.scope(() => {
                    const parts = [had, mel].filter(Boolean)
                    if (!parts.length) return new Float32Array(0)
                    const all = parts.length > 1 ? ml.cat(parts, 2) : parts[0]
                    const frames = turn.first + all.shape[2]
                    const pitched = Math.max(turn.pitched, last ? frames : frames - PITCH_AHEAD)
                    let source = before
                    if (pitched > turn.pitched) {
                        const from = Math.max(turn.first, turn.pitched - PITCH_BACK)
                        const f0 = pitch(all.narrow(2, from - turn.first, frames - from), last).slice(turn.pitched - from)
                        const more = excitation(turn, f0)
                        source = source ? ml.cat([source, more], 2) : more
                    }
                    turn.pitched = pitched
                    const sure = Math.max(turn.given, last ? pitched : pitched - SOUND_AHEAD)
                    let pcm = new Float32Array(0)
                    if (sure > turn.given) {
                        const from = Math.max(turn.first, turn.given - SOUND_BACK)
                        const at = from - turn.first
                        const made = sound(all.narrow(2, at, pitched - from), source.narrow(2, at * HOP, (pitched - from) * HOP), last)
                        pcm = made.narrow(0, (turn.given - from) * HOP, (sure - turn.given) * HOP).to("cpu").to_array()
                        turn.given = sure
                    }
                    const keep = Math.max(turn.first, turn.given - SOUND_BACK)
                    const cut = keep - turn.first
                    turn.mel = ml.keep(all.narrow(2, cut, all.shape[2] - cut).clone())
                    turn.source = source && ml.keep(source.narrow(2, cut * HOP, source.shape[2] - cut * HOP).clone())
                    turn.first = keep
                    ml.dispose([had, before])
                    return pcm
                })
            }
        }
    }

    // ---- a turn ----

    const QUIET = 4218
    const LEAD = 3
    // tokens the flow takes together, and with the ones ahead
    const TOGETHER = 25
    const FLAT = 2
    // where the quiet before a turn meets its first word the vocoder clicks: both sides are drawn down to nothing there
    const SEAM = 2 * LEAD * HOP
    const SEAM_HALF = 0.03 * RATE

    /** What the files' weights take on the GPU, about: the written words' table is not there. */
    function size_of(files, o) {
        const size = (file, dtype, but) => {
            const sd = ml.load(file, {device: "cpu"})
            const numbers = sd.keys().reduce((n, name) => n + (name === but ? 0 : sd.shape(name).reduce((a, b) => a * b, 1)), 0)
            return numbers * (dtype === "float32" ? 4 : 2)
        }
        const flow = [files.encoder, files.flow, files.extra, files.prompt].reduce((n, file) => n + size(file, o.flow_dtype), 0)
        return flow + size(files.vocoder, "float32") + (files.speech ? size(files.speech, o.speech_dtype, "emb_text.weight") : 0)
    }

    function build(files, options) {
        const o = Object.assign({flow_dtype: "float32", speech_dtype: "float32"}, options)
        o.noise = o.noise || {
            flow: (_, frames) => ml.randn(1, MELS, frames, {device: "cpu"}),
            throat: (_, samples) => ml.rand(samples, HARMONICS, {device: "cpu"})
        }
        const decoder = files.speech ? speech_decoder(files.speech, o) : null
        const mels = mel_maker(files, o)
        const voice = vocoder(files.vocoder, o)

        /** Speech tokens to sound, as they come. */
        function sounding() {
            const turn = {flow: mels.start}
            const sound = voice.begin()
            let waiting = Array(LEAD).fill(QUIET)
            let flat = FLAT
            let passed = 0
            let first = true
            let over = false

            function piece(ids, last) {
                const mel = ids.length ? mels.forward(turn, ids, last) : null
                if (mel && flat) {
                    // the first frames as quiet as the quietest of each band
                    const n = Math.min(flat, mel.shape[2])
                    flat -= n
                    const level = ml.scope(() => mel.min(2, true).values.expand(1, MELS, n).contiguous())
                    const calm = ml.scope(() => ml.keep(ml.cat([level, mel.narrow(2, n, mel.shape[2] - n)], 2)))
                    ml.dispose([mel, level])
                    return heard(calm, last)
                }
                return heard(mel, last)
            }
            function heard(mel, last) {
                const pcm = voice.forward(sound, mel, last)
                if (o.on_mel && mel) o.on_mel(mel)
                if (mel) mel.dispose()
                for (let i = Math.max(0, SEAM - SEAM_HALF - passed); i < pcm.length && passed + i < SEAM + SEAM_HALF; i++) {
                    pcm[i] *= 0.5 - 0.5 * Math.cos(Math.PI * Math.min(1, Math.abs(passed + i - SEAM) / SEAM_HALF))
                }
                passed += pcm.length
                if (!first || !pcm.length) return pcm
                first = false
                if (last) return pcm
                // a second's tokens then give a second's sound from the first on
                const whole = new Float32Array(BEHIND * HOP + pcm.length)
                whole.set(pcm, BEHIND * HOP)
                return whole
            }
            const end = () => {
                if (over) return
                over = true
                if (turn.flow !== mels.start) ml.dispose(turn.flow)
                voice.end(sound)
            }
            return {
                push(ids, last) {
                    waiting = waiting.concat(ids)
                    const parts = []
                    while (waiting.length >= TOGETHER + AHEAD) {
                        parts.push(piece(waiting.slice(0, TOGETHER + AHEAD), false))
                        waiting = waiting.slice(TOGETHER)
                    }
                    if (last) {
                        parts.push(piece(waiting, true))
                        waiting = []
                        end()
                    }
                    const pcm = new Float32Array(parts.reduce((n, part) => n + part.length, 0))
                    parts.reduce((at, part) => (pcm.set(part, at), at + part.length), 0)
                    return pcm
                },
                end
            }
        }

        return {
            rate: RATE,
            /** What its weights take where they are. */
            bytes: size_of(files, o),
            sounding,
            turn(opts) {
                o.sampler = new ml.Sampler((opts && opts.seed) || undefined)
                const speaking = decoder.begin()
                const sound = sounding()
                return {
                    /** `speech`, when given, takes the speech tokens (a test's). */
                    say(ids, hidden, last, speech) {
                        const made = decoder.room(speaking) ? decoder.speak(speaking, ids, hidden, last) : []
                        if (speech) speech.push(...made)
                        return sound.push(made, last)
                    },
                    end() {
                        speaking.cache.layers = []
                        sound.end()
                    }
                }
            }
        }
    }

    const load = (files, options) => ml.scope(() => build(files, options))

    return {load}
})()
