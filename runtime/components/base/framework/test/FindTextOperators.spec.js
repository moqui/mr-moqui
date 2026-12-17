// Big-Reviews1 4.2: `like` is SQL LIKE with the pattern as given, and `contains`, `not-contains` and `begins` take the
// text as typed, escaping its `%`, `_` and `!` for the database, through a find, a condition object, ignore case, a
// search form's `contains` and `begins`, and a condition checked against a map (docs/dev/JS-Core-API.md, Conditions).
// The SQL each database is sent is in moqui-db's tests (contains_and_begins_escape_the_text_and_write_escape_for_each_database).
// Run: ./moq test framework --spec FindTextOperators
spec({})

const BODIES = {
    FtoPercent: "Sale 50% off",
    FtoFifty: "Sale 50 off",
    FtoUnder: "part A_1",
    FtoPlain: "part AB1",
    FtoBang: "Wow! big",
    FtoHan: "合同管理手册"
}

let seen = {}
feature("contains, not-contains and begins find the text as typed, and like reads its wildcards", {
    when() {
        seen = {}
        const cf = ec.entity.conditionFactory
        const authzOff = ec.artifactExecution.disableAuthz()
        const began = ec.transaction.begin(null)
        try {
            for (const [testId, testMedium] of Object.entries(BODIES))
                ec.entity.makeValue("moqui.test.TestEntity").setAll({testId, testMedium}).create()
            const ids = (operator, value, ignoreCase) => {
                const find = ec.entity.find("moqui.test.TestEntity").condition("testId", "like", "Fto%")
                if (ignoreCase) find.condition(cf.makeCondition("testMedium", operator, value, false, true))
                else find.condition("testMedium", operator, value)
                return Array.from(find.orderBy("testId").list(), row => row.testId).join()
            }
            seen.contains = ids("contains", "50%")
            seen.containsUnder = ids("contains", "A_1")
            seen.containsBang = ids("contains", "Wow!")
            seen.containsHan = ids("contains", "合同")
            seen.notContains = ids("not-contains", "_")
            seen.begins = ids("begins", "Sale 50%")
            seen.ignoreCase = ids("contains", "SALE", true)
            seen.like = ids("like", "Sale 50%")
            seen.likeUnder = ids("like", "part A_1")
            const form = ec.entity
                .find("moqui.test.TestEntity")
                .condition("testId", "like", "Fto%")
                .searchFormMap({testMedium: "50%", testMedium_op: "contains"}, {}, "", "testId", false)
            seen.form = Array.from(form.list(), row => row.testId).join()
            const formBegins = ec.entity
                .find("moqui.test.TestEntity")
                .condition("testId", "like", "Fto%")
                .searchFormMap({testMedium: "part a_", testMedium_op: "begins", testMedium_ic: "Y"}, {}, "", "testId", false)
            seen.formBegins = Array.from(formBegins.list(), row => row.testId).join()
            const inMemory = cf.makeCondition("testMedium", "contains", "50%")
            seen.mapMatches =
                inMemory.mapMatches({testMedium: "Sale 50% off"}) &&
                !inMemory.mapMatches({testMedium: "Sale 50 off"}) &&
                cf.makeCondition("testMedium", "begins", "A_").mapMatches({testMedium: "A_1"}) &&
                !cf.makeCondition("testMedium", "begins", "A_").mapMatches({testMedium: "AB1"})
        } finally {
            ec.transaction.rollback(began, "FindTextOperators spec leaves no rows", null)
            if (!authzOff) ec.artifactExecution.enableAuthz()
        }
    },
    then() {
        seen.contains === "FtoPercent"
        seen.containsUnder === "FtoUnder"
        seen.containsBang === "FtoBang"
        seen.containsHan === "FtoHan"
        seen.notContains === "FtoBang,FtoFifty,FtoHan,FtoPercent,FtoPlain"
        seen.begins === "FtoPercent"
        seen.ignoreCase === "FtoFifty,FtoPercent"
        seen.like === "FtoFifty,FtoPercent"
        seen.likeUnder === "FtoPlain,FtoUnder"
        seen.form === "FtoPercent"
        seen.formBegins === "FtoUnder"
        seen.mapMatches
    }
})

feature("makeContains needs every word in one of the fields, ignoring case and taken as typed", {
    when() {
        seen = {}
        const cf = ec.entity.conditionFactory
        const authzOff = ec.artifactExecution.disableAuthz()
        const began = ec.transaction.begin(null)
        try {
            for (const [testId, testMedium, value] of [
                ["FtoMcA", "Order 1234", "big 50% sale"],
                ["FtoMcB", "Order 99", "small sale"],
                ["FtoMcC", "Invoice 1234", "A_1"]
            ])
                ec.entity.makeValue("moqui.test.TestEntity").setAll({testId, testMedium, value}).create()
            const ids = (fields, text) => {
                const find = ec.entity.find("moqui.test.TestEntity").condition("testId", "like", "FtoMc%")
                const words = cf.makeContains(fields, text)
                if (words != null) find.condition(words)
                return Array.from(find.orderBy("testId").list(), row => row.testId).join()
            }
            seen.both = ids(["testMedium", "value"], "order SALE")
            seen.across = ids(["testMedium", "value"], "1234 50%")
            seen.literal = ids(["testMedium", "value"], "a_1")
            seen.wildcard = ids(["testMedium", "value"], "a%1")
            seen.one = ids("testMedium", "1234")
            seen.empty = cf.makeContains(["testMedium"], "   ") === null && cf.makeContains("testMedium", null) === null
            try {
                cf.makeContains([], "x")
                seen.noFields = false
            } catch (e) {
                seen.noFields = String(e).includes("makeContains")
            }
        } finally {
            ec.transaction.rollback(began, "FindTextOperators spec leaves no rows", null)
            if (!authzOff) ec.artifactExecution.enableAuthz()
        }
    },
    then() {
        seen.both === "FtoMcA,FtoMcB"
        seen.across === "FtoMcA"
        seen.literal === "FtoMcC"
        seen.wildcard === ""
        seen.one === "FtoMcA,FtoMcC"
        seen.empty
        seen.noFields
    }
})
