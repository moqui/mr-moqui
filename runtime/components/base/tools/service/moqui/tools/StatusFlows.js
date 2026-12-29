/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */
// The status flows as Tools › Status Flows shows and changes them (StatusFlowServices.xml). A flow has statuses (StatusFlowItem) and
// transitions between them (StatusFlowTransition). Many have no items: their statuses are those that their transitions name.
//
// Only the instance's own flows change here. One with a managedBy is kept by that component, in its data or by its own services with
// what they keep beside it, and is copied instead.
//
// A transition of any flow counts for a record whose entity names no flow of its own (status-flow-field, docs/logic/Services.md), so an
// own flow may not open what a flow keeps for a permission: see keptFor.
//
// The rows are read and written with the caller's authorization, as Tools' data grid does: the user's grant of the Tools app, to
// create, update or delete. Only what decides a change is read past it.
const {
    blank,
    textOrNull: text,
    find,
    call,
    checkedFind
} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const FLOW = "moqui.basic.StatusFlow"
const ITEM = "moqui.basic.StatusFlowItem"
const MOVE = "moqui.basic.StatusFlowTransition"
const STATUS = "moqui.basic.StatusItem"
const NAME_LENGTH = 60
const L = (words, parameters) => ec.resource.expand(ec.l10n.localize(words), "", parameters || {})
// Read past the cache: what is asked here decides a change.
const stored = (entity, fields) => Array.from(checkedFind(entity, fields).useCache(false).list())
const storedOne = (entity, fields) => checkedFind(entity, fields).useCache(false).one()
const refuse = (words, parameters) => {
    ec.message.addError(L(words, parameters))
    return {}
}

// ---- what a flow has ----
const statusName = statusId => storedOne(STATUS, {statusId})?.description || statusId
const nameOf = flow => flow.description || flow.statusFlowId
/* a localized field as it was typed: a script's read gives the text in the user's language, which is not to be written back */
const typed = (row, field) => row.getOriginalDbValue(field) || null
const pair = move => move.statusId + ">" + move.toStatusId
/* the transitions of a flow in order, those from a status of a type when one is given */
function movesOf(statusFlowId, statusTypeId) {
    const query = checkedFind(MOVE + "FromAndTo", {statusFlowId}).orderBy(
        "fromSequenceNum,statusId,transitionSequence,toSequenceNum,toStatusId"
    )
    return Array.from((blank(statusTypeId) ? query : query.condition("fromStatusTypeId", statusTypeId)).list())
}
/* the ids of the statuses of a flow */
const idsOf = (items, moves) =>
    Array.from(new Set([...items.map(item => item.statusId), ...moves.flatMap(move => [move.statusId, move.toStatusId])]))
/* statuses by their ids, in order */
const statusesOf = ids =>
    ids.length ? Array.from(checkedFind(STATUS).condition("statusId", "in", ids).orderBy("sequenceNum,statusId").list()) : []
/* the types that the statuses of a flow are of: two at most, which is several */
const someTypes = statusFlowId =>
    Array.from(
        checkedFind(MOVE + "FromAndTo", {statusFlowId})
            .selectField("fromStatusTypeId")
            .distinct(true)
            .limit(2)
            .list(),
        row => row.fromStatusTypeId
    )
/* what names a flow besides its own statuses and transitions: the entities with a relationship to it, {entityName, field, label} */
const usersOf = () =>
    Array.from(ec.entity.getEntityDefinition(FLOW).getRelationshipsInfo(true))
        .filter(({relatedEntityName}) => ![ITEM, MOVE].includes(relatedEntityName))
        .map(info => ({entityName: info.relatedEntityName, field: info.keyMap.statusFlowId, label: info.prettyName}))
        .filter(({field}) => field)
/* the kinds of record that name the flow, past the caller's filters: a record they do not see uses it too */
const usedBy = statusFlowId =>
    usersOf()
        .filter(
            ({entityName, field}) =>
                Number(
                    find(entityName, {[field]: statusFlowId})
                        .limit(1)
                        .count()
                ) > 0
        )
        .map(({label}) => L(label))

// ---- what may change ----
/* Runs change with the flow, locked until its transaction ends, unless it is none of the instance's own. */
function changing(statusFlowId, change) {
    const flow = checkedFind(FLOW, {statusFlowId}).forNoKeyUpdate(true).one()
    if (!flow) return refuse("There is no status flow ${statusFlowId}", {statusFlowId})
    if (flow.managedBy) {
        const words = {component: flow.managedBy, statusFlowId}
        return refuse(
            "The component ${component} keeps the status flow ${statusFlowId}: change it in that component's own settings, where it has them. A copy is a separate flow, which that application does not take by itself",
            words
        )
    }
    return change(flow)
}
/* The permissions that other flows keep a change of status for, by pair: (move) => a list, empty for one that is open. With such a
 * transition in the Default flow for everyone it is open to all; one open in another flow alone may be that flow's records' only. */
function keptFor(exceptFlowId) {
    const kept = new Map()
    const all = Array.from(find(MOVE).condition("userPermissionId", "is-not-null", null).useCache(false).list())
    for (const move of all.filter(({statusFlowId}) => statusFlowId !== exceptFlowId))
        kept.set(pair(move), (kept.get(pair(move)) || new Set()).add(move.userPermissionId))
    const isOpen = ({statusId, toStatusId}) =>
        find(MOVE, {statusFlowId: "Default", statusId, toStatusId, userPermissionId: null}).useCache(false).count() > 0
    return move => (kept.has(pair(move)) && !isOpen(move) ? Array.from(kept.get(pair(move))) : [])
}
/* a name as it is typed, or null with an error */
function named(value, isRequired) {
    const name = text(value) || ""
    const problem =
        !name && isRequired
            ? "Give it a name"
            : name.length > NAME_LENGTH
              ? "A name has at most ${length} characters"
              : /[<>$]/.test(name)
                ? "A name has no <, > or $"
                : null
    if (!problem) return name
    refuse(problem, {length: NAME_LENGTH})
    return null
}
/* whether the statuses may be in the flow: each is there, and of the flow's type when it has one */
function fits(flow, ...statusIds) {
    for (const statusId of statusIds) {
        const status = blank(statusId) ? null : storedOne(STATUS, {statusId})
        if (!status) return refuse("There is no status ${statusId}", {statusId: statusId || ""}) && false
        if (flow.statusTypeId && status.statusTypeId !== flow.statusTypeId)
            return (
                refuse("${status} is not a status of the flow's type, ${type}", {
                    status: status.description || statusId,
                    type: storedOne("moqui.basic.StatusType", {statusTypeId: flow.statusTypeId})?.description || flow.statusTypeId
                }) && false
            )
    }
    return true
}
/* Gives the statuses that a change needs to have a StatusFlowItem theirs; in a flow with none, every status of it. A status bar shows
 * the statuses that have one as the flow's stages, so a flow may leave some out (InvoicePayable does, the other side's), and those
 * stay out. */
function withItems(statusFlowId, ...needed) {
    const known = stored(ITEM, {statusFlowId}).map(item => item.statusId)
    const wanted = known.length ? needed : idsOf([], stored(MOVE, {statusFlowId}))
    for (const statusId of wanted) if (!known.includes(statusId)) call("create#" + ITEM, {statusFlowId, statusId})
}

// ---- what the page shows ----
/* the flows, {statusFlowId, text}: with a type those that have a status of it, Default first */
function flowOptions({statusTypeId}) {
    let query = checkedFind(FLOW)
    if (!blank(statusTypeId)) {
        const idsIn = (entity, field) =>
            Array.from(
                checkedFind(entity, {[field]: statusTypeId})
                    .selectField("statusFlowId")
                    .distinct(true)
                    .list(),
                row => row.statusFlowId
            )
        const ids = [
            ...idsIn(FLOW, "statusTypeId"),
            ...idsIn(ITEM + "Detail", "statusTypeId"),
            ...idsIn(MOVE + "FromAndTo", "fromStatusTypeId"),
            ...idsIn(MOVE + "FromAndTo", "toStatusTypeId")
        ]
        if (!ids.length) return {flowList: []}
        query = query.condition("statusFlowId", "in", Array.from(new Set(ids)))
    }
    const isDefault = flow => flow.statusFlowId === "Default"
    return {
        flowList: Array.from(query.orderBy("description,statusFlowId").list())
            .sort((left, right) => isDefault(right) - isDefault(left))
            .map(flow => ({statusFlowId: flow.statusFlowId, text: flow.statusFlowId + ": " + nameOf(flow)}))
    }
}
/* a flow as the page shows it (get#StatusFlow) */
function flowInfo({statusFlowId, statusTypeId}) {
    const flow = blank(statusFlowId) ? null : storedOne(FLOW, {statusFlowId})
    if (!flow) return {}
    const shown = {
        statusFlowId,
        description: (!flow.managedBy && typed(flow, "description")) || nameOf(flow),
        statusTypeId: flow.statusTypeId,
        managedBy: flow.managedBy,
        isOwn: !flow.managedBy,
        keptText: flow.managedBy
            ? L(
                  "The component ${component} keeps this flow: it is changed in that component's own settings, where it has them. A copy is a separate flow, which that application does not take by itself.",
                  {component: flow.managedBy}
              )
            : null
    }
    // a name as a button shows it, but in a flow that is edited here as it was typed (Place##Order: one of several uses of the word)
    const label = move =>
        move.transitionName && flow.managedBy ? ec.l10n.localize(move.transitionName) : typed(move, "transitionName") || ""
    const types = flow.statusTypeId ? [flow.statusTypeId] : someTypes(statusFlowId)
    if (types.length > 1 && blank(statusTypeId)) return {flow: shown, needsType: true, statusList: [], transitionList: []}
    const typeId = types.length > 1 ? statusTypeId : null
    const moves = movesOf(statusFlowId, typeId)
    const items = stored(ITEM, {statusFlowId})
    const byId = new Map(items.map(item => [item.statusId, item]))
    const ids = idsOf(items, moves)
    const inMoves = idsOf([], moves)
    const statuses = statusesOf(ids).filter(
        status => !typeId || status.statusTypeId === typeId || inMoves.includes(status.statusId)
    )
    return {
        flow: shown,
        needsType: false,
        // what a copy is of: a flow of statuses of many types is copied for one
        copyTypeId: flow.statusTypeId || typeId || types[0] || null,
        statusList: statuses.map(status => {
            const isFirst = byId.get(status.statusId)?.isInitial === "Y"
            const count = moves.filter(move => [move.statusId, move.toStatusId].includes(status.statusId)).length
            return {
                statusId: status.statusId,
                description: status.description || status.statusId,
                sequenceNum: status.sequenceNum,
                statusCode: status.statusCode,
                isFirst,
                next: moves
                    .filter(move => move.statusId === status.statusId)
                    .map(move => ({id: move.toStatusId, label: label(move)})),
                transitionCount: count
            }
        }),
        transitionList: moves.map(move => ({
            statusId: move.statusId,
            toStatusId: move.toStatusId,
            fromDescription: move.fromDescription || move.statusId,
            toDescription: move.toDescription || move.toStatusId,
            fromSequenceNum: move.fromSequenceNum,
            transitionSequence: move.transitionSequence,
            transitionName: label(move),
            userPermissionId: move.userPermissionId
        })),
        usedText: flow.managedBy ? null : usedBy(statusFlowId).join(", ")
    }
}
/* what the form of a transition or of a new status chooses from (get#StatusFlowOptions): the flow's statuses, and with others those of
 * its type that it has not */
function statusOptions({statusFlowId}) {
    const flow = storedOne(FLOW, {statusFlowId})
    if (!flow) return {}
    const ids = idsOf(stored(ITEM, {statusFlowId}), stored(MOVE, {statusFlowId}))
    const known = statusesOf(ids)
    const types = flow.statusTypeId ? [flow.statusTypeId] : Array.from(new Set(known.map(status => status.statusTypeId)))
    const all = types.length
        ? Array.from(checkedFind(STATUS).condition("statusTypeId", "in", types).orderBy("sequenceNum,statusId").list())
        : []
    const option = status => ({
        key: status.statusId,
        text: (status.description || status.statusId) + " (" + status.statusId + ")"
    })
    return {
        flowName: nameOf(flow),
        statusOptions: all.map(option),
        otherOptions: all.filter(status => !ids.includes(status.statusId)).map(option)
    }
}

// ---- changes ----
/* Makes a flow of the instance's own with the statuses and transitions of another, of one type when that has several. */
function copyFlow({statusFlowId, newStatusFlowId, description, statusTypeId}) {
    const from = storedOne(FLOW, {statusFlowId})
    if (!from) return refuse("There is no status flow ${statusFlowId}", {statusFlowId})
    const typeId = from.statusTypeId || text(statusTypeId)
    if (!typeId && someTypes(statusFlowId).length > 1)
        return refuse("${name} has statuses of many types: choose the type to copy", {name: nameOf(from)})
    if (typeId && !storedOne("moqui.basic.StatusType", {statusTypeId: typeId}))
        return refuse("There is no status type ${statusTypeId}", {statusTypeId: typeId})
    const id = text(newStatusFlowId)
    if (id && !/^[A-Za-z0-9_.-]{1,40}$/.test(id))
        return refuse("An ID has at most 40 letters, digits, dots, dashes and underscores")
    if (id && find(FLOW, {statusFlowId: id}).useCache(false).one())
        return refuse("There is a status flow ${statusFlowId} already", {statusFlowId: id})
    const name = named(description, true)
    if (name === null) return {}
    const ofType = new Set(typeId ? stored(STATUS, {statusTypeId: typeId}).map(status => status.statusId) : [])
    const isCopied = statusId => !typeId || ofType.has(statusId)
    const kept = keptFor(null)
    const moves = stored(MOVE, {statusFlowId}).filter(move => isCopied(move.statusId) && isCopied(move.toStatusId))
    const isLeft = move => !move.userPermissionId && kept(move).length > 0
    const {statusFlowId: madeId} = call("create#" + FLOW, {
        ...(id ? {statusFlowId: id} : {}),
        statusTypeId: typeId,
        description: name
    })
    for (const {statusId, isInitial} of stored(ITEM, {statusFlowId}).filter(item => isCopied(item.statusId)))
        call("create#" + ITEM, {statusFlowId: madeId, statusId, isInitial})
    for (const move of moves.filter(row => !isLeft(row))) {
        const {statusId, toStatusId, transitionSequence, conditionExpression, userPermissionId} = move
        call("create#" + MOVE, {
            statusFlowId: madeId,
            statusId,
            toStatusId,
            transitionSequence,
            transitionName: typed(move, "transitionName"),
            conditionExpression,
            userPermissionId
        })
    }
    const left = moves
        .filter(isLeft)
        .map(move => L("${from} to ${to}", {from: statusName(move.statusId), to: statusName(move.toStatusId)}))
    const message = L("${name} made, with the statuses and transitions of ${from}", {name, from: nameOf(from)})
    return {
        statusFlowId: madeId,
        message: left.length
            ? message +
              ". " +
              L("Left out, since a flow keeps them for a permission: ${transitions}", {transitions: left.join(", ")})
            : message
    }
}
const renameFlow = ({statusFlowId, description}) =>
    changing(statusFlowId, () => {
        const name = named(description, true)
        if (name === null) return {}
        call("update#" + FLOW, {statusFlowId, description: name})
        return {message: L("${name} saved", {name})}
    })
/* Deletes a flow that no record names, with its statuses and transitions. */
const deleteFlow = ({statusFlowId}) =>
    changing(statusFlowId, flow => {
        const users = usedBy(statusFlowId)
        if (users.length)
            return refuse("${name} stays: it is used by ${records}", {name: nameOf(flow), records: users.join(", ")})
        for (const {statusId, toStatusId} of stored(MOVE, {statusFlowId}))
            call("delete#" + MOVE, {statusFlowId, statusId, toStatusId})
        for (const {statusId} of stored(ITEM, {statusFlowId})) call("delete#" + ITEM, {statusFlowId, statusId})
        call("delete#" + FLOW, {statusFlowId})
        return {message: L("${name} deleted", {name: nameOf(flow)})}
    })
/* The fields of a transition that are given (null: not given, so it stays; empty: cleared), or null with an error. */
function moveFields(key, {transitionName, transitionSequence, userPermissionId}) {
    const fields = {}
    if (transitionName != null) {
        const name = named(transitionName, false)
        if (name === null) return null
        fields.transitionName = name || null
    }
    if (transitionSequence != null) {
        const sequence = String(transitionSequence).trim()
        if (!/^\d{0,4}$/.test(sequence)) return refuse("The sequence is a whole number") && null
        fields.transitionSequence = sequence === "" ? null : Number(sequence)
    }
    if (userPermissionId != null) {
        fields.userPermissionId = text(userPermissionId)
        if (fields.userPermissionId && !storedOne("moqui.security.UserPermission", {userPermissionId: fields.userPermissionId}))
            return refuse("There is no permission ${userPermissionId}", {userPermissionId}) && null
    }
    return fields
}
/* whether the transition may be for the permission, or for everyone with none: refused with an error when other flows keep it for others */
function mayOpen(key, userPermissionId) {
    const kept = keptFor(key.statusFlowId)(key)
    if (!kept.length || kept.includes(userPermissionId)) return true
    refuse(
        "${from} to ${to} is kept for a permission in another flow, and a transition of any flow counts: give it that permission here too (${permissions})",
        {
            from: statusName(key.statusId),
            to: statusName(key.toStatusId),
            permissions: kept.sort().join(", ")
        }
    )
    return false
}
const createMove = p =>
    changing(p.statusFlowId, flow => {
        const {statusFlowId, statusId, toStatusId} = p
        const key = {statusFlowId, statusId, toStatusId}
        if (!fits(flow, statusId, toStatusId)) return {}
        if (statusId === toStatusId) return refuse("A transition goes to another status")
        const words = {from: statusName(statusId), to: statusName(toStatusId)}
        if (storedOne(MOVE, key)) return refuse("There is a transition from ${from} to ${to} already", words)
        const fields = moveFields(key, p)
        if (!fields || !mayOpen(key, fields.userPermissionId)) return {}
        const items = stored(ITEM, {statusFlowId})
        const known = idsOf(items, stored(MOVE, {statusFlowId}))
        call("create#" + MOVE, {...key, ...fields})
        // a status that comes with the transition is one of the flow's
        if (items.length) withItems(statusFlowId, ...[statusId, toStatusId].filter(id => !known.includes(id)))
        return {message: L("${from} to ${to} added", words)}
    })
const updateMove = p =>
    changing(p.statusFlowId, () => {
        const {statusFlowId, statusId, toStatusId} = p
        const key = {statusFlowId, statusId, toStatusId}
        const words = {from: statusName(statusId), to: statusName(toStatusId)}
        const move = storedOne(MOVE, key)
        if (!move) return refuse("There is no transition from ${from} to ${to}", words)
        const fields = moveFields(key, p)
        if (!fields) return {}
        const isKept = fields.userPermissionId !== undefined && fields.userPermissionId !== (move.userPermissionId || null)
        if (isKept && !mayOpen(key, fields.userPermissionId)) return {}
        call("update#" + MOVE, {...key, ...fields})
        return {message: L("${from} to ${to} saved", words)}
    })
const deleteMove = ({statusFlowId, statusId, toStatusId}) =>
    changing(statusFlowId, () => {
        const key = {statusFlowId, statusId, toStatusId}
        const words = {from: statusName(statusId), to: statusName(toStatusId)}
        if (!storedOne(MOVE, key)) return refuse("There is no transition from ${from} to ${to}", words)
        // its statuses stay in the flow, one that no other transition names too
        const others = stored(MOVE, {statusFlowId}).filter(move => pair(move) !== pair(key))
        const alone = [statusId, toStatusId].filter(id => !idsOf([], others).includes(id))
        if (alone.length) withItems(statusFlowId, ...alone)
        call("delete#" + MOVE, key)
        return {message: L("${from} to ${to} removed", words)}
    })
const addStatus = ({statusFlowId, statusId, isInitial}) =>
    changing(statusFlowId, flow => {
        if (!fits(flow, statusId)) return {}
        const status = statusName(statusId)
        if (idsOf(stored(ITEM, {statusFlowId}), stored(MOVE, {statusFlowId})).includes(statusId))
            return refuse("${status} is in the flow already", {status})
        withItems(statusFlowId)
        call("create#" + ITEM, {statusFlowId, statusId, isInitial: isInitial === "Y" ? "Y" : "N"})
        return {message: L("${status} added", {status})}
    })
const setFirst = ({statusFlowId, statusId, isInitial}) =>
    changing(statusFlowId, () => {
        const status = statusName(statusId)
        if (!idsOf(stored(ITEM, {statusFlowId}), stored(MOVE, {statusFlowId})).includes(statusId))
            return refuse("${status} is not in the flow", {status})
        withItems(statusFlowId, statusId)
        call("update#" + ITEM, {statusFlowId, statusId, isInitial: isInitial === "Y" ? "Y" : "N"})
        const words =
            isInitial === "Y" ? "${status} is marked as a first status" : "${status} is not marked as a first status any more"
        return {message: L(words, {status})}
    })
/* Takes a status out of a flow with the transitions from it and to it. */
const removeStatus = ({statusFlowId, statusId}) =>
    changing(statusFlowId, () => {
        const status = statusName(statusId)
        const moves = stored(MOVE, {statusFlowId})
        const items = stored(ITEM, {statusFlowId})
        if (!idsOf(items, moves).includes(statusId)) return refuse("${status} is not in the flow", {status})
        const isOwn = move => [move.statusId, move.toStatusId].includes(statusId)
        const own = moves.filter(isOwn)
        // the statuses that its transitions alone name stay in the flow
        const others = moves.filter(move => !isOwn(move))
        withItems(statusFlowId, ...idsOf([], own).filter(id => !idsOf([], others).includes(id)))
        for (const move of own) call("delete#" + MOVE, {statusFlowId, statusId: move.statusId, toStatusId: move.toStatusId})
        call("delete#" + ITEM, {statusFlowId, statusId})
        return {message: L("${status} taken out, with its transitions: ${count}", {status, count: own.length})}
    })

;({
    flowOptions,
    flowInfo,
    statusOptions,
    copyFlow,
    renameFlow,
    deleteFlow,
    createMove,
    updateMove,
    deleteMove,
    addStatus,
    setFirst,
    removeStatus
})
