// The fields of a UserAccount by who changes them, for update#UserAccount and patch#UserAccount. A field in neither list, one an
// application's extend-entity adds among them (Mantle's partyId), is an account administrator's (ADMIN_IDENTITY_MANAGE), on
// the caller's own account too: what an administrator decided about an account (its end date, allowed addresses, disabling, a
// password change asked for, its sign-in provider) is not its user's to change.
// what anyone changes whom the service lets in
const profile = ["userFullName", "locale", "timeZone", "currencyUomId"]
// what the account's own user changes too
const own = [...profile, "username", "emailAddress"]
// where a reset is mailed and who signs in through a provider: a change asks for a recent sign-in
const recovery = ["emailAddress", "externalUserId", "externalAuthFlowId"]
const indicators = ["disabled", "requirePasswordChange", "displayAccount"]
const minute = 60000

// Whether given is what is stored. No flag is N; a date is the time it names in any form, and a form gives it without its
// seconds.
function same(name, given, stored) {
    if (indicators.includes(name)) return (given || "N") === (stored || "N")
    if (String(given ?? "") === String(stored ?? "")) return true
    if (!name.endsWith("Date") && !name.endsWith("DateTime")) return false
    const [givenTime, storedTime] = [given, stored].map(value => ec.user.timestampMillis(value))
    if (givenTime == null || storedTime == null) return false
    return givenTime === storedTime || (givenTime % minute === 0 && givenTime === storedTime - (storedTime % minute))
}
// The fields that given (the service's context) changes in account. One given empty clears a stored value: a change too.
const changed = (account, given) =>
    ec.entity
        .getEntityDefinition("moqui.security.UserAccount")
        .getAllFieldNames()
        .filter(name => name !== "userId" && name !== "lastUpdatedStamp")
        .filter(name => given.containsKey(name) && !same(name, given.get(name), account.get(name)))

// ----- the language and time zone of an account -----
// Whether this server knows a time zone's name.
function isZone(zone) {
    try {
        ec.l10n.format(new Date(0), "yyyy", null, String(zone))
        return true
    } catch (_) {
        return false
    }
}
// Why an account cannot have the time zone it is given, "" when it can: none, or one this server knows. What is stored
// already stays, since a name may have come from a server that knows more of them.
const zoneRefusal = (given, stored) =>
    !given || String(given) === String(stored ?? "") || isZone(given) ? "" : ec.l10n.localize("Choose a time zone from the list: this server does not know the one given")
// A worker with no user reads and writes as the account's user does. A zone or language it cannot use is left out: what a
// person is told does not depend on it.
function readAs(account) {
    const zone = account?.timeZone
    if (zone && !isZone(zone)) ec.logger.warn("The time zone of user " + account.userId + " is not known here; the server's is used")
    ec.user.setTimeZone(zone && isZone(zone) ? zone : null)
    try {
        ec.user.setLocale(account?.locale || null)
    } catch (error) {
        ec.logger.warn("The language of user " + account.userId + " cannot be used: " + error.message)
        ec.user.setLocale(null)
    }
}

;({profile, own, recovery, changed, zoneRefusal, readAs})
