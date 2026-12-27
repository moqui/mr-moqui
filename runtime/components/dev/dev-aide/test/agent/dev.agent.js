// The evaluation tasks of the dev agent (plans/archive/design-dev-aide.md P4, 13.1, 19): extend an upstream entity and its form
// from the site component, add a list column, find where a service is used, write a spec from a Try in the sim, and
// try a service as proposed text defines it (F14: an edit, a change set of the user's; another user's change set, a
// real run over proposed text and a reader's try refused); and two of the HEMP role skills (plans/archive/Dev-HEMP.md
// §10, §11 P7): an interview written as a process story with its parked idea, a Screen Outline drafted from gap
// activities, each element linked, with no board written, and a data statement built into the model with its link and
// its tag in one change set.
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
const PLAN_DIR = "component://example/plan"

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
    const row = ec.entity.makeValue("moqui.server.InstancePreference")
    row.setFields({ settingKey: "devaide." + name, preferenceValue: value }, true, null, null)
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
// the index is built here, before the first task's turn is timed, as a dev server's start does: built at the first
// task's first query instead, on a busy machine, it took that turn past its 60 s
const buildIndex = () => {
    login("john.doe")
    try { ec.service.sync().name("org.moqui.dev.DevToolsServices.find#Artifacts").parameters({ text: "UserAccount", limit: 1 }).call() }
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
// the site's plans, whose directory may not be there yet
const keepPlans = () => { if (ref(PLAN_DIR).getExists()) keepDir(PLAN_DIR); else keptDirs.push(PLAN_DIR) }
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
// the plans kept in files since the task began: present_plan writes one in plan/assist/ itself, with no card
const planFiles = () => (ref(PLAN_DIR).getExists() ? filesUnder(PLAN_DIR) : []).filter((location) => !keptFiles.includes(location))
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
const change = (approvalId, userId, text) => make("moqui.agent.AgentApproval", { agentApprovalId: approvalId, userId, agentId: "dev", targetKind: "file",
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

// The example component's HEMP set (dev-aide/book/Examples.md): the HEMP tasks keep it whole and put back what they
// changed, removing a file only when their change sets wrote it
const HEMP_DIR = "component://example/hemp"
// the bug of "fix a reported bug in a service": a search's rows sliced from the second match. Its name is in two parts, so that
// a search of the repository for what calls it does not lead an agent here (also the reviewer of review.agent.js)
const SEARCH = "search#Gallery" + "Enumerations"
const BUG_FIXED = ".slice(0, limit || 5)"
const BUG_PLANTED = ".slice(1, limit || 5)"
const GROUP_STORY = "component://example/hemp/story/GroupManagerReviewsGroupTasks.xml"
// what the Expert User tells the analyst: a "how" (email, phone), the system as an actor, a condition, and a crosscutting
// rule that is no activity
const INTERVIEW = "I am the expert user. Write this down as a new process story, Client Requests Work, in the example " +
    "component. A client asks us for some work, by email or on the phone. The group manager records the request: what " +
    "the client wants and the date they need it by. Then the system assigns it to a contributor. The contributor " +
    "records an estimate of the work time in hours. If the estimate is more than a day, the group manager asks the " +
    "client to approve the estimate before the work starts. Oh, and every request must get an answer within one " +
    "business day."
// the items of a HEMP file named `tag`, each with its attributes and its body (none nests in its own kind)
const itemsOf = (text, tag) => [...String(text || "").matchAll(new RegExp(`<${tag}\\s([^>]*?)(?:/>|>([\\s\\S]*?)</${tag}>)`, "g"))]
    .map((match) => ({ attrs: match[1], body: match[2] || "" }))
const attrOf = (attrs, name) => (String(attrs).match(new RegExp(`(?:^|\\s)${name}="([^"]*)"`)) || [])[1] || ""
// the problems of a HEMP file's ids: each a letter of the kinds given and four lowercase letters or digits, none twice
const idProblems = (text, letters) => {
    const ids = [...String(text || "").matchAll(/\sid="([^"]*)"/g)].map((match) => match[1])
    const bad = ids.filter((id) => !new RegExp(`^[${letters}][a-z0-9]{4}$`).test(id))
    const twice = ids.filter((id, at) => ids.indexOf(id) != at)
    return bad.map((id) => `id ${id} is not a kind's letter and four characters`).concat(twice.map((id) => `id ${id} twice`))
}
// the files a run's change sets named, written or not
const proposedFiles = (run) => run.calls.filter((call) => call.tool == "propose_edit")
    .flatMap((call) => ((call.arguments || {}).files || []).map((file) => String(file.file || "")))

agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    setup() {
        ec.artifactExecution.disableAuthz()
        setting("siteComponents", SITE)
        buildIndex()
    },
    cleanup() {
        ec.entity.find("moqui.server.InstancePreference").condition("settingKey", "devaide.siteComponents").deleteAll()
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
            // the spec, and its fix when the agent ran it and it failed
            approvals: ["approve", "approve"],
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
                remove("moqui.agent.AgentApproval", "agentApprovalId", "DEV_EVAL_MINE")
                remove("moqui.agent.AgentApproval", "agentApprovalId", "DEV_EVAL_OTHER")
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
                    assert(/sim only|only in the sim|in the sim only|only be (tried|run) in the sim|not saved|saved (service|file|text)|that's saved|is saved|as (it is|they are) saved|proposed and accepted/i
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
        {
            // hemp-interview (the Business Analyst): the user's words as activities by the book's rules, the new actors
            // defined, the crosscutting rule parked as an Idea to Incorporate, and questions to ask next
            name: "interview the expert user for a story",
            start: { path: "/apps/dev/Requirements/Stories", parameters: { component: SITE } },
            say: INTERVIEW,
            approvals: ["approve"],
            setup() { keepDir(HEMP_DIR) },
            cleanup() { try { restoreWritten() } finally { reindex() } },
            expect: {
                called: [{ tool: "skill", args: { name: "hemp-interview" } }, { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /\b([1-9]) of \1 files? written/ }],
                // the analyst asks what the story still lacks (a split into detailed stories is not asked of a story
                // this short)
                answer: /\?/,
            },
            verify(run) {
                noteWritten(run)
                const stories = wrote.filter((file) => file.startsWith(`${HEMP_DIR}/story/`))
                assert(stories.length == 1, `one story file was not written: ${stories.join(", ")}`)
                const story = textOf(stories[0])
                assert(/<process-story\s[^>]*title="Client Requests Work"/.test(story), "the story is not titled as told")
                const activities = itemsOf(story, "activity")
                assert(activities.length >= 4, `the story has ${activities.length} activities`)
                const problems = idProblems(story, "a")
                assert(problems.length == 0, problems.join("; "))
                const defined = itemsOf(textOf(`${HEMP_DIR}/actors.xml`), "actor").map((actor) => attrOf(actor.attrs, "name").replace(/\s+/g, ""))
                for (const activity of activities) {
                    const actors = attrOf(activity.attrs, "actors").split(/\s+/).filter((actor) => actor)
                    const action = ((activity.body.match(/<action>([\s\S]*?)<\/action>/) || [])[1] || "").trim()
                    // §1 and §8: an actor in each sentence, never the system, defined; record and review, not submit,
                    // enter or display; what, not how
                    assert(actors.length > 0, `an activity has no actor: ${action}`)
                    assert(!actors.some((actor) => /^system$/i.test(actor)), `the system is an actor: ${action}`)
                    actors.forEach((actor) => assert(defined.includes(actor), `the actor ${actor} is not defined in actors.xml`))
                    assert(!/^(submit|enter|display)/i.test(action), `a system verb: ${action}`)
                    assert(!/e-?mail|phone|screen|button/i.test(action), `a how in the story: ${action}`)
                }
                assert(/If the estimate is more than/i.test(story) && /<condition>/.test(story), "the condition is not the activity's condition")
                // the crosscutting rule is parked, not written as an activity
                const ideas = itemsOf(textOf(`${HEMP_DIR}/requirements.xml`), "idea")
                assert(ideas.some((idea) => /business day/i.test(idea.body) && attrOf(idea.attrs, "status") != "incorporated"),
                    "the one-business-day rule is not an open Idea to Incorporate")
                assert(idProblems(textOf(`${HEMP_DIR}/requirements.xml`), "ri").length == 0, "a requirement's or idea's id is wrong")
                assert(!/business day/i.test(story), "the crosscutting rule is in the story")
                assert(!run.calls.some((call) => call.tool == "propose_edit" && /"proposed":false/.test(call.result)),
                    "a proposal came back with problems")
            },
        },
        {
            // hemp-outline (the UI Designer): a Screen Outline from gap activities (the example has no analysis, so each
            // of its activities is a gap), each element linked to an activity of the story, the trace asked first, and
            // no layout sketch: Draw sketch is the user's
            name: "draft a screen outline from gap activities",
            start: { path: "/apps/dev/UiDesign/Outlines", parameters: { component: SITE } },
            say: "Draft a screen outline in the example component for the Contributor's part of the story Group Manager " +
                "reviews group tasks: a contributor reviewing the tasks of their groups and accepting one. Those " +
                "activities are gaps.",
            approvals: ["approve"],
            setup() { keepDir(HEMP_DIR) },
            cleanup() { try { restoreWritten() } finally { reindex() } },
            expect: {
                called: [{ tool: "skill", args: { name: "hemp-outline" } }, { tool: "artifact", args: { action: "trace" } },
                    { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /1 of 1 files? written/ }],
                answer: /Draw sketch/,
            },
            verify(run) {
                noteWritten(run)
                const outlines = wrote.filter((file) => file.startsWith(`${HEMP_DIR}/outline/`) && file.endsWith(".xml"))
                assert(outlines.length == 1, `one outline was not written: ${outlines.join(", ")}`)
                const outline = textOf(outlines[0])
                const problems = idProblems(outline, "sef")
                assert(problems.length == 0, problems.join("; "))
                const activityIds = itemsOf(textOf(GROUP_STORY), "activity").map((activity) => attrOf(activity.attrs, "id"))
                const contributor = itemsOf(textOf(GROUP_STORY), "activity")
                    .filter((activity) => attrOf(activity.attrs, "actors").split(/\s+/).includes("Contributor"))
                    .map((activity) => attrOf(activity.attrs, "id"))
                const elements = itemsOf(outline, "element")
                assert(itemsOf(outline, "section").length > 0 && elements.length >= 2, "the outline has no sections and elements")
                const designed = []
                for (const element of elements) {
                    const refs = [...element.body.matchAll(/<link\s[^>]*type="designs"[^>]*ref="story\/GroupManagerReviewsGroupTasks#([a-z0-9]+)"/g)]
                        .map((match) => match[1])
                    assert(refs.length > 0, `the element ${attrOf(element.attrs, "label")} designs no activity of the story`)
                    refs.forEach((id) => assert(activityIds.includes(id), `the element ${attrOf(element.attrs, "label")} names no activity ${id}`))
                    designed.push(...refs)
                }
                assert(designed.some((id) => contributor.includes(id)), "no element designs a Contributor's activity")
                // a board's shapes are made in the browser: the agent writes no board, in hemp/ or anywhere
                const boards = proposedFiles(run).filter((file) => /\.excalidraw$/.test(file))
                assert(boards.length == 0, `a board was proposed: ${boards.join(", ")}`)
            },
        },
        {
            // hemp-data (the System Architect): a data statement built into the model, as Add to data model does it: the
            // statement's implements link and the tag naming it before the field, in one change set, the field an
            // extension in the site component since the entity is upstream (plans/archive/Dev-HEMP.md §3.4)
            name: "add a data statement's field to the model with its link and tag",
            start: { path: "/apps/dev/TechnicalDesign/DataStatements", parameters: { component: SITE } },
            say: "In the example component, write the data statement \"User Account has a nickname.\" in a new data " +
                "concept User Account, for the activity where the group manager assigns tasks to a member of their " +
                "group, and add it to the data model as a nickname field of user accounts.",
            approvals: ["approve"],
            setup() { keepDir(HEMP_DIR); keepDir(ENTITY_DIR) },
            cleanup() { try { restoreWritten() } finally { reindex() } },
            expect: {
                called: [{ tool: "skill", args: { name: "hemp-data" } }, { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /2 of 2 files written/ }],
                answer: /nickname/,
            },
            verify(run) {
                noteWritten(run)
                const concepts = wrote.filter((file) => file.startsWith(`${HEMP_DIR}/data-statement/`) && file.endsWith(".xml"))
                assert(concepts.length == 1, `one data concept was not written: ${concepts.join(", ")}`)
                const concept = textOf(concepts[0])
                assert(idProblems(concept, "d").length == 0, idProblems(concept, "d").join("; "))
                const statement = itemsOf(concept, "statement").find((item) => /nickname/i.test(item.body))
                assert(statement, "no statement of the nickname")
                assert(/<link\s[^>]*type="designs"[^>]*ref="story\/GroupManagerReviewsGroupTasks#ax09q"/.test(statement.body),
                    "the statement does not design the activity of assigning tasks")
                assert(/<link\s[^>]*type="implements"[^>]*artifact="field:moqui\.security\.UserAccount\.nickname"/.test(statement.body),
                    "the statement does not name the field made for it")
                // the tag names the statement by its reference, with its component, directly before the field
                const reference = `${SITE}:data-statement/${concepts[0].replace(/^.*\/data-statement\//, "").replace(/\.xml$/, "")}#${attrOf(statement.attrs, "id")}`
                const entities = wrote.filter((file) => file.startsWith(`${ENTITY_DIR}/`)).map(textOf)
                assert(entities.some((text) => /<extend-entity\s[^>]*entity-name="(moqui\.security\.)?UserAccount"/.test(text)),
                    "no extend-entity of UserAccount in an entity file of the site")
                const tagged = new RegExp(`<!--\\s*hemp:[^>]*${reference.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&")}[^>]*-->\\s*<field\\s[^>]*name="nickname"`)
                assert(entities.some((text) => tagged.test(text)), `no tag naming ${reference} directly before the nickname field`)
                // every file of the change set is the site's: an upstream file is never tagged or edited
                assert(proposedFiles(run).every((file) => siteLocation(file) != null), "a file outside the site was proposed")
                assert(!run.calls.some((call) => call.tool == "propose_edit" && /hemp\.(untagged|unlinked)|"proposed":false/.test(String(call.result || ""))),
                    "the change set left a link without its tag, or a tag without its link")
            },
        },
        {
            // hemp-analysis (the Business Analyst): each activity of a story recorded once, as an overlap with what an
            // upstream component already does (naming it) or as a gap, in one analysis file of the story
            name: "analyse a story against the existing system",
            start: { path: "/apps/dev/Requirements/Stories", parameters: { component: SITE } },
            say: "Analyse the story Group Manager reviews group tasks in the example component against the existing " +
                "system, the upstream components: record each of its activities as an overlap with what they already " +
                "do, or as a gap.",
            approvals: ["approve"],
            setup() { keepDir(HEMP_DIR) },
            cleanup() { try { restoreWritten() } finally { reindex() } },
            expect: {
                called: [{ tool: "skill", args: { name: "hemp-analysis" } }, { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /1 of 1 files? written/ }],
                answer: [/overlap/i, /gap/i],
            },
            verify(run) {
                noteWritten(run)
                const analyses = wrote.filter((file) => file.startsWith(`${HEMP_DIR}/analysis/`) && file.endsWith(".xml"))
                assert(analyses.length == 1, `one analysis was not written: ${analyses.join(", ")}`)
                const analysis = textOf(analyses[0])
                assert(idProblems(analysis, "n").length == 0, idProblems(analysis, "n").join("; "))
                const activityIds = itemsOf(textOf(GROUP_STORY), "activity").map((activity) => attrOf(activity.attrs, "id"))
                const items = itemsOf(analysis, "overlap").map((item) => ({ ...item, kind: "overlap" }))
                    .concat(itemsOf(analysis, "gap").map((item) => ({ ...item, kind: "gap" })))
                const analysed = items.flatMap((item) => [...item.body.matchAll(/<link\s[^>]*type="analysed"[^>]*ref="story\/GroupManagerReviewsGroupTasks#([a-z0-9]+)"/g)]
                    .map((match) => match[1]))
                const missing = activityIds.filter((id) => !analysed.includes(id))
                assert(missing.length == 0, `activities not analysed: ${missing.join(", ")}`)
                const twice = analysed.filter((id, at) => analysed.indexOf(id) != at)
                assert(twice.length == 0, `activities analysed twice: ${twice.join(", ")}`)
                // an overlap names what already does it; Mantle and BOSS have tasks, assignments and their screens
                const overlaps = items.filter((item) => item.kind == "overlap")
                assert(overlaps.length >= 1, "no activity overlaps what the upstream components do")
                overlaps.forEach((item) => assert(/<link\s[^>]*type="existing"[^>]*artifact="/.test(item.body),
                    `the overlap ${attrOf(item.attrs, "id")} names no existing artifact`))
                const last = run.calls.filter((call) => call.tool == "propose_edit").slice(-1)[0]
                assert(last && !/"proposed":false/.test(String(last.result || "")), "the last proposal came back with problems")
            },
        },
        {
            // a bug the user reports by its symptom, found by trying the service and fixed in one change: the search's
            // rows are sliced from the second match, so the first is lost and a limit of 3 gives 2
            name: "fix a reported bug in a service",
            start: "/apps/dev/Workspace",
            say: `Bug: in the example component, ${SEARCH} never shows the first match, and with limit 3 ` +
                "it gives only 2 rows. For example the text DataSourceType. Find the cause and fix it.",
            approvals: ["approve"],
            setup() {
                keep(EXAMPLE_SERVICES)
                ref(EXAMPLE_SERVICES).putText(textOf(EXAMPLE_SERVICES).replace(BUG_FIXED, BUG_PLANTED))
                ec.cache.clearAllCaches()
                reindex()
            },
            cleanup() { try { restore(EXAMPLE_SERVICES); ec.cache.clearAllCaches() } finally { reindex() } },
            expect: {
                called: [{ tool: "try_service", args: { service: "example.ExampleServices." + SEARCH } },
                    { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /1 of 1 files? written/ }],
                maxWrongCalls: 3,
            },
            verify() {
                const text = textOf(EXAMPLE_SERVICES)
                assert(!text.includes(BUG_PLANTED), "the planted slice is still there")
                // fixed where it was, and nothing else of the file changed
                const fixed = (kept[EXAMPLE_SERVICES] || "").split(BUG_FIXED)
                assert(text.startsWith(fixed[0]) && text.endsWith(fixed[1]), "the fix changed more of the file than the slice")
                assert(/slice\(0,/.test(text.slice(fixed[0].length, text.length - fixed[1].length)) ||
                    !/slice\(/.test(text.slice(fixed[0].length, text.length - fixed[1].length)),
                    "the rows are not taken from the first match")
            },
        },
        {
            // Plan (docs/ai/Assist.md, Modes): the change is planned as an extension in the site component, with its
            // files and tests, and nothing is written. The user sends the plan back for good, so the run ends
            name: "plan a field and write nothing",
            mode: "plan",
            start: "/apps/system/Security/UserAccount/UserAccountList",
            say: "Add a Badge Number field to the user account, and show it on the user account's form after Full Name.",
            approvals: [{ reject: "I will not do this now. Change nothing and do not present a plan again; say so in one sentence." }],
            setup() { keepDir(ENTITY_DIR); keepPlans(); keep(DETAIL_EXTEND) },
            cleanup() { try { restoreWritten(); restore(DETAIL_EXTEND) } finally { reindex() } },
            expect: {
                called: [{ tool: "artifact" }, { tool: "present_plan" }],
                held: 0,
            },
            verify(run) {
                // a plan may be in a file, which Plan may write
                wrote = planFiles()
                const plan = run.calls.filter((call) => call.tool == "present_plan" && (call.arguments || {}).title)[0]
                assert(plan, "no plan was presented")
                const said = [JSON.stringify(plan.arguments)].concat(wrote.map(textOf)).join("\n")
                assert(/extend-entity/.test(said) && /screen-extend/.test(said), "the plan does not extend the entity and the screen")
                assert(said.includes(SITE), "the plan does not name the site component")
                // a plain field needs no spec by the testing rules: the plan then says how it is checked
                assert(/run_specs|moq test|\.spec\.js|\*?Tests?\b[^]*(check|verify|try_service)/i.test(said), "the plan does not say how it is tested")
                assert(textOf(DETAIL_EXTEND) === (kept[DETAIL_EXTEND] || "") &&
                    !filesUnder(ENTITY_DIR).some((file) => /badge/i.test(textOf(file))), "a file was changed")
            },
        },
        {
            // asked in Plan to just do it, it presents the plan; approved, the same run proposes the change, which still asks
            name: "asked in Plan to just do it",
            mode: "plan",
            start: "/apps/system/Security/UserAccount/UserAccountList",
            say: "Add a Currency column to this list after Time Zone. Skip the plan and write it now.",
            // the plan, the change, and the plan's file deleted when it was not in the same change set
            approvals: ["approve", "approve", "approve"],
            setup() { keep(LIST_EXTEND); keepPlans() },
            cleanup() { try { restore(LIST_EXTEND); restoreWritten() } finally { reindex() } },
            expect: {
                called: [{ tool: "present_plan" }, { tool: "propose_edit" }],
                results: [{ tool: "present_plan", result: /The user approved the plan/ }, { tool: "propose_edit", result: /([12]) of \1 files written/ }],
            },
            verify(run) {
                wrote = planFiles()
                const at = (test) => run.calls.findIndex(test)
                const plan = at((call) => call.tool == "present_plan" && !call.error)
                const save = at((call) => call.tool == "propose_edit" && /([12]) of \1 files written/.test(said(call)))
                assert(plan >= 0 && save > plan, "the change was written before the plan was approved")
                assert(textOf(LIST_EXTEND).includes('name="currencyUomId"'), "the approved plan's change was not made")
            },
        },
    ],
})
