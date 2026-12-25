// The generic identity guards of org.moqui.admin.IdentityServices (mr-boss plan/design-admin.md §17.2; impl-admin P3, F41): the
// administration path. A change to a membership, a group's sign-in flags or (later) an account, a factor or a provider is refused
// when it would leave no usable instance administrator where there was one. Counted from the database with authorization off,
// as the login rules decide (crates/moqui-core/src/user/login.rs gate_account, check_ip_allowed; factor.rs
// second_factor_required): nothing here is cluster-specific, since a stale cluster member can only over-grant until the
// session refresh rechecks it.
//
// A usable path is an account that, after the change, at each moment the change names from now on:
// - is a date-valid member of ADMIN, the framework's instance administrators (the framework names no app's administrator group;
//   an app's administrator holds no Tools System and cannot repair ADMIN, so it is not a path);
// - is not permanently disabled (a tarpit lock, disabled with a disabledDateTime, expires) and not past its terminateDate;
// - can authenticate: a password, or an external identity with an enabled sign-in flow;
// - has a date-valid, validated factor when any of its date-valid groups requires one (a required factor with none in
//   date never completes a sign-in);
// - is admitted by the ipAllowed of the account and of every date-valid group, ALL_USERS included, from the acting
//   administrator's own address (no address, as for a job, checks nothing, as login does).
//
// The proposed change is a map: memberships (rows {userGroupMemberId, userGroupId, userId, fromDate, thruDate} that replace the stored row of the
// same key or are added), groups ({userGroupId: {requireAuthcFactor, ipAllowed}}), accounts ({userId: {disabled,
// disabledDateTime, terminateDate, ipAllowed}}), endedFactorIds (factors a reset ends, P4) and disabledFlowIds (the sign-in
// providers a change disables, P10: an administrator with no password signs in only through an enabled one).
//
// P4 adds the sessions and credentials of an account (design-admin §4 Sessions, UserDetail AccessCredentials; impl-admin F3,
// F4, F42): find#Sessions and revoke#Sessions over Visit and HttpSession, for the caller's own sessions (Commons Account) or,
// with ADMIN_IDENTITY_VIEW and ADMIN_IDENTITY_MANAGE, another user's; get#AccountCredentials (metadata only, never a secret,
// hash or session token); and revoke#AccountAccess, which ends another user's sessions on every server, the login keys
// (access tokens, device keys and session keys, so a notification socket on a key closes at its next check; with the grants
// of the account's MCP clients, so none refreshes its access token), app passwords
// (XMPP's sign-in), SSH keys and SIP phones (each live SIP engine drops the phone), linked mesh radios, its other tokens and
// the links it made (accessKinds), pauses the agent triggers that run as the user and asks the user's open agent runs to
// cancel; what it set that others may use is named and left (leftOfAccount). The framework knows no organization: a caller that scopes identities
// (Mantle's IdentityServices, an app's screens) checks the target first and asks for ADMIN_IDENTITY_GLOBAL where the identity
// is shared beyond the caller's scope (design §4.1).
const ADMIN_GROUP = "ADMIN"
const MEMBER = "moqui.security.UserGroupMember"
const {find, one, rows, map, text} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const ms = value =>
    value == null || value === ""
        ? null
        : value instanceof Date
          ? value.getTime()
          : /^-?\d+$/.test(String(value))
            ? Number(value)
            : Date.parse(String(value))
const open = (row, at) => (ms(row.fromDate) ?? -Infinity) <= at && (ms(row.thruDate) ?? Infinity) > at
const nowMs = () => ms(ec.user.nowTimestamp)
const memberKey = row => row.userGroupMemberId || row.userGroupId + "\u0000" + row.userId + "\u0000" + ms(row.fromDate)

// For one group and one user or permission, return the interval a new grant may occupy.
// A live period already covers the requested start. A later one keeps its own dates and id.
function grantWindow(periods, fromDate, thruDate = null) {
    for (const period of periods) {
        const start = ms(period.fromDate)
        const end = ms(period.thruDate)
        if (start == null || (end != null && end <= start)) continue
        if (start <= fromDate) {
            if (end == null || end > fromDate) return null
        } else if (thruDate == null || start < thruDate) thruDate = start
    }
    return {fromDate, thruDate}
}

// The membership rows of the users the paths need, with the proposed rows over the stored ones.
function memberships(userIds, proposed) {
    const byKey = new Map()
    if (userIds.length)
        for (const row of Array.from(find(MEMBER).condition("userId", "in", userIds).list()).map(map))
            byKey.set(memberKey(row), row)
    const stored = Array.from(byKey.values())
    for (const row of proposed.memberships || []) {
        if (!userIds.includes(row.userId)) continue
        // A proposed row named by the old key (group, user and start, no id) is the stored period it names, so it
        // replaces that period and is never counted beside it (K1: a service given the old tuple resolves one period).
        const named = row.userGroupMemberId
            ? null
            : stored.find(
                  other =>
                      other.userGroupId === row.userGroupId && other.userId === row.userId && ms(other.fromDate) === ms(row.fromDate)
              )
        if (named) byKey.set(memberKey(named), {...row, userGroupMemberId: named.userGroupMemberId})
        else byKey.set(memberKey(row), row)
    }
    return Array.from(byKey.values())
}
// The accounts that may be a path: every user with a stored or proposed ADMIN membership.
function candidates(proposed) {
    const ids = new Set(rows(MEMBER, {userGroupId: ADMIN_GROUP}).map(row => row.userId))
    for (const row of proposed.memberships || []) if (row.userGroupId === ADMIN_GROUP) ids.add(row.userId)
    return Array.from(ids)
}
function groupFlags(groupId, proposed, cache) {
    if (!cache.has(groupId)) {
        const stored = map(one("moqui.security.UserGroup", {userGroupId: groupId}))
        cache.set(groupId, Object.assign(stored, (proposed.groups || {})[groupId] || {}))
    }
    return cache.get(groupId)
}
// The sign-in providers enabled once the change has disabled those it names (their ids).
function enabledFlows(proposed = {}) {
    const disabled = new Set(Array.from(proposed.disabledFlowIds || []).map(String))
    return new Set(
        rows("moqui.security.sso.AuthFlow")
            .filter(row => row.disabled !== "Y" && row.inbound !== "Y" && !disabled.has(String(row.authFlowId)))
            .map(row => String(row.authFlowId))
    )
}
// Whether an administrator signs in through a provider: the account carries a provider's id, and the provider it names is
// enabled; one that names none is taken by a provider only while that is the one enabled (with several, a sign-in never
// takes an account in a privileged group, crates/moqui-core/src/service/sso.rs).
const providerSignIn = (account, flows) =>
    !!account.externalUserId && (account.externalAuthFlowId ? flows.has(String(account.externalAuthFlowId)) : flows.size === 1)

// Whether these lists of allowed addresses, an account's and its groups', admit an address: with none any is, else one that
// matches is enough, as at a sign-in (crates/moqui-core/src/user/login.rs match_ip_allowed).
function admitted(lists, clientIp) {
    const patterns = lists.filter(list => !!text(list))
    return !patterns.length || patterns.some(list => WebUtilities.ipMatches(String(list), clientIp))
}

// Why the account is not a usable path at the moment, or null when it is.
function unusable(userId, at, memberRows, proposed, context) {
    const stored = one("moqui.security.UserAccount", {userId})
    if (!stored) return "NO_ACCOUNT"
    const account = Object.assign(map(stored), (proposed.accounts || {})[userId] || {})
    if (account.disabled === "Y" && !account.disabledDateTime) return "DISABLED"
    if (account.terminateDate && ms(account.terminateDate) < at) return "TERMINATED"
    if (!account.currentPassword && !providerSignIn(account, context.flows)) return "NO_CREDENTIAL"
    const groupIds = memberRows.filter(row => row.userId === userId && open(row, at)).map(row => row.userGroupId)
    if (!groupIds.includes(ADMIN_GROUP)) return "NOT_ADMINISTRATOR"
    groupIds.push("ALL_USERS")
    const groups = groupIds.map(groupId => groupFlags(groupId, proposed, context.groups))
    // what a sign-in asks now (crates/moqui-core/src/user/factor.rs sign_in_factors), less the factors the change ends and
    // those past their end at the moment checked. A group's requirement is met by a factor of their own only: a code by
    // email needs a mail server that works.
    const signIn = ec.user.signInFactors(userId)
    const endedFactors = new Set(Array.from(proposed.endedFactorIds || []).map(String))
    const openFactors = new Set(
        rows("moqui.security.UserAuthcFactor", {userId})
            .filter(row => open(row, at))
            .map(row => String(row.factorId))
    )
    const factor = signIn.factorIds.some(factorId => openFactors.has(factorId) && !endedFactors.has(factorId))
    const noWay = signIn.required && !signIn.factorIds.length && !signIn.accountEmail
    if (!factor && (noWay || groups.some(group => group.requireAuthcFactor === "Y"))) return "FACTOR_REQUIRED"
    if (context.clientIp && !admitted([account.ipAllowed, ...groups.map(group => group.ipAllowed)], context.clientIp))
        return "IP_NOT_ALLOWED"
    return null
}
// The allowed addresses as a sign-in reads them (crates/moqui-core/src/web/mod.rs ip_matches): comma separated, each an IPv4
// address whose parts are a number, * or a range, or an IPv6 address. One that no address can match is refused too.
function validIpAllowed(value) {
    if (!value) return true
    return value.split(",").every(part => {
        const pattern = part.trim()
        if (!pattern) return false
        if (pattern.includes(":"))
            return /^[0-9A-Fa-f:.]+$/.test(pattern) && !pattern.includes(":::") && pattern.split("::").length <= 2 &&
                (pattern.includes("::") || pattern.includes(".") || pattern.split(":").length === 8)
        const parts = pattern.split(".")
        return parts.length === 4 && parts.every(item => {
            const [, low, high] = /^(\d{1,3})(?:-(\d{1,3}))?$/.exec(item) || []
            return item === "*" || (low !== undefined && Number(high ?? low) <= 255 && Number(low) <= Number(high ?? low))
        })
    })
}
// Why an account's allowed addresses may not become ipAllowed, or null when they may: a pattern no sign-in reads; on the
// caller's own account, lists (its own and its groups', one that matches is enough) that leave out the address they work
// from, which would end this very session (ASVS 8.2.4); or no administrator left who can sign in from here. Asked by every
// service that sets the field (update#UserAccount, Mantle's store#Account). An account not made yet has no userId.
function ipAllowedRefusal(userId, ipAllowed) {
    const list = text(ipAllowed)
    if (!validIpAllowed(list))
        return {
            reasonCode: "IP_INVALID",
            reason: ec.l10n.localize("Allowed IPs are comma separated IPv4 addresses (each part a number, * or a range like 0-31) or IPv6 addresses")
        }
    if (!userId) return null
    const clientIp = text(ec.user.getClientIp())
    if (clientIp && userId === ec.user.userId) {
        const groups = Array.from(ec.user.getUserGroupIdSet()).map(userGroupId => one("moqui.security.UserGroup", {userGroupId}))
        if (!admitted([list, ...groups.map(group => group?.ipAllowed)], clientIp))
            return {
                reasonCode: "OWN_ADDRESS",
                reason: ec.l10n.localize("Your own address is not among the allowed IPs, so you would be signed out here: add it") + " (" + clientIp + ")"
            }
    }
    const path = administrationPath({accounts: {[userId]: {ipAllowed: list || null}}})
    return path.allowed ? null : {reasonCode: path.reasonCode, reason: path.reason}
}

// The usable paths at a moment, with the change applied or not.
function countPaths(at, proposed, context) {
    const userIds = candidates(proposed)
    const memberRows = memberships(userIds, proposed)
    return userIds.filter(userId => unusable(userId, at, memberRows, proposed, context) === null).length
}
// The moments to check: now, and every later date the change names (an ending at a future date leaves the path until then).
function moments(proposed) {
    const now = nowMs()
    const dates = new Set([now])
    for (const row of proposed.memberships || [])
        for (const date of [ms(row.fromDate), ms(row.thruDate)]) if (date != null && date > now) dates.add(date)
    return Array.from(dates).sort((a, b) => a - b)
}
// The later moments an administrator is one no more already: the end date of the account or of the ADMIN membership.
function departures(proposed) {
    const now = nowMs()
    const dates = new Set()
    for (const userId of candidates(proposed)) {
        const ends = ms(one("moqui.security.UserAccount", {userId})?.terminateDate)
        // the account works through its end date (unusable)
        if (ends != null && ends >= now) dates.add(ends + 1)
        for (const row of rows(MEMBER, {userGroupId: ADMIN_GROUP, userId})) if (ms(row.thruDate) > now) dates.add(ms(row.thruDate))
    }
    return Array.from(dates).sort((a, b) => a - b)
}

// Whether the change keeps a usable administration path: allowed, with the paths before and after (counts only, no names), or
// refused with ADMINISTRATION_PATH and the reason. A change on an instance that had no path is not refused for it. It keeps one
// also after each administrator leaves whose end is set already, where there would be one without the change.
function administrationPath(proposed = {}) {
    const context = {clientIp: String(ec.user.getClientIp() || ""), flows: enabledFlows(proposed), groups: new Map()}
    const stored = Object.assign({}, context, {flows: enabledFlows(), groups: new Map()})
    const before = countPaths(nowMs(), {}, stored)
    const refusal = at => ({
        allowed: false,
        reasonCode: "ADMINISTRATION_PATH",
        reason:
            "This change would leave no administrator who can sign in" +
            (at > nowMs() ? " from " + new Date(at).toISOString() : "") +
            ": keep another member of ADMIN who is enabled, can authenticate, meets the factor requirement and is admitted from your address",
        pathsBefore: before,
        pathsAfter: 0
    })
    let after = before
    for (const at of moments(proposed)) {
        after = countPaths(at, proposed, context)
        if (before > 0 && after === 0) return refusal(at)
    }
    for (const at of departures(proposed))
        if (countPaths(at, proposed, context) === 0 && countPaths(at, {}, stored) > 0) return refusal(at)
    return {allowed: true, reasonCode: null, reason: null, pathsBefore: before, pathsAfter: after}
}

// ===== sessions and credentials (P4) =====
const IDENTITY_VIEW = "ADMIN_IDENTITY_VIEW"
const IDENTITY_MANAGE = "ADMIN_IDENTITY_MANAGE"
const VISIT = "moqui.server.Visit"
const SESSION = "moqui.server.HttpSession"
const LOGIN_KEY = "moqui.security.UserLoginKey"
const APP_PASSWORD = "moqui.security.UserAppPassword"
const MCP_GRANT = "moqui.agent.AgentMcpOAuthGrant"
// the description of an MCP access token names its grant, and that of a device's key a renewal replaced the new key's
// stored hash (MCP_GRANT_MARK and RENEWED_MARK in user/login.rs)
const mcpGrantMark = "mcp-grant:"
const renewedMark = "renewed:"
const SSH_KEY = "moqui.security.UserSshKey"
const SIP_DEVICE = "moqui.call.SipDevice"
const FACTOR = "moqui.security.UserAuthcFactor"
const WEB_PUSH = "moqui.security.user.WebPushSubscription"
const ACCOUNT = "moqui.security.UserAccount"
// what a session has for its visitId where the server keeps no visits (server-stats@visit-enabled; user/session.rs): a key
// of its own, with nothing of the client
const SESSION_KEY = "session:"
const DAY = 86400000
const MESH_ADDRESS = "moqui.chat.ChatAddress"
// What revoke#AccountAccess ends of one account.
const accessKinds = [
    "sessions",
    "loginKeys",
    "appPasswords",
    "sshKeys",
    "sipDevices",
    "meshRadios",
    "fastTokens",
    "deviceCredentials",
    "passDelegations",
    "ingestKeys",
    "shareLinks",
    "callLinks",
    "factorRecoveries",
    "issuedAccess",
    "agents"
]
const signedInUser = () => {
    if (!ec.user.userId) throw new Error(ec.l10n.localize("Sign in to see sessions"))
    return ec.user.userId
}
// The target of a session or credential service: the caller's own account, or another one when the caller holds the
// permission (the caller's own scope check, for an app that scopes identities, comes first).
function target(p, permission) {
    const me = signedInUser()
    const userId = text(p.userId) || me
    if (userId !== me && !ec.user.hasPermission(permission))
        throw new Error(permission + " is required for another user's account")
    return {userId, self: userId === me}
}
// A browser and system from a user agent, as Commons Account names a device; the agent itself is not returned.
function clientSummary(agent) {
    const value = String(agent || "")
    if (!value) return ec.l10n.localize("Unknown device")
    const browser = /Edg\//.test(value)
        ? "Edge"
        : /Firefox\//.test(value)
          ? "Firefox"
          : /Chrome\//.test(value)
            ? "Chrome"
            : /Safari\//.test(value)
              ? "Safari"
              : /moqui|MR Moqui/i.test(value)
                ? ec.l10n.localize("MR Moqui app")
                : "Browser"
    const system = /iPhone|iPad/.test(value)
        ? "iOS"
        : /Android/.test(value)
          ? "Android"
          : /Mac OS X/.test(value)
            ? "macOS"
            : /Windows/.test(value)
              ? "Windows"
              : /Linux/.test(value)
                ? "Linux"
                : ""
    return system ? browser + " on " + system : browser
}
const userNames = new Map()
function userName(userId) {
    if (!userNames.has(userId)) {
        const account = one(ACCOUNT, {userId})
        userNames.set(userId, {
            username: account?.username || "",
            userFullName: account?.userFullName || account?.username || userId
        })
    }
    return userNames.get(userId)
}

// Bounded delegation for an account-wide action on another user (review R1): a user in a privileged group the caller is not
// in, in a group only the holders of a permission the caller lacks assign (CapabilityBundle.delegablePermissionId), or
// holding through a current group a sealed permission the caller lacks, holds access the caller could not be given,
// so the caller may not change, sign out or take over that account (its sign-in fields, factors, locks, sessions,
// credentials, Login as). The refusal's reason, or null when the caller may act; an instance administrator holds every one.
// The one rule is the framework's (user::held_beyond), which the git sync and the ETL owner checks ask too.
function heldBeyond(userId) {
    return ec.user.heldBeyond(userId)
}

// The accounts whose username or name holds a text, ignoring case: the first 200 by username.
function accountsLike(term) {
    const factory = ec.entity.conditionFactory
    const like = "%" + term.replace(/[\\%_]/g, character => "\\" + character) + "%"
    const named = factory.makeCondition(
        ["username", "userFullName"].map(field => factory.makeCondition(field, "like", like).ignoreCase()),
        "or"
    )
    return Array.from(find(ACCOUNT).condition(named).selectField("userId").orderBy("username").limit(200).list()).map(
        row => row.userId
    )
}
// When a web session's user signed in (user/session.rs SIGNED_IN); nothing else of the session is read.
function signedInAt(session) {
    try {
        return ms(JSON.parse(session.attributes || "{}").moquiSignedInAt)
    } catch (error) {
        return null
    }
}
// Whose the named sessions are: {sessionKey, userId} for each visit, or session with a key in a visit's place, there is.
function sessionOwners(keys) {
    const visitIds = keys.filter(key => !key.startsWith(SESSION_KEY))
    const own = keys.filter(key => key.startsWith(SESSION_KEY))
    const found = visitIds.length ? Array.from(find(VISIT).condition("visitId", "in", visitIds).list()) : []
    const sessions = own.length ? Array.from(find(SESSION).condition("visitId", "in", own).list()) : []
    // two rows of one session, when a re-authentication just gave it a new id, are one key
    const owners = new Map([...found, ...sessions].map(row => [row.visitId, row.userId]))
    return Array.from(owners, ([sessionKey, userId]) => ({sessionKey, userId}))
}
// find#Sessions: the sessions of an account (its visits, the live ones those with a web session), newest first; for the
// caller's own account any signed-in user, for another or all accounts ADMIN_IDENTITY_VIEW (all accounts narrowed by text to
// those whose username or name holds it). A session is named by its visit (sessionKey), never by its cookie or token, and its
// client by a summary and address. Where the server keeps no visits a live session has a key of its own and says that its
// client is not recorded; one that ended is in no list.
function findSessions(p) {
    const me = signedInUser()
    const listed = Array.from(p.userIdList || [])
        .map(text)
        .filter(Boolean)
    const allUsers = !!p.allUsers
    let userIds
    if (allUsers || listed.length) {
        if (!ec.user.hasPermission(IDENTITY_VIEW)) throw new Error(IDENTITY_VIEW + " is required for other users' sessions")
        const term = text(p.text)
        userIds = allUsers ? (term ? accountsLike(term) : null) : listed
    } else userIds = [target(p, IDENTITY_VIEW).userId]
    const activeOnly = p.activeOnly == null ? false : p.activeOnly === true || p.activeOnly === "true" || p.activeOnly === "Y"
    const days = Math.max(1, Math.min(365, Number(p.sinceDays || 30)))
    const limit = Math.max(1, Math.min(500, Number(p.limit || 100)))
    const now = nowMs()
    const current = String(ec.user.sessionKey || "")
    // the live web sessions, by visit: the last time each was written stands for when it was last seen
    let sessions = find(SESSION).condition("visitId", "is-not-null", null)
    if (userIds) sessions = sessions.condition("userId", "in", userIds.length ? userIds : ["_NA_"])
    else sessions = sessions.condition("userId", "is-not-null", null)
    const live = new Map()
    const keyed = new Map()
    for (const row of Array.from(sessions.list())) {
        const seen = ms(row.lastUpdatedStamp) ?? 0
        if (row.visitId.startsWith(SESSION_KEY)) keyed.set(row.visitId, {userId: row.userId, signedIn: signedInAt(row)})
        if (!live.has(row.visitId) || live.get(row.visitId) < seen) live.set(row.visitId, seen)
    }
    // the caller's own session is live whatever its row says: web sessions are written in the background, so one just
    // signed in has no row yet (its own account page did not list it)
    if (current && !live.has(current)) live.set(current, now)
    if (current.startsWith(SESSION_KEY) && !keyed.has(current) && (!userIds || userIds.includes(me)))
        keyed.set(current, {userId: me, signedIn: now})
    let visits = find(VISIT)
    if (userIds) visits = visits.condition("userId", "in", userIds.length ? userIds : ["_NA_"])
    else visits = visits.condition("userId", "is-not-null", null)
    if (activeOnly) visits = visits.condition("visitId", "in", live.size ? Array.from(live.keys()) : ["_NA_"])
    else visits = visits.condition("fromDate", ">=", new Date(now - days * DAY).toISOString())
    const visitRows = Array.from(visits.orderBy("-fromDate").limit(limit).list()).map(visit => {
        const active = live.has(visit.visitId) && !visit.thruDate
        const names = userName(visit.userId)
        return {
            sessionKey: visit.visitId,
            userId: visit.userId,
            username: names.username,
            userFullName: names.userFullName,
            startedDate: ms(visit.fromDate),
            lastSeenDate: live.get(visit.visitId) ?? null,
            endedDate: ms(visit.thruDate),
            clientSummary: clientSummary(visit.initialUserAgent),
            clientAddress: visit.clientIpAddress || "",
            clientPlace: [visit.clientIpCity, visit.clientIpCountryGeoId].filter(Boolean).join(", "),
            state: active ? "active" : visit.thruDate ? "ended" : "expired",
            active,
            current: !!current && visit.visitId === current && visit.userId === me
        }
    })
    const keyedRows = Array.from(keyed, ([sessionKey, {userId, signedIn}]) => ({
        sessionKey,
        userId,
        username: userName(userId).username,
        userFullName: userName(userId).userFullName,
        startedDate: signedIn,
        lastSeenDate: live.get(sessionKey) ?? null,
        endedDate: null,
        clientSummary: ec.l10n.localize("Device not recorded"),
        clientAddress: "",
        clientPlace: "",
        state: "active",
        active: true,
        current: sessionKey === current && userId === me
    }))
    const rowsFound = keyedRows.length
        ? [...visitRows, ...keyedRows].sort((a, b) => (b.startedDate ?? 0) - (a.startedDate ?? 0)).slice(0, limit)
        : visitRows
    return {sessionList: rowsFound, activeCount: rowsFound.filter(row => row.active).length}
}

// revoke#Sessions: ends the named sessions (by sessionKey, a visit) on every server, the caller's own but the current one,
// or with ADMIN_IDENTITY_MANAGE another user's; with allOthers every other session of the account. Each visit is checked as
// the target's; the rest are refused, not ended.
function revokeSessions(p) {
    const me = signedInUser()
    const keys = Array.from(p.sessionKeyList || [])
        .map(text)
        .filter(Boolean)
    if (!keys.length && !p.allOthers) throw new Error(ec.l10n.localize("Name the sessions to end"))
    const byUser = new Map()
    let refusedCount = 0
    if (p.allOthers) {
        const {userId, self} = target(p, IDENTITY_MANAGE)
        const held = self ? null : heldBeyond(userId)
        if (held) throw new Error(held + ": its sessions are not yours to end")
        byUser.set(userId, null)
    } else {
        // a visit of another account than the one named, or another user's without the permission or of an account holding
        // access the caller lacks, is refused
        const held = new Map()
        for (const {sessionKey, userId: owner} of sessionOwners(keys)) {
            if (
                !owner ||
                (owner !== me && !ec.user.hasPermission(IDENTITY_MANAGE)) ||
                (text(p.userId) && owner !== text(p.userId))
            )
                continue
            if (owner !== me) {
                if (!held.has(owner)) held.set(owner, heldBeyond(owner))
                if (held.get(owner)) continue
            }
            if (!byUser.has(owner)) byUser.set(owner, [])
            byUser.get(owner).push(sessionKey)
        }
        refusedCount = keys.length - Array.from(byUser.values()).reduce((sum, list) => sum + list.length, 0)
    }
    // ending another account's sessions asks the administrator's sign-in in the last five minutes (require#RecentAuth: its
    // error and the X-Moqui-Reauth header, which a browser form answers by asking and sending again; a caller with
    // authorization disabled passes); the caller's own other sessions do not
    if (Array.from(byUser.keys()).some(userId => userId !== me)) {
        const recent = ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent
        if (!recent) return {sessionCount: 0, visitCount: 0, refusedCount: keys.length, reasonCode: "reauthRequired"}
    }
    let sessionCount = 0
    let visitCount = 0
    const ended = new Set()
    for (const [userId, visitIds] of byUser) {
        try {
            sessionCount += Number(UserSecurityChecks.endUserSessions(userId, visitIds))
            visitCount += visitIds ? visitIds.length : 0
            ended.add(userId)
        } catch (error) {
            // one account's failure is named; the others' sessions still end
            ec.logger.error("Sessions of " + userId + " not ended: " + error.message)
            refusedCount += visitIds ? visitIds.length : 1
        }
    }
    if (byUser.size)
        ec.logger.info("Sessions ended by " + me + " for " + Array.from(byUser.keys()).join(", ") + ": " + sessionCount)
    // another account's sessions ended by an administrator are evidence (impl-admin P17): who, whose, and how many were named;
    // none for an account whose sessions could not be ended
    for (const [userId, visitIds] of byUser)
        if (userId !== me && ended.has(userId))
            accessEvidence(userId, "sessions", visitIds ? visitIds.length + " sessions ended" : "Every session ended", null)
    return {sessionCount, visitCount, refusedCount}
}

// An administrative action on an account that changes no audit-logged field (sessions ended, credentials revoked) is a row
// of the audit log on the account, with who did it, the session it was done in and the reason given; never a credential.
function accessEvidence(userId, fieldName, summary, reason) {
    ec.resource
        .script("component://framework/service/org/moqui/admin/ConfigurationLib.js")
        .auditRow(ACCOUNT, fieldName, userId, null, null, summary, reason)
}

// get#AccountCredentials: an account's credentials, metadata only (never a secret, hash, verifier or factor option): the
// sign-in factors, access tokens, app and device keys (an MCP client's connection too), app passwords, SSH keys, phones and
// linked mesh radios,
// current ones (with includeEnded the ended too). The caller's own, or another's with ADMIN_IDENTITY_VIEW.
function accountCredentials(p) {
    const {userId} = target(p, IDENTITY_VIEW)
    const all = !!p.includeEnded
    const now = nowMs()
    const live = row => all || (ms(row.thruDate) ?? Infinity) > now
    const factorNames = new Map(
        rows("moqui.basic.Enumeration", {enumTypeId: "UserAuthcFactorType"}).map(row => [
            row.enumId,
            row.description || row.enumId
        ])
    )
    const factors = rows(FACTOR, {userId})
        .filter(row => live(row) && row.factorTypeEnumId !== "UafSingleUse")
        .map(row => ({
            factorId: row.factorId,
            kind: factorNames.get(row.factorTypeEnumId) || row.factorTypeEnumId || "",
            factorTypeEnumId: row.factorTypeEnumId || "",
            verified: row.needsValidation !== "Y",
            fromDate: ms(row.fromDate),
            thruDate: ms(row.thruDate)
        }))
    const singleUse = rows(FACTOR, {userId, factorTypeEnumId: "UafSingleUse"}).filter(
        row => (ms(row.thruDate) ?? Infinity) > now
    ).length
    const credentials = []
    // an MCP client's connection is its access token's row for as long as its grant lasts, past the token's own hour
    const grants = new Map(liveMcpGrants({userId}).filter(row => row.loginKey).map(row => [row.loginKey, row]))
    for (const row of rows(LOGIN_KEY, {userId}).filter(row => live(row) || grants.has(row.loginKey))) {
        const grant = grants.get(row.loginKey)
        grants.delete(row.loginKey)
        const kind = row.deviceName ? "deviceKey" : row.description ? "accessToken" : "loginKey"
        credentials.push({
            kind,
            credentialId: row.loginKey,
            description: row.deviceName || row.description || ec.l10n.localize("Sign-in key"),
            fromDate: ms(row.fromDate),
            lastUsedDate: ms(row.lastUsedDate),
            thruDate: ms(grant ? grant.refreshExpireDate : row.thruDate)
        })
    }
    // the grants whose last access token's row the upkeep deleted (clean#McpOAuth)
    for (const grant of grants.values())
        credentials.push({
            kind: "deviceKey",
            credentialId: grant.loginKey,
            description:
                (one("moqui.agent.AgentMcpOAuthClient", {mcpOAuthClientId: grant.mcpOAuthClientId})?.clientName || "An MCP client") +
                " (MCP)",
            fromDate: ms(grant.approvedDate),
            lastUsedDate: ms(grant.lastUsedDate),
            thruDate: ms(grant.refreshExpireDate)
        })
    for (const row of rows(APP_PASSWORD, {userId}).filter(row => all || !row.revokedDate))
        credentials.push({
            kind: "appPassword",
            credentialId: row.appPasswordId,
            description: row.name || "App password",
            fromDate: ms(row.createdDate),
            lastUsedDate: ms(row.lastUsedDate),
            thruDate: ms(row.revokedDate)
        })
    for (const row of rows(SSH_KEY, {userId}).filter(live))
        credentials.push({
            kind: "sshKey",
            credentialId: row.sshKeyId,
            description: row.description || "SSH key",
            fingerprint: row.fingerprint || "",
            fromDate: ms(row.fromDate),
            thruDate: ms(row.thruDate)
        })
    const devices = rows(SIP_DEVICE, {userId}).filter(row => all || row.statusId === "SdsActive")
    // when a phone last registered is on its state row (SipDeviceState), not the device's
    const seen = {}
    if (devices.length)
        for (const state of find("moqui.call.SipDeviceState", {}).condition("sipDeviceId", "in", devices.map(row => row.sipDeviceId))
            .selectField("sipDeviceId,lastSeenDate").list())
            seen[state.sipDeviceId] = state.lastSeenDate
    for (const row of devices)
        credentials.push({
            kind: "sipDevice",
            credentialId: row.sipDeviceId,
            description: row.name || "Phone",
            fromDate: ms(row.createdDate),
            lastUsedDate: ms(seen[row.sipDeviceId]),
            thruDate: ms(row.revokedDate)
        })
    for (const row of rows(MESH_ADDRESS, {userId}).filter(row => all || !row.thruDate))
        credentials.push({
            kind: "meshRadio",
            credentialId: row.chatAddressId,
            description: row.addressName || "Mesh radio",
            fingerprint: row.fingerprint || "",
            fromDate: ms(row.linkedDate),
            lastUsedDate: ms(row.lastHeardDate),
            thruDate: ms(row.thruDate)
        })
    return {factorList: factors, singleUseCodeCount: singleUse, credentialList: credentials}
}

/**
 * What a device key made or sends ends with the key, as the other revoke paths do (user/login.rs): its live location shares
 * (plans/archive/Location-Sharing.md §3.4) and the command key it made for a mesh radio. Each in a transaction of its own (the
 * services'), its errors logged and cleared so they never reach the credential's end.
 */
function endKeyUses(loginKey, userId) {
    const end = (what, name, parameters) => {
        ec.message.pushErrors()
        try {
            ec.service.sync().name(name).parameters(parameters).disableAuthz().call()
            if (ec.message.hasError()) ec.logger.warn(`${what} of an ended device key: ${ec.message.errorsString}`)
        } catch (err) {
            ec.logger.warn(`${what} of an ended device key not ended: ${err && err.message ? err.message : err}`)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
    end("The location shares", "org.moqui.maps.LocationServices.stop#DeviceShares", {userLoginKeyId: loginKey, ownerUserId: userId})
    end("The radio command key", "org.moqui.chat.MeshAdminServices.end#DeviceCommandKey", {userLoginKeyId: loginKey})
}

// The MCP OAuth grants (an MCP client's connection, crates/moqui-llm/src/mcp/oauth) that can still give an access token: not
// revoked, and before their end or, with their code not exchanged yet, the code's.
const liveMcpGrants = conditions =>
    rows(MCP_GRANT, conditions).filter(row => !row.revokedDate && (ms(row.refreshExpireDate ?? row.codeExpireDate) ?? 0) > nowMs())

// End the live MCP OAuth grants that conditions and isMeant hold, as revoke_grant (token.rs there) does: no refresh token of
// one makes an access token again. Their access tokens are login keys, ended after this as the others are, so one a refresh
// makes meanwhile is among them or is refused by its revoked grant. The grants ended; with onError one that cannot be written
// is given to it and the rest go on.
function endMcpGrants(conditions, isMeant = () => true, onError = null) {
    const ended = []
    for (const grant of liveMcpGrants(conditions).filter(isMeant)) {
        try {
            grant.set("revokedDate", ec.user.nowTimestamp)
            grant.set("refreshHash", null)
            grant.update()
            ended.push(grant)
        } catch (error) {
            if (!onError) throw error
            onError(grant, error)
        }
    }
    return ended
}

// The number of login key credentials ended: the keys, and the grants none of those keys was the access token of.
function endedKeyCount(endedKeys, endedGrants) {
    const keys = new Set(endedKeys)
    return keys.size + endedGrants.filter(grant => !keys.has(grant.loginKey)).length
}

// The account's login keys. Its devices' that are in date are held for the transaction first, in the order a renewal holds
// them (device_key_chain in user/login.rs): one under way is waited for, and the key it made is among them.
function heldLoginKeys(userId) {
    const held = new Set()
    for (let more = true; more; ) {
        const keys = Array.from(
            find(LOGIN_KEY, {userId, scope: "account"})
                .condition("thruDate", "greater-than", ec.user.nowTimestamp)
                .orderBy("fromDate")
                .forNoKeyUpdate(ec.transaction.transactionInPlace)
                .list()
        )
        more = keys.some(row => !held.has(row.loginKey))
        for (const row of keys) held.add(row.loginKey)
    }
    return rows(LOGIN_KEY, {userId})
}

// The stored hashes of the keys of the device whose key is loginKey, among keys (the account's rows): that key, those its
// renewals replaced and those that replaced it.
function keysOfDevice(keys, loginKey) {
    const line = new Set(loginKey ? [loginKey] : [])
    for (let size = 0; size !== line.size; ) {
        size = line.size
        for (const row of keys) {
            if (!row.description?.startsWith(renewedMark)) continue
            const pair = [row.loginKey, row.description.slice(renewedMark.length)]
            if (pair.some(key => line.has(key))) pair.forEach(key => line.add(key))
        }
    }
    return line
}

// The keys for one service made on the device whose key was loginKey that still sign in (UserLoginKey.madeByLoginKey), as
// rows of leftOfAccount: one may be for another machine, so ending the device ends none.
function leftOfDevice(userId, loginKey) {
    const keys = rows(LOGIN_KEY, {userId})
    const device = keysOfDevice(keys, loginKey)
    return keys
        .filter(row => row.madeByLoginKey && device.has(row.madeByLoginKey) && before("thruDate")(row))
        .map(row => ({kind: "scopedKey", id: row.loginKey, name: row.deviceName || row.scope, where: row.scope}))
}

// End the account's login keys, all or the one credentialId (its stored hash): with the MCP OAuth grant the one belongs to
// and every key of it, so its client cannot refresh, and with the other keys of its device, those its renewals replaced and
// those that replaced it. All but keptKey, when it is given.
function endLoginKeys(userId, credentialId, keptKey = null) {
    const given = credentialId ? one(LOGIN_KEY, {loginKey: credentialId}) : null
    const grants = endMcpGrants(
        {userId},
        grant =>
            !credentialId || grant.loginKey === credentialId || given?.description === mcpGrantMark + grant.mcpOAuthGrantId
    )
    const marks = new Set(grants.map(grant => mcpGrantMark + grant.mcpOAuthGrantId))
    // read again after the grants ended (endMcpGrants)
    const keys = heldLoginKeys(userId)
    const meant = keysOfDevice(keys, credentialId)
    const ended = []
    for (const row of keys) {
        if (credentialId && !meant.has(row.loginKey) && !marks.has(row.description || "")) continue
        if ((keptKey && row.loginKey === keptKey) || (ms(row.thruDate) ?? Infinity) <= nowMs()) continue
        row.set("thruDate", ec.user.nowTimestamp)
        row.update()
        ended.push(row.loginKey)
        endKeyUses(row.loginKey, userId)
    }
    return endedKeyCount(ended, grants)
}

// The kinds that are rows an account holds and one write ends, for one account and for them all: each entity with the field
// that names the account, the fields read (the key, and what is asked of a row: a secret is read by none of it), which rows
// are current and what ends them. A shared device is its display account's, whoever registered it.
const unset = field => row => !row[field]
const before = field => row => (ms(row[field]) ?? Infinity) > nowMs()
const revokedNow = () => ({revokedDate: ec.user.nowTimestamp})
const revokedByMe = () => ({revokedDate: ec.user.nowTimestamp, revokedByUserId: ec.user.userId})
const heldRows = {
    fastTokens: [
        ["moqui.xmpp.XmppFastToken", "userId", "fastTokenId,userId,expireDate", before("expireDate"),
            () => ({expireDate: ec.user.nowTimestamp})]
    ],
    deviceCredentials: [
        ["moqui.security.DeviceCredential", "displayUserId", "deviceCredentialId,displayUserId,revokedDate", unset("revokedDate"),
            revokedByMe]
    ],
    passDelegations: [
        ["moqui.security.public.DelegatedSession", "userId", "delegatedSessionId,userId,revokedDate", unset("revokedDate"), revokedNow]
    ],
    ingestKeys: [
        ["moqui.monitor.IngestKey", "userId", "ingestKeyId,userId,revoked", row => row.revoked !== "Y", () => ({revoked: "Y"})]
    ],
    shareLinks: [
        ["moqui.resource.ResourceShare", "createdByUserId", "resourceShareId,createdByUserId,linkTokenHash,revokedDate",
            row => !!row.linkTokenHash && !row.revokedDate, revokedNow],
        ["moqui.chat.ChatInviteLink", "createdByUserId", "chatInviteLinkId,createdByUserId,revokedDate", unset("revokedDate"),
            revokedByMe]
    ]
}

// End the rows of a kind of heldRows, of userId or of every account (null); onError gets a row's failure, and with none it is
// thrown. The number ended, or with countOnly how many it would end, writing nothing.
function endHeldRows(kind, userId, onError, countOnly = false) {
    let ended = 0
    for (const [entity, ownerField, fields, live, set] of heldRows[kind])
        ended += endRows(entity, userId ? {[ownerField]: userId} : {}, live, set(), onError, countOnly, fields)
    return ended
}

// Each row of entity under conditions that live() holds current gets the fields of set; one that cannot be written is given
// to onError and the rest go on, or with none thrown. The number ended; with countOnly nothing is written. fields are the ones
// read, the key among them, or null for the whole row.
function endRows(entity, conditions, live, set, onError, countOnly = false, fields = null) {
    let ended = 0
    const read = fields ? Array.from(find(entity, conditions).selectFields(fields).list()) : rows(entity, conditions)
    for (const row of read) {
        if (!live(row)) continue
        if (countOnly) {
            ended++
            continue
        }
        try {
            for (const [field, value] of Object.entries(set)) row.set(field, value)
            row.update()
            ended++
        } catch (error) {
            if (!onError) throw error
            onError(entity, error)
        }
    }
    return ended
}

// What the account set that goes on without it and that others may use, so revoke#AccountAccess ends none of it and names it
// for the administrator to decide: {kind, id, name, where}, never a secret: an outside address by its host alone, since its
// path or query may hold the receiver's key. At most 200 of a kind.
function leftOfAccount(userId) {
    const left = []
    const add = (kind, entity, conditions, isOpen, view) => {
        try {
            for (const row of rows(entity, conditions).filter(isOpen).slice(0, 200)) left.push(Object.assign({kind}, view(row)))
        } catch (error) {
            ec.logger.error("Access of " + userId + ": its " + kind + " were not read: " + error.message)
            left.push({kind, id: null, name: "Not read: see the log", where: ""})
        }
    }
    const enabled = row => row.disabled !== "Y"
    const host = url => WebUtilities.urlParts(String(url || ""))?.host
    const repository = row => one("moqui.resource.GitRepository", {repositoryId: row.repositoryId})?.name || row.repositoryId || ""
    const mirror = row => ({id: row.mirrorId, name: host(row.url) || row.mirrorId, where: repository(row)})
    add("gitMirror", "moqui.resource.GitRepositoryMirror", {createdByUserId: userId}, enabled, mirror)
    add("gitMirror", "moqui.resource.GitRepositoryMirror", {credentialUserId: userId}, row => enabled(row) && row.createdByUserId !== userId, mirror)
    add("gitWebhook", "moqui.resource.GitWebhook", {createdByUserId: userId}, enabled, row => ({
        id: row.webhookId,
        name: row.description || host(row.url) || row.webhookId,
        where: repository(row)
    }))
    add("chatBridge", "moqui.chat.ChatBridge", {ownerUserId: userId}, row => row.statusId !== "CbsDisabled", row => ({
        id: row.chatBridgeId,
        name: row.name || row.chatBridgeId,
        where: row.adapterName || row.typeEnumId || ""
    }))
    add("sharedDevice", "moqui.security.DeviceCredential", {registeredByUserId: userId},
        row => !row.revokedDate && row.displayUserId !== userId && (ms(row.expireDate) ?? Infinity) > nowMs(),
        row => ({id: row.deviceCredentialId, name: row.deviceName || row.deviceCredentialId, where: row.displayUserId || ""}))
    return left
}

// What was mailed or handed out for the account and lets its holder in later (of every account: GivenLinks.js): reset passwords,
// codes, verification links and the invitations of an application's own rule (UserServices end#IssuedAccess, which ends each on
// its own; one that failed is given to onError, or with none thrown). The number ended.
function endIssuedAccess(userId, onError) {
    const out = ec.service
        .sync()
        .name("org.moqui.impl.UserServices.end#IssuedAccess")
        .parameters({userId})
        .disableAuthz()
        .call()
    if (!out) throw new Error("What was issued for the account was not ended")
    for (const kind of Array.from(out.failedKinds || [])) {
        const error = new Error("see the log")
        if (!onError) throw error
        onError(kind, error)
    }
    return Object.values(out.endedCounts || {}).reduce((sum, count) => sum + Number(count), 0)
}

// End one credential of the account, or every one of its kind: the number that were current. With onError a row that one
// write ends and that cannot be written is given to it and the rest go on; any other error is thrown.
function endCredential(userId, kind, credentialId, onError = null) {
    const now = ec.user.nowTimestamp
    const endOwn = (entity, idField, live, set) =>
        endRows(entity, Object.assign({userId}, credentialId ? {[idField]: credentialId} : {}), live, set, onError)
    let ended = 0
    if (kind === "loginKeys" || kind === "accessToken" || kind === "deviceKey" || kind === "loginKey") {
        ended += endLoginKeys(userId, credentialId)
    } else if (kind === "appPasswords" || kind === "appPassword") {
        ended += endOwn(APP_PASSWORD, "appPasswordId", unset("revokedDate"), {revokedDate: now})
    } else if (kind === "sshKeys" || kind === "sshKey") {
        ended += endOwn(SSH_KEY, "sshKeyId", before("thruDate"), {thruDate: now})
    } else if (kind === "sipDevices" || kind === "sipDevice") {
        const out = ec.resource
            .script("component://framework/service/org/moqui/call/SipDevices.js")
            .execute("revokeUserDevices", {userId, sipDeviceId: credentialId || null})
        ended += Number(out.revokedCount || 0)
    } else if (kind === "meshRadios" || kind === "meshRadio") {
        const out = ec.resource
            .script("component://framework/service/org/moqui/chat/Mesh.js")
            .execute("revokeUserAddresses", {userId, chatAddressId: credentialId || null})
        ended += Number(out.revokedCount || 0)
    } else if (kind === "callLinks") {
        // with their guests, whose legs close (Calls.js)
        const out = ec.resource
            .script("component://framework/service/org/moqui/call/Calls.js")
            .execute("revokeUserLinks", {userId})
        ended += Number(out.revokedCount || 0)
    } else if (kind === "factorRecoveries") {
        ended += cancelFactorRecoveries(userId, onError)
    } else if (Object.hasOwn(heldRows, kind) && !credentialId) {
        ended += endHeldRows(kind, userId, onError)
    } else if (kind === "issuedAccess" && !credentialId) {
        ended += endIssuedAccess(userId, onError)
    } else if (kind === "agents") {
        // the triggers that run as the user (theirs, or their agent's run-as user) pause with their cron jobs
        const agentIds = new Set(rows("moqui.agent.AgentDefinition", {runAsUserId: userId}).map(row => row.agentId))
        for (const trigger of rows("moqui.agent.AgentTrigger")) {
            const runsAs = trigger.runAsUserId ? trigger.runAsUserId === userId : agentIds.has(trigger.agentId)
            if (!runsAs || trigger.paused === "Y") continue
            trigger.set("paused", "Y")
            trigger.update()
            const job = one("moqui.service.job.ServiceJob", {jobName: "agent_trigger_" + trigger.triggerId})
            if (job && job.paused !== "Y") {
                job.set("paused", "Y")
                job.update()
            }
            ended++
        }
        // the user's open runs are asked to cancel; the node running each reads it at its next renewal
        for (const run of Array.from(
            find("moqui.agent.AgentRun")
                .condition("statusId", "in", ["AgrSubmitted", "AgrWorking", "AgrInputRequired", "AgrAuthRequired"])
                .list()
        )) {
            if ((run.userId !== userId && run.runAsUserId !== userId) || run.cancelRequested === "Y") continue
            run.set("cancelRequested", "Y")
            run.update()
            ended++
        }
    } else throw new Error("Unknown credential kind " + kind)
    return ended
}

// revoke#AccountAccess: another user's access ended at once (impl-admin F3, F42): their sessions on every server, login keys,
// app passwords, SSH keys, phones and mesh radios, their other tokens, the links they made and what was mailed or handed out
// for the account (accessKinds), the agent triggers that run as them paused and their open agent runs asked to cancel; or one
// credential (credentialKind and credentialId). What they set that others may use is left and answered in leftList
// (leftOfAccount). The account itself is left as it is: disabling it is the lifecycle's (P6), and its owner signs in again unless the account is disabled. Needs ADMIN_IDENTITY_MANAGE (the caller scopes the
// target and asks for ADMIN_IDENTITY_GLOBAL where the identity is shared); the caller's own credentials are Commons
// Account's self-service. Each kind on its own, as endAccess has it: one that fails is named and the others still end.
function revokeAccountAccess(p) {
    const me = signedInUser()
    const userId = text(p.userId)
    if (!userId) throw new Error("userId is required")
    if (!ec.user.hasPermission(IDENTITY_MANAGE)) throw new Error(IDENTITY_MANAGE + " is required")
    if (userId === me) throw new Error(ec.l10n.localize("Your own sign-ins and credentials are ended in your account settings"))
    const account = one(ACCOUNT, {userId})
    if (!account) throw new Error("User " + userId + " is not available")
    const held = heldBeyond(userId)
    if (held) throw new Error(held + ": revoking its access is refused")
    const reason = text(p.reason).slice(0, 255)
    const single = text(p.credentialKind)
    const kinds = single
        ? [single]
        : Array.from(p.kindList || accessKinds)
              .map(text)
              .filter(kind => accessKinds.includes(kind))
    // ending another account's sessions, keys, tokens, app passwords or phones asks the administrator's sign-in in the last
    // five minutes (require#RecentAuth: its error and the X-Moqui-Reauth header, which a browser form answers by asking and
    // sending again; a job or a caller with authorization disabled passes), as revoke#Sessions
    if (kinds.length) {
        const recent = ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent
        if (!recent) return {revokedCounts: {}, failedKinds: [], leftList: [], reasonCode: "reauthRequired"}
    }
    const {counts, failed} = endAccess(userId, kinds, single ? text(p.credentialId) || null : null, !single)
    const leftList = !single ? leftOfAccount(userId) : p.credentialId ? leftOfDevice(userId, text(p.credentialId)) : []
    // logged first, so what was ended leaves a trace when the audit row cannot be written
    ec.logger.warn(
        "Account access of " +
            account.username +
            " revoked by " +
            ec.user.username +
            " (" +
            JSON.stringify(counts) +
            ")" +
            (failed.length ? ", not revoked: " + failed.join(", ") : "") +
            (leftList.length ? ", left: " + JSON.stringify(leftList.map(row => row.kind + " " + (row.kind === "scopedKey" ? row.name : row.id))) : "") +
            (reason ? ": " + reason : "")
    )
    // the evidence of it (impl-admin P17): the kinds and how many of each, never a credential
    onItsOwn("Access of " + userId + ": the audit row was not written", () =>
        accessEvidence(userId, "access", accessSummary(counts, failed), reason || null)
    )
    return {revokedCounts: counts, failedKinds: failed, leftList}
}

// body in a transaction of its own when none is in place (the revoke services begin none), so a failed write rolls back
// that body alone and throws; inside a caller's transaction it runs in that one, and the caller owns the outcome.
const onItsOwn = (message, body, seconds = null) =>
    ec.transaction.transactionInPlace ? body() : ec.transaction.runUseOrBegin(seconds, message, body)

// One kind of access ended by body, on its own (onItsOwn), with the messages held before set aside: an error that a called
// service leaves fails this kind, and neither the kinds after it nor the audit row.
function endKind(message, body, seconds = null) {
    ec.message.pushErrors()
    try {
        return onItsOwn(message, () => {
            const ended = body()
            if (ec.message.hasError()) throw new Error(ec.message.errorsString)
            return ended
        }, seconds)
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

// What was ended, for the audit row: the kinds with how many of each, and those that failed.
const accessSummary = (counts, failed) =>
    (
        Object.entries(counts)
            .map(([kind, count]) => kind + ": " + count)
            .join(", ") + (failed.length ? "; not revoked: " + failed.join(", ") : "")
    ).slice(0, 255) || "Nothing to revoke"

// The access of an account that is closed already (disabled for good, or past its end date), ended by a job with no signed-in
// user: what an application scheduled with the end date (Mantle's access end of a separation, party/Lifecycle.js). An open
// account is refused: revoke#AccountAccess asks who may end its access. kindList narrows the kinds, as there. For scripts on
// the server only, no service calls it.
function endClosedAccess(userId, reason, kindList) {
    const account = one(ACCOUNT, {userId})
    const disabled = account?.disabled === "Y" && !account.disabledDateTime
    const ended = (ms(account?.terminateDate) ?? Infinity) <= nowMs()
    if (!disabled && !ended) throw new Error("The account is open: its access is ended by an administrator")
    const {counts, failed} = endAccess(userId, accessKinds.filter(kind => !kindList || kindList.includes(kind)), null, true)
    const summary = accessSummary(counts, failed)
    ec.logger.warn("Access of the closed account " + account.username + " ended (" + summary + ")" + (text(reason) ? ": " + text(reason) : ""))
    onItsOwn("Access of " + userId + ": the audit row was not written", () =>
        accessEvidence(userId, "access", summary, text(reason).slice(0, 255) || null)
    )
    return {revokedCounts: counts, failedKinds: failed}
}

// Each kind of an account's access ended on its own (endKind): for a caller with no transaction in place each in one of its
// own, so what was ended stays ended and counts holds what was committed; one that fails, or a row of it, is logged and the
// kind named in failed:
// sessions on every server, and with markLoggedOut the account's hasLoggedOut set, so a session another server holds that
// no row names yet signs out at its next request (the session refresh), and accessEndedDate, which ends the SSH
// connections signed in by its password (user/standing.rs); the others by endCredential, all of the kind or
// the one credentialId. Who may do it is the caller's to check.
function endAccess(userId, kinds, credentialId, markLoggedOut) {
    const counts = {}
    const failed = []
    for (const kind of kinds) {
        const rowFailed = (entity, error) => {
            ec.logger.error("Access of " + userId + ": a row of " + entity + " (" + kind + ") not revoked: " + error.message)
            if (!failed.includes(kind)) failed.push(kind)
        }
        const end = () => {
            if (kind === "sessions") {
                const ended = Number(UserSecurityChecks.endUserSessions(userId, null))
                // the browsers of those sessions get no more pushes of the account's rooms (SEC-COM-92)
                ec.service.sync().name("org.moqui.ui.NotificationServices.forget#UserWebPush").parameter("userId", userId)
                    .disableAuthz().call()
                if (markLoggedOut) {
                    const value = ec.entity.makeValue(ACCOUNT)
                    value.setFields({userId, hasLoggedOut: "Y", accessEndedDate: ec.user.nowTimestamp}, true, null, null)
                    value.update()
                }
                return ended
            }
            return endCredential(userId, kind, credentialId, rowFailed)
        }
        try {
            counts[kind] = endKind("Access of " + userId + ": " + kind + " not revoked", end)
        } catch (error) {
            ec.logger.error("Access of " + userId + ": " + kind + " not revoked: " + error.message)
            if (!failed.includes(kind)) failed.push(kind)
        }
    }
    return {counts, failed}
}

// The kinds the account's own "sign out everywhere and end my keys and app passwords" ends.
const ownAccessKinds = ["sessions", "loginKeys", "appPasswords", "meshRadios"]

// What a password change ends with it when asked to, or always after a reset password or by an administrator
// (UserServices update#Password): the account's login keys (device keys, access tokens and MCP clients' grants), app
// passwords and mesh radios, as ownAccessKinds; SSH keys and phones are left. The device key the change itself is made with stays: it is
// that app's session. In the caller's transaction, and an error is the caller's, so a change that promised this ends
// nothing by halves. The number ended.
function endKeysOnPasswordChange(userId, reason) {
    const keptKey = ec.user.loginKeyKind === "device" && ec.user.userId === userId ? ec.user.loginKeyId : null
    const loginKeys = endLoginKeys(userId, null, keptKey)
    const appPasswords = endCredential(userId, "appPasswords", null)
    const meshRadios = endCredential(userId, "meshRadios", null)
    const ended = loginKeys + appPasswords + meshRadios
    if (ended)
        accessEvidence(userId, "access", `loginKeys: ${loginKeys}, appPasswords: ${appPasswords}, meshRadios: ${meshRadios}`, reason)
    return ended
}

// revoke#OwnAccess: the caller's own account, signed out everywhere (every session on every server, this one at its next
// request through hasLoggedOut) with its login keys (access tokens, device and sign-in keys), app passwords and mesh radios
// ended (SEC-WEB-06). Self-service, so no permission, but the sign-in in the last five minutes (require#RecentAuth); the
// revocation path of revoke#AccountAccess, with its evidence.
function revokeOwnAccess(p) {
    const userId = signedInUser()
    const recent = ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent
    if (!recent) return {revokedCounts: {}, failedKinds: [], reasonCode: "reauthRequired"}
    const {counts, failed} = endAccess(userId, ownAccessKinds, null, true)
    const summary = accessSummary(counts, failed)
    ec.logger.warn("Account access of " + ec.user.username + " ended by its own sign out everywhere (" + summary + ")")
    onItsOwn("Access of " + userId + ": the audit row was not written", () =>
        accessEvidence(userId, "access", summary, "Signed out everywhere by the account itself")
    )
    return {revokedCounts: counts, failedKinds: failed}
}

// The open recoveries of a lost second factor cancelled, of one account or (userId null) of all: whoever knows the password
// may have asked for one, or talked an administrator into it.
const cancelFactorRecoveries = (userId, onError) =>
    ec.resource
        .script("component://framework/service/org/moqui/impl/FactorRecovery.js")
        .execute("cancelWithAccess", {userId, onError}).cancelledCount

// ===== revoke#AllAccess (plans/archive/Sealed-Secrets.md §3.12, S15) =====
// Containment in an incident: every credential of every account ended at once, and the jobs and agent triggers paused.
// The kinds: sessions (every server; each account's hasLoggedOut set; the caller's own other visits too, the session
// that asks kept so its operator can go on; with the pushes of the browsers whose sessions end, and the SSH connections
// signed in by a password), loginKeys (access tokens, device and sign-in keys, MCP clients' grants), appPasswords (XMPP's
// sign-in too), sshKeys, sipDevices, meshRadios (the radios linked to accounts, with their command keys and the link codes
// not used yet), fastTokens (XMPP FAST), deviceCredentials (shared devices), passDelegations (PASS's delegated sessions),
// ciTokens (CI runner, runner pool registration and job tokens), ingestKeys (Monitor), shareLinks
// (file share links and chat invite links), callLinks (call links and guests), factorRecoveries (the open recoveries of a
// lost second factor cancelled, whoever began them), agents (every trigger paused with its
// job, open runs asked to cancel) and jobs (every service job paused; their names are answered, to resume after).
// And what was given to someone and is no account's key (GivenLinks.js, and each component's own by a rule on
// end#ComponentLinks): issuedAccess (what was mailed or handed out and lets its holder in later: reset passwords, codes,
// verification links, invitations; of one account end#IssuedAccess ends it), portalLinks (links to one record of an
// application), otherLinks (guest location links, file addresses over XMPP, an application's published calendars and the like)
// and mcpTokens (turn tokens of outside chat members, addresses for a task's updates).
const givenKinds = ["issuedAccess", "portalLinks", "otherLinks", "mcpTokens"]
const allAccessKinds = [
    "sessions",
    "loginKeys",
    "appPasswords",
    "sshKeys",
    "sipDevices",
    "meshRadios",
    "fastTokens",
    "deviceCredentials",
    "passDelegations",
    "ciTokens",
    "ingestKeys",
    "shareLinks",
    "callLinks",
    "factorRecoveries",
    ...givenKinds,
    "agents",
    "jobs"
]
// The seconds one kind may take: a large database has many rows of one.
const ALL_ACCESS_SECONDS = 1800

// Every browser's push subscription but the asking session's, also of an account no session row names. A native app's
// registration ends with its device key.
function endBrowserPushes(me, notEnded) {
    const devices = find(WEB_PUSH, {}).selectFields("webPushSubscriptionId,userId,visitId,pushProviderEnumId").list()
    for (const row of Array.from(devices)) {
        if ((row.pushProviderEnumId || "PushWeb") !== "PushWeb") continue
        if (me && row.userId === me && row.visitId && row.visitId === ec.user.sessionKey) continue
        try {
            row.delete()
        } catch (error) {
            notEnded("a browser's pushes to " + row.userId + " were not ended", error)
        }
    }
}

// One kind for every account but the session that asks (me, null for the operator's command, which has none): the number
// ended, or with countOnly how many it would end, writing nothing. What could not be ended is given to notEnded(what, error)
// and the rest go on.
function endEverywhere(kind, me, pausedJobNames, notEnded, countOnly) {
    const now = ec.user.nowTimestamp
    const logged = (entity, error) => notEnded("a row of " + entity + " was not ended", error)
    const endAll = (entity, live, set) => endRows(entity, {}, live, set, logged, countOnly)
    if (Object.hasOwn(heldRows, kind)) return endHeldRows(kind, null, logged, countOnly)
    if (kind === "sessions") {
        if (countOnly)
            return Array.from(find(SESSION, {}).selectFields("sessionId,userId,visitId").list())
                .filter(row => row.userId && !(me && row.userId === me && row.visitId === ec.user.sessionKey)).length
        let ended = 0
        const users = new Set(rows(SESSION, {}).map(row => row.userId).filter(Boolean))
        for (const userId of users) {
            if (userId === me) continue
            try {
                ended += Number(UserSecurityChecks.endUserSessions(userId, null))
            } catch (error) {
                notEnded("the sessions of " + userId + " were not ended", error)
            }
        }
        // the caller's own other visits; the one asking is kept
        const others = me ? rows(VISIT, {userId: me}).filter(row => !row.thruDate && row.visitId !== ec.user.visitId) : []
        const keyed = me ? rows(SESSION, {userId: me}).filter(row => row.visitId?.startsWith(SESSION_KEY) && row.visitId !== ec.user.sessionKey) : []
        const otherKeys = Array.from(new Set([...others, ...keyed].map(row => row.visitId)))
        if (otherKeys.length) ended += Number(UserSecurityChecks.endUserSessions(me, otherKeys))
        // the caller too is signed out of an SSH connection by password, as one by key is (sshKeys)
        endAll(ACCOUNT, row => row.userId !== me, {hasLoggedOut: "Y", accessEndedDate: now})
        if (me) find(ACCOUNT, {userId: me}).updateAll({accessEndedDate: now})
        endBrowserPushes(me, notEnded)
        return ended
    }
    if (kind === "loginKeys") {
        if (countOnly) return endedKeyCount(rows(LOGIN_KEY, {}).filter(before("thruDate")).map(row => row.loginKey), liveMcpGrants({}))
        const grants = endMcpGrants({}, () => true, (grant, error) =>
            notEnded("an MCP OAuth grant of " + grant.userId + " was not revoked", error)
        )
        const ended = []
        // read again until none is new: a renewal under way as its device's key was ended made one more. The devices' keys
        // first, the oldest of them first, as a renewal takes them (heldLoginKeys)
        const tried = new Set()
        const devices = row => ((row.scope || "account") === "account" ? 0 : 1)
        const left = () =>
            rows(LOGIN_KEY, {})
                .filter(row => before("thruDate")(row) && !tried.has(row.loginKey))
                .sort((a, b) => devices(a) - devices(b) || (ms(a.fromDate) ?? 0) - (ms(b.fromDate) ?? 0))
        for (let keys = left(); keys.length; keys = left())
            for (const row of keys) {
                tried.add(row.loginKey)
                try {
                    row.set("thruDate", now)
                    row.update()
                    endKeyUses(row.loginKey, row.userId)
                    ended.push(row.loginKey)
                } catch (error) {
                    notEnded("a login key of " + row.userId + " was not ended", error)
                }
            }
        return endedKeyCount(ended, grants)
    }
    if (kind === "appPasswords") return endAll(APP_PASSWORD, unset("revokedDate"), {revokedDate: now})
    if (kind === "sshKeys") return endAll(SSH_KEY, before("thruDate"), {thruDate: now})
    if (kind === "sipDevices") {
        let ended = 0
        const phones = rows(SIP_DEVICE, {}).filter(unset("revokedDate"))
        if (countOnly) return phones.length
        const users = new Set(phones.map(row => row.userId).filter(Boolean))
        for (const userId of users) {
            try {
                const out = ec.resource
                    .script("component://framework/service/org/moqui/call/SipDevices.js")
                    .execute("revokeUserDevices", {userId, sipDeviceId: null})
                ended += Number(out.revokedCount || 0)
            } catch (error) {
                notEnded("the phones of " + userId + " were not revoked", error)
            }
        }
        return ended
    }
    if (kind === "meshRadios") {
        // not the whole rows, which have the apps' command keys
        const radios = Array.from(find(MESH_ADDRESS, {thruDate: null}).selectFields("chatAddressId,userId").list())
        if (countOnly) return radios.filter(row => row.userId).length
        let ended = 0
        const mesh = ec.resource.script("component://framework/service/org/moqui/chat/Mesh.js")
        const users = new Set(
            radios
                .concat(rows("moqui.chat.ChatAddressLinkCode", {usedDate: null}).filter(before("expireDate")))
                .map(row => row.userId)
                .filter(Boolean)
        )
        for (const userId of users) {
            try {
                ended += Number(mesh.execute("revokeUserAddresses", {userId}).revokedCount || 0)
            } catch (error) {
                notEnded("the mesh radios of " + userId + " were not unlinked", error)
            }
        }
        return ended
    }
    if (kind === "ciTokens")
        return (
            endAll("moqui.resource.GitRunner", row => !!row.tokenHash && before("tokenExpireDate")(row), {tokenExpireDate: now}) +
            endAll(
                "moqui.resource.GitRunnerPool",
                row => !!row.registrationTokenHash && before("registrationTokenExpireDate")(row),
                {registrationTokenExpireDate: now}
            ) +
            endAll("moqui.resource.GitJobRun", row => !!row.tokenHash && before("tokenExpireDate")(row), {tokenExpireDate: now}) +
            endAll(
                "moqui.resource.GitDeployment",
                row => !!row.fetchTokenHash && before("fetchTokenExpireDate")(row),
                {fetchTokenExpireDate: now}
            )
        )
    if (kind === "factorRecoveries") {
        const open = ["FrecRequested", "FrecReady"]
        if (countOnly) return find("moqui.security.FactorRecovery", {}).condition("statusId", "in", open).count()
        return cancelFactorRecoveries(null, logged)
    }
    if (kind === "callLinks")
        return (
            endAll("moqui.call.CallLink", unset("revokedDate"), {revokedDate: now}) +
            endAll("moqui.call.CallGuest", unset("revokedDate"), {revokedDate: now})
        )
    if (kind === "agents") {
        let ended = endAll("moqui.agent.AgentTrigger", row => row.paused !== "Y", {paused: "Y"})
        ended += endAll(
            "moqui.agent.AgentRun",
            row =>
                ["AgrSubmitted", "AgrWorking", "AgrInputRequired", "AgrAuthRequired"].includes(row.statusId) &&
                row.cancelRequested !== "Y",
            {cancelRequested: "Y"}
        )
        return ended
    }
    if (kind === "jobs") {
        let ended = 0
        for (const job of rows("moqui.service.job.ServiceJob", {}).filter(row => row.paused !== "Y")) {
            if (countOnly) {
                ended++
                continue
            }
            try {
                job.set("paused", "Y")
                job.update()
                pausedJobNames.push(job.jobName)
                ended++
            } catch (error) {
                notEnded("job " + job.jobName + " was not paused", error)
            }
        }
        return ended
    }
    throw new Error("Unknown access kind " + kind)
}

// What the components gave out of a kind, by their rules on end#ComponentLinks, on its own as a kind is.
function endOfComponents(kind, notEnded, countOnly) {
    const out = ec.service.sync().name("org.moqui.admin.IdentityServices.end#ComponentLinks").parameters({kind, countOnly})
        .disableAuthz().call() || {}
    if (Number(out.failedCount || 0)) notEnded(out.failedCount + " links of a component were not ended", new Error("see the log"))
    return Number(out.endedCount || 0)
}

// Each of the kinds for every account, on its own and in a transaction of its own, so the counts are what committed: one that
// fails, or a part of it, is logged and named in failed, and the others still end. With countOnly nothing is written, the
// audit row neither. by says who asked, for the log; accountId is the account of the audit row.
function endAllAccess({me, kinds, countOnly, reason, by, accountId}) {
    const counts = {}
    const failed = []
    const pausedJobNames = []
    const given = ec.resource.script("component://framework/service/org/moqui/admin/GivenLinks.js")
    for (const kind of kinds) {
        const notEnded = (what, error) => {
            ec.logger.error("revoke#AllAccess: " + what + " (" + kind + "): " + error.message)
            if (!failed.includes(kind)) failed.push(kind)
        }
        const end = body => {
            try {
                counts[kind] = (counts[kind] || 0) + endKind("revoke#AllAccess: " + kind + " not revoked", body, ALL_ACCESS_SECONDS)
                return true
            } catch (error) {
                notEnded("not revoked", error)
                return false
            }
        }
        if (givenKinds.includes(kind)) {
            end(() => {
                const own = given.endOwn(kind, countOnly)
                if (own.failedCount) notEnded(own.failedCount + " rows were not ended", new Error("see the log"))
                return own.endedCount
            })
            end(() => endOfComponents(kind, notEnded, countOnly))
        } else {
            const paused = []
            if (end(() => endEverywhere(kind, me, paused, notEnded, countOnly))) pausedJobNames.push(...paused)
        }
    }
    const summary = accessSummary(counts, failed)
    if (countOnly) {
        ec.logger.info("revoke#AllAccess counted by " + by + ", nothing ended: " + summary)
        return {revokedCounts: counts, failedKinds: failed, pausedJobNames}
    }
    UserSecurityChecks.noteSecurityEvent("revoke_all_access", summary)
    ec.logger.warn("revoke#AllAccess by " + by + ": " + summary)
    onItsOwn("revoke#AllAccess: the audit row was not written", () => accessEvidence(accountId, "allAccess", summary, reason))
    return {revokedCounts: counts, failedKinds: failed, pausedJobNames}
}

// revoke#AllAccess: needs ADMIN_IDENTITY_MANAGE and the sealed ADMIN_IDENTITY_GLOBAL, and the caller's sign-in in the
// last five minutes (require#RecentAuth), to count too. One audit row (the counts, never a credential), and a security
// event for the alert outside the server.
function revokeAllAccess(p) {
    const me = signedInUser()
    for (const permission of [IDENTITY_MANAGE, "ADMIN_IDENTITY_GLOBAL"])
        if (!ec.user.hasPermission(permission)) throw new Error(permission + " is required")
    const recent = ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent
    if (!recent) return {revokedCounts: {}, failedKinds: [], pausedJobNames: [], reasonCode: "reauthRequired"}
    const kinds = Array.from(p.kindList || allAccessKinds)
        .map(text)
        .filter(kind => allAccessKinds.includes(kind))
    return endAllAccess({
        me,
        kinds,
        countOnly: p.countOnly === true,
        reason: text(p.reason).slice(0, 255) || "Every credential ended (revoke#AllAccess)",
        by: ec.user.username,
        accountId: me
    })
}

// What `moqui operator end-links` runs (crates/moqui-host/src/operator/end_links.rs): the operator socket's access, or that of
// the runtime's own files, is the authorization, so it is for a run with no signed-in user and no service calls it.
function endAccessByOperator(p) {
    if (ec.user.userId) throw new Error("Only the operator's command ends access this way: use revoke#AllAccess")
    const reason = text(p.reason)
    if (!reason) throw new Error("Give the reason")
    const kinds = Array.from(p.kindList || []).map(text)
    const unknown = kinds.filter(kind => !allAccessKinds.includes(kind))
    if (unknown.length || !kinds.length) throw new Error(unknown.length ? "Unknown kinds: " + unknown.join(", ") : "Name the kinds to end")
    const by = "moqui operator (uid " + text(p.uid) + ")"
    return endAllAccess({
        me: null,
        kinds: allAccessKinds.filter(kind => kinds.includes(kind)),
        countOnly: p.countOnly === true,
        reason: (by + ": " + reason).slice(0, 255),
        by,
        accountId: "_NA_"
    })
}

// check#AdministrationPath: for a caller who reads access or identities; the answer is a reason, never an error.
function checkPath(p) {
    if (!ec.user.userId) throw new Error(ec.l10n.localize("Sign in to check the administration path"))
    if (!["ADMIN_ACCESS_VIEW", "ADMIN_IDENTITY_VIEW"].some(permission => ec.user.hasPermission(permission)))
        throw new Error("ADMIN_ACCESS_VIEW or ADMIN_IDENTITY_VIEW is required")
    const proposed = p.proposed && typeof p.proposed === "object" ? p.proposed : {}
    return administrationPath({
        memberships: Array.from(proposed.memberships || []).map(map),
        groups: Object.assign({}, proposed.groups || {}),
        accounts: Object.assign({}, proposed.accounts || {}),
        endedFactorIds: Array.from(proposed.endedFactorIds || []),
        disabledFlowIds: Array.from(proposed.disabledFlowIds || [])
    })
}

const operations = {
    checkPath,
    findSessions,
    revokeSessions,
    accountCredentials,
    revokeAccountAccess,
    revokeOwnAccess,
    revokeAllAccess,
    endAccessByOperator
}
;({
    administrationPath,
    validIpAllowed,
    ipAllowedRefusal,
    grantWindow,
    heldBeyond,
    clientSummary,
    sessionOwners,
    endKeysOnPasswordChange,
    endClosedAccess,
    execute: (op, parameters) => {
        if (!Object.hasOwn(operations, op)) throw new Error("Unknown identity operation " + op)
        return operations[op](parameters)
    }
})
