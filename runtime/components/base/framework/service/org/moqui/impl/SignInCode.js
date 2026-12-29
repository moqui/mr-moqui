// A sign-in code: how an account whose user has no address of their own to mail a reset password to (a child in a household)
// comes back after a forgotten password. Somebody who helps them has a code made and hands it over; the user gives it as the old
// password on the ordinary password form and chooses a new one (UserServices update#Password). It is a row of
// moqui.security.UserResetPassword with its maker and its own end, checked where a mailed reset password is
// (crates/moqui-core/src/user/login.rs reset_proof): behind the gate of a password sign-in, where a wrong one counts as a failed
// sign-in, and never good for a sign-in itself. Nobody but the account's user learns or sets a password.
//
// Who may help whom is an application's to say. It asks that, with a recent sign-in, and calls issue#SignInCode with
// authorization disabled (Mantle's household: mantle.party.HouseholdServices). What is asked here holds for every caller. None is
// made until such an application turns user-facade/password@sign-in-codes on, which also has the password form speak of them.
//
// The code is in no log, message or audit row; who made, ended and used one is on the account's audit log. CC0 plus patent grant.
const {find, one, text, nowMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const {closed} = ec.resource.script("component://framework/service/org/moqui/impl/AccountMail.js")
const ACCOUNT = "moqui.security.UserAccount"
const CODE = "moqui.security.UserResetPassword"
// time to walk to the child and type it, and no more
const CODE_MINUTES = 15

const codesOf = userId => find(CODE, {userId}).condition("issuedByUserId", "is-not-null", null).useCache(false)
const areMade = () => ec.factory.getConfValue("user-facade/password@sign-in-codes") === "true"
// Held to the end of the transaction, as a password change holds it: a code made, ended or used waits for the others.
const lockAccount = userId => find(ACCOUNT, {userId}).forUpdate(true).one()
function requireChecked(verbNoun) {
    if (!ec.artifactExecution.authzDisabled())
        throw new Error(verbNoun + " is called by a service that has checked who may, with authorization disabled")
}
function evidence(userId, summary) {
    ec.resource
        .script("component://framework/service/org/moqui/admin/ConfigurationLib.js")
        .auditRow(ACCOUNT, "signInCode", userId, null, null, "Sign-in code " + summary, null)
}

// issue#SignInCode: the code, answered this once. The one before it ends.
function issue(id) {
    requireChecked("issue#SignInCode")
    if (!areMade()) throw new Error(ec.l10n.localize("Sign-in codes are not used on this server"))
    const me = ec.user.userId
    if (!me) throw new Error(ec.l10n.localize("Sign in to make a sign-in code"))
    const userId = text(id)
    if (userId === me) throw new Error(ec.l10n.localize("Change your own password with the one you have"))
    const account = lockAccount(userId)
    if (closed(account)) throw new Error(ec.l10n.localize("That account is not available"))
    const held = ec.user.heldBeyond(userId)
    if (held) throw new Error(held + ": a sign-in code for it is not yours to make")
    codesOf(userId).deleteAll()
    // 53 bits, read aloud in any language and typed on any keyboard, as a recovery's code (FactorRecovery.js)
    const digits = ec.user.randomCode(8) + ec.user.randomCode(8)
    const now = nowMillis()
    const expireDate = now + CODE_MINUTES * 60000
    const row = ec.entity.makeValue(CODE)
    row.setFields(
        {userId, resetPassword: ec.user.hashPassword(digits), fromDate: now, expireDate, issuedByUserId: me},
        true,
        null,
        null
    )
    row.setSequencedIdPrimary()
    row.create()
    evidence(userId, "made, good for " + CODE_MINUTES + " minutes")
    return {username: account.username, signInCode: digits.replace(/(\d{4})(?=\d)/g, "$1 "), expireDate}
}
// end#SignInCode: of any maker, or only one that issuedByUserId made, who may no longer have
function end({userId: id, issuedByUserId}) {
    requireChecked("end#SignInCode")
    const userId = text(id)
    const maker = text(issuedByUserId)
    if (!lockAccount(userId)) return {ended: false}
    const code = open(userId)
    const codes = codesOf(userId)
    if (maker) codes.condition("issuedByUserId", maker)
    codes.deleteAll()
    const ended = !!code && (!maker || code.issuedByUserId === maker)
    if (ended) evidence(userId, "ended")
    return {ended}
}
// The account's code while it is good, as who made it and when, or null: asked again by the password change that stands on it,
// once it holds the account. It is good no longer than its maker's own account.
function open(userId) {
    const row = codesOf(userId).condition("expireDate", "greater", ec.user.nowTimestamp).forUpdate(true).list()[0]
    if (!row || closed(one(ACCOUNT, {userId: row.issuedByUserId}))) return null
    return {issuedByUserId: row.issuedByUserId, fromDate: row.fromDate}
}
// Once a password change took the code: the account is told who made it and when (AccountNotice.js).
function used(userId, code) {
    evidence(userId, "of user " + code.issuedByUserId + " used to set a password")
    ec.resource.script("component://framework/service/org/moqui/impl/AccountNotice.js").codeUsed(userId, code)
}
// Whether a new password is one of the codes among an account's reset passwords, however it is spaced.
function isCode(newPassword, rows) {
    const digits = text(newPassword).replace(/[\s-]/g, "")
    return Array.from(rows).some(
        row => row.issuedByUserId && ec.user.passwordsMatch(digits, row.resetPassword, "argon2", "", false)
    )
}

;({issue, end, open, used, isCode})
