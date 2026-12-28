// OWASP ASVS 3.5.3 and 4.1.4 for the framework's own screens (basic-comms, framework, tools and webroot; mr-boss's
// InProcessProofs, mr-pass's SourceRules, and mr-marble's and dev-aide's TransitionMethods check theirs): a transition names the
// HTTP method it takes, so any other is a 405 before its actions run, and what a GET reaches (a transition of method get or any,
// and a page as it is loaded) names no service of a writing verb, runs no job and writes no record. Which method to name is in
// docs/dev/Practices-App-Dev.md. A service whose verb does not say that it only reads is in COMPUTES. The few that write on a
// GET are named in WRITES_ON_GET, each with why.
// The controls: the reader finds an undeclared transition, and a GET, an any and a page that write in each of those ways, in a
// screen made for it, and each name below is still such a call.
// What the reader cannot see is in TransitionReader.js. The proofs of V3WebFrontend and V4ApiWebService ask the server.
//
// Run: ./moq test framework --spec TransitionMethods
const { read, found, review } = ec.resource.script("component://framework/test/TransitionReader.js")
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
    // the terminal's Calc mode of the grid is a page: a room in memory over the rows the user may read
    "tools/screen/Tools/Data/Grid.xml": ["open#CalcDocument"],
    // names in a text, called by nothing here: the backup job's service, to find its job; the form that is shown as XML; a filter
    "tools/screen/System/Home.xml": ["backup#EmbeddedDatabase"],
    "tools/screen/Tools/Data/Browse/AutoEdit/AutoEditDetail.xml#getFormXml": ["create#", "update#"],
    "tools/screen/Tools/Data/Browse/AutoEdit/AutoEditMaster.xml#getFormXml": ["update#"],
    "tools/screen/Tools/Etl.xml#etlInfo": ["delete#"],
    // a test's screen: a mark that shows whether a transition ran
    "framework/test/screen/HomeItem.xml#markSeen": ["entity-create"],
}
const COMPUTES = [
    // what a dispatcher is asked is a name beside it: an operation of the inbox (read as a service's is), an app's provider
    // (a read unless it says mutation), a call of the Assist drawer, whose GETs are its reads (assist.xml)
    "run#Operation", "call#Providers", "call#Drawer",
    "run#Query", "export#Definitions", "export#CalcDocument", "export#EmailMessage", "echo#Data", "resolve#ConstitutionReference", "access#MeetingBoardImage",
    // refuses a sign-in that is not recent; the user's organizations, put in the request's user context (a choice of one that is
    // no longer theirs is cleared)
    "require#RecentAuth", "setup#UserOrganizationInfo",
    // makes a factor only with no factorId, which its page requires
    "setup#UserAuthcFactorTotp",
    // whether the menus of files offer CalcGrid to the user: reads the access profiles they hold
    "offer#FileOpener",
]
feature("v5.0.0-3.5.3 and v5.0.0-4.1.4: each transition of the framework's screens declares its method and a GET writes nothing", {
    when() {
        const screens = review(["basic-comms", "framework", "tools", "webroot"].flatMap((component) =>
            ["screen", "template", "test/screen"].map((directory) => `${component}/${directory}`)), WRITES_ON_GET, COMPUTES)
        const made = read("x", `<screen><transition name="a"><default-response url="."/></transition>
            <!-- <transition name="old"/> -->
            <transition name="b" method="get"><service-call name="a.BServices.store#Row" in-map="{id:id}"/></transition>
            <transition name="c" method="post"><service-call name="a.BServices.store#Row"/></transition>
            <transition name="d" method="any"><actions><entity-update value-field="row"/></actions></transition>
            <transition name="e" method="get"><actions><script>ec.service.sync().name('a.BServices.get#Row').call()</script></actions></transition>
            <transition name="f" method="get"><actions><script>
                ec.cache.getCache('a').clear(); ref.putText('b'); ec.entity.sqlUpdate('c'); ec.user.internalLoginUser('d'); row?.delete?.()</script></actions></transition>
            <actions><script>ec.service.sync().name('a.BServices.run#Operation').parameters({operation: 'send#Row'}).call()
                ec.service.sync().name('delete', 'a.Row').call(); ec.service.job('a_job').run(); row.update()</script></actions></screen>`)
        // a service named in other ways, and called in other places, of a page
        const named = read("y", `<screen><actions id="Y"><script>const SEND = 'a.BServices.send#Mail'
                ec.service.sync().name(SEND).call(); ec.service.sync().name(\`\${BASE}.test#Mail\`).call(); ec.service.sync().name('a.BServices.' + 'store#' + noun).call()
                ec.service.sync().name(verb + '#Thing').call(); ec.service.sync().name('update', name).call(); ec.service.sync().name(BASE + 'download#File').call()</script></actions>
            <widgets><section name="s" condition="ec.service.sync().name('a.BServices.touch#Row').call()"><widgets>
                <label text="\${ec.service.sync().name(&quot;a.BServices.mail#Row&quot;).call().text}"/><link url="../Other#part" text="#Heading"/></widgets></section></widgets></screen>`)
        // a verb that is an expression, a reading verb that writes, a record told true; and the ones that are no such name
        const computed = read("z", `<screen><transition name="a" method="get"><service-call name="a.BServices.\${operation}#Row"/></transition>
            <transition name="b" method="get"><actions><script>ec.service.sync().name(\`a.BServices.\${isNew ? 'create' : 'update'}#Row\`).call()</script></actions></transition>
            <transition name="c" method="get"><actions><script>ec.service.sync().name('a.BServices.' + verb + '#' + noun).call()</script></actions></transition>
            <transition name="d" method="get"><actions><script>ec.service.sync().name("a.BServices.create" + "#" + noun).call()</script></actions></transition>
            <transition name="e" method="get"><actions><script>ec.service.sync().name([verb, noun].join("#")).call()</script></actions></transition>
            <transition name="f" method="get"><actions><script>ec.service.sync().name(verb + '#a.b.Row').call(); ec.service.sync().name(verb + \`#\${noun}\`).call()</script></actions></transition>
            <transition name="g" method="get"><service-call name="mantle.ledger.LedgerServices.check#NextFiscalTimePeriods"/></transition>
            <transition name="h" method="get"><actions><script>row.create(true)</script></actions></transition>
            <transition name="i" method="get"><actions><script>const tag = '#' + word; const at = [a, b].join('/'); const link = page + '#notes'
                ec.service.sync().name("a.BServices.get" + "#" + noun).call(); ec.service.sync().name(\`\${BASE}.find#Row\`).call()</script></actions></transition></screen>`)
        return { screens, made: found(made, COMPUTES), named: found(named, COMPUTES).writing, computed: found(computed, COMPUTES).writing }
    },
    then({ screens, made, named, computed }) {
        screens.count > 2000
        screens.undeclared.join("\n") == ""
        screens.unreviewed.join("\n") == ""
        screens.gone.join("\n") == ""
        // the controls
        made.undeclared.join() == "x#a"
        made.writing.join() == "x#b: store#Row,x#d: entity-update,x#f: clear,x#f: delete,x#f: internalLoginUser,x#f: putText,x#f: sqlUpdate,x: delete#a.Row,x: job,x: send#Row,x: update"
        named.join() == "y: ?#Thing,y: download#File,y: mail#Row,y: send#Mail,y: store#,y: test#Mail,y: touch#Row,y: update#"
        computed.join() == "z#a: ?#Row,z#b: ?#Row,z#c: ?#,z#d: create#,z#e: ?#,z#f: ?#,z#f: ?#a.b.Row,z#g: check#NextFiscalTimePeriods,z#h: create"
    },
})
