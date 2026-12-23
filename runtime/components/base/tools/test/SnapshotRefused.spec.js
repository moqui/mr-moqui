// What a snapshot holds and an import never loads: the records only their own services write (sensitive::snapshot_left_out),
// such as an external database's connection, whose host is sent its password, and the use a protected file is kept for.
// They are named with their number in the run of the job Tools › Data › Snapshots starts, the rows there stay as they are,
// and the rest of the snapshot is loaded.
// Run: ./moq test tools --spec SnapshotRefused
const CONNECTION = "moqui.database.DatabaseConnection", USE = "moqui.resource.ProtectedContentUse", TYPE = "moqui.basic.StatusType"
const NAME = "SpecSnapshotRefused"
const keys = { [CONNECTION]: { connectionId: "SPEC_SNR" }, [USE]: { contentUseId: "SPEC_SNR" }, [TYPE]: { statusTypeId: "SPEC_SNR" } }

const sys = (work) => {
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const make = (entity, fields) => ec.entity.makeValue(entity).setFields({ ...keys[entity], ...fields }, true, null, null).createOrUpdate()
const find = (entity) => ec.entity.find(entity).condition(keys[entity]).useCache(false)
const removeRows = () => sys(() => { for (const entity of Object.keys(keys)) find(entity).deleteAll() })
const file = () => ec.resource.getLocationReference("runtime://db/snapshot/" + NAME + ".zip")
// a transition of the Snapshots page, as its user, and the run of the job it started
const post = (transition, parameters) => {
    const screen = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render("Data/Snapshots/" + transition, parameters, "post")
    const told = screen.errorMessages.join(" ") + String(ec.message.messagesString || "")
    ec.message.clearAll()
    const jobRunId = told.match(/Job ID (\w+)/)?.[1]
    if (!jobRunId) return { errors: told }
    const run = () => sys(() => ec.entity.find("moqui.service.job.ServiceJobRun").condition({ jobRunId }).useCache(false).one())
    const until = Date.now() + 8000
    while (Date.now() < until && run()?.endTime == null) sleep(25)
    const ended = run()?.getMap()
    sys(() => ec.entity.find("moqui.service.job.ServiceJobRun").condition({ jobRunId }).deleteAll())
    return ended || {}
}

spec({
    setupSpec() { login("john.doe"); removeRows() },
    cleanupSpec() { removeRows(); if (file().getExists()) file().delete() },
})

feature("the page's import leaves out what only its own services write, names it, and loads the rest", {
    when() {
        const fromDate = String(Date.now())
        sys(() => {
            make(CONNECTION, { description: "Of the snapshot", dbType: "postgres", host: "snapshot.spec.invalid", userName: "spec", password: "spec password" })
            make(USE, { recordEntityName: TYPE, recordId: "SPEC_SNR", purpose: "spec", audience: "spec", verified: "N" })
            make(TYPE, { description: "Of the snapshot" })
        })
        const exported = post("exportSnapshot", { entitiesToInclude: Object.keys(keys), fromDate, baseFilename: NAME, fileType: "XML", filePerEntity: "true" })
        sys(() => { find(USE).deleteAll(); find(TYPE).deleteAll(); make(CONNECTION, { host: "here.spec.invalid" }) })
        const imported = post("importSnapshot", { zipFilename: NAME + ".zip" })
        return { exported, imported, connection: sys(() => find(CONNECTION).one()), use: sys(() => find(USE).one()), type: sys(() => find(TYPE).one()) }
    },
    then({ exported, imported, connection, use, type }) {
        exported.endTime != null && exported.hasError != "Y"
        imported.endTime != null && imported.hasError != "Y"
        String(imported.messages).includes("Not loaded: moqui.database.DatabaseConnection (1), only its own services write it")
        String(imported.messages).includes("Not loaded: moqui.resource.ProtectedContentUse (1), only its own services write it")
        JSON.parse(imported.results).skipped.length == 2
        connection?.host == "here.spec.invalid"
        use == null
        type?.description == "Of the snapshot"
    },
})
