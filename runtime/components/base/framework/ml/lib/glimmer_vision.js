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

// The template inserts one patch marker per image. Keep media IDs out of ordinary text,
// replace each marker in token space, and pass the corresponding rows to the decoder.
// `prompt` reads only the images' headers, so a prompt that does not fit is told before any image is
// encoded; `encode` runs one image through the projector, a step of the call's for each.
;(() => {
const C = ec.ml.require("lib/chat_text.js")
const media = ["<|patch|>", "<|image_start|>", "<|image_end|>", "<|video|>"]

function refused(why) {
    return new Error("image refused: " + why)
}

function prompt(m, messages, opts, tools, level) {
    const parts = []
    for (const message of messages) {
        if (!message || !Array.isArray(message.content)) continue
        for (const part of message.content) {
            if (part && part.type === "video") throw refused("Glimmer takes individual images only")
            if (part && part.type === "image") parts.push(part)
        }
    }
    if (parts.length && !m.q.vision) throw refused("Glimmer was loaded without its vision projector")
    const rendered = C.prompt_of(m, messages, tools, true, opts.neutral_assistant === true, false, {reasoning_effort: level})
    // The caller reports context_overflow before it opens the context. Each image needs at least two delimiters.
    if (!parts.length || rendered.ids.length >= m.context) return {text: rendered.text, ids: rendered.ids, images: []}

    if (rendered.ids.length + 2 * parts.length >= m.context) throw refused("image markers exceed the model context")
    const [patch, begin, end] = media.slice(0, 3).map(t => m.tok.token_to_id(t))
    if (![patch, begin, end].every(Number.isInteger)) throw refused("missing image tokens")
    const ids = []
    const images = []
    let total = rendered.ids.length
    for (const token of rendered.ids) {
        if (token !== patch) {
            ids.push(token)
            continue
        }
        const part = parts[images.length]
        if (!part || !Number.isInteger(part.image) || !Array.isArray(opts.images) || !opts.images[part.image])
            throw refused("missing image bytes")
        const bytes = opts.images[part.image]
        const count = m.q.image_tokens(bytes)
        total += count + 1
        if (total >= m.context) throw refused("images exceed the model context")
        ids.push(begin)
        images.push({start: ids.length, count, bytes, embeds: null})
        for (let i = 0; i < count; i++) ids.push(patch)
        ids.push(end)
    }
    if (images.length !== parts.length) throw refused("the template did not place every image")
    return {text: rendered.text, ids, images}
}

// Refuses `images` which the projector, on a CPU, would not be done with in the time the call has (`time_ms`, of which `spent`
// ms are gone): told from their headers, before any is encoded. One image is always tried, and its time is what the next are
// told by.
function in_time(m, images, time_ms, spent) {
    if (images.length < 2 || !m.q.vision_seconds || time_ms === undefined || time_ms === null) return
    const takes = images.reduce((sum, i) => sum + (m.q.vision_seconds(i.count) || 0), 0)
    const left = (time_ms - spent) / 1000
    if (takes > Math.max(0, left))
        throw refused(
            `${images.length} images take about ${Math.ceil(takes)} s here, where the vision projector runs on the CPU, and ` +
                `the call has ${Math.max(0, Math.floor(left))} s left: send fewer or smaller ones`
        )
}

// The rows of one image of `prompt`'s, kept on it until the decoder has them.
function encode(m, image) {
    const embeds = m.q.encode(image.bytes)
    if (embeds.shape[0] !== image.count) throw refused("its pixels are not of the size it says")
    image.embeds = embeds
    image.bytes = null
}

return {prompt, in_time, encode, media}
})()
