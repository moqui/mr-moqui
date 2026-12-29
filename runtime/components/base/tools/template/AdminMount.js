// The mount of the administration screens (the tools README, "Mounting the administration screens";
// plans/archive/Admin-Screens-Down.md). The System screens of the areas Access, Security, Settings, Operations, Data, Audit,
// Integrations and Mail and protocols are also shown by another app under its own root (IronStone Admin): mounted by
// location, or included in a screen of the app's own with the transitions it takes in. Such a root sets `adminMount` in
// its always-actions, so that its transitions read it too; System's root sets it to null, so a request parameter never
// supplies one there. The map is data only, never authority:
//
//     routes   {key: {url, idParameter, parameters, plain}}: where a link to a record goes under this mount. The keys are
//              the registrations' own (a recovery descriptor's or transfer target's ownerRoute, a provider's or an audit
//              projection's linkKey: "a key the application showing it resolves", framework/entity/ServerEntities.xml),
//              one key for a screen; the framework's are below. A mount adds its apps' and may replace the framework's
//              (the user's page). A route is a screen path, or with plain: true a URL used as it is (another app's
//              page). A key with no route is no link.
//     hide     the part keys a mount leaves out of the screens it shows
//
// state() answers {mounted, raw, routes, hidden} for a screen's actions. raw is whether the instance administrator's
// parts are shown: what only the System screens do (any field of a record, records with no registration, artifact
// authorization), never under a mount, and only to a user who opens System by their own grant. The question is asked of
// the user's own authorization records (ec.artifactExecution.isPermittedOwn): a mount's inheritable always-allow answers
// isPermitted for everyone below it, and passes the transitions and entity operations below it too, so every transition of
// a raw part carries raw() as its condition and a screen with one is never mounted by location under another app.
const systemLocation = "component://tools/screen/System.xml"

// Where the framework's own records open, relative to a screen of an area (System/<Area>/<Screen> and a mount's
// <Root>/<Area>/<Screen> alike); each phase of the move adds the keys its screens link. The keys are the linkKey values of
// the framework's audit projections (framework/data/AdminAuditData.xml), which the changes list links by and the other
// screens use for the same places: a member's or a session's user (adminUser, System's own account page), a run's item
// that is a system message (adminSystemMessage), the framework's own transfer targets' owner (adminLocalization, their
// ownerRoute). A key with no id parameter opens a list or a screen of one record. The registered keys with no route here
// are what only an app has (invitations, lifecycle operations, organizations, an app's transfer targets' owners), which a
// mount gives. The screens also ask for places that are not the framework's, linked only where a mount gives the route:
// mailAccount (a mail account's own screens: the mail queue's owner link, the protocols' home), voice (the phone
// system's own screens: the protocols' home) and dataImport (the import wizard an app mounts: the import targets
// started in it and an open import continued in it, by targetId).
//
// The registries' keys (plans/archive/Admin-Screens-Down.md A6): a readiness provider's or a check's fixRoute, a settings
// entry's destinationRoute and a health card's route (framework/data/AdminConfigurationData.xml,
// org.moqui.admin.ReadinessServices). Those of the framework's own registrations are here: the lists a check or a card
// opens (adminJobRuns, adminSystemMessages, adminUsers, adminTopics, adminMessageTypes, adminVisits, adminKeys), a connection's
// page with its two parameters (adminConnectionDetail), the protocols' home (adminProtocols), Monitor and its sources,
// the Constitution, the LLM models (llmModels, the built-in models' readiness), the email templates in Tools' data grid, Maps' Configuration (mapsConfiguration, the Maps readiness
// checks'), Health narrowed to a provider (adminHealth) and the support summary. Monitor, the Constitution and the visits are System's own screens beside the areas; an app that
// shows them elsewhere gives its route. An app's own registrations name keys only its mount gives, so System links
// none of them.
const frameworkRoutes = {
    adminUser: {url: "../../Security/UserAccount/UserAccountDetail", idParameter: "userId"},
    adminGroup: {url: "../../Access/GroupDetail", idParameter: "userGroupId"},
    adminIdentityProvider: {url: "../../Security/IdentityProviderDetail", idParameter: "authFlowId"},
    adminInstanceSettings: {url: "../../Settings/InstanceSettings"},
    adminLocalization: {url: "../../Settings/Localization"},
    adminMessageType: {url: "../../Integrations/MessageTypeDetail", idParameter: "systemMessageTypeId"},
    adminConnection: {url: "../../Integrations/Connections"},
    adminMailRelay: {url: "../../Protocols/MailRelays"},
    adminSystemMessage: {url: "../../Integrations/SystemMessageDetail", idParameter: "systemMessageId"},
    adminJob: {url: "../../Operations/JobDetail", idParameter: "jobName"},
    adminTopic: {url: "../../Operations/TopicDetail", idParameter: "topic"},
    adminExports: {url: "../../Data/Exports"},
    adminImport: {url: "../../Data/Imports"},
    adminBackups: {url: "../../Data/Backups"},
    adminHealth: {url: "../../Operations/Health", idParameter: "providerKey"},
    supportSummary: {url: "../../Operations/SupportSummary"},
    adminJobRuns: {url: "../../Operations/JobRuns"},
    adminTopics: {url: "../../Operations/Topics"},
    adminSystemMessages: {url: "../../Integrations/SystemMessages"},
    adminMessageTypes: {url: "../../Integrations/MessageTypes"},
    adminConnectionDetail: {url: "../../Integrations/ConnectionDetail"},
    adminProtocols: {url: "../../Protocols/Home"},
    adminUsers: {url: "../../Security/UserAccount"},
    adminVisits: {url: "../../Visit"},
    adminKeys: {url: "../../Security/Keys"},
    monitor: {url: "../../Monitor"},
    monitorSources: {url: "../../Monitor/Sources"},
    monitorMedia: {url: "../../Monitor/Media"},
    constitution: {url: "../../Constitution"},
    llmModels: {url: "../../Llm/Models"},
    llmBuiltIn: {url: "../../Llm/Models/BuiltIn"},
    llmHelpers: {url: "../../Llm/Helpers"},
    emailTemplates: {url: "//apps/tools/Data/Grid", parameters: {entityName: "moqui.basic.email.EmailTemplate"}},
    mapsConfiguration: {url: "//apps/maps/Configuration"}
}

// The mount's map, or null. A value that is not a map (a request parameter under a root that set none) is a mount with
// nothing in it: no route is taken from it and nothing raw is shown.
function mountOf() {
    const mount = ec.context.get("adminMount")
    if (mount === null || mount === undefined || mount === "") return null
    return typeof mount === "object" ? mount : {}
}
function routesOf(mount) {
    const routes = Object.assign({}, frameworkRoutes)
    const given = mount && typeof mount.routes === "object" && mount.routes ? mount.routes : {}
    for (const key of Object.keys(given)) {
        const route = given[key]
        if (route && typeof route === "object" && route.url) routes[key] = route
        else if (route === null) delete routes[key]
    }
    return routes
}
const ownsSystem = () => !!ec.user.userId && ec.artifactExecution.isPermittedOwn(systemLocation, "AT_XML_SCREEN", "view")

function raw() {
    return !mountOf() && ownsSystem()
}
function state() {
    const mount = mountOf()
    const hidden = Array.from((mount && mount.hide) || []).map(String)
    return {mounted: !!mount, raw: !mount && ownsSystem(), routes: routesOf(mount), hidden}
}
// A route's link for one record: {url, parameters, plain, href} with the record's id under the route's parameter and what
// else the link carries (more), or null when the mount has no place for the key. A screen shows it with one of two link
// widgets: a plain route by href (the URL with its query string, url-type="plain"), a screen path by url and parameters.
// A plain route to this server's screens (/qapps/Comms/Voice, /apps/...) is a screen path from the root (//apps/...),
// as the framework's own routes are written, so the screen writes a screen link the shell follows in place, not a plain
// anchor that leaves the page (BOSS UI review).
const SCREEN_PATH = /^\/q?apps(\/[^?#]*)$/
function link(routes, key, id, more) {
    const route = key ? (routes || {})[key] : null
    if (!route) return null
    const parameters = Object.assign({}, route.parameters || {})
    if (route.idParameter && id !== null && id !== undefined && id !== "") parameters[route.idParameter] = id
    for (const name of Object.keys(more || {}))
        if (more[name] !== null && more[name] !== undefined && more[name] !== "") parameters[name] = more[name]
    const query = Object.keys(parameters)
        .map(name => encodeURIComponent(name) + "=" + encodeURIComponent(String(parameters[name])))
        .join("&")
    const screen = route.plain === true ? SCREEN_PATH.exec(String(route.url)) : null
    const url = screen ? "//apps" + screen[1] : String(route.url)
    const plain = route.plain === true && !screen
    return {url, parameters, plain, href: query ? url + (url.includes("?") ? "&" : "?") + query : url}
}
// A framework route as System's own place, for what is not a screen under a root (the System home's attention list,
// moqui.tools.SystemHomeServices.get#SystemAttention): {link, parameters}, link a route under /apps, or null for a key
// with no framework route (an app's own place, which its app links).
function systemPlace(key, id, more) {
    const found = link(frameworkRoutes, key, id, more)
    if (!found) return null
    const url = found.url.startsWith("../../")
        ? "/apps/system/" + found.url.slice("../../".length)
        : found.url.startsWith("//apps/")
          ? found.url.slice(1)
          : null
    return url ? {link: url, parameters: found.parameters} : null
}

;({state, raw, link, systemPlace})
