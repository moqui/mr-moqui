// org.moqui.admin.ServiceStatusServices: whether what people use on this server works, for anybody who is signed in (IronStone HOME's
// HC-LAB, mr-home plan/design-core-apps.md §10.3). ReadinessServices answers an administrator, with reasons and places; this answers a
// closed list of services and for each one of four states and when it was looked at, for backups also when the last good one ended.
//
// The server asks for itself, in the system scope, since the person may read none of it: by the functions that the readiness checks, the
// protocols and the backups give the server without a caller check. What they say goes no further than this file: a line's reader returns a
// state and nothing else, `lineOf` takes only the fields named there, and an error is logged and answered as notKnown.
//
// A state is the honest one: working only where something says it runs. Outgoing mail is never working, as nobody knows here whether a mail
// arrives: with a server for it the line is notKnown with isSetUp. The checks read archives, directories and tables, so an answer is kept
// for a short while (the cache moqui.admin.service.status), the same one for everybody. No dependency on Mantle or an app.
const refusals = ec.resource.script("component://framework/service/org/moqui/Refusals.js")
const {nowMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const module = location => ec.resource.script("component://framework/service/org/moqui/" + location)

const CACHE = "moqui.admin.service.status"
const STATES = ["working", "notWorking", "notSetUp", "notKnown"]
const READ = "org.moqui.admin.ServiceStatusServices.read#ServiceLine"
const DAY = 24 * 60 * 60 * 1000

// The protocols' states (ConfigurationProtocols.js stateOf) as these
const OF_PROTOCOL = {ready: "working", untrusted: "working", failing: "notWorking", disabled: "notSetUp", absent: "notSetUp"}
const ofProtocol = state => OF_PROTOCOL[state] || "notKnown"

// CalDAV, CardDAV and WebDAV, on the web address
function sync() {
    if (String(ec.factory.getConfValue("dav-server@enabled") ?? "").trim() === "false") return {state: "notSetUp"}
    return {state: ofProtocol(module("admin/ConfigurationProtocols.js").statesOf(["dav"]).dav)}
}
const mailOut = () => (module("admin/Readiness.js").mailServerSet() ? {state: "notKnown", isSetUp: true} : {state: "notSetUp"})
// The media of calls is the measure, as messages need no more than the page. What else is turned on for them may not have failed.
function messagesAndCalls() {
    const states = module("admin/ConfigurationProtocols.js").statesOf(["rtc", "turn", "xmpp", "sip"])
    return {state: Object.values(states).includes("failing") ? "notWorking" : ofProtocol(states.rtc)}
}
function mediaHelper() {
    const status = ec.service.sync().name("org.moqui.media.MediaServices.get#MediaStatus").call()?.status || {}
    if (!status.built || !status.enabled) return {state: "notSetUp"}
    if (status.found) return {state: "working"}
    return {state: status.state === "starting" ? "notKnown" : "notWorking"}
}
// The archives, the providers and the postal codes: one that failed is not working, and one that is there and in order is enough to work.
function maps() {
    const archives = Array.from(module("maps/MapSources.js").archiveChecks())
    const providers = Array.from(module("maps/MapProviders.js").providerChecks())
    const geoData = Array.from(module("maps/GeoData.js").geoDataChecks())
    const all = [...archives, ...providers, ...geoData]
    if (all.some(row => row.state === "failed")) return {state: "notWorking"}
    // of the archives' rows those of a layer: not that there is none, nor the room on the disk
    const isArchive = row =>
        row.reasonCode !== "NO_ARCHIVES" && String(row.checkKey).startsWith("maps.archive.") && row.checkKey !== "maps.archive.space"
    const usable = [
        ...archives.filter(isArchive),
        ...providers.filter(row => /^maps\.provider\..*\.test$/.test(row.checkKey)),
        ...geoData.filter(row => row.checkKey === "maps.geodata.default")
    ]
    return {state: usable.some(row => row.state === "ready") ? "working" : "notSetUp"}
}
// By get#Coverage's own state, which is a success only for a run that wrote its archive with another one to follow. The schedule's last
// success may be no older than the backup check's registration allows (maxLagMinutes), as ReadinessServices reads it.
function backup() {
    const {coverage} = module("admin/Backups.js").coverageNow()
    const last = coverage.lastSuccess
    const lastSuccessMillis = last?.startedDate == null ? null : last.startedDate + (last.durationMs || 0)
    const lastRun = coverage.lastRun?.state
    let state = "notKnown"
    // a database that another server keeps is backed up there or not, whatever this one's runs say of its own
    if (coverage.database.kind === "mixed" && lastRun === "success") state = "notKnown"
    else if (["failed", "partial", "notEnded", "skipped", "unscheduled"].includes(coverage.state)) state = "notWorking"
    else if (coverage.state === "none" || (coverage.state === "never" && !coverage.schedule.scheduled)) state = "notSetUp"
    else if (coverage.state === "success") {
        const allowed = ec.entity.find("moqui.server.ReadinessProvider").condition("providerKey", "admin.backup").useCache(true).one()?.maxLagMinutes
        const oldest = nowMillis() - (allowed == null ? 2 * DAY : Number(allowed) * 60000)
        state = lastSuccessMillis >= oldest ? "working" : "notWorking"
    }
    return {state, lastSuccessMillis}
}

// The closed list, in the order it is answered. pages: who reads this has a page of this server that loaded.
const READERS = {pages: () => ({state: "working"}), sync, mailOut, comms: messagesAndCalls, media: mediaHelper, maps, backup}

// read#ServiceLine: one line, in a transaction of its own. Called by the server alone.
function readLine({serviceKey}) {
    if (ec.user.userId || !ec.artifactExecution.authzDisabled()) throw refusals.denied("PERMISSION_DENIED: This is not available")
    if (!Object.hasOwn(READERS, serviceKey)) throw refusals.refused("SERVICE_UNAVAILABLE: This is not available")
    return READERS[serviceKey]()
}
function lineOf(serviceKey) {
    let found = {}
    ec.message.pushErrors()
    try {
        found = ec.service.sync().name(READ).parameters({serviceKey}).requireNewTransaction(true).call() || {}
        if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
    } catch (error) {
        ec.logger.error("Service status " + serviceKey + " could not be read: " + String(error?.message ?? error))
        found = {}
    } finally {
        // what a check says is not for the person
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    return {
        serviceKey,
        state: STATES.includes(found.state) ? found.state : "notKnown",
        isSetUp: found.isSetUp === true,
        checkedMillis: nowMillis(),
        lastSuccessMillis: found.lastSuccessMillis == null ? null : Number(found.lastSuccessMillis)
    }
}
// get#ServiceStatus
function status() {
    if (!ec.user.userId) throw refusals.denied("PERMISSION_DENIED: Sign in first")
    const cache = ec.cache.getCache(CACHE)
    let kept = cache.get("all")
    if (!kept) {
        kept = JSON.stringify(ec.artifactExecution.runAsSystem(() => Object.keys(READERS).map(lineOf)))
        cache.put("all", kept)
    }
    const stamp = millis => (millis == null ? null : new Date(millis))
    return {
        serviceList: JSON.parse(kept).map(({checkedMillis, lastSuccessMillis, ...line}) => ({
            ...line,
            checkedDate: stamp(checkedMillis),
            lastSuccessDate: stamp(lastSuccessMillis)
        }))
    }
}

const operations = {status, readLine}
;({
    execute: (op, parameters) => {
        if (!Object.hasOwn(operations, op)) throw new Error("Unknown service status operation " + op)
        return operations[op](parameters || {})
    }
})
