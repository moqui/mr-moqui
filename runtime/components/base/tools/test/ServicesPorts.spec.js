// System › Conf › Services and ports (plans/archive/Runtime-Config.md §3.7): the listeners switched from a screen, over
// org.moqui.admin.ListenerServices (whose rules are framework/test/AdminListeners.spec.js's and the Rust unit tests').
// The setListener transition, as a holder of LISTENER_CONTROL: a switch (SIP, live since RC8) is kept and the answer's
// notes come back as messages; without a recent sign-in it is refused with the reauth header the browser's form answers
// with "Confirm it is you"; a lockout is not an error but the form again, with the confirmation the answer named kept for
// the next render, and confirmed it goes through; a value the Change form showed and the user left as it was (its *Was)
// is not sent, so it is not kept again; a service carried on a listener (DAV) is turned off with its listener and a reason
// (plans/archive/Runtime-Config.md §3.8); a change for every member of the cluster (allMembers, §3.6) applies here, where moqui test
// runs no cluster, and is kept with a guard's refusal; on a member with others live the forms offer it and Turn on is a
// dialog. A user without the permission is refused it with the same change. The screen is
// rendered once across the suite, inside System Home's dialog, where its lists, controls and kept form are checked
// (AdminOverview.spec.js); it is not rendered here. No listeners run under moqui test, so a change is kept for their start
// (persist N here, a process property) and each setting is put back by the testkit when the spec ends.
// Run: ./moq test tools --spec ServicesPorts
const PASSWORD = "Services-ports-9!"
// in ADMIN and ADMIN_ADV, which holds LISTENER_CONTROL
const HOLDER = "SERVICES_PORTS_HOLDER"
// in ADMIN alone
const VIEWER = "SERVICES_PORTS_VIEWER"
const WEBROOT = "webapp-list/webapp[webroot]@"
const HTTP = WEBROOT + "http-listen-enabled"
const HTTPS = WEBROOT + "https-listen-enabled"
const BIND = WEBROOT + "http-bind"
const PROXIES = WEBROOT + "trusted-proxies"
const SSH = "ssh-server@enabled"
const SIP = "sip-server@enabled"
const DAV = "dav-server@enabled"
const AGENTWS = "webapp-list/webapp[webroot]/endpoint[/agentws]@enabled"
const LOCKOUT_REASON = "spec: the last way in"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
const conf = selector => String(ec.factory.getConfValue(selector) ?? "")
// signed in by an internal login: a session, not a recent sign-in
const signIn = userId => ec.user.internalLoginUser(username(userId))
// the signed-in user's password again: a recent sign-in
const confirm = () =>
    sys(() =>
        ec.service.sync().name("org.moqui.sso.RecentAuthServices.reauthenticate#User").parameters({password: PASSWORD}).call()
    )
const screens = () => ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode("html")
// a post to the transition as the browser's form sends it (JSON), kept as a process property
function post(parameters) {
    const result = screens()
        .header("Accept", "application/json")
        .render("Conf/ServicesPorts/setListener", Object.assign({persist: "N"}, parameters), "post")
    const body = result.jsonObject || {}
    const errors = [...result.errorMessages, ...(body.errors || [])].join(" | ")
    ec.message.clearAll()
    return {
        status: result.status,
        reauth: result.header("X-Moqui-Reauth"),
        errors,
        opens: (body.screenParameters || {})._openDialog || "",
        messages: Array.from(body.messageInfos || []).map(info => info.type + ": " + info.message)
    }
}
// what the transition kept for the next render of the screen, taken out as the screen takes it
function pending() {
    const kept = ec.web.sessionAttributes.remove("listenerConfirm")
    return kept ? JSON.parse(kept) : {}
}
// the screen's actions run with get#Listeners answering `answer` and `kept` as the change the session kept, for a holder
// of LISTENER_CONTROL (the screen is rendered once, on Home): the screen's variables as the actions leave them
function screenActions(answer, kept) {
    const source = ec.resource.getLocationText("component://tools/screen/System/Conf/ServicesPorts.xml")
    const actions = /^    <actions><script><!\[CDATA\[([\s\S]*?)\]\]><\/script><\/actions>/m.exec(source)[1]
    const state = {
        ec: {
            l10n: ec.l10n,
            logger: ec.logger,
            user: {hasPermission: () => true},
            message: {hasError: () => false, clearErrors: () => {}},
            service: {sync: () => ({name: () => ({call: () => Object.assign({running: false, recentChanges: []}, answer)})})},
            web: {sessionAttributes: {remove: () => (kept ? JSON.stringify(kept) : null)}}
        },
        servicesAllowed: null,
        servicesAvailable: null,
        servicesRunning: null,
        servicesCluster: null,
        servicesClusterText: null,
        servicesAccessOptions: null,
        servicesRows: null,
        servicesSettingRows: null,
        servicesSubRows: null,
        servicesChangeRows: null,
        servicesConfirm: null
    }
    runInContext(actions, state)
    return state
}

spec({
    setupSpec() {
        sys(() => {
            for (const [userId, groups] of [
                [HOLDER, ["ADMIN", "ADMIN_ADV"]],
                [VIEWER, ["ADMIN"]]
            ]) {
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() === 0) {
                    const account = ec.entity.makeValue("moqui.security.UserAccount")
                    account.setFields(
                        {userId, username: username(userId), userFullName: "Services and ports spec"},
                        true,
                        null,
                        null
                    )
                    account.create()
                }
                const account = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
                account.setFields(
                    {
                        currentPassword: ec.user.hashPassword(PASSWORD),
                        passwordHashType: "argon2",
                        passwordSalt: "",
                        passwordBase64: "N",
                        successiveFailedLogins: 0,
                        disabled: "N",
                        disabledDateTime: null,
                        requirePasswordChange: "N"
                    },
                    true,
                    null,
                    null
                )
                account.update()
                ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", userId).deleteAll()
                ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                    ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
                    for (const userGroupId of groups) {
                        const member = ec.entity.makeValue("moqui.security.UserGroupMember")
                        member.setFields({userGroupId, userId, fromDate: 0}, true, null, null)
                        member.create()
                    }
                })
            }
        })
        // each setting the features change is put back when the spec ends; they start from HTTPS the only way in (HTTP and
        // SSH off, every address, no proxy) and SIP off
        for (const selector of [HTTP, HTTPS, BIND, PROXIES, SSH, SIP, DAV, AGENTWS]) setConf(selector, null)
        for (const [selector, value] of [
            [HTTP, "false"],
            [HTTPS, "true"],
            [BIND, ""],
            [PROXIES, ""],
            [SSH, "false"],
            [SIP, "false"],
            [DAV, "true"]
        ])
            if (conf(selector) !== value) setConf(selector, value)
    },
    cleanupSpec() {
        sys(() => {
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                for (const userId of [HOLDER, VIEWER])
                    ec.entity.find("moqui.security.UserGroupMember").condition("userId", userId).deleteAll()
            })
        })
        ec.user.internalLoginUser("john.doe")
    }
})

feature(
    "a holder turns SIP on from the screen: kept for the next start, the answer's notes are messages, and Confirm it is you first",
    {
        when() {
            signIn(HOLDER)
            const stale = post({name: "SIP", enabled: "true"})
            const sipAfterStale = conf(SIP)
            confirm()
            const on = post({name: "SIP", enabled: "true"})
            return {stale, sipAfterStale, on, sipAfter: conf(SIP)}
        },
        then({stale, sipAfterStale, on, sipAfter}) {
            // refused for want of a recent sign-in: the error and the header the browser's form answers by asking, then sending again
            stale.errors.includes("Confirm it is you")
            stale.reauth == "required"
            sipAfterStale == "false"
            on.status == 200
            on.errors == ""
            on.opens == ""
            on.messages.includes("success: SIP set on; no listeners run in this process: they read it when they start")
            on.messages.some(
                message =>
                    message.startsWith("info: sip-server@enabled true: set as a process property") &&
                    message.includes("no listeners run in this process: they read it when they start")
            )
            sipAfter == "true"
        }
    }
)

feature("a lockout is the form again with its confirmation, and confirmed the change goes through", {
    when() {
        signIn(HOLDER)
        confirm()
        const turnOff = {name: "HTTPS", enabled: "false", reason: LOCKOUT_REASON, endNow: "Y"}
        const refused = post(turnOff)
        const kept = pending()
        const httpsKept = conf(HTTPS)
        const confirmed = post(Object.assign({confirmLockout: "Y"}, turnOff))
        return {refused, kept, httpsKept, confirmed, keptAfter: pending(), httpsAfter: conf(HTTPS)}
    },
    then({refused, kept, httpsKept, confirmed, keptAfter, httpsAfter}) {
        // not an error: the refusal as a message, Home's dialog opened, the form kept for the next render with the
        // confirmation the answer named and what was asked
        refused.status == 200
        refused.errors == ""
        refused.opens == "ServicesPorts"
        refused.messages.some(
            message => message.startsWith("warning: Not changed yet:") && message.includes("leaves no way in over the network")
        )
        kept.confirm == "confirmLockout"
        kept.name == "HTTPS"
        kept.enabled == false
        kept.reason == LOCKOUT_REASON
        kept.endNow == true
        kept.persist == false
        kept.message.includes("`moqui operator listener HTTPS on`")
        httpsKept == "true"
        confirmed.errors == ""
        confirmed.messages.some(message => message.startsWith("success: HTTPS set off"))
        confirmed.messages.some(message => message.startsWith("info: No way in over the network is left"))
        keptAfter.confirm == null
        httpsAfter == "false"
    }
})

feature("a holder turns a carried service off from its row: with a reason, its switch alone", {
    when() {
        // HTTPS on, which the lockout feature turned off: the service's change leaves it as it is
        setConf(HTTPS, "true")
        signIn(HOLDER)
        confirm()
        const noReason = post({name: "HTTPS", service: "dav", enabled: "false"})
        const davAfterRefusal = conf(DAV)
        const off = post({name: "HTTPS", service: "dav", enabled: "false", reason: "spec: DAV off"})
        return {noReason, davAfterRefusal, off, davAfter: conf(DAV), httpsAfter: conf(HTTPS)}
    },
    then({noReason, davAfterRefusal, off, davAfter, httpsAfter}) {
        noReason.errors.includes("A reason is required to turn HTTPS's dav off")
        davAfterRefusal == "true"
        off.errors == ""
        off.opens == ""
        off.messages.some(message => message.startsWith("success: DAV: WebDAV, CalDAV and CardDAV (/dav) set off"))
        off.messages.some(message => message.startsWith("info: dav-server@enabled false: set as a process property"))
        davAfter == "false"
        httpsAfter == "true"
    }
})

// moqui test runs no cluster: a change asked for every member is made here, and the answer's note, a message, says it was
// not published; refused by a guard, the form kept for the next render asks it for every member again
feature("a change for every member of the cluster applies here with the note it was not published, and is kept with a refusal", {
    when() {
        setConf(DAV, "false")
        setConf(HTTPS, "true")
        signIn(HOLDER)
        confirm()
        const on = post({name: "HTTPS", service: "dav", enabled: "true", allMembers: "Y"})
        const davAfter = conf(DAV)
        const refused = post({name: "HTTPS", enabled: "false", reason: LOCKOUT_REASON, allMembers: "Y"})
        return {on, davAfter, refused, kept: pending(), httpsAfter: conf(HTTPS)}
    },
    then({on, davAfter, refused, kept, httpsAfter}) {
        on.errors == ""
        on.messages.some(message => message.startsWith("success: DAV: WebDAV, CalDAV and CardDAV (/dav) set on"))
        on.messages.some(message => message.startsWith("info: Not published to the cluster: this server has not joined a cluster"))
        davAfter == "true"
        refused.opens == "ServicesPorts"
        kept.confirm == "confirmLockout"
        kept.allMembers == true
        httpsAfter == "true"
    }
})

feature("Agent Code's socket is turned on for a dev instance only, or on, from its row", {
    when() {
        signIn(HOLDER)
        confirm()
        // from on (true), the conf's default dev being the value it has now
        const on = post({name: "HTTPS", service: "agentws", enabled: "true", serviceValue: "true"})
        const onAfter = conf(AGENTWS)
        const dev = post({name: "HTTPS", service: "agentws", enabled: "true", serviceValue: "dev"})
        const devAfter = conf(AGENTWS)
        const wrong = post({name: "HTTPS", service: "agentws", enabled: "true", serviceValue: "always"})
        return {dev, devAfter, wrong, on, onAfter}
    },
    then({dev, devAfter, wrong, on, onAfter}) {
        on.errors == ""
        onAfter == "true"
        dev.errors == ""
        dev.messages.some(message => message.startsWith("success: Agent Code socket (/agentws) and its descriptor set on (dev)"))
        devAfter == "dev"
        wrong.errors.includes("does not turn HTTPS's agentws on: one of true, dev")
    }
})

feature("a user without LISTENER_CONTROL is refused the transition with a change a holder makes", {
    when() {
        setConf(SIP, "false")
        signIn(VIEWER)
        confirm()
        return {refused: post({name: "SIP", enabled: "true"}), sipAfter: conf(SIP)}
    },
    then({refused, sipAfter}) {
        refused.errors.includes("Condition failed for transition")
        refused.messages.length == 0
        sipAfter == "false"
    }
})

// The Change form shows HTTP's port and carries it as portWas: left as it was it is not sent, changed it is. What the
// transition sent is what it keeps for the form when a guard refuses (here the public HTTP one, HTTP being off on every
// address with no proxy).
feature("the Change form sends only what the user changed: a value left as it was is not asked again", {
    when() {
        signIn(HOLDER)
        confirm()
        const port = conf(WEBROOT + "http-listen-port")
        const turnOn = {name: "HTTP", enabled: "true", portWas: port, host: "", hostWas: ""}
        const left = post(Object.assign({port}, turnOn))
        const leftKept = pending()
        const changed = post(Object.assign({port: "18081"}, turnOn))
        return {left, leftKept, changedKept: pending(), httpAfter: conf(HTTP)}
    },
    then({left, leftKept, changedKept, httpAfter}) {
        left.opens == "ServicesPorts"
        leftKept.confirm == "confirmPublicHttp"
        leftKept.port == ""
        changedKept.port == "18081"
        httpAfter == "false"
    }
})

// The kept form's rule, run over the screen's actions with an answer and a kept change of its own (the screen is rendered
// once, on Home): a busy port shows the port and address to change at the running values, carried as their *Was, so left
// as they are they are not sent; a port the request carried is shown as asked and sent as it is.
feature("a busy port's form shows the port to change; a port the request carried is sent as asked", {
    expect() {
        const http = {
            name: "HTTP",
            state: "not-running",
            enabled: false,
            switchable: true,
            portSelector: WEBROOT + "http-listen-port",
            port: "8080",
            hostSelector: BIND,
            host: "",
            ownSettingList: [],
            subServiceList: [],
            settingList: []
        }
        const kept = more =>
            Object.assign(
                {name: "HTTP", enabled: true, port: "", host: "", access: "", reason: "", persist: true, endNow: false},
                {confirmLockout: false, confirmPublicHttp: true, confirmDependents: false, confirm: "", message: "refused"},
                more
            )
        const run = pending => screenActions({listenerList: [http]}, pending).servicesConfirm
        const busy = run(kept({reasonCode: "portBusy"}))
        assert(busy.portBusy && busy.showPort && busy.showHost && !busy.showAccess, JSON.stringify(busy))
        assert.equal(busy.port, "8080")
        assert.equal(busy.portWas, "8080")
        assert.equal(busy.confirm, "")
        assert.equal(busy.confirmPublicHttp, "Y")
        const carried = run(kept({port: "18080", confirm: "confirmLockout", reasonCode: "lockout"}))
        assert(carried.showPort && !carried.showHost && !carried.portBusy, JSON.stringify(carried))
        assert.equal(carried.port, "18080")
        assert.equal(carried.portWas, "")
        assert.equal(carried.confirm, "confirmLockout")
    }
})

// The carried services' rule, run over the screen's actions with an answer of its own (the screen is rendered once, on
// Home): a holder gets Turn off for one whose switch is on and Turn on for one whose switch is off (a choice of on or on for
// a dev instance only for Agent Code's socket), a service under a switch that is off says so, and one this server's host
// did not build has no control and says it is not in this build.
feature("a carried service's row offers the change its switch allows", {
    expect() {
        const service = (name, more) =>
            Object.assign({name, title: name, listeners: ["HTTPS", "HTTP"], selector: name + "@enabled", value: "true",
                source: "conf file", on: true, switchOn: true, under: null, underOn: null, built: true}, more)
        const https = {
            name: "HTTPS", state: "not-running", enabled: true, switchable: true, portSelector: WEBROOT + "https-listen-port",
            port: "8443", hostSelector: BIND, host: "", ownSettingList: [], settingList: [],
            subServiceList: [
                service("dav"),
                service("mcp", {value: "true", on: false, under: "llm-facade@enabled", underOn: false}),
                service("gateway", {value: "false", on: false, switchOn: false}),
                service("termws", {built: false}),
                service("agentws", {value: "dev", on: false, switchOn: false, onValues: ["true", "dev"], onDefault: "dev"})
            ]
        }
        const state = screenActions({listenerList: [https]}, null)
        const rows = Object.fromEntries(state.servicesSubRows.map(row => [row.service, row]))
        assert(rows.dav.canTurnOff && !rows.dav.canTurnOn, JSON.stringify(rows.dav))
        assert.equal(rows.dav.listenerText, "HTTPS, HTTP")
        assert.equal(rows.dav.listener, "HTTPS")
        assert(rows.mcp.canTurnOff && rows.mcp.underText.includes("llm-facade@enabled"), JSON.stringify(rows.mcp))
        assert.equal(rows.mcp.stateText, "Off")
        assert(rows.gateway.canTurnOn && !rows.gateway.canTurnOff, JSON.stringify(rows.gateway))
        assert(!rows.termws.canTurnOn && !rows.termws.canTurnOff, JSON.stringify(rows.termws))
        assert.equal(rows.termws.stateText, "Not in this build")
        // Agent Code's socket: on, or on for a dev instance only, the latter chosen first where the server says so
        assert(rows.agentws.turnOnDialog && rows.agentws.chooseOn && !rows.agentws.canTurnOn, JSON.stringify(rows.agentws))
        assert.equal(rows.agentws.onDefault, "dev")
        assert.equal(rows.agentws.onChoices.map(choice => choice.value).join(","), "true,dev")
        assert(!rows.gateway.turnOnDialog && !rows.gateway.chooseOn)
    }
})

// The controls for a change for every member, run over the screen's actions with answers of its own: with other members
// live (clusterMembers 2) each form has the check, naming how many, and Turn on, of a listener or of a service, is a
// dialog; in no cluster (null) there is no check and Turn on is the one-click link. A kept change asked for every member
// carries it, and its summary says so.
feature("on a member with others live the forms offer the change for every member, and Turn on is a dialog", {
    expect() {
        const sip = {name: "SIP", state: "not-running", enabled: false, switchable: true, portSelector: "sip-server@port", port: "5060",
            hostSelector: "sip-server@host", host: "", ownSettingList: [], settingList: [],
            subServiceList: []}
        const https = {name: "HTTPS", state: "not-running", enabled: true, switchable: true, portSelector: WEBROOT + "https-listen-port",
            port: "8443", hostSelector: BIND, host: "", ownSettingList: [], settingList: [],
            subServiceList: [
                {name: "gateway", title: "gateway", listeners: ["HTTPS", "HTTP"], selector: "llm-facade/gateway@enabled", value: "false",
                    source: "conf file", on: false, switchOn: false, under: null, underOn: null, built: true, onValues: ["true"]},
                {name: "dav", title: "dav", listeners: ["HTTPS", "HTTP"], selector: DAV, value: "true", source: "conf file", on: true,
                    switchOn: true, under: null, underOn: null, built: true, onValues: ["true"]}
            ]}
        const cluster = screenActions({listenerList: [sip, https], clusterMembers: 2},
            {name: "SIP", enabled: false, port: "", host: "", access: "", reason: "spec", persist: true, endNow: false,
                confirmLockout: false, confirmPublicHttp: false, confirmDependents: false, allMembers: true,
                confirm: "confirmDependents", reasonCode: "dependents", message: "refused"})
        assert.equal(cluster.servicesCluster, 2)
        assert(cluster.servicesClusterText.startsWith("On every member of the cluster (2 "), cluster.servicesClusterText)
        const rows = Object.fromEntries(cluster.servicesRows.map(row => [row.name, row]))
        assert(rows.SIP.canTurnOn && rows.SIP.turnOnDialog && rows.SIP.inCluster, JSON.stringify(rows.SIP))
        assert(rows.HTTPS.canTurnOff && rows.HTTPS.inCluster, JSON.stringify(rows.HTTPS))
        assert.equal(rows.SIP.clusterText, cluster.servicesClusterText)
        // Change… writes the listener's switch, so for every member it says it turns the listener on there too
        assert(rows.HTTPS.clusterChangeText.startsWith("On every member of the cluster, turned on there too (2 "), rows.HTTPS.clusterChangeText)
        const services = Object.fromEntries(cluster.servicesSubRows.map(row => [row.service, row]))
        assert(services.gateway.canTurnOn && services.gateway.turnOnDialog && !services.gateway.chooseOn, JSON.stringify(services.gateway))
        assert(services.dav.canTurnOff && services.dav.inCluster && !services.dav.turnOnDialog, JSON.stringify(services.dav))
        assert.equal(cluster.servicesConfirm.allMembers, "Y")
        assert(cluster.servicesConfirm.summary.endsWith(" · On every member of the cluster"), cluster.servicesConfirm.summary)

        const alone = screenActions({listenerList: [sip, https], clusterMembers: null}, null)
        assert.equal(alone.servicesCluster, 0)
        assert.equal(alone.servicesClusterText, "")
        const lone = Object.fromEntries(alone.servicesRows.map(row => [row.name, row]))
        assert(lone.SIP.canTurnOn && !lone.SIP.turnOnDialog && !lone.SIP.inCluster, JSON.stringify(lone.SIP))
        assert.equal(lone.SIP.clusterChangeText, "")
        const loneServices = Object.fromEntries(alone.servicesSubRows.map(row => [row.service, row]))
        assert(loneServices.gateway.canTurnOn && !loneServices.gateway.turnOnDialog, JSON.stringify(loneServices.gateway))
        assert(!loneServices.dav.inCluster)
        assert.equal(alone.servicesConfirm, null)
    }
})

feature("an HTTP listener its start address holds on with the switch off offers to enable the configuration", {
    expect() {
        const http = {name: "HTTP", enabled: false, state: "on", switchable: true, switchHeld: true, cause: "conf reload", port: "8080"}
        const row = screenActions({running: true, listenerList: [http]}, null).servicesRows[0]
        assert.equal(row.stateText, "On (configured off)")
        assert.equal(row.turnOn, "Enable in configuration")
        assert(row.startupAddress && row.canTurnOn && !row.canTurnOff)
        // a listener on with its switch off for another reason (waiting for a restart) keeps the plain texts
        const pending = screenActions({running: true, listenerList: [Object.assign({}, http, {switchHeld: false})]}, null).servicesRows[0]
        assert.equal(pending.turnOn, "Turn on")
        assert(!pending.startupAddress)
    }
})
