// Definitions and bundle registrations are security policy. Only a full instance administrator may edit them.
// AccessServices may copy registered bindings under its own delegation checks. A direct entity write, including
// one with ordinary artifact authorization disabled, is never a substitute for that service.
const {find} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
function protectedRows(groupIds, area = null) {
    if (!groupIds.length) return []
    let query = find("moqui.security.ArtifactGrantScope").condition("userGroupId", "in", groupIds)
    if (area) query = query.condition("authorizationArea", area)
    const rows = Array.from(query.list())
    const member = new Set(rows.filter(row => row.organizationScope === "Member" && !row.applyCond && !row.setApplyCond).map(row => row.artifactAuthzId))
    return rows.filter(row => row.organizationScope === "Active" && row.authzTypeEnumId !== "AUTHZT_DENY" &&
        !member.has(row.artifactAuthzId))
}
function fullAdmin() {
    return ec.user.isInGroup("ADMIN") && !ec.user.isPermissionWithheld("INSTANCE_ADMIN") &&
        !Array.from(ec.user.withheldArtifactGroupIds() || []).length
}
function mayGiveWithRows(groupId, rows) {
    if (!rows.length || fullAdmin()) return true
    if (!ec.user.hasPermission("ADMIN_ACCESS_MANAGE") || ec.user.isPermissionWithheld("INSTANCE_ADMIN")) return false
    const withheld = new Set(ec.user.withheldArtifactGroupIds() || [])
    return ec.user.isInGroup(groupId) && !rows.some(row => withheld.has(row.artifactGroupId))
}
function mayGive(groupId) {
    return mayGiveWithRows(groupId, protectedRows([groupId]))
}
// For a single listing, read the scopes together. Writes still call mayGive on the individual group.
function grantableGroups(groupIds) {
    const byGroup = new Map()
    for (const row of protectedRows(groupIds)) {
        if (!byGroup.has(row.userGroupId)) byGroup.set(row.userGroupId, [])
        byGroup.get(row.userGroupId).push(row)
    }
    return new Set(groupIds.filter(id => mayGiveWithRows(id, byGroup.get(id) || [])))
}
function check(entity, value, original, operation) {
    if (fullAdmin()) return
    if (entity === "UserGroupMember") {
        if ([original?.userGroupId, value.userGroupId].filter(Boolean).every(mayGive)) return
    } else if ((entity === "ArtifactAuthz" || entity === "ArtifactAuthzFilter") &&
            ec.user.hasPermission("ADMIN_ACCESS_MANAGE") && operation !== "update") {
        const service = Array.from(ec.artifactExecution.getStack()).find(frame => frame.typeEnumId === "AT_SERVICE")
        if (/^org\.moqui\.admin\.AccessServices\.apply#?(Grants|GrantProposal|MatrixChanges)$/.test(service?.name)) return
    }
    throw Object.assign(new Error("Protected authorization change refused for " + entity), ec.message.errorMark("unauthorized"))
}
;({check, protectedRows, mayGive, grantableGroups, fullAdmin})
