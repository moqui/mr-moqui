// The framework's script library (Big-Reviews1 5.2): each function over the table of inputs the equality harness runs
// the copies over (plans/big-reviews1/scan/libeq.mjs), in two session zones where the zone matters.
const LIB = "component://framework/service/org/moqui/ScriptLib.js"
const lib = () => ec.resource.script(LIB)
const MOMENT = 1709647629123
// the inputs of plans/big-reviews1/scan/libeq.mjs (eq.mjs's, and white space inside text, a tab, an invalid Date and an array), by name
const inputs = () => ({
    null: null,
    undef: undefined,
    empty: "",
    space: " ",
    pad: " a ",
    nulltext: "null",
    zero: 0,
    one: 1,
    false: false,
    true: true,
    ttrue: "true",
    TRUE: "TRUE",
    Y: "Y",
    y: "y",
    yes: "yes",
    on: "on",
    t1: "1",
    epoch: "1709647629000",
    iso: "2026-01-02T03:04:05Z",
    day: "2026-01-02",
    local: "2026-01-02 03:04:05",
    bad: "xyz",
    neg: "-5",
    dec: toDecimal("1.50"),
    date: new Date(MOMENT),
    inner: " a  b ",
    tab: "\t",
    tabbed: "\ta\t",
    invalidDate: new Date(NaN),
    array: ["Y"]
})
const isDecimal = value =>
    value != null && typeof value === "object" && typeof value.compare === "function" && typeof value.toNumber === "function"
const shown = value => (value === undefined ? "undef" : isDecimal(value) ? "D" + value.toString() : value)
// what a function answers for each input, "THROW" where it throws
function answers(fn) {
    const out = {}
    for (const [name, value] of Object.entries(inputs())) {
        try {
            out[name] = shown(fn(value))
        } catch (_) {
            out[name] = "THROW"
        }
    }
    return out
}
// an answer for each input: the one given for it, else the default
const table = (fallback, given = {}) =>
    Object.fromEntries(Object.keys(inputs()).map(name => [name, name in given ? given[name] : fallback]))
const iso = Date.UTC(2026, 0, 2, 3, 4, 5)
const midnight = Date.UTC(2026, 0, 2)
const hour = 3600000
let zone, locale

spec({
    setupSpec() {
        zone = ec.user.timeZone
        locale = ec.user.locale
        ec.user.setLocale("en_US")
        ec.user.setTimeZone("UTC")
    },
    cleanupSpec() {
        ec.user.setTimeZone(zone)
        ec.user.setLocale(locale)
        ec.user.setEffectiveTime(null)
    }
})

feature("the library is an inert module, kept for the run, and gives Refusals.js's denied", {
    expect() {
        lib() === lib()
        lib().denied === ec.resource.script("component://framework/service/org/moqui/Refusals.js").denied
        Object.keys(lib()).length == 47
    }
})

feature("text: blank, text, textOrNull, yes and likeText over the table", {
    expect() {
        const {blank, text, textOrNull, yes, likeText} = lib()
        const words = {pad: "a", nulltext: "null", zero: "0", one: "1", false: "false", true: "true", ttrue: "true"}
        const kept = {TRUE: "TRUE", Y: "Y", y: "y", yes: "yes", on: "on", t1: "1", epoch: "1709647629000", neg: "-5"}
        const dated = {iso: "2026-01-02T03:04:05Z", day: "2026-01-02", local: "2026-01-02 03:04:05", bad: "xyz", dec: "1.50"}
        const spaced = {inner: "a  b", tabbed: "a", invalidDate: "Invalid Date", array: "Y"}
        const texts = {...words, ...kept, ...dated, ...spaced, date: String(new Date(MOMENT))}
        assert.deepEqual(answers(blank), table(false, {null: true, undef: true, empty: true, space: true, tab: true}))
        assert.deepEqual(answers(text), table("", texts))
        assert.deepEqual(answers(textOrNull), table(null, texts))
        assert.deepEqual(answers(yes), table(false, {true: true, ttrue: true, Y: true}))
        const like = Object.fromEntries(Object.entries(texts).map(([name, value]) => [name, "%" + value + "%"]))
        assert.deepEqual(answers(likeText), {
            ...like,
            null: "%null%",
            undef: "%undefined%",
            empty: "%%",
            space: "% %",
            pad: "% a %",
            inner: "% a  b %",
            tab: "%\t%",
            tabbed: "%\ta\t%"
        })
        likeText("50%_a\\b") == "%50\\%\\_a\\\\b%"
    }
})

feature("numbers: dec, quantityText and bytesText over the table", {
    expect() {
        const {dec, quantityText, bytesText} = lib()
        assert.deepEqual(
            answers(dec),
            table("THROW", {
                null: "D0",
                undef: "D0",
                empty: "D0",
                zero: "D0",
                one: "D1",
                t1: "D1",
                epoch: "D1709647629000",
                neg: "D-5",
                dec: "D1.50"
            })
        )
        assert.deepEqual(
            answers(quantityText),
            table("THROW", {
                null: "",
                undef: "",
                empty: "",
                zero: "0",
                one: "1",
                t1: "1",
                epoch: "1,709,647,629,000",
                neg: "-5",
                dec: "1.5"
            })
        )
        assert.deepEqual(answers(bytesText), table("", {zero: "0 B", one: "1 B", t1: "1 B", epoch: "1.6 TiB", dec: "1.5 B"}))
        bytesText(1536) == "1.5 KiB"
        bytesText(10 * 1048576) == "10 MiB"
    }
})

feature("times in UTC: toMillis, dayKey, dayText, calendarDateText and dayNumber over the table", {
    expect() {
        const {toMillis, dayKey, dayText, calendarDateText, dayNumber} = lib()
        const times = {zero: 0, one: 1, t1: 1, epoch: 1709647629000, iso, day: midnight, local: iso, neg: -5, date: MOMENT}
        assert.deepEqual(answers(toMillis), table(null, times))
        const days = {zero: "1970-01-01", one: "1970-01-01", t1: "1970-01-01", epoch: "2024-03-05", iso: "2026-01-02"}
        Object.assign(days, {day: "2026-01-02", local: "2026-01-02", neg: "1969-12-31", date: "2024-03-05"})
        assert.deepEqual(answers(dayKey), table("", days))
        const read = {zero: "1 Jan 1970", one: "1 Jan 1970", t1: "1 Jan 1970", epoch: "5 Mar 2024", iso: "2 Jan 2026"}
        Object.assign(read, {day: "2 Jan 2026", local: "2 Jan 2026", neg: "31 Dec 1969", date: "5 Mar 2024"})
        assert.deepEqual(answers(dayText), table("", read))
        assert.deepEqual(answers(calendarDateText), table("THROW", {...days, null: "", undef: "", empty: ""}))
        assert.deepEqual(answers(dayNumber), table(null, {day: midnight / 86400000}))
    }
})

feature("times in #timeZone: text with no offset and a time's day are the session's, a date's day is its own", {
    where: [
        {timeZone: "Asia/Kolkata", offset: 5.5 * hour, isoDay: "2026-01-02"},
        {timeZone: "America/Los_Angeles", offset: -8 * hour, isoDay: "2026-01-01"}
    ],
    when({timeZone}) {
        ec.user.setTimeZone(timeZone)
        const {toMillis, dayKey, dayText, calendarDateText} = lib()
        const values = inputs()
        return {
            local: toMillis(values.local),
            day: toMillis(values.day),
            iso: toMillis(values.iso),
            key: dayKey(values.iso),
            read: dayText(values.iso),
            calendar: calendarDateText(midnight)
        }
    },
    then({offset, isoDay, local, day, iso: millis, key, read, calendar}) {
        local == iso - offset
        day == midnight - offset
        millis == iso
        key == isoDay
        read == (isoDay === "2026-01-02" ? "2 Jan 2026" : "1 Jan 2026")
        calendar == "2026-01-02"
    },
    cleanup() {
        ec.user.setTimeZone("UTC")
    }
})

feature("nowMillis is the effective time, and active and rowInEffect read [fromDate, thruDate) and refuse what is not a time", {
    when() {
        const {nowMillis, active, rowInEffect} = lib()
        const at = Date.UTC(2025, 5, 1)
        ec.user.setEffectiveTime(at)
        const open = {fromDate: null, thruDate: null}
        const started = {fromDate: String(at - hour), thruDate: String(at + hour)}
        const later = {fromDate: String(at + 1), thruDate: null}
        const ended = {fromDate: null, thruDate: String(at)}
        const newer = {fromDate: String(at - 1), thruDate: null}
        const throws = fn => {
            try {
                fn()
                return false
            } catch (_) {
                return true
            }
        }
        return {
            now: nowMillis(),
            at,
            states: [open, started, later, ended].map(row => active(row)),
            atLater: active(later, at + 2),
            badDate: throws(() => active(open, "xyz")),
            badRow: throws(() => active({fromDate: "xyz"})),
            latest: rowInEffect([started, newer, later, ended]) === newer,
            ranked: rowInEffect([started, newer], null, row => (row === started ? 1 : 0)) === started,
            none: rowInEffect([later, ended])
        }
    },
    then({now, at, states, atLater, badDate, badRow, latest, ranked, none}) {
        now == at
        assert.deepEqual(states, [true, true, false, false])
        atLater == true
        badDate == true
        badRow == true
        latest == true
        ranked == true
        none == null
    },
    cleanup() {
        ec.user.setEffectiveTime(null)
    }
})

feature("lists and maps: unique, pick, map, json, page and pageList", {
    expect() {
        const {unique, pick, map, json, pageList} = lib()
        assert.deepEqual(unique([null, "", "a", "b", "a", 0, 0, undefined]), ["a", "b", 0])
        assert.deepEqual(unique(null), [])
        assert.deepEqual(pick({a: 1, b: null, c: 3}, ["a", "b", "d"]), {a: 1, b: null})
        assert.deepEqual(map(null), {})
        assert.deepEqual(json('{"a":[1]}'), {a: [1]})
        json("", "none") == "none"
        json("not json", "none") == "none"
        const list = Array.from({length: 45}, (_, index) => index)
        const last = pageList(list, {pageSize: 10, pageIndex: 9}, "items")
        assert.deepEqual(last.items, [40, 41, 42, 43, 44])
        last.itemsPageIndex == 4
        last.itemsPageMaxIndex == 4
        last.itemsPageRangeLow == 41
        pageList(list, {}, "items", {pageSize: 25}).itemsPageSize == 25
        pageList(list, {}, "items").itemsPageSize == 20
        pageList(list, {pageSize: 500}, "items").itemsPageSize == 100
        pageList(list, {pageNoLimit: "true"}, "items", {noLimitCap: 40}).items.length == 40
    }
})

feature("entity reads turn authorization off, and enumText and statusText answer the description, else the id", {
    when() {
        const {find, one, oneWith, rows, rowsIn, map, enumText, statusText, page} = lib()
        const key = {enumId: "ENTCO_LESS"}
        const found = page(
            find("moqui.basic.Enumeration", {enumTypeId: "ComparisonOperator"}).orderBy("enumId"),
            {pageSize: 2},
            "operators",
            3
        )
        return {
            type: one("moqui.basic.Enumeration", key)?.enumTypeId,
            plain: map(one("moqui.basic.Enumeration", key)).description,
            matched: oneWith("moqui.basic.Enumeration", key, {enumTypeId: "ComparisonOperator"})?.enumId,
            otherType: oneWith("moqui.basic.Enumeration", key, {enumTypeId: "Other"}),
            missingValue: oneWith("moqui.basic.Enumeration", key, {enumTypeId: null}),
            operators: rows("moqui.basic.Enumeration", {enumTypeId: "ComparisonOperator"}).length,
            pair: rowsIn("moqui.basic.Enumeration", "enumId", ["ENTCO_LESS", "ENTCO_GREATER", "NO_SUCH"]).length,
            none: rowsIn("moqui.basic.Enumeration", "enumId", []).length,
            enums: [enumText("ENTCO_LESS"), enumText("NO_SUCH_ENUM"), enumText(null)],
            statuses: [statusText("VrsOpen"), statusText("NO_SUCH_STATUS"), statusText("")],
            pageRows: found.operators.length,
            pageMax: found.operatorsPageMaxIndex
        }
    },
    then({type, plain, matched, otherType, missingValue, operators, pair, none, enums, statuses, pageRows, pageMax}) {
        type == "ComparisonOperator"
        plain == "less"
        matched == "ENTCO_LESS"
        otherType == null
        missingValue == null
        operators > 5
        pair == 2
        none == 0
        assert.deepEqual(enums, ["less", "NO_SUCH_ENUM", ""])
        assert.deepEqual(statuses, ["Open", "NO_SUCH_STATUS", ""])
        pageRows == 2
        pageMax == 1
    }
})

feature("refusals and calls: refusal, denied, reasonCode, check, call, probe and errorsError", {
    when() {
        const {refusal, denied, reasonCode, check, call, probe, errorsError} = lib()
        const thrown = fn => {
            try {
                fn()
                return null
            } catch (error) {
                return error
            }
        }
        const deniedError = denied("PERMISSION_DENIED: X is required")
        const username = ec.user.username
        ec.user.internalLoginUser("john.doe")
        // A real inheritable screen grant covers the service and its probe.
        ec.artifactExecution.push("component://tools/screen/System.xml", "AT_XML_SCREEN", "AUTHZA_ALL", true)
        let echoed, failed
        try {
            echoed = call("org.moqui.impl.BasicServices.echo#Data", {textIn1: "a"})
            failed = thrown(() => probe("org.moqui.impl.BasicServices.echo#Data", {numberIn: "not a number"}))
        } finally {
            ec.artifactExecution.pop()
            if (username) ec.user.internalLoginUser(username)
            else ec.user.logoutUser()
        }
        const leftErrors = ec.message.hasError()
        ec.message.addError("SOMETHING_WRONG: the error")
        const collected = errorsError().message
        ec.message.clearErrors()
        return {
            answer: refusal("NOT_OPEN", "It is closed", {rowCount: 0}),
            bare: refusal("NOT_OPEN", "It is closed", null),
            reason: deniedError.reason,
            marked: !!deniedError.moquiRefusal,
            codes: [reasonCode(deniedError), reasonCode({message: "OTHER: x"}), reasonCode(new Error("plain")), reasonCode(null)],
            passes: check(() => true),
            fails: check(() => {
                throw deniedError
            }),
            unnamed: check(() => {
                throw new Error("plain")
            }).reasonCode,
            echoed: echoed.textOut1,
            failed: failed != null,
            leftErrors,
            collected
        }
    },
    then({answer, bare, reason, marked, codes, passes, fails, unnamed, echoed, failed, leftErrors, collected}) {
        assert.deepEqual(answer, {applied: false, reasonCode: "NOT_OPEN", reason: "It is closed", rowCount: 0})
        assert.deepEqual(bare, {applied: false, reasonCode: "NOT_OPEN", reason: "It is closed"})
        reason == "PERMISSION_DENIED"
        marked == true
        assert.deepEqual(codes, ["PERMISSION_DENIED", "OTHER", null, null])
        assert.deepEqual(passes, {allowed: true, reasonCode: null})
        assert.deepEqual(fails, {allowed: false, reasonCode: "PERMISSION_DENIED"})
        unnamed == "PERMISSION_DENIED"
        echoed == "a"
        failed == true
        leftErrors == false
        collected.includes("SOMETHING_WRONG")
    }
})

feature("checked reads keep the key, match and empty-set semantics of the script helpers", {
    given() { ec.artifactExecution.disableAuthz() },
    cleanup() { ec.artifactExecution.enableAuthz() },
    expect() {
        const {checkedFind, checkedOne, checkedOneWith, checkedRows, checkedRowsIn} = lib()
        const entity = "moqui.basic.Enumeration"
        const key = {enumId: "ENTCO_LESS"}
        const comparison = {enumTypeId: "ComparisonOperator"}
        checkedFind(entity, key).count() == 1
        checkedOne(entity, key)?.enumTypeId == "ComparisonOperator"
        checkedOneWith(entity, key, comparison)?.enumId == key.enumId
        checkedOneWith(entity, key, {enumTypeId: null}) == null
        checkedRows(entity, comparison).length > 5
        checkedRowsIn(entity, "enumId", ["ENTCO_LESS", "ENTCO_GREATER"], comparison).length == 2
        checkedRowsIn(entity, "enumId", []).length == 0
    }
})

feature("checked calls refuse an ungranted write, a refused probe restores the caller's error frame, and an unchecked call writes", {
    when() {
        const {call, probe, checkedCall, checkedProbe, checkedOne, uncheckedCall, uncheckedProbe} = lib()
        const userId = "SPEC_SCRIPT_RESTRICTED"
        const username = ec.user.username
        const testId = "SPEC_SCRIPT_PROBE"
        const disabled = ec.artifactExecution.disableAuthz()
        const change = fn => {
            try {
                fn("create#moqui.test.TestEntity", {testId})
                return false
            } catch (_) {
                return true
            }
        }
        try {
            ec.entity.makeValue("moqui.security.UserAccount").setAll({userId, username: userId}).createOrUpdate()
            ec.user.internalLoginUser(userId)
            ec.artifactExecution.enableAuthz()
            let readRefused = false
            try {
                checkedOne("moqui.basic.Enumeration", {enumId: "ENTCO_LESS"})
            } catch (error) {
                readRefused = String(error).includes("not authorized")
            }
            ec.message.clearErrors()
            const refused = change(checkedCall)
            ec.message.clearErrors()
            const defaultRefused = change(call)
            ec.message.clearErrors()
            ec.message.addError("outer")
            const blocked = change(checkedProbe)
            const defaultBlocked = change(probe)
            const errors = ec.message.getErrorsString().trim()
            ec.message.clearErrors()
            const stored = () => ec.entity.find("moqui.test.TestEntity").condition("testId", testId).disableAuthz().one()
            const written = !!stored()
            // the service's own checked write, as the user, with authorization on again after it
            uncheckedProbe("create#moqui.test.TestEntity", {testId, testMedium: "made"})
            uncheckedCall("update#moqui.test.TestEntity", {testId, testMedium: "changed"})
            const unchecked = {medium: stored()?.testMedium, by: ec.user.userId, off: ec.artifactExecution.authzDisabled()}
            return {readRefused, refused, defaultRefused, blocked, defaultBlocked, errors, written, unchecked}
        } finally {
            ec.message.clearErrors()
            ec.artifactExecution.disableAuthz()
            if (username) ec.user.internalLoginUser(username)
            else ec.user.logoutUser()
            ec.entity.find("moqui.test.TestEntity").condition("testId", testId).deleteAll()
            ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
            if (!disabled) ec.artifactExecution.enableAuthz()
        }
    },
    then({readRefused, refused, defaultRefused, blocked, defaultBlocked, errors, written, unchecked}) {
        readRefused == true
        refused == true
        defaultRefused == true
        blocked == true
        defaultBlocked == true
        errors == "outer"
        written == false
        unchecked == {medium: "changed", by: "SPEC_SCRIPT_RESTRICTED", off: false}
    }
})
