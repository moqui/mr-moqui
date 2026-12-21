// Named layouts only contain references to tools. All operations are scoped to the current account.
const service = "org.moqui.ui.LayoutServices."
const edge = {height: 0, last: 250}
const tool = {kind: "assist", key: "", x: 30, y: 20, w: 480, h: 300, snap: "bottom", collapsed: true}
const preset = {version: 1, edges: {top: edge, bottom: edge}, floats: [tool]}
const definition = JSON.stringify(preset)
function write(layoutId, clientRef, baseRevision, extra = {}) {
    return ec.service.sync().name(service + "save#WindowLayout").parameters({
        layoutId, clientRef, baseRevision, saveAction: "save", layoutName: "Work", definition, ...extra
    }).call().receipt
}
function read(params = {}) {
    return Array.from(ec.service.sync().name(service + "get#WindowLayouts").parameters(params).call().layouts)
}

spec({setupSpec() { ec.user.internalLoginUser("john.doe") }})

feature("the list omits content and a replay after deletion returns its original receipt without recreating the layout", {
    when() {
        const first = write("dev", "dev", null, {definition: JSON.stringify({...preset, main: "/apps/AppList"})})
        const summary = read().find(l => l.layoutId === "dev")
        const rename = write("dev", "rename", "dev", {saveAction: "rename", layoutName: "Portrait"})
        const saved = read({layoutId: "dev"})[0]
        const removed = write("dev", "gone", "rename", {saveAction: "delete"})
        const replay = write("dev", "dev", null, {definition: JSON.stringify({...preset, main: "/apps/Removed"})})
        return {first, summary, rename, saved, removed, replay, remaining: read({layoutId: "dev"})}
    },
    then({first, summary, rename, saved, removed, replay, remaining}) {
        first.revision === "dev" && first.conflict === false
        summary.layoutName === "Work" && !summary.definition
        rename.revision === "rename" && saved.layoutName === "Portrait"
        JSON.parse(saved.definition).main === "/apps/AppList"
        removed.deleted && remaining.length === 0
        replay.revision === first.revision
    }
})
feature("a window minimized by a space handle remembers its side and custom width", {
    when() {
        const floats = [{...tool, snap: "top-free", edgeGap: 10, minimized: true},
            {...tool, kind: "terminal", snap: "bottom-free", edgeGap: 0, minimized: true}]
        write("handles", "handles", null, {definition: JSON.stringify({...preset, floats})})
        return {saved: JSON.parse(read({layoutId: "handles"})[0].definition).floats}
    },
    then({saved}) {
        saved[0].snap === "top-free" && saved[0].w === 480 && saved[0].edgeGap === 10
        saved[1].snap === "bottom-free" && saved[1].collapsed
    }
})
feature("a stale save forks once, following queued edits stay on that copy and a stale delete is rejected", {
    when() {
        write("base", "base")
        write("base", "other", "base")
        const stale = write("base", "offline", "base")
        const retry = write("base", "offline", "base")
        const copy = read({layoutId: "offline"})[0]
        const next = write("base", "next", "offline")
        const refused = write("base", "remove", "base", {saveAction: "delete"})
        return {stale, retry, copy, next, refused, original: read({layoutId: "base"})[0]}
    },
    then({stale, retry, copy, next, refused, original}) {
        stale.conflict && stale.layoutId === "offline" && retry.layoutId === stale.layoutId
        copy.layoutName.includes("conflict")
        next.layoutId === "offline" && !next.conflict
        next.layoutName === copy.layoutName && stale.layoutName === copy.layoutName && retry.layoutName === copy.layoutName
        !!refused.error && original.revision === "other"
    }
})
feature("a different account has neither read nor write access even with a known id and revision", {
    when() {
        write("mine", "mine")
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue("moqui.security.UserAccount")
            .setAll({userId: "LAYOUT_TEST", username: "layout.spec", userFullName: "Layout test"}).create()
        ec.artifactExecution.enableAuthz()
        ec.user.internalLoginUser("layout.spec")
        try {
            return {others: read({layoutId: "mine"}), edit: write("mine", "attempt", "mine")}
        } finally { ec.user.internalLoginUser("john.doe") }
    },
    then({others, edit}) {
        others.length === 0 && !!edit.error
    }
})
feature("reject transitions, unknown screens, arbitrary data, terminal identities and invalid geometry", {
    when() {
        const invalid = [{main: "/apps/setPreference"}, {main: "/apps/AppList?sessionId=private"}, {main: "/apps/MissingScreen"},
            {main: "https://example.org/"}, {floats: [{...tool, data: {draft: "private"}}]},
            {floats: [{...tool, kind: "terminal", key: "other"}]}, {floats: [{...tool, w: -1}]}, {version: 99},
            {floats: [{...tool, snap: "bottom-free", edgeGap: -1}]}, {floats: [{...tool, snap: "left-free"}]}]
        return {errors: invalid.map((patch, i) => write("bad" + i, "bad" + i, null, {definition: JSON.stringify({...preset, ...patch})}).error)}
    },
    then({errors}) { errors.every(Boolean) }
})
