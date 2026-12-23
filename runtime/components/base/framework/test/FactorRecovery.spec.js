// The recovery of a lost second factor (docs/security/Factor-Recovery.md; org.moqui.impl.FactorRecoveryServices, FactorRecovery.js):
// what an administrator must do and may not, the second administrator and moqui operator, the customer's link, wait, notices and
// code, what cancels one, and that nothing is lost until the new factor works. In-process proofs of OWASP ASVS v5.0.0-6.4.4;
// what a client can see is mr-pass's and mr-boss's test/proofs/V6Authentication.
// Run: ./moq test framework --spec FactorRecovery
const RECOVERY = "org.moqui.impl.FactorRecoveryServices."
const PASSWORD = "Harbor-violet-8!"
const P = "FRECSPEC_"
// kim: staff, with an authenticator. head: staff with a sealed permission. ana: an administrator. lee and bo: administrators
// with that sealed permission. cass and cole: customers of a site, in no group.
const KIM = P + "KIM", HEAD = P + "HEAD", ANA = P + "ANA", LEE = P + "LEE", BO = P + "BO", CASS = P + "CASS", COLE = P + "COLE"
const PEOPLE = [KIM, HEAD, ANA, LEE, BO, CASS, COLE]
const SITE = "frecspec-site", PAGE = "https://frecspec.example.com/account/FactorRecovery"
const HOUR = 3600000

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace("_", ".")
const make = (entityName, fields) => sys(() => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.createOrUpdate()
})
const list = (entityName, conditions) => sys(() => Array.from(ec.entity.find(entityName).condition(conditions).useCache(false).list()))
const change = (userId, fields) => sys(() => {
    const row = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
    row.setFields(fields, true, null, null)
    row.update()
})
function call(name, parameters) {
    let out = {}
    try {
        out = sys(() => ec.service.sync().name(name.includes("#") && name.includes(".") ? name : RECOVERY + name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        out = {thrown: String(err.message || err)}
    }
    const errors = [...ec.message.errors, out.thrown].filter(Boolean).join(" | ")
    ec.message.clearAll()
    return Object.assign({errors}, out)
}
const capture = ec.factory.getTool("MailCapture")
const mails = () => {
    ec.factory.waitWorkerPoolEmpty(50)
    return Array.from(capture.getMessages()).map(mail => ({to: Array.from(mail.toList).join(","), subject: mail.subject, text: String(mail.bodyText || mail.body)}))
}
const linkIn = (mail, name) => decodeURIComponent((new RegExp("[?&]" + name + "=([\\w-]+)").exec(mail?.text || "") || [])[1] || "")
const codeIn = mail => (/\b\d{4} \d{4} \d{4} \d{4}\b/.exec(mail?.text || "") || [])[0] || ""
const latest = userId => list("moqui.security.FactorRecovery", {userId}).sort((a, b) => Number(b.factorRecoveryId) - Number(a.factorRecoveryId))[0]
const factorsOf = userId => {
    const now = ec.user.timestampMillis(ec.user.nowTimestamp)
    return list("moqui.security.UserAuthcFactor", {userId}).filter(row => !row.thruDate || ec.user.timestampMillis(row.thruDate) > now)
}
const failures = userId => Number(list("moqui.security.UserAccount", {userId})[0].successiveFailedLogins || 0)
// an administrator who signed in by a password just now, or by a session alone
function as(userId, recent = true) {
    ec.user.logoutUser()
    ec.user.internalLoginUser(username(userId))
    if (recent) call("org.moqui.sso.RecentAuthServices.reauthenticate#User", {password: PASSWORD})
    ec.message.clearAll()
}
// the password alone: a sign-in that waits for its second factor
function password(userId) {
    ec.user.logoutUser()
    const signedIn = ec.user.loginUser(username(userId), PASSWORD)
    ec.message.clearAll()
    return signedIn
}
const request = (userId, fields = {}) =>
    call("request#StaffRecovery", {userId, verifyMethodEnumId: "FvmInPerson", verifyNote: "At the front desk", ...fields})
const app = ec.resource.script("component://framework/test/Authenticator.js")
const SECRETS = {}
// a new week for the limits with nothing open, and each person's one authenticator; the administrators sign in by password
function clean() {
    ec.user.logoutUser()
    ec.factory.waitWorkerPoolEmpty(50)
    capture.clear()
    sys(() => {
        ec.entity.find("moqui.security.FactorRecovery").condition("userId", "in", PEOPLE).deleteAll()
        for (const userId of PEOPLE) {
            ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
            SECRETS[userId] = ec.user.totpSecret()
            if (![ANA, LEE, BO].includes(userId)) make("moqui.security.UserAuthcFactor", {factorId: userId + "_TOTP", userId, factorTypeEnumId: "UafTotp", factorOption: SECRETS[userId],
                fromDate: ec.user.nowTimestamp, needsValidation: "N"})
            change(userId, {successiveFailedLogins: 0, disabled: "N", disabledDateTime: null, emailAddress: username(userId) + "@example.com"})
        }
    })
}

const TEMPLATES = ["LINK", "NOTICE", "CODE", "DONE"].map(kind => "FACTOR_RECOVERY_" + kind)
const setSender = fromAddress => sys(() => {
    for (const emailTemplateId of TEMPLATES) {
        const row = ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", emailTemplateId).one()
        row.set("fromAddress", fromAddress)
        row.update()
    }
})

spec({
    setupSpec() {
        // the least cost of a hash: the spec makes and checks some sixty
        setConf("user-facade/password@argon2-memory-kib", "19456")
        setConf("user-facade/password@argon2-passes", "2")
        // a holder of the sealed permission grants it
        login("john.doe")
        capture.enable()
        setSender("accounts@example.com")
        sys(() => {
            for (const userId of PEOPLE) {
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Recovery " + userId.slice(P.length),
                    emailAddress: username(userId) + "@example.com", currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2",
                    passwordSalt: "", passwordBase64: "N", passwordSetDate: ec.user.nowTimestamp, successiveFailedLogins: 0, disabled: "N", disabledDateTime: null,
                    requirePasswordChange: "N"})
                ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
                ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
            }
            for (const group of ["STAFF", "ADMINS", "SEALED"]) make("moqui.security.UserGroup", {userGroupId: P + group, description: "Recovery spec " + group})
            for (const permission of ["ADMIN_IDENTITY_VIEW", "ADMIN_IDENTITY_MANAGE"])
                make("moqui.security.UserGroupPermission", {userGroupPermissionId: P + permission, userGroupId: P + "ADMINS", userPermissionId: permission, fromDate: 0})
            make("moqui.security.UserGroupPermission", {userGroupPermissionId: P + "SQL", userGroupId: P + "SEALED", userPermissionId: "SQL_RUNNER_WEB", fromDate: 0})
            const member = (userId, group) => make("moqui.security.UserGroupMember", {userGroupMemberId: userId + group, userGroupId: P + group, userId, fromDate: 0})
            for (const userId of [KIM, HEAD, ANA, LEE, BO]) member(userId, "STAFF")
            for (const userId of [ANA, LEE, BO]) member(userId, "ADMINS")
            for (const userId of [HEAD, LEE, BO]) member(userId, "SEALED")
        })
    },
    cleanupSpec() {
        ec.user.setEffectiveTime(null)
        clean()
        capture.reset()
        login("john.doe")
        setSender("")
        sys(() => {
            for (const userId of PEOPLE) {
                ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
                ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
            }
        })
    }
})

feature("an administrator recovers a factor only after they signed in again, said how they verified the person, and wrote it down", {
    when() {
        clean()
        ec.user.logoutUser()
        ec.user.internalLoginUser(username(KIM))
        const staff = request(CASS)
        as(ANA, false)
        const stale = request(KIM)
        as(ANA)
        const refused = [request(KIM, {verifyMethodEnumId: null}), request(KIM, {verifyMethodEnumId: "FvmMailbox"}), request(KIM, {verifyNote: " "})]
        const own = request(ANA)
        const held = request(HEAD)
        const none = latest(KIM)
        const asked = request(KIM)
        const twice = request(KIM)
        const other = (as(LEE), call("reveal#StaffCode", {factorRecoveryId: asked.factorRecoveryId}))
        as(ANA)
        const shown = call("reveal#StaffCode", {factorRecoveryId: asked.factorRecoveryId})
        const again = call("reveal#StaffCode", {factorRecoveryId: asked.factorRecoveryId})
        const sent = mails()
        const life = Math.round((ec.user.timestampMillis(latest(KIM).expireDate) - Date.now()) / 60000)
        return {staff, stale, refused, own, held, none, asked, twice, other, shown, again, sent, life, row: latest(KIM), factors: factorsOf(KIM).length,
            audit: list("moqui.entity.EntityAuditLog", {changedEntityName: "moqui.security.UserAccount", pkPrimaryValue: KIM, changedFieldName: "factorRecovery"})}
    },
    then({staff, stale, refused, own, held, none, asked, twice, other, shown, again, sent, life, row, factors, audit}) {
        staff.errors.includes("ADMIN_IDENTITY_MANAGE is required")
        stale.applied == false
        stale.reasonCode == "reauthRequired"
        refused.map(out => out.reasonCode) == ["VERIFY_METHOD", "VERIFY_METHOD", "VERIFY_NOTE"]
        own.reasonCode == "OWN_ACCOUNT"
        held.reasonCode == "IDENTITY_PRIVILEGED"
        none == null
        asked.applied == true
        asked.approvalRequired == false
        twice.reasonCode == "RECOVERY_OPEN"
        other.reasonCode == "NOT_REQUESTER"
        /^\d{4} \d{4} \d{4} \d{4}$/.test(shown.recoveryCode)
        life == 60
        again.applied == false
        again.recoveryCode == null
        // kept as a hash alone: in no field of the row, no mail and no audit row
        row.codeHash.startsWith("$argon2id$")
        !JSON.stringify(row).replace(/ /g, "").includes(shown.recoveryCode.replace(/ /g, ""))
        !JSON.stringify(sent).includes(shown.recoveryCode)
        !JSON.stringify(audit).includes(shown.recoveryCode)
        audit.some(line => line.changedByUserId === ANA && line.changeReason === "At the front desk" && line.newValueText.includes("In person"))
        // the person is told, and the factor stands
        sent.length == 1
        sent[0].to == "frecspec.kim@example.com"
        linkIn(sent[0], "cancel").length > 30
        factors == 1
    }
})

feature("an account with no factor is recovered only when its sign-in asks for one all the same", {
    when() {
        clean()
        const ended = {thruDate: 1000}
        sys(() => ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", KIM).updateAll(ended))
        as(ANA)
        const none = request(KIM)
        make("moqui.security.UserGroup", {userGroupId: P + "STAFF", requireAuthcFactor: "Y"})
        const owes = request(KIM)
        make("moqui.security.UserGroup", {userGroupId: P + "STAFF", requireAuthcFactor: "N"})
        change(COLE, {disabled: "Y"})
        return {none, owes, closed: request(COLE)}
    },
    then({none, owes, closed}) {
        none.reasonCode == "NO_FACTOR"
        owes.applied == true
        closed.reasonCode == "ACCOUNT_CLOSED"
    }
})

feature("the code works beside the password alone, once, for its account, and the old factor ends only when the new one gave a code", {
    when() {
        clean()
        make("moqui.security.UserAppPassword", {appPasswordId: P + "APP", userId: KIM, name: "Mail", scope: "dav", passwordHash: "frecspec-app",
            createdDate: ec.user.nowTimestamp, revokedDate: null})
        as(ANA)
        const {recoveryCode: code} = call("reveal#StaffCode", {factorRecoveryId: request(KIM).factorRecoveryId})
        const use = given => call("use#RecoveryCode", {code: given})
        ec.user.logoutUser()
        const noPassword = use(code)
        const signedIn = password(CASS)
        const otherAccount = use(code)
        password(KIM)
        const passwordAlone = call("get#Enrolment")
        const wrong = use("0000 0000 0000 0000")
        const counted = failures(KIM)
        const opened = use(code)
        const session = ec.user.userId
        const enrolment = call("get#Enrolment")
        const wrongApp = call("confirm#Enrolment", {code: "000000"})
        const kept = factorsOf(KIM).map(row => row.factorId)
        const stored = latest(KIM)
        const done = call("confirm#Enrolment", {code: app.code(enrolment.qrSecret)})
        const user = ec.user.userId
        const after = factorsOf(KIM)
        password(KIM)
        const again = use(code)
        const appEnded = list("moqui.security.UserAppPassword", {appPasswordId: P + "APP"})[0].revokedDate != null
        return {noPassword, signedIn, otherAccount, passwordAlone, wrong, counted, opened, session, enrolment, wrongApp, kept, stored, done, user, after, again,
            appEnded, row: latest(KIM), sent: mails().map(mail => mail.subject)}
    },
    then({noPassword, signedIn, otherAccount, passwordAlone, wrong, counted, opened, session, enrolment, wrongApp, kept, stored, done, user, after, again, appEnded, row, sent}) {
        noPassword.opened == false
        noPassword.signInAgain == true
        signedIn == false
        otherAccount.opened == false
        passwordAlone.open == false
        passwordAlone.qrSecret == null
        wrong.opened == false
        counted == 1
        opened.opened == true
        // it opens the setting up of a factor and nothing else
        session == null
        enrolment.open == true
        wrongApp.confirmed == false
        kept == [KIM + "_TOTP"]
        stored.codeHash == null
        done.confirmed == true
        done.signedIn == true
        user == KIM
        after.length == 1
        after[0].factorId != KIM + "_TOTP"
        after[0].factorTypeEnumId == "UafTotp"
        again.opened == false
        appEnded
        row.statusId == "FrecUsed"
        row.newFactorOption == null
        row.cancelToken == null
        sent.includes("The second factor of your account was replaced")
    }
})

feature("an account with a sealed permission needs a second administrator: not who asked, not without the permission; moqui operator only where there is none", {
    when() {
        clean()
        as(LEE)
        const asked = request(HEAD)
        const id = {factorRecoveryId: asked.factorRecoveryId}
        const early = call("reveal#StaffCode", id)
        const self = call("approve#StaffRecovery", id)
        const operatorAsUser = call("approve#ByOperator", {...id, operator: "uid 0"})
        ec.user.logoutUser()
        const waiting = call("find#WaitingApprovals").recoveryList
        const operatorBeside = call("approve#ByOperator", {...id, operator: "uid 0"})
        as(ANA)
        const without = call("approve#StaffRecovery", id)
        as(BO, false)
        const stale = call("approve#StaffRecovery", id)
        as(BO)
        const approved = call("approve#StaffRecovery", id)
        const byOther = call("reveal#StaffCode", id)
        as(LEE)
        const shown = call("reveal#StaffCode", id)
        call("cancel#Recovery", id)
        // with the second administrator's account closed, the operator is the second person
        const second = request(HEAD)
        change(BO, {disabled: "Y", disabledDateTime: null})
        ec.user.logoutUser()
        const operator = call("approve#ByOperator", {factorRecoveryId: second.factorRecoveryId, operator: "uid 0"})
        change(BO, {disabled: "N"})
        as(LEE)
        const byOperator = call("reveal#StaffCode", {factorRecoveryId: second.factorRecoveryId})
        return {asked, early, self, operatorAsUser, waiting: Array.from(waiting).find(row => row.factorRecoveryId === asked.factorRecoveryId), operatorBeside, without,
            stale, approved, byOther, shown, operator, byOperator, row: latest(HEAD)}
    },
    then({asked, early, self, operatorAsUser, waiting, operatorBeside, without, stale, approved, byOther, shown, operator, byOperator, row}) {
        asked.approvalRequired == true
        asked.operatorApproves == false
        early.reasonCode == "APPROVAL_REQUIRED"
        early.recoveryCode == null
        self.reasonCode == "SECOND_ADMINISTRATOR"
        operatorAsUser.errors.includes("Only moqui operator")
        waiting.username == "frecspec.head"
        Array.from(waiting.approvers).includes("frecspec.bo")
        !Array.from(waiting.approvers).includes("frecspec.lee")
        !Array.from(waiting.approvers).includes("frecspec.ana")
        operatorBeside.reasonCode == "SECOND_ADMINISTRATOR"
        without.reasonCode == "IDENTITY_PRIVILEGED"
        stale.reasonCode == "reauthRequired"
        approved.applied == true
        byOther.reasonCode == "NOT_REQUESTER"
        shown.recoveryCode.length == 19
        // on a server with administrators of its own that hold the permission, they approve and not the operator
        operator.applied == true || operator.reasonCode == "SECOND_ADMINISTRATOR"
        (byOperator.recoveryCode != null) == operator.applied
        operator.applied != true || row.approvedByOperator == "uid 0"
    }
})

feature("no other way ends or adds a factor of another's account that has one", {
    when() {
        clean()
        as(ANA)
        const U = "org.moqui.impl.UserServices."
        // with the service's authorization, as a screen of an administrator has it
        const on = (name, parameters) => {
            ec.artifactExecution.enableAuthz()
            try { return ec.service.sync().name(U + name).parameters(parameters).call() || {} } catch (err) { return {thrown: err.message} } finally { ec.message.clearAll() }
        }
        const tries = [["invalidate#UserAuthcFactorEntry", {factorId: KIM + "_TOTP"}], ["create#SingleUseAuthcCodes", {numberOfCodes: 2}],
            ["create#SingleUseAuthcFactor", {}], ["create#UserAuthcFactorTotp", {}], ["create#UserAuthcFactorEmail", {factorOption: "ana@example.com"}],
            ["setup#UserAuthcFactorTotp", {}]]
        const allowed = tries.map(([name, parameters]) => {
            const out = on(name, {userId: KIM, ...parameters})
            return out.singleUseCodes || out.code || out.factorId || out.qrSecret || null
        })
        return {allowed, factors: factorsOf(KIM).map(row => row.factorId)}
    },
    then({allowed, factors}) {
        allowed.every(made => made == null)
        factors == [KIM + "_TOTP"]
    }
})

// ----- a customer -----
const ask = () => {
    call("request#CustomerRecovery", {siteId: SITE, pageUrl: PAGE})
    return mails()
}
const advance = (userId, hours = 0) => {
    if (hours) ec.user.setEffectiveTime(Number(ec.user.nowTimestamp) + hours * HOUR)
    const out = call("advance#Recovery", {factorRecoveryId: latest(userId).factorRecoveryId})
    assert(out.errors === "", out.errors)
    const sent = mails()
    capture.clear()
    return sent
}
// the link followed, with the first notices sent
function started(userId) {
    password(userId)
    const token = linkIn(ask()[0], "start")
    capture.clear()
    const out = call("start#CustomerRecovery", {token, siteId: SITE})
    assert(out.started === true, "the link starts the recovery")
    const sent = mails()
    capture.clear()
    return {token, sent, cancel: linkIn(sent[0], "cancel")}
}

feature("a customer's link goes to the account's address after the right password alone, and starts nothing by itself", {
    when() {
        clean()
        ec.user.logoutUser()
        const nobody = ask().length
        const staff = (password(KIM), ask().length)
        capture.clear()
        password(CASS)
        const sent = ask()
        const token = linkIn(sent[0], "start")
        const before = latest(CASS)
        const elsewhere = call("start#CustomerRecovery", {token, siteId: "another-site"})
        const guessed = call("start#CustomerRecovery", {token: "x".repeat(64), siteId: SITE})
        const waits = latest(CASS)
        const first = call("start#CustomerRecovery", {token, siteId: SITE})
        const again = call("start#CustomerRecovery", {token, siteId: SITE})
        // more asked for meanwhile: one is open
        const more = (capture.clear(), mails(), capture.clear(), password(CASS), ask().length)
        return {nobody, staff, sent, token, before, elsewhere, guessed, waits, first, again, more, off: withConf("user-facade/factor-recovery@customer-enabled", "false", () => {
            password(COLE)
            return ask().length
        })}
    },
    then({nobody, staff, sent, token, before, elsewhere, guessed, waits, first, again, more, off}) {
        nobody == 0
        // an account in a group signs in to the applications: an administrator recovers it
        staff == 0
        sent.length == 1
        sent[0].to == "frecspec.cass@example.com"
        sent[0].text.includes(PAGE + "?start=")
        token.length == 64
        before.linkHash != token
        elsewhere.started == false
        guessed.started == false
        waits.startedDate == null
        first.started == true
        first.waitHours == 72
        again.started == false
        more == 0
        off == 0
    }
})

feature("a customer waits three days with two notices to every address of theirs, and a server that was down gives the last day in full", {
    when() {
        clean()
        make("moqui.security.UserAuthcFactor", {factorId: CASS + "_MAIL", userId: CASS, factorTypeEnumId: "UafEmail", factorOption: "cass.other@example.com",
            fromDate: ec.user.nowTimestamp, needsValidation: "N"})
        make("moqui.security.UserAuthcFactor", {factorId: CASS + "_NEW", userId: CASS, factorTypeEnumId: "UafEmail", factorOption: "unproved@example.com",
            fromDate: ec.user.nowTimestamp, needsValidation: "Y"})
        const start = Date.now()
        const {sent: first} = started(CASS)
        const usable = ec.user.timestampMillis(latest(CASS).usableDate) - start
        const early = advance(CASS)
        const tooSoon = (password(CASS), call("use#RecoveryCode", {code: "1111 1111 1111 1111", siteId: SITE}))
        ec.user.setEffectiveTime(start)
        // the job did not run for four days: the second notice comes now, and the code a day after it
        const late = advance(CASS, 96)
        const moved = (ec.user.timestampMillis(latest(CASS).usableDate) - start) / HOUR
        const between = advance(CASS, 23)
        const code = advance(CASS, 2)
        const repeated = advance(CASS)
        const row = latest(CASS)
        const good = (ec.user.timestampMillis(row.expireDate) - Number(ec.user.nowTimestamp)) / HOUR
        const given = codeIn(code[0])
        password(CASS)
        const elsewhere = call("use#RecoveryCode", {code: given, siteId: "another-site"})
        const nowhere = call("use#RecoveryCode", {code: given})
        const here = call("use#RecoveryCode", {code: given, siteId: SITE})
        const enrolment = call("get#Enrolment", {issuer: "Spec site"})
        ec.user.setEffectiveTime(null)
        return {first, usable, early, tooSoon, late, moved, between, code, repeated, row, good, given, elsewhere, nowhere, here, enrolment}
    },
    then({first, usable, early, tooSoon, late, moved, between, code, repeated, row, good, given, elsewhere, nowhere, here, enrolment}) {
        first.map(mail => mail.to).sort() == ["cass.other@example.com", "frecspec.cass@example.com"]
        first.every(mail => linkIn(mail, "cancel").length == 64)
        Math.round(usable / 3600000) == 72
        early.length == 0
        tooSoon.opened == false
        late.map(mail => mail.to).sort() == ["cass.other@example.com", "frecspec.cass@example.com"]
        linkIn(late[0], "cancel") == linkIn(first[0], "cancel")
        Math.round(moved) == 120
        between.length == 0
        // the code goes to the account's address alone
        code.map(mail => mail.to) == ["frecspec.cass@example.com"]
        given.length == 19
        repeated.length == 0
        row.statusId == "FrecReady"
        row.codeHash.startsWith("$argon2id$")
        Math.round(good) == 24
        elsewhere.opened == false
        nowhere.opened == false
        here.opened == true
        enrolment.qrUri.includes("Spec%20site")
    },
    cleanup() { ec.user.setEffectiveTime(null) }
})

feature("a recovery ends by #name", {
    where: [
        {name: "a notice's Cancel link, with nobody signed in", end: ({cancel}) => (ec.user.logoutUser(), call("cancel#ByLink", {token: cancel})), reason: "Cancel link"},
        {name: "a sign-in with the old factor", end: () => (password(COLE), call("org.moqui.impl.UserServices.validate#UserAuthcFactorCode",
            {userId: COLE, code: app.code(SECRETS[COLE]), countFailure: true})), reason: "its own second factor"},
        {name: "another address", end: () => (change(COLE, {emailAddress: "thief@example.com"}), advance(COLE)), reason: "address or password"},
        {name: "another password", end: () => (change(COLE, {passwordSetDate: Date.now() + 1000}), advance(COLE)), reason: "address or password"},
        {name: "the account's end", end: () => (change(COLE, {disabled: "Y", disabledDateTime: null}), advance(COLE)), reason: "closed"},
        {name: "access given to the applications", end: () => (make("moqui.security.UserGroupMember", {userGroupMemberId: P + "COLE_IN",
            userGroupId: P + "STAFF", userId: COLE, fromDate: Date.now() + 86400000}), advance(COLE)), reason: "an administrator"}
    ],
    when({end}) {
        clean()
        const recovery = started(COLE)
        const open = latest(COLE).statusId
        end(recovery)
        const row = latest(COLE)
        return {open, row, sent: advance(COLE, 200), restarted: call("start#CustomerRecovery", {token: recovery.token, siteId: SITE}).started}
    },
    then({open, row, sent, restarted, reason}) {
        open == "FrecRequested"
        row.statusId == "FrecCancelled"
        row.closedReason.includes(reason)
        row.cancelToken == null
        row.cancelHash == null
        sent.length == 0
        restarted == false
    },
    cleanup() {
        ec.user.setEffectiveTime(null)
        sys(() => ec.entity.find("moqui.security.UserGroupMember").condition("userId", COLE).deleteAll())
        change(COLE, {passwordSetDate: Date.now()})
    }
})

feature("three links a week go out, and the last still works for the owner", {
    when() {
        clean()
        password(COLE)
        const tokens = [1, 2, 3, 4].map(() => {
            capture.clear()
            return linkIn(ask()[0], "start")
        })
        return {tokens, first: call("start#CustomerRecovery", {token: tokens[0], siteId: SITE}), rows: list("moqui.security.FactorRecovery", {userId: COLE}).length}
    },
    then({tokens, first, rows}) {
        tokens.map(token => token.length) == [64, 64, 64, 0]
        first.started == true
        rows == 3
    }
})
