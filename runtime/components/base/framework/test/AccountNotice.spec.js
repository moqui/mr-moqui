// What an account's owner is told about its sign-in (docs/security/Account-Notices.md; org.moqui.impl.AccountNoticeServices,
// AccountNotice.js): which attempts, changes and endings are told and which are not, to which addresses, how often, and that
// a mail that fails holds nothing up. In-process proofs of OWASP ASVS v5.0.0-6.3.5, 6.3.7 and 6.4.5. That the server writes
// the history rows used here is crates/moqui-core/src/user/login_tests.rs's; the site of a customer is mr-pass's
// test/Account/AccountNotice.
// Run: ./moq test framework --spec AccountNotice
const N = "org.moqui.impl.AccountNoticeServices."
const USERS = "org.moqui.impl.UserServices."
const HISTORY = "moqui.security.UserLoginHistory"
const NOTICE = "moqui.security.AccountNotice"
const FACTOR = "moqui.security.UserAuthcFactor"
const ACCOUNT = "moqui.security.UserAccount"
const P = "ANOTSPEC_"
// ann: an account in use. new: one nobody signed in to yet. bare: in use, with no address.
const ANN = P + "ANN", NEW = P + "NEW", BARE = P + "BARE"
const PEOPLE = [ANN, NEW, BARE]
const RELAY = P + "RELAY", HOST = "anotspec.example.com"
const MINUTE = 60000, HOUR = 60 * MINUTE, DAY = 24 * HOUR
const AGENT = "Mozilla/5.0 (Windows NT 10.0) Chrome/130.0"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const address = userId => userId.toLowerCase().replace("_", ".") + "@example.com"
const make = (entityName, fields) => sys(() => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    if (entityName === HISTORY) row.setSequencedIdPrimary()
    row.createOrUpdate()
})
const list = (entityName, conditions) => sys(() => Array.from(ec.entity.find(entityName).condition(conditions).useCache(false).list()))
const update = (entityName, conditions, fields) => sys(() => {
    for (const row of Array.from(ec.entity.find(entityName).condition(conditions).list())) {
        row.setFields(fields, true, null, null)
        row.update()
    }
})
const remove = (entityName, conditions) => sys(() => ec.entity.find(entityName).condition(conditions).deleteAll())
function call(name, parameters) {
    let out = {}
    try {
        out = sys(() => ec.service.sync().name(name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        out = {thrown: String(err.message || err)}
    }
    const errors = [...ec.message.errors, out.thrown].filter(Boolean).join(" | ")
    ec.message.clearAll()
    return Object.assign({errors}, out)
}
const capture = ec.factory.getTool("MailCapture")
const settled = () => ec.factory.waitWorkerPoolEmpty(50)
// what was mailed since the last look, in the order of the addresses
const mailed = () => {
    settled()
    const found = Array.from(capture.getMessages()).map(mail => ({to: Array.from(mail.toList).join(","), subject: String(mail.subject), text: String(mail.bodyText || ""), html: String(mail.body || "")}))
    capture.clear()
    return found.sort((a, b) => a.to.localeCompare(b.to))
}
const subjects = mails => mails.map(mail => mail.subject)
const inApp = (userId, topic = "AccountSecurity") =>
    list("moqui.security.user.NotificationMessageByUser", {userId, topic}).map(row => ({title: String(row.titleText || ""), message: String(row.messageJson || "")}))
const visitId = n => P + "VISIT_" + n
const visit = (n, userId, agent = AGENT, clientIpAddress = "198.51.100." + n) =>
    make("moqui.server.Visit", {visitId: visitId(n), userId, fromDate: Date.now(), initialUserAgent: agent, clientIpAddress})
// the history row of an attempt, as the server writes it
function attempt(userId, n, fields) {
    call("create#" + HISTORY, {userId, fromDate: Date.now(), visitId: visitId(n), successfulLogin: "N", ...fields})
    settled()
}
const locked = (userId, n) => attempt(userId, n, {resultEnumId: "UlrLocked"})
const codeAsked = (userId, n) => attempt(userId, n, {resultEnumId: "UlrCodeAsked"})
// the notices and the sign-ins of the accounts as if so much time had passed, and the job that runs then
const DATES = ["eventDate", "dueDate", "toldDate", "retryDate", "mailedDate"]
function pass(millis) {
    sys(() => {
        for (const row of Array.from(ec.entity.find(NOTICE).condition("userId", "in", PEOPLE).list())) {
            for (const name of DATES) if (row[name]) row.set(name, ec.user.timestampMillis(row[name]) - millis)
            row.update()
        }
        for (const row of Array.from(ec.entity.find(HISTORY).condition("userId", "in", PEOPLE).list())) {
            row.set("fromDate", ec.user.timestampMillis(row.fromDate) - millis)
            row.update()
        }
    })
    call(N + "run#AccountNotices")
}
const setMail = fields => sys(() => {
    make("moqui.basic.email.EmailServer", {emailServerId: RELAY, smtpHost: "relay.example.com", disabled: "N", ...fields.server})
    const row = ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", "ACCOUNT_NOTICE").one()
    row.setFields({fromAddress: "accounts@example.com", emailServerId: RELAY, webHostName: HOST, ...fields.template}, true, null, null)
    row.update()
})
// each person as they start: no notices, one password of some weeks ago, no factors or keys
function clean() {
    ec.user.logoutUser()
    settled()
    sys(() => {
        const wasOff = ec.artifactExecution.disableEntityEca()
        for (const entity of [NOTICE, HISTORY, FACTOR, "moqui.security.UserAppPassword", "moqui.security.UserSshKey", "moqui.security.UserLoginKey",
            "moqui.security.user.NotificationTopicUser", "moqui.security.public.VerifiedAddress"])
            ec.entity.find(entity).condition("userId", "in", PEOPLE).deleteAll()
        const messages = Array.from(ec.entity.find("moqui.security.user.NotificationMessageUser").condition("userId", "in", PEOPLE).list()).map(row => row.notificationMessageId)
        ec.entity.find("moqui.security.user.NotificationMessageUser").condition("userId", "in", PEOPLE).deleteAll()
        if (messages.length) ec.entity.find("moqui.security.user.NotificationMessage").condition("notificationMessageId", "in", messages).deleteAll()
        ec.entity.find("moqui.server.Visit").condition("visitId", "like", P + "%").deleteAll()
        try {
            for (const userId of PEOPLE)
                make(ACCOUNT, {userId, username: address(userId).split("@")[0], userFullName: "Notice " + userId.slice(P.length), emailAddress: userId === BARE ? null : address(userId),
                    currentPassword: "not-a-hash", passwordSetDate: Date.now() - (userId === NEW ? 0 : 20 * DAY), requirePasswordChange: "N", externalUserId: null,
                    externalAuthFlowId: null, disabled: "N", disabledDateTime: null, terminateDate: null, locale: null, timeZone: "UTC"})
            // ann and bare signed in before, from a browser of theirs
            for (const [n, userId] of [[1, ANN], [2, BARE], [3, ANN]]) {
                visit(n, userId)
                make(HISTORY, {userId, fromDate: Date.now() - DAY, visitId: visitId(n), successfulLogin: "Y"})
            }
        } finally {
            if (!wasOff) ec.artifactExecution.enableEntityEca()
        }
    })
    settled()
    capture.clear()
}
// ann, who gave the password a moment ago, as making codes and keys asks
const PASSWORD = "Harbor-violet-8!"
function signedInNow() {
    const wasOff = ec.artifactExecution.disableEntityEca()
    update(ACCOUNT, {userId: ANN}, {currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2", passwordSalt: "", passwordBase64: "N"})
    if (!wasOff) ec.artifactExecution.enableEntityEca()
    ec.user.internalLoginUser("anotspec.ann")
    call("org.moqui.sso.RecentAuthServices.reauthenticate#User", {password: PASSWORD})
}

spec({
    setupSpec() {
        // the least cost of a hash
        setConf("user-facade/password@argon2-memory-kib", "19456")
        setConf("user-facade/password@argon2-passes", "2")
        // no site of a customer here (mr-pass's spec has one)
        setConf("user-facade/account-notices@site-service", "")
        ec.user.internalLoginUser("john.doe")
        capture.enable()
        setMail({})
    },
    cleanupSpec() {
        ec.message.clearErrors()
        clean()
        capture.reset()
        setMail({template: {fromAddress: "", emailServerId: "SYSTEM", webHostName: ""}})
        remove("moqui.basic.email.EmailMessage", {fromUserId: ANN})
        for (const userId of PEOPLE) for (const entity of [HISTORY, "moqui.server.Visit", ACCOUNT]) remove(entity, {userId})
        ec.user.internalLoginUser("john.doe")
    }
})

feature("a lock is told once at first, and the ones after it together a day later", {
    when() {
        clean()
        visit(20, ANN)
        for (let n = 0; n < 5; n++) locked(ANN, 20)
        const first = mailed()
        const app = inApp(ANN)
        pass(HOUR)
        const soon = mailed()
        pass(24 * HOUR)
        const later = mailed()
        pass(24 * HOUR)
        return {first, app, soon, later, after: mailed(), rows: list(NOTICE, {userId: ANN})}
    },
    then({first, app, soon, later, after, rows}) {
        first.map(mail => mail.to) == [address(ANN)]
        first[0].subject == "Your account was locked for a while after wrong sign-in attempts"
        first[0].text.includes("Device: Chrome on Windows")
        first[0].text.includes("Network: 198.51.100.x")
        !(first[0].text + first[0].html).includes("198.51.100.20")
        !(first[0].text + first[0].html).includes("Mozilla")
        first[0].text.includes("https://" + HOST + "/Login")
        app.length == 1
        app[0].title == first[0].subject
        soon == []
        later.length == 1
        later[0].text.includes("Times: 4")
        after == []
        rows.length == 2
    }
})

feature("a right password without its code is told when no code follows, at once when wrong codes locked the account, and not when the sign-in was finished", {
    when() {
        clean()
        for (const n of [21, 22, 23, 24]) visit(n, ANN)
        codeAsked(ANN, 21)
        const waits = mailed()
        attempt(ANN, 21, {successfulLogin: "Y"})
        pass(11 * MINUTE)
        const finished = mailed()
        // another tab of the same browser finishes it too
        visit(25, ANN, AGENT, "198.51.100.22")
        codeAsked(ANN, 22)
        attempt(ANN, 25, {successfulLogin: "Y"})
        pass(11 * MINUTE)
        const sameBrowser = mailed()
        // the two rows of one sign-in come in any order
        visit(26, ANN, AGENT, "192.0.2.26")
        attempt(ANN, 26, {successfulLogin: "Y"})
        codeAsked(ANN, 26)
        pass(11 * MINUTE)
        const anyOrder = mailed()
        codeAsked(ANN, 23)
        // the owner's own sign-in from elsewhere ends nobody else's wait
        attempt(ANN, 1, {successfulLogin: "Y"})
        pass(9 * MINUTE)
        const early = mailed()
        pass(2 * MINUTE)
        const told = mailed()
        clean()
        visit(24, ANN)
        codeAsked(ANN, 24)
        locked(ANN, 24)
        const lockedNow = mailed()
        // whoever has the password asks again and again
        for (let n = 0; n < 22; n++) codeAsked(ANN, 24)
        return {waits, finished, sameBrowser, anyOrder, early, told, lockedNow, waiting: list(NOTICE, {userId: ANN}).filter(row => !row.toldDate).length}
    },
    then({waits, finished, sameBrowser, anyOrder, early, told, lockedNow, waiting}) {
        waits == []
        finished == []
        sameBrowser == []
        anyOrder == []
        early == []
        subjects(told) == ["Your password was used, but the sign-in was not finished"]
        told[0].text.includes("somebody knows your password")
        !told[0].text.includes("locked")
        subjects(lockedNow) == subjects(told)
        lockedNow[0].text.includes("so the account was locked for a while")
        waiting == 20
    }
})

feature("a sign-in after three wrong attempts is told, in place of a new device's notice; after two it is not", {
    when() {
        clean()
        visit(30, ANN, "Mozilla/5.0 (X11; Linux) Firefox/140.0", "203.0.113.30")
        attempt(ANN, 1, {successfulLogin: "Y", failedBefore: 2})
        const two = mailed()
        attempt(ANN, 30, {successfulLogin: "Y", failedBefore: 3})
        const three = mailed()
        const device = inApp(ANN, "AccountSignIn").length
        // one told lately leaves a new device its own notice
        visit(32, ANN, "Mozilla/5.0 (iPhone) Safari/600", "192.0.2.4")
        attempt(ANN, 32, {successfulLogin: "Y", failedBefore: 7})
        return {two, three, device, again: mailed().filter(mail => mail.subject.includes("wrong attempts")), deviceAfter: inApp(ANN, "AccountSignIn").length}
    },
    then({two, three, device, again, deviceAfter}) {
        two == []
        subjects(three) == ["Your account was signed in to after several wrong attempts"]
        three[0].text.includes("Wrong attempts before it: 3")
        device == 0
        again == []
        deviceAfter == 1
    }
})

feature("a new password, username and address are told, the address to the one before it and the new one, whoever changed them", {
    when() {
        clean()
        make("moqui.security.public.VerifiedAddress", {userId: ANN, emailAddress: "ann.other@example.net", verifiedDate: Date.now()})
        // by nobody signed in, as with a mailed code
        const set = call(USERS + "update#PasswordInternal", {userId: ANN, newPassword: "Harbor-violet-9!", newPasswordVerify: "Harbor-violet-9!", requirePasswordChange: "N"})
        const password = mailed()
        ec.user.internalLoginUser("john.doe")
        sys(() => ec.transaction.runRequireNew(null, "spec", () => update(ACCOUNT, {userId: ANN}, {username: "anotspec.other", emailAddress: "mallory@example.org"})))
        const both = mailed()
        return {set, password, both, app: inApp(ANN)}
    },
    then({set, password, both, app}) {
        set.errors == ""
        password.map(mail => mail.to) == ["ann.other@example.net", address(ANN)]
        password[0].subject == "The password of your account was changed"
        !password.some(mail => (mail.text + mail.html).includes("Harbor"))
        password[0].text.includes("https://" + HOST + "/Login")
        both.map(mail => mail.to) == ["ann.other@example.net", address(ANN), "mallory@example.org"]
        both[0].subject == "How you sign in to your account was changed"
        both[0].text.includes("The username of your account was changed")
        both[0].text.split("If this was not you").length == 2
        both[0].text.includes("Username before: anotspec.ann")
        both[0].text.includes("New address: m•••@example.org")
        both[0].text.includes("By: Another user, such as an administrator")
        !both[0].text.includes("Device:")
        app.length == 2
    }
})

feature("nobody is told of a change that did not happen, a hash made again, an account being set up, one that is closed, or what a sync puts", {
    when() {
        clean()
        const quiet = {}
        const change = (name, userId, fields) => {
            update(ACCOUNT, {userId}, fields)
            quiet[name] = {mails: mailed().length, app: inApp(userId).length}
        }
        try {
            sys(() => ec.transaction.runRequireNew(null, "spec", () => {
                update(ACCOUNT, {userId: ANN}, {username: "anotspec.undone"})
                throw new Error("undone")
            }))
        } catch (error) {
            quiet.undone = {mails: mailed().length, app: inApp(ANN).length}
        }
        change("hash", ANN, {currentPassword: "another-hash", passwordHashType: "argon2"})
        change("same", ANN, {username: "anotspec.ann", emailAddress: address(ANN).toUpperCase()})
        change("setUp", NEW, {passwordSetDate: Date.now() + 5000, currentPassword: "first-own", emailAddress: "new.mail@example.com", externalUserId: "new-1"})
        change("closed", ANN, {disabled: "Y", disabledDateTime: null, username: "anotspec.gone"})
        const left = list(NOTICE, {userId: ANN}).length
        clean()
        update(ACCOUNT, {userId: ANN}, {disabled: "Y", disabledDateTime: Date.now(), username: "anotspec.back"})
        const whileLocked = mailed().length
        clean()
        // what another server's sync puts, with the account's identity fields
        const entityData = '<entity-facade-xml type="seed"><moqui.security.UserAccount userId="' + ANN + '" username="anotspec.synced"/></entity-facade-xml>'
        const put = withConf("entity-facade@sync-account-identity", "true", () => call("org.moqui.impl.EntitySyncServices.put#EntitySyncData", {entityData}))
        const load = {errors: put.errors, mails: mailed().length, username: list(ACCOUNT, {userId: ANN})[0].username}
        return {quiet, left, whileLocked, load}
    },
    then({quiet, left, whileLocked, load}) {
        Object.keys(quiet).sort() == ["closed", "hash", "same", "setUp", "undone"]
        Object.values(quiet).every(found => found.mails === 0 && found.app === 0)
        left == 0
        whileLocked == 1
        load.errors == ""
        load.username == "anotspec.synced"
        load.mails == 0
    }
})

feature("a second factor is told when it is added and when it ends, printed codes once, and a sent or used code never", {
    when() {
        clean()
        const factor = (id, type, fields) => make(FACTOR, {factorId: P + id, userId: ANN, factorTypeEnumId: type, fromDate: Date.now(), needsValidation: "N", ...fields})
        const out = {}
        signedInNow()
        out.codesMade = call(USERS + "create#SingleUseAuthcCodes", {userId: ANN})
        out.codes = mailed()
        pass(16 * MINUTE)
        out.madeAgain = call(USERS + "create#SingleUseAuthcCodes", {userId: ANN})
        out.codesAgain = mailed()
        pass(16 * MINUTE)
        factor("APP", "UafTotp", {factorOption: ec.user.totpSecret(), needsValidation: "Y"})
        out.app = mailed()
        // the first code from it, a code taken, a code that was sent
        update(FACTOR, {factorId: P + "APP"}, {needsValidation: "N"})
        update(FACTOR, {factorId: P + "APP"}, {lastTotpStep: 12})
        factor("SENT", "UafSingleUse", {factorOption: "1", fromFactorId: P + "APP", thruDate: Date.now() + 600000})
        out.use = mailed()
        pass(16 * MINUTE)
        // a phone counts once a code came back from it
        factor("PHONE", "UafSms", {factorOption: "+15555550100", needsValidation: "Y"})
        out.phoneWaits = mailed()
        update(FACTOR, {factorId: P + "PHONE"}, {needsValidation: "N"})
        out.phone = mailed()
        pass(16 * MINUTE)
        update(FACTOR, {factorId: P + "APP"}, {thruDate: Date.now() - 1})
        out.ended = mailed()
        pass(16 * MINUTE)
        // an address just added is told once, not again with its first code; a later code to it is told to the account's own
        const relay = fields => update("moqui.basic.email.EmailTemplate", {emailTemplateId: "ADDED_EMAIL_AUTHC_FACTOR"}, fields)
        relay({fromAddress: "accounts@example.com", emailServerId: RELAY})
        try {
            factor("MAIL", "UafEmail", {factorOption: "elsewhere@example.com", needsValidation: "Y"})
            out.address = mailed()
            out.firstCode = call(USERS + "send#AuthcCodeEmail", {factorId: P + "MAIL"})
            out.withCode = mailed()
            update(FACTOR, {factorId: P + "MAIL"}, {needsValidation: "N"})
            call(USERS + "send#AuthcCodeEmail", {factorId: P + "MAIL"})
            out.withLaterCode = mailed()
        } finally {
            relay({fromAddress: "", emailServerId: "SYSTEM"})
        }
        return out
    },
    then(out) {
        subjects(out.app) == ["A second factor was added to your account"]
        out.app[0].text.includes("What: Authenticator app")
        out.use == []
        out.phoneWaits == []
        out.phone[0].text.includes("What: Codes by text message")
        !out.phone[0].text.includes("5550100")
        out.codesMade.errors == ""
        subjects(out.codes) == ["A second factor was added to your account"]
        out.codes[0].text.includes("What: Codes to print")
        out.madeAgain.errors == ""
        subjects(out.codesAgain) == ["A second factor was added to your account"]
        subjects(out.ended) == ["A second factor of your account was ended"]
        out.address.filter(mail => mail.to === address(ANN)).length == 1
        out.firstCode.errors == ""
        out.withCode.filter(mail => mail.to === address(ANN)) == []
        out.withLaterCode.filter(mail => mail.to === address(ANN)).length == 1
    }
})

feature("a new app password, SSH key, access token or key of one service is told, and a device's or a session's own key is not", {
    when() {
        clean()
        const out = {}
        const key = (scope, fields) => make("moqui.security.UserLoginKey", {loginKey: P + scope + (fields?.deviceName || ""), userId: ANN, fromDate: Date.now(), thruDate: Date.now() + DAY, scope, ...fields})
        make("moqui.security.UserAppPassword", {appPasswordId: P + "PHONE", userId: ANN, name: "contacts", passwordHash: P + "1", scope: "carddav", deviceLoginKey: "y"})
        key("account", {deviceName: "Phone"})
        key("mcp")
        key("presenter")
        out.quiet = mailed()
        make("moqui.security.UserAppPassword", {appPasswordId: P + "DAV", userId: ANN, name: "Laptop, see https://evil.example.org/x now", passwordHash: P + "2", scope: "dav"})
        out.password = mailed()
        pass(16 * MINUTE)
        key("git", {description: "CI"})
        out.token = mailed()
        make("moqui.security.UserSshKey", {sshKeyId: P + "KEY", userId: ANN, publicKey: "ssh-ed25519 AAAA", description: "desk"})
        out.held = mailed()
        pass(16 * MINUTE)
        out.key = mailed()
        return out
    },
    then(out) {
        out.quiet == []
        subjects(out.password) == ["A new key to your account was made"]
        out.password[0].text.includes("What: App password (dav)")
        out.password[0].text.includes("Name: Laptop, see ... now")
        out.token[0].text.includes("What: Access token (git)")
        out.token[0].text.includes("Name: CI")
        !out.token[0].text.includes(P)
        // a second one within the quarter of an hour waits for its end
        out.held == []
        out.key[0].text.includes("What: SSH key")
    }
})

feature("no preference turns the notice of a change off, and one turns the mail of a reminder off", {
    when() {
        clean()
        for (const topic of ["AccountSecurity", "AccountReminder"])
            make("moqui.security.user.NotificationTopicUser", {topic, userId: ANN, receiveNotifications: "Y", emailNotifications: "N"})
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.pref"})
        const change = mailed()
        make(FACTOR, {factorId: P + "CODE1", userId: ANN, factorTypeEnumId: "UafSingleUse", factorOption: "1", fromDate: Date.now() - 340 * DAY, thruDate: Date.now() + 6.5 * DAY})
        pass(16 * MINUTE)
        mailed()
        call(N + "send#ExpiryReminders")
        return {change, reminder: mailed(), app: inApp(ANN, "AccountReminder")}
    },
    then({change, reminder, app}) {
        change.length == 1
        reminder == []
        app.length == 1
    }
})

feature("a person is reminded of codes, tokens and a password that end soon, once at each of the times", {
    when() {
        clean()
        setConf("user-facade/password@change-weeks", "10")
        const wasOff = ec.artifactExecution.disableEntityEca()
        const now = Date.now()
        for (const n of [1, 2, 3])
            make(FACTOR, {factorId: P + "PRINT" + n, userId: ANN, factorTypeEnumId: "UafSingleUse", factorOption: String(n), fromDate: now - 339 * DAY, thruDate: now + 25.5 * DAY})
        const token = (name, days, life) =>
            make("moqui.security.UserLoginKey", {loginKey: P + name, userId: ANN, scope: "git", description: name, fromDate: now + (days - life) * DAY, thruDate: now + days * DAY})
        token("yearly", 6.5, 365)
        // a week's token is not reminded of at a month or a week, and one with half a year is far off
        token("weekly", 3.5, 7)
        token("halfyear", 170, 180)
        update(ACCOUNT, {userId: ANN}, {passwordSetDate: now - 69.5 * DAY})
        if (!wasOff) ec.artifactExecution.enableEntityEca()
        const remind = () => {
            call(N + "send#ExpiryReminders")
            return mailed()
        }
        const first = remind()
        const again = remind()
        // the token comes within a day
        update("moqui.security.UserLoginKey", {loginKey: P + "yearly"}, {thruDate: now + 0.5 * DAY})
        const day = remind()
        setConf("user-facade/account-notices@reminder-days", "")
        remove(NOTICE, {userId: ANN})
        const never = remind()
        setConf("user-facade/account-notices@reminder-days", null)
        setConf("user-facade/password@change-weeks", null)
        return {first, again, day, never}
    },
    then({first, again, day, never}) {
        first.map(mail => mail.to) == [address(ANN)]
        first[0].subject == "Several things you sign in with end soon"
        first[0].text.includes("Your printed codes end soon")
        first[0].text.includes("What: Codes to print")
        first[0].text.includes("Make new codes in the settings of your account and print them.")
        first[0].text.includes("Name: yearly")
        first[0].text.includes("What: Password")
        !first[0].text.includes("weekly")
        !first[0].text.includes("halfyear")
        again == []
        day.length == 1
        day[0].text.includes("Name: yearly")
        !day[0].text.includes("Codes to print")
        never == []
    }
})

feature("a relay that is down fails no change and is tried three times; without mail or an address the notice is in the application alone", {
    when() {
        clean()
        const rows = userId => list(NOTICE, {userId}).map(row => ({tries: Number(row.mailTries || 0), waits: !!row.retryDate, mailed: !!row.mailedDate, told: !!row.toldDate}))
        capture.disable()
        // nothing listens there
        setMail({server: {smtpHost: "127.0.0.1", smtpPort: "1"}})
        const out = {tries: []}
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.down"})
        settled()
        out.stands = list(ACCOUNT, {userId: ANN})[0].username
        out.tries.push(rows(ANN)[0])
        for (let n = 0; n < 3; n++) {
            pass(31 * MINUTE)
            settled()
            out.tries.push(rows(ANN)[0])
        }
        out.app = inApp(ANN).length
        ec.message.clearAll()
        capture.enable()
        clean()
        // a relay that is back takes the mail at the next try
        capture.disable()
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.back"})
        settled()
        ec.message.clearAll()
        capture.enable()
        pass(11 * MINUTE)
        out.back = mailed().length
        setMail({template: {fromAddress: ""}})
        clean()
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.nomail"})
        settled()
        out.noMail = {row: rows(ANN)[0], app: inApp(ANN).length}
        setMail({})
        update(ACCOUNT, {userId: BARE}, {username: "anotspec.noaddress"})
        out.noAddress = {mails: mailed().length, app: inApp(BARE).length, row: rows(BARE)[0]}
        return out
    },
    then(out) {
        out.stands == "anotspec.down"
        out.tries.map(row => row.tries) == [1, 2, 3, 3]
        out.tries.map(row => row.waits) == [true, true, false, false]
        out.tries.every(row => row.told && !row.mailed)
        out.app == 1
        out.back == 1
        out.noMail.app == 1
        out.noMail.row.waits == false
        out.noAddress.mails == 0
        out.noAddress.app == 1
        out.noAddress.row.waits == false
    }
})

feature("past the most mails of locks in an hour a lock is told in the application alone, and with the notices off nothing is written", {
    when() {
        clean()
        visit(40, ANN)
        visit(41, NEW)
        const most = withConf("user-facade/account-notices@lock-mails-per-hour", "1", () => {
            locked(ANN, 40)
            const one = mailed().length
            locked(NEW, 41)
            return {one, two: mailed().length, app: inApp(NEW).length}
        })
        clean()
        const off = withConf("user-facade/account-notices@enabled", "false", () => {
            visit(40, ANN)
            locked(ANN, 40)
            update(ACCOUNT, {userId: ANN}, {username: "anotspec.off"})
            return {mails: mailed().length, rows: list(NOTICE, {userId: ANN}).length}
        })
        return {most, off}
    },
    then({most, off}) {
        most == {one: 1, two: 0, app: 1}
        off == {mails: 0, rows: 0}
    }
})

feature("a signed-in user can ask for no notice, and a new server has the template, topics and jobs", {
    when() {
        clean()
        ec.user.internalLoginUser("anotspec.ann")
        const refused = ["note#SignIn", "send#AccountNotices"].map(name => !!ec.service.getServiceDefinition(N + name) && ec.service.isPermitted?.(N + name, null))
        const template = list("moqui.basic.email.EmailTemplate", {emailTemplateId: "ACCOUNT_NOTICE"})[0]
        const topics = ["AccountSecurity", "AccountReminder"].map(topic => list("moqui.security.user.NotificationTopic", {topic})[0])
        const jobs = ["account_notices", "account_expiry_reminders"].map(jobName => list("moqui.service.job.ServiceJob", {jobName})[0])
        return {refused, template, topics, jobs, relay: ec.resource.script("component://framework/service/org/moqui/mail/RelayRules.js").signInRelay?.(RELAY)}
    },
    then({refused, template, topics, jobs, relay}) {
        template.bodyScreenLocation == "classpath://screen/AccountNoticeEmail.xml"
        topics.map(row => row.isPrivate) == ["Y", "Y"]
        // its mails are the notice's own
        topics[0].emailTemplateId == null
        topics[1].emailTemplateId == "ACCOUNT_NOTICE"
        jobs.map(row => row.paused) == ["N", "N"]
        relay == true
    }
})
