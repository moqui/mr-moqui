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
    // The caller reports context_overflow before it opens the context. Never run the
    // projector for an already full text prompt. Each image needs at least two delimiters.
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
        const embeds = m.q.encode(opts.images[part.image])
        total += embeds.shape[0] + 1
        if (total >= m.context) throw refused("images exceed the model context")
        ids.push(begin)
        images.push({start: ids.length, embeds})
        for (let i = 0; i < embeds.shape[0]; i++) ids.push(patch)
        ids.push(end)
    }
    if (images.length !== parts.length) throw refused("the template did not place every image")
    return {text: rendered.text, ids, images}
}

return {prompt, media}
})()
