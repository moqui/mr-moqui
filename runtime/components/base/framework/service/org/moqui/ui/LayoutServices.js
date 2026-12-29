// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
// Named layouts (plans/archive/Layout-Print.md). The server only stores a description of tools, never a live session.
const LAYOUT = "moqui.screen.UserWindowLayout"
const SAVE = "moqui.screen.WindowLayoutSave"
const ID = /^[a-zA-Z0-9_-]{1,40}$/
const POSITIONS = ["top", "top-left", "top-right", "top-free", "bottom", "bottom-left", "bottom-right", "bottom-free"]
const TOOLS = ["screen", "terminal", "assist", "tray", "trayGroup", "homeChat"]
const TABS = ["today", "chat", "notifications", "dialer"]
const MAX_LAYOUTS = 100
const MAX_WINDOWS = 32

function list(p) {
    const userId = ec.user.userId
    if (!userId) return []
    const query = ec.entity.find(LAYOUT).condition("userId", userId).disableAuthz()
    if (p.layoutId) query.condition("layoutId", p.layoutId)
    const full = p.layoutId || p.includeDefinitions
    if (!full) query.selectField("layoutId,layoutName,revision")
    const layouts = []
    for (const row of query.orderBy("layoutName,layoutId").limit(MAX_LAYOUTS).list()) {
        const item = {layoutId: row.layoutId, layoutName: row.layoutName, revision: row.revision}
        if (full) {
            item.definition = row.definition
            // A component can disappear or replace a screen with a transition between save and restore.
            // Keep the saved definition intact so a later restore can use a reinstalled component.
            try {
                const saved = JSON.parse(row.definition)
                const targets = saved.floats.filter(f => f.kind === "screen").map(f => f.key)
                if (saved.main) targets.push(saved.main)
                item.unavailable = targets.filter(path => !screen(path))
            } catch (err) {
                item.definition = null
                ec.logger.error("Could not read layout " + row.layoutId + ": " + err)
            }
        }
        layouts.push(item)
    }
    return layouts
}

// No arbitrary URL, transition, document, session token, script or terminal launch parameters.
// Recheck the route at restore time too, since an installed component may have changed.
function screen(value) {
    if (typeof value !== "string" || value.length > 2048) return false
    const [path, args, extra] = value.split("?")
    if (extra != null || !/^\/apps(?:\/[A-Za-z0-9_-]+)+$/.test(path)) return false
    if (/^\/apps\/(?:Terminal|Vault)(?:\/|$)/i.test(path)) return false
    if (args && !args.split("&").every(pair => /^[A-Za-z][A-Za-z0-9]*(?:Id|SeqId)=[a-zA-Z0-9_.~-]+$/.test(pair) &&
        !/(token|session|secret|credential|password|download|login|keyId)/i.test(pair.split("=")[0]))) return false
    return ec.screen.pathTarget("", path.slice(1)) === "screen"
}

function validDefinition(text) {
    if (!text || text.length > 32000) return false
    let layout
    try { layout = JSON.parse(text) } catch { return false }
    if (layout?.version !== 1 || !Array.isArray(layout.floats) || layout.floats.length > MAX_WINDOWS ||
        Object.keys(layout).some(k => !["version", "edges", "floats", "main", "activeTab"].includes(k))) return false
    if (layout.main != null && !screen(layout.main)) return false
    if (layout.activeTab != null && !TABS.includes(layout.activeTab)) return false
    if (!layout.edges || Object.keys(layout.edges).some(k => k !== "top" && k !== "bottom")) return false
    for (const edge of [layout.edges.top, layout.edges.bottom]) {
        if (!edge || Object.keys(edge).some(k => k !== "height" && k !== "last")) return false
        if (![edge.height, edge.last].every(n => Number.isFinite(n) && n >= 0 && n <= 100000)) return false
    }
    for (const f of layout.floats) {
        if (!TOOLS.includes(f?.kind) || typeof f.key !== "string") return false
        if (f.kind === "screen" ? !screen(f.key) : f.kind === "tray" ? !TABS.includes(f.key) : f.key !== "") return false
        if (f.snap != null && !POSITIONS.includes(f.snap)) return false
        for (const [k, v] of Object.entries(f)) {
            if (["kind", "key", "snap"].includes(k)) continue
            if (k === "edgeGap" && (f.snap === "top-free" || f.snap === "bottom-free") &&
                Number.isFinite(v) && v >= 0 && v <= 1000000) continue
            if (["hidden", "minimized", "maximized", "collapsed"].includes(k) && typeof v === "boolean") continue
            if (["x", "y", "w", "h", "z"].includes(k) && Number.isFinite(v) && Math.abs(v) <= 1000000) continue
            return false
        }
        if (![f.x, f.y, f.w, f.h].every(Number.isFinite) || f.w <= 0 || f.h <= 0) return false
    }
    return true
}

function receipt(record) {
    const result = {layoutId: record.layoutId, revision: record.clientRef, conflict: record.conflict === "Y", deleted: record.saveAction === "delete"}
    // Store no name in the durable receipt after deletion. Give the desktop the actual localized name while current.
    if (!result.deleted) {
        const current = ec.entity.find(LAYOUT).condition({userId: ec.user.userId, layoutId: result.layoutId}).disableAuthz().one()
        if (current && current.revision === result.revision) result.layoutName = current.layoutName
    }
    return result
}

function repeat(previous, sourceId, saveAction) {
    return previous.sourceId === sourceId && previous.saveAction === saveAction ?
        receipt(previous) : {error: "Layout request already used"}
}

function save(p) {
    const userId = ec.user.userId
    const {layoutId: sourceId, clientRef, saveAction, baseRevision, definition} = p
    const name = String(p.layoutName || "").trim()
    if (!userId || !ID.test(sourceId) || !ID.test(clientRef) || (baseRevision && !ID.test(baseRevision)) ||
        !["save", "rename", "delete"].includes(saveAction)) return {error: "Invalid layout request"}
    // A lost reply remains replayable even when a referenced screen no longer exists.
    const seen = ec.entity.find(SAVE).condition({userId, clientRef}).disableAuthz().one()
    if (seen) return repeat(seen, sourceId, saveAction)
    if (saveAction !== "delete" && (!name || name.length > 200)) return {error: "Choose a layout name of 1 to 200 characters"}
    if (saveAction === "save" && !validDefinition(definition)) return {error: "Invalid layout or unavailable screen"}
    const was = ec.artifactExecution.disableAuthz()
    try {
        // Serialize even the first save and its retry. Every database key starts with the signed-in user.
        if (!ec.entity.find("moqui.security.UserAccount").condition({userId}).forUpdate(true).one()) return {error: "Account unavailable"}
        const previous = ec.entity.find(SAVE).condition({userId, clientRef}).one()
        if (previous) return repeat(previous, sourceId, saveAction)

        // The next queued edit of an offline copy names the original ID and the preceding save as its base.
        const base = baseRevision && ec.entity.find(SAVE).condition({userId, clientRef: baseRevision}).one()
        let layoutId = base && base.sourceId === sourceId ? base.layoutId : sourceId
        let row = ec.entity.find(LAYOUT).condition({userId, layoutId}).one()
        if (!row && (baseRevision || clientRef !== sourceId || saveAction !== "save")) return {error: "Layout unavailable"}
        const conflict = !!row && row.revision !== baseRevision
        if (conflict) {
            if (saveAction !== "save") return {error: "The layout changed. Refresh and try again."}
            layoutId = clientRef
            row = null
        }
        if (!row && ec.entity.find(LAYOUT).condition({userId}).count() >= MAX_LAYOUTS) return {error: "Layout limit reached"}
        if (saveAction === "delete") row.delete()
        else {
            const next = row || ec.entity.makeValue(LAYOUT).setAll({userId, layoutId})
            // A second offline edit may still use the original ID and name. Preserve the conflict marker
            // until the user explicitly renames the copy or saves it under its own ID.
            const suffix = conflict || (saveAction === "save" && sourceId !== layoutId) ? " (" + ec.l10n.localize("conflict copy") + ")" : ""
            next.setAll({layoutName: name.slice(0, 200 - suffix.length) + suffix, revision: clientRef})
            if (saveAction === "save") next.set("definition", definition)
            if (row) next.update()
            else next.create()
        }
        const record = {userId, clientRef, sourceId, layoutId, saveAction, conflict: conflict ? "Y" : "N"}
        ec.entity.makeValue(SAVE).setAll(record).create()
        return receipt(record)
    } finally {
        if (!was) ec.artifactExecution.enableAuthz()
    }
}

;({list, save})
