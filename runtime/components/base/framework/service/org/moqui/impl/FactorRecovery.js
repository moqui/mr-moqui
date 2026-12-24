// The recovery of a lost second factor (docs/security/Factor-Recovery.md; OWASP ASVS v5.0.0-6.4.4). One record,
// moqui.security.FactorRecovery, and two ways to it:
//
// - an administrator verifies the person (in person, a video call, a call to the number on their employee record), asks
//   (requestStaff) and hands over a code that is shown once (revealStaffCode); a second administrator approves first for an
//   account that holds a sealed permission or is in a privileged group (approveStaff; moqui operator where there is none).
//   For an account that no administrator could recover, moqui operator does both (startByOperator);
// - a customer on a PASS site gives the password, follows a mailed link (requestCustomer, sendLink, startCustomer) and waits,
//   with notices that the owner cancels by; then the code is mailed (advance, which the job run#FactorRecoveries calls).
//
// Using it is the same for both: the password's sign-in waits for its second factor, the code is given (useCode), and the
// session may set up a new authenticator and nothing else (confirmEnrolment). The old factors work until the new one gave its
// first code: they end in that transaction, and the recovery with them, so one left half done never leaves an account that
// signs in with the password alone, and a code makes one new factor. Until then the same password and code open the setting up
// again, for as long as the code is good, with another secret, and end the one before. A right code of an old factor cancels
// an open recovery (user/login.rs cancel_recovery), and so does the Cancel link of any notice (cancelByLink), a change of
// the account's address or password, and the end of its access (cancelWithAccess).
//
// What the account holds is asked at each step, not only at the request (stopped, unapproved): access can be ended for the
// recovery and given back after it.
//
// The code, the link's token and the new secret are in no log, message, audit row or queued call.
const {find, one, rows, text, refusal: refused, toMillis, nowMillis} = ec.resource.script(
    "component://framework/service/org/moqui/ScriptLib.js"
)
const RECOVERY = "moqui.security.FactorRecovery"
const ACCOUNT = "moqui.security.UserAccount"
const FACTOR = "moqui.security.UserAuthcFactor"
const MEMBER = "moqui.security.UserGroupMember"
const SERVICES = "org.moqui.impl.FactorRecoveryServices."
const VIEW = "ADMIN_IDENTITY_VIEW"
const MANAGE = "ADMIN_IDENTITY_MANAGE"
const REQUESTED = "FrecRequested"
const READY = "FrecReady"
const OPEN = [REQUESTED, READY]
const STAFF_METHODS = ["FvmInPerson", "FvmVideoCall", "FvmPhoneCall"]
const HOUR = 3600000
const DAY = 24 * HOUR
// Three requests of a kind in a week, and a mailed link good for as long: whoever knows the password and asks for all three
// leaves the owner with links that still work.
const REQUESTS = 3
const REQUEST_DAYS = 7
// how long an administrator's request waits for its approval and its code (over a weekend), and a mailed code for its use
const APPROVAL_MILLIS = 3 * DAY
const CUSTOMER_CODE_MILLIS = DAY
// how long after its time a customer's step is still made: a server or a mail relay that was down longer ends the recovery
const LATE_MILLIS = 7 * DAY
// as the session's proof waits (user/pre_authc.rs ENROL_MILLIS)
const ENROL_MILLIS = 30 * 60000
// How long access that ended still counts: longer than any recovery takes from its request to its use, and long enough that
// somebody misses the access an administrator ended to recover the account without the second one.
const LATELY_MILLIS = 30 * DAY

const digest = value => ec.user.singleUseCodeHash(String(value))
const identity = () => ec.resource.script("component://framework/service/org/moqui/admin/Identity.js")
const localize = value => ec.l10n.localize(value)

// ===== settings: user-facade/factor-recovery =====
const conf = name => String(ec.factory.getConfValue("user-facade/factor-recovery@" + name) || "").trim()
function within(name, standard, least, most) {
    const set = Number(conf(name))
    return Math.min(most, Math.max(least, Number.isFinite(set) && set > 0 ? set : standard))
}
// a day at least: the second notice goes out a day before the code
const waitMillis = () => within("customer-wait-hours", 72, 24, 8760) * HOUR
const staffCodeMillis = () => within("staff-code-minutes", 60, 5, 1440) * 60000
const customerEnabled = () => conf("customer-enabled") !== "false"

// ===== the account =====
const accountOf = userId => find(ACCOUNT, {userId}).useCache(false).one()
// held to the end of the transaction, so of two requests for an account at once the second sees the first's
const lockAccount = userId => find(ACCOUNT, {userId}).forUpdate(true).one()
const closed = account =>
    !account ||
    account.displayAccount === "Y" ||
    (account.disabled === "Y" && !account.disabledDateTime) ||
    (!!account.terminateDate && toMillis(account.terminateDate) <= nowMillis())
// The address and the password the recovery was asked with. The password by its date: its stored hash is also written anew
// when the cost of the hash changes (user/login.rs rehash_legacy).
const accountHash = account =>
    digest(text(account.emailAddress).toLowerCase() + "|" + (toMillis(account.passwordSetDate) ?? ""))
// Whether a sign-in of the account asks for a second factor: one it has, a code to its mailbox in place of one, or one that it
// has no way to give. Whoever lost what is asked for is recovered.
const recoverable = userId => ec.user.signInFactors(userId).required
const openAt = (row, at) => (toMillis(row.fromDate) ?? -Infinity) <= at && (toMillis(row.thruDate) ?? Infinity) > at
// The rows of an entity with dates (memberships, grants) that hold now, or with lately that held in the last LATELY_MILLIS or
// begin later. One that changed in that time counts whatever its dates say, since an end can be dated back, and so does one
// that was deleted (AccessHistory.js).
function held(entityName, current, lately, matches) {
    const now = nowMillis()
    if (!lately) return Array.from(current).filter(row => openAt(row, now))
    const since = now - LATELY_MILLIS
    return Array.from(current)
        .filter(row => (toMillis(row.thruDate) ?? Infinity) > since || (toMillis(row.lastUpdatedStamp) ?? 0) > since)
        .concat(
            ec.resource
                .script("component://framework/service/org/moqui/admin/AccessHistory.js")
                .withDeleted(entityName, [], since)
                .filter(matches)
        )
}
const groupsOf = (userId, lately) => [
    ...new Set(held(MEMBER, rows(MEMBER, {userId}), lately, row => row.userId === userId).map(row => row.userGroupId))
]
// An account an administrator gave access to, lately or from a later date: it signs in to this server's own applications, so
// an administrator who knows the person recovers it. So does one of a server where everyone owes a second factor. Every
// application here opens to a user group and none to everyone, so an account in no group has only its PASS sites.
const administratorsOnly = userId =>
    groupsOf(userId, true).length > 0 || one("moqui.security.UserGroup", {userGroupId: "ALL_USERS"})?.requireAuthcFactor === "Y"

// What the account holds that not everyone may be given: its privileged groups and sealed permissions, now, or with lately
// those it held or is to hold as well.
function holdings(userId, lately) {
    const groups = groupsOf(userId, lately)
    if (!groups.length) return []
    const grants = held(
        "moqui.security.UserGroupPermission",
        find("moqui.security.UserGroupPermission").condition("userGroupId", "in", groups).useCache(false).list(),
        lately,
        row => groups.includes(row.userGroupId)
    )
    const granted = new Set(grants.map(row => row.userPermissionId))
    const privileged = new Set(Array.from(UserSecurityChecks.privilegedGroups()))
    return Array.from(UserSecurityChecks.sealedPermissions())
        .filter(id => granted.has(id))
        .concat(groups.filter(id => privileged.has(id)))
}
// The administrators who could recover the account or, beside the one who asked, approve that: not the account's own user,
// holding the permission and all that the account holds, able to sign in, and with a page that reaches the account.
function administratorsOf(userId, requestedByUserId = null) {
    const now = nowMillis()
    const groups = rows("moqui.security.UserGroupPermission", {userPermissionId: MANAGE})
        .filter(grant => openAt(grant, now))
        .map(grant => grant.userGroupId)
    if (!groups.length) return []
    const needed = holdings(userId, true)
    const members = Array.from(find(MEMBER).condition("userGroupId", "in", groups).list()).filter(member => openAt(member, now))
    return inReach(
        userId,
        [...new Set(members.map(member => member.userId))].filter(id => {
            if (id === requestedByUserId || id === userId) return false
            const account = accountOf(id)
            if (closed(account) || (!account.currentPassword && !account.externalUserId)) return false
            const signIn = ec.user.signInFactors(id)
            if (signIn.required && !signIn.factorIds.length && !signIn.accountEmail) return false
            const own = holdings(id, false)
            return needed.every(access => own.includes(access))
        })
    )
}
// Those of the administrators whose pages reach the account, by the service of a component that scopes them to organizations
// (user-facade/factor-recovery@approver-scope-service, Mantle's). With an error all of them stay: moqui operator acts only
// where nobody else could.
function inReach(userId, administratorIds) {
    const service = conf("approver-scope-service")
    if (!service || !administratorIds.length) return administratorIds
    ec.message.pushErrors()
    try {
        const out = ec.service.sync().throwOnError(true).name(service).parameters({userId, administratorIds}).disableAuthz().call()
        const reaching = new Set(Array.from(out?.administratorIds || []))
        return administratorIds.filter(id => reaching.has(id))
    } catch (error) {
        ec.logger.error("Which administrators reach user " + userId + " could not be read (" + service + "): " + error.message)
        return administratorIds
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
const approvers = row => administratorsOf(row.userId, row.requestedByUserId)
const usernames = userIds => userIds.map(userId => accountOf(userId).username).join(", ")

// ===== the record =====
const lockRow = factorRecoveryId => (factorRecoveryId ? find(RECOVERY, {factorRecoveryId}).forUpdate(true).one() : null)
// the setting up of a new factor that a code opened, for as long as its session may do it
const isEnrolling = row => !!row.takenDate && toMillis(row.takenDate) + ENROL_MILLIS > nowMillis()
// past its time, whether or not the job has closed it yet: it blocks nothing and nothing is done with it
const isLapsed = row => !!row.expireDate && toMillis(row.expireDate) <= nowMillis() && !isEnrolling(row)
const openRows = userId =>
    Array.from(find(RECOVERY, {userId}).condition("statusId", "in", OPEN).useCache(false).list()).filter(row => !isLapsed(row))
const isStaffs = row => !!(row.requestedByUserId || row.requestedByOperator)
// a customer's link that nobody followed asks for nothing yet
const isUnfollowed = row => !isStaffs(row) && !row.startedDate
// The access of the account that no second administrator approved. What was approved is kept by name, so access given after
// the approval waits for another.
function unapproved(row) {
    const approved = text(row.approvedAccess).split(" ")
    return holdings(row.userId, true).filter(id => !approved.includes(id))
}
// Why an open recovery does not go on as the account is now, or null: asked at each step, as the account can change between.
function stopped(row, account) {
    if (closed(account)) return "the account was closed"
    if (row.accountHash !== accountHash(account)) return "the account's address or password changed"
    if (!isStaffs(row)) return customerRefusal(account)
    // before the code it waits for the approval
    return row.statusId === READY && unapproved(row).length ? "the account has access that no second administrator approved" : null
}
function set(row, fields) {
    for (const [name, value] of Object.entries(fields)) row.set(name, value)
    row.update()
}
function add(fields) {
    const row = ec.entity.makeValue(RECOVERY)
    for (const [name, value] of Object.entries(fields)) row.set(name, value)
    row.setSequencedIdPrimary()
    row.create()
    return row
}
// The end of a recovery: nothing of its code, link or secret stays.
function close(row, statusId, reason) {
    set(row, {
        statusId, closedDate: ec.user.nowTimestamp, closedByUserId: ec.user.userId || null, closedReason: reason,
        codeHash: null, linkHash: null, newFactorOption: null, attemptHash: null, cancelHash: null, cancelToken: null
    })
    if (statusId !== "FrecUsed") evidence(row, (statusId === "FrecExpired" ? "Expired: " : "Cancelled: ") + reason)
}
// Each step on the account's audit log (who, in which session, the note) and the security event log; never a code.
function evidence(row, summary, note = null) {
    const said = ("Second factor recovery " + row.factorRecoveryId + ": " + summary).slice(0, 255)
    ec.resource
        .script("component://framework/service/org/moqui/admin/ConfigurationLib.js")
        .auditRow(ACCOUNT, "factorRecovery", row.userId, null, null, said, note ? text(note).slice(0, 255) : null)
    UserSecurityChecks.noteSecurityEvent("factor_recovery", "user " + row.userId + (ec.user.userId ? ", by " + ec.user.userId : "") + ": " + said)
}
// The requests of a kind in the last week, made with the account's present address and password: a new password is a new
// start, as whoever knew the old one can ask no more.
const recentRequests = (account, staff) =>
    Array.from(find(RECOVERY, {userId: account.userId, accountHash: accountHash(account)}).list()).filter(
        row => isStaffs(row) === staff && toMillis(row.requestedDate) > nowMillis() - REQUEST_DAYS * DAY
    )
// Sixteen digits, 53 bits, in four groups: read aloud in any language, typed on any keyboard. Kept as an argon2id hash.
function newCode() {
    const digits = ec.user.randomCode(8) + ec.user.randomCode(8)
    return {shown: digits.replace(/(\d{4})(?=\d)/g, "$1 "), hash: ec.user.hashPassword(digits)}
}
function newCancelToken() {
    const cancelToken = ec.user.randomString(64)
    return {cancelToken, cancelHash: digest(cancelToken)}
}

// ===== mails and notices =====
const TEMPLATES = ["FACTOR_RECOVERY_LINK", "FACTOR_RECOVERY_NOTICE", "FACTOR_RECOVERY_CODE", "FACTOR_RECOVERY_DONE"]
// Whether each mail of a recovery can go out: its template names a From address and a mail server that sends. A customer is
// offered no recovery while one cannot, since it would end at that step.
const canMail = (templates = TEMPLATES) =>
    templates.every(emailTemplateId => {
        const template = one("moqui.basic.email.EmailTemplate", {emailTemplateId})
        const server = template?.emailServerId ? one("moqui.basic.email.EmailServer", {emailServerId: template.emailServerId}) : null
        return !!text(template?.fromAddress) && !!text(server?.smtpHost) && server.disabled !== "Y"
    })
// The addresses and phones that are shown to be the owner's: the account's address, one the owner verified, a factor that
// was confirmed. Whoever holds the mailbox alone does not hold the others.
function contacts(row, at) {
    const account = accountOf(row.userId)
    const factors = rows(FACTOR, {userId: row.userId}).filter(factor => openAt(factor, at) && !factor.fromFactorId && factor.needsValidation !== "Y")
    const of = kind => factors.filter(factor => factor.factorTypeEnumId === kind).map(factor => text(factor.factorOption))
    const verified = rows("moqui.security.public.VerifiedAddress", {userId: row.userId}).map(found => text(found.emailAddress))
    const addresses = new Map()
    for (const address of [text(account?.emailAddress), ...verified, ...of("UafEmail")])
        if (address && !addresses.has(address.toLowerCase())) addresses.set(address.toLowerCase(), address)
    return {
        account,
        addresses: Array.from(addresses.values()),
        phones: ec.user.loginRules.phoneCodes ? [...new Set(of("UafSms"))].filter(Boolean) : []
    }
}
function sendMail(emailTemplateId, toAddress, bodyParameters) {
    const out = ec.service
        .sync()
        .name("org.moqui.mail.EmailServices.send#EmailTemplate")
        // no EmailMessage row: its body would keep the code or the link in clear (SEC-MAIL-65)
        .parameters({emailTemplateId, toAddresses: toAddress, createEmailMessage: false, bodyParameters})
        // of its own, so that a mail that fails leaves the caller's transaction as it is
        .requireNewTransaction(true)
        .disableAuthz()
        .call()
    if (ec.message.hasError()) {
        const failure = ec.message.getErrorsString()
        ec.message.clearErrors()
        throw new Error(failure)
    }
    // a relay that did not take it is an outcome, not an error
    if (out?.deliveryOutcome) throw new Error("the mail was not sent (" + out.deliveryOutcome + (out.notSentReason ? ", " + out.notSentReason : "") + ")")
}
// The token of a link is in a parameter that the logs and the stored visit leave out (context/identity.rs secret_parameter).
const pageLink = (row, name, token) =>
    row.pageUrl ? row.pageUrl + (row.pageUrl.includes("?") ? "&" : "?") + name + "=" + encodeURIComponent(token) : ""
const NOTICES = {
    started: "Someone asked to replace the second factor of your account",
    reminder: "The second factor of your account can be replaced from tomorrow",
    staff: "An administrator started to replace the second factor of your account",
    used: "The second factor of your account was replaced"
}
// A notice to every contact and to the apps the account is signed in to. The account's own address must take it when
// `needed`, or the caller's step is undone; what fails to another is logged, and the rest go out.
function notify(row, kind, needed) {
    // the factors a recovery ended were the owner's contacts until then
    const {account, addresses, phones} = contacts(row, kind === "used" ? toMillis(row.closedDate) - 1 : nowMillis())
    const cancelUrl = row.cancelToken ? pageLink(row, "cancelToken", row.cancelToken) : ""
    const when = value => (value ? ec.l10n.format(new Date(toMillis(value)), "yyyy-MM-dd HH:mm z") : "")
    const parameters = {
        kind, username: text(account?.username), cancelUrl, usableText: when(row.usableDate), whenText: when(ec.user.nowTimestamp)
    }
    const failed = (where, error) =>
        ec.logger.error("The " + kind + " notice of factor recovery " + row.factorRecoveryId + " was not sent " + where + ": " + error.message)
    for (const address of addresses) {
        try {
            sendMail(kind === "used" ? "FACTOR_RECOVERY_DONE" : "FACTOR_RECOVERY_NOTICE", address, parameters)
        } catch (error) {
            if (needed && address === addresses[0]) throw error
            failed("to an address", error)
        }
    }
    for (const contactNumber of phones) {
        ec.message.pushErrors()
        try {
            ec.service.sync().name("org.moqui.SmsServices.send#SmsMessage").requireNewTransaction(true).disableAuthz()
                .parameters({contactNumber, message: localize(NOTICES[kind]) + (cancelUrl ? ". " + localize("If this was not you, cancel it") + ": " + cancelUrl : "")})
                .call()
            if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
        } catch (error) {
            failed("to a phone", error)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
    try {
        ec.makeNotificationMessage().topic("FactorRecovery").userIds([row.userId]).message({noticeText: localize(NOTICES[kind])}).send()
    } catch (error) {
        failed("to the account's apps", error)
    }
}
// after the commit, on a worker, with nothing secret in the call
function later(verbNoun, parameters) {
    ec.service.special().name(SERVICES + verbNoun).parameters(parameters).registerOnCommit()
}
// send#Notice: a notice that no step waits for (an administrator's request, a recovery used).
function sendNotice(p) {
    const row = one(RECOVERY, {factorRecoveryId: p.factorRecoveryId})
    if (row && (p.kind === "used" ? row.statusId === "FrecUsed" : OPEN.includes(row.statusId))) notify(row, p.kind, false)
    return {}
}

// ===== an administrator =====
// Who may act on the recovery of an account: a holder of the permission who is not the account's own user, holds all that
// the account holds, and signed in a moment ago (check#AccountAction's rules; a session left open recovers no account).
// Nobody answers for one of two administrators: a job under their name and Login as have no sign-in of theirs.
function administers(userId, recent = true) {
    const me = ec.user.userId
    if (!me) throw new Error(localize("Sign in to recover a second factor"))
    if (!ec.user.hasPermission(MANAGE)) throw new Error(MANAGE + " is required")
    if (userId === me)
        return refused("OWN_ACCOUNT", localize("Another administrator recovers the second factor of your own account"))
    const held = ec.user.heldBeyond(userId)
    if (held) return refused("IDENTITY_PRIVILEGED", held + ": " + localize("its second factor is not yours to recover"))
    if (recent && !ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent)
        return refused("reauthRequired", localize("Confirm it is you: sign in again to do this"))
    return null
}
// This server's own page with a notice's Cancel link, at the address the links of its mails start with: the template's
// webHostName, its mail server's link base URL, else the webapp's own (`rootUrl` outside a request). None when that names this
// machine: the mail is read on another.
function ownPageUrl(rootUrl = null) {
    const template = one("moqui.basic.email.EmailTemplate", {emailTemplateId: "FACTOR_RECOVERY_NOTICE"})
    let root = text(template?.webHostName) ? "https://" + text(template.webHostName) : ""
    if (!root && template?.emailServerId)
        root = text(one("moqui.basic.email.EmailServer", {emailServerId: template.emailServerId})?.webBaseUrl)
    if (!root) root = text(rootUrl || ec.web?.getWebappRootUrl(true, null))
    const own = /^https?:\/\/([^/:]*\.)?(localhost|127\.\d+\.\d+\.\d+|0\.0\.0\.0|\[::1?\])(:|\/|$)/i.test(root)
    return root && !own ? root.replace(/\/+$/, "") + "/FactorRecovery" : null
}
// Why no administrator's recovery of the account starts, or null: how the person was verified, the account, one open at a
// time, three a week.
function startRefusal(account, p) {
    if (!STAFF_METHODS.includes(p.verifyMethodEnumId))
        return refused("VERIFY_METHOD", localize("Say how you verified the person: in person, by a video call, or by a call to the number on their employee record"))
    const note = text(p.verifyNote)
    if (!note) return refused("VERIFY_NOTE", localize("Write down how you verified the person"))
    if (note.length > 255) return refused("VERIFY_NOTE", localize("Write at most 255 characters"))
    if (closed(account)) return refused("ACCOUNT_CLOSED", localize("The account is closed"))
    if (!recoverable(account.userId)) return refused("NO_FACTOR", localize("The account has no second factor to recover"))
    if (openRows(account.userId).some(row => !isUnfollowed(row)))
        return refused("RECOVERY_OPEN", localize("A recovery of this account is open already: cancel it first"))
    if (recentRequests(account, true).length >= REQUESTS)
        return refused("RECOVERY_LIMIT", localize("The account had three recoveries within a week: wait, or set another password first"))
    return null
}
function addStaffRow(account, p, fields) {
    const row = add({
        userId: account.userId, statusId: REQUESTED, verifyMethodEnumId: p.verifyMethodEnumId, verifyNote: text(p.verifyNote),
        requestedDate: ec.user.nowTimestamp, pageUrl: ownPageUrl(p.rootUrl), expireDate: nowMillis() + APPROVAL_MILLIS,
        accountHash: accountHash(account), ...newCancelToken(), ...fields
    })
    const method = one("moqui.basic.Enumeration", {enumId: p.verifyMethodEnumId})?.description || p.verifyMethodEnumId
    evidence(row, "requested" + (row.requestedByOperator ? " by moqui operator (" + row.requestedByOperator + ")" : "") + ", verified: " + method, p.verifyNote)
    later("send#Notice", {factorRecoveryId: row.factorRecoveryId, kind: "staff"})
    return row
}
// The code of an administrator's recovery, made now: only its hash is kept.
function giveCode(row) {
    const code = newCode()
    const expireDate = nowMillis() + staffCodeMillis()
    set(row, {statusId: READY, startedDate: ec.user.nowTimestamp, codeHash: code.hash, expireDate})
    evidence(row, "code shown to who asked for it")
    return {
        applied: true, reasonCode: null, reason: null, factorRecoveryId: row.factorRecoveryId, recoveryCode: code.shown,
        codeExpireDate: expireDate, username: accountOf(row.userId).username
    }
}
// request#StaffRecovery: the administrator verified the person, and says how. The code is made by reveal#StaffCode.
function requestStaff(p) {
    const userId = text(p.userId)
    const refusal = administers(userId)
    if (refusal) return refusal
    const account = lockAccount(userId)
    const unstarted = startRefusal(account, p)
    if (unstarted) return unstarted
    const row = addStaffRow(account, p, {requestedByUserId: ec.user.userId})
    const approvalRequired = unapproved(row).length > 0
    return {
        applied: true, reasonCode: null, reason: null, factorRecoveryId: row.factorRecoveryId, approvalRequired,
        operatorApproves: approvalRequired && !approvers(row).length, personTold: canMail([TEMPLATES[1]])
    }
}
// The row of an administrator's recovery that waits for its approval or its code, locked, or a refusal.
function waitingStaff(p) {
    const row = lockRow(text(p.factorRecoveryId))
    if (!row || !isStaffs(row)) throw new Error(localize("The recovery is not available"))
    const refusal = ec.user.userId ? administers(row.userId) : null
    if (refusal) return {refusal}
    if (row.statusId !== REQUESTED || isLapsed(row))
        return {refusal: refused("RECOVERY_ENDED", localize("The recovery no longer waits: start another"))}
    if (stopped(row, accountOf(row.userId)))
        return {refusal: refused("ACCOUNT_CHANGED", localize("The account's address or password changed, or it was closed: start another"))}
    return {row}
}
// approve#StaffRecovery: the second administrator, who is neither the first nor the account's own user.
function approveStaff(p) {
    if (!ec.user.userId) throw new Error(localize("Sign in to recover a second factor"))
    const {row, refusal} = waitingStaff(p)
    if (refusal) return refusal
    if (row.requestedByUserId === ec.user.userId)
        return refused("SECOND_ADMINISTRATOR", localize("Another administrator approves the recovery you asked for"))
    const access = unapproved(row)
    if (!access.length) return refused("RECOVERY_APPROVED", localize("The recovery waits for no approval"))
    // administers asks what the account holds now; an approval covers what it held lately too
    const own = holdings(ec.user.userId, false)
    const beyond = access.filter(id => !own.includes(id) || !(ec.user.isInGroup(id) || ec.user.hasPermission(id)))
    if (beyond.length)
        return refused("IDENTITY_PRIVILEGED", beyond.join(", ") + ": " + localize("the account has or lately had this access, which you do not have"))
    approve(row, {approvedByUserId: ec.user.userId, approvedByOperator: null}, "approved")
    return {applied: true, reasonCode: null, reason: null, factorRecoveryId: row.factorRecoveryId}
}
// The approval, of the access the account holds now.
function approve(row, by, summary) {
    set(row, {approvedDate: ec.user.nowTimestamp, approvedAccess: holdings(row.userId, true).join(" "), ...by})
    evidence(row, summary)
}

// ===== moqui operator, on the server =====
// The system user of the command. Only the command's own call has it (ec.user.operatorUid): a job runs a service with nobody
// signed in and authorization off as well, and whoever writes a job is no second administrator.
function operator() {
    const uid = ec.user.operatorUid()
    if (uid == null) throw new Error("Only moqui operator does this, on the server")
    return "uid " + uid
}
// approve#ByOperator: moqui operator factor-recovery approve, only where no second administrator could.
function approveByOperator(p) {
    const by = operator()
    const {row, refusal} = waitingStaff(p)
    if (refusal) return refusal
    if (!unapproved(row).length) return refused("RECOVERY_APPROVED", "The recovery waits for no approval")
    const others = approvers(row)
    if (others.length) return refused("SECOND_ADMINISTRATOR", "A second administrator approves this one, in Admin: " + usernames(others))
    approve(row, {approvedByUserId: null, approvedByOperator: by}, "approved by moqui operator (" + by + ")")
    return {applied: true, reasonCode: null, reason: null, factorRecoveryId: row.factorRecoveryId}
}
// start#ByOperator: moqui operator factor-recovery start, for an account that no administrator could recover, such as the only
// administrator's own. The operator verified the person, and hands over the code: whoever is root on the server can write its
// database, so this opens nothing new, and leaves the evidence and the notice of any other.
function startByOperator(p) {
    const by = operator()
    const username = text(p.username)
    const found = username ? find(ACCOUNT, {username}).useCache(false).one() : null
    if (!found) return refused("NO_ACCOUNT", "There is no account " + username)
    const account = lockAccount(found.userId)
    const refusal = startRefusal(account, p)
    if (refusal) return refusal
    const others = administratorsOf(account.userId)
    if (others.length) return refused("ADMINISTRATOR", "An administrator recovers this account, in Admin: " + usernames(others))
    const row = addStaffRow(account, p, {requestedByOperator: by})
    if (unapproved(row).length) approve(row, {approvedByOperator: by}, "approved by moqui operator (" + by + "): nobody else could")
    const given = giveCode(row)
    return {...given, codeExpireText: ec.l10n.format(new Date(given.codeExpireDate), "yyyy-MM-dd HH:mm z"), personTold: canMail([TEMPLATES[1]])}
}
// find#WaitingApprovals: for moqui operator, which recoveries wait for an approval and who could give it.
function waitingApprovals() {
    operator()
    return {
        recoveryList: rows(RECOVERY, {statusId: REQUESTED})
            .filter(row => isStaffs(row) && !isLapsed(row) && unapproved(row).length)
            .map(row => ({
                factorRecoveryId: row.factorRecoveryId,
                username: accountOf(row.userId)?.username || row.userId,
                requestedBy: accountOf(row.requestedByUserId)?.username || row.requestedByUserId,
                verified: one("moqui.basic.Enumeration", {enumId: row.verifyMethodEnumId})?.description || "",
                note: row.verifyNote || "",
                expireDate: toMillis(row.expireDate),
                approvers: approvers(row).map(userId => accountOf(userId).username)
            }))
    }
}
// reveal#StaffCode: the code, made now and answered this once, to who asked for the recovery: they hand it over by the
// channel they verified the person on.
function revealStaffCode(p) {
    if (!ec.user.userId) throw new Error(localize("Sign in to recover a second factor"))
    const {row, refusal} = waitingStaff(p)
    if (refusal) return refusal
    if (row.requestedByUserId !== ec.user.userId)
        return refused("NOT_REQUESTER", localize("Who asked for the recovery hands over its code"))
    if (unapproved(row).length) return refused("APPROVAL_REQUIRED", localize("A second administrator approves first"))
    return giveCode(row)
}
// cancel#Recovery by an administrator: it takes nothing from the account, so no recent sign-in is asked.
function cancelByAdministrator(p) {
    const row = lockRow(text(p.factorRecoveryId))
    if (!row) throw new Error(localize("The recovery is not available"))
    const refusal = administers(row.userId, false)
    if (refusal) return refusal
    if (!OPEN.includes(row.statusId)) return refused("RECOVERY_ENDED", localize("The recovery has ended already"))
    close(row, "FrecCancelled", "by an administrator")
    return {applied: true, reasonCode: null, reason: null, factorRecoveryId: row.factorRecoveryId}
}
// find#Recoveries: an account's last recoveries for an administrator's page, with what the caller may do; never a code.
function findRecoveries(p) {
    if (!ec.user.hasPermission(VIEW) && !ec.user.hasPermission(MANAGE)) throw new Error(VIEW + " is required")
    const userId = text(p.userId)
    const me = ec.user.userId
    const manages = ec.user.hasPermission(MANAGE) && userId !== me && !ec.user.heldBeyond(userId)
    const name = id => (id ? one(ACCOUNT, {userId: id})?.username || id : "")
    const list = Array.from(find(RECOVERY, {userId}).orderBy("-requestedDate").limit(10).list())
        .filter(row => !isUnfollowed(row))
        .map(row => {
            const open = OPEN.includes(row.statusId) && !isLapsed(row)
            const waits = open && row.statusId === REQUESTED && isStaffs(row)
            const waitsForApproval = waits && unapproved(row).length > 0
            return {
                factorRecoveryId: row.factorRecoveryId,
                statusId: open || !OPEN.includes(row.statusId) ? row.statusId : "FrecExpired",
                verifyMethod: one("moqui.basic.Enumeration", {enumId: row.verifyMethodEnumId})?.description || "",
                verifyNote: row.verifyNote || "",
                requestedDate: toMillis(row.requestedDate),
                requestedBy: name(row.requestedByUserId) || (row.requestedByOperator ? "moqui operator" : ""),
                approvedBy: name(row.approvedByUserId) || (row.approvedByOperator ? "moqui operator" : ""),
                usableDate: toMillis(row.usableDate),
                expireDate: open ? toMillis(row.expireDate) : null,
                closedDate: toMillis(row.closedDate),
                closedReason: row.closedReason || "",
                open,
                waitsForApproval,
                operatorApproves: waitsForApproval && !approvers(row).length,
                canApprove: manages && waitsForApproval && row.requestedByUserId !== me,
                canReveal: manages && waits && !waitsForApproval && row.requestedByUserId === me,
                canCancel: manages && open
            }
        })
    return {
        recoveryList: list,
        canRequest: manages && !list.some(row => row.open) && !closed(accountOf(userId)) && recoverable(userId)
    }
}

// ===== a customer on a PASS site =====
// request#CustomerRecovery: of the sign-in under way, whose password was right. The checks and the mail are a worker's, so
// the answer and its time are the same whether or not a link goes out.
function requestCustomer(p) {
    const waiting = ec.user.preAuthenticated("signIn")
    if (waiting && p.siteId && customersMay(p)) later("send#CustomerLink", {userId: waiting.userId, siteId: p.siteId, pageUrl: p.pageUrl})
    return {}
}
// Whether the site offers a customer's recovery, the same for every account, so its page may say so: the setting, a page for
// the links to open, and mails that can go out.
const customersMay = p => customerEnabled() && !!text(p.pageUrl) && canMail()
// Why a customer's recovery of the account does not go on, or null.
function customerRefusal(account) {
    if (!customerEnabled()) return "customers do not recover a factor themselves here"
    if (closed(account)) return "the account is closed"
    if (!account.emailAddress) return "the account has no email address"
    if (administratorsOnly(account.userId)) return "an administrator recovers this account"
    if (!ec.user.signInFactors(account.userId).factorIds.length) return "the account has no second factor"
    return null
}
// send#CustomerLink: the link that asks for the recovery, to the account's own address. Asked for by whoever knows the
// password, it does nothing until it is followed. The row commits first, so that no sign-in of the account waits for the
// mail relay; a link that was not mailed counts for nothing.
function sendLink(p) {
    const token = ec.user.randomString(64)
    const made = ec.transaction.runRequireNew(null, "A factor recovery link could not be made", () => {
        const account = lockAccount(p.userId)
        let refusal = customerRefusal(account)
        if (!refusal && openRows(account.userId).some(row => !isUnfollowed(row))) refusal = "a recovery is open"
        if (!refusal && recentRequests(account, false).length >= REQUESTS) refusal = "three were asked for within a week"
        if (refusal) {
            ec.logger.warn("No factor recovery link was mailed for user " + p.userId + ": " + refusal)
            return null
        }
        const row = add({
            userId: account.userId, statusId: REQUESTED, verifyMethodEnumId: "FvmMailbox", requestedDate: ec.user.nowTimestamp,
            siteId: p.siteId, pageUrl: p.pageUrl, linkHash: digest(token), expireDate: nowMillis() + REQUEST_DAYS * DAY,
            accountHash: accountHash(account)
        })
        return {account, factorRecoveryId: row.factorRecoveryId}
    })
    if (!made) return {}
    const row = one(RECOVERY, {factorRecoveryId: made.factorRecoveryId})
    try {
        sendMail("FACTOR_RECOVERY_LINK", made.account.emailAddress, {
            kind: "link",
            username: made.account.username, startUrl: pageLink(row, "startToken", token), waitHours: waitMillis() / HOUR, linkDays: REQUEST_DAYS
        })
    } catch (error) {
        ec.logger.error("The link of factor recovery " + row.factorRecoveryId + " was not mailed: " + error.message)
        row.delete()
        return {}
    }
    evidence(row, "link mailed")
    return {}
}
// start#CustomerRecovery: the mailed link followed, by the button of its page. No sign-in: the password was given to have
// the link, and is given again with the code.
function startCustomer(p) {
    const none = {started: false}
    const token = text(p.token)
    const found = token ? one(RECOVERY, {linkHash: digest(token)}) : null
    if (!found) return none
    const account = lockAccount(found.userId)
    const row = lockRow(found.factorRecoveryId)
    if (row.statusId !== REQUESTED || !row.linkHash || row.siteId !== text(p.siteId) || isLapsed(row) || stopped(row, account) || !canMail()) return none
    if (openRows(row.userId).some(other => !isUnfollowed(other))) return none
    if (recentRequests(account, false).filter(other => other.startedDate).length >= REQUESTS) return none
    set(row, {linkHash: null, startedDate: ec.user.nowTimestamp, expireDate: nowMillis() + LATE_MILLIS, ...newCancelToken()})
    evidence(row, "requested by the mailed link")
    // the first notice at once; the job sends it when this one fails
    later("advance#Recovery", {factorRecoveryId: row.factorRecoveryId})
    return {started: true, waitHours: waitMillis() / HOUR}
}
// cancel#ByLink: any notice's Cancel link, by the button of its page, with no sign-in: who lost the factor cannot sign in.
function cancelByLink(p) {
    const token = text(p.token)
    const found = token ? one(RECOVERY, {cancelHash: digest(token)}) : null
    const row = found && lockRow(found.factorRecoveryId)
    if (!row || !OPEN.includes(row.statusId) || !row.cancelHash) return {cancelled: false}
    close(row, "FrecCancelled", "by a notice's Cancel link")
    return {cancelled: true}
}
// cancel#OnFactorUse: a right code of the account's own factor (user/login.rs). A link nobody followed stays: it does nothing
// by itself, and the owner may lose the factor tomorrow.
function cancelOnFactorUse(p) {
    for (const found of openRows(text(p.userId)).filter(row => !isUnfollowed(row))) {
        const row = lockRow(found.factorRecoveryId)
        if (OPEN.includes(row.statusId)) close(row, "FrecCancelled", "the account signed in with its own second factor")
    }
    return {}
}

// With the end of an account's access, or of everyone's (admin/Identity.js revoke#AccountAccess, revoke#AllAccess): each open
// one, a mailed link nobody followed too. One that fails is told to onError and the others still end.
function cancelWithAccess(p) {
    let cancelledCount = 0
    const open = find(RECOVERY, p.userId ? {userId: p.userId} : {}).condition("statusId", "in", OPEN)
    for (const {factorRecoveryId} of Array.from(open.selectField("factorRecoveryId").useCache(false).list())) {
        try {
            const row = lockRow(factorRecoveryId)
            if (!OPEN.includes(row?.statusId)) continue
            close(row, "FrecCancelled", "the account's access was ended")
            cancelledCount++
        } catch (error) {
            p.onError(RECOVERY, error)
        }
    }
    return {cancelledCount}
}

// ===== the wait: run#FactorRecoveries, every ten minutes =====
// advance#Recovery: the next step of one recovery, when it is due, in a transaction of its own that holds the row, so of
// two servers one does it. A mail that a step needs goes out in it: one that fails undoes the step, and the next run
// tries again. The wait counts from the first notice, and the code comes a day after the second at least, however long the
// server or its mail was down between them.
function advance(p) {
    const row = lockRow(p.factorRecoveryId)
    if (!row || !OPEN.includes(row.statusId)) return {}
    const now = nowMillis()
    const account = accountOf(row.userId)
    if (isLapsed(row))
        return end("FrecExpired", row.takenDate ? "no new factor was set up" : row.statusId === READY ? "the code was not used" : isStaffs(row) ? "not approved, or no code was made" : row.startedDate ? "its mails could not be sent in time" : "the link was not followed")
    const refusal = stopped(row, account)
    if (refusal) return end("FrecCancelled", refusal)
    if (isStaffs(row) || !row.startedDate || row.statusId === READY) return {}
    if (!row.usableDate) {
        const usableDate = now + waitMillis()
        set(row, {usableDate, expireDate: usableDate + LATE_MILLIS, ...(waitMillis() > DAY ? {} : {remindedDate: ec.user.nowTimestamp})})
        notify(row, "started", true)
    } else if (!row.remindedDate) {
        if (toMillis(row.usableDate) - DAY > now) return {}
        const usableDate = Math.max(toMillis(row.usableDate), now + DAY)
        set(row, {usableDate, expireDate: usableDate + LATE_MILLIS, remindedDate: ec.user.nowTimestamp})
        notify(row, "reminder", true)
    } else if (toMillis(row.usableDate) <= now) {
        const code = newCode()
        const expireDate = now + CUSTOMER_CODE_MILLIS
        set(row, {statusId: READY, codeHash: code.hash, expireDate})
        sendMail("FACTOR_RECOVERY_CODE", account.emailAddress, {
            kind: "code",
            username: account.username, recoveryCode: code.shown, cancelUrl: pageLink(row, "cancelToken", row.cancelToken),
            expireText: ec.l10n.format(new Date(expireDate), "yyyy-MM-dd HH:mm z")
        })
        evidence(row, "code mailed")
    }
    return {}

    function end(statusId, reason) {
        close(row, statusId, reason)
        return {}
    }
}
function run() {
    const ids = Array.from(
        find(RECOVERY).condition("statusId", "in", OPEN).selectField("factorRecoveryId").orderBy("factorRecoveryId").list()
    ).map(row => row.factorRecoveryId)
    for (const factorRecoveryId of ids) {
        try {
            ec.service.sync().throwOnError(true).name(SERVICES + "advance#Recovery").parameters({factorRecoveryId})
                .requireNewTransaction(true).disableAuthz().call()
        } catch (error) {
            ec.message.clearErrors()
            ec.logger.error("Factor recovery " + factorRecoveryId + " did not go on: " + String(error?.message || error).split("\n")[0])
        }
    }
    return {}
}

// ===== using it =====
const hasCode = row => !!row.codeHash
// compare#RecoveryCode, only through ec.user.checkCountedRecoveryCode: the account's gate is passed and a wrong code counts as
// a failed sign-in. The code is one account's, at one site when it was asked for there, for its own time, while the account is
// as it was. It holds the row to the end of the transaction and changes nothing.
function compareCode(p) {
    const given = text(p.code).replace(/\D/g, "")
    const found = openRows(text(p.userId)).find(row => row.statusId === READY && hasCode(row))
    const row = found && lockRow(found.factorRecoveryId)
    const stands =
        row && row.statusId === READY && hasCode(row) && toMillis(row.expireDate) > nowMillis() &&
        (!row.siteId || row.siteId === text(p.siteId)) && !stopped(row, accountOf(row.userId))
    if (!stands || !given) {
        // the work of a comparison, so the time does not tell whether a recovery waits
        ec.user.hashPassword(given || "-")
        return {verified: false}
    }
    if (!ec.user.passwordsMatch(given, row.codeHash, "argon2", "", false)) return {verified: false}
    return {verified: true, factorId: row.factorRecoveryId}
}
// use#RecoveryCode: beside the password this session's sign-in proved, opens the setting up of a new authenticator. Given
// again, after a closed page or a time that ran out, it opens another one with a secret of its own and ends the one before: the
// row names one attempt, so of two sessions the last can finish, and whoever saw the first secret has nothing.
function useCode(p) {
    const waiting = ec.user.preAuthenticated("signIn")
    if (!waiting) return {opened: false, signInAgain: true}
    const factorRecoveryId = ec.user.checkCountedRecoveryCode(waiting.userId, text(p.code), text(p.siteId))
    const row = lockRow(factorRecoveryId)
    // used by another session since the comparison
    if (!row || row.statusId !== READY) return {opened: false}
    const newFactorOption = ec.user.totpSecret()
    if (!newFactorOption) throw new Error("No secret for a new authenticator")
    ec.user.openFactorEnrolment(waiting.userId)
    const again = !!row.takenDate
    set(row, {newFactorOption, attemptHash: ec.user.codeAttempt(), takenDate: ec.user.nowTimestamp})
    evidence(row, "code given with the password" + (again ? " again" : "") + "; a new factor is being set up")
    return {opened: true}
}
// The recovery whose new factor this session, and no other, may set up now.
function enrolling() {
    const waiting = ec.user.preAuthenticated("enrol")
    if (!waiting) return null
    const attempt = ec.user.codeAttempt()
    const row = openRows(waiting.userId).find(
        found => isEnrolling(found) && found.newFactorOption && System.secretEquals(attempt, found.attemptHash)
    )
    return row ? {row, waiting} : null
}
// get#Enrolment: what the authenticator app is given, on the page of the session that sets it up; customersMay: whether the
// site offers a customer's recovery.
function getEnrolment(p) {
    const found = enrolling()
    if (!found) return {open: false, customersMay: customersMay(p)}
    const issuer = text(p.issuer) || ec.web?.getHostName(false) || "MR Moqui"
    return {
        open: true, username: found.waiting.username, qrIssuer: issuer, qrSecret: found.row.newFactorOption,
        qrUri: ec.user.totpUri(found.waiting.username, issuer, found.row.newFactorOption)
    }
}
// confirm#Enrolment: the new authenticator's first code. In one transaction the new factor stands, every other factor and
// code of the account ends, and its sessions, keys and app passwords with them; then the person is signed in.
function confirmEnrolment(p) {
    const found = enrolling()
    if (!found) return {confirmed: false, signInAgain: true}
    const row = lockRow(found.row.factorRecoveryId)
    const account = lockAccount(row.userId)
    // the code may have been given in another session since, or the account changed
    if (row.statusId !== READY || row.attemptHash !== found.row.attemptHash || stopped(row, account))
        return {confirmed: false, signInAgain: true}
    const step = ec.user.totpCodeStep(row.newFactorOption, text(p.code), null)
    if (step == null) return {confirmed: false}
    const userId = row.userId
    const now = nowMillis()
    const ended = rows(FACTOR, {userId}).filter(factor => (toMillis(factor.thruDate) ?? Infinity) > now)
    for (const factor of ended) {
        factor.set("thruDate", now)
        factor.update()
    }
    const factor = ec.entity.makeValue(FACTOR)
    factor.setFields({userId, factorTypeEnumId: "UafTotp", factorOption: row.newFactorOption, fromDate: now, needsValidation: "N",
        lastTotpStep: step}, true, null, null)
    factor.setSequencedIdPrimary()
    factor.create()
    close(row, "FrecUsed", "a new authenticator was set up")
    evidence(row, "used: a new authenticator stands, " + ended.filter(old => !old.fromFactorId).length + " earlier factors and codes ended")
    // as a password change with its credentials: an error here undoes the recovery
    identity().endKeysOnPasswordChange(userId, "The second factor was recovered")
    for (const delegation of rows("moqui.security.public.DelegatedSession", {userId}).filter(open => !open.revokedDate)) {
        delegation.set("revokedDate", ec.user.nowTimestamp)
        delegation.update()
    }
    UserSecurityChecks.endUserSessions(userId, null)
    ec.service.sync().name("org.moqui.ui.NotificationServices.forget#UserWebPush").parameter("userId", userId).disableAuthz().call()
    later("send#Notice", {factorRecoveryId: row.factorRecoveryId, kind: "used"})
    try {
        ec.user.internalLoginUser(account.username, true)
    } catch (error) {
        // the password must change first, or the address is not allowed: the new factor stands, and a sign-in says which
        ec.logger.warn("The recovery of user " + userId + " ended without a sign-in: " + error.message)
        return {confirmed: true, signedIn: false}
    }
    return {confirmed: true, signedIn: true}
}

const operations = {
    requestStaff, approveStaff, approveByOperator, startByOperator, waitingApprovals, revealStaffCode, cancelByAdministrator, findRecoveries,
    requestCustomer, sendLink, startCustomer, cancelByLink, cancelOnFactorUse, cancelWithAccess, advance, run, sendNotice,
    compareCode, useCode, getEnrolment, confirmEnrolment
}
;({
    // recoverable(userId): whether an account has a factor that only a recovery replaces, for the services that would end or
    // add one of another's account (UserServices check#OthersFactor)
    recoverable,
    // for the readiness check: whether the mails can go out, and whether an administrator's notice has a Cancel link
    canMail,
    ownPageUrl,
    // Each reads and writes the account's own rows whatever the caller may do: what a caller may do is asked above.
    execute: (operation, parameters) => {
        if (!Object.hasOwn(operations, operation)) throw new Error("Unknown factor recovery operation " + operation)
        return operations[operation](parameters || {})
    }
})
