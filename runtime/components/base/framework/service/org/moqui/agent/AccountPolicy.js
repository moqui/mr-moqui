// What is allowed to a guarded account (the permission GUARDED_ACCOUNT, such as a child's; docs/ai/Guarded-Accounts.md): the checks
// where a link, a mail account or a call to the outside is made, and the one writer of moqui.agent.AgentUserPolicy. What a row
// says is read in one place, crates/moqui-core/src/user/models.rs. CC0 plus patent grant.
const {find, one, text, unique} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const ACCOUNT = "moqui.security.UserAccount"
const POLICY = "moqui.agent.AgentUserPolicy"
// What an account with no row has: a link to another site opens after the page has asked, and nothing else is allowed
const startOf = name => (name === "allowOutsideSites" ? "Y" : "N")
const SWITCHES = ["allowLinks", "allowOutsideSites", "allowOutsideMail", "allowOutsideCalls", "allowAgentsAround", "disabled"]
// The reason code of each refusal, and its text by what was asked for
const REASON = "guardedAccount"
const REFUSALS = {
    allowLinks: "This account may not make a link that works without an account. Whoever looks after it can allow that.",
    allowOutsideMail: "This account may not use a mail account of another server. Whoever looks after it can allow that.",
    allowOutsideCalls: "This account may not call or text outside numbers. Whoever looks after it can allow that."
}

// By user id what is allowed to each guarded account of userIds. When that cannot be told each is one that nothing is allowed to.
function policies(userIds) {
    const ids = unique(userIds)
    if (!ids.length) return {}
    ec.message.pushErrors()
    try {
        const out = ec.service
            .sync()
            .name("org.moqui.agent.AccountPolicyServices.get#AccountPolicies")
            .parameter("userIdList", ids)
            .disableAuthz()
            .call()
        if (out?.policyMap && !ec.message.hasError()) return out.policyMap
        ec.logger.error("Which accounts are guarded was not read, so each counts as one: " + ec.message.errorsString)
    } catch (err) {
        ec.logger.error("Which accounts are guarded was not read, so each counts as one: " + (err?.message || err))
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    return Object.fromEntries(ids.map(id => [id, {}]))
}
// What is allowed to userId, or null for an account that is not a guarded one.
const policyOf = userId => (userId ? policies([userId])[userId] || null : null)
// Those of userIds who are guarded accounts, whatever is allowed to them.
const guardedAmong = userIds => new Set(Object.keys(policies(userIds)))
/**
 * Why one of userIds (the current user by default; nobody, the system, is asked nothing) may not do what: allowLinks, allowOutsideMail
 * or allowOutsideCalls. {reasonCode, text} with the text to be localized, or null when they may.
 */
function refusalOf(what, userIds = [ec.user.userId]) {
    const refused = Object.values(policies(userIds)).some(policy => policy[what] !== true)
    return refused ? {reasonCode: REASON, text: REFUSALS[what]} : null
}
// The same as an error of the caller's. True when it was refused.
function refuses(what, userIds) {
    const refusal = refusalOf(what, userIds)
    if (refusal) ec.message.addError(ec.l10n.localize(refusal.text))
    return !!refusal
}

// store#AccountPolicy
function store(p) {
    if (!ec.artifactExecution.authzDisabled())
        throw new Error("store#AccountPolicy is called by a service that has checked who may, with authorization disabled")
    const me = ec.user.userId
    if (!me) throw new Error(ec.l10n.localize("Sign in to say what an account may do"))
    const userId = text(p.userId)
    if (userId === me || policyOf(me)) throw new Error(ec.l10n.localize("What this account may do is not yours to say"))
    // held to the end of the transaction, so two who set the first switches at once make one row
    const account = find(ACCOUNT, {userId}).forNoKeyUpdate(true).one()
    if (!account || !policyOf(userId)) throw new Error(ec.l10n.localize("That account is not available"))
    const row = one(POLICY, {userId})
    const changes = {}
    for (const name of SWITCHES) {
        if (p[name] == null) continue
        const flag = p[name] === true ? "Y" : "N"
        const now = row?.[name] || startOf(name)
        if (flag !== now) changes[name] = flag
    }
    if (!Object.keys(changes).length) return {changed: false}
    const value = row || ec.entity.makeValue(POLICY)
    value.setFields(Object.assign({userId, setByUserId: me, setDate: ec.user.nowTimestamp}, changes), true, null, null)
    if (row) value.update()
    else value.create()
    if (!policyOf(userId).allowAgentsAround) recheckCalls(userId)
    return {changed: true}
}
// reset#AccountPolicy: who allowed it looks after the account no more. Of any account, as this allows no more than one that nobody was asked about has,
// and one that is no guarded account now may be one again. disabled is an administrator's, and stays.
function reset({userId}) {
    if (!ec.artifactExecution.authzDisabled())
        throw new Error("reset#AccountPolicy is called by a service that knows who looks after the account, with authorization disabled")
    const row = find(POLICY, {userId}).forUpdate(true).one()
    const changes = Object.fromEntries(
        SWITCHES.filter(name => name !== "disabled" && row && (row[name] || startOf(name)) !== startOf(name)).map(name => [name, startOf(name)])
    )
    if (!Object.keys(changes).length) return {changed: false}
    row.setFields({...changes, setByUserId: ec.user.userId, setDate: ec.user.nowTimestamp}, true, null, null)
    row.update()
    recheckCalls(userId)
    return {changed: true}
}
/**
 * An account became a guarded one, or agents are no longer allowed around it: in the calls it is in (of every guarded account with no
 * userId) they stop as soon as that is committed, not when the next person joins. It never fails the change that it follows.
 */
function recheckCalls(userId = null) {
    const name = "org.moqui.call.CallServices.recheck#GuardedCalls"
    try {
        if (ec.transaction.isTransactionInPlace()) ec.service.special().name(name).parameters({userId}).runOnCommit()
        else ec.service.sync().name(name).parameters({userId}).call()
    } catch (err) {
        ec.logger.error("The calls of a guarded account are not asked again: " + (err?.message || err))
    }
}

;({policyOf, guardedAmong, refusalOf, refuses, store, reset, recheckCalls})
