// The users the framework's client specs (test/client, moqui test-client) log in as: sec.view.only (VIEW on Tools and
// System), sec.none.only (no artifact authz) and the load user test.load (VIEW on System, MOQUI_API and the
// Enumeration entity, no tarpit of its own), with Moqui Java's passwords, made as SecurityTestSupport.ensureUsers made
// them in a Spock setupSpec (plans/archive/ClientTestHarness.md D10, 7). The HTTP security proofs also get sec.all.only
// (AUTHZA_ALL on Tools and System), sec.lock.test (the view group, unlocked on every run), sec.ent.view and
// sec.ent.all (narrow and catch-all AT_ENTITY), sec.api.view and sec.api.all (MOQUI_API), sec.ip.v4 and sec.ip.loop
// (ipAllowed only; login is not tried here), sec.key.http (a known login key), sec.mfa.totp (a single-use factor;
// password login is not tried here) and sec.tap.user (a service tarpit and the setPreference transition), plus the
// SEC_SMT_TEST system-message remotes. The security proofs (test/proofs) also get sec.pw.proof and sec.pw.long, whose
// passwords they change, and sec.mfa.proof (two single-use codes) and sec.mfa.burst (one), which they lock with wrong
// codes, so these are set again on every run. The vault spec (test/client/VaultShared) gets sec.vault.a, .b and .c, each
// with one single-use code, set again on every run, so its REST sign-ins are strong ones (a password and a second
// factor); the recovery spec (test/client/VaultRecovery) gets sec.vault.r1 and .r2 (VAULT_RECOVERY) and sec.vault.m
// the same way; the lease spec (test/client/VaultLease) gets sec.vault.d, in SEC_VAULT_ADMIN_GROUP with VAULT_ADMIN, and
// sec.vault.e, the same way. moqui test-client framework --serve runs this spec on
// its server's scratch database; for another server run it on that server's database:
//     moqui test framework --spec ClientFixtures --db existing
// Each row is made only when it is missing, so a database kept between runs takes it again. These users are not demo
// data, so no production load can reach them. ADMIN already has REST_SCHEMA in MoquiSetupData.xml, so it is not granted
// again here.

const USERS = [
    { username: "sec.view.only", password: "Heath-ridge-83!", group: "SEC_VIEW_GROUP" },
    { username: "sec.none.only", password: "Thistle-ridge-70!", group: "SEC_NONE_GROUP" },
    { username: "test.load", password: "Iris-ridge-84!", group: "TEST_LOAD_GROUP" },
    { username: "sec.all.only", password: "Garnet-ridge-57!", group: "SEC_ALL_GROUP" },
    { username: "sec.lock.test", password: "Ochre-ridge-65!", group: "SEC_VIEW_GROUP" },
    { username: "sec.ent.view", password: "Kelp-ridge-61!", group: "SEC_ENT_VIEW_GROUP" },
    { username: "sec.ent.all", password: "Jasper-ridge-60!", group: "SEC_ENT_ALL_GROUP" },
    { username: "sec.api.view", password: "Indigo-ridge-59!", group: "SEC_API_VIEW_GROUP" },
    { username: "sec.api.all", password: "Hazel-ridge-58!", group: "SEC_API_ALL_GROUP" },
    { username: "sec.key.http", password: "Nectar-ridge-64!", group: "SEC_ENT_VIEW_GROUP" },
    { username: "sec.tap.user", password: "Yarrow-ridge-74!", group: "SEC_TAP_GROUP" },
    // the security proofs' password users (test/proofs/V6Authentication), whose passwords they change: set again below
    { username: "sec.pw.proof", password: "Violet-ridge-72!", group: "SEC_NONE_GROUP" },
    { username: "sec.pw.long", password: "Umber-ridge-71!", group: "SEC_NONE_GROUP" },
    { username: "sec.pw.screen", password: "Zinnia-ridge-88!", group: "SEC_NONE_GROUP" },
    // the MCP OAuth proofs' user (test/proofs/V10OAuth), in the seed's group that may use the MCP server
    { username: "sec.mcp.oauth", password: "Pewter-ridge-66!", group: "AGENT_MCP_USERS" },
    // the page parameters' user (test/client/PageParametersPage.spec.js), with the test app alone
    { username: "sec.page.place", password: "Tamarind-ridge-92!", group: "SEC_PAGE_GROUP" },
]

// hash_login_key("sec-test-login-key-fixed-40-chars-value"): SHA-256 hex, empty salt (login-key/@encrypt-hash-type,
// SHA-256 in MoquiDefaultConf.xml). ec.user has no hashLoginKey; hashPassword is argon2 and singleUseCodeHash salts
// with SaltySalt, so neither is the hash login_user_key looks up. The api_key / login_key header sends the plaintext.
const LOGIN_KEY_HASH = "27d4afeaef1da1588baac5f07ee8feaecf7e67e10947764177bd98c8e234357b"
// The sign-in matrix's users (test/acceptance/client/SignInPaths.spec.js): sec.signin.open signs in on every path and
// holds an expired login key; sec.signin.wrong takes the wrong credentials; sec.signin.closed is disabled for good and
// sec.signin.ended past its end date, each with a key that is otherwise good. All are set again on every run. The keys'
// plaintexts are the spec's; these are their SHA-256 hex, as LOGIN_KEY_HASH.
const SIGNIN_PASSWORD = "Walnut-ridge-73!"
const SIGNIN_KEY_HASHES = {
    expired: "d74e2aded912982371d421734ec5f3bca1854fce0a7e3ad861b364593f4a5452",
    closed: "a329ba7eb36e4376f2006a90ad448977b77d28bc8c71dc4cda4704b01d649468",
    ended: "50787aea61305610c7b26f5c207e850a0563a0ec9b675d30e317a80643cdb425",
}
const MFA_CODE = "87654321"
// sec.mfa.proof's two single-use codes (test/proofs/V6Authentication 6.6.3): one signs in, the other is refused once wrong
// codes have locked the account
const MFA_PROOF_CODES = { SEC_MFA_PROOF_A: "70316001", SEC_MFA_PROOF_B: "70316002" }
// the vault spec's users (test/client/VaultShared.spec.js): username, password, factor and single-use code
const VAULT_USERS = [
    ["sec.vault.a", "Zephyr-ridge-75!", "SEC_VAULT_A", "70318001"],
    ["sec.vault.b", "Acorn-ridge-76!", "SEC_VAULT_B", "70318002"],
    ["sec.vault.c", "Basalt-ridge-77!", "SEC_VAULT_C", "70318003"],
    // the lease spec's (test/client/VaultLease.spec.js): d makes an operational vault, so it holds VAULT_ADMIN
    ["sec.vault.d", "Clover-ridge-78!", "SEC_VAULT_D", "70318004"],
    ["sec.vault.e", "Drift-ridge-79!", "SEC_VAULT_E", "70318005"],
]
// the recovery spec's users (test/client/VaultRecovery.spec.js): two recovery holders, who hold VAULT_RECOVERY through
// SEC_VAULT_RECOVERY_GROUP, and a member whose vault they recover
const VAULT_RECOVERY_USERS = [
    ["sec.vault.r1", "Fern-ridge-81!", "SEC_VAULT_R1", "70318011", "SEC_VAULT_RECOVERY_GROUP"],
    ["sec.vault.r2", "Gorse-ridge-82!", "SEC_VAULT_R2", "70318012", "SEC_VAULT_RECOVERY_GROUP"],
    ["sec.vault.m", "Elm-ridge-80!", "SEC_VAULT_M", "70318013", "SEC_NONE_GROUP"],
]
// AT_SERVICE push name is the service's own name. The transition frame for POST /apps/setPreference is
// "{screen.location}/{transition}" (screen/render.rs), this location, not the "location#name" artifact-hit name.
const TAP_SVC = "org.moqui.impl.UserServices.set#Preference"
const TAP_TRANS = "component://webroot/screen/webroot/apps.xml/setPreference"

const one = (entity, fields) => {
    let find = ec.entity.find(entity)
    for (const [name, value] of Object.entries(fields)) find = find.condition(name, value)
    return find.one()
}
const ensure = (entity, key, fields) => {
    if (one(entity, key) != null) return
    const row = ec.entity.makeValue(entity)
    row.setFields(Object.assign({}, key, fields || {}), true, null, null)
    if (entity.startsWith("moqui.security.Artifact") || entity === "moqui.security.UserGroupPermission")
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => row.create())
    else row.create()
}
const ensureGroup = (userGroupId, description) => ensure("moqui.security.UserGroup", { userGroupId }, { description })
const ensureAuthz = (artifactAuthzId, userGroupId, artifactGroupId, authzActionEnumId) =>
    ensure("moqui.security.ArtifactAuthz", { artifactAuthzId },
        { userGroupId, artifactGroupId, authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId })
const ensureMember = (artifactGroupId, artifactName, artifactTypeEnumId, nameIsPattern) =>
    ensure("moqui.security.ArtifactGroupMember",
        { artifactGroupId, artifactName, artifactTypeEnumId }, { nameIsPattern })
// A new transaction, as Java's resetLockAccount: the unlock has to commit even when the caller's transaction is gone.
const updateAccount = (parameters) => {
    ec.message.clearErrors()
    const before = ec.message.errors.length
    const out = ec.service.sync().name("update#moqui.security.UserAccount").parameters(parameters)
        .disableAuthz().requireNewTransaction(true).call()
    if (ec.message.errors.length > before || out == null) {
        const errors = ec.message.getErrorsString()
        throw new Error(`update#UserAccount failed${errors ? ": " + errors : ""}`)
    }
    ec.message.clearErrors()
}
const ensureUser = ({ username, password, group }) => {
    const existing = one("moqui.security.UserAccount", { username })
    const userId = existing != null ? existing.userId : call("org.moqui.impl.UserServices.create#UserAccount",
        { username, newPassword: password, newPasswordVerify: password, userFullName: username }).userId
    if (one("moqui.security.UserGroupMember", { userId, userGroupId: group }) == null) {
        call("create#moqui.security.UserGroupMember", { userId, userGroupId: group, fromDate: ec.user.nowTimestamp })
    }
    if (username === "sec.lock.test") {
        updateAccount({ userId, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null })
    }
    return userId
}
// The account's own key, as getLoginKey makes it (its scope account).
// `days` from now to its end (a negative number: a key that has ended).
const ensureLoginKey = (userId, hash = LOGIN_KEY_HASH, days = 365) => {
    if (one("moqui.security.UserLoginKey", { loginKey: hash }) != null) return
    const now = ec.user.timestampMillis(ec.user.nowTimestamp)
    const fromDate = new Date(now - (days < 0 ? 2 * 24 * 60 * 60 * 1000 : 0))
    const thruDate = new Date(now + days * 24 * 60 * 60 * 1000)
    const row = ec.entity.makeValue("moqui.security.UserLoginKey")
    row.setFields({ loginKey: hash, userId, scope: "account", fromDate, thruDate }, true, null, null)
    row.create()
}
// Consuming the code sets thruDate; a later run puts the same hash back and clears thruDate.
// `attemptHash`: the sign-in a code sent to the account's email belongs to; none for a printed one.
const ensureMfa = (userId, factorId = "SEC_MFA_TOTP_FACTOR", code = MFA_CODE, attemptHash = null) => {
    const hashed = ec.user.singleUseCodeHash(code)
    const fromFactorId = attemptHash && "UserAccountEmail"
    const existing = one("moqui.security.UserAuthcFactor", { factorId })
    if (existing == null) {
        const row = ec.entity.makeValue("moqui.security.UserAuthcFactor")
        row.setFields({
            factorId, userId, factorTypeEnumId: "UafSingleUse", factorOption: hashed,
            fromDate: ec.user.nowTimestamp, needsValidation: "N", attemptHash, fromFactorId,
        }, true, null, null)
        row.create()
        return
    }
    existing.userId = userId
    existing.factorTypeEnumId = "UafSingleUse"
    existing.factorOption = hashed
    existing.attemptHash = attemptHash
    existing.fromFactorId = fromFactorId
    existing.thruDate = null
    existing.needsValidation = "N"
    existing.update()
}

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        try {
            ensureGroup("SEC_VIEW_GROUP", "Security test VIEW-only")
            ensureAuthz("SEC_VIEW_TOOLS", "SEC_VIEW_GROUP", "TOOLS_APP", "AUTHZA_VIEW")
            ensureAuthz("SEC_VIEW_SYS", "SEC_VIEW_GROUP", "SYSTEM_APP", "AUTHZA_VIEW")
            ensureGroup("SEC_NONE_GROUP", "Security test no artifact authz")
            ensureGroup("SEC_PAGE_GROUP", "Page parameters test")
            ensure("moqui.security.ArtifactGroup", { artifactGroupId: "SEC_PAGE_APP" }, { description: "Page parameters test app" })
            ensure("moqui.security.ArtifactGroupMember", { artifactGroupId: "SEC_PAGE_APP",
                artifactName: "component://framework/test/screen/PageParameterApp.xml", artifactTypeEnumId: "AT_XML_SCREEN" }, { nameIsPattern: "N", inheritAuthz: "Y" })
            ensureAuthz("SEC_PAGE_AUTHZ", "SEC_PAGE_GROUP", "SEC_PAGE_APP", "AUTHZA_ALL")
            ensureGroup("SEC_ALL_GROUP", "Security test AUTHZA_ALL")
            ensureAuthz("SEC_ALL_TOOLS", "SEC_ALL_GROUP", "TOOLS_APP", "AUTHZA_ALL")
            ensureAuthz("SEC_ALL_SYS", "SEC_ALL_GROUP", "SYSTEM_APP", "AUTHZA_ALL")

            ensureGroup("SEC_ENT_VIEW_GROUP", "Security test AT_ENTITY narrow VIEW")
            ensureGroup("SEC_ENT_ALL_GROUP", "Security test AT_ENTITY catch-all ALL")
            ensure("moqui.security.ArtifactGroup", { artifactGroupId: "SEC_ENT_NARROW" }, { description: "Security test one entity" })
            ensureMember("SEC_ENT_NARROW", "moqui.basic.Enumeration", "AT_ENTITY", "N")
            ensure("moqui.security.ArtifactGroup", { artifactGroupId: "SEC_ENT_CATCHALL" }, { description: "Security test all entities" })
            ensureMember("SEC_ENT_CATCHALL", ".*", "AT_ENTITY", "Y")
            ensureAuthz("SEC_ENT_VIEW_AUTHZ", "SEC_ENT_VIEW_GROUP", "SEC_ENT_NARROW", "AUTHZA_VIEW")
            ensureAuthz("SEC_ENT_ALL_AUTHZ", "SEC_ENT_ALL_GROUP", "SEC_ENT_CATCHALL", "AUTHZA_ALL")

            ensureGroup("SEC_API_VIEW_GROUP", "Security test MOQUI_API VIEW")
            ensureGroup("SEC_API_ALL_GROUP", "Security test MOQUI_API ALL")
            ensureAuthz("SEC_API_VIEW_AUTHZ", "SEC_API_VIEW_GROUP", "MOQUI_API", "AUTHZA_VIEW")
            ensureAuthz("SEC_API_ALL_AUTHZ", "SEC_API_ALL_GROUP", "MOQUI_API", "AUTHZA_ALL")

            ensureGroup("SEC_TAP_GROUP", "Security test tarpit")
            ensure("moqui.security.ArtifactGroup", { artifactGroupId: "SEC_TAP_SVC" }, { description: "Security test service tarpit" })
            ensureMember("SEC_TAP_SVC", TAP_SVC, "AT_SERVICE", "N")
            ensure("moqui.security.ArtifactGroup", { artifactGroupId: "SEC_TAP_TRANS" }, { description: "Security test transition tarpit" })
            ensureMember("SEC_TAP_TRANS", TAP_TRANS, "AT_XML_SCREEN_TRANS", "N")
            ensureAuthz("SEC_TAP_SVC_AUTHZ", "SEC_TAP_GROUP", "SEC_TAP_SVC", "AUTHZA_ALL")
            ensureAuthz("SEC_TAP_TRANS_AUTHZ", "SEC_TAP_GROUP", "SEC_TAP_TRANS", "AUTHZA_ALL")
            ensure("moqui.security.ArtifactTarpit", { userGroupId: "SEC_TAP_GROUP", artifactGroupId: "SEC_TAP_SVC" },
                { maxHitsCount: 3, maxHitsDuration: 60, tarpitDuration: 30 })
            ensure("moqui.security.ArtifactTarpit", { userGroupId: "SEC_TAP_GROUP", artifactGroupId: "SEC_TAP_TRANS" },
                { maxHitsCount: 3, maxHitsDuration: 60, tarpitDuration: 30 })

            ensureGroup("TEST_LOAD_GROUP", "Load test user")
            ensureAuthz("TEST_LOAD_SYS", "TEST_LOAD_GROUP", "SYSTEM_APP", "AUTHZA_VIEW")
            // /rest/s1/moqui/... (runtime/components/base/tools/data/ToolsSecurityData.xml)
            ensureAuthz("TEST_LOAD_API", "TEST_LOAD_GROUP", "MOQUI_API", "AUTHZA_VIEW")
            // /rest/e1/moqui.basic.Enumeration
            ensure("moqui.security.ArtifactGroup", { artifactGroupId: "TEST_LOAD_ENUM" }, { description: "Load test Enumeration entity" })
            ensure("moqui.security.ArtifactGroupMember",
                { artifactGroupId: "TEST_LOAD_ENUM", artifactName: "moqui.basic.Enumeration", artifactTypeEnumId: "AT_ENTITY" },
                { nameIsPattern: "N" })
            ensureAuthz("TEST_LOAD_ENUM_AUTHZ", "TEST_LOAD_GROUP", "TEST_LOAD_ENUM", "AUTHZA_VIEW")

            for (const user of USERS) ensureUser(user)
            // the proofs change sec.pw.proof's and sec.pw.long's passwords and try wrong ones: their passwords and their
            // counts of failed logins are set again on every run, so a database kept between runs takes the proofs again
            for (const [username, password] of [["sec.pw.proof", "Violet-ridge-72!"], ["sec.pw.long", "Umber-ridge-71!"], ["sec.pw.screen", "Zinnia-ridge-88!"]]) {
                updateAccount({
                    userId: one("moqui.security.UserAccount", { username }).userId,
                    currentPassword: ec.user.hashPassword(password), passwordSalt: "", passwordHashType: "argon2",
                    passwordBase64: "N", requirePasswordChange: "N", disabled: "N", successiveFailedLogins: 0,
                    disabledDateTime: null,
                })
            }
            const ipV4 = ensureUser({ username: "sec.ip.v4", password: "Maple-ridge-63!", group: "SEC_NONE_GROUP" })
            const ipLoop = ensureUser({ username: "sec.ip.loop", password: "Lilac-ridge-62!", group: "SEC_NONE_GROUP" })
            updateAccount({ userId: ipV4, ipAllowed: "10.99.99.99" })
            updateAccount({ userId: ipLoop, ipAllowed: "127.*.*.*,::1" })
            ensureLoginKey(one("moqui.security.UserAccount", { username: "sec.key.http" }).userId)
            // the sign-in matrix's users: open, wrong, closed for good and past its end date, set again on every run
            const signin = (username) => ensureUser({ username, password: SIGNIN_PASSWORD, group: "SEC_ENT_VIEW_GROUP" })
            const signinOpen = signin("sec.signin.open")
            const signinWrong = signin("sec.signin.wrong")
            const signinClosed = signin("sec.signin.closed")
            const signinEnded = signin("sec.signin.ended")
            for (const userId of [signinOpen, signinWrong]) {
                updateAccount({ userId, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null, terminateDate: null })
            }
            updateAccount({ userId: signinClosed, disabled: "Y", successiveFailedLogins: 0, disabledDateTime: null })
            updateAccount({
                userId: signinEnded, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null,
                terminateDate: new Date(ec.user.timestampMillis(ec.user.nowTimestamp) - 24 * 60 * 60 * 1000),
            })
            ensureLoginKey(signinOpen, SIGNIN_KEY_HASHES.expired, -1)
            ensureLoginKey(signinClosed, SIGNIN_KEY_HASHES.closed)
            ensureLoginKey(signinEnded, SIGNIN_KEY_HASHES.ended)
            const mfaId = ensureUser({ username: "sec.mfa.totp", password: "Saffron-ridge-69!", group: "SEC_NONE_GROUP" })
            ensureMfa(mfaId)
            // the code proof (6.6.3) uses one code and locks the account with wrong ones: both codes come back and the
            // account is unlocked on every run
            const mfaProofId = ensureUser({ username: "sec.mfa.proof", password: "Russet-ridge-68!", group: "SEC_NONE_GROUP" })
            for (const [factorId, code] of Object.entries(MFA_PROOF_CODES)) ensureMfa(mfaProofId, factorId, code)
            updateAccount({ userId: mfaProofId, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null })
            // the once proof (6.5.1) uses its code and a sent code of its own, the attempt proof (6.6.2) is refused a code
            // sent in another sign-in: all come back on every run
            const mfaOnceId = ensureUser({ username: "sec.mfa.once", password: "Mango-ridge-89!", group: "SEC_NONE_GROUP" })
            ensureMfa(mfaOnceId, "SEC_MFA_ONCE", "70316004")
            // a spare, unused: an account whose printed codes are all used asks for none
            ensureMfa(mfaOnceId, "SEC_MFA_ONCE_SPARE", "70316014")
            const mfaAttemptId = ensureUser({ username: "sec.mfa.attempt", password: "Olive-ridge-90!", group: "SEC_NONE_GROUP" })
            ensureMfa(mfaAttemptId, "SEC_MFA_ATTEMPT_A", "703165", "the digest of another sign-in's attempt")
            ensureMfa(mfaAttemptId, "SEC_MFA_ATTEMPT_B", "703166")
            // the reset proof (6.4.3): a password reset#Password would have mailed, and a code
            const mfaResetId = ensureUser({ username: "sec.mfa.reset", password: "Papaya-ridge-91!", group: "SEC_NONE_GROUP" })
            ensureMfa(mfaResetId, "SEC_MFA_RESET", "70316007")
            ensureMfa(mfaResetId, "SEC_MFA_RESET_SPARE", "70316017")
            updateAccount({
                userId: mfaResetId, currentPassword: ec.user.hashPassword("Papaya-ridge-91!"), passwordSalt: "",
                passwordHashType: "argon2", passwordBase64: "N", disabled: "N", successiveFailedLogins: 0,
                disabledDateTime: null, requirePasswordChange: "N",
                resetPassword: ec.user.hashPassword("mailedResetPassword22c"), resetPasswordSetDate: ec.user.nowTimestamp,
            })
            for (const userId of [mfaOnceId, mfaAttemptId]) {
                updateAccount({ userId, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null })
            }
            // the burst proof (6.6.3) locks it with wrong codes sent at once: unlocked on every run
            const mfaBurstId = ensureUser({ username: "sec.mfa.burst", password: "Quince-ridge-67!", group: "SEC_NONE_GROUP" })
            ensureMfa(mfaBurstId, "SEC_MFA_BURST", "70316003")
            updateAccount({ userId: mfaBurstId, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null })
            // the vault spec signs each in with the password and its code: the code comes back on every run
            for (const [username, password, factorId, code] of VAULT_USERS) {
                const vaultUserId = ensureUser({ username, password, group: "SEC_NONE_GROUP" })
                ensureMfa(vaultUserId, factorId, code)
                updateAccount({ userId: vaultUserId, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null })
            }
            ensureGroup("SEC_VAULT_RECOVERY_GROUP", "Security test vault recovery holders")
            // VAULT_RECOVERY has no seed holder. Bootstrap only this test group in the isolated
            // spec server, restoring the seal before testing any account or serving client traffic.
            const selector = "user-facade/authz@sealed-permissions"
            const sealed = ec.factory.getConfValue(selector).split(",")
            withConf(selector, sealed.filter(id => id !== "VAULT_RECOVERY").join(","), () => {
                ensure("moqui.security.UserGroupPermission", { userGroupId: "SEC_VAULT_RECOVERY_GROUP", userPermissionId: "VAULT_RECOVERY" },
                    { fromDate: ec.user.nowTimestamp })
                for (const [username, password, factorId, code, group] of VAULT_RECOVERY_USERS) {
                    const vaultUserId = ensureUser({ username, password, group })
                    ensureMfa(vaultUserId, factorId, code)
                    updateAccount({ userId: vaultUserId, disabled: "N", successiveFailedLogins: 0, disabledDateTime: null })
                }
            })
            if (ec.factory.getConfValue(selector) !== sealed.join(",")) throw new Error("Vault seal not restored")
            // The administrator already holds VAULT_ADMIN. Only a holder may delegate it.
            ensureGroup("SEC_VAULT_ADMIN_GROUP", "Security test: VAULT_ADMIN")
            if (one("moqui.security.UserGroupPermission", { userGroupId: "SEC_VAULT_ADMIN_GROUP", userPermissionId: "VAULT_ADMIN" }) == null) {
                ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                    call("create#moqui.security.UserGroupPermission", { userGroupId: "SEC_VAULT_ADMIN_GROUP", userPermissionId: "VAULT_ADMIN",
                        fromDate: ec.user.nowTimestamp })
                })
            }
            const vaultAdminId = one("moqui.security.UserAccount", { username: "sec.vault.d" }).userId
            if (one("moqui.security.UserGroupMember", { userId: vaultAdminId, userGroupId: "SEC_VAULT_ADMIN_GROUP" }) == null) {
                ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                    call("create#moqui.security.UserGroupMember", { userId: vaultAdminId, userGroupId: "SEC_VAULT_ADMIN_GROUP",
                        fromDate: ec.user.nowTimestamp })
                })
            }

            ensure("moqui.service.message.SystemMessageType", { systemMessageTypeId: "SEC_SMT_TEST" },
                { description: "Security test message type" })
            ensure("moqui.service.message.SystemMessageRemote", { systemMessageRemoteId: "SEC_SMR_HMAC" }, {
                description: "Security test HMAC", systemMessageTypeId: "SEC_SMT_TEST", messageAuthEnumId: "SmatHmacSha256",
                authHeaderName: "X-Moqui-Signature", sharedSecret: "sec-hmac-test-secret",
            })
            ensure("moqui.service.message.SystemMessageRemote", { systemMessageRemoteId: "SEC_SMR_HMAC_TS" }, {
                description: "Security test HMAC timestamp", systemMessageTypeId: "SEC_SMT_TEST",
                messageAuthEnumId: "SmatHmacSha256Timestamp", authHeaderName: "X-Moqui-Signature",
                sharedSecret: "sec-hmac-test-secret",
            })
            ensure("moqui.service.message.SystemMessageRemote", { systemMessageRemoteId: "SEC_SMR_NONE" }, {
                description: "Security test no auth", systemMessageTypeId: "SEC_SMT_TEST", messageAuthEnumId: "SmatNone",
            })
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
})

feature("#username is in #group and logs in with its password", {
    where: USERS,
    when({ username, password, group }) {
        ec.artifactExecution.disableAuthz()
        let account, member
        try {
            account = one("moqui.security.UserAccount", { username })
            member = account == null ? null : one("moqui.security.UserGroupMember", { userId: account.userId, userGroupId: group })
        } finally {
            ec.artifactExecution.enableAuthz()
        }
        const loggedIn = ec.user.loginUser(username, password)
        const userId = ec.user.userId
        if (loggedIn) logout()
        return { account, member, loggedIn, userId }
    },
    then({ account, member, loggedIn, userId }) {
        account != null
        account.disabled != "Y"
        member != null
        loggedIn
        userId == account.userId
    },
})

// loginUser outside a request has an empty client address, and an empty address skips ipAllowed, so a passing
// login would not prove the allow list. sec.ip.v4 is not this process either way. sec.mfa.totp is separate:
// loginUser returns false while a second factor is still required.
feature("#username allows only #ipAllowed and is not logged in here", {
    where: [
        { username: "sec.ip.v4", ipAllowed: "10.99.99.99" },
        { username: "sec.ip.loop", ipAllowed: "127.*.*.*,::1" },
    ],
    when({ username }) {
        ec.artifactExecution.disableAuthz()
        try {
            const account = one("moqui.security.UserAccount", { username })
            const member = account == null ? null : one("moqui.security.UserGroupMember",
                { userId: account.userId, userGroupId: "SEC_NONE_GROUP" })
            return { account, member }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ account, member, ipAllowed }) {
        account != null
        account.disabled != "Y"
        account.ipAllowed == ipAllowed
        member != null
    },
})

feature("the single-use factor is restored and a password alone is not logged in", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            const account = one("moqui.security.UserAccount", { username: "sec.mfa.totp" })
            const member = account == null ? null : one("moqui.security.UserGroupMember",
                { userId: account.userId, userGroupId: "SEC_NONE_GROUP" })
            const factor = one("moqui.security.UserAuthcFactor", { factorId: "SEC_MFA_TOTP_FACTOR" })
            return { account, member, factor, hashed: ec.user.singleUseCodeHash(MFA_CODE) }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ account, member, factor, hashed }) {
        account != null
        member != null
        factor != null
        factor.userId == account.userId
        factor.factorTypeEnumId == "UafSingleUse"
        factor.factorOption == hashed
        factor.needsValidation == "N"
        factor.thruDate == null
    },
})

feature("the code proof user is unlocked with both its single-use codes back", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            const account = one("moqui.security.UserAccount", { username: "sec.mfa.proof" })
            const factors = Object.entries(MFA_PROOF_CODES).map(([factorId, code]) =>
                ({ factor: one("moqui.security.UserAuthcFactor", { factorId }), hashed: ec.user.singleUseCodeHash(code) }))
            return { account, factors }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ account, factors }) {
        account != null
        account.disabled != "Y"
        account.successiveFailedLogins == 0
        factors.every(({ factor, hashed }) => factor != null && factor.userId == account.userId &&
            factor.factorTypeEnumId == "UafSingleUse" && factor.factorOption == hashed && factor.thruDate == null)
    },
})

feature("the access each user is given", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            const authz = (artifactAuthzId) => one("moqui.security.ArtifactAuthz", { artifactAuthzId })
            const tarpits = (userGroupId) => ec.entity.find("moqui.security.ArtifactTarpit").condition("userGroupId", userGroupId).count()
            const authzOf = (userGroupId) => ec.entity.find("moqui.security.ArtifactAuthz").condition("userGroupId", userGroupId).count()
            return {
                viewTools: authz("SEC_VIEW_TOOLS"), viewSys: authz("SEC_VIEW_SYS"), noneAuthz: authzOf("SEC_NONE_GROUP"),
                loadSys: authz("TEST_LOAD_SYS"), loadApi: authz("TEST_LOAD_API"), loadEnum: authz("TEST_LOAD_ENUM_AUTHZ"),
                loadTarpits: tarpits("TEST_LOAD_GROUP"),
            }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ viewTools, viewSys, noneAuthz, loadSys, loadApi, loadEnum, loadTarpits }) {
        viewTools.artifactGroupId == "TOOLS_APP"
        viewTools.authzActionEnumId == "AUTHZA_VIEW"
        viewSys.artifactGroupId == "SYSTEM_APP"
        viewSys.authzActionEnumId == "AUTHZA_VIEW"
        noneAuthz == 0
        loadSys.artifactGroupId == "SYSTEM_APP"
        loadApi.artifactGroupId == "MOQUI_API"
        loadApi.authzActionEnumId == "AUTHZA_VIEW"
        loadEnum.artifactGroupId == "TEST_LOAD_ENUM"
        loadTarpits == 0
    },
})

feature("the security proof fixtures", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            const authz = (artifactAuthzId) => one("moqui.security.ArtifactAuthz", { artifactAuthzId })
            const member = (artifactGroupId, artifactName) => one("moqui.security.ArtifactGroupMember", { artifactGroupId, artifactName })
            const tarpit = (artifactGroupId) => one("moqui.security.ArtifactTarpit",
                { userGroupId: "SEC_TAP_GROUP", artifactGroupId })
            const remote = (systemMessageRemoteId) => one("moqui.service.message.SystemMessageRemote", { systemMessageRemoteId })
            const lock = one("moqui.security.UserAccount", { username: "sec.lock.test" })
            const keyAccount = one("moqui.security.UserAccount", { username: "sec.key.http" })
            return {
                allTools: authz("SEC_ALL_TOOLS"), allSys: authz("SEC_ALL_SYS"),
                entView: authz("SEC_ENT_VIEW_AUTHZ"), entAll: authz("SEC_ENT_ALL_AUTHZ"),
                entNarrow: member("SEC_ENT_NARROW", "moqui.basic.Enumeration"), entCatch: member("SEC_ENT_CATCHALL", ".*"),
                apiView: authz("SEC_API_VIEW_AUTHZ"), apiAll: authz("SEC_API_ALL_AUTHZ"),
                tapSvcAuthz: authz("SEC_TAP_SVC_AUTHZ"), tapTransAuthz: authz("SEC_TAP_TRANS_AUTHZ"),
                tapSvc: member("SEC_TAP_SVC", TAP_SVC), tapTrans: member("SEC_TAP_TRANS", TAP_TRANS),
                tapSvcLimit: tarpit("SEC_TAP_SVC"), tapTransLimit: tarpit("SEC_TAP_TRANS"),
                lock, loginKey: one("moqui.security.UserLoginKey", { loginKey: LOGIN_KEY_HASH }), keyAccount,
                messageType: one("moqui.service.message.SystemMessageType", { systemMessageTypeId: "SEC_SMT_TEST" }),
                hmac: remote("SEC_SMR_HMAC"), hmacTs: remote("SEC_SMR_HMAC_TS"), noneRemote: remote("SEC_SMR_NONE"),
                schema: one("moqui.security.UserGroupPermission", { userGroupId: "ADMIN", userPermissionId: "REST_SCHEMA" }),
            }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then(row) {
        row.allTools.artifactGroupId == "TOOLS_APP"
        row.allTools.authzActionEnumId == "AUTHZA_ALL"
        row.allSys.artifactGroupId == "SYSTEM_APP"
        row.allSys.authzActionEnumId == "AUTHZA_ALL"
        row.entView.authzActionEnumId == "AUTHZA_VIEW"
        row.entNarrow.artifactTypeEnumId == "AT_ENTITY"
        row.entNarrow.nameIsPattern == "N"
        row.entAll.authzActionEnumId == "AUTHZA_ALL"
        row.entCatch.artifactTypeEnumId == "AT_ENTITY"
        row.entCatch.nameIsPattern == "Y"
        row.apiView.artifactGroupId == "MOQUI_API"
        row.apiView.authzActionEnumId == "AUTHZA_VIEW"
        row.apiAll.artifactGroupId == "MOQUI_API"
        row.apiAll.authzActionEnumId == "AUTHZA_ALL"
        row.tapSvcAuthz.authzActionEnumId == "AUTHZA_ALL"
        row.tapTransAuthz.authzActionEnumId == "AUTHZA_ALL"
        row.tapSvc.artifactTypeEnumId == "AT_SERVICE"
        row.tapSvc.nameIsPattern == "N"
        row.tapTrans.artifactTypeEnumId == "AT_XML_SCREEN_TRANS"
        row.tapTrans.nameIsPattern == "N"
        row.tapSvcLimit.maxHitsCount == 3
        row.tapSvcLimit.maxHitsDuration == 60
        row.tapSvcLimit.tarpitDuration == 30
        row.tapTransLimit.maxHitsCount == 3
        row.tapTransLimit.maxHitsDuration == 60
        row.tapTransLimit.tarpitDuration == 30
        row.lock.disabled != "Y"
        row.lock.successiveFailedLogins == 0
        row.lock.disabledDateTime == null
        row.loginKey != null
        row.loginKey.userId == row.keyAccount.userId
        row.loginKey.description == null
        row.loginKey.scope == "account"
        row.messageType != null
        row.hmac.messageAuthEnumId == "SmatHmacSha256"
        row.hmac.authHeaderName == "X-Moqui-Signature"
        row.hmac.sharedSecret == "sec-hmac-test-secret"
        row.hmacTs.messageAuthEnumId == "SmatHmacSha256Timestamp"
        row.hmacTs.sharedSecret == "sec-hmac-test-secret"
        row.noneRemote.messageAuthEnumId == "SmatNone"
        row.schema != null
    },
})

// The shared-device proofs (test/client/SecurityDevice; docs/security/Shared-Devices.md): a display account, a route group
// whose allow-list is the app list alone, a registration whose code the client spec redeems (made again on every run, since
// a code works once), and a revoked device with a known secret. The code and the secret are test values: only their hashes
// are stored, as a real registration's.
const DEVICE_CODE = "secd-evic-ecod-e234-5678"
// hash_login_key("sec-device-fixed-secret-of-43-characters-00"): SHA-256 hex, as a device's secret is kept
const DEVICE_SECRET_HASH = "898ad2b307e79bd16c94f6fcba41f328fc150d49ff721c1e08b8951a7785f1cc"
feature("the shared device fixtures", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            const day = 86400000
            ensure("moqui.security.UserAccount", { userId: "SEC_DEV_WALL" },
                { username: "sec.device.wall", userFullName: "Security test wall", displayAccount: "Y" })
            ensure("moqui.security.ArtifactGroup", { artifactGroupId: "SEC_DEV_SCREENS" }, { description: "Security test wall screens" })
            ensureMember("SEC_DEV_SCREENS", "component://webroot/screen/webroot/apps/AppList.xml", "AT_XML_SCREEN", "N")
            ensure("moqui.security.DeviceRouteGroup", { deviceRouteGroupId: "SEC_DEV_WALLS" },
                { description: "Security test walls", artifactGroupId: "SEC_DEV_SCREENS", homePath: "/apps/AppList" })
            ec.entity.find("moqui.security.DeviceCredential").condition("displayUserId", "SEC_DEV_WALL").deleteAll()
            const now = Date.now()
            const device = (deviceId, fields) => ensure("moqui.security.DeviceCredential", { deviceCredentialId: deviceId }, Object.assign({
                deviceRouteGroupId: "SEC_DEV_WALLS", displayUserId: "SEC_DEV_WALL", registeredDate: new Date(now).toISOString(),
                expireDate: new Date(now + 365 * day).toISOString(),
            }, fields))
            device("SEC_DEV_1", { deviceName: "Security test wall", registrationCodeHash: ec.user.singleUseCodeHash(DEVICE_CODE.replace(/-/g, "")),
                codeExpireDate: new Date(now + day).toISOString() })
            device("SEC_DEV_REVOKED", { deviceName: "Security test revoked wall", credentialHash: DEVICE_SECRET_HASH,
                redeemedDate: new Date(now).toISOString(), rotatedDate: new Date(now).toISOString(),
                revokedDate: new Date(now).toISOString(), stopReason: "revoked" })
            // a device whose secret is a day old: its next request replaces it
            device("SEC_DEV_ROTATE", { deviceName: "Security test rotating wall", credentialHash: DEVICE_SECRET_HASH,
                redeemedDate: new Date(now).toISOString(), rotatedDate: new Date(now - day - 60000).toISOString(),
                lastSeenDate: new Date(now).toISOString() })
            return {
                pending: one("moqui.security.DeviceCredential", { deviceCredentialId: "SEC_DEV_1" }),
                revoked: one("moqui.security.DeviceCredential", { deviceCredentialId: "SEC_DEV_REVOKED" }),
            }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ pending, revoked }) {
        pending.redeemedDate == null && pending.registrationCodeHash != null
        !String(pending.registrationCodeHash).includes("secdevic")
        revoked.revokedDate != null
    },
})
