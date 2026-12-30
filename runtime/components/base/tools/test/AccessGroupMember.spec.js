// System › Security › a group, Add a member: what the registry says is still checked for a member is said of a group of people from
// outside, and not of another, whose registry row says only what its records are scoped by.
// Run: ./moq test tools --spec AccessGroupMember
const [OUTSIDE, STAFF] = ["SPEC_AGM_OUTSIDE", "SPEC_AGM_STAFF"]

function sys(run) {
    const was = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
const removeAll = () => sys(() => {
    for (const entity of ["UserGroupPermission", "CapabilityBundle", "UserGroup"])
        ec.entity.find("moqui.security." + entity).condition("userGroupId", "in", [OUTSIDE, STAFF]).deleteAll()
})
function page(userGroupId) {
    const {output, errorMessages} = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode("qvt").withStaticData()
        .render("Access/GroupDetail", {userGroupId, lastStandalone: "true"}, null)
    ec.message.clearAll()
    return {output: String(output || ""), errors: Array.from(errorMessages || []).join(" | ")}
}

spec({
    setupSpec() {
        login("john.doe")
        removeAll()
        sys(() => {
            const make = (entity, fields) => ec.entity.makeValue("moqui.security." + entity).setFields(fields, true, null, null).create()
            for (const [userGroupId, userPermissionId] of [[OUTSIDE, "EXTERNAL_USER"], [STAFF, "AgentUse"]]) {
                make("UserGroup", {userGroupId, description: "Spec group"})
                make("CapabilityBundle", {userGroupId, appName: "Spec", description: "Spec bundle " + userGroupId, scopeDependency: "SPEC-SCOPE"})
                make("UserGroupPermission", {userGroupPermissionId: userGroupId, userGroupId, userPermissionId, fromDate: 0})
            }
        })
    },
    cleanupSpec() {
        ec.message.clearAll()
        login("john.doe")
        removeAll()
    }
})

feature("what is still checked for a member is said where people from outside are added, and nowhere else", {
    when() {
        return {outside: page(OUTSIDE), staff: page(STAFF)}
    },
    then({outside, staff}) {
        outside.errors + staff.errors == ""
        outside.output.includes("Still checked for a member: SPEC-SCOPE")
        staff.output.includes("Spec bundle SPEC_AGM_STAFF") && !staff.output.includes("SPEC-SCOPE")
    }
})
