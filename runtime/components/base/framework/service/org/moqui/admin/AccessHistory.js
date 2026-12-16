// The dated history of the authorization rows that have no dates of their own (moqui.security.AuthzHistory,
// plans/archive/Sealed-Secrets.md §3.10, S13): an artifact group's members, an artifact rule or app gate (ArtifactAuthz), its row
// rules (ArtifactAuthzFilter) and the filter sets and filters.
//
// record: what the rules of AccessHistory.eecas.xml call after each create, update and delete, with the row before and
// after. A record that cannot be written is logged and the write it follows goes on.
//
// withDeleted: for the rows with dates of their own (UserGroupMember, UserGroupPermission: their from and thru dates are
// audit-logged), only a delete leaves no trace, so their deletes are recorded too, and the rows deleted since a time are
// put back beside the rows as they are now; their own dates then say whether each held then.
//
// asOf: the rows of one of these entities as they were at a time. A row whose last change at or before then is a delete
// is gone; one changed only later is as its first change found it (none, when that change made it); one never changed
// since the history began is as it is now, and marked undated: it was there when the history began, and before that is
// not known.

const HISTORY = "moqui.security.AuthzHistory"
const KEYS = {
    "moqui.security.ArtifactGroupMember": ["artifactGroupId", "artifactName", "artifactTypeEnumId"],
    "moqui.security.ArtifactAuthz": ["artifactAuthzId"],
    "moqui.security.ArtifactAuthzFilter": ["artifactAuthzId", "entityFilterSetId"],
    "moqui.security.EntityFilterSet": ["entityFilterSetId"],
    "moqui.security.EntityFilter": ["entityFilterId"],
    // their deletes only (withDeleted)
    "moqui.security.UserGroupMember": ["userGroupMemberId", "userGroupId", "userId", "fromDate"],
    "moqui.security.UserGroupPermission": ["userGroupPermissionId", "userGroupId", "userPermissionId", "fromDate"]
}

const ms = value => {
    if (value == null || value === "") return null
    if (typeof value === "number") return value
    if (value instanceof Date) return value.getTime()
    const parsed = Number(value)
    return Number.isFinite(parsed) ? parsed : new Date(value).getTime()
}

// A row as plain data, with no stamp: what the history keeps of it.
function plain(row) {
    if (row == null) return null
    const fields = row.getMap ? row.getMap() : row
    const out = {}
    for (const name of Object.keys(fields)) {
        if (name === "lastUpdatedStamp") continue
        const value = fields[name]
        out[name] = value instanceof Date ? value.getTime() : value ?? null
    }
    return out
}

const keyText = (entityName, row) => JSON.stringify((KEYS[entityName] || []).map(name => (row ? row[name] ?? null : null)))

function record(entityName, operation, value, original) {
    try {
        if (!KEYS[entityName]) throw new Error("no history for " + entityName)
        const before = plain(original)
        const given = plain(value)
        // an update's value may hold only the fields it changed: the row after is the row before with them
        const after = operation === "delete" ? null : Object.assign({}, before || {}, given || {})
        const row = ec.entity.makeValue(HISTORY)
        row.setAll({
            entityName,
            pkText: keyText(entityName, after || before || given),
            changeKind: operation,
            changeDate: ec.user.nowTimestamp,
            changedByUserId: ec.user.userId || null,
            oldJson: before ? JSON.stringify(before) : null,
            newJson: after ? JSON.stringify(after) : null
        })
        row.setSequencedIdPrimary()
        const already = ec.artifactExecution.disableAuthz()
        try {
            row.create()
        } finally {
            if (!already) ec.artifactExecution.enableAuthz()
        }
    } catch (err) {
        ec.logger.error(
            `The authorization history did not record the ${operation} of a ${entityName}: ${err && err.message ? err.message : err}`
        )
    }
}

// The rows of entityName as they were at `at` (epoch millis), each with `undated` when the history does not reach back to
// it, from the rows as they are now (`currentRows`, plain maps). At or after now, the rows as they are.
function asOf(entityName, currentRows, at) {
    const now = ms(ec.user.nowTimestamp)
    const current = Array.from(currentRows || []).map(row => plain(row))
    if (at == null || at >= now) return current.map(row => Object.assign(row, {undated: false}))
    const entries = Array.from(
        ec.entity.find(HISTORY).condition({entityName}).orderBy(["changeDate", "authzHistoryId"]).disableAuthz().list()
    ).map(row => (row.getMap ? row.getMap() : row))
    const byKey = new Map()
    for (const entry of entries) {
        if (!byKey.has(entry.pkText)) byKey.set(entry.pkText, [])
        byKey.get(entry.pkText).push(entry)
    }
    const found = []
    for (const [, changes] of byKey) {
        const before = changes.filter(change => ms(change.changeDate) <= at)
        if (before.length) {
            const last = before[before.length - 1]
            if (last.changeKind !== "delete" && last.newJson)
                found.push(Object.assign(JSON.parse(last.newJson), {undated: false, changedDate: ms(last.changeDate)}))
        } else if (changes[0].oldJson) {
            // changed only later: as its first change found it, there since before the history began
            found.push(Object.assign(JSON.parse(changes[0].oldJson), {undated: true}))
        }
    }
    for (const row of current) {
        if (!byKey.has(keyText(entityName, row))) found.push(Object.assign(row, {undated: true}))
    }
    return found
}

// The rows of entityName (one with dates of its own) as they are now, read by `conditions` (field values), with each row
// of those conditions deleted after `at` put back as its delete found it: the caller's date checks then say which held
// at `at`. At or after now, the rows as they are.
function withDeleted(entityName, currentRows, at, conditions = {}) {
    const current = Array.from(currentRows || []).map(row => plain(row))
    if (at == null || at >= ms(ec.user.nowTimestamp)) return current
    const kept = new Set(current.map(row => keyText(entityName, row)))
    const deletes = Array.from(
        ec.entity.find(HISTORY).condition({entityName, changeKind: "delete"}).orderBy(["changeDate", "authzHistoryId"]).disableAuthz().list()
    ).map(row => (row.getMap ? row.getMap() : row))
    for (const entry of deletes) {
        if (ms(entry.changeDate) <= at || !entry.oldJson || kept.has(entry.pkText)) continue
        const row = JSON.parse(entry.oldJson)
        if (Object.keys(conditions).some(name => row[name] !== conditions[name])) continue
        kept.add(entry.pkText)
        current.push(Object.assign(row, {deletedDate: ms(entry.changeDate)}))
    }
    return current
}

// When the row of entityName with these key values was made, as of `at`: the date of its last create at or before
// then, or null when the history does not know.
function madeDate(entityName, row, at) {
    const pkText = keyText(entityName, row)
    const made = Array.from(
        ec.entity
            .find(HISTORY)
            .condition({entityName, pkText, changeKind: "create"})
            .orderBy("-changeDate")
            .disableAuthz()
            .list()
    )
        .map(entry => ms(entry.changeDate))
        .filter(date => at == null || date <= at)
    return made.length ? made[0] : null
}

;({record, asOf, withDeleted, madeDate, keyText})
