// A snapshot loads as a user with ADMIN_BACKUP_DOWNLOAD, authorization on, past what it cannot load: a record stored before
// the one it refers to waits for it, a record whose related record is nowhere is named and left out, and the rest is loaded.
// Each batch is its own transaction: one for the whole file held the sequences' rows while the authorization history rule
// asked for its next id, 30 seconds for each ArtifactGroupMember. The loader's own cases are moqui-entity's restore_tests;
// what a snapshot never loads is SnapshotRefused, and the permission EntityExport.
// Run: ./moq test tools --spec SnapshotImport
const SERVICES = "org.moqui.impl.EntityServices."
const TYPE = "moqui.basic.StatusType", ITEM = "moqui.basic.StatusItem", GROUP = "moqui.security.ArtifactGroup"
const MEMBER = "moqui.security.ArtifactGroupMember", SEQUENCE = "moqui.entity.SequenceValueItem"
const NAME = "SpecSnapshotImport"
const memberKey = { artifactGroupId: "SPEC_SNI", artifactName: "component://spec/SnapshotImport", artifactTypeEnumId: "AT_XML_SCREEN" }
const HISTORY = { seqName: "moqui.security.AuthzHistory" }

const sys = (work) => {
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).createOrUpdate()
const one = (entity, key) => sys(() => ec.entity.find(entity).condition(key).useCache(false).one())
const removeRows = () => sys(() => {
    ec.entity.find(MEMBER).condition("artifactGroupId", "SPEC_SNI").deleteAll()
    ec.entity.find(GROUP).condition("artifactGroupId", "SPEC_SNI").deleteAll()
    ec.entity.find(ITEM).condition("statusId", "SPEC_SNI_ITEM").deleteAll()
    for (const statusTypeId of ["SPEC_SNI_A", "SPEC_SNI_Z", "SPEC_SNI_GONE"]) ec.entity.find(TYPE).condition({ statusTypeId }).deleteAll()
})
const file = () => ec.resource.getLocationReference("runtime://db/snapshot/" + NAME + ".zip")
// as from the Tools app, its user authorized for what they do
const call = (name, parameters) => {
    let out = null
    ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => {
        out = ec.service.sync().name(SERVICES + name).parameters(parameters).call()
    })
    const errors = ec.message.errorsString || ""
    ec.message.clearAll()
    return { ...out, errors }
}

spec({
    setupSpec() { login("john.doe"); removeRows() },
    cleanupSpec() { removeRows(); if (file().getExists()) file().delete() },
})

feature("a snapshot loads past the record it cannot load, and names it", {
    when() {
        const sequence = one(SEQUENCE, HISTORY)
        const fromDate = sys(() => {
            // not of the snapshot, whose records are the ones from fromDate on
            make(TYPE, { statusTypeId: "SPEC_SNI_GONE", description: "Not in the snapshot" })
            sleep(5)
            const from = ec.user.nowTimestamp
            // stored by key: the child comes before its parent
            make(TYPE, { statusTypeId: "SPEC_SNI_Z", description: "Parent" })
            make(TYPE, { statusTypeId: "SPEC_SNI_A", parentTypeId: "SPEC_SNI_Z", description: "Child" })
            make(ITEM, { statusId: "SPEC_SNI_ITEM", statusTypeId: "SPEC_SNI_GONE", description: "Of a type not there" })
            make(GROUP, { artifactGroupId: "SPEC_SNI", description: "Spec snapshot import" })
            make(MEMBER, { ...memberKey, nameIsPattern: "N", inheritAuthz: "Y" })
            make(SEQUENCE, { ...HISTORY, seqNum: Number(sequence?.seqNum || 100000) + 1 })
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
        loaded.skipped.length == 0
        loaded.errors.includes("1 record of moqui.basic.StatusItem not loaded: [statusId=SPEC_SNI_ITEM]: ")
        loaded.errors.includes("foreign key")
        loaded.errors.includes("SPEC_SNI_GONE")
        ms < 5000
    },
})
