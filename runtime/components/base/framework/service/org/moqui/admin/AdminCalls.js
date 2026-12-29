// A read an administration screen makes through a service that checks its own permission and scope, with the refusal
// kept as its reason (the System screens of tools and the apps that mount them, plans/archive/Admin-Screens-Down.md; first
// IronStone Admin's, mr-boss impl-admin F129, P19). A service-call with ignore-error="true" clears the error message, so
// a screen could not tell a refusal from an empty list or a missing record: read() calls the service in a transaction and
// an error frame of its own and answers {out, failure}. failure is the refusal's own words when the service refused with a
// reason ("CODE: words", as the administration services and an app's own refuse, or "PERMISSION is required", as the
// org.moqui.admin services refuse a missing permission), otherwise the screen's fallback text, so nothing but a refusal's
// reason is ever shown; null when the call succeeded. No dependency on Mantle or an app.
// A refusal's code has an underscore (RECORD_UNAVAILABLE) or is one of the few single-word codes the services use; an
// exception's own prefix (a database's "ERROR: ", "SQL: ", "URL: ", "JSON: ") is never taken as one, and a reason longer than a
// refusal's sentence is not a refusal (an exception's text could otherwise reach the screen). The optional call
// (ec.service.sync()...optional(), service/optional.rs coded and coded_start, Big-Reviews1 4.6 and Q15) reads codes by the
// same rule in Rust. read() stays off that call, where a missing permission is a fault or gets a fixed sentence: an
// administrator would no longer read which permission is missing.
const singleWordCodes = new Set([
    "ACTIVE",
    "CANCELLED",
    "CLOSED",
    "COMPLETED",
    "CONFLICT",
    "EMPTY",
    "EXPIRED",
    "FAILED",
    "FORBIDDEN",
    "GUEST",
    "INCOMPLETE",
    "NONADDITIVE",
    "ORGANIZATION",
    "OUTSTANDING",
    "OVERDUE",
    "OVERLAP",
    "PENDING",
    "PRINTED",
    "PURGED",
    "REFUSED",
    "REVIEW",
    "SELF",
    "SETTLED",
    "SHORTAGE",
    "SHORTFALL",
    "UNBALANCED",
    "UNCONFIRMED",
    "UNPACKAGED",
    "WAITLISTED",
    "WITHDRAWN"
])
const refusalLength = 300
function reasonOf(text) {
    const value = String(text || "")
    for (const coded of value.matchAll(/\b([A-Z][A-Z0-9_]{2,}): ([^\n|]+)/g)) {
        if (!coded[1].includes("_") && !singleWordCodes.has(coded[1])) continue
        const reason = coded[2].trim()
        return reason.length <= refusalLength ? reason : null
    }
    const permission = /\b([A-Z][A-Z0-9_]{2,}(?: or [A-Z][A-Z0-9_]{2,})* is required[^\n|]*)/.exec(value)
    return permission && permission[1].trim().length <= refusalLength ? permission[1].trim() : null
}

function read(name, parameters, fallback) {
    const unavailable = fallback || ec.l10n.localize("This is not available to you.")
    ec.message.pushErrors()
    try {
        const out =
            ec.service
                .sync()
                .name(name)
                .parameters(parameters || {})
                .requireNewTransaction(true)
                .call() || {}
        if (!ec.message.hasError()) return {out, failure: null}
        return {out: null, failure: reasonOf(ec.message.getErrorsString()) || unavailable}
    } catch (error) {
        return {out: null, failure: reasonOf(error?.message ?? error) || unavailable}
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

;({read, reasonOf})
