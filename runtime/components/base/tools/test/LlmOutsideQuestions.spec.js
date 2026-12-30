// System › LLM › Outside Questions (docs/ai/Outside-Answers.md): what people from outside asked, for who has AgentAudit, as ADMIN has. The list has
// no word of a question or an answer, one question is read at a time and each reading is a row of AgentAuditLog, and neither shows
// what is older than 14 days. What get#Question refuses by itself is the framework's own test (crates/moqui-llm outside_tests.rs).
// Run: ./moq test tools --spec LlmOutsideQuestions
/** ADMIN's own grant, as shipped. */
const GRANT = {userGroupPermissionId: "SEED_UGP_1285", userGroupId: "ADMIN", userPermissionId: "AgentAudit", fromDate: 0}
const [ANSWERED, MISSED, OLD] = ["SPEC_LOQ_ANSWERED", "SPEC_LOQ_MISSED", "SPEC_LOQ_OLD"]
const LIST = "Llm/OutsideQuestions/QuestionList", DETAIL = "Llm/OutsideQuestions/QuestionDetail"
const ASKER = "SPEC_LOQ_ASKER"

function sys(run) {
    const was = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const find = (entity, field, value) => ec.entity.find(entity).condition(field, "in", [value].flat())
const removeAll = () => sys(() => {
    find("moqui.agent.AgentOutsideQuestion", "questionId", [ANSWERED, MISSED, OLD]).deleteAll()
    find("moqui.agent.AgentAuditLog", "targetUserId", ASKER).deleteAll()
})
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
const grant = () => ec.entity.makeValue("moqui.security.UserGroupPermission").setFields(GRANT, true, null, null)
const readings = () => sys(() => Array.from(find("moqui.agent.AgentAuditLog", "targetUserId", ASKER).list(), row => `${row.auditorUserId} ${row.reason}`))
/** The page as john.doe has it, who is of ADMIN; agent: as an agent of theirs has it. */
function page(path, parameters = {}, {mode = "qvt", agent = false} = {}) {
    const test = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode(mode).withStaticData()
    const {output, errorMessages} = (agent ? test.agent() : test).render(path, {...parameters, lastStandalone: "true"}, null)
    ec.message.clearAll()
    return {output: String(output || ""), errors: Array.from(errorMessages || []).join(" | ")}
}
const menu = () =>
    JSON.parse(ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml").render("menuData/apps/system/Llm/Dashboard", {}, null).output)
        .find(level => level.name === "Llm").subscreens.map(item => item.name)
const WORDS = /damaged|WORD-/
let shipped = false

spec({
    setupSpec() {
        login("john.doe")
        removeAll()
        sys(() => {
            const day = 24 * 60 * 60 * 1000, now = Number(ec.user.nowTimestamp)
            const question = (questionId, days, statusCode, titles) => make("moqui.agent.AgentOutsideQuestion", {questionId, userId: ASKER, statusCode,
                askedDate: new Date(now - days * day - 1000), question: `Is <b>WORD-Q</b> {{7*7}} damaged ${questionId}?`, answer: statusCode === "answered" ? "Send it back. WORD-A" : null,
                sources: JSON.stringify(titles.map(title => ({id: "SPEC-ARTICLE-ID", title})))})
            question(ANSWERED, 0, "answered", ["Returns", "Refunds"])
            question(MISSED, 3, "noArticle", [])
            question(OLD, 14, "answered", ["Older article"])
            shipped = menu().includes("OutsideQuestions")
            grant().delete()
        })
    },
    cleanupSpec() {
        ec.message.clearAll()
        login("john.doe")
        removeAll()
        sys(() => grant().createOrUpdate())
    }
})

feature("ADMIN has AgentAudit as shipped, and without it there is no menu item, page or transition, and nothing is read", {
    when() {
        return {
            asked: [LIST, DETAIL, LIST + "/questionDetail"].map(path => page(path, {questionId: ANSWERED})),
            menu: menu(),
            readings: readings()
        }
    },
    then({asked, menu, readings}) {
        shipped == true
        menu.includes("Lessons") && !menu.includes("OutsideQuestions")
        asked.filter(({errors}) => !errors.includes("is not authorized for AT_XML_SCREEN [component://tools/screen/System/Llm/OutsideQuestions.xml]")).length == 0
        asked.filter(({output}) => WORDS.test(output) || output.includes("Refunds")).length == 0
        readings.length == 0
    }
})

feature("with it the list has the states and titles of 14 days and no word, one question is read as text and logged, and an agent gets no page", {
    given() {
        sys(() => grant().create())
        login("john.doe")
    },
    when() {
        const shown = menu().filter(name => name === "OutsideQuestions").length,
            list = page(LIST), missed = page(LIST, {statusCode: "noArticle"}),
            // a condition or an order that would tell of the words is none
            told = page(LIST, {question: "nothing like it", question_op: "contains", orderByField: "question"}),
            before = readings(),
            agent = [LIST, DETAIL].map(path => page(path, {questionId: ANSWERED}, {mode: "tui", agent: true})),
            none = readings(),
            one = page(DETAIL, {questionId: ANSWERED}),
            after = readings(),
            old = page(DETAIL, {questionId: OLD})
        return {shown, list, missed, told, before, agent, none, one, after, old, last: readings()}
    },
    then({shown, list, missed, told, before, agent, none, one, after, old, last}) {
        shown == 1
        list.errors + missed.errors + told.errors + one.errors == ""
        list.output.includes("Returns; Refunds") && list.output.includes(MISSED) && list.output.includes("No article found")
        !WORDS.test(list.output) && !list.output.includes("SPEC-ARTICLE-ID") && !list.output.includes("Older article") && !list.output.includes(OLD)
        missed.output.includes(MISSED) && !missed.output.includes(ANSWERED)
        told.output.includes(ANSWERED) && !WORDS.test(told.output)
        assert.deepEqual([before, none], [[], []])
        agent.every(({output, errors}) => !WORDS.test(output) && !output.includes("Refunds") && errors.includes("is not authorized for AT_XML_SCREEN"))
        one.output.includes("WORD-Q") && one.output.includes("WORD-A") && !one.output.includes("<b>WORD-Q")
        assert.deepEqual(after, ["EX_JOHN_DOE outside question " + ANSWERED])
        !WORDS.test(old.output)
        assert.deepEqual(last, after)
    }
})
