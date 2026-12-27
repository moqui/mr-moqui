// Cluster day budgets must serialize even the first reservation on an empty table.
const lib = "component://framework/service/org/moqui/BucketCounter.js"
const key = "SPEC_SHARED_QUOTA"
const day = 86400000
const when = Date.UTC(2025, 9, 5, 23, 59, 59)

spec({
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.server.BucketCounter").condition("counterKey", key).deleteAll()
    }
})

feature("a newly created budget admits two of five simultaneous reservations and refunds no more than it holds", {
    when() {
        const admitted = Array.from(parallel(5, (n, args) => {
            ec.artifactExecution.disableAuthz()
            return ec.resource.script(args.lib).adjust("MapProvider", args.key, args.when, 1, 2).allowed
        }, {lib, key, when})).filter(Boolean).length
        ec.artifactExecution.disableAuthz()
        const counters = ec.resource.script(lib)
        const rows = ec.entity.find("moqui.server.BucketCounter").condition({counterScope: "MapProvider", counterKey: key}).list()
        const start = ec.user.timestampMillis(rows[0].windowStartDate)
        const expire = ec.user.timestampMillis(rows[0].expireDate)
        const kept = counters.adjust("MapProvider", key, when).countValue
        const other = counters.adjust("BridgeMedia", key, when, 12345, 20000).countValue
        const refused = counters.adjust("BridgeMedia", key, when, 8000, 20000).allowed
        const next = counters.adjust("MapProvider", key, when + 1000).countValue
        const released = counters.adjust("MapProvider", key, when, -5).countValue
        return {admitted, count: rows.length, start, expire, kept, other, refused, next, released}
    },
    then({admitted, count, start, expire, kept, other, refused, next, released}) {
        admitted == 2
        count == 1
        start == when + 1000 - day
        expire == start + 2 * day
        kept == 2
        other == 12345
        refused == false
        next == 0
        released == 0
    }
})

feature("promotional, notice and incoming phone numbers are absent from stored keys and ids", {
    when() {
        ec.artifactExecution.disableAuthz()
        const time = Date.UTC(2021, 1, 2)
        const counts = ec.resource.script(lib)
        const keys = ["promo", "notice", "group", "groups", "pairs", "pairs-held"].map(name => name + ":+12025551234")
        for (const key of keys) counts.adjust("SmsSend", key, time, 1)
        const rows = Array.from(ec.entity.find("moqui.server.BucketCounter").condition("counterScope", "SmsSend")
            .condition("windowStartDate", new Date(time)).list())
        const hidden = rows.every(row => !row.bucketId.includes("12025551234") && !row.counterKey)
        const separate = keys.every(key => Number(counts.adjust("SmsSend", key, time).countValue) === 1)
        for (const row of rows) row.delete()
        return {hidden, separate, count: rows.length}
    },
    then({hidden, separate, count}) {
        count == 6
        hidden == true && separate == true
    }
})
