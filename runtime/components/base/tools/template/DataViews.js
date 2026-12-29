// What a data view (Tools › Data › Views, a moqui.entity.view.DbViewEntity) may be made of and show: what the other tools take of
// any entity. Each function gives a refusal's text, or null.
const EVERY = "moqui.basic.Enumeration"

// Whether the tools leave the field out of a record of the entity or view, by its name or by the field a view reads it from. An
// encrypted field is not one: it is answered as whether it is set.
function isLeftOut(entityName, fieldName) {
    const shown = WebUtilities.genericRecord({_entity: entityName, [fieldName]: {}})
    return !shown || !(Object.hasOwn(shown, fieldName) || Object.hasOwn(shown, fieldName + "IsSet"))
}
const entityRefusal = entityName =>
    WebUtilities.isRestrictedGenericEntity(entityName)
        ? ec.resource.expand("Entity ${entityName} is not available through this tool", "", {entityName})
        : null
const fieldRefusal = (entityName, fieldName) =>
    entityRefusal(entityName) ||
    (isLeftOut(entityName, fieldName)
        ? ec.resource.expand("Field ${fieldName} of ${entityName} is not available through this tool", "", {entityName, fieldName})
        : null)

// A view that is there: a field left out by its own name is no column of the page, and one that a view has under another name is
// for who edits the view to take out.
function viewRefusal(viewName) {
    const refused = entityRefusal(viewName)
    if (refused) return refused
    const names = Array.from(ec.entity.getEntityDefinition(viewName)?.getAllFieldNames() || [])
    const renamed = names.find(name => isLeftOut(viewName, name) && !isLeftOut(EVERY, name))
    return renamed ? fieldRefusal(viewName, renamed) : null
}

;({entityRefusal, fieldRefusal, viewRefusal})
