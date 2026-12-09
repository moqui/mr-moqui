// An app home's pins and recent records (plans/MR-Upgrade-Framework.md, Round 2; docs/ui/Qvt-Client.md, Home pins and recent
// records): the user's saved finds with the count each gives, and the records they last opened. CC0 plus patent grant.

// how long a user's pin counts are kept, and the cache they are kept in (Marble's queue rule: per user and active organization)
const COUNT_SECONDS = 60
const COUNT_CACHE = "moqui.home.pin.counts"
// how long the paths of the screens under a root are kept
const PATH_SECONDS = 600
const PATH_CACHE = "moqui.home.pin.paths"
// the records kept per user, and how often one record is written again
const RECENT_KEEP = 50
const RECENT_SECONDS = 60
const RECENT = "moqui.screen.UserRecentRecord"
// a screen's parameters that are the client's own state, never kept with a record
const CLIENT_STATE = ["peekId", "treeLevel", "_openDialog", "moquiSessionToken", "lastStandalone", "renderMode", "pageIndex"]

const text = (value, most) => {
    const out = String(value ?? "").trim()
    return most && out.length > most ? out.slice(0, most) : out
}

// The paths under screenRoot of the screens under it, by location (the first mount of each), kept 10 minutes. The root's own
// row is level 0; each row's level is its depth, in the walk's order.
function pathsUnder(screenRoot) {
    const cache = ec.cache.getCache(PATH_CACHE)
    const kept = cache.get(screenRoot)
    if (kept && Date.now() - kept.at < PATH_SECONDS * 1000) return kept.paths
    const paths = {}
    const stack = []
    for (const row of ec.screen.getScreenInfoList(screenRoot, 30)) {
        const level = Number(row.level)
        stack.length = level
        stack[level] = String(row.name)
        if (level > 0 && !(String(row.location) in paths)) paths[String(row.location)] = stack.slice(1).join("/")
    }
    cache.put(screenRoot, {at: Date.now(), paths})
    return paths
}

// The count of rows a saved find gives: the list's own actions/<form> request with the find, rendered as the
// user from screenRoot, so its authorization, entity filters and always-actions apply. null for a refusal, an error or an
// answer with no count. Kept COUNT_SECONDS per user, active organization and find.
function countOf(screenRoot, path, formName, formListFindId) {
    const cache = ec.cache.getCache(COUNT_CACHE)
    const key = [ec.user.userId || "", ec.user.getPreference("ACTIVE_ORGANIZATION") || "", formListFindId].join("|")
    const kept = cache.get(key)
    if (kept && Date.now() - kept.at < COUNT_SECONDS * 1000) return kept.count
    let count = null
    ec.message.pushErrors()
    // in a transaction of its own, always rolled back: a refusal (an always-actions error) marks it rollback-only, which must
    // not reach the caller's (the home's render), and a count writes nothing
    const suspended = ec.transaction.suspend()
    try {
        const began = ec.transaction.begin(null)
        try {
            // no pageSize: a request's page size is kept as the user's (screen.user.page.size)
            const out = ec.screen.render({rootScreen: screenRoot, screenPath: path + "/actions/" + formName, parameters: {formListFindId}})
            if (out && (out.status == null || Number(out.status) === 200) && !ec.message.hasError()) {
                const json = JSON.parse(out.text || "null")
                const list = json && typeof json === "object" ? Object.keys(json).find(name => Array.isArray(json[name]) && json[name + "Count"] != null) : null
                const number = list ? Number(json[list + "Count"]) : NaN
                count = Number.isFinite(number) ? number : null
            }
        } finally {
            ec.transaction.rollback(began, "A saved find's count reads only", null)
        }
    } catch (err) {
        ec.logger.info("The count of saved find " + formListFindId + " was not read: " + (err?.message ?? err))
    } finally {
        if (suspended) ec.transaction.resume()
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    cache.put(key, {at: Date.now(), count})
    return count
}

// The user's saved finds whose form is in a screen under screenRoot (and whose form location starts with under), by their
// descriptions, at most limit: {formListFindId, label, path, formName, count}.
function pins(p) {
    if (!ec.user.userId || !p.screenRoot) return {pins: []}
    const under = text(p.under)
    let finds = ec.entity.find("moqui.screen.form.FormListFindUserView").condition("userId", ec.user.userId)
        .selectField("formListFindId,description,formLocation").orderBy("description").disableAuthz()
    if (under) finds = finds.condition("formLocation", "like", under.replace(/[\\%_]/g, char => "\\" + char) + "%")
    const limit = Math.max(1, Math.min(Number(p.limit) || 12, 100))
    const paths = pathsUnder(p.screenRoot)
    const out = []
    for (const find of finds.list()) {
        if (out.length >= limit) break
        const location = String(find.formLocation || "")
        const at = location.lastIndexOf(".form_list$")
        if (at < 0) continue
        const formName = location.slice(at + ".form_list$".length).split("#")[0]
        const path = paths[location.slice(0, at)]
        if (path == null || !formName) continue
        out.push({formListFindId: find.formListFindId, label: find.description || find.formListFindId, path, formName,
            count: p.counts === false ? null : countOf(p.screenRoot, path, formName, find.formListFindId)})
    }
    return {pins: out}
}

// A path of screen names under the apps root, its first name the app: [app, the path under it], or null
function appPath(value) {
    const names = String(value ?? "").split(/[?#]/)[0].split("/").filter(name => name)
    if (names.length < 1 || names.some(name => !/^[A-Za-z0-9_.\-]+$/.test(name) || name === "..")) return null
    return [names[0], names.slice(1).join("/")]
}

// The parameters kept with a record: text values, not the client's own state, at most 2000 characters in all
function keptParameters(value) {
    let map = value
    if (typeof value === "string") { try { map = JSON.parse(value || "{}") } catch (err) { map = {} } }
    const out = {}
    for (const [name, given] of Object.entries(map && typeof map === "object" ? map : {})) {
        if (CLIENT_STATE.includes(name) || given == null || typeof given === "object") continue
        out[name] = String(given)
    }
    const json = JSON.stringify(out)
    return json.length > 2000 ? "{}" : json
}

// The record the user is shown (a screen with a context element): kept as the latest for the user, written again only once
// RECENT_SECONDS have passed (or its title or screen changed), the latest RECENT_KEEP kept.
function note(p) {
    const userId = ec.user.userId
    const recordEntity = text(p.recordEntity, 255)
    const recordId = text(p.recordId, 255)
    const where = appPath(p.screenPath)
    if (!userId || !recordEntity || !recordId || !where || !ec.entity.isEntityDefined(recordEntity)) return {written: false}
    const [appName, screenPath] = where
    const title = text(p.recordTitle, 255) || recordId
    const screenParameters = keptParameters(p.screenParameters)
    const now = ec.user.nowTimestamp
    const old = ec.entity.find(RECENT).condition({userId, recordEntity, recordId}).forUpdate(true).disableAuthz().one()
    const same = old && old.title === title && old.appName === appName && old.screenPath === screenPath && old.screenParameters === screenParameters
    if (same && old.lastViewedDate && Number(now) - Number(old.lastViewedDate) < RECENT_SECONDS * 1000) return {written: false}
    const value = old || ec.entity.makeValue(RECENT).setAll({userId, recordEntity, recordId})
    value.setAll({appName, screenPath, screenParameters, title, lastViewedDate: now, viewCount: (Number(old?.viewCount) || 0) + 1})
    if (old) value.update(); else value.create()
    const older = ec.entity.find(RECENT).condition("userId", userId).orderBy("-lastViewedDate").offset(RECENT_KEEP).limit(1000)
        .disableAuthz().list()
    for (const row of older) row.delete()
    return {written: true}
}

// Whether the user may still read the record: its entity read by its one primary key field as the user (their authorization
// and entity filters); an entity of a key of several fields, or no longer defined, is not read and not shown.
function visible(recordEntity, recordId) {
    if (!ec.entity.isEntityDefined(recordEntity)) return false
    const pks = Array.from(ec.entity.getEntityDefinition(recordEntity).getPkFieldNames() || [])
    if (pks.length !== 1) return false
    ec.message.pushErrors()
    try {
        return ec.entity.find(recordEntity).condition(pks[0], recordId).useCache(false).one() != null && !ec.message.hasError()
    } catch (err) {
        return false
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

// The records the user last opened in app that they may still read, newest first, at most limit:
// {recordEntity, recordId, title, path, parameters, lastViewedDate}
function recent(p) {
    if (!ec.user.userId || !p.app) return {records: []}
    const limit = Math.max(1, Math.min(Number(p.limit) || 10, 50))
    const out = []
    for (const row of ec.entity.find(RECENT).condition({userId: ec.user.userId, appName: String(p.app)}).orderBy("-lastViewedDate")
        .disableAuthz().list()) {
        if (out.length >= limit) break
        if (!visible(row.recordEntity, row.recordId)) continue
        let parameters = {}
        try { parameters = JSON.parse(row.screenParameters || "{}") } catch (err) { parameters = {} }
        out.push({recordEntity: row.recordEntity, recordId: row.recordId, title: row.title || row.recordId, path: row.screenPath || "",
            parameters, lastViewedDate: row.lastViewedDate})
    }
    return {records: out}
}

function execute(op, p) { return ({pins, note, recent})[op](p) }
;({execute})
