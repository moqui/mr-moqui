// What an account's owner is told about its sign-in (docs/security/Account-Notices.md; org.moqui.impl.AccountNoticeServices,
// AccountNotice.js): which attempts, changes and endings are told and which are not, to which addresses, how often, that a
// mail that fails holds nothing up, and what somebody with the account can neither stop nor send to others. In-process
// proofs of OWASP ASVS v5.0.0-6.3.5, 6.3.7 and 6.4.5. That the server writes the history rows used here is
// crates/moqui-core/src/user/login_tests.rs's; the site of a customer is mr-pass's test/Account/AccountNotice.
// Run: ./moq test framework --spec AccountNotice
const N = "org.moqui.impl.AccountNoticeServices."
const USERS = "org.moqui.impl.UserServices."
const HISTORY = "moqui.security.UserLoginHistory"
const NOTICE = "moqui.security.AccountNotice"
const MAIL = "moqui.security.AccountNoticeMail"
const FACTOR = "moqui.security.UserAuthcFactor"
const ACCOUNT = "moqui.security.UserAccount"
const P = "ANOTSPEC_"
// ann: an account in use. new: one nobody signed in to yet. bare: in use, with no address.
const ANN = P + "ANN", NEW = P + "NEW", BARE = P + "BARE"
// ten: accounts of somebody who writes to one stranger with them
const TEN = Array.from({length: 10}, (_, n) => P + "TEN" + n)
const PEOPLE = [ANN, NEW, BARE, ...TEN]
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
// somebody else's browser: its visit is of no account until a sign-in is done
const stranger = (n, agent, clientIpAddress) => visit(n, null, agent, clientIpAddress)
// the history row of an attempt, as the server writes it
function attempt(userId, n, fields) {
    call("create#" + HISTORY, {userId, fromDate: Date.now(), visitId: visitId(n), successfulLogin: "N", ...fields})
    settled()
}
const locked = (userId, n) => attempt(userId, n, {resultEnumId: "UlrLocked"})
const codeAsked = (userId, n) => attempt(userId, n, {resultEnumId: "UlrCodeAsked"})
// the notices and the sign-ins of the accounts as if so much time had passed, and the job that runs then
const DATES = {[NOTICE]: ["eventDate", "dueDate", "toldDate", "mailDate", "mailDueDate"], [MAIL]: ["mailDate", "retryDate", "mailedDate"]}
function pass(millis) {
    settled()
    sys(() => {
        for (const [entity, names] of Object.entries(DATES))
            for (const row of Array.from(ec.entity.find(entity).condition("userId", "in", PEOPLE).list())) {
                for (const name of names) if (row[name]) row.set(name, ec.user.timestampMillis(row[name]) - millis)
                row.update()
            }
        for (const row of Array.from(ec.entity.find(HISTORY).condition("userId", "in", PEOPLE).list())) {
            row.set("fromDate", ec.user.timestampMillis(row.fromDate) - millis)
            row.update()
        }
    })
    call(N + "run#AccountNotices")
}
// what the application told, away
const clearTold = () => {
    settled()
    capture.clear()
    sys(() => ec.entity.find("moqui.security.user.NotificationMessageUser").condition("userId", "in", PEOPLE).deleteAll())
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
        for (const entity of [NOTICE, MAIL, HISTORY, FACTOR, "moqui.security.UserAppPassword", "moqui.security.UserSshKey", "moqui.security.UserLoginKey",
            "moqui.agent.AgentMcpOAuthGrant", "moqui.security.user.NotificationTopicUser", "moqui.security.public.VerifiedAddress"])
            ec.entity.find(entity).condition("userId", "in", PEOPLE).deleteAll()
        const messages = Array.from(ec.entity.find("moqui.security.user.NotificationMessageUser").condition("userId", "in", PEOPLE).list()).map(row => row.notificationMessageId)
        ec.entity.find("moqui.security.user.NotificationMessageUser").condition("userId", "in", PEOPLE).deleteAll()
        if (messages.length) ec.entity.find("moqui.security.user.NotificationMessage").condition("notificationMessageId", "in", messages).deleteAll()
        ec.entity.find("moqui.server.Visit").condition("visitId", "like", P + "%").deleteAll()
        try {
            for (const userId of [ANN, NEW, BARE])
                make(ACCOUNT, {userId, username: address(userId).split("@")[0], userFullName: "Notice " + userId.slice(P.length), emailAddress: userId === BARE ? null : address(userId),
                    currentPassword: "not-a-hash", passwordSetDate: Date.now() - (userId === NEW ? 0 : 20 * DAY), requirePasswordChange: "N", externalUserId: null, currencyUomId: null,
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
// what is stored past the rules, as by a server that had none
function pastRules(fields) {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try {
        update(ACCOUNT, {userId: ANN}, fields)
    } finally {
        if (!wasOff) ec.artifactExecution.enableEntityEca()
    }
}
// a key of ann's, with a rule's notice
const keyAdded = (id, description, userId = ANN) => make("moqui.security.UserSshKey", {sshKeyId: P + id, userId, publicKey: "ssh-ed25519 " + id, description})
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
        remove("moqui.agent.AgentMcpOAuthClient", {mcpOAuthClientId: P + "MCP"})
        for (const userId of PEOPLE) for (const entity of [NOTICE, MAIL, HISTORY, "moqui.server.Visit", ACCOUNT]) remove(entity, {userId})
        ec.user.internalLoginUser("john.doe")
    }
})

feature("a lock is told once at first, and the ones after it together a day later", {
    when() {
        clean()
        stranger(20)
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
        for (const n of [21, 22, 23, 24]) stranger(n)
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
        stranger(24)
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
        lockedNow[0].text.includes("so the account was locked for a while.")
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
        both[0].text.includes("Username before: anotspec·ann")
        both[0].text.includes("New address: m•••@e•••.org")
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
        // past the four mails of a kind in a day
        pass(25 * HOUR)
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
            // where the notice cannot be mailed, the first code to an added address is told by its own mail
            update(FACTOR, {factorId: P + "MAIL"}, {needsValidation: "Y"})
            setMail({template: {fromAddress: ""}})
            call(USERS + "send#AuthcCodeEmail", {factorId: P + "MAIL"})
            out.withoutNotices = mailed()
        } finally {
            setMail({})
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
        out.withoutNotices.filter(mail => mail.to === address(ANN)).length == 1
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
        out.password[0].text.includes("Name: Laptop see … now")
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
        const rows = userId => list(MAIL, {userId}).map(row => ({tries: Number(row.mailTries || 0), waits: !!row.retryDate, mailed: !!row.mailedDate}))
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
        out.tries.every(row => !row.mailed)
        out.app == 1
        out.back == 1
        out.noMail.app == 1
        out.noMail.row == undefined
        out.noAddress.mails == 0
        out.noAddress.app == 1
        out.noAddress.row == undefined
    }
})

feature("past the most mails of locks in an hour a lock is told in the application, and its mail comes with the next hour", {
    when() {
        clean()
        stranger(40)
        stranger(41)
        stranger(42)
        return withConf("user-facade/account-notices@lock-mails-per-hour", "1", () => {
            locked(ANN, 40)
            const one = mailed().length
            locked(NEW, 41)
            const two = {mails: mailed().length, app: inApp(NEW).length}
            pass(30 * MINUTE)
            const soon = mailed().length
            // one who waits goes before a new one
            pass(31 * MINUTE)
            const hour = mailed().map(mail => mail.to)
            locked(BARE, 42)
            pass(61 * MINUTE)
            // a second lock that day is told a day after the first, as ever
            locked(NEW, 41)
            const again = mailed().map(mail => mail.to)
            const none = withConf("user-facade/account-notices@lock-mails-per-hour", "0", () => {
                clean()
                stranger(40)
                locked(ANN, 40)
                pass(2 * HOUR)
                return {mails: mailed().length, app: inApp(ANN).length, waits: list(NOTICE, {userId: ANN}).filter(row => row.mailDueDate).length}
            })
            return {one, two, soon, hour, again, none}
        })
    },
    then({one, two, soon, hour, again, none}) {
        one == 1
        two == {mails: 0, app: 1}
        soon == 0
        hour == [address(NEW)]
        again == []
        none == {mails: 0, app: 1, waits: 0}
    }
})

feature("with the notices off nothing is written", {
    when() {
        clean()
        return withConf("user-facade/account-notices@enabled", "false", () => {
            stranger(40)
            locked(ANN, 40)
            update(ACCOUNT, {userId: ANN}, {username: "anotspec.off"})
            return {mails: mailed().length, rows: list(NOTICE, {userId: ANN}).length}
        })
    },
    then(off) {
        off == {mails: 0, rows: 0}
    }
})

feature("no time zone, language or address of the account keeps a notice back, and an unknown time zone is refused wherever one is stored", {
    when() {
        clean()
        const out = {}
        const zone = () => list(ACCOUNT, {userId: ANN})[0].timeZone
        signedInNow()
        mailed()
        out.service = call(USERS + "update#UserAccount", {userId: ANN, timeZone: "Nowhere/Land"}).errors
        out.patch = call(USERS + "patch#UserAccount", {userId: ANN, timeZone: "Nowhere/Land"}).errors
        out.entity = call("update#" + ACCOUNT, {userId: ANN, timeZone: "Nowhere/Land"}).errors
        out.create = call("create#" + ACCOUNT, {userId: P + "ZONE", username: "anotspec.zone", timeZone: "Nowhere/Land"}).errors
        out.kept = zone()
        out.known = call(USERS + "update#UserAccount", {userId: ANN, timeZone: "Asia/Tokyo"}).errors
        out.changed = zone()
        // the name alone is stored, since not every call takes one with a space beside it
        out.spaced = call(USERS + "update#UserAccount", {userId: ANN, timeZone: " Europe/Berlin\t"}).errors
        out.name = zone()
        call("update#" + ACCOUNT, {userId: ANN, timeZone: "UTC "})
        out.nameByEntity = zone()
        // one that is stored already, from a server that knew it, hinders no other change and no notice
        const entityData = '<entity-facade-xml type="seed"><moqui.security.UserAccount userId="' + ANN + '" timeZone="Nowhere/Land" locale="../../etc ${1/0} &lt;x&gt;"/></entity-facade-xml>'
        out.put = call("org.moqui.impl.EntitySyncServices.put#EntitySyncData", {entityData}).errors
        out.stored = zone()
        out.other = call(USERS + "update#UserAccount", {userId: ANN, timeZone: "Nowhere/Land", currencyUomId: "EUR"}).errors
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.zoned"})
        out.change = mailed()
        out.app = inApp(ANN).length
        make("moqui.security.UserLoginKey", {loginKey: P + "zone", userId: ANN, scope: "git", description: "zoned", fromDate: Date.now() - 100 * DAY, thruDate: Date.now() + 5 * DAY})
        pass(16 * MINUTE)
        mailed()
        call(N + "send#ExpiryReminders")
        out.reminder = mailed()
        // a notification that cannot be made keeps no mail back
        const topic = fields => update("moqui.security.user.NotificationTopic", {topic: "AccountSecurity"}, fields)
        topic({titleTemplate: "${boom(}"})
        try {
            update(ACCOUNT, {userId: ANN}, {username: "anotspec.titled"})
            out.badTopic = mailed().length
        } finally {
            topic({titleTemplate: "${noticeText}"})
        }
        // nor the digest of the notifications, which a job sends as nobody
        ec.user.logoutUser()
        out.digest = call("org.moqui.ui.NotificationServices.send#UserNotificationDigest", {userId: ANN, notificationMessageIdList: [P + "NONE"], ignoreHour: true}).errors
        return out
    },
    then(out) {
        [out.service, out.patch, out.entity, out.create].every(errors => errors.includes("Choose a time zone from the list"))
        out.kept == "UTC"
        out.known == ""
        out.changed == "Asia/Tokyo"
        out.spaced == ""
        out.name == "Europe/Berlin"
        out.nameByEntity == "UTC"
        out.put == ""
        out.stored == "Nowhere/Land"
        out.other == ""
        subjects(out.change) == ["The username of your account was changed"]
        out.app == 1
        subjects(out.reminder) == ["An access token of your account ends soon"]
        out.badTopic == 1
        out.digest == ""
    }
})

feature("an account sends no words of its own to others: two addresses hear of a moved one, a few times a day, and no name goes to them", {
    when() {
        clean()
        const out = {errors: []}
        signedInNow()
        mailed()
        const change = fields => out.errors.push(call(USERS + "update#UserAccount", {userId: ANN, ...fields}).errors)
        change({username: "winner\n\nYou won a prize. Claim it at prize.example.org/claim before Friday, or call +1 555 0100.\n\n"})
        out.own = mailed()
        for (let n = 0; n <= 12; n++) change({emailAddress: "stranger" + n + "@example.net"})
        out.first = mailed().map(mail => mail.to)
        out.held = list(NOTICE, {userId: ANN, noticeKindEnumId: "AnkEmail"}).filter(row => !row.toldDate).length
        pass(16 * MINUTE)
        out.after = mailed()
        // a list of addresses is none
        out.list = call(USERS + "update#UserAccount", {userId: ANN, emailAddress: "one@example.net, two@example.net"}).errors
        update(ACCOUNT, {userId: ANN}, {emailAddress: "one@example.net,two@example.net"})
        pass(16 * MINUTE)
        out.listed = mailed().map(mail => mail.to)
        // names of keys, made again and again all day
        update(ACCOUNT, {userId: ANN}, {emailAddress: "stranger20@example.net"})
        out.day = []
        for (let n = 0; n < 12; n++) {
            make("moqui.security.UserAppPassword", {appPasswordId: P + "ADV" + n, userId: ANN, name: "You won, call 555 0100", passwordHash: P + "ADV" + n, scope: "dav"})
            pass(16 * MINUTE)
            out.day.push(...mailed())
        }
        return out
    },
    then(out) {
        out.errors.every(errors => errors === "")
        out.own.map(mail => mail.to) == [address(ANN)]
        !(out.own[0].text + out.own[0].html).includes("example.org")
        out.own[0].text.includes("Account: winner You won a prize")
        !out.own[0].text.includes("555")
        out.first == [address(ANN), "stranger0@example.net"]
        out.held == 5
        out.after.map(mail => mail.to) == [address(ANN), "stranger0@example.net", "stranger12@example.net"]
        out.after[0].text.includes("Times: 8")
        !out.after[2].text.includes("winner")
        out.list.includes("Give one email address")
        !out.listed.some(to => /one@|two@/.test(to))
        // five mails a day to addresses that are not shown to be theirs, three of them above and one of the list's change
        out.day.filter(mail => mail.to !== address(ANN)).length <= 1
        // four mails of a kind a day, and no more than eight in all to an address nobody has proved
        out.day.filter(mail => mail.to === address(ANN)).length == 4
        !out.day.filter(mail => mail.to !== address(ANN)).some(mail => /won|555/.test(mail.text + mail.html))
    }
})

feature("after the address changed the one before it hears of the other changes too, for the days of the setting", {
    when() {
        clean()
        signedInNow()
        mailed()
        const out = {}
        const to = () => mailed().map(mail => mail.to)
        call(USERS + "update#UserAccount", {userId: ANN, emailAddress: "mallory@example.org"})
        out.email = to()
        call(USERS + "update#Password", {userId: ANN, oldPassword: PASSWORD, newPassword: "Harbor-violet-9!", newPasswordVerify: "Harbor-violet-9!"})
        out.password = to()
        pass(2 * DAY)
        // an address on the way does not take the owner's place
        update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory2@example.org"})
        pass(2 * DAY)
        to()
        call(USERS + "create#SingleUseAuthcCodes", {userId: ANN})
        out.codes = to()
        pass(27 * DAY)
        to()
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.month"})
        out.month = to()
        // no name goes to it, but where it is proven
        const keyMail = () => {
            clean()
            update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory@example.org"})
            to()
            keyAdded("NAMED", "Payroll laptop of Ann")
            return mailed().map(mail => [mail.to, /Payroll laptop|anotspec.ann\b/.test(mail.text + mail.html)].join(" "))
        }
        out.former = keyMail()
        const prove = () => make("moqui.security.public.VerifiedAddress", {userId: ANN, emailAddress: address(ANN), verifiedDate: Date.now()})
        clean()
        update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory@example.org"})
        to()
        prove()
        keyAdded("NAMED", "Payroll laptop of Ann")
        out.proven = mailed().map(mail => [mail.to, /Payroll laptop|anotspec.ann\b/.test(mail.text + mail.html)].join(" "))
        // only of the address itself
        clean()
        out.off = withConf("user-facade/account-notices@prior-address-days", "0", () => {
            update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory@example.org"})
            const email = to()
            update(ACCOUNT, {userId: ANN}, {username: "anotspec.nodays"})
            return {email, other: to()}
        })
        // a second factor's mailbox, ended first
        clean()
        make(FACTOR, {factorId: P + "BOX", userId: ANN, factorTypeEnumId: "UafEmail", factorOption: "ann.box@example.com", fromDate: Date.now() - DAY, needsValidation: "N"})
        pass(16 * MINUTE)
        to()
        update(FACTOR, {factorId: P + "BOX"}, {thruDate: Date.now() - 1})
        out.ended = to()
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.boxed"})
        out.boxed = to()
        // the first address an account is given is not known to be its owner's
        update(ACCOUNT, {userId: BARE}, {emailAddress: "first@example.org"})
        update(ACCOUNT, {userId: BARE}, {emailAddress: "second@example.org"})
        update(ACCOUNT, {userId: BARE}, {username: "anotspec.given"})
        out.given = mailed()
        pass(16 * MINUTE)
        out.given.push(...mailed())
        return out
    },
    then(out) {
        out.email == [address(ANN), "mallory@example.org"]
        out.password == [address(ANN), "mallory@example.org"]
        out.codes == [address(ANN), "mallory2@example.org", "mallory@example.org"]
        !out.month.includes(address(ANN))
        out.former == [address(ANN) + " false", "mallory@example.org false"]
        out.proven == [address(ANN) + " true", "mallory@example.org false"]
        out.off == {email: [address(ANN), "mallory@example.org"], other: ["mallory@example.org"]}
        out.ended == ["ann.box@example.com", address(ANN)]
        out.boxed == ["ann.box@example.com", address(ANN)]
        out.given.some(mail => mail.to === "first@example.org") == true
        !out.given.some(mail => /anotspec.bare|anotspec.given/.test(mail.text + mail.html))
    }
})

feature("each address has tries of its own: one that fails is tried again, and one that has the mail gets no second", {
    when() {
        clean()
        // an address no relay is asked for, as the owner's
        const wasOff = ec.artifactExecution.disableEntityEca()
        update(ACCOUNT, {userId: ANN}, {emailAddress: "ann@bad..example"})
        if (!wasOff) ec.artifactExecution.enableEntityEca()
        const rows = () => list(MAIL, {userId: ANN}).map(row => [row.emailAddress, Number(row.mailTries), !!row.retryDate, !!row.mailedDate].join(" ")).sort()
        update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory@example.org"})
        const first = {to: mailed().map(mail => mail.to), rows: rows()}
        // the owner's works again
        update(MAIL, {userId: ANN, emailAddress: "ann@bad..example"}, {emailAddress: address(ANN)})
        pass(11 * MINUTE)
        const second = {to: mailed().map(mail => mail.to), rows: rows()}
        pass(HOUR)
        return {first, second, after: mailed().length}
    },
    then({first, second, after}) {
        first.to == ["mallory@example.org"]
        first.rows == ["ann@bad..example 1 true false", "mallory@example.org 1 false true"]
        second.to == [address(ANN)]
        second.rows == [address(ANN) + " 2 false true", "mallory@example.org 1 false true"]
        after == 0
    }
})

feature("a notice that cannot be written undoes no change, and none waits for a lock on the notices", {
    when() {
        clean()
        const sql = text => sys(() => ec.entity.runSqlStatement("transactional", text, 1))
        const stands = () => list(ACCOUNT, {userId: ANN})[0].username
        const out = {}
        sql("ALTER TABLE account_notice ADD CONSTRAINT anotspec_fail CHECK (user_id <> '" + ANN + "')")
        try {
            out.username = call("update#" + ACCOUNT, {userId: ANN, username: "anotspec.stands"}).errors
            out.password = call(USERS + "update#PasswordInternal", {userId: ANN, newPassword: "Harbor-violet-9!", newPasswordVerify: "Harbor-violet-9!", requirePasswordChange: "N"}).errors
            settled()
            out.stands = stands()
            out.hash = String(list(ACCOUNT, {userId: ANN})[0].currentPassword) !== "not-a-hash"
            out.rows = list(NOTICE, {userId: ANN}).length
        } finally {
            sql("ALTER TABLE account_notice DROP CONSTRAINT anotspec_fail")
        }
        ec.message.clearAll()
        // a notice waits, and another transaction holds it
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.first"})
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.second"})
        mailed()
        sys(() => ec.transaction.runRequireNew(20, "spec", () => {
            ec.entity.find(NOTICE).condition({userId: ANN}).forUpdate(true).list()
            const at = Date.now()
            ec.transaction.runRequireNew(20, "spec", () => update(ACCOUNT, {userId: ANN}, {username: "anotspec.third"}))
            out.took = Date.now() - at
        }))
        out.third = stands()
        settled()
        out.waiting = list(NOTICE, {userId: ANN}).filter(row => !row.toldDate).length
        // somebody holds the whole table: the change waits some seconds, stands, and the log has what was not told
        const start = Date.now()
        sys(() => ec.transaction.runRequireNew(60, "spec", () => {
            ec.entity.runSqlStatement("transactional", "LOCK TABLE account_notice IN ACCESS EXCLUSIVE MODE", 1)
            ec.transaction.runRequireNew(60, "spec", () => update(ACCOUNT, {userId: ANN}, {username: "anotspec.fourth"}))
        }))
        out.held = Date.now() - start
        out.fourth = stands()
        return out
    },
    then(out) {
        out.username == ""
        out.password == ""
        out.stands == "anotspec.stands"
        out.hash == true
        out.rows == 0
        out.third == "anotspec.third"
        out.took < 5000
        out.waiting == 2
        out.fourth == "anotspec.fourth"
        out.held < 10000
    }
})

feature("a program's sign-in with no visit ends nobody's wait, and an attempt whose visit was taken back still says from where", {
    when() {
        clean()
        const at = fields => {
            call("create#" + HISTORY, {userId: ANN, fromDate: Date.now(), successfulLogin: "N", ...fields})
            settled()
        }
        at({resultEnumId: "UlrCodeAsked"})
        at({successfulLogin: "Y"})
        pass(11 * MINUTE)
        const withKey = mailed()
        clean()
        // the same client, known by the row alone
        const client = {clientIpAddress: "203.0.113.77", clientUserAgent: "Mozilla/5.0 (X11; Linux) Firefox/140.0"}
        at({resultEnumId: "UlrCodeAsked", ...client})
        const waited = list(NOTICE, {userId: ANN}).length
        visit(60, ANN, client.clientUserAgent, client.clientIpAddress)
        at({successfulLogin: "Y", visitId: visitId(60)})
        pass(11 * MINUTE)
        const sameClient = mailed()
        clean()
        at({resultEnumId: "UlrLocked", visitId: null, ...client})
        const lock = mailed()
        clean()
        // right passwords and wrong codes with nothing to know them by: told at once all the same
        at({resultEnumId: "UlrCodeAsked"})
        at({resultEnumId: "UlrLocked"})
        return {withKey, waited, sameClient, lock, unknown: mailed()}
    },
    then({withKey, waited, sameClient, lock, unknown}) {
        subjects(withKey) == ["Your password was used, but the sign-in was not finished"]
        waited == 1
        sameClient == []
        lock[0].text.includes("Device: Firefox on Linux")
        lock[0].text.includes("Network: 203.0.113.x")
        !lock[0].text.includes("203.0.113.77")
        subjects(unknown) == ["Your password was used, but the sign-in was not finished"]
    }
})

// With server-stats@visit-enabled false a sign-in's rows name its session by a key and nothing of the client (user/login.rs)
feature("where the server keeps no visits, a sign-in with a second factor is not told as an unfinished one, another session's is", {
    when() {
        const at = fields => {
            call("create#" + HISTORY, {userId: ANN, fromDate: Date.now(), successfulLogin: "N", ...fields})
            settled()
        }
        const [mine, other] = ["session:" + "a1".repeat(16), "session:" + "b2".repeat(16)]
        const asked = {resultEnumId: "UlrCodeAsked", clientIpAddress: "203.0.113.77", clientUserAgent: "Mozilla/5.0 (X11; Linux) Firefox/140.0"}
        const after = sessionKey => {
            clean()
            at({...asked, sessionKey: mine})
            const waited = list(NOTICE, {userId: ANN}).length
            at({successfulLogin: "Y", sessionKey})
            pass(11 * MINUTE)
            return {waited, mails: mailed()}
        }
        return {own: after(mine), others: after(other)}
    },
    then({own, others}) {
        own.waited == 1 && own.mails == []
        others.waited == 1
        subjects(others.mails) == ["Your password was used, but the sign-in was not finished"]
    }
})

feature("a lock says whether the wrong attempts came from outside or from a session of the account, each at once", {
    when() {
        clean()
        stranger(50)
        locked(ANN, 50)
        const outside = mailed()
        // the browser ann is signed in with
        locked(ANN, 1)
        const inside = mailed()
        clean()
        // a key's request, of no visit
        attempt(ANN, 51, {resultEnumId: "UlrLocked", visitId: null, signedInSession: "Y"})
        return {outside, inside, byKey: mailed()}
    },
    then({outside, inside, byKey}) {
        subjects(outside) == ["Your account was locked for a while after wrong sign-in attempts"]
        outside[0].text.includes("These attempts did not sign in.")
        !outside[0].text.includes("need not do anything")
        subjects(inside) == ["Your account was locked for a while after wrong passwords or codes in a session of yours"]
        inside[0].text.includes("sign out your other sessions")
        !inside[0].text.includes("did not sign in")
        subjects(byKey) == subjects(inside)
    }
})

feature("a changed provider link and an assistant's connection are told, a provider filled in at a sign-in is not", {
    when() {
        clean()
        const out = {}
        // nobody signs in by it here, and it stays: an enabled one more changes who can sign in for the specs after this one
        make("moqui.security.sso.AuthFlow", {authFlowId: P + "FLOW", description: "Harbour identity", disabled: "Y"})
        update(ACCOUNT, {userId: ANN}, {externalUserId: "ann-1", externalAuthFlowId: P + "FLOW"})
        out.linked = mailed()
        pass(16 * MINUTE)
        update(ACCOUNT, {userId: ANN}, {externalUserId: null, externalAuthFlowId: null})
        out.unlinked = mailed()
        const wasOff = ec.artifactExecution.disableEntityEca()
        update(ACCOUNT, {userId: ANN}, {externalUserId: "ann-1"})
        if (!wasOff) ec.artifactExecution.enableEntityEca()
        pass(16 * MINUTE)
        update(ACCOUNT, {userId: ANN}, {externalAuthFlowId: P + "FLOW"})
        out.filledIn = mailed()
        make("moqui.agent.AgentMcpOAuthClient", {mcpOAuthClientId: P + "MCP", clientName: "Desk helper https://evil.example.org"})
        make("moqui.agent.AgentMcpOAuthGrant", {mcpOAuthGrantId: P + "GRANT", mcpOAuthClientId: P + "MCP", userId: ANN, createdDate: Date.now()})
        out.mcp = mailed()
        return out
    },
    then(out) {
        subjects(out.linked) == ["The sign-in provider of your account was changed"]
        out.linked[0].text.includes("Provider: Harbour identity")
        out.unlinked[0].text.includes("Provider: None")
        out.filledIn == []
        subjects(out.mcp) == ["A new key to your account was made"]
        out.mcp[0].text.includes("What: Connection of an assistant")
        out.mcp[0].text.includes("Name: Desk helper …")
    }
})

feature("a user who renames themself is told at once, and the keys of programs are reminded of", {
    when() {
        clean()
        signedInNow()
        mailed()
        const errors = call(USERS + "update#UserAccount", {userId: ANN, username: "anotspec.renamed"}).errors
        const renamed = mailed()
        // a username that is an address says enough of it for its owner
        pass(16 * MINUTE)
        update(ACCOUNT, {userId: ANN}, {username: "ann.long@mailbox.example.org"})
        pass(16 * MINUTE)
        update(ACCOUNT, {userId: ANN}, {username: "anotspec.plain"})
        const masked = mailed().filter(mail => mail.text.includes("Username before: a•••@m•••.org")).length
        const wasOff = ec.artifactExecution.disableEntityEca()
        for (const [scope, deviceName] of [["gateway", "Ledger bot"], ["tasks", "Phone tasks"], ["terminal", "Console"], ["git", "Desk git"], ["account", "Phone"]])
            make("moqui.security.UserLoginKey", {loginKey: P + "R" + scope, userId: ANN, scope, deviceName, fromDate: Date.now() - 85 * DAY, thruDate: Date.now() + 5 * DAY})
        if (!wasOff) ec.artifactExecution.enableEntityEca()
        call(N + "send#ExpiryReminders")
        return {errors, renamed, masked, reminder: mailed()}
    },
    then({errors, renamed, masked, reminder}) {
        errors == ""
        masked == 1
        subjects(renamed) == ["The username of your account was changed"]
        reminder.length == 1
        ["gateway", "tasks", "terminal", "git"].every(scope => reminder[0].text.includes("What: Key of a program (" + scope + ")"))
        reminder[0].text.includes("Name: Ledger bot")
        reminder[0].text.includes("Connect the program again before then")
        !reminder[0].text.includes("(account)")
    }
})

feature("whatever stands in the account or in the name of a key, each notice, reminder and digest goes out", {
    when() {
        const told = (prepare, run) => {
            clean()
            prepare()
            run()
            const mails = mailed()
            return {mails: mails.length, text: mails.map(mail => mail.text).join("\n"), app: inApp(ANN).length + inApp(ANN, "AccountReminder").length}
        }
        const out = {account: {}, key: {}, ending: {}, digest: {}}
        const half = "a".repeat(39) + "\u{20000}\u{20000}"
        const fields = {
            space: {timeZone: "UTC "}, lines: {timeZone: "\tAsia/Tokyo\n"}, noBreak: {timeZone: "UTC\u00a0"}, unknown: {timeZone: "Nowhere/Land"}, path: {timeZone: "../UTC"},
            longZone: {timeZone: "Z".repeat(60)}, language: {locale: "xx-\u202e'\"${1/0}"}, longLanguage: {locale: "a".repeat(60)}, languageSpace: {locale: " de_DE "},
            halves: {username: half, userFullName: half}, control: {username: "\u0001\u202e", userFullName: "\u0001"}, long: {username: "\ufdfa".repeat(200), userFullName: "x".repeat(250)}
        }
        for (const [name, bad] of Object.entries(fields)) {
            out.account[name] = told(() => pastRules(bad), () => update(ACCOUNT, {userId: ANN}, {passwordSetDate: Date.now()}))
            out.ending[name] = told(
                () => {
                    pastRules(bad)
                    make("moqui.security.UserLoginKey", {loginKey: P + "bad", userId: ANN, scope: "gateway", deviceName: bad.username || "bot", fromDate: Date.now() - 85 * DAY, thruDate: Date.now() + 5 * DAY})
                    settled()
                    remove(NOTICE, {userId: ANN})
                    clearTold()
                },
                () => call(N + "send#ExpiryReminders")
            )
            ec.user.logoutUser()
            out.digest[name] = call("org.moqui.ui.NotificationServices.send#UserNotificationDigest", {userId: ANN, notificationMessageIdList: [P + "NONE"], ignoreHour: true}).errors
        }
        for (const [name, bad] of Object.entries({half, empty: "", control: "\u0001", turned: "\u202e.gpj", long: "\ufdfa".repeat(250), brackets: "((((((["}))
            out.key[name] = told(() => {}, () => keyAdded("ODD", bad))
        const {zoneOf} = ec.resource.script("component://framework/service/org/moqui/impl/AccountFields.js")
        out.zones = ["UTC ", "Nowhere/Land", "", null].map(timeZone => zoneOf({userId: ANN, timeZone}))
        return out
    },
    then({account, ending, digest, key, zones}) {
        Object.entries(account).filter(([, told]) => told.mails !== 1 || told.app !== 1).map(([name]) => name) == []
        Object.entries(ending).filter(([, told]) => told.mails !== 1 || told.app !== 1).map(([name]) => name) == []
        Object.values(digest).filter(Boolean) == []
        Object.entries(key).filter(([, told]) => told.mails !== 1 || told.app !== 1).map(([name]) => name) == []
        zones == ["UTC", null, null, null]
        // in the zone that stands there where its name can be read, and with no half of a character
        account.lines.text.includes(" JST")
        account.unknown.text.includes(" UTC")
        !(account.halves.text + key.half.text).includes("\ufffd")
    }
})

feature("an address that was the account's for a day hears that it is moved away from, whatever went to it that day", {
    when() {
        clean()
        const to = () => mailed().map(mail => mail.to)
        update(ACCOUNT, {userId: ANN}, {emailAddress: "ann.new@example.com"})
        to()
        pass(9 * DAY)
        to()
        // the intruder uses up the day
        const day = []
        for (let n = 0; n < 4; n++) {
            keyAdded("USED" + n, "used")
            update(ACCOUNT, {userId: ANN}, {username: "anotspec.used" + n})
            settled()
            pass(16 * MINUTE)
            day.push(...to())
        }
        update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory@example.org"})
        const moved = to()
        // one it had for a moment has no such right
        pass(16 * MINUTE)
        to()
        update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory2@example.org"})
        return {used: day.filter(one => one === "ann.new@example.com").length, moved, onTheWay: to()}
    },
    then({used, moved, onTheWay}) {
        used == 5
        moved.includes("ann.new@example.com") == true
        !moved.includes("mallory@example.org")
        !onTheWay.includes("mallory@example.org")
    }
})

feature("ten accounts together send one stranger no more mails than the day's most, and take nothing from an owner who proved the address", {
    when() {
        clean()
        const wasOff = ec.artifactExecution.disableEntityEca()
        for (const userId of TEN) {
            make(ACCOUNT, {userId, username: userId.toLowerCase(), emailAddress: userId.toLowerCase() + "@example.org", currentPassword: "not-a-hash", passwordSetDate: Date.now() - 20 * DAY, timeZone: "UTC"})
            make(HISTORY, {userId, fromDate: Date.now() - 2 * DAY, successfulLogin: "Y"})
        }
        if (!wasOff) ec.artifactExecution.enableEntityEca()
        TEN.forEach((userId, n) => {
            // one mailbox, however it is written
            update(ACCOUNT, {userId}, {emailAddress: ["one.stranger", "One.Stranger", "one.stranger+" + n][n % 3] + "@example.net"})
            keyAdded("TEN" + n, "from " + n, userId)
            update(ACCOUNT, {userId}, {username: userId.toLowerCase() + ".two"})
            settled()
            // so that the next may have it
            update(ACCOUNT, {userId}, {emailAddress: "done" + n + "@example.org"})
        })
        const isStranger = mail => mail.to.toLowerCase().startsWith("one.stranger")
        const crowd = mailed().filter(isStranger)
        pass(16 * MINUTE)
        const later = mailed().filter(isStranger).length
        // the owner of that mailbox has an account here too
        make("moqui.security.public.VerifiedAddress", {userId: BARE, emailAddress: "one.stranger@example.net", verifiedDate: Date.now()})
        const own = []
        for (const n of [1, 2]) {
            update(ACCOUNT, {userId: BARE}, n === 1 ? {username: "anotspec.owner"} : {passwordSetDate: Date.now()})
            own.push(...mailed().filter(isStranger))
        }
        // and what is told to the owner counts for nobody else
        pass(DAY)
        update(ACCOUNT, {userId: BARE}, {username: "anotspec.owner2"})
        keyAdded("OWNER", "own", BARE)
        mailed()
        const least = withConf("user-facade/account-notices@address-mails-per-day", "1", () => {
            update(ACCOUNT, {userId: TEN[0]}, {emailAddress: "one.stranger@example.net"})
            const first = mailed().filter(isStranger).length
            keyAdded("TENLAST", "last", TEN[0])
            return [first, mailed().filter(isStranger).length]
        })
        return {crowd: crowd.length, later, own: own.length, least}
    },
    then({crowd, later, own, least}) {
        crowd == 8
        later == 0
        own == 2
        least == [1, 0]
    }
})

feature("other accounts take nothing from an owner whose address nobody proved: the one the account has long had, and that after it was moved away from", {
    when() {
        clean()
        const wasOff = ec.artifactExecution.disableEntityEca()
        for (const userId of TEN.slice(0, 3))
            make(ACCOUNT, {userId, username: userId.toLowerCase(), emailAddress: userId.toLowerCase() + "@example.org", currentPassword: "not-a-hash", passwordSetDate: Date.now() - 20 * DAY, timeZone: "UTC"})
        if (!wasOff) ec.artifactExecution.enableEntityEca()
        const address = ec.entity.find(ACCOUNT).condition({userId: ANN}).disableAuthz().one().emailAddress
        const isAnns = mail => mail.to.toLowerCase() === address.toLowerCase()
        const isTagged = mail => mail.to.startsWith(address.split("@")[0] + "+")
        // the same mailbox to the limit, by the accounts of others
        const others = tag => {
            // each told before the next: changes that wait together are told in one mail
            TEN.slice(0, 3).forEach((userId, n) => {
                update(ACCOUNT, {userId}, {emailAddress: address.replace("@", "+" + tag + n + "@")})
                settled()
                keyAdded(tag + "KEY" + n, "from " + n, userId)
                settled()
                update(ACCOUNT, {userId}, {username: userId.toLowerCase() + "." + tag})
                settled()
            })
            return mailed().filter(isTagged).length
        }
        const used = others("x")
        keyAdded("ANNS", "work laptop")
        update(ACCOUNT, {userId: ANN}, {passwordSetDate: Date.now()})
        stranger(24)
        locked(ANN, 24)
        const own = subjects(mailed().filter(isAnns))
        pass(DAY)
        mailed()
        // an intruder moves the account and has the others use up the address before
        update(ACCOUNT, {userId: ANN}, {emailAddress: "mallory@example.org"})
        mailed()
        const usedAgain = others("y")
        keyAdded("MALLORYS", "theirs")
        const former = subjects(mailed().filter(isAnns))
        return {used, own, usedAgain, former}
    },
    then({used, own, usedAgain, former}) {
        // the control: nothing is left of the day's most for one more account
        used == 8
        usedAgain == 8
        own.length == 3
        own.includes("A new key to your account was made") == true
        former == ["A new key to your account was made"]
    }
})

feature("sign-ins from new devices mail an address nobody has proved so often in a day, all in the application, and leave the notices theirs", {
    when() {
        clean()
        update("moqui.basic.email.EmailTemplate", {emailTemplateId: "ACCOUNT_SIGN_IN"}, {fromAddress: "accounts@example.com", emailServerId: RELAY})
        try {
            for (let n = 0; n < 11; n++) {
                visit(100 + n, ANN, AGENT, "192.0." + n + ".7")
                attempt(ANN, 100 + n, {successfulLogin: "Y"})
            }
            const mails = subjects(mailed())
            const app = [inApp(ANN, "AccountSignIn"), inApp(ANN)].map(rows => rows.map(row => row.title))
            keyAdded("AFTER", "after")
            return {mails, app, after: subjects(mailed())}
        } finally {
            update("moqui.basic.email.EmailTemplate", {emailTemplateId: "ACCOUNT_SIGN_IN"}, {fromAddress: "", emailServerId: "SYSTEM"})
        }
    },
    then({mails, app, after}) {
        mails.length == 8
        app.map(titles => titles.length) == [8, 3]
        app.flat().every(title => title === "New sign-in to your account from Chrome on Windows")
        after == ["A new key to your account was made"]
    }
})

feature("no request says that a factor's address is proven: a code that was sent to it does", {
    when() {
        clean()
        signedInNow()
        mailed()
        const said = {userId: ANN, needsValidation: "N", factorTypeEnumId: "UafSingleUse"}
        const made = [
            call(USERS + "create#UserAuthcFactorEmail", {...said, factorOption: "stranger@example.net"}),
            call(USERS + "create#UserAuthcFactorSms", {...said, factorOption: "+15555550144"}),
            call(USERS + "create#UserAuthcFactorTotp", said)
        ]
        const factors = list(FACTOR, {userId: ANN}).map(row => row.factorTypeEnumId + " " + row.needsValidation).sort()
        mailed()
        pass(16 * MINUTE)
        mailed()
        keyAdded("SAID", "call me")
        const to = mailed().map(mail => mail.to)
        // the page of System hands its request to the service as it is
        login("john.doe")
        const johnId = ec.user.userId
        const page = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").render("Security/UserAccount/UserAccountDetail/createUserAuthcFactorEmail", {userId: johnId, needsValidation: "N", factorOption: "stranger2@example.net"}, "post")
        const errors = [...made.map(one => one.errors), ...Array.from(page.errorMessages)]
        ec.message.clearAll()
        const byPage = list(FACTOR, {userId: johnId}).filter(row => row.factorOption === "stranger2@example.net")
        mailed()
        const wasOff = ec.artifactExecution.disableEntityEca()
        for (const {factorId} of byPage) remove(FACTOR, {factorId})
        if (!wasOff) ec.artifactExecution.enableEntityEca()
        for (const entity of [NOTICE, MAIL]) remove(entity, {userId: johnId})
        return {errors, factors, to, byPage: byPage.map(row => row.needsValidation)}
    },
    then({errors, factors, to, byPage}) {
        errors.filter(Boolean) == []
        factors == ["UafEmail Y", "UafSms Y", "UafTotp Y"]
        byPage == ["Y"]
        to == [address(ANN)]
    }
})

feature("a signed-in user can ask for no notice, and a new server has the template, topics and jobs", {
    when() {
        clean()
        ec.user.internalLoginUser("anotspec.ann")
        const refused = ["note#SignIn", "note#Change", "write#Change", "send#AccountNotices"].map(name => !!ec.service.getServiceDefinition(N + name) && ec.service.isPermitted?.(N + name, null))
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
