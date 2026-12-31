// AccountNoticeLock (docs/security/Account-Notices.md): the change of an account while somebody holds the whole table of the
// notices, as a schema change or a repair does. The change waits for the notice some seconds (AccountNotice.js,
// WRITE_SECONDS), stands without it, and the log names what its owner was not told. An acceptance test, since it waits those
// seconds: a notice that cannot be written, and a lock on the account's own notices, are the regression spec AccountNotice's.
// Run when asked: ./moq accept framework --spec AccountNoticeLock
const ACCOUNT = "moqui.security.UserAccount"
const HISTORY = "moqui.security.UserLoginHistory"
const NOTICE = "moqui.security.AccountNotice"
const ANN = "ANOTLOCK_ANN"
const DAY = 86400000

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const settled = () => ec.factory.waitWorkerPoolEmpty(50)
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    if (entityName === HISTORY) row.setSequencedIdPrimary()
    row.create()
}
const account = () => ec.entity.find(ACCOUNT).condition("userId", ANN).useCache(false).one()
const notices = () => Array.from(ec.entity.find(NOTICE).condition("userId", ANN).useCache(false).list())
const rename = username => {
    const row = account()
    row.set("username", username)
    row.update()
}
const clean = () => sys(() => {
    for (const entity of [NOTICE, "moqui.security.AccountNoticeMail", HISTORY, ACCOUNT])
        ec.entity.find(entity).condition("userId", ANN).deleteAll()
})

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.factory.getTool("MailCapture").enable()
        clean()
        // an account in use: a password of some weeks ago, and a sign-in since
        sys(() => {
            const wasOff = ec.artifactExecution.disableEntityEca()
            try {
                make(ACCOUNT, {userId: ANN, username: "anotlock.ann", userFullName: "Notice lock", emailAddress: "anotlock.ann@example.com",
                    currentPassword: "not-a-hash", passwordSetDate: Date.now() - 20 * DAY, requirePasswordChange: "N", disabled: "N", timeZone: "UTC"})
                make(HISTORY, {userId: ANN, fromDate: Date.now() - DAY, successfulLogin: "Y"})
            } finally {
                if (!wasOff) ec.artifactExecution.enableEntityEca()
            }
        })
        settled()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        settled()
        clean()
        ec.factory.getTool("MailCapture").reset()
    }
})

feature("a change waits some seconds for a lock on the whole table of the notices, and stands", {
    when() {
        return sys(() => {
            const out = {}
            // the control: without the lock a change of this account is told
            rename("anotlock.before")
            settled()
            out.told = notices().length
            const start = Date.now()
            ec.transaction.runRequireNew(60, "spec", () => {
                ec.entity.runSqlStatement("transactional", "LOCK TABLE account_notice IN ACCESS EXCLUSIVE MODE", 1)
                ec.transaction.runRequireNew(60, "spec", () => rename("anotlock.after"))
            })
            out.held = Date.now() - start
            out.username = account().username
            settled()
            out.after = notices().length
            return out
        })
    },
    then({told, held, username, after}) {
        told == 1
        username == "anotlock.after"
        held >= 1000 && held < 10000
        after == told
    }
})
