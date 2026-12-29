// An app home's pins and recent records (plans/archive/MR-Upgrade-Framework.md, Round 2; docs/ui/Qvt-Client.md, Home pins and recent
// records): the user's saved finds with the count each gives, and the records they last opened. CC0 plus patent grant.

// how long a user's pin counts are kept, and the cache they are kept in (Marble's queue rule: per user and active organization)
const COUNT_SECONDS = 60
const COUNT_CACHE = "moqui.home.pin.counts"
// how long the paths of the screens under a root are kept
const PATH_SECONDS = 600
const PATH_CACHE = "moqui.home.pin.paths"
// the most pins counted on one ask, and the time all the counting of one ask may take: later pins show no count
const COUNT_MOST = 12
const COUNT_BUDGET_MS = 3000
// whether a recent record may still be shown to the user, kept a minute; the time one listing's checks may take
const VISIBLE_SECONDS = 60
const VISIBLE_CACHE = "moqui.home.recent.visible"
const VISIBLE_BUDGET_MS = 3000
// the most levels of a record's path rendered to find its context
const VISIBLE_LEVELS = 6
// the records kept per user, and how often one record is written again
const RECENT_KEEP = 50
const RECENT_SECONDS = 60
const RECENT = "moqui.screen.UserRecentRecord"
// a screen's parameters that are the client's own state, never kept with a record
const CLIENT_STATE = ["peekId", "treeLevel", "_openDialog", "moquiSessionToken", "lastStandalone", "renderMode", "pageIndex"]
// the names a response never carries (web::CREDENTIAL_PARAMETER_NAMES, the terminal model's list), and any credential-like name
const CREDENTIAL_NAMES = ["password", "oldpassword", "newpassword", "newpasswordverify", "currentpassword", "resetpassword", "authpassword",
    "api_key", "login_key", "passwordsalt", "passwordhashtype", "passwordbase64", "passwordverify"]
const CREDENTIAL_LIKE = /pass(word|wd|code|phrase)?|token|secret|otp|api_?key|login_?key|reset_?code|auth_?code|verif(y|ication)_?code|signature|credential|session|nonce/i
const credential = name => CREDENTIAL_NAMES.includes(String(name).toLowerCase()) || CREDENTIAL_LIKE.test(String(name))
// a form's name in its location: a plain name, so a stored location cannot steer the path the count asks
const FORM_NAME = /^[A-Za-z][A-Za-z0-9_]*$/

// The user's own rows of the recent records are written with authorization off: the service is every user's, and the rows
// are only the current user's, by their userId
function asSystem(body) {
    const was = ec.artifactExecution.disableAuthz()
    try { return body() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}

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

// The root location of the app mounted at name under appsRoot (the apps root's subscreen of that name), null for none: read
// from the definitions on that path only, kept 10 minutes
function appRoot(appsRoot, name) {
    const cache = ec.cache.getCache(PATH_CACHE)
    const key = "app|" + appsRoot + "|" + name
    const kept = cache.get(key)
    if (kept && Date.now() - kept.at < PATH_SECONDS * 1000) return kept.root
    const root = /^[A-Za-z0-9_.\-]+$/.test(name) ? ec.screen.pathLocation(appsRoot, name) : null
    cache.put(key, {at: Date.now(), root})
    return root
}

// What an answer kept for a user is also kept by: the organization they chose, and the part of the user context in which an app
// says a request is narrower than that choice (Mantle's household mode), so that no answer of one is given in the other.
const scopeKey = () => (ec.user.getPreference("ACTIVE_ORGANIZATION") || "") + "/" + JSON.stringify(ec.user.context.scopeMode ?? null)

// body() with the user context as a page of its own finds it, with no scope of the page that asked, and that context as it was
// after: the screens rendered set the filters of their own app, which are not the asking page's.
function inOwnScope(body) {
    const context = ec.user.context
    const before = Object.fromEntries(Object.keys(context).map(name => [name, context[name]]))
    context.scopeMode = null
    try {
        return body()
    } finally {
        for (const name of Object.keys(context)) if (!(name in before)) context.remove(name)
        for (const [name, value] of Object.entries(before)) context[name] = value
    }
}

// A render of path under screenRoot as the user, fenced (the read fence, every writing transition held: nothing it runs may
// write, call a service asynchronously, send or reach outside) and in a transaction of its own that is always rolled back: a
// refusal (an always-actions error, an authorization failure and the failure row it writes) marks only that transaction.
// screensOnly refuses a path whose target is a transition. Returns {status, text}, or null when it failed; messages it added
// are dropped.
function renderReadOnly(screenRoot, path, parameters, renderMode, screensOnly) {
    let out = null
    ec.message.pushErrors()
    const suspended = ec.transaction.suspend()
    try {
        const began = ec.transaction.begin(null)
        try {
            const options = {rootScreen: screenRoot, screenPath: path, parameters, fenced: true, screensOnly: !!screensOnly}
            if (renderMode) options.renderMode = renderMode
            const rendered = inOwnScope(() => ec.screen.render(options))
            if (rendered && (rendered.status == null || Number(rendered.status) === 200) && !ec.message.hasError()) {
                out = {status: rendered.status, text: rendered.text || ""}
            }
        } finally {
            ec.transaction.rollback(began, "A home widget's read keeps nothing", null)
        }
    } catch (err) {
        ec.logger.info("A home widget's render of " + path + " was not read: " + (err?.message ?? err))
        out = null
    } finally {
        if (suspended) ec.transaction.resume()
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    return out
}

// The count of rows a saved find gives: the list's own actions/<form> request with the find, rendered as the
// user from screenRoot, so its authorization, entity filters and always-actions apply. null for a refusal, an error or an
// answer with no count. Kept COUNT_SECONDS per user, active organization and find.
function countOf(screenRoot, path, formName, formListFindId) {
    const cache = ec.cache.getCache(COUNT_CACHE)
    const key = [ec.user.userId || "", scopeKey(), formListFindId].join("|")
    const kept = cache.get(key)
    if (kept && Date.now() - kept.at < COUNT_SECONDS * 1000) return kept.count
    let count = null
    // no pageSize: a request's page size is kept as the user's (screen.user.page.size)
    const out = renderReadOnly(screenRoot, path + "/actions/" + formName, {formListFindId}, null, false)
    try {
        const json = out ? JSON.parse(out.text || "null") : null
        const list = json && typeof json === "object" ? Object.keys(json).find(name => Array.isArray(json[name]) && json[name + "Count"] != null) : null
        const number = list ? Number(json[list + "Count"]) : NaN
        count = Number.isFinite(number) ? number : null
    } catch (err) {
        count = null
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
    const until = Date.now() + COUNT_BUDGET_MS
    let counted = 0
    for (const find of finds.list()) {
        if (out.length >= limit) break
        const location = String(find.formLocation || "")
        const at = location.lastIndexOf(".form_list$")
        if (at < 0) continue
        const formName = location.slice(at + ".form_list$".length).split("#")[0]
        const path = paths[location.slice(0, at)]
        if (path == null || !FORM_NAME.test(formName)) continue
        // the first COUNT_MOST pins are counted, while the ask's time lasts; the others show no count
        const counts = p.counts !== false && counted < COUNT_MOST && Date.now() < until
        if (counts) counted++
        out.push({formListFindId: find.formListFindId, label: find.description || find.formListFindId, path, formName,
            count: counts ? countOf(p.screenRoot, path, formName, find.formListFindId) : null})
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
        if (CLIENT_STATE.includes(name) || credential(name) || given == null || typeof given === "object") continue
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
    // a path the webroot resolves to a transition (or a file) is no record's screen: refused, never kept
    const target = ec.screen.pathTarget("", "apps/" + appName + (screenPath ? "/" + screenPath : ""))
    if (target === "transition" || target === "file") return {written: false}
    const title = text(p.recordTitle, 255) || recordId
    const screenParameters = keptParameters(p.screenParameters)
    const now = ec.user.nowTimestamp
    return asSystem(() => {
        const old = ec.entity.find(RECENT).condition({userId, recordEntityName: recordEntity, recordId}).forUpdate(true).one()
        const same = old && old.title === title && old.appName === appName && old.screenPath === screenPath && old.screenParameters === screenParameters
        if (same && old.lastViewedDate && Number(now) - Number(old.lastViewedDate) < RECENT_SECONDS * 1000) return {written: false}
        const value = old || ec.entity.makeValue(RECENT).setAll({userId, recordEntityName: recordEntity, recordId})
        value.setAll({appName, screenPath, screenParameters, title, lastViewedDate: now, viewCount: (Number(old?.viewCount) || 0) + 1})
        if (old) value.update(); else value.create()
        const older = ec.entity.find(RECENT).condition("userId", userId).orderBy("-lastViewedDate").offset(RECENT_KEEP).limit(1000).list()
        for (const row of older) row.delete()
        return {written: true}
    })
}

// Whether the record's screen, at its path under screenRoot with its parameters, still shows the record to the user: rendered
// as the user in the terminal's mode (the screen's own authorization, its actions read under its entity filters, its always-
// actions), in a transaction rolled back, the level of it that holds a context (the screen's own, else the nearest level above
// it, each rendered on its own) has a context node of that entity and id; a level refused shows nothing. No entity the client
// named is read. Kept VISIBLE_SECONDS per user, active organization and record; a check the listing's time cut short after a
// level rendered is kept as not shown for as long (a slow screen is not rendered again on every listing), one cut short before
// any level rendered is not kept.
function visible(screenRoot, row, until) {
    const cache = ec.cache.getCache(VISIBLE_CACHE)
    const key = [ec.user.userId || "", scopeKey(), screenRoot, row.recordEntityName, row.recordId, row.screenPath || "", row.screenParameters || ""].join("|")
    const kept = cache.get(key)
    if (kept && Date.now() - kept.at < VISIBLE_SECONDS * 1000) return kept.shown
    let parameters = {}
    try { parameters = JSON.parse(row.screenParameters || "{}") } catch (err) { parameters = {} }
    const find = node => {
        if (Array.isArray(node)) return node.some(find)
        if (!node || typeof node !== "object") return false
        if (node.t === "context" && node.entity === row.recordEntityName && String(node.record) === String(row.recordId)) return true
        return Object.values(node).some(value => value && typeof value === "object" && find(value))
    }
    // the screen's own level, then each level above it on its own (`<path>.tui`, as the terminal asks a parent): a record's
    // context is often its header screen's, above the subscreen the user was on
    const names = String(row.screenPath || "").split("/").filter(name => name)
    const levels = [names.join("/")]
    for (let depth = names.length - 1; depth >= 1 && levels.length < VISIBLE_LEVELS; depth--) levels.push(names.slice(0, depth).join("/") + ".tui")
    let shown = false
    // a path that reaches a transition is never rendered (screensOnly refuses one too): only screens show a record
    if (!names.length || ec.screen.pathTarget(screenRoot, names.join("/")) !== "screen") levels.length = 0
    let late = false
    let rendered = 0
    for (const path of levels) {
        // past the listing's time: not shown now
        if (Date.now() >= until) { late = true; break }
        if (!path) continue
        rendered++
        const out = renderReadOnly(screenRoot, path, parameters, "tui", true)
        // a level refused (its authorization, its always-actions) shows nothing: the record is not shown
        if (!out) break
        try { shown = find(JSON.parse(out.text || "null")) } catch (err) { shown = false }
        if (shown) break
    }
    if (!late || rendered > 0) cache.put(key, {at: Date.now(), shown})
    return shown
}

// The records the user last opened in app that they may still read, newest first, at most limit:
// {recordEntity, recordId, title, path, parameters, lastViewedDate}
function recent(p) {
    if (!ec.user.userId || !p.app || !p.screenRoot) return {records: []}
    const limit = Math.max(1, Math.min(Number(p.limit) || 10, 50))
    const out = []
    const until = Date.now() + VISIBLE_BUDGET_MS
    for (const row of ec.entity.find(RECENT).condition({userId: ec.user.userId, appName: String(p.app)}).orderBy("-lastViewedDate")
        .disableAuthz().list()) {
        if (out.length >= limit || Date.now() >= until) break
        if (!visible(String(p.screenRoot), row, until)) continue
        let parameters = {}
        try { parameters = JSON.parse(row.screenParameters || "{}") } catch (err) { parameters = {} }
        out.push({recordEntity: row.recordEntityName, recordId: row.recordId, title: row.title || row.recordId, path: row.screenPath || "",
            parameters, lastViewedDate: row.lastViewedDate})
    }
    return {records: out}
}

// The records the user last opened in any app under appsRoot that they may still read (the shell's palette), newest first, at
// most limit, each checked as recent checks it with its app's root as the screen root (so the two share the kept answers):
// {app, recordEntity, recordId, title, path, parameters, lastViewedDate}. A record of an app not under appsRoot is left out.
function shellRecent(p) {
    if (!ec.user.userId || !p.appsRoot) return {records: []}
    const limit = Math.max(1, Math.min(Number(p.limit) || 15, 50))
    const out = []
    // on a page of a suite of apps, not the records of another suite's (the grant of this service is not inherited)
    const others = Array.from(ec.service.sync().name("org.moqui.ui.ShellServices.get#OtherSuiteApps").disableAuthz().call().appNameList)
    const until = Date.now() + VISIBLE_BUDGET_MS
    let find = ec.entity.find(RECENT).condition("userId", ec.user.userId).orderBy("-lastViewedDate").disableAuthz()
    if (others.length) find = find.condition("appName", "not-in", others)
    for (const row of find.list()) {
        if (out.length >= limit || Date.now() >= until) break
        const screenRoot = appRoot(String(p.appsRoot), String(row.appName))
        if (!screenRoot || !visible(screenRoot, row, until)) continue
        let parameters = {}
        try { parameters = JSON.parse(row.screenParameters || "{}") } catch (err) { parameters = {} }
        out.push({app: row.appName, recordEntity: row.recordEntityName, recordId: row.recordId, title: row.title || row.recordId,
            path: row.screenPath || "", parameters, lastViewedDate: row.lastViewedDate})
    }
    return {records: out}
}

function execute(op, p) { return ({pins, note, recent, shellRecent})[op](p) }
;({execute})
