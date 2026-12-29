// The framework's script library: the helpers server scripts copy, with one meaning for each name (Big-Reviews1 5.2).
// A script imports what it uses by destructuring, under its own name where that differs, never as globals (a global would
// hide a service parameter of the same name):
//
//     const {blank, textOrNull: text} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
//
// docs/dev/JS-Globals.md, "The script library", has the table. The module imports only Refusals.js and keeps no state, so
// it is inert: evaluated once for a request or job and kept (crates/moqui-core/src/script/parse.rs, module_is_inert).
// `moqui lint --scripts` refuses a new local copy of one of these functions (script-lib-copy), and
// scripts/script-lib-copies.mjs says which of the copies there are answer the same. Keep `L` local in each file:
// a label table of `L("...")` is inert only with its own `L`.
//
// The checked helpers keep the caller's authorization and row filters. Older entity reads disable authorization
// and require the caller to enforce scope. Use the checked forms for new reads.
const refusals = ec.resource.script("component://framework/service/org/moqui/Refusals.js")

// ----- text and values -----

// Whether a value is null, undefined or only white space.
const blank = value => value == null || String(value).trim() === ""
// Trimmed text, "" for null: safe to join, compare and measure.
const text = value => String(value ?? "").trim()
// Trimmed text, null when blank: for a field to write or a parameter to leave out.
const textOrNull = value => (blank(value) ? null : String(value).trim())
// A decimal, 0 for null and ""; other text that is not a number throws (toDecimal). Not for checking input.
const dec = value => toDecimal(value == null || value === "" ? 0 : value)
// Whether a flag is set: true, "true" or "Y", and nothing else (not "y", "on" or 1: a form's checkbox reads its own).
const yes = value => value === true || value === "true" || value === "Y"
// A LIKE pattern that finds the text anywhere, its \, % and _ escaped. A new search uses the contains operator instead
// (docs/dev/JS-Core-API.md, Conditions); this is for the like conditions there are.
const likeText = value => "%" + String(value).replace(/[\\%_]/g, character => "\\" + character) + "%"
// The distinct values of a list, in their first order, without null, undefined and "".
const unique = list => [...new Set(Array.from(list || []).filter(value => value != null && value !== ""))]
// A quantity to read, #,##0.### in the session's locale; "" for null and "".
const quantityText = value => (value == null || value === "" ? "" : ec.l10n.format(toDecimal(value), "#,##0.###"))
// A size in bytes to read: B, then KiB, MiB, GiB and TiB with one decimal under 10; "" for blank and what is not a size.
function bytesText(value) {
    if (blank(value)) return ""
    const bytes = Number(String(value))
    if (!Number.isFinite(bytes) || bytes < 0) return ""
    const units = ["B", "KiB", "MiB", "GiB", "TiB"]
    let amount = bytes
    let unit = 0
    while (amount >= 1024 && unit < units.length - 1) {
        amount /= 1024
        unit++
    }
    return (unit === 0 ? String(bytes) : amount.toFixed(amount >= 10 ? 0 : 1)) + " " + units[unit]
}
// Parsed JSON text, or the fallback for empty or unreadable text (logged).
function json(value, fallback = null) {
    if (value == null || value === "") return fallback
    try {
        return JSON.parse(String(value))
    } catch (error) {
        ec.logger.error("Unreadable JSON: " + error.message)
        return fallback
    }
}

// ----- times and days -----

// Epoch milliseconds as a number: from epoch text (what a timestamp is in a script), a number or a Date in JavaScript,
// other text through ec.user.timestampMillis (text with no offset in the session's zone); null for null, "" and what is
// not a time.
function toMillis(value) {
    if (value == null || value === "") return null
    if (value instanceof Date) return Number.isFinite(value.getTime()) ? value.getTime() : null
    if (typeof value === "number") return Number.isFinite(value) ? value : null
    const found = String(value).trim()
    if (/^-?\d+$/.test(found)) return Number(found)
    return ec.user.timestampMillis(found) ?? null
}
// Now, as epoch milliseconds: the effective time when one is set (ec.user.setEffectiveTime), never Date.now().
const nowMillis = () => toMillis(ec.user.nowTimestamp)
// A time's day as yyyy-MM-dd in the session's zone, to compare and key; "" for null and what is not a time.
function dayKey(value) {
    const millis = toMillis(value)
    return millis == null ? "" : ec.l10n.format(new Date(millis), "yyyy-MM-dd")
}
// A time's day to read, d MMM yyyy in the session's zone; "" for null and what is not a time. Timestamps only: a date
// field is calendarDayText.
function dayText(value) {
    const millis = toMillis(value)
    return millis == null ? "" : ec.l10n.format(new Date(millis), "d MMM yyyy")
}
// A date field's own day (midnight UTC, whatever the session's zone), yyyy-MM-dd; "" for null; a value that is not a time
// throws.
function calendarDateText(value) {
    if (value == null || value === "") return ""
    const found = String(value)
    if (/^\d{4}-\d{2}-\d{2}$/.test(found)) return found
    const millis = toMillis(value)
    if (millis == null) throw new Error("A calendar date is required")
    const date = new Date(millis)
    return [
        date.getUTCFullYear(),
        String(date.getUTCMonth() + 1).padStart(2, "0"),
        String(date.getUTCDate()).padStart(2, "0")
    ].join("-")
}
// A date field's own day to read, d MMM yyyy, in any session zone; "" for null; a value that is not a time throws.
function calendarDayText(value) {
    const day = calendarDateText(value)
    return day ? ec.l10n.format(day, "d MMM yyyy") : ""
}
// The day count since 1970-01-01 of a yyyy-MM-dd day; null for anything else.
function dayNumber(key) {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(key ?? "").trim())
    return match ? Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])) / 86400000 : null
}
// A time a row or a caller gives, which must be one: a value that is not a time throws, so it never counts as in effect.
function requiredMillis(value, what) {
    const millis = toMillis(value)
    if (millis == null) throw new Error(what + " is not a time: " + String(value))
    return millis
}
// Whether a dated row is in effect at a time (now for none): [fromDate, thruDate), from always with no start and with
// no end with none. Calendar days with an inclusive end (TimePeriod) are not it.
function active(row, date = null) {
    const at = date == null || date === "" ? nowMillis() : requiredMillis(date, "The date")
    const from = row.fromDate == null || row.fromDate === "" ? -Infinity : requiredMillis(row.fromDate, "fromDate")
    const thru = row.thruDate == null || row.thruDate === "" ? Infinity : requiredMillis(row.thruDate, "thruDate")
    return from <= at && thru > at
}
// The row in effect at a time (now for none) among the rows that apply, or null: by rank when the rows may be of several
// scopes (a higher one wins), then the one that started last. Leave out the rows that do not apply and the drafts first.
const rowInEffect = (candidates, date = null, rank = () => 0) =>
    Array.from(candidates || [])
        .filter(row => active(row, date))
        .sort((a, b) => rank(b) - rank(a) || (toMillis(b.fromDate) ?? 0) - (toMillis(a.fromDate) ?? 0))[0] || null

// ----- entity reads -----

const checkedFind = (entity, conditions = {}) => ec.entity.find(entity).condition(conditions)
const checkedOne = (entity, conditions) => checkedFind(entity, conditions).one()
const checkedOneWith = (entity, key, match) => matching(checkedOne(entity, key), match)
const checkedRows = (entity, conditions) => Array.from(checkedFind(entity, conditions).orderByKey().list())
const checkedRowsIn = (entity, field, values, conditions = {}) => matchingRows(checkedFind, entity, field, values, conditions)

// Older reads without artifact authorization. The caller checks first.

const find = (entity, conditions = {}) => ec.entity.find(entity).condition(conditions).disableAuthz()
const one = (entity, conditions) => find(entity, conditions).one()
// The row of a whole primary key when it also has the values of match (its owner, parent, type), else null. Beside the
// whole key one() leaves a map's other fields out, so they are checked on the row. A missing value matches no row.
const matching = (row, match) =>
    row && Object.entries(match).every(([name, value]) => value != null && row[name] === value) ? row : null
const oneWith = (entity, key, match) => matching(one(entity, key), match)
// The rows in the order of their key, so the first of several is the same one each time (an order's first part, a shipment's
// first segment); a view has no key of its own, and a find that needs another order says it.
const rows = (entity, conditions) => Array.from(find(entity, conditions).orderByKey().list())
// The rows whose field is one of values (and that match conditions); none for no values.
const matchingRows = (query, entity, field, values, conditions) => {
    const list = Array.from(values || [])
    return list.length ? Array.from(query(entity, conditions).condition(field, "in", list).orderByKey().list()) : []
}
const rowsIn = (entity, field, values, conditions = {}) => matchingRows(find, entity, field, values, conditions)
// A row as a plain map.
const map = row => (row?.getMap ? row.getMap() : Object.assign({}, row || {}))
// The fields of a row it has, as a plain map.
const pick = (row, fields) => Object.fromEntries(fields.filter(key => row[key] !== undefined).map(key => [key, row[key]]))
// The description of an enumeration or a status (cached and localized by the entity), else its id; "" for none.
const enumText = enumId => (enumId ? one("moqui.basic.Enumeration", {enumId})?.description || enumId : "")
const statusText = statusId => (statusId ? one("moqui.basic.StatusItem", {statusId})?.description || statusId : "")

// One page of a query, with the page fields a form-list reads, both plain and prefixed by field: pageSize 1 to 100,
// options.pageSize when the request gives none (20 when neither does). With options.noLimitCap, a request with
// pageNoLimit (a form-list's export) gets every row on one page, up to that cap.
function page(query, p, field = "records", recordCount, options = {}) {
    const noLimit = options.noLimitCap && (p.pageNoLimit === true || p.pageNoLimit === "true")
    const pageSize = noLimit
        ? Math.max(1, Math.min(recordCount, options.noLimitCap))
        : Math.min(100, Math.max(1, Number(p.pageSize) || options.pageSize || 20))
    const pageMaxIndex = Math.max(0, Math.ceil(recordCount / pageSize) - 1)
    const pageIndex = Math.min(pageMaxIndex, Math.max(0, Number(p.pageIndex) || 0))
    const result = {
        recordCount,
        pageSize,
        pageIndex,
        pageMaxIndex,
        pageRangeLow: recordCount ? pageIndex * pageSize + 1 : 0,
        pageRangeHigh: Math.min(recordCount, (pageIndex + 1) * pageSize)
    }
    result.rows = Array.from(
        query
            .offset(pageIndex * pageSize)
            .limit(pageSize)
            .list()
    )
    result[field] = result.rows
    result[field + "Count"] = recordCount
    for (const key of ["PageSize", "PageIndex", "PageMaxIndex", "PageRangeLow", "PageRangeHigh"])
        result[field + key] = result[key[0].toLowerCase() + key.slice(1)]
    return result
}
// One page of a list built in memory, with the same page fields as page and the same options; options.pageIndex names
// another page parameter.
function pageList(list, p, field, options = {}) {
    const noLimit = options.noLimitCap && (p.pageNoLimit === true || p.pageNoLimit === "true")
    const pageSize = noLimit
        ? Math.max(1, Math.min(list.length, options.noLimitCap))
        : Math.min(100, Math.max(1, Number(p.pageSize) || options.pageSize || 20))
    const pageMaxIndex = Math.max(0, Math.ceil(list.length / pageSize) - 1)
    const requested = options.pageIndex != null ? options.pageIndex : p.pageIndex
    const pageIndex = Math.min(pageMaxIndex, Math.max(0, Number(requested) || 0))
    return {
        [field]: list.slice(pageIndex * pageSize, (pageIndex + 1) * pageSize),
        [field + "Count"]: list.length,
        [field + "PageIndex"]: pageIndex,
        [field + "PageSize"]: pageSize,
        [field + "PageMaxIndex"]: pageMaxIndex,
        [field + "PageRangeLow"]: list.length ? pageIndex * pageSize + 1 : 0,
        [field + "PageRangeHigh"]: Math.min(list.length, (pageIndex + 1) * pageSize)
    }
}

// ----- refusals and service calls -----

// A refusal a person can act on, as an answer, not an error: {applied: false, reasonCode, reason} and extra's fields.
// (Refusals.js's refused is another thing: an error to throw.)
const refusal = (reasonCode, reason, extra) => Object.assign({applied: false, reasonCode, reason}, extra || {})
// A caller without the right, as an error to throw (a 403): Refusals.js's (`throw denied("PERMISSION_DENIED: ...")`). It
// returns the error and the caller throws it, where Mantle's EntityLib.denied(reason, message) throws by itself.
const {denied} = refusals
// The reason code of a refusal: error.reason, else the CODE of a "CODE: message" text.
function reasonCode(error) {
    if (error?.reason) return error.reason
    const match = /^([A-Z][A-Z0-9_]+):/.exec(String(error?.message ?? error ?? ""))
    return match ? match[1] : null
}
// Whether a check passes, without failing the caller: {allowed} and, when refused, its reasonCode.
function check(test) {
    try {
        test()
        return {allowed: true, reasonCode: null}
    } catch (error) {
        return {allowed: false, reasonCode: reasonCode(error) || "PERMISSION_DENIED"}
    }
}
// The errors a call left, as an error to throw of their class: a refusal (4xx, not retried) when none of them is a
// fault, a sign-in or authorization refusal keeping its kind, and a plain error when one is a fault.
const errorsError = () => Object.assign(new Error(ec.message.getErrorsString()), ec.message.errorMark())
// Service results, with message errors thrown so callers do not mistake a failed call for an empty result.
function results(builder) {
    const out = builder.call() || {}
    if (ec.message.hasError()) throw errorsError()
    return out
}
// An expected failure is isolated in a transaction and message frame of its own. Never retry a denied call.
function isolated(builder) {
    ec.message.pushErrors()
    try {
        return results(builder().requireNewTransaction(true))
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

const call = (name, parameters = {}) => results(ec.service.sync().name(name).parameters(parameters))
// A call with authorization off, as the user still: a write the calling service has answered for itself and that need not be of
// the organizations the entity filters of the user's grant hold writes to. One call only: what its rules call in turn is held to them.
const uncheckedCall = (name, parameters = {}) => results(ec.service.sync().name(name).parameters(parameters).disableAuthz())
const probe = (name, parameters = {}) => isolated(() => ec.service.sync().name(name).parameters(parameters))
const uncheckedProbe = (name, parameters = {}) =>
    isolated(() => ec.service.sync().name(name).parameters(parameters).disableAuthz())
const checkedCall = (name, parameters = {}) => call(name, parameters)
const checkedProbe = (name, parameters = {}) => probe(name, parameters)

// An email address or a phone number as it may be shown before its owner has signed in: enough for them to know it by. More
// shows up to three letters of an email address, never above half of its name, and four digits of a number. One masked already
// stays as it is.
const MASK = "\u2022\u2022\u2022"
function maskedAddress(address, more = false) {
    const shown = text(address)
    if (shown.includes(MASK)) return shown
    const at = shown.lastIndexOf("@")
    if (at <= 0) return MASK + shown.slice(more ? -4 : -2)
    return shown.slice(0, more ? Math.max(1, Math.min(3, Math.floor(at / 2))) : 1) + MASK + shown.slice(at)
}
// The addresses a choice is made of, each masked: of those that read the same a little more shows, and what still does is numbered.
function maskedAddresses(addresses) {
    const alike = (list, value) => list.filter(other => other === value).length
    const short = addresses.map(address => maskedAddress(address))
    const shown = short.map((mask, index) => (alike(short, mask) > 1 ? maskedAddress(addresses[index], true) : mask))
    return shown.map((mask, index) => (alike(shown, mask) > 1 ? mask + " (" + alike(shown.slice(0, index + 1), mask) + ")" : mask))
}

;({
    blank,
    text,
    maskedAddress,
    maskedAddresses,
    textOrNull,
    dec,
    yes,
    likeText,
    unique,
    quantityText,
    bytesText,
    json,
    toMillis,
    nowMillis,
    dayKey,
    dayText,
    calendarDateText,
    calendarDayText,
    dayNumber,
    active,
    rowInEffect,
    checkedFind,
    checkedOne,
    checkedOneWith,
    checkedRows,
    checkedRowsIn,
    checkedCall,
    checkedProbe,
    find,
    one,
    oneWith,
    rows,
    rowsIn,
    map,
    pick,
    enumText,
    statusText,
    page,
    pageList,
    refusal,
    denied,
    reasonCode,
    check,
    errorsError,
    call,
    uncheckedCall,
    probe,
    uncheckedProbe
})
