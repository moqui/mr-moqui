/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

// The custom fields defined for an entity (org.moqui.impl.CustomFieldServices, docs/data/Custom-Fields.md): who defines
// what, the checks of a definition and of a value, what a form gives back, and that only a service calls the value services.
// The test app (test/screen/CustomFieldsApp.xml, test/MoquiConf.xml) manages one screen for the users of CUSTOM_FIELD_TEST,
// and test/screen/CustomFieldsForms.xml has the forms that are posted.
// Run: ./moq test tools --spec CustomFields
const ENTITY = "moqui.test.TestCustomLocked"
const HERE = "customFieldsTest/Record"
const SERVICES = "org.moqui.impl.CustomFieldServices."
const TEST = "org.moqui.customfieldtest.CustomFieldTestServices."
const PASSWORD = "Custom-fields-9!"

function sys(run) {
    ec.artifactExecution.disableAuthz()
    try { return run() } finally { ec.artifactExecution.enableAuthz() }
}
// a call's result and its errors, by field for the ones of a field
function attempt(name, parameters) {
    ec.message.pushErrors()
    try {
        const out = sys(() => ec.service.sync().name(name).parameters(parameters).requireNewTransaction(true).call()) || {}
        const fields = Object.fromEntries(ec.message.validationErrors.map(error => [error.field, error.message]))
        return Object.assign({errors: ec.message.errors.join(" | "), fields, said: Array.from(ec.message.messages).pop()}, out)
    } catch (error) {
        return {errors: String(error.message ?? error), fields: {}}
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
const define = fields => attempt(SERVICES + "store#CustomField", Object.assign({entityName: ENTITY, screens: [HERE]}, fields))
// Who calls the value services, which do not check the record, as "<file>#<service or transition>", each with its check: that
// the user may see the record, or change it, before the call.
const CALLERS = {
    "component://tools/test/service/org/moqui/customfieldtest/CustomFieldTestServices.xml#store#Record": "the record is there (a test's service)",
    "component://tools/test/service/org/moqui/customfieldtest/CustomFieldTestServices.xml#get#Record": "none: the test reads its own records",
    "component://mr-boss/service/ironstone/shared/RecordFields.js#store#CustomFieldValues": "the place's requireChange, the rule of the record's own changes",
    "component://mr-boss/service/ironstone/projects/WorkItemCustom.js#store#CustomFieldValues": "update#WorkItem's get#TaskAccess, or the item create#WorkItem just made",
    "component://mr-mantle/service/mantle/work/WorkCustomFields.js#store#CustomFieldValues": "create#Task's own new task, or the row that an import made or changes",
    "component://mr-boss/service/ironstone/projects/WorkItemCopy.js#get#CustomFieldValues": "get#TaskAccess, or a sub-item the user sees",
    "component://mr-boss/service/ironstone/projects/WorkItemCopy.js#store#CustomFieldValues": "the copy that the user just made"
}
const VALUE_SERVICES = "component://framework/service/org/moqui/impl/CustomField"
// Every place in `reference` and below it that names a value service, with the service around it.
function callersIn(reference, found) {
    for (const entry of reference.getDirectoryEntries()) {
        if (entry.isDirectory()) { callersIn(entry, found); continue }
        if (!/\.(xml|js)$/.test(entry.getFileName())) continue
        const text = entry.getText() || ""
        if (!text.includes("#CustomFieldValues")) continue
        const location = String(entry.getLocation())
        if (location.startsWith(VALUE_SERVICES)) continue
        for (const match of text.matchAll(/(get|store)#CustomFieldValues/g)) {
            const around = [...text.slice(0, match.index).matchAll(/<service [^>]*?verb="(\w+)"[^>]*?noun="(\w+)"/g)].pop()
            found.add(`${location}#${around ? around[1] + "#" + around[2] : match[0]}`)
        }
    }
    return found
}
const ids = {}
const make = (name, fields) => {
    const made = define(fields)
    if (made.errors) throw new Error(`${name}: ${made.errors}`)
    ids[name] = made.customFieldId
}
const stored = id => sys(() => ec.entity.find("moqui.entity.CustomField").condition("customFieldId", id).one())
const record = testId => sys(() => ec.entity.find(ENTITY).condition("testId", testId).one())
const save = (testId, values, more) => attempt(TEST + "store#Record", Object.assign({testId, values, screenPath: HERE}, more))
const shown = (testId, more) => attempt(TEST + "get#Record", Object.assign({testId, screenPath: HERE}, more)).fieldList
const dueIndexes = () => {
    const {tableName, groupName} = ec.entity.getEntityDefinition(ENTITY)
    return sys(() => ec.entity.runSqlStatement(groupName || "transactional", `SELECT indexname FROM pg_indexes WHERE lower(tablename) = lower('${
        tableName.replace(/.*\./, "").replace(/"/g, "")}') AND indexdef LIKE '%due%'`, 9)).records.length
}
// the index is made and dropped after the commit, on another thread
function waitForIndexes(count) {
    const until = Date.now() + 5000
    while (dueIndexes() !== count && Date.now() < until) sleep(20)
    return dueIndexes()
}
// what a form of these fields posts that was opened now: the values, with what they started from
const opened = (testId, entityName) => {
    const {customFields} = sys(() => ec.entity.find(entityName).condition("testId", testId).one())
    return values => Object.assign(Object.fromEntries(Object.entries(Object.assign({}, customFields, values)).map(([key, value]) => ["customFields." + key, value])),
        {customFieldsRead: JSON.stringify(customFields)})
}
// a record with values stored as they are given, by keys with no type, as an import may
const raw = (testId, customFields, testTypeEnumId = "CftText") => sys(() => ec.entity.makeValue(ENTITY).setAll({testId, testTypeEnumId, customFields}).create())
// what each form of the page posts that is saved as it was opened, by its record or its name: every field, one with nothing as ""
function openForms() {
    const page = String(sys(() => ec.screen.makeTest().rootScreen("component://tools/test/screen/CustomFieldsForms.xml").renderMode("qvt").render("", null, null).output))
    const text = value => value.replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&")
    const found = [...page.matchAll(/:fields-initial="([^"]*)"/g)].map(match => (0, eval)(`(${text(match[1])})`))
    return Object.fromEntries(found.map(form => [form.testId || form.moquiFormName, Object.fromEntries(Object.entries(form).map(([name, value]) => [name, value ?? ""]))]))
}
let forms
const dialog = ec.screen.makeTest().baseScreenPath("apps/system/Settings/CustomFields/EditField")
// as john.doe by an access token, which is made for one purpose
function byToken(run) {
    const {accessToken} = attempt("org.moqui.impl.UserServices.create#UserAccessToken", {description: "custom fields"})
    logout()
    if (!ec.user.loginUserKey(accessToken, "git")) throw new Error("no sign-in by the token")
    try { return run() } finally { logout(); login("john.doe") }
}
const asUser = (username, run) => {
    logout(); login(username, PASSWORD)
    try { return run() } finally { logout(); login("john.doe") }
}

spec({
    setupSpec() {
        login("john.doe")
        sys(() => {
            const make = (entity, fields) => ec.entity.makeValue(entity).setAll(fields).createOrUpdate()
            make("moqui.security.UserGroup", {userGroupId: "CUSTOM_FIELD_TEST", description: "Testers"})
            make("moqui.security.ArtifactGroup", {artifactGroupId: "CUSTOM_FIELD_TEST", description: "Custom fields test"})
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: "CUSTOM_FIELD_TEST", artifactTypeEnumId: "AT_XML_SCREEN",
                artifactName: "component://tools/test/screen/CustomFieldsApp.xml", inheritAuthz: "Y"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: "CUSTOM_FIELD_TEST", userGroupId: "CUSTOM_FIELD_TEST",
                artifactGroupId: "CUSTOM_FIELD_TEST", authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
            for (const username of ["cf.manager", "cf.other"]) {
                make("moqui.security.UserAccount", {userId: username, username, userFullName: `${username} full`})
                ec.service.sync().name("org.moqui.impl.UserServices.update#PasswordInternal")
                    .parameters({userId: username, newPassword: PASSWORD, newPasswordVerify: PASSWORD}).call()
            }
            make("moqui.security.UserGroupMember", {userGroupId: "CUSTOM_FIELD_TEST", userId: "cf.manager", fromDate: "2020-01-01 00:00:00"})
            for (const testId of ["CF1", "CF2"]) make(ENTITY, {testId, testTypeEnumId: testId === "CF1" ? "CftText" : "CftDate"})
        })
    }
})

feature("an administrator defines a field of each kind, and a definition that cannot be is refused by field", {
    when() {
        make("weight", {label: "Weight", fieldTypeEnumId: "CftDecimal", minValue: "0.5", maxValue: "100", isRequired: "Y", sequenceNum: 1})
        // a default is a value or a label of an option
        make("severity", {label: "How severe?", fieldTypeEnumId: "CftChoice", sequenceNum: 2, defaultValue: "Low",
            options: [{label: "Low"}, {label: "High"}, {optionValue: "V.H", label: "Very high"}]})
        make("tags", {label: "Tags", fieldTypeEnumId: "CftChoices", sequenceNum: 3, options: [{label: "Red"}, {label: "Blue"}]})
        make("seen", {label: "Seen", fieldTypeEnumId: "CftDateTime", sequenceNum: 4})
        make("due", {label: "Due", fieldTypeEnumId: "CftDate", minValue: "2026-01-01", sequenceNum: 5, isIndexed: "Y"})
        make("link", {label: "Link", fieldTypeEnumId: "CftLink", sequenceNum: 6})
        make("owner", {label: "Owner", fieldTypeEnumId: "CftUser", sequenceNum: 7})
        make("typed", {label: "For texts", fieldKey: "typed", fieldTypeEnumId: "CftText", maxLength: 5, isRequired: "Y", sequenceNum: 8,
            typeFieldName: "testTypeEnumId", recordTypes: ["CftText"]})
        make("elsewhere", {label: "Elsewhere", fieldTypeEnumId: "CftText", isRequired: "Y", screens: ["other/Screen"], sequenceNum: 9})
        make("shared", {label: "Everywhere", fieldTypeEnumId: "CftInteger", screens: [], sequenceNum: 10})
        const wrong = {label: "Weight ${ec}", fieldKey: "Bad", fieldTypeEnumId: "CftInteger", minValue: "9", maxValue: "2", defaultValue: "x",
            limitToGroups: "Y", typeFieldName: "testMedium", recordTypes: ["CftText"]}
        const nameless = [define({fieldTypeEnumId: "CftText"}).fields, define({label: "重量", fieldTypeEnumId: "CftText"}).fields]
        return {wrong: define(wrong).fields, again: define({label: "Weight", fieldTypeEnumId: "CftText"}).fields, nameless,
            untyped: define({label: "Untyped", fieldTypeEnumId: "CftText", typeFieldName: "testTypeEnumId"}).fields,
            list: define({label: "List", fieldTypeEnumId: "CftChoice", options: [{optionValue: "a b", label: "A"}]}).fields,
            entity: define({entityName: "moqui.basic.Enumeration", label: "X", fieldTypeEnumId: "CftText"}).fields,
            severity: stored(ids.severity), weight: stored(ids.weight)}
    },
    then({wrong, again, nameless, untyped, list, entity, severity, weight}) {
        Object.keys(wrong).sort().join() == "defaultValue,fieldKey,label,maxValue,typeFieldName,userGroups"
        wrong.maxValue == "The maximum is below the minimum"
        Object.keys(nameless[0]).join() == "label" && nameless[1].fieldKey.startsWith("Give a key")
        untyped.recordTypes == "Choose the types"
        again.fieldKey.includes("another key")
        "options" in list
        "entityName" in entity
        severity.fieldKey == "howSevere" && severity.defaultValue == "low"
        weight.minValue == "0.5"
    }
})

feature("values are checked by field, and nothing is stored while one is refused", {
    when() {
        const bad = save("CF1", {"customFields.weight": "0.1", "customFields.howSevere": "none", "customFields.tags": ["red", "green"],
            "customFields.seen": "soon", "customFields.due": "2025-12-31", "customFields.link": "javascript:alert(1)", "customFields.owner": "nobody.here",
            "customFields.typed": "too long", "customFields.nothing": "x", testMedium: "left alone"}).fields
        const odd = [{"customFields.typed": {a: 1}}, {"customFields.weight": "0.1234567890123456789012345678901"}, {"customFields.due": "2026"}]
            .map(values => Object.values(save("CF1", values).fields).length)
        const untouched = record("CF1").customFields
        const noValues = save("CF1", null).errors
        // eight digits are a day, and a person is found by username
        const good = save("CF1", {"customFields.weight": "2.50", customFields: {howSevere: "V.H", tags: "red,blue"}, "customFields.due": "20261231",
            "customFields.seen": "2026-12-31T10:00:00+02:00", "customFields.owner": "john.doe", "customFields.typed": "abc"})
        const {owner} = record("CF1").customFields
        const again = save("CF1", {"customFields.weight": "2.5", "customFields.tags": "", "customFields.owner": null})
        return {bad, odd, noValues, untouched, good, isOwner: owner === ec.user.userId, again, now: record("CF1").customFields, emptied: save("CF1", {"customFields.weight": ""}).fields,
            fields: shown("CF1"), other: save("CF2", {"customFields.typed": "abc"}).fields}
    },
    then({bad, odd, noValues, untouched, good, isOwner, again, now, emptied, fields, other}) {
        Object.keys(bad).map(name => name.substring(13)).sort().join() == "due,howSevere,link,nothing,owner,seen,tags,typed,weight"
        bad["customFields.due"] == "At least 2026-01-01"
        odd.join() == "1,1,1"
        noValues.includes("has no values")
        untouched == null
        good.errors == "" && good.changedNames.length == 7 && isOwner
        again.changedNames.sort().join() == "customFields.owner,customFields.tags"
        Object.keys(now).sort().map(key => now[key]).join() == "2026-12-31,V.H,2026-12-31T08:00:00.000Z,abc,2.5"
        emptied["customFields.weight"].includes("required")
        fields.map(field => field.key).join() == "weight,howSevere,tags,seen,due,link,owner,typed,everywhere"
        fields[4].text == "2026-12-31"
        fields[1].text == "Very high" && fields[1].options.length == 3
        "customFields.typed" in other
    }
})

feature("a new record gets the defaults, and what its screen requires must be given", {
    when() {
        return {missing: save("CF2", {}, {isCreate: true}).fields, blankForm: shown(null, {recordType: "CftDate"}),
            made: save("CF2", {"customFields.weight": 3}, {isCreate: true}), now: record("CF2").customFields}
    },
    then({missing, blankForm, made, now}) {
        // the field for another type of record, and the one of another screen, are not asked for
        Object.keys(missing).join() == "customFields.weight"
        !blankForm.some(field => field.key == "typed")
        blankForm[1].value == "low"
        made.errors == "" && now.howSevere == "low"
    }
})

feature("a list finds and sorts by a custom field as its type, and shows a list field's labels", {
    when() {
        // what an html form posts of a list field: its values and their operator, or with none chosen the operator alone
        const posted = [save("CF1", {"customFields.tags": ["red", "blue"], "customFields.tags_op": "in"}).errors, record("CF1").customFields.tags,
            save("CF2", {"customFields.tags": "blue"}).errors, save("CF2", {"customFields.tags_op": "in"}).errors, record("CF2").customFields.tags]
        define({customFieldId: ids.weight, showInList: "Y", isFilter: "Y"})
        define({customFieldId: ids.tags, showInList: "Y", isFilter: "Y"})
        save("CF2", {"customFields.weight": 10})
        const list = parameters => sys(() => ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml").renderMode("csv")
            .render("apps/customFieldsTest/Record", parameters, null).output).replace("\uFEFF", "").trim().split("\n").join(" ")
        // the custom-fields widget posts the record's key and stamp, its fields and what they started from: of two forms opened
        // at once the second keeps what the first saved, and is refused what both changed
        const page = String(sys(() => ec.screen.makeTest().baseScreenPath("apps/customFieldsTest").render("Record", {testId: "CF2"}, null).output))
        const [, read] = /name="customFieldsRead"[^>]*value="([^"]*)"/.exec(page) || []
        const both = {testId: "CF2", lastUpdatedStamp: String(Number(record("CF2").lastUpdatedStamp)), customFieldsRead: String(read).replace(/&quot;/g, '"'),
            customFieldsScreen: HERE}
        const widget = [{link: "https://a.example", typed: ""}, {link: "", everywhere: 7}, {link: "https://b.example"}].map(values =>
            sys(() => ec.screen.makeTest().baseScreenPath("apps/customFieldsTest").render("Record/storeFields", Object.assign({}, both,
                Object.fromEntries(Object.entries(values).map(([key, value]) => ["customFields." + key, value]))), "post").errorMessages.join()))
        const {link, everywhere} = record("CF2").customFields
        save("CF2", {"customFields.link": null, "customFields.everywhere": null})
        return {posted, widget, link: link + everywhere, all: list({orderByField: "-customFields.weight"}),
            least: list({"customFields.weight_from": "9.5"}), tagged: list({"customFields.tags": "blue"})}
    },
    then({posted, widget, link, all, least, tagged}) {
        widget[0] == "" && widget[1] == "" && link == "https://a.example7"
        widget[2].includes("Not saved, as this changed meanwhile: Link (") && widget[2].includes("https://a.example")
        posted[0] == "" && posted[1].join() == "red,blue"
        posted[2] == "" && posted[3] == "" && posted[4] == null
        all == 'Record,Weight,Tags CF2,10, CF1,2.5,"Red, Blue"'
        least == "Record,Weight,Tags CF2,10,"
        tagged == 'Record,Weight,Tags CF1,2.5,"Red, Blue"'
    }
})

feature("two people who change one record at once keep each other's changes, on an entity without a lock", {
    when() {
        const entityName = "moqui.test.TestCustom"
        for (const [name, fields] of [["note", {label: "Note", maxLength: 9}], ["size", {label: "Size", fieldTypeEnumId: "CftInteger", isRequired: "Y"}]]) {
            make("custom " + name, Object.assign({entityName, screens: [], fieldKey: name, fieldTypeEnumId: "CftText"}, fields))
        }
        sys(() => ec.entity.makeValue(entityName).setAll({testId: "CFS", customFields: {note: "old", "size:number-integer": 1}}).create())
        const [first, second] = [opened("CFS", entityName), opened("CFS", entityName)]
        const now = () => sys(() => ec.entity.find(entityName).condition("testId", "CFS").one())
        const stamp = now().lastUpdatedStamp
        const store = (values, more) => save("CFS", values, Object.assign({entityName}, more))
        const errors = [store(first({note: "first"})).errors, store(second({size: 2})).errors, store(second({note: "second"})).fields["customFields.note"]]
        const after = now().customFields
        // a caller with no form says which version it read
        const stamped = [store({"customFields.note": "x"}, {lastUpdatedStamp: stamp}).errors, store({"customFields.note": "kept"}, {lastUpdatedStamp: now().lastUpdatedStamp}).errors]
        // a rule made stricter since is not asked of what the user left alone
        const later = opened("CFS", entityName)
        define({customFieldId: ids["custom note"], screens: null, maxLength: 2})
        const strict = [store(later({size: 3})).errors, store({"customFields.note": "kept"}).errors, store(later({note: "longer"})).errors]
        return {errors, after, stamped, strict, last: now().customFields}
    },
    then({errors, after, stamped, strict, last}) {
        errors[0] == "" && errors[1] == ""
        /^Not saved, as this changed meanwhile: Note \(.*first.*\)$/.test(errors[2])
        after.note == "first" && String(after.size) == "2"
        stamped[0].startsWith("Someone else changed this record") && stamped[1] == ""
        strict[0] == "" && strict[1] == "" && strict[2].includes("At most 2 characters")
        last.note == "kept" && String(last.size) == "3"
    }
})

feature("with values, the type stays, an option left out ends, and an ended field keeps its values and can come back", {
    when() {
        const type = define({customFieldId: ids.weight, fieldTypeEnumId: "CftText"}).fields
        const freed = define({customFieldId: ids.link, fieldTypeEnumId: "CftText"}).errors
        const options = define({customFieldId: ids.severity, options: [{optionValue: "low", label: "Low"}]})
        const rows = sys(() => ec.entity.find("moqui.entity.CustomFieldOption").condition("customFieldId", ids.severity).list()
            .map(row => `${row.optionValue}${row.thruDate ? " ended" : ""}`).sort())
        const kept = shown("CF1").find(field => field.key == "howSevere")
        const again = [save("CF1", {"customFields.howSevere": "V.H"}).errors, save("CF2", {"customFields.howSevere": "V.H"}).errors]
        attempt(SERVICES + "end#CustomField", {customFieldId: ids.weight})
        const ended = {fields: shown("CF1").map(field => field.key), all: shown("CF1", {includeEnded: true})[0], set: save("CF1", {"customFields.weight": 4}).fields,
            value: record("CF1").customFields.weight}
        attempt(SERVICES + "end#CustomField", {customFieldId: ids.weight, restore: true})
        // the index of a field goes when it ends or is no longer indexed, and is made again when it comes back
        const indexes = [waitForIndexes(1)]
        attempt(SERVICES + "end#CustomField", {customFieldId: ids.due})
        indexes.push(waitForIndexes(0))
        attempt(SERVICES + "end#CustomField", {customFieldId: ids.due, restore: true})
        indexes.push(waitForIndexes(1))
        define({customFieldId: ids.due, isIndexed: "N"})
        indexes.push(waitForIndexes(0))
        const found = () => attempt(SERVICES + "find#CustomField", {customFieldId: ids.severity})
        const {revision} = found().fieldList[0]
        const kinds = found().typeFieldList.map(field => `${field.name} ${field.values.some(item => item.value === "CftText")}`)
        // a change of the options alone is one of the field
        const saves = ["Lowest", "Low"].map(label => define({customFieldId: ids.severity, revision, options: [{optionValue: "low", label}]}).errors)
        return {type, freed, options, rows, kept, again, ended, back: shown("CF1")[0].text, indexes, kinds, saves}
    },
    then({type, freed, options, rows, kept, again, ended, back, indexes, kinds, saves}) {
        "fieldTypeEnumId" in type
        freed == "" && options.errors == ""
        rows.join() == "V.H ended,low"
        kept.text == "Very high" && kept.options.length == 1
        again[0] == "" && again[1] != ""
        !ended.fields.includes("weight") && ended.all.value == "2.5" && !ended.all.mayChange
        "customFields.weight" in ended.set && ended.value == "2.5"
        back == "2.5"
        indexes.join() == "1,0,1,0"
        kinds.join() == "testTypeEnumId true"
        saves[0] == "" && saves[1].includes("changed this field")
    }
})

feature("a manager of one app defines fields of its screens alone, and limits one to a group the app offers", {
    when() {
        const limited = {label: "Private", fieldTypeEnumId: "CftText", limitToGroups: "Y", userGroups: [{userGroupId: "CUSTOM_FIELD_TEST", mayChange: "Y"}], sequenceNum: 11}
        // the limits that a general administrator set, to a group of the app and to another
        const [ours, theirs] = [["ours", "CUSTOM_FIELD_TEST"], ["theirs", "ADMIN"]].map(([label, userGroupId], at) => define({label, fieldTypeEnumId: "CftText",
            limitToGroups: "Y", userGroups: [{userGroupId, mayChange: "Y"}], isRequired: "Y", defaultValue: label, sequenceNum: 20 + at}).customFieldId)
        // one from a data file, which does not say whose the limit is
        const loaded = define({label: "loaded", fieldTypeEnumId: "CftText", limitToGroups: "Y", userGroups: [{userGroupId: "CUSTOM_FIELD_TEST", mayChange: "Y"}],
            sequenceNum: 23}).customFieldId
        const row = stored(loaded)
        sys(() => row.set("isAdminLimit", null).update())
        raw("ORPHAN", {orphan: "whose"})
        const seesOurs = () => attempt(TEST + "get#SeenAs", {username: "john.doe"}).seen.includes("ours")
        const wide = define({label: "Two apps", fieldTypeEnumId: "CftText", screens: [HERE, "other/Screen"], sequenceNum: 22}).customFieldId
        const manager = asUser("cf.manager", () => {
            const found = attempt(SERVICES + "find#CustomField", {})
            make("private", limited)
            const lifts = [ours, theirs, loaded].flatMap(customFieldId => [{limitToGroups: "N"}, {userGroups: [{userGroupId: "ADMIN"}, {userGroupId: "CUSTOM_FIELD_TEST"}]}]
                .map(change => define(Object.assign({customFieldId}, change)).fields.limitToGroups))
            const renamed = [ours, theirs].map(customFieldId => define({customFieldId, label: "Renamed"}).errors)
            const own = [define({customFieldId: ids.private, limitToGroups: "N"}).errors, define({customFieldId: ids.private, limitToGroups: "Y", userGroups: limited.userGroups}).errors]
            // a key whose values no definition names, and an end of a field that a record they do not see has a value of
            const orphan = define({label: "Orphan", fieldTypeEnumId: "CftText"})
            raw("HIDDEN", {private: "whose"})
            const kept = attempt(SERVICES + "end#CustomField", {customFieldId: ids.private})
            attempt(SERVICES + "end#CustomField", {customFieldId: ids.private, restore: true})
            return {found, lifts, renamed, orphan, kept, own, wide: define({customFieldId: wide, label: "Mine"}).errors, shared: define({label: "All", fieldTypeEnumId: "CftText", screens: []}).fields,
                taken: define({customFieldId: ids.elsewhere, screens: [HERE]}).errors, sharedChange: define({customFieldId: ids.shared, label: "Mine"}).errors,
                away: define({customFieldId: ids.link, screens: [HERE, "other/Screen"]}).errors,
                group: define(Object.assign({}, limited, {label: "Other", userGroups: [{userGroupId: "ADMIN"}]})).fields,
                ended: attempt(SERVICES + "end#CustomField", {customFieldId: ids.elsewhere}).errors,
                set: save("CF1", {"customFields.private": "mine"}).errors, sees: shown("CF1").some(field => field.key == "private")}
        })
        const other = asUser("cf.other", () => {
            sys(() => ec.entity.makeValue(ENTITY).setAll({testId: "CF3"}).createOrUpdate())
            const made = save("CF3", {"customFields.weight": 1}, {isCreate: true})
            return {found: attempt(SERVICES + "find#CustomField", {}).fieldList.length, make: define({label: "Mine", fieldTypeEnumId: "CftText"}).errors,
                made, sees: shown("CF3").filter(field => ["ours", "theirs", "private"].includes(field.key)).length}
        })
        // a general administrator sees every value, and changes one only as a member of a group that may
        const adopted = define({label: "Orphan", fieldTypeEnumId: "CftText", sequenceNum: 24})
        attempt(SERVICES + "end#CustomField", {customFieldId: adopted.customFieldId})
        return {manager, other, adopted, set: record("CF3").customFields, admin: {sees: shown("CF1").find(field => field.key == "private"),
            // by a token they see the one of their own group alone, also when a service of another's token works as them
            seen: asUser("cf.other", () => [seesOurs(), byToken(seesOurs)]),
            // and change whom that one is limited to
            token: byToken(() => [[ours, {}], [theirs, {limitToGroups: "Y", seeGroups: "ADMIN,CUSTOM_FIELD_TEST", changeGroups: "ADMIN"}]].map(([customFieldId, limit], at) =>
                dialog.render("storeField", Object.assign({customFieldId, label: "Renamed", fieldTypeEnumId: "CftText", screens: HERE, isRequired: "Y",
                    defaultValue: "theirs", sequenceNum: 20 + at, limitToGroups: "N"}, limit), "post").errorMessages.join())),
            set: save("CF1", {"customFields.private": "x"}).fields, defined: attempt(SERVICES + "find#CustomField", {customFieldId: ids.private}).fieldList[0]},
            limits: [ours, ids.private].map(id => stored(id)).map(field => field.limitToGroups + field.isAdminLimit)}
    },
    then({manager, other, adopted, set, admin, limits}) {
        manager.orphan.fields.fieldKey == "The key orphan is not free: choose another key" && adopted.errors == ""
        manager.kept.said == "The field Private has ended. Some records keep a value, which may be ones that you do not see"
        manager.lifts.length == 6 && manager.lifts.every(error => error == "Only a general administrator changes the groups of this field")
        manager.renamed.join() == "," && manager.own.join() == "," && limits.join() == "YY,YN"
        manager.found.fieldList.filter(field => field.mayEdit && !field.mayLimit).map(field => field.fieldKey).join() == "ours,theirs,loaded"
        // one that is on another app's screen too is listed, and is not theirs to change
        manager.found.fieldList.find(field => field.fieldKey == "twoApps").mayEdit == false && manager.wide != ""
        manager.found.entityList.map(entity => entity.label).join() == "Specimen" && manager.found.screenList.length == 1
        // what the user does not see is not asked for, and gets its default without telling
        other.made.errors == "" && other.made.changedNames.sort().join() == "customFields.howSevere,customFields.weight" && other.sees == 0
        set.ours == "ours" && set.theirs == "theirs"
        manager.found.fieldList.find(field => field.fieldKey == "everywhere").mayEdit == false
        manager.found.fieldList.find(field => field.fieldKey == "tags").mayEdit == true
        !manager.found.fieldList.some(field => field.fieldKey == "elsewhere") && !manager.found.mayShare
        "screens" in manager.shared
        [manager.taken, manager.sharedChange, manager.away, manager.ended].every(error => error != "")
        "userGroups" in manager.group
        manager.set == "" && manager.sees
        other.found == 0 && other.make != ""
        admin.seen.join() == "true,false"
        admin.token[0].includes("This sign-in does not show the field") && admin.token[1] == ""
        admin.sees.value == "mine" && !admin.sees.mayChange && "customFields.private" in admin.set
        admin.defined.groupsText == "Testers" && admin.defined.mayEdit && admin.defined.mayLimit
        record("CF1").customFields.private == "mine"
    }
})

feature("a form saved as it was opened changes nothing, however its values are stored, and is not refused for what was left alone", {
    when() {
        make("note", {label: "Note", fieldTypeEnumId: "CftText", defaultValue: "usual", sequenceNum: 30})
        make("pieces", {label: "Pieces", fieldTypeEnumId: "CftInteger", sequenceNum: 31})
        make("kind", {label: "Kind", fieldTypeEnumId: "CftChoice", options: [{optionValue: "a", label: "A"}, {optionValue: "b", label: "B"}], sequenceNum: 32})
        const [locale, timeZone] = [ec.user.locale, ec.user.timeZone]
        ec.user.setLocale("es")
        ec.user.setTimeZone("Europe/Madrid")
        try {
            // the second time it is 02:30 that night, and a moment with its seconds; more digits than a form shows
            raw("FORM1", {weight: "2.50", everywhere: "007", due: "12/31/2026", seen: "2026-10-25T01:30:00.000Z", kind: "a,b", tags: "red", note: " as is ", typed: "too long"})
            raw("FORM2", {weight: "12.1234567890123456789", seen: "1767261637123", due: "2025-01-01", kind: "purple", everywhere: 1234567, note: "n"})
            // a moment as a database writes one, in UTC with no offset
            raw("FORM3", {weight: "3", note: "from the source", typed: "abc", kind: "b", pieces: 4, seen: "2026-12-31 10:00:05"})
            const read = shown("FORM3").find(field => field.key === "seen").text
            forms = openForms()
            const unchanged = ["FORM1", "FORM2", "FORM3"].map(id => {
                const before = JSON.stringify(record(id).customFields)
                const {errors, changedNames} = save(id, forms[id])
                return `${errors}${changedNames}${JSON.stringify(record(id).customFields) === before}`
            })
            // another person's change stays, as does a value that a rule made stricter since would refuse
            save("FORM1", {"customFields.weight": "3", "customFields.seen": "2026-11-05T07:30:00Z"})
            // a definition that is saved as its dialog shows it keeps its limits too, in the user's own numbers
            const limits = () => attempt(SERVICES + "find#CustomField", {customFieldId: ids.weight}).fieldList[0]
            const {minValue} = ec.resource.script("component://tools/template/CustomFieldForm.js").values(limits())
            const kept = [{minValue}, {label: "Weight"}].map(change => define(Object.assign({customFieldId: ids.weight}, change)).errors + limits().minValue)
            kept.push(minValue)
            define({customFieldId: ids.weight, minValue: "20"})
            const left = ["FORM1", "FORM2"].map(id => save(id, Object.assign({}, forms[id], {"customFields.pieces": "5"})).errors)
            const {weight, seen, pieces} = record("FORM1").customFields
            // the form's own field is one of them
            save("FORM1", {"customFields.note": "someone else's"})
            const own = save("FORM1", Object.assign({}, forms.FORM1, {"customFields.note": "mine"})).fields["customFields.note"]
            // a service that gives a moment means that one, and a number that one
            const exact = save("FORM2", {"customFields.seen": "2026-01-01T10:00:00.000Z", "customFields.weight": toDecimal("20.123456789012")})
            return {unchanged, read, kept, left, now: [weight, seen, pieces].join(), own, exact, last: record("FORM2").customFields}
        } finally {
            ec.user.setLocale(locale)
            ec.user.setTimeZone(timeZone)
            define({customFieldId: ids.weight, minValue: "0.5"})
        }
    },
    then({unchanged, read, kept, left, now, own, exact, last}) {
        unchanged.join() == "true,true,true" && read == "2026-12-31 11:00" && kept.join() == "0.5,0.5,0,5"
        left.join() == "," && now == "3,2026-11-05T07:30:00.000Z,5"
        own.includes("someone else's")
        exact.errors == "" && last.seen == "2026-01-01T10:00:00.000Z" && last.weight == "20.123456789012"
    }
})

feature("a new record saves what its form shows, is asked for what its type and screen require, and gets the defaults", {
    when() {
        const make = (id, form, more, type = "CftDate") => {
            raw(id, null, type)
            // a copy posts the stamp of its source, which a service may pass on
            const {errors, fields} = save(id, Object.assign({}, form, {testTypeEnumId: type}, more), {isCreate: true, lastUpdatedStamp: record("FORM3").lastUpdatedStamp})
            return {errors, asked: Object.keys(fields).join(), now: record(id).customFields}
        }
        const {New, Known, Copy} = forms
        return {starts: [New, Known, Copy].map(form => [form["customFields.note"], form["customFields.theirs"], "customFieldsRead" in form].join()),
            empty: [New, Known].map((form, at) => make("NEW" + (1 + at), form, {}).asked),
            // the field for another type is posted, as the form only hides it, and neither asked for nor stored
            typed: make("NEW3", New, {}, "CftText").asked, hidden: make("NEW4", New, {"customFields.weight": "1", "customFields.typed": "too long"}),
            known: make("NEW5", Known, {"customFields.weight": "1"}), copy: make("NEW6", Copy, {}, "CftText"),
            changed: make("NEW7", Copy, {"customFields.note": "", "customFields.weight": ""}, "CftText").asked,
            // a copy's own text of a field, which not every user may change, posts nothing
            text: "customFields.pieces" in Copy,
            // with no type posted either, what is not for the record's type is not asked for
            other: (raw("NEW8", null, "CftDate"), save("NEW8", {"customFields.weight": "1", "customFields.typed": ""}, {isCreate: true}).errors),
            // a form whose map lacks the key would undo what someone else changed in a record that is there
            keyless: save("FORM3", Object.assign({}, Copy, {"customFields.note": "mine"})), kept: record("FORM3").customFields.note}
    },
    then({starts, empty, typed, hidden, known, copy, changed, text, other, keyless, kept}) {
        // a map that does not name a record is a new one, whatever it has
        starts.join(" ") == "usual,theirs,false usual,theirs,false from the source,theirs,false"
        empty.join(" ") == "customFields.weight customFields.weight" && typed == "customFields.weight,customFields.typed"
        hidden.errors == "" && !("typed" in hidden.now) && hidden.now.note == "usual"
        known.errors == "" && known.now.note == "usual" && known.now.theirs == "theirs" && known.now.weight == "1"
        copy.errors == "" && [copy.now.note, copy.now.weight, copy.now.typed, copy.now.kind].join() == "from the source,3,abc,b"
        changed == "customFields.weight" && !text && other == ""
        keyless.errors.startsWith("Nothing was saved") && kept == "from the source"
    }
})

feature("a value is left out only when the posted type hides its field, and refused when someone else changed the type", {
    when() {
        const become = type => { const row = record("FORM3"); sys(() => row.set("testTypeEnumId", type).update()) }
        const post = more => save("FORM3", Object.assign({}, forms.FORM3, {"customFields.typed": "words"}, more))
        become("CftDate")
        try {
            // the form shows the field for the type it was opened with, which it posts or not
            const [shows, says, hides] = [{testTypeEnumId: "CftText"}, {}, {testTypeEnumId: "CftDate"}].map(post)
            return {refused: [shows, says].map(({fields}) => Object.keys(fields).join()).join(" "), hides: hides.errors, typed: record("FORM3").customFields.typed}
        } finally { become("CftText") }
    },
    then({refused, hides, typed}) {
        refused == "customFields.typed customFields.typed" && hides == "" && typed == "abc"
    }
})

feature("a field limited to others while a form was open is left alone, and only a change of it is refused", {
    when() {
        const {customFields} = record("FORM3")
        define({customFieldId: ids.pieces, limitToGroups: "Y", userGroups: [{userGroupId: "CUSTOM_FIELD_TEST", mayChange: "Y"}]})
        const post = values => save("FORM3", Object.assign({"customFields.pieces": "4", "customFields.nothing": "2.5",
            customFieldsRead: JSON.stringify(Object.assign({nothing: "2.50"}, customFields))}, values))
        return asUser("cf.other", () => {
            const [left, both] = [post({"customFields.note": "new"}), post({"customFields.pieces": "5", "customFields.nothing": "3"})]
            // of a new record it says nothing either when it was given nothing
            raw("NEW0", null)
            return {left, both, made: save("NEW0", {"customFields.weight": "1", "customFields.typed": "t", "customFields.pieces": ""}, {isCreate: true}).errors}
        })
    },
    then({left, both, made}) {
        left.errors == "" && left.changedNames.join() == "customFields.note"
        // a field that is there says the same as one that is not
        both.fields["customFields.pieces"].replace("pieces", "nothing") == both.fields["customFields.nothing"] && Object.keys(both.fields).length == 2
        made == ""
    }
})

feature("each caller of the value services is listed with its check of the record", {
    when() {
        const found = new Set()
        for (const name of Object.keys(ec.factory.getComponentBaseLocations())) {
            // a screen's call is refused; a component's tests are its own, but for those of this one
            for (const part of ["service", "script", "template"].concat(name === "tools" ? ["test/service"] : [])) {
                const top = ec.resource.getLocationReference(`component://${name}/${part}`)
                if (top.getExists() && top.isDirectory()) callersIn(top, found)
            }
        }
        return {unlisted: [...found].filter(caller => !Object.hasOwn(CALLERS, caller)).join(", "), read: found.size}
    },
    then({unlisted, read}) {
        unlisted == ""
        read >= 2
    }
})

feature("only a service calls the value services, whoever asks", {
    when() {
        const values = {entityName: ENTITY, primaryKey: {testId: "CF1"}, values: {"customFields.typed": "in"}}
        const direct = ["get", "store"].map(verb => attempt(`${SERVICES}${verb}#CustomFieldValues`, values).errors)
        const through = asUser("cf.manager", () => ec.screen.makeTest().baseScreenPath("apps/customFieldsTest").render("passThrough", values, "post"))
        const run = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render("Service/ServiceRun/run",
            Object.assign({serviceName: SERVICES + "store#CustomFieldValues"}, values), "post")
        const tool = attempt("org.moqui.agent.AgentAdminServices.store#AgentToolExposure", {toolName: "custom_fields", serviceName: SERVICES + "get#CustomFieldValues"})
        return {direct, through: through.errorMessages.join(), run: run.errorMessages.join(), tool: tool.errors, typed: record("CF1").customFields.typed}
    },
    then({direct, through, run, tool, typed}) {
        direct.concat([through, run, tool]).filter(error => !error.includes("is internal")).join(" | ") == ""
        typed == "abc"
    }
})

feature("the dialog of the Custom fields screen stores options by line and groups, and offers what the field has", {
    when() {
        const field = () => attempt(SERVICES + "find#CustomField", {customFieldId: ids.severity}).fieldList[0]
        const {revision} = field()
        const post = (label, more) => dialog.render("storeField", Object.assign({customFieldId: ids.severity, revision, label, fieldTypeEnumId: "CftChoice", defaultValue: "low",
            optionText: "low = Low\r\nMiddling\r\n", screens: HERE, limitToGroups: "Y", seeGroups: "ADMIN", changeGroups: "CUSTOM_FIELD_TEST"}, more), "post").errorMessages.join()
        const saves = [post("Severity", {optionText: "a b = A"}), post("Severity"), post("Late")]
        // the form of a user who may not change the limit posts nothing of it
        const kept = dialog.render("storeField", {customFieldId: ids.severity, label: "Severity", fieldTypeEnumId: "CftChoice", optionText: "low = Low\nmiddling = Middling",
            screens: HERE}, "post").errorMessages.join()
        const ended = [false, true].map(restore => attempt(SERVICES + "end#CustomField", {customFieldId: ids.severity, restore}).said)
        const choices = dialog.render("choices", {customFieldId: ids.severity, entityName: ENTITY, choice: "screens"}, null).output
        return {saves, kept, ended, now: field(), choices: JSON.parse(choices)}
    },
    then({saves, kept, ended, now, choices}) {
        saves[0].startsWith("The value a b has more than") && !saves[0].includes("service")
        saves[1] == "" && saves[2].includes("changed this field") && kept == ""
        ended[0].startsWith("The field Severity has ended. Records that keep their value: ") == true
        ended[1] == "The field Severity is back"
        now.label == "Severity" && now.isRequired == "N"
        now.options.filter(option => !option.ended).map(option => `${option.optionValue}=${option.label}`).join() == "low=Low,middling=Middling"
        now.userGroups.map(group => group.userGroupId + group.mayChange).sort().join() == "ADMINN,CUSTOM_FIELD_TESTY"
        // no app names the test screen to an administrator, and the field keeps it
        now.screens.join() == HERE && choices.map(choice => choice.value).join() == HERE
    }
})
