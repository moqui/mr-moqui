// An app home's pins and recent records (plans/MR-Upgrade-Framework.md, Round 2; org.moqui.ui.HomeServices): a saved find's pin
// has the count its list gives as the user, none when the list's always-actions refuse it, and the counts are kept a minute; a
// recent record is kept once a minute, the latest 50, and listed only while the user may still read it and only for them; the
// home's widgets draw as links in the terminal's render.
// Run: ./moq test framework --spec HomeWidgets
const ROOT = "component://framework/test/screen/HomeRoot.xml"
const ITEMS = "component://framework/test/screen/HomeItems.xml.form_list$ItemList"
const GUARDED = "component://framework/test/screen/HomeGuarded.xml.form_list$GuardedList"
const HOME = "org.moqui.ui.HomeServices"
const RECENT = "moqui.screen.UserRecentRecord"

// a service of the home as the user, with authorization off for the test entity (an app's artifact groups would give it)
function call(verb, parameters) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return ec.service.sync().name(HOME + "." + verb).parameters(parameters).call() || {}
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function asAdmin(body) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try { return body() } finally { if (!wasDisabled) ec.artifactExecution.enableAuthz() }
}
function savedFind(id, location, description, medium) {
    ec.entity.makeValue("moqui.screen.form.FormListFind").setAll({formListFindId: id, formLocation: location, description}).create()
    ec.entity.makeValue("moqui.screen.form.FormListFindField").setAll({formListFindId: id, fieldName: "testMedium", fieldValue: medium,
        fieldOperator: "contains"}).create()
    ec.entity.makeValue("moqui.screen.form.FormListFindUser").setAll({formListFindId: id, userId: ec.user.userId}).create()
}
function clear() {
    for (const id of ["HW_APPLES", "HW_PEARS", "HW_GUARD", "HW_GONE"]) {
        ec.entity.find("moqui.screen.form.FormListFindUser").condition("formListFindId", id).deleteAll()
        ec.entity.find("moqui.screen.form.FormListFindField").condition("formListFindId", id).deleteAll()
        ec.entity.find("moqui.screen.form.FormListFind").condition("formListFindId", id).deleteAll()
    }
    ec.entity.find("moqui.test.TestEntity").condition("testId", "like", "HW%").deleteAll()
    ec.entity.find(RECENT).condition("appName", "homeSpec").deleteAll()
    ec.cache.getCache("moqui.home.pin.counts").clear()
}
const pinsOf = () => Array.from(call("get#SavedFindPins", {screenRoot: ROOT, under: "component://framework/test/screen/Home"}).pins || [])

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        asAdmin(() => {
            clear()
            for (const [testId, testMedium] of [["HW1", "home apple one"], ["HW2", "home apple two"], ["HW3", "home pear"]]) {
                ec.entity.makeValue("moqui.test.TestEntity").setAll({testId, testMedium}).create()
            }
            savedFind("HW_APPLES", ITEMS, "Apples", "apple")
            savedFind("HW_PEARS", ITEMS, "Pears", "pear")
            savedFind("HW_GUARD", GUARDED, "Guarded", "apple")
            // a find of a form in no screen under the root: no pin
            savedFind("HW_GONE", "component://framework/test/screen/HomeNowhere.xml.form_list$ItemList", "Gone", "apple")
        })
    },
    cleanupSpec() {
        asAdmin(() => clear())
        ec.user.setPreference("HOME_SPEC_REFUSE", null)
    }
})

feature("a saved find's pin counts the rows its list gives as the user, by description, and the find of no screen under the root is none", {
    when() { return {pins: pinsOf()} },
    then({pins}) {
        pins.map(pin => pin.formListFindId).join(",") === "HW_APPLES,HW_GUARD,HW_PEARS"
        pins[0].path === "Items" && pins[0].formName === "ItemList" && pins[0].label === "Apples"
        pins[0].count === 2
        pins[2].count === 1
        pins[1].path === "Guarded" && pins[1].count === 2
    }
})

feature("the counts are kept a minute; a list whose always-actions refuse the user has no count, once the kept ones are dropped", {
    when() {
        // a new row is not counted while the user's counts are kept
        asAdmin(() => ec.entity.makeValue("moqui.test.TestEntity").setAll({testId: "HW4", testMedium: "home apple four"}).create())
        const kept = pinsOf()
        ec.user.setPreference("HOME_SPEC_REFUSE", "Y")
        ec.cache.getCache("moqui.home.pin.counts").clear()
        const refused = pinsOf()
        ec.user.setPreference("HOME_SPEC_REFUSE", null)
        return {kept, refused}
    },
    then({kept, refused}) {
        kept[0].count === 2
        refused[0].count === 3
        refused[1].formListFindId === "HW_GUARD" && refused[1].count === null
    }
})

feature("a recent record is kept once a minute; one the user can no longer read, and another user's, are not", {
    when() {
        const first = call("note#RecentRecord", {recordEntity: "moqui.test.TestEntity", recordId: "HW1", recordTitle: "Apple one",
            screenPath: "homeSpec/Items/Detail", screenParameters: JSON.stringify({testId: "HW1", peekId: "x"})}).written
        const again = call("note#RecentRecord", {recordEntity: "moqui.test.TestEntity", recordId: "HW1", recordTitle: "Apple one",
            screenPath: "homeSpec/Items/Detail", screenParameters: JSON.stringify({testId: "HW1"})}).written
        call("note#RecentRecord", {recordEntity: "moqui.test.TestEntity", recordId: "HW2", recordTitle: "Apple two",
            screenPath: "homeSpec/Items/Detail", screenParameters: {testId: "HW2"}})
        // not kept: an entity not defined, a path that is not of screen names
        const undefinedEntity = call("note#RecentRecord", {recordEntity: "no.such.Entity", recordId: "X", screenPath: "homeSpec/Items"}).written
        const badPath = call("note#RecentRecord", {recordEntity: "moqui.test.TestEntity", recordId: "HW3", screenPath: "homeSpec/../x"}).written
        // another user's row of the app
        asAdmin(() => ec.entity.makeValue(RECENT).setAll({userId: "EX_JOHN_DOE_NOT", recordEntity: "moqui.test.TestEntity", recordId: "HW3",
            appName: "homeSpec", screenPath: "Items", title: "Theirs", lastViewedDate: ec.user.nowTimestamp, viewCount: 1}).create())
        const before = Array.from(call("get#RecentRecords", {app: "homeSpec"}).records || [])
        asAdmin(() => ec.entity.find("moqui.test.TestEntity").condition("testId", "HW2").deleteAll())
        const after = Array.from(call("get#RecentRecords", {app: "homeSpec"}).records || [])
        return {first, again, undefinedEntity, badPath, before, after}
    },
    then({first, again, undefinedEntity, badPath, before, after}) {
        first === true && again === false
        undefinedEntity === false && badPath === false
        before.map(record => record.recordId).sort().join(",") === "HW1,HW2"
        before.find(record => record.recordId === "HW1").path === "Items/Detail"
        before.find(record => record.recordId === "HW1").title === "Apple one"
        JSON.stringify(before.find(record => record.recordId === "HW1").parameters) === JSON.stringify({testId: "HW1"})
        after.map(record => record.recordId).join(",") === "HW1"
    }
})

feature("a user keeps the latest 50 records", {
    when() {
        for (let n = 0; n < 52; n++) {
            call("note#RecentRecord", {recordEntity: "moqui.test.TestEntity", recordId: "HWN" + n, screenPath: "homeSpec/Items"})
        }
        return {count: asAdmin(() => Number(ec.entity.find(RECENT).condition("userId", ec.user.userId).count()))}
    },
    then({count}) {
        count === 50
    }
})

feature("the home's widgets draw as the user's pins and recent records in the terminal's render", {
    when() {
        asAdmin(() => ec.entity.find(RECENT).condition("userId", ec.user.userId).deleteAll())
        call("note#RecentRecord", {recordEntity: "moqui.test.TestEntity", recordId: "HW1", recordTitle: "Apple one", screenPath: "homeSpec/Items"})
        const wasDisabled = ec.artifactExecution.disableAuthz()
        try {
            return ec.screen.makeTest().rootScreen(ROOT).renderMode("tui").render("Home", {}, "get")
        } finally {
            ec.message.clearErrors()
            if (!wasDisabled) ec.artifactExecution.enableAuthz()
        }
    },
    then(out) {
        (out.errorMessages || []).length === 0
        out.output.includes('"text":"Apples 3"')
        out.output.includes('"text":"Apple one"')
        out.output.includes("formListFindId=HW_APPLES")
    }
})
