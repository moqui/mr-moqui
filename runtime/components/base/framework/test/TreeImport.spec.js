// A directory tree copied into a drive (TreeImport.js): a directory of this server (FileServices.import#Directory), for a holder of
// DATABASE_ADMIN alone, and a zip sent as an upload with isArchive, which is unpacked where it goes and not kept. The walk of the
// directory and the unpacking are tested in crates/moqui-core (directory_tree_tests.rs, framework_gaps_tests.rs).
// Run: ./moq test framework --spec TreeImport
const F = "org.moqui.resource.FileServices."
const U = "org.moqui.resource.UploadServices."
const PLACE = "spec-import-place"
const ROOT = "resource-facade/disk-root[specimport]@"
const userId = "SPEC_IMPORT_USER"
const made = []

function invoke(name, parameters) {
    try {
        const result = ec.service.sync().name(name).parameters(parameters || {}).call() || {}
        return Object.assign({}, result, {error: ec.message.hasError() ? ec.message.getErrorsString() : ""})
    } catch (e) {
        return {error: String(e.message || e)}
    } finally {
        ec.message.clearErrors()
    }
}
const drive = more => {
    const out = invoke(F + "create#Drive", {driveName: "Spec import", ...more})
    made.push(out.driveId)
    return {driveId: out.driveId, root: out.rootLocation.replace(/\/+$/, "")}
}
const text = ({root}, path) => {
    const ref = ec.resource.getLocationReference(`${root}/${path}`)
    return ref.exists ? ref.getText() : null
}
const under = ({root}, path = "") => ec.resource.getChildChanges(path ? `${root}/${path}` : root).map(row => row.name).join()
/** A zip of texts by their paths, sent to a drive as the page sends one. */
const sendZip = (to, uploadId, files, more) => {
    const entries = Object.entries(files).map(([path, body], index) => {
        const location = `runtime://tmp/spec-import/${uploadId}/${index}.txt`
        ec.resource.getLocationReference(location).putText(body)
        return {path, location}
    })
    const zip = `runtime://tmp/spec-import/${uploadId}.zip`
    ec.resource.writeZip(zip, entries)
    return send(to, uploadId, ec.resource.getLocationReference(zip).openStream().readAllBytes(), more)
}
const send = ({driveId}, uploadId, bytes, more) => {
    const began = invoke(U + "start#Upload", {uploadId, driveId, fileName: "photos.zip", totalSize: bytes.length, isArchive: true, conflictPolicy: "skip", ...more})
    if (began.error) return began
    invoke(U + "send#UploadPart", {uploadId, offset: 0, part: bytes})
    return invoke(U + "finish#Upload", {uploadId})
}
const staged = () => {
    const ref = ec.resource.getLocationReference("runtime://tmp/drive-import")
    return ref.exists ? ref.getDirectoryEntries().length : 0
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue("moqui.security.UserAccount").setAll({userId, username: "spec.import", userFullName: "Spec Import"}).create()
        ec.entity.makeValue("moqui.security.UserGroup").setAll({userGroupId: userId, description: userId}).create()
        ec.entity.makeValue("moqui.security.UserGroupMember").setAll({userGroupId: userId, userId, fromDate: 0}).create()
        const files = {"one.txt": "one", "sub/two 50%.txt": "two", "sub/three.txt": "three", ".env": "KEY", "none/.keep": ""}
        for (const [path, body] of Object.entries(files)) ec.resource.getLocationReference(`runtime://${PLACE}/${path}`).putText(body)
        ec.resource.getLocationReference("runtime://tmp/spec-import/disk/keep.txt").putText("the root")
        setConf(ROOT + "path", ec.factory.getRuntimePath() + "/tmp/spec-import/disk")
        setConf(ROOT + "read-only", "false")
    },
    setup() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.resource.ResourceUpload").condition("uploadId", "like", "specimp-%").deleteAll()
        ec.entity.find("moqui.resource.ResourceUploadLock").deleteAll()
        for (const driveId of made) {
            const row = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).one()
            if (row.rootLocation.startsWith("dbresource://")) ec.resource.makeChangeSet("dbresource://").delete(row.rootLocation.replace("dbresource://", "")).commit(null)
            for (const name of ["ResourceRecent", "ResourceDriveMember", "ResourceDrive"])
                ec.entity.find("moqui.resource." + name).condition("driveId", driveId).deleteAll()
        }
        ec.resource.makeChangeSet("runtime://").delete(PLACE).delete("tmp/spec-import").commit(null)
        for (const name of ["UserGroupMember", "UserGroup"]) ec.entity.find("moqui.security." + name).condition("userGroupId", userId).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
    }
})

feature("a directory of the server is copied into a folder of a drive, by a holder of DATABASE_ADMIN who may write there", {
    when() {
        const directory = `${ec.factory.getRuntimePath()}/${PLACE}`
        const to = drive({memberList: [{userId, permissionEnumId: "RdpEdit"}]})
        const bring = more => invoke(F + "import#Directory", {driveId: to.driveId, path: "in", directory, ...more})
        const first = bring()
        const out = {first, two: text(to, `in/${PLACE}/sub/two 50%.txt`), names: under(to, `in/${PLACE}`),
            recent: Number(ec.entity.find("moqui.resource.ResourceRecent").condition("driveId", to.driveId).count())}
        ec.resource.getLocationReference(`${to.root}/in/${PLACE}/one.txt`).putText("changed here")
        out.again = bring().counts
        out.kept = text(to, `in/${PLACE}/one.txt`)
        out.replaced = bring({conflictPolicy: "replace"}).counts
        out.now = text(to, `in/${PLACE}/one.txt`)
        out.straight = [bring({ownFolder: false}).path, text(to, "in/one.txt")]
        out.missing = bring({directory: directory + "/none-such"}).error
        out.own = bring({directory: ec.factory.getRuntimePath() + "/conf"}).error
        out.noFolder = bring({path: "../in"}).error
        const small = drive({quotaFiles: 1})
        out.quota = [invoke(F + "import#Directory", {driveId: small.driveId, directory}).error, under(small)]
        // an editor of the drive with no such permission learns nothing of the disk
        ec.user.internalLoginUser("spec.import")
        out.others = [directory, directory + "/none-such"].map(directory => bring({directory}).error)
        return out
    },
    then({first, two, names, recent, again, kept, replaced, now, straight, missing, own, noFolder, quota, others}) {
        first.error == "" && first.path == "in/" + PLACE && two == "two"
        first.counts.created == 3 && first.counts.leftOut == 2 && first.noteList.some(note => note.startsWith(".env: "))
        names == "none,one.txt,sub" && recent == 0
        again.skipped == 3 && again.created == 0 && kept == "changed here"
        replaced.replaced == 3 && now == "one"
        straight.join() == "in,one"
        missing.includes("/none-such: ") && own.includes("is the server's own") && noFolder == "Folder not found"
        quota[0] != "" && quota[1] == ""
        others.every(error => error.includes("DATABASE_ADMIN")) == true
    }
})

feature("a zip is unpacked where it is sent and not kept, on each storage, as one version on git", {
    when() {
        const files = {"photos/a.txt": "a", "photos/trip/b.txt": "b", "photos/.hidden": "h", "__MACOSX/photos/._a.txt": "x", "photos/.DS_Store": "x"}
        const out = {}
        for (const [storage, to] of Object.entries({tree: drive({}), disk: drive({storage: "disk", rootLocation: "disk://specimport/drive"}), git: drive({storage: "gitDb"})})) {
            const before = storage === "git" ? ec.resource.getChangeLog(to.root + "/", 50).length : 0
            const done = sendZip(to, "specimp-" + storage, files, {relativePath: "photos/photos.zip", uploadGroupId: null})
            if (done.error || done.status !== "finished") throw new Error(JSON.stringify(done))
            out[storage] = {done, top: under(to), names: under(to, "photos"), b: text(to, "photos/trip/b.txt"),
                versions: storage === "git" ? ec.resource.getChangeLog(to.root + "/", 50).length - before : 1}
        }
        const to = drive({memberList: [{userId, permissionEnumId: "RdpView"}]})
        out.flat = sendZip(to, "specimp-flat", files)
        out.flatNames = under(to)
        out.broken = send(to, "specimp-broken", Uint8Array.from({length: 2000}, (_, n) => n % 251))
        const small = drive({quotaFiles: 1})
        out.full = sendZip(small, "specimp-full", files)
        out.fullNames = under(small)
        out.staged = staged()
        ec.user.internalLoginUser("spec.import")
        out.viewer = sendZip(to, "specimp-viewer", files).error
        return out
    },
    then({tree, disk, git, flat, flatNames, broken, full, fullNames, staged, viewer}) {
        [tree, disk, git].every(({done}) => done.status === "finished" && done.result.outcome === "unpacked" && done.result.path === "photos") == true
        [tree, disk, git].every(({top, b}) => top === "photos" && b === "b") == true
        tree.names == ".hidden,a.txt,trip" && git.names == ".hidden,a.txt,trip" && disk.names == "a.txt,trip"
        disk.done.result.unpacked.counts.leftOut == 1 && git.versions == 1
        flat.result.unpacked.counts.created == 3 && flatNames == "photos"
        broken.status == "refused" && broken.message.includes("cannot be unpacked")
        full.status == "open" && full.error != "" && fullNames == ""
        staged == 0
        viewer != ""
    }
})
