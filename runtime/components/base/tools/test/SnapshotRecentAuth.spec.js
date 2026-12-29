// Uploading, importing and downloading a snapshot ask for a sign-in of the last five minutes (docs/security/Recent-Auth.md),
// however a person starts it; nothing is stored or sent and no job run is made without one. A run of the schedule is not asked:
// crates/moqui-core service/recent_auth_tests.rs. The browser's step before a form is sent: webroot's moqui-html client spec.
// Run: ./moq test tools --spec SnapshotRecentAuth
const NAME = "SpecSnapshotRecentAuth.zip"
const IMPORT = "org.moqui.impl.EntityServices.import#EntityDataSnapshot", WRAP = "moqui.tools.DatabaseLoadServices.run#LoadWrap"
const JOB = "SpecSnapshotRecentAuth"
const REFUSAL = "Confirm it is you"
const TYPE = "moqui.basic.StatusType"

const sys = (work) => {
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const find = (entity, key) => ec.entity.find(entity).condition(key).useCache(false)
const file = (name = NAME) => ec.resource.getLocationReference("runtime://db/snapshot/" + name)
// a full snapshot, and one that was made without ADMIN_BACKUP_DOWNLOAD
const LISTED = "SpecSnapshotRecentAuthListed.zip", PARTIAL = "SpecSnapshotRecentAuthPart-partial.zip", LISTED_TEXT = "a snapshot of the spec"
// a user of the whole Tools app without ADMIN_BACKUP_DOWNLOAD
const OTHER = "SPEC_SRA", OTHER_ROWS = [["moqui.security.UserAccount", { userId: OTHER, username: "spec.sra", userFullName: "Spec snapshot",
        currentPassword: ec.user.hashPassword("moqui"), passwordHashType: "argon2", passwordSalt: "", passwordBase64: "N" }],
    ["moqui.security.UserGroup", { userGroupId: OTHER, description: "Spec snapshot" }],
    ["moqui.security.UserGroupMember", { userGroupId: OTHER, userId: OTHER, fromDate: 0 }],
    ["moqui.security.ArtifactAuthz", { artifactAuthzId: OTHER, userGroupId: OTHER, artifactGroupId: "TOOLS_APP", authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL" }]]
// one that loads a record
const LOADS = "SpecSnapshotRecentAuth.xml"
const loaded = () => sys(() => find(TYPE, { statusTypeId: "SPEC_SRA" }).count())
const jobNames = [JOB, "ImportEntityDataSnapshot", "DatabaseLoadWrap"]
const runs = () => sys(() => ec.entity.find("moqui.service.job.ServiceJobRun").condition("jobName", "in", jobNames).useCache(false).count())
const databaseJobs = () => sys(() => ec.entity.find("moqui.database.DatabaseJob").useCache(false).count())
const post = (path, parameters) => {
    const out = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render(path, parameters, "post")
    const told = out.errorMessages.join(" ") + String(ec.message.messagesString || "")
    ec.message.clearAll()
    return { told, reauth: out.header("X-Moqui-Reauth"), jobRunId: told.match(/Job ID (\w+)/)?.[1] }
}
// as from the Tools app, its user authorized for what they do
const asUser = (work) => {
    let out = null, thrown = ""
    ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => { try { out = work() } catch (e) { thrown = String(e.message || e) } })
    const told = thrown + String(ec.message.errorsString || "")
    ec.message.clearAll()
    return { out, told }
}
const upload = () => post("Data/Snapshots/uploadSnapshot", { snapshotFile: uploadedFile(NAME, zipText, "application/zip") })
const zipText = "not a zip"
// a download, as a link's GET and the terminal's form send it: the file, or the answer's messages and where it goes
const download = (method = "get", parameters = {}) => {
    const path = method === "get" ? "downloadSnapshot" : "confirmDownload"
    const out = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render("Data/Snapshots/" + path, { filename: LISTED, ...parameters }, method)
    const told = out.errorMessages.join(" ") + String(ec.message.messagesString || "")
    ec.message.clearAll()
    return { told, reauth: out.header("X-Moqui-Reauth"), sent: String(out.output || "").includes(LISTED_TEXT), saved: out.header("Content-Disposition"), to: String(out.header("Location") || "") }
}
// the runs this spec started, each ended before its rows and files go
let started = []
const removeRuns = () => sys(() => {
    for (const jobRunId of started.filter(Boolean)) {
        const run = find("moqui.service.job.ServiceJobRun", { jobRunId }), until = Date.now() + 5000
        while (Date.now() < until && run.one()?.endTime == null) sleep(25)
        run.deleteAll()
    }
    started = []
})
const removeRows = () => sys(() => {
    for (const entity of ["moqui.service.job.ServiceJobRun", "moqui.service.job.ServiceJobParameter", "moqui.service.job.ServiceJobRunLock", "moqui.service.job.ServiceJob"])
        find(entity, { jobName: JOB }).deleteAll()
    find(TYPE, { statusTypeId: "SPEC_SRA" }).deleteAll()
    for (const [entity, fields] of OTHER_ROWS.slice().reverse()) {
        const key = Object.keys(fields)[0]
        find(entity, { [key]: fields[key] }).deleteAll()
    }
    for (const name of [NAME, LISTED, PARTIAL, LOADS]) if (file(name).getExists()) file(name).delete()
})

spec({
    setupSpec() {
        // only a full administrator makes and ends a grant
        login("john.doe")
        removeRows()
        sys(() => {
            // a job of another name for the same service
            ec.entity.makeValue("moqui.service.job.ServiceJob").setAll({ jobName: JOB, serviceName: IMPORT, paused: "N" }).create()
            ec.entity.makeValue("moqui.service.job.ServiceJobParameter").setAll({ jobName: JOB, parameterName: "zipFilename", parameterValue: NAME }).create()
            for (const [entity, fields] of OTHER_ROWS) ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
        })
    },
    cleanupSpec() { login("john.doe"); removeRuns(); removeRows() },
})

feature("without a recent sign-in no way a person has uploads or imports a snapshot", {
    when() {
        // signed in, by no password
        ec.user.logoutUser()
        ec.user.internalLoginUser("john.doe")
        const before = runs(), databaseBefore = databaseJobs()
        // the terminal, which has no dialog: its form asks
        file(LISTED).putText(LISTED_TEXT)
        file(LOADS).putText('<entity-facade-xml><moqui.basic.StatusType statusTypeId="SPEC_SRA" description="Spec"/></entity-facade-xml>')
        const terminal = String(ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").renderMode("tui").render("Data/Snapshots", {}, null).output)
        ec.message.clearAll()
        const ways = {
            upload: upload(),
            page: post("Data/Snapshots/importSnapshot", { zipFilename: NAME }),
            pageWithKeysDropped: post("Data/Snapshots/importSnapshot", { zipFilename: NAME, wrapForeignKeys: "true" }),
            serviceRunner: post("Service/ServiceRun/run", { serviceName: IMPORT, zipFilename: NAME }),
            service: asUser(() => ec.service.sync().name(IMPORT).parameters({ zipFilename: NAME }).call()),
            wrapService: asUser(() => ec.service.sync().name(WRAP).parameters({ dropJobId: "none", restoreJobId: "none", loadKind: "snapshot", zipFilename: NAME }).call()),
            job: asUser(() => ec.service.job("ImportEntityDataSnapshot").parameters({ zipFilename: NAME }).run()),
            jobByAnotherName: asUser(() => ec.service.job(JOB).run()),
            // a script of theirs that turns authorization off, as `js` of the admin shell can
            serviceAuthzOff: asUser(() => sys(() => ec.service.sync().name(IMPORT).parameters({ zipFilename: LOADS }).call())),
            serviceCallAuthzOff: asUser(() => sys(() => ec.service.sync().name(IMPORT).disableAuthz().parameters({ zipFilename: LOADS }).call())),
            jobAuthzOff: asUser(() => sys(() => ec.service.job("ImportEntityDataSnapshot").parameters({ zipFilename: LOADS }).run())),
            wrapJobAuthzOff: asUser(() => sys(() => ec.service.job("DatabaseLoadWrap").parameters({ dropJobId: "none", restoreJobId: "none", loadKind: "snapshot", zipFilename: LOADS }).run())),
            wrapJob: asUser(() => ec.service.job("DatabaseLoadWrap").parameters({ dropJobId: "none", restoreJobId: "none", loadKind: "snapshot", zipFilename: NAME }).run()),
        }
        // queued for a worker: the user's call, with no session to have signed in
        const queued = asUser(() => ec.service.async().name(IMPORT).parameters({ zipFilename: LOADS }).callFuture().get(5000))
        return { ways, queued, loadedByAny: loaded(), terminal, stored: file().getExists(), made: runs() - before, planned: databaseJobs() - databaseBefore }
    },
    then({ ways, queued, loadedByAny, terminal, stored, made, planned }) {
        terminal.includes(LISTED) && terminal.includes("Your password") && terminal.includes("Authentication code")
        // the upload's dialog and each file's import say what a file can write
        terminal.split("Import only a file you trust").length > 2
        Object.keys(ways).filter((way) => !ways[way].told.includes(REFUSAL)).join() == ""
        // a browser's form asks and sends again on this
        ways.upload.reauth == "required" && ways.page.reauth == "required" && ways.pageWithKeysDropped.reauth == "required"
        ways.serviceRunner.reauth == "required"
        queued.told == "" && loadedByAny == 0
        stored == false
        made == 0
        planned == 0
    },
})

feature("with one, or with the password in the terminal's form, the upload is stored and the import starts", {
    when() {
        login("john.doe")
        const uploaded = upload()
        const stored = file().getExists() && file().getText()
        const direct = asUser(() => ec.service.sync().name(IMPORT).parameters({ zipFilename: LOADS }).call())
        const loadedByDirect = loaded()
        const kept = runs()
        const imported = post("Data/Snapshots/importSnapshot", { zipFilename: NAME })
        const byHand = asUser(() => ec.service.job(JOB).run())
        ec.user.logoutUser()
        ec.user.internalLoginUser("john.doe")
        const wrong = post("Data/Snapshots/importSnapshot", { zipFilename: NAME, password: "not-it" })
        const inForm = post("Data/Snapshots/importSnapshot", { zipFilename: NAME, password: "moqui" })
        // a data load through the same job is not an import of a snapshot
        ec.user.logoutUser()
        ec.user.internalLoginUser("john.doe")
        const data = asUser(() => ec.service.job("DatabaseLoadWrap").parameters({ dropJobId: "none", restoreJobId: "none", xmlText: "<entity-facade-xml/>" }).run())
        started = [imported.jobRunId, byHand.out, inForm.jobRunId, data.out]
        return { uploaded, stored, direct, loadedByDirect, imported, byHand, wrong, inForm, data, made: runs() - kept }
    },
    then({ uploaded, stored, direct, loadedByDirect, imported, byHand, wrong, inForm, data, made }) {
        uploaded.told.includes("Uploaded snapshot")
        stored == zipText
        direct.told == "" && loadedByDirect == 1
        imported.jobRunId != null
        byHand.out != null && byHand.told == ""
        wrong.jobRunId == null && wrong.told != ""
        inForm.jobRunId != null
        data.out != null && !data.told.includes(REFUSAL)
        made == 4
    },
})

feature("a snapshot is downloaded with a recent sign-in, a full one with ADMIN_BACKUP_DOWNLOAD too, and is not sent without", {
    when() {
        for (const name of [LISTED, PARTIAL]) file(name).putText(LISTED_TEXT)
        const page = (mode) => {
            const out = String(ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").renderMode(mode).render("Data/Snapshots", { lastStandalone: "-2" }, null).output)
            ec.message.clearAll()
            // the part of the page the listed snapshots' rows have
            return out.substring(Math.min(out.indexOf(LISTED), out.indexOf(PARTIAL)))
        }
        const signInByNoPassword = (username) => { ec.user.logoutUser(); ec.user.internalLoginUser(username) }
        signInByNoPassword("john.doe")
        const stale = download()
        const wrongPassword = download("post", { password: "not-it" })
        const inForm = download("post", { password: "moqui" })
        const asked = page("qvt")
        login("john.doe")
        const recent = download()
        const path = download("get", { filename: "../" + LISTED })
        const absent = download("get", { filename: "SpecSnapshotRecentAuthNone.zip" })
        // the permission is asked first: no password helps who has none
        signInByNoPassword("spec.sra")
        const without = download(), withoutInForm = download("post", { password: "moqui" })
        const partialStale = download("get", { filename: PARTIAL })
        const shown = page("html")
        // the terminal's form, with the password: the user's sign-in is recent then
        const partialInForm = download("post", { filename: PARTIAL, password: "moqui" })
        const partial = download("get", { filename: PARTIAL }), full = download()
        login("john.doe")
        return { stale, wrongPassword, inForm, asked, recent, path, absent, without, withoutInForm, partialStale, partialInForm, partial, full, shown }
    },
    then({ stale, wrongPassword, inForm, asked, recent, path, absent, without, withoutInForm, partialStale, partialInForm, partial, full, shown }) {
        stale.told.includes(REFUSAL) && stale.reauth == "required"
        !stale.sent && stale.saved == null
        // back at the page, which says why
        stale.to.endsWith("/Data/Snapshots")
        !wrongPassword.sent && wrongPassword.told.includes("not valid") && wrongPassword.to.endsWith("/Data/Snapshots")
        // the terminal's form answers with the file
        inForm.sent && inForm.told == "" && inForm.saved.includes(LISTED)
        recent.sent && recent.told == "" && recent.saved.includes(LISTED)
        !path.sent && !absent.sent
        without.told.includes("needs ADMIN_BACKUP_DOWNLOAD") && without.reauth == null
        !without.sent && without.saved == null
        !withoutInForm.sent && withoutInForm.told.includes("needs ADMIN_BACKUP_DOWNLOAD")
        // a partial one takes a recent sign-in and no permission
        !partialStale.sent && partialStale.reauth == "required" && partialStale.told.includes(REFUSAL)
        partialInForm.sent && partial.sent && partial.told == ""
        !full.sent && full.told.includes("needs ADMIN_BACKUP_DOWNLOAD")
        // a browser asks before it follows the link, and who may not download has none
        asked.includes("data-recent-auth") && asked.includes("downloadSnapshot?filename=" + LISTED)
        shown.includes(LISTED) && !shown.includes("downloadSnapshot?filename=" + LISTED)
        shown.includes("downloadSnapshot?filename=" + PARTIAL)
    },
})
