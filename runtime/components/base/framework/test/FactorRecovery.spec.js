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
const use = code => call("use#RecoveryCode", {code})
const app = ec.resource.script("component://framework/test/Authenticator.js")
const SECRETS = {}
// a new week for the limits with nothing open, and each person's one authenticator; the administrators sign in by password
function clean() {
    ec.user.logoutUser()
    ec.factory.waitWorkerPoolEmpty(50)
    capture.clear()
    sys(() => {
        ec.entity.find("moqui.security.FactorRecovery").condition("userId", "in", PEOPLE).deleteAll()
        takeBack()
        for (const userId of PEOPLE) {
            ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
            SECRETS[userId] = ec.user.totpSecret()
            if (![ANA, LEE, BO].includes(userId)) make("moqui.security.UserAuthcFactor", {factorId: userId + "_TOTP", userId, factorTypeEnumId: "UafTotp", factorOption: SECRETS[userId],
                fromDate: ec.user.nowTimestamp, needsValidation: "N"})
            change(userId, {successiveFailedLogins: 0, disabled: "N", disabledDateTime: null, emailAddress: username(userId) + "@example.com", passwordSetDate: Date.now() - 24 * HOUR})
        }
    })
}

const KINDS = ["LINK", "NOTICE", "CODE", "DONE"], HOST = "frecspec-staff.example.com"
// a From address and a mail server that sends (nothing leaves: MailCapture), without which no recovery is mailed
const setTemplate = (kind, fields) => sys(() => {
    const row = ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", "FACTOR_RECOVERY_" + kind).one()
    row.setFields(fields, true, null, null)
    row.update()
})
const setMail = on => {
    make("moqui.basic.email.EmailServer", {emailServerId: P + "RELAY", smtpHost: "relay.example.com", disabled: "N"})
    for (const kind of KINDS)
        setTemplate(kind, on ? {fromAddress: "accounts@example.com", emailServerId: P + "RELAY", webHostName: HOST} : {fromAddress: "", emailServerId: "SYSTEM", webHostName: ""})
}
// access that a test gave besides, and the history of the access it took away
const EXTRA = P + "X_"
function give(userId, group, fields = {}) {
    // a holder gives a sealed permission, and is signed out again
    if (group === "SEALED") login("john.doe")
    make("moqui.security.UserGroupMember", {userGroupMemberId: EXTRA + userId, userGroupId: P + group, userId, fromDate: 0, thruDate: null, ...fields})
    if (group === "SEALED") ec.user.logoutUser()
}
const takeBack = () => sys(() => {
    ec.entity.find("moqui.security.UserGroupMember").condition("userGroupMemberId", "like", EXTRA + "%").deleteAll()
    ec.entity.find("moqui.security.AuthzHistory").condition("pkText", "like", "%" + P + "%").deleteAll()
})

spec({
    setupSpec() {
        // the least cost of a hash: the spec makes and checks some sixty
        setConf("user-facade/password@argon2-memory-kib", "19456")
        setConf("user-facade/password@argon2-passes", "2")
        // the administrators here are of no organization (Mantle's scope is its spec's: party/StaffIdentity)
        setConf("user-facade/factor-recovery@approver-scope-service", "")
        // a holder of the sealed permission grants it
        login("john.doe")
        capture.enable()
        setMail(true)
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
            // the administrators' group may call the user services, as an administration screen's grant lets them
            make("moqui.security.ArtifactGroup", {artifactGroupId: P + "USERS", description: "Recovery spec user services"})
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: P + "USERS", artifactName: "org\\.moqui\\.impl\\.UserServices\\..*", nameIsPattern: "Y",
                artifactTypeEnumId: "AT_SERVICE", inheritAuthz: "Y"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: P + "USERS", userGroupId: P + "ADMINS", artifactGroupId: P + "USERS", authzTypeEnumId: "AUTHZT_ALWAYS",
                authzActionEnumId: "AUTHZA_ALL"})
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
        setMail(false)
        sys(() => {
            for (const userId of PEOPLE) {
                ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
                ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
            }
            takeBack()
            for (const entity of ["ArtifactAuthz", "ArtifactGroupMember", "ArtifactGroup"])
                ec.entity.find("moqui.security." + entity).condition("artifactGroupId", P + "USERS").deleteAll()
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
        linkIn(sent[0], "cancelToken").length > 30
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

feature("the code works beside the password alone, for its account, until it made one new factor, whose first code ends the old one and every other session", {
    when() {
        clean()
        make("moqui.security.UserAppPassword", {appPasswordId: P + "APP", userId: KIM, name: "Mail", scope: "dav", passwordHash: "frecspec-app",
            createdDate: ec.user.nowTimestamp, revokedDate: null})
        // a browser somewhere else, signed in to the account
        make("moqui.server.Visit", {visitId: P + "VISIT", userId: KIM, fromDate: ec.user.nowTimestamp, thruDate: null})
        make("moqui.server.HttpSession", {sessionId: P + "SESSION", userId: KIM, visitId: P + "VISIT", sessionToken: "frecspec-token"})
        const elsewhere = () => list("moqui.server.HttpSession", {sessionId: P + "SESSION"}).length
        as(ANA)
        const {recoveryCode: code} = call("reveal#StaffCode", {factorRecoveryId: request(KIM).factorRecoveryId})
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
        // the page closed: the password and the same code open it again, with another secret
        password(KIM)
        const closedPage = call("get#Enrolment")
        const reopened = use(code)
        const second = call("get#Enrolment")
        // the code given again in another session: this one sets up nothing, with its own secret or the other's
        const other = {attemptHash: "another-session", newFactorOption: ec.user.totpSecret()}
        const mine = latest(KIM)
        const mark = fields => sys(() => {
            const row = ec.entity.find("moqui.security.FactorRecovery").condition("factorRecoveryId", mine.factorRecoveryId).one()
            row.setFields(fields, true, null, null)
            row.update()
        })
        mark(other)
        const replaced = [call("get#Enrolment"), ...[second.qrSecret, other.newFactorOption].map(secret => call("confirm#Enrolment", {code: app.code(secret)}))]
        mark({attemptHash: mine.attemptHash, newFactorOption: mine.newFactorOption})
        const signedInBefore = elsewhere()
        const firstSecret = call("confirm#Enrolment", {code: app.code(enrolment.qrSecret)})
        const done = call("confirm#Enrolment", {code: app.code(second.qrSecret)})
        const user = ec.user.userId
        const after = factorsOf(KIM)
        password(KIM)
        const again = use(code)
        const appEnded = list("moqui.security.UserAppPassword", {appPasswordId: P + "APP"})[0].revokedDate != null
        // the date after which an SSH connection signed in by the password before it ends
        const accessEnded = list("moqui.security.UserAccount", {userId: KIM})[0].accessEndedDate != null
        return {noPassword, signedIn, otherAccount, passwordAlone, wrong, counted, opened, session, enrolment, wrongApp, kept, closedPage, reopened, second, replaced, accessEnded,
            signedInBefore, signedInAfter: elsewhere(), firstSecret, done, user, after, again, appEnded, row: latest(KIM), sent: mails().map(mail => mail.subject)}
    },
    then({noPassword, signedIn, otherAccount, passwordAlone, wrong, counted, opened, session, enrolment, wrongApp, kept, closedPage, reopened, second, replaced, accessEnded,
        signedInBefore, signedInAfter, firstSecret, done, user, after, again, appEnded, row, sent}) {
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
        closedPage.open == false
        reopened.opened == true
        second.open == true
        second.qrSecret != enrolment.qrSecret
        replaced[0].open == false
        replaced[1].signInAgain == true
        replaced[2].signInAgain == true
        firstSecret.confirmed == false
        signedInBefore == 1
        signedInAfter == 0
        done.confirmed == true
        done.signedIn == true
        user == KIM
        after.length == 1
        after[0].factorId != KIM + "_TOTP"
        after[0].factorTypeEnumId == "UafTotp"
        again.opened == false
        appEnded && accessEnded
        row.statusId == "FrecUsed"
        row.codeHash == null
        row.newFactorOption == null
        row.cancelToken == null
        sent.includes("The second factor of your account was replaced")
    }
})

// what moqui operator does (operatorCall: ec.user.operatorUid), and a refusal as its answer
const operator = (name, parameters) => {
    try { return operatorCall(RECOVERY + name, parameters, 0) } catch (err) { return {errors: String(err.message || err)} }
}
// the only administrators of the server are the spec's
const alone = run => {
    const others = list("moqui.security.UserGroupPermission", {userPermissionId: "ADMIN_IDENTITY_MANAGE"}).filter(row => !row.thruDate && !row.userGroupId.startsWith(P))
    const end = thruDate => sys(() => others.forEach(row => { row.set("thruDate", thruDate); row.update() }))
    end(1000)
    try { return run() } finally { end(null) }
}

feature("an account with a sealed permission needs a second administrator: not who asked, not without the permission, and nobody in their name", {
    when() {
        clean()
        as(LEE)
        const asked = request(HEAD)
        const id = {factorRecoveryId: asked.factorRecoveryId}
        const early = call("reveal#StaffCode", id)
        const self = call("approve#StaffRecovery", id)
        const waiting = operator("find#WaitingApprovals").recoveryList
        const operatorBeside = operator("approve#ByOperator", id)
        as(ANA)
        const without = call("approve#StaffRecovery", id)
        // a job under the second administrator's name, with authorization off: they signed in to nothing
        as(BO, false)
        const stale = call("approve#StaffRecovery", id)
        const byJob = ec.service.sync().name(RECOVERY + "approve#StaffRecovery").parameters(id).disableAuthz().call()
        ec.message.clearAll()
        // the approval may come after a weekend
        ec.user.setEffectiveTime(Date.now() + 60 * HOUR)
        as(BO)
        const approved = call("approve#StaffRecovery", id)
        const byOther = call("reveal#StaffCode", id)
        as(LEE)
        const shown = call("reveal#StaffCode", id)
        return {asked, early, self, waiting: Array.from(waiting).find(row => row.factorRecoveryId === asked.factorRecoveryId), operatorBeside, without, stale, byJob,
            approved, byOther, shown}
    },
    then({asked, early, self, waiting, operatorBeside, without, stale, byJob, approved, byOther, shown}) {
        asked.approvalRequired == true
        asked.operatorApproves == false
        asked.personTold == true
        early.reasonCode == "APPROVAL_REQUIRED"
        early.recoveryCode == null
        self.reasonCode == "SECOND_ADMINISTRATOR"
        waiting.username == "frecspec.head"
        Array.from(waiting.approvers).includes("frecspec.bo")
        !Array.from(waiting.approvers).includes("frecspec.lee")
        !Array.from(waiting.approvers).includes("frecspec.ana")
        // who could is said to the operator
        operatorBeside.reasonCode == "SECOND_ADMINISTRATOR"
        operatorBeside.reason.includes("frecspec.bo")
        without.reasonCode == "IDENTITY_PRIVILEGED"
        stale.reasonCode == "reauthRequired"
        byJob.reasonCode == "reauthRequired"
        approved.applied == true
        byOther.reasonCode == "NOT_REQUESTER"
        shown.recoveryCode.length == 19
    },
    cleanup() { ec.user.setEffectiveTime(null) }
})

feature("moqui operator approves or starts one only where no administrator could, and nothing but its command is moqui operator", {
    when() {
        clean()
        return alone(() => {
            as(LEE)
            const asked = request(HEAD)
            const id = {factorRecoveryId: asked.factorRecoveryId}
            const start = {username: username(LEE), verifyMethodEnumId: "FvmVideoCall", verifyNote: "Showed their passport"}
            make("moqui.security.UserAuthcFactor", {factorId: LEE + "_TOTP", userId: LEE, factorTypeEnumId: "UafTotp", factorOption: SECRETS[LEE],
                fromDate: ec.user.nowTimestamp, needsValidation: "N"})
            const names = [["find#WaitingApprovals", {}], ["approve#ByOperator", {...id, operator: "uid 0"}], ["start#ByOperator", {...start, operator: "uid 0"}]]
            const byAdministrator = names.map(([name, parameters]) => call(name, parameters).errors)
            // as a job has it: nobody signed in, authorization off
            ec.user.logoutUser()
            const byJob = names.map(([name, parameters]) => call(name, parameters).errors)
            const beside = [operator("approve#ByOperator", id), operator("start#ByOperator", start)]
            // the second administrator's account is closed: LEE is the only one
            change(BO, {disabled: "Y", disabledDateTime: null})
            const approved = operator("approve#ByOperator", id)
            const unverified = operator("start#ByOperator", {...start, verifyNote: ""})
            mails()
            capture.clear()
            const started = operator("start#ByOperator", start)
            const row = latest(LEE)
            const sent = mails()
            password(LEE)
            const used = use(started.recoveryCode)
            return {byAdministrator, byJob, beside, approved, approval: latest(HEAD), unverified, started, row, sent, used,
                audit: list("moqui.entity.EntityAuditLog", {changedEntityName: "moqui.security.UserAccount", pkPrimaryValue: LEE, changedFieldName: "factorRecovery"})}
        })
    },
    then({byAdministrator, byJob, beside, approved, approval, unverified, started, row, sent, used, audit}) {
        byAdministrator.every(errors => errors.includes("Only moqui operator"))
        byJob.every(errors => errors.includes("Only moqui operator"))
        beside[0].reasonCode == "SECOND_ADMINISTRATOR"
        beside[1].reasonCode == "ADMINISTRATOR"
        beside[1].reason.includes("frecspec.bo")
        approved.applied == true
        approval.approvedByOperator == "uid 0"
        unverified.reasonCode == "VERIFY_NOTE"
        started.applied == true
        started.personTold == true
        row.requestedByOperator == "uid 0"
        row.approvedByOperator == "uid 0"
        !JSON.stringify(row).replace(/ /g, "").includes(started.recoveryCode.replace(/ /g, ""))
        audit.some(line => line.changeReason === "Showed their passport" && line.newValueText.includes("moqui operator"))
        sent.map(mail => mail.to) == ["frecspec.lee@example.com"]
        linkIn(sent[0], "cancelToken").length == 64
        used.opened == true
    },
    cleanup() { change(BO, {disabled: "N"}) }
})

// Ending the access first is the way around the second administrator that needs nobody else.
feature("access that ended lately, whatever its dates say now, or that begins later, still needs the second administrator", {
    when() {
        clean()
        const accesses = {
            "ended a moment ago": () => give(KIM, "SEALED", {thruDate: Date.now() - 1000}),
            "its end dated back": () => give(KIM, "SEALED", {thruDate: Date.now() - 90 * 24 * HOUR}),
            "from next month": () => give(KIM, "SEALED", {fromDate: Date.now() + 30 * 24 * HOUR}),
            "deleted": () => (give(KIM, "SEALED"), sys(() => ec.entity.find("moqui.security.UserGroupMember").condition("userGroupMemberId", EXTRA + KIM).one().delete()))
        }
        const asked = {}, without = {}
        for (const [name, access] of Object.entries(accesses)) {
            sys(() => ec.entity.find("moqui.security.FactorRecovery").condition("userId", KIM).deleteAll())
            takeBack()
            access()
            as(LEE)
            const {factorRecoveryId, approvalRequired} = request(KIM)
            asked[name] = approvalRequired
            as(ANA)
            without[name] = call("approve#StaffRecovery", {factorRecoveryId}).reasonCode
        }
        return {asked, without}
    },
    then({asked, without}) {
        Object.values(asked) == [true, true, true, true]
        // who holds less than the account did is no second administrator
        Object.values(without) == ["IDENTITY_PRIVILEGED", "IDENTITY_PRIVILEGED", "IDENTITY_PRIVILEGED", "IDENTITY_PRIVILEGED"]
    }
})

// The control is the feature above that uses a code: the same steps with nothing changed.
feature("a code is taken only while the account is as it was, for an hour: #name", {
    where: [
        {name: "another address", then: () => change(KIM, {emailAddress: "thief@example.com"}), row: "address or password"},
        {name: "another password", then: () => change(KIM, {passwordSetDate: Date.now()}), row: "address or password"},
        {name: "access that nobody approved", then: () => give(KIM, "SEALED"), row: "no second administrator approved"},
        {name: "an hour later", then: () => ec.user.setEffectiveTime(Date.now() + 61 * 60000), row: "the code was not used"},
        // the setting up that the code opened in its time goes on, but the code opens no other
        {name: "an hour later, given before", then: code => {
            ec.user.setEffectiveTime(Date.now() + 40 * 60000)
            password(KIM)
            assert(use(code).opened === true, "the code is good for an hour")
            ec.user.setEffectiveTime(Date.now() + 61 * 60000)
        }, end: 91, row: "no new factor was set up"}
    ],
    when({then: changed, end}) {
        clean()
        as(ANA)
        const id = {factorRecoveryId: request(KIM).factorRecoveryId}
        const {recoveryCode} = call("reveal#StaffCode", id)
        changed(recoveryCode)
        password(KIM)
        const used = use(recoveryCode)
        if (end) ec.user.setEffectiveTime(Date.now() + end * 60000)
        call("advance#Recovery", id)
        return {recoveryCode, used, closed: latest(KIM)}
    },
    then({recoveryCode, used, closed, row}) {
        recoveryCode.length == 19
        used.opened == false
        closed.closedReason.includes(row)
        closed.codeHash == null
    },
    cleanup() { ec.user.setEffectiveTime(null) }
})

feature("a recovery whose time is over is in nobody's way, and an account has three by administrators in a week", {
    when() {
        clean()
        as(ANA)
        const first = request(KIM)
        const twice = request(KIM)
        // the job did not run since
        ec.user.setEffectiveTime(Date.now() + 73 * HOUR)
        as(ANA)
        const late = call("reveal#StaffCode", {factorRecoveryId: first.factorRecoveryId})
        const more = [2, 3, 4].map(() => {
            const asked = request(KIM)
            if (asked.applied) call("cancel#Recovery", {factorRecoveryId: asked.factorRecoveryId})
            return asked
        })
        return {first, twice, late, more}
    },
    then({first, twice, late, more}) {
        first.applied == true
        twice.reasonCode == "RECOVERY_OPEN"
        late.reasonCode == "RECOVERY_ENDED"
        more.map(asked => asked.reasonCode || "started") == ["started", "started", "RECOVERY_LIMIT"]
    },
    cleanup() { ec.user.setEffectiveTime(null) }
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
        const made = userId => tries.map(([name, parameters]) => {
            const out = on(name, {userId, ...parameters, ...(parameters.factorId ? {factorId: userId + "_TOTP"} : {})})
            return out.singleUseCodes || out.code || out.factorId || out.qrSecret || null
        })
        const kim = made(KIM)
        const factors = factorsOf(KIM).map(row => row.factorId)
        // the control: the same administrator adds one to an account that has none, so nothing else refuses them
        sys(() => ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", CASS).deleteAll())
        return {kim, factors, cass: made(CASS), added: factorsOf(CASS).length}
    },
    then({kim, factors, cass, added}) {
        kim.every(made => made == null)
        factors == [KIM + "_TOTP"]
        cass.slice(1).some(made => made != null)
        added > 0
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
    const token = linkIn(ask()[0], "startToken")
    capture.clear()
    const out = call("start#CustomerRecovery", {token, siteId: SITE})
    assert(out.started === true, "the link starts the recovery")
    const sent = mails()
    capture.clear()
    return {token, sent, cancel: linkIn(sent[0], "cancelToken")}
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
        const token = linkIn(sent[0], "startToken")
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
        sent[0].text.includes(PAGE + "?startToken=")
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
        // the account was given access since: its administrators recover it now
        give(CASS, "STAFF")
        const given2 = call("confirm#Enrolment", {code: app.code(enrolment.qrSecret, Number(ec.user.nowTimestamp))})
        password(CASS)
        const staffNow = call("use#RecoveryCode", {code: given, siteId: SITE})
        ec.user.setEffectiveTime(null)
        return {given2, staffNow, first, usable, early, tooSoon, late, moved, between, code, repeated, row, good, given, elsewhere, nowhere, here, enrolment}
    },
    then({given2, staffNow, first, usable, early, tooSoon, late, moved, between, code, repeated, row, good, given, elsewhere, nowhere, here, enrolment}) {
        first.map(mail => mail.to).sort() == ["cass.other@example.com", "frecspec.cass@example.com"]
        first.every(mail => linkIn(mail, "cancelToken").length == 64)
        Math.round(usable / 3600000) == 72
        early.length == 0
        tooSoon.opened == false
        late.map(mail => mail.to).sort() == ["cass.other@example.com", "frecspec.cass@example.com"]
        linkIn(late[0], "cancelToken") == linkIn(first[0], "cancelToken")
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
        given2.confirmed == false
        given2.signInAgain == true
        staffNow.opened == false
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
        {name: "access given to the applications", end: () => (give(COLE, "STAFF", {fromDate: Date.now() + 24 * HOUR}), advance(COLE)), reason: "an administrator"}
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
        takeBack()
    }
})

feature("three links a week go out, and the last still works for the owner", {
    when() {
        clean()
        password(COLE)
        const tokens = [1, 2, 3, 4].map(() => {
            capture.clear()
            return linkIn(ask()[0], "startToken")
        })
        return {tokens, first: call("start#CustomerRecovery", {token: tokens[0], siteId: SITE}), rows: list("moqui.security.FactorRecovery", {userId: COLE}).length}
    },
    then({tokens, first, rows}) {
        tokens.map(token => token.length) == [64, 64, 64, 0]
        first.started == true
        rows == 3
    }
})

feature("the wait goes on only from a notice that reached the account, and without a way to send its mails a site offers no recovery", {
    when() {
        clean()
        ec.user.setEffectiveTime(Date.now())
        started(COLE)
        // the second notice cannot be sent when it is due
        setTemplate("NOTICE", {fromAddress: ""})
        ec.user.setEffectiveTime(Number(ec.user.nowTimestamp) + 49 * HOUR)
        const failed = call("advance#Recovery", {factorRecoveryId: latest(COLE).factorRecoveryId})
        const waits = latest(COLE)
        const offered = call("get#Enrolment", {pageUrl: PAGE}).customersMay
        password(CASS)
        const none = ask().length
        as(ANA)
        const staff = request(KIM)
        mails()
        capture.clear()
        setTemplate("NOTICE", {fromAddress: "accounts@example.com"})
        // a day after its time: the code is a day away again
        const sent = advance(COLE, 24)
        return {failed, waits, offered, none, staff, sent, early: advance(COLE, 23), code: advance(COLE, 2), offers: call("get#Enrolment", {pageUrl: PAGE}).customersMay}
    },
    then({failed, waits, offered, none, staff, sent, early, code, offers}) {
        failed.errors != ""
        waits.remindedDate == null
        waits.statusId == "FrecRequested"
        offered == false
        none == 0
        staff.applied == true
        staff.personTold == false
        sent.length == 1
        early.length == 0
        codeIn(code[0]).length == 19
        offers == true
    },
    cleanup() {
        ec.user.setEffectiveTime(null)
        setTemplate("NOTICE", {fromAddress: "accounts@example.com"})
    }
})

feature("a notice has no link to this machine's own name, and says what to do without one", {
    when() {
        clean()
        const {ownPageUrl} = ec.resource.script("component://framework/service/org/moqui/impl/FactorRecovery.js")
        const pages = [HOST, "127.0.0.1:8080", "shop.localhost", "localhost"].map(webHostName => (setTemplate("NOTICE", {webHostName}), sys(() => ownPageUrl())))
        as(ANA)
        request(KIM)
        return {pages, sent: mails()}
    },
    then({pages, sent}) {
        pages == ["https://" + HOST + "/FactorRecovery", null, null, null]
        sent.length == 1
        linkIn(sent[0], "cancelToken") == ""
        !sent[0].text.includes("https://")
        sent[0].text.includes("tell your administrators")
    },
    cleanup() { setTemplate("NOTICE", {webHostName: HOST}) }
})

// The jobs were in a file that no list named: a server had them only when it was loaded another way.
feature("a new server has the jobs of recoveries and public accounts, and its conf names every data file of the framework", {
    when() {
        const location = "component://framework/"
        const conf = ec.resource.getLocationText(location + "conf/MoquiDefaultConf.xml", false)
        const files = Array.from(ec.resource.getLocationReference(location + "data").getDirectoryEntries()).map(entry => entry.getFileName()).filter(name => name.endsWith(".xml"))
        return {files, unnamed: files.filter(name => !conf.includes(`<load-data location="${location}data/${name}"`)),
            jobs: ["factor_recoveries", "public_account_cleanup"].map(jobName => list("moqui.service.job.ServiceJob", {jobName})[0]?.paused)}
    },
    then({files, unnamed, jobs}) {
        files.length > 10
        unnamed == []
        jobs == ["N", "N"]
    }
})
