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
// Whether this server takes a time zone's name where one is given for a text (ec.l10n.format).
function isZone(zone) {
    try {
        ec.l10n.format(new Date(0), "yyyy", null, zone)
        return true
    } catch (_) {
        return false
    }
}
// A time zone as an account stores it: the name alone, since one call takes a name with a space beside it and another does
// not (ec.l10n.format and ec.user.setTimeZone); null for none.
const zoneName = given => String(given ?? "").trim() || null
// Why an account cannot have the time zone it is given (a zoneName), "" when it can: none, or one this server knows. What is
// stored already stays, since a name may have come from a server that knows more of them.
const zoneRefusal = (name, stored) =>
    !name || name === zoneName(stored) || isZone(name) ? "" : ec.l10n.localize("Choose a time zone from the list: this server does not know the one given")
const unusable = (what, account) => ec.logger.warn("The " + what + " of user " + account?.userId + " cannot be used here; the server's is")
// The time zone to write a text for an account's user in, null for the server's: whatever is stored, a text does not fail
// for it.
function zoneOf(account) {
    const zone = zoneName(account?.timeZone)
    if (!zone || isZone(zone)) return zone
    unusable("time zone", account)
    return null
}
// A worker with no user reads and writes as the account's user does. What the calls themselves refuse is left out, whatever
// the reason: what a person is told does not depend on it.
function readAs(account) {
    const use = (what, set, value) => {
        try {
            set(value)
        } catch (_) {
            unusable(what, account)
            set(null)
        }
    }
    use("time zone", zone => ec.user.setTimeZone(zone), zoneName(account?.timeZone))
    use("language", locale => ec.user.setLocale(locale), account?.locale || null)
}

;({profile, own, recovery, changed, zoneName, zoneRefusal, zoneOf, readAs})
