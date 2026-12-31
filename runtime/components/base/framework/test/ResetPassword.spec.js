// The security proof of OWASP ASVS 5.0.0 v5.0.0-6.4.1 (docs/security/proofs/V6-Authentication.md), in-process: the
// password the system makes, reset#Password's reset password (ec.user.randomString(22): 22 URL-safe base64
// characters from the operating system's random source, getrandom, so 132 bits, v5.0.0-11.5.1), is random, mailed and
// kept only as its argon2 hash, signs nobody in (update#Password alone takes it, as the old password), is taken once (a
// password change clears it), and is refused once older than user-facade/password@email-expire-hours (48 by default).
// The reset password is read from the mail capture, which needs a from address on the PASSWORD_RESET template: the spec
// sets one and puts the template back after. The in-date check alone is in crates/moqui-core/src/user/login_tests.rs.
// One mailed before another stays good for its own time, with at most three in date, and a change deletes them all.
// Nor does a reset password become the new password: update#PasswordInternal refuses it, as the current password and
// those in the history.
// Beside them stands a sign-in code (issue#SignInCode, impl/SignInCode.js): made by another user, shown once and mailed to
// nobody, good for one change and fifteen minutes; neither it nor the mailed ones stand in the other's way, and the account is
// told in the application who made it. None is made for an account with access its maker lacks or one that is closed, nor where
// user-facade/password@sign-in-codes is off, and one ends with its maker's account.
// Run: ./moq test framework --spec ResetPassword
const ONCE = "RESETPW_SPEC_ONCE"
const LATE = "RESETPW_SPEC_LATE"
const SAME = "RESETPW_SPEC_SAME"
const AGAIN = "RESETPW_SPEC_AGAIN"
const CODE = "RESETPW_SPEC_CODE"
const MAKER = "RESETPW_SPEC_MAKER"
// a reset password as one could come out of randomString(22) that the password rules
// take, so only the reset password check can refuse it as the new password
const PROBE_RESET = "Qz7_lagoonK-41xWvTb9mE"
const PASSWORD = "Lagoon-quartz-9!"
const NEW_PASSWORD = "Lagoon-quartz-10!"
const NEWER_PASSWORD = "Lagoon-quartz-11!"
const USER = "org.moqui.impl.UserServices."
const REFUSED = "Password could not be updated with the information provided."
const EXPIRE_HOURS = "user-facade/password@email-expire-hours"
const CODES_MADE = "user-facade/password@sign-in-codes"
const capture = ec.factory.getTool("MailCapture")
// the PASSWORD_RESET template's from address before the spec, and the reset password mailed to each account
let templateFrom = null
const mailed = {}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
const email = (userId) => username(userId) + "@example.com"
const account = (userId) => sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one())
const matches = (plain, stored) => ec.user.passwordsMatch(plain, stored, "argon2", "", false)
function run(name, parameters) {
    let out = {}
    try {
        out = ec.service.sync().name(USER + name).parameters(parameters).call() || {}
    } catch (err) {
        out = {thrown: String(err.message || err)}
    }
    const said = [...ec.message.messages, ...ec.message.errors].join(" | ")
    ec.message.clearAll()
    return Object.assign({said}, out)
}
const change = (userId, oldPassword, newPassword) => run("update#Password", {username: username(userId), oldPassword,
    newPassword, newPasswordVerify: newPassword})
function makeUser(userId) {
    sys(() => {
        let row = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
        if (row == null) {
            row = ec.entity.makeValue("moqui.security.UserAccount")
            row.setFields({userId, username: username(userId), userFullName: "Reset " + userId.slice(-4), emailAddress: email(userId)},
                true, null, null)
            row.create()
        }
        row.setFields({currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2", passwordSalt: "",
            passwordBase64: "N", successiveFailedLogins: 0, disabled: "N", disabledDateTime: null, requirePasswordChange: "N",
            resetPassword: null, resetPasswordSetDate: null}, true, null, null)
        row.update()
        ec.entity.find("moqui.security.UserPasswordHistory").condition("userId", userId).deleteAll()
        ec.entity.find("moqui.security.UserResetPassword").condition("userId", userId).deleteAll()
        ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
    })
}
const find = (entity, conditions) => sys(() => Array.from(ec.entity.find(entity).condition(conditions).useCache(false).list()))
// a sign-in code for the account by MAKER, as a service calls that asked who may; then nobody is signed in
function byMaker(service, userId = CODE, checked = true) {
    ec.user.internalLoginUser(username(MAKER))
    const out = checked ? sys(() => run(service, {userId})) : run(service, {userId})
    ec.user.logoutUser()
    return out
}
const codeRows = () => find("moqui.security.UserResetPassword", {userId: CODE}).filter((row) => row.issuedByUserId)
// the open code as if its time had passed: its dates are not updated, so the row is made again
function passCode() {
    sys(() => {
        const row = codeRows()[0]
        const fields = {userId: CODE, resetPassword: row.resetPassword, fromDate: row.fromDate, issuedByUserId: MAKER,
            expireDate: new Date(Date.now() - 1000)}
        row.delete()
        const past = ec.entity.makeValue("moqui.security.UserResetPassword")
        past.setFields(fields, true, null, null)
        past.setSequencedIdPrimary()
        past.create()
    })
}
const told = () => find("moqui.security.user.NotificationMessageByUser", {userId: CODE, topic: "AccountSecurity"})
    .map((row) => String(row.messageJson)).filter((message) => message.includes("sign-in code"))
function setTemplateFrom(address) {
    sys(() => {
        const template = ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", "PASSWORD_RESET").one()
        template.set("fromAddress", address)
        template.update()
    })
}
// the reset password in the mail to the account, which reset#Password sends after it commits
function mailedTo(userId) {
    const deadline = Date.now() + 10000
    while (Date.now() < deadline) {
        const message = Array.from(capture.getMessages()).find((sent) => Array.from(sent.toList).includes(email(userId)))
        const found = message && /reset password has been set to: ([A-Za-z0-9_-]+)/.exec(`${message.bodyText} ${message.body}`)
        if (found) return found[1]
        sleep(20)
    }
    return null
}

spec({
    setupSpec() {
        makeUser(ONCE)
        makeUser(LATE)
        makeUser(SAME)
        makeUser(AGAIN)
        makeUser(CODE)
        makeUser(MAKER)
        templateFrom = sys(() => ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", "PASSWORD_RESET")
            .one().fromAddress)
        setTemplateFrom("accounts@reset-spec.example.test")
        // as an application that makes them turns them on
        setConf(CODES_MADE, "true")
        capture.enable()
        capture.clear()
    },
    cleanupSpec() {
        capture.reset()
        setTemplateFrom(templateFrom)
    }
})

feature("a reset password is 22 random characters, mailed, kept only as its argon2 hash, and signs nobody in", {
    when() {
        ec.user.logoutUser()
        const asked = [ONCE, LATE].map((userId) => run("reset#Password", {username: username(userId)}))
        for (const userId of [ONCE, LATE]) mailed[userId] = mailedTo(userId)
        const stored = account(ONCE)
        const signedIn = ec.user.loginUser(username(ONCE), mailed[ONCE])
        ec.message.clearAll()
        if (signedIn) ec.user.logoutUser()
        return {asked, once: mailed[ONCE], late: mailed[LATE], stored, signedIn, after: account(ONCE)}
    },
    then({asked, once, late, stored, signedIn, after}) {
        asked.every((out) => out.said.includes("a reset password was sent"))
        /^[A-Za-z0-9_-]{22}$/.test(once)
        /^[A-Za-z0-9_-]{22}$/.test(late)
        once != late
        stored.resetPassword.startsWith("$argon2id$")
        !stored.resetPassword.includes(once)
        matches(once, stored.resetPassword)
        !matches(late, stored.resetPassword)
        stored.resetPasswordSetDate != null
        signedIn == false
        matches(PASSWORD, after.currentPassword)
    }
})

feature("a reset password changes the password once, and the change clears it", {
    when() {
        ec.user.logoutUser()
        const first = change(ONCE, mailed[ONCE], NEW_PASSWORD)
        const changed = account(ONCE)
        const again = change(ONCE, mailed[ONCE], NEWER_PASSWORD)
        return {first, changed, again, after: account(ONCE)}
    },
    then({first, changed, again, after}) {
        first.updateSuccessful == true
        changed.resetPassword == null
        changed.resetPasswordSetDate == null
        matches(NEW_PASSWORD, changed.currentPassword)
        again.updateSuccessful != true
        again.said == REFUSED
        matches(NEW_PASSWORD, after.currentPassword)
    }
})

feature("a reset password older than email-expire-hours is refused, and taken while the setting keeps it in date", {
    when() {
        ec.user.logoutUser()
        // the reset of the first feature, as if made 49 hours ago
        sys(() => {
            const row = ec.entity.find("moqui.security.UserAccount").condition("userId", LATE).one()
            row.set("resetPasswordSetDate", new Date(Date.now() - 49 * 3600000))
            row.update()
        })
        const expired = withConf(EXPIRE_HOURS, "48", () => change(LATE, mailed[LATE], NEW_PASSWORD))
        const kept = account(LATE)
        const inDate = withConf(EXPIRE_HOURS, "72", () => change(LATE, mailed[LATE], NEW_PASSWORD))
        return {expired, kept, inDate, after: account(LATE)}
    },
    then({expired, kept, inDate, after}) {
        expired.updateSuccessful != true
        expired.said == REFUSED
        kept.resetPassword != null
        matches(PASSWORD, kept.currentPassword)
        inDate.updateSuccessful == true
        after.resetPassword == null
        matches(NEW_PASSWORD, after.currentPassword)
    }
})

feature("a reset password is not taken as the new password, only to set one of the user's own", {
    when() {
        ec.user.logoutUser()
        sys(() => {
            const row = ec.entity.find("moqui.security.UserAccount").condition("userId", SAME).one()
            row.setFields({resetPassword: ec.user.hashPassword(PROBE_RESET), resetPasswordSetDate: ec.user.nowTimestamp},
                true, null, null)
            row.update()
        })
        const same = change(SAME, PROBE_RESET, PROBE_RESET)
        const kept = account(SAME)
        const own = change(SAME, PROBE_RESET, NEW_PASSWORD)
        return {same, kept, own, after: account(SAME)}
    },
    then({same, kept, own, after}) {
        same.updateSuccessful != true
        same.said.includes("New password is the reset password that was sent")
        // refused before anything was written: the reset password stands, and the current password is unchanged
        matches(PROBE_RESET, kept.resetPassword)
        matches(PASSWORD, kept.currentPassword)
        // the control: the same reset password sets a password of the user's own
        own.updateSuccessful == true
        matches(NEW_PASSWORD, after.currentPassword)
        after.resetPassword == null
    }
})

feature("another email address ends the reset passwords mailed before it, and a new one goes to the new address", {
    when() {
        const update = (emailAddress) => sys(() => run("update#UserAccount", {userId: LATE, emailAddress}))
        sys(() => {
            const row = ec.entity.find("moqui.security.UserAccount").condition("userId", LATE).one()
            row.setFields({resetPassword: ec.user.hashPassword("Earlier-reset-word-1"), resetPasswordSetDate: ec.user.nowTimestamp}, true, null, null)
            row.update()
            const earlier = ec.entity.makeValue("moqui.security.UserResetPassword")
            earlier.setFields({userId: LATE, resetPassword: ec.user.hashPassword("Earlier-reset-word-2"), fromDate: ec.user.nowTimestamp}, true, null, null)
            earlier.setSequencedIdPrimary()
            earlier.create()
        })
        const moved = update("moved." + email(LATE))
        const stored = account(LATE)
        const left = sys(() => ec.entity.find("moqui.security.UserResetPassword").condition("userId", LATE).count())
        const asked = run("reset#Password", {username: username(LATE)})
        const after = account(LATE)
        const back = update(email(LATE))
        return {moved, stored, left, asked, after, back}
    },
    then({moved, stored, left, asked, after, back}) {
        moved.thrown == null
        stored.emailAddress.startsWith("moved.")
        stored.resetPassword == null
        stored.resetPasswordSetDate == null
        left == 0
        asked.thrown == null
        after.resetPassword != null
        back.thrown == null
    }
})

feature("each reset password mailed stays good for its own time, three are in date at most, and a change clears them", {
    when() {
        ec.user.logoutUser()
        const mails = () => Array.from(capture.getMessages()).filter((sent) => Array.from(sent.toList).includes(email(AGAIN)))
        const asked = []
        const counts = []
        for (let i = 0; i < 4; i++) {
            asked.push(run("reset#Password", {username: username(AGAIN)}))
            // sent by the worker pool once the reset commits: the fourth sends none
            ec.factory.waitWorkerPoolEmpty(50)
            counts.push(mails().length)
            // the next request comes past the interval between two
            sys(() => {
                const row = ec.entity.find("moqui.security.UserAccount").condition("userId", AGAIN).one()
                row.set("resetPasswordSetDate", new Date(Date.now() - (60 - i * 10) * 60000))
                row.update()
            })
        }
        const first = /reset password has been set to: ([A-Za-z0-9_-]+)/.exec(`${mails()[0].bodyText} ${mails()[0].body}`)[1]
        const changed = change(AGAIN, first, NEW_PASSWORD)
        return {asked, counts, changed, after: account(AGAIN),
            left: sys(() => ec.entity.find("moqui.security.UserResetPassword").condition("userId", AGAIN).count())}
    },
    then({asked, counts, changed, after, left}) {
        asked.every((out) => out.said == asked[0].said)
        counts.join() == "1,2,3,3"
        changed.updateSuccessful == true
        matches(NEW_PASSWORD, after.currentPassword)
        after.resetPassword == null
        left == 0
    }
})

feature("a sign-in code is made for another account by a service that asked who may, and shown once", {
    when() {
        const out = byMaker("issue#SignInCode")
        return {out, rows: codeRows(), signedIn: ec.user.loginUser(username(CODE), String(out.signInCode)),
            unasked: byMaker("issue#SignInCode", CODE, false), own: byMaker("issue#SignInCode", MAKER)}
    },
    then({out, rows, signedIn, unasked, own}) {
        /^(\d{4} ){3}\d{4}$/.test(out.signInCode)
        out.username == username(CODE)
        rows.length == 1
        matches(out.signInCode.replace(/ /g, ""), rows[0].resetPassword)
        rows[0].issuedByUserId == MAKER
        Math.abs(ec.user.timestampMillis(out.expireDate) - Date.now() - 15 * 60000) < 60000
        !JSON.stringify(find("moqui.entity.EntityAuditLog", {pkPrimaryValue: CODE})).replace(/ /g, "").includes(out.signInCode.replace(/ /g, ""))
        signedIn == false
        unasked.signInCode == null
        own.signInCode == null
    }
})

feature("no code is made for an account with access its maker lacks, for a closed one, or where codes are off", {
    when() {
        const codesOf = (userId) => find("moqui.security.UserResetPassword", {userId}).filter((row) => row.issuedByUserId).length
        // an administrator, whose groups the maker is not in
        const beyond = {out: byMaker("issue#SignInCode", "EX_JOHN_DOE"), codes: codesOf("EX_JOHN_DOE")}
        const setDisabled = (disabled) => sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", SAME)
            .updateAll({disabled, disabledDateTime: null}))
        setDisabled("Y")
        const closed = {out: byMaker("issue#SignInCode", SAME), codes: codesOf(SAME)}
        setDisabled("N")
        const off = {out: withConf(CODES_MADE, "false", () => byMaker("issue#SignInCode", SAME)), codes: codesOf(SAME)}
        return {beyond, closed, off, opened: byMaker("issue#SignInCode", SAME), why: ({out}) => `${out.thrown} ${out.said}`}
    },
    then({beyond, closed, off, opened, why}) {
        ![beyond, closed, off].some(({out, codes}) => out.signInCode || codes)
        why(beyond).includes("is not yours to make")
        why(closed).includes("That account is not available")
        why(off).includes("Sign-in codes are not used on this server")
        opened.signInCode.length == 19
    }
})

feature("a code ends with the account of who made it", {
    when() {
        const setMaker = (fields) => sys(() => {
            const row = ec.entity.find("moqui.security.UserAccount").condition("userId", MAKER).one()
            row.setFields(fields, true, null, null)
            row.update()
        })
        // as time passes, with no rule told of it
        const passEnd = () => {
            const wasOff = ec.artifactExecution.disableEntityEca()
            try {
                setMaker({terminateDate: new Date(Date.now() - 1000)})
            } finally {
                if (!wasOff) ec.artifactExecution.enableEntityEca()
            }
        }
        // its end date passes, which no update of the account says
        const {signInCode} = byMaker("issue#SignInCode")
        setMaker({terminateDate: new Date(Date.now() + 60000)})
        const before = codeRows().length
        passEnd()
        const late = change(CODE, signInCode, NEWER_PASSWORD)
        setMaker({terminateDate: null})
        const made = byMaker("issue#SignInCode").signInCode
        const open = codeRows().length
        setMaker({disabled: "Y", disabledDateTime: null})
        ec.factory.waitWorkerPoolEmpty(50)
        const left = codeRows().length
        setMaker({disabled: "N"})
        return {before, late, made, open, left, after: account(CODE)}
    },
    then({before, late, made, open, left, after}) {
        before == 1
        late.said == REFUSED
        matches(PASSWORD, after.currentPassword)
        made.length == 19
        open == 1
        left == 0
    }
})

feature("a code and the mailed reset passwords stand side by side, and the code changes the password once", {
    when() {
        const {signInCode} = byMaker("issue#SignInCode")
        const mails = () => Array.from(capture.getMessages()).filter((sent) => Array.from(sent.toList).includes(email(CODE)))
        const asked = []
        for (let i = 0; i < 3; i++) {
            asked.push(run("reset#Password", {username: username(CODE)}))
            ec.factory.waitWorkerPoolEmpty(50)
            sys(() => {
                const row = ec.entity.find("moqui.security.UserAccount").condition("userId", CODE).one()
                row.set("resetPasswordSetDate", new Date(Date.now() - (60 - i * 10) * 60000))
                row.update()
            })
        }
        const mailCount = mails().length
        const kept = codeRows().length
        ec.user.internalLoginUser(username(CODE))
        ec.user.getLoginKey(1)
        ec.user.logoutUser()
        const taken = change(CODE, signInCode, signInCode.replace(/ /g, "-"))
        // with the other notices turned off, this one is told all the same
        const changed = withConf("user-facade/account-notices@enabled", "false", () =>
            change(CODE, signInCode.replace(/ /g, ""), NEW_PASSWORD))
        const again = change(CODE, signInCode, NEWER_PASSWORD)
        ec.factory.waitWorkerPoolEmpty(50)
        const keys = find("moqui.security.UserLoginKey", {userId: CODE})
            .filter((row) => !row.thruDate || ec.user.timestampMillis(row.thruDate) > Date.now())
        return {asked, mailCount, kept, taken, changed, again, after: account(CODE), keys: keys.length, notices: told(),
            left: find("moqui.security.UserResetPassword", {userId: CODE}).length, maker: account(MAKER).userFullName,
            mailed: mails().map((sent) => `${sent.subject} ${sent.bodyText} ${sent.body}`).join(" ")}
    },
    then({asked, mailCount, kept, taken, changed, again, after, keys, notices, left, maker, mailed}) {
        asked.every((out) => out.said == asked[0].said)
        mailCount == 3
        kept == 1
        taken.said.includes("New password is the sign-in code")
        changed.updateSuccessful == true
        matches(NEW_PASSWORD, after.currentPassword)
        after.resetPassword == null
        left == 0
        keys == 0
        again.said == REFUSED
        // who made it, in the application alone
        notices.length == 1
        notices[0].includes(maker)
        !mailed.includes(maker)
    }
})

feature("a code ends by its time, by the next one and by who made it, and a second factor is still asked for", {
    when() {
        // the wrong ones count and lock the account, which is not what refuses here
        const unlocked = (test) => {
            sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", CODE)
                .updateAll({successiveFailedLogins: 0, disabled: "N", disabledDateTime: null}))
            return test()
        }
        const first = byMaker("issue#SignInCode").signInCode
        const second = byMaker("issue#SignInCode").signInCode
        const replaced = unlocked(() => change(CODE, first, NEWER_PASSWORD))
        const ended = byMaker("end#SignInCode")
        const afterEnd = unlocked(() => change(CODE, second, NEWER_PASSWORD))
        const third = byMaker("issue#SignInCode").signInCode
        passCode()
        const late = unlocked(() => change(CODE, third, NEWER_PASSWORD))
        const counted = account(CODE).successiveFailedLogins
        const fourth = byMaker("issue#SignInCode").signInCode
        sys(() => {
            const factor = ec.entity.makeValue("moqui.security.UserAuthcFactor")
            factor.setFields({userId: CODE, factorTypeEnumId: "UafTotp", factorOption: "JBSWY3DPEHPK3PXP", fromDate: 0, needsValidation: "N"},
                true, null, null)
            factor.setSequencedIdPrimary()
            factor.create()
        })
        const factor = unlocked(() => change(CODE, fourth, NEWER_PASSWORD))
        return {replaced, ended, afterEnd, late, counted, factor, after: account(CODE), notices: told()}
    },
    then({replaced, ended, afterEnd, late, counted, factor, after, notices}) {
        replaced.said == REFUSED
        ended.ended == true
        afterEnd.said == REFUSED
        late.said == REFUSED
        counted == 1
        factor.updateSuccessful != true
        factor.said.includes("Authentication code required")
        matches(NEW_PASSWORD, after.currentPassword)
        notices.length == 1
    }
})
