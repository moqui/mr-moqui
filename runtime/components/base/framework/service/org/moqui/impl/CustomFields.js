// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The custom fields defined for entities and their values (docs/data/Custom-Fields.md): the bodies of
// org.moqui.impl.CustomFieldServices. The definitions a user sees, compiled, are ec.entity.getCustomFields
// (crates/moqui-entity/src/entity/custom_fields.rs); this file writes them, and checks and stores the values of a record.

const {blank, textOrNull, unique, toMillis, find, rows, call} =
    ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")

const FIELD = "moqui.entity.CustomField"
const OPTION = "moqui.entity.CustomFieldOption"
const SCREEN = "moqui.entity.CustomFieldScreen"
const RECORD_TYPE = "moqui.entity.CustomFieldRecordType"
const USER_GROUP = "moqui.entity.CustomFieldUserGroup"
const SERVICES = "org.moqui.impl.CustomFieldServices."
const PREFIX = "customFields."

const TYPES = ["CftText", "CftLongText", "CftInteger", "CftDecimal", "CftDate", "CftDateTime", "CftYesNo", "CftChoice",
    "CftChoices", "CftUser", "CftParty", "CftLink"]
const TEXTS = ["CftText", "CftLongText", "CftLink"]
const NUMBERS = ["CftInteger", "CftDecimal"]
const DATES = ["CftDate", "CftDateTime"]
const LISTS = ["CftChoice", "CftChoices"]
// the most characters of a text when the field says nothing
const MAX_LENGTH = {CftText: 255, CftLongText: 32000, CftLink: 2000}
const LABEL_MAX = 255
const OPTIONS_MAX = 500
const WHOLE_MAX = Number.MAX_SAFE_INTEGER

const localize = value => ec.l10n.localize(value)
const say = (message, values = {}) => ec.resource.expand(message, null, values)
const list = value => (value == null ? [] : Array.isArray(value) ? value : Array.from(value))
const signed = () => !!ec.user.userId

// ===== who defines what =====

// Whether the user defines any field, on any screen or on all of them.
const definesAll = () => ec.user.hasPermission("CUSTOM_FIELD_ADMIN")

// The screens whose fields the user manages, the groups their apps offer and what the apps call their records: what the
// custom-field-screens providers of the apps the user may open answer. A provider that fails is logged by call#Providers
// and manages nothing; so does a path that leads to no screen, which would show its fields nowhere.
function managedScreens(appPath) {
    const answer = call("org.moqui.ui.ShellServices.call#Providers", {hook: "custom-field-screens"})
    const under = path => !appPath || path === appPath || path.startsWith(appPath + "/")
    const screens = new Map()
    const groups = new Map()
    const recordLabels = new Map()
    const labels = {}
    for (const found of list(answer?.results)) {
        Object.assign(labels, found.screenLabels)
        for (const [name, label] of Object.entries(found.recordLabels || {})) {
            const entityName = blank(label) ? null : entityOf(name)?.fullEntityName
            if (entityName && !recordLabels.has(entityName)) recordLabels.set(entityName, localize(String(label)))
        }
        for (const screen of list(found.screenList)) {
            const path = textOrNull(screen.screenPath)
            if (!path || !under(path)) continue
            if (!isScreen(path)) {
                ec.logger.error(`No custom fields on ${path}: a custom-field-screens provider names it, and it is no screen under the apps root`)
                continue
            }
            const entityNames = unique(list(screen.entityNames).concat(screens.get(path)?.entityNames || []))
            screens.set(path, {screenPath: path, label: screen.label || path, entityNames})
        }
        for (const group of list(found.groupList)) {
            if (!blank(group.userGroupId)) {
                groups.set(group.userGroupId, {userGroupId: group.userGroupId, label: group.label || group.userGroupId})
            }
        }
    }
    return {screens, groups, recordLabels, labelOf: path => screens.get(path)?.label || labels[path] || path}
}

// Whether a path under the apps root is of a screen.
const isScreen = path => {
    try { return ec.screen.pathTarget("", "apps/" + path) === "screen" } catch (error) { return false }
}

// Whether the user may limit a field to these groups: a manager of an app's screens to the ones the app offers.
const mayLimitTo = (groupIds, managed) => definesAll() || groupIds.every(id => managed.groups.has(id))

// Whether the user may change whom a field is limited to. A general administrator does who sees the field now, which one
// signed in by a key for one purpose may not. A manager of an app's screens does not lift or widen the limit that a general
// administrator set, as any is that is not marked as a manager's, nor one to a group that the app does not offer, or to none.
const mayChangeLimit = (field, groupIds, managed) => field?.limitToGroups !== "Y" || (definesAll() ? seesNow(field)
    : field.isAdminLimit === "N" && groupIds.length > 0 && mayLimitTo(groupIds, managed))
const seesNow = field => Array.from(ec.entity.getCustomFields(field.entityName, true))
    .some(one => one.customFieldId === field.customFieldId && one.maySee)

// Why the user may not define a field of the entity on these screens; null when they may. A field on every screen, and
// one on a screen of another app, is only for CUSTOM_FIELD_ADMIN.
function screenRefusal(entityName, screenPaths, managed) {
    if (definesAll()) return null
    if (!screenPaths.length) return localize("Choose where it shows: only a general administrator makes a field that shows everywhere")
    const other = screenPaths.find(path => !managed.screens.get(path)?.entityNames.includes(entityName))
    return other ? say("You do not manage the custom fields of ${screen}", {screen: managed.labelOf(other)}) : null
}

// ===== the entities =====

const hasCustomFields = definition => !definition.isViewEntity && definition.getFieldInfo("customFields")?.type === "json"

// The full name of an entity with custom fields, or null.
function entityOf(name) {
    const definition = blank(name) || !ec.entity.isEntityDefined(name) ? null : ec.entity.getEntityDefinition(name)
    return definition && hasCustomFields(definition) ? definition : null
}

// The fields of an entity that say what type of record it is: each related to Enumeration or to an entity of types.
function typeFields(definition) {
    const found = new Map()
    for (const info of definition.getRelationshipsInfo(false)) {
        const keys = Object.entries(info.keyMap || {})
        const related = String(info.relatedEntityName)
        if (info.type !== "one" || keys.length !== 1 || found.has(keys[0][0])) continue
        if (!/\.Enumeration$|Type$/.test(related) || definition.isPkField(keys[0][0])) continue
        found.set(keys[0][0], {name: keys[0][0], entityName: related, enumTypeId: related.endsWith(".Enumeration") ? info.title || null : null,
            label: localize(StringUtilities.camelCaseToPretty(keys[0][0].replace(/(Enum)?Id$/, "")))})
    }
    return [...found.values()]
}

// The values a type field takes, each with its label.
function typeValues(typeField) {
    const definition = ec.entity.getEntityDefinition(typeField.entityName)
    const key = definition.getPkFieldNames()[0]
    const query = find(typeField.entityName)
    if (typeField.enumTypeId) query.condition("enumTypeId", typeField.enumTypeId)
    return Array.from(query.limit(OPTIONS_MAX).list())
        .map(row => ({value: row[key], label: localize(String(row.description || row[key]))}))
        .sort((a, b) => a.label.localeCompare(b.label))
}

// What people call a record of the entity: the name an app gives it, else the entity's without the model's own word.
const entityLabel = (definition, managed) => managed.recordLabels.get(definition.fullEntityName)
    || localize(String(definition.prettyName || definition.entityName).replace(/ Header$/, ""))

// ===== find#CustomField =====

function findDefinitions(p) {
    const none = {fieldList: [], entityList: [], typeFieldList: [], screenList: [], groupList: [], mayShare: false}
    if (!signed()) return none
    const all = definesAll()
    const managed = managedScreens(textOrNull(p.appPath))
    const entities = new Set([...managed.screens.values()].flatMap(screen => screen.entityNames))
    if (!all && !entities.size) return none

    const query = ec.entity.find(FIELD).disableAuthz().orderBy("entityName,sequenceNum,fieldKey")
    if (!blank(p.customFieldId)) query.condition("customFieldId", p.customFieldId)
    if (!blank(p.entityName)) query.condition("entityName", p.entityName)
    const fields = Array.from(query.list())
    const related = entityName => fields.length
        ? Array.from(ec.entity.find(entityName).condition("customFieldId", "in", fields.map(field => field.customFieldId))
            .disableAuthz().orderBy("customFieldId").list()) : []
    const byField = entityName => {
        const out = new Map()
        for (const row of related(entityName)) {
            if (!out.has(row.customFieldId)) out.set(row.customFieldId, [])
            out.get(row.customFieldId).push(row)
        }
        return id => out.get(id) || []
    }
    const optionsOf = byField(OPTION)
    const screensOf = byField(SCREEN)
    const typesOf = byField(RECORD_TYPE)
    const groupsOf = byField(USER_GROUP)
    const childrenOf = id => [optionsOf, screensOf, typesOf, groupsOf].flatMap(of => of(id))
    const typeLabels = new Map(rows("moqui.basic.Enumeration", {enumTypeId: "CustomFieldType"}).map(row => [row.enumId, row.description]))
    const groupLabels = new Map(managed.groups.size || all ? Array.from(find("moqui.security.UserGroup").list())
        .map(row => [row.userGroupId, row.description || row.userGroupId]) : [])
    const words = String(p.text ?? "").trim().toLowerCase()
    const now = toMillis(ec.user.nowTimestamp)
    const labels = new Map()
    const labelOf = entityName => {
        if (!labels.has(entityName)) {
            const definition = entityOf(entityName)
            labels.set(entityName, definition ? entityLabel(definition, managed) : entityName)
        }
        return labels.get(entityName)
    }
    const typeFieldsOf = entityName => {
        const definition = entityOf(entityName)
        return definition ? typeFields(definition) : []
    }
    const recordTypeLabels = new Map()
    const recordTypeLabel = (entityName, name, value) => {
        const key = entityName + "#" + name
        if (!recordTypeLabels.has(key)) {
            const typeField = typeFieldsOf(entityName).find(field => field.name === name)
            recordTypeLabels.set(key, new Map((typeField ? typeValues(typeField) : []).map(item => [item.value, item.label])))
        }
        return recordTypeLabels.get(key).get(value) || value
    }

    const fieldList = []
    for (const field of fields) {
        const id = field.customFieldId
        const screens = screensOf(id).map(row => row.screenPath).sort()
        const mayEdit = !screenRefusal(field.entityName, screens, managed)
        if (!mayEdit && !isListed(field.entityName, screens, managed)) continue
        const ended = field.thruDate != null && toMillis(field.thruDate) <= now
        if (ended && !p.includeEnded && blank(p.customFieldId)) continue
        if (!blank(p.screenPath) && screens.length && !screens.includes(p.screenPath)) continue
        if (words && !String(field.label ?? "").toLowerCase().includes(words) && !field.fieldKey.toLowerCase().includes(words)) continue
        const options = optionsOf(id).sort(inOrder).map(row => ({optionValue: row.optionValue, label: row.label,
            ended: row.thruDate != null && toMillis(row.thruDate) <= now}))
        const recordTypes = typesOf(id).map(row => row.typeValue)
        const userGroups = groupsOf(id).map(row => ({userGroupId: row.userGroupId, mayChange: row.mayChange === "Y" ? "Y" : "N",
            label: groupLabels.get(row.userGroupId) || row.userGroupId}))
        const mayLimit = mayEdit && mayChangeLimit(field, userGroups.map(group => group.userGroupId), managed)
        fieldList.push(Object.assign(field.getMap(), {
            options, screens, recordTypes, userGroups, ended, mayEdit, mayLimit, revision: revisionOf(field, childrenOf(id)),
            typeText: localize(typeLabels.get(field.fieldTypeEnumId) || field.fieldTypeEnumId),
            entityLabel: labelOf(field.entityName),
            screensText: screens.map(managed.labelOf).join(", "),
            recordTypesText: recordTypes.map(value => recordTypeLabel(field.entityName, field.typeFieldName, value)).join(", "),
            groupsText: userGroups.map(group => group.label).join(", ")
        }))
    }
    const entityNames = all ? Array.from(ec.entity.getCustomFieldEntityNames()) : [...entities].filter(name => entityOf(name))
    // the entity of a field never changes
    const asked = blank(p.customFieldId) ? null : fieldList[0]?.entityName
    const entityList = (asked ? [asked] : entityNames).map(name => ({entityName: name, label: labelOf(name)}))
        .sort((a, b) => a.label.localeCompare(b.label))
    // the types are read for one entity: the one asked for, or the field's
    const typed = !blank(p.entityName) ? p.entityName : asked
    const typeFieldList = entityNames.includes(typed)
        ? typeFieldsOf(typed).map(field => ({name: field.name, label: field.label, values: typeValues(field)})) : []
    const groupList = (all ? [...groupLabels].map(([userGroupId, label]) => ({userGroupId, label})) : [...managed.groups.values()])
        .sort((a, b) => a.label.localeCompare(b.label))
    return {fieldList, entityList, typeFieldList, groupList, mayShare: all,
        screenList: [...managed.screens.values()].sort((a, b) => a.label.localeCompare(b.label))}
}

// Whether a manager who may not change a field sees it in the list: one on every screen, or on a screen of theirs and
// another app's.
const isListed = (entityName, screenPaths, managed) => (screenPaths.length
    ? screenPaths.some(path => managed.screens.get(path)?.entityNames.includes(entityName))
    : [...managed.screens.values()].some(screen => screen.entityNames.includes(entityName)))

// Changes when the field or one of its rows does: what a save says it started from.
const revisionOf = (field, children) =>
    `${Math.max(...[field, ...children].map(row => toMillis(row.lastUpdatedStamp)))}.${children.length}`

const inOrder = (a, b) => (a.sequenceNum ?? 9999) - (b.sequenceNum ?? 9999) || String(a.optionValue).localeCompare(String(b.optionValue))

// ===== store#CustomField and end#CustomField =====

function refuse(message, field) {
    if (field) ec.message.addValidationError(null, field, SERVICES + "store#CustomField", message)
    else ec.message.addError(message)
    return {}
}

// A text of a definition reaches the attributes of a form, which are expanded: none has a ${ in it.
function definitionText(value, name, max) {
    const found = textOrNull(value)
    if (found == null) return null
    if (found.includes("${")) refuse(localize("This may not have ${ in it"), name)
    else if (found.length > max) refuse(say("At most ${max} characters", {max}), name)
    return found
}

const keyOfLabel = label => {
    const words = String(label ?? "").normalize("NFD").replace(/[\u0300-\u036f]/g, "").match(/[A-Za-z0-9]+/g) || []
    const key = words.map((word, at) => (at ? word[0].toUpperCase() : word[0].toLowerCase()) + word.slice(1)).join("")
    return key.replace(/^[^a-z]+/, "").slice(0, 60)
}

// Whether a record has the key, or has the value in it.
const isUsed = (entityName, key, value) => {
    const query = ec.entity.find(entityName).disableAuthz().limit(1)
    if (value === undefined) query.condition(PREFIX + key, "is-not-null", null)
    else query.condition(PREFIX + key, value)
    return query.list().length > 0
}

// The data documents that have the key, or all of the entity's custom fields.
function documentsWith(entityName, key) {
    const paths = Array.from(find("moqui.entity.document.DataDocumentField").condition("fieldPath", "like", "%customFields%").list())
    return unique(paths.filter(row => {
        const steps = String(row.fieldPath).split(":")
        const at = steps.findIndex(step => step === "customFields" || step.startsWith(PREFIX))
        return at >= 0 && (steps[at] === "customFields" || steps[at] === PREFIX + key)
            && entityAt(row.dataDocumentId, steps.slice(0, at)) === entityName
    }).map(row => row.dataDocumentId))
}

// The entity that relationship steps lead to from a document's primary one.
function entityAt(dataDocumentId, steps) {
    let name = find("moqui.entity.document.DataDocument", {dataDocumentId}).one()?.primaryEntityName
    for (const step of steps) name = name && ec.entity.getEntityDefinition(name)?.getRelationshipInfo(step)?.relatedEntityName
    return name ? ec.entity.getEntityDefinition(name)?.fullEntityName : null
}

function storeDefinition(p) {
    const stored = blank(p.customFieldId) ? null : changeable(p.customFieldId)
    if (!stored && !blank(p.customFieldId)) return {}
    const definition = entityOf(stored ? stored.entityName : p.entityName)
    if (!definition) return refuse(localize("Choose a record that has custom fields"), "entityName")
    const entityName = definition.fullEntityName
    const now = stored ? rowsOf(stored.customFieldId) : {screens: [], recordTypes: [], userGroups: []}
    const managed = managedScreens(null)
    const screens = p.screens == null ? now.screens : unique(list(p.screens).map(textOrNull))
    const refusal = screenRefusal(entityName, screens, managed)
    if (refusal) return refuse(refusal, "screens")
    if (stored && !blank(p.revision) && p.revision !== revisionOf(stored, now.children)) {
        return refuse(localize("Someone else changed this field since you opened it. Open it again and make your change"))
    }

    // what the field will be: what is given, else as it is
    const next = Object.assign(stored ? stored.getMap() : {entityName}, pickGiven(p))
    const recordTypes = p.recordTypes == null ? now.recordTypes : unique(list(p.recordTypes).map(textOrNull))
    const userGroups = p.userGroups == null ? now.userGroups : groupRows(p.userGroups)
    const newLimit = stored?.limitToGroups !== "Y" || !isYes(next.limitToGroups) || groupsText(userGroups) !== groupsText(now.userGroups)
    if (newLimit && !mayChangeLimit(stored, now.userGroups.map(group => group.userGroupId), managed)) {
        return refuse(localize(definesAll() ? "This sign-in does not show the field, so it does not change its groups"
            : "Only a general administrator changes the groups of this field"), "limitToGroups")
    }
    if (!recordTypes.length && !blank(p.typeFieldName)) refuse(localize("Choose the types"), "recordTypes")
    const options = optionList(p, stored, next.fieldTypeEnumId)
    const fields = {
        label: definitionText(next.label, "label", LABEL_MAX), help: definitionText(next.help, "help", 1000),
        fieldKey: checkedKey(p, stored, entityName), fieldTypeEnumId: checkedType(next, stored), sequenceNum: next.sequenceNum ?? null,
        maxLength: TEXTS.includes(next.fieldTypeEnumId) ? next.maxLength ?? null : null,
        typeFieldName: recordTypes.length ? checkedTypeField(definition, next.typeFieldName, recordTypes) : null
    }
    if (fields.label == null) refuse(localize("Give the field a label"), "label")
    if (fields.maxLength != null && !(fields.maxLength >= 1 && fields.maxLength <= 100000)) refuse(localize("Give a length of 1 to 100,000"), "maxLength")
    for (const name of FLAGS) fields[name] = isYes(next[name]) ? "Y" : "N"
    if (newLimit) fields.isAdminLimit = fields.limitToGroups !== "Y" ? null : definesAll() ? "Y" : "N"
    Object.assign(fields, checkedLimits(next, options, stored))
    if (fields.limitToGroups === "Y") checkGroups(entityName, fields.fieldKey, userGroups, now, stored?.limitToGroups === "Y", managed)
    if (ec.message.hasError()) return {}

    const wasType = stored?.fieldTypeEnumId
    const wasIndexed = stored?.isIndexed === "Y"
    const field = stored || ec.entity.makeValue(FIELD).set("entityName", entityName).setSequencedIdPrimary()
    field.setAll(fields)
    if (stored) field.update()
    else field.create()
    const customFieldId = field.customFieldId
    storeRows(OPTION, customFieldId, "optionValue", options.map((option, at) => ({optionValue: option.value, label: option.label,
        sequenceNum: at + 1, thruDate: null})), row => endOption(row, entityName, fields.fieldKey))
    storeRows(SCREEN, customFieldId, "screenPath", screens.map(screenPath => ({screenPath})))
    storeRows(RECORD_TYPE, customFieldId, "typeValue", recordTypes.map(typeValue => ({typeValue})))
    storeRows(USER_GROUP, customFieldId, "userGroupId", fields.limitToGroups === "Y" ? userGroups : [])
    if (wasIndexed || fields.isIndexed === "Y") indexOnCommit(customFieldId, wasIndexed && wasType !== fields.fieldTypeEnumId ? wasType : null)
    return {customFieldId}
}

// The field for a change, which the user may make; null with an error when not. One that find#CustomField does not list to
// them is not found.
function changeable(customFieldId) {
    const field = signed() ? find(FIELD, {customFieldId}).forUpdate(true).one() : null
    const screens = field ? rowsOf(customFieldId).screens : []
    const managed = managedScreens(null)
    const refusal = field && screenRefusal(field.entityName, screens, managed)
    if (field && !refusal) return field
    refuse(!field || !isListed(field.entityName, screens, managed) ? say("Custom field ${id} not found", {id: customFieldId})
        : screens.length ? refusal
            : localize("This field is on every screen: only a general administrator changes it"))
    return null
}

function rowsOf(customFieldId) {
    const [options, screens, recordTypes, userGroups] = [OPTION, SCREEN, RECORD_TYPE, USER_GROUP].map(name => rows(name, {customFieldId}))
    return {screens: screens.map(row => row.screenPath), recordTypes: recordTypes.map(row => row.typeValue),
        userGroups: groupRows(userGroups), children: [...options, ...screens, ...recordTypes, ...userGroups]}
}

const isYes = value => value === "Y" || value === true

// Each group once, with whether it may change the field.
const groupRows = groups => [...new Map(list(groups).filter(group => !blank(group.userGroupId)).map(group =>
    [group.userGroupId, {userGroupId: group.userGroupId, mayChange: isYes(group.mayChange) ? "Y" : "N"}])).values()]
const groupsText = groups => groups.map(group => group.userGroupId + " " + group.mayChange).sort().join()

const FLAGS = ["isRequired", "showInList", "isFilter", "isIndexed", "limitToGroups"]
const GIVEN = [...FLAGS, "label", "help", "fieldTypeEnumId", "defaultValue", "minValue", "maxValue", "maxLength", "sequenceNum", "typeFieldName"]
// The fields a call has: a name it left out keeps its value, and one it gives empty loses it.
const pickGiven = p => Object.fromEntries(GIVEN.filter(name => p.containsKey(name)).map(name => [name, p[name]]))

function checkedKey(p, stored, entityName) {
    if (stored) {
        if (!blank(p.fieldKey) && p.fieldKey !== stored.fieldKey) refuse(localize("The key of a field never changes"), "fieldKey")
        return stored.fieldKey
    }
    const key = textOrNull(p.fieldKey) || keyOfLabel(p.label)
    if (!key) {
        // with no label either, that is what is missing
        if (!blank(p.label)) refuse(localize("Give a key, such as weight: the label has no letters from a to z to make one of"), "fieldKey")
    } else if (!/^[a-z][A-Za-z0-9]{0,59}$/.test(key)) refuse(localize("A key is a lower-case letter, then letters and digits, at most 60"), "fieldKey")
    else if (find(FIELD, {entityName, fieldKey: key}).one()) {
        refuse(say("There is a field with the key ${key}, or was one: choose another key", {key}), "fieldKey")
    } else if (!definesAll() && isUsed(entityName, key)) {
        // values that no definition names are a general administrator's alone, so one of an app does not open them to others
        refuse(say("The key ${key} is not free: choose another key", {key}), "fieldKey")
    }
    return key
}

function checkedType({fieldTypeEnumId}, stored) {
    if (!TYPES.includes(fieldTypeEnumId)) refuse(localize("Choose a type"), "fieldTypeEnumId")
    else if (stored && fieldTypeEnumId !== stored.fieldTypeEnumId && isUsed(stored.entityName, stored.fieldKey)) {
        refuse(localize("Records have values of this field, so its type stays"), "fieldTypeEnumId")
    }
    return fieldTypeEnumId
}

// The minimum, the maximum and the default, each a value of the field as it is stored. A number is read as the user writes
// it, but not the stored one again: 0.5 is 5 where a dot parts the thousands.
function checkedLimits(next, options, stored) {
    const type = next.fieldTypeEnumId
    const found = {minValue: null, maxValue: null, defaultValue: null}
    const ranged = NUMBERS.includes(type) || DATES.includes(type)
    const check = (name, field, given) => {
        if (blank(given) || !TYPES.includes(type)) return
        definitionText(String(given), name, LABEL_MAX)
        const kept = NUMBERS.includes(type) && stored?.fieldTypeEnumId === type && String(given) === stored[name]
        const checked = checkValue(Object.assign({type, options, maxLength: next.maxLength}, field), kept ? toDecimal(given) : given)
        if (checked.error) refuse(checked.error, name)
        else found[name] = Array.isArray(checked.value) ? checked.value.join(",") : String(checked.value)
    }
    if (ranged) {
        check("minValue", {}, next.minValue)
        check("maxValue", {}, next.maxValue)
        if (found.minValue != null && found.maxValue != null && compareValues(type, found.maxValue, found.minValue) < 0) {
            refuse(localize("The maximum is below the minimum"), "maxValue")
        }
    }
    check("defaultValue", ranged ? {minValue: found.minValue, maxValue: found.maxValue} : {}, LISTS.includes(type) ? optionValues(options, type, next.defaultValue) : next.defaultValue)
    return found
}

// The default of a list, whose options may be named by their labels.
function optionValues(options, type, given) {
    const valueOf = text => (options.find(option => option.value === text) || options.find(option => option.label.toLowerCase() === text.toLowerCase()))?.value ?? text
    const text = String(given ?? "").trim()
    return type === "CftChoices" ? text.split(",").map(one => valueOf(one.trim())).join(",") : valueOf(text)
}

function checkedTypeField(definition, name, recordTypes) {
    const typeField = typeFields(definition).find(field => field.name === name)
    if (!typeField) return refuse(localize("Choose which type of the record these are"), "typeFieldName"), null
    const known = new Set(typeValues(typeField).map(item => item.value))
    const other = recordTypes.find(value => !known.has(value))
    if (other) refuse(say("${value} is not a type of the record", {value: other}), "recordTypes")
    return name
}

// The groups of a limited field: at least one, each of the app or one it has, and no data document with the field.
function checkGroups(entityName, key, userGroups, now, wasLimited, managed) {
    if (!userGroups.length) refuse(localize("Choose the groups that see the field"), "userGroups")
    const added = userGroups.map(group => group.userGroupId).filter(id => !now.userGroups.some(group => group.userGroupId === id))
    if (!mayLimitTo(added, managed) || added.some(userGroupId => !find("moqui.security.UserGroup", {userGroupId}).one())) {
        refuse(localize("Choose groups of the app"), "userGroups")
    }
    const documents = wasLimited ? [] : documentsWith(entityName, key)
    if (documents.length) {
        refuse(say("The data documents ${documents} have this field, which every reader of them sees, so it cannot be limited to groups",
            {documents: documents.join(", ")}), "limitToGroups")
    }
}

// The options as given, or as they are: {value, label}, checked.
function optionList(p, stored, type) {
    if (!LISTS.includes(type)) return []
    const now = stored ? rows(OPTION, {customFieldId: stored.customFieldId}).filter(row => row.thruDate == null).sort(inOrder) : []
    const given = p.options == null ? now : list(p.options)
    const options = []
    for (const option of given) {
        const label = definitionText(option.label, "options", LABEL_MAX)
        if (label == null && blank(option.optionValue)) continue
        const value = textOrNull(option.optionValue) || keyOfLabel(label) || String(options.length + 1)
        if (!/^[A-Za-z0-9_.-]{1,60}$/.test(value)) refuse(say("The value ${value} has more than letters, digits, dots, dashes and underscores, or is over 60 characters", {value}), "options")
        else if (options.some(found => found.value === value)) refuse(say("Two options have the value ${value}", {value}), "options")
        else options.push({value, label: label || value})
    }
    if (!options.length) refuse(localize("Give the list its options"), "options")
    if (options.length > OPTIONS_MAX) refuse(say("At most ${max} options", {max: OPTIONS_MAX}), "options")
    return options
}

// Make the rows of a field the ones given: a row left out goes, or as `leave` does with it.
function storeRows(entityName, customFieldId, key, given, leave) {
    const kept = new Set(given.map(row => row[key]))
    for (const row of rows(entityName, {customFieldId})) {
        if (kept.has(row[key])) continue
        if (!leave || !leave(row)) row.delete()
    }
    for (const row of given) ec.entity.makeValue(entityName).setAll(Object.assign({customFieldId}, row)).createOrUpdate()
}

// An option a record has is ended, so its label stays; true when it was.
function endOption(row, entityName, key) {
    if (row.thruDate != null) return true
    if (!isUsed(entityName, key, row.optionValue)) return false
    row.set("thruDate", ec.user.nowTimestamp).update()
    return true
}

// The count is over the records of every organization, so a manager of an app's screens is told only that there are some.
function endedText({entityName, fieldKey, label}) {
    if (!entityOf(entityName) || !isUsed(entityName, fieldKey)) return say("The field ${label} has ended", {label})
    if (!definesAll()) return say("The field ${label} has ended. Some records keep a value, which may be ones that you do not see", {label})
    const count = ec.entity.find(entityName).disableAuthz().condition(PREFIX + fieldKey, "is-not-null", null).count()
    return say("The field ${label} has ended. Records that keep their value: ${count}", {label, count})
}

function endDefinition(p) {
    const field = changeable(p.customFieldId)
    // one that is as asked stays
    if (!field || (field.thruDate != null) !== !!p.restore) return {}
    field.set("thruDate", p.restore ? null : ec.user.nowTimestamp).update()
    ec.message.addMessage(p.restore ? say("The field ${label} is back", {label: field.label}) : endedText(field), "success")
    if (field.isIndexed === "Y") indexOnCommit(field.customFieldId, null)
    return {}
}

// ===== index#CustomField =====

const indexOnCommit = (customFieldId, wasTypeEnumId) => ec.service.special().name(SERVICES + "index#CustomField")
    .parameters({customFieldId, wasTypeEnumId}).registerOnCommit()

// The type an index of a key is made for.
const indexType = type => (type === "CftDecimal" ? "number-decimal" : type === "CftInteger" ? "number-integer" : "id")

function indexDefinition(p) {
    const read = () => find(FIELD, {customFieldId: p.customFieldId}).one()
    const isWanted = field => field.isIndexed === "Y" && (field.thruDate == null || toMillis(field.thruDate) > toMillis(ec.user.nowTimestamp))
    let field = read()
    if (!field) return {}
    const {entityName, fieldKey} = field
    const name = type => `${PREFIX}${fieldKey}:${indexType(type)}`
    if (p.wasTypeEnumId && indexType(p.wasTypeEnumId) !== indexType(field.fieldTypeEnumId)) {
        ec.entity.dropJsonKeyIndex(entityName, name(p.wasTypeEnumId))
    }
    // two changes in a row are two calls, which may end in either order: each looks again after it is done
    for (let at = 0; at < 5; at++) {
        const wanted = isWanted(field)
        const done = wanted ? ec.entity.addJsonKeyIndex(entityName, name(field.fieldTypeEnumId))
            : ec.entity.dropJsonKeyIndex(entityName, name(field.fieldTypeEnumId))
        // finds work without the index, so a database that did not make it is a warning
        if (!done) ec.logger.warn(`The index of the custom field ${entityName} ${fieldKey} was not ${wanted ? "made" : "dropped"}`)
        field = read()
        if (!done || !field || isWanted(field) === wanted) break
    }
    return {}
}

// ===== values =====

const compareValues = (type, a, b) => (NUMBERS.includes(type) ? toDecimal(a).compare(toDecimal(b))
    : type === "CftDateTime" ? toMillis(a) - toMillis(b) : String(a) < String(b) ? -1 : String(a) > String(b) ? 1 : 0)

// A date is midnight UTC. Digits alone are milliseconds, but for eight of them, which a person types for a day; fewer
// than nine would be a moment of the first days of 1970, which nobody means.
const MILLIS = /^-?\d{9,}$/
const dateText = value => {
    const text = value instanceof Date ? String(value.getTime()) : String(value).trim().replace(/^(\d{4})(\d\d)(\d\d)$/, "$1-$2-$3")
    if (/^-?\d{1,8}$/.test(text) && !(value instanceof Date)) return null
    const date = /^-?\d+$/.test(text) ? text : ec.l10n.parseDate(text, /^\d{4}-\d\d-\d\d$/.test(text) ? "yyyy-MM-dd" : null)
    return date == null ? null : ec.l10n.format(date, "yyyy-MM-dd", null, "UTC")
}

// How many digits a number is written with, without the zeros around them.
const digitCount = text => text.replace(/\D/g, "").replace(/^0+|0+$/g, "").length

// A given value in the form its type is stored in, whatever the field asks of it: {value}, or {error} when it is none.
function valueOfType(type, given) {
    const wrong = message => ({error: message})
    if (given !== null && typeof given === "object" && String(given).startsWith("[object ")) return wrong(localize("Give a value, not a map"))
    if (type === "CftChoices") return {value: unique((typeof given === "string" ? given.split(",") : list(given)).map(textOrNull))}
    if (given !== null && typeof given === "object" && list(given).length > 1) return wrong(localize("Give one value"))
    const one = Array.isArray(given) ? given[0] : given
    const text = String(one ?? "").trim()
    if (type === "CftYesNo") {
        if (one === true || /^(y|yes|true)$/i.test(text)) return {value: "Y"}
        if (one === false || /^(n|no|false)$/i.test(text)) return {value: "N"}
        return wrong(localize("Choose Yes or No"))
    }
    if (NUMBERS.includes(type)) {
        const number = typeof one === "string" ? ec.l10n.parseNumber(text, null) : toDecimal(one)
        if (number == null) return wrong(localize("Give a number"))
        if (type === "CftDecimal") {
            // a number is never rounded: one with more digits than a decimal keeps is refused
            if (typeof one === "string" && !/e/i.test(text) && digitCount(text) > digitCount(number.toString())) return wrong(localize("Give a number of at most 28 digits"))
            return {value: number.toString()}
        }
        if (!number.eq(number.setScale(0, "DOWN"))) return wrong(localize("Give a whole number"))
        if (number.abs().compare(WHOLE_MAX) > 0) return wrong(localize("The number is too large"))
        return {value: number.setScale(0, "DOWN").toString()}
    }
    if (type === "CftDate") {
        const value = dateText(one)
        return value == null ? wrong(localize("Give a date")) : {value}
    }
    if (type === "CftDateTime") {
        const at = one instanceof Date || MILLIS.test(text) ? one : /^-?\d+$/.test(text) && typeof one === "string" ? null : ec.l10n.parseTimestamp(text, null)
        return at == null || toMillis(at) == null ? wrong(localize("Give a date and time")) : {value: new Date(toMillis(at)).toISOString()}
    }
    return {value: text}
}

// A given value of a field, as it is stored: {value}, or {error} to say why not. `now` is the stored value, which an
// option or a record that ended since may stay as.
function checkValue(field, given, now) {
    const {type} = field
    const wrong = message => ({error: message})
    const {value, error} = valueOfType(type, given)
    if (error) return wrong(error)
    if (LISTS.includes(type)) {
        const kept = new Set(list(type === "CftChoice" && now != null ? [now] : now))
        const other = list(type === "CftChoice" ? [value] : value)
            .find(one => !kept.has(one) && !field.options.some(option => option.value === one && !option.ended))
        return other === undefined ? {value} : wrong(say("${value} is not one of the options", {value: other}))
    }
    if (type === "CftUser" || type === "CftParty") {
        if (value === now) return {value}
        const record = type === "CftUser" ? {entityName: "moqui.security.UserAccount"} : field.record
        const key = record && ec.entity.getEntityDefinition(record.entityName)?.getPkFieldNames()[0]
        if (!key) return wrong(localize("This server has no records of this type"))
        // a person types a username, where the form does not find users
        const row = find(record.entityName).condition(key, value).one()
            || (type === "CftUser" ? find(record.entityName).condition("username", value).one() : null)
        if (!row || row.disabled === "Y") return wrong(say(type === "CftUser" ? "There is no user ${id}" : "There is no party ${id}", {id: value}))
        return {value: String(row[key])}
    }
    if (TEXTS.includes(type)) {
        const max = field.maxLength ?? MAX_LENGTH[type]
        if (value.length > max) return wrong(say("At most ${max} characters", {max}))
        if (type === "CftLink" && !/^(https?:\/\/|mailto:)[^\s<>"']+$/i.test(value)) {
            return wrong(localize("Give a link that starts with http://, https:// or mailto:"))
        }
        return {value}
    }
    if (field.minValue != null && compareValues(type, value, field.minValue) < 0) return wrong(say("At least ${value}", {value: valueText({type}, field.minValue)}))
    if (field.maxValue != null && compareValues(type, value, field.maxValue) > 0) return wrong(say("At most ${value}", {value: valueText({type}, field.maxValue)}))
    return {value}
}

// A stored value as shown to the user; "" for none.
function valueText(field, value) {
    if (value == null || value === "") return ""
    const label = one => field.options?.find(option => option.value === one)?.label || one
    switch (field.type) {
        case "CftChoices": return list(value).map(label).map(localize).join(", ")
        case "CftChoice": return localize(label(value))
        case "CftYesNo": return localize(value === "Y" ? "Yes" : "No")
        case "CftInteger":
        case "CftDecimal": return ec.l10n.format(toDecimal(value), null)

        case "CftDateTime": return ec.l10n.format(String(storedMillis(value) ?? value), null)
        case "CftUser":
        case "CftParty": {
            const {record} = field
            const key = record && ec.entity.getEntityDefinition(record.entityName)?.getPkFieldNames()[0]
            const row = key && find(record.entityName).condition(key, value).one()
            return (row && record.text && ec.resource.expand(record.text, null, row.getMap())) || String(value)
        }
        default: return String(value)
    }
}

// The definitions for a record: on the screen, and of its type. `all` adds those the user does not see (maySee false), for
// what a service does without telling.
function fieldsFor(entityName, screenPath, record, all = false) {
    return Array.from(ec.entity.getCustomFields(entityName, all)).map(field => Object.assign({}, field, {
        here: !blank(screenPath) && field.screens.length ? field.screens.includes(screenPath) : true,
        ofType: !field.typeFieldName || !field.recordTypes.length || field.recordTypes.includes(record?.[field.typeFieldName])
    }))
}

// The record as it is; its service has checked it.
const recordOf = (entityName, primaryKey) => find(entityName, primaryKey).one()

function getValues(p) {
    const definition = entityOf(p.entityName)
    if (!definition) throw new Error(`${p.entityName} has no custom fields`)
    const entityName = definition.fullEntityName
    const isNew = blank(p.primaryKey) || !Object.keys(p.primaryKey).length
    const record = isNew ? null : recordOf(entityName, p.primaryKey)
    if (!isNew && !record) return {fieldList: []}
    const values = record?.customFields || {}
    const fieldList = []
    for (const field of fieldsFor(entityName, p.screenPath, record)) {
        const ofType = isNew && field.typeFieldName && field.recordTypes.length ? field.recordTypes.includes(p.recordType) : field.ofType
        const value = isNew ? defaultOf(field) : values[field.key] ?? null
        if (!field.here || !ofType || (field.ended && (!p.includeEnded || value == null))) continue
        fieldList.push({name: field.name, key: field.key, label: localize(field.label), help: field.help ? localize(field.help) : null,
            type: field.type, required: field.required, mayChange: field.mayChange && !field.ended, value, text: valueText(field, value),
            options: field.options.filter(option => !option.ended).map(option => ({value: option.value, label: localize(option.label)}))})
    }
    return {fieldList}
}

// What a form was opened with, {key: value}: it posts the text of it as customFieldsRead. Null when nothing says.
function readValues(values) {
    const given = values.customFieldsRead
    if (blank(given)) return null
    try {
        const read = typeof given === "string" ? JSON.parse(given) : given
        if (read && typeof read === "object" && !Array.isArray(read)) return read
    } catch (error) { /* no JSON */ }
    throw new Error("customFieldsRead is not the JSON text of a map of values by key")
}

// The type in which a form and a comparison read a stored value; a moment is read by storedMillis, and the others are
// texts, or lists of them.
const READ_AS = {CftInteger: "BigDecimal", CftDecimal: "BigDecimal", CftDate: "Date"}

// A stored moment in milliseconds, null for a text that is none. As in a form, one that names no offset is in UTC, not in
// the user's zone.
const storedMillis = value => toMillis(ec.l10n.parseTimestamp(String(value), null, null, "UTC"))

const isNone = value => value == null || (typeof value === "object" && !(value instanceof Date) && value.length === 0) || String(value).trim() === ""

// Whether two values of a type are one, however each is written: stored or read as the type (valueOfType). Nothing is
// rounded; line ends, the spaces around a text and the order of a list say nothing.
function isSame(type, a, b) {
    if (isNone(a) || isNone(b)) return isNone(a) && isNone(b)
    const plain = value => {
        if (type === "CftChoices") return JSON.stringify((valueOfType(type, value).value ?? [String(value)]).sort())
        const read = type === "CftDateTime" ? storedMillis(value) ?? value : READ_AS[type] ? basicConvert(value, READ_AS[type])
            : type === "CftYesNo" ? valueOfType(type, value).value ?? value : value
        const text = String(read).replace(/\r\n?/g, "\n").trim()
        return NUMBERS.includes(type) && text.includes(".") ? text.replace(/\.?0+$/, "") : text
    }
    return plain(a) === plain(b)
}

// Whether a form gives back what it was given, `start`: the user left the field alone. It shows a moment without its
// seconds, and in the hour that a clock change repeats without which of the two; a number to twelve decimals; and of a
// list, where one value is chosen, the first.
function isUntouched(type, posted, start) {
    const value = isNone(posted) ? null : valueOfType(type, posted).value ?? posted
    if (isSame(type, value, start)) return true
    if (isNone(value) || isNone(start)) return false
    if (type === "CftChoice") return isSame(type, value, String(list(start)[0]).split(",")[0])
    if (NUMBERS.includes(type)) {
        const shown = ec.l10n.format(basicConvert(start, type === "CftInteger" ? "Long" : "BigDecimal"), null)
        return isSame(type, value, valueOfType(type, shown).value)
    }
    if (type !== "CftDateTime") return false
    const [given, shown] = [toMillis(value), storedMillis(start)].map(at => (at == null ? null : ec.l10n.format(String(at), "yyyy-MM-dd HH:mm:ss.SSS")))
    return given != null && shown != null && shown.startsWith(given.replace(/(:00)?\.000$/, ""))
}

// The value a field has now, which someone gave it meanwhile, in the words of the record pages: who and when, if the audit
// log says.
function changedText(entityName, record, field, now) {
    const value = valueText(field, now) || "–"
    const keys = Object.values(record.getPrimaryKeys()).map(String)
    const query = find("moqui.entity.EntityAuditLog", {changedEntityName: entityName, changedFieldName: field.name, pkPrimaryValue: keys[0]})
    if (keys.length > 1) query.condition("pkSecondaryValue", keys[1])
    const change = keys.length > 2 ? null : query.orderBy("-changedDate").limit(1).list()[0]
    const user = change?.changedByUserId ? find("moqui.security.UserAccount", {userId: change.changedByUserId}).one() : null
    if (!user) return say("changed to ${value}", {value})
    const [today, day] = [ec.user.nowTimestamp, change.changedDate].map(at => ec.l10n.format(at, "yyyy-MM-dd HH:mm"))
    return say("${name} set ${value} at ${time}", {name: user.userFullName || user.username, value,
        time: day.slice(0, 10) === today.slice(0, 10) ? day.slice(11) : day})
}

const defaultOf = field => (field.defaultValue == null ? null : field.type === "CftChoices" ? field.defaultValue.split(",") : field.defaultValue)

// The values that a form's or a service's map gives, by key: customFields.key, customFields.key:type, and a map customFields of
// either; of two spellings of one key the last. Any other name is the caller's own. Who checks a value before
// store#CustomFieldValues reads it here, so that no spelling goes past the check.
function givenValues(values) {
    const given = new Map()
    const names = new Set(Object.keys(values || {}))
    for (const [name, value] of Object.entries(values || {})) {
        if (name === "customFields" && value !== null && typeof value === "object") {
            for (const [key, found] of Object.entries(value)) given.set(key.split(":")[0], found)
        } else if (name.startsWith(PREFIX)) {
            const key = name.slice(PREFIX.length).split(":")[0]
            const [, widgetKey, suffix] = /^([A-Za-z0-9]+)_(op|not|ic|display)$/.exec(key) || []
            if (!widgetKey) given.set(key, value)
            // what a widget posts beside the value; the operator alone is a list with nothing chosen
            else if (suffix === "op" && !names.has(PREFIX + widgetKey)) given.set(widgetKey, null)
        }
    }
    return given
}

function storeValues(p) {
    const definition = entityOf(p.entityName)
    if (!definition) throw new Error(`${p.entityName} has no custom fields`)
    // most likely a service that passes on a parameter it does not declare: nothing would be stored, and nobody told
    if (p.values == null) throw new Error("store#CustomFieldValues has no values: declare a Map parameter for them, and pass it what the form posted")
    const entityName = definition.fullEntityName
    // two saves at once: the second waits here, then sees what the first wrote
    const record = find(entityName, p.primaryKey).forUpdate(true).one()
    if (!record) throw new Error(`${entityName} ${JSON.stringify(p.primaryKey)} not found`)
    const refuseValue = (name, message) => ec.message.addValidationError(null, name, SERVICES + "store#CustomFieldValues", message)
    // a new record is given all that its form shows, what it started from too: a copy's values, or some known beforehand
    const read = p.isCreate ? null : readValues(p.values)
    const screenPath = textOrNull(p.screenPath) || textOrNull(p.values.customFieldsScreen)
    // a form that says no more than its screen took the record for a new one: it posts what it shows as given, over what
    // someone else changed meanwhile
    if (!read && !p.isCreate && !blank(p.values.customFieldsScreen)) {
        ec.logger.error(`No custom fields stored for ${entityName}: the form on ${JSON.stringify(screenPath)} is one of a new record, as its map lacks the primary key, or the service leaves out isCreate`)
        ec.message.addError(localize("Nothing was saved, as there is a fault in this form. Please tell an administrator"))
        return {changedNames: []}
    }
    // a form says what each field started from; for another caller the record is one version
    if (!read && !p.isCreate && p.lastUpdatedStamp != null && toMillis(p.lastUpdatedStamp) !== toMillis(record.lastUpdatedStamp)) {
        ec.message.addError(localize("Someone else changed this record since you opened it. Open it again and make your change"))
        return {changedNames: []}
    }

    const given = givenValues(p.values)
    const names = new Set(Object.keys(p.values))
    const typed = p.recordValues ? Object.assign({}, record.getMap(), p.recordValues) : record
    const fields = new Map(fieldsFor(entityName, screenPath, typed, true).map(field => [field.key, field]))
    const values = record.customFields || {}
    const patch = {}
    const asks = field => field.required && !p.skipRequired
    for (const [key, raw] of given) {
        const field = fields.get(key)
        const name = PREFIX + key
        const start = read && Object.hasOwn(read, key) ? read[key] : undefined
        const empty = isNone(raw)
        if (!field?.maySee || !field.mayChange) {
            // what the user left as the form showed it is not theirs to change, nor to be refused: the field may have been
            // limited since. One the user may not change says the same as one that is not there, so its type is not asked
            const leftAlone = p.isCreate ? empty : start !== undefined && TYPES.some(type => isUntouched(type, raw, start))
            if (!leftAlone) refuseValue(name, say("There is no custom field ${key} that you may change", {key}))
            continue
        }
        // another may have changed it, or what the field asks
        if (start !== undefined && isUntouched(field.type, raw, start)) continue
        // a form posts the fields of every type of record too, and hides those that are not of the type it posts. One that
        // it showed is refused below: the record's type is another since
        if (!field.ofType && names.has(field.typeFieldName) && !field.recordTypes.includes(p.values[field.typeFieldName])) continue
        const now = values[key] ?? null
        if (isSame(field.type, empty ? null : valueOfType(field.type, raw).value ?? raw, now)) {
            // it is so already; only a new record must have what it requires
            if (p.isCreate && empty && asks(field) && field.ofType) refuseValue(name, say("${label} is required", {label: localize(field.label)}))
        } else if (start !== undefined && !isSame(field.type, start, now)) {
            refuseValue(name, say("Not saved, as this changed meanwhile: ${changes}",
                {changes: `${localize(field.label)} (${changedText(entityName, record, field, now)})`}))
        } else if (field.ended || !field.ofType) {
            // a form that was open since then posts it: its value may stay or go
            if (!empty) refuseValue(name, field.ended ? localize("This field has ended") : localize("This field is not for this type of record"))
            else if (now != null && field.ended) patch[field.typedKey] = null
        } else if (empty) {
            if (asks(field)) refuseValue(name, say("${label} is required", {label: localize(field.label)}))
            else if (now != null) patch[field.typedKey] = null
        } else {
            const checked = checkValue(field, raw, now)
            if (checked.error) refuseValue(name, checked.error)
            else patch[field.typedKey] = checked.value
        }
    }
    if (p.isCreate) {
        // a default is set for a field the user does not see too, without telling
        for (const field of fields.values()) {
            if ((given.has(field.key) && field.maySee && field.mayChange) || !isNone(values[field.key])) continue
            if (field.ended || !field.ofType || !field.here) continue
            if (field.defaultValue != null) {
                const checked = checkValue(field, defaultOf(field))
                // else an option or a user that ended since the default was set
                if (!checked.error) patch[field.typedKey] = checked.value
            }
            // only what the user may give is asked for
            if (asks(field) && field.mayChange && patch[field.typedKey] == null) refuseValue(field.name, say("${label} is required", {label: localize(field.label)}))
        }
    }
    if (ec.message.hasError()) return {changedNames: []}
    const changedNames = Object.keys(patch).filter(typed => !sameValue(patch[typed], values[typed.split(":")[0]]))
    if (!changedNames.length) return {changedNames: []}
    const seen = changedNames.map(typed => typed.split(":")[0]).filter(key => fields.get(key).maySee)
    if (p.checkOnly) return {changedNames: seen.map(key => PREFIX + key), changedValues: Object.fromEntries(seen.map(key => [key, patch[fields.get(key).typedKey]]))}
    const changed = Object.fromEntries(changedNames.map(typed => [typed, patch[typed]]))
    ec.service.sync().name("update#" + entityName).parameters(Object.assign({}, record.getPrimaryKeys(), {customFields: changed})).call()
    if (ec.message.hasError()) return {changedNames: []}
    return {changedNames: seen.map(key => PREFIX + key)}
}

const sameValue = (a, b) => (Array.isArray(a) ? JSON.stringify(a) === JSON.stringify(list(b)) : String(a ?? "") === String(b ?? ""))

const operations = {findDefinitions, storeDefinition, endDefinition, indexDefinition, getValues, storeValues}

function execute(operation, parameters) {
    if (!operations[operation]) throw new Error("Unknown custom field operation " + operation)
    return operations[operation](parameters || {}) || {}
}

;({execute, givenValues, valueText, checkValue})
