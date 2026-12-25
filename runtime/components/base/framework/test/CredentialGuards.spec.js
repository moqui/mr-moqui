// Who may make, end and use an account's sign-in credentials (plans/archive/Security-Review-Medium.md SEC-ADM-03 to SEC-ADM-06,
// SEC-WEB-12; org.moqui.impl.UserServices check#AccountAction, org.moqui.sso.RecentAuthServices require#RecentAuth): a code
// stands in for the old password only in a pre-authenticated session, never a signed-in one; issuing codes and adding or
// ending a factor need a recent sign-in; another account's factors need ADMIN_IDENTITY_MANAGE and are refused when that
// account holds access the caller lacks (heldBeyond), as is setting its password, changing its email or other sign-in
// fields, or enabling or disabling it (SEC-ADM-89), and an
// administrator acting on another account (its codes, factors, password, email) needs a recent sign-in too; a verified
// authenticator's secret is not given again; a code is sent at most once a half minute; an
// identity operator gives no bundle to their own account; a session changes its own email address or provider link only
// after a recent sign-in. The Rust side (keys, tokens, app passwords) is in
// crates/moqui-core/src/service/user_keys_tests.rs, an authenticator code taken once in screen/tests/authc.rs.
// Run: ./moq test framework --spec CredentialGuards
const USER = "org.moqui.impl.UserServices."
const PASSWORD = "Lagoon-quartz-9!"
const OWNER = "CREDGUARD_SPEC_OWNER"
const OTHER = "CREDGUARD_SPEC_OTHER"
const ADMIN = "CREDGUARD_SPEC_ADMIN"
const SEALED = "CREDGUARD_SPEC_SEALED"
const USERS_GROUP = "CREDGUARD_SPEC_USERS"
const ADMIN_GROUP = "CREDGUARD_SPEC_ADMINS"
const SEALED_GROUP = "CREDGUARD_SPEC_SEALED"
const SERVICES = "CREDGUARD_SPEC_SERVICES"
const TOTP = "CREDGUARD_SPEC_TOTP"
const EMAIL = "CREDGUARD_SPEC_EMAIL"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
const make = (entityName, fields) => sys(() => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
})
const one = (entityName, conditions) => sys(() => ec.entity.find(entityName).condition(conditions).one())
// a call as the signed-in user, with authorization on as a screen's transition runs it
function call(name, parameters) {
    const wasDisabled = ec.artifactExecution.authzDisabled()
    if (wasDisabled) ec.artifactExecution.enableAuthz()
    let out = {}
    try {
        out = ec.service.sync().name(name.includes(".") ? name : USER + name).parameters(parameters || {}).call() || {}
    } catch (err) {
        out = {thrown: String(err.message || err)}
    } finally {
        if (wasDisabled) ec.artifactExecution.disableAuthz()
    }
    const errors = [...ec.message.errors].join(" | ")
    ec.message.clearAll()
    return Object.assign({errors}, out)
}
// signed in by an internal login: a session, not a recent sign-in
const signIn = (userId) => ec.user.internalLoginUser(username(userId))
const confirm = () => call("org.moqui.sso.RecentAuthServices.reauthenticate#User", {password: PASSWORD})
const passwordIs = (userId, password) => ec.user.passwordsMatch(password, one("moqui.security.UserAccount", {userId}).currentPassword, "argon2", "", false)
const inDate = (factorId) => {
    const row = one("moqui.security.UserAuthcFactor", {factorId})
    return row != null && (row.thruDate == null || ec.user.timestampMillis(row.thruDate) > ec.user.timestampMillis(ec.user.nowTimestamp))
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        sys(() => {
            for (const userId of [OWNER, OTHER, ADMIN, SEALED]) {
                if (one("moqui.security.UserAccount", {userId}) == null)
                    make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Guard " + userId.slice(15),
                        emailAddress: username(userId) + "@example.com"})
                const account = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
                account.setFields({currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2", passwordSalt: "",
                    passwordBase64: "N", successiveFailedLogins: 0, disabled: "N", disabledDateTime: null, requirePasswordChange: "N"},
                    true, null, null)
                account.update()
                ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
                ec.entity.find("moqui.security.UserPasswordHistory").condition("userId", userId).deleteAll()
                ec.entity.find("moqui.security.UserAppPassword").condition("userId", userId).deleteAll()
            }
            // the services as a screen grants them, to every spec user
            if (one("moqui.security.UserGroup", {userGroupId: USERS_GROUP}) == null) {
                make("moqui.security.UserGroup", {userGroupId: USERS_GROUP, description: "Guard spec users"})
                make("moqui.security.UserGroup", {userGroupId: ADMIN_GROUP, description: "Guard spec identity administrators"})
                make("moqui.security.UserGroup", {userGroupId: SEALED_GROUP, description: "Guard spec sealed holders"})
                make("moqui.security.ArtifactGroup", {artifactGroupId: SERVICES, description: "Guard spec services"})
                make("moqui.security.ArtifactGroupMember", {artifactGroupId: SERVICES, artifactTypeEnumId: "AT_SERVICE", inheritAuthz: "Y",
                    nameIsPattern: "Y", artifactName: "org\\.moqui\\.(impl\\.UserServices|sso\\.RecentAuthServices)\\..*"})
                make("moqui.security.ArtifactAuthz", {artifactAuthzId: SERVICES, userGroupId: USERS_GROUP, artifactGroupId: SERVICES,
                    authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
                for (const permission of ["ADMIN_IDENTITY_VIEW", "ADMIN_IDENTITY_MANAGE", "ADMIN_PASSWORD"])
                    make("moqui.security.UserGroupPermission", {userGroupId: ADMIN_GROUP, userPermissionId: permission, fromDate: 0})
                // a sealed permission the administrator does not hold
                make("moqui.security.UserGroupPermission", {userGroupId: SEALED_GROUP, userPermissionId: "SQL_RUNNER_WEB", fromDate: 0})
                for (const userId of [OWNER, OTHER, ADMIN, SEALED])
                    make("moqui.security.UserGroupMember", {userGroupId: USERS_GROUP, userId, fromDate: 0})
                make("moqui.security.UserGroupMember", {userGroupId: ADMIN_GROUP, userId: ADMIN, fromDate: 0})
                make("moqui.security.UserGroupMember", {userGroupId: SEALED_GROUP, userId: SEALED, fromDate: 0})
            }
            // the owner's authenticator, verified, and an email factor
            make("moqui.security.UserAuthcFactor", {factorId: TOTP, userId: OWNER, factorTypeEnumId: "UafTotp", factorOption: ec.user.totpSecret(),
                fromDate: ec.user.nowTimestamp, needsValidation: "N"})
            make("moqui.security.UserAuthcFactor", {factorId: EMAIL, userId: OWNER, factorTypeEnumId: "UafEmail",
                factorOption: "owner-factor@example.com", fromDate: ec.user.nowTimestamp, needsValidation: "N"})
            make("moqui.security.UserAuthcFactor", {factorId: TOTP + "_S", userId: SEALED, factorTypeEnumId: "UafTotp",
                factorOption: ec.user.totpSecret(), fromDate: ec.user.nowTimestamp, needsValidation: "N"})
        })
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        sys(() => {
            for (const userId of [OWNER, OTHER, ADMIN, SEALED]) {
                ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
                ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
            }
        })
        ec.user.logoutUser()
    }
})

feature("a signed-in session's code does not stand in for the old password; issuing codes and adding or ending a factor need a recent sign-in", {
    when() {
        ec.user.logoutUser()
        signIn(OWNER)
        // single use codes the owner had before, to try as the code of a password change
        const existing = [ec.user.randomCode(8), ec.user.randomCode(8)]
        existing.forEach((code, index) => make("moqui.security.UserAuthcFactor", {
            factorId: OWNER + "_CODE_" + index, userId: OWNER, factorTypeEnumId: "UafSingleUse",
            factorOption: ec.user.singleUseCodeHash(code), fromDate: ec.user.nowTimestamp, needsValidation: "N"
        }))
        const byCode = call("update#Password", {userId: OWNER, oldPassword: "not-it", code: existing[0],
            newPassword: "Taken-9!x", newPasswordVerify: "Taken-9!x"})
        const codesRefused = call("create#SingleUseAuthcCodes", {userId: OWNER, numberOfCodes: 3})
        const endRefused = call("invalidate#UserAuthcFactorEntry", {userId: OWNER, factorId: EMAIL})
        const addRefused = call("create#UserAuthcFactorEmail", {userId: OWNER, factorOption: "new-factor@example.com"})
        const emailAfterRefusal = inDate(EMAIL)
        // the owner has a second factor: the password, then one of the codes
        confirm()
        const confirmed = call("org.moqui.sso.RecentAuthServices.reauthenticate#User", {code: existing[1]})
        const codes = call("create#SingleUseAuthcCodes", {userId: OWNER, numberOfCodes: 3})
        const ended = call("invalidate#UserAuthcFactorEntry", {userId: OWNER, factorId: EMAIL})
        return {byCode, unchanged: passwordIs(OWNER, PASSWORD), codesRefused, endRefused, addRefused, emailAfterRefusal, confirmed,
            codes, ended, emailEnded: !inDate(EMAIL)}
    },
    then({byCode, unchanged, codesRefused, endRefused, addRefused, emailAfterRefusal, confirmed, codes, ended, emailEnded}) {
        byCode.updateSuccessful != true
        unchanged
        codesRefused.errors.includes("Confirm it is you")
        codesRefused.singleUseCodes == null
        endRefused.errors.includes("Confirm it is you")
        addRefused.errors.includes("Confirm it is you")
        emailAfterRefusal
        confirmed.reauthenticated == true
        codes.errors == ""
        codes.singleUseCodes.length == 3
        ended.errors == ""
        emailEnded
    }
})

feature("another account's factors need ADMIN_IDENTITY_MANAGE and a recent sign-in, and an account holding access the caller lacks is refused", {
    when() {
        ec.user.logoutUser()
        signIn(OTHER)
        const notYours = call("create#SingleUseAuthcCodes", {userId: OWNER, numberOfCodes: 2})
        const notYoursInfo = call("get#UserAuthcFactorInfo", {userId: OWNER})
        const notYoursEnd = call("invalidate#UserAuthcFactorEntry", {userId: OWNER, factorId: TOTP})
        signIn(ADMIN)
        const info = call("get#UserAuthcFactorInfo", {userId: OWNER})
        // an administrator signed in by a session alone (no recent sign-in): another account's codes and password are refused
        const staleCodes = call("create#SingleUseAuthcCodes", {userId: OTHER, numberOfCodes: 2})
        const stalePassword = call("update#Password", {userId: OTHER, oldPassword: "-", newPassword: "Stale-set-9!", newPasswordVerify: "Stale-set-9!"})
        const staleUnchanged = passwordIs(OTHER, PASSWORD)
        const heldCodes = call("create#SingleUseAuthcCodes", {userId: SEALED, numberOfCodes: 2})
        const heldEnd = call("invalidate#UserAuthcFactorEntry", {userId: SEALED, factorId: TOTP + "_S"})
        const heldPassword = call("update#Password", {userId: SEALED, oldPassword: "-", newPassword: "Taken-9!x", newPasswordVerify: "Taken-9!x"})
        const heldEmail = call("update#UserAccount", {userId: SEALED, emailAddress: "taken@example.com"})
        // after confirming who they are, the same actions go through
        const adminConfirmed = confirm()
        const adminCodes = call("create#SingleUseAuthcCodes", {userId: OTHER, numberOfCodes: 2})
        make("moqui.security.UserAppPassword", {appPasswordId: OTHER + "_APP", userId: OTHER, name: "Mail", scope: "dav",
            passwordHash: "guard-spec-app", createdDate: ec.user.nowTimestamp, revokedDate: null})
        const otherPassword = call("update#Password", {userId: OTHER, oldPassword: "-", newPassword: "Admin-set-9!", newPasswordVerify: "Admin-set-9!"})
        const ownByAdmin = call("update#Password", {userId: ADMIN, oldPassword: "not-it", newPassword: "Taken-9!x", newPasswordVerify: "Taken-9!x"})
        return {notYours, notYoursInfo, notYoursEnd, totpKept: inDate(TOTP), info, staleCodes, stalePassword, staleUnchanged, adminConfirmed,
            adminCodes, heldCodes, heldEnd, heldKept: inDate(TOTP + "_S"),
            heldPassword, sealedUnchanged: passwordIs(SEALED, PASSWORD), heldEmail,
            sealedEmail: one("moqui.security.UserAccount", {userId: SEALED}).emailAddress, otherPassword, otherSet: passwordIs(OTHER, "Admin-set-9!"),
            otherAppEnded: one("moqui.security.UserAppPassword", {appPasswordId: OTHER + "_APP"}).revokedDate != null,
            ownByAdmin, adminUnchanged: passwordIs(ADMIN, PASSWORD)}
    },
    then(r) {
        r.notYours.errors.includes("not yours")
        r.notYoursInfo.errors.includes("not yours")
        r.notYoursEnd.errors.includes("not yours")
        r.totpKept
        r.info.errors == ""
        r.info.secondFactorRequired == true
        r.staleCodes.errors.includes("Confirm it is you")
        r.staleCodes.singleUseCodes == null
        r.stalePassword.errors.includes("Confirm it is you")
        r.stalePassword.updateSuccessful != true
        r.staleUnchanged
        r.adminConfirmed.reauthenticated == true
        r.adminCodes.errors == ""
        r.adminCodes.singleUseCodes.length == 2
        r.heldCodes.errors.includes("SQL_RUNNER_WEB")
        r.heldEnd.errors.includes("SQL_RUNNER_WEB")
        r.heldKept
        r.heldPassword.errors.includes("SQL_RUNNER_WEB")
        r.sealedUnchanged
        r.heldEmail.errors.includes("SQL_RUNNER_WEB")
        r.sealedEmail == "credguard.spec.sealed@example.com"
        r.otherPassword.updateSuccessful == true
        r.otherSet
        // an administrator's change ends the account's keys and app passwords
        r.otherAppEnded
        // an administrator's own password needs the old one, as anyone's
        r.ownByAdmin.updateSuccessful != true
        r.adminUnchanged
    }
})

feature("another account's sign-in fields, and enabling or disabling it, need ADMIN_IDENTITY_MANAGE, bounded", {
    when() {
        const account = (userId) => one("moqui.security.UserAccount", {userId})
        ec.user.logoutUser()
        // OTHER holds the services and nothing more, as a holder of an app's Party screens
        signIn(OTHER)
        const fieldsRefused = call("update#UserAccount", {userId: OWNER, username: "credguard.taken", requirePasswordChange: "Y"})
        const disableRefused = call("disable#UserAccount", {userId: OWNER})
        const ownerAfter = account(OWNER)
        sys(() => {
            const row = ec.entity.find("moqui.security.UserAccount").condition("userId", SEALED).one()
            row.setFields({disabled: "Y", disabledDateTime: null}, true, null, null)
            row.update()
        })
        const enableRefused = call("enable#UserAccount", {userId: SEALED})
        const sealedStill = account(SEALED).disabled
        ec.user.logoutUser()
        signIn(ADMIN)
        // an administrator enables an account and disables one, but not one holding a sealed permission they lack
        const heldEnable = call("enable#UserAccount", {userId: SEALED})
        const heldStill = account(SEALED).disabled
        const disabled = call("disable#UserAccount", {userId: OWNER})
        const ownerDisabled = account(OWNER).disabled
        const enabled = call("enable#UserAccount", {userId: OWNER})
        sys(() => {
            const row = ec.entity.find("moqui.security.UserAccount").condition("userId", SEALED).one()
            row.setFields({disabled: "N", disabledDateTime: null}, true, null, null)
            row.update()
        })
        return {fieldsRefused, disableRefused, ownerAfter, enableRefused, sealedStill, heldEnable, heldStill, disabled, ownerDisabled,
            enabled, ownerEnabled: account(OWNER).disabled}
    },
    then(r) {
        r.fieldsRefused.errors.includes("not yours")
        r.disableRefused.errors.includes("not yours")
        r.ownerAfter.username == "credguard.spec.owner"
        r.ownerAfter.requirePasswordChange == "N"
        r.ownerAfter.disabled == "N"
        r.enableRefused.errors.includes("not yours")
        r.sealedStill == "Y"
        r.heldEnable.errors.includes("SQL_RUNNER_WEB")
        r.heldStill == "Y"
        r.disabled.errors == ""
        r.ownerDisabled == "Y"
        r.enabled.errors == ""
        r.ownerEnabled == "N"
    }
})

feature("a null for a sign-in field is a change of it, held to the same rule as an empty value", {
    when() {
        const fields = () => {
            const {disabled, ipAllowed, terminateDate} = one("moqui.security.UserAccount", {userId: OWNER})
            return [disabled, ipAllowed, terminateDate == null ? null : "set"].join()
        }
        sys(() => {
            const account = ec.entity.find("moqui.security.UserAccount").condition("userId", OWNER).one()
            account.setFields({disabled: "Y", ipAllowed: "10.9.9.9", terminateDate: ec.user.nowTimestamp}, true, null, null)
            account.update()
        })
        // OTHER may call the account services, without ADMIN_IDENTITY_MANAGE
        signIn(OTHER)
        const tried = ["disabled", "ipAllowed", "terminateDate"].map((name) => [call("update#UserAccount", {userId: OWNER, [name]: null}).errors, fields()])
        const named = call("update#UserAccount", {userId: OWNER, userFullName: "Guard Owner"}).errors
        signIn(ADMIN)
        confirm()
        const cleared = ["disabled", "ipAllowed", "terminateDate"].map((name) => call("update#UserAccount", {userId: OWNER, [name]: null}).errors)
        return {tried, named, cleared, after: fields()}
    },
    then({tried, named, cleared, after}) {
        tried.every(([errors, kept]) => errors != "" && kept == "Y,10.9.9.9,set")
        named == ""
        cleared.join("") == "" && after == "N,,"
    }
})

feature("one's own name, locale and username are one's own to change; an administrator sets an end date and address rule", {
    when() {
        const account = () => one("moqui.security.UserAccount", {userId: OTHER})
        const before = account()
        ec.user.logoutUser()
        signIn(ADMIN)
        // an end date with seconds, which a form shows and posts without them
        const byAdmin = call("update#UserAccount", {userId: OTHER, terminateDate: "2099-12-31 17:30:45", ipAllowed: "*.*.*.*", requirePasswordChange: "N"})
        const decided = account()
        ec.user.logoutUser()
        signIn(OTHER)
        // the user's form posts what it shows beside what the user changed
        const own = call("update#UserAccount", {userId: OTHER, locale: "en_GB", timeZone: "Europe/London", username: "credguard.spec.other2",
            terminateDate: "2099-12-31 17:30", ipAllowed: "*.*.*.*", requirePasswordChange: "", disabled: "N", emailAddress: before.emailAddress})
        const changed = account()
        ec.user.logoutUser()
        signIn(ADMIN)
        const back = call("update#UserAccount", {userId: OTHER, username: before.username, locale: "", timeZone: "", terminateDate: "", ipAllowed: ""})
        const ownByAdmin = call("update#UserAccount", {userId: ADMIN, ipAllowed: "*.*.*.*"})
        // a list any address matches is no limit, so its end is one's own to make
        const ownCleared = call("update#UserAccount", {userId: ADMIN, ipAllowed: ""})
        const restored = account()
        return {byAdmin, decided, own, changed, back, ownByAdmin, ownCleared, restored, username: before.username}
    },
    then({byAdmin, decided, own, changed, back, ownByAdmin, ownCleared, restored, username}) {
        byAdmin.errors == ""
        decided.ipAllowed == "*.*.*.*"
        own.errors == ""
        changed.locale == "en_GB"
        changed.username == "credguard.spec.other2"
        String(changed.terminateDate) == String(decided.terminateDate)
        back.errors == ""
        ownByAdmin.errors == "" && ownCleared.errors == ""
        one("moqui.security.UserAccount", {userId: ADMIN}).ipAllowed == null
        restored.username == username
        restored.terminateDate == null
        restored.ipAllowed == null
    }
})

feature("a verified authenticator's secret is not given again", {
    when() {
        ec.user.logoutUser()
        signIn(OWNER)
        return {shown: call("setup#UserAuthcFactorTotp", {userId: OWNER, factorId: TOTP})}
    },
    then({shown}) {
        shown.errors == ""
        shown.qrSecret == null
        shown.qrUri == null
    }
})

feature("a code is sent to a factor at most once a half minute", {
    when() {
        ec.user.logoutUser()
        signIn(OWNER)
        // a code sent to the factor a moment ago: its single use row
        sys(() => make("moqui.security.UserAuthcFactor", {factorId: "CREDGUARD_SPEC_SENT", userId: OWNER, fromFactorId: EMAIL + "_2",
            factorTypeEnumId: "UafSingleUse", factorOption: "x", fromDate: ec.user.nowTimestamp}))
        make("moqui.security.UserAuthcFactor", {factorId: EMAIL + "_2", userId: OWNER, factorTypeEnumId: "UafEmail",
            factorOption: "owner-factor-2@example.com", fromDate: ec.user.nowTimestamp, needsValidation: "N"})
        return {again: call("send#ExternalAuthcCode", {factorId: EMAIL + "_2"})}
    },
    then({again}) {
        again.errors.includes("half a minute")
    }
})

feature("an identity operator gives no bundle to their own account", {
    when() {
        ec.user.logoutUser()
        signIn(ADMIN)
        return {own: call("org.moqui.admin.AccessServices.apply#GrantProposal", {userId: ADMIN, bundleGroupIdList: ["ADMIN"], reason: "spec"})}
    },
    then({own}) {
        own.applied == false
        own.reasonCode == "OWN_ACCOUNT"
    }
})

feature("a session changes its own email address or provider link only after a recent sign-in; an administrator changes another's after one too", {
    when() {
        const account = () => one("moqui.security.UserAccount", {userId: OTHER})
        // the spec's password again and no factor (an earlier feature set another password and issued codes)
        sys(() => {
            ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", OTHER).deleteAll()
            const row = ec.entity.find("moqui.security.UserAccount").condition("userId", OTHER).one()
            row.setFields({currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2", passwordSalt: "",
                passwordBase64: "N", successiveFailedLogins: 0, disabled: "N", disabledDateTime: null}, true, null, null)
            row.update()
        })
        const before = account()
        ec.user.logoutUser()
        signIn(OTHER)
        const nameOnly = call("update#UserAccount", {userId: OTHER, userFullName: "Guard Other Renamed"})
        const emailRefused = call("update#UserAccount", {userId: OTHER, emailAddress: "taken-over@example.com"})
        const linkRefused = call("update#UserAccount", {userId: OTHER, externalUserId: "sso-taken-over"})
        const afterRefusal = account()
        // OTHER has no second factor: the password confirms it
        const confirmed = confirm()
        const emailChanged = call("update#UserAccount", {userId: OTHER, emailAddress: "guard-other-new@example.com"})
        const afterConfirm = account().emailAddress
        ec.user.logoutUser()
        signIn(ADMIN)
        // another account's email address: an administrator too confirms who they are first
        const adminRefused = call("update#UserAccount", {userId: OTHER, emailAddress: before.emailAddress, userFullName: before.userFullName})
        const afterAdminRefusal = account().emailAddress
        confirm()
        const byAdmin = call("update#UserAccount", {userId: OTHER, emailAddress: before.emailAddress, userFullName: before.userFullName})
        return {nameOnly, emailRefused, linkRefused, afterRefusal, before, confirmed, emailChanged, afterConfirm, adminRefused,
            afterAdminRefusal, byAdmin, restored: account().emailAddress}
    },
    then({nameOnly, emailRefused, linkRefused, afterRefusal, before, confirmed, emailChanged, afterConfirm, adminRefused, afterAdminRefusal,
            byAdmin, restored}) {
        adminRefused.errors.includes("Confirm it is you")
        afterAdminRefusal == "guard-other-new@example.com"
        nameOnly.errors == ""
        emailRefused.errors.includes("Confirm it is you")
        linkRefused.errors.includes("An account administrator changes that")
        afterRefusal.emailAddress == before.emailAddress
        afterRefusal.externalUserId == before.externalUserId
        confirmed.reauthenticated == true
        emailChanged.errors == ""
        afterConfirm == "guard-other-new@example.com"
        byAdmin.errors == ""
        restored == before.emailAddress
    }
})

// OWASP ASVS v5.0.0-6.4.6 (Configuration: user-facade/password@admin-reset-only, off as it ships). The same administrator,
// after the same recent sign-in, may and may not. Does not prove: that nobody writes the row in the database or by an import.
feature("with password@admin-reset-only an administrator has a reset mailed and chooses no password, for a new account either", {
    when() {
        const stamp = Date.now()
        const passwordOf = (password) => ({newPassword: password, newPasswordVerify: password})
        const person = (name) => ({username: name + stamp, emailAddress: name + stamp + "@example.com", userFullName: "Guard " + name})
        const set = (password) => call("update#Password", {userId: OTHER, oldPassword: "ignored", ...passwordOf(password)})
        const account = (name) => one("moqui.security.UserAccount", {username: name + stamp})
        signIn(ADMIN)
        confirm()
        const allowed = set("Harbor-cedar-41!")
        const on = withConf("user-facade/password@admin-reset-only", "true", () => {
            const refused = set("Harbor-cedar-42!")
            const created = call("create#UserAccount", {...person("guardchosen"), ...passwordOf("Harbor-cedar-43!")})
            const forReset = call("create#UserAccountForReset", person("guardreset"))
            const reset = call("reset#Password", {userId: OTHER})
            // the administrator's own, with the old one, and a visitor's registration are as before
            const own = call("update#Password", {oldPassword: PASSWORD, ...passwordOf("Harbor-cedar-44!")})
            ec.user.logoutUser()
            const registered = call("create#UserAccount", {...person("guardvisitor"), ...passwordOf("Harbor-cedar-45!")})
            return {refused, created, forReset, reset, own, registered}
        })
        return {allowed, on, stands: passwordIs(OTHER, "Harbor-cedar-41!"), other: one("moqui.security.UserAccount", {userId: OTHER}),
            chosen: account("guardchosen"), invited: account("guardreset"), visitor: account("guardvisitor")}
    },
    then({allowed, on, stands, other, chosen, invited, visitor}) {
        // the control: off, the administrator sets it
        allowed.updateSuccessful == true
        on.refused.errors.includes("Administrators choose no password here") && on.refused.updateSuccessful != true
        stands
        on.reset.errors == "" && other.resetPassword != null
        on.created.errors.includes("Administrators choose no password here") && chosen == null
        on.forReset.errors == "" && invited.resetPassword != null
        on.own.updateSuccessful == true
        on.registered.errors == "" && visitor != null
    }
})

// ASVS 8.2.4: the allowed addresses hold for open sessions, so a list that no sign-in reads would shut the account out. The
// caller's own address is asked in proofs/V8Authorization, whose requests have one (here there is none, which checks nothing).
feature("an account's allowed addresses are patterns a sign-in reads, whether it is changed or made", {
    when() {
        const listOf = (userId) => one("moqui.security.UserAccount", {userId}).ipAllowed ?? null
        signIn(ADMIN)
        confirm()
        const set = (ipAllowed) => {
            const {errors} = call("update#UserAccount", {userId: OTHER, ipAllowed})
            return {errors, list: listOf(OTHER)}
        }
        const taken = set("10.1.*.*, 192.168.0.1-9,fd00::1")
        const refused = ["10.1.0.0/16", "my office", "10.1.0", "10.1.0.1,", "999.1.1.1", "10.1.0.9-1", ":::", "1::2::3", "fd00"].map(set)
        const made = call("create#UserAccount", {username: "guardlist" + Date.now(), newPassword: "Harbor-cedar-46!",
            newPasswordVerify: "Harbor-cedar-46!", ipAllowed: "10.1.0.0/16"})
        return {taken, refused, made, cleared: set("")}
    },
    then({taken, refused, made, cleared}) {
        taken.errors == "" && taken.list == "10.1.*.*, 192.168.0.1-9,fd00::1"
        refused.every((one) => one.errors.includes("Allowed IPs are comma separated") && one.list == taken.list)
        made.errors.includes("Allowed IPs are comma separated")
        cleared.errors == "" && cleared.list == null
    }
})
