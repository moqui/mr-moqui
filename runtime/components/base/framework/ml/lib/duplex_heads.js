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

// What AmphionLive adds to a language model to make it full duplex (docs/dev/JS-ML.md, Libraries; ported from its
// model.py and yield_head.py): the projector of the speech encoder's rows, the fusion of what is said with what is heard,
// and the head that says when to stop talking.
//
// A slot is one step of the language model. An open slot carries a token of the model's own text (or of a prompt), a closed
// one the user's sound of 80 ms.
//
// - project(row): the encoder's row (1024,) as an embedding (1, hidden).
// - fuse(state, carriers, users, closed): the language model's input (slots, hidden) for `slots` slots that are all
//   open or all closed. `carriers` are the embeddings of their text, `users` the projected sound or null for none. It
//   is the carrier (the sound itself on a closed slot), a share of the sound on an open one, and what a window of 38
//   slots makes of both.
// - stop(state, hidden, row, writing): the probability that the model should stop talking now. `hidden` (hidden,) is the
//   language model's last state. While it writes text that state hides an interruption, so the head reads a learned one in
//   its place, and the last 37 rows of sound.
//
// The windows keep the keys and values they look back to, which gives what computing the whole window each time gives.
// `state()` makes a stream's state; the calls replace its tensors and free the ones before.
(() => {
    const ml = ec.ml
    const F = ml.F

    const YIELD_SLOT = 0
    // slots of a prompt run together, a window's attention over them at once
    const TOGETHER = 256

    /** A pre-norm block whose attention reaches `lookback` slots back, with a learned bias for each distance. */
    function window_layer(sd, p, device) {
        const bias = sd.get(p + "relative_bias").float()
        const heads = bias.shape[0]
        const lookback = bias.shape[1] - 1
        const norm1 = ml.nn.LayerNorm(sd, p + "norm1", {eps: 1e-5})
        const norm2 = ml.nn.LayerNorm(sd, p + "norm2", {eps: 1e-5})
        const qkv = ml.nn.Linear(sd, p + "qkv")
        const out_proj = ml.nn.Linear(sd, p + "out_proj")
        const linear1 = ml.nn.Linear(sd, p + "linear1")
        const linear2 = ml.nn.Linear(sd, p + "linear2")
        ml.keep(bias)
        const masks = new Map()

        /** The bias of `t` slots over `past` before them and themselves: (1, heads, t, past + t). */
        function mask_of(past, t) {
            const key = `${past} ${t}`
            if (masks.has(key)) return masks.get(key)
            const m = ml.scope(() => {
                const at = new Int32Array(t * (past + t))
                const off = new Float32Array(t * (past + t))
                for (let i = 0; i < t; i++) {
                    for (let j = 0; j < past + t; j++) {
                        const distance = past + i - j
                        const n = i * (past + t) + j
                        at[n] = Math.min(Math.max(distance, 0), lookback)
                        off[n] = distance < 0 || distance > lookback ? -Infinity : 0
                    }
                }
                const picked = bias.index_select(1, ml.tensor(at, {device}).to("int64")).view(1, heads, t, past + t)
                return picked.add(ml.tensor(off, {device, shape: [t, past + t]})).contiguous()
            })
            // one slot at a time is the live case; a prompt's lengths are not worth keeping
            if (t === 1) masks.set(key, ml.keep(m))
            return m
        }

        return {
            lookback,
            /** Slots x (t, dim) after `before` ({k, v} or null): their output and the keys and values to keep. */
            forward(x, before) {
                const [t, d] = x.shape
                const [q, k0, v0] = qkv
                    .forward(norm1.forward(x))
                    .view(t, 3, heads, d / heads)
                    .permute(1, 2, 0, 3)
                    .chunk(3, 0)
                const k = before ? ml.cat([before.k, k0], 2) : k0
                const v = before ? ml.cat([before.v, v0], 2) : v0
                const all = k.shape[2]
                const a = F.scaled_dot_product_attention(q.contiguous(), k.contiguous(), v.contiguous(), {attn_mask: mask_of(all - t, t)})
                const h = x.add(out_proj.forward(a.transpose(1, 2).reshape(t, d)))
                const keep = Math.min(lookback, all)
                return {
                    x: h.add(linear2.forward(F.gelu(linear1.forward(norm2.forward(h))))),
                    state: {k: k.narrow(2, all - keep, keep).contiguous(), v: v.narrow(2, all - keep, keep).contiguous()}
                }
            }
        }
    }

    function layers_of(sd, prefix, device) {
        const out = []
        for (let i = 0; sd.has(`${prefix}${i}.relative_bias`); i++) out.push(window_layer(sd, `${prefix}${i}.`, device))
        return out
    }

    function run(layers, x, states) {
        const after = []
        layers.forEach((l, i) => {
            const next = ml.scope(() => l.forward(x, states[i]))
            x = next.x
            after.push(next.state)
        })
        return {x, states: after}
    }

    /** `heads` and `projector` are their files' state dicts, at f32. */
    function build(heads, projector) {
        const device = heads.device
        if (heads.has("fusion.text_rms")) throw new Error("duplex_heads: a checkpoint with text_rms is not supported")
        if (!heads.has("audio_yield_head.null_hidden") || !heads.has("audio_yield_head.layers.0.relative_bias")) {
            throw new Error("duplex_heads: only the stop head of the AmphionLive 1.0 releases is supported")
        }
        const linear = (sd, name) => ml.nn.Linear(sd, name)
        const norm = (sd, name) => ml.nn.LayerNorm(sd, name, {eps: 1e-5})

        const proj = {norm: norm(projector, "norm"), fc1: linear(projector, "fc1"), fc2: linear(projector, "fc2")}
        const fusion = {
            carrier: linear(heads, "fusion.carrier_proj"),
            user: linear(heads, "fusion.user_proj"),
            layers: layers_of(heads, "fusion.window_transformer.", device),
            norm: norm(heads, "fusion.norm"),
            up: linear(heads, "fusion.up_proj")
        }
        const open_user = heads.get("fusion.open_user_scale").float().item()
        const residual = heads.get("fusion.residual_scale").float().item()
        const y = "audio_yield_head."
        const stopper = {
            audio_norm: norm(heads, y + "audio_proj.0"),
            audio: linear(heads, y + "audio_proj.1"),
            hidden_norm: norm(heads, y + "thinker_proj.0"),
            hidden: linear(heads, y + "thinker_proj.1"),
            layers: layers_of(heads, y + "layers.", device),
            read_norm: norm(heads, y + "readout.0"),
            read1: linear(heads, y + "readout.1"),
            read2: linear(heads, y + "readout.3"),
            control: linear(heads, "control_head")
        }
        const writing_state = ml.keep(heads.get(y + "null_hidden").float())
        const yielded = ml.keep(heads.get("control_embedding.weight").narrow(0, YIELD_SLOT, 1).float())

        // The window before a stream's first slot is a learned slot, again and again: its keys and values in each layer.
        const before = ml.keep(
            ml.scope(() => {
                const need = fusion.layers.reduce((sum, l) => sum + l.lookback, 0)
                const pad = heads.get("fusion.window_pad").float()
                return run(fusion.layers, pad.unsqueeze(0).expand(need, pad.shape[0]).contiguous(), fusion.layers.map(() => null)).states
            })
        )

        function replace(state, name, next) {
            if (!state.shared[name]) ml.dispose(state[name])
            state.shared[name] = false
            state[name] = ml.keep(next)
        }

        return {
            /** The embedding of the slot after the model was stopped, (1, hidden). */
            yielded,
            state: () => ({fusion: before, stop: stopper.layers.map(() => null), shared: {fusion: true, stop: true}}),
            free(state) {
                if (!state.shared.fusion) ml.dispose(state.fusion)
                if (!state.shared.stop) ml.dispose(state.stop)
                state.shared = {fusion: true, stop: true}
            },
            project: (row) => ml.scope(() => proj.fc2.forward(F.gelu(proj.fc1.forward(proj.norm.forward(row.float().unsqueeze(0)))))),
            fuse(state, carriers, users, closed) {
                const parts = []
                const slots = (closed ? users : carriers).shape[0]
                for (let at = 0; at < slots; at += TOGETHER) {
                    const n = Math.min(TOGETHER, slots - at)
                    const next = ml.scope(() => {
                        const user = users ? users.narrow(0, at, n) : null
                        const carrier = closed ? user : carriers.narrow(0, at, n).float()
                        let z = fusion.carrier.forward(carrier)
                        if (user) z = z.add(fusion.user.forward(user))
                        const {x, states} = run(fusion.layers, z, state.fusion)
                        let out = carrier.add(fusion.up.forward(fusion.norm.forward(x)).mul(residual))
                        if (user && !closed) out = out.add(user.mul(open_user))
                        return {out, states}
                    })
                    replace(state, "fusion", next.states)
                    parts.push(next.out)
                }
                return parts.length === 1 ? parts[0] : ml.cat(parts, 0)
            },
            stop(state, hidden, row, writing) {
                const next = ml.scope(() => {
                    const heard = stopper.audio.forward(stopper.audio_norm.forward(row.float().unsqueeze(0)))
                    const {x, states} = run(stopper.layers, heard, state.stop)
                    const h = (writing ? writing_state : hidden.float()).unsqueeze(0)
                    const both = ml.cat([stopper.hidden.forward(stopper.hidden_norm.forward(h)), x], 1)
                    const more = stopper.read2.forward(F.gelu(stopper.read1.forward(stopper.read_norm.forward(both))))
                    const logit = stopper.control.forward(h).select(1, YIELD_SLOT).add(more.squeeze(1))
                    return {p: logit.sigmoid(), states}
                })
                replace(state, "stop", next.states)
                const p = next.p.item()
                next.p.dispose()
                return p
            }
        }
    }

    const load = (heads, projector) => ml.scope(() => build(heads, projector))

    return {load}
})()
