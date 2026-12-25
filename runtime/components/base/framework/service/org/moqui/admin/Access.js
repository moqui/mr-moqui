// Native group, membership and grant governance, org.moqui.admin.AccessServices (mr-boss plan/design-admin.md §5 Groups and
// GroupDetail, §17.2; impl-admin P3). The framework evaluator stays authoritative: these services only write the native rows
// (UserGroup, UserGroupMember, UserGroupPermission, ArtifactAuthz with its filters, UserGroupPreference), each through the entity
// facade with authorization on, so the sealed-permission and privileged-group EECAs (Security.eecas.xml) decide every row as they
// do for Tools, imports and direct entity calls, and each write moves the authorization caches here and on every live cluster
// member (the entity-changed notice and the cluster invalidation).
//
// Bounded delegation (design §1.1): reading needs ADMIN_ACCESS_VIEW and every change ADMIN_ACCESS_MANAGE (sealed, so only a
// holder grants it), checked with ec.user.hasPermission, never a group name. A membership is given only in a registered bundle
// (moqui.security.CapabilityBundle) or a custom group an access administrator created (a registered purpose); a grant only from
// a registered bundle's permissions and artifact bindings; a bundle naming a delegable permission needs it too, and a privileged
// group's bundle membership of that group (so its powers are not copied to another group). A sealed permission is granted or
// ended only by a holder, a membership in a group that grants one given only by a holder (so no sealed grant is smuggled
// through a group; the framework's UserGroupMemberSealed EECA refuses it too), and a privileged group changed only by a member,
// refused here with the reason before the EECA would refuse the write. Every change names the revision it read (a row's or group's lastUpdatedStamp; for
// grants the group's grant revision from preview#Grants) and is refused naming the current one when stale; every membership,
// group-flag and grant change keeps the administration path (IdentityServices.check#AdministrationPath). A refusal is answered
// as a reason (applied false, reasonCode, reason), never written; a malformed request is an error. The audit log keeps before
// and after: the entities' audit-logged fields (UserGroupMember's and UserGroupPermission's dates, ArtifactAuthz's type,
// UserGroup's factor and IP flags, UserGroupPreference's value) with the reason given, and an explicit row for a removed
// artifact binding and for a row rule bound to one.
//
// Row rules (P9, design §5 RowRules): a grant request may also bind a registered filter set to a group's registered artifact
// binding (the SupportedScopeBinding): only a set a registered bundle the actor may assign names for that artifact group, only
// on a binding of the registered type the group already has that carries no filter set of its own, and only added. Removing a
// filter set, an apply condition and a filter's expression stay Tools'. The matrix, the scope rules and the review are
// AccessCapabilities.js, over this module's lib.
const identity = ec.resource.script("component://framework/service/org/moqui/admin/Identity.js")
const {validIpAllowed} = identity
const GROUP = "moqui.security.UserGroup"
const MEMBER = "moqui.security.UserGroupMember"
const GRANT = "moqui.security.UserGroupPermission"
const AUTHZ = "moqui.security.ArtifactAuthz"
const AUTHZ_FILTER = "moqui.security.ArtifactAuthzFilter"
const PREFERENCE = "moqui.security.UserGroupPreference"
const BUNDLE = "moqui.security.CapabilityBundle"
const BUNDLE_PERMISSION = "moqui.security.CapabilityBundlePermission"
const BUNDLE_ARTIFACT = "moqui.security.CapabilityBundleArtifact"
const BUNDLE_ARTIFACT_FILTER = "moqui.security.CapabilityBundleArtifactFilter"
const VIEW = "ADMIN_ACCESS_VIEW"
const MANAGE = "ADMIN_ACCESS_MANAGE"
// a group a custom group may not be named: the framework's own and the automatic group
const reservedGroups = ["ALL_USERS", "ADMIN", "ADMIN_ADV"]

const {find, one, rows, map, text, refusal: refused} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const ms = value =>
    value == null || value === ""
        ? null
        : value instanceof Date
          ? value.getTime()
          : /^-?\d+$/.test(String(value))
            ? Number(value)
            : Date.parse(String(value))
const iso = value => (value == null ? null : new Date(value).toISOString())
const nowMs = () => ms(ec.user.nowTimestamp)
const open = (row, at = nowMs()) => (ms(row.fromDate) ?? -Infinity) <= at && (ms(row.thruDate) ?? Infinity) > at
const current = (row, at = nowMs()) => (ms(row.thruDate) ?? Infinity) > at
const stamp = row => String(ms(row?.lastUpdatedStamp) ?? "")

// ===== permission, refusal and reason =====
function signedIn() {
    if (!ec.user.userId) throw new Error(ec.l10n.localize("Sign in to administer access"))
}
function requireView() {
    signedIn()
    if (!ec.user.hasPermission(VIEW) && !ec.user.hasPermission(MANAGE)) throw new Error(VIEW + " is required")
}
function requireManage() {
    signedIn()
    if (!ec.user.hasPermission(MANAGE)) throw new Error(MANAGE + " is required")
}
function reasonText(p) {
    const reason = text(p.reason)
    if (reason.length > 255) throw new Error(ec.l10n.localize("Give a reason of at most 255 characters"))
    return reason || null
}
// The reason the audit log records beside each audit-logged field the change writes ({field}_changeReason, as Java).
function auditReason(reason, fields) {
    if (!reason) return
    ec.context.putAll(Object.fromEntries(fields.map(field => [field + "_changeReason", reason])))
}

// ===== the effective seals and the registry =====
const grantGuard = ec.resource.script("component://framework/service/org/moqui/admin/GrantGuard.js")
const privilegedIds = () => new Set(Array.from(UserSecurityChecks.privilegedGroups()))
const sealedIds = () => new Set(Array.from(UserSecurityChecks.sealedPermissions()))
// The registered bundles in use: enabled rows whose group exists; a row naming a missing group is logged by name and left out.
function bundles() {
    const groupIds = new Set(Array.from(find(GROUP).selectField("userGroupId").list(), row => row.userGroupId))
    const found = new Map()
    for (const row of rows(BUNDLE)) {
        if (row.disabled === "Y") continue
        if (!groupIds.has(row.userGroupId)) {
            ec.logger.error("Capability bundle " + row.userGroupId + " names a group that does not exist; left out")
            continue
        }
        found.set(row.userGroupId, map(row))
    }
    return found
}
// A bundle the actor may assign or grant from: one naming a delegable permission only by its holders, and a privileged
// group's bundle only by a member of it, so a privileged group's permissions and bindings are not granted to another group by
// a non-member (a custom group given BOSS_ADMIN_BACKUP's permissions would be BOSS_ADMIN_BACKUP without its membership rule).
const eligible = (bundle, privileged) =>
    (!bundle.delegablePermissionId || ec.user.hasPermission(bundle.delegablePermissionId)) &&
    (!privileged.has(bundle.userGroupId) || ec.user.isInGroup(bundle.userGroupId))
const delegable = (bundle, privileged = privilegedIds()) => eligible(bundle, privileged) && grantGuard.mayGive(bundle.userGroupId)
// A custom group: one an access administrator created, of a registered purpose (a UserGroupType with optionIndicator Y).
function purposes() {
    return rows("moqui.basic.Enumeration", {enumTypeId: "UserGroupType", optionIndicator: "Y"}).sort(
        (a, b) => (a.sequenceNum ?? 0) - (b.sequenceNum ?? 0)
    )
}
function isCustom(group, purposeIds = new Set(purposes().map(row => row.enumId))) {
    return !!group?.groupTypeEnumId && purposeIds.has(group.groupTypeEnumId)
}
// A privileged bundle is not the actor's to give their own account (SEC-ADM-90): a privileged group (ADMIN among them), a
// group that grants a sealed permission, even one the actor holds, a bundle that registers a sensitive capability
// (CpkSensitive: BOSS_ACCOUNTING_ADMIN, BOSS_PRODUCTS_ADMIN, BOSS_ADMIN_IDENTITY), or a group that grants now a sensitive
// permission or binding the actor does not hold already ([`unheldSensitive`]: a custom group given a sensitive bundle's
// grants first and joined second is the same widening as the other order, which OWN_GROUP refuses). It is given to them
// by another access administrator, so holding ADMIN_ACCESS_MANAGE does not make a second seal or an administrator's
// reach for oneself. Any other bundle they may delegate, a plain reader bundle such as BOSS_PEOPLE_READ among them, they
// may also hold, as SEC-ADM-06 chose (an access administrator changes their own memberships; an identity operator does
// not), with the reason in the audit log. The refusal, or null.
//
// A member of ADMIN, who holds every grant there is to give and is the only one who changes ADMIN itself, is exempt from
// this and from OWN_GROUP; each such change of their own access is marked on the audit log's reason ([`ownAuditReason`]).
function ownPrivilegedRefusal(account, groupId, privileged = privilegedIds(), sealed = sealedIds()) {
    if (!account || account.userId !== ec.user.userId || adminMember()) return null
    const sealedGrant = rows(GRANT, {userGroupId: groupId}).some(row => current(row) && sealed.has(row.userPermissionId))
    const sensitive = sensitiveBundle(groupId)
    const unheld = grantGuard.protectedRows([groupId]).length ? "protected organization access" : unheldSensitive(groupId, sealed)
    if (!privileged.has(groupId) && !sealedGrant && !sensitive && !unheld) return null
    const what = privileged.has(groupId)
        ? " is a privileged group"
        : sealedGrant
          ? " grants a sealed permission"
          : sensitive
            ? " offers a sensitive capability"
            : " grants " + unheld + ", which you do not hold"
    return {reasonCode: "OWN_ACCOUNT", reason: groupId + what + ": another access administrator gives it to your own account"}
}
const adminMember = () => ec.user.isInGroup("ADMIN")
// Whether groupId is a bundle that registers a sensitive capability (a CpkSensitive permission or artifact binding).
const sensitiveBundle = groupId =>
    [BUNDLE_PERMISSION, BUNDLE_ARTIFACT].some(entity => rows(entity, {userGroupId: groupId, capabilityKindEnumId: "CpkSensitive"}).length > 0)
// A current grant of groupId the actor does not hold already and that is sensitive, or null: a permission that is sealed
// or that a bundle registers as CpkSensitive, or an allowing artifact binding that a CpkSensitive bundle registers and no
// plain bundle registers as far (a reader bundle's view binding of the same artifact group makes a view binding plain,
// not one of all actions). A registration or a binding reaches as far as another with the same type (or ALWAYS for
// ALLOW), the same action (or ALL), and no row rule the other has not; a binding is held through a group of the actor's
// with a binding of the same artifact group that reaches as far.
function unheldSensitive(groupId, sealed = sealedIds()) {
    const at = nowMs()
    const sensitivePermission = permissionId =>
        sealed.has(permissionId) ||
        rows(BUNDLE_PERMISSION, {userPermissionId: permissionId, capabilityKindEnumId: "CpkSensitive"}).length > 0
    const permission = rows(GRANT, {userGroupId: groupId}).find(
        row => current(row, at) && sensitivePermission(row.userPermissionId) && !ec.user.hasPermission(row.userPermissionId)
    )
    if (permission) return permission.userPermissionId
    const filtersOf = row => new Set(bindingKeys(row.artifactAuthzId))
    const mine = new Set(Array.from(ec.user.getUserGroupIdSet() || []).map(String))
    const withheld = new Set(ec.user.withheldArtifactGroupIds() || [])
    // whether a binding of type and action with the row rules filters reaches as far as row
    const reachesAs = (type, action, filters, row) => {
        if (type !== row.authzTypeEnumId && type !== "AUTHZT_ALWAYS") return false
        if (action !== row.authzActionEnumId && action !== "AUTHZA_ALL") return false
        const wanted = filtersOf(row)
        return Array.from(filters).every(filterSetId => wanted.has(filterSetId))
    }
    const reaches = (held, row) => reachesAs(held.authzTypeEnumId, held.authzActionEnumId, filtersOf(held), row)
    // a bundle's registration of the row's artifact group, as apply#Grants writes it: ALLOW and ALL when not set
    const registrationReaches = (registration, row) =>
        reachesAs(
            registration.authzTypeEnumId || "AUTHZT_ALLOW",
            registration.authzActionEnumId || "AUTHZA_ALL",
            registeredFilters(registration).map(bindingKey),
            row
        )
    const sensitiveBinding = row => {
        const registered = rows(BUNDLE_ARTIFACT, {artifactGroupId: row.artifactGroupId})
        return (
            registered.some(registration => sensitiveBundle(registration.userGroupId)) &&
            !registered.some(registration => !sensitiveBundle(registration.userGroupId) && registrationReaches(registration, row))
        )
    }
    const binding = rows(AUTHZ, {userGroupId: groupId}).find(
        row =>
            row.authzTypeEnumId !== "AUTHZT_DENY" &&
            sensitiveBinding(row) &&
            !rows(AUTHZ, {artifactGroupId: row.artifactGroupId}).some(held => !withheld.has(held.artifactGroupId) && !held.authzServiceName && mine.has(String(held.userGroupId)) && reaches(held, row))
    )
    return binding ? "the artifact group " + binding.artifactGroupId : null
}
// Whether the actor is in groupId now or from a later date: a membership that starts tomorrow is theirs as much as one
// today, for OWN_GROUP.
function actorInGroup(groupId) {
    if (ec.user.isInGroup(groupId)) return true
    const at = nowMs()
    return rows(MEMBER, {userGroupId: groupId, userId: ec.user.userId}).some(row => (ms(row.thruDate) ?? Infinity) > at)
}
// ===== the actor's own sign-in rules =====
// What limits a sign-in: a factor asked for by any group, and the addresses, which one matching list admits (Identity.js
// admitted), so one more list limits an account with none and widens one that has another.
// A pattern that any address matches (ip_matches, crates/moqui-core/src/web/mod.rs) is no limit, whatever is beside it.
const ANY_ADDRESS = new Set(["*", "*.*.*.*"])
const patternsOf = list => text(list).split(",").map(pattern => pattern.trim()).filter(Boolean)
const signInRules = (groups, account = null) => {
    const patterns = groups.concat(account ? [account] : []).flatMap(row => patternsOf(row.ipAllowed))
    return {
        factor: groups.some(group => group.requireAuthcFactor === "Y"),
        addresses: patterns.some(pattern => ANY_ADDRESS.has(pattern)) ? [] : patterns
    }
}
const addressRanges = pattern => pattern.split(".").map(part =>
    part === "*" ? [0, 255] : part.includes("-") ? part.split("-").map(Number) : [Number(part), Number(part)])
// Whether every address the pattern admits is one the other admits: IPv4 parts are ranges, an IPv6 address is itself alone.
function withinPattern(pattern, other) {
    if (pattern.toLowerCase() === other.toLowerCase()) return true
    if (pattern.includes(":") || other.includes(":")) return false
    const outer = addressRanges(other)
    return addressRanges(pattern).every(([low, high], index) => low >= outer[index]?.[0] && high <= outer[index]?.[1])
}
const loosens = (before, after) => (before.factor && !after.factor) || (before.addresses.length > 0 && (!after.addresses.length ||
    !after.addresses.every(pattern => before.addresses.some(other => withinPattern(pattern, other)))))
// The groups the actor is in at a moment, as a sign-in counts them (user_group_ids): by the memberships in date then, but for
// those left out.
const inDate = (row, at) => ms(row.fromDate) != null && open(row, at)
function ownGroups(at, leftOut = () => false) {
    const groupIds = rows(MEMBER, {userId: ec.user.userId}).filter(row => inDate(row, at) && !leftOut(row)).map(row => row.userGroupId)
    return Array.from(find(GROUP).condition("userGroupId", "in", groupIds.concat(["ALL_USERS"])).list())
}
// The moments of a period to ask at: its start, and each later start or end of a membership of the actor's in it, from which
// their groups are others.
function ownMoments(fromDate, thruDate = Infinity) {
    const dates = rows(MEMBER, {userId: ec.user.userId}).flatMap(row => [ms(row.fromDate), ms(row.thruDate)])
    return [fromDate, ...new Set(dates.filter(date => date != null && date > fromDate && date < thruDate))]
}
const ownSignInRules = groups => signInRules(groups, one("moqui.security.UserAccount", {userId: ec.user.userId}))
// Another access administrator loosens what limits the actor's own sign-in, as another adds to their own access; a member of
// ADMIN is exempt, and the change is marked on the audit log. ownRulesLoosened: whether the changed sign-in rules of a group
// the actor is in ask less of its members, or of the actor by all their groups together.
function ownRulesLoosened(group, changes) {
    if (!actorInGroup(group.userGroupId)) return false
    const after = Object.assign(map(group), changes)
    if (loosens(signInRules([group]), signInRules([after]))) return true
    return ownMoments(nowMs()).some(at => {
        const own = ownGroups(at)
        return loosens(ownSignInRules(own), ownSignInRules(own.map(row => (row.userGroupId === group.userGroupId ? after : row))))
    })
}
const ownRulesReason = groupId =>
    groupId + " is a group you are in: an access administrator who is not in it, or a member of ADMIN, loosens its sign-in rules"
function ownRulesRefusal(group, changes) {
    if (adminMember() || !ownRulesLoosened(group, changes)) return null
    return {reasonCode: "OWN_GROUP", reason: ownRulesReason(group.userGroupId)}
}
// Whether a deny of the group keeps from its members what the groups kept allow: one of them allows the same artifact group,
// or one that this group allows too (the application both open, whose section the deny is), and none of them has a deny or an
// ALWAYS, which passes any deny, of its own that reaches as far. A launcher group's deny of a section the others do not open
// limits nobody who leaves it.
function denyLimits(groupId, keptIds) {
    const own = rows(AUTHZ, {userGroupId: groupId})
    const shared = own.filter(row => row.authzTypeEnumId === "AUTHZT_ALLOW").some(row =>
        rows(AUTHZ, {artifactGroupId: row.artifactGroupId, authzTypeEnumId: "AUTHZT_ALLOW"}).some(other => keptIds.has(other.userGroupId)))
    return own.filter(row => row.authzTypeEnumId === "AUTHZT_DENY").some(deny => {
        const kept = rows(AUTHZ, {artifactGroupId: deny.artifactGroupId}).filter(row => keptIds.has(row.userGroupId))
        const reaches = row => row.authzActionEnumId === "AUTHZA_ALL" || row.authzActionEnumId === deny.authzActionEnumId
        if (kept.some(row => row.authzTypeEnumId !== "AUTHZT_ALLOW" && reaches(row))) return false
        return shared || kept.some(row => row.authzTypeEnumId === "AUTHZT_ALLOW" && (reaches(row) || deny.authzActionEnumId === "AUTHZA_ALL"))
    })
}
// Whether the end of the actor's own membership at thruDate takes a limit off them from then to its end now: a sign-in rule no
// other group they are in then has, or a deny that keeps what another of those allows.
function ownLimitEnds(membership, thruDate) {
    if (membership.userId !== ec.user.userId) return false
    const start = Math.max(nowMs(), thruDate, ms(membership.fromDate) ?? 0)
    return ownMoments(start, ms(membership.thruDate) ?? Infinity).some(at => {
        const kept = ownGroups(at, row => row.userGroupMemberId === membership.userGroupMemberId)
        return denyLimits(membership.userGroupId, new Set(kept.map(group => group.userGroupId))) ||
            loosens(ownSignInRules(ownGroups(at)), ownSignInRules(kept))
    })
}
// Why the actor may not be in the group from fromDate to thruDate (no end when null), a new membership or what is added to
// one: what ownPrivilegedRefusal refuses, or allowed addresses that let them sign in from where nothing else of theirs in date
// then does. A membership that covers the period already has nothing to ask.
function ownJoinRefusal(account, groupId, fromDate, thruDate = null) {
    const refusal = ownPrivilegedRefusal(account, groupId)
    if (refusal || account.userId !== ec.user.userId || adminMember()) return refusal
    const end = thruDate ?? Infinity
    if (rows(MEMBER, {userGroupId: groupId, userId: account.userId}).some(row => inDate(row, fromDate) && (ms(row.thruDate) ?? Infinity) >= end))
        return null
    const group = one(GROUP, {userGroupId: groupId})
    const loosened = ownMoments(fromDate, end).some(at => {
        const without = ownGroups(at, row => row.userGroupId === groupId)
        return loosens(ownSignInRules(without), ownSignInRules(without.concat([group])))
    })
    if (!loosened) return null
    return {
        reasonCode: "OWN_ACCOUNT",
        reason: groupId + " allows a sign-in from addresses yours is not allowed from: another access administrator, or a member of ADMIN, gives it to your own account"
    }
}
// Whether ipAllowed as the allowed addresses of the actor's own account admits, with their groups' lists, one not admitted
// now; and the audit reason of such a change by a member of ADMIN, else the reason as given.
function ownAddressesLoosened(userId, ipAllowed) {
    if (!userId || userId !== ec.user.userId) return false
    const account = one("moqui.security.UserAccount", {userId})
    return ownMoments(nowMs()).some(at => {
        const own = ownGroups(at)
        return loosens(signInRules(own, account), signInRules(own, {ipAllowed}))
    })
}
const ownAddressReason = (userId, ipAllowed, reason) =>
    adminMember() && ownAddressesLoosened(userId, ipAllowed) ? ownAuditReason(text(reason)) : reason
const ownLimitReason = groupId => groupId + " limits your own sign-in or access: another access administrator, or a member of ADMIN, ends your membership"
// The audit reason of a change an ADMIN member makes to their own access, exempt from the own-access rules: marked so a
// reviewer finds it.
function ownAuditReason(reason) {
    const mark = "[own access, ADMIN member]"
    return reason ? (reason + " " + mark).slice(0, 255) : mark
}
// What the actor may change of a group: a registered bundle or a custom group, and for a privileged group only a member. The
// reason code when not.
function groupRefusal(group, registry = bundles(), privileged = privilegedIds()) {
    if (!group) return {reasonCode: "GROUP_UNAVAILABLE", reason: ec.l10n.localize("The group is not available")}
    const groupId = group.userGroupId
    if (privileged.has(groupId) && !ec.user.isInGroup(groupId))
        return {
            reasonCode: "PRIVILEGED_GROUP",
            reason: groupId + " is a privileged group: only a member of it may change it or its members"
        }
    const bundle = registry.get(groupId)
    if (bundle?.delegablePermissionId && !ec.user.hasPermission(bundle.delegablePermissionId))
        return {reasonCode: "NOT_DELEGABLE", reason: groupId + " is assigned only by holders of " + bundle.delegablePermissionId}
    if (!grantGuard.mayGive(groupId))
        return {reasonCode: "SEALED_GRANT", reason: groupId + " carries protected organization access"}
    if (!bundle && !isCustom(group) && !(privileged.has(groupId) && ec.user.isInGroup(groupId)))
        return {
            reasonCode: "UNREGISTERED_BUNDLE",
            reason: groupId + " is not a registered bundle or a custom group; an instance administrator changes it in System › Access › Groups"
        }
    return null
}

// ===== groups =====
function memberCounts() {
    const counts = new Map()
    const at = nowMs()
    for (const row of rows(MEMBER)) if (open(row, at)) counts.set(row.userGroupId, (counts.get(row.userGroupId) || 0) + 1)
    return counts
}
function groupSummary(group, context) {
    const groupId = group.userGroupId
    const bundle = context.registry.get(groupId) || null
    const grants = (context.grants.get(groupId) || []).filter(row => current(row, context.at))
    const sealed = Array.from(new Set(grants.map(row => row.userPermissionId).filter(id => context.sealed.has(id)))).sort()
    const custom = isCustom(group, context.purposeIds)
    return {
        userGroupId: groupId,
        description: group.description || "",
        groupTypeEnumId: group.groupTypeEnumId || null,
        purposeName: context.purposeNames.get(group.groupTypeEnumId) || "",
        appName: bundle?.appName || (custom ? "Custom" : ""),
        registered: !!bundle,
        custom,
        kind: bundle ? "registered" : custom ? "custom" : "other",
        privileged: context.privileged.has(groupId),
        sealedPermissionIds: sealed,
        hasSealed: sealed.length > 0,
        requireAuthcFactor: group.requireAuthcFactor === "Y",
        ipLimited: !!text(group.ipAllowed),
        ipAllowed: text(group.ipAllowed),
        // whether the actor may change its profile and sign-in rules (store#Group), as groupRefusal decides: a privileged
        // group only by a member, a bundle by who may assign it, else a custom group
        canChange: context.privileged.has(groupId)
            ? ec.user.isInGroup(groupId)
            : bundle
              ? context.delegable.has(bundle.userGroupId)
              : custom,
        memberCount: context.counts.get(groupId) || 0,
        permissionCount: grants.length,
        appGates: (context.authz.get(groupId) || []).map(row => row.artifactGroupId),
        revision: stamp(group)
    }
}
function bundleContext() {
    const registry = bundles()
    const privileged = privilegedIds()
    const candidates = Array.from(registry.values()).filter(bundle => eligible(bundle, privileged))
    return {
        registry,
        privileged,
        delegable: grantGuard.grantableGroups(candidates.map(bundle => bundle.userGroupId))
    }
}
function listContext() {
    const grouped = (entity, key = "userGroupId") => {
        const byGroup = new Map()
        for (const row of rows(entity).map(map)) {
            if (!byGroup.has(row[key])) byGroup.set(row[key], [])
            byGroup.get(row[key]).push(row)
        }
        return byGroup
    }
    const purposeRows = rows("moqui.basic.Enumeration", {enumTypeId: "UserGroupType"})
    return {
        ...bundleContext(),
        at: nowMs(),
        sealed: sealedIds(),
        counts: memberCounts(),
        grants: grouped(GRANT),
        authz: grouped(AUTHZ),
        purposeIds: new Set(purposes().map(row => row.enumId)),
        purposeNames: new Map(purposeRows.map(row => [row.enumId, row.description || row.enumId]))
    }
}

// find#Groups: the groups the access administrator sees, with the markers that explain a refusal before it happens.
function findGroups(p) {
    requireView()
    const context = listContext()
    const term = text(p.text).toLowerCase()
    const groups = rows(GROUP)
        .map(group => groupSummary(group, context))
        .filter(group => !term || [group.userGroupId, group.description].some(value => value.toLowerCase().includes(term)))
        .filter(group => !p.appName || group.appName === p.appName)
        .filter(group => !p.kind || group.kind === p.kind || (p.kind === "supported" && group.kind !== "other"))
        .filter(group => !p.privilegedOnly || group.privileged)
        .filter(
            group =>
                !p.userPermissionId ||
                (context.grants.get(group.userGroupId) || []).some(
                    row => row.userPermissionId === p.userPermissionId && open(row, context.at)
                )
        )
        .sort(
            (a, b) =>
                ["registered", "custom", "other"].indexOf(a.kind) - ["registered", "custom", "other"].indexOf(b.kind) ||
                a.appName.localeCompare(b.appName) ||
                a.userGroupId.localeCompare(b.userGroupId)
        )
    const appNames = Array.from(
        new Set(
            Array.from(context.registry.values())
                .map(row => row.appName)
                .filter(Boolean)
        )
    ).sort()
    return {
        groupList: groups,
        appNames,
        purposeOptions: purposes().map(row => ({value: row.enumId, label: row.description || row.enumId})),
        canManage: ec.user.hasPermission(MANAGE)
    }
}

// The filter sets bound to an artifact binding, and the filter sets a bundle's registered binding carries
// (CapabilityBundleArtifactFilter rows).
const bindingKey = filter => JSON.stringify([filter.entityFilterSetId, filter.applyCond || null])
const bindingKeys = artifactAuthzId => rows(AUTHZ_FILTER, {artifactAuthzId}).map(bindingKey).sort()
const filterSetIds = artifactAuthzId =>
    rows(AUTHZ_FILTER, {artifactAuthzId})
        .map(filter => filter.entityFilterSetId)
        .sort()
const registeredFilters = registration =>
    rows(BUNDLE_ARTIFACT_FILTER, {userGroupId: registration.userGroupId, artifactGroupId: registration.artifactGroupId})
// A registry entry can outlive its original grant or its filters. For an active-only binding, check the
// authority about to be copied against a live grant of the actor, including one held through a custom group.
// Extra row restrictions on the held grant cannot be dropped. Conditions are compared as part of each rule.
function mayCopyBinding(definition, filters) {
    let active = false
    for (const filter of filters) {
        const set = one("moqui.security.EntityFilterSet", {entityFilterSetId: filter.entityFilterSetId})
        if (set?.organizationScope === "Member" && !filter.applyCond && !set.applyCond) return null
        if (set?.organizationScope === "Active") active = true
    }
    if (!active) return null
    if (grantGuard.fullAdmin()) return true
    if (!ec.user.hasPermission(MANAGE) || ec.user.isPermissionWithheld("INSTANCE_ADMIN") ||
        Array.from(ec.user.withheldArtifactGroupIds() || []).includes(definition.artifactGroupId)) return false
    const wanted = new Set(filters.map(bindingKey))
    const members = rows("moqui.security.ArtifactGroupMember", {artifactGroupId: definition.artifactGroupId})
    if (!members.length) return false
    const effective = row => members.every(member => {
        // A pattern has no single name to probe. An ordinary allow could be overridden by a more specific denial.
        if (member.nameIsPattern === "Y" || member.filterMap) return row.authzTypeEnumId === "AUTHZT_ALWAYS"
        const action = definition.authzActionEnumId || "AUTHZA_ALL"
        // An all-actions allow can still lose to a denial limited to a single action.
        const actions = action !== "AUTHZA_ALL" ? [action] : member.artifactTypeEnumId === "AT_XML_SCREEN" ? ["AUTHZA_VIEW"]
            : ["AUTHZA_ALL", "AUTHZA_VIEW", "AUTHZA_CREATE", "AUTHZA_UPDATE", "AUTHZA_DELETE"]
        return actions.every(id => ec.artifactExecution.isPermittedOwn(member.artifactName, member.artifactTypeEnumId, id, row.artifactAuthzId))
    })
    return grantGuard.protectedRows(Array.from(ec.user.getUserGroupIdSet() || [])).some(row =>
        row.artifactGroupId === definition.artifactGroupId && !row.authzServiceName &&
        (row.authzTypeEnumId === "AUTHZT_ALWAYS" || row.authzTypeEnumId === (definition.authzTypeEnumId || "AUTHZT_ALLOW")) &&
        (row.authzActionEnumId === "AUTHZA_ALL" || row.authzActionEnumId === (definition.authzActionEnumId || "AUTHZA_ALL")) &&
        bindingKeys(row.artifactAuthzId).every(key => wanted.has(key)) && effective(row))
}
const registeredFilterSetIds = registration =>
    registeredFilters(registration)
        .map(filter => filter.entityFilterSetId)
        .sort()
// The revision of a group's grants: its permission and artifact rows as they are, with each binding's filter sets, so a preview
// and its apply see the same set.
function grantRevision(groupId) {
    const grants = rows(GRANT, {userGroupId: groupId})
        .map(row => [row.userGroupPermissionId, row.userPermissionId, ms(row.fromDate), ms(row.thruDate), stamp(row)].join("|"))
        .sort()
    const authz = rows(AUTHZ, {userGroupId: groupId})
        .map(row =>
            [
                row.artifactAuthzId,
                row.artifactGroupId,
                row.authzTypeEnumId,
                stamp(row),
                bindingKeys(row.artifactAuthzId).join("+")
            ].join("|")
        )
        .sort()
    return ec.user.singleUseCodeHash(JSON.stringify([grants, authz]))
}
function userLabel(userId) {
    const account = one("moqui.security.UserAccount", {userId})
    return {username: account?.username || "", userFullName: account?.userFullName || account?.username || userId}
}

// get#Group: one group's profile, members, grants, artifact bindings and preferences, with what the actor may change; with
// includeOptions the registered bundles a grant may come from.
function getGroup(p) {
    requireView()
    const group = one(GROUP, {userGroupId: p.userGroupId})
    if (!group) throw new Error("Group " + p.userGroupId + " is not available")
    const context = listContext()
    const summary = groupSummary(group, context)
    const at = context.at
    const permissionDescriptions = new Map(
        rows("moqui.security.UserPermission").map(row => [row.userPermissionId, row.description])
    )
    const registeredPermissions = new Map()
    for (const row of rows(BUNDLE_PERMISSION))
        if (context.registry.has(row.userGroupId) && !registeredPermissions.has(row.userPermissionId))
            registeredPermissions.set(row.userPermissionId, row.capabilityKindEnumId)
    const registeredArtifacts = new Map()
    for (const row of rows(BUNDLE_ARTIFACT))
        if (context.registry.has(row.userGroupId) && !registeredArtifacts.has(row.artifactGroupId))
            registeredArtifacts.set(row.artifactGroupId, map(row))
    const members = rows(MEMBER, {userGroupId: group.userGroupId})
        .map(row =>
            Object.assign(
                {
                    userGroupMemberId: row.userGroupMemberId,
                    userId: row.userId,
                    fromDate: ms(row.fromDate),
                    thruDate: ms(row.thruDate),
                    active: open(row, at),
                    ended: !current(row, at),
                    revision: stamp(row)
                },
                userLabel(row.userId)
            )
        )
        .sort((a, b) => Number(b.active) - Number(a.active) || (b.fromDate ?? 0) - (a.fromDate ?? 0))
    const grants = rows(GRANT, {userGroupId: group.userGroupId})
        .map(row => ({
            userGroupPermissionId: row.userGroupPermissionId,
            userPermissionId: row.userPermissionId,
            description: permissionDescriptions.get(row.userPermissionId) || "",
            fromDate: ms(row.fromDate),
            thruDate: ms(row.thruDate),
            active: open(row, at),
            ended: !current(row, at),
            sealed: context.sealed.has(row.userPermissionId),
            registered: registeredPermissions.has(row.userPermissionId),
            capabilityKindEnumId: registeredPermissions.get(row.userPermissionId) || null
        }))
        .sort((a, b) => Number(b.active) - Number(a.active) || a.userPermissionId.localeCompare(b.userPermissionId))
    const artifacts = rows(AUTHZ, {userGroupId: group.userGroupId}).map(row => ({
        artifactAuthzId: row.artifactAuthzId,
        artifactGroupId: row.artifactGroupId,
        description: one("moqui.security.ArtifactGroup", {artifactGroupId: row.artifactGroupId})?.description || "",
        authzTypeEnumId: row.authzTypeEnumId,
        authzActionEnumId: row.authzActionEnumId,
        filterSetIds: filterSetIds(row.artifactAuthzId),
        registered: registeredArtifacts.get(row.artifactGroupId)?.authzTypeEnumId === row.authzTypeEnumId
    }))
    const keys = new Map(rows("moqui.basic.Enumeration", {enumTypeId: "UserPreferenceKey"}).map(row => [row.enumId, row]))
    const preferences = rows(PREFERENCE, {userGroupId: group.userGroupId}).map(row => ({
        preferenceKey: row.preferenceKey,
        description: keys.get(row.preferenceKey)?.description || "",
        valueType: preferenceType(keys.get(row.preferenceKey)),
        preferenceValue: row.preferenceValue,
        groupPriority: row.groupPriority,
        registered: keys.has(row.preferenceKey),
        revision: stamp(row)
    }))
    const refusal = groupRefusal(group, context.registry, context.privileged)
    const result = {
        group: Object.assign(summary, {ipAllowed: group.ipAllowed || ""}),
        bundle: context.registry.get(group.userGroupId) || null,
        members,
        grants,
        artifacts,
        preferences,
        preferenceKeys: Array.from(keys.values()).map(row => ({
            value: row.enumId,
            label: row.description || row.enumId,
            valueType: preferenceType(row)
        })),
        grantRevision: grantRevision(group.userGroupId),
        canManage: ec.user.hasPermission(MANAGE) && !refusal,
        manageReasonCode: refusal?.reasonCode || (ec.user.hasPermission(MANAGE) ? null : "PERMISSION_DENIED"),
        manageReason: refusal?.reason || (ec.user.hasPermission(MANAGE) ? null : MANAGE + " is required to change groups"),
        purposeOptions: purposes().map(row => ({value: row.enumId, label: row.description || row.enumId}))
    }
    if (p.includeOptions) result.bundleOptions = bundleOptions(context)
    return result
}
// The registered bundles a grant may come from, each with its permissions and artifact bindings and whether the actor may grant
// each (sealed ones only by a holder; a bundle naming a delegable permission only by its holders).
function bundleOptions(context = listContext()) {
    const permissionDescriptions = new Map(
        rows("moqui.security.UserPermission").map(row => [row.userPermissionId, row.description])
    )
    const byGroup = (entity, conditions = {}) => {
        const found = new Map()
        for (const row of rows(entity, conditions).map(map)) {
            if (!found.has(row.userGroupId)) found.set(row.userGroupId, [])
            found.get(row.userGroupId).push(row)
        }
        return found
    }
    const permissions = byGroup(BUNDLE_PERMISSION)
    const artifacts = byGroup(BUNDLE_ARTIFACT)
    return Array.from(context.registry.values())
        .sort((a, b) => (a.appName || "").localeCompare(b.appName || "") || (a.sequenceNum ?? 0) - (b.sequenceNum ?? 0))
        .map(bundle => ({
            bundleGroupId: bundle.userGroupId,
            appName: bundle.appName || "",
            description: bundle.description || one(GROUP, {userGroupId: bundle.userGroupId})?.description || "",
            delegable: context.delegable.has(bundle.userGroupId),
            privileged: context.privileged.has(bundle.userGroupId),
            permissions: (permissions.get(bundle.userGroupId) || []).map(row => ({
                userPermissionId: row.userPermissionId,
                description: permissionDescriptions.get(row.userPermissionId) || "",
                capabilityKindEnumId: row.capabilityKindEnumId || null,
                sealed: context.sealed.has(row.userPermissionId),
                grantable:
                    context.delegable.has(bundle.userGroupId) &&
                    (!context.sealed.has(row.userPermissionId) || ec.user.hasPermission(row.userPermissionId))
            })),
            artifacts: (artifacts.get(bundle.userGroupId) || []).map(row => ({
                artifactGroupId: row.artifactGroupId,
                description: row.description || "",
                authzTypeEnumId: row.authzTypeEnumId
            }))
        }))
}

const groupIdPattern = /^[A-Z][A-Z0-9_]{2,59}$/
// create#Group: a custom group, never privileged, of a registered purpose, with no members or grants yet.
function createGroup(p) {
    requireManage()
    const groupId = text(p.userGroupId).toUpperCase()
    if (!groupIdPattern.test(groupId))
        throw new Error(ec.l10n.localize("Give a group ID of 3 to 60 capital letters, digits or underscores, starting with a letter"))
    const description = text(p.description)
    if (!description || description.length > 255) throw new Error(ec.l10n.localize("Give the group a description of 1–255 characters"))
    if (!purposes().some(row => row.enumId === p.groupTypeEnumId)) throw new Error(ec.l10n.localize("Choose the group's purpose"))
    if (privilegedIds().has(groupId) || reservedGroups.includes(groupId))
        return refused("PRIVILEGED_GROUP", groupId + " is reserved: a custom group is never privileged")
    if (one(GROUP, {userGroupId: groupId})) return refused("GROUP_EXISTS", "A group " + groupId + " already exists")
    const value = ec.entity.makeValue(GROUP)
    value.setFields({userGroupId: groupId, description, groupTypeEnumId: p.groupTypeEnumId}, true, null, null)
    value.create()
    return {applied: true, userGroupId: groupId, revision: stamp(one(GROUP, {userGroupId: groupId}))}
}

// store#Group: the safe profile of a group (description, purpose of a custom group) and its sign-in policy (factor required,
// allowed IPs), which keep the administration path.
function storeGroup(p) {
    requireManage()
    const reason = reasonText(p)
    const group = find(GROUP, {userGroupId: p.userGroupId}).forUpdate(true).one()
    const refusal = groupRefusal(group)
    if (refusal) return refused(refusal.reasonCode, refusal.reason)
    if (!p.expectedRevision || p.expectedRevision !== stamp(group))
        return refused("REVISION_CHANGED", "The group changed since you read it; reload it (revision " + stamp(group) + ")", {
            revision: stamp(group)
        })
    const changes = {}
    if (p.description != null) {
        const description = text(p.description)
        if (!description || description.length > 255) throw new Error(ec.l10n.localize("Give the group a description of 1–255 characters"))
        changes.description = description
    }
    if (p.groupTypeEnumId != null && p.groupTypeEnumId !== group.groupTypeEnumId) {
        if (!isCustom(group) || !purposes().some(row => row.enumId === p.groupTypeEnumId))
            throw new Error(ec.l10n.localize("Only a custom group's purpose changes, to another registered purpose"))
        changes.groupTypeEnumId = p.groupTypeEnumId
    }
    if (p.requireAuthcFactor != null) {
        const flag = p.requireAuthcFactor === true || p.requireAuthcFactor === "Y" ? "Y" : "N"
        if (flag !== (group.requireAuthcFactor === "Y" ? "Y" : "N")) changes.requireAuthcFactor = flag
    }
    if (p.ipAllowed != null) {
        const ipAllowed = text(p.ipAllowed)
        if (!validIpAllowed(ipAllowed))
            throw new Error(
                ec.l10n.localize("Allowed IPs are comma separated IPv4 addresses (each part a number, * or a range like 0-31) or IPv6 addresses")
            )
        if (ipAllowed !== text(group.ipAllowed)) changes.ipAllowed = ipAllowed || null
    }
    if (!Object.keys(changes).length) return {applied: true, userGroupId: group.userGroupId, revision: stamp(group)}
    let path = null
    if ("requireAuthcFactor" in changes || "ipAllowed" in changes) {
        path = identity.administrationPath({
            groups: {
                [group.userGroupId]: {
                    requireAuthcFactor: changes.requireAuthcFactor ?? group.requireAuthcFactor,
                    ipAllowed: "ipAllowed" in changes ? changes.ipAllowed : group.ipAllowed
                }
            }
        })
        if (!path.allowed) return refused(path.reasonCode, path.reason)
    }
    const loosened = ownRulesLoosened(group, changes)
    if (loosened && !adminMember()) return refused("OWN_GROUP", ownRulesReason(group.userGroupId))
    auditReason(loosened ? ownAuditReason(reason) : reason, ["requireAuthcFactor", "ipAllowed"])
    const value = ec.entity.makeValue(GROUP)
    value.setFields(Object.assign({userGroupId: group.userGroupId}, changes), true, null, null)
    value.update()
    return {
        applied: true,
        userGroupId: group.userGroupId,
        revision: stamp(one(GROUP, {userGroupId: group.userGroupId})),
        pathsAfter: path?.pathsAfter ?? null
    }
}

// ===== memberships =====
// Scope the lookup to the subjects checked by this service. Older callers may still send the complete
// business key. An unknown period id must never fall back to a new grant or another period.
function memberRow(groupId, userId, memberId, fromDate) {
    if (!groupId || !userId) return null
    // The pair's lock before its row, the order every grant write takes them in, so this and a sign-in ending the same
    // membership cannot deadlock.
    ec.entity.lockGrantPeriods(MEMBER, groupId, userId)
    const findMember = find(MEMBER).condition("userGroupId", groupId).condition("userId", userId).forUpdate(true)
    if (memberId) {
        const row = findMember.condition("userGroupMemberId", memberId).one()
        return row?.userGroupId === groupId && row.userId === userId ? row : null
    }
    if (fromDate == null || fromDate === "") return null
    return findMember.condition("fromDate", fromDate).one()
}
// store#Membership: a dated membership in a registered bundle or a custom group, from a date (now when none) and until one, or a
// change of an existing row's end date; never a second overlapping membership.
function storeMembership(p) {
    requireManage()
    const reason = reasonText(p)
    const group = one(GROUP, {userGroupId: p.userGroupId})
    const registry = bundles()
    if (group && !registry.has(group.userGroupId) && !isCustom(group))
        return refused(
            "UNREGISTERED_BUNDLE",
            p.userGroupId + " is not a registered bundle or a custom group; only registered bundles are assigned here"
        )
    const refusal = groupRefusal(group, registry)
    if (refusal) return refused(refusal.reasonCode, refusal.reason)
    // a membership must not carry a sealed permission the actor does not hold (no sealed grant smuggled through a group)
    const sealed = sealedIds()
    const carried = Array.from(
        new Set(
            rows(GRANT, {userGroupId: group.userGroupId})
                .filter(row => current(row) && sealed.has(row.userPermissionId) && !ec.user.hasPermission(row.userPermissionId))
                .map(row => row.userPermissionId)
        )
    )
    if (carried.length)
        return refused(
            "SEALED_PERMISSION",
            group.userGroupId + " grants " + carried.join(", ") + ", sealed: only a holder may give its membership"
        )
    const account = p.userId ? one("moqui.security.UserAccount", {userId: p.userId}) : null
    if (!account) return refused("USER_UNAVAILABLE", "User " + (p.userId || "") + " is not available")
    const now = nowMs()
    const existing = memberRow(group.userGroupId, account.userId, p.userGroupMemberId, p.fromDate)
    if (!existing && (p.userGroupMemberId || p.expectedRevision))
        return refused("MEMBERSHIP_UNAVAILABLE", ec.l10n.localize("The membership is not available"))
    const fromDate = existing ? ms(existing.fromDate) : p.fromDate != null && p.fromDate !== "" ? ms(p.fromDate) : now
    const thruDate = p.thruDate != null && p.thruDate !== "" ? ms(p.thruDate) : null
    if (!Number.isFinite(fromDate) || (thruDate != null && (!Number.isFinite(thruDate) || thruDate <= fromDate)))
        throw new Error(ec.l10n.localize("The membership must end after it starts"))
    if (existing) {
        if (!p.expectedRevision || p.expectedRevision !== stamp(existing))
            return refused("REVISION_CHANGED", "The membership changed since you read it; reload it", {revision: stamp(existing)})
        if (existing.thruDate && ms(existing.thruDate) <= now)
            return refused("MEMBERSHIP_ENDED", "An ended membership is kept as it was; add a new one")
    } else if (fromDate < now - 60000) throw new Error(ec.l10n.localize("A new membership starts now or later"))
    const overlapping = rows(MEMBER, {userGroupId: group.userGroupId, userId: account.userId}).some(
        row =>
            row.userGroupMemberId !== existing?.userGroupMemberId &&
            (ms(row.fromDate) ?? -Infinity) < (ms(row.thruDate) ?? Infinity) &&
            (ms(row.fromDate) ?? -Infinity) < (thruDate ?? Infinity) &&
            (ms(row.thruDate) ?? Infinity) > fromDate
    )
    if (overlapping)
        return refused(
            "MEMBERSHIP_EXISTS",
            account.username + " is already a member of " + group.userGroupId + " for those dates"
        )
    // a new membership of one's own, or one's own kept longer, in a privileged bundle
    const widensOwn =
        account.userId === ec.user.userId && (!existing || (ms(existing.thruDate) ?? Infinity) < (thruDate ?? Infinity))
    if (widensOwn) {
        const own = ownJoinRefusal(account, group.userGroupId, existing ? ms(existing.thruDate) : fromDate, thruDate)
        if (own) return refused(own.reasonCode, own.reason)
    }
    // one's own ended sooner is an end (end#Membership)
    const limitEnds = !!existing && (thruDate ?? Infinity) < (ms(existing.thruDate) ?? Infinity) && ownLimitEnds(existing, thruDate)
    if (limitEnds && !adminMember()) return refused("OWN_ACCOUNT", ownLimitReason(group.userGroupId))
    const row = {userGroupMemberId: existing?.userGroupMemberId, userGroupId: group.userGroupId, userId: account.userId, fromDate, thruDate}
    const path = identity.administrationPath({memberships: [row]})
    if (!path.allowed) return refused(path.reasonCode, path.reason)
    auditReason((widensOwn || limitEnds) && adminMember() ? ownAuditReason(reason) : reason, ["fromDate", "thruDate"])
    const value = ec.entity.makeValue(MEMBER)
    if (existing) {
        value.setFields({userGroupMemberId: existing.userGroupMemberId, thruDate: iso(thruDate)}, true, null, null)
        value.update()
    } else {
        value.setSequencedIdPrimary()
        value.setFields({userGroupId: row.userGroupId, userId: row.userId, fromDate: iso(fromDate), thruDate: iso(thruDate)}, true, null, null)
        value.create()
    }
    const stored = memberRow(row.userGroupId, row.userId, value.userGroupMemberId)
    return {...row, applied: true, userGroupMemberId: value.userGroupMemberId, revision: stamp(stored)}
}

// end#Membership: ends a membership at a date (now when none), keeping the row; any group, so a member of a privileged group or
// ADMIN can end another's, as long as the administration path stays; one's own that limits one's sign-in or access is ended by
// another access administrator.
function endMembership(p) {
    requireManage()
    const reason = reasonText(p)
    const group = one(GROUP, {userGroupId: p.userGroupId})
    if (!group) return refused("GROUP_UNAVAILABLE", ec.l10n.localize("The group is not available"))
    if (privilegedIds().has(group.userGroupId) && !ec.user.isInGroup(group.userGroupId))
        return refused(
            "PRIVILEGED_GROUP",
            group.userGroupId + " is a privileged group: only a member of it may change its members"
        )
    const existing = memberRow(group.userGroupId, p.userId, p.userGroupMemberId, p.fromDate)
    if (!existing) return refused("MEMBERSHIP_UNAVAILABLE", ec.l10n.localize("The membership is not available"))
    if (!p.expectedRevision || p.expectedRevision !== stamp(existing))
        return refused("REVISION_CHANGED", "The membership changed since you read it; reload it", {revision: stamp(existing)})
    const now = nowMs()
    const given = p.thruDate != null && p.thruDate !== ""
    const thruDate = given ? ms(p.thruDate) : now
    if (!Number.isFinite(thruDate) || thruDate < now - 60000) throw new Error(ec.l10n.localize("A membership ends now or later"))
    if (existing.thruDate && ms(existing.thruDate) <= now) return refused("MEMBERSHIP_ENDED", ec.l10n.localize("The membership has already ended"))
    if (thruDate > (ms(existing.thruDate) ?? Infinity))
        return refused("MEMBERSHIP_ENDS_SOONER", ec.l10n.localize("The membership ends before that date: change its end date to keep it longer"))
    const limitEnds = ownLimitEnds(existing, thruDate)
    if (limitEnds && !adminMember()) return refused("OWN_ACCOUNT", ownLimitReason(group.userGroupId))
    const fromDate = ms(existing.fromDate)
    // The end is exclusive. Cancelling a future membership leaves an empty period.
    const end = Math.max(thruDate, fromDate ?? thruDate)
    const row = {userGroupMemberId: existing.userGroupMemberId, userGroupId: group.userGroupId, userId: existing.userId, fromDate, thruDate: end}
    const path = identity.administrationPath({memberships: [row]})
    if (!path.allowed) return refused(path.reasonCode, path.reason)
    auditReason(limitEnds ? ownAuditReason(reason) : reason, ["thruDate"])
    const value = ec.entity.makeValue(MEMBER)
    value.setFields({userGroupMemberId: row.userGroupMemberId, thruDate: iso(end)}, true, null, null)
    value.update()
    return {...row, applied: true, revision: stamp(memberRow(row.userGroupId, row.userId, row.userGroupMemberId))}
}

// ===== grants =====
// The changes of a grant request, each a permission or an artifact binding of the group, added or ended, or a registered filter
// set bound to one of its bindings (a row rule); a bundle named alone stands for each of its permissions and bindings.
function requested(p, registry) {
    const list = Array.isArray(p.grantList) ? p.grantList : Array.from(p.grantList || [])
    const changes = []
    for (const item of list.map(map)) {
        const action = item.action === "end" ? "end" : "add"
        const base = {action, bundleGroupId: item.bundleGroupId || null, fromDate: item.fromDate, thruDate: item.thruDate}
        if (item.userPermissionId) changes.push(Object.assign({kind: "permission", id: item.userPermissionId}, base))
        else if (item.entityFilterSetId) {
            if (!item.artifactGroupId) throw new Error(ec.l10n.localize("A row rule names the artifact group it is bound to"))
            changes.push(Object.assign({kind: "scope", id: item.artifactGroupId, filterSetId: item.entityFilterSetId}, base))
        } else if (item.artifactGroupId) changes.push(Object.assign({kind: "artifact", id: item.artifactGroupId}, base))
        else if (item.bundleGroupId && registry.has(item.bundleGroupId)) {
            for (const row of rows(BUNDLE_PERMISSION, {userGroupId: item.bundleGroupId}))
                changes.push(Object.assign({kind: "permission", id: row.userPermissionId}, base))
            for (const row of rows(BUNDLE_ARTIFACT, {userGroupId: item.bundleGroupId}))
                changes.push(Object.assign({kind: "artifact", id: row.artifactGroupId}, base))
        } else if (item.bundleGroupId) changes.push(Object.assign({kind: "bundle", id: item.bundleGroupId}, base))
        else throw new Error(ec.l10n.localize("Each grant names a permission, an artifact group or a bundle"))
    }
    const seen = new Set()
    return changes.filter(change => {
        const key = [change.kind, change.id, change.filterSetId || "", change.action].join("|")
        if (seen.has(key)) return false
        seen.add(key)
        return true
    })
}
// Each change's effect and whether the actor may make it, against the group's rows as they are.
function evaluate(group, changes, registry, privileged) {
    const sealed = sealedIds()
    const at = nowMs()
    // Check delegation only for bundles that actually register the requested permission.
    const registeredPermission = (permissionId, bundleGroupId) =>
        rows(BUNDLE_PERMISSION, {userPermissionId: permissionId}).find(
            row =>
                registry.has(row.userGroupId) &&
                (!bundleGroupId || row.userGroupId === bundleGroupId) &&
                delegable(registry.get(row.userGroupId), privileged)
        ) || null
    const mayCopy = row => eligible(registry.get(row.userGroupId), privileged) &&
        (mayCopyBinding(row, registeredFilters(row)) ?? grantGuard.mayGive(row.userGroupId))
    const registeredArtifact = (artifactGroupId, bundleGroupId) =>
        rows(BUNDLE_ARTIFACT, {artifactGroupId}).find(
            row => registry.has(row.userGroupId) && (!bundleGroupId || row.userGroupId === bundleGroupId) && mayCopy(row)
        ) || null
    const grants = rows(GRANT, {userGroupId: group.userGroupId})
    const authz = rows(AUTHZ, {userGroupId: group.userGroupId})
    return changes.map(change => {
        const result = Object.assign({}, change, {allowed: true, noChange: false, reasonCode: null, reason: null, sealed: false})
        const refuse = (reasonCode, reason) => Object.assign(result, {allowed: false, reasonCode, reason})
        if (change.kind === "bundle") return refuse("UNREGISTERED_BUNDLE", change.id + " is not a registered bundle")
        if (change.kind === "permission") {
            result.sealed = sealed.has(change.id)
            result.label = one("moqui.security.UserPermission", {userPermissionId: change.id})?.description || change.id
            const periods = grants.filter(row => row.userPermissionId === change.id)
            const thruDate = ms(change.thruDate)
            if (thruDate != null && !Number.isFinite(thruDate))
                return refuse("INVALID_PERIOD", "The permission needs a valid end date")
            if (change.action === "add") {
                const definition = registeredPermission(change.id, change.bundleGroupId)
                if (!definition)
                    return refuse("UNREGISTERED_GRANT", change.id + " is not a permission of a registered bundle you may assign")
                result.capabilityKindEnumId = definition.capabilityKindEnumId || null
                result.bundleGroupId = definition.userGroupId
                // Fill only the gap at the requested start. A scheduled successor keeps its own dates and id.
                const start = Math.max(ms(change.fromDate) ?? at, at)
                if (!Number.isFinite(start) || (thruDate != null && thruDate <= start))
                    return refuse("INVALID_PERIOD", "The permission must end after it starts")
                const window = identity.grantWindow(periods, start, thruDate)
                result.before = window ? "not granted" : "granted"
                result.after = "granted"
                if (window) Object.assign(result, window)
                else result.noChange = true
            } else {
                // Only shorten the live grant. An end date beyond its current end cannot extend it.
                const live = periods.find(row => open(row, at))
                result.before = live ? "granted" : "not granted"
                result.thruDate = Math.max(thruDate ?? at, at)
                if (!live || result.thruDate >= (ms(live.thruDate) ?? Infinity))
                    Object.assign(result, {noChange: true, after: result.before})
                else Object.assign(result, {userGroupPermissionId: live.userGroupPermissionId, after: "ended"})
            }
            if (!result.noChange && result.sealed && !ec.user.hasPermission(change.id))
                return refuse("SEALED_PERMISSION", change.id + " is sealed: only a holder of it may grant or end it")
            return result
        }
        if (change.kind === "scope")
            return evaluateScope(change, result, refuse, {registry, mayCopy, authz, changes, registeredArtifact})
        // an artifact binding: only a registered one, added or ended with the type the bundle registers, never a deny
        const definition = registeredArtifact(change.id, change.bundleGroupId)
        result.label = one("moqui.security.ArtifactGroup", {artifactGroupId: change.id})?.description || change.id
        if (!definition)
            return refuse("UNREGISTERED_GRANT", change.id + " is not an artifact binding of a registered bundle you may assign")
        result.bundleGroupId = definition.userGroupId
        result.authzTypeEnumId = definition.authzTypeEnumId
        const matching = authz.filter(
            row => row.artifactGroupId === change.id && row.authzTypeEnumId === definition.authzTypeEnumId
        )
        result.before = matching.length ? "granted" : "not granted"
        if (change.action === "add")
            Object.assign(result, matching.length ? {noChange: true, after: "granted"} : {after: "granted"})
        else Object.assign(result, matching.length ? {after: "ended"} : {noChange: true, after: "not granted"})
        return result
    })
}
// A row rule: a registered filter set bound to the group's registered binding on an artifact group. Only a set a registered
// bundle the actor may assign names for that artifact group; only on a binding of the registered type that carries no other
// (deployed) filter set; only added (removing one widens what the members read, which stays Tools').
function evaluateScope(change, result, refuse, context) {
    const set = one("moqui.security.EntityFilterSet", {entityFilterSetId: change.filterSetId})
    result.label = (set?.description || change.filterSetId) + " on " + change.id
    if (change.action === "end")
        return refuse(
            "SCOPE_REMOVAL",
            "Removing " + change.filterSetId + " would widen what the members read; an instance administrator does that in Tools"
        )
    const definition =
        rows(BUNDLE_ARTIFACT, {artifactGroupId: change.id}).find(
            row =>
                context.registry.has(row.userGroupId) &&
                (!change.bundleGroupId || row.userGroupId === change.bundleGroupId) &&
                context.mayCopy(row) &&
                registeredFilterSetIds(row).includes(change.filterSetId)
        ) || null
    if (!definition || !set)
        return refuse(
            "UNREGISTERED_SCOPE",
            change.filterSetId + " is not a row rule a registered bundle you may assign names for " + change.id
        )
    result.bundleGroupId = definition.userGroupId
    result.authzTypeEnumId = definition.authzTypeEnumId
    const bindings = context.authz.filter(
        row => row.artifactGroupId === change.id && row.authzTypeEnumId === definition.authzTypeEnumId
    )
    // a binding the same request adds (of this type: the bundle it comes from may be another, registering another type or
    // other filter sets) is bound after it is written, so the rule previewed is the rule bound
    const adding = context.changes.some(
        other =>
            other.kind === "artifact" &&
            other.id === change.id &&
            other.action === "add" &&
            context.registeredArtifact(other.id, other.bundleGroupId)?.authzTypeEnumId === definition.authzTypeEnumId
    )
    if (!bindings.length && !adding)
        return refuse("SCOPE_UNBOUND", "The group has no registered binding on " + change.id + " to bind a row rule to")
    // a binding that carries a filter set no registered bundle names for this artifact group was scoped on purpose (an
    // administrator group's active-organization rule, a client group's own): it is not completed here
    const registeredSets = new Set(
        rows(BUNDLE_ARTIFACT, {artifactGroupId: change.id})
            .filter(row => context.registry.has(row.userGroupId) && row.authzTypeEnumId === definition.authzTypeEnumId)
            .flatMap(row => registeredFilterSetIds(row))
    )
    const configured = Array.from(
        new Set(bindings.flatMap(row => filterSetIds(row.artifactAuthzId)).filter(id => !registeredSets.has(id)))
    )
    if (configured.length)
        return refuse(
            "SCOPE_CONFIGURED",
            "The group's binding on " +
                change.id +
                " carries " +
                configured.join(", ") +
                ", a row rule no registered bundle names for it; an instance administrator changes it in Tools"
        )
    const missing = bindings.filter(row => !filterSetIds(row.artifactAuthzId).includes(change.filterSetId))
    const rule = registeredFilters(definition).find(filter => filter.entityFilterSetId === change.filterSetId)
    if (missing.some(row => mayCopyBinding(row, rows(AUTHZ_FILTER, {artifactAuthzId: row.artifactAuthzId}).concat(rule)) === false))
        return refuse("SEALED_GRANT", "This row rule would grant protected organization access")
    result.before = bindings.length && !missing.length ? "bound" : "not bound"
    result.after = "bound"
    if (bindings.length && !missing.length) result.noChange = true
    return result
}
function grantPreview(p) {
    const group = one(GROUP, {userGroupId: p.userGroupId})
    if (!group) throw new Error("Group " + p.userGroupId + " is not available")
    // One registry per preview. Applying a proposal still checks against a fresh registry.
    const registry = bundles()
    const privileged = privilegedIds()
    const refusal = groupRefusal(group, registry, privileged)
    const changes = evaluate(group, requested(p, registry), registry, privileged)
    // a group the actor is in now, or from a later date, gets no permission or binding added by them: that would widen their
    // own access, which another access administrator does (SEC-ADM-90). Ending one, and a row rule (which narrows), stay
    // theirs; a member of ADMIN is exempt, and the change is marked on the audit log (applyGrants).
    if (!adminMember() && actorInGroup(group.userGroupId))
        for (const change of changes)
            if (change.allowed && !change.noChange && change.action === "add" && change.kind !== "scope")
                Object.assign(change, {
                    allowed: false,
                    reasonCode: "OWN_GROUP",
                    reason: group.userGroupId + " is a group you are in: another access administrator adds to its grants"
                })
    const memberCount = memberCounts().get(group.userGroupId) || 0
    const refusedChanges = changes.filter(change => !change.allowed)
    return {
        group,
        changes,
        memberCount,
        revision: grantRevision(group.userGroupId),
        allowed: !refusal && refusedChanges.length === 0,
        reasonCode: refusal?.reasonCode || refusedChanges[0]?.reasonCode || null,
        reason: refusal?.reason || refusedChanges[0]?.reason || null
    }
}
// preview#Grants: what the change would grant and end, for how many members, and what is refused and why; nothing is written.
function previewGrants(p) {
    requireView()
    const preview = grantPreview(p)
    const effective = preview.changes.filter(change => change.allowed && !change.noChange)
    return {
        changeList: preview.changes,
        memberCount: preview.memberCount,
        allowed: preview.allowed,
        reasonCode: preview.reasonCode,
        reason: preview.reason,
        revision: preview.revision,
        summary:
            effective.length === 0
                ? ec.l10n.localize("Nothing changes")
                : effective.filter(change => change.action === "add").length +
                  " grant(s) added and " +
                  effective.filter(change => change.action === "end").length +
                  " ended, for " +
                  preview.memberCount +
                  " current member(s)"
    }
}
// apply#Grants: the previewed change, refused as a whole when any part is refused or the grants changed since the preview (a
// group's grants are one change, previewed as one).
function applyGrants(p) {
    requireManage()
    const reason = reasonText(p)
    find(GROUP, {userGroupId: p.userGroupId}).forUpdate(true).one()
    const preview = grantPreview(p)
    if (!preview.allowed) return refused(preview.reasonCode, preview.reason, {changeList: preview.changes})
    if (!p.expectedRevision || p.expectedRevision !== preview.revision)
        return refused("REVISION_CHANGED", "The group's grants changed since the preview; preview again", {
            revision: preview.revision
        })
    const path = identity.administrationPath({})
    if (!path.allowed) return refused(path.reasonCode, path.reason)
    const groupId = preview.group.userGroupId
    const ownGroup = adminMember() && actorInGroup(groupId) && preview.changes.some(change => change.action === "add" && !change.noChange)
    auditReason(ownGroup ? ownAuditReason(reason) : reason, ["fromDate", "thruDate", "authzTypeEnumId"])
    let added = 0
    let ended = 0
    // row rules last, so one on a binding this request adds finds it
    const effective = preview.changes.filter(change => !change.noChange)
    const ordered = effective
        .filter(change => change.kind !== "scope")
        .concat(effective.filter(change => change.kind === "scope"))
    for (const change of ordered) {
        if (change.kind === "permission" && change.action === "add") {
            const value = ec.entity.makeValue(GRANT)
            value.setFields(
                {userGroupId: groupId, userPermissionId: change.id, fromDate: iso(change.fromDate), thruDate: iso(change.thruDate)},
                true,
                null,
                null
            )
            value.create()
            added++
        } else if (change.kind === "permission") {
            const value = ec.entity.makeValue(GRANT)
            value.setFields(
                {userGroupPermissionId: change.userGroupPermissionId, thruDate: iso(change.thruDate)},
                true,
                null,
                null
            )
            value.update()
            ended++
        } else if (change.kind === "scope") {
            // a binding this request added with the set already (its bundle registers it) is left as written, not counted
            let bound = false
            for (const row of rows(AUTHZ, {
                userGroupId: groupId,
                artifactGroupId: change.id,
                authzTypeEnumId: change.authzTypeEnumId
            })) {
                if (filterSetIds(row.artifactAuthzId).includes(change.filterSetId)) continue
                const filter = ec.entity.makeValue(AUTHZ_FILTER)
                const registered = one(BUNDLE_ARTIFACT_FILTER, {userGroupId: change.bundleGroupId,
                    artifactGroupId: change.id, entityFilterSetId: change.filterSetId})
                if (!registered || mayCopyBinding(row, rows(AUTHZ_FILTER, {artifactAuthzId: row.artifactAuthzId}).concat(registered)) === false)
                    throw new Error("The registered row rule is unavailable or would grant protected organization access")
                filter.setFields({artifactAuthzId: row.artifactAuthzId, entityFilterSetId: change.filterSetId,
                    applyCond: registered.applyCond}, true, null, null)
                filter.create()
                // the filter rows are not audit-logged: the bound row rule is recorded here, none before, the set after
                ec.service
                    .sync()
                    .name("create#moqui.entity.EntityAuditLog")
                    .parameters({
                        changedEntityName: AUTHZ_FILTER,
                        changedFieldName: "entityFilterSetId",
                        pkPrimaryValue: row.artifactAuthzId,
                        pkSecondaryValue: change.filterSetId,
                        oldValueText: null,
                        newValueText: change.filterSetId,
                        changedDate: ec.user.nowTimestamp,
                        changedByUserId: ec.user.userId,
                        changeReason: reason || "Row rule " + change.filterSetId + " bound to " + change.id + " of " + groupId
                    })
                    .disableAuthz()
                    .call()
                bound = true
            }
            if (bound) added++
        } else if (change.action === "add") {
            const definition = one(BUNDLE_ARTIFACT, {userGroupId: change.bundleGroupId, artifactGroupId: change.id})
            const filters = registeredFilters(definition)
            if (mayCopyBinding(definition, filters) === false) throw new Error("Protected organization access cannot be delegated")
            const value = ec.entity.makeValue(AUTHZ)
            value.setFields(
                {
                    userGroupId: groupId,
                    artifactGroupId: change.id,
                    authzTypeEnumId: definition.authzTypeEnumId || "AUTHZT_ALLOW",
                    authzActionEnumId: definition.authzActionEnumId || "AUTHZA_ALL"
                },
                true,
                null,
                null
            )
            value.setSequencedIdPrimary()
            value.create()
            for (const {entityFilterSetId, applyCond} of filters) {
                const filter = ec.entity.makeValue(AUTHZ_FILTER)
                filter.setFields({artifactAuthzId: value.artifactAuthzId, entityFilterSetId, applyCond}, true, null, null)
                filter.create()
            }
            added++
        } else {
            for (const row of rows(AUTHZ, {
                userGroupId: groupId,
                artifactGroupId: change.id,
                authzTypeEnumId: change.authzTypeEnumId
            })) {
                find(AUTHZ_FILTER, {artifactAuthzId: row.artifactAuthzId}).deleteAll()
                find(AUTHZ, {artifactAuthzId: row.artifactAuthzId}).deleteAll()
                // the audit log keeps no delete, so the removed binding is recorded here: its type before, none after
                ec.service
                    .sync()
                    .name("create#moqui.entity.EntityAuditLog")
                    .parameters({
                        changedEntityName: AUTHZ,
                        changedFieldName: "authzTypeEnumId",
                        pkPrimaryValue: row.artifactAuthzId,
                        oldValueText: row.authzTypeEnumId,
                        newValueText: null,
                        changedDate: ec.user.nowTimestamp,
                        changedByUserId: ec.user.userId,
                        changeReason: reason || "Artifact binding " + change.id + " of " + groupId + " ended"
                    })
                    .disableAuthz()
                    .call()
            }
            ended++
        }
    }
    return {applied: true, added, ended, revision: grantRevision(groupId), changeList: preview.changes}
}

// ===== preferences =====
// A registered preference key's value type (its optionValue): indicator, number or text.
function preferenceType(key) {
    const type = String(key?.optionValue || "").toLowerCase()
    return ["indicator", "number", "boolean"].includes(type) ? type : "text"
}
// store#GroupPreference: a group's default for a registered preference key (a UserPreferenceKey), typed by the key; an empty
// value removes the default.
function storeGroupPreference(p) {
    requireManage()
    const reason = reasonText(p)
    const group = one(GROUP, {userGroupId: p.userGroupId})
    const refusal = groupRefusal(group)
    if (refusal) return refused(refusal.reasonCode, refusal.reason)
    const key = one("moqui.basic.Enumeration", {enumId: p.preferenceKey})
    if (key?.enumTypeId !== "UserPreferenceKey")
        return refused("UNREGISTERED_PREFERENCE", (p.preferenceKey || "The key") + " is not a registered preference key")
    const existing = find(PREFERENCE, {userGroupId: group.userGroupId, preferenceKey: key.enumId}).forUpdate(true).one()
    if (existing && (!p.expectedRevision || p.expectedRevision !== stamp(existing)))
        return refused("REVISION_CHANGED", "The preference changed since you read it; reload it", {revision: stamp(existing)})
    const valueText = p.preferenceValue == null ? "" : String(p.preferenceValue).trim()
    const type = preferenceType(key)
    if (valueText) {
        if (type === "indicator" && !["Y", "N"].includes(valueText)) throw new Error(key.enumId + " takes Y or N")
        if (type === "boolean" && !["true", "false"].includes(valueText)) throw new Error(key.enumId + " takes true or false")
        if (type === "number" && !Number.isFinite(Number(valueText))) throw new Error(key.enumId + " takes a number")
        if (valueText.length > 4000) throw new Error(ec.l10n.localize("A preference value is at most 4000 characters"))
    }
    const priority =
        p.groupPriority != null && p.groupPriority !== "" ? Number(p.groupPriority) : (existing?.groupPriority ?? null)
    if (priority != null && !Number.isInteger(priority)) throw new Error(ec.l10n.localize("The priority is a whole number"))
    auditReason(reason, ["preferenceValue"])
    const fields = {userGroupId: group.userGroupId, preferenceKey: key.enumId}
    if (!valueText) {
        if (existing) {
            find(PREFERENCE, fields).deleteAll()
            ec.service
                .sync()
                .name("create#moqui.entity.EntityAuditLog")
                .parameters({
                    changedEntityName: PREFERENCE,
                    changedFieldName: "preferenceValue",
                    pkPrimaryValue: group.userGroupId,
                    pkSecondaryValue: key.enumId,
                    oldValueText: existing.preferenceValue,
                    newValueText: null,
                    changedDate: ec.user.nowTimestamp,
                    changedByUserId: ec.user.userId,
                    changeReason: reason
                })
                .disableAuthz()
                .call()
        }
        return {applied: true, revision: null}
    }
    const value = ec.entity.makeValue(PREFERENCE)
    value.setFields(Object.assign({}, fields, {preferenceValue: valueText, groupPriority: priority}), true, null, null)
    if (existing) value.update()
    else value.create()
    return {applied: true, revision: stamp(one(PREFERENCE, fields))}
}

// ===== grant proposals (P4) =====
// A grant proposal (impl-admin §4, F11): the registered bundles an app supplies for an account it provisions (a staff account,
// later an accepted invitation or an SSO role map), checked here so the layer that provisions (Mantle) names no app group. Each
// bundle by the delegation rules of store#Membership, for the actor: registered (never a custom or unregistered group), its
// delegable permission held, a privileged group only by a member, no sealed grant carried to a non-holder. An identity
// operator (ADMIN_IDENTITY_MANAGE) proposes as an access administrator does; neither widens what the actor could assign.
function requireProposalView() {
    signedIn()
    if (![VIEW, MANAGE, "ADMIN_IDENTITY_VIEW", "ADMIN_IDENTITY_MANAGE"].some(permission => ec.user.hasPermission(permission)))
        throw new Error(VIEW + " or ADMIN_IDENTITY_VIEW is required")
}
function proposalBundles(p) {
    const ids = Array.from(
        new Set(
            Array.from(p.bundleGroupIdList || [])
                .map(text)
                .filter(Boolean)
        )
    )
    if (!ids.length) throw new Error(ec.l10n.localize("Name the bundles to propose"))
    const registry = bundles()
    const privileged = privilegedIds()
    const sealed = sealedIds()
    return ids.map(groupId => {
        const group = one(GROUP, {userGroupId: groupId})
        const bundle = registry.get(groupId)
        const out = {
            bundleGroupId: groupId,
            appName: bundle?.appName || "",
            description: bundle?.description || group?.description || ""
        }
        if (!group || !bundle)
            return Object.assign(out, {
                allowed: false,
                reasonCode: "UNREGISTERED_BUNDLE",
                reason: groupId + " is not a registered bundle; a proposal names registered bundles only"
            })
        const refusal = groupRefusal(group, registry, privileged)
        if (refusal) return Object.assign(out, {allowed: false}, refusal)
        const carried = Array.from(
            new Set(
                rows(GRANT, {userGroupId: groupId})
                    .filter(
                        row => current(row) && sealed.has(row.userPermissionId) && !ec.user.hasPermission(row.userPermissionId)
                    )
                    .map(row => row.userPermissionId)
            )
        )
        if (carried.length)
            return Object.assign(out, {
                allowed: false,
                reasonCode: "SEALED_PERMISSION",
                reason: groupId + " grants " + carried.join(", ") + ", sealed: only a holder may give its membership"
            })
        return Object.assign(out, {allowed: true, reasonCode: null, reason: null})
    })
}
// check#GrantProposal: each bundle of a proposal, allowed or refused with its reason; nothing written.
function checkGrantProposal(p) {
    requireProposalView()
    const bundleList = proposalBundles(p)
    const first = bundleList.find(row => !row.allowed)
    return {allowed: !first, reasonCode: first?.reasonCode || null, reason: first?.reason || null, bundleList}
}
// apply#GrantProposal: the memberships of a checked proposal for one account, from fromDate (now when empty), each a dated
// row written with authorization on (the EECAs decide each); refused whole when any bundle is refused, and a bundle the
// account is already a member of now is left as it is.
function applyGrantProposal(p) {
    signedIn()
    if (!ec.user.hasPermission(MANAGE) && !ec.user.hasPermission("ADMIN_IDENTITY_MANAGE"))
        throw new Error(MANAGE + " or ADMIN_IDENTITY_MANAGE is required")
    const reason = reasonText(p)
    const account = text(p.userId) ? one("moqui.security.UserAccount", {userId: text(p.userId)}) : null
    if (!account) return refused("USER_UNAVAILABLE", "User " + text(p.userId) + " is not available")
    // an identity operator (ADMIN_IDENTITY_MANAGE, not sealed) gives bundles to others, never to their own account: that
    // would widen their own access, which only an access administrator does (SEC-ADM-06)
    if (account.userId === ec.user.userId && !ec.user.hasPermission(MANAGE))
        return refused("OWN_ACCOUNT", "Your own memberships are changed by an access administrator (" + MANAGE + ")")
    const bundleList = proposalBundles(p)
    const first = bundleList.find(row => !row.allowed)
    if (first) return refused(first.reasonCode, first.reason, {bundleList})
    const now = nowMs()
    const fromDate = p.fromDate != null && p.fromDate !== "" ? ms(p.fromDate) : now
    if (!Number.isFinite(fromDate) || fromDate < now - 60000) throw new Error(ec.l10n.localize("A proposal's memberships start now or later"))
    const periodOf = groupId => identity.grantWindow(rows(MEMBER, {userGroupId: groupId, userId: account.userId}), fromDate)
    // an access administrator's own account: not a privileged bundle (SEC-ADM-90), nor, for the period it would add, one that
    // loosens their sign-in rules
    for (const row of bundleList) {
        const period = periodOf(row.bundleGroupId)
        const own = period ? ownJoinRefusal(account, row.bundleGroupId, period.fromDate, period.thruDate)
            : ownPrivilegedRefusal(account, row.bundleGroupId)
        if (own) return refused(own.reasonCode, own.reason, {bundleList})
    }
    const added = []
    auditReason(account.userId === ec.user.userId && adminMember() ? ownAuditReason(reason) : reason, ["fromDate", "thruDate"])
    for (const row of bundleList) {
        const principal = {userGroupId: row.bundleGroupId, userId: account.userId}
        const period = periodOf(row.bundleGroupId)
        if (!period) continue
        const value = ec.entity.makeValue(MEMBER)
        value.setFields({...principal, fromDate: iso(fromDate), thruDate: iso(period.thruDate)}, true, null, null)
        value.create()
        added.push(row.bundleGroupId)
    }
    return {applied: true, reasonCode: null, reason: null, addedGroupIds: added, bundleList}
}

const operations = {
    checkGrantProposal,
    applyGrantProposal,
    findGroups,
    getGroup,
    createGroup,
    storeGroup,
    storeMembership,
    endMembership,
    previewGrants,
    applyGrants,
    storeGroupPreference
}
// What AccessCapabilities.js (the matrix, the scope rules and the review) and AccessMatrix.js (the matrix as a screen shows and
// changes it) share with these services.
const lib = {
    proposalBundles,
    validIpAllowed,
    find,
    identity,
    rows,
    one,
    map,
    ms,
    text,
    open,
    current,
    stamp,
    nowMs,
    requireView,
    requireManage,
    bundles,
    delegable,
    privilegedIds,
    sealedIds,
    sensitiveBundle,
    adminMember,
    ownRulesRefusal,
    ownAddressesLoosened,
    ownAddressReason,
    isCustom,
    purposes,
    groupRefusal,
    bundleContext,
    listContext,
    groupSummary,
    grantRevision,
    filterSetIds,
    registeredFilterSetIds,
    userLabel
}
;({
    execute: (op, parameters) => {
        if (!operations[op]) throw new Error("Unknown access operation " + op)
        return operations[op](parameters)
    },
    lib
})
