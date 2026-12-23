// A PASS delegation (public/Account.js authenticateDelegation) holds through a tarpit lock of its account, which anyone's
// failed sign-ins set, and ends when the account is disabled for good (plans/archive/Security-Review-Low.md SEC-PSA-02).
// It ends twelve hours after its sign-in, or at the server's absolute session limit when that is less (ASVS 7.3.2).
// Run: ./moq test framework --spec PassDelegationLock
const ACCOUNT_JS = "component://framework/service/org/moqui/public/Account.js"
const USER = "PASS_DELEGATION_SPEC"

// A delegation of USER signed in `hours` ago, with its account set to `fields`, then authenticated as a PASS server's call
// does: whether it held, and the milliseconds it is good for then.
function authenticate(fields, hours = 0) {
    const token = ec.user.randomString(40)
    ec.artifactExecution.disableAuthz()
    try {
        let account = ec.entity.find("moqui.security.UserAccount").condition("userId", USER).one()
        if (!account) {
            account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId: USER, username: "pass.delegation.spec", userFullName: "PASS Delegation Spec"},
                true, null, null)
            account.create()
        }
        account.setFields(fields, true, null, null)
        account.update()
        const delegation = ec.entity.makeValue("moqui.security.public.DelegatedSession")
        const now = ec.user.timestampMillis(ec.user.nowTimestamp)
        // a minute is left of its fifteen, so its use extends it
        delegation.setFields({delegatedSessionId: ec.user.randomString(32), userId: USER, clientId: "SPEC_CLIENT", siteId: "SPEC_SITE",
            tokenHash: ec.user.singleUseCodeHash(token), expireDate: now + 60000}, true, null, null)
        // setFields leaves a creation stamp alone
        delegation.set("createdDate", new Date(now - hours * 3600000))
        delegation.create()
        // as the PASS authority's caller runs it, with authorization off and in the service's transaction
        ec.transaction.runUseOrBegin(null, "Error authenticating the delegation", () =>
            ec.resource.script(ACCOUNT_JS).authenticateDelegation(token, "SPEC_CLIENT", "SPEC_SITE"))
        const kept = ec.entity.find("moqui.security.public.DelegatedSession")
            .condition("delegatedSessionId", delegation.delegatedSessionId).useCache(false).one()
        return {held: true, said: "", left: ec.user.timestampMillis(kept.expireDate) - now}
    } catch (err) {
        return {held: false, said: String(err.message || err)}
    } finally {
        ec.user.logoutUser()
        ec.message.clearAll()
        ec.artifactExecution.enableAuthz()
    }
}

feature("a tarpit lock keeps the account's delegation, and an account disabled for good ends it", {
    when() {
        return {
            locked: authenticate({disabled: "Y", disabledDateTime: ec.user.nowTimestamp}),
            closed: authenticate({disabled: "Y", disabledDateTime: null}),
            open: authenticate({disabled: "N", disabledDateTime: null}),
        }
    },
    then({locked, closed, open}) {
        locked.held
        !closed.held
        closed.said.includes("Session expired")
        open.held
    }
})

feature("a delegation in use ends twelve hours after its sign-in, or at the server's absolute session limit when that is less", {
    when() {
        const open = {disabled: "N", disabledDateTime: null}
        const limited = (hours, ago) =>
            withConf("webapp-list/webapp[webroot]/session-config@absolute-hours", hours, () => authenticate(open, ago))
        return {
            // no limit set: twelve hours, the last use extending it no further
            used: authenticate(open, 3),
            nearCap: authenticate(open, 11.9),
            pastCap: authenticate(open, 12.01),
            // eight hours
            within: limited("8", 7.9),
            past: limited("8", 8.01),
            // a longer limit leaves the twelve hours
            longer: limited("24", 12.01),
        }
    },
    then({used, nearCap, pastCap, within, past, longer}) {
        used.held && used.left > 890000
        nearCap.held && nearCap.left <= 361000 && nearCap.left > 300000
        !pastCap.held && pastCap.said.includes("Session expired")
        within.held && within.left <= 361000 && within.left > 300000
        !past.held && past.said.includes("Session expired")
        !longer.held
    }
})
