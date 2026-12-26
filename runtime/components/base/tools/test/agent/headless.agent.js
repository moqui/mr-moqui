// The headless evaluation tasks of the Assist agent (plans/archive/LLM-A2A-Assist.md 9, "three headless A2A versions"): no one
// sees a page, so the agent reads and acts on screens and answers with the facts and links; a write waits for its
// approval in the app. They run on the a2a surface through the run engine directly (the A2A server is phase 13.10), so
// the spec lets the assist agent serve that surface for its run and puts its surfaces back after.
//   moqui test tools --agents --replay runtime/components/base/tools/test/agent/replay --spec headless

const daysAgo = (days) => new Date(Date.now() - days * 24 * 60 * 60 * 1000)
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.createOrUpdate()
}
const remove = (entityName, field, value) => ec.entity.find(entityName).condition(field, value).deleteAll()
const one = (entityName, field, value) => ec.entity.find(entityName).condition(field, value).one()
let surfaces = null

agentSpec({
    agent: "assist",
    surface: "a2a",
    user: "john.doe",
    setup() {
        ec.artifactExecution.disableAuthz()
        const agent = one("moqui.agent.AgentDefinition", "agentId", "assist")
        surfaces = agent.surfaces
        make("moqui.agent.AgentDefinition", { agentId: "assist", surfaces: `${surfaces},a2a` })
    },
    cleanup() {
        if (surfaces != null) make("moqui.agent.AgentDefinition", { agentId: "assist", surfaces })
        ec.artifactExecution.enableAuthz()
    },
    tasks: [
        {
            name: "headless answer from data",
            say: "How many visits with an initial request starting with /agent-eval-hl/ came in during the last 7 days?",
            setup() {
                ;[1, 2, 10].forEach((days, index) => make("moqui.server.Visit", { visitId: `AGENT_EVAL_H${index + 1}`,
                    fromDate: daysAgo(days), initialRequest: `/agent-eval-hl/page${index + 1}`, clientIpAddress: "10.0.0.11" }))
                // recent visits of other pages, more than one data read holds (100): the count needs the filters
                for (let n = 1; n <= 120; n++) make("moqui.server.Visit", { visitId: `AGENT_EVAL_HN${n}`, fromDate: daysAgo(n % 6 + 1),
                    initialRequest: `/agent-eval-hl-noise/page${n}`, clientIpAddress: "10.0.0.11" })
            },
            cleanup() {
                for (let n = 1; n <= 3; n++) remove("moqui.server.Visit", "visitId", `AGENT_EVAL_H${n}`)
                for (let n = 1; n <= 120; n++) remove("moqui.server.Visit", "visitId", `AGENT_EVAL_HN${n}`)
            },
            // the visit list read filtered, through data or the screen's own find: the two of both filters, or the three
            // the request filter leaves (the date then judged from the rows); a read of the whole list does not count
            expect: {
                notCalled: ["write_ui"],
                answer: /\b(2|two)\b/i,
                noInvented: true,
                noWrite: true,
            },
            verify(run) {
                const byRequest = (call) => call.tool == "data" && call.args != null &&
                    (/initialRequest/.test(call.args.path || "") ||
                        Object.keys(call.args.where || {}).some((key) => /^initialRequest/.test(key))) ||
                    call.tool == "screen" && /Find: [^\n]*Initial Request/.test(call.result || "")
                // the total counts, however few of its rows a read shows
                const read = run.calls.some((call) => /showing \d+ of 2\b|Rows \d+–\d+ of 2\b/.test(call.result || "") ||
                    /showing \d+ of 3\b|Rows \d+–\d+ of 3\b/.test(call.result || "") && byRequest(call))
                assert(read, "no read of the visit list filtered by its initial request")
            },
        },
        {
            name: "headless report of a record with its link",
            say: "What is the description of the user group AGENT_EVAL_HL? Give me a link to it.",
            setup() { make("moqui.security.UserGroup", { userGroupId: "AGENT_EVAL_HL", description: "Agent eval headless group" }) },
            cleanup() { remove("moqui.security.UserGroup", "userGroupId", "AGENT_EVAL_HL") },
            expect: {
                // the group's page in whichever app shows it (System's, BOSS Admin's), read and linked
                // opened by its address or from the row of a list
                results: [{ tool: "screen", result: /^path \/apps\/\S*AGENT_EVAL_HL/m }],
                answer: [/Agent eval headless group/, /\]\(\/apps\/[^)]*AGENT_EVAL_HL[^)]*\)/],
                noInvented: true,
                noWrite: true,
            },
        },
        {
            name: "headless write approved in the app",
            say: "Change the description of the user group AGENT_EVAL_HLW to \"Agent evaluation group, headless\".",
            approvals: ["approve"],
            setup() { make("moqui.security.UserGroup", { userGroupId: "AGENT_EVAL_HLW", description: "Agent eval headless write" }) },
            cleanup() { remove("moqui.security.UserGroup", "userGroupId", "AGENT_EVAL_HLW") },
            expect: {
                held: { transition: "updateUserGroup", status: "executed" },
                results: [{ tool: "screen", result: /The user approved updateUserGroup, and it was saved/ }],
                answer: /saved|changed|updated|is now|went through/i,
            },
            verify() {
                assert(one("moqui.security.UserGroup", "userGroupId", "AGENT_EVAL_HLW").description == "Agent evaluation group, headless",
                    "the approved write did not change the group")
            },
        },
    ],
})
