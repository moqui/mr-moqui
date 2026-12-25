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

// What an image model's script does whatever its transformer (plans/archive/Image-Generation.md):
// `const I = ec.ml.require('lib/image_model.js')('z_image')`, given the script's name for its errors.
//
// - `pick(...values)`: the first that is given. `whole(name, value, min, max)`: a whole number in those bounds.
// - `file(weights, conf, name, fallback)`: the model's file by its setting `name`, or the catalog's path.
// - `devices(conf)`: `{device, encoder_device, vae_dtype}`: the session's device, the text encoder's (the setting
//   `encoder_device`: the session's unless it names another) and the autoencoder's dtype (the setting `vae_dtype`:
//   float16 on a GPU, float32 on a CPU).
// - `prompt_ids(tok, prompt, max, after)`: a prompt's tokens as the user's turn of Qwen3's chat template, then `after`;
//   the prompt's own text is split, so it cannot end its turn. `{ids, truncated}`.
// - `run(options, on_step, how)`: the whole of `generate_image` (z_image.js has what it gives and is told), by `how`:
//   `tokens` and `truncated` of the prompt, `steps` (what the model is made for), `encode()` its state,
//   `prepare(text, h, w)` what every step shares, `noise(h, w)` the shape of the latent, `sigmas(steps, h, w)`,
//   `like`, for an edit, the `[height, width]` of the image whose shape one of no size asked gets,
//   `velocity(x, shared, sigma)`, and `decode(latent, on_tile)` its image of -1 to 1, or null when stopped. `h` and `w`
//   are the image's in pixels.
;(name => {
    const D = ec.ml.require("lib/diffusion.js")
    const V = ec.ml.require("lib/autoencoder_kl.js")

    function given(v) {
        return v !== undefined && v !== null
    }

    function pick(...values) {
        for (const v of values) if (given(v)) return v
        return undefined
    }

    function whole(what, value, min, max) {
        const n = Number(value)
        if (!Number.isInteger(n) || n < min || n > max) {
            throw new Error(`${name}: ${what} ${value} is not a whole number from ${min} to ${max}`)
        }
        return n
    }

    function side(what, value, max) {
        const n = whole(what, value, 64, max)
        if (n % 16) throw new Error(`${name}: ${what} ${n} is not a multiple of 16`)
        return n
    }

    function file(weights, conf, setting, fallback) {
        const path = conf[setting] || fallback
        return weights.files[path] || path
    }

    function devices(conf) {
        const device = ec.ml.devices().find(d => d.default).name
        return {
            device,
            encoder_device: !conf.encoder_device || conf.encoder_device === "gpu" ? device : conf.encoder_device,
            vae_dtype: conf.vae_dtype || (device === "cpu" ? "float32" : "float16")
        }
    }

    function prompt_ids(tok, prompt, max, after) {
        const encode = (text, split) => Array.from(tok.encode(text, {add_special_tokens: false, split_special_tokens: split}))
        const start = encode("<|im_start|>user\n", false)
        const end = encode("<|im_end|>\n<|im_start|>assistant\n" + (after || ""), false)
        const text = encode(String(prompt), true)
        const room = Math.max(1, max - start.length - end.length)
        return {ids: [...start, ...text.slice(0, room), ...end], truncated: text.length > room}
    }

    // The `[height, width]` of an image of the shape of `like`, no side under 256 but where the other would pass the most.
    function shaped(like, max) {
        const scale = Math.max(1, 256 / Math.min(...like))
        return like.map(n => Math.min(Math.floor(max / 16), Math.round((n * scale) / 16)) * 16)
    }

    function run(options, on_step, how) {
        const o = options || {}
        const max_side = pick(o.max_side, 2048)
        const usual = how.like && !given(o.width) && !given(o.height) ? shaped(how.like, max_side) : [1024, 1024]
        const width = side("width", pick(o.width, usual[1]), max_side)
        const height = side("height", pick(o.height, usual[0]), max_side)
        const steps = whole("steps", pick(o.steps, how.steps), 1, 100)
        const seed = given(o.seed) ? whole("seed", o.seed, 0, 4294967295) : Math.floor(Math.random() * 4294967296)
        const started = Date.now()
        const clock = {encode_ms: 0, steps_ms: 0, decode_ms: 0}
        const result = more =>
            Object.assign({width, height, seed, steps, tokens: how.tokens, truncated: how.truncated, stopped: false}, clock, {
                total_ms: Date.now() - started
            }, more)
        const go_on = (step, stage) => !on_step || on_step({step, steps, stage}) !== false
        const seen = (what, x) => o.on_tensor && o.on_tensor(what, x)
        return ec.ml.scope(() => {
            const text = o.text || how.encode()
            seen("text", text)
            const shared = how.prepare(text, height, width)
            let x = o.noise || ec.ml.randn(how.noise(height, width), {seed})
            clock.encode_ms = Date.now() - started
            if (!go_on(0, "encoded")) return result({stopped: true})
            const sigmas = how.sigmas(steps, height, width)
            for (let i = 0; i < steps; i++) {
                const next = ec.ml.scope(() => {
                    const v = how.velocity(x, shared, sigmas[i])
                    seen(`velocity${i}`, v)
                    return D.euler(x, v, sigmas[i], sigmas[i + 1])
                })
                x.dispose()
                x = next
                // the step's work is queued until something reads it
                x.select(3, 0).select(2, 0).select(1, 0).item()
                clock.steps_ms = Date.now() - started - clock.encode_ms
                if (!go_on(i + 1, "step")) return result({stopped: true})
            }
            seen("latent", x)
            const image = how.decode(x, () => go_on(steps, "decode"))
            if (!image) return result({stopped: true})
            seen("image", image)
            const pixels = V.pixels(image)
            clock.decode_ms = Date.now() - started - clock.encode_ms - clock.steps_ms
            return result({pixels})
        })
    }

    return {pick, whole, file, devices, prompt_ids, run}
})
