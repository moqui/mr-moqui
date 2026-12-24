// What the mails to an account's own user share (FactorRecovery.js, AccountNotice.js): where they go, whether they can go,
// and one mail.
const {find, one, rows, text, toMillis, nowMillis} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const ACCOUNT = "moqui.security.UserAccount"
const FACTOR = "moqui.security.UserAuthcFactor"

const accountOf = userId => find(ACCOUNT, {userId}).useCache(false).one()
// Closed for good, or nobody's: a lock after failed sign-ins has a date and ends by itself.
const closed = account =>
    !account ||
    account.displayAccount === "Y" ||
    (account.disabled === "Y" && !account.disabledDateTime) ||
    (!!account.terminateDate && toMillis(account.terminateDate) <= nowMillis())
const openAt = (row, at) => (toMillis(row.fromDate) ?? -Infinity) <= at && (toMillis(row.thruDate) ?? Infinity) > at

// Whether a mail of each template can go out: it names a From address and a mail server that sends.
const canMail = templates =>
    templates.every(emailTemplateId => {
        const template = one("moqui.basic.email.EmailTemplate", {emailTemplateId})
        const server = template?.emailServerId ? one("moqui.basic.email.EmailServer", {emailServerId: template.emailServerId}) : null
        return !!text(template?.fromAddress) && !!text(server?.smtpHost) && server.disabled !== "Y"
    })
// The addresses and phones that are shown to be the owner's: the account's address, one the owner verified, a factor that
// was confirmed (open at that time, or with since at some time after it). Whoever holds the mailbox alone does not hold the
// others. proven: the addresses without the account's own, which anybody who may change the account sets.
function contacts(userId, at, since = at) {
    const account = accountOf(userId)
    const inTime = factor => (toMillis(factor.fromDate) ?? -Infinity) <= at && (toMillis(factor.thruDate) ?? Infinity) > since
    const factors = rows(FACTOR, {userId}).filter(factor => inTime(factor) && !factor.fromFactorId && factor.needsValidation !== "Y")
    const of = kind => factors.filter(factor => factor.factorTypeEnumId === kind).map(factor => text(factor.factorOption))
    const verified = rows("moqui.security.public.VerifiedAddress", {userId}).map(found => text(found.emailAddress))
    const proven = [...verified, ...of("UafEmail")]
    return {
        account,
        addresses: distinct([text(account?.emailAddress), ...proven]),
        proven: distinct(proven),
        phones: ec.user.loginRules.phoneCodes ? [...new Set(of("UafSms"))].filter(Boolean) : []
    }
}
// One mailbox and no list: a mail's To takes several with commas, and a field that anybody fills may hold them.
const isAddress = address => /^[^\s,;:<>()[\]"\\@]+@[^\s,;:<>()[\]"\\@]+$/.test(address)
// The addresses once each, whatever their case, the first first.
function distinct(addresses) {
    const found = new Map()
    for (const address of addresses) if (isAddress(address) && !found.has(address.toLowerCase())) found.set(address.toLowerCase(), address)
    return Array.from(found.values())
}
function sendMail(emailTemplateId, toAddress, bodyParameters) {
    const out = ec.service
        .sync()
        .name("org.moqui.mail.EmailServices.send#EmailTemplate")
        // no EmailMessage row: its body would keep the code or the link in clear (SEC-MAIL-65)
        .parameters({emailTemplateId, toAddresses: toAddress, createEmailMessage: false, bodyParameters})
        // of its own, so that a mail that fails leaves the caller's transaction as it is
        .requireNewTransaction(true)
        .disableAuthz()
        .call()
    if (ec.message.hasError()) {
        const failure = ec.message.getErrorsString()
        ec.message.clearErrors()
        throw new Error(failure)
    }
    // a relay that did not take it is an outcome, not an error
    if (out?.deliveryOutcome) throw new Error("the mail was not sent (" + out.deliveryOutcome + (out.notSentReason ? ", " + out.notSentReason : "") + ")")
}
;({accountOf, closed, openAt, canMail, contacts, isAddress, distinct, sendMail})
