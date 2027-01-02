// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The scrape targets and synthetic checks of System › Monitor › Checks: store#ScrapeTarget and store#SyntheticCheck of
// org.moqui.monitor.TelemetryServices. A target or check reaches only public addresses unless its allowPrivateNetwork is
// Y (on an instance that is not production, also when it is empty), and only a holder of MONITOR_PRIVATE_NETWORK sets Y
// or changes the URL of a row that has it: the request is the server's own, so the row's author would otherwise read
// loopback and private services with it (SEC-OUT-03, SEC-TLS-13). A link-local or metadata address is refused always,
// by the framework's HTTP client. A target's bearer token goes over https, or to this machine itself (SEC-TLS-250).

const PERMISSION = 'MONITOR_PRIVATE_NETWORK'

// key: the parameter and answer name; field: the stored key, named for its entity (K3)
const KINDS = {
    target: { entity: 'moqui.monitor.ScrapeTarget', key: 'targetId', field: 'scrapeTargetId',
        fields: ['url', 'serviceName', 'intervalSeconds', 'timeoutSeconds', 'bearerToken', 'disabled'] },
    check: { entity: 'moqui.monitor.SyntheticCheck', key: 'checkId', field: 'syntheticCheckId',
        fields: ['name', 'url', 'method', 'expectStatus', 'expectBodyContains', 'intervalSeconds', 'timeoutSeconds', 'disabled'] },
}

/** Whether a token may be sent to url, by the rule of each scrape (moqui-core telemetry/scrape.rs check_token_url). */
function keepsToken(url) {
    const parts = WebUtilities.urlParts(url)
    if (!parts) return false
    return parts.scheme === 'https' || parts.host === 'localhost' || parts.host === '::1' || /^127(\.\d+){3}$/.test(parts.host || '')
}

/** Create or update a target or check. Without MONITOR_PRIVATE_NETWORK, allowPrivateNetwork Y is refused, and so is a
 * new URL on a row that has it. */
function store(kind, p) {
    const def = KINDS[kind]
    const id = p[def.key]
    if (id == null || String(id).trim() === '') {
        ec.message.addError(def.key + ' is required')
        return {}
    }
    const existing = ec.entity.find(def.entity).condition(def.field, id).useCache(false).one()
    const flag = p.allowPrivateNetwork == null ? null : String(p.allowPrivateNetwork)
    const before = existing ? (existing.allowPrivateNetwork || '') : ''
    if (!ec.user.hasPermission(PERMISSION)) {
        const raising = flag === 'Y' && before !== 'Y'
        const moving = before === 'Y' && p.url != null && String(p.url) !== String(existing.url || '')
        if (raising || moving) {
            ec.message.addError(ec.l10n.localize(raising
                ? 'Reaching the private network needs the MONITOR_PRIVATE_NETWORK permission'
                : 'Only a holder of MONITOR_PRIVATE_NETWORK changes the URL of a row that may reach the private network'))
            return {}
        }
    }
    // a token kept from before is cleared when its address changes (Security.eecas.xml ScrapeTargetSecretMoves)
    if (kind === 'target' && p.bearerToken && !keepsToken(p.url != null ? p.url : existing && existing.url)) {
        ec.message.addError(ec.l10n.localize('A bearer token needs an https address, or one of this machine'))
        return {}
    }
    const fields = {}
    fields[def.field] = id
    for (const name of def.fields) if (p[name] != null) fields[name] = p[name]
    if (flag != null) fields.allowPrivateNetwork = flag === 'Y' ? 'Y' : flag === 'N' ? 'N' : null
    if (existing) {
        ec.service.sync().name('update#' + def.entity).parameters(fields).call()
    } else {
        ec.service.sync().name('create#' + def.entity).parameters(fields).call()
    }
    const out = {}
    out[def.key] = id
    return out
}

const operations = {
    storeTarget: (p) => store('target', p),
    storeCheck: (p) => store('check', p),
}

function execute(op, parameters) {
    if (!operations[op]) throw new Error('Unknown telemetry target operation ' + op)
    return operations[op](parameters) || {}
}

;({ execute })
