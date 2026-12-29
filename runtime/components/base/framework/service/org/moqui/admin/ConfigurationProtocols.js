// The protocols part of org.moqui.admin.ConfigurationServices (mr-boss plan/design-admin.md §9 ProtocolsHome and
// ServerConfiguration, §15.3 "Protocol readiness"; impl-admin P12): what each protocol of the server is doing, told apart, and
// the diagnostics that may be run on it.
//
// A protocol is a row of the table below, nothing else: what it is, the build feature it needs, the startup report's entry
// that says what its listener or integration did, and how the conf turns it on. Its state is one of:
// - absent: this build leaves it out (or no build has it yet); never shown as something that could work;
// - disabled: built, and the conf does not turn it on;
// - failing: turned on, and it did not start (the reason the server recorded), or its last check failed;
// - untrusted: running, and what it trusts does not hold (SMTP reception, below);
// - notStarted: turned on, in a process that opened no listeners (a command-line run), so nothing is known of it;
// - ready: running.
// The facts come from the server (get#ProtocolFacts: the build's features, the startup report's entries, a fixed list of
// nonsecret conf attributes) and from the process properties; nothing here is entered by an administrator, and the conf
// stays the deployment's (the settings a protocol runs with are shown read only by get#EffectiveSettings, each registered
// in a Protocols group).
//
// SMTP reception takes mail from the edge gateway alone and trusts the gateway's verdict, so it is trusted only while all
// of this holds: it listens; smtp-server@allowed-addresses names addresses, none of them a range of every address; an
// allowed address can reach the address it is bound to; and smtp-server@authserv-id is set, so a forged
// Authentication-Results field is not kept beside the gateway's. A listener that takes mail from the internet
// (smtp-server@internet) trusts no gateway: it is never
// reported as trusted reception, only as checking mail itself.
//
// test#Protocol runs one check of a protocol's list: its configuration (nothing is sent), its listener (one TCP connection
// from this server to the address the conf binds, closed at once) or its public address (the name the deployment gives its
// clients, looked up and connected to from here: something leaves the server, so it is run only when confirmed). The target
// is always the conf's own, by the server's fixed list (probe#ProtocolTarget); none is taken from the request.
const lib = ec.resource.script("component://framework/service/org/moqui/admin/ConfigurationLib.js")
const {one, rows, map, iso, text, refused} = lib
const CHECK = "moqui.server.ConnectionCheck"
const CHECK_KIND = "protocol"
const FACTS = "org.moqui.admin.ConfigurationServices.get#ProtocolFacts"
const PROBE = "org.moqui.admin.ConfigurationServices.probe#ProtocolTarget"
const viewPermissions = [
    "ADMIN_CONNECTION_VIEW",
    "ADMIN_CONNECTION_MANAGE",
    "ADMIN_SETTINGS_VIEW",
    "ADMIN_SETTINGS_MANAGE",
    "ADMIN_OPERATION_VIEW",
    "ADMIN_OPERATION_MANAGE"
]
const MANAGE = "ADMIN_CONNECTION_MANAGE"
const stateTexts = {
    absent: ec.l10n.localize("Not in this build"),
    disabled: ec.l10n.localize("Off"),
    failing: ec.l10n.localize("Failing"),
    untrusted: ec.l10n.localize("Running, not trusted"),
    notStarted: ec.l10n.localize("Configured"),
    ready: ec.l10n.localize("Ready")
}

// ===== facts =====
const yes = value => ["true", "y", "yes", "1"].includes(text(value).toLowerCase())
// A listener's switch (plans/archive/Runtime-Config.md 3.2): on only when it is true, as the server reads it
const switchOn = value => text(value).toLowerCase() === "true"
// What the server knows, for one call: {features: Set, entries: Map name -> {state, detail}, serverStarted, conf, prop}.
// A server that does not answer (an older build) leaves the entries empty, and nothing is then said to run.
function serverFacts() {
    let out = {}
    try {
        ec.message.pushErrors()
        out = ec.service.sync().name(FACTS).call() || {}
        if (ec.message.hasError()) {
            ec.logger.error("The protocol facts could not be read: " + ec.message.getErrorsString())
            out = {}
        }
    } catch (error) {
        ec.logger.error("The protocol facts could not be read: " + error.message)
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    const conf = map(out.confMap)
    return {
        features: {has: name => !!ec.factory.hasFeature(name)},
        entries: new Map(
            Array.from(out.entryList || []).map(row => [String(row.name), {state: String(row.state), detail: text(row.detail)}])
        ),
        serverStarted: out.serverStarted === true,
        packageName: text(out.packageName),
        // a conf attribute by its selector, else a property not yet in the conf
        prop: name => text(name.includes("@") ? ec.factory.getConfValue(name) : System.getProperty(name)),
        // a conf attribute as the server reads it (element/@attribute)
        conf: attribute => text(conf[attribute])
    }
}
// The same facts as the server reads them for itself (ServiceStatus.js), where there is no caller whom get#ProtocolFacts could
// ask for a permission: the startup report and the conf, which only a server script reads.
function ownFacts() {
    const report = ec.factory.getStartupReport() || {}
    const entries = new Map()
    for (const row of [...Array.from(report.listeners || []), ...Array.from(report.integrations || [])])
        entries.set(String(row.name), {state: String(row.state), detail: text(row.detail)})
    for (const name of Array.from(report.notBuilt || [])) entries.set(String(name), {state: "notBuilt", detail: ""})
    return {
        features: {has: name => !!ec.factory.hasFeature(name)},
        entries,
        serverStarted: entries.has("HTTP"),
        packageName: text(report.package),
        prop: name => text(name.includes("@") ? ec.factory.getConfValue(name) : System.getProperty(name)),
        conf: attribute => text(ec.factory.getConfValue(attribute.replace("/@", "@")))
    }
}

// ===== SMTP trust =====
// An entry of smtp-server@allowed-addresses: an address or a range (CIDR). {ok, every: a range of every address, loopback: it holds
// this machine's own address}.
function allowedNet(entry) {
    const found = /^\[?([0-9a-fA-F:.]+)\]?(?:\/(\d{1,3}))?$/.exec(entry)
    if (!found) return {ok: false}
    const [, address, bitsText] = found
    if (address.includes(":")) {
        if (!/^[0-9a-fA-F:]+$/.test(address) || address.split(":").length > 8) return {ok: false}
        const bits = bitsText == null ? 128 : Number(bitsText)
        if (bits > 128) return {ok: false}
        // ::1 itself, or a range from :: wide enough to hold it
        const holdsLoopback = /^[0:]*:0*1$/.test(address) || (/^[0:]+$/.test(address) && bits <= 127)
        // a range wider than /8 (here and of IPv4) is no gateway's: two halves are every address as one range is
        return {ok: true, every: bits < 8, loopback: bits === 0 || holdsLoopback}
    }
    const octets = address.split(".").map(Number)
    if (octets.length !== 4 || octets.some(octet => !Number.isInteger(octet) || octet > 255)) return {ok: false}
    const bits = bitsText == null ? 32 : Number(bitsText)
    if (bits > 32) return {ok: false}
    const value = octets.reduce((sum, octet) => sum * 256 + octet, 0)
    const size = 2 ** (32 - bits)
    const start = Math.floor(value / size) * size
    const loopbackStart = 127 * 2 ** 24
    return {ok: true, every: bits < 8, loopback: start <= loopbackStart + 1 && start + size > loopbackStart + 1}
}
const loopbackHost = host => ["", "localhost", "::1", "[::1]"].includes(host) || /^127\./.test(host)
// Whether SMTP reception may be called trusted, from what it is configured with: {trusted, state (trusted, direct: it takes
// internet mail and trusts no gateway, mismatch, off), problems: each in words}. Trusted only with no problem at all.
function smtpTrust(configured) {
    const entries = list =>
        text(list)
            .split(/[,\s]+/)
            .filter(Boolean)
    const allowed = entries(configured.allowedAddresses)
    const problems = []
    if (configured.internet)
        return {
            trusted: false,
            state: "direct",
            problems: [],
            text: ec.l10n.localize("It takes mail from the internet and checks it itself: no gateway's verdict is trusted")
        }
    const nets = allowed.map(allowedNet)
    if (!allowed.length) problems.push("smtp-server@allowed-addresses is empty: no gateway may deliver, and the listener does not start")
    else if (nets.some(net => !net.ok)) problems.push("smtp-server@allowed-addresses has an entry that is no address or range")
    else {
        if (nets.some(net => net.every))
            problems.push(
                "smtp-server@allowed-addresses allows every address, or a range too wide to be a gateway's: anyone in it who connects could write the gateway's verdict"
            )
        // with the PROXY protocol the proxy is what connects, from its own list or, while that is empty, this one
        const proxies = configured.proxyProtocol ? entries(configured.proxyAddresses).map(allowedNet) : []
        if (proxies.some(net => !net.ok)) problems.push("smtp-server@proxy-addresses has an entry that is no address or range")
        else if (proxies.some(net => net.every))
            problems.push(
                "smtp-server@proxy-addresses holds every address, or a range too wide to be a proxy's: anyone in it who connects could name the gateway as the client"
            )
        else if (loopbackHost(text(configured.listenHost)) && !(proxies.length ? proxies : nets).some(net => net.loopback))
            problems.push(
                ec.l10n.localize("The listener is bound to this machine only (smtp-server@listen-host) and no allowed address is on it: the gateway cannot connect")
            )
    }
    if (!text(configured.authservId) && !configured.edgeNode)
        problems.push(
            "smtp-server@authserv-id is empty: every Authentication-Results field is kept as it came, a forged one beside the gateway's"
        )
    if (problems.length) return {trusted: false, state: "mismatch", problems, text: problems[0]}
    if (!configured.listening)
        return {trusted: false, state: "off", problems: [], text: ec.l10n.localize("The listener is not running, so nothing is received")}
    return {
        trusted: true,
        state: "trusted",
        problems: [],
        text: ec.l10n.localize("Only the gateway's addresses may deliver, and only its Authentication-Results are kept")
    }
}
const smtpConfigured = (facts, listening) => ({
    listening,
    allowedAddresses: facts.conf("smtp-server/@allowed-addresses"),
    authservId: facts.conf("smtp-server/@authserv-id"),
    listenHost: facts.conf("smtp-server/@listen-host"),
    proxyProtocol: yes(facts.conf("smtp-server/@proxy-protocol")),
    proxyAddresses: facts.conf("smtp-server/@proxy-addresses"),
    internet: yes(facts.conf("smtp-server/@internet")),
    edgeNode: ["front", "front_edge", "edge"].includes(text(ec.factory.getConfValue("instance@node-role")).toLowerCase())
})

// The mail relays, each EmailServer no EmailAccount owns (ConfigurationConnections.js), SYSTEM among them: what outgoing
// mail is sent through. Only whether each has a host and is disabled, never the host itself.
function mailRelays() {
    const owned = new Set(rows("moqui.basic.email.EmailAccount", {ownsEmailServer: "Y"}).map(row => text(row.emailServerId)))
    return rows("moqui.basic.email.EmailServer", {})
        .filter(row => !owned.has(text(row.emailServerId)))
        .map(row => ({emailServerId: text(row.emailServerId), smtpHost: !!text(row.smtpHost), disabled: text(row.disabled) === "Y"}))
}

// ===== the protocols =====
// on(facts): {on, reason} whether the conf turns it on, and when it does not, the setting that would. entry: its line of the
// startup report (a listener or an integration); switched: that line is a listener with a switch of its own, which
// System › Conf › Services and ports turns on and off; web: it is served by the web listener. feature null: no build has it.
const set = (facts, name) => !!facts.prop(name)
const protocols = [
    {
        protocolKey: "smtpOut",
        title: "Outgoing mail",
        description: ec.l10n.localize("The mail the instance sends through its relays (SMTP)"),
        feature: "smtp",
        ownerKey: "mailRelays",
        // on when a relay can send: the SYSTEM mail server or another relay with an SMTP host that is not disabled
        on: facts => {
            const hosted = (facts.mailRelays || mailRelays)().filter(relay => relay.smtpHost)
            if (!hosted.length)
                return {
                    on: false,
                    reason: ec.l10n.localize("Neither the SYSTEM mail server nor a mail relay has an SMTP host, so the instance sends no mail")
                }
            if (hosted.every(relay => relay.disabled))
                return {on: false, reason: ec.l10n.localize("Every mail relay with an SMTP host is disabled, so the instance sends no mail")}
            return {on: true}
        }
    },
    {
        protocolKey: "smtpIn",
        title: ec.l10n.localize("Mail reception"),
        description: ec.l10n.localize("The SMTP listener that takes mail for hosted and shared accounts from the edge gateway"),
        feature: "inbound-smtp",
        entry: "SMTP",
        switched: true,
        settingGroup: "Protocols: mail reception",
        on: facts => ({
            on: switchOn(facts.conf("smtp-server/@enabled")),
            reason: ec.l10n.localize("smtp-server@enabled is false")
        }),
        checks: ["configuration", "listener"],
        listenerTarget: "smtp.listener"
    },
    {
        protocolKey: "mailClient",
        title: "Mail accounts",
        description: ec.l10n.localize("Personal and shared mailboxes read over IMAP and POP3, with a provider's OAuth sign-in"),
        feature: "imap",
        ownerKey: "mailAccounts",
        on: () => ({on: true})
    },
    {
        protocolKey: "dav",
        title: "Calendars, contacts and files",
        description: ec.l10n.localize("CalDAV, CardDAV and WebDAV for desktop and phone apps, on the web address"),
        feature: "axum",
        web: true,
        on: () => ({on: true}),
        checks: ["configuration", "publicAddress"],
        publicTarget: "web.public"
    },
    {
        protocolKey: "ssh",
        title: ec.l10n.localize("SSH and SFTP"),
        description: ec.l10n.localize("The built-in SSH server: SFTP, the terminal client and git over SSH"),
        feature: "ssh",
        entry: "SSH",
        switched: true,
        settingGroup: "Protocols: SSH and Git",
        on: facts => ({
            on: switchOn(facts.conf("ssh-server/@enabled")),
            reason: ec.l10n.localize("ssh-server@enabled is false")
        }),
        checks: ["configuration", "listener", "publicAddress"],
        listenerTarget: "ssh.listener",
        publicTarget: "ssh.public"
    },
    {
        protocolKey: "git",
        title: ec.l10n.localize("Git hosting"),
        description: ec.l10n.localize("Repositories over HTTPS on the web address (and over SSH, above)"),
        feature: "git",
        web: true,
        settingGroup: "Protocols: SSH and Git",
        on: () => ({on: true})
    },
    {
        protocolKey: "xmpp",
        title: "Chat apps",
        description: ec.l10n.localize("XMPP for the users' own chat apps"),
        feature: "xmpp",
        entry: "XMPP",
        switched: true,
        settingGroup: "Protocols: chat",
        on: facts => ({
            on: switchOn(facts.prop("xmpp-server@enabled")) && set(facts, "xmpp-server@domain"),
            reason: switchOn(facts.prop("xmpp-server@enabled"))
                ? ec.l10n.localize("no xmpp-server@domain")
                : ec.l10n.localize("xmpp-server@enabled is false")
        }),
        checks: ["configuration", "listener", "publicAddress"],
        listenerTarget: "xmpp.listener",
        publicTarget: "xmpp.public"
    },
    {
        protocolKey: "rtc",
        title: ec.l10n.localize("Call media"),
        description: ec.l10n.localize("The media of audio and video calls (WebRTC)"),
        feature: "rtc",
        entry: "Call media",
        switched: true,
        settingGroup: "Protocols: calls",
        on: facts => ({on: switchOn(facts.prop("media-server@enabled")), reason: ec.l10n.localize("media-server@enabled is false")}),
        checks: ["configuration"]
    },
    {
        protocolKey: "turn",
        title: ec.l10n.localize("Call relay"),
        description: ec.l10n.localize("TURN, for browsers that cannot reach the call media directly"),
        feature: "rtc",
        entry: "TURN",
        switched: true,
        settingGroup: "Protocols: calls",
        on: facts => ({
            on: switchOn(facts.prop("media-server/turn-server@enabled")) || set(facts, "media-server/turn-server@external-urls"),
            reason: ec.l10n.localize("media-server/turn-server@enabled is false and media-server/turn-server@external-urls is not set")
        }),
        checks: ["configuration", "listener", "publicAddress"],
        listenerTarget: "turn.listener",
        publicTarget: "turn.public"
    },
    {
        protocolKey: "sip",
        title: "Phone calls",
        description: "SIP trunks and desk phones; the phone system itself is set up in Voice",
        feature: "sip",
        entry: "SIP",
        switched: true,
        settingGroup: "Protocols: phone",
        ownerKey: "voice",
        on: facts => ({on: switchOn(facts.prop("sip-server@enabled")), reason: ec.l10n.localize("sip-server@enabled is false")}),
        checks: ["configuration", "listener"],
        listenerTarget: "sip.listener"
    },
    {
        protocolKey: "recording",
        title: "Call recording",
        description: "A call's host may record it; every leg is told",
        feature: "rtc",
        entry: "Call recording",
        settingGroup: "Protocols: calls",
        on: facts => ({on: yes(facts.prop("calls/recording@enabled")), reason: ec.l10n.localize("calls/recording@enabled is not true")})
    },
    {
        protocolKey: "captions",
        title: "Live captions",
        description: ec.l10n.localize("Speech to text during a call, by the speech provider"),
        feature: "rtc",
        entry: "Call captions",
        settingGroup: "Protocols: calls",
        on: facts => ({on: yes(facts.prop("calls/captions@enabled")), reason: ec.l10n.localize("calls/captions@enabled is not true")})
    },
    {
        protocolKey: "presenter",
        title: ec.l10n.localize("Assist presenter"),
        description: ec.l10n.localize("A server browser on a call's stage, worked by an agent"),
        feature: "presenter",
        entry: "Assist presenter",
        settingGroup: "Protocols: calls",
        on: facts => ({on: yes(facts.prop("calls/presenter@enabled")), reason: ec.l10n.localize("calls/presenter@enabled is not true")})
    },
    {
        protocolKey: "wopi",
        title: ec.l10n.localize("Office documents"),
        description: ec.l10n.localize("Editing documents in an office suite over WOPI"),
        feature: null,
        on: () => ({on: false})
    }
]
const checkTitles = {
    configuration: {
        title: "Configuration",
        expected: ec.l10n.localize("The protocol is built, turned on and started, and what it trusts holds"),
        external: false
    },
    listener: {
        title: "Listener",
        expected: ec.l10n.localize("The address the server binds accepts a connection from this server"),
        external: false
    },
    publicAddress: {
        title: ec.l10n.localize("Public address"),
        expected: ec.l10n.localize("The name clients are given has an address, and its port accepts a connection from this server"),
        external: true
    }
}

// The state of a protocol from the facts alone (no stored check): {built, enabled, state, reason, listener, source}.
function stateOf(definition, facts) {
    const answer = (state, reason, extra = {}) =>
        Object.assign({built: state !== "absent", enabled: false, state, reason, listener: "", source: "Configuration"}, extra)
    if (!definition.feature) return answer("absent", ec.l10n.localize("No build has it yet"), {source: "Build"})
    if (!facts.features.has(definition.feature))
        return answer("absent", ec.resource.expand("This build leaves it out (the ${feature} feature)", "", {feature: definition.feature}), {source: "Build"})
    const entryName = definition.web
        ? ["HTTPS", "HTTP"].find(name => facts.entries.get(name)?.state === "on") || "HTTP"
        : definition.entry
    const entry = entryName ? facts.entries.get(entryName) : null
    if (entry) {
        const source = "Startup"
        if (entry.state === "notBuilt") return answer("absent", ec.l10n.localize("This build leaves it out"), {source: "Build"})
        if (entry.state === "on") return answer("ready", "", {enabled: true, listener: entry.detail, source})
        if (entry.state === "off") return answer("disabled", entry.detail || ec.l10n.localize("Not turned on"), {source})
        if (entry.state === "skipped")
            return answer(
                "failing",
                entry.detail
                    ? ec.resource.expand("Not started: ${detail}", "", {detail: entry.detail})
                    : ec.l10n.localize("Not started: its port was busy"),
                {enabled: true, source}
            )
        return answer(
            "failing",
            entry.detail
                ? ec.resource.expand("Did not start: ${detail}", "", {detail: entry.detail})
                : ec.l10n.localize("Did not start: see the server's log"),
            {enabled: true, source}
        )
    }
    const configured = definition.on(facts)
    if (!configured.on) return answer("disabled", configured.reason || ec.l10n.localize("Not turned on"))
    if (!definition.entry && !definition.web) return answer("ready", "", {enabled: true})
    if (!facts.serverStarted)
        return answer("notStarted", "Turned on; this process opened no listeners, so it is not known to run", {enabled: true})
    return answer("failing", ec.l10n.localize("Turned on, and the server did not report it at startup"), {enabled: true})
}
// The last result of each check, by protocol and check key.
function storedChecks() {
    const found = new Map()
    for (const row of rows(CHECK, {adapterKey: CHECK_KIND})) found.set(String(row.connectionKey), map(row))
    return found
}
const checkKeyOf = (protocolKey, checkKey) => protocolKey + "." + checkKey
function checksOf(definition, facts, stored, canTest) {
    return (definition.checks || []).map(checkKey => {
        const last = stored.get(checkKeyOf(definition.protocolKey, checkKey))
        const title = checkTitles[checkKey]
        let result = {}
        try {
            result = JSON.parse(last?.lastCheckText || "{}")
        } catch (error) {
            result = {}
        }
        return {
            protocolKey: definition.protocolKey,
            protocolTitle: definition.title ? ec.l10n.localize(definition.title) : "",
            checkKey,
            title: title.title ? ec.l10n.localize(title.title) : "",
            expected: title.expected,
            external: title.external,
            target: text(result.target) || null,
            lastCheckDate: iso(last?.lastCheckDate),
            lastCheckPassed: last ? last.lastCheckPassed === "Y" : null,
            lastResultText: text(result.text) || null,
            canRun: canTest
        }
    })
}
// A protocol as the screens show it: its state with the stored checks and, for SMTP reception, its trust.
function described(definition, facts, stored, canTest) {
    const found = stateOf(definition, facts)
    const checkList = found.built ? checksOf(definition, facts, stored, canTest) : []
    let {state, reason} = found
    let trust = null
    if (definition.protocolKey === "smtpIn" && found.built && found.enabled) {
        trust = smtpTrust(smtpConfigured(facts, state === "ready"))
        // a mismatch is never ready: reception that runs without its trust is shown as such
        if (state === "ready" && trust.state === "mismatch") {
            state = "untrusted"
            reason = trust.text
        }
    }
    const failedCheck = checkList.find(check => check.lastCheckPassed === false)
    if (state === "ready" && failedCheck) {
        state = "failing"
        reason = ec.resource.expand("Its last check did not pass: ${check}", "", {check: failedCheck.title.toLowerCase()})
    }
    return {
        protocolKey: definition.protocolKey,
        title: definition.title ? ec.l10n.localize(definition.title) : "",
        description: definition.description ? ec.l10n.localize(definition.description) : "",
        built: found.built,
        buildFeature: definition.feature,
        enabled: found.enabled,
        state,
        stateText: stateTexts[state],
        reason,
        listener: found.listener,
        listenerName: definition.switched ? definition.entry : null,
        source: found.source,
        settingGroup: definition.settingGroup || null,
        ownerKey: definition.ownerKey || null,
        trustState: trust ? trust.state : null,
        trusted: trust ? trust.trusted : null,
        trustText: trust ? trust.text : null,
        trustProblems: trust ? trust.problems : [],
        checkList
    }
}

// ===== services =====
function requireView() {
    lib.signedIn()
    if (!viewPermissions.some(permission => ec.user.hasPermission(permission)))
        throw new Error(viewPermissions[0] + " is required")
}
// get#ProtocolReadiness: every protocol with its state, or one.
function getProtocolReadiness(p) {
    requireView()
    const canTest = ec.user.hasPermission(MANAGE)
    const facts = serverFacts()
    const stored = storedChecks()
    const protocolList = protocols
        .filter(definition => !text(p.protocolKey) || definition.protocolKey === text(p.protocolKey))
        .map(definition => described(definition, facts, stored, canTest))
    if (text(p.protocolKey) && !protocolList.length) throw new Error("Unknown protocol " + p.protocolKey)
    return {
        protocolList,
        checkList: protocolList.flatMap(protocol => protocol.checkList),
        serverStarted: facts.serverStarted,
        packageName: facts.packageName,
        checkedDate: iso(ec.user.nowTimestamp),
        canTest
    }
}
const failureTexts = {
    notConfigured: "the configuration names no host or port for it",
    notFound: "the name has no address",
    refused: "the connection was refused",
    timedOut: "no answer in time",
    unreachable: "it could not be reached"
}
// One check, run now: {passed, target, text}; texts name a host, a port and a kind of failure, nothing else.
function runCheck(definition, checkKey, facts, confirmed) {
    if (checkKey === "configuration") {
        const found = described(definition, facts, new Map(), false)
        const passed = found.state === "ready"
        return {
            passed,
            target: null,
            text: passed ? "Ready" + (found.listener ? ": " + found.listener : "") : found.stateText + ": " + found.reason
        }
    }
    const targetKey = checkKey === "listener" ? definition.listenerTarget : definition.publicTarget
    let out = {}
    let failure = ""
    ec.message.pushErrors()
    try {
        out = ec.service.sync().name(PROBE).parameters({targetKey, confirmed}).call() || {}
        if (ec.message.hasError()) failure = ec.message.getErrorsString()
    } catch (error) {
        failure = String(error?.message ?? error)
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    if (failure) {
        ec.logger.error("The protocol probe " + targetKey + " did not run: " + failure)
        return {passed: false, target: null, text: ec.l10n.localize("The check could not be run on this server")}
    }
    const target = text(out.target) || null
    if (out.reached === true)
        return {
            passed: true,
            target,
            text:
                target +
                " accepted a connection" +
                (out.internalAddress === true ? "; the name answers with an address inside the network" : "")
        }
    return {
        passed: false,
        target,
        text: (target || "The target") + ": " + (failureTexts[out.failureKind] || failureTexts.unreachable)
    }
}
// test#Protocol: one check of a protocol, its result kept as the check's last.
function testProtocol(p) {
    lib.requireManage(MANAGE)
    const definition = protocols.find(candidate => candidate.protocolKey === text(p.protocolKey))
    if (!definition) throw new Error("Unknown protocol " + text(p.protocolKey))
    const checkKey = text(p.checkKey)
    if (!(definition.checks || []).includes(checkKey)) throw new Error(definition.title + " has no check " + checkKey)
    const facts = serverFacts()
    const found = stateOf(definition, facts)
    const title = checkTitles[checkKey]
    if (!found.built) return refused("NOT_BUILT", definition.title + " is not in this build: there is nothing to check")
    // nothing leaves the server without the person's word
    const confirmed = p.confirmed === true || p.confirmed === "true"
    if (title.external && !confirmed)
        return refused(
            "CONFIRM_REQUIRED",
            ec.l10n.localize("This check looks up the public name and connects to it from this server. Confirm it to run it.")
        )
    if (checkKey !== "configuration" && !found.enabled)
        return refused("NOT_ENABLED", definition.title + " is off (" + found.reason + "): nothing was sent")
    const result = runCheck(definition, checkKey, facts, confirmed)
    const connectionKey = checkKeyOf(definition.protocolKey, checkKey)
    lib.write(
        CHECK,
        {
            adapterKey: CHECK_KIND,
            connectionKey,
            lastCheckDate: ec.user.nowTimestamp,
            lastCheckPassed: result.passed ? "Y" : "N",
            lastCheckByUserId: ec.user.userId,
            lastCheckText: JSON.stringify({target: result.target, text: result.text})
        },
        !one(CHECK, {adapterKey: CHECK_KIND, connectionKey})
    )
    return {
        applied: true,
        passed: result.passed,
        protocolKey: definition.protocolKey,
        checkKey,
        target: result.target,
        resultText: result.text,
        checkedDate: iso(ec.user.nowTimestamp),
        external: title.external
    }
}

const operations = {getProtocolReadiness, testProtocol}
;({
    smtpTrust,
    // a protocol's readiness from given facts, with no stored check: what get#ProtocolReadiness answers for it
    readinessOf: (protocolKey, facts) =>
        described(
            protocols.find(definition => definition.protocolKey === protocolKey),
            facts,
            new Map(),
            false
        ),
    // the state of each protocol named, for the server itself (ServiceStatus.js), with no caller check: {protocolKey: state}
    statesOf: protocolKeys => {
        const facts = ownFacts()
        const stored = storedChecks()
        return Object.fromEntries(
            protocols
                .filter(definition => protocolKeys.includes(definition.protocolKey))
                .map(definition => [definition.protocolKey, described(definition, facts, stored, false).state])
        )
    },
    execute: (op, parameters) => {
        if (!Object.hasOwn(operations, op)) throw new Error("Unknown configuration protocols operation " + op)
        return operations[op](parameters)
    }
})
