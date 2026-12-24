// A person who writes a job that imports a snapshot, its schedule, service or a parameter, is asked for a sign-in of the last
// five minutes (docs/security/Recent-Auth.md), whatever way they write it: the schedule then runs it with nobody to ask.
// The generic tools write no job for anyone. Another job is changed as before, and a load with nobody signed in is not
// asked. The rule is Security.eecas.xml's RecentAuthJob*; that the schedule's own run is not asked: crates/moqui-core
// service/recent_auth_tests.rs.
// Run: ./moq test tools --spec SnapshotJobChange
const IMPORT = "org.moqui.impl.EntityServices.import#EntityDataSnapshot", WRAP = "moqui.tools.DatabaseLoadServices.run#LoadWrap"
const NOOP = "org.moqui.impl.BasicServices.noop"
const REFUSAL = "Confirm it is you"
const JOB = "moqui.service.job.ServiceJob", PARAMETER = "moqui.service.job.ServiceJobParameter"
const REGISTRATION = "moqui.server.JobRegistration", DESCRIPTOR = "moqui.server.RecoveryDescriptor", LOCK = "moqui.service.job.ServiceJobRunLock"
const OPERATIONS = "org.moqui.admin.OperationServices."
// SPEC_SJC imports a snapshot, SPEC_SJC_WRAP does as its parameter says, SPEC_SJC_DATA loads data by the same service,
// SPEC_SJC_OTHER does neither; SPEC_SJC_NEW* are made by the ways
const IMPORTS = "SPEC_SJC", WRAPS = "SPEC_SJC_WRAP", DATA = "SPEC_SJC_DATA", OTHER = "SPEC_SJC_OTHER", NEW = "SPEC_SJC_NEW"
const names = [IMPORTS, WRAPS, DATA, OTHER, NEW, NEW + "2", NEW + "3", NEW + "4"]
const CRON = "0 0 3 1 1 ?", LATER = "0 30 4 1 1 ?"

const sys = (work) => {
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
const of = (entity) => ec.entity.find(entity).condition("jobName", "in", names).useCache(false)
const removeRows = () => sys(() => {
    ec.entity.find(DESCRIPTOR).condition("descriptorKey", "specSjc").deleteAll()
    for (const entity of [REGISTRATION, LOCK, PARAMETER, JOB]) of(entity).deleteAll()
})
const makeRows = () => sys(() => {
    removeRows()
    for (const [jobName, serviceName] of [[IMPORTS, IMPORT], [WRAPS, WRAP], [DATA, WRAP], [OTHER, NOOP]]) {
        make(JOB, { jobName, serviceName, cronExpression: CRON, paused: "N" })
        make(PARAMETER, { jobName, parameterName: "zipFilename", parameterValue: "a.zip" })
        make(PARAMETER, { jobName, parameterName: "dummyFks", parameterValue: "false" })
    }
    make(PARAMETER, { jobName: WRAPS, parameterName: "loadKind", parameterValue: "snapshot" })
    make(REGISTRATION, { jobName: IMPORTS, scheduleEditable: "Y", pauseEditable: "Y", minIntervalMinutes: 1 })
    make(DESCRIPTOR, { descriptorKey: "specSjc", targetKind: "ServiceJob", targetKey: IMPORTS, retryMode: "native" })
    make(LOCK, { jobName: IMPORTS, lastRunTime: Date.now() })
})
// every row of the jobs as text, to see that a refusal wrote nothing
const written = () => sys(() => JSON.stringify([JOB, PARAMETER, LOCK].map((entity) => Array.from(of(entity).orderBy(entity == PARAMETER ? "jobName,parameterName" : "jobName").list())
    .map((row) => [row.jobName, row.serviceName, row.cronExpression, row.paused, row.parameterName, row.parameterValue, Number(row.lastRunTime || 0)]))))
const told = (work) => {
    let text = ""
    try { text = String(work() || "") } catch (e) { text = String(e.message || e) }
    text += String(ec.message.errorsString || "")
    ec.message.clearAll()
    return text
}
const render = (root, path, parameters, method = "post", mode = null) => {
    const test = ec.screen.makeTest().rootScreen("component://tools/screen/" + root + ".xml")
    return (mode ? test.renderMode(mode) : test).render(path, parameters, method)
}
let headers = {}
const page = (name, transition, parameters) => {
    const out = render("System", "Operations/JobDetail/" + transition, parameters)
    headers[name] = out.header("X-Moqui-Reauth")
    return out.errorMessages.join(" ")
}
const call = (name, parameters) => { ec.service.sync().name(name).parameters(parameters).call(); return "" }
const asUser = (work) => ec.artifactExecution.runAsUser("component://tools/screen/System.xml", work)
// each way a person has of writing one of the jobs, by name
const ways = {
    pageSchedule: () => page("pageSchedule", "updateJob", { jobName: IMPORTS, cronExpression: LATER }),
    pagePaused: () => page("pagePaused", "updateJob", { jobName: IMPORTS, paused: "Y" }),
    pageParameterAdded: () => page("pageParameterAdded", "createJobParameter", { jobName: IMPORTS, parameterName: "useTryInsert", parameterValue: "true" }),
    pageParameter: () => page("pageParameter", "updateJobParameter", { jobName: IMPORTS, parameterName: "zipFilename", parameterValue: "b.zip" }),
    pageParameterRemoved: () => page("pageParameterRemoved", "deleteJobParameter", { jobName: IMPORTS, parameterName: "dummyFks" }),
    // another job made one, and one made another
    pageService: () => page("pageService", "updateJob", { jobName: OTHER, serviceName: IMPORT }),
    pageServiceAway: () => page("pageServiceAway", "updateJob", { jobName: IMPORTS, serviceName: NOOP }),
    wrapParameter: () => page("wrapParameter", "updateJobParameter", { jobName: WRAPS, parameterName: "zipFilename", parameterValue: "b.zip" }),
    wrapKind: () => page("wrapKind", "createJobParameter", { jobName: DATA, parameterName: "loadKind", parameterValue: "snapshot" }),
    wrapKindAway: () => page("wrapKindAway", "updateJobParameter", { jobName: WRAPS, parameterName: "loadKind", parameterValue: "data" }),
    // the registered change, and a run asked of the schedule
    operation: () => asUser(() => { call(OPERATIONS + "store#Job", { jobName: IMPORTS, cronExpression: LATER, reason: "Spec",
        expectedRevision: ec.service.sync().name(OPERATIONS + "get#Job").parameters({ jobName: IMPORTS }).call()?.job?.revision }) }),
    operationRun: () => asUser(() => {
        const out = ec.service.sync().name(OPERATIONS + "execute#Recovery").parameters({ targetKind: "ServiceJob", action: "retry", targetId: IMPORTS, reason: "Spec",
            expectedRevision: ec.service.sync().name(OPERATIONS + "get#Job").parameters({ jobName: IMPORTS }).call()?.job?.runRevision }).call()
        return JSON.stringify(Array.from(out?.resultList || []).map((row) => row.reason))
    }),
    // the entity's own services, as the command line's `service`, and their names written another way
    service: () => asUser(() => call("create#" + JOB, { jobName: NEW, serviceName: IMPORT, cronExpression: CRON })),
    serviceOtherName: () => asUser(() => call("create#" + JOB, { jobName: NEW + "2", serviceName: IMPORT.replace("#", "") })),
    serviceDelete: () => asUser(() => call("delete#" + PARAMETER, { jobName: IMPORTS, parameterName: "zipFilename" })),
    // a script, with authorization off, in one statement or many, and with the other rules off
    script: () => sys(() => { make(JOB, { jobName: IMPORTS, paused: "Y" }) }),
    scriptCreate: () => sys(() => { ec.entity.makeValue(JOB).setAll({ jobName: NEW + "3", serviceName: IMPORT }).create() }),
    scriptUpdateAll: () => sys(() => { ec.entity.find(PARAMETER).condition("jobName", IMPORTS).updateAll({ parameterValue: "c.zip" }) }),
    scriptDeleteAll: () => sys(() => { ec.entity.find(PARAMETER).condition("jobName", IMPORTS).deleteAll() }),
    load: () => sys(() => { ec.entity.makeDataLoader().disableEntityEca(true)
        .xmlText(`<entity-facade-xml><${JOB} jobName="${NEW}4" serviceName="${IMPORT}" cronExpression="${CRON}"/></entity-facade-xml>`).load() }),
}

spec({ setupSpec() { login("john.doe"); makeRows() }, cleanupSpec() { login("john.doe"); removeRows() } })

feature("without a recent sign-in no way a person has writes a job that imports a snapshot, and with one each does", {
    when() {
        const run = () => {
            const out = {}
            for (const way of Object.keys(ways)) {
                login("john.doe")
                makeRows()
                const before = written()
                if (!run.recent) { ec.user.logoutUser(); ec.user.internalLoginUser("john.doe") }
                out[way] = { told: told(ways[way]), wrote: written() != before }
            }
            return out
        }
        const without = run(), asked = headers
        headers = {}
        run.recent = true
        const recent = run()
        // the generic tools, with a recent sign-in too
        makeRows()
        const before = written(), row = `<entity-facade-xml><${JOB} jobName="${IMPORTS}" paused="Y"/></entity-facade-xml>`
        const generic = [["Service/ServiceRun/run", { serviceName: "update#" + JOB, jobName: IMPORTS, paused: "Y" }], ["Data/Load/load", { xmlText: row }],
            ["Data/Edit/EntityDataEdit/update", { selectedEntity: JOB, jobName: IMPORTS, paused: "Y" }]].map(([path, parameters]) => {
            const out = render("Tools", path, parameters)
            const text = out.errorMessages.join(" ") + String(ec.message.messagesString || "")
            ec.message.clearAll()
            return text
        })
        return { without, asked, recent, generic, wroteGeneric: written() != before }
    },
    then({ without, asked, recent, generic, wroteGeneric }) {
        Object.keys(without).filter((way) => !without[way].told.includes(REFUSAL)).join() == ""
        Object.keys(without).filter((way) => without[way].wrote).join() == ""
        // a browser's form asks and sends again on this
        Object.keys(asked).length == 10 && Object.keys(asked).filter((way) => asked[way] != "required").join() == ""
        Object.keys(recent).filter((way) => recent[way].told.includes(REFUSAL) || !recent[way].wrote).map((way) => way + ": " + recent[way].told).join() == ""
        !wroteGeneric && generic.filter((text) => text == "" || text.includes(REFUSAL)).length == 0
    },
})

feature("a job of another service is written without being asked, and so is one by a load with nobody signed in or by the import", {
    when() {
        makeRows()
        ec.user.logoutUser()
        ec.user.internalLoginUser("john.doe")
        const other = [
            page("other", "updateJob", { jobName: OTHER, cronExpression: LATER, paused: "Y" }),
            page("other", "createJobParameter", { jobName: OTHER, parameterName: "loadKind", parameterValue: "snapshot" }),
            page("other", "updateJobParameter", { jobName: OTHER, parameterName: "zipFilename", parameterValue: "b.zip" }),
            page("other", "deleteJobParameter", { jobName: OTHER, parameterName: "dummyFks" }),
            // a data load by the service that also wraps an import
            page("other", "updateJob", { jobName: DATA, cronExpression: LATER }),
            page("other", "updateJobParameter", { jobName: DATA, parameterName: "zipFilename", parameterValue: "b.zip" }),
        ].join("")
        const values = sys(() => [ec.entity.find(JOB).condition("jobName", "in", [OTHER, DATA]).condition("cronExpression", LATER).useCache(false).count(),
            ec.entity.find(PARAMETER).condition("jobName", OTHER).useCache(false).count()].join())
        const row = (jobName) => `<entity-facade-xml><${JOB} jobName="${jobName}" serviceName="${IMPORT}" cronExpression="${CRON}"/></entity-facade-xml>`
        // the import of a snapshot asked before it began, so it does not ask again for a job among its records
        const restored = told(() => sys(() => { ec.entity.makeDataLoader().restoreSnapshot(true).xmlText(row(NEW)).load() }))
        ec.user.logoutUser()
        const seeded = told(() => sys(() => { ec.entity.makeDataLoader().xmlText(row(NEW + "2")).load() }))
        const loaded = sys(() => ec.entity.find(JOB).condition("jobName", "in", [NEW, NEW + "2"]).useCache(false).count())
        login("john.doe")
        return { other, values, restored, seeded, loaded, asks: names.slice(0, 4).map((jobName) => UserSecurityChecks.jobAsksRecentAuth(jobName)).join() }
    },
    then({ other, values, restored, seeded, loaded, asks }) {
        other == "" && values == "2,2"
        restored == "" && seeded == "" && loaded == 2
        asks == "true,true,false,false"
    },
})

feature("the job's page asks in place, in a terminal by a form of its own", {
    when() {
        makeRows()
        const detail = (mode) => {
            const out = String(render("System", "Operations/JobDetail", { jobName: IMPORTS }, null, mode).output)
            ec.message.clearAll()
            return out
        }
        ec.user.logoutUser()
        ec.user.internalLoginUser("john.doe")
        const terminal = detail("tui")
        const wrong = page("confirm", "confirmSignIn", { jobName: IMPORTS, password: "not-it" })
        const still = page("confirm", "updateJob", { jobName: IMPORTS, cronExpression: LATER })
        const right = page("confirm", "confirmSignIn", { jobName: IMPORTS, password: "moqui" })
        const saved = page("confirm", "updateJob", { jobName: IMPORTS, cronExpression: LATER })
        const html = detail("html")
        login("john.doe")
        return { terminal, wrong, still, right, saved, html }
    },
    then({ terminal, wrong, still, right, saved, html }) {
        terminal.includes("needs a sign-in of the last five minutes") && terminal.includes("Your password")
        wrong.includes("not valid") && still.includes(REFUSAL)
        right == "" && saved == ""
        // the registered schedule and run, the settings, Run directly now and the new parameter; each parameter's two rows and its Delete
        html.split("data-recent-auth").length - 1 == 5 + 2 * 3
        !html.includes("needs a sign-in of the last five minutes")
    },
})
