// Regression for the Helpers screen and the independent instance-management permission check.
const service = "org.moqui.agent.MlHelperServices."
const helper = "test-ml-helpers"

spec({
    setupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        try {
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                const make = (entity, fields) => {
                    const value = ec.entity.makeValue(entity)
                    value.setFields(fields, true, null, null)
                    value.create()
                }
                make("moqui.security.UserAccount", {userId: "SPEC_MH_OWNER", username: "spec.mh.owner", userFullName: "Helper owner"})
                make("moqui.security.UserGroup", {userGroupId: "SPEC_MH_ADMINS", description: "Model managers"})
                for (const permission of ["ML_MODEL_ADMIN", "INSTANCE_ADMIN"]) {
                    make("moqui.security.UserGroupPermission", {userGroupId: "SPEC_MH_ADMINS", userPermissionId: permission, fromDate: ec.user.nowTimestamp})
                }
                for (const userGroupId of ["ADMIN", "SPEC_MH_ADMINS"]) {
                    make("moqui.security.UserGroupMember", {userGroupId, userId: "SPEC_MH_OWNER", fromDate: ec.user.nowTimestamp})
                }
            })
            const row = ec.entity.makeValue("moqui.llm.LlmHelper")
            row.setFields({
                helperId: helper,
                description: "Office test helper",
                baseUrl: "https://office.test.invalid",
                state: "ready",
                isLocal: "N",
                statusJson: JSON.stringify({inFlight: 1, maxConcurrent: 2, devices: [{name: "Example GPU", free_bytes: 4294967296}]}),
                catalogJson: JSON.stringify({
                    models: [{name: "Example model", id: "tiny", mode: "chat", status: {state: "present"}, inPlace: true}]
                })
            }, true, null, null)
            row.createOrUpdate()
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    cleanupSpec() {
        ec.entity.find("moqui.server.instance.InstanceAction").condition("helperId", helper).disableAuthz().deleteAll()
        ec.entity.find("moqui.llm.LlmHelper").condition("helperId", helper).disableAuthz().deleteAll()
        logout()
    }
})

feature("Helpers displays cached devices and the selected catalog without contacting the helper", {
    when() {
        const test = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode("qvt").withStaticData()
        const page = test.render("Llm/Helpers", {lastStandalone: "true", helperId: helper}, null)
        const errors = Array.from(page.errorMessages || []).join(" | ")
        ec.message.clearErrors()
        return {errors, output: String(page.output || "")}
    },
    then({errors, output}) {
        errors == ""
        output.includes("Office test helper")
        output.includes("Example GPU") && output.includes("4.0 GiB")
        output.includes("Example model")
    }
})

feature("Disabling artifact authorization alone does not let an anonymous caller designate a helper local", {
    when() {
        logout()
        ec.artifactExecution.disableAuthz()
        let errors
        try {
            ec.service.sync().name(service + "manage#MlHelper").parameters({operation: "local", helperId: helper}).call()
            errors = ec.message.getErrorsString()
            ec.message.clearAll()
        } finally {
            ec.artifactExecution.enableAuthz()
            login("john.doe")
        }
        const found = ec.entity.find("moqui.llm.LlmHelper").condition("helperId", helper).disableAuthz().one()
        return {errors, found}
    },
    then({errors, found}) {
        errors != ""
        found.isLocal == "N"
    }
})

feature("Only an explicit, audited change on the Helpers page admits a machine to Local Only", {
    when() {
        logout()
        ec.user.internalLoginUser("spec.mh.owner")
        try {
            const test = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml")
            const set = operation => {
                const res = test.render("Llm/Helpers/manage", {operation, helperId: helper}, "post")
                const errors = Array.from(res.errorMessages || []).join(" | ")
                ec.message.clearAll()
                return {errors, local: ec.entity.find("moqui.llm.LlmHelper").condition("helperId", helper).disableAuthz().one().isLocal}
            }
            const allowed = set("local")
            const revoked = set("remote")
            const actions = ec.entity.find("moqui.server.instance.InstanceAction").condition("helperId", helper)
                .condition("actionEnumId", "IatMlHelper").condition("userId", "SPEC_MH_OWNER").condition("statusId", "IasDone").disableAuthz().count()
            return {allowed, revoked, actions}
        } finally {
            logout()
            login("john.doe")
        }
    },
    then({allowed, revoked, actions}) {
        allowed.errors == ""
        allowed.local == "Y"
        revoked.errors == ""
        revoked.local == "N"
        actions == 2
    }
})
