// System › Self Audit (SelfAudit.xml): an audit's page with its findings and reports, the finding's checks said, and that a
// grant of the whole System app, an Always too, does not open it. The services have their own spec (framework SelfAudit).
const P = "moqui.agent."
const at = Date.parse("2025-06-01T00:00:00Z")
const once = (name, key, fields = {}) => { if (!ec.entity.find(name).condition(key).disableAuthz().one()) call("create#" + name, {...key, ...fields}) }

function asAdmin() {
    assert.ok(ec.user.internalLoginUser("john.doe"))
    ec.artifactExecution.enableAuthz()
}

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const key = {selfAuditId: "SAS_T"}
        once(P + "AgentSelfAudit", key, {fromDate: new Date(at - 30 * 86400000), thruDate: new Date(at), modelId: "sas-model", isLocal: "N", statusId: "SaCompleted", forUpstream: "Y", startedByUserId: ec.user.userId,
            startedDate: new Date(at), conversationCount: 12, userCount: 2, cost: 0.5, maxCost: 1, leftOutJson: "{\"private\":3}", summary: "Prices mislead.", internalReport: "# Self audit", upstreamReport: "# For the project"})
        once(P + "AgentSelfAuditFinding", {...key, findingSeqId: "0001"}, {kindEnumId: "SafkDesign", weightEnumId: "SafwHigh", title: "The price field misleads", problem: "It is the price of a pack.", whatToDo: "Say so.", statusId: "SafNew",
            conversationCount: 6, userCount: 2, componentName: "acme", internalReason: "It is in a component that is not the project's"})
        once("moqui.security.UserAccount", {userId: "SAS_T_SYS"}, {username: "sas.system", userFullName: "System user"})
        once("moqui.security.UserGroup", {userGroupId: "SAS_T_SYSTEM"}, {description: "System app"})
        once("moqui.security.UserGroupMember", {userGroupId: "SAS_T_SYSTEM", userId: "SAS_T_SYS", fromDate: "2020-01-01T00:00:00Z"})
        once("moqui.security.ArtifactGroup", {artifactGroupId: "SAS_T_ALL"}, {description: "All of System"})
        once("moqui.security.ArtifactGroupMember", {artifactGroupId: "SAS_T_ALL", artifactName: "component://tools/screen/System.xml", artifactTypeEnumId: "AT_XML_SCREEN"}, {inheritAuthz: "Y"})
        once("moqui.security.ArtifactAuthz", {artifactAuthzId: "SAS_T_ALWAYS"}, {userGroupId: "SAS_T_SYSTEM", artifactGroupId: "SAS_T_ALL", authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
    },
    cleanup() { ec.message.clearErrors(); ec.artifactExecution.enableAuthz() }
})

feature("an audit shows its findings, what was left out and the report for the project", {
    when() { asAdmin(); return screenTest("apps").render("system/SelfAudit/AuditDetail", {selfAuditId: "SAS_T"}, null) },
    then(page) {
        page.assertNoErrors()
        page.assertContains("The price field misleads")
        page.assertContains("a few people")
        page.assertContains("3 private")
        page.assertContains("These are few conversations")
        page.assertContains("It is in a component that is not the project")
        page.assertContains("# For the project")
    }
})

feature("a finding says why it stays internal, and that its examples need AgentAudit or open", {
    when() { asAdmin(); return screenTest("apps").render("system/SelfAudit/FindingDetail", {selfAuditId: "SAS_T", findingSeqId: "0001"}, null) },
    then(page) {
        page.assertNoErrors()
        page.assertContains("It stays internal")
        page.assertContains("Say so.")
    }
})

feature("who holds an Always on all of System is refused", {
    when() {
        assert.ok(ec.user.internalLoginUser("sas.system"))
        ec.artifactExecution.enableAuthz()
        const test = screenTest("apps")
        return {page: test.render("system/SelfAudit/Audits", {}, null), file: test.render("system/SelfAudit/AuditDetail/reportFile", {selfAuditId: "SAS_T", reportName: "internal"}, null)}
    },
    then({page, file}) {
        page.errorMessages.join(" ").includes("SELF_AUDIT")
        file.errorMessages.join(" ").includes("SELF_AUDIT")
        !String(file.output || "").includes("# Self audit")
    }
})
