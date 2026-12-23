// A snapshot of every record holds the encrypted fields as they are stored, and loading it gives their values back. The
// service runs in a transaction whose cache is on, as every service does (service-facade@tx-cache), and there the finds
// answer from rows already opened: the writer read those once, and every snapshot was without a single secret. So each
// check here goes the way a user does: the service, the job Tools › Data › Snapshots starts, and Tools › Data › Export.
// The load into an empty database is moqui-core's restore_tests; here the rows are deleted and loaded back.
// Run: ./moq test tools --spec SnapshotEncrypted
const SERVICES = "org.moqui.impl.EntityServices."
const FACTOR = "moqui.security.UserAuthcFactor"
const SERVER = "moqui.basic.email.EmailServer"
const TAX = "mantle.party.PartyIdentification"
// a value as Moqui Java stored one
const JAVA_TEXT = "00112233445566778899aabbccddeeff"
// the applications' party is there when Mantle is
const withParty = ec.entity.isEntityDefined(TAX)
const secrets = [
    [FACTOR, { factorId: "SPEC_SNE_1" }, "factorOption", "SPEC-TOTP-ONE"],
    [FACTOR, { factorId: "SPEC_SNE_2" }, "factorOption", "SPEC-TOTP-TWO"],
    [SERVER, { emailServerId: "SPEC_SNE" }, "smtpPassword", "spec smtp password"],
    ...(withParty ? [[TAX, { partyIdentificationId: "SPEC_SNE" }, "idValue", "12-3456789"]] : []),
]
const entityNames = [...new Set(secrets.map(([entity]) => entity))]

const sys = (work) => {
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
const find = (entity, key) => ec.entity.find(entity).condition(key).useCache(false)
const values = () => sys(() => secrets.map(([entity, key, field]) => find(entity, key).one()?.[field] ?? null))
const removeRows = () => sys(() => { for (const [entity, key] of secrets) find(entity, key).deleteAll() })
const makeRows = () => sys(() => {
    make(FACTOR, { factorId: "SPEC_SNE_1", userId: "SPEC_SNE", factorTypeEnumId: "UafTotp", factorOption: "SPEC-TOTP-ONE" })
    make(FACTOR, { factorId: "SPEC_SNE_2", userId: "SPEC_SNE", factorTypeEnumId: "UafTotp", factorOption: "SPEC-TOTP-TWO" })
    make(SERVER, { emailServerId: "SPEC_SNE", smtpHost: "smtp.spec.invalid", smtpPassword: "spec smtp password" })
    if (withParty) {
        make("mantle.party.Party", { partyId: "SPEC_SNE", partyTypeEnumId: "PtyOrganization" })
        make(TAX, { partyIdentificationId: "SPEC_SNE", partyId: "SPEC_SNE", partyIdTypeEnumId: "PtidFein", idValue: "12-3456789" })
    }
})
// what the column holds, past the entity facade
const FACTORS = ec.entity.getEntityDefinition(FACTOR)
const sql = (text) => sys(() => ec.entity.runSqlStatement("transactional", text, 5))
const stored = (factorId) => sql(`SELECT factor_option FROM ${FACTORS.tableName} WHERE factor_id = '${factorId}'`).records[0][0]
const storeJavaValue = () => sql(`UPDATE ${FACTORS.tableName} SET factor_option = '${JAVA_TEXT}' WHERE factor_id = 'SPEC_SNE_2'`)
const SERVERS = ec.entity.getEntityDefinition(SERVER).tableName
const storedPassword = () => sql(`SELECT smtp_password FROM ${SERVERS} WHERE email_server_id = 'SPEC_SNE'`).records[0][0]
const storeJavaPassword = () => sql(`UPDATE ${SERVERS} SET smtp_password = '${JAVA_TEXT}' WHERE email_server_id = 'SPEC_SNE'`)

const snapshotFile = (name) => ec.resource.getLocationReference("runtime://db/snapshot/" + name + ".zip")
const removeFile = (name) => { if (snapshotFile(name).getExists()) snapshotFile(name).delete() }
const taken = () => { const errors = ec.message.errorsString || ""; ec.message.clearAll(); return errors }
const call = (name, parameters) => sys(() => {
    const out = ec.service.sync().name(SERVICES + name).parameters(parameters).call() || {}
    return { ...out, errors: taken() }
})
const names = ["SpecSnapshotEncrypted", "SpecSnapshotEncryptedJob", "SpecSnapshotEncryptedJava"]

spec({
    setupSpec() { login("john.doe") },
    setup() { ec.message.clearAll(); makeRows() },
    cleanup() { removeRows(); for (const name of names) removeFile(name) },
    cleanupSpec() {
        sys(() => {
            if (withParty) ec.entity.find("mantle.party.Party").condition("partyId", "SPEC_SNE").deleteAll()
            for (const row of ec.entity.find("moqui.security.user.NotificationMessage").condition("topic", "EntityExportIncomplete").list()) {
                ec.entity.find("moqui.security.user.NotificationMessageUser").condition("notificationMessageId", row.notificationMessageId).deleteAll()
                row.delete()
            }
        })
    },
})

feature("a snapshot by the service holds every encrypted value, and loading it gives each back", {
    when() {
        const exported = call("export#EntityDataSnapshot", { entitiesToInclude: entityNames, baseFilename: names[0] })
        removeRows()
        const removed = values()
        const loaded = call("import#EntityDataSnapshot", { zipFilename: names[0] + ".zip" })
        return { exported, removed, loaded, back: values() }
    },
    then({ exported, removed, loaded, back }) {
        exported.errors == ""
        exported.recordsWritten >= secrets.length
        removed.every((value) => value === null)
        loaded.errors == ""
        back.join("|") == secrets.map(([, , , value]) => value).join("|")
    },
})

feature("the job's snapshot holds them too, and it ends with no error", {
    when() {
        let jobRunId = null
        ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => {
            jobRunId = ec.service.job("ExportEntityDataSnapshot")
                .parameters({ entitiesToInclude: entityNames, baseFilename: names[1], filePerEntity: false, fileType: "JSON" }).run()
        })
        const run = () => sys(() => find("moqui.service.job.ServiceJobRun", { jobRunId }).one())
        const until = Date.now() + 8000
        while (Date.now() < until && run()?.endTime == null) sleep(50)
        const ended = run()
        removeRows()
        const loaded = call("import#EntityDataSnapshot", { zipFilename: names[1] + ".zip" })
        const back = values()
        sys(() => find("moqui.service.job.ServiceJobRun", { jobRunId }).deleteAll())
        return { ended: ended?.endTime != null, hasError: ended?.hasError, errors: String(ended?.errors || ""), loaded, back }
    },
    then({ ended, hasError, errors, loaded, back }) {
        ended === true
        hasError != "Y"
        errors == ""
        loaded.errors == ""
        back.join("|") == secrets.map(([, , , value]) => value).join("|")
    },
})

feature("a snapshot without a value of Moqui Java is written, and its result says which field and how many", {
    when() {
        storeJavaValue()
        const exported = call("export#EntityDataSnapshot", { entitiesToInclude: [FACTOR, SERVER], baseFilename: names[2] })
        const written = snapshotFile(names[2]).getExists()
        removeRows()
        const loaded = call("import#EntityDataSnapshot", { zipFilename: names[2] + ".zip" })
        const back = values()
        return { exported, written, loaded, back }
    },
    then({ exported, written, loaded, back }) {
        exported.errors.includes("factorOption of moqui.security.UserAuthcFactor (1)")
        !exported.errors.includes("smtpPassword")
        exported.errors.includes("rewrap#EncryptedFields")
        written
        loaded.errors == ""
        back[0] == "SPEC-TOTP-ONE"
        back[1] === null
        back[2] == "spec smtp password"
    },
})

feature("an export to the browser carries the stored text, and is sent also when it is without a value", {
    when() {
        const sent = (path, parameters) => {
            const screen = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml")
                .render(path, { output: "browser", ...parameters }, "post")
            const out = { output: screen.output, errors: screen.errorMessages.join(" ") }
            ec.message.clearAll()
            return out
        }
        const exportOf = (parameters) => sent("Data/Export/EntityExport",
            { entityNames: FACTOR, filterMap: '{"userId": "SPEC_SNE"}', ...parameters })
        // the export of one record, on its own page
        const recordOf = () => sent("Data/Browse/AutoEdit/AutoEditMaster/export", { aen: SERVER, emailServerId: "SPEC_SNE", fileType: "XML" })
        const told = () => sys(() => ec.entity.find("moqui.security.user.NotificationMessage").condition("topic", "EntityExportIncomplete")
            .orderBy("-sentDate").list().map((row) => String(row.titleText || "")))
        const one = stored("SPEC_SNE_1"), two = stored("SPEC_SNE_2"), password = storedPassword()
        const whole = Object.fromEntries(["XML", "JSON", "CSV"].map((fileType) => [fileType, exportOf({ fileType })]))
        const record = recordOf()
        const toldBefore = told()
        storeJavaValue()
        const without = exportOf({ fileType: "XML" }), toldAfter = told()
        storeJavaPassword()
        const recordWithout = recordOf()
        return { one, two, password, whole, record, toldBefore, without, toldAfter, recordWithout, toldOfRecord: told().length }
    },
    then({ one, two, password, whole, record, toldBefore, without, toldAfter, recordWithout, toldOfRecord }) {
        one.startsWith("v2:") && two.startsWith("v2:")
        ["XML", "JSON", "CSV"].filter((type) => whole[type].errors != "" || !whole[type].output.includes(one) || !whole[type].output.includes(two)).join() == ""
        record.errors == ""
        password.startsWith("v2:") && record.output.includes(password)
        toldBefore.length == 0
        without.errors == ""
        without.output.includes(one)
        without.output.includes("SPEC_SNE_2")
        !without.output.includes(JAVA_TEXT)
        toldAfter.length == 1
        toldAfter[0].includes("factorOption of moqui.security.UserAuthcFactor (1)")
        recordWithout.errors == ""
        recordWithout.output.includes("SPEC_SNE") && !recordWithout.output.includes(JAVA_TEXT)
        toldOfRecord == 2
    },
})
