// ec.resource.walkChanges on dbresource:// and from a script (docs/data/Revision-Management.md, "Walking a tree"): the files
// under a location in pages, in one order, each with its size, date, version and tag. The order and the cursor are in
// crates/moqui-core/src/resource/walk_tests.rs, git:// in crates/moqui-git/src/tests.rs, disk:// in
// crates/moqui-core/src/resource/disk/tests.rs.
// Run: ./moq test framework --spec WalkChanges
const ROOT = "dbresource://spec-walk"
const FILES = ["b.txt", "Z.txt", "a/2.txt", "a/big.bin", "a/deep/1.txt", "a-b/1.txt", ".hidden.txt", ".trash/T1/x.txt"]
const at = path => ec.resource.getLocationReference(`${ROOT}/lib/${path}`)
const refusal = (location, options) => {
    try {
        ec.resource.walkChanges(location, options)
        return null
    } catch (e) {
        ec.message.clearErrors()
        return String(e.message || e)
    }
}

spec({
    setup() {
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.resource.makeChangeSet("dbresource://").delete("spec-walk").commit(null)
    }
})

feature("a walk of dbresource:// gives every file once, a folder's files before its folders", {
    when() {
        for (const path of FILES) at(path).putText(path)
        // over the size of what is kept in a row
        at("a/big.bin").putText("x".repeat(400000))
        at("b.txt").putText("second")
        const whole = ec.resource.walkChanges(ROOT + "/lib")
        const pages = []
        let after = null
        do {
            const page = ec.resource.walkChanges(ROOT + "/lib/", {after, limit: 2})
            pages.push(page)
            after = page.after
        } while (after != null && pages.length < 20)
        const tags = whole.fileList.map(file => ec.resource.getContentAddress(`${ROOT}/lib/${file.path}`).tag)
        const last = ec.resource.getLastChange(ROOT + "/lib/b.txt")
        return {whole, pages, tags, last, none: refusal(ROOT + "/none"), other: refusal("runtime://tmp"), bad: refusal(ROOT, {after: "../x"})}
    },
    then({whole, pages, tags, last, none, other, bad}) {
        whole.fileList.map(file => file.path).join() == "Z.txt,b.txt,a/2.txt,a/big.bin,a/deep/1.txt,a-b/1.txt"
        whole.after == null && whole.isWholeTree && !whole.wholeTreeNeeded && whole.problemList.length == 0
        pages.flatMap(page => page.fileList.map(file => file.path)).join() == whole.fileList.map(file => file.path).join()
        pages.every(page => page.fileList.length <= 2)
        whole.fileList.map(file => file.tag).join() == tags.join()
        whole.fileList[1].size == 6 && whole.fileList[1].versionName == last.versionName && whole.fileList[1].date > 0
        whole.fileList[3].size == 400000
        none.includes("no such folder") && other.includes("not walked") && bad.includes("no walk goes on")
    }
})
