// The operations that ask a person for a sign-in of the last five minutes (docs/security/Recent-Auth.md; ASVS 7.5.3), each
// refused where it is done, whatever calls it, without one, and done or let past the question with one: a data export, a
// backup, the SQL Runner as it is opened, a component deploy, a grant of access, a row filter that ends or lets more through,
// and a setting of the instance. john.doe may do each of them. What asks nobody is here too: work with authorization off, a
// grant a rule gives, the end of one, one more filter, and a person's own preferences. It does not show the
// browser's question before a form is sent (webroot's moqui-html client spec) nor a schedule's run
// (crates/moqui-core service/recent_auth_tests.rs, with the command line's opening in crates/moqui-host term/access_tests.rs
// and a conf edit in crates/moqui-devkit deploy/conf_edit_tests.rs). The last feature reads the screens of every component
// that is loaded: a terminal can answer the question on each of them.
// Run: ./moq test framework --spec RecentAuthOperations
const REFUSAL = "Confirm it is you"
const ADMIN = "org.moqui.admin."
const GROUP = "SPEC_RA", USER = "SPEC_RA_USER", PERMISSION = "SPEC_RA_VIEW", SETTING = "spec.ra.name", JOB = "backup_EmbeddedDatabase_daily"
const MEMBER = "moqui.security.UserGroupMember"
const GRANT = "moqui.security.UserGroupPermission"
const FILTER = "moqui.security.EntityFilter", FILTER_SET = "moqui.security.EntityFilterSet", BINDING = "moqui.security.ArtifactAuthzFilter"

const sys = work => {
    const was = ec.artifactExecution.disableAuthz()
    try {
        return work()
    } finally {
        if (!was) ec.artifactExecution.enableAuthz()
    }
}
const rows = (entity, fields) => sys(() => ec.entity.find(entity).condition(fields).useCache(false).list().length)
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setFields(fields, true, null, null).create())
// what a call as from the Tools app answers, its errors in told
const tried = work => {
    let out = null
    let thrown = ""
    ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => {
        try {
            out = work()
        } catch (e) {
            thrown = String(e.message || e)
        }
    })
    const told = thrown + String(ec.message.errorsString || "")
    ec.message.clearAll()
    return {out, told, asked: told.includes(REFUSAL)}
}
const service = (name, parameters = {}) => tried(() => ec.service.sync().name(name).parameters(parameters).call())
// john.doe with a sign-in that many minutes ago (null: by no password)
const signIn = minutes => {
    ec.user.logoutUser()
    ec.user.internalLoginUser("john.doe")
    signedInAgo(minutes)
}
// each of the calls without a recent sign-in, then with one
const both = calls => {
    const run = () => Object.fromEntries(Object.entries(calls).map(([name, call]) => [name, call()]))
    signIn(6)
    const stale = run()
    signIn(1)
    return {stale, recent: run()}
}
const named = (found, asked) =>
    Object.keys(found)
        .filter(name => found[name].asked !== asked)
        .map(name => name + ": " + found[name].told)
        .join("; ")

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        make("moqui.security.UserAccount", {userId: USER, username: "spec.ra", userFullName: "Spec recent sign-in"})
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Spec recent sign-in", groupTypeEnumId: "UgtCustomTeam"})
        make("moqui.security.UserPermission", {userPermissionId: PERMISSION, description: "Spec recent sign-in"})
        make("moqui.server.InstanceSetting", {settingKey: SETTING, title: "Spec recent sign-in", valueTypeEnumId: "IsvText", editable: "Y"})
    },
    cleanupSpec() {
        signIn(0)
        sys(() => {
            for (const entity of [BINDING, FILTER, FILTER_SET])
                ec.entity.find(entity).condition("entityFilterSetId", "in", [GROUP, GROUP + "_ORG"]).deleteAll()
            for (const entity of ["moqui.server.InstancePreference", "moqui.server.InstanceSetting"])
                ec.entity.find(entity).condition({settingKey: SETTING}).deleteAll()
            ec.user.setPreference(SETTING, null)
            for (const entity of ["moqui.security.ArtifactAuthz", GRANT, MEMBER, "moqui.security.UserGroup"])
                ec.entity.find(entity).condition({userGroupId: GROUP}).deleteAll()
            ec.entity.find("moqui.security.UserPermission").condition({userPermissionId: PERMISSION}).deleteAll()
            ec.entity.find("moqui.security.UserAccount").condition({userId: USER}).deleteAll()
            ec.entity.find("moqui.service.job.ServiceJobParameter").condition({jobName: JOB, parameterName: "daysToKeep"}).deleteAll()
            const file = ec.resource.getLocationReference("runtime://db/snapshot/SpecRecentAuth.zip")
            if (file.getExists()) file.delete()
        })
    }
})

// ==== exports
feature("an export of records asks: a snapshot, a transfer's file, and the data grid's", {
    when() {
        const grid = {source: {type: "entity", entityName: "moqui.basic.Uom"}, format: "csv"}
        return both({
            snapshot: () =>
                service("org.moqui.impl.EntityServices.export#EntityDataSnapshot", {
                    entitiesToInclude: "moqui.basic.Uom",
                    baseFilename: "SpecRecentAuth"
                }),
            transfer: () => service(ADMIN + "DataTransferServices.run#ExportRequest", {targetId: "messageTranslationsExport", option1: "zz"}),
            grid: () => service("org.moqui.dev.DatabaseServices.export#DataGrid", grid)
        })
    },
    then({stale, recent}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(named(recent, false) === "", named(recent, false))
        assert(Number(recent.snapshot.out?.recordsWritten) > 0 && stale.snapshot.out?.recordsWritten == null, JSON.stringify([recent.snapshot, stale.snapshot]))
        assert(recent.grid.out?.location && !stale.grid.out?.location, recent.grid.told)
    }
})

// ==== backups
feature("a backup asks, however it is started, and so does a change of where backups go", {
    when() {
        const found = both({
            // the schedule's parameters, which say what is kept and where
            parameter: () =>
                tried(() =>
                    ec.entity
                        .makeValue("moqui.service.job.ServiceJobParameter")
                        .setFields({jobName: JOB, parameterName: "daysToKeep", parameterValue: "30"}, true, null, null)
                        .createOrUpdate()
                )
        })
        const runs = () => rows("moqui.service.job.ServiceJobRun", {jobName: JOB})
        const before = runs()
        signIn(6)
        found.starts = {
            asked: service(ADMIN + "BackupServices.run#Backup", {reason: "Spec"}),
            start: service(ADMIN + "BackupServices.start#BackupRun"),
            byName: service("org.moqui.impl.ServerServices.backup#EmbeddedDatabase"),
            job: tried(() => ec.service.job(JOB).run())
        }
        return Object.assign(found, {made: runs() - before})
    },
    // a backup taken with a recent sign-in is AdminBackups'
    then({stale, recent, starts, made}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(named(starts, true) === "" && made === 0, named(starts, true))
        assert(recent.parameter.told === "", recent.parameter.told)
    }
})

// ==== sql
feature("the SQL Runner asks as it is opened and not at each run, and a run that opened nothing is refused", {
    when() {
        const D = "org.moqui.dev.DatabaseServices."
        const run = () => service(D + "run#Sql", {sqlText: "SELECT 1"})
        const grid = () => service(D + "get#DataGridRows", {source: {type: "sql", sqlText: "SELECT 1 AS one"}, page: 1, size: 5})
        const open = () => service(D + "open#SqlRunner")
        const asks = () => service(D + "check#SqlRunner").out.asks
        signIn(6)
        const stale = {run: run(), grid: grid(), open: open()}
        const page = {before: asks()}
        signIn(1)
        const opened = open()
        // half an hour into the work
        signedInAgo(30)
        const later = {run: run(), grid: grid()}
        page.after = asks()
        // another session of the same user
        signIn(6)
        const other = run()
        return {stale, page, opened, later, other}
    },
    then({stale, page, opened, later, other}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(page.before === true && page.after === false, JSON.stringify(page))
        assert(opened.out.opened === true && opened.told === "", opened.told)
        assert(named(later, false) === "" && later.run.out.results[0].records.length === 1, named(later, false) + later.run.told)
        assert(other.asked, other.told)
    }
})

// ==== deploy
feature("a component is loaded, given its data again and removed only after the question", {
    when() {
        const C = "org.moqui.dev.ComponentServices."
        const componentName = "spec-none-such"
        return both({
            load: () => service(C + "load#Component", {componentName, mode: "now"}),
            data: () => service(C + "load#ComponentData", {componentName, dataTypes: ["seed"]}),
            remove: () => service(C + "remove#Component", {componentName}),
            deploy: () => service(C + "deploy#Component", {componentName, mode: "now"}),
            update: () => service(C + "update#Component", {componentName, mode: "now"})
        })
    },
    then({stale, recent}) {
        assert(named(stale, true) === "", named(stale, true))
        // past the question, there is no such component
        assert(named(recent, false) === "", named(recent, false))
        assert(Object.values(recent).every(found => found.told !== ""), JSON.stringify(recent))
    }
})

// ==== grants
feature("who gives access is asked, whatever writes it, and who ends it is not", {
    when() {
        const A = ADMIN + "AccessServices."
        const fromDate = 1000
        const found = both({
            membership: () => service(A + "store#Membership", {userGroupId: GROUP, userId: USER, reason: "Spec"}),
            memberRow: () => service("create#" + MEMBER, {userGroupId: GROUP, userId: "EX_JOHN_DOE", fromDate}),
            permission: () => service("create#" + GRANT, {userGroupId: GROUP, userPermissionId: PERMISSION, fromDate}),
            authorization: () =>
                service("create#moqui.security.ArtifactAuthz", {
                    artifactAuthzId: GROUP,
                    userGroupId: GROUP,
                    artifactGroupId: "TOOLS_APP",
                    authzTypeEnumId: "AUTHZT_ALLOW",
                    authzActionEnumId: "AUTHZA_VIEW"
                })
        })
        signIn(6)
        const member = sys(() => ec.entity.find(MEMBER).condition({userGroupId: GROUP, userId: "EX_JOHN_DOE"}).one())
        const update = thruDate =>
            service("update#" + MEMBER, {userGroupMemberId: member.userGroupMemberId, thruDate})
        const ended = update(ec.user.nowTimestamp)
        const reopened = update(null)
        const removed = service("delete#moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP})
        // a grant that starts later is shorter, one that starts sooner is longer
        const start = at => service("update#" + GRANT, {userGroupPermissionId: sys(() => ec.entity.find(GRANT)
            .condition({userGroupId: GROUP, userPermissionId: PERMISSION}).one()).userGroupPermissionId, fromDate: at})
        const later = start(fromDate + 1000)
        const sooner = start(fromDate)
        // a rule's own write, and work with authorization off
        const byRule = sys(() => {
            const row = ec.entity.makeValue(GRANT)
            row.setFields({userGroupId: GROUP, userPermissionId: "AgentUse", fromDate: 2000, thruDate: 3000}, true, null, null)
            row.create()
            return row.isMutable()
        })
        return Object.assign(found, {ended, reopened, removed, later, sooner, byRule, given: rows(GRANT, {userGroupId: GROUP})})
    },
    then({stale, recent, ended, reopened, removed, later, sooner, byRule, given}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(Object.values(recent).every(found => found.told === ""), JSON.stringify(recent))
        assert(ended.told === "" && removed.told === "", ended.told + removed.told)
        assert(reopened.asked, "an ended membership was given again: " + reopened.told)
        assert(later.told === "" && sooner.asked, "a later start: " + later.told + "; a sooner one: " + sooner.told)
        assert(byRule && given === 2)
    }
})

// ==== row filters
// A grant whose rows a set filters: each write that ends the filter or may let more through asks, by the entity's own
// services as entity REST and AutoEdit call them, and one that narrows does not.
feature("ending or widening a row filter asks, and one more filter or a narrower one does not", {
    when() {
        const set = {entityFilterSetId: GROUP}, organized = {entityFilterSetId: GROUP + "_ORG"}
        const filter = {entityFilterId: GROUP}, bound = {artifactAuthzId: GROUP + "_F", ...set}
        sys(() => {
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP + "_F", userGroupId: GROUP, artifactGroupId: "TOOLS_APP",
                authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW"})
            make(FILTER_SET, {...organized, description: "Spec recent sign-in", organizationScope: "Member"})
        })
        signIn(6)
        const row = (verb, entity, fields) => service(verb + "#" + entity, fields)
        // each write that narrows, or gives nothing by itself, with no recent sign-in
        const narrowed = {
            set: row("create", FILTER_SET, {...set, description: "Spec recent sign-in", applyCond: "true", allowMissingAlias: "Y"}),
            filter: row("create", FILTER, {...filter, ...set, entityName: "moqui.basic.Uom", filterMap: "[uomId:'USD']",
                writeMap: "[uomId:'EUR']", joinOr: "Y"}),
            binding: row("create", BINDING, {...bound, applyCond: "true"}),
            always: row("update", BINDING, {...bound, applyCond: null}),
            setAlways: row("update", FILTER_SET, {...set, applyCond: null, allowMissingAlias: "N"}),
            described: row("update", FILTER_SET, {...set, description: "Spec"}),
            unchanged: row("update", FILTER, {...filter, filterMap: "[uomId:'USD']"}),
            writesLess: row("update", FILTER, {...filter, writeMap: null, joinOr: "N"})
        }
        const wider = [
            ["update", BINDING, {...bound, applyCond: "false"}],
            ["update", FILTER_SET, {...set, applyCond: "false"}],
            ["update", FILTER_SET, {...set, allowMissingAlias: "Y"}],
            ["update", FILTER_SET, {...organized, organizationScope: "Other"}],
            ["update", FILTER, {...filter, filterMap: "[:]"}],
            ["update", FILTER, {...filter, entityName: "moqui.basic.Enumeration"}],
            ["update", FILTER, {...filter, comparisonEnumId: "ENTCO_NOT_EQUALS"}],
            ["update", FILTER, {...filter, writeMap: "[:]"}],
            ["update", FILTER, {...filter, joinOr: "Y"}],
            // a filter by organization opens the data documents of its entity
            ["create", FILTER, {entityFilterId: GROUP + "_ORG", ...organized, entityName: "moqui.basic.Uom", filterMap: "[:]"}],
            ["delete", BINDING, bound],
            ["delete", FILTER, filter],
            ["delete", FILTER_SET, set]
        ].map(call => [call.slice(0, 2).join(" ") + " " + JSON.stringify(call[2]), () => row(...call)])
        const found = both(Object.fromEntries(wider))
        return Object.assign(found, {narrowed, left: rows(FILTER, set) + rows(FILTER_SET, set) + rows(BINDING, set)})
    },
    then({stale, recent, narrowed, left}) {
        assert(Object.values(narrowed).every(found => found.told === ""), JSON.stringify(narrowed))
        assert(named(stale, true) === "", named(stale, true))
        assert(Object.values(recent).every(found => found.told === ""), JSON.stringify(recent))
        left === 0
    }
})
feature("a grant that ends takes its row filters with it and asks nothing", {
    when() {
        const A = ADMIN + "AccessServices.", BUNDLE = GROUP + "_B"
        const grant = {artifactGroupId: "TOOLS_APP", authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW"}
        const clean = () => {
            for (const entity of ["CapabilityBundleArtifact", "CapabilityBundle", "UserGroup"])
                ec.entity.find("moqui.security." + entity).condition({userGroupId: BUNDLE}).deleteAll()
            ec.entity.find(BINDING).condition({artifactAuthzId: GROUP + "_F"}).deleteAll()
        }
        sys(() => {
            clean()
            make("moqui.security.UserGroup", {userGroupId: BUNDLE, description: "Spec recent sign-in", groupTypeEnumId: "UgtCustomTeam"})
            make("moqui.security.CapabilityBundle", {userGroupId: BUNDLE, appName: "Spec", description: "Spec recent sign-in"})
            make("moqui.security.CapabilityBundleArtifact", {userGroupId: BUNDLE, ...grant})
            make(FILTER_SET, {entityFilterSetId: GROUP, description: "Spec recent sign-in"})
            make(BINDING, {artifactAuthzId: GROUP + "_F", entityFilterSetId: GROUP})
        })
        signIn(6)
        const change = {userGroupId: GROUP, grantList: [{action: "end", artifactGroupId: "TOOLS_APP"}]}
        const preview = service(A + "preview#Grants", change)
        const ended = service(A + "apply#Grants", {...change, expectedRevision: preview.out?.revision, reason: "Spec"})
        const left = rows(BINDING, {artifactAuthzId: GROUP + "_F"})
        sys(clean)
        return {preview, ended, left}
    },
    then({preview, ended, left}) {
        assert(ended.told === "" && ended.out?.applied === true && left === 0, JSON.stringify([preview, ended, left]))
    }
})

// ==== settings
feature("a setting of the instance asks, whatever stores or removes it, and a person's own preference does not", {
    when() {
        const stored = () => sys(() => ec.entity.find("moqui.server.InstancePreference").condition({settingKey: SETTING}).useCache(false).one())
        const store = value => service(ADMIN + "ConfigurationServices.store#InstancePreference",
            {settingKey: SETTING, value, expectedRevision: String(stored()?.lastUpdatedStamp ?? ""), reason: "Spec"})
        const row = (verb, fields) => service(verb + "#moqui.server.InstancePreference", {settingKey: SETTING, ...fields})
        const found = both({
            store: () => store("One"),
            changed: () => row("store", {preferenceValue: "Two"}),
            removed: () => row("delete", {}),
            again: () => row("create", {preferenceValue: "Three"}),
            emptied: () => store("")
        })
        signIn(6)
        // who may not store it, and what is no setting, are told that and not asked
        const unregistered = service(ADMIN + "ConfigurationServices.store#InstancePreference", {settingKey: "spec.ra.none", value: "x"})
        const own = tried(() => ec.user.setPreference(SETTING, "mine"))
        const byServer = sys(() => ec.entity.makeValue("moqui.server.InstancePreference")
            .setFields({settingKey: SETTING, preferenceValue: "Four"}, true, null, null).create())
        return Object.assign(found, {unregistered, own, kept: ec.user.getPreference(SETTING), byServer: !!byServer, value: stored()?.preferenceValue})
    },
    then({stale, recent, unregistered, own, kept, byServer, value}) {
        // nothing was stored without a recent sign-in, so there was nothing to remove
        assert(named({...stale, removed: {asked: true}, emptied: {asked: true}}, true) === "", named(stale, true))
        assert(Object.values(recent).every(found => found.told === ""), JSON.stringify(recent))
        assert(recent.store.out?.applied === true && recent.emptied.out?.applied === true, JSON.stringify(recent))
        assert(unregistered.told === "" && unregistered.out?.reasonCode === "NOT_REGISTERED", JSON.stringify(unregistered))
        assert(own.told === "" && kept === "mine", own.told)
        assert(byServer && value === "Four", value)
    }
})

// ==== the terminal's answer
// A browser asks before it sends a form or follows a link with recent-auth. A terminal has the form of
// tools/template/ConfirmSignIn.xml for it, whose section posts to a transition the screen itself takes in: one inside
// another transition is no transition of the screen, and the form posts to nothing.
const CONFIRM = "confirmSignIn", SECTION = "ConfirmSignIn", OWN = "component://tools/template/ConfirmSignIn.xml"
const below = node => node.depthFirst(() => true)
// whether the element, or what a section-include below it takes in from another screen, asks (a form that has the password in
// it answers for itself)
function asks(node, seen = []) {
    return [node].concat(below(node)).some(item => {
        if (item.name === "section-include") {
            const place = item.attribute("location") + "#" + item.attribute("name")
            if (item.attribute("location") === OWN) return true
            if (seen.includes(place) || !item.attribute("location")) return false
            const section = MNode.parse(item.attribute("location"))?.descendants("section").find(found => found.attribute("name") === item.attribute("name"))
            return !!section && asks(section, seen.concat(place))
        }
        const value = item.attribute("recent-auth")
        return !!value && value !== "false" && !(item.children("field").some(field => field.attribute("name") === "password"))
    })
}
// whether the section is there: in the screen, or in one of the sections it takes in from others
const shows = (node, seen = []) =>
    node.descendants("section-include").some(item => {
        const place = item.attribute("location") + "#" + item.attribute("name")
        if (item.attribute("location") === OWN && item.attribute("name") === SECTION) return true
        const section = seen.includes(place) ? null
            : MNode.parse(item.attribute("location"))?.descendants("section").find(found => found.attribute("name") === item.attribute("name"))
        return !!section && shows(section, seen.concat(place))
    })
function unanswered(root) {
    if (!asks(root)) return null
    const taken = root.children("transition-include").concat(root.children("transition")).some(item => item.attribute("name") === CONFIRM)
    return taken && shows(root) ? "" : taken ? "no section" : "no transition"
}
feature("each screen that asks has the terminal's Confirm it is you, with its transition where a post finds it", {
    when() {
        const problems = []
        let read = 0
        const walk = (directory, path) => {
            for (const child of Array.from(directory.getDirectoryEntries())) {
                const name = path + "/" + child.getFileName()
                if (child.isDirectory()) {
                    if (!/\/(?:css|js|libs)$/.test(name)) walk(child, name)
                } else if (name.endsWith(".xml") && /recent-auth=|section-include/.test(child.getText())) {
                    const root = MNode.parseText(name, child.getText())
                    const problem = root?.name === "screen" ? unanswered(root) : null
                    if (problem != null) read++
                    if (problem) problems.push(name + ": " + problem)
                }
            }
        }
        for (const component of Object.keys(ec.factory.getComponentBaseLocations())) {
            const top = ec.resource.getLocationReference("component://" + component + "/screen")
            if (top.getExists()) walk(top, component)
        }
        const include = `<transition-include name="confirmSignIn" location="${OWN}"/>`
        const section = `<section-include name="ConfirmSignIn" location="${OWN}"/>`
        const made = (inside, screen, widgets, field = "a") => unanswered(MNode.parseText(null, `<screen><transition name="save">${inside}</transition>${screen}
            <widgets>${widgets}<form-single name="F" transition="save" recent-auth="true"><field name="${field}"/></form-single></widgets></screen>`))
        return {problems: problems.join("\n"), read, made: [made("", include, section), made(include, "", section), made("", include, ""), made("", "", "", "password")]}
    },
    then({problems, read, made}) {
        problems == ""
        read > 15
        // the controls: whole, taken in inside a transition, no section, and the password in the form itself
        made == ["", "no transition", "no section", null]
    }
})

// The other side of the rule above: a page that sends what asks says so (recent-auth), found from the sources by
// test/RecentAuthPages.js, in every component that is loaded. What sends the same transition and is not asked, with why:
const NOT_ASKED = {
    "component://mr-boss/screen/Accounting/Settings/PaymentMethods.xml#NewMethod sends save": "makes a method that is no bank account",
    "component://mr-boss/screen/People/Payroll/PayAdjustments.xml#RefuseAdjustment sends decideAdjustment": "refuses",
    "component://mr-boss/screen/People/Payroll/PayRunDetail.xml#ReturnRun sends decideRun": "returns the run"
}
feature("each page that sends an operation that asks for a recent sign-in says so, and so does each notification that approves by one", {
    when() {
        const Pages = ec.resource.script("component://framework/test/RecentAuthPages.js")
        const asks = Pages.asksOf()
        const problems = Pages.silentPages(asks).filter(problem => !NOT_ASKED[problem])
        const topics = sys(() => Array.from(ec.entity.find("moqui.security.user.NotificationTopic").condition("approveServiceName", "is-not-null", null).list())
            .filter(topic => asks.has(topic.approveServiceName) !== (topic.approveRecentAuth === "Y")).map(topic => topic.topic))
        // the controls: a service that asks, one that calls it, a form that sends either without saying so and one that says so
        const made = Pages.asking(Pages.servicesOf("component://spec/service/spec/Ask.xml", `<services>
            <service verb="do" noun="Asked"><actions><script>UserSecurityChecks.assertRecentAuth()</script></actions></service>
            <service verb="do" noun="Caller"><actions><service-call name="spec.Ask.do#Asked"/></actions></service>
            <service verb="do" noun="Other"><actions><script>note("assertRecentAuth")</script></actions></service></services>`))
        const page = (service, attribute) => Pages.silent("spec", `<screen><transition name="save"><service-call name="${service}"/></transition>
            <widgets><form-single name="F" transition="save" ${attribute}><field name="a"/></form-single></widgets></screen>`, made).length
        return {problems, topics, controls: [page("spec.Ask.do#Asked", ""), page("spec.Ask.do#Caller", ""), page("spec.Ask.do#Caller", 'recent-auth="true"'),
            page("spec.Ask.do#Other", "")]}
    },
    then({problems, topics, controls}) {
        problems.join("\n") == ""
        topics.join(", ") == ""
        controls == [1, 1, 0, 0]
    }
})
