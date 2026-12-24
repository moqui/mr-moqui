// What an account's owner is told about its sign-in (docs/security/Account-Notices.md; OWASP ASVS v5.0.0-6.3.5, 6.3.7, 6.4.5):
//
// - attempts: a lock after wrong attempts, a right password with no second factor after it, a sign-in after wrong attempts;
// - changes: a new password, username, email address or provider link, a second factor added or ended, a new key;
// - endings: printed codes, tokens, keys and passwords that end soon.
//
// Everything comes here, is one row of moqui.security.AccountNotice and goes out by one template (ACCOUNT_NOTICE). The rules
// of Security.eecas.xml write the row in the transaction of what happened (a sign-in attempt's: of its history row, which a
// worker writes after the answer), so what is rolled back is not told and no request waits for a mail. A worker sends after
// the commit, and the job run#AccountNotices what waits: a held notice, a mail that failed, one a stopped server left.
//
// One mail of a kind goes to an account in a period; what follows waits, is counted, and goes out together at its end. The
// rows are locked while that is decided, so it holds across the servers of a cluster.
//
// A row, a mail and a log line never hold a password, a code or a key.
const {find, one, rows, text, unique, toMillis, nowMillis, dayText} = ec.resource.script(
    "component://framework/service/org/moqui/ScriptLib.js"
)
const {accountOf, closed, canMail, contacts, distinct, sendMail} = ec.resource.script(
    "component://framework/service/org/moqui/impl/AccountMail.js"
)
const NOTICE = "moqui.security.AccountNotice"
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

// ===== what there is to tell =====
// A kind of a group: attempts are counted together and go to the account's address, changes are told one by one to every
// address shown to be the owner's, reminders go the way of any notification and can be turned off.
const attempt = {period: () => atLeast("attempt-hours", 24, 1) * HOUR}
const change = {period: () => atLeast("change-minutes", 15, 1) * MINUTE, everyAddress: true}
const reminder = {period: () => 0}
const CHANGE_ADVICE =
    "If this was not you, act now: set a new password, sign out your other sessions, and tell an administrator if you cannot sign in any more."
const KINDS = {
    AnkLocked: {
        group: attempt,
        title: "Your account was locked for a while after wrong sign-in attempts",
        advice: "If this was you, wait a few minutes and sign in again. If it was not, somebody is guessing: they did not get in, and you need not do anything."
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
// Writes that no caller's authorization decides: a rule runs as whoever made the change.
function unchecked(body) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return body()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function set(row, fields) {
    for (const [name, value] of Object.entries(fields)) row.set(name, value)
    row.update()
}
// after the commit, on a worker
const later = userId => ec.service.special().name(SERVICES + "send#AccountNotices").parameters({userId}).registerOnCommit()
function note(userId, noticeKindEnumId, fields) {
    const eventDate = nowMillis()
    const row = ec.entity.makeValue(NOTICE)
    row.setFields({userId, noticeKindEnumId, eventDate, dueDate: eventDate, eventCount: 1, ...fields}, true, null, null)
    row.setSequencedIdPrimary()
    row.create()
    later(userId)
}
const untold = (userId, noticeKindEnumId) =>
    find(NOTICE, {userId, noticeKindEnumId}).condition("toldDate", "is-null", null).orderBy("eventDate,accountNoticeId")
// When the last notice of a kind went to the account, if that is within the kind's period.
function toldLately(userId, noticeKindEnumId) {
    const last = toMillis(find(NOTICE, {userId, noticeKindEnumId}).orderBy("-toldDate").condition("toldDate", "is-not-null", null).limit(1).list()[0]?.toldDate)
    return last != null && last + KINDS[noticeKindEnumId].group.period() > nowMillis() ? last : null
}
// An attempt of a kind that waits is counted in its row. The row is held for it: one that is being told is not counted in.
function noteAttempt(userId, noticeKindEnumId, fields) {
    const waiting = untold(userId, noticeKindEnumId).forUpdate(true).list()[0]
    if (waiting) set(waiting, {...fields, eventCount: Number(waiting.eventCount || 1) + 1})
    else note(userId, noticeKindEnumId, fields)
}
const sameClient = (a, b) =>
    !!a && !!b && !!text(a.clientIpAddress) && a.clientIpAddress === b.clientIpAddress && text(a.initialUserAgent) === text(b.initialUserAgent)
const visitOf = visitId => (visitId ? one(VISIT, {visitId}) : null)
// Of one visit, or of one browser started again.
const sameWay = (visitId, otherId) => text(visitId) === text(otherId) || sameClient(visitOf(visitId), visitOf(otherId))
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
    return Array.from(signIns.list()).some(row => sameWay(row.visitId, notice.visitId))
}
// note#SignIn, once an attempt's UserLoginHistory row is written.
function noteSignIn(p) {
    const {userId, visitId} = p
    if (!enabled()) return {noted: false}
    if (p.resultEnumId === "UlrCodeAsked") {
        if (untold(userId, "AnkNoCode").limit(WAITING_MOST).list().length < WAITING_MOST)
            note(userId, "AnkNoCode", {visitId, dueDate: nowMillis() + CODE_MILLIS})
        return {noted: true}
    }
    if (p.resultEnumId === "UlrLocked") {
        // the wrong attempts were codes after a right password: that is what to tell, now
        const waited = Array.from(untold(userId, "AnkNoCode").forUpdate(true).list()).filter(row => sameWay(row.visitId, visitId) && !isFinished(row))
        for (const row of waited) set(row, {dueDate: nowMillis(), detail: "locked"})
        if (waited.length) later(userId)
        else noteAttempt(userId, "AnkLocked", {visitId})
        return {noted: true}
    }
    if (p.successfulLogin !== "Y") return {noted: false}
    const failedCount = Number(p.failedBefore || 0)
    if (failedCount < atLeast("failures-before", 3, 1)) return {noted: false}
    // with one told lately this one waits, so a new device is still told on its own
    const waits = toldLately(userId, "AnkAfterFailures") != null
    noteAttempt(userId, "AnkAfterFailures", {visitId, failedCount})
    return {noted: !waits}
}

// Changes that nobody made to a way of signing in: seed data, an import, another server's sync. The recovery of a second
// factor tells its own (FactorRecovery.js).
const UNTOLD_IN = [
    "org.moqui.impl.EntitySyncServices.put#EntitySyncData",
    "org.moqui.impl.EntityServices.import#EntityDataSnapshot",
    "moqui.tools.DatabaseLoadServices.run#LoadWrap",
    "component://tools/screen/Tools/Data/Load.xml/load",
    "org.moqui.impl.FactorRecoveryServices.confirm#Enrolment"
]
const untoldHere = () =>
    !enabled() ||
    UserSecurityChecks.seedLoadRunning() ||
    Array.from(ec.artifactExecution.getStack() || []).some(frame => UNTOLD_IN.includes(text(frame?.name)))
// Whether anybody has used the account: until then a change is its setting up (its creation, a hiring, a registration, the
// first sign-in through a provider). A row of its sign-ins says so; where none are kept, or no more, what it signs in with
// does: a password that is no first one and older than a day, or a provider.
function inUse(account) {
    const {userId} = account
    if (find(HISTORY, {userId, successfulLogin: "Y"}).condition("madeForEnumId", "is-null", null).limit(1).list().length) return true
    if (find(VISIT, {userId}).limit(1).list().length) return true
    if (text(ec.factory.getConfValue("user-facade/login@history-store")) === "false" || account.externalUserId) return true
    return !!account.currentPassword && account.requirePasswordChange !== "Y" && (toMillis(account.passwordSetDate) ?? 0) < nowMillis() - DAY
}
// A change in the transaction that makes it: who made it when that was somebody else, and from where when it was not.
function noteChange(userId, noticeKindEnumId, fields = {}) {
    const me = ec.user.userId
    const byUserId = me && me !== userId ? me : null
    note(userId, noticeKindEnumId, {byUserId, visitId: byUserId ? null : ec.user.visitId, ...fields})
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
    const found = Object.keys(kinds).filter(kind => kinds[kind])
    if (!found.length || untoldHere()) return
    unchecked(() => {
        if (!inUse(before)) return
        const fields = {
            AnkUsername: {label: named(before.get("username"))},
            AnkEmail: {priorAddress: text(before.get("emailAddress")) || null}
        }
        for (const kind of found) noteChange(before.get("userId"), kind, fields[kind])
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
    if ((stood === standing && !replaced) || untoldHere()) return
    const userId = after("userId")
    const detail = after("factorTypeEnumId")
    unchecked(() => {
        const account = accountOf(userId)
        if (!account || !inUse(account)) return
        const kind = standing ? "AnkFactorAdded" : "AnkFactorEnded"
        if (detail === "UafSingleUse") {
            // printed codes come several at once, and end those before them
            const lately = name => Array.from(untold(userId, name).list()).filter(row => row.detail === detail && toMillis(row.eventDate) > nowMillis() - MINUTE)
            if (lately(kind).length) return
            if (standing) for (const row of lately("AnkFactorEnded")) row.delete()
        }
        noteChange(userId, kind, {detail})
    })
}
// A key somebody made for the account that signs in without its password. The key of a device is told as the sign-in of a new
// device; one the server makes for itself, renews or gives for a session is nobody's new key (the rules leave those out).
const KEYS = {
    "moqui.security.UserAppPassword": row => (row.deviceLoginKey ? null : {detail: "appPassword:" + text(row.scope), label: row.name}),
    "moqui.security.UserSshKey": row => ({detail: "sshKey", label: row.description}),
    "moqui.security.UserLoginKey": row => ({detail: "loginKey:" + row.scope, label: row.description || row.deviceName}),
    "moqui.agent.AgentMcpOAuthGrant": row => ({
        detail: "mcp",
        label: one("moqui.agent.AgentMcpOAuthClient", {mcpOAuthClientId: row.mcpOAuthClientId})?.clientName
    })
}
// A name as somebody wrote it, in a mail of this server's: short, and with no address to follow.
const named = value => text(value).replace(/\S*(:\/\/|www\.)\S*/gi, "...").slice(0, 60) || null
function keyMade(value) {
    if (untoldHere()) return
    unchecked(() => {
        const made = KEYS[value.getEntityName()](value)
        const account = made && accountOf(value.userId)
        if (account && inUse(account)) noteChange(value.userId, "AnkKeyAdded", {...made, label: named(made.label)})
    })
}

// ===== telling =====
// What is due of the account, in a transaction that holds its waiting rows: {group, notices, first, mail} for each mail. A
// kind that was told within its period waits for the end of it.
function claim(userId) {
    const now = nowMillis()
    const waiting = Array.from(
        find(NOTICE, {userId}).condition("toldDate", "is-null", null).condition("dueDate", "<=", time(now)).orderBy("eventDate,accountNoticeId").forUpdate(true).list()
    )
    const again = Array.from(find(NOTICE, {userId}).condition("retryDate", "<=", time(now)).orderBy("eventDate,accountNoticeId").forUpdate(true).list())
    if (closed(accountOf(userId))) {
        // nobody signs in to it any more
        for (const row of waiting) row.delete()
        for (const row of again) set(row, {retryDate: null})
        return []
    }
    // a sign-in that got its code is nothing to tell
    const finished = waiting.filter(row => row.noticeKindEnumId === "AnkNoCode" && isFinished(row))
    for (const row of finished) row.delete()
    const open = waiting.filter(row => !finished.includes(row))
    const due = []
    for (const kind of unique(open.map(row => row.noticeKindEnumId))) {
        const of = open.filter(row => row.noticeKindEnumId === kind)
        const {group} = KINDS[kind]
        const notices = group === attempt ? [together(of)] : of
        const last = toldLately(userId, kind)
        if (last == null) due.push(...notices)
        else for (const row of notices) set(row, {dueDate: last + group.period()})
    }
    const mails = []
    for (const group of unique(due.map(groupOf))) {
        const notices = due.filter(row => groupOf(row) === group)
        const mail = group !== reminder && !lockMailsSpent(notices)
        for (const row of notices) set(row, {toldDate: now, mailTries: mail ? 1 : 0, retryDate: mail ? now + RETRY_MILLIS : null})
        mails.push({group, notices, first: true, mail})
    }
    // a mail that failed goes out as it was: those told together
    for (const toldDate of unique(again.map(row => toMillis(row.toldDate)))) {
        const told = again.filter(row => toMillis(row.toldDate) === toldDate)
        for (const group of unique(told.map(groupOf))) {
            const notices = told.filter(row => groupOf(row) === group)
            const tries = Number(notices[0].mailTries || 0) + 1
            for (const row of notices) set(row, {mailTries: tries, retryDate: now + tries * RETRY_MILLIS})
            mails.push({group, notices, first: false, mail: true})
        }
    }
    return mails
}
// The waiting attempts of a kind as one row: the first, with the count of all and what the last one says.
function together(attempts) {
    const [first, ...others] = attempts
    if (!others.length) return first
    const last = others[others.length - 1]
    set(first, {
        eventCount: attempts.reduce((sum, row) => sum + Number(row.eventCount || 1), 0),
        visitId: last.visitId,
        failedCount: last.failedCount,
        detail: attempts.some(row => row.detail === "locked") ? "locked" : null
    })
    for (const row of others) row.delete()
    return first
}
// Whoever guesses at many accounts locks each: past so many mails in an hour the notice is in the application alone, and the
// relay is left to the other mails.
function lockMailsSpent(notices) {
    if (!notices.every(row => row.noticeKindEnumId === "AnkLocked")) return false
    const most = atLeast("lock-mails-per-hour", 500, 0)
    const sent = Number(find(NOTICE, {noticeKindEnumId: "AnkLocked"}).condition("mailedDate", ">", time(nowMillis() - HOUR)).count())
    if (sent < most) return false
    ec.logger.warn("Mails of locked accounts: " + sent + " in an hour, the most user-facade/account-notices@lock-mails-per-hour allows; more are told in the application alone")
    return true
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
// The browser and system and the network of a visit, never its user agent or whole address (IdentityNewDevice.js).
function clientOf(visitId) {
    const visit = visitOf(visitId)
    if (!visit) return {}
    const {clientSummary} = ec.resource.script("component://framework/service/org/moqui/admin/Identity.js")
    const {network} = ec.resource.script("component://framework/service/org/moqui/admin/IdentityNewDevice.js")
    return {
        device: text(visit.initialUserAgent) ? clientSummary(visit.initialUserAgent) : "",
        network: unique([network(visit.clientIpAddress), visit.clientIpCity, visit.clientIpCountryGeoId]).join(", ")
    }
}
// Enough of an address for its owner to know it: the first letter and the domain.
const masked = address => address.replace(/^(.)[^@]*@/, "$1•••@")
// One notice as the mail shows it: {title, says, lines: [{label, value}], advice}.
function shown(notice, account) {
    const kind = KINDS[notice.noticeKindEnumId]
    const [credential, scope] = text(notice.detail).split(":")
    const known = CREDENTIALS[credential]
    const ends = groupOf(notice) !== reminder ? null : known?.ends ? known : OTHER_FACTOR
    const client = clientOf(notice.visitId)
    const count = Number(notice.eventCount || 1)
    const provider = notice.noticeKindEnumId === "AnkProvider"
    const flow = provider && account.externalAuthFlowId ? one("moqui.security.sso.AuthFlow", {authFlowId: account.externalAuthFlowId}) : null
    const lines = [
        [ends ? "" : count > 1 ? "First" : "When", ec.l10n.format(new Date(toMillis(notice.eventDate)), "yyyy-MM-dd HH:mm z")],
        ["Times", count > 1 ? String(count) : ""],
        ["Wrong attempts before it", notice.failedCount ? String(notice.failedCount) : ""],
        ["What", known ? localize(known.name) + (scope ? " (" + scope + ")" : "") : ""],
        [notice.noticeKindEnumId === "AnkUsername" ? "Username before" : "Name", text(notice.label)],
        ["New address", notice.noticeKindEnumId === "AnkEmail" ? masked(text(account.emailAddress)) || localize("None") : ""],
        ["Provider", provider ? (account.externalUserId ? text(flow?.description) || localize("Another one") : localize("None")) : ""],
        ["Ends", ends ? dayText(notice.endDate) : ""],
        ["Device", text(client.device)],
        ["Network", text(client.network)],
        ["By", notice.byUserId ? localize("Another user, such as an administrator") : ""]
    ]
    const says = [kind.says, notice.detail === "locked" ? "Several wrong codes were given, so the account was locked for a while." : null]
    return {
        title: localize(ends ? ends.ends : kind.title),
        says: says.filter(Boolean).map(localize).join(" "),
        lines: lines.filter(([label, value]) => label && value).map(([label, value]) => ({label: localize(label), value})),
        advice: localize(ends ? ends.ending : kind.advice || CHANGE_ADVICE)
    }
}
const failed = (userId, where, error) => ec.logger.error("A notice to user " + userId + " was not sent " + where + ": " + String(error?.message || error).split("\n")[0])
// One mail with all of its notices, and one notification in the application.
function tell(userId, {group, notices, first, mail}) {
    const account = accountOf(userId)
    if (account.locale) ec.user.setLocale(account.locale)
    if (account.timeZone) ec.user.setTimeZone(account.timeZone)
    const site = siteOf(userId)
    const parts = notices.map(notice => shown(notice, account))
    // the same advice for several is said once, after the last
    parts.forEach((part, index) => {
        if (parts[index + 1]?.advice === part.advice) part.advice = ""
    })
    const what = parts.length === 1 ? parts[0].title : localize(group === reminder ? "Several things you sign in with end soon" : "How you sign in to your account was changed")
    const title = site.siteName ? site.siteName + ": " + what : what
    // with no password there is none to reset
    const resetUrl = group !== reminder && account.currentPassword ? site.resetUrl : ""
    const shownParts = {parts, siteName: site.siteName, username: text(account.username), accountUrl: site.accountUrl, resetUrl}
    if (first)
        try {
            // a reminder's mail is its topic's, which the person may turn off; the others' is the one below
            const message = ec.makeNotificationMessage().topic(group === reminder ? REMINDER_TOPIC : SECURITY_TOPIC).userIds([userId]).directOnly(true)
            if (site.siteName) message.link(site.accountUrl)
            message.message({noticeText: title, ...shownParts}).send()
        } catch (error) {
            failed(userId, "in the application", error)
        }
    if (!mail) return
    const addresses = group.everyAddress
        ? // as they were before the change, and where the account moved to
          distinct([...notices.map(notice => text(notice.priorAddress)), ...contacts(userId, toMillis(notices[0].eventDate) - 1).addresses])
        : distinct([text(account.emailAddress)])
    let taken = 0
    if (addresses.length && canMail([TEMPLATE]))
        for (const address of addresses) {
            try {
                sendMail(TEMPLATE, address, {title, ...shownParts})
                taken++
            } catch (error) {
                failed(userId, "by mail", error)
            }
        }
    // with nowhere to send it or nothing to send it with the application's is the only one, and no later try finds more
    else return settle(notices, {retryDate: null})
    if (taken) settle(notices, {retryDate: null, mailedDate: nowMillis()})
    else if (Number(notices[0].mailTries) >= MAIL_TRIES) {
        settle(notices, {retryDate: null})
        ec.logger.error("The mail of a notice to user " + userId + " was given up after " + MAIL_TRIES + " tries")
    }
}
const settle = (notices, fields) =>
    ec.transaction.runRequireNew(null, "An account notice was not marked", () => {
        for (const {accountNoticeId} of notices) {
            const row = one(NOTICE, {accountNoticeId})
            if (row) set(row, fields)
        }
    })
// send#AccountNotices: what is due of one account, as the server and in the account's own language.
function send(p) {
    const userId = text(p.userId)
    ec.artifactExecution.runAsSystem(() => {
        const mails = ec.transaction.runRequireNew(null, "The notices of an account were not read", () => claim(userId))
        for (const mail of mails) tell(userId, mail)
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
    const due = [
        find(NOTICE).condition("toldDate", "is-null", null).condition("dueDate", "<=", time(now)).orderBy("dueDate"),
        find(NOTICE).condition("retryDate", "<=", time(now)).orderBy("retryDate")
    ]
    const userIds = unique(due.flatMap(found => Array.from(found.selectField("userId,dueDate,retryDate").limit(2000).list())).map(row => row.userId))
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
    tokens: (now, until) =>
        Array.from(between("moqui.security.UserLoginKey", now, until).condition("scope", "git").condition("deviceName", "is-null", null).list()).map(row => ({
            userId: row.userId,
            detail: "loginKey:git",
            label: row.description,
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
// send#ExpiryReminders, the daily job: each credential once at each of the times, the nearest when several passed. One that
// was made for less than such a time is not reminded of at it.
function remind() {
    const now = nowMillis()
    find(NOTICE).condition("toldDate", "<", time(now - KEEP_DAYS * DAY)).deleteAll()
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

// A notice that cannot be written is logged, and the change it is about goes on.
const logged = noting => (...changed) => {
    try {
        noting(...changed)
    } catch (error) {
        ec.logger.error("A changed sign-in detail was not noted: " + String(error?.message || error).split("\n")[0])
    }
}
const operations = {noteSignIn, send, run, remind}
;({
    // for the rules of Security.eecas.xml, in the transaction of the change
    accountChanged: logged(accountChanged),
    factorChanged: logged(factorChanged),
    keyMade: logged(keyMade),
    // enabled(): whether changes are told here (UserServices send#AuthcCodeEmail tells of an added address otherwise)
    enabled,
    // siteOf(userId): the name and pages of the site the account's user is on (IdentityNewDevice.js)
    siteOf,
    execute: (operation, parameters) => {
        if (!Object.hasOwn(operations, operation)) throw new Error("Unknown account notice operation " + operation)
        return operations[operation](parameters || {})
    }
})
