// What an account's owner is told about its sign-in (docs/security/Account-Notices.md; OWASP ASVS v5.0.0-6.3.5, 6.3.7, 6.4.5):
//
// - attempts: a lock after wrong attempts, a right password with no second factor after it, a sign-in after wrong attempts;
// - changes: a new password, username, email address or provider link, a second factor added or ended, a new key;
// - endings: printed codes, tokens, keys and passwords that end soon;
// - a password set with a sign-in code: who made the code and when (SignInCode.js), in the application alone.
//
// Everything comes here, is a row of moqui.security.AccountNotice and goes out by one template (ACCOUNT_NOTICE). The rules of
// Security.eecas.xml say what changed; its row is written once the change is committed, in a transaction of its own, so what
// is rolled back is not told and a notice that cannot be written undoes nothing. A sign-in attempt's is written with its
// history row, which a worker writes after the answer, so no request waits for a mail. A worker sends, and the job
// run#AccountNotices what waits: a held notice, a mail that failed, one a stopped server left.
//
// One mail of a kind goes to an account in a period; what follows waits, is counted, and goes out together at its end. The
// account's row is locked while that is decided, so it holds across the servers of a cluster.
//
// Whoever may change an account chooses its address, its username and the names of its keys, so a mail is no way to send
// words to others: addressesOf says who gets it, hasRoom how often, named what is left of a name.
//
// A row, a mail and a log line never hold a password, a code or a key.
const {find, one, rows, text, unique, toMillis, nowMillis, dayText} = ec.resource.script(
    "component://framework/service/org/moqui/ScriptLib.js"
)
const {accountOf, closed, canMail, contacts, isAddress, distinct, sendMail} = ec.resource.script(
    "component://framework/service/org/moqui/impl/AccountMail.js"
)
const NOTICE = "moqui.security.AccountNotice"
const MAIL = "moqui.security.AccountNoticeMail"
const HISTORY = "moqui.security.UserLoginHistory"
const VISIT = "moqui.server.Visit"
const SERVICES = "org.moqui.impl.AccountNoticeServices."
const TEMPLATE = "ACCOUNT_NOTICE"
const SECURITY_TOPIC = "AccountSecurity"
const REMINDER_TOPIC = "AccountReminder"
const MINUTE = 60000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR
// How long a sign-in with the right password may take to give its code: as long as the password's proof waits
// (user/pre_authc.rs).
const CODE_MILLIS = 10 * MINUTE
// the most of these that wait at once: whoever has the password can ask for a code again and again
const WAITING_MOST = 20
// so many changes of a kind wait one by one; the last stands for those after them
const CHANGES_HELD = 5
// the most mails of a kind of change in a day, and of an account to addresses it was given lately
const CHANGE_MAILS = 4
const NEW_ADDRESS_MAILS = 5
// so long an address the account was given is not taken for its owner's
const NEW_ADDRESS_DAYS = 30
// so long the change of an account waits, once it is made, for a lock on the notices
const WRITE_SECONDS = 3
const MAIL_TRIES = 3
const RETRY_MILLIS = 10 * MINUTE
// Told rows are kept for the periods and the reminders sent, no longer: they name a former address.
const KEEP_DAYS = 180
const REMINDER_DAYS_MOST = 150

const localize = value => ec.l10n.localize(value)
// a time for a condition
const time = millis => new Date(millis)

// ===== settings: user-facade/account-notices =====
const conf = name => text(ec.factory.getConfValue("user-facade/account-notices@" + name))
function atLeast(name, standard, least) {
    const set = Number(conf(name) || NaN)
    return Number.isFinite(set) ? Math.max(set, least) : standard
}
const enabled = () => conf("enabled") !== "false"
const reminderDays = () =>
    unique(conf("reminder-days").split(",").map(Number))
        .filter(days => days >= 1 && days <= REMINDER_DAYS_MOST)
        .sort((a, b) => a - b)

// so long after a changed address the one before it is told of the other changes too; its rows are kept longer
const priorDays = () => Math.min(atLeast("prior-address-days", 30, 0), KEEP_DAYS - 1)

// ===== what there is to tell =====
// A kind of a group: attempts are counted together and go to the account's address, changes are told one by one to every
// address shown to be the owner's, reminders go the way of any notification and can be turned off.
const attempt = {period: () => atLeast("attempt-hours", 24, 1) * HOUR}
const change = {period: () => atLeast("change-minutes", 15, 1) * MINUTE, everyAddress: true}
const reminder = {period: () => 0}
// told in the application alone, each as it happens: it names another person
const inside = {period: () => 0, inApplication: true}
const CHANGE_ADVICE =
    "If this was not you, act now: set a new password, sign out your other sessions, and tell an administrator if you cannot sign in any more."
const KINDS = {
    AnkLocked: {
        group: attempt,
        title: "Your account was locked for a while after wrong sign-in attempts",
        says: "These attempts did not sign in.",
        advice: "If this was you, wait a few minutes and sign in again. If it was not, somebody is guessing your password: set a new one if yours is short or used elsewhere."
    },
    AnkLockedInside: {
        group: attempt,
        title: "Your account was locked for a while after wrong passwords or codes in a session of yours",
        says: "They came from a browser or program that is or was signed in to your account.",
        advice: "If this was not you, somebody else may be using that session: sign out your other sessions, end the keys you do not know and set a new password."
    },
    AnkNoCode: {
        group: attempt,
        title: "Your password was used, but the sign-in was not finished",
        says: "The right password was given for your account, and no right code after it. Nobody was signed in.",
        advice: "If this was not you, somebody knows your password: set a new one now, and wherever else you use it."
    },
    AnkAfterFailures: {
        group: attempt,
        title: "Your account was signed in to after several wrong attempts",
        advice: "If this was not you, somebody may have guessed your password: set a new one now and sign out your other sessions."
    },
    AnkPassword: {group: change, title: "The password of your account was changed"},
    AnkUsername: {group: change, title: "The username of your account was changed"},
    AnkEmail: {group: change, title: "The email address of your account was changed"},
    AnkProvider: {group: change, title: "The sign-in provider of your account was changed"},
    AnkFactorAdded: {group: change, title: "A second factor was added to your account"},
    AnkFactorEnded: {group: change, title: "A second factor of your account was ended"},
    AnkKeyAdded: {
        group: change,
        title: "A new key to your account was made",
        says: "It opens a part of your account without your password."
    },
    AnkSignInCode: {
        group: inside,
        title: "The password of your account was set with a sign-in code",
        says: "Somebody who helps you sign in made the code. Your other sessions were ended.",
        advice: "If you did not use a code, tell somebody you trust, and set a new password."
    },
    // its title is the credential's
    AnkEnding: {group: reminder}
}
const groupOf = notice => KINDS[notice.noticeKindEnumId].group
// What a key or credential is, and what to do before it ends.
const CREDENTIALS = {
    UafTotp: {name: "Authenticator app"},
    UafEmail: {name: "Codes by email"},
    UafSms: {name: "Codes by text message"},
    UafSingleUse: {
        name: "Codes to print",
        ends: "Your printed codes end soon",
        ending: "Make new codes in the settings of your account and print them. The old ones stop working then."
    },
    appPassword: {name: "App password"},
    sshKey: {
        name: "SSH key",
        ends: "An SSH key of your account ends soon",
        ending: "Add a new SSH key in the settings of your account, then remove this one."
    },
    loginKey: {
        name: "Access token",
        ends: "An access token of your account ends soon",
        ending: "Make a new access token in the settings of your account and put it wherever this one is used."
    },
    // a key a program keeps, for one service
    programKey: {
        name: "Key of a program",
        ends: "A program's key to your account ends soon",
        ending: "Connect the program again before then, or have its administrator make a new key."
    },
    mcp: {name: "Connection of an assistant"},
    password: {
        name: "Password",
        ends: "Your password ends soon",
        ending: "Set a new password in the settings of your account. After that day a sign-in asks you for one."
    }
}
// a second factor that ends, of any other type
const OTHER_FACTOR = {ends: "A second factor of your account ends soon", ending: "Set up another second factor in the settings of your account."}

// ===== noting =====
function set(row, fields) {
    for (const [name, value] of Object.entries(fields)) row.set(name, value)
    row.update()
}
function add(entity, fields) {
    const row = ec.entity.makeValue(entity)
    row.setFields(fields, true, null, null)
    row.setSequencedIdPrimary()
    row.create()
    return row
}
// after the commit, on a worker, as nobody: a worker that signs in as the account's user would need the name they had
const later = userId =>
    ec.artifactExecution.runAsSystem(() => ec.service.special().name(SERVICES + "send#AccountNotices").parameters({userId}).registerOnCommit())
function note(userId, noticeKindEnumId, fields) {
    const now = nowMillis()
    add(NOTICE, {userId, noticeKindEnumId, eventDate: now, dueDate: now, eventCount: 1, ...fields})
    later(userId)
}
const untold = (userId, noticeKindEnumId) =>
    find(NOTICE, {userId, noticeKindEnumId}).condition("toldDate", "is-null", null).orderBy("eventDate,accountNoticeId")
// Until when a kind waits that went to the account within its period, null when it does not: a change also when it went out
// as often as it may in a day.
function heldUntil(userId, noticeKindEnumId) {
    const now = nowMillis()
    const {group} = KINDS[noticeKindEnumId]
    const period = group.period()
    const told = find(NOTICE, {userId, noticeKindEnumId}).condition("toldDate", ">", time(now - Math.max(period, DAY))).selectField("toldDate").orderBy("-toldDate")
    const dates = unique(Array.from(told.list()).map(row => toMillis(row.toldDate)))
    if (!dates.length) return null
    const daily = group === change && dates.length >= CHANGE_MAILS ? dates[CHANGE_MAILS - 1] + DAY : 0
    const until = Math.max(dates[0] + period, daily)
    return until > now ? until : null
}
// An attempt of a kind that waits is counted in its row. The row is held for it: one that is being told is not counted in.
function noteAttempt(userId, noticeKindEnumId, fields) {
    const waiting = untold(userId, noticeKindEnumId).forUpdate(true).list()[0]
    if (waiting) set(waiting, {...fields, eventCount: Number(waiting.eventCount || 1) + 1})
    else note(userId, noticeKindEnumId, fields)
}
const visitOf = visitId => (visitId ? one(VISIT, {visitId}) : null)
// From where: of the visit, or what the row of an attempt has when its visit was taken back.
function clientOf(row) {
    const visit = visitOf(row.visitId)
    return {visit, address: text(visit?.clientIpAddress || row.clientIpAddress), agent: text(visit?.initialUserAgent || row.clientUserAgent)}
}
const isKnown = client => !!client.address && !!client.agent
// Of one visit, or session where the server keeps no visits, or of one browser started again. What names no visit and no client is like nothing else: a program's key
// signs in so, and so does whoever tries a password from outside a browser.
function sameWay(a, b) {
    if (["visitId", "sessionKey"].some(name => text(a[name]) && text(a[name]) === text(b[name]))) return true
    const [one, other] = [clientOf(a), clientOf(b)]
    return isKnown(one) && isKnown(other) && one.address === other.address && one.agent === other.agent
}
// Whether a sign-in came after the right password of a notice, the same way. The history keeps one a minute of a visit, so
// one from the minute before counts too. Asked when the notice is due: the rows of a password and of the code that follows
// at once are written by two workers, in any order.
function isFinished(notice) {
    const from = toMillis(notice.eventDate)
    const signIns = find(HISTORY, {userId: notice.userId, successfulLogin: "Y"})
        .condition("madeForEnumId", "is-null", null)
        .condition("fromDate", ">=", time(from - MINUTE))
        .condition("fromDate", "<=", time(from + CODE_MILLIS))
        .orderBy("-fromDate")
        .limit(100)
    return Array.from(signIns.list()).some(row => sameWay(row, notice))
}
// note#SignIn, once an attempt's UserLoginHistory row is written.
function noteSignIn(p) {
    const {userId, visitId, sessionKey} = p
    if (!enabled()) return {noted: false}
    const from = {visitId, sessionKey, clientIpAddress: p.clientIpAddress, clientUserAgent: p.clientUserAgent}
    if (p.resultEnumId === "UlrCodeAsked") {
        if (untold(userId, "AnkNoCode").limit(WAITING_MOST).list().length < WAITING_MOST)
            note(userId, "AnkNoCode", {...from, dueDate: nowMillis() + CODE_MILLIS})
        return {noted: true}
    }
    if (p.resultEnumId === "UlrLocked") {
        const client = clientOf(from)
        if (p.signedInSession === "Y" || (client.visit && client.visit.userId === userId)) {
            noteAttempt(userId, "AnkLockedInside", from)
            return {noted: true}
        }
        // the wrong attempts came after a right password, or may have: that is what to tell, now
        const waited = Array.from(untold(userId, "AnkNoCode").forUpdate(true).list()).filter(
            row => (sameWay(row, from) || !isKnown(client) || !isKnown(clientOf(row))) && !isFinished(row)
        )
        for (const row of waited) set(row, {dueDate: nowMillis(), detail: "locked"})
        if (waited.length) later(userId)
        else noteAttempt(userId, "AnkLocked", from)
        return {noted: true}
    }
    if (p.successfulLogin !== "Y") return {noted: false}
    const failedCount = Number(p.failedBefore || 0)
    if (failedCount < atLeast("failures-before", 3, 1)) return {noted: false}
    // with one told lately this one waits, so a new device is still told on its own
    const waits = heldUntil(userId, "AnkAfterFailures") != null
    noteAttempt(userId, "AnkAfterFailures", {...from, failedCount})
    return {noted: !waits}
}

// Changes that nobody made: seed data, an import, another server's sync.
const LOADS = [
    "org.moqui.impl.EntitySyncServices.put#EntitySyncData",
    "org.moqui.impl.EntityServices.import#EntityDataSnapshot",
    "moqui.tools.DatabaseLoadServices.run#LoadWrap",
    "component://tools/screen/Tools/Data/Load.xml/load"
]
const isUnder = names => Array.from(ec.artifactExecution.getStack() || []).some(frame => names.includes(text(frame?.name)))
const isLoading = () => UserSecurityChecks.seedLoadRunning() || isUnder(LOADS)
// The recovery of a second factor tells its own (FactorRecovery.js).
const untoldHere = () => !enabled() || isLoading() || isUnder(["org.moqui.impl.FactorRecoveryServices.confirm#Enrolment"])
// A password that is not the first one and is older than a day.
const hasOldPassword = (account, at) =>
    !!account.currentPassword && account.requirePasswordChange !== "Y" && (toMillis(account.passwordSetDate) ?? 0) < at - DAY
// Whether a sign-in or a visit of the account, but that one, is from before a time.
function wasSignedIn(userId, millis, visitId) {
    const before = found => found.condition("fromDate", "<", time(millis)).limit(1).list().length > 0
    if (before(find(HISTORY, {userId, successfulLogin: "Y"}).condition("madeForEnumId", "is-null", null))) return true
    const visits = find(VISIT, {userId})
    return before(visitId ? visits.condition("visitId", "not-equals", visitId) : visits)
}
// Whether anybody had used the account before the change: until then it is its setting up (its creation, a hiring, a
// registration, the first sign-in through a provider). A row of its sign-ins says so; where none are kept, or no more, what
// it signs in with does. The visit and the sign-in the change is part of do not count.
function wasInUse({userId, eventDate, visitId, isSetUp}) {
    if (isSetUp || text(ec.factory.getConfValue("user-facade/login@history-store")) === "false") return true
    if (wasSignedIn(userId, eventDate, visitId)) return true
    // of a changed account the rule says it, by what the account was before
    if (isSetUp != null) return false
    const account = accountOf(userId)
    return !!account && (!!account.externalUserId || hasOldPassword(account, eventDate))
}
// What a rule found changed, handed over to be written after the commit: who made it when that was somebody else, and from
// where when it was not. Nothing is read or written here, in the transaction of the change: a statement that fails in it, or
// waits for a lock, would take the change along. What goes wrong is logged, and the change goes on.
// isAlways: also with the notices turned off.
function afterChange(userId, notices, {isAlways, ...more} = {}) {
    if (!notices.length || (!isAlways && untoldHere())) return
    const me = ec.user.userId
    const byUserId = me && me !== userId ? me : null
    ec.message.pushErrors()
    try {
        const change = {userId, eventDate: nowMillis(), byUserId, visitId: byUserId ? null : ec.user.visitId, notices, ...more}
        ec.service.sync().name(SERVICES + "note#Change").parameters({change}).disableAuthz().call()
        if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
    } catch (error) {
        ec.logger.error("A changed sign-in detail of user " + userId + " was not noted: " + String(error?.message || error).split("\n")[0])
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
// note#Change: right after the commit, before the caller goes on, so that a server that stops a moment later still has it.
function noteChange(change) {
    ec.artifactExecution.runAsSystem(() => ec.service.special().name(SERVICES + "write#Change").parameters({change}).runOnCommit())
    return {}
}
// write#Change. The caller waits for it, so a lock on the notices holds it up for WRITE_SECONDS at most; the log then has
// what the owner was not told.
function writeChange(changed) {
    try {
        ec.transaction.runRequireNew(WRITE_SECONDS, "The notice of a change was not written", () => writeNotices(changed))
    } catch (error) {
        const untoldOf = Array.from(changed.notices).map(({kind, detail}) => KINDS[kind].title + (detail ? " (" + detail + ")" : ""))
        const by = changed.byUserId ? " by user " + changed.byUserId : ""
        ec.logger.error("User " + changed.userId + " is not told of a change" + by + ", as its notice was not written: " + untoldOf.join("; ") + ": " + firstLine(error))
        ec.message.clearErrors()
    }
    return {}
}
function writeNotices(changed) {
    const {userId, eventDate, visitId, byUserId} = changed
    if (!wasInUse(changed)) return
    for (const {kind, clientId, once, ...said} of Array.from(changed.notices)) {
        const name = clientId ? one("moqui.agent.AgentMcpOAuthClient", {mcpOAuthClientId: clientId})?.clientName : said.label
        const label = kind === "AnkUsername" ? accountName(name) : kind === "AnkSignInCode" ? name : named(name)
        const fields = {eventDate, byUserId, visitId, ...said, label}
        // printed codes come and go several at once
        if (once && rows(NOTICE, {userId, noticeKindEnumId: kind, detail: said.detail}).some(row => toMillis(row.eventDate) > eventDate - MINUTE)) continue
        if (untold(userId, kind).limit(CHANGES_HELD).list().length < CHANGES_HELD) {
            note(userId, kind, fields)
            continue
        }
        const held = untold(userId, kind).forUpdate(true).list()
        const last = held[held.length - 1]
        if (!last) note(userId, kind, fields)
        // what was before the first of them stays
        else set(last, {byUserId, visitId, eventCount: Number(last.eventCount || 1) + 1, ...(kind === "AnkKeyAdded" ? {detail: said.detail, label} : {})})
    }
}
const given = (value, ...names) => names.some(name => value.isFieldGiven(name))
// After an update of a UserAccount, whichever service or screen made it.
function accountChanged(value, before) {
    const watched = ["passwordSetDate", "username", "emailAddress", "externalUserId", "externalAuthFlowId"]
    if (!before || !given(value, ...watched)) return
    const changed = name => given(value, name) && text(value.get(name)) !== text(before.get(name))
    const kinds = {
        // by its date, which a hash made again at a sign-in does not move; the first password is no new one
        AnkPassword: changed("passwordSetDate") && !!before.get("currentPassword"),
        AnkUsername: changed("username"),
        AnkEmail: changed("emailAddress") && text(value.get("emailAddress")).toLowerCase() !== text(before.get("emailAddress")).toLowerCase(),
        // a sign-in fills in the provider of an id that is linked already
        AnkProvider: changed("externalUserId") || (changed("externalAuthFlowId") && !!before.get("externalAuthFlowId"))
    }
    const fields = {
        AnkUsername: {label: text(before.get("username"))},
        AnkEmail: {priorAddress: text(before.get("emailAddress")) || null}
    }
    const found = Object.keys(kinds).filter(kind => kinds[kind])
    afterChange(before.get("userId"), found.map(kind => ({kind, ...fields[kind]})), {isSetUp: !!before.get("externalUserId") || hasOldPassword(before, nowMillis())})
}
// After the account's password was set with a sign-in code: who made that and when. It is what keeps such help from going
// unnoticed, so it is told whatever the settings of the others.
function codeUsed(userId, {issuedByUserId, fromDate}) {
    const maker = accountOf(issuedByUserId)
    const label = named(maker?.userFullName) || accountName(maker?.username)
    afterChange(userId, [{kind: "AnkSignInCode", label}], {
        isAlways: true, isSetUp: true, eventDate: toMillis(fromDate), byUserId: issuedByUserId, visitId: ec.user.visitId
    })
}
// After a second factor's row was made, changed or deleted. A code that was sent or used is no factor of its own.
function factorChanged(value, before, operation) {
    if (operation === "update" && !given(value, "thruDate", "needsValidation", "factorOption")) return
    const after = name => (operation === "update" && !given(value, name) ? before?.get(name) : value.get(name))
    const earlier = name => before?.get(name)
    if (after("fromFactorId") || after("userId") === "_NA_") return
    // it is asked for at a sign-in: a phone only once a code came back from it (user/factor.rs)
    const stands = field =>
        (toMillis(field("thruDate")) ?? Infinity) > nowMillis() && !(field("factorTypeEnumId") === "UafSms" && field("needsValidation") === "Y")
    const stood = operation === "delete" ? stands(after) : operation === "update" && stands(earlier)
    const standing = operation !== "delete" && stands(after)
    const replaced = stood && standing && given(value, "factorOption") && text(after("factorOption")) !== text(earlier("factorOption"))
    if (stood === standing && !replaced) return
    const detail = after("factorTypeEnumId")
    const once = detail === "UafSingleUse"
    // new printed codes end those before them, and are what is told
    if (once && !standing && isUnder(["org.moqui.impl.UserServices.create#SingleUseAuthcCodes"])) return
    afterChange(after("userId"), [{kind: standing ? "AnkFactorAdded" : "AnkFactorEnded", detail, once}])
}
// A key somebody made for the account that signs in without its password. The key of a device is told as the sign-in of a new
// device; one the server makes for itself, renews or gives for a session is nobody's new key (the rules leave those out).
const KEYS = {
    "moqui.security.UserAppPassword": row => (row.deviceLoginKey ? null : {detail: "appPassword:" + text(row.scope), label: row.name}),
    "moqui.security.UserSshKey": row => ({detail: "sshKey", label: row.description}),
    "moqui.security.UserLoginKey": row => ({detail: "loginKey:" + row.scope, label: row.description || row.deviceName}),
    "moqui.agent.AgentMcpOAuthGrant": row => ({detail: "mcp", clientId: row.mcpOAuthClientId})
}
function keyMade(value) {
    const made = KEYS[value.getEntityName()](value)
    if (made) afterChange(value.userId, [{kind: "AnkKeyAdded", ...made}])
}
// A name as somebody wrote it, in a mail of this server's: one line, short, and with nothing a reader could follow. What
// looks like an address goes, a dot is no dot any more, so that no mail program makes a link of a host's name, and of the
// other signs only a few stay. Cut between characters, not in one.
const named = value =>
    Array.from(
        text(value)
            .normalize("NFKC")
            .replace(/\S*(:\/|\/\/|www\.|@)\S*/gi, "\u2026")
            .replace(/(?<=\S)\.(?=\S)/g, "\u00b7")
            .replace(/[^\p{L}\p{M}\p{N}\-_'()\u2026\u00b7]+/gu, " ")
            .trim()
    )
        .slice(0, 40)
        .join("") || null
// Enough of an address for its owner to know it: the first letters, and what the domain ends with.
function masked(address) {
    const [, local, domain] = /^(.).*@(.).*$/u.exec(address) || []
    if (!local) return ""
    const end = /\.([a-z]{2,6})$/i.exec(address)
    return local + "•••@" + domain + "•••" + (end ? "." + end[1] : "")
}
const accountName = username => (isAddress(text(username)) ? masked(text(username)) : named(username)) || ""

// ===== telling =====
// What an address is to the account (AccountNoticeMail.addressKind):
//
// proven: the owner verified it, or proved it as a second factor. Nothing limits what is told to it.
// own: the account's, not changed in NEW_ADDRESS_DAYS.
// former: the one it had before all the changes of those days.
// new: one that anybody who may change the account can have chosen since.
//
// Only proven and own get the names the user gave (shown).
const PROVEN = "proven"
const hasNames = kind => kind === PROVEN || kind === "own"
// Who gets a mail: [{address, kind, isAlways}]. What an attempt or a reminder is about goes to the present address alone, a
// change to all: the proven ones, the present one, the one before the first change of this mail, which was told last, and
// for priorDays the first the account had and the last two it had for a day. isAlways: the address moved away from, which it
// had for a day, hears of that move whatever else it got.
function addressesOf(account, group, notices) {
    const {userId} = account
    const now = nowMillis()
    const since = days => now - days * DAY
    const present = text(account.emailAddress)
    const moves = rows(NOTICE, {userId, noticeKindEnumId: "AnkEmail"})
        .map(row => ({id: row.accountNoticeId, at: toMillis(row.eventDate), address: text(row.priorAddress)}))
        .sort((a, b) => a.at - b.at || (a.id < b.id ? -1 : 1))
    const recent = moves.filter(move => move.at > since(NEW_ADDRESS_DAYS))
    const before = toMillis(notices[0].eventDate) - 1
    const {proven} = contacts(userId, before, Math.min(since(priorDays()), before))
    const is = (one, other) => one.toLowerCase() === other.toLowerCase()
    const kindOf = address => {
        if (proven.some(one => is(one, address))) return PROVEN
        if (is(address, recent.length ? recent[0].address : present)) return recent.length ? "former" : "own"
        return "new"
    }
    const of = (addresses, always = []) =>
        distinct(addresses).map(address => ({address, kind: kindOf(address), isAlways: always.some(one => is(one, address))}))
    if (!group.everyAddress) return of([present])
    const stoodADay = move => {
        const at = moves.indexOf(move)
        return at > 0 ? move.at - moves[at - 1].at >= DAY : wasSignedIn(userId, move.at - DAY)
    }
    const told = moves.filter(move => notices.some(row => row.accountNoticeId === move.id))
    const left = told.filter(stoodADay).map(move => move.address)
    const kept = moves.filter(move => move.at > since(priorDays()))
    const stood = kept.slice(1).filter(stoodADay).slice(-2)
    return of([...left, ...[...told.slice(0, 1), ...kept.slice(0, 1), ...stood].map(move => move.address), ...proven, present], left)
}
// One mailbox by one hash, whatever its case and the tag after a plus, to count by.
const addressHash = address => ec.user.singleUseCodeHash("notice:" + address.toLowerCase().replace(/\+[^@]*(?=@)/, ""))
// Whether one more mail may go to an address: any to a proven one. The others have a most in a day: one the account was given
// lately over all accounts, so that many do not write to one stranger, and one more for the account; one the account has had
// (own, former) by what this account sent it, so that nobody uses up an owner's mails with other accounts. isSignIn: the
// mail of a new device's sign-in, which takes what the notices leave and leaves them all of theirs.
function hasRoom(userId, address, kind, isSignIn = false) {
    if (kind === PROVEN) return true
    // held until this transaction ends, so that what another account's worker sends at the same time is counted
    find("moqui.basic.email.EmailTemplate", {emailTemplateId: TEMPLATE}).useCache(false).forUpdate(true).one()
    const sent = (conditions, all) => {
        const found = find(MAIL, conditions).condition("mailDate", ">", time(nowMillis() - DAY)).condition("addressKind", "not-equals", PROVEN)
        return Number((all ? found : found.condition("toldWithId", "is-not-null", null)).count())
    }
    if (kind === "new" && !isSignIn && sent({userId, addressKind: "new"}) >= NEW_ADDRESS_MAILS) return false
    const by = kind === "new" ? {} : {userId}
    return sent({...by, addressHash: addressHash(address)}, isSignIn) < atLeast("address-mails-per-day", 8, 1)
}
const addMail = (userId, address, addressKind, fields) =>
    add(MAIL, {userId, emailAddress: address, addressHash: addressHash(address), addressKind, mailDate: nowMillis(), mailTries: 1, ...fields})
// The rows of a mail told now, one for each address. With nothing to send it with there is none, and no later try finds more.
function mailsOf(account, group, notices) {
    if (!canMail([TEMPLATE])) return []
    const {userId} = account
    const now = nowMillis()
    const mails = []
    for (const {address, kind, isAlways} of addressesOf(account, group, notices))
        if (isAlways || hasRoom(userId, address, kind)) mails.push(addMail(userId, address, kind, {toldWithId: notices[0].toldWithId, retryDate: now + RETRY_MILLIS}))
        else ec.logger.warn("User " + userId + " is told no more by mail today at an address that is not shown to be theirs (" + kind + ")")
    if (mails.length) for (const notice of notices) set(notice, {mailDate: now})
    return mails
}
// Whether the notice of a new device's sign-in may go out by mail, which its topic sends (IdentityNewDevice.js), and counts it.
function takesSignInMail(userId) {
    const account = accountOf(userId)
    if (!canMail(["ACCOUNT_SIGN_IN"])) return true
    const [to] = addressesOf(account, attempt, [{eventDate: nowMillis()}])
    if (!to || to.kind === PROVEN) return true
    if (!hasRoom(userId, to.address, to.kind, true)) return false
    addMail(userId, to.address, to.kind, {})
    return true
}
// What is due of the account, in a transaction that holds the account's row and those of its notices, so that two workers do
// not both decide it: {group, notices, first, mails} for each mail. A kind that was told within its period waits for the end
// of it. Each try is counted here, before it is made, so one that goes wrong in any way ends after MAIL_TRIES.
function claim(userId) {
    const now = nowMillis()
    const account = find("moqui.security.UserAccount", {userId}).useCache(false).forUpdate(true).one()
    const waiting = Array.from(
        find(NOTICE, {userId}).condition("toldDate", "is-null", null).condition("dueDate", "<=", time(now)).orderBy("eventDate,accountNoticeId").forUpdate(true).list()
    )
    const again = Array.from(find(MAIL, {userId}).condition("retryDate", "<=", time(now)).orderBy("accountNoticeMailId").forUpdate(true).list())
    const late = Array.from(find(NOTICE, {userId}).condition("mailDueDate", "<=", time(now)).orderBy("eventDate,accountNoticeId").forUpdate(true).list())
    if (closed(account)) {
        // nobody signs in to it any more
        for (const row of waiting) row.delete()
        for (const row of again) set(row, {retryDate: null})
        for (const row of late) set(row, {mailDueDate: null})
        return []
    }
    // a sign-in that got its code is nothing to tell
    const finished = waiting.filter(row => row.noticeKindEnumId === "AnkNoCode" && isFinished(row))
    for (const row of finished) row.delete()
    const open = waiting.filter(row => !finished.includes(row))
    const due = []
    for (const kind of unique(open.map(row => row.noticeKindEnumId))) {
        const of = open.filter(row => row.noticeKindEnumId === kind)
        const notices = KINDS[kind].group === attempt ? [together(of)] : of
        const until = heldUntil(userId, kind)
        if (until == null) due.push(...notices)
        else for (const row of notices) set(row, {dueDate: until})
    }
    const told = []
    for (const group of unique(due.map(groupOf))) {
        const notices = due.filter(row => groupOf(row) === group)
        const waits = notices.every(row => row.noticeKindEnumId === "AnkLocked") ? lockMailsWait(true) : ""
        for (const row of notices) set(row, {toldDate: now, toldWithId: notices[0].accountNoticeId, mailDueDate: waits === "later" ? now : null})
        // a reminder's mail is its topic's
        const mails = group === reminder || group.inApplication || waits ? [] : mailsOf(account, group, notices)
        told.push({group, notices, first: true, mails})
    }
    if (late.length && !lockMailsWait(false))
        for (const row of late) {
            set(row, {mailDueDate: null})
            told.push({group: attempt, notices: [row], first: false, mails: mailsOf(account, attempt, [row])})
        }
    for (const toldWithId of unique(again.map(row => row.toldWithId))) {
        const mails = again.filter(row => row.toldWithId === toldWithId)
        for (const row of mails) {
            const mailTries = Number(row.mailTries || 0) + 1
            set(row, {mailTries, retryDate: mailTries < MAIL_TRIES ? now + mailTries * RETRY_MILLIS : null})
        }
        const notices = rows(NOTICE, {userId, toldWithId})
        if (notices.length) told.push({group: groupOf(notices[0]), notices, first: false, mails})
    }
    return told
}
// The waiting attempts of a kind as one row: the first, with the count of all and what the last one says.
function together(attempts) {
    const [first, ...others] = attempts
    if (!others.length) return first
    const last = others[others.length - 1]
    set(first, {
        eventCount: attempts.reduce((sum, row) => sum + Number(row.eventCount || 1), 0),
        visitId: last.visitId,
        clientIpAddress: last.clientIpAddress,
        clientUserAgent: last.clientUserAgent,
        failedCount: last.failedCount,
        detail: attempts.some(row => row.detail === "locked") ? "locked" : null
    })
    for (const row of others) row.delete()
    return first
}
// Whoever guesses at many accounts locks each: past so many mails in an hour the notice is in the application, and its mail
// goes out as soon as the hour has room again, the longest waiting first; the relay is left to the other mails. "" when one
// more may go now, "later", or "never" with none allowed.
const lockMails = () => {
    const sent = find(NOTICE, {noticeKindEnumId: "AnkLocked"}).condition("mailDate", ">", time(nowMillis() - HOUR)).count()
    return {most: atLeast("lock-mails-per-hour", 500, 0), sent: Number(sent)}
}
const lateLocks = () => find(NOTICE, {noticeKindEnumId: "AnkLocked"}).condition("mailDueDate", "is-not-null", null)
function lockMailsWait(isNew) {
    const {most, sent} = lockMails()
    if (!most) return "never"
    // those that wait go before a new one
    if (sent + (isNew ? Number(lateLocks().count()) : 0) < most) return ""
    if (isNew) ec.logger.warn("Mails of locked accounts: the " + most + " an hour of user-facade/account-notices@lock-mails-per-hour are used; one more waits and is told in the application")
    return "later"
}

// The site and the pages of the account's user: a component's answer for the people of its own sites
// (user-facade/account-notices@site-service, Mantle's for PASS), else this server's own.
function siteOf(userId) {
    const service = conf("site-service")
    if (service) {
        ec.message.pushErrors()
        try {
            const out = ec.service.sync().throwOnError(true).name(service).parameters({userId}).disableAuthz().call()
            if (out?.accountUrl) return {siteName: text(out.siteName), accountUrl: text(out.accountUrl), resetUrl: text(out.resetUrl)}
        } catch (error) {
            ec.logger.error("The site of user " + userId + " could not be read (" + service + "): " + error.message)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
    const topic = one("moqui.security.user.NotificationTopic", {topic: SECURITY_TOPIC})
    return {siteName: "", accountUrl: text(topic?.linkTemplate), resetUrl: "/Login"}
}
// The browser and system and the network, never the user agent or the whole address (IdentityNewDevice.js).
function placeOf(notice) {
    const {visit, address, agent} = clientOf(notice)
    const {clientSummary} = ec.resource.script("component://framework/service/org/moqui/admin/Identity.js")
    const {network} = ec.resource.script("component://framework/service/org/moqui/admin/IdentityNewDevice.js")
    return {
        device: agent ? clientSummary(agent) : "",
        network: unique([network(address), visit?.clientIpCity, visit?.clientIpCountryGeoId]).join(", ")
    }
}
// One notice as the mail shows it: {title, says, lines: [{label, value}], advice}; the names the user gave only for some
// addresses (hasNames).
function shown(notice, account, withNames) {
    const kind = KINDS[notice.noticeKindEnumId]
    const [credential, scope] = text(notice.detail).split(":")
    const known = CREDENTIALS[credential === "loginKey" && scope !== "git" ? "programKey" : credential]
    const ends = groupOf(notice) !== reminder ? null : known?.ends ? known : OTHER_FACTOR
    const from = placeOf(notice)
    const count = Number(notice.eventCount || 1)
    const provider = notice.noticeKindEnumId === "AnkProvider"
    const code = notice.noticeKindEnumId === "AnkSignInCode"
    const flow = provider && account.externalAuthFlowId ? one("moqui.security.sso.AuthFlow", {authFlowId: account.externalAuthFlowId}) : null
    const lines = [
        [ends ? "" : code ? "Code made" : count > 1 ? "First" : "When", ec.l10n.format(new Date(toMillis(notice.eventDate)), "yyyy-MM-dd HH:mm z")],
        ["Times", count > 1 ? String(count) : ""],
        ["Wrong attempts before it", notice.failedCount ? String(notice.failedCount) : ""],
        ["What", known ? localize(known.name) + (scope ? " (" + scope + ")" : "") : ""],
        [notice.noticeKindEnumId === "AnkUsername" ? "Username before" : code ? "Code made by" : "Name", withNames ? text(notice.label) : ""],
        ["New address", notice.noticeKindEnumId === "AnkEmail" ? masked(text(account.emailAddress)) || localize("None") : ""],
        ["Provider", provider ? (account.externalUserId ? text(flow?.description) || localize("Another one") : localize("None")) : ""],
        ["Ends", ends ? dayText(notice.endDate) : ""],
        ["Device", from.device],
        ["Network", from.network],
        ["By", notice.byUserId && !code ? localize("Another user, such as an administrator") : ""]
    ]
    const says = [kind.says, notice.detail === "locked" ? "Wrong attempts followed, so the account was locked for a while." : null]
    return {
        title: localize(ends ? ends.ends : kind.title),
        says: says.filter(Boolean).map(localize).join(" "),
        lines: lines.filter(([label, value]) => label && value).map(([label, value]) => ({label: localize(label), value})),
        advice: localize(ends ? ends.ending : kind.advice || CHANGE_ADVICE)
    }
}
const firstLine = error => String(error?.message || error).split("\n")[0]
const failed = (userId, where, error) => ec.logger.error("A notice to user " + userId + " was not sent " + where + ": " + firstLine(error))
// What a mail or the application shows of notices told together.
function contentOf(account, group, notices, site, withNames) {
    const parts = notices.map(notice => {
        try {
            return shown(notice, account, withNames)
        } catch (error) {
            // that it happened is told, whatever a detail of it holds
            failed(account.userId, "with its details", error)
            return {title: localize(KINDS[notice.noticeKindEnumId].title || "Several things you sign in with end soon"), says: "", lines: [], advice: localize(CHANGE_ADVICE)}
        }
    })
    // the same advice for several is said once, after the last
    parts.forEach((part, index) => {
        if (parts[index + 1]?.advice === part.advice) part.advice = ""
    })
    const what = parts.length === 1 ? parts[0].title : localize(group === reminder ? "Several things you sign in with end soon" : "How you sign in to your account was changed")
    return {
        title: site.siteName ? site.siteName + ": " + what : what,
        parts,
        siteName: site.siteName,
        username: withNames ? accountName(account.username) : "",
        accountUrl: site.accountUrl,
        // with no password there is none to reset
        resetUrl: group !== reminder && account.currentPassword ? site.resetUrl : ""
    }
}
// One notification in the application, and one mail to each address, each on its own: what fails for one is logged and keeps
// no other from being told.
function tell(userId, {group, notices, first, mails}) {
    const account = accountOf(userId)
    ec.resource.script("component://framework/service/org/moqui/impl/AccountFields.js").readAs(account)
    const site = siteOf(userId)
    if (first)
        try {
            // a reminder's mail is its topic's, which the person may turn off; the others' are the ones below
            const withNames = group !== reminder || addressesOf(account, group, notices).every(({kind}) => hasNames(kind))
            const {title, ...content} = contentOf(account, group, notices, site, withNames)
            const message = ec.makeNotificationMessage().topic(group === reminder ? REMINDER_TOPIC : SECURITY_TOPIC).userIds([userId]).directOnly(true)
            if (site.siteName) message.link(site.accountUrl)
            message.message({noticeText: title, ...content}).send()
        } catch (error) {
            failed(userId, "in the application", error)
        }
    for (const mail of mails)
        try {
            sendMail(TEMPLATE, mail.emailAddress, contentOf(account, group, notices, site, hasNames(mail.addressKind)))
            ec.transaction.runRequireNew(null, "The mail of an account notice was not marked", () => set(one(MAIL, {accountNoticeMailId: mail.accountNoticeMailId}), {retryDate: null, mailedDate: nowMillis()}))
        } catch (error) {
            failed(userId, "by mail", error)
            if (Number(mail.mailTries) >= MAIL_TRIES) ec.logger.error("The mail of a notice to one address of user " + userId + " was given up after " + MAIL_TRIES + " tries")
        }
}
// send#AccountNotices: what is due of one account, as the server and in the account's own language.
function send(p) {
    const userId = text(p.userId)
    ec.artifactExecution.runAsSystem(() => {
        const told = ec.transaction.runRequireNew(null, "The notices of an account were not read", () => claim(userId))
        for (const one of told)
            try {
                tell(userId, one)
            } catch (error) {
                failed(userId, "", error)
            }
    })
    return {}
}
// each account on its own: one that fails is logged and keeps no other
function eachUser(userIds, what, body) {
    for (const userId of userIds)
        try {
            body(userId)
        } catch (error) {
            ec.message.clearErrors()
            ec.logger.error(what + " of user " + userId + " failed: " + String(error?.message || error).split("\n")[0])
        }
}
// run#AccountNotices, the job: what waited for its time, and the mails to try again.
function run() {
    const now = nowMillis()
    const {most, sent} = lockMails()
    const usersOf = (found, limit) => (limit > 0 ? Array.from(found.selectField("userId").limit(limit).list()).map(row => row.userId) : [])
    const userIds = unique([
        ...usersOf(find(NOTICE).condition("toldDate", "is-null", null).condition("dueDate", "<=", time(now)).orderBy("dueDate"), 2000),
        ...usersOf(find(MAIL).condition("retryDate", "<=", time(now)).orderBy("retryDate"), 2000),
        // as many as the hour has room for, the longest waiting first
        ...usersOf(lateLocks().orderBy("mailDueDate,accountNoticeId"), most - sent)
    ])
    eachUser(userIds, "The notices", userId => {
        ec.service.sync().throwOnError(true).name(SERVICES + "send#AccountNotices").parameters({userId}).disableAuthz().call()
    })
    return {}
}

// ===== what ends soon =====
// Each source answers what ends until a time: {userId, detail, label, subjectKey, from, end}. A sign-in by a device's key
// renews it, and an app password has no end.
const between = (entity, now, until) => find(entity).condition("thruDate", ">", time(now)).condition("thruDate", "<=", time(until))
const endings = {
    factors: (now, until) =>
        Array.from(between("moqui.security.UserAuthcFactor", now, until).condition("fromFactorId", "is-null", null).list()).map(row => ({
            userId: row.userId,
            detail: row.factorTypeEnumId,
            // the codes printed together end together, and are one thing to replace
            subjectKey: row.factorTypeEnumId === "UafSingleUse" ? "codes:" + toMillis(row.thruDate) : "factor:" + row.factorId,
            from: toMillis(row.fromDate),
            end: toMillis(row.thruDate)
        })),
    // an access token, and the keys for one service, which nothing renews: the program that has one is connected again
    tokens: (now, until) =>
        Array.from(between("moqui.security.UserLoginKey", now, until).condition("scope", "in", ["git", "gateway", "tasks", "terminal"]).list()).map(row => ({
            userId: row.userId,
            detail: row.scope === "git" && !row.deviceName ? "loginKey:git" : "programKey:" + row.scope,
            label: row.description || row.deviceName,
            subjectKey: "token:" + ec.user.singleUseCodeHash(row.loginKey),
            from: toMillis(row.fromDate),
            end: toMillis(row.thruDate)
        })),
    sshKeys: (now, until) =>
        Array.from(between("moqui.security.UserSshKey", now, until).list()).map(row => ({
            userId: row.userId,
            detail: "sshKey",
            label: row.description,
            subjectKey: "ssh:" + row.sshKeyId,
            from: toMillis(row.fromDate),
            end: toMillis(row.thruDate)
        })),
    passwords: (now, until) => {
        const life = Number(ec.factory.getConfValue("user-facade/password@change-weeks") || 0) * 7 * DAY
        if (!(life > 0)) return []
        const set = find("moqui.security.UserAccount")
            .condition("passwordSetDate", ">", time(now - life))
            .condition("passwordSetDate", "<=", time(until - life))
            .condition("currentPassword", "is-not-null", null)
            .selectField("userId,passwordSetDate")
        return Array.from(set.list()).map(row => {
            const from = toMillis(row.passwordSetDate)
            return {userId: row.userId, detail: "password", subjectKey: "password:" + from, from, end: from + life}
        })
    }
}
// An end date that passed closed an account with no change of it: the managers of its person's vaults are told now. What goes
// wrong is logged, and the reminders go on.
function tellVaultManagers() {
    ec.message.pushErrors()
    try {
        ec.service.sync().name("org.moqui.security.VaultServices.tell#VaultManagers").disableAuthz().call()
        if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
    } catch (error) {
        ec.logger.error("The vaults' managers were not told of closed accounts: " + firstLine(error))
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
// send#ExpiryReminders, the daily job: each credential once at each of the times, the nearest when several passed. One that
// was made for less than such a time is not reminded of at it.
function remind() {
    tellVaultManagers()
    const now = nowMillis()
    find(NOTICE).condition("toldDate", "<", time(now - KEEP_DAYS * DAY)).deleteAll()
    find(MAIL).condition("mailDate", "<", time(now - KEEP_DAYS * DAY)).deleteAll()
    const times = enabled() ? reminderDays() : []
    if (!times.length) return {}
    const byUser = new Map()
    for (const [name, source] of Object.entries(endings))
        try {
            for (const credential of source(now, now + times[times.length - 1] * DAY)) {
                const daysBefore = times.find(days => credential.end - now <= days * DAY)
                if (daysBefore == null || credential.end - (credential.from ?? 0) <= daysBefore * DAY) continue
                byUser.set(credential.userId, [...(byUser.get(credential.userId) || []), {...credential, daysBefore}])
            }
        } catch (error) {
            ec.logger.error("The " + name + " that end soon could not be read: " + String(error?.message || error).split("\n")[0])
        }
    eachUser(byUser.keys(), "The reminders", userId => {
        ec.transaction.runRequireNew(null, "The reminders of an account were not written", () => {
            const account = accountOf(userId)
            if (closed(account)) return
            const reminded = rows(NOTICE, {userId, noticeKindEnumId: "AnkEnding"}).map(row => row.subjectKey + "|" + row.daysBefore)
            const isTold = (key, daysBefore) => times.some(days => days <= daysBefore && reminded.includes(key + "|" + days))
            for (const {subjectKey, daysBefore, detail, label, end} of byUser.get(userId)) {
                if (isTold(subjectKey, daysBefore)) continue
                reminded.push(subjectKey + "|" + daysBefore)
                note(userId, "AnkEnding", {detail, label: named(label), subjectKey, daysBefore, endDate: end})
            }
        })
    })
    return {}
}

// What goes wrong in a rule is logged, and the change it is about goes on.
const logged = noting => (...changed) => {
    try {
        noting(...changed)
    } catch (error) {
        ec.logger.error("A changed sign-in detail was not noted: " + firstLine(error))
    }
}
const operations = {noteSignIn, noteChange, writeChange, send, run, remind}
;({
    // for the rules of Security.eecas.xml, in the transaction of the change
    accountChanged: logged(accountChanged),
    factorChanged: logged(factorChanged),
    keyMade: logged(keyMade),
    // codeUsed(userId, code): a sign-in code set the password (SignInCode.js)
    codeUsed: logged(codeUsed),
    // tellsByMail(): whether changes are told here by mail (UserServices send#AuthcCodeEmail tells of an added address otherwise)
    tellsByMail: () => enabled() && canMail([TEMPLATE]),
    enabled,
    // takesSignInMail(userId): whether a new device's sign-in may be told by mail, and counts it (IdentityNewDevice.js)
    takesSignInMail,
    // isLoading(): whether a load, an import or another server's sync writes here (the rule UserAccountTimeZone)
    isLoading,
    // siteOf(userId): the name and pages of the site the account's user is on (IdentityNewDevice.js)
    siteOf,
    execute: (operation, parameters) => {
        if (!Object.hasOwn(operations, operation)) throw new Error("Unknown account notice operation " + operation)
        return operations[operation](parameters || {})
    }
})
