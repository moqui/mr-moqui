// Who changes a data document (the DataDocument, DataDocumentField and DataDocumentCondition services of
// EntityServices.xml). Who may change one in Tools changes any. Another user makes reports, in the report builder of an app:
// a report is for a group of theirs, starts from an app's records and lists fields of them and of related records. A
// document a feed or a search index uses, or that has a service of its own, is its administrator's to change. Whatever a
// report lists, its reader gets the rows their own finds read (readProblem).
// CC0 plus patent grant.
const {denied, refused} = ec.resource.script("component://framework/service/org/moqui/Refusals.js")
const DOCUMENT = "moqui.entity.document.DataDocument"
const USER_GROUP = "moqui.entity.document.DataDocumentUserGroup"
const FEED = "moqui.entity.feed.DataFeedDocument"
const SCREENS = ["component://tools/screen/Tools.xml", "component://tools/screen/Tools/Data/Documents/Edit/EditDataDocument.xml"]

const administers = () =>
    ec.artifactExecution.authzDisabled() ||
    SCREENS.some(location => ec.artifactExecution.isPermittedOwn(location, "AT_XML_SCREEN", "update"))
const groupIds = () => Array.from(ec.user.getUserGroupIdSet() || [])
const of = (entityName, dataDocumentId) =>
    ec.entity.find(entityName).condition("dataDocumentId", String(dataDocumentId)).useCache(false).disableAuthz()
const text = (template, values) => ec.resource.expand(template, "", values || {})

// The group a report is given to is one of the user's.
function requireGroup(userGroupId) {
    if (administers() || groupIds().includes(userGroupId)) return
    throw denied(text("PERMISSION_DENIED: Choose a user group you are in"))
}
// The user may change this document.
function requireChange(dataDocumentId) {
    if (administers()) return
    const document = of(DOCUMENT, dataDocumentId).one()
    const ids = groupIds()
    if (!document || !ids.length || !of(USER_GROUP, dataDocumentId).condition("userGroupId", "in", ids).count())
        throw denied(text("RECORD_UNAVAILABLE: Report ${dataDocumentId} is not available", {dataDocumentId}))
    if (document.indexName || document.manualDataServiceName || document.manualMappingServiceName || of(FEED, dataDocumentId).count())
        throw denied(text("PERMISSION_DENIED: ${dataDocumentId} is an administrator's data document", {dataDocumentId}))
}
// What of a request's fields is written: for a report its name and the entity it starts from.
function documentFields(given) {
    if (administers()) return given
    const {dataDocumentId, documentName, primaryEntityName} = given
    return Object.assign({dataDocumentId}, documentName === undefined ? {} : {documentName},
        primaryEntityName === undefined ? {} : {primaryEntityName})
}
// Why the user's own finds read no row of the document, or null: it lists records no entity filter keeps to the user's
// organizations (ec.entity.getEntityDataDocument().unheldEntityName). Asked where the document's view is shown or exported.
function readProblem(dataDocumentId) {
    const entityName = ec.entity.getEntityDataDocument().unheldEntityName(dataDocumentId)
    if (!entityName) return null
    const entityPrettyName = StringUtilities.camelCaseToPretty(entityName.substring(entityName.lastIndexOf(".") + 1))
    return text("Report ${dataDocumentId} lists ${entityPrettyName} records, which are not kept to your organizations", {
        dataDocumentId,
        entityPrettyName
    })
}
// Why the user may not export the document, or null: it lists records of an entity that the generic tools leave out (group
// memberships, secrets, the audit), which only a full backup's holder takes out (SEC-TLS-245), as the entity exports do.
// Searches, reports and feeds of the document do not ask.
function exportProblem(dataDocumentId) {
    if (ec.user.hasPermission("ADMIN_BACKUP_DOWNLOAD")) return null
    const primary = of(DOCUMENT, dataDocumentId).one()?.primaryEntityName
    if (!primary || !ec.entity.isEntityDefined(primary)) return null
    const listed = new Set([ec.entity.getEntityDefinition(primary).getFullEntityName()])
    for (const {fieldPath} of of("moqui.entity.document.DataDocumentField", dataDocumentId).list()) {
        // the relationships before the field's name, or before an expression
        const path = String(fieldPath).split("(")[0]
        const names = path.split(":")
        names.pop()
        let definition = ec.entity.getEntityDefinition(primary)
        for (const name of names) {
            const related = definition?.getRelationshipInfo(name)?.relatedEntityName
            definition = related ? ec.entity.getEntityDefinition(related) : null
            if (definition) listed.add(definition.getFullEntityName())
        }
    }
    const entityName = Array.from(listed).find(name => WebUtilities.isRestrictedGenericEntity(name))
    if (!entityName) return null
    return text("Data document ${dataDocumentId} lists ${entityName}, which only a holder of ADMIN_BACKUP_DOWNLOAD exports", {
        dataDocumentId,
        entityName
    })
}
// After a change: the document is still a report as above, or the change is refused with its transaction.
function requireReport(dataDocumentId) {
    if (administers()) return
    const document = of(DOCUMENT, dataDocumentId).one()
    const primary = document?.primaryEntityName
    if (!primary || primary.startsWith("moqui.") || !ec.entity.isEntityDefined(primary))
        throw refused(text("PRIMARY_ENTITY: Choose the primary entity from the list"))
    for (const {fieldPath} of of("moqui.entity.document.DataDocumentField", dataDocumentId).list()) {
        const names = String(fieldPath).split(":")
        const fieldName = names.pop()
        let definition = ec.entity.getEntityDefinition(primary)
        for (const name of names) {
            definition = definition?.getRelationshipInfo(name)?.relatedEd
            const entityName = definition?.getFullEntityName() ?? ""
            // of the framework's entities a type, a status, a unit or a place, no account, setting or log
            if (entityName.startsWith("moqui.") && !/^moqui\.basic\.\w+$/.test(entityName)) definition = null
        }
        if (!definition?.isField(fieldName))
            throw refused(text("FIELD_PATH: A report on this entity has no field ${fieldPath}", {fieldPath}))
    }
}
;({requireGroup, requireChange, documentFields, readProblem, exportProblem, requireReport})
