// A screen's guard refuses its data endpoints too (plans/archive/MR-Upgrade-Framework.md, Always-actions errors): Data › Browse ›
// AutoFind's actions refuse an entity the generic tools may not read (isRestrictedGenericEntity), and its list's rows
// (`AutoFind/actions/ListEntityValue`, whose form-list has a find of its own) are refused with them, before the form is
// made; System › LLM's
// always-actions refuse a user without AgentAdmin, and Agent Detail's getGroupList, a transition whose actions run
// after that refusal, answers no user groups.
// A data view (Data › Views) is made of and shows what those tools take: no such entity, and no password field.
// Run: ./moq test tools --spec AlwaysActionsRefusals
const USER_ID = "SPEC_AAR_NOADMIN", USERNAME = "spec.aar.noadmin"

function render(root, path, parameters, method = null) {
    const result = ec.screen.makeTest().rootScreen(root).renderMode("html").render(path, parameters, method)
    const errors = Array.from(result.errorMessages || []).join(" | ") + (ec.message.hasError() ? ec.message.getErrorsString() : "")
    ec.message.clearErrors()
    return {status: result.status, errors, output: String(result.output || "")}
}

spec({
    setupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.UserAccount").condition("userId", USER_ID).deleteAll()
        const account = ec.entity.makeValue("moqui.security.UserAccount")
        account.setFields({userId: USER_ID, username: USERNAME, userFullName: "Spec no AgentAdmin"}, true, null, null)
        account.create()
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.UserAccount").condition("userId", USER_ID).deleteAll()
        ec.artifactExecution.enableAuthz()
    },
})

feature("AutoFind's list rows of an entity the tools may not read are refused", {
    when() {
        return render("component://tools/screen/Tools.xml", "Data/Browse/AutoFind/actions/ListEntityValue",
            {aen: "moqui.security.UserGroupPermission"})
    },
    then({errors, output}) {
        (output + errors).includes("is not available through this tool")
        !output.includes("userPermissionId")
    }
})

feature("getGroupList answers no user groups to a user the System › LLM screens refuse", {
    when() {
        ec.user.internalLoginUser(USERNAME)
        // the screens' artifact authorization aside: the always-actions' AgentAdmin check is what decides
        ec.artifactExecution.disableAuthz()
        try {
            return render("component://tools/screen/System.xml", "Llm/Agents/AgentDetail/getGroupList", {term: ""})
        } finally {
            ec.artifactExecution.enableAuthz()
            login("john.doe")
        }
    },
    then({errors, output}) {
        errors.includes("AgentAdmin")
        !output.includes("ADMIN")
    }
})

feature("a data view is made of and shows no entity the tools may not read and no password field", {
    when() {
        const TOOLS = "component://tools/screen/Tools.xml"
        const [RESTRICTED, PASSWORD, PLAIN] = ["SpecViewRestricted", "SpecViewPassword", "SpecViewPlain"]
        const names = [RESTRICTED, PASSWORD, PLAIN]
        const entities = ["DbViewEntityAlias", "DbViewEntityMember", "DbViewEntity"].map(name => "moqui.entity.view." + name)
        const sys = run => {
            const was = ec.artifactExecution.disableAuthz()
            try { return run() } finally { if (!was) ec.artifactExecution.enableAuthz() }
        }
        const removeAll = () => entities.forEach(entity => ec.entity.find(entity).condition("dbViewEntityName", "in", names).deleteAll())
        const members = () => Object.fromEntries(names.map(name => [name, sys(() => ec.entity.find(entities[1])
            .condition({dbViewEntityName: name, entityAlias: "MASTER"}).useCache(false).one())?.entityName]))
        sys(() => {
            removeAll()
            const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
            for (const [dbViewEntityName, entityName, aliases] of [
                [RESTRICTED, "moqui.maps.LocationLatest", {locationShareId: "locationShareId"}],
                [PASSWORD, "moqui.security.UserAccount", {username: "username", pw: "passwordSalt"}],
                [PLAIN, "moqui.basic.Uom", {uomId: "uomId"}]
            ]) {
                make(entities[2], {dbViewEntityName, packageName: "spec"})
                make(entities[1], {dbViewEntityName, entityAlias: "MASTER", entityName})
                for (const [fieldAlias, fieldName] of Object.entries(aliases))
                    make(entities[0], {dbViewEntityName, fieldAlias, entityAlias: "MASTER", fieldName})
            }
        })
        const aliases = name => sys(() => Array.from(ec.entity.find(entities[0]).condition("dbViewEntityName", name).useCache(false).list()))
            .map(row => row.fieldAlias).sort()
        const post = (transition, parameters) => render(TOOLS, "Data/Views/EditDbView/" + transition, parameters, "post").errors
        try {
            return {
                shown: names.map(dbViewEntityName => render(TOOLS, "Data/Views/ViewDbView", {dbViewEntityName}).errors),
                master: post("setMasterEntity", {dbViewEntityName: PLAIN, entityAlias: "MASTER", entityName: "moqui.maps.LocationLatest"}),
                kept: members()[PLAIN],
                field: post("setMasterFields", {dbViewEntityName_0: PASSWORD, field_0: "moqui.security.UserAccount.currentPassword"}),
                fieldsKept: aliases(PASSWORD),
                chosen: post("setMasterFields", {dbViewEntityName_0: PLAIN, field_0: "moqui.basic.Uom.uomId", dbViewEntityName_1: PLAIN,
                    field_1: "moqui.basic.Uom.description"}),
                plain: aliases(PLAIN),
                fieldOfRestricted: post("setMasterFields", {dbViewEntityName_0: RESTRICTED, field_0: "moqui.maps.LocationLatest.locationShareId"}),
                changed: post("setMasterEntity", {dbViewEntityName: PLAIN, entityAlias: "MASTER", entityName: "moqui.basic.Enumeration"}),
                after: members()[PLAIN]
            }
        } finally {
            sys(removeAll)
        }
    },
    then({shown, master, kept, field, fieldsKept, chosen, plain, fieldOfRestricted, changed, after}) {
        const refused = text => text.includes("is not available through this tool")
        refused(shown[0]) && refused(shown[1]) && shown[1].includes("pw")
        shown[2] == ""
        refused(master) && kept == "moqui.basic.Uom"
        refused(field) && refused(fieldOfRestricted)
        // a view a field is refused for stays as it was
        fieldsKept == ["pw", "username"]
        chosen == "" && plain == ["description", "uomId"]
        changed == "" && after == "moqui.basic.Enumeration"
    }
})
