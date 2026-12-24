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

;({profile, own, recovery, changed})
