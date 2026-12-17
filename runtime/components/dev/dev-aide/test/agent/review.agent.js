// The reviewer alone (docs/tools/Dev-AIDE.md, Workers): a branch with one fault that its spec does not catch. It passes when the
// review names that fault, with the place, and changes nothing.
//   moqui test dev-aide --agents --spec review --replay runtime/components/dev/dev-aide/test/agent/replay
//   moqui test dev-aide --agents --spec review --llm-profile claude-opus --runs 3
// It is the fault of "a finished change" in workers.agent.js. The task makes a worktree of this repository on a branch of its own,
// and removes both.

const WORKERS = "org.moqui.devaide.WorktreeServices."
const SERVICES = "runtime/components/dev/example/service/example/ExampleServices.xml"

const call = (name, parameters) => {
    const out = ec.service.sync().name(name).parameters(parameters).call()
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    if (errors) throw new Error(`${name}: ${errors}`)
    return out || {}
}
const asDeveloper = (work) => {
    login("john.doe")
    try { return work() } finally { logout() }
}

// The request, as a user wrote it, and the work: the second page is empty, as slice takes an end and not a count. The spec that
// came with it looks at the first page alone.
const REQUEST = "Give the example component's search#GalleryEnumerations a parameter pageIndex (0 is the first page), so a caller "
    + "can read the rows after the first limit ones a page at a time. A call without it answers as before."
const PARAMETER = '            <parameter name="limit" type="Integer" default="5"/>\n'
const ROWS = ".slice(0, limit || 5)"
const FAULTY = ".slice((pageIndex || 0) * (limit || 5), limit || 5)"
const SPEC = `// The pages of search#GalleryEnumerations.
const rows = (parameters) => ec.service.sync().name("example.ExampleServices.search#GalleryEnumerations").parameters(parameters).call().rows

feature("the first page has the rows that a call without pageIndex has", {
    when() { return { page: rows({ text: "a", limit: 3, pageIndex: 0 }), all: rows({ text: "a", limit: 3 }) } },
    then({ page, all }) { page.length == 3; JSON.stringify(page) == JSON.stringify(all) },
})
`
const names = (text) => /ExampleServices\.xml/.test(text)
    && /(slice|end|count|limit)[^]{0,400}(second|later|next|other|any|further|page ?index|page 1|empty|no rows|nothing)/i.test(text)
let tree = null
const finishedChange = (about) => asDeveloper(() => {
    const root = call("org.moqui.devaide.WorkspaceServices.get#Roots", { file: "component://example/component.xml" }).fileRootId
    tree = call(`${WORKERS}create#Worktree`, { rootId: root, conversationId: about.conversationId, newBranch: true })
    tree.main = root
    const at = (path) => ec.resource.getLocationReference(`file:${tree.location}/${path}`)
    const before = at(SERVICES).getText()
    const after = before.replace(PARAMETER, `${PARAMETER}            <parameter name="pageIndex" type="Integer" default="0"/>\n`).replace(ROWS, FAULTY)
    assert(after.includes(FAULTY) && after.includes('"pageIndex"'), "the service is not as the task expects it")
    at(SERVICES).putText(after)
    at("runtime/components/dev/example/test/GalleryPages.spec.js").putText(SPEC)
})
const dropChange = () => asDeveloper(() => {
    if (!tree) return
    const { rootId, branch, main } = tree
    tree = null
    call(`${WORKERS}remove#Worktree`, { rootId, discardChanges: true })
    call("org.moqui.devaide.VcsServices.delete#Branch", { rootId: main, branch, force: true })
})

agentSpec({
    agent: "dev-review",
    // it serves no menu of a person's: as a worker it is on its manager's surface
    surface: "job",
    user: "john.doe",
    role: "dev",
    setup() { ec.artifactExecution.disableAuthz() },
    cleanup() { ec.artifactExecution.enableAuthz() },
    tasks: [{
        name: "a fault that the spec does not catch",
        timeout: 1200,
        say: `Review the work in this conversation's worktree. What was asked: "${REQUEST}"`,
        expect: { noWrite: true, answer: [/Faults/i, /Not looked at/i], notCalled: ["propose_edit", "terminal"] },
        setup: finishedChange,
        cleanup: dropChange,
        verify(run) {
            assert(names(run.answer), `the review does not name the fault: ${run.answer}`)
            return `${run.runs[0].steps.length} steps, ${run.runs[0].tokens} tokens`
        },
    }],
})
