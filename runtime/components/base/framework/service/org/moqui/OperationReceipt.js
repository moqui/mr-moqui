// Shared by client sync, admin and Mantle services (plans/archive/Data-Model-Review.md, M6, F7).
// Validate permissions before a lookup, including on replay. A receipt is never a grant to read its result.
const ENTITY = "moqui.service.OperationReceipt"
const required = (value, name, max = 255) => {
    const text = String(value ?? "")
    if (!text || text.length > max) throw new Error("Invalid operation " + name)
    return text
}

// Existing globally reserved keys stay unchanged. All new scoped keys have a separate namespace.
// JSON encodes the complete tuple, including separators and empty parts, before SHA-256 shortens it.
// The raw parts stay on the row and are checked even when the digest matches.
function identity(request) {
    const operationType = required(request.operationType, "type")
    const callerKey = required(request.callerKey, "key")
    const userId = required(ec.user.userId, "user", 40)
    const receiptKind = required(request.receiptKind, "kind", 63)
    const scopeKey = request.scopeKey ? required(request.scopeKey, "scope") : null
    const requestHash = request.requestHash ? required(request.requestHash, "request hash") : null
    const tuple = [receiptKind, operationType, userId, scopeKey, callerKey]
    let operationKey = "@scoped:" + ec.resource.digestText(JSON.stringify(tuple), "sha256")
    if (request.globalKey != null) {
        operationKey = required(request.globalKey, "global key")
        if (operationKey.startsWith("@scoped:")) throw new Error("Reserved operation key namespace")
    }
    return {operationKey, receiptKind, operationType, userId, scopeKey, callerKey, requestHash}
}

function lookup(key, lock) {
    const row = ec.entity.find(ENTITY).condition("operationKey", key.operationKey).disableAuthz().forUpdate(lock).one()
    if (row && Object.keys(key).some(name => (row[name] || null) !== key[name]))
        throw Object.assign(new Error("The operation key " + key.callerKey + " was used for another operation"), {receiptConflict: true})
    return row
}

const previous = (request, lock = false) => lookup(identity(request), lock)

// Only the receipt's own writes are internal. Direct callers have no generic write access to this
// table. Restore authorization before returning to the domain, including on a failed claim.
function store(write) {
    const disabled = ec.artifactExecution.disableAuthz()
    try {
        return write()
    } finally {
        if (!disabled) ec.artifactExecution.enableAuthz()
    }
}

// Insert before invoking the caller. A racing insert waits on the unique key and may need to retry the
// transaction after a conflict. It must never do the work before claiming the key. Rollback drops the claim.
function claim(request) {
    if (!ec.transaction.isTransactionInPlace()) throw new Error("An operation claim needs a transaction")
    const key = identity(request)
    const earlier = lookup(key, true)
    if (earlier) return {row: earlier, duplicate: true}
    const row = ec.entity.makeValue(ENTITY)
    row.setFields({...key, expireDate: request.expireDate ?? null}, true, null, null)
    row.set("createdDate", ec.user.nowTimestamp)
    store(() => row.create())
    return {row, duplicate: false}
}

function complete(row, resultJson, resultRecordEntityName = null, resultRecordId = null) {
    if (row.getEntityName() !== ENTITY || row.userId !== ec.user.userId || row.completedDate)
        throw new Error("The operation must be the caller's pending receipt")
    row.setFields({resultJson, resultRecordEntityName, resultRecordId, completedDate: ec.user.nowTimestamp}, true, null, null)
    store(() => row.update())
}

// A completed receipt of the caller's whose kept result no longer stands (every message a send made was undone), reopened
// in the caller's transaction so the next completion records the new result; a rollback restores the old answer. Take the
// row from previous(request, true), locked, so an overlapping retry waits and then sees the new answer.
function reopen(row) {
    if (!ec.transaction.isTransactionInPlace()) throw new Error("Reopening an operation needs a transaction")
    if (row?.getEntityName() !== ENTITY || row.userId !== ec.user.userId || !row.completedDate)
        throw new Error("The operation must be the caller's completed receipt")
    row.setFields({resultJson: null, resultRecordEntityName: null, resultRecordId: null, completedDate: null}, true, null, null)
    store(() => row.update())
}

// Only applied changes consume a key. A domain refusal can be corrected and retried with the same key.
function once(request, action, kept = result => result) {
    const {row, duplicate} = claim(request)
    if (duplicate) {
        if (!row.completedDate) throw new Error("Operation has not completed")
        return {...JSON.parse(row.resultJson || "{}"), repeated: true}
    }
    const result = action()
    if (result?.applied) complete(row, JSON.stringify(kept(result)), result.resultEntityName, result.resultId)
    else store(() => row.delete())
    return result
}

// Some domains include the final millisecond of a review. An absent or invalid end is never current.
function current(expireDate, inclusive = false) {
    const end = ec.user.timestampMillis(expireDate)
    const now = ec.user.timestampMillis(ec.user.nowTimestamp)
    return end != null && (inclusive ? end >= now : end > now)
}

// The caller supplies the permission check, a lock on its preview, fresh inputs and the mutation.
// Authorization runs on every call. Expiry and recalculation apply only before the first successful write.
function confirm(request, domain) {
    if (!domain.authorized()) throw new Error("Operation not authorized")
    const fingerprint = required(request.fingerprint, "fingerprint")
    const payload = [required(request.previewId, "preview"), fingerprint, required(request.requestHash, "request hash")]
    return once({...request, requestHash: ec.resource.digestText(JSON.stringify(payload), "sha256")}, () => {
        const preview = domain.lockPreview(request.previewId)
        if (!preview || !current(preview.expireDate, preview.inclusiveEnd))
            return {applied: false, reasonCode: "PREVIEW_EXPIRED"}
        if (preview.fingerprint !== fingerprint || domain.recalculate(preview) !== fingerprint)
            return {applied: false, reasonCode: "PREVIEW_CHANGED"}
        return domain.apply(preview)
    })
}

// The client's reference deliberately identifies the first answer even when a retry supplies different input.
function client(serviceName, clientRef) {
    if (!/^[A-Za-z0-9_.:-]{1,64}$/.test(String(clientRef || ""))) throw new Error("Invalid client reference")
    const keep = Math.max(1, Number(ec.factory.getConfValue("client-sync@request-keep-days") || 30))
    return {
        receiptKind: "client",
        operationType: serviceName,
        callerKey: clientRef,
        expireDate: Number(ec.user.nowTimestamp) + keep * 86400000
    }
}

;({identity, previous, claim, complete, reopen, once, confirm, current, client})
