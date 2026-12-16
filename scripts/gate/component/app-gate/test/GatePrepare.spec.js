// Gate step 1, on the gate copy: give the walk's account a one-time password, count the rows of the entities the app
// names, and look up the ids the app's screen paths need. It changes only the gate copy.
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

feature("prepare the gate copy", {
    expect() {
        const { name, value: req } = gateRequest()
        const out = { counts: [], lookups: {}, account: null, errors: [] }
        if (req.user) {
            const account = ec.entity.find("moqui.security.UserAccount").condition("username", req.user).disableAuthz().one()
            if (!account) {
                out.errors.push(`no UserAccount with username ${req.user}`)
            } else {
                ec.entity.find("moqui.security.UserAccount").condition("userId", account.userId).disableAuthz()
                    .updateAll({
                        currentPassword: ec.user.hashPassword(req.password), passwordHashType: "argon2", passwordSalt: "",
                        passwordBase64: "N", requirePasswordChange: "N", resetPassword: null, disabled: "N",
                        disabledDateTime: null, successiveFailedLogins: 0, terminateDate: null,
                    })
                // a second factor would stop the walk's form sign-in; the copy is thrown away after the run
                let factors = 0
                if (req.removeSecondFactor !== false) {
                    try {
                        factors = ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", account.userId)
                            .disableAuthz().deleteAll()
                    } catch (e) {
                        out.errors.push(`second factors: ${e.message ?? e}`)
                    }
                }
                out.account = { userId: account.userId, secondFactorsRemoved: factors }
            }
        }
        // Components kept in the database would be written out and loaded when the gate server starts, at the version
        // production has. The gate runs the component at the gated commit and its depends-on from the runner only.
        out.databaseComponentsSkipped = []
        try {
            const kept = ec.entity.find("moqui.server.DeployedComponent").condition("storage", "database").disableAuthz().list()
            for (const row of kept) {
                if (row.status !== "deployed" && row.status !== "pending-restart") continue
                ec.entity.find("moqui.server.DeployedComponent").condition("componentName", row.componentName).disableAuthz()
                    .updateAll({ status: "gate-skipped" })
                out.databaseComponentsSkipped.push(row.componentName)
            }
        } catch (e) {
            out.errors.push(`components kept in the database: ${e.message ?? e}`)
        }
        // The copy's session key rows are sealed under the seal of the server it came from, so they do not open here
        // and every request fails. With no row and none in this runtime's seal.json, the gate server makes a new key.
        // Only sessions are lost, and the copy has none that the gate uses.
        out.sessionKeysRemoved = 0
        try {
            out.sessionKeysRemoved = Number(ec.entity.find("moqui.security.SecretKeyring").condition("purpose", "session")
                .disableAuthz().deleteAll())
        } catch (e) {
            out.errors.push(`session key rows: ${e.message ?? e}`)
        }
        for (const count of req.counts ?? []) {
            try {
                const find = ec.entity.find(count.entity).disableAuthz()
                for (const [field, v] of Object.entries(count.conditions ?? {})) find.condition(field, v)
                out.counts.push({ id: count.id, entity: count.entity, count: Number(find.count()) })
            } catch (e) {
                out.counts.push({ id: count.id, entity: count.entity, count: null, error: String(e.message ?? e) })
            }
        }
        for (const [key, lookup] of Object.entries(req.lookups ?? {})) {
            try {
                const find = ec.entity.find(lookup.entity).disableAuthz().limit(1)
                for (const [field, v] of Object.entries(lookup.conditions ?? {})) find.condition(field, v)
                if (lookup.orderBy) find.orderBy(lookup.orderBy)
                const row = find.list()[0]
                out.lookups[key] = row ? row[lookup.field] : null
            } catch (e) {
                out.lookups[key] = null
                out.errors.push(`lookup ${key}: ${e.message ?? e}`)
            }
        }
        gateResult(name, out)
        out.errors.length == 0
    },
})
