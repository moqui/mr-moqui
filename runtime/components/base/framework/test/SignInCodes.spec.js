// The second factor's codes (UserServices, crates/moqui-core/src/user/factor.rs): how long a sent one lasts and that it
// belongs to the session that asked, how printed ones are stored, and which factors a sign-in offers.
// The client's view is test/proofs/V6Authentication; which factor a sign-in asks for, case by case, is factor_tests.rs, and
// here what the services make of it.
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
        return {shipped: life(), set: withConf("user-facade/login@sent-code-minutes", "3", life),
            over: withConf("user-facade/login@sent-code-minutes", "60", life), thruDate}
    },
    then({shipped, set, over, thruDate}) {
        Math.abs(shipped - 600) <= 2
        Math.abs(set - 180) <= 2
        Math.abs(over - 600) <= 2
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

const noFactors = () => sys(() => ec.entity.find(FACTOR).condition("userId", USER).deleteAll())
// what a sign-in offers: the factors with an address to send to, and whether one is asked for
const offers = () => {
    const info = call("get#UserAuthcFactorInfo", {userId: USER})
    return {required: info.secondFactorRequired, ids: Array.from(info.sendableFactors || []).map(row => row.factorId),
        types: Array.from(info.factorTypeEnumIds || []), listed: Array.from(info.userAuthcFactorList || [])}
}

feature("a sign-in offers a phone only once it was verified, else a code to the account's email, and none when the conf takes no phones", {
    when() {
        noFactors()
        const sms = call("create#UserAuthcFactorSms", {userId: USER, factorOption: "+15555550177"})
        const pending = offers()
        setFactor({factorId: sms.factorId, needsValidation: "N"})
        const verified = offers()
        const off = withConf("user-facade/login@phone-codes", "false", () => Object.assign(offers(),
            {made: call("create#UserAuthcFactorSms", {userId: USER, factorOption: "+15555550178"}).factorId}))
        noFactors()
        return {sms: sms.factorId, pending, verified, off}
    },
    then({sms, pending, verified, off}) {
        pending.required == true
        pending.ids == ["UserAccountEmail"]
        verified.required == true
        verified.ids == [sms]
        off.required == true
        off.ids == ["UserAccountEmail"]
        off.made == null
    }
})

// A factor set up 400 days ago with the year's end that nobody chose; factor_tests.rs has the ones somebody ended.
const lapsed = (factorId, factorTypeEnumId, factorOption) => sys(() => {
    const day = days => new Date(Date.now() + days * 86400000)
    const row = ec.entity.makeValue(FACTOR)
    row.setFields({factorId, userId: USER, factorTypeEnumId, factorOption, needsValidation: "N", fromDate: day(-400), thruDate: day(-35)},
        true, null, null)
    row.create()
})
const notices = () => Array.from(sys(() => ec.entity.find("moqui.security.user.NotificationMessageByUser")
    .condition({userId: USER, topic: "AccountSignIn"}).list())).map(row => row.titleText + " " + row.messageJson)

feature("a factor that only ran out is offered beside the account's email and taken, and goes on; removed, it does not return", {
    when() {
        noFactors()
        lapsed("SIGNINCODES_MAIL", "UafEmail", "other-codes@example.invalid")
        const offered = offers()
        // the code sent to the account's own address signs in and leaves the old factor as it is
        const byAccount = compare(call("create#SingleUseAuthcFactor", {userId: USER, fromFactorId: "UserAccountEmail"}).code)
        const left = factor("SIGNINCODES_MAIL").thruDate != null
        const byFactor = compare(call("create#SingleUseAuthcFactor", {userId: USER, fromFactorId: "SIGNINCODES_MAIL"}).code)
        const kept = factor("SIGNINCODES_MAIL").thruDate == null, after = offers()
        sys(() => ec.service.sync().name("org.moqui.admin.IdentityServices.notify#LapsedFactorUsed")
            .parameters({userId: USER, factorTypeEnumId: "UafEmail"}).requireNewTransaction(true).call())
        ec.message.clearErrors()
        const told = notices()
        noFactors()
        // another factor stands: the old one is listed, to be removed, and neither offered nor taken
        lapsed("SIGNINCODES_APP", "UafTotp", ec.user.totpSecret())
        const totp = call("create#UserAuthcFactorTotp", {userId: USER, needsValidation: "N"})
        const beside = sys(() => ec.user.signInFactors(USER)), listed = offers().listed.filter(row => row.lapsed).map(row => row.factorId)
        for (const factorId of [totp.factorId, "SIGNINCODES_APP"]) call("invalidate#UserAuthcFactorEntry", {userId: USER, factorId})
        const removed = offers()
        noFactors()
        return {offered, byAccount, left, byFactor, kept, after, told, totp: totp.factorId, beside, listed, removed}
    },
    then({offered, byAccount, left, byFactor, kept, after, told, totp, beside, listed, removed}) {
        offered.required == true
        offered.ids == ["SIGNINCODES_MAIL", "UserAccountEmail"]
        byAccount == true
        left == true
        byFactor == true
        kept == true
        after.ids == ["SIGNINCODES_MAIL"]
        told.length == 1
        told[0].startsWith("A second factor past its end date was used for your account")
        told[0].includes("Email Code")
        !told[0].includes("other-codes")
        beside.factorIds == [totp]
        listed == ["SIGNINCODES_APP"]
        removed.required == false
        removed.listed.length == 0
    }
})
