// OWASP ASVS 3.5.3 and 4.1.4 for the framework's own screens (basic-comms, framework, tools and webroot; mr-boss's
// InProcessProofs and mr-pass's SourceRules check theirs): a transition names the HTTP method it takes, so any other is a 405
// before its actions run, and what a GET reaches (a transition of method get or any, and a page as it is loaded) names no
// service of a writing verb, runs no job and writes no record. Which method to name is in docs/dev/Practices-App-Dev.md.
// A service whose verb does not say that it only reads is in COMPUTES. The few that write on a GET are named in WRITES_ON_GET,
// each with why.
// The controls: the reader finds an undeclared transition, and a GET, an any and a page that write in each of those ways, in a
// screen made for it, and each name below is still such a call.
// Does not prove: a write inside a service whose verb reads, or in a script module, nor a service named by a variable; the
// proofs of V3WebFrontend and V4ApiWebService ask the server.
//
// Run: ./moq test framework --spec TransitionMethods
const WRITES_ON_GET = {
    // sign-outs: a link of the pages, or a program's post; a GET another site started is refused (SEC-WEB-04)
    "webroot/screen/webroot/Login.xml#logout": ["logout#User", "logoutUser"],
    "webroot/screen/webroot/sso.xml#logout": ["logout#User"],
    "webroot/screen/webroot/rest.xml#logout": ["logoutUser"],
    // a sign-in at a provider goes there and comes back by a redirect; the session keeps its state between
    "webroot/screen/webroot/sso.xml#login": ["login#User"],
    "webroot/screen/webroot/sso.xml#callback": ["handle#Callback"],
    "webroot/screen/webroot/sso.xml#appLogin": ["start#AppLogin"],
    "webroot/screen/webroot/emailOAuth.xml#callback": ["complete#OAuthSignIn"],
    // the page that asks the user to let an app in; its answer is a POST
    "webroot/screen/webroot/sso.xml#appCode": ["confirm#AppLogin"],
    // REST picks the operation by the method; elFinder's own requests alone write (SEC-CLI-82)
    "webroot/screen/webroot/rest.xml#e1": ["handleEntityRestCall"],
    "webroot/screen/webroot/rest.xml#m1": ["handleEntityRestCall"],
    "webroot/screen/webroot/rest.xml#v1": ["handleEntityRestCall"],
    "webroot/screen/webroot/rest.xml#s1": ["handleServiceRestCall"],
    "webroot/screen/webroot.xml#resources": ["run#Command"],
    // the image in a mail marks it viewed, by the keyed name only that mail has
    "webroot/screen/webroot.xml#email": ["viewEmailMessage"],
    // the user's missed calls are seen once their list is shown
    "basic-comms/screen/BasicComms/Calls/History.xml": ["mark#MissedSeen"],
    // an old sound or video of a room whose playable copy was never made: made once, for whoever plays it first
    "basic-comms/screen/BasicComms/Chat.xml#attachment": ["make#AttachmentMedia"],
    // an export of the page's rows (a render mode of it), in the audit log
    "tools/screen/Dashboards/Explore.xml": ["audit#Export"],
    // the test is the page: rows of a table of its own, removed by it
    "tools/screen/Tools/Database/SpeedTest.xml": ["create", "delete", "update"],
    // a test's screen: a mark that shows whether a transition ran
    "framework/test/screen/HomeItem.xml#markSeen": ["entity-create"],
}
const READS = /^(?:calculate|check|compare|count|decorate|download|estimate|evaluate|explain|export|find|get|list|lookup|parse|preview|query|read|render|scan|score|search|show|suggest|test|validate|versions)#/
const COMPUTES = [
    // what a dispatcher is asked is a name beside it: an operation of the inbox (read as a service's is), an app's provider
    // (a read unless it says mutation), a call of the Assist drawer, whose GETs are its reads (assist.xml)
    "run#Operation", "call#Providers", "call#Drawer",
    "run#Query", "echo#Data", "resolve#ConstitutionReference", "access#MeetingBoardImage",
    // refuses a sign-in that is not recent; the user's organizations, put in the request's user context
    "require#RecentAuth", "setup#UserOrganizationInfo",
    // makes a factor only with no factorId, which its page requires
    "setup#UserAuthcFactorTotp",
]
const TRANSITION = /<transition\s((?:[^>"']|"[^"]*"|'[^']*')*?)(?:\/>|>([^]*?)<\/transition>)/g
const WRITING = [/<(entity-(?:create|update|delete|store|set|delete-by-condition))\b/g, /\.(createOrUpdate|deleteAll|create|store|update|delete)\(\)/g,
    /\.(updateAll|setPreference|logoutUser|viewEmailMessage|handle\w+RestCall)\(/g, /\.service\s*\.(job|special)\(/g, /\bec\.cache\.(clear\w*)\(/g]
const writesOf = (body) => {
    // a service's name in an attribute or a script, whole or as its verb and noun (.name("create", "a.Row")); a constant that
    // is only compared (System's Home, the backup job's service) is no call
    const services = Array.from(body.replace(/const \w+ = '[^'\n]*'\n/g, "").matchAll(/["'`](?:[\w.]+\.)?(\w+#[\w.]+)["'`]|\.name\(\s*["'](\w+)["']\s*,\s*["']([\w.]+)["']/g))
        .map(([, name, verb, noun]) => name || `${verb}#${noun}`).filter((name) => !READS.test(name) && !COMPUTES.includes(name))
    return Array.from(new Set(services.concat(WRITING.flatMap((pattern) => Array.from(body.matchAll(pattern)).map(([, name]) => name))))).sort()
}
// a screen's transitions, and under its own name what it runs as it is loaded
const read = (path, text) => {
    const xml = text.replace(/<!--[^]*?-->/g, "")
    const page = Array.from(xml.replace(TRANSITION, "").matchAll(/<(actions|pre-actions|always-actions|row-actions)>([^]*?)<\/\1>/g))
    return Array.from(xml.matchAll(TRANSITION)).map(([, attributes, body]) => ({
        name: `${path}#${/\bname="([^"]*)"/.exec(attributes)?.[1]}`, method: /\bmethod="([^"]*)"/.exec(attributes)?.[1], body: body || "",
    })).concat({ name: path, method: "get", body: page.map(([, , body]) => body).join("\n") })
}
const found = (all) => ({
    undeclared: all.filter(({ method }) => !["get", "post", "put", "patch", "delete", "any"].includes(method)).map(({ name }) => name),
    writing: all.filter(({ method }) => method === "get" || method === "any")
        .flatMap(({ name, body }) => writesOf(body).map((write) => `${name}: ${write}`)),
})
feature("v5.0.0-3.5.3 and v5.0.0-4.1.4: each transition of the framework's screens declares its method and a GET writes nothing", {
    when() {
        const all = []
        const walk = (ref, path) => {
            for (const child of Array.from(ref.getDirectoryEntries())) {
                const name = `${path}/${child.getFileName()}`
                if (name.endsWith(".xml")) all.push(...read(name, child.getText()))
                // a screen's own sources are not in the built libraries beside webroot's
                else if (child.isDirectory() && !/\/(?:css|js|libs)$/.test(name)) walk(child, name)
            }
        }
        for (const component of ["basic-comms", "framework", "tools", "webroot"]) for (const directory of ["screen", "template", "test/screen"]) {
            const ref = ec.resource.getLocationReference(`component://${component}/${directory}`)
            if (ref.getExists()) walk(ref, `${component}/${directory}`)
        }
        const made = read("x", `<screen><transition name="a"><default-response url="."/></transition>
            <!-- <transition name="old"/> -->
            <transition name="b" method="get"><service-call name="a.BServices.store#Row" in-map="{id:id}"/></transition>
            <transition name="c" method="post"><service-call name="a.BServices.store#Row"/></transition>
            <transition name="d" method="any"><actions><entity-update value-field="row"/></actions></transition>
            <transition name="e" method="get"><actions><script>ec.service.sync().name('a.BServices.get#Row').call()</script></actions></transition>
            <actions><script>ec.service.sync().name('a.BServices.run#Operation').parameters({operation: 'send#Row'}).call()
                ec.service.sync().name('delete', 'a.Row').call(); ec.service.job('a_job').run(); row.update()</script></actions></screen>`)
        const base = found(all)
        const reviewed = Object.entries(WRITES_ON_GET).flatMap(([name, writes]) => writes.map((write) => `${name}: ${write}`))
        return { count: all.length, undeclared: base.undeclared, unreviewed: base.writing.filter((line) => !reviewed.includes(line)),
            gone: reviewed.filter((line) => !base.writing.includes(line)), made: found(made) }
    },
    then({ count, undeclared, unreviewed, gone, made }) {
        count > 2000
        undeclared.join("\n") == ""
        unreviewed.join("\n") == ""
        gone.join("\n") == ""
        // the controls
        made.undeclared.join() == "x#a"
        made.writing.join() == "x#b: store#Row,x#d: entity-update,x: delete#a.Row,x: job,x: send#Row,x: update"
    },
})
