// The second factor's codes (UserServices, crates/moqui-core/src/user/factor.rs): how long a sent one lasts and that it
// belongs to the session that asked, how printed ones are stored, and which factors a sign-in offers.
// The client's view is test/proofs/V6Authentication; which factor a sign-in asks for, case by case, is factor_tests.rs, and
// here what the services make of it; a code sent for a PASS sign-in is mr-pass's SecondFactorCode.
// In-process proofs of OWASP ASVS 5.0.0 v5.0.0-6.5.2, 6.5.5, 6.6.1, 6.6.2 and 6.6.3 (docs/security/proofs/V6-Authentication.md).
// Run: ./moq test framework --spec SignInCodes
const USER = "SIGNINCODES_SPEC"
// one whose sign-in has a code sent, counted apart from the other's
const SENT = "SIGNINCODES_SPEC_SENT"
const FACTOR = "moqui.security.UserAuthcFactor"
const PASSWORD = "Spec-sign-in-codes-7!"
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
                emailAddress: "signincodes@example.invalid", currentPassword: ec.user.hashPassword(PASSWORD), passwordHashType: "argon2",
                passwordSalt: "", passwordBase64: "N"}, true, null, null)
            account.createOrUpdate()
            account.setFields({userId: SENT, username: "signincodes.sent", emailAddress: "signincodes-sent@example.invalid"}, true, null, null)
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

feature("printed codes are stored as argon2id of one random salt a batch, each good once", {
    when() {
        const codes = Array.from(call("create#SingleUseAuthcCodes", {userId: USER}).singleUseCodes || [])
        const rows = () => Array.from(sys(() => ec.entity.find(FACTOR).condition({userId: USER, factorTypeEnumId: "UafSingleUse"})
            .condition("fromFactorId", null).conditionDate("fromDate", "thruDate", ec.user.nowTimestamp).list()))
        const stored = rows().map(row => row.factorOption)
        const right = compare(codes[2]), again = compare(codes[2]), left = rows().length
        return {count: codes.length, stored, right, again, left, wrong: compare("00000000")}
    },
    then({count, stored, right, again, left, wrong}) {
        count > 2
        stored.length == count
        stored.every(hash => hash.startsWith("$argon2id$"))
        new Set(stored.map(hash => hash.split("$")[4])).size == 1
        new Set(stored).size == count
        right == true
        again == false
        left == count - 1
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

// v5.0.0-6.3.6: what the conf turns off is neither offered, nor sent, nor set up, and the account still owes a code
feature("with emailed codes turned off none is offered, sent or set up, and the account that had only those is counted", {
    when() {
        // read as a holder of ADMIN_OVERVIEW_VIEW
        const readiness = () => {
            ec.user.internalLoginUser("john.doe")
            try {
                const found = sys(() => ec.service.sync().name("org.moqui.admin.ReadinessServices.check#InstanceSetup")
                    .parameter("providerKey", "admin.usableFactors").call())
                return JSON.stringify(Array.from(found?.checks || []))
            } finally {
                ec.user.logoutUser()
            }
        }
        noFactors()
        const mail = call("create#UserAuthcFactorEmail", {userId: USER, factorOption: "codes-off@example.invalid"}).factorId
        const on = {offers: offers(), readiness: readiness()}
        const off = withConf("user-facade/login@email-codes", "false", () => ({
            offers: offers(),
            readiness: readiness(),
            made: call("create#UserAuthcFactorEmail", {userId: USER, factorOption: "codes-off2@example.invalid"}).factorId,
            sent: call("send#AuthcCodeEmail", {factorId: mail}).singleUseFactorId,
            sentAccount: call("send#AuthcCodeUserAccountEmail", {username: "signincodes.spec"}).singleUseFactorId
        }))
        noFactors()
        const plain = withConf("user-facade/login@email-codes", "false", () => offers().required)
        // nor is an account whose one factor is a phone that was never confirmed left out
        call("create#UserAuthcFactorSms", {userId: USER, factorOption: "+15555550176"})
        const phone = withConf("user-facade/login@email-codes", "false", () => ({offers: offers(), readiness: readiness()}))
        noFactors()
        return {mail, on, off, plain, phone}
    },
    then({mail, on, off, plain, phone}) {
        on.offers.required == true
        on.offers.ids == [mail]
        on.readiness.length > 10 && !on.readiness.includes("FACTOR_KIND_OFF")
        off.offers.required == true
        off.offers.ids == []
        off.readiness.includes("FACTOR_KIND_OFF")
        off.made == null
        off.sent == null
        off.sentAccount == null
        plain == false
        phone.offers.required == true && phone.offers.ids == []
        phone.readiness.includes("FACTOR_KIND_OFF")
    }
})

feature("the addresses a sign-in's code can go to are masked until it is finished", {
    when() {
        noFactors()
        const mail = call("create#UserAuthcFactorEmail", {userId: USER, factorOption: "masked-codes@example.invalid"}).factorId
        const phone = call("create#UserAuthcFactorSms", {userId: USER, factorOption: "+15555550177"}).factorId
        setFactor({factorId: phone, needsValidation: "N"})
        const shown = () => Object.fromEntries(Array.from(call("get#ExternalUserAuthcFactorInfo", {}).sendableFactors || [])
            .map(row => [row.factorId === mail ? "mail" : row.factorId === phone ? "phone" : row.factorId, row.factorOption]))
        try {
            ec.user.logoutUser()
            ec.user.loginUser("signincodes.spec", PASSWORD)
            const waiting = {userId: ec.user.userId, shown: shown()}
            ec.user.internalLoginUser("signincodes.spec", true)
            const {maskedAddresses} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
            return {waiting, signedIn: shown(), choices: maskedAddresses(["annika@example.invalid", "anton@example.invalid",
                "a@example.invalid", "+15555550177", "+15555551177", "one@example.org"]), same: maskedAddresses(["+15555550177", "+25555550177"])}
        } finally {
            ec.message.clearErrors()
            logout()
            noFactors()
        }
    },
    then({waiting, signedIn, choices, same}) {
        waiting.userId == null
        choices == ["ann•••@example.invalid", "an•••@example.invalid", "a•••@example.invalid", "•••0177", "•••1177", "o•••@example.org"]
        same == ["•••0177 (1)", "•••0177 (2)"]
        waiting.shown == {mail: "m•••@example.invalid", phone: "•••77"}
        signedIn == {mail: "masked-codes@example.invalid", phone: "+15555550177"}
    }
})

feature("the address a code was sent to is masked until the sign-in is finished", {
    when() {
        const capture = ec.factory.getTool("MailCapture")
        const said = (name, parameters) => {
            ec.message.clearAll()
            const {errors} = call(name, parameters)
            const told = Array.from(ec.message.messageInfos || []).map(info => String(info.message ?? info)).join(" | ")
            ec.message.clearAll()
            return errors || told
        }
        const factorId = "SIGNINCODES_SPEC_MAIL"
        capture.enable()
        try {
            // two whose first letter and domain are the same: the message names the one sent to as the choice showed it
            sys(() => [[factorId, "signincodes-sent"], [factorId + "_2", "sam-codes"]].forEach(([id, name]) => ec.entity.makeValue(FACTOR)
                .setAll({factorId: id, userId: SENT, factorTypeEnumId: "UafEmail", needsValidation: "N",
                    factorOption: name + "@example.invalid", fromDate: 0}).create()))
            ec.user.logoutUser()
            ec.user.loginUser("signincodes.sent", PASSWORD)
            const waiting = {userId: ec.user.userId, choices: Array.from(call("get#ExternalUserAuthcFactorInfo", {}).sendableFactors || [])
                .map(row => row.factorOption).sort(), said: said("send#ExternalAuthcCode", {factorId})}
            ec.user.internalLoginUser("signincodes.sent", true)
            return {waiting, signedIn: said("send#AuthcCodeEmail", {factorId})}
        } finally {
            logout()
            sys(() => ec.entity.find(FACTOR).condition("userId", SENT).deleteAll())
            ec.factory.waitWorkerPoolEmpty()
            capture.reset()
        }
    },
    then({waiting, signedIn}) {
        waiting.userId == null
        waiting.choices == ["sam•••@example.invalid", "sig•••@example.invalid"]
        waiting.said == "Authentication code sent to sig•••@example.invalid"
        signedIn == "Authentication code sent to signincodes-sent@example.invalid"
    }
})

// A signed-in user has codes sent to verify factors of their own; a sign-in's go through the same service.
feature("an account has so many codes sent in an hour, over all its factors, and one more is refused", {
    when() {
        noFactors()
        const capture = ec.factory.getTool("MailCapture")
        const mails = ["one", "two", "three"].map(name =>
            call("create#UserAuthcFactorEmail", {userId: USER, factorOption: name + "-codes@example.invalid"}).factorId)
        const send = factorId => call("send#ExternalAuthcCode", {factorId})
        capture.enable()
        try {
            ec.user.internalLoginUser("signincodes.spec")
            return withConf("user-facade/login@sent-codes-per-hour", "2", () =>
                ({first: send(mails[0]), again: send(mails[0]), second: send(mails[1]), third: send(mails[2])}))
        } finally {
            logout()
            ec.factory.waitWorkerPoolEmpty()
            capture.reset()
            noFactors()
        }
    },
    then({first, again, second, third}) {
        first.errors == ""
        first.singleUseFactorId != null
        // the half minute of one address: not counted for the hour
        again.errors.includes("wait half a minute")
        again.limited == true
        second.errors == ""
        third.errors.includes("Too many codes were sent for this account within an hour")
        third.limited == true
        third.singleUseFactorId == null
    }
})
