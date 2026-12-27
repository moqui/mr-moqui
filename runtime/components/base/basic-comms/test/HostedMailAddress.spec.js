// A hosted or shared mail account with no incoming server is delivered here: the inbound listener's mail to its address
// is stored in it. So only a holder of EMAIL_ACCOUNT_HOSTED (the ADMIN group), or a call with authorization disabled,
// makes one, gives one another address, or makes an account one (plans/archive/Security-Review.md SEC-MAIL-01); a mail user
// still makes an account of another server.
// The quota of such an account is set by a holder too (SEC-MAIL-07), and so is storeAllowPlain, which lets a plain imap or
// pop3 store sign in without TLS (mr-moqui plans/archive/Big-Reviews1.md, Joins: storeAllowPlain).
// Run: ./moq test basic-comms --spec HostedMailAddress
const USER = "SPEC_HMA_USER"
const HOLDER = "SPEC_HMA_HOLDER"
const MAIL = "org.moqui.mail.EmailClientServices."

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entityName, fields) => {
    if (ec.entity.find(entityName).condition(fields).count() > 0) return
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const username = (userId) => userId.toLowerCase().replace(/_/g, ".")
// a call as the user, with authorization on: the user is granted the mail services, as a screen of the app grants them
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
    let out = {}
    try {
        out = ec.service.sync().name(MAIL + name).parameters(parameters).call() || {}
    } catch (e) {
        out = { thrown: String(e.message || e) }
    }
    const error = (out.thrown || "") + (ec.message.hasError() ? ec.message.getErrorsString() : "")
    ec.message.clearErrors()
    ec.user.logoutUser()
    return Object.assign({}, out, { error })
}

spec({
    setupSpec() {
        sys(() => {
            make("moqui.security.UserGroup", { userGroupId: "SPEC_HMA_MAIL", description: "Spec hosted mail users" })
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                make("moqui.security.ArtifactGroup", { artifactGroupId: "SPEC_HMA_MAIL", description: "Spec mail services" })
                make("moqui.security.ArtifactGroupMember", { artifactGroupId: "SPEC_HMA_MAIL", artifactName: "org\\.moqui\\.mail\\.EmailClientServices\\..*",
                    nameIsPattern: "Y", artifactTypeEnumId: "AT_SERVICE", inheritAuthz: "Y" })
                make("moqui.security.ArtifactAuthz", { artifactAuthzId: "SPEC_HMA_MAIL", userGroupId: "SPEC_HMA_MAIL", artifactGroupId: "SPEC_HMA_MAIL",
                    authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL" })
            })
            make("moqui.security.UserGroup", { userGroupId: "SPEC_HMA_HOLDERS", description: "Spec hosted mail holders" })
            make("moqui.security.UserGroupPermission", { userGroupId: "SPEC_HMA_HOLDERS", userPermissionId: "EMAIL_ACCOUNT_HOSTED", fromDate: ec.user.nowTimestamp })
            for (const userId of [USER, HOLDER]) {
                make("moqui.security.UserAccount", { userId, username: username(userId), userFullName: "Spec " + userId,
                    emailAddress: username(userId) + "@hosted.example.invalid" })
                make("moqui.security.UserGroupMember", { userGroupId: "SPEC_HMA_MAIL", userId, fromDate: ec.user.nowTimestamp })
            }
            make("moqui.security.UserGroupMember", { userGroupId: "SPEC_HMA_HOLDERS", userId: HOLDER, fromDate: ec.user.nowTimestamp })
        })
    },
})

feature("a mail user is refused an unclaimed hosted address and its re-address; a holder makes one; another server's account is the user's", {
    when() {
        const run = Date.now().toString(36)
        const taken = as(USER, "create#EmailAccount", { accountKindEnumId: "EakHosted", emailAddress: `postmaster-${run}@hosted.example.invalid` })
        const shared = as(USER, "create#EmailAccount", { accountKindEnumId: "EakShared", emailAddress: `hr-${run}@hosted.example.invalid` })
        const external = as(USER, "create#EmailAccount", { accountKindEnumId: "EakExternal", emailAddress: `me-${run}@elsewhere.example.invalid`,
            storeHost: "127.0.0.1", storePort: "1", storeProtocol: "imap", mailPassword: "x" })
        // an account of another server becoming hosted here, and one hosted here taking another address
        const toHosted = as(USER, "update#EmailAccount", { emailAccountId: external.emailAccountId, accountKindEnumId: "EakHosted", storeHost: "" })
        const held = as(HOLDER, "create#EmailAccount", { accountKindEnumId: "EakHosted", emailAddress: `abuse-${run}@hosted.example.invalid` })
        sys(() => ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", held.emailAccountId).one()
            .set("ownerUserId", USER).update())
        const readdress = as(USER, "update#EmailAccount", { emailAccountId: held.emailAccountId, emailAddress: `ceo-${run}@hosted.example.invalid` })
        const renamed = as(USER, "update#EmailAccount", { emailAccountId: held.emailAccountId, accountName: "Abuse desk" })
        const stored = sys(() => ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", held.emailAccountId).one())
        return { taken, shared, external, toHosted, held, readdress, renamed, stored, run }
    },
    then({ taken, shared, external, toHosted, held, readdress, renamed, stored, run }) {
        taken.error.includes("mail administrator")
        !taken.emailAccountId
        shared.error.includes("mail administrator")
        external.error == ""
        !!external.emailAccountId
        toHosted.error.includes("mail administrator")
        held.error == ""
        !!held.emailAccountId
        readdress.error.includes("mail administrator")
        renamed.error == ""
        stored.emailAddress == `abuse-${run}@hosted.example.invalid`
        stored.accountName == "Abuse desk"
    },
})

// SEC-MAIL-07: a mailbox quota is set only by a mail administrator; a new one clears the account's full mark, so an edge
// node takes its mail again, and empty is the conf's default
feature("only a mail administrator sets a hosted account's quota, which clears its full mark", {
    when() {
        const run = Date.now().toString(36)
        const held = as(HOLDER, "create#EmailAccount", { accountKindEnumId: "EakHosted", emailAddress: `quota-${run}@hosted.example.invalid` })
        // the user manages it too, but is no mail administrator
        const shared = as(HOLDER, "add#EmailAccountUser", { emailAccountId: held.emailAccountId, userId: USER, permissionEnumId: "EapManage" })
        // the mark is the account's sync state (EmailAccountSync, plans/archive/Data-Model-Review.md D4): writing it leaves the
        // account's own row (its lastUpdatedStamp) as it was
        const stampOf = () => String(sys(() => ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", held.emailAccountId)
            .useCache(false).one()).lastUpdatedStamp)
        const stampBefore = stampOf()
        sys(() => {
            const state = ec.entity.makeValue("moqui.basic.email.EmailAccountSync")
            state.setFields({ emailAccountId: held.emailAccountId, quotaFullDate: ec.user.nowTimestamp }, true, null, null)
            state.createOrUpdate()
        })
        const stampAfterMark = stampOf()
        const read = () => sys(() => ec.entity.find("moqui.basic.email.EmailAccountAndSync").condition("emailAccountId", held.emailAccountId).one())
        const byOwner = as(USER, "update#EmailAccount", { emailAccountId: held.emailAccountId, quotaBytes: "1" })
        const afterOwner = read()
        const notNumber = as(HOLDER, "update#EmailAccount", { emailAccountId: held.emailAccountId, quotaBytes: "lots" })
        const byHolder = as(HOLDER, "update#EmailAccount", { emailAccountId: held.emailAccountId, quotaBytes: "5368709120" })
        const afterHolder = read()
        const cleared = as(HOLDER, "update#EmailAccount", { emailAccountId: held.emailAccountId, quotaBytes: "" })
        const afterClear = read()
        return { shared, byOwner, afterOwner, notNumber, byHolder, afterHolder, cleared, afterClear, stampBefore, stampAfterMark }
    },
    then({ shared, byOwner, afterOwner, notNumber, byHolder, afterHolder, cleared, afterClear, stampBefore, stampAfterMark }) {
        stampAfterMark == stampBefore
        shared.error == ""
        byOwner.error.includes("mail administrator")
        afterOwner.quotaBytes == null
        afterOwner.quotaFullDate != null
        notNumber.error.includes("whole number")
        byHolder.error == ""
        Number(afterHolder.quotaBytes) == 5368709120
        afterHolder.quotaFullDate == null
        cleared.error == ""
        afterClear.quotaBytes == null
    },
})

// storeAllowPlain loosens transport security: the password goes in plain text to a server that offers no STARTTLS or STLS. Only a
// mail administrator allows it, on an account made or changed; anyone who manages the account takes it back, and a change of
// the store's host by anyone else takes it back too
feature("only a mail administrator lets a plain store sign in without TLS", {
    when() {
        const run = Date.now().toString(36)
        const server = { storeHost: "127.0.0.1", storePort: "1", storeProtocol: "imap", mailPassword: "x" }
        const allowed = (emailAccountId) => sys(() => {
            const account = ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", emailAccountId).one()
            return ec.entity.find("moqui.basic.email.EmailServer").condition("emailServerId", account.emailServerId).one().storeAllowPlain
        })
        const made = as(USER, "create#EmailAccount", Object.assign({ emailAddress: `plain-${run}@elsewhere.example.invalid`, storeAllowPlain: "Y" }, server))
        const own = as(USER, "create#EmailAccount", Object.assign({ emailAddress: `own-${run}@elsewhere.example.invalid` }, server))
        const byUser = as(USER, "update#EmailAccount", { emailAccountId: own.emailAccountId, storeAllowPlain: "Y", mailPassword: "x" })
        const afterUser = allowed(own.emailAccountId)
        sys(() => {
            const account = ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", own.emailAccountId).one()
            account.set("ownerUserId", HOLDER)
            account.update()
        })
        const byHolder = as(HOLDER, "update#EmailAccount", { emailAccountId: own.emailAccountId, storeAllowPlain: "Y", mailPassword: "x" })
        const afterHolder = allowed(own.emailAccountId)
        sys(() => {
            const account = ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", own.emailAccountId).one()
            account.set("ownerUserId", USER)
            account.update()
        })
        // the user points the store elsewhere: the allowance stays with the server it was given for
        const moved = as(USER, "update#EmailAccount", { emailAccountId: own.emailAccountId, storeHost: "127.0.0.2", mailPassword: "x" })
        const afterMoved = allowed(own.emailAccountId)
        const takenBack = as(USER, "update#EmailAccount", { emailAccountId: own.emailAccountId, storeAllowPlain: "N", mailPassword: "x" })
        const afterTaken = allowed(own.emailAccountId)
        return { made, byUser, afterUser, byHolder, afterHolder, moved, afterMoved, takenBack, afterTaken }
    },
    then({ made, byUser, afterUser, byHolder, afterHolder, moved, afterMoved, takenBack, afterTaken }) {
        made.error.includes("mail administrator")
        !made.emailAccountId
        byUser.error.includes("mail administrator")
        afterUser != "Y"
        byHolder.error == ""
        afterHolder == "Y"
        moved.error == "" && afterMoved == "N"
        takenBack.error == ""
        afterTaken != "Y"
    },
})

// SEC-MAIL-82: mail From an address of a hosted domain gets the node's DKIM signature, so an identity of such an address
// (other than the account's own) is a mail administrator's to give, on any account, made or changed to it
feature("an identity of a hosted domain's address is a mail administrator's to give", {
    when() {
        const run = Date.now().toString(36)
        const ceo = `ceo-${run}@hosted.example.invalid`
        const external = as(USER, "create#EmailAccount", { accountKindEnumId: "EakExternal", emailAddress: `mine-${run}@elsewhere.example.invalid`,
            storeHost: "127.0.0.1", storePort: "1", storeProtocol: "imap", mailPassword: "x" })
        const hosted = as(HOLDER, "create#EmailAccount", { accountKindEnumId: "EakHosted", emailAddress: `box-${run}@hosted.example.invalid` })
        sys(() => ec.entity.find("moqui.basic.email.EmailAccount").condition("emailAccountId", hosted.emailAccountId).one()
            .set("ownerUserId", USER).update())
        const held = as(HOLDER, "create#EmailAccount", { accountKindEnumId: "EakHosted", emailAddress: `desk-${run}@hosted.example.invalid` })
        const identity = (userId, account, emailAddress) => as(userId, "create#EmailIdentity", { emailAccountId: account.emailAccountId, emailAddress })
        const onExternal = identity(USER, external, ceo)
        const onHosted = identity(USER, hosted, ceo)
        const own = identity(USER, hosted, `box-${run}@hosted.example.invalid`)
        const elsewhere = identity(USER, external, `alias-${run}@elsewhere.example.invalid`)
        const changed = as(USER, "update#EmailIdentity", { emailIdentityId: elsewhere.emailIdentityId, emailAddress: ceo })
        const byHolder = identity(HOLDER, held, ceo)
        // a mail administrator adds an alias to the user's account delivered here (not one of another server), and
        // the user changes its name with its address given as it is
        const alias = `alias-${run}@hosted.example.invalid`
        const holderOnUsers = identity(HOLDER, hosted, alias)
        const holderOnExternal = identity(HOLDER, external, `other-${run}@hosted.example.invalid`)
        const renamed = as(USER, "update#EmailIdentity", { emailIdentityId: holderOnUsers.emailIdentityId,
            emailAddress: alias.toUpperCase(), displayName: "Renamed" })
        const kept = sys(() => ec.entity.find("moqui.basic.email.EmailIdentity").condition("emailIdentityId", holderOnUsers.emailIdentityId).one())
        return { external, hosted, onExternal, onHosted, own, elsewhere, changed, byHolder, holderOnUsers, holderOnExternal, renamed, kept, alias }
    },
    then({ external, hosted, onExternal, onHosted, own, elsewhere, changed, byHolder, holderOnUsers, holderOnExternal, renamed, kept, alias }) {
        holderOnUsers.error == "" && !!holderOnUsers.emailIdentityId
        holderOnExternal.error.includes("not found")
        renamed.error == ""
        kept.displayName == "Renamed" && kept.emailAddress == alias
        external.error == "" && hosted.error == ""
        onExternal.error.includes("mail administrator")
        onHosted.error.includes("mail administrator")
        own.error == ""
        elsewhere.error == ""
        changed.error.includes("mail administrator")
        byHolder.error == ""
        !!byHolder.emailIdentityId
    },
})
