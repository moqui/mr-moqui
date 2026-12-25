// A snapshot loads as a user with ADMIN_BACKUP_DOWNLOAD, authorization on, past what it cannot load, and changes nothing here
// that it may not: the one an export wrote, and one written by hand, as whoever may import could upload. The loader's own
// cases are moqui-entity's restore_tests; what a snapshot never loads is SnapshotRefused, and the permission EntityExport.
// Run: ./moq test tools --spec SnapshotImport
const SERVICES = "org.moqui.impl.EntityServices."
const TYPE = "moqui.basic.StatusType", ITEM = "moqui.basic.StatusItem", GROUP = "moqui.security.ArtifactGroup"
const KIND = "moqui.basic.EnumerationType", MEMBER = "moqui.security.ArtifactGroupMember", SEQUENCE = "moqui.entity.SequenceValueItem"
const HISTORY = "moqui.security.AuthzHistory", ACCESS = "moqui.security.SecretAccessLog", SIGN_IN = "moqui.security.UserLoginHistory"
const TERMINAL = "moqui.terminal.TerminalSession", CUSTOM = "moqui.test.TestCustom"
const NAME = "SpecSnapshotImport"
const memberKey = { artifactGroupId: "SPEC_SNI", artifactName: "component://spec/SnapshotImport", artifactTypeEnumId: "AT_XML_SCREEN" }
const historySequence = { seqName: HISTORY }
const customIds = ["SPEC_SNI_C1", "SPEC_SNI_C2", "SPEC_SNI_C3"]
const typeIds = ["SPEC_SNI_A", "SPEC_SNI_Z", "SPEC_SNI_GONE", "SPEC_SNI_1", "SPEC_SNI_2", "SPEC_SNI_3"]

const sys = (work) => {
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
const find = (entity, key) => ec.entity.find(entity).condition(key).useCache(false)
const one = (entity, key) => sys(() => find(entity, key).one())
const removeRows = () => sys(() => {
    find(MEMBER, { artifactGroupId: "SPEC_SNI" }).deleteAll()
    find(GROUP, { artifactGroupId: "SPEC_SNI" }).deleteAll()
    find(ITEM, { statusId: "SPEC_SNI_ITEM" }).deleteAll()
    for (const statusTypeId of typeIds) find(TYPE, { statusTypeId }).deleteAll()
    for (const authzHistoryId of ["SPEC_SNI_1", "SPEC_SNI_2", "SPEC_SNI_3"]) find(HISTORY, { authzHistoryId }).deleteAll()
    // the decrypt log is create-only: its row, of 1970, goes with the log's own purge
    ec.service.sync().name("org.moqui.admin.AuditServices.purge#SecretAccessLog").call()
    find(SIGN_IN, { userLoginHistoryId: "SPEC_SNI" }).deleteAll()
    find(TERMINAL, { terminalSessionId: "SPEC_SNI" }).deleteAll()
    for (const testId of customIds) find(CUSTOM, { testId }).deleteAll()
    for (const seqName of ["spec.sni.High", "spec.sni.Low", "spec.sni.Nested"]) find(SEQUENCE, { seqName }).deleteAll()
})
const file = (suffix) => ec.resource.getLocationReference("runtime://db/snapshot/" + NAME + suffix)
// as from the Tools app, its user authorized for what they do
const call = (name, parameters) => {
    let out = null
    ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => {
        out = ec.service.sync().name(SERVICES + name).parameters(parameters).call()
    })
    const errors = ec.message.errorsString || "", messages = ec.message.messages
    ec.message.clearAll()
    return { ...out, errors, messages }
}

spec({
    setupSpec() { login("john.doe"); removeRows() },
    cleanup() { removeRows(); for (const suffix of [".zip", ".xml", "XML.zip", "JSON.zip", "CSV.zip"]) if (file(suffix).getExists()) file(suffix).delete() },
})

feature("a snapshot loads past the record it cannot load, and names it", {
    when() {
        const sequence = one(SEQUENCE, historySequence)
        const fromDate = sys(() => {
            // not of the snapshot, whose records are the ones from fromDate on
            make(TYPE, { statusTypeId: "SPEC_SNI_GONE", description: "Not in the snapshot" })
            sleep(5)
            const from = ec.user.nowTimestamp
            make(TYPE, { statusTypeId: "SPEC_SNI_Z", description: "Parent" })
            make(TYPE, { statusTypeId: "SPEC_SNI_A", parentTypeId: "SPEC_SNI_Z", description: "Child" })
            make(ITEM, { statusId: "SPEC_SNI_ITEM", statusTypeId: "SPEC_SNI_GONE", description: "Of a type not there" })
            make(GROUP, { artifactGroupId: "SPEC_SNI", description: "Spec snapshot import" })
            make(MEMBER, { ...memberKey, nameIsPattern: "N", inheritAuthz: "Y" })
            make(SEQUENCE, { ...historySequence, seqNum: Number(sequence?.seqNum || 100000) + 1 })
            return from
        })
        const exported = call("export#EntityDataSnapshot", { entitiesToInclude: [TYPE, ITEM, GROUP, MEMBER, SEQUENCE], fromDate, baseFilename: NAME })
        removeRows()
        const started = Date.now()
        const loaded = call("import#EntityDataSnapshot", { zipFilename: NAME + ".zip" })
        return { exported, loaded, ms: Date.now() - started, child: one(TYPE, { statusTypeId: "SPEC_SNI_A" }), parent: one(TYPE, { statusTypeId: "SPEC_SNI_Z" }),
            item: one(ITEM, { statusId: "SPEC_SNI_ITEM" }), member: one(MEMBER, memberKey), authzOn: !ec.artifactExecution.authzDisabled() }
    },
    then({ exported, loaded, ms, child, parent, item, member, authzOn }) {
        authzOn
        exported.errors == ""
        exported.recordsWritten >= 6
        loaded.recordsLoaded == exported.recordsWritten - 1
        child?.parentTypeId == "SPEC_SNI_Z"
        parent?.description == "Parent"
        member?.inheritAuthz == "Y"
        item == null
        loaded.failures.length == 1
        loaded.failures[0].records == 1
        loaded.skipped.length == 0
        loaded.messages[0].startsWith("Loaded ")
        loaded.messages[0].includes("Not loaded: 1,")
        loaded.errors.includes("1 record of moqui.basic.StatusItem not loaded: [statusId=SPEC_SNI_ITEM]: ")
        loaded.errors.includes("foreign key")
        loaded.errors.includes("SPEC_SNI_GONE")
        // one transaction for the whole file held the sequences' rows while the authorization history rule asked for its
        // next id: 30 seconds for each ArtifactGroupMember
        ms < 5000
    },
})

feature("a snapshot written by hand calls no service, lowers no sequence and replaces no history, and its records wait for one another", {
    when() {
        const HOUR = 3600000
        sys(() => {
            make(SEQUENCE, { seqName: "spec.sni.High", seqNum: 200000 })
            make(SEQUENCE, { seqName: "spec.sni.Nested", seqNum: 200000 })
            make(SEQUENCE, { seqName: "spec.sni.Low", seqNum: 100000 })
            make(HISTORY, { authzHistoryId: "SPEC_SNI_1", entityName: "E", pkText: "own", changeKind: "create" })
            make(HISTORY, { authzHistoryId: "SPEC_SNI_2", entityName: "E", pkText: "own", changeKind: "create" })
            make(ACCESS, { secretAccessLogId: "SPEC_SNI", accessKind: "own", accessDate: HOUR })
            make(SIGN_IN, { userLoginHistoryId: "SPEC_SNI", userId: "SPEC_SNI", fromDate: HOUR, successfulLogin: "N" })
            make(TERMINAL, { terminalSessionId: "SPEC_SNI", username: "own", commandLine: "own", clientIp: "192.0.2.1" })
        })
        // each before the one it names; the last waits for two
        file(".xml").putText(`<entity-facade-xml>
            <${TYPE} statusTypeId="SPEC_SNI_1" parentTypeId="SPEC_SNI_2" description="First"/>
            <${TYPE} statusTypeId="SPEC_SNI_2" parentTypeId="SPEC_SNI_3" description="Second"/>
            <${TYPE} statusTypeId="SPEC_SNI_3" description="Third"/>
            <${SEQUENCE} seqName="spec.sni.High" seqNum="7"/>
            <${SEQUENCE} seqName="spec.sni.Low" seqNum="300000"/>
            <update-${SEQUENCE} seqName="spec.sni.High" seqNum="5"/>
            <create-moqui.server.HttpSession sessionId="SPEC_SNI" userId="EX_JOHN_DOE"/>
            <store-moqui.database.DatabaseConnection connectionId="SPEC_SNI" host="spec.invalid"/>
            <delete-${HISTORY} authzHistoryId="SPEC_SNI_1"/>
            <${HISTORY} authzHistoryId="SPEC_SNI_1" entityName="E" pkText="forged" changeKind="create"/>
            <${HISTORY} authzHistoryId="SPEC_SNI_2" entityName="E" pkText="own" changeKind="create"/>
            <${HISTORY} authzHistoryId="SPEC_SNI_3" entityName="E" pkText="new" changeKind="create"/>
            <${ACCESS} secretAccessLogId="SPEC_SNI" accessKind="forged"/>
            <${SIGN_IN} userLoginHistoryId="SPEC_SNI" userId="SPEC_SNI" fromDate="${HOUR}" successfulLogin="Y"/>
            <${TERMINAL} terminalSessionId="SPEC_SNI" username="forged" commandLine="forged" clientIp="192.0.2.2"/>
            <${GROUP} artifactGroupId="SPEC_SNI" description="With a sequence in it">
                <${SEQUENCE} seqName="spec.sni.Nested" seqNum="9"/></${GROUP}>
            <${GROUP} artifactGroupId="SPEC_SNI_2" description="With a history in it">
                <${HISTORY} authzHistoryId="SPEC_SNI_2" pkText="forged"/></${GROUP}>
            <${KIND} enumTypeId="SPEC_SNI" description="With one record in it that cannot be stored">
                <enums enumId="SPEC_SNI_1"/><enums enumId="SPEC_SNI_2" optionIndicator="too long"/><enums enumId="SPEC_SNI_3"/><enums enumId="SPEC_SNI_4"/></${KIND}>
        </entity-facade-xml>`)
        const loaded = call("import#EntityDataSnapshot", { zipFilename: NAME + ".xml" })
        const sequence = (seqName) => Number(one(SEQUENCE, { seqName })?.seqNum)
        const history = (authzHistoryId) => one(HISTORY, { authzHistoryId })?.pkText
        return { loaded, parents: ["SPEC_SNI_1", "SPEC_SNI_2"].map((statusTypeId) => one(TYPE, { statusTypeId })?.parentTypeId).join(),
            sequences: ["spec.sni.High", "spec.sni.Low", "spec.sni.Nested"].map(sequence).join(),
            histories: ["SPEC_SNI_1", "SPEC_SNI_2", "SPEC_SNI_3"].map(history).join(),
            access: one(ACCESS, { secretAccessLogId: "SPEC_SNI" })?.accessKind, signIn: one(SIGN_IN, { userLoginHistoryId: "SPEC_SNI" })?.successfulLogin,
            terminal: one(TERMINAL, { terminalSessionId: "SPEC_SNI" }),
            session: one("moqui.server.HttpSession", { sessionId: "SPEC_SNI" }), connection: one("moqui.database.DatabaseConnection", { connectionId: "SPEC_SNI" }) }
    },
    then({ loaded, parents, sequences, histories, access, signIn, terminal, session, connection }) {
        parents == "SPEC_SNI_2,SPEC_SNI_3"
        sequences == "200000,300000,200000"
        histories == "own,own,new"
        access == "own"
        signIn == "N"
        [terminal?.username, terminal?.commandLine, terminal?.clientIp].join() == "own,own,192.0.2.1"
        session == null
        connection == null
        ["update#moqui.entity.SequenceValueItem", "create#moqui.server.HttpSession", "store#moqui.database.DatabaseConnection", "delete#moqui.security.AuthzHistory"]
            .filter((name) => !loaded.errors.includes("1 element of the service " + name + " not run")).join() == ""
        loaded.errors.includes("1 record of moqui.security.AuthzHistory not loaded: [authzHistoryId=SPEC_SNI_1]: another record with this key is here")
        loaded.errors.includes("(pkText differ)")
        loaded.errors.includes("1 record of moqui.security.SecretAccessLog not loaded")
        loaded.errors.includes("1 record of moqui.security.UserLoginHistory not loaded")
        loaded.errors.includes("1 record of moqui.terminal.TerminalSession not loaded")
        loaded.errors.includes("1 record of moqui.security.ArtifactGroup, with the 1 nested in it, not loaded: [artifactGroupId=SPEC_SNI_2]")
        loaded.errors.includes("1 record of moqui.basic.EnumerationType, with the 4 nested in it, not loaded: [enumTypeId=SPEC_SNI]: Could not store moqui.basic.Enumeration [enumId=SPEC_SNI_2]")
        // three types, two sequences, two histories, a group and the sequence in it
        loaded.recordsLoaded == 9
    },
})

// a json field (docs/data/Custom-Fields.md) is JSON in each kind of file
const customValues = { severity: "high", note: 'a "quoted" <one> & more\nin two lines', count: 5, "weight:number-decimal": "2.50", "due:date": "2026-12-31",
    "seen:date-time": "2026-12-31T14:30:00Z", done: true, tags: ["a", "b, c", 'd "e"'] }
const customStored = { count: 5, done: "Y", due: "2026-12-31", note: 'a "quoted" <one> & more\nin two lines', seen: "2026-12-31T14:30:00.000Z", severity: "high",
    tags: ["a", "b, c", 'd "e"'], weight: "2.5" }
const inOrder = (map) => JSON.stringify(Object.keys(map || {}).sort().map((key) => [key, map[key]]))
const custom = (testId) => one(CUSTOM, { testId })?.customFields

feature("a record's custom fields come back as they were, in each kind of file, and one the entity layer refuses is named", {
    when() {
        const forms = ["XML", "JSON", "CSV"].map((fileType) => {
            removeRows()
            const fromDate = sys(() => {
                const from = ec.user.nowTimestamp
                make(CUSTOM, { testId: "SPEC_SNI_C1", testMedium: "With values", customFields: customValues, extraMap: { other: "kept" } })
                make(CUSTOM, { testId: "SPEC_SNI_C2", testMedium: "With none" })
                return from
            })
            const before = inOrder(custom("SPEC_SNI_C1"))
            const exported = call("export#EntityDataSnapshot", { entitiesToInclude: [CUSTOM], fromDate, baseFilename: NAME + fileType, fileType, filePerEntity: true })
            // one is gone, and the other has a key more and another value by now
            sys(() => {
                find(CUSTOM, { testId: "SPEC_SNI_C1" }).deleteAll()
                make(CUSTOM, { testId: "SPEC_SNI_C2", customFields: { later: "here" } })
            })
            const loaded = call("import#EntityDataSnapshot", { zipFilename: NAME + fileType + ".zip" })
            const row = one(CUSTOM, { testId: "SPEC_SNI_C1" })
            const again = call("import#EntityDataSnapshot", { zipFilename: NAME + fileType + ".zip" })
            return { fileType, before, written: exported.recordsWritten, told: exported.errors + loaded.errors + again.errors, loaded: loaded.recordsLoaded,
                after: inOrder(row?.customFields), extra: inOrder(row?.extraMap), medium: row?.testMedium, same: inOrder(custom("SPEC_SNI_C1")), other: inOrder(custom("SPEC_SNI_C2")) }
        })
        removeRows()
        sys(() => make(CUSTOM, { testId: "SPEC_SNI_C1", customFields: { kept: "here", severity: "low", gone: "x" } }))
        const json = (map) => JSON.stringify(map).replace(/&/g, "&amp;").replace(/"/g, "&quot;")
        file(".xml").putText(`<entity-facade-xml>
            <${CUSTOM} testId="SPEC_SNI_C1" customFields="${json({ severity: "high", "weight:number-decimal": "7.10", gone: null })}"/>
            <${CUSTOM} testId="SPEC_SNI_C2" customFields="${json({ "not a key": "high" })}"/>
            <${CUSTOM} testId="SPEC_SNI_C3" customFields="${json({ "weight:number-decimal": "heavy" })}"/>
        </entity-facade-xml>`)
        const byHand = call("import#EntityDataSnapshot", { zipFilename: NAME + ".xml" })
        return { forms, byHand, merged: inOrder(custom("SPEC_SNI_C1")), refused: [one(CUSTOM, { testId: "SPEC_SNI_C2" }), one(CUSTOM, { testId: "SPEC_SNI_C3" })].filter(Boolean).length }
    },
    then({ forms, byHand, merged, refused }) {
        forms.map((form) => form.told).join("") == ""
        forms.map((form) => form.written + ":" + form.loaded).join() == "2:2,2:2,2:2"
        forms.filter((form) => form.before != inOrder(customStored)).length == 0
        forms.filter((form) => form.after != inOrder(customStored) || form.same != form.after).map((form) => form.fileType + form.after).join() == ""
        forms.filter((form) => form.medium != "With values" || form.extra != inOrder({ other: "kept" })).length == 0
        forms.filter((form) => form.other != inOrder({ later: "here" })).length == 0
        byHand.recordsLoaded == 1
        merged == inOrder({ kept: "here", severity: "high", weight: "7.1" })
        refused == 0
        byHand.errors.includes("2 records of moqui.test.TestCustom not loaded: [testId=SPEC_SNI_C2]: ")
        byHand.errors.includes("[testId=SPEC_SNI_C3]: ")
        byHand.errors.includes("customFields.weight is not a number-decimal")
    },
})
