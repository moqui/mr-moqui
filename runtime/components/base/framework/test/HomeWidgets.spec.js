// An app home's pins and recent records (plans/archive/MR-Upgrade-Framework.md, Round 2; org.moqui.ui.HomeServices): a saved find's pin
// has the count its list gives as the user, none when the list's always-actions refuse it, and the counts are kept a minute; a
// recent record is kept once a minute without its credential-like parameters, the latest 50, and listed only while its screen
// still shows it to the user (a user whose entity access comes from a screen grant, under an entity filter: not another
// organization's record, nor one deleted, nor one behind a denied screen, whose refusal keeps no failure row) and only for them;
// the home's widgets draw as links in the terminal's render, an empty one as None yet under its title; the palette's Recent lists
// the same records under an apps root.
// Run: ./moq test framework --spec HomeWidgets
const ROOT = "component://framework/test/screen/HomeRoot.xml"
const APPS = "component://framework/test/screen/HomeApps.xml"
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
const SPEC_USER = "HW_SPEC_USER"
const PRIVATE = "component://framework/test/screen/HomePrivate.xml"
function make(entity, fields) { ec.entity.makeValue(entity).setAll(fields).create() }
// a user whose only grant is the home's screens (inherited: no entity grant of their own), under an entity filter on the test
// rows (value A, their organization), and denied the private screen
function securityData() {
    const now = ec.user.nowTimestamp
    make("moqui.security.UserAccount", {userId: SPEC_USER, username: "hw.spec", userFullName: "Home widgets spec"})
    make("moqui.security.UserGroup", {userGroupId: "HW_SPEC_GROUP", description: "Home widgets spec"})
    make("moqui.security.UserGroupMember", {userGroupId: "HW_SPEC_GROUP", userId: SPEC_USER, fromDate: now})
    make("moqui.security.ArtifactGroup", {artifactGroupId: "HW_SPEC_SCREENS", description: "Home widgets spec screens"})
    make("moqui.security.ArtifactGroupMember", {artifactGroupId: "HW_SPEC_SCREENS", artifactName: ROOT, artifactTypeEnumId: "AT_XML_SCREEN",
        inheritAuthz: "Y", nameIsPattern: "N"})
    make("moqui.security.ArtifactAuthz", {artifactAuthzId: "HW_SPEC_AUTHZ", userGroupId: "HW_SPEC_GROUP", artifactGroupId: "HW_SPEC_SCREENS",
        authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL"})
    make("moqui.security.EntityFilterSet", {entityFilterSetId: "HW_SPEC_SET", description: "Home widgets spec organization"})
    make("moqui.security.EntityFilter", {entityFilterId: "HW_SPEC_F1", entityFilterSetId: "HW_SPEC_SET", entityName: "spec.home.FilteredRecord",
        filterMap: "({ organizationId: 'HW_ORG_A' })"})
    make("moqui.security.ArtifactAuthzFilter", {artifactAuthzId: "HW_SPEC_AUTHZ", entityFilterSetId: "HW_SPEC_SET"})
    make("moqui.security.ArtifactGroup", {artifactGroupId: "HW_SPEC_PRIVATE", description: "Home widgets spec private screen"})
    make("moqui.security.ArtifactGroupMember", {artifactGroupId: "HW_SPEC_PRIVATE", artifactName: PRIVATE, artifactTypeEnumId: "AT_XML_SCREEN",
        inheritAuthz: "Y", nameIsPattern: "N"})
    make("moqui.security.ArtifactAuthz", {artifactAuthzId: "HW_SPEC_DENY", userGroupId: "HW_SPEC_GROUP", artifactGroupId: "HW_SPEC_PRIVATE",
        authzTypeEnumId: "AUTHZT_DENY", authzActionEnumId: "AUTHZA_ALL"})
}
function clearSecurity() {
    ec.entity.find("moqui.security.ArtifactAuthzFilter").condition("artifactAuthzId", "HW_SPEC_AUTHZ").deleteAll()
    ec.entity.find("moqui.security.EntityFilter").condition("entityFilterId", "HW_SPEC_F1").deleteAll()
    ec.entity.find("moqui.security.EntityFilterSet").condition("entityFilterSetId", "HW_SPEC_SET").deleteAll()
    ec.entity.find("moqui.security.ArtifactAuthz").condition("artifactAuthzId", "in", ["HW_SPEC_AUTHZ", "HW_SPEC_DENY"]).deleteAll()
    ec.entity.find("moqui.security.ArtifactGroupMember").condition("artifactGroupId", "in", ["HW_SPEC_SCREENS", "HW_SPEC_PRIVATE"]).deleteAll()
    ec.entity.find("moqui.security.ArtifactGroup").condition("artifactGroupId", "in", ["HW_SPEC_SCREENS", "HW_SPEC_PRIVATE"]).deleteAll()
    ec.entity.find("moqui.security.UserGroupMember").condition("userId", SPEC_USER).deleteAll()
    ec.entity.find("moqui.security.UserGroup").condition("userGroupId", "HW_SPEC_GROUP").deleteAll()
    ec.entity.find("moqui.security.ArtifactAuthzFailure").condition("userId", SPEC_USER).deleteAll()
    ec.entity.find(RECENT).condition("userId", SPEC_USER).deleteAll()
    ec.entity.find("moqui.security.UserAccount").condition("userId", SPEC_USER).deleteAll()
}
function clear() {
    for (const id of ["HW_APPLES", "HW_PEARS", "HW_GUARD", "HW_GONE"]) {
        ec.entity.find("moqui.screen.form.FormListFindUser").condition("formListFindId", id).deleteAll()
        ec.entity.find("moqui.screen.form.FormListFindField").condition("formListFindId", id).deleteAll()
        ec.entity.find("moqui.screen.form.FormListFind").condition("formListFindId", id).deleteAll()
    }
    ec.entity.find("moqui.test.TestEntity").condition("testId", "like", "HW%").deleteAll()
    ec.entity.find("spec.home.FilteredRecord").condition("recordId", "like", "HW%").deleteAll()
    ec.entity.find(RECENT).condition("appName", "homeSpec").deleteAll()
    ec.cache.getCache("moqui.home.pin.counts").clear()
    ec.cache.getCache("moqui.home.recent.visible").clear()
    clearSecurity()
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
            // the records of the recent list: two of the user's organization, one of another, one behind the denied screen
            for (const [recordId, organizationId] of [["HW1", "HW_ORG_A"], ["HW2", "HW_ORG_A"], ["HW3", "HW_ORG_B"], ["HW5", "HW_ORG_A"]]) {
                make("spec.home.FilteredRecord", {recordId, organizationId, title: "Record " + recordId})
            }
            securityData()
            savedFind("HW_APPLES", ITEMS, "Apples", "apple")
            make("moqui.screen.form.FormListFindUser", {formListFindId: "HW_APPLES", userId: SPEC_USER})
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

feature("a recent record is listed while its screen shows it to the user: not another organization's, one deleted, one behind a denied screen or another user's, nor a stored transition path, which runs nothing; a refusal keeps no failure row", {
    when() {
        ec.user.internalLoginUser("hw.spec")
        try {
            // as the user, authorization on: the services by ALL_USERS, the screens and their entity reads by the group's screen grant
            const note = (recordId, screenPath, more) => ec.service.sync().name(HOME + ".note#RecentRecord").parameters(Object.assign({
                recordEntity: "spec.home.FilteredRecord", recordId, recordTitle: "Item " + recordId, screenPath,
                screenParameters: JSON.stringify({recordId, peekId: "x", password: "p", resetCode: "r", apiToken: "t"})}, more)).call() || {}
            const listed = () => Array.from(ec.service.sync().name(HOME + ".get#RecentRecords").parameters({app: "homeSpec", screenRoot: ROOT})
                .call()?.records || []).map(record => record.recordId).sort().join(",")
            const first = note("HW1", "homeSpec/Item/Detail").written
            const again = note("HW1", "homeSpec/Item/Detail").written
            note("HW2", "homeSpec/Item/Detail")
            note("HW3", "homeSpec/Item/Detail")
            note("HW5", "homeSpec/Private")
            const undefinedEntity = note("X", "homeSpec/Item", {recordEntity: "no.such.Entity"}).written
            const badPath = note("HW2", "homeSpec/../x").written
            // a path that is a transition (apps.xml's recentRecord) is refused as it is noted
            const transitionNoted = note("HW2", "recentRecord").written
            // one stored anyway (an app not under the webroot) is never rendered: its transition runs nothing
            asAdmin(() => make(RECENT, {userId: SPEC_USER, recordEntityName: "spec.home.FilteredRecord", recordId: "HW1T",
                appName: "homeSpec", screenPath: "Item/markSeen", screenParameters: JSON.stringify({recordId: "HW1"}), title: "A transition",
                lastViewedDate: ec.user.nowTimestamp, viewCount: 1}))
            // another user's row of the app
            asAdmin(() => make(RECENT, {userId: "EX_JOHN_DOE_NOT", recordEntityName: "spec.home.FilteredRecord", recordId: "HW2",
                appName: "homeSpec", screenPath: "Item/Detail", screenParameters: JSON.stringify({recordId: "HW2"}), title: "Theirs",
                lastViewedDate: ec.user.nowTimestamp, viewCount: 1}))
            const failures = () => asAdmin(() => Number(ec.entity.find("moqui.security.ArtifactAuthzFailure").condition("userId", SPEC_USER).count()))
            const failuresBefore = failures()
            const before = listed()
            const failuresAfter = failures()
            // the palette's Recent: the same records under the apps root, by the same kept checks; an app not under it is none
            asAdmin(() => make(RECENT, {userId: SPEC_USER, recordEntityName: "spec.home.FilteredRecord", recordId: "HW1X", appName: "otherSpec",
                screenPath: "Item/Detail", screenParameters: JSON.stringify({recordId: "HW1"}), title: "Elsewhere",
                lastViewedDate: ec.user.nowTimestamp, viewCount: 1}))
            const shell = Array.from(ec.service.sync().name(HOME + ".get#ShellRecentRecords").parameters({appsRoot: APPS}).call()?.records || [])
                .map(record => record.app + ":" + record.recordId + ":" + record.path).sort().join(",")
            // an app's root by its name under the apps root: the screen named, not its default subscreen, through a no-sub-path
            // wrapper; none for a transition
            const locations = [ec.screen.pathLocation(APPS, "homeSpec"), ec.screen.pathLocation(APPS, "nope"),
                ec.screen.pathLocation(ROOT, "Item/markSeen"), ec.screen.pathLocation(ROOT, "Item"), ec.screen.pathLocation(APPS, "wrapped")]
            asAdmin(() => ec.entity.find("spec.home.FilteredRecord").condition("recordId", "HW2").deleteAll())
            ec.cache.getCache("moqui.home.recent.visible").clear()
            const after = listed()
            const kept = asAdmin(() => ec.entity.find(RECENT).condition({userId: SPEC_USER, recordEntityName: "spec.home.FilteredRecord", recordId: "HW1"}).one())
            // the render the check uses: screensOnly answers 404 for the transition and runs nothing, as fenced as it is
            const direct = asAdmin(() => ec.screen.render({rootScreen: ROOT, screenPath: "Item/markSeen", parameters: {recordId: "HW1"},
                fenced: true, screensOnly: true}).status)
            ec.message.clearErrors()
            const marked = asAdmin(() => Number(ec.entity.find("moqui.test.TestEntity").condition("testId", "like", "HWT_%").count()))
            const errors = ec.message.getErrorsString()
            return {first, again, undefinedEntity, badPath, transitionNoted, marked, direct, before, after, failuresBefore, failuresAfter,
                parameters: kept?.screenParameters, viewCount: Number(kept?.viewCount), errors, shell, locations}
        } finally {
            ec.message.clearErrors()
            ec.user.internalLoginUser("john.doe")
        }
    },
    then({first, again, undefinedEntity, badPath, transitionNoted, marked, direct, before, after, failuresBefore, failuresAfter, parameters, viewCount, errors, shell, locations}) {
        first === true && again === false
        undefinedEntity === false && badPath === false
        transitionNoted === false
        marked === 0
        direct === 404
        before === "HW1,HW2"
        shell === "homeSpec:HW1:Item/Detail,homeSpec:HW2:Item/Detail"
        locations[0] === ROOT && locations[1] === null && locations[2] === null
        locations[3] === "component://framework/test/screen/HomeItem.xml" && locations[4] === locations[3]
        after === "HW1"
        failuresAfter === failuresBefore
        parameters === JSON.stringify({recordId: "HW1"})
        viewCount === 1
        !errors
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

feature("the home's widgets draw as the user's pins and recent records in the terminal's render, and an empty one says None yet", {
    when() {
        // The user's recent record is checked by rendering its screen under the same app grant.
        ec.user.internalLoginUser("hw.spec")
        try {
            asAdmin(() => ec.entity.find(RECENT).condition("userId", SPEC_USER).deleteAll())
            ec.cache.getCache("moqui.home.recent.visible").clear()
            call("note#RecentRecord", {recordEntity: "spec.home.FilteredRecord", recordId: "HW1", recordTitle: "Apple one",
                screenPath: "homeSpec/Item/Detail", screenParameters: {recordId: "HW1"}})
            return ec.screen.makeTest().rootScreen(ROOT).renderMode("tui").render("Home", {}, "get")
        } finally {
            ec.message.clearErrors()
            ec.user.internalLoginUser("john.doe")
        }
    },
    then(out) {
        (out.errorMessages || []).length === 0
        out.output.includes('"text":"Apples 3"')
        out.output.includes('"text":"Apple one"')
        out.output.includes("formListFindId=HW_APPLES")
        // an empty widget says so under its title; the others, with their links, do not
        out.output.includes('"text":"Nothing pinned"')
        out.output.split('"text":"None yet"').length === 2
    }
})

// The palette's Recent through its transition (apps.xml recentRecords): 401 without a user; with one, the records under the
// apps root the transition is on (its screen's location), here the gallery's Detail of an enumeration.
feature("/apps/recentRecords answers 401 without a user, and the user's records of the apps under the root it is on", {
    when() {
        const render = () => ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml").render("apps/recentRecords", {}, "get")
        const clearMine = () => asAdmin(() => ec.entity.find(RECENT).condition("userId", ec.user.userId).deleteAll())
        clearMine()
        try {
            call("note#RecentRecord", {recordEntity: "moqui.basic.Enumeration", recordId: "STT_INTERNAL", recordTitle: "Internal",
                screenPath: "gallery/Detail", screenParameters: {enumId: "STT_INTERNAL"}})
            const listed = render()
            ec.user.logoutUser()
            let refused = null
            try { refused = render() } finally { ec.user.internalLoginUser("john.doe") }
            return {records: Array.from(listed.jsonObject?.records ?? []), errors: listed.errorMessages.length, status: refused.status}
        } finally {
            ec.message.clearErrors()
            clearMine()
        }
    },
    then({records, errors, status}) {
        errors === 0
        records.length === 1 && records[0].app === "gallery" && records[0].recordId === "STT_INTERNAL" && records[0].path === "Detail"
        records[0].parameters.enumId === "STT_INTERNAL"
        status === 401
    }
})
