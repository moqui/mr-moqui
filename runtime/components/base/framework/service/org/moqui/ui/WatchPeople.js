// Who else has a record open, named as the current user may see them, and a chat with them (Entity Watch; WatchServices.xml;
// docs/logic/Entity-Watch.md). CC0 plus patent grant.

// the records of one ask, the people named at one (and at most as many agents), and those looked at for it
const RECORDS = 20
const PEOPLE = 10
const LOOKED_AT = 30
// whether a user may see a record, kept a minute
const VISIBLE_SECONDS = 60
const VISIBLE_CACHE = "moqui.watch.record.visible"
const CHAT = "org.moqui.chat.ChatServices."
// the records the framework itself says who may see, which an app's rule does not know
const OWN_RULES = {
    "moqui.report.ReportDefinition": definitionId => ec.service.sync().name("org.moqui.report.ReportServices.check#DefinitionRead").parameters({definitionId}).call()?.readable === true
}

const internal = (name, parameters) => ec.service.sync().name(name).parameters(parameters).disableAuthz().call() || {}

// Run without leaving an error to the caller: null when it failed.
function quietly(what, run) {
    ec.message.pushErrors()
    try {
        const out = run()
        if (!ec.message.hasError()) return out
        ec.logger.warn(`${what}: ${ec.message.getErrorsString()}`)
        return null
    } catch (err) {
        ec.logger.warn(`${what}: ${err?.message ?? err}`)
        return null
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

/**
 * Whether the app lets the current user see the record: "yes", "no", or "page" when it has no rule at all for records of this type
 * (recordTypeKnown false): then only the pages count that had the record to show, by a find with their user's own authorization.
 * A page may name a record that was kept from its user, as the id is the request's word. Where no app says who may, an open
 * screen about it is enough. A failed or a refused ask is no.
 */
function maySee(entity, id) {
    const cache = ec.cache.getCache(VISIBLE_CACHE)
    // by the scope an app put the request in too, when it did (HomeServices.js scopeKey)
    const scope = ec.user.context.scopeMode
    const key = [ec.user.userId, entity, id].concat(scope ? [JSON.stringify(scope)] : []).join("|")
    const kept = cache.get(key)
    if (kept && Date.now() - kept.at < VISIBLE_SECONDS * 1000) return kept.visible
    const own = Object.hasOwn(OWN_RULES, entity) ? OWN_RULES[entity] : null
    const out = quietly(`Whether ${ec.user.userId} may see ${entity} ${id}`, () => own ? {recordVisible: own(id), hookService: "own"} :
        ec.service.sync().name(CHAT + "check#RecordVisible").parameters({recordEntityName: entity, recordId: id}).call())
    const visible = !out ? "no" : out.recordVisible === true || !out.hookService ? "yes" : out.recordTypeKnown === false ? "page" : "no"
    cache.put(key, {at: Date.now(), visible})
    return visible
}

/** The users of ids that are of the current user's organization. */
function sameOrganization(ids) {
    if (ec.user.isInGroup("ADMIN")) return new Set(ids)
    const out = quietly("Who is of the same organization", () =>
        ec.service.sync().name("org.moqui.ui.ShellServices.call#Providers").parameters({hook: "same-organization", parameters: {userIdList: ids}}).call())
    if (!out || Array.from(out.failedParts || []).length) return new Set()
    if (out.unavailable === true) return new Set(ids)
    const answers = Array.from(out.results || []).map(result => new Set(Array.from(result?.sameUserIdList || []).map(String)))
    return new Set(answers.length ? ids.filter(id => answers.every(answer => answer.has(id))) : [])
}

/** How an account is named: with its full name to its own organization (same). */
function nameFor({username, userFullName}, same) {
    // a username that is an email address is its owner's own, for their organization alone
    const shown = same || !String(username || "@").includes("@")
    return {name: same ? userFullName || username || null : shown ? username : null, username: shown ? username || null : null, outside: !shown}
}

/** The people of ids as the current user may see them, by id. Not among them: the external, and with no name the invisible. */
function describe(ids) {
    const found = new Map()
    if (!ids.length) return found
    const outside = internal(CHAT + "get#ExternalUsers", {userIdList: ids})
    const external = new Set(Array.from(outside.externalUserIdList || []))
    // not known who is from outside: nobody is shown
    const inside = outside.anyExternal === false ? ids : external.size ? ids.filter(id => !external.has(id)) : []
    if (!inside.length) return found
    const invisible = new Set(Array.from(ec.entity.find("moqui.security.UserStatus").condition("userId", "in", inside).condition("statusEnumId", "UpsInvisible")
        .selectField("userId").disableAuthz().list()).map(row => row.userId))
    const named = inside.filter(id => !invisible.has(id))
    const same = sameOrganization(named)
    const refused = named.length ? quietly("Whom the user may chat with", () =>
        ec.service.sync().name(CHAT + "get#RefusedUsers").parameters({userIdList: named, blocks: true}).call()) : {}
    const noChat = new Set(refused ? Array.from(refused.refusedUserIdList || []) : named)
    for (const account of ec.entity.find("moqui.security.UserAccount").condition("userId", "in", inside)
            .selectField("userId").selectField("username").selectField("userFullName").disableAuthz().list()) {
        const id = account.userId
        if (invisible.has(id)) { found.set(id, {hidden: true}); continue }
        found.set(id, Object.assign(nameFor(account, same.has(id)), {chat: !noChat.has(id), userId: noChat.has(id) ? null : id}))
    }
    return found
}

/**
 * What the current user is told the users of ids are called, by id; null for one who is not named to them. With chat, also those
 * they may start a chat with (chatUserIdList): nobody who is invisible, and nobody when that could not be asked; the usernames; and
 * those with a block of the chat between them, whichever of the two made it (apartUserIdList).
 */
function names({userIdList, chat}) {
    const ids = Array.from(new Set(Array.from(userIdList || []).map(String))).slice(0, 200)
    const nameMap = {}
    const usernameMap = {}
    if (!ids.length) return {nameMap}
    const invisible = new Set(Array.from(ec.entity.find("moqui.security.UserStatus").condition("userId", "in", ids).condition("statusEnumId", "UpsInvisible")
        .selectField("userId").disableAuthz().list()).map(row => row.userId))
    // one from outside has no organization here
    const same = signedIn() ? sameOrganization(ids.filter(id => !invisible.has(id))) : new Set()
    for (const account of ec.entity.find("moqui.security.UserAccount").condition("userId", "in", ids)
            .selectField("userId").selectField("username").selectField("userFullName").disableAuthz().list()) {
        const {name, username} = invisible.has(account.userId) ? {name: null, username: null} : nameFor(account, same.has(account.userId))
        nameMap[account.userId] = name
        usernameMap[account.userId] = username
    }
    if (!chat) return {nameMap}
    const visible = ids.filter(id => id in nameMap && !invisible.has(id))
    const refused = visible.length ? quietly("Whom the user may chat with", () =>
        ec.service.sync().name(CHAT + "get#RefusedUsers").parameters({userIdList: visible, blocks: true}).call()) : null
    const noChat = new Set(refused ? Array.from(refused.refusedUserIdList || []).map(String) : visible)
    const blocks = ec.resource.script("component://framework/service/org/moqui/chat/ChatBlocks.js")
    const blocked = new Set(Array.from(blocks.execute("blockedBy", {userId: ec.user.userId}).userIdList || []).map(String))
    const apart = new Set(Array.from(blocks.execute("blockersOfMe", {userIdList: ids}).userIdList || []).map(String))
    return {nameMap, usernameMap, chatUserIdList: visible.filter(id => !noChat.has(id)), apartUserIdList: ids.filter(id => blocked.has(id) || apart.has(id))}
}

/**
 * The agents at a page, which stand among the watchers as agent:<key>:<mark of its section> (moqui_collab::agents), editing for a
 * while after an edit: what each is called, whom it works for as the current user may be told, and the section it works on.
 */
function agentsAt(id, watchers) {
    const edits = {}
    for (const one of Array.from(watchers || [])) {
        const [kind, key] = String(one.userId).split(":")
        if (kind === "agent") edits[key] = !!edits[key] || !!one.editing
    }
    const keys = Object.keys(edits)
    if (!keys.length) return []
    const rows = Array.from(ec.entity.find("moqui.resource.CollabDocumentAgent").condition("documentKey", "WikiPage:" + id).condition("agentKey", "in", keys)
        .condition("thruDate", "greater", ec.user.nowTimestamp).disableAuthz().list())
    const known = names({userIdList: rows.map(row => row.userId)}).nameMap
    return rows.map(row => ({agent: row.agentName, name: known[row.userId] ?? null, username: null, outside: false, chat: false, userId: null,
        own: row.userId === ec.user.userId, section: row.sectionHeading ?? null, editing: edits[row.agentKey], mark: null})).sort((a, b) => (a.agent < b.agent ? -1 : 1))
}

/**
 * The other people at a record: {userId, editing, mark} each once (mark: what stands for them where a form is edited together).
 * Null when no screen of the current user's own is about it. With hadIt a page counts only when it had the record to show.
 */
function others(watchers, hadIt) {
    const me = ec.user.userId
    const here = new Map()
    let mine = false
    for (const one of Array.from(watchers || [])) {
        if (String(one.userId).startsWith("agent:") || (hadIt && one.read !== true)) continue
        if (one.userId === me) mine = true
        else if (one.visible) here.set(one.userId, {userId: one.userId, editing: !!here.get(one.userId)?.editing || !!one.editing, mark: one.mark ?? null})
    }
    return mine ? Array.from(here.values()) : null
}

function peopleAt(entity, id, options) {
    const out = {entity, id, people: [], more: 0, changedBy: null}
    const me = ec.user.userId
    const watchers = options.watchers || ec.entity.getWatchers(entity, id)
    const may = others(watchers) ? maySee(entity, id) : "no"
    const here = may === "no" ? null : others(watchers, may === "page")
    if (!here) return out
    const last = options.lastChange ? ec.entity.getLastChange(entity, id) : null
    const changer = last && last.userId !== me ? last.userId : null
    const looked = here.sort((a, b) => (a.userId < b.userId ? -1 : 1)).slice(0, LOOKED_AT)
    const known = describe(Array.from(new Set(looked.map(one => one.userId).concat(changer ? [changer] : []))))
    const people = []
    let someone = false
    for (const {userId, editing, mark} of looked) {
        const person = known.get(userId)
        if (!person) continue
        if (person.hidden) someone = someone || editing
        else people.push(Object.assign({}, person, {editing, mark}))
    }
    people.sort((a, b) => String(a.name || "~").localeCompare(String(b.name || "~")))
    out.people = people.slice(0, PEOPLE)
    out.more = people.length - out.people.length
    // after the people, whose number they do not change
    if (entity === "moqui.resource.wiki.WikiPage") out.people.push(...agentsAt(id, watchers).slice(0, PEOPLE))
    if (someone) out.people.push({name: null, username: null, outside: false, chat: false, userId: null, editing: true})
    out.people.forEach((person, at) => { person.key = person.userId || "p" + at })
    if (changer && known.get(changer) && !known.get(changer).hidden) {
        const {name, username, outside} = known.get(changer)
        out.changedBy = {name, username, outside}
    }
    return out
}

const signedIn = () => !!ec.user.userId && internal(CHAT + "get#ExternalUsers", {userIdList: [ec.user.userId]}).anyExternal === false

function people(p) {
    const asked = Array.from(p.recordList || []).slice(0, RECORDS).map(one => [String(one?.[0] || ""), String(one?.[1] || "")])
        .filter(([entity, id]) => entity && id && ec.entity.isEntityDefined(entity))
    if (!asked.length || !signedIn()) return {recordList: []}
    return {recordList: asked.map(([entity, id]) => peopleAt(entity, id, {lastChange: p.lastChange === true}))}
}

/** watchers: the spec's made up ones, never a parameter of the service. */
function chat(p, watchers) {
    const {recordEntityName, recordId, userId} = p
    const refuse = text => { ec.message.addError(ec.l10n.localize(text)); return {chatRoomId: null} }
    if (ec.artifactExecution.authzDisabled()) return refuse("A chat is started by the person who has the record open")
    if (!ec.entity.isEntityDefined(recordEntityName) || !signedIn()) return refuse("Nobody else has this open now")
    const here = peopleAt(recordEntityName, recordId, {watchers}).people.filter(person => person.chat)
    const wanted = (userId ? here.filter(person => person.userId === userId) : here).map(person => person.userId)
    if (!wanted.length) return refuse(userId ? "This person does not have this open any more" : "Nobody else has this open now")
    const service = (name, parameters) => ec.service.sync().name(CHAT + name).parameters(parameters).call() || {}
    if (userId || wanted.length === 1) return {chatRoomId: service("create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: wanted}).chatRoomId}
    // the record's own room, where the app says this user sees the record; it stays for its members
    const visible = quietly("Whether the record may have a room", () => service("check#RecordVisible", {recordEntityName, recordId}))
    let room = visible && visible.recordVisible === true
        ? quietly("The room of the record", () => service("create#Room", {roomTypeEnumId: "CrtRecord", visibilityEnumId: "CrvMembers", recordEntityName, recordId})) : null
    if (room && room.chatRoomId) {
        const members = new Set(Array.from(ec.entity.find("moqui.chat.ChatRoomMember").condition("chatRoomId", room.chatRoomId).condition("leftDate", null)
            .selectField("userId").disableAuthz().list()).map(row => row.userId))
        const missing = wanted.filter(id => !members.has(id))
        // one the room of the record does not take: a room of their own for all of them
        if (missing.length && !quietly("Who joins the room of the record", () => service("add#Member", {chatRoomId: room.chatRoomId, userIdList: missing}))) room = null
    }
    if (!room || !room.chatRoomId)
        return {chatRoomId: service("create#Room", {roomTypeEnumId: "CrtPrivate", roomName: `${ec.l10n.localize("Working on")} ${recordId}`, memberUserIdList: wanted}).chatRoomId}
    return {chatRoomId: room.chatRoomId}
}

// peopleAt and chat are also the spec's, with made up watchers (test/WatchPeople.spec.js)
function execute(op, p) { return ({people, chat, names})[op](p) }

;({execute, peopleAt, chat})
