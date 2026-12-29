// What was mailed or handed out for an account and lets its holder in later: reset passwords, codes and links. They were given
// for the account as it was then, so they end when it is closed, when its email address changes and when its access is
// revoked; so do the sign-in codes that its user had made for others (UserServices end#IssuedAccess, the UserAccountIssuedAccess rule of Security.eecas.xml). An application ends its own
// with a rule on that service, as Mantle its invitations (Party.secas.xml). Those of every account at once are
// admin/GivenLinks.js's. What signs in on its own (sessions, keys, app
// passwords, devices) is revoke#AccountAccess's.
const ACCOUNT = "moqui.security.UserAccount"
const now = () => ec.user.nowTimestamp
const timeOf = value => (value == null ? null : ec.user.timestampMillis(value))
const of = (entity, userId) => ec.entity.find(entity).condition("userId", userId)
const enders = {
    // the last reset password mailed (one with no date is not taken) and those mailed before it
    resetPasswords: userId =>
        of(ACCOUNT, userId)
            .condition("resetPassword", "is-not-null", null)
            .updateAll({resetPassword: null, resetPasswordSetDate: null}) +
        of("moqui.security.UserResetPassword", userId).deleteAll(),
    // the sign-in codes this user made for somebody they help (SignInCode.js)
    codesMade: userId => ec.entity.find("moqui.security.UserResetPassword").condition("issuedByUserId", userId).deleteAll(),
    // the codes sent by mail or text for a factor; the codes a user keeps on a list are a factor of their own
    sentCodes: userId =>
        of("moqui.security.UserAuthcFactor", userId)
            .condition("factorTypeEnumId", "UafSingleUse")
            .condition("fromFactorId", "is-not-null", null)
            .conditionDate("fromDate", "thruDate", now())
            .updateAll({thruDate: now()}),
    // the verification links of a registration: asking again mails a new one
    verificationLinks: userId =>
        of("moqui.security.public.RegistrationChallenge", userId)
            .condition("usedDate", null)
            .condition("expireDate", "greater", now())
            .updateAll({expireDate: now()}),
    // the one-use codes that sign in an app or pair a client
    appCodes: userId =>
        of("moqui.security.UserAppCode", userId).deleteAll() + of("moqui.security.ClientPairingCode", userId).deleteAll()
}
// end#IssuedAccess: each kind on its own, so one that fails, which is logged and named, keeps no other.
function end(p) {
    const userId = p.userId
    if (!userId) throw new Error("Name the account")
    const endedCounts = {}
    const failedKinds = []
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        for (const [kind, ender] of Object.entries(enders))
            try {
                endedCounts[kind] = Number(ender(userId)) || 0
            } catch (error) {
                failedKinds.push(kind)
                ec.logger.error("The " + kind + " of " + userId + " were not ended: " + (error?.message || error))
            }
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
    return {endedCounts, failedKinds}
}

// An account that is closed: disabled for good (a lock after failed logins has a disabledDateTime and ends by itself) or past
// its end date.
const disabledForGood = field => field("disabled") === "Y" && !field("disabledDateTime")
const closed = field =>
    disabledForGood(field) || (field("terminateDate") != null && timeOf(field("terminateDate")) <= timeOf(now()))
const service = (name, parameters) => ec.service.sync().name(name).parameters(parameters).disableAuthz().call()
// What follows a closing, and what the vaults' managers hear: handed over to run once the change is committed
// (follow#AccountChange). What goes wrong in handing it over is logged, and the change goes on.
function afterCommit(userId, calls) {
    ec.message.pushErrors()
    try {
        service("org.moqui.impl.UserServices.follow#AccountChange", {calls})
        if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
    } catch (error) {
        ec.logger.error("What follows the change of account " + userId + " was not done: " + (error?.message || error))
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
// follow#AccountChange: right after the commit, each in a transaction of its own and as nobody, whoever made the change, so
// that one that fails, which is logged, neither keeps the account open nor stops the others.
const FOLLOWERS = [
    "org.moqui.impl.UserServices.end#IssuedAccess",
    "org.moqui.public.AccountServices.end#OpenRegistration",
    "org.moqui.security.VaultServices.tell#VaultManagers"
]
function followChange({calls}) {
    ec.artifactExecution.runAsSystem(() => {
        for (const {name, parameters} of calls)
            if (FOLLOWERS.includes(name)) ec.service.special().name(name).parameters(parameters).runOnCommit()
    })
    return {}
}
// After an update of a UserAccount, whichever service or screen made it.
function accountChanged(value, before) {
    if (!before || !["disabled", "terminateDate", "emailAddress"].some(name => value.isFieldGiven(name))) return
    const after = name => (value.isFieldGiven(name) ? value.get(name) : before.get(name))
    const earlier = name => before.get(name)
    const userId = before.get("userId")
    const address = text => String(text || "").trim().toLowerCase()
    // a passing end date is no update, so an account past its own is closed when it is disabled too
    const closes = closed(after) && !(disabledForGood(after) ? disabledForGood(earlier) : closed(earlier))
    const moves = !!earlier("emailAddress") && address(after("emailAddress")) !== address(earlier("emailAddress"))
    // what an earlier closing did not end, or an end date that passed, does not come back with the account
    const opens = closed(earlier) && !closed(after)
    const later = []
    // an address is moved, and an account opened, only with what went before it ended; a closing stands whatever follows
    const follow = closes && !moves ? (name, parameters) => later.push({name, parameters}) : service
    // a user who changes their own address keeps the invitations others sent them, and an account that opens again its
    // newer ones
    if (closes || moves || opens)
        follow("org.moqui.impl.UserServices.end#IssuedAccess", {
            userId,
            emailAddress: earlier("emailAddress"),
            invitations: closes || (moves && ec.user.userId !== userId),
            endedByUserId: ec.user.userId
        })
    // enabled or disabled: the account is in somebody's hands and waits for no first verification any more
    if ((after("disabled") || "N") !== (earlier("disabled") || "N"))
        follow("org.moqui.public.AccountServices.end#OpenRegistration", {userId})
    // the managers of the vaults its person is a member of hear that it closed, or is open again
    if (closed(after) !== closed(earlier) || closes)
        later.push({name: "org.moqui.security.VaultServices.tell#VaultManagers", parameters: {userId}})
    if (later.length) afterCommit(userId, later)
}

;({end, accountChanged, followChange})
