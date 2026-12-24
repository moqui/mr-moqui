// A person who gives access confirms who they are (docs/security/Recent-Auth.md): the rule of Security.eecas.xml's
// RecentAuthGrant* on every write of a membership, a permission grant, an artifact authorization or an artifact of a group
// that is authorized, whatever screen, service or tool makes it. Taking access away does not ask: an end, an earlier one, or
// a later start.
// A write with authorization disabled answers for itself, and so does one a rule gives (UserSecurityChecks.recentAuthAnswered).
const {text, toMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const fields = {
    UserGroupMember: ["userGroupId", "userId", "fromDate", "thruDate"],
    UserGroupPermission: ["userGroupId", "userPermissionId", "fromDate", "thruDate"],
    ArtifactAuthz: ["userGroupId", "artifactGroupId", "authzTypeEnumId", "authzActionEnumId", "authzServiceName"],
    ArtifactGroupMember: ["artifactGroupId", "artifactName", "artifactTypeEnumId", "nameIsPattern", "inheritAuthz", "filterMap"]
}
const compared = (row, name) => (name.endsWith("Date") ? toMillis(row?.get(name)) : text(row?.get(name)))
const denies = (entity, row) => entity === "ArtifactAuthz" && text(row?.get("authzTypeEnumId")) === "AUTHZT_DENY"

function gives(entity, value, original, operation) {
    // a deny is the one grant that takes access away
    if (operation === "create") return !denies(entity, value)
    if (operation === "delete") return denies(entity, original)
    const changed = fields[entity].filter(name => value.isFieldSet(name) && compared(value, name) !== compared(original, name))
    // no start is from ever, no end is for ever
    const start = row => compared(row, "fromDate") ?? -Infinity
    const end = row => compared(row, "thruDate") ?? Infinity
    return changed.some(name => name === "fromDate" ? start(value) < start(original) : name === "thruDate" ? end(value) > end(original) : true)
}
function check(entity, value, original, operation) {
    if (gives(entity, value, original, operation)) UserSecurityChecks.assertRecentAuth()
}

;({check})
