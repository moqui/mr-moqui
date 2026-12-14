// One winner per key, without confusing equality of the caller's text with equality of the scope.
// Run with ./moq test framework --spec OperationReceipt.
const modulePath = "component://framework/service/org/moqui/OperationReceipt.js"
const entity = "moqui.service.OperationReceipt"
const library = () => ec.resource.script(modulePath)
const request = {receiptKind: "spec", operationType: "spec:action", callerKey: "key", scopeKey: "site:1"}
const transaction = action => ec.transaction.runUseOrBegin(20, "Receipt test", action)

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.entity.find(entity).condition("receiptKind", "spec").deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("the complete tuple scopes keys and preserves separator boundaries and caller key limits", {
    when() {
        const lib = library()
        const keyOf = data => lib.identity({...request, ...data}).operationKey
        const first = keyOf({scopeKey: "s:a", callerKey: "b"})
        const second = keyOf({scopeKey: "s", callerKey: "a:b"})
        const long = keyOf({scopeKey: "p".repeat(255), callerKey: "x".repeat(100)})
        const reserved = keyOf({globalKey: "admin:one"})
        const max = lib.client("spec", "x".repeat(64))
        assert.throws(() => lib.client("spec", "x".repeat(65)), /Invalid client/)
        assert.throws(() => keyOf({globalKey: first}), /Reserved/)
        return {first, second, long, reserved, max}
    },
    then(out) {
        out.first != out.second
        out.long.length <= 255
        out.reserved == "admin:one"
        out.max.callerKey.length == 64
    }
})

feature("a fresh confirmation checks the preview, a replay checks access and the original input after expiry", {
    when() {
        const lib = library()
        let allowed = true
        let expired = true
        let fresh = false
        let writes = 0
        const input = {...request, previewId: "P", fingerprint: "abc", requestHash: "input"}
        const domain = {
            authorized: () => allowed,
            lockPreview: () => ({expireDate: Number(ec.user.nowTimestamp) + (expired ? -1 : 10000), fingerprint: "abc"}),
            recalculate: () => fresh ? "abc" : "other",
            apply: () => ({applied: true, resultEntityName: "t.Result", resultId: "item-" + ++writes})
        }
        const run = (data = input) => transaction(() => lib.confirm(data, domain))
        const staleDate = run()
        expired = false
        const staleData = run()
        fresh = true
        const first = run()
        const otherSite = run({...input, scopeKey: "site:2"})
        expired = true
        fresh = false
        const replay = run()
        assert.throws(() => run({...input, requestHash: "changed"}), /another operation/)
        allowed = false
        assert.throws(() => run(), /not authorized/)
        const saved = ec.entity.find(entity).condition({receiptKind: "spec", scopeKey: "site:1", callerKey: "key"}).one()
        return {writes, staleDate, staleData, first, replay, otherSite, saved: saved.getMap()}
    },
    then(out) {
        out.staleDate.reasonCode == "PREVIEW_EXPIRED"
        out.staleData.reasonCode == "PREVIEW_CHANGED"
        out.writes == 2
        out.first.resultId == "item-1"
        out.otherSite.resultId == "item-2"
        out.replay.repeated == true
        out.replay.resultId == out.first.resultId
        out.saved.resultRecordId == out.first.resultId
        out.saved.resultRecordEntityName == "t.Result"
        out.saved.completedDate != null
        out.saved.expireDate == null
    }
})

feature("overlapping claims run the action once and return the same answer after a retry", {
    when() {
        const results = parallel(2, (n, args) => {
            ec.user.internalLoginUser("john.doe")
            ec.artifactExecution.disableAuthz()
            const lib = ec.resource.script(args.path)
            let runs = 0
            const run = () => ec.transaction.runUseOrBegin(20, "Competing claim", () =>
                lib.once(args.request, () => {
                    runs++
                    sleep(60)
                    return {applied: true, owner: n}
                })
            )
            try {
                return {runsAfter: run(), runs}
            } catch (error) {
                // An overlapping insert may lose the unique key race. Retry outside the aborted transaction.
                ec.message.clearErrors()
                return {runsAfter: run(), runs}
            }
        }, {path: modulePath, request: {...request, callerKey: "overlap"}}, {transaction: false})
        return {out: Array.from(results)}
    },
    then({out}) {
        out[0].runs + out[1].runs == 1
        out[0].runsAfter.owner == out[1].runsAfter.owner
        Boolean(out[0].runsAfter.repeated) != Boolean(out[1].runsAfter.repeated)
    }
})

feature("a failed action rolls back its claim and a global key cannot move targets", {
    when() {
        const lib = library()
        const spec = {...request, globalKey: "receipt:SPEC_GLOBAL"}
        let rolledBack = false
        try {
            ec.transaction.runRequireNew(20, "Expected rollback", () =>
                lib.once(spec, () => { throw new Error("Simulated failure") })
            )
        } catch (err) {
            rolledBack = String(err).includes("Simulated failure")
            ec.message.clearErrors()
        }
        const empty = !lib.previous(spec)
        const result = transaction(() => lib.once(spec, () => ({applied: true})))
        assert.throws(() => lib.previous({...spec, scopeKey: "another"}), /another operation/)
        return {rolledBack, empty, result}
    },
    then(out) {
        out.rolledBack == true
        out.empty == true
        out.result.applied == true
    }
})

feature("only a completed receipt is reopened, and it then takes a new result", {
    when() {
        const lib = library()
        const reopenRequest = {...request, callerKey: "reopen"}
        transaction(() => lib.complete(lib.claim(reopenRequest).row, JSON.stringify({first: true})))
        const pendingRefused = transaction(() => {
            const {row} = lib.claim({...request, callerKey: "reopen-pending"})
            try {
                lib.reopen(row)
                return false
            } catch (error) {
                return /completed receipt/.test(error.message)
            }
        })
        transaction(() => {
            const row = lib.previous(reopenRequest, true)
            lib.reopen(row)
            lib.complete(row, JSON.stringify({second: true}))
        })
        return {pendingRefused, kept: JSON.parse(lib.previous(reopenRequest).resultJson)}
    },
    then(out) {
        out.pendingRefused == true
        out.kept.second == true
    }
})
