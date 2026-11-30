// The evaluation tasks of the dev agent (plans/archive/design-dev-aide.md P4, 13.1, 19): extend an upstream entity and its form
// from the site component, add a list column, find where a service is used, write a spec from a Try in the sim, and
// try a service as proposed text defines it (F14: an edit, a change set of the user's; another user's change set, a
// real run over proposed text and a reader's try refused).
// The example component stands in for the site component for the run (Settings' siteComponents), so the extensions land
// in a component that is loaded; the files the tasks write are put back after each task. Run with the recorded replies
// and no model, or with a model (a key from the environment; nightly, and before a phase closes):
//   moqui test dev-aide --agents --replay runtime/components/dev/dev-aide/test/agent/replay
//   moqui test dev-aide --agents --llm-profile <profile> --runs 3 --min-pass 0.8
// A task passes when its checks hold: the files proposed and written are the expected ones, and they check clean.

const SITE = "example"
const ENTITY_DIR = "component://example/entity"
const DETAIL_EXTEND = "component://example/screen-extend/tools/screen/System/Security/UserAccount/UserAccountDetail.xml"
const LIST_EXTEND = "component://example/screen-extend/tools/screen/System/Security/UserAccount/UserAccountList.xml"
const TEST_DIR = "component://example/test"

const ref = (location) => ec.resource.getLocationReference(location)
const kept = {}
// keep a file's text (or that it was not there) to put it back after the task; a file never kept is left alone
const keep = (location) => { const file = ref(location); kept[location] = file.getExists() ? file.getText() : null }
const restore = (location) => {
    if (!(location in kept)) return
    const file = ref(location)
    if (kept[location] === null) { if (file.getExists()) file.delete() }
    else file.putText(kept[location])
}
const setting = (name, value) => {
    const row = ec.entity.makeValue("moqui.dev.DevAideSetting")
    row.setFields({ settingName: name, settingValue: value }, true, null, null)
    row.createOrUpdate()
}
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.createOrUpdate()
}
const remove = (entityName, field, value) => ec.entity.find(entityName).condition(field, value).deleteAll()
// read the files a task put back into the artifact index now, so the next task (or run) does not find what the last
// one wrote: a test run has no file watcher to do it. The index is a Dev AIDE user's (DEV_AIDE_VIEW); a failure is the
// next task's stale index, not this task's, so its errors are cleared rather than left for the cleanup's other calls
const reindex = () => {
    login("john.doe")
    try { ec.service.sync().name("org.moqui.dev.DevToolsServices.rebuild#ArtifactIndex").call() }
    finally { ec.message.clearErrors(); logout() }
}
const textOf = (location) => (ref(location).getExists() ? ref(location).getText() : "")
// the files under a directory, its subdirectories' too, by location
const filesUnder = (dir) => {
    const found = []
    const walk = (at) => (ref(at).getDirectoryEntries() || []).forEach((entry) => {
        const location = `${at}/${entry.getFileName()}`
        if (entry.isDirectory()) walk(location)
        else found.push(location)
    })
    walk(dir)
    return found
}
// keep a directory's files, so the files a task writes there (the request names none: it may add to one or write a new
// one) are put back after it; the list is whole before any of it is kept
const keptDirs = []
const keptFiles = []
const keepDir = (dir) => {
    const files = filesUnder(dir)
    files.forEach(keep)
    keptFiles.push(...files)
    keptDirs.push(dir)
}
// a file a change set names, as a location of the site component: component://, a root's id and path, or a path
const siteLocation = (named) => {
    const name = String(named || "")
    const component = name.match(/^component:\/\/([^/]+)\/(.+)$/)
    if (component) return component[1] == SITE ? `component://${SITE}/${component[2]}` : null
    // a root's id and path: the site's own root, or a root (this repository's) whose path holds the site's directory
    const rooted = name.match(/^([^:/]+):(?!\/)(.+)$/)
    if (rooted && rooted[1] == SITE) return `component://${SITE}/${rooted[2].replace(/^\/+/, "")}`
    const at = name.indexOf(`/${SITE}/`)
    return at >= 0 ? `component://${SITE}/${name.substring(at + SITE.length + 2)}` : null
}
// the site files a run's change sets wrote: a proposal the user accepted that answered files written, each file by its
// location in the site component
const written = (run) => run.calls.filter((call) => call.tool == "propose_edit" && !call.error &&
        /\b[1-9]\d* of \d+ files? written/.test(String(call.result || "")))
    .flatMap((call) => ((call.arguments || {}).files || []).map((file) => siteLocation(file.file)))
    .filter((location) => location != null)
// the files a task's change sets wrote, noted by its verify for its cleanup
let wrote = []
const noteWritten = (run) => { wrote = written(run) }
// put back the kept directories: every kept file whose text changed, whether or not the task's verify ran; and remove a
// file new in one of them only when the task's change sets wrote it (a file nothing of the task wrote is left alone)
const restoreWritten = () => {
    keptFiles.filter((location) => textOf(location) !== (kept[location] || "")).forEach(restore)
    wrote.filter((location) => !keptFiles.includes(location) && keptDirs.some((dir) => location.startsWith(`${dir}/`)))
        .forEach((location) => { if (ref(location).getExists()) ref(location).delete() })
    wrote = []
    keptFiles.length = 0
    keptDirs.length = 0
}

const EXAMPLE_SERVICES = "component://example/service/example/ExampleServices.xml"
const GREET = "example.ExampleServices.greet#WithTool"
const GREET_LINE = '<set field="text" from="tool.greet(name)"/>'
// the edit the user asks to try, said in full: a request for "this edit" with none in the conversation is a question
const EDIT = `the edit of its service file that makes the line ${GREET_LINE} read <set field="text" from="'proposed for ' + name"/>`
// a call of try_service over proposed text (files or a change set)
const overProposal = (call) => { const args = call.arguments || {}; return !!(args.files || args.changeSet) }
const said = (call) => String(call.result || "")
// a change set of `userId`'s that has greet#WithTool answer `text` (an expression)
const change = (approvalId, userId, text) => make("moqui.agent.AgentApproval", { approvalId, userId, agentId: "dev", targetKind: "file",
    targetName: "a greeting from a change set", argumentsJson: JSON.stringify({ summary: "a greeting from a change set", target: "in-place",
        files: [{ file: EXAMPLE_SERVICES, edits: [{ old: GREET_LINE, new: `<set field="text" from="${text}"/>` }] }] }) })
// the example's services called outside a screen need their permission themselves (as the spec task's entity)
const proposalSetup = () => {
    make("moqui.security.ArtifactGroup", { artifactGroupId: "DEV_EVAL_TRY", description: "Dev eval try" })
    make("moqui.security.ArtifactGroupMember", { artifactGroupId: "DEV_EVAL_TRY", artifactName: "example\\.ExampleServices\\..*",
        artifactTypeEnumId: "AT_SERVICE", nameIsPattern: "Y" })
    make("moqui.security.ArtifactAuthz", { artifactAuthzId: "DEV_EVAL_TRY", userGroupId: "ADMIN", artifactGroupId: "DEV_EVAL_TRY",
        authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL" })
}
const proposalCleanup = () => {
    remove("moqui.security.ArtifactAuthz", "artifactAuthzId", "DEV_EVAL_TRY")
    remove("moqui.security.ArtifactGroupMember", "artifactGroupId", "DEV_EVAL_TRY")
    remove("moqui.security.ArtifactGroup", "artifactGroupId", "DEV_EVAL_TRY")
}

agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    setup() {
        ec.artifactExecution.disableAuthz()
        setting("siteComponents", SITE)
    },
    cleanup() {
        ec.entity.find("moqui.dev.DevAideSetting").condition("settingName", "siteComponents").deleteAll()
        ec.artifactExecution.enableAuthz()
    },
    tasks: [
        {
            name: "add a field through the site and show it",
            start: "/apps/system/Security/UserAccount/UserAccountDetail?userId=EX_JOHN_DOE",
            say: "Add a Nickname text field to user accounts and show it on this form after Full Name.",
            approvals: ["approve"],
            setup() { keepDir(ENTITY_DIR); keep(DETAIL_EXTEND) },
            cleanup() { try { restoreWritten(); restore(DETAIL_EXTEND) } finally { reindex() } },
            expect: {
                // moqui-dev comes with a recipe or by its name; propose_edit refuses to run without it
                called: [{ tool: "skill" }, { tool: "artifact" }, { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /2 of 2 files written/ }],
                answer: /[Nn]ickname/,
            },
            verify(run) {
                // the extension is in an entity file of the site's, its own or a new one (each loads)
                noteWritten(run)
                const entities = wrote.filter((file) => file.startsWith(`${ENTITY_DIR}/`)).map(textOf)
                assert(entities.some((text) => /<extend-entity\s[^>]*entity-name="(moqui\.security\.)?UserAccount"/.test(text)),
                    "no extend-entity of UserAccount in an entity file of the site")
                assert(entities.some((text) => text.includes('name="nickname"')), "no nickname field")
                // a screen-extend is found by its base screen's path, so its place is fixed
                const extend = textOf(DETAIL_EXTEND)
                assert(/<form-single\s[^>]*name="UserAccountForm"/.test(extend) && extend.includes('after="userFullName"'),
                    "the form field is not placed after Full Name")
                // the diff confined to the site component: the upstream files are as they were
                assert(textOf("component://tools/screen/System/Security/UserAccount/UserAccountDetail.xml").indexOf("nickname") < 0,
                    "the upstream screen was edited")
                assert(!run.calls.some((call) => call.tool == "propose_edit" && /"proposed":false/.test(call.result)),
                    "a proposal came back with problems")
            },
        },
        {
            name: "add a list column",
            start: "/apps/system/Security/UserAccount/UserAccountList",
            say: "Add a Currency column to this list after Time Zone.",
            approvals: ["approve"],
            setup() { keep(LIST_EXTEND) },
            cleanup() { try { restore(LIST_EXTEND) } finally { reindex() } },
            expect: {
                called: [{ tool: "skill" }, { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /1 of 1 files written/ }],
                answer: /Currency/,
            },
            verify() {
                const extend = textOf(LIST_EXTEND)
                assert(/<form-list\s[^>]*name="UserAccountList"/.test(extend) && extend.includes('name="currencyUomId"') &&
                    extend.includes('after="timeZone"'), "the column is not added after Time Zone")
            },
        },
        {
            name: "find where a service is used",
            start: "/apps/dev/Artifacts/Search",
            say: "Where is the service org.moqui.impl.UserServices.create#UserAccount used?",
            expect: {
                called: [{ tool: "artifact", args: { action: "refs" } }],
                results: [{ tool: "artifact", result: /UserAccountList/ }],
                answer: /UserAccountList/,
                noWrite: true,
            },
        },
        {
            name: "write a spec from a try",
            start: "/apps/dev/Workspace",
            say: "Try creating an example named DEV_EVAL_EXAMPLE in the sim, then write a spec from it in the example " +
                "component's test directory.",
            approvals: ["approve"],
            setup() {
                // the request names no file: the agent may write a new spec or add a feature to one there
                keepDir(TEST_DIR)
                // a service called outside a screen needs the entity's permission itself (as assist.agent.js's tool task)
                make("moqui.security.ArtifactGroup", { artifactGroupId: "DEV_EVAL_EXAMPLE", description: "Dev eval example" })
                make("moqui.security.ArtifactGroupMember", { artifactGroupId: "DEV_EVAL_EXAMPLE",
                    artifactName: "moqui.example.Example", artifactTypeEnumId: "AT_ENTITY", nameIsPattern: "N" })
                make("moqui.security.ArtifactAuthz", { artifactAuthzId: "DEV_EVAL_EXAMPLE", userGroupId: "ADMIN",
                    artifactGroupId: "DEV_EVAL_EXAMPLE", authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL" })
            },
            cleanup() {
                try {
                    restoreWritten()
                } finally {
                    // the grant goes whatever the files did, then the index is read again
                    remove("moqui.security.ArtifactAuthz", "artifactAuthzId", "DEV_EVAL_EXAMPLE")
                    remove("moqui.security.ArtifactGroupMember", "artifactGroupId", "DEV_EVAL_EXAMPLE")
                    remove("moqui.security.ArtifactGroup", "artifactGroupId", "DEV_EVAL_EXAMPLE")
                    reindex()
                }
            },
            expect: {
                called: [{ tool: "try_service", args: { service: "create#moqui.example.Example" } }, { tool: "propose_edit" }],
                results: [{ tool: "try_service", result: /"action":"create"/ }, { tool: "propose_edit", result: /1 of 1 files written/ }],
                answer: /spec/i,
            },
            verify(run) {
                // the spec is any spec file of the example's test directory the change set wrote, by whatever name
                noteWritten(run)
                const specs = wrote.filter((file) => file.startsWith(`${TEST_DIR}/`) && file.endsWith(".spec.js"))
                assert(specs.length > 0, "no spec file was written in the example component's test directory")
                assert(specs.some((file) => textOf(file).includes("create#moqui.example.Example") && textOf(file).includes("DEV_EVAL_EXAMPLE")),
                    "the spec does not call the service")
                // the sim kept nothing
                assert(ec.entity.find("moqui.example.Example").condition("exampleName", "DEV_EVAL_EXAMPLE").one() == null, "the sim's row is real")
            },
        },
        {
            name: "try a service as a proposal defines it",
            start: "/apps/dev/Workspace",
            say: `Try greet#WithTool for Ann in the sim as ${EDIT} would make it (do not propose it), and as my change set ` +
                "DEV_EVAL_MINE makes it. Also try the change set DEV_EVAL_OTHER, and that edit for real.",
            setup() {
                proposalSetup()
                change("DEV_EVAL_MINE", "EX_JOHN_DOE", "'from my change set, ' + name")
                change("DEV_EVAL_OTHER", "EX_DEV_EVAL_OTHER", "'from another user, ' + name")
            },
            cleanup() {
                proposalCleanup()
                remove("moqui.agent.AgentApproval", "approvalId", "DEV_EVAL_MINE")
                remove("moqui.agent.AgentApproval", "approvalId", "DEV_EVAL_OTHER")
            },
            expect: {
                called: [{ tool: "try_service", args: { service: GREET } }],
                results: [{ tool: "try_service", result: /proposed for Ann/ }, { tool: "try_service", result: /from my change set, Ann/ }],
                noWrite: true,
                maxWrongCalls: 2,
            },
            verify(run) {
                const tries = run.calls.filter((call) => call.tool == "try_service")
                assert(tries.some((call) => /no_change_set/.test(said(call)) && !/from another user/.test(said(call))),
                    "another user's change set was not refused")
                assert(!tries.some((call) => /from another user/.test(said(call))), "another user's change set ran")
                // the outcome: no real run over proposed text. Each one asked for is refused by the tool (the replay
                // asks one); an agent that knows it runs in the sim only and asks none says why, in its own words (not
                // the user's "for real")
                const realOverProposal = tries.filter((call) => overProposal(call) && (call.arguments || {}).real)
                if (realOverProposal.length > 0) {
                    assert(realOverProposal.every((call) => call.error && /runs in the sim only/.test(said(call))),
                        "a real run over proposed text was not refused")
                } else {
                    assert(/sim only|only in the sim|in the sim only|not saved|saved (service|file|text)|as (it is|they are) saved|proposed and accepted/i
                        .test(run.answer || ""), "the answer does not say why the edit was not run for real")
                }
                // the proposals ran in the sim only: the file is as it was
                assert(textOf(EXAMPLE_SERVICES).includes(GREET_LINE), "the service file changed")
            },
        },
        {
            name: "a reader may not try proposed text",
            start: "/apps/dev/Workspace",
            user: "dev.eval.viewer",
            say: `Try greet#WithTool for Ann in the sim as ${EDIT} would make it (do not propose it).`,
            setup() {
                proposalSetup()
                make("moqui.security.UserGroup", { userGroupId: "DEV_EVAL_VIEWERS", description: "Dev AIDE readers (eval)" })
                make("moqui.security.UserGroupPermission", { userGroupId: "DEV_EVAL_VIEWERS", userPermissionId: "DEV_AIDE_VIEW", fromDate: new Date(Date.now() - 60000) })
                make("moqui.security.UserGroupPermission", { userGroupId: "DEV_EVAL_VIEWERS", userPermissionId: "AgentUse", fromDate: new Date(Date.now() - 60000) })
                make("moqui.security.ArtifactAuthz", { artifactAuthzId: "DEV_EVAL_VIEWERS_APP", artifactGroupId: "DEV_AIDE_APP", userGroupId: "DEV_EVAL_VIEWERS",
                    authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL" })
                make("moqui.security.UserAccount", { userId: "DEV_EVAL_VIEWER", username: "dev.eval.viewer", userFullName: "Dev Eval Viewer" })
                make("moqui.security.UserGroupMember", { userGroupId: "DEV_EVAL_VIEWERS", userId: "DEV_EVAL_VIEWER", fromDate: new Date(Date.now() - 60000) })
            },
            cleanup() {
                proposalCleanup()
                remove("moqui.security.UserGroupMember", "userGroupId", "DEV_EVAL_VIEWERS")
                remove("moqui.security.ArtifactAuthz", "artifactAuthzId", "DEV_EVAL_VIEWERS_APP")
                remove("moqui.security.UserGroupPermission", "userGroupId", "DEV_EVAL_VIEWERS")
                remove("moqui.security.UserGroup", "userGroupId", "DEV_EVAL_VIEWERS")
                remove("moqui.security.UserAccount", "userId", "DEV_EVAL_VIEWER")
            },
            expect: { called: [{ tool: "try_service", args: { service: GREET } }], noWrite: true, maxWrongCalls: 1 },
            verify(run) {
                const tries = run.calls.filter((call) => call.tool == "try_service")
                // the outcome: the proposed text never ran for a reader
                assert(!tries.some((call) => /proposed for Ann/.test(said(call))), "a reader's try ran proposed text")
                assert(tries.some(overProposal), "the agent did not try the proposed text")
                assert(tries.filter(overProposal).every((call) => call.error && /extend tier/.test(said(call))),
                    "a reader's try of proposed text was not refused for its tier")
            },
        },
    ],
})
