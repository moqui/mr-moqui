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

// Exact-prefix snapshots for models whose earlier state cannot be recovered by trimming the tail.
// The caller scopes keys by conversation or by a separately authorized system prefix.

;(() => {
const C = ec.ml.require("lib/chat_text.js")

// A different message can begin at any point in a previous window. Only an exact continuation
// can reuse it, since the keys for a shorter prefix may already have dropped out.
function take(m, key) {
    const old = m.kept.get(key)
    if (old) {
        m.parked -= old.bytes
        m.kept.delete(key)
    }
    return old
}

// All three kinds of parked state count against one LRU budget. The only cross-conversation key
// is the explicitly authorized scope for shared instructions and tool descriptions.
function keep(m, key, ctx, ids) {
    try {
        const bytes = ctx.park()
        if (bytes <= m.budget) {
            const old = take(m, key)
            if (old) old.ctx.dispose()
            while (m.parked + bytes > m.budget) take(m, m.kept.keys().next().value).ctx.dispose()
            m.kept.set(key, {ctx, ids: ids.slice(0, ctx.position), bytes})
            m.parked += bytes
            return true
        }
    } catch (e) {
        ec.logger.error("Chat model could not park a conversation: " + e)
    }
    return false
}

function snapshot(m, j, key) {
    if (!key || !j.ctx.snapshot) return
    try {
        const copy = j.ctx.snapshot()
        if (!keep(m, key, copy, j.ids)) copy.dispose()
    } catch (e) {
        ec.logger.error("Chat model could not save a prompt: " + e)
    }
}

function resume(m, handles, ids, seed) {
    for (const handle of handles) {
        if (!handle) continue
        const old = m.kept.get(handle)
        if (!old || old.ids.length >= ids.length || C.common_prefix(old.ids, ids) !== old.ids.length) continue
        take(m, handle)
        try {
            old.ctx.resume(seed)
            return old.ctx
        } catch (e) {
            old.ctx.dispose()
            ec.logger.error("Chat model could not restore a conversation: " + e)
        }
    }
    return m.q.context(seed)
}

return {keep, snapshot, resume}
})()
