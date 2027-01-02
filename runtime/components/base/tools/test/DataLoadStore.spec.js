// Tools › Data's generic writes of a request's rows (plans/archive/Security-Review.md SEC-TLS-81). Load's storeSelected writes
// the rows a check found, each posted as base64url JSON the holder chooses, so a row is written only where a generic
// write may be: not an entity WebUtilities.isGenericWriteRefused names (a hosted-instance row, a SqlRunToken), nor a
// UserAccount password or identity field, as a value or in the primary key map; the other rows are stored. It needs
// all actions on Tools, as load does. Load's load refuses a record that sets an account's password or changes an
// existing account's identity field (a new account may set them), and Browse's update leaves the password and
// identity fields as they are.
// Run: ./moq test tools --spec DataLoadStore
const TARGET = "SPEC_DLS_TARGET"
const LOADED = "SPEC_DLS_LOADED"
const UPDATER = "SPEC_DLS_UPDATER"
const ENUMS = ["SPEC_DLS_E1", "SPEC_DLS_E2"]
const rowOp = (row) => StringUtilities.base64UrlEncode(JSON.stringify(row))
const account = () => ec.entity.find("moqui.security.UserAccount").condition("userId", TARGET).disableAuthz().one()
const count = (entityName, field, value) => ec.entity.find(entityName).condition(field, value).disableAuthz().count()
const make = (entityName, fields) => {
    if (ec.entity.find(entityName).condition(fields).count() > 0) return
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const resetTarget = () => {
    ec.artifactExecution.disableAuthz()
    ec.entity.find("moqui.security.UserAccount").condition("userId", TARGET).deleteAll()
    make("moqui.security.UserAccount", { userId: TARGET, username: "spec.dls.target", userFullName: "Spec DLS",
        emailAddress: "target@spec.invalid", currentPassword: "spec-original-hash", passwordHashType: "SHA-256" })
    ec.artifactExecution.enableAuthz()
}
// a Tools transition as the user, as its form posts it
function post(username, path, parameters) {
    ec.user.internalLoginUser(username)
    ec.message.clearAll()
    const res = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render(path, parameters, "post")
    const out = { errors: res.errorMessages.join(" "), messages: ec.message.messages.join(" | ") }
    ec.message.clearAll()
    ec.user.logoutUser()
    return out
}

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        // a holder of view and update, not all, on the Tools app
        make("moqui.security.UserAccount", { userId: UPDATER, username: "spec.dls.updater", userFullName: "Spec DLS Updater" })
        make("moqui.security.UserGroup", { userGroupId: "SPEC_DLS_UPDATERS", description: "Spec Tools update holders" })
        make("moqui.security.UserGroupMember", { userGroupId: "SPEC_DLS_UPDATERS", userId: UPDATER, fromDate: ec.user.nowTimestamp })
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            make("moqui.security.ArtifactAuthz", { artifactAuthzId: "SPEC_DLS_TOOLS_UPDATE", userGroupId: "SPEC_DLS_UPDATERS",
                artifactGroupId: "TOOLS_APP", authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_UPDATE" })
            make("moqui.security.ArtifactAuthz", { artifactAuthzId: "SPEC_DLS_TOOLS_VIEW", userGroupId: "SPEC_DLS_UPDATERS",
                artifactGroupId: "TOOLS_APP", authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW" })
        })
        ec.artifactExecution.enableAuthz()
    },
    setup() { resetTarget() },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        for (const userId of [TARGET, LOADED]) ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
        for (const enumId of ENUMS) ec.entity.find("moqui.basic.Enumeration").condition("enumId", enumId).deleteAll()
        ec.artifactExecution.enableAuthz()
    },
})

feature("an ADMIN's posted rows for a password field, an identity field, a hosted-instance row and a SqlRunToken are refused; an ordinary row is stored", {
    when() {
        const rowOps = [
            rowOp({ entity: "moqui.security.UserAccount", pk: { userId: TARGET }, field: "currentPassword", value: "spec-forged-hash" }),
            rowOp({ entity: "moqui.security.UserAccount", pk: { userId: TARGET, passwordHashType: "NONE" }, field: "userFullName", value: "Spec Smuggled" }),
            rowOp({ entity: "moqui.security.UserAccount", pk: { userId: TARGET }, field: "emailAddress", value: "taken@spec.invalid" }),
            rowOp({ entity: "moqui.server.instance.InstanceImage", pk: { instanceImageId: "SPEC_DLS_IMAGE" }, createValues: { imageName: "spec/dls:1" } }),
            rowOp({ entity: "moqui.database.SqlRunToken", pk: { tokenHash: "SPEC_DLS_TOKEN" }, createValues: { userId: "john.doe", textHash: "x" } }),
            rowOp({ entity: "moqui.security.UserAccount", pk: { userId: TARGET }, field: "userFullName", value: "Spec Stored" }),
        ].join(",")
        const res = post("john.doe", "Data/Load/storeSelected", { rowOps })
        const stored = account()
        return {
            ...res, currentPassword: stored.currentPassword, passwordHashType: stored.passwordHashType, emailAddress: stored.emailAddress,
            userFullName: stored.userFullName,
            images: count("moqui.server.instance.InstanceImage", "instanceImageId", "SPEC_DLS_IMAGE"),
            tokens: count("moqui.database.SqlRunToken", "tokenHash", "SPEC_DLS_TOKEN"),
        }
    },
    then({ errors, messages, currentPassword, passwordHashType, emailAddress, userFullName, images, tokens }) {
        errors == ""
        currentPassword == "spec-original-hash"
        passwordHashType == "SHA-256"
        emailAddress == "target@spec.invalid"
        images == 0
        tokens == 0
        userFullName == "Spec Stored"
        messages.includes("Field currentPassword of moqui.security.UserAccount is not available through this tool")
        messages.includes("Field passwordHashType of moqui.security.UserAccount is not available through this tool")
        messages.includes("Field emailAddress of moqui.security.UserAccount is not available through this tool")
        messages.includes("Entity moqui.server.instance.InstanceImage is not available through this tool")
        messages.includes("Entity moqui.database.SqlRunToken is not available through this tool")
        messages.includes("Updated 1 fields")
    },
})

// before, storeSelected had no authz-action and so asked update, which this holder was refused as "action update"
feature("storeSelected needs all actions on Tools, as load does", {
    when() {
        const store = post("spec.dls.updater", "Data/Load/storeSelected",
            { rowOps: rowOp({ entity: "moqui.security.UserAccount", pk: { userId: TARGET }, field: "userFullName", value: "Spec Updater Stored" }) })
        return { errors: store.errors, userFullName: account().userFullName }
    },
    then({ errors, userFullName }) {
        errors.includes("SPEC_DLS_UPDATER is not authorized for AT_XML_SCREEN_TRANS [component://tools/screen/Tools/Data/Load.xml/storeSelected] action all")
        userFullName == "Spec DLS"
    },
})

feature("Browse's update writes the other fields of an account but not its password and identity fields", {
    when() {
        const edit = post("john.doe", "Data/Browse/AutoEdit/AutoEditMaster/update", { aen: "moqui.security.UserAccount", userId: TARGET,
            userFullName: "Spec Edited", currentPassword: "spec-forged-hash", emailAddress: "taken@spec.invalid" })
        const stored = account()
        return { edit, userFullName: stored.userFullName, currentPassword: stored.currentPassword, emailAddress: stored.emailAddress }
    },
    then({ edit, userFullName, currentPassword, emailAddress }) {
        edit.errors == ""
        userFullName == "Spec Edited"
        currentPassword == "spec-original-hash"
        emailAddress == "target@spec.invalid"
        edit.messages.includes("Fields currentPassword, emailAddress of moqui.security.UserAccount are not available through this tool")
    },
})

// Load's Check Data as the screen renders it for the mark (runCheck) that its POST left in the session, as the user
function renderCheck(username, xmlText, runCheck = "spec-check") {
    ec.user.internalLoginUser(username)
    ec.message.clearAll()
    ec.web.sessionAttributes["DataLoad.check"] = "spec-check"
    const res = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render("Data/Load", { runCheck, xmlText }, "get")
    const out = { errors: res.errorMessages.join(" ") + " " + ec.message.errors.join(" "), output: String(res.output || "") }
    ec.message.clearAll()
    ec.user.logoutUser()
    return out
}

// the check answers the stored value of each field the data gives that differs (plans/archive/Security-Review-Medium.md SEC-TLS-84)
feature("Load's check needs all actions on Tools and answers no password hash or restricted record", {
    when() {
        const guess = `<entity-facade-xml><moqui.security.UserAccount userId="${TARGET}" userFullName="Spec Guess" currentPassword="guess"/></entity-facade-xml>`
        const viewer = renderCheck("spec.dls.updater", guess)
        const admin = renderCheck("john.doe", guess)
        const member = renderCheck("john.doe", `<entity-facade-xml><moqui.security.UserGroupMember userGroupId="ADMIN" userId="john.doe" fromDate="2001-01-01 00:00:00.0"/></entity-facade-xml>`)
        // a link that another site made runs no check
        const linked = renderCheck("john.doe", guess, "true")
        ec.user.internalLoginUser("john.doe")
        const asked = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render("Data/Load/load", { xmlText: guess, checkOnly: "Check" }, "post")
        const mark = String(ec.web.sessionAttributes["DataLoad.check"])
        ec.message.clearAll()
        ec.user.logoutUser()
        return { viewer, admin, member, linked, asked: asked.errorMessages.join(" "), mark }
    },
    then({ viewer, admin, member, linked, asked, mark }) {
        linked.output.includes("Check Data")
        !linked.output.includes("Spec DLS")
        asked == ""
        mark.length == 24
        viewer.errors.includes("Checking data needs authorization for all actions on this screen")
        !viewer.output.includes("Spec DLS")
        admin.output.includes("Spec DLS")
        !admin.output.includes("spec-original-hash")
        (member.errors + member.output).includes("is not allowed in this data load")
    },
})

const loadXml = (attributes) => post("john.doe", "Data/Load/load",
    { xmlText: `<entity-facade-xml><moqui.security.UserAccount ${attributes}/></entity-facade-xml>` })

feature("Load's load refuses a record that sets an account's password or changes an existing account's identity", {
    when() {
        const forged = loadXml(`userId="${TARGET}" currentPassword="spec-forged-hash"`)
        const forgedPassword = account().currentPassword
        // an ADMIN would point another account's email at their own mailbox and take it by a reset
        const email = loadXml(`userId="${TARGET}" emailAddress="taken@spec.invalid"`)
        const emailAddress = account().emailAddress
        // the same username again changes nothing, and other fields load
        const named = loadXml(`userId="${TARGET}" username="spec.dls.target" userFullName="Spec Loaded"`)
        const userFullName = account().userFullName
        // a new account may be loaded with its identity fields
        const created = loadXml(`userId="${LOADED}" username="spec.dls.loaded" emailAddress="loaded@spec.invalid"`)
        const loaded = ec.entity.find("moqui.security.UserAccount").condition("userId", LOADED).disableAuthz().one()
        return { forgedText: forged.errors + " " + forged.messages, forgedPassword, emailText: email.errors + " " + email.messages,
            emailAddress, named, userFullName, created, loadedEmail: loaded?.emailAddress }
    },
    then({ forgedText, forgedPassword, emailText, emailAddress, named, userFullName, created, loadedEmail }) {
        forgedPassword == "spec-original-hash"
        forgedText.includes("password fields")
        emailAddress == "target@spec.invalid"
        emailText.includes("The emailAddress of an existing moqui.security.UserAccount is not allowed")
        named.errors == ""
        userFullName == "Spec Loaded"
        created.errors == ""
        loadedEmail == "loaded@spec.invalid"
    },
})

// before, the screen's transaction cache held the text's writes, and the database refused the unknown type only at the
// screen's commit: an HTTP 500 reading "commit failed", naming no record (TOOL-UI-005)
feature("Load's load names the record the database refuses, stores none of that text, and loads the corrected one", {
    when() {
        const xmlText = (type) => `<entity-facade-xml>
            <moqui.basic.Enumeration enumId="${ENUMS[0]}" enumTypeId="ComparisonOperator" description="Spec DLS one"/>
            <moqui.basic.Enumeration enumId="${ENUMS[1]}" enumTypeId="${type}" description="Spec DLS two"/></entity-facade-xml>`
        const stored = () => ENUMS.filter(enumId => count("moqui.basic.Enumeration", "enumId", enumId) > 0).length
        const refused = post("john.doe", "Data/Load/load", { xmlText: xmlText("SPEC_DLS_NO_TYPE") })
        const refusedStored = stored()
        const corrected = post("john.doe", "Data/Load/load", { xmlText: xmlText("ComparisonOperator") })
        return { refused, refusedStored, corrected, correctedStored: stored() }
    },
    then({ refused, refusedStored, corrected, correctedStored }) {
        refused.errors.includes("Nothing was loaded from [XML Text Box]")
        refused.errors.includes("Could not store moqui.basic.Enumeration [enumId=SPEC_DLS_E2]")
        refused.errors.includes("SPEC_DLS_NO_TYPE")
        !refused.errors.includes("commit failed")
        refusedStored == 0
        corrected.errors == ""
        corrected.messages.includes("Loaded 2 records from [XML Text Box]")
        correctedStored == 2
    },
})

// before, with the foreign-key worker chosen, the data was read for its entities outside the load's error handling: a
// value its field's type does not take was an HTTP 500 that replaced the form, and a location not there read as "The
// data names no entity to load" (TOOL-UI-007)
feature("Load with the foreign keys dropped names a value that does not read and a missing location, keeps the form and starts no job", {
    when() {
        const jobs = () => ec.entity.find("moqui.database.DatabaseJob").disableAuthz().count()
        const before = jobs()
        const typed = post("john.doe", "Data/Load/load", { wrapForeignKeys: "true",
            xmlText: `<entity-facade-xml><moqui.test.TestEntity testId="SPEC_DLS_TYPED" testNumberInteger="not-an-integer"/></entity-facade-xml>` })
        const missing = post("john.doe", "Data/Load/load", { wrapForeignKeys: "true", location: "component://tools/data/NoSuchSpecDataLoad.xml" })
        return { typed, missing, started: jobs() - before }
    },
    then({ typed, missing, started }) {
        typed.errors.includes("Nothing was loaded and no job was started")
        typed.errors.includes("not-an-integer")
        typed.errors.includes("testNumberInteger")
        missing.errors.includes("Nothing was loaded and no job was started")
        missing.errors.includes("component://tools/data/NoSuchSpecDataLoad.xml")
        !missing.errors.includes("The data names no entity to load")
        started == 0
    },
})

// before, a file that failed was only logged: the page said "Loaded 0 records" for a location not there, and only the
// count of the files that loaded for a batch with one bad file (TOOL-UI-006)
feature("Load names a location it could not load as a form error, beside the count of what loaded", {
    when() {
        return post("john.doe", "Data/Load/load", { location: "component://tools/data/NoSuchSpecDataLoad.xml" })
    },
    then({ errors, messages }) {
        errors.includes("Could not load [component://tools/data/NoSuchSpecDataLoad.xml]")
        errors.includes("No such file")
        messages.includes("Loaded 0 records from [component://tools/data/NoSuchSpecDataLoad.xml]")
    },
})

// demo data has accounts with published passwords: a production instance says which before it loads any
feature("demo data on a production instance loads once the warning that names its accounts is confirmed", {
    when() {
        const text = `<entity-facade-xml type="demo">
            <moqui.basic.Enumeration enumId="${ENUMS[0]}" enumTypeId="ComparisonOperator" description="Spec DLS demo"/>
            <moqui.security.UserAccount userId="${LOADED}" username="spec.dls.demo" userFullName="Spec DLS Demo" currentPassword="spec-demo-hash"
                passwordHashType="SHA-256"/></entity-facade-xml>`
        const pageText = `<entity-facade-xml type="demo">
            <moqui.basic.Enumeration enumId="${ENUMS[1]}" enumTypeId="ComparisonOperator" description="Spec DLS demo"/></entity-facade-xml>`
        const stored = (enumId) => count("moqui.basic.Enumeration", "enumId", enumId)
        const loader = () => ec.entity.makeDataLoader().xmlText(text)
        ec.artifactExecution.disableAuthz()
        for (const enumId of ENUMS) ec.entity.find("moqui.basic.Enumeration").condition("enumId", enumId).deleteAll()
        ec.artifactExecution.enableAuthz()
        return withConf("instance@purpose", "production", () => {
            const warning = loader().demoDataWarning()
            const confirmedWarning = loader().confirmDemoData(true).demoDataWarning()
            ec.artifactExecution.disableAuthz()
            const records = loader().confirmDemoData(true).load()
            ec.artifactExecution.enableAuthz()
            const asked = post("john.doe", "Data/Load/load", { xmlText: pageText })
            const askedStored = stored(ENUMS[1])
            const confirmed = post("john.doe", "Data/Load/load", { xmlText: pageText, confirmDemoData: "true" })
            return { warning, confirmedWarning, records, asked, askedStored, confirmed, confirmedStored: stored(ENUMS[1]) }
        })
    },
    then({ warning, confirmedWarning, records, asked, askedStored, confirmed, confirmedStored }) {
        warning.includes("spec.dls.demo")
        confirmedWarning == null
        records == 2
        asked.errors.includes("tick the box for demo data")
        askedStored == 0
        confirmed.errors == ""
        confirmedStored == 1
    },
})

feature("demo data needs no confirmation on an instance that is not production, nor on one whose conf says it is a demo", {
    when() {
        const loader = () => ec.entity.makeDataLoader().xmlText(`<entity-facade-xml type="demo"><moqui.basic.Enumeration enumId="${ENUMS[0]}"
            enumTypeId="ComparisonOperator" description="Spec DLS demo"/></entity-facade-xml>`)
        return {
            test: loader().demoDataWarning(),
            demoServer: withConf("instance@purpose", "production", () =>
                withConf("tools@demo-data-confirmed", "true", () => loader().demoDataWarning())),
        }
    },
    then({ test, demoServer }) {
        test == null
        demoServer == null
    },
})

// a record rule refuses in a script: its words are for the page, where in the script it was for the log
feature("Load says why a script refused a record, and not where in the script", {
    when() {
        const refused = post("john.doe", "Data/Load/load", { xmlText: `<entity-facade-xml><moqui.resource.wiki.WikiSpace wikiSpaceId="SPEC_DLS_SPACE"
            description="Spec DLS" allowScriptPages="Y" rootPageLocation="component://tools/wiki"/></entity-facade-xml>` })
        return { refused, stored: count("moqui.resource.wiki.WikiSpace", "wikiSpaceId", "SPEC_DLS_SPACE") }
    },
    then({ refused, stored }) {
        refused.errors.includes("Nothing was loaded from [XML Text Box]")
        refused.errors.includes("A space whose script pages run keeps its pages in its own place in the database, not in a repository or another place")
        !/\n\s/.test(refused.errors)
        !/\.js|\bat \w+ \(|<eval>|Rust:/.test(refused.errors)
        stored == 0
    },
})
