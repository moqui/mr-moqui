// A person who gives access confirms who they are (docs/security/Recent-Auth.md): the rule of Security.eecas.xml's
// RecentAuthGrant* on every write of a membership, a permission grant, an artifact authorization or an artifact of a group
// that is authorized, and of every write that ends a row filter or lets more through it, whatever screen, service or tool
// makes it. Taking access away does not ask: an end, an earlier one, a later start, or one more filter.
// A write with authorization disabled answers for itself, and so does one a rule gives (UserSecurityChecks.recentAuthAnswered).
const {find, text, toMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const fields = {
    UserGroupMember: ["userGroupId", "userId", "fromDate", "thruDate"],
    UserGroupPermission: ["userGroupId", "userPermissionId", "fromDate", "thruDate"],
    ArtifactAuthz: ["userGroupId", "artifactGroupId", "authzTypeEnumId", "authzActionEnumId", "authzServiceName"],
    ArtifactGroupMember: ["artifactGroupId", "artifactName", "artifactTypeEnumId", "nameIsPattern", "inheritAuthz", "filterMap"]
}
const compared = (row, name) => (name.endsWith("Date") ? toMillis(row?.get(name)) : text(row?.get(name)))
const denies = (entity, row) => entity === "ArtifactAuthz" && text(row?.get("authzTypeEnumId")) === "AUTHZT_DENY"

// The fields of a row filter, each with whether its new value may let more through than the one before. All the filters of a
// grant apply together (crates/moqui-core user/filter.rs), and a condition says when a set applies at all, so one more filter,
// or no condition, only narrows.
const always = () => true
const whenSet = given => given !== ""
const whenYes = given => given === "Y"
const loosening = {
    ArtifactAuthzFilter: {applyCond: whenSet},
    EntityFilterSet: {applyCond: whenSet, organizationScope: always, allowMissingAlias: whenYes},
    EntityFilter: {
        entityFilterSetId: always,
        entityName: always,
        filterMap: always,
        // the rows a user may write besides those the filter finds
        writeMap: whenSet,
        comparisonEnumId: always,
        joinOr: whenYes,
        someRecordsOnly: given => !whenYes(given)
    }
}
// the row as it is stored: a set changed in this transaction is not what a cache has
const stored = (entity, fields) => find("moqui.security." + entity, fields).useCache(false)
const scopeOf = entityFilterSetId => text(entityFilterSetId && stored("EntityFilterSet", {entityFilterSetId}).one()?.organizationScope)
// A data document is read by a user held to their organizations only when a filter by organization is on each of its entities
// (document_unheld_entity): one more such filter opens the documents of its entity.
function opensDocuments(entity, value) {
    const scope = scopeOf(value.get("entityFilterSetId"))
    if (entity === "EntityFilter") return scope !== "" && !whenYes(text(value.get("someRecordsOnly")))
    return entity === "ArtifactAuthzFilter" && ["Active", "Other"].includes(scope) &&
        stored("ArtifactAuthzFilter", {artifactAuthzId: value.get("artifactAuthzId")}).list().some(row => scopeOf(row.entityFilterSetId) === "Member")
}
function widens(entity, value, original, operation) {
    if (operation === "create") return opensDocuments(entity, value)
    if (operation === "delete") return true
    return Object.entries(loosening[entity]).some(([name, loosens]) => {
        const given = text(value.get(name))
        return value.isFieldSet(name) && given !== text(original?.get(name)) && loosens(given)
    })
}
function gives(entity, value, original, operation) {
    if (loosening[entity]) return widens(entity, value, original, operation)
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
