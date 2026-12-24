// The old password of update#Password is behind the gate of a password login (plans/archive/Security-Review-Medium.md
// SEC-WEB-02, SEC-ADM-02; ec.user.checkOldPassword): a wrong one counts as a failed login, a locked account refuses
// even the right one, and every refusal (wrong, locked, unknown user) answers the same message, so the second factor's
// message never confirms a password to a caller the gate refused. reset#Password leaves requirePasswordChange as it is
// (SEC-WEB-09, SEC-ADM-12). A new password ends the account's other sessions (SEC-WEB-06). The Rust side is in crates/moqui-core/src/user/login_tests.rs.
// With endCredentials it also ends the account's login keys and app passwords, always after a mailed reset password; the
// administrator's change of another account is in CredentialGuards.
// Run: ./moq test framework --spec PasswordChangeGate
const GATED = "PWGATE_SPEC_GATED"
const FACTOR = "PWGATE_SPEC_FACTOR"
const RESET = "PWGATE_SPEC_RESET"
const ENDS = "PWGATE_SPEC_ENDS"
const KEYS = "PWGATE_SPEC_KEYS"
const ONCE = "PWGATE_SPEC_ONCE"
const PASSWORD = "Lagoon-quartz-9!"
const NEW_PASSWORD = "Lagoon-quartz-10!"
const USER = "org.moqui.impl.UserServices."
const REFUSED = "Password could not be updated with the information provided."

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
    const said = [...ec.message.messages, ...ec.message.errors].join(" | ")
    ec.message.clearAll()
    return Object.assign({said}, out)
}
const change = (userId, oldPassword) => call("update#Password", {username: username(userId), oldPassword,
    newPassword: NEW_PASSWORD, newPasswordVerify: NEW_PASSWORD})
function makeUser(userId, fields) {
    sys(() => {
        let row = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
        if (row == null) {
            row = ec.entity.makeValue("moqui.security.UserAccount")
            row.setFields({userId, username: username(userId), userFullName: "Gate " + userId.slice(-6), emailAddress: username(userId) + "@example.com"}, true, null, null)
            row.create()
        }
        row.setFields(Object.assign({currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2", passwordSalt: "",
            passwordBase64: "N", successiveFailedLogins: 0, disabled: "N", disabledDateTime: null, requirePasswordChange: "N",
            resetPassword: null, resetPasswordSetDate: null}, fields || {}), true, null, null)
        row.update()
        ec.entity.find("moqui.security.UserPasswordHistory").condition("userId", userId).deleteAll()
        ec.entity.find("moqui.chat.ChatAddress").condition("userId", userId).deleteAll()
        ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
    })
}

spec({
    setupSpec() {
        makeUser(GATED)
        makeUser(FACTOR)
        makeUser(RESET, {requirePasswordChange: "Y"})
        makeUser(ENDS)
        makeUser(KEYS)
        makeUser(ONCE, {resetPassword: ec.user.hashPassword("Mailed-reset-2"), resetPasswordSetDate: ec.user.nowTimestamp})
        // a second factor in date, so a right old password with no code is answered "Authentication code required"
        sys(() => ec.service.sync().name("create#moqui.security.UserAuthcFactor").parameters({factorId: "PWGATE_SPEC_TOTP",
            userId: FACTOR, factorTypeEnumId: "UafTotp", factorOption: ec.user.totpSecret(), fromDate: ec.user.nowTimestamp}).call())
    }
})

feature("a wrong old password counts, a locked account refuses the right one, and every refusal reads the same", {
    when() {
        ec.user.logoutUser()
        const wrong = []
        for (let i = 0; i < 4; i++) wrong.push(change(GATED, "wrong-" + i))
        const locked = account(GATED)
        const right = change(GATED, PASSWORD)
        const unknown = change("PWGATE_SPEC_NOBODY", PASSWORD)
        return {wrong, locked, right, unknown, after: account(GATED)}
    },
    then({wrong, locked, right, unknown, after}) {
        wrong.every((out) => out.updateSuccessful != true && out.said == REFUSED)
        locked.disabled == "Y"
        locked.successiveFailedLogins == 4
        right.updateSuccessful != true
        right.said == REFUSED
        unknown.said == REFUSED
        after.successiveFailedLogins == 5
        ec.user.passwordsMatch(PASSWORD, after.currentPassword, "argon2", "", false)
    }
})

feature("the second factor's message answers only a caller with the right old password, and a locked one does not get it", {
    when() {
        ec.user.logoutUser()
        const right = change(FACTOR, PASSWORD)
        for (const name of ["moquiPreAuthc", "moquiPreAuthcUsername"]) ec.web?.sessionAttributes?.remove(name)
        for (let i = 0; i < 4; i++) change(FACTOR, "wrong-" + i)
        const locked = change(FACTOR, PASSWORD)
        return {right, locked}
    },
    then({right, locked}) {
        right.said.includes("Authentication code required")
        locked.said == REFUSED
    }
})

feature("a reset leaves requirePasswordChange as it was", {
    when() {
        ec.user.logoutUser()
        const reset = call("reset#Password", {username: username(RESET)})
        return {reset, after: account(RESET)}
    },
    then({reset, after}) {
        after.resetPassword != null
        after.requirePasswordChange == "Y"
    }
})

feature("a new password ends the account's other sessions", {
    when() {
        ec.user.logoutUser()
        // a browser of the account somewhere else: its visit and its web session row
        sys(() => {
            ec.entity.makeValue("moqui.server.Visit").setAll({visitId: "PWGATE_SPEC_VISIT", userId: ENDS,
                fromDate: ec.user.nowTimestamp, thruDate: null}).createOrUpdate()
            ec.entity.makeValue("moqui.server.HttpSession").setAll({sessionId: "PWGATE_SPEC_SESSION", userId: ENDS,
                visitId: "PWGATE_SPEC_VISIT", sessionToken: "pwgate-token"}).createOrUpdate()
        })
        const changed = sys(() => call("update#PasswordInternal", {userId: ENDS, newPassword: NEW_PASSWORD,
            newPasswordVerify: NEW_PASSWORD}))
        return sys(() => ({
            changed,
            session: ec.entity.find("moqui.server.HttpSession").condition("sessionId", "PWGATE_SPEC_SESSION").one(),
            visit: ec.entity.find("moqui.server.Visit").condition("visitId", "PWGATE_SPEC_VISIT").one()
        }))
    },
    then({changed, session, visit}) {
        changed.updateSuccessful == true
        session == null
        visit.thruDate != null
    }
})

feature("a password change ends the account's keys, app passwords and mesh radios when asked, and after a mailed reset password", {
    when() {
        ec.user.logoutUser()
        const SEC = "moqui.security."
        // the credentials of the account, made again before each change
        const give = () => sys(() => {
            ec.entity.makeValue(SEC + "UserLoginKey").setAll({loginKey: "PWGATE_SPEC_KEY", userId: KEYS, fromDate: ec.user.nowTimestamp,
                thruDate: new Date(Date.now() + 86400000), deviceName: "Laptop"}).createOrUpdate()
            ec.entity.makeValue(SEC + "UserAppPassword").setAll({appPasswordId: "PWGATE_SPEC_APP", userId: KEYS, name: "Mail",
                scope: "dav", passwordHash: "pwgate-app", createdDate: ec.user.nowTimestamp, revokedDate: null}).createOrUpdate()
            ec.entity.makeValue(SEC + "UserSshKey").setAll({sshKeyId: "PWGATE_SPEC_SSH", userId: KEYS, description: "Laptop",
                publicKey: "ssh-ed25519 pwgate", fingerprint: "SHA256:pwgate", fromDate: ec.user.nowTimestamp, thruDate: null}).createOrUpdate()
            ec.entity.makeValue("moqui.chat.ChatAddress").setAll({chatAddressId: "PWGATE_SPEC_RADIO", userId: KEYS, networkEnumId: "MnMeshCore",
                externalKey: "e1f2a3" + "0".repeat(58), addressName: "Radio", linkedDate: ec.user.nowTimestamp, thruDate: null}).createOrUpdate()
        })
        const row = (entity, field, id) => ec.entity.find(SEC + entity).condition(field, id).one()
        const ended = () => sys(() => ({
            key: ec.user.timestampMillis(row("UserLoginKey", "loginKey", "PWGATE_SPEC_KEY").thruDate) <= Date.now(),
            app: row("UserAppPassword", "appPasswordId", "PWGATE_SPEC_APP").revokedDate != null,
            radio: ec.entity.find("moqui.chat.ChatAddress").condition("chatAddressId", "PWGATE_SPEC_RADIO").one().thruDate != null,
            ssh: row("UserSshKey", "sshKeyId", "PWGATE_SPEC_SSH").thruDate != null
        }))
        const set = (oldPassword, newPassword, more) => {
            give()
            const out = call("update#Password", Object.assign({username: username(KEYS), oldPassword, newPassword,
                newPasswordVerify: newPassword}, more))
            return {out, ended: ended()}
        }
        const plain = set(PASSWORD, "Cobalt-river-1!")
        const asked = set("Cobalt-river-1!", "Cobalt-river-2!", {endCredentials: true})
        sys(() => {
            const user = ec.entity.find(SEC + "UserAccount").condition("userId", KEYS).one()
            user.setFields({resetPassword: ec.user.hashPassword("Mailed-reset-1"), resetPasswordSetDate: ec.user.nowTimestamp}, true, null, null)
            user.update()
        })
        const reset = set("Mailed-reset-1", "Cobalt-river-3!")
        return {plain, asked, reset}
    },
    then({plain, asked, reset}) {
        plain.out.updateSuccessful == true
        !plain.ended.key && !plain.ended.app && !plain.ended.radio
        asked.out.updateSuccessful == true
        asked.ended.key && asked.ended.app && asked.ended.radio
        // left, as revoke#OwnAccess leaves them
        !asked.ended.ssh
        reset.out.updateSuccessful == true
        reset.ended.key && reset.ended.app && reset.ended.radio && !reset.ended.ssh
    }
})

// ASVS 15.4.2: the proof is checked and the password written under the account's row lock. Without it both changes stand,
// the later one over the owner's, as whoever read the mail over their shoulder would want.
feature("one mailed reset password makes one change, also when it is used twice at once", {
    when() {
        const said = parallel(2, (n, args) => {
            ec.user.logoutUser()
            const newPassword = "Harbor-cedar-" + n + "7!"
            const out = ec.service.sync().name(args.service).parameters({username: args.username, oldPassword: "Mailed-reset-2",
                newPassword, newPasswordVerify: newPassword}).call() || {}
            const text = [...ec.message.messages, ...ec.message.errors].join(" | ")
            ec.message.clearAll()
            return {newPassword, updated: out.updateSuccessful == true, text}
        }, {service: USER + "update#Password", username: username(ONCE)})
        return {said, after: account(ONCE)}
    },
    then({said, after}) {
        said.filter((one) => one.updated).length == 1
        said.find((one) => !one.updated).text == REFUSED
        ec.user.passwordsMatch(said.find((one) => one.updated).newPassword, after.currentPassword, "argon2", "", false)
        after.resetPassword == null
    }
})
