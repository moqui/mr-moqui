// The second factor's codes (UserServices, crates/moqui-core/src/user/factor.rs): how long a sent one lasts and that it
// belongs to the session that asked, how printed ones are stored, and which factors a sign-in offers.
// The client's view is test/proofs/V6Authentication; a factor that ran out is factor_tests.rs.
// In-process proofs of OWASP ASVS 5.0.0 v5.0.0-6.5.2, 6.5.5, 6.6.1 and 6.6.2 (docs/security/proofs/V6-Authentication.md).
// Run: ./moq test framework --spec SignInCodes
const USER = "SIGNINCODES_SPEC"
const FACTOR = "moqui.security.UserAuthcFactor"
const SERVICES = "org.moqui.impl.UserServices."

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function call(name, parameters) {
    const out = sys(() => ec.service.sync().name(SERVICES + name).parameters(parameters).call()) || {}
    const errors = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const factor = factorId => sys(() => ec.entity.find(FACTOR).condition("factorId", factorId).one())
const setFactor = fields => sys(() => ec.service.sync().name("update#" + FACTOR).parameters(fields).call())
const millis = value => ec.user.timestampMillis(value)
const compare = code => call("compare#UserAuthcFactorCode", {userId: USER, code}).verified === true

spec({
    setupSpec() {
        sys(() => {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId: USER, username: "signincodes.spec", userFullName: "Codes Person", disabled: "N",
                emailAddress: "signincodes@example.invalid"}, true, null, null)
            account.createOrUpdate()
            ec.entity.find(FACTOR).condition("userId", USER).deleteAll()
        })
    }
})

feature("a sent code lasts ten minutes, or the conf's minutes, and an authenticator has no end unless one is given", {
    when() {
        const life = () => {
            const row = factor(call("create#SingleUseAuthcFactor", {userId: USER, fromFactorId: "UserAccountEmail"}).factorId)
            return Math.round((millis(row.thruDate) - millis(row.fromDate)) / 1000)
        }
        const totp = call("create#UserAuthcFactorTotp", {userId: USER})
        const thruDate = factor(totp.factorId).thruDate
        setFactor({factorId: totp.factorId, thruDate: ec.user.nowTimestamp})
        return {shipped: life(), set: withConf("user-facade/login@sent-code-minutes", "3", life), thruDate}
    },
    then({shipped, set, thruDate}) {
        Math.abs(shipped - 600) <= 2
        Math.abs(set - 180) <= 2
        thruDate == null
    }
})

feature("a sent code is taken in the session that asked for it and not when its attempt is another's, and a printed one in any", {
    when() {
        const sent = call("create#SingleUseAuthcFactor", {userId: USER, fromFactorId: "UserAccountEmail"})
        const own = factor(sent.factorId).attemptHash
        setFactor({factorId: sent.factorId, attemptHash: "another session's"})
        const elsewhere = compare(sent.code)
        setFactor({factorId: sent.factorId, attemptHash: own})
        const here = compare(sent.code)
        return {own, elsewhere, here, again: compare(sent.code)}
    },
    then({own, elsewhere, here, again}) {
        own != null
        elsewhere == false
        here == true
        again == false
    }
})

feature("printed codes are stored as argon2id of one random salt a batch, each good once, and codes stored before still work", {
    when() {
        const codes = Array.from(call("create#SingleUseAuthcCodes", {userId: USER}).singleUseCodes || [])
        const rows = () => Array.from(sys(() => ec.entity.find(FACTOR).condition({userId: USER, factorTypeEnumId: "UafSingleUse"})
            .condition("fromFactorId", null).conditionDate("fromDate", "thruDate", ec.user.nowTimestamp).list()))
        const stored = rows().map(row => row.factorOption)
        const right = compare(codes[2]), again = compare(codes[2]), left = rows().length
        const old = ec.entity.makeValue(FACTOR)
        old.setFields({factorId: "SIGNINCODES_OLD", userId: USER, factorTypeEnumId: "UafSingleUse", needsValidation: "N",
            factorOption: ec.user.singleUseCodeHash("40404040"), fromDate: ec.user.nowTimestamp}, true, null, null)
        sys(() => old.createOrUpdate())
        const before = compare("40404040")
        return {count: codes.length, stored, right, again, left, before, wrong: compare("00000000")}
    },
    then({count, stored, right, again, left, before, wrong}) {
        count > 2
        stored.length == count
        stored.every(hash => hash.startsWith("$argon2id$"))
        new Set(stored.map(hash => hash.split("$")[4])).size == 1
        new Set(stored).size == count
        right == true
        again == false
        left == count - 1
        before == true
        wrong == false
    }
})

feature("a sign-in offers a phone only once it was verified, and none when the conf takes no phones", {
    when() {
        const sms = call("create#UserAuthcFactorSms", {userId: USER, factorOption: "+15555550177"})
        const offered = () => Array.from(call("get#UserAuthcFactorInfo", {userId: USER}).sendableFactors || [])
            .some(row => row.factorId === sms.factorId)
        const pending = {offered: offered(), required: ec.user.secondFactorRequired(USER)}
        setFactor({factorId: sms.factorId, needsValidation: "N"})
        const verified = {offered: offered(), required: ec.user.secondFactorRequired(USER)}
        const off = withConf("user-facade/login@phone-codes", "false", () => ({offered: offered(),
            made: call("create#UserAuthcFactorSms", {userId: USER, factorOption: "+15555550178"}).factorId}))
        return {pending, verified, off}
    },
    then({pending, verified, off}) {
        pending.offered == false
        verified.offered == true
        verified.required == true
        off.offered == false
        off.made == null
    }
})
