// The public file links an account made (ResourceShare isLink), for whoever manages accounts:
// org.moqui.admin.IdentityServices.find#AccountFileLinks and end#AccountFileLinks. Disabling an account leaves its file
// links working, since others may rely on what was shared, so an administrator sees which are open and ends one or all. A
// link is named by its share, never by its token: only the token's hash is kept, and that is not answered either.
const {find, one, text, unique} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const {auditRow} = ec.resource.script("component://framework/service/org/moqui/admin/ConfigurationLib.js")
const SHARE = "moqui.resource.ResourceShare"
const ACCOUNT = "moqui.security.UserAccount"
const LISTED = 200
const millis = value => (value == null || value === "" ? null : value instanceof Date ? value.getTime() : Number(value))

// The account asked for: the caller's own, or another one when the caller holds the permission.
function target(p, permission) {
    const me = ec.user.userId
    if (!me) throw new Error(ec.l10n.localize("Sign in to see file links"))
    const userId = text(p.userId) || me
    if (userId !== me && !ec.user.hasPermission(permission))
        throw new Error(permission + " is required for another user's account")
    return {userId, own: userId === me}
}

// The links userId made that are not revoked or past their end.
function openLinks(userId) {
    const conditions = ec.entity.conditionFactory
    return find(SHARE)
        .condition({createdByUserId: userId, isLink: "Y", revokedDate: null})
        .condition(
            conditions.makeCondition(
                [
                    conditions.makeCondition("expireDate", "equals", null),
                    conditions.makeCondition("expireDate", "greater", ec.user.nowTimestamp)
                ],
                "or"
            )
        )
}

function findLinks(p) {
    const {userId} = target(p, "ADMIN_IDENTITY_VIEW")
    const links = Array.from(openLinks(userId).orderBy("-createdDate").limit(LISTED).list())
    const driveIds = unique(links.map(link => link.driveId))
    const drives = driveIds.length
        ? Array.from(find("moqui.resource.ResourceDrive").condition("driveId", "in", driveIds).selectField("driveId,driveName").list())
        : []
    const driveNames = new Map(drives.map(drive => [drive.driveId, drive.driveName]))
    return {
        fileLinkCount: links.length < LISTED ? links.length : openLinks(userId).count(),
        fileLinkList: links.map(link => ({
            shareId: link.resourceShareId,
            driveId: link.driveId,
            driveName: driveNames.get(link.driveId) || link.driveId,
            path: link.path || "",
            isDirectory: link.isDirectory === "Y",
            linkLabel: link.linkLabel || "",
            permissionEnumId: link.permissionEnumId,
            hasPassword: link.passwordHash != null,
            createdDate: millis(link.createdDate),
            expireDate: millis(link.expireDate),
            openedCount: Number(link.openedCount || 0),
            lastOpenedDate: millis(link.lastOpenedDate)
        }))
    }
}

function endLinks(p) {
    const {userId, own} = target(p, "ADMIN_IDENTITY_MANAGE")
    const shareIds = unique(Array.from(p.shareIdList || []).map(text))
    if (!shareIds.length && !p.allLinks) throw new Error(ec.l10n.localize("Name the file links to end"))
    if (!own) {
        if (!one(ACCOUNT, {userId})) throw new Error("User " + userId + " is not available")
        const held = ec.user.heldBeyond(userId)
        if (held) throw new Error(held + ": its file links are not yours to end")
        // as for another account's sessions and credentials, the administrator's sign-in in the last five minutes
        const recent = ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent
        if (!recent) return {endedCount: 0, reasonCode: "reauthRequired"}
    }
    const links = openLinks(userId)
    const now = ec.user.nowTimestamp
    let endedCount = 0
    for (const link of Array.from((p.allLinks ? links : links.condition("resourceShareId", "in", shareIds)).list())) {
        link.set("revokedDate", now)
        link.update()
        endedCount++
    }
    if (endedCount && !own)
        auditRow(ACCOUNT, "fileLinks", userId, null, null, endedCount + " public file links ended", text(p.reason).slice(0, 255) || null)
    return {endedCount, reasonCode: null}
}

const actions = {findLinks, endLinks}
;({execute: (action, parameters) => actions[action](parameters)})
