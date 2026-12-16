// Shared fixed windows. A missing delta reads, zero locks, a positive delta reserves and a negative one releases.
function adjust(counterScope, counterKey, timeMillis, delta, limit, windowMillis) {
    const params = {counterScope, counterKey, timeMillis}
    if (delta != null) params.delta = delta
    if (limit != null) params.limit = limit
    if (windowMillis != null) params.windowMillis = windowMillis
    return ec.service.sync().name("org.moqui.CounterServices.adjust#BucketCounter").parameters(params).throwOnError(true).call()
}

function sms(key, day, delta, limit) {
    return adjust("SmsSend", key, new Date(day + "T00:00:00Z").getTime(), delta, limit)
}

;({adjust, sms})
