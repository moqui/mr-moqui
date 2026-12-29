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

// What diffusion transformers share (plans/archive/Image-Generation.md): `ec.ml.require('lib/diffusion.js')`.
//
// - `flow_sigmas(steps, {shift, mu})`: the noise levels of a flow-matching Euler sampler, `steps + 1` of them from 1
//   down to 0 (diffusers' FlowMatchEulerDiscreteScheduler over `linspace(1, 1/steps, steps)`): `shift` moves them as
//   `s * x / (1 + (s - 1) * x)`, `mu` as `e^mu / (e^mu + 1/x - 1)` (its dynamic shifting).
// - `euler(x, velocity, sigma, next)`: one step, `x + (next - sigma) * velocity`.
// - `timestep_embedding(t, dim, {max_period, device, flip})`: the sinusoidal embedding of one time, `(1, dim)`, cosines
//   first (diffusers' `flip_sin_to_cos`).
// - `rope_axes(axes, {theta, device})`: `cos` and `sin` tables, `(tokens, pairs)`, for `F.rope`'s interleaved style, of
//   tokens with a position on each axis: `axes` is a list of `{dim, positions}`, `positions` a typed array of one value
//   a token. Computed in f64, as the references do.
// - `patchify(x, p)`: a latent `(1, c, h, w)` as `(1, h/p * w/p, p * p * c)` tokens, row by row, each patch's channels
//   last; `unpatchify(x, h, w, p)` the reverse.
;(() => {
    function flow_sigmas(steps, opts) {
        const o = opts || {}
        if (!Number.isInteger(steps) || steps < 1) throw new Error(`diffusion: ${steps} steps`)
        const out = new Float64Array(steps + 1)
        for (let i = 0; i < steps; i++) {
            const x = 1 - i / steps
            if (o.mu !== undefined && o.mu !== null) out[i] = Math.exp(o.mu) / (Math.exp(o.mu) + (1 / x - 1))
            else {
                const s = o.shift || 1
                out[i] = (s * x) / (1 + (s - 1) * x)
            }
        }
        return out
    }

    function euler(x, velocity, sigma, next) {
        return x.add(velocity.mul(next - sigma))
    }

    function timestep_embedding(t, dim, opts) {
        const o = opts || {}
        const half = dim / 2
        const max_period = o.max_period || 10000
        const out = new Float32Array(dim)
        for (let i = 0; i < half; i++) {
            const angle = t * Math.exp((-Math.log(max_period) * i) / half)
            out[i] = Math.cos(angle)
            out[half + i] = Math.sin(angle)
        }
        return ec.ml.tensor(out, Object.assign({shape: [1, dim]}, o.device ? {device: o.device} : {}))
    }

    function rope_axes(axes, opts) {
        const o = opts || {}
        const theta = o.theta || 10000
        return ec.ml.scope(() => {
            const angles = axes.map(({dim, positions}) => {
                const freqs = Float64Array.from({length: dim / 2}, (_, i) => 1 / Math.pow(theta, (2 * i) / dim))
                const at = ec.ml.tensor(Float64Array.from(positions), {device: "cpu", shape: [positions.length, 1]})
                return at.mul(ec.ml.tensor(freqs, {device: "cpu", shape: [1, dim / 2]}))
            })
            const all = angles.length === 1 ? angles[0] : ec.ml.cat(angles, 1)
            const place = x => (o.device ? x.float().to(o.device) : x.float())
            return {cos: place(all.cos()), sin: place(all.sin())}
        })
    }

    function patchify(x, p) {
        const [b, c, h, w] = x.shape
        return x
            .reshape(b, c, h / p, p, w / p, p)
            .permute(0, 2, 4, 3, 5, 1)
            .reshape(b, (h / p) * (w / p), p * p * c)
    }

    function unpatchify(x, h, w, p) {
        const b = x.shape[0]
        const c = x.shape[2] / (p * p)
        return x
            .reshape(b, h / p, w / p, p, p, c)
            .permute(0, 5, 1, 3, 2, 4)
            .reshape(b, c, h, w)
    }

    return {flow_sigmas, euler, timestep_embedding, rope_axes, patchify, unpatchify}
})()
