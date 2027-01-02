/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */
// The demo lock-down (README.md): the stubbed tool screens, the security rows, what john.doe may still do, the guarded
// account services, and the servers that are off. The component is off by default, so turn it on for the run:
// ./moq test demo -D demo_disabled=false

const DISABLED_TEXT = "This screen is disabled on this demo server."
const REFUSED_TEXT = "The demo login cannot be changed on this demo server."
const USER_SERVICES = "org.moqui.impl.UserServices."
const JOHN = "EX_JOHN_DOE"

const stubbed = [
    ["component://tools/screen/Tools.xml", "Sql"],
    ["component://tools/screen/Tools.xml", "SqlTui"],
    ["component://tools/screen/Tools.xml", "SqlDownload"],
    ["component://tools/screen/Tools.xml", "Data/Load"],
    ["component://tools/screen/Tools.xml", "Data/Export"],
    ["component://tools/screen/Tools.xml", "Data/Snapshots"],
    ["component://tools/screen/Tools.xml", "Database/SpeedTest"],
    ["component://tools/screen/Tools.xml", "Database/Activity"],
    ["component://tools/screen/Tools.xml", "Database/Queries"],
    ["component://tools/screen/Tools.xml", "Database/Connections"],
    ["component://tools/screen/Tools.xml", "Service/ServiceRun"],
    ["component://tools/screen/Tools.xml", "Load"],
]
const viewOnlyAuthz = [
    "TOOLS_APP_ADMIN", "SYSTEM_APP_ADMIN", "MOQUI_API_ADMIN", "EntitySyncServicesADMIN", "SystemMessageServicesADMIN",
    "ResourceCommandServicesADMIN",
    "GitRepositoriesADMIN", "REPORT_GIT_SYNC_ADMIN", "REPORT_CONTACT_ADMIN", "TOOLS_DATABASE_LOAD_ADMIN", "AIDE_PROJECTS_ADMIN",
    "MAPS_ADMIN_ADMIN", "AdminListenerServicesADMIN",
]
// turned into a Deny for ADMIN: what a visitor would read of the others
const deniedAuthz = ["SELF_AUDIT_ADMIN"]
// ended for ADMIN (data/DemoSecurityData.xml)
const endedPermissions = [
    "SearchRemote", "DashboardRemote", "ADMIN_PASSWORD", "SSH_SFTP", "SSH_GIT", "MONITOR_INGEST", "REPORT_SAVE_LOCATION",
    "MONITOR_RECOVER", "MONITOR_RECOVER_ADMIN", "MONITOR_SETTINGS", "MONITOR_PRIVATE_NETWORK",
    "ADMIN_ACCESS_MANAGE", "ADMIN_IDENTITY_MANAGE", "ADMIN_IDENTITY_GLOBAL", "ADMIN_BACKUP_RUN", "ADMIN_BACKUP_DOWNLOAD",
    "ADMIN_CONNECTION_MANAGE", "ADMIN_TRANSFER_RUN", "ADMIN_SETTINGS_MANAGE", "ADMIN_OPERATION_MANAGE", "ADMIN_CONSTITUTION_GLOBAL", "CUSTOM_FIELD_ADMIN",
    "AgentAdmin", "AgentAudit", "AgentSkillAuthor", "ChatBridgeAdmin", "CHAT_COMMAND", "ChatStickerAdmin", "VoiceAdmin", "PushHealthAdmin", "GIT_CI_ADMIN", "GIT_REPOSITORY_ADMIN", "WIKI_ANY_HTML", "MONITOR_EVAL_RUN",
    "MONITOR_REPLAY", "ImageGenerate", "VideoGenerate", "EMAIL_ACCOUNT_HOSTED", "DRIVE_OWNER_CHANGE", "EMAIL_ACCOUNT_OWNER_CHANGE", "REPORT_OWNER_CHANGE",
]
// what ADMIN keeps on a demo server, as the base seed grants it: the apps a visitor browses and changes (Comms, CalcGrid,
// Dashboards, reports), the Admin app's views and the Assist drawer. A grant the base
// seed gives ADMIN that the demo data neither ends nor names here fails "the base seed's ADMIN grants are each ended or
// allowed" (plans/archive/Security-Review-Medium.md SEC-DEV-06).
const allowedAuthz = [
    "AIDE_READ_API_ADMIN", "BASIC_COMMS_ADMIN", "CALC_GRID_ADMIN", "CALC_GRID_AUTHOR_ADMIN", "DASHBOARDS_APP_ADMIN",
    "REPORT_ALERT_EVALUATION_ADMIN", "REPORT_BUSINESS_ADMIN", "REPORT_DATASETS_ADMIN", "REPORT_DELIVERY_ADMIN", "REPORT_SHARE_ADMIN",
    // adding fields to the business reports' documents, as REPORT_BUSINESS_ADMIN edits them (SEC-TLS-92)
    "REPORT_WIDEN_ADMIN",
    // the Maps app and its own saved views and preferences; its Configuration is view-only above
    "MAPS_APP_ADMIN", "MAPS_APP_SVC_ADMIN",
]
const allowedPermissions = [
    "ADMIN_ACCESS_VIEW", "ADMIN_AUDIT_VIEW", "ADMIN_BACKUP_VIEW", "ADMIN_CONNECTION_VIEW", "ADMIN_IDENTITY_VIEW",
    "ADMIN_OPERATION_VIEW", "ADMIN_OVERVIEW_VIEW", "ADMIN_SETTINGS_VIEW", "ADMIN_TRANSFER_VIEW", "AIDE_READ", "AgentUse",
    // a demo server has no language model, so no agent of a visitor's runs that could watch a record
    "AgentWatchAll",
    // read only: the process stories are the components' own files as they ship, with no record or setting of the instance
    "HEMP_STORY_VIEW",
    // the address search of the Maps app, as before it asked for a permission
    "MAPS_OUTSIDE_SEARCH",
    "MONITOR_EVAL", "MONITOR_INCIDENT", "REST_SCHEMA",
]
// the ADMIN grants of the components' seed data, read from their files: {authz: [artifactAuthzId], permissions: [id]}
function seedAdminGrants(components) {
    const authz = new Set(), permissions = new Set()
    const filesOf = (dir) => Array.from(dir.getDirectoryEntries() || []).flatMap((ref) => ref.isDirectory() ? filesOf(ref) : [ref])
    for (const component of components) {
        const dir = ec.resource.getLocationReference("component://" + component + "/data")
        for (const ref of filesOf(dir)) {
            if (!String(ref.getFileName()).endsWith(".xml")) continue
            const root = MNode.parse(ref.getLocation())
            if (!root || !["seed", "seed-initial"].includes(root.attribute("type"))) continue
            root.depthFirst((node) => {
                const name = node.name
                if ((name == "moqui.security.ArtifactAuthz" || name == "authz") && node.attribute("userGroupId") == "ADMIN")
                    authz.add(node.attribute("artifactAuthzId"))
                if ((name == "moqui.security.UserGroupPermission" || name == "userGroupPermissions") &&
                        node.attribute("userGroupId") == "ADMIN" && node.attribute("userPermissionId"))
                    permissions.add(node.attribute("userPermissionId"))
                // a grant under its permission: <userPermissions userPermissionId=".."><userGroupPermissions userGroupId="ADMIN"/>
                for (const child of node.childNodes || [])
                    if (child.name == "userGroupPermissions" && child.attribute("userGroupId") == "ADMIN" && !child.attribute("userPermissionId")
                            && node.attribute("userPermissionId"))
                        permissions.add(node.attribute("userPermissionId"))
                return false
            })
        }
    }
    return {authz: Array.from(authz).sort(), permissions: Array.from(permissions).sort()}
}
// what john.doe no longer has: those, but SSH_GIT, which BOSS's project groups also grant (SSH is off), and the
// ADMIN_ADV permissions
const johnLacks = endedPermissions.filter((id) => id != "SSH_GIT").concat(["SQL_RUNNER_WEB", "SSH_SHELL", "ADMIN_LOGIN_AS"])

// The errors a service call left, cleared. Authorization is off, as for a call from a screen the user may open: the
// refusal is by the account changed, not by the caller's rights.
function errorsOf(name, parameters) {
    ec.artifactExecution.disableAuthz()
    try {
        ec.service.sync().name(name).parameters(parameters).call()
    } finally {
        ec.artifactExecution.enableAuthz()
    }
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    return errors
}

function johnAccount() {
    return ec.entity.find("moqui.security.UserAccount").condition("userId", JOHN).disableAuthz().one()
}

spec({
    setupSpec() { login("john.doe") },
})

// One stub renders the disabled screen; the others share its template (data/DemoScreenData.xml), so rendering each one
// again checks nothing more. Every stub is checked through the menus below.
feature("a stubbed screen renders the disabled screen", {
    expect() {
        const [root, path] = stubbed.find(([, path]) => path == "Sql")
        // qvt sends the screens above as the shell and loads the last one on its own, as lastStandalone asks
        const str = ec.screen.makeTest().rootScreen(root).renderMode("qvt").render(path, { lastStandalone: "true" }, null)
        str.status == 200
        str.errorMessages.length == 0
        str.output.includes(DISABLED_TEXT)
    },
})

feature("the Tools, Data, Database and Service menus leave the stubs out", {
    expect() {
        // the menus the browser shell reads
        const menu = (path) => String(ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml")
            .render("menuData/apps/tools/" + path, {}, null).output)
        const tools = menu("Home")
        const data = menu("Data")
        const database = menu("Database")
        const service = menu("Service")
        tools.includes(`"Schema"`)
        !tools.includes(`"SQL"`)
        !tools.includes(`"Load testing"`)
        data.includes(`"Grid"`)
        !["Load", "Export", "Snapshots"].some((title) => data.includes(`"${title}"`))
        database.includes(`"Overview"`)
        !["Speed Test", "Activity", "Queries"].some((title) => database.includes(`"${title}"`))
        ![tools, data, database].some((text) => text.includes(`"Disabled"`))
        service.includes(`"Service Reference"`)
        !service.includes(`"Service Run"`)
    },
})

feature("the security rows are the demo's", {
    expect() {
        const authz = ec.entity.find("moqui.security.ArtifactAuthz").condition("artifactAuthzId", "in", viewOnlyAuthz)
            .disableAuthz().list()
        const denied = ec.entity.find("moqui.security.ArtifactAuthz").condition("artifactAuthzId", "in", deniedAuthz)
            .disableAuthz().list()
        const permissions = ec.entity.find("moqui.security.UserGroupPermission").condition("userGroupId", "ADMIN")
            .condition("userPermissionId", "in", endedPermissions).disableAuthz().list()
        const advanced = ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", "ADMIN_ADV")
            .condition("userId", JOHN).disableAuthz().list()
        authz.length == viewOnlyAuthz.length
        authz.every((row) => row.authzActionEnumId == "AUTHZA_VIEW")
        denied.length == deniedAuthz.length
        denied.every((row) => row.authzTypeEnumId == "AUTHZT_DENY" && row.authzActionEnumId == "AUTHZA_ALL")
        !ec.artifactExecution.isPermittedOwn("component://tools/screen/System/SelfAudit.xml", "AT_XML_SCREEN", "view")
        !ec.artifactExecution.isPermittedOwn("org.moqui.agent.SelfAuditServices.start#SelfAudit", "AT_SERVICE", "all")
        permissions.length == endedPermissions.length
        permissions.every((row) => row.thruDate != null)
        advanced.length == 1
        advanced[0].thruDate != null
    },
})

feature("the base seed's ADMIN grants are each ended or allowed", {
    when() { return seedAdminGrants(["framework", "tools", "webroot", "basic-comms"]) },
    then({ authz, permissions }) {
        // the files were read
        authz.includes("TOOLS_APP_ADMIN")
        permissions.includes("ADMIN_PASSWORD")
        authz.filter((id) => !viewOnlyAuthz.includes(id) && !deniedAuthz.includes(id) && !allowedAuthz.includes(id)).join(", ") == ""
        permissions.filter((id) => !endedPermissions.includes(id) && !allowedPermissions.includes(id)).join(", ") == ""
    },
})

// The add-ons the project's demo server loads give ADMIN far more; those checked out here are read (SEC-DEV-202).
feature("the add-ons' ADMIN grants are each known", {
    when() {
        const known = ec.resource.script("component://demo/test/AddonGrants.js")
        const loaded = Object.keys(ec.factory.getComponentBaseLocations())
        const problems = []
        for (const component of Object.keys(known.authz).concat(Object.keys(known.permissions)).filter((name, at, all) => all.indexOf(name) == at)) {
            if (!loaded.includes(component)) continue
            const { authz, permissions } = seedAdminGrants([component])
            const unknown = authz.filter((id) => !(known.authz[component] || []).includes(id))
                .concat(permissions.filter((id) => !(known.permissions[component] || []).includes(id) && !endedPermissions.includes(id)))
            if (unknown.length) problems.push(`${component}: ${unknown.join(", ")}`)
        }
        return { problems }
    },
    then({ problems }) {
        problems.join("; ") == ""
    },
})

feature("john.doe has none of the ended permissions", {
    expect() {
        johnLacks.filter((permission) => ec.user.hasPermission(permission)).join(", ") == ""
    },
})

// the view-only rights of the demo: each row's answer, with the rows that differ named
const permittedRows = [
        { name: "component://tools/screen/Tools.xml", type: "AT_XML_SCREEN", action: "view", allowed: true },
        { name: "component://tools/screen/Tools.xml", type: "AT_XML_SCREEN", action: "update", allowed: false },
        { name: "component://tools/screen/System.xml", type: "AT_XML_SCREEN", action: "view", allowed: true },
        { name: "component://tools/screen/System.xml", type: "AT_XML_SCREEN", action: "update", allowed: false },
        { name: "component://tools/screen/System/Monitor.xml", type: "AT_XML_SCREEN", action: "update", allowed: false },
        { name: "/moqui", type: "AT_REST_PATH", action: "update", allowed: false },
        { name: "org.moqui.impl.EntitySyncServices.put#EntitySyncData", type: "AT_SERVICE", action: "all", allowed: false },
        { name: "org.moqui.impl.SystemMessageServices.receive#IncomingSystemMessage", type: "AT_SERVICE", action: "all",
            allowed: false },
        // the listeners are seen, not switched
        { name: "org.moqui.admin.ListenerServices.get#Listeners", type: "AT_SERVICE", action: "view", allowed: true },
        { name: "org.moqui.admin.ListenerServices.set#Listener", type: "AT_SERVICE", action: "update", allowed: false },
        // reports stay editable
        { name: "component://tools/screen/Dashboards.xml", type: "AT_XML_SCREEN", action: "update", allowed: true },
].map((row) => ({ ...row, can: row.allowed ? "can" : "cannot" }))

feature("john.doe has view-only rights, and reports stay editable", {
    expect() {
        permittedRows.filter((row) => ec.artifactExecution.isPermitted(row.name, row.type, row.action) != row.allowed)
            .map((row) => `${row.can} ${row.action} ${row.name}`).join("; ") == ""
    },
})

// the account changes the shared login refuses
const refusedCalls = [
        ["update#Password", { userId: JOHN, oldPassword: "moqui", newPassword: "Demo-pass-1", newPasswordVerify: "Demo-pass-1" }],
        ["update#Password", { username: "john.doe", oldPassword: "moqui", newPassword: "Demo-pass-1",
            newPasswordVerify: "Demo-pass-1" }],
        ["reset#Password", { username: "john.doe" }],
        ["update#UserAccount", { userId: JOHN, username: "john.doe.2" }],
        ["update#UserAccount", { userId: JOHN, disabled: "Y" }],
        ["update#UserAccount", { userId: JOHN, requirePasswordChange: "Y" }],
        // SEC-DEV-83: any field but the name, email, locale, time zone and currency, such as an end date or an address rule
        ["update#UserAccount", { userId: JOHN, terminateDate: "2020-01-01 00:00:00" }],
        ["update#UserAccount", { userId: JOHN, ipAllowed: "203.0.113.9" }],
        ["disable#UserAccount", { userId: JOHN }],
        ["create#UserAuthcFactorEmail", { userId: JOHN, factorOption: "visitor@example.com" }],
        ["create#UserAuthcFactorSms", { userId: JOHN, factorOption: "+15555550100" }],
        ["create#UserAuthcFactorTotp", { userId: JOHN }],
        ["setup#UserAuthcFactorTotp", { userId: JOHN }],
        ["create#SingleUseAuthcCodes", { userId: JOHN }],
        ["create#SingleUseAuthcFactor", { userId: JOHN }],
].map(([service, parameters]) => ({ service, parameters }))

feature("every account change is refused for the shared login", {
    expect() {
        // the refusal alone, with no failed commit after it; the calls answered otherwise are named
        refusedCalls.map(({ service, parameters }) => [service, errorsOf(USER_SERVICES + service, parameters)])
            .filter(([, errors]) => errors != REFUSED_TEXT).map(([service, errors]) => `${service}: ${errors}`)
            .join("; ") == ""
    },
})

feature("the shared login still works and is unchanged", {
    when() {
        logout()
        login("john.doe")
        const factors = ec.entity.find("moqui.security.UserAuthcFactor").condition("userId", JOHN).disableAuthz().list()
        return { account: johnAccount(), factors }
    },
    then({ account, factors }) {
        ec.user.userId == JOHN
        account.username == "john.doe"
        account.disabled != "Y"
        account.requirePasswordChange != "Y"
        factors.length == 0
    },
})

feature("john.doe's name and locale may still change", {
    expect() {
        const account = johnAccount()
        errorsOf(USER_SERVICES + "update#UserAccount", { userId: JOHN, userFullName: account.userFullName,
            locale: account.locale }) == ""
    },
})

feature("another user still changes their own password", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            call(USER_SERVICES + "create#UserAccount", { username: "demo.spec.other", newPassword: "Lantern-quartz-41!",
                newPasswordVerify: "Lantern-quartz-41!", emailAddress: "demo.spec.other@example.com" })
        } finally {
            ec.artifactExecution.enableAuthz()
        }
        logout()
        login("demo.spec.other", "Lantern-quartz-41!")
        const errors = errorsOf(USER_SERVICES + "update#Password", { oldPassword: "Lantern-quartz-41!",
            newPassword: "Harbour-quartz-49!", newPasswordVerify: "Harbour-quartz-49!" })
        logout()
        login("demo.spec.other", "Harbour-quartz-49!")
        const userId = ec.user.userId
        logout()
        login("john.doe")
        return { errors, userId }
    },
    then({ errors, userId }) {
        errors == ""
        userId != null
        userId != JOHN
    },
})

feature("DAV is off and the sync addresses offer no SFTP", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            return { out: call("org.moqui.resource.DavServices.get#SyncAddresses", {}) }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ out }) {
        out.enabled == false
        out.sftpUrl == null
    },
})

// SEC-RTE-17: a demo runs on the production purpose, where the Login screen leaves out its Test Login button unless the
// demo's conf turns it on.
feature("the demo's conf turns on the Login screen's Test Login", {
    expect() {
        ec.factory.getConfValue("demo@test-login") == "true"
        withConf("instance@purpose", "production",
            () => call(USER_SERVICES + "get#TestLoginOffered", {}).offered) === withConf("instance@purpose", "test",
            () => call(USER_SERVICES + "get#TestLoginOffered", {}).offered)
    },
})

// Every visitor is John Doe, who reads every entity: a record that has its visitor's address is stored without it, when it
// is made and when the address is written again; no visit and no request trace is stored, and the log has no address.
feature("no visitor's address is kept", {
    when() {
        const records = [
            ["moqui.security.UserLoginHistory", "userLoginHistoryId", ["clientIpAddress"], { successfulLogin: "N" }],
            ["moqui.security.ArtifactAuthzFailure", "failureId", ["clientIpAddress"], { artifactName: "DemoSpec" }],
            ["moqui.terminal.TerminalSession", "terminalSessionId", ["clientIp"], { username: "demo.spec" }],
            ["moqui.resource.GitUpdate", "updateId", ["remoteAddress"], { source: "push" }],
        ]
        ec.artifactExecution.disableAuthz()
        try {
            const wrong = records.filter(([entityName, key, fields, others]) => {
                const row = ec.entity.makeValue(entityName)
                row.setFields(Object.assign({}, others, ...fields.map((name) => ({ [name]: "203.0.113.77" }))), true, null, null)
                row.setSequencedIdPrimary()
                row.create()
                const stored = () => ec.entity.find(entityName).condition(key, row[key]).useCache(false).one()
                const created = stored()
                const again = stored()
                for (const name of fields) again[name] = "203.0.113.78"
                again.update()
                const updated = stored()
                stored().delete()
                const hidden = fields.every((name) => created[name] == "hidden" && updated[name] == "hidden")
                const kept = Object.keys(others).every((name) => created[name] == others[name])
                return !hidden || !kept
            })
            return { wrong: wrong.map(([entityName]) => entityName).join(", ") }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ wrong }) {
        wrong == ""
        ["visit-enabled", "visitor-enabled", "visit-ip-info-on-login"]
            .every((name) => ec.factory.getConfValue("server-stats@" + name) == "false")
        ec.factory.getConfValue("telemetry@enabled") == "false"
        ec.factory.getConfValue("logging@client-address") == "false"
    },
})

// The public sites (README.md): what a visitor gives for them is a seed, and anything else is not used (SEC-DEV-201).
feature("a public post is generated from its seed, never from what was typed", {
    when() {
        const text = ec.resource.script("component://demo/service/demo/PublicText.js")
        const made = (body, more) => {
            const parameters = { input: Object.assign({ body, siteId: "S" }, more) }
            text.generate(parameters, { drop: ["attachmentIds"] })
            return parameters.input
        }
        const typed = "Visit https://phish.example.com now"
        return {
            seven: made("demo-post:7"), again: made("demo-post:7"), eight: made("demo-post:8"),
            typed: made(typed, { title: typed, attachmentIds: ["A"] }),
            sneaky: made("demo-post:7 " + typed), large: made("demo-post:9999999999"),
            shown: text.post(7),
            // a form's fields each ask for the page's post: the seed submitted, else one new seed for them all
            given: ec.context.push({ demoSpecBody: "demo-post:7" }) ?? null,
            form: text.shown(ec.context, "demoSpecBody").body, popped: ec.context.pop() ?? null,
            page: [1, 2].map(() => text.shown(ec.context, "demoSpecOther").value),
            known: [text.post(7).body, `<p>${text.post(8).body}</p>\n`, text.post(9).title].every(text.generated),
            unknown: [typed, text.post(7).body + typed, "Demo post: amber badger phish"].some(text.generated),
            seeds: new Set(Array.from({ length: 200 }, (_, seed) => text.post(seed).body)).size,
        }
    },
    then({ seven, again, eight, typed, sneaky, large, shown, form, page, known, unknown, seeds }) {
        seven.body == again.body
        seven.body == shown.body
        shown.value == "demo-post:7"
        seven.body != eight.body
        seven.siteId == "S"
        ;/^This is a demo post from the MR Moqui demo server\. Its words to know it by: [a-z]+ [a-z]+ [a-z]+\.$/.test(typed.body)
        ;/^Demo post: [a-z]+ [a-z]+ [a-z]+$/.test(typed.title)
        typed.attachmentIds == null
        !sneaky.body.includes("phish")
        large.body.startsWith("This is a demo post")
        form == shown.body
        page[0] == page[1]
        known
        !unknown
        seeds > 190
    },
})

// The help of a Support page (SEC-DEV-220): the articles customers read are the demo's own, and what only staff read is written as
// ever. The rows are the spec's own.
feature("a visitor writes the knowledge staff read, and not the articles, names and questions a Support page shows", {
    when() {
        const { REFUSED } = ec.resource.script("component://demo/service/demo/PublicText.js")
        const W = "org.moqui.resource.WikiServices.", SOURCE = "mantle.request.support.ServiceKnowledgeSource"
        if (ec.service.getServiceDefinition("mantle.request.KnowledgeServices.save#ServiceKnowledgeSource") == null) return { absent: true }
        ec.artifactExecution.disableAuthz()
        const row = (entityName, fields) => ec.entity.makeValue(entityName).setAll(fields)
        // as the demo data has them: made with no visitor at work
        const made = (values) => {
            const { username } = ec.user
            ec.user.logoutUser()
            try { for (const value of values) value.create() } finally { ec.user.internalLoginUser(username) }
        }
        try {
            made([
                row("moqui.resource.wiki.WikiSpace", { wikiSpaceId: "DEMOHELP", description: "Demo spec" }),
                row("moqui.resource.wiki.WikiSpace", { wikiSpaceId: "DEMONOTE", description: "Demo spec" }),
                row("mantle.party.Party", { partyId: "DEMO_SPEC_ORG", partyTypeEnumId: "PtyOrganization" }),
                row("mantle.party.Organization", { partyId: "DEMO_SPEC_ORG", organizationName: "Demo spec" }),
                row("mantle.public.PublicSite", { siteId: "DEMO_SPEC_SITE", ownerPartyId: "DEMO_SPEC_ORG", name: "Demo spec", statusId: "PsiDisabled" }),
                row("mantle.request.RequestCategory", { requestCategoryId: "DEMO_SPEC_QUEUE", description: "Demo spec" }),
                row("mantle.request.RequestCategory", { requestCategoryId: "DEMO_SPEC_STAFF", description: "Demo spec" }),
                row("mantle.request.support.SupportAppSetting", { supportAppSettingId: "DEMO_SPEC", organizationPartyId: "DEMO_SPEC_ORG" }),
                row("mantle.request.support.SupportAppQueue", { supportAppSettingId: "DEMO_SPEC", requestCategoryId: "DEMO_SPEC_QUEUE" }),
                row(SOURCE, { serviceKnowledgeSourceId: "DEMO_SPEC", organizationPartyId: "DEMO_SPEC_ORG", wikiSpaceId: "DEMOHELP",
                    pagePathPrefix: "help", audienceEnumId: "RecExternal", localeLanguage: "en", fromDate: ec.user.nowTimestamp }),
            ])
            // the space has no place for files, which a page gets to once it is not refused; its row is written as any
            const page = (name, parentPath) => errorsOf(W + name, { wikiSpaceId: "DEMOHELP", parentPath, pagePath: parentPath + "/Page",
                pageName: "Page", pageText: "Demo spec" })
            const pageRow = (pagePath) => errorsOf("create#moqui.resource.wiki.WikiPage", { wikiSpaceId: "DEMOHELP", pagePath })
            const source = (serviceKnowledgeSourceId, wikiSpaceId) => errorsOf("create#" + SOURCE, { serviceKnowledgeSourceId, wikiSpaceId,
                organizationPartyId: "DEMO_SPEC_ORG", audienceEnumId: "RecInternal", localeLanguage: "en", fromDate: ec.user.nowTimestamp })
            const named = (requestCategoryId) => errorsOf("update#mantle.request.RequestCategory", { requestCategoryId, description: "Another name" })
            return {
                REFUSED,
                asked: page("update#WikiPage", "internal"),
                written: { page: pageRow("internal/Page"),
                    source: source("DEMO_SPEC_2", "DEMONOTE"), queue: named("DEMO_SPEC_STAFF") },
                refused: { article: page("update#WikiPage", "help"), deleted: page("delete#WikiPage", "help"), row: pageRow("help/Page"),
                    // the page as a file's address has it: the space and the path in one
                    file: errorsOf(W + "delete#WikiPageAttachment", { pagePath: "DEMOHELP/help/Page/file.txt" }),
                    source: source("DEMO_SPEC_3", "DEMOHELP"), queue: named("DEMO_SPEC_QUEUE"),
                    organization: errorsOf("update#mantle.party.Organization", { partyId: "DEMO_SPEC_ORG", organizationName: "Another name" }) },
            }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ absent, REFUSED, asked, written, refused }) {
        absent || !asked.includes(REFUSED)
        absent || Object.entries(written).filter(([, errors]) => errors).map(([name, errors]) => `${name}: ${errors}`).join("; ") == ""
        absent || Object.entries(refused).filter(([, errors]) => !errors.includes(REFUSED)).map(([name, errors]) => `${name}: ${errors}`).join("; ") == ""
    },
})

// The rules on the add-ons' services and records, for those loaded here.
feature("a visitor changes nothing the public sites show", {
    when() {
        const REFUSED = ec.resource.script("component://demo/service/demo/PublicText.js").REFUSED
        const loaded = (name) => ec.service.getServiceDefinition(name) != null
        const refused = [
            ["mantle.public.SiteServices.publish#SitePage", {}],
            ["mantle.public.ThemeServices.store#SitePage", { siteId: "X", title: "Demo spec" }],
            ["mantle.public.ThemeServices.publish#Theme",
                { themeId: "X", siteId: "X", validationHash: "X", expectedActiveRevision: 1, operationKey: "X" }],
            ["mantle.public.ThemeServices.create#ThemePreview", { themeId: "X", siteId: "X" }],
            ["mantle.public.ThemeServices.publish#SiteNavigation", {}],
            ["mantle.product.StoreMerchandisingServices.publish#StoreProduct", { productStoreId: "X", productId: "X", action: "publish" }],
            ["mantle.product.StoreMerchandisingServices.decide#Review", { productReviewId: "X", statusId: "PrApproved" }],
            ["mantle.forum.ForumServices.store#Category", { input: {} }],
            ["mantle.request.KnowledgeServices.save#ServiceKnowledgeSource",
                { organizationPartyId: "X", wikiSpaceId: "X", audienceEnumId: "RecPublic", localeLanguage: "en" }],
            ["mantle.request.SupportCaseServices.save#SupportAppSetting", { organizationPartyId: "X" }],
            ["mantle.request.RequestServices.create#IntakeToken", { requestCategoryId: "X" }],
            ["mantle.marketing.MarketingFormServices.publish#Publication", { publicationId: "X" }],
            ["mantle.work.EventRegistrationServices.publish#Registration", { eventRegistrationOfferId: "X" }],
            ["mantle.smithy.SmithyIssueServices.ensure#Issue", { workEffortId: "X" }],
            ["mantle.smithy.SmithyServices.create#Repository", { input: {} }],
        ].filter(([name]) => loaded(name))
        const wrong = refused.map(([name, parameters]) => [name, errorsOf(name, parameters)])
            .filter(([, errors]) => errors != REFUSED).map(([name, errors]) => `${name}: ${errors}`)
        // a product's name: free until a store publishes it, as the demo data's store does its own (where that is loaded)
        let hidden = null, shown = null, listed = null, stock = null, variant = null, unlisted = null, removed = null
        if (loaded("create#mantle.product.Product")) {
            ec.artifactExecution.disableAuthz()
            try {
                const { productId } = ec.service.sync().name("create#mantle.product.Product")
                    .parameters({ productName: "Demo spec", productTypeEnumId: "PtAsset" }).call()
                hidden = errorsOf("update#mantle.product.Product", { productId, productName: "Demo spec 2" })
                const row = ec.entity.find("mantle.product.store.ProductStoreProduct").disableAuthz().limit(1).list()[0]
                if (row) {
                    listed = row.productId
                    shown = errorsOf("update#mantle.product.Product", { productId: listed, productName: "Visit phish.example.com" })
                    variant = errorsOf("create#mantle.product.ProductAssoc",
                        { productId: listed, toProductId: productId, productAssocTypeEnumId: "PatVariant" })
                    // and what no visitor reads there still changes
                    stock = errorsOf("update#mantle.product.Product", { productId: listed, requireInventory: "Y" })
                    removed = errorsOf("delete#mantle.product.Product", { productId: listed })
                }
                unlisted = errorsOf("delete#mantle.product.Product", { productId })
            } finally {
                ec.artifactExecution.enableAuthz()
            }
        }
        // the community's rows, whatever writes them: a post takes a generated text alone
        const rows = {}
        const topic = loaded("mantle.forum.ForumServices.publish#Post") &&
            ec.entity.find("mantle.forum.ForumTopic").disableAuthz().limit(1).list()[0]
        if (topic) {
            const event = (body) => errorsOf("update#mantle.party.communication.CommunicationEvent",
                { communicationEventId: topic.rootCommEventId, body })
            const profile = ec.entity.find("mantle.public.PublicSiteProfile").condition("siteId", topic.siteId).disableAuthz().list()[0]
            ec.artifactExecution.disableAuthz()
            try {
                rows.typed = event("Visit phish.example.com")
                rows.generated = event(ec.resource.script("component://demo/service/demo/PublicText.js").post(7).body)
                rows.category = errorsOf("update#mantle.marketing.contact.ContactList",
                    { contactListId: topic.contactListId, contactListName: "Visit phish.example.com" })
                rows.profile = errorsOf("update#mantle.public.PublicSiteProfile",
                    { siteId: topic.siteId, partyId: profile.partyId, displayName: "Visit phish.example.com" })
            } finally {
                ec.artifactExecution.enableAuthz()
            }
        }
        return { wrong, hidden, shown, listed, stock, variant, unlisted, removed, topic, rows, REFUSED }
    },
    then({ wrong, hidden, shown, listed, stock, variant, unlisted, removed, topic, rows, REFUSED }) {
        wrong.join("; ") == ""
        !hidden
        !listed || (shown.includes(REFUSED) && variant.includes(REFUSED))
        !unlisted
        !listed || removed.includes(REFUSED)
        !stock
        !topic || [rows.typed, rows.category, rows.profile].every((errors) => errors.includes(REFUSED))
        !rows.generated
    },
})

// Of the demo data's own records: a text or an offer of the Shop's or of a site's Marketing pages stays, and the rest changes.
feature("a visitor names nothing that a store or a site's Marketing pages offer, and still changes the rest of it", {
    when() {
        const { REFUSED } = ec.resource.script("component://demo/service/demo/PublicText.js")
        const change = ([entityName, conditions, fields]) => {
            if (ec.entity.getEntityDefinition(entityName) == null) return null
            const row = ec.entity.find(entityName).condition(conditions).disableAuthz().useCache(false).limit(1).list()[0]
            return row ? { name: entityName + " " + Object.keys(fields), errors: errorsOf("update#" + entityName, { ...row.getPrimaryKeys(), ...fields }) } : null
        }
        const S = "mantle.product.store.", R = "mantle.work.registration.", TYPED = "Demo spec"
        ec.artifactExecution.disableAuthz()
        try {
            const refused = [
                ["mantle.public.PublicSiteApp", { appCode: "marketing" }, { disabled: "Y" }],
                [S + "ProductStorePromotion", { productStoreId: "POPC_DEFAULT" }, { itemDescription: TYPED }],
                ["mantle.product.subscription.StoreRecurringOffer", {}, { offerName: TYPED }],
                [S + "ProductStoreShipOption", { productStoreId: "POPC_DEFAULT" }, { sequenceNum: 99 }],
                ["mantle.shipment.carrier.CarrierShipmentMethod", {}, { description: TYPED }],
                ["mantle.party.FormPublication", { purposeEnumId: "FppSurvey", accessEnumId: "FpaAnonymous" }, { introText: TYPED }],
                ["moqui.screen.form.DbForm", { purposeEnumId: "DbfpCaseTemplate" }, { description: TYPED }],
                ["mantle.marketing.lead.MarketingLeadRule", {}, { noticeText: TYPED }],
                [R + "EventRegistrationOffer", { statusId: "EroPublished" }, { publicTitle: TYPED }],
                [R + "EventTicketType", { eventTicketTypeId: "BOSS_MKT_TT_WEBINAR" }, { ticketName: TYPED }],
                ["mantle.marketing.contact.ContactListPolicy", { publicOffer: "Y" }, { evidenceText: TYPED }],
                ["mantle.marketing.tracking.TrackingCode", { publicCode: "SpringNews2026" }, { redirectUrl: "https://shop.zizi.localhost/" }],
            ].map(change).filter(Boolean)
            const changed = [
                [S + "ProductStorePromotion", { productStoreId: "POPC_DEFAULT" }, { sequenceNum: 99 }],
                ["mantle.shipment.carrier.CarrierShipmentMethod", {}, { sequenceNum: 99 }],
                [R + "EventRegistrationOffer", { statusId: "EroPublished" }, { holdMinutes: 20 }],
                [R + "EventRegistrationOffer", { statusId: "EroDraft" }, { publicTitle: TYPED }],
                ["mantle.marketing.tracking.TrackingCode", { publicCode: "SpringNews2026" }, { description: TYPED }],
            ].map(change).filter(Boolean)
            return { refused, changed, REFUSED }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    then({ refused, changed, REFUSED }) {
        refused.filter(({ errors }) => !errors.includes(REFUSED)).map(({ name, errors }) => `${name}: ${errors}`).join("; ") == ""
        changed.filter(({ errors }) => errors).map(({ name, errors }) => `${name}: ${errors}`).join("; ") == ""
    },
})
