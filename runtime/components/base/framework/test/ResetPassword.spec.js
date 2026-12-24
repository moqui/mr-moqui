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
// Run: ./moq test framework --spec ResetPassword
const ONCE = "RESETPW_SPEC_ONCE"
const LATE = "RESETPW_SPEC_LATE"
const SAME = "RESETPW_SPEC_SAME"
const AGAIN = "RESETPW_SPEC_AGAIN"
// a reset password as one could come out of randomString(22) that the password rules
// take, so only the reset password check can refuse it as the new password
const PROBE_RESET = "Qz7_lagoonK-41xWvTb9mE"
const PASSWORD = "Lagoon-quartz-9!"
const NEW_PASSWORD = "Lagoon-quartz-10!"
const NEWER_PASSWORD = "Lagoon-quartz-11!"
const USER = "org.moqui.impl.UserServices."
const REFUSED = "Password could not be updated with the information provided."
const EXPIRE_HOURS = "user-facade/password@email-expire-hours"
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
        templateFrom = sys(() => ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", "PASSWORD_RESET")
            .one().fromAddress)
        setTemplateFrom("accounts@reset-spec.example.test")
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
            const deadline = Date.now() + (i < 3 ? 10000 : 300)
            while (mails().length < i + 1 && Date.now() < deadline) sleep(20)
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
