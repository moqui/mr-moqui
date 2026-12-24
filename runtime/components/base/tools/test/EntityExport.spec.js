// Entity data export (screen/Tools/Data/Export.xml, EntityExport): its filter is a JSON object of field values, parsed
// and never evaluated, since an expression there ran as a server script with the caller's ec (plans/archive/Security-Review.md
// SEC-TLS-01). The transition is not read-only, so a GET with URL parameters does not run it: the client check of that
// is in framework/test/client/SecurityScreens.spec.js. The two lists of any entity, Browse's and a data view's, are exports
// too as a file or with no page limit (docs/security/Recent-Auth.md).
// Run: ./moq test tools --spec EntityExport
const marker = "runtime://tmp/EntityExportSpec.ran"
const ran = () => !!ec.resource.getLocationReference(marker)?.getExists()
const remove = () => {
    if (ran()) ec.resource.getLocationReference(marker).delete()
}
const exportOf = (filterMap) => ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render("Data/Export/EntityExport",
    { entityNames: "moqui.basic.Enumeration", filterMap, fileType: "JSON", output: "browser" }, "post")

spec({
    setupSpec() { login("john.doe") },
    cleanup() { remove() },
})

feature("a script filter is refused without running; a JSON filter selects the records", {
    when() {
        remove()
        const script = exportOf(`(function () { ec.resource.getLocationReference('${marker}').putText('ran'); return {enumTypeId: 'X'} })()`)
        const scriptRan = ran()
        ec.message.clearErrors()
        const json = exportOf('{"enumTypeId": "EmailType"}')
        ec.message.clearErrors()
        return { script, scriptRan, json }
    },
    then({ script, scriptRan, json }) {
        !scriptRan
        script.errorMessages.join(" ").includes("not a JSON object")
        json.errorMessages.length == 0
        json.output.includes("EmailType")
        !json.output.includes("\"enumTypeId\": \"StatusType\"") && !json.output.includes("\"enumTypeId\":\"StatusType\"")
    },
})

// plans/archive/Security-Review-Medium.md SEC-TLS-05: AutoEditMaster's export refuses the entities its update refuses (the
// parent screen's check is in its actions, which a transition does not run). plans/archive/Security-Review-Low.md SEC-TLS-07:
// a snapshot's baseFilename is one path segment, so the zip is never written outside runtime/db/snapshot.
feature("a record export refuses a restricted entity, and a snapshot name with a path is refused", {
    when() {
        const record = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render(
            "Data/Browse/AutoEdit/AutoEditMaster/export",
            { aen: "moqui.security.UserLoginKey", loginKey: "none", fileType: "JSON", output: "browser" }, "post")
        ec.message.clearErrors()
        const escaped = "runtime://db/EntityExportSpecEscape.zip"
        // the job runs it as its user (Snapshots' exportSnapshot); the check is the service's own, so authz is off here
        ec.artifactExecution.disableAuthz()
        try {
            ec.service.sync().name("org.moqui.impl.EntityServices.export#EntityDataSnapshot")
                .parameters({ entitiesToInclude: ["moqui.basic.Uom"], baseFilename: "../EntityExportSpecEscape" }).call()
        } finally {
            ec.artifactExecution.enableAuthz()
        }
        const errors = ec.message.getErrorsString()
        ec.message.clearErrors()
        const written = !!ec.resource.getLocationReference(escaped)?.getExists()
        if (written) ec.resource.getLocationReference(escaped).delete()
        return { record, errors, written }
    },
    then({ record, errors, written }) {
        record.errorMessages.join(" ").includes("not available through this tool")
        errors.includes("one file name")
        !written
    },
})

// what a snapshot holds is its maker's: a holder of ADMIN_BACKUP_DOWNLOAD (john.doe) makes, downloads and deletes full ones, and
// one without it partial ones, named so
feature("a snapshot is named by what it holds, and a full one is its holders'", {
    when() {
        const snapshots = ec.resource.script("component://framework/service/org/moqui/impl/Snapshots.js")
        const file = (name) => ec.resource.getLocationReference("runtime://db/snapshot/" + name)
        const made = ["SpecSnapPart.zip", "SpecSnapPart-partial.zip", "SpecSnapFull.zip", "SpecSnapFull-partial.zip"]
        const exportAs = (username, baseFilename) => {
            ec.user.internalLoginUser(username)
            signedInAgo()
            const was = ec.artifactExecution.disableAuthz()
            try {
                ec.service.sync().name("org.moqui.impl.EntityServices.export#EntityDataSnapshot")
                    .parameters({ entitiesToInclude: ["moqui.basic.Uom"], baseFilename }).call()
                return { errors: ec.message.getErrorsString(), files: made.filter((name) => file(name)?.getExists()),
                    partialOnly: [snapshots.allowed("SpecSnapPart-partial.zip"), snapshots.allowed("SpecSnapFull.zip")] }
            } finally {
                ec.message.clearErrors()
                if (!was) ec.artifactExecution.enableAuthz()
                ec.user.internalLoginUser("john.doe")
            }
        }
        const without = exportAs("joe@public.com", "SpecSnapPart")
        const holder = exportAs("john.doe", "SpecSnapFull")
        const misnamed = exportAs("john.doe", "SpecSnapFull-partial")
        for (const name of made) if (file(name)?.getExists()) file(name).delete()
        return { without, holder, misnamed, upload: [snapshots.uploadable("Other.zip"), snapshots.uploadable("Other-partial.zip")] }
    },
    then({ without, holder, misnamed, upload }) {
        without.errors == ""
        without.files == ["SpecSnapPart-partial.zip"]
        without.partialOnly == [true, false]
        holder.errors == ""
        holder.files == ["SpecSnapPart-partial.zip", "SpecSnapFull.zip"]
        holder.partialOnly == [true, true]
        misnamed.errors.includes("-partial")
        misnamed.files.includes("SpecSnapFull-partial.zip") === false
        upload == [true, false]
    },
})

feature("a list of any entity as a file, or with no page limit, is for who signed in a moment ago", {
    when() {
        const view = "SpecExportView"
        const sys = (run) => {
            const was = ec.artifactExecution.disableAuthz()
            try { return run() } finally { if (!was) ec.artifactExecution.enableAuthz() }
        }
        const entities = ["DbViewEntityAlias", "DbViewEntityMember", "DbViewEntity"].map((name) => "moqui.entity.view." + name)
        sys(() => {
            const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
            make(entities[2], { dbViewEntityName: view, packageName: "spec" })
            make(entities[1], { dbViewEntityName: view, entityAlias: "MASTER", entityName: "moqui.basic.Uom" })
            for (const fieldAlias of ["uomId", "description"])
                make(entities[0], { dbViewEntityName: view, fieldAlias, entityAlias: "MASTER", fieldName: fieldAlias })
        })
        const render = (path, parameters, mode) => {
            const { output, errorMessages } = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").renderMode(mode)
                .render("Data/" + path, parameters, null)
            ec.message.clearAll()
            return { output: String(output), told: Array.from(errorMessages || []).join(" ") }
        }
        const uom = { uomId: "WT_kg" }
        const files = () => ({
            list: render("Browse/AutoFind", { aen: "moqui.basic.Uom", ...uom, pageNoLimit: "true" }, "csv"),
            view: render("Views/ViewDbView", { dbViewEntityName: view, ...uom }, "csv"),
        })
        try {
            signedInAgo(6)
            const stale = files()
            const unlimited = render("Browse/AutoFind", { aen: "moqui.basic.Uom", ...uom, pageNoLimit: "true" }, "html")
            const rows = render("Browse/AutoFind/actions/ListEntityValue", { aen: "moqui.basic.Uom", ...uom, pageNoLimit: "true" }, "html")
            const page = render("Browse/AutoFind", { aen: "moqui.basic.Uom", ...uom }, "html")
            signedInAgo()
            return { stale, unlimited, rows, page, recent: files() }
        } finally {
            sys(() => entities.forEach((entity) => ec.entity.find(entity).condition("dbViewEntityName", view).deleteAll()))
        }
    },
    then({ stale, unlimited, rows, page, recent }) {
        const asked = ({ output, told }) => told.includes("Confirm it is you") && !output.includes("WT_kg")
        asked(stale.list) && asked(stale.view)
        asked(unlimited) && asked(rows)
        recent.list.told + recent.view.told + page.told == ""
        recent.list.output.includes("WT_kg") && recent.view.output.includes("WT_kg")
        page.output.includes("WT_kg")
        // the browser asks before it follows the two links of the list
        page.output.match(/<a [^>]*renderMode=(?:csv|xlsx)[^>]*>/g).filter((link) => link.includes("data-recent-auth")).length == 2
    },
})

// SEC-DAT-89: a snapshot import restores any record, so it needs the sealed
// ADMIN_BACKUP_DOWNLOAD (an ADMIN without it is refused before anything is read); john.doe holds it
feature("a snapshot import needs ADMIN_BACKUP_DOWNLOAD", {
    when() {
        const groupId = "SPEC_SNAPSHOT_ADMINS"
        const was = ec.artifactExecution.disableAuthz()
        try {
            for (const [entity, fields] of [
                ["moqui.security.UserAccount", {userId: "SPEC_SNAP", username: "spec.snap", userFullName: "Spec snapshot"}],
                ["moqui.security.UserGroup", {userGroupId: groupId, description: "Spec snapshot"}],
                ["moqui.security.UserGroupMember", {userGroupId: groupId, userId: "SPEC_SNAP", fromDate: 0}],
            ]) {
                const row = ec.entity.makeValue(entity)
                row.setFields(fields, true, null, null)
                row.create()
            }
        } finally { if (!was) ec.artifactExecution.enableAuthz() }
        const importAs = (username) => {
            ec.user.internalLoginUser(username)
            signedInAgo()
            try {
                ec.service.sync().name("org.moqui.impl.EntityServices.import#EntityDataSnapshot")
                    .parameters({zipFilename: "NoSuchSpecSnapshot.zip"}).disableAuthz().call()
                return ec.message.getErrorsString()
            } finally {
                ec.message.clearErrors()
                ec.user.internalLoginUser("john.doe")
            }
        }
        return {without: importAs("spec.snap"), holder: importAs("john.doe")}
    },
    then({without, holder}) {
        without.includes("needs ADMIN_BACKUP_DOWNLOAD")
        !holder.includes("needs ADMIN_BACKUP_DOWNLOAD")
    },
})

