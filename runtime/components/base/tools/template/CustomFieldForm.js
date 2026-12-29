// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The form of a custom field (screen/System/Settings/CustomFields/EditField.xml) to and from what
// org.moqui.impl.CustomFieldServices store#CustomField takes. The options of a list are a line each: "value = label", or
// the label alone for a new one.
const list = value => (value == null || value === "" ? [] : Array.isArray(value) ? value
    : typeof value === "object" ? Array.from(value) : String(value).split(","))
const optionLines = options => list(options).filter(option => !option.ended)
    .map(option => `${option.optionValue} = ${option.label}`).join("\n")

function optionsOf(text) {
    return String(text ?? "").split(/\r?\n/).map(line => line.trim()).filter(line => line).map(line => {
        const at = line.indexOf("=")
        return at < 0 ? {label: line} : {optionValue: line.slice(0, at).trim(), label: line.slice(at + 1).trim()}
    })
}

// The options of a choice with what the field has now, which may be none of them: a screen no app names, or a group.
function withHeld(options, held) {
    const out = list(options)
    const added = list(held).map(item => (typeof item === "object" ? item : {value: item, label: item}))
        .filter(item => !out.some(option => option.value === item.value))
    return out.concat(added)
}

// The limits and the default of a number as the user writes numbers, which is how store#CustomField reads them.
function ownNumbers(field) {
    if (!["CftInteger", "CftDecimal"].includes(field.fieldTypeEnumId)) return {}
    return Object.fromEntries(["defaultValue", "minValue", "maxValue"].filter(name => field[name])
        .map(name => [name, ec.l10n.format(toDecimal(field[name]), null)]))
}

// What the form shows for a field, or for a new one.
function values(field) {
    if (!field) return {limitToGroups: "N", isRequired: "N", showInList: "N", isFilter: "N", isIndexed: "N"}
    const groups = change => field.userGroups.filter(group => !change || group.mayChange === "Y").map(group => group.userGroupId)
    return Object.assign({}, field, ownNumbers(field), {optionText: optionLines(field.options), seeGroups: groups(false), changeGroups: groups(true)})
}

// What store#CustomField takes of a posted form: a checkbox left clear posts nothing, and an empty choice is an empty list.
function parameters(posted) {
    const change = list(posted.changeGroups)
    const yes = name => (posted[name] === "Y" || posted[name] === true || posted[name] === "true" ? "Y" : "N")
    const given = {}
    for (const name of ["customFieldId", "revision", "entityName", "fieldKey", "label", "help", "fieldTypeEnumId", "defaultValue", "minValue",
        "maxValue", "maxLength", "sequenceNum", "typeFieldName"]) given[name] = posted[name] === "" ? null : posted[name] ?? null
    for (const name of ["isRequired", "showInList", "isFilter", "isIndexed"]) given[name] = yes(name)
    // a limit the user may not change is text in the form, which posts nothing of it
    if (posted.limitToGroups != null) {
        given.limitToGroups = yes("limitToGroups")
        given.userGroups = [...new Set([...list(posted.seeGroups), ...change])].map(userGroupId => ({userGroupId, mayChange: change.includes(userGroupId) ? "Y" : "N"}))
    }
    return Object.assign(given, {options: optionsOf(posted.optionText), screens: list(posted.screens), recordTypes: list(posted.recordTypes)})
}

// The errors of store#CustomField, each on the form's field for what the service names.
const FIELDS = {options: "optionText", userGroups: "seeGroups"}
function showErrors() {
    const wrong = Array.from(ec.message.validationErrors)
    if (!wrong.some(error => FIELDS[error.field])) return
    const others = Array.from(ec.message.errors).filter(message => !wrong.some(error => error.message === message))
    ec.message.clearErrors()
    others.forEach(message => ec.message.addError(message))
    for (const error of wrong) ec.message.addValidationError(null, FIELDS[error.field] || error.field, null, error.message)
}

;({values, parameters, withHeld, showErrors})
