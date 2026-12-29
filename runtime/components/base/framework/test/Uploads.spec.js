// A file sent in parts (UploadServices, docs/data/Uploads.md): it goes on where it was, whatever parts come again or are cut
// otherwise, nobody sees anything of it before it is whole, and then the file is there in one step, on the database tree, a
// folder of the server and a git repository; its user alone reaches it; the right to write, the quota, the limits and the
// malware scan; a caller's own target; and what was left goes. The parts themselves are tested in
// crates/moqui-entity/src/resource/blob.rs, crates/moqui-core/src/resource/disk/tests.rs and crates/moqui-git/src/tests.rs.
// Run: ./moq test framework --spec Uploads
const F = "org.moqui.resource.FileServices."
const U = "org.moqui.resource.UploadServices."
const T = "org.moqui.uploadtest.UploadTestServices."
const PARTS = "resource-facade/upload-parts@"
const ROOT = "resource-facade/disk-root[specupload]@"
const EICAR = ["X5O!P%@AP[4\\PZX54(P^)7CC)7}$EICAR", "-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*"].join("")
const USERS = ["bob", "carol"].map(name => ({userId: "SPEC_UPLOAD_" + name.toUpperCase(), username: "spec.upload." + name}))
const STAFF = "SPEC_UPLOAD_STAFF"
const made = []

function invoke(name, parameters) {
    try {
        const result =
            ec.service
                .sync()
                .name(name)
                .parameters(parameters || {})
                .call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        return Object.assign({}, result, {error})
    } catch (e) {
        return {error: String(e.message || e)}
    } finally {
        ec.message.clearErrors()
    }
}
const as = name => ec.user.internalLoginUser("spec.upload." + name)
const drive = more => {
    const out = invoke(F + "create#Drive", {driveName: "Spec uploads", ...more})
    if (out.driveId) made.push(out.driveId)
    return {driveId: out.driveId, root: out.rootLocation}
}
const names = driveId =>
    invoke(F + "list#Folder", {driveId})
        .fileList.map(file => file.name)
        .join()
const start = (driveId, uploadId, text, more) =>
    invoke(U + "start#Upload", {uploadId, driveId, fileName: "film.txt", totalSize: text.length, ...more})
const part = (uploadId, text, from, to) =>
    invoke(U + "send#UploadPart", {uploadId, offset: from, part: Uint8Array.from(text.slice(from, to), c => c.charCodeAt(0))})
const finish = uploadId => invoke(U + "finish#Upload", {uploadId})
const state = uploadId => invoke(U + "get#Upload", {uploadId})
const whole = (driveId, uploadId, text, more) => {
    start(driveId, uploadId, text, more)
    part(uploadId, text, 0, text.length)
    return finish(uploadId)
}
const chunks = () => Number(ec.entity.find("moqui.resource.ContentBlobChunk").count())
// over the 64 KB that a row of the database tree has itself, in 4 MB chunks of the store and of none of their sizes
const TEXT = Array.from({length: 12000}, (_, n) => `line ${n}\n`).join("")
let drives

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const user of USERS)
            ec.entity
                .makeValue("moqui.security.UserAccount")
                .setAll({...user, userFullName: user.username})
                .create()
        // staff are in a group: an account in none is from outside, and has no drive (OutsideDrives.spec.js)
        ec.entity.makeValue("moqui.security.UserGroup").setAll({userGroupId: STAFF, description: STAFF}).create()
        for (const {userId} of USERS)
            ec.entity.makeValue("moqui.security.UserGroupMember").setAll({userGroupId: STAFF, userId, fromDate: 0}).create()
        ec.resource.getLocationReference("runtime://tmp/spec-upload/keep.txt").putText("the root")
        setConf(ROOT + "path", ec.factory.getRuntimePath() + "/tmp/spec-upload")
        setConf(ROOT + "read-only", "false")
        setConf(PARTS + "min-part-bytes", "1000")
        as("bob")
        drives = {
            tree: drive({}),
            disk: drive({storage: "disk", rootLocation: "disk://specupload/drive"}),
            git: drive({storage: "gitDb"})
        }
    },
    setup() {
        as("bob")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const {userId} of USERS) ec.entity.find("moqui.resource.ResourceUpload").condition("userId", userId).deleteAll()
        ec.entity.find("moqui.resource.ResourceUploadLock").deleteAll()
        ec.resource.makeChangeSet("runtime://tmp").delete("spec-upload").commit(null)
        ec.resource.makeChangeSet("dbresource://").delete(drives.tree.root.replace("dbresource://", "")).commit(null)
        for (const name of ["ResourceRecent", "ResourceDriveMember", "ResourceDrive"])
            for (const driveId of made)
                ec.entity
                    .find("moqui.resource." + name)
                    .condition("driveId", driveId)
                    .deleteAll()
        for (const name of ["UserGroupMember", "UserGroup"])
            ec.entity.find("moqui.security." + name).condition("userGroupId", STAFF).deleteAll()
        for (const {userId} of USERS) ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
    }
})

feature("a file goes on where it was, whatever comes twice, and is there in one step on each storage", {
    when() {
        const out = {}
        for (const [storage, {driveId, root}] of Object.entries(drives)) {
            const began = start(driveId, "film", TEXT, {relativePath: "new/film.txt", modifiedDate: 1700000000000})
            const first = part("film", TEXT, 0, 50001)
            const again = part("film", TEXT, 0, 50001)
            const gap = part("film", TEXT, 60000, 70000)
            const small = part("film", TEXT, 50001, 50010)
            // another page, which cuts the parts otherwise
            const resumed = start(driveId, "film", TEXT, {relativePath: "new/film.txt", modifiedDate: 1700000000000})
            const early = finish("film")
            const over = part("film", TEXT, 40000, 100000)
            const past = part("film", TEXT + "more", 100000, TEXT.length + 4)
            const last = part("film", TEXT, 100000, TEXT.length)
            const unseen = names(driveId)
            const held = chunks()
            const done = finish("film")
            const twice = finish("film")
            out[storage] = {
                began,
                first,
                again,
                gap,
                small,
                resumed,
                early,
                over,
                past,
                last,
                unseen,
                done,
                twice,
                state: state("film"),
                copied: chunks() - held,
                same: ec.resource.getLocationReference(`${root}/new/film.txt`).getText() === TEXT,
                seen: names(driveId),
                recent: ec.entity.find("moqui.resource.ResourceRecent").condition({driveId, path: "new/film.txt"}).count()
            }
        }
        out.drafts = ec.resource
            .getLocationReference("runtime://tmp/spec-upload/drive")
            .getDirectoryEntries()
            .map(entry => entry.getFileName())
            .join()
        return out
    },
    then(out) {
        ;["tree", "disk", "git"].every(storage => {
            const {
                began,
                first,
                again,
                gap,
                small,
                resumed,
                early,
                over,
                past,
                last,
                unseen,
                done,
                twice,
                state,
                same,
                seen,
                recent
            } = out[storage]
            assert(
                began.error == "" &&
                    began.status == "open" &&
                    began.receivedSize == 0 &&
                    began.partBytes == 8388608 &&
                    began.expireHours == 72,
                `${storage} began ${JSON.stringify(began)}`
            )
            assert(first.accepted && first.receivedSize == 50001 && !first.isWhole, `${storage} first ${JSON.stringify(first)}`)
            assert(again.accepted && again.receivedSize == 50001 && again.error == "", `${storage} again`)
            assert(!gap.accepted && gap.receivedSize == 50001 && gap.error == "", `${storage} gap`)
            assert(small.error.includes("smaller than a part may be"), `${storage} small`)
            assert(resumed.receivedSize == 50001 && resumed.status == "open", `${storage} resumed`)
            assert(early.error.includes("has not arrived whole"), `${storage} early`)
            assert(over.accepted && over.receivedSize == 100000, `${storage} over`)
            assert(past.error.includes("past the size"), `${storage} past`)
            assert(last.isWhole && unseen == "", `${storage} last, unseen ${unseen}`)
            assert(
                done.error == "" &&
                    done.status == "finished" &&
                    done.result.path == "new/film.txt" &&
                    done.result.outcome == "created",
                `${storage} done ${JSON.stringify(done)}`
            )
            assert(
                JSON.stringify(twice.result) == JSON.stringify(done.result) &&
                    JSON.stringify(state.result) == JSON.stringify(done.result),
                `${storage} twice`
            )
            assert(same && seen == "new" && recent == 1, `${storage} there ${seen}`)
            return true
        })
        // the parts are the file's content on the database tree, and go where a repository has its own small object
        out.tree.copied == 0 && out.disk.copied == 0 && out.git.copied == -1
        out.drafts == "new"
    }
})

feature("a user reaches only their own upload, and the right to write is asked at the start and at the end", {
    when() {
        const {driveId} = drives.tree
        const carol = USERS[1].userId
        const share = {driveId, userId: carol, permissionEnumId: "RdpEdit"}
        start(driveId, "mine", TEXT)
        as("carol")
        const stranger = start(driveId, "hers", TEXT)
        const other = {
            state: state("mine"),
            part: part("mine", TEXT, 0, 5000),
            finish: finish("mine"),
            cancel: invoke(U + "cancel#Upload", {uploadId: "mine"})
        }
        as("bob")
        const kept = state("mine")
        invoke(F + "add#DriveMember", share)
        as("carol")
        const member = start(driveId, "hers", TEXT, {fileName: "hers.txt"})
        part("hers", TEXT, 0, TEXT.length)
        as("bob")
        invoke(F + "remove#DriveMember", share)
        as("carol")
        const taken = finish("hers")
        const there = state("hers")
        const cancelled = invoke(U + "cancel#Upload", {uploadId: "hers"})
        const gone = state("hers")
        as("bob")
        const out = {stranger, other, kept, member, taken, there, cancelled, gone, names: names(driveId)}
        out.paths = [
            ["../film.txt", ""],
            ["film.txt", ".trash"],
            ["film.txt", "a/../../b"],
            ["", ""]
        ].map(([relativePath, path]) => start(driveId, "path", TEXT, {relativePath: relativePath || "/", path}).error)
        out.name = start(driveId, "a/b", TEXT).error
        out.another = start(driveId, "mine", TEXT + "x").error
        invoke(U + "cancel#Upload", {uploadId: "mine"})
        return out
    },
    then({stranger, other, kept, member, taken, there, cancelled, gone, names, paths, name, another}) {
        stranger.error == "Folder not found"
        other.state.found == false && other.part.found == false && other.finish.found == false && other.cancel.error == ""
        kept.found && kept.status == "open" && kept.receivedSize == 0
        member.error == "" && taken.error == "Folder not found" && taken.status == "open" && there.receivedSize == there.totalSize
        cancelled.error == "" && gone.found == false && names == "new"
        paths[0].includes("no name") &&
            paths[1] == "Folder not found" &&
            paths[2] == "Folder not found" &&
            paths[3].includes("no name")
        name.includes("up to 64 letters") && another == "This upload is of another file"
    }
})

feature("a name that is there is replaced, kept beside or skipped, and an empty file is one", {
    when() {
        const {driveId, root} = drives.disk
        const overwrites = content =>
            ec.resource.makeChangeSet(root).write("a.txt", content, {isNew: true}).commit(null).applied.length
        const text = ec.resource.getLocationReference(root + "/a.txt")
        const more = conflictPolicy => ({fileName: "a.txt", conflictPolicy})
        const first = whole(driveId, "a", "x".repeat(2000), more("replace"))
        const both = whole(driveId, "a", "y".repeat(2000), more("keepBoth"))
        const skipped = start(driveId, "a", "z", more("skip"))
        const replaced = whole(driveId, "a", "w".repeat(3000), more("replace"))
        start(driveId, "empty", "", {fileName: "empty.txt"})
        const empty = finish("empty")
        const written = [overwrites("new text"), overwrites(Uint8Array.from([1, 2]))]
        return {
            written,
            first,
            both,
            skipped,
            replaced,
            empty,
            now: text.getText().slice(0, 2),
            names: names(driveId),
            size: ec.resource.getLastChange(root + "/empty.txt").size
        }
    },
    then({written, first, both, skipped, replaced, empty, now, names, size}) {
        written == [0, 0]
        first.result.outcome == "created" && both.result.outcome == "renamed" && both.result.name == "a (2).txt"
        skipped.status == "finished" &&
            skipped.result.outcome == "skipped" &&
            replaced.result.outcome == "replaced" &&
            now == "ww"
        empty.error == "" && empty.result.outcome == "created" && size == 0
        names == "new,a (2).txt,a.txt,empty.txt"
    }
})

feature("the quota, the largest file and what a user may leave unfinished hold at the start, and the quota at the end", {
    when() {
        const {driveId} = drive({quotaBytes: 5000})
        const text = "q".repeat(4000)
        const quota = start(driveId, "q1", "q".repeat(5001))
        start(driveId, "q2", text, {fileName: "a.txt"})
        start(driveId, "q3", text, {fileName: "b.txt"})
        part("q2", text, 0, 4000)
        part("q3", text, 0, 4000)
        const first = finish("q2")
        const full = finish("q3")
        const kept = state("q3")
        const large = withConf(PARTS + "max-bytes", "3000", () => start(driveId, "q4", text))
        const count = withConf(PARTS + "max-open", "1", () => start(driveId, "q5", "q"))
        const sizes = withConf(PARTS + "max-open-bytes", "4500", () =>
            start(driveId, "q5", "q".repeat(501), {conflictPolicy: "replace"})
        )
        // what is put in its place is not waiting any more
        ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).one().set("quotaBytes", 10000).update()
        const later = finish("q3")
        return {quota, first, full, kept, large, count, sizes, later}
    },
    then({quota, first, full, kept, large, count, sizes, later}) {
        quota.error.includes("would pass the quota") && first.error == ""
        full.error.includes("would pass the quota") &&
            kept.status == "open" &&
            kept.receivedSize == 4000 &&
            later.status == "finished"
        large.error.includes("the largest that can be uploaded")
        count.error.includes("At most 1 uploads") && sizes.error.includes("Your unfinished uploads may have")
    }
})

feature("what the malware scan finds, and a file that is not the one that was said, are refused for good; no answer is not", {
    when() {
        const {driveId} = drives.tree
        const scanner = ec.factory.getTool("MalwareScanner")
        const bad = EICAR
        const out = withConf("resource-facade/malware-scan@address", scanner.start(), () => {
            const found = whole(driveId, "bad", bad, {fileName: "bad.txt"})
            const again = finish("bad")
            const good = whole(driveId, "good", "good", {fileName: "good.txt"})
            const large = withConf("resource-facade/malware-scan@max-bytes", "1048576", () =>
                start(driveId, "large", "x", {totalSize: 1048577})
            )
            scanner.stop()
            const down = whole(driveId, "down", "down", {fileName: "down.txt"})
            return {found, again, good, large, down, waits: state("down")}
        })
        out.later = finish("down")
        const said = ec.resource.digestText("other")
        out.hash = whole(driveId, "hash", "this", {fileName: "hash.txt", contentHash: said})
        out.anew = whole(driveId, "hash", "other", {fileName: "hash.txt", contentHash: said})
        out.parts = Number(
            ec.entity
                .find("moqui.resource.ResourceUpload")
                .condition("status", "refused")
                .condition("storageKey", "is-not-null", null)
                .count()
        )
        out.names = names(driveId)
        return out
    },
    then({found, again, good, large, down, waits, later, hash, anew, parts, names}) {
        found.status == "refused" && found.message.includes("the check for malware found something in it") && found.error == ""
        again.status == "refused" && again.message == found.message && parts == 0
        good.status == "finished" && large.error.includes("the largest that is checked for malware")
        down.status == "open" && down.error.includes("Try again later") && waits.receivedSize == 4 && later.status == "finished"
        hash.status == "refused" && hash.message.includes("did not arrive as it was sent") && anew.status == "finished"
        names == "new,down.txt,good.txt,hash.txt"
    }
})

feature("a caller of its own says where the file goes, asks at both ends, and is told once it is there", {
    when() {
        const target = {driveId: drives.tree.driveId, failsOnce: true}
        const mine = {
            driveId: null,
            targetServiceName: T + "target#Shelf",
            writtenServiceName: T + "written#Shelf",
            modifiedDate: 1700000000000
        }
        as("carol")
        const closed = start(null, "shelf", "book", {...mine, target: {...target, closed: true}})
        start(null, "shelf", "book", {...mine, target})
        part("shelf", "book", 0, 4)
        const failed = finish("shelf")
        const there = ec.resource.getLocationReference(drives.tree.root + "/shelf/as film.txt").getText()
        const done = finish("shelf")
        return {closed, failed, there, done, digest: ec.resource.digestText("book")}
    },
    then({closed, failed, there, done, digest}) {
        closed.error == "The shelf is closed"
        failed.error == "The shelf is not ready" && failed.status == "open" && there == "book"
        done.status == "finished" && done.result.path == "shelf/as film.txt" && done.result.outcome == "created"
        done.result.more.told == 2 && done.result.more.contentHash == digest && done.result.more.modified == 1700000000000
    }
})

feature(
    "files sent together are one commit on a drive kept in git, without one that is refused or is not there yet, and go in place as they come elsewhere",
    {
        when() {
            const {driveId, root} = drives.git
            const more = {uploadGroupId: "g1", versionNote: "The trip"}
            const send = (name, others) =>
                whole(driveId, "g-" + name, name, {fileName: name + ".txt", relativePath: `Trip/${name}.txt`, ...more, ...others})
            const group = () => invoke(U + "finish#UploadGroup", {uploadGroupId: "g1"})
            const mine = {driveId: null, targetServiceName: T + "target#Shelf", writtenServiceName: T + "written#Shelf"}
            ec.cache.getCache("spec.upload").clear()
            const waits = send("a")
            send("b")
            const refused = send("c", {contentHash: ec.resource.digestText("other")})
            const shelf = send("d", {...mine, target: {driveId}})
            const closing = send("e", {...mine, target: {driveId, closesAtEnd: true}})
            start(driveId, "g-late", TEXT, {fileName: "late.txt", relativePath: "Trip/late.txt", ...more})
            part("g-late", TEXT, 0, 5000)
            // as a picture whose metadata is taken out is kept
            invoke(U + "replace#UploadParts", {uploadId: "g-b", content: "b without"})
            const before = names(driveId)
            const versions = () => Array.from(ec.resource.getChangeLog(root, 50)).length
            const had = versions()
            ec.cache.getCache("spec.upload").put("closed", true)
            const done = group()
            const now = versions()
            const again = group()
            as("carol")
            const other = invoke(U + "finish#UploadGroup", {uploadGroupId: "g1"})
            as("bob")
            ec.cache.getCache("spec.upload").put("closed", false)
            // the one that was kept out, and the one that comes later
            const retried = finish("g-e")
            part("g-late", TEXT, 5000, TEXT.length)
            const late = finish("g-late")
            const last = group()
            const text = name => ec.resource.getLocationReference(`${root}/${name}`).getText()
            return {
                waits,
                refused,
                shelf,
                closing,
                before,
                done,
                again,
                other,
                retried,
                late,
                last,
                commits: now - had,
                after: versions() - now,
                texts: [text("Trip/a.txt"), text("Trip/b.txt"), text("shelf/as d.txt")],
                note: ec.resource.getLocationReference(root + "/Trip/a.txt").getCurrentVersion().note,
                elsewhere: ["tree", "disk"].map(
                    storage =>
                        whole(drives[storage].driveId, "g-" + storage, "x", {fileName: "together.txt", uploadGroupId: "g2"})
                            .status
                )
            }
        },
        then({
            waits,
            refused,
            shelf,
            closing,
            before,
            done,
            again,
            other,
            retried,
            late,
            last,
            commits,
            after,
            texts,
            note,
            elsewhere
        }) {
            const of = (answer, name) => answer.itemList.find(item => item.uploadId === "g-" + name)
            waits.status == "waiting" &&
                waits.error == "" &&
                shelf.status == "waiting" &&
                closing.status == "waiting" &&
                refused.status == "refused"
            before == "new"
            done.error == "" && done.status == "finished" && !done.isMore && done.waitingCount == 0
            of(done, "a").status == "finished" && of(done, "a").result.versionName == of(done, "b").result.versionName
            of(done, "c").status == "refused" && of(done, "late").status == "open" && of(done, "late").receivedSize == 5000
            of(done, "e").status == "open" && of(done, "e").message == "The shelf is closed"
            of(done, "d").result.path == "shelf/as d.txt" && of(done, "d").result.more.told == 1
            // one for the folder, one for the shelf, which is a place of its own
            commits == 2 && note == "The trip"
            texts == ["a", "b without", "d"]
            JSON.stringify(of(again, "a")) == JSON.stringify(of(done, "a")) && other.itemList.length == 0
            retried.status == "waiting" &&
                late.status == "waiting" &&
                of(last, "e").status == "finished" &&
                of(last, "late").status == "finished" &&
                after == 2
            elsewhere == ["finished", "finished"]
        }
    }
)

feature(
    "a group is held to the quota together, is more commits past group-files, and is finished for its user once it is quiet",
    {
        when() {
            const {driveId} = drive({storage: "gitDb", quotaBytes: 10})
            const send = (id, uploadGroupId) => whole(driveId, id, "four", {fileName: id + ".txt", uploadGroupId})
            for (const id of ["q-a", "q-b", "q-c"]) send(id, "gq")
            const quota = invoke(U + "finish#UploadGroup", {uploadGroupId: "gq"}).itemList.map(item => item.status)
            const why = state("q-c").message
            ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).one().set("quotaBytes", null).update()
            for (const id of ["m-a", "m-b", "m-c"]) send(id, "gm")
            const [first, second] = withConf(PARTS + "group-files", "2", () =>
                [1, 2].map(() => invoke(U + "finish#UploadGroup", {uploadGroupId: "gm"}))
            )
            for (const id of ["i-a", "i-b"]) send(id, "gi")
            const young = invoke(U + "clean#Uploads").groupCount
            for (const row of ec.entity.find("moqui.resource.ResourceUpload").condition("uploadGroupId", "gi").list())
                row.set("lastPartDate", Date.now() - 31 * 60000).update()
            ec.user.internalLoginUser("john.doe")
            const job = invoke(U + "clean#Uploads")
            const after = ec.user.username
            as("bob")
            return {quota, why, first, second, young, job, after, quiet: ["i-a", "i-b"].map(id => state(id).status)}
        },
        then({quota, why, first, second, young, job, after, quiet}) {
            quota == ["finished", "finished", "open"] && why.includes("would pass the quota")
            first.isMore && first.waitingCount == 1 && !second.isMore && second.itemList.every(item => item.status === "finished")
            young == 0 && job.groupCount == 1 && job.error == "" && after == "john.doe" && quiet == ["finished", "finished"]
        }
    }
)

feature("replace is for what was there at the start: what came or was changed since is kept beside the file", {
    when() {
        const out = {}
        for (const [storage, {driveId, root}] of Object.entries(drives)) {
            const ref = name => ec.resource.getLocationReference(`${root}/since/${name}`)
            const begin = (name, more) =>
                start(driveId, "s-" + name, "uploaded", {
                    fileName: name,
                    relativePath: "since/" + name,
                    conflictPolicy: "replace",
                    ...more
                })
            const end = name => {
                part("s-" + name, "uploaded", 0, 8)
                const {result} = finish("s-" + name)
                return `${result.outcome} ${result.name}: ${ref(name).getText()}`
            }
            const names = ["same.txt", "changed.txt", "asked.txt", "came.txt"]
            for (const name of names.slice(0, 3)) ref(name).putText("was there")
            for (const name of names) begin(name)
            for (const name of names.slice(1)) ref(name).putText("newer work of another")
            // a client that goes on by itself says nothing new, and a person who is asked again does
            begin("changed.txt", {isContinued: true})
            begin("asked.txt")
            out[storage] = names.map(end)
        }
        return out
    },
    then(out) {
        const expected = [
            "replaced same.txt: uploaded",
            "renamed changed (2).txt: newer work of another",
            "replaced asked.txt: uploaded",
            "renamed came (2).txt: newer work of another"
        ]
        out.tree == expected && out.disk == expected && out.git == expected
    }
})

feature("starts and finishes at once keep the limits and the quota, and equal starts are one upload", {
    when() {
        const {driveId} = drive({quotaBytes: 5000})
        const text = "p".repeat(4000)
        const ids = [0, 1, 2, 3]
        for (const id of ids) {
            start(driveId, "p-" + id, text, {fileName: id + ".txt"})
            part("p-" + id, text, 0, 4000)
        }
        const atOnce = (args, work) => parallel(4, work, {username: "spec.upload.bob", U, driveId, ...args}, {transaction: false})
        const ended = atOnce({}, (number, {username, U}) => {
            ec.user.internalLoginUser(username)
            ec.artifactExecution.disableAuthz()
            const {status} =
                ec.service
                    .sync()
                    .name(U + "finish#Upload")
                    .parameters({uploadId: "p-" + number})
                    .call() || {}
            ec.message.clearErrors()
            return status
        })
        const used = Number(invoke(F + "get#DriveUsage", {driveId}).usageList[0].usedBytes)
        for (const id of ids) invoke(U + "cancel#Upload", {uploadId: "p-" + id})
        const open = () =>
            Number(ec.entity.find("moqui.resource.ResourceUpload").condition({userId: USERS[0].userId, status: "open"}).count())
        const before = open()
        const begin = (number, {username, U, driveId, same}) => {
            ec.user.internalLoginUser(username)
            ec.artifactExecution.disableAuthz()
            const uploadId = same ? "same" : "n-" + number
            const out = ec.service
                .sync()
                .name(U + "start#Upload")
                .parameters({uploadId, driveId, fileName: uploadId, totalSize: 1})
                .call()
            const error = ec.message.hasError() ? ec.message.errorsString : ""
            ec.message.clearErrors()
            return error || out.status
        }
        const equal = atOnce({same: true}, begin)
        const limited = withConf(PARTS + "max-open", String(before + 3), () => atOnce({same: false}, begin))
        return {ended, used, equal, limited, more: open() - before}
    },
    then({ended, used, equal, limited, more}) {
        ended.slice().sort().join() == "finished,open,open,open" && used == 4000
        equal.join() == "open,open,open,open"
        limited.filter(text => text === "open").length == 2
        limited.filter(text => text.includes("uploads can be unfinished")).length == 2 && more == 3
    }
})

feature(
    "another content of the same size is another upload, and a cancel is too late for a file that is there, whose service is told",
    {
        when() {
            const {driveId, root} = drives.tree
            const hash = text => ec.resource.digestText(text)
            const begin = more => start(driveId, "other", "12345678", {fileName: "other.txt", ...more}).error
            const said = {contentHash: hash("12345678"), modifiedDate: 1700000000000}
            const contents = [
                said,
                said,
                {...said, contentHash: hash("87654321")},
                {...said, modifiedDate: 1700000001000},
                {}
            ].map(begin)
            invoke(U + "cancel#Upload", {uploadId: "other"})
            ec.cache.getCache("spec.upload").clear()
            const shelf = {
                targetServiceName: T + "target#Shelf",
                writtenServiceName: T + "written#Shelf",
                target: {driveId, failsOnce: true}
            }
            whole(null, "told", "book", {fileName: "told.txt", ...shelf})
            const before = state("told").status
            const cancelled = invoke(U + "cancel#Upload", {uploadId: "told"})
            const there = ec.resource.getLocationReference(root + "/shelf/as told.txt").getText()
            // a request whose time ran out, and whose upload another has
            const late = invoke(U + "place#Uploads", {
                itemList: [{uploadId: "told", content: "late"}],
                place: {driveId},
                claimKey: "gone"
            }).error
            return {contents, before, cancelled, after: state("told"), there, late}
        },
        then({contents, before, cancelled, after, there, late}) {
            late.includes("Another request has upload told")
            contents[0] == "" && contents[1] == "" && contents[4] == ""
            contents[2] == "This upload is of another file" && contents[3] == "This upload is of another file"
            before == "open" && cancelled.status == "finished" && cancelled.error == "" && there == "book"
            after.status == "finished" && after.result.more.told == 2
        }
    }
)

feature("an upload with no part for expire-hours goes with its parts", {
    when() {
        for (const [storage, {driveId}] of Object.entries(drives)) {
            start(driveId, "old-" + storage, TEXT, {fileName: "old.txt"})
            part("old-" + storage, TEXT, 0, 5000)
        }
        start(drives.tree.driveId, "young", TEXT, {fileName: "young.txt"})
        const before = chunks()
        for (const row of ec.entity.find("moqui.resource.ResourceUpload").condition("uploadId", "like", "old-%").list())
            row.set("lastPartDate", Date.now() - 73 * 3600000).update()
        const cleaned = invoke(U + "clean#Uploads")
        return {
            cleaned,
            chunks: before - chunks(),
            old: Object.keys(drives).map(storage => state("old-" + storage).found),
            young: state("young").found,
            files: ec.resource.getUnlisted("disk://specupload/drive", 10).length,
            drafts: ec.resource
                .getLocationReference("runtime://tmp/spec-upload/drive")
                .getDirectoryEntries()
                .map(entry => entry.getFileName())
                .filter(name => name.startsWith("."))
                .join()
        }
    },
    then({cleaned, chunks, old, young, files, drafts}) {
        cleaned.error == "" && cleaned.removedCount == 3 && chunks == 2
        old.every(found => found == false) && young == true && files == 0 && drafts == ""
    }
})
