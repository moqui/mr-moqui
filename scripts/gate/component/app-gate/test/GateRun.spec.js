// Gate step 2, one process for each service or job (the runner starts one per item): the script heap peak in
// MOQUI_SCRIPT_STATS_FILE is kept per thread, so each item runs on this spec's thread, in a process of its own.
// A job runs as its service, called in this thread with the job's parameters, as the job runner calls it: signed in
// as the job's user, with authorization off. A service row runs the same way: the screens that call it check access,
// and the walk covers them.
// The request and result files of a gate step, under runtime://tmp/gate/ of the gate runtime: the runner writes the
// request and names it in MOQUI_GATE_REQUEST; the spec writes `<name>.result.json` beside it.
const GATE_DIR = "runtime://tmp/gate/"

function gateRequest() {
    const name = System.getProperty("MOQUI_GATE_REQUEST")
    if (!name || !/^[A-Za-z0-9._-]+\.json$/.test(name)) throw new Error("MOQUI_GATE_REQUEST must name a .json file in runtime/tmp/gate")
    return { name, value: JSON.parse(ec.resource.getLocationReference(GATE_DIR + name).getText()) }
}

function gateResult(name, value) {
    ec.resource.getLocationReference(GATE_DIR + name.replace(/\.json$/, ".result.json")).putText(JSON.stringify(value, null, 1))
}

spec({})

function callOnce(service, parameters) {
    const started = Date.now()
    let error = null
    try {
        const result = ec.service.sync().name(service).parameters(parameters ?? {}).disableAuthz().call()
        if (ec.message.hasError()) error = ec.message.getErrorsString()
        else if (result == null) error = "the call returned null"
    } catch (e) {
        error = String(e.message ?? e)
    }
    if (ec.message.hasError()) ec.message.clearErrors()
    return { ms: Date.now() - started, error }
}

feature("run the item", {
    timeout: 3600,
    allowMessageErrors: true,
    expect() {
        const { name, value: req } = gateRequest()
        if (req.user) ec.user.internalLoginUser(req.user)
        const times = []
        const errors = []
        const calls = Math.max(1, Number(req.calls ?? 1))
        for (let i = 0; i < calls; i++) {
            const one = callOnce(req.service, req.parameters)
            times.push(one.ms)
            if (one.error) errors.push(one.error.slice(0, 2000))
        }
        gateResult(name, { kind: req.kind, id: req.id, service: req.service, times, errors })
        true
    },
})
