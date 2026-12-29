// An account disabled for good (disable#UserAccount: disabled Y, no disabledDateTime) stays closed on the password path
// (plans/archive/Security-Review.md SEC-WEB-01, SEC-ADM-01): failed attempts do not give it a lock time that ends by itself, its
// own password does not change it, and no reset password is made for it. A tarpit lock (with a disabledDateTime) still
// ends with a password change, as in Java. The Rust side (login.rs) is in user/login_tests.rs.
// Run: ./moq test framework --spec ClosedAccounts
const CLOSED = "CLOSEDACCT_SPEC_CLOSED"
const LOCKED = "CLOSEDACCT_SPEC_LOCKED"
const PASSWORD = "Lagoon-quartz-9!"
const NEW_PASSWORD = "Lagoon-quartz-10!"
const USER = "org.moqui.impl.UserServices."

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
const account = (userId) => sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", userId).disableAuthz().one())
function call(name, parameters) {
    let out = {}
    try {
        out = ec.service.sync().name(USER + name).parameters(parameters).call() || {}
    } catch (err) {
        out = {thrown: String(err.message || err)}
    }
    const errors = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearAll()
    return Object.assign({errors}, out)
}
function makeUser(userId, disabledDateTime) {
    sys(() => {
        let row = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
        if (row == null) {
            row = ec.entity.makeValue("moqui.security.UserAccount")
            row.setFields({userId, username: username(userId), userFullName: "Closed " + userId.slice(-6), emailAddress: username(userId) + "@example.com"}, true, null, null)
            row.create()
        }
        row.setFields({currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2", passwordSalt: "", passwordBase64: "N",
            successiveFailedLogins: 0, disabled: "Y", disabledDateTime, requirePasswordChange: "N", resetPassword: null,
            resetPasswordSetDate: null}, true, null, null)
        row.update()
        ec.entity.find("moqui.security.UserPasswordHistory").condition("userId", userId).deleteAll()
    })
}

spec({
    setupSpec() {
        makeUser(CLOSED, null)
        makeUser(LOCKED, ec.user.nowTimestamp)
    }
})

feature("an account disabled for good keeps its disable through failed attempts, its own password change and a reset", {
    when() {
        ec.user.logoutUser()
        for (let i = 0; i < 6; i++) call("increment#UserAccountFailedLogins", {userId: CLOSED})
        const counted = account(CLOSED)
        const change = call("update#Password", {username: username(CLOSED), oldPassword: PASSWORD, newPassword: NEW_PASSWORD, newPasswordVerify: NEW_PASSWORD})
        const afterChange = account(CLOSED)
        const reset = call("reset#Password", {username: username(CLOSED)})
        const afterReset = account(CLOSED)
        return {counted, change, afterChange, reset, afterReset}
    },
    then({counted, change, afterChange, reset, afterReset}) {
        counted.disabled == "Y"
        counted.disabledDateTime == null
        counted.successiveFailedLogins == 6
        change.updateSuccessful != true
        afterChange.disabled == "Y"
        ec.user.passwordsMatch(PASSWORD, afterChange.currentPassword, "argon2", "", false)
        reset.errors == ""
        afterReset.resetPassword == null
    }
})

// The old password is behind the login gate (SEC-WEB-02): during the lock window update#Password refuses even the
// right one, so the lock ends here by a change that needs no old password (a password administrator's).
feature("a tarpit lock ends with a password change", {
    when() {
        ec.user.logoutUser()
        const refused = call("update#Password", {username: username(LOCKED), oldPassword: PASSWORD, newPassword: NEW_PASSWORD, newPasswordVerify: NEW_PASSWORD})
        const change = sys(() => call("update#PasswordInternal", {userId: LOCKED, newPassword: NEW_PASSWORD, newPasswordVerify: NEW_PASSWORD}))
        return {refused, change, after: account(LOCKED)}
    },
    then({refused, change, after}) {
        refused.updateSuccessful != true
        change.updateSuccessful == true
        after.disabled == "N"
    }
})

// What follows a closing (the vaults' managers told, codes and links ended) runs once it is committed, in transactions of its
// own: each that fails is logged and leaves the account closed and the others done.
const MEMBER = "CLOSEDACCT_SPEC_MEMBER"
const MANAGER = "CLOSEDACCT_SPEC_MANAGER"
const VAULTS = ["closedacct-vault-1", "closedacct-vault-2"]
const sql = (text) => sys(() => ec.entity.runSqlStatement("transactional", text, 1))
const make = (entity, fields) => sys(() => {
    const row = ec.entity.makeValue(entity)
    row.setFields(fields, true, null, null)
    row.createOrUpdate()
})
const setAccount = (userId, fields) => {
    sys(() => {
        const row = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
        row.setFields(fields, true, null, null)
        row.update()
    })
    const errors = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearAll()
    return errors
}
feature("an account closes though a notice of it cannot be written, and its vaults' managers hear of it and of its opening", {
    when() {
        const told = () => sys(() => Array.from(ec.entity.find("moqui.security.user.NotificationMessage").condition("topic", "VaultMember")
            .orderBy("sentDate").list())).filter((row) => VAULTS.some((id) => String(row.messageJson).includes(id))).map((row) => row.titleText)
        for (const userId of [MEMBER, MANAGER]) {
            makeUser(userId, null)
            setAccount(userId, {disabled: "N"})
        }
        for (const vaultId of VAULTS) {
            make("moqui.security.vault.Vault", {vaultId, vaultKindEnumId: "VkOperational", lockEnumId: "VlSharedKey", keyVersion: 1, revision: 1, vaultName: vaultId})
            make("moqui.security.vault.VaultMember", {vaultId, userId: MEMBER, keyVersion: 1, roleEnumId: "VrApprove"})
            make("moqui.security.vault.VaultMember", {vaultId, userId: MANAGER, keyVersion: 1, roleEnumId: "VrManage"})
        }
        const out = {}
        sql("ALTER TABLE notification_message ADD CONSTRAINT closedacct_fail CHECK (message_json NOT LIKE '%" + VAULTS[0] + "%')")
        try {
            out.errors = setAccount(MEMBER, {disabled: "Y", disabledDateTime: null, resetPassword: "not-a-hash"})
            out.closed = account(MEMBER)
            out.first = told()
        } finally {
            sql("ALTER TABLE notification_message DROP CONSTRAINT closedacct_fail")
        }
        // the daily check tells what was not told, once
        const check = () => sys(() => ec.service.sync().name("org.moqui.security.VaultServices.tell#VaultManagers").call())
        check()
        check()
        out.second = told()
        out.opened = setAccount(MEMBER, {disabled: "N"})
        out.third = told()
        // an end date that passes is no update
        sql("UPDATE user_account SET terminate_date = now() - interval '1 hour' WHERE user_id = '" + MEMBER + "'")
        check()
        out.fourth = told()
        return out
    },
    then({errors, closed, first, second, opened, third, fourth}) {
        errors == ""
        closed.disabled == "Y"
        closed.resetPassword == null
        first.length == 1
        first[0].includes("was closed")
        first[0].includes("If it is still closed")
        second.length == 2
        opened == ""
        third.length == 4
        third[3].includes("is open again")
        fourth.length == 6
        fourth[5].includes("was closed")
    }
})

feature("an account closes though what was sent to it cannot be ended, and none of it comes back when the account opens again", {
    when() {
        const resets = () => sys(() => ec.entity.find("moqui.security.UserResetPassword").condition("userId", MEMBER).count())
        const sent = () => {
            sql("UPDATE user_account SET reset_password = 'spec', reset_password_set_date = now(), terminate_date = null WHERE user_id = '" + MEMBER + "'")
            sys(() => ec.entity.find("moqui.security.UserResetPassword").condition("userId", MEMBER).deleteAll())
            make("moqui.security.UserResetPassword", {userResetPasswordId: "CLOSEDACCT_SPEC", userId: MEMBER, resetPassword: "spec", fromDate: ec.user.nowTimestamp})
        }
        const state = () => ({disabled: account(MEMBER).disabled, reset: account(MEMBER).resetPassword, resets: resets()})
        const failing = (work) => {
            sql("ALTER TABLE user_account ADD CONSTRAINT closedacct_reset CHECK (user_id <> '" + MEMBER + "' OR reset_password IS NOT NULL)")
            try { return work() } finally { sql("ALTER TABLE user_account DROP CONSTRAINT closedacct_reset") }
        }
        const out = {}
        sql("UPDATE user_account SET disabled = 'N', terminate_date = null WHERE user_id = '" + MEMBER + "'")
        sent()
        out.errors = failing(() => setAccount(MEMBER, {disabled: "Y", disabledDateTime: null}))
        out.closed = state()
        out.openErrors = setAccount(MEMBER, {disabled: "N"})
        out.opened = state()
        // an end date passed, which is no update, and is moved
        sent()
        sql("UPDATE user_account SET terminate_date = now() - interval '1 hour' WHERE user_id = '" + MEMBER + "'")
        out.passed = state()
        setAccount(MEMBER, {terminateDate: null})
        out.extended = state()
        // closed with another address in one update
        sent()
        setAccount(MEMBER, {disabled: "Y", emailAddress: "closedacct.moved@example.com"})
        out.moved = state()
        // opened by a new password
        sent()
        out.change = sys(() => call("update#PasswordInternal", {userId: MEMBER, newPassword: NEW_PASSWORD, newPasswordVerify: NEW_PASSWORD, disabled: "N"}))
        out.changed = state()
        return out
    },
    then({errors, closed, openErrors, opened, passed, extended, moved, change, changed}) {
        errors == ""
        closed.disabled == "Y"
        closed.reset == "spec"
        openErrors == ""
        opened == {disabled: "N", reset: null, resets: 0}
        passed.reset == "spec"
        extended == {disabled: "N", reset: null, resets: 0}
        moved == {disabled: "Y", reset: null, resets: 0}
        change.updateSuccessful == true
        changed == {disabled: "N", reset: null, resets: 0}
    }
})
