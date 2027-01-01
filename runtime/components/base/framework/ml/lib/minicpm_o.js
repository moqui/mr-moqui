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

// MiniCPM-o 5.5's eyes and ears (plans/ML-Helper-Initial.md, docs/dev/JS-ML.md): what turns pictures, sounds and the
// frames and sound of a video into tokens of its prompt, ported from its makers' processing_minicpmo.py,
// modeling_minicpmo.py and mrope_canvas.py. `ml/minicpm_o.js` chats with them.
//
// Pictures. A SigLIP tower (patches of 14 pixels, 27 layers) that merges its patches 2 by 2 after the seventh layer and
// 2 by 2 again at its end, so a token is 56 by 56 pixels. A picture is seen whole at about 448 by 448, and one larger
// than that also in up to 9 slices of about that size, which is what reads small text. In the prompt:
//   <image_id>0</image_id><image>[tokens]</image><slice>[tokens]</slice><slice>...</slice>\n<slice>...
// Its tokens lie on one canvas (`canvas`): a slice at its place, the whole picture spread over all of it, the marks at
// the edges; one position in time, and the text goes on past the canvas's longer side.
//
// Sounds. Whisper medium's encoder at 16 kHz, each second hearing itself and those before it, then 10 tokens a second,
// in pieces of 30 seconds. <|audio_start|>[tokens]<|audio_end|>, their positions as text's.
//
// Video. Frames, one token run of at most 64 each (no slices and no number), each followed by its stretch of the sound.
//
// const s = ec.ml.require("lib/minicpm_o.js").load({vision, audio}, {device, vision_dtype, audio_dtype})   // GGUF files
// s.picture(bytes, {slices: 9})     // what a picture is, by its size: its marks in the prompt, its tokens' positions
// s.sound(bytes_or_pcm), s.video([frame bytes], sound, {every: 1})
// Each gives {text(n), spans: [{tokens, layout, hash, rows}], run(ms)}: `text(n)` its text in the prompt as picture `n`,
// `run` a turn of encoding it (true once all is), after which each span has its `rows`.
(() => {
    const ml = ec.ml
    const F = ml.F

    const PATCH = 14
    // patches a side of a token: the merge inside the tower and the one at its end
    const MERGE = 4
    const TOKEN = PATCH * MERGE
    const SCALE = 448
    const MOST_SLICES = 9
    // the learned positions are a square of so many
    const PLACES = 70
    // the layer the first merge comes after
    const MERGE_AFTER = 6
    const LAYERS = 27
    const HEADS = 16

    const RATE = 16000
    const HOP = 160
    const PIECE = 30 * RATE
    // of the encoder's 50 frames a second: a token's, and those that hear one another
    const POOL = 5
    const TOGETHER = 50

    const UNK = "<unk>"
    const refused = why => new Error(`image refused: ${why}`)
    const unheard = why => new Error(`request refused: a sound: ${why}`)

    // Python's round: halves to even
    const round = x => {
        const down = Math.floor(x)
        const rest = x - down
        return rest < 0.5 || (rest === 0.5 && down % 2 === 0) ? down : down + 1
    }
    const whole = side => Math.max(round(side / TOKEN) * TOKEN, TOKEN)

    // ---- pictures: sizes ----

    // The size a picture (or a slice) is resampled to: its shape at about 448 by 448, where it is larger or `up`.
    function fit(width, height, up) {
        if (width * height > SCALE * SCALE || up) {
            const r = width / height
            height = Math.trunc(SCALE / Math.sqrt(r))
            width = Math.trunc(height * r)
        }
        return [whole(width), whole(height)]
    }

    // The columns and rows a picture is sliced in, or null: as many slices as it has 448 by 448s, one more or one fewer,
    // in the grid whose shape is nearest the picture's.
    function slicing(width, height, most) {
        const count = Math.min(Math.ceil((width * height) / (SCALE * SCALE)), most)
        if (count <= 1) return null
        const shape = Math.log(width / height)
        let best = [1, 1]
        let least = Infinity
        for (const n of [count - 1, count, count + 1]) {
            if (n === 1 || n > most) continue
            for (let cols = 1; cols <= n; cols++) {
                if (n % cols) continue
                const off = Math.abs(shape - Math.log(cols / (n / cols)))
                if (off < least) {
                    best = [cols, n / cols]
                    least = off
                }
            }
        }
        return best
    }

    // {whole: [w, h], grid: [cols, rows] | null, slice: [w, h] | null} in pixels.
    function plan(width, height, most) {
        const grid = slicing(width, height, most)
        if (!grid) return {whole: fit(width, height, true), grid: null, slice: null}
        const [cols, rows] = grid
        const cell = (side, n) => Math.max(round(side / n) * n, n) / n
        return {whole: fit(width, height, false), grid, slice: fit(cell(width, cols), cell(height, rows), true)}
    }

    // ---- pictures: positions ----

    // torch.linspace(0, last, n).round()
    function spread(last, n) {
        if (n === 1) return [0]
        const step = Math.fround(last / (n - 1))
        const at = i => (i < Math.floor(n / 2) ? Math.fround(step * i) : Math.fround(last - Math.fround(step * (n - i - 1))))
        return Array.from({length: n}, (_, i) => round(at(i)))
    }

    // Where the tokens of a picture lie, its marks' too, from the position its first would have as text: `{positions,
    // advance, embedded}`, as `Qwen4.image` takes them. `seen` its rows and columns of tokens, `grid` its columns and rows
    // of slices, `slice` a slice's rows and columns.
    function canvas(seen, grid, slice) {
        const positions = []
        const embedded = []
        const put = (row, col) => positions.push(0, row, col)
        const block = (down, across) => {
            const from = positions.length / 3
            for (const row of down) for (const col of across) put(row, col)
            embedded.push(from, positions.length / 3)
        }
        const count = (n, from) => Array.from({length: n}, (_, i) => from + i)
        const [rows, cols] = seen
        const [across, down] = grid || [1, 1]
        const [height, width] = grid ? [down * slice[0], across * slice[1]] : seen
        put(-1, -1)
        if (grid) block(spread(height - 1, rows), spread(width - 1, cols))
        else block(count(rows, 0), count(cols, 0))
        put(height, width)
        for (let r = 0; grid && r < down; r++) {
            for (let c = 0; c < across; c++) {
                const [top, left] = [r * slice[0], c * slice[1]]
                put(top, left)
                block(count(slice[0], top), count(slice[1], left))
                put(top + slice[0] - 1, left + slice[1] - 1)
            }
            // the new line between two rows of slices, past the row's right edge
            if (r + 1 < down) put((r + 1) * slice[0] - 1, width)
        }
        return {positions, advance: Math.max(height, width) + 1, embedded}
    }

    // ---- the towers' layers ----

    const bytes_of = sd =>
        sd.keys().reduce((n, name) => n + sd.shape(name).reduce((a, b) => a * b, 1), 0) * (sd.dtype === "float32" ? 4 : 2)

    const linear = (sd, name) => ml.nn.Linear(sd, name)
    const norm = (sd, name, eps) => ml.nn.LayerNorm(sd, name, {eps})

    // Attention over `x` (batch, tokens, d) by `m`'s projections, `mask` of what each token sees, all with none, and all of
    // what the `cache` has.
    function attend(m, x, heads, mask, cache) {
        const [b, n, d] = x.shape
        const split = t => t.reshape(b, n, heads, d / heads).transpose(1, 2)
        let [k, v] = [split(m.k.forward(x)), split(m.v.forward(x))]
        if (cache) [k, v] = cache.append(k, v)
        const y = F.scaled_dot_product_attention(split(m.q.forward(x)), k, v, mask)
        return m.o.forward(y.transpose(1, 2).reshape(b, n, d))
    }

    function vision(file, opts) {
        const sd = ml.load(file, opts)
        const attention = p => ({
            q: linear(sd, p + "attn_q"),
            k: linear(sd, p + "attn_k"),
            v: linear(sd, p + "attn_v"),
            o: linear(sd, p + "attn_out")
        })
        const weight = sd.get("v.patch_embd.weight")
        const d = weight.shape[0]
        // the file names the two halves of a layer's MLP the wrong way round
        const swapped = sd.shape("v.blk.0.ffn_down.weight")[1] === d
        const blocks = []
        for (let i = 0; i < LAYERS; i++) {
            const p = `v.blk.${i}.`
            blocks.push(
                Object.assign(attention(p), {
                    ln1: norm(sd, p + "ln1", 1e-6),
                    ln2: norm(sd, p + "ln2", 1e-6),
                    fc1: linear(sd, p + (swapped ? "ffn_down" : "ffn_up")),
                    fc2: linear(sd, p + (swapped ? "ffn_up" : "ffn_down"))
                })
            )
        }
        const m = {
            // a patch is one product of its 588 values
            patch: ml.keep(weight.reshape(d, 3 * PATCH * PATCH).transpose(0, 1).contiguous()),
            patch_bias: ml.keep(sd.get("v.patch_embd.bias").reshape(d)),
            places: ml.keep(sd.get("v.position_embd.weight")),
            blocks,
            merge: Object.assign(attention("v.vit_merger."), {
                ln1: norm(sd, "v.vit_merger.ln1", 1e-6),
                ln2: norm(sd, "v.vit_merger.ds_ln", 1e-6),
                fc1: linear(sd, "v.vit_merger.ds_ffn_up"),
                fc2: linear(sd, "v.vit_merger.ds_ffn_down")
            }),
            post: norm(sd, "v.post_ln", 1e-6),
            out: {ln: norm(sd, "mm.input_norm", 1e-6), up: linear(sd, "mm.up"), down: linear(sd, "mm.down")}
        }

        // The learned position of each patch: the nearest of 70 a side.
        const nearest = n => Array.from({length: n}, (_, i) => Math.min(PLACES - 1, Math.floor((i * PLACES) / n)))
        function places(rows, cols) {
            const across = nearest(cols)
            const ids = nearest(rows).flatMap(r => across.map(c => r * PLACES + c))
            return m.places.index_select(0, ml.tensor(ids, {dtype: "int64", device: m.places.device}))
        }

        // (rows * cols, d) as (rows / 2 * cols / 2, 4, d), each four neighbours together.
        const fours = (x, rows, cols) =>
            x.reshape(rows / 2, 2, cols / 2, 2, d).permute(0, 2, 1, 3, 4).reshape((rows * cols) / 4, 4, d)

        // The tokens of `pixels` (1, 3, h, w): (h / 56 * w / 56, 2048).
        const encode = pixels =>
            ml.scope(() => {
                let [rows, cols] = [pixels.shape[2] / PATCH, pixels.shape[3] / PATCH]
                const patches = pixels
                    .to(m.patch.device)
                    .to(m.patch.dtype)
                    .reshape(3, rows, PATCH, cols, PATCH)
                    .permute(1, 3, 0, 2, 4)
                    .reshape(rows * cols, 3 * PATCH * PATCH)
                let x = patches.matmul(m.patch).add(m.patch_bias).add(places(rows, cols)).unsqueeze(0)
                m.blocks.forEach((l, i) => {
                    x = ml.scope(() => {
                        const y = x.add(attend(l, l.ln1.forward(x), HEADS))
                        return y.add(l.fc2.forward(F.gelu(l.fc1.forward(l.ln2.forward(y)), {approximate: "tanh"})))
                    })
                    if (i !== MERGE_AFTER) return
                    x = ml.scope(() => {
                        const four = fours(x.squeeze(0), rows, cols)
                        const y = four.add(attend(m.merge, m.merge.ln1.forward(four), HEADS))
                        const flat = m.merge.ln2.forward(y.reshape(y.shape[0], 4 * d))
                        const z = m.merge.fc2.forward(F.gelu(m.merge.fc1.forward(flat), {approximate: "tanh"}))
                        return z.add(y.mean(1)).unsqueeze(0)
                    })
                    rows /= 2
                    cols /= 2
                })
                const four = fours(m.post.forward(x).squeeze(0), rows, cols).reshape((rows * cols) / 4, 4 * d)
                return m.out.down.forward(F.gelu(m.out.up.forward(m.out.ln.forward(four)))).float().to("cpu")
            })
        return {encode, bytes: bytes_of(sd)}
    }

    function hearing(file, opts) {
        const sd = ml.load(file, opts)
        const bias = name => ml.keep(sd.get(name + ".bias").reshape(-1))
        const heads = sd.meta("encoder_attention_heads")
        const layers = []
        for (let i = 0; i < sd.meta("encoder_layers"); i++) {
            const p = `encoder.blocks.${i}.`
            layers.push({
                ln1: norm(sd, p + "attn_ln", 1e-5),
                q: linear(sd, p + "attn.query"),
                k: linear(sd, p + "attn.key"),
                v: linear(sd, p + "attn.value"),
                o: linear(sd, p + "attn.out"),
                ln2: norm(sd, p + "mlp_ln", 1e-5),
                fc1: linear(sd, p + "mlp.0"),
                fc2: linear(sd, p + "mlp.2")
            })
        }
        const m = {
            conv1: {w: ml.keep(sd.get("encoder.conv1.weight")), b: bias("encoder.conv1")},
            conv2: {w: ml.keep(sd.get("encoder.conv2.weight")), b: bias("encoder.conv2")},
            places: ml.keep(sd.get("encoder.positional_embedding")),
            layers,
            post: norm(sd, "encoder.ln_post", 1e-5),
            one: linear(sd, "audio_projector.linear1"),
            two: linear(sd, "audio_projector.linear2")
        }
        const {device, dtype} = m.places

        // What each of `n` frames sees: those of its second and of the seconds before.
        function sees(n) {
            const second = ml.arange(n).float().div(TOGETHER).floor()
            return second.unsqueeze(1).ge(second.unsqueeze(0)).to(device)
        }

        // The log-mel features of at most 30 seconds, `(80, a hundred a second)`.
        function features(pcm) {
            const frames = Math.ceil(pcm.shape[0] / HOP)
            // as if silence came after it to 30 seconds
            const after = Math.min(PIECE - pcm.shape[0], 4 * HOP)
            const mel = ml.audio.whisper_log_mel(after > 0 ? F.pad(pcm, [0, after]) : pcm, {n_mels: 80})
            return mel.narrow(1, 0, frames)
        }

        // The layers over the frames `x`, and the tokens of each five of them.
        function understood(x, mask, caches) {
            const heard = m.layers.reduce(
                (x, l, i) =>
                    ml.scope(() => {
                        const y = x.add(attend(l, l.ln1.forward(x), heads, mask, caches && caches[i]))
                        return y.add(l.fc2.forward(F.gelu(l.fc1.forward(l.ln2.forward(y)))))
                    }),
                x
            )
            const y = m.two.forward(F.relu(m.one.forward(m.post.forward(heard)))).squeeze(0)
            const tokens = Math.floor(y.shape[0] / POOL)
            return y.narrow(0, 0, tokens * POOL).reshape(tokens, POOL, y.shape[1]).mean(1).float().to("cpu")
        }
        const convolved = mel => {
            const x = F.gelu(F.conv1d(mel.unsqueeze(0).to(device).to(dtype), m.conv1.w, m.conv1.b, 1, 1))
            return F.gelu(F.conv1d(x, m.conv2.w, m.conv2.b, 2, 1)).transpose(1, 2)
        }

        // The tokens of at most 30 seconds, `(ten a second, 2048)`, or null of less than a tenth.
        const encode = pcm =>
            ml.scope(() => {
                const x = convolved(features(pcm))
                const n = x.shape[1]
                if (n < POOL) return null
                return understood(x.add(m.places.narrow(0, 0, n)), n > TOGETHER ? sees(n) : undefined)
            })

        // Hears on: a second at a time, each with what came before it in its half minute. The makers take the mel frames of
        // all of the sound they still have again each second; here a second's are taken once, and only the loudest of each
        // is kept, which is all that the rest changes.
        function listen() {
            const [WHOLE, WINDOW] = [100, 400]
            // silence before the first second, and two frames more either side than are kept
            const LEAD = 560
            const MORE = 2
            let caches = null
            let second = 0
            let left = new Float32Array(WINDOW / 2 + LEAD)
            let loudest = []
            const forget = () => {
                for (const cache of caches || []) cache.reset()
                caches = null
            }
            return {
                /** The ten tokens `(10, 2048)` of the next second, 16000 samples. */
                hear(pcm) {
                    if (pcm.length !== RATE) throw unheard(`${pcm.length} samples are not a second's`)
                    const all = new Float32Array(left.length + RATE)
                    all.set(left)
                    all.set(pcm, left.length)
                    const before = second ? MORE : 0
                    const frames = before + WHOLE + MORE
                    const rows = ml.scope(() => {
                        // one more for its loudness, as theirs
                        const sound = ml.tensor(all.subarray(0, frames * HOP + WINDOW), {device: "cpu"})
                        const mel = ml.audio
                            .mel_spectrogram(sound, {sample_rate: RATE, n_fft: WINDOW, hop_length: HOP, n_mels: 80, power: 2, center: false, norm: "slaney", mel_scale: "slaney", f_min: 0, f_max: RATE / 2})
                            .clamp(1e-10, null)
                            .log()
                            .div(Math.LN10)
                        const top = (from, n) => mel.narrow(1, from, n).max().item()
                        loudest.push(top(before, WHOLE))
                        const after = top(before + WHOLE, MORE + 1)
                        if (loudest.length === 30) loudest = loudest.slice(10)
                        // the first seconds as they are: what is loud is not known yet
                        const floor = second < 4 ? -10 : Math.max(after, ...loudest) - 8
                        const x = convolved(mel.narrow(1, 0, frames).clamp(floor, null).add(4).div(4))
                        if (!caches || caches[0].length + x.shape[1] >= m.places.shape[0]) {
                            forget()
                            caches = m.layers.map(() => new ml.KVCache({dim: 2, max_len: m.places.shape[0]}))
                        }
                        const past = caches[0].length
                        return ml.keep(understood(x.narrow(1, before / 2, TOGETHER).add(m.places.narrow(0, past, TOGETHER)), undefined, caches))
                    })
                    second++
                    left = all.slice((before + WHOLE - MORE) * HOP)
                    return rows
                },
                end: forget
            }
        }
        return {encode, features, listen, bytes: bytes_of(sd)}
    }

    // The tokens of `samples` of sound, in pieces of 30 seconds.
    function tokens_of(samples) {
        const piece = n => Math.floor(Math.floor((Math.ceil(n / HOP) + 1) / 2) / POOL)
        return Math.floor(samples / PIECE) * piece(PIECE) + piece(samples % PIECE)
    }

    function build(files, options) {
        const o = options || {}
        const at = dtype => ({device: o.device, dtype})
        const eye = files.vision ? vision(files.vision, at(o.vision_dtype)) : null
        const ear = files.audio ? hearing(files.audio, at(o.audio_dtype)) : null

        // `work`, one part a turn, and the turns' end: `run(ms)` goes on for about that long (all of it with none given) and
        // says whether it is done.
        function turns(work, done) {
            let ended = false
            return ms => {
                const until = ms === undefined || ms === null ? Infinity : Date.now() + ms
                while (!ended) {
                    const next = work.shift()
                    if (next) next()
                    if (!work.length) {
                        done()
                        ended = true
                    } else if (Date.now() >= until) return false
                }
                return true
            }
        }

        const joined = parts => (parts.length === 1 ? parts[0] : ml.cat(parts, 0))

        function picture(bytes, opts) {
            if (!eye) throw refused("the model was loaded with no vision tower")
            const most = (opts && opts.slices) || MOST_SLICES
            const {width, height} = ml.image_size(bytes)
            const p = plan(width, height, most)
            const cells = ([w, h]) => [h / TOKEN, w / TOKEN]
            const layout = canvas(cells(p.whole), p.grid, p.slice && cells(p.slice))
            const read = size => ml.read_image(bytes, {width: size[0], height: size[1], device: "cpu", dtype: "float32"})
            const span = {
                tokens: layout.positions.length / 3,
                layout,
                hash: ml.sha256("minicpm-o picture", String(most), bytes),
                rows: null
            }
            const parts = []
            const work = [() => parts.push(ml.keep(eye.encode(read(p.whole))))]
            let sliced = null
            for (let r = 0; p.grid && r < p.grid[1]; r++)
                for (let c = 0; c < p.grid[0]; c++)
                    work.push(() => {
                        const [w, h] = p.slice
                        if (!sliced) sliced = ml.keep(read([w * p.grid[0], h * p.grid[1]]))
                        parts.push(ml.keep(ml.scope(() => eye.encode(sliced.narrow(2, r * h, h).narrow(3, c * w, w)))))
                    })
            const marked = (open, size, close) => open + UNK.repeat((size[0] * size[1]) / (TOKEN * TOKEN)) + close
            const row = p.grid && marked("<slice>", p.slice, "</slice>").repeat(p.grid[0])
            const text = marked("<image>", p.whole, "</image>") + (row ? Array(p.grid[1]).fill(row).join("\n") : "")
            return {
                // a frame of a video has no number
                text: n => (n === undefined ? text : `<image_id>${n}</image_id>${text}`),
                spans: [span],
                run: turns(work, () => {
                    span.rows = ml.keep(joined(parts))
                    sliced = null
                })
            }
        }

        // A picture at a glance: the brightness, 0 to 1, of 192 by 108 cells.
        function glance(bytes) {
            return ml.scope(() => ml.read_image(bytes, {width: 192, height: 108, device: "cpu", dtype: "float32"}).mean(1).mul(0.5).add(0.5).flatten().to_array())
        }

        // A sound: the file's bytes (WAV or Ogg Opus) or 16 kHz samples. `every` seconds have a span each, one for all of it
        // with none given. What is over 30 seconds is heard in pieces of that.
        function sound(source, opts) {
            if (!ear) throw unheard("the model was loaded with no audio encoder")
            let pcm
            try {
                pcm = source instanceof Uint8Array ? ml.audio.decode(source, {rate: RATE}) : ml.tensor(source, {dtype: "float32"})
            } catch (e) {
                throw unheard(String((e && e.message) || e))
            }
            pcm = ml.keep(pcm.to("cpu"))
            const samples = pcm.shape[0]
            const total = tokens_of(samples)
            if (!total) throw unheard("it is shorter than a tenth of a second")
            const every = opts && opts.every ? opts.every * 10 : total
            const name = ml.sha256("minicpm-o sound", source instanceof Uint8Array ? source : new Uint8Array(source.buffer, source.byteOffset, source.byteLength))
            const spans = []
            for (let from = 0; from < total; from += every) {
                const tokens = Math.min(every, total - from)
                const positions = Array.from({length: tokens}, (_, i) => [i, i, i]).flat()
                spans.push({tokens, layout: {positions, advance: tokens}, hash: ml.sha256(name, `${from} ${tokens}`), rows: null})
            }
            const parts = []
            const work = []
            for (let from = 0; from < samples; from += PIECE)
                work.push(() => {
                    const heard = ear.encode(pcm.narrow(0, from, Math.min(PIECE, samples - from)))
                    if (heard) parts.push(ml.keep(heard))
                })
            const text = span => `<|audio_start|>${UNK.repeat(span.tokens)}<|audio_end|>`
            return {
                text: () => spans.map(text).join(""),
                pieces: () => spans.map(text),
                spans,
                run: turns(work, () => {
                    const all = joined(parts)
                    let from = 0
                    for (const span of spans) {
                        span.rows = ml.keep(all.narrow(0, from, span.tokens).contiguous())
                        from += span.tokens
                    }
                    pcm = null
                })
            }
        }

        // A video: its frames in order, one each `every` seconds, each with its stretch of the sound after it.
        function video(frames, source, opts) {
            const every = Math.max(1, Math.round((opts && opts.every) || 1))
            const seen = frames.map(bytes => picture(bytes, {slices: 1}))
            const heard = source ? sound(source, {every}) : null
            const pieces = heard ? heard.pieces() : []
            const count = Math.max(seen.length, pieces.length)
            const text = []
            const spans = []
            for (let i = 0; i < count; i++) {
                if (i < seen.length) {
                    text.push(seen[i].text())
                    spans.push(...seen[i].spans)
                }
                if (i < pieces.length) {
                    text.push(pieces[i])
                    spans.push(heard.spans[i])
                }
            }
            const parts = heard ? [...seen, heard] : seen
            return {
                text: () => text.join(""),
                spans,
                run: ms => {
                    const until = ms === undefined || ms === null ? Infinity : Date.now() + ms
                    for (const part of parts) {
                        const left = until === Infinity ? undefined : Math.max(0, until - Date.now())
                        if (!part.run(left)) return false
                        if (Date.now() >= until && part !== parts[parts.length - 1]) return false
                    }
                    return true
                }
            }
        }

        return {
            sees: !!eye,
            hears: !!ear,
            picture,
            glance,
            sound,
            video,
            features: ear && ear.features,
            /** Hears a live sound: `hear(second)` its next 16000 samples' tokens, `end()` lets go of it. */
            listen: ear && ear.listen,
            /** What their weights take where they are. */
            bytes: (eye ? eye.bytes : 0) + (ear ? ear.bytes : 0),
            /** The text that stands for an embedding, for `Qwen4`'s `image_token`. */
            token: UNK
        }
    }

    /** The encoders of the GGUF files there are; what they hold is kept, the temporaries of making them freed. */
    const load = (files, options) => ml.scope(() => build(files, options))

    return {load, plan, canvas, tokens_of}
})()
