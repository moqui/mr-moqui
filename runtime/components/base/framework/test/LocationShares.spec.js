// Shared live location (plans/archive/Location-Sharing.md §3.2, LL1; org.moqui.maps.LocationServices, LocationShares.js), by
// the grants of data/MapsLocationData.xml with authorization on: a share is read and pushed to its current audience
// only, a group member taken out loses it at the next read, and a membership added or reopened after the owner added
// the group (with a caller's dates and stamp, backdated, an ended row reopened, an ended row and a new one, a member
// removed and added again) gives nothing until the owner adds it again, which names and tells only the people it lets
// in, never one who blocked the owner; a blocked user and an audience or a share count past its limit are
// refused, on update too; an ended share shows nothing and its latest position is cleaned, a trail is kept only when
// chosen and deleted or purged, only the owner reports, at most one a min-interval-seconds, a device clock ahead and a
// time before the share told apart, an approximate share's cell (one fixed grid, the same for two shares, kept through
// jitter at a line, its accuracy 1000 m or the device's rounded up, its time to the minute) made before it is stored or
// sent, an ADMIN reads nothing of another's, the audit rows hold no position, and a link's token is returned once with
// only its digest kept; the owner's lock row is made on first use, and a group of more than four times the audience cap
// is refused before its snapshot is written (the LL1 review); and the effective configuration's locationShares (LL2, Maps
// › Browse) hold the owner's own share and the audience's, nobody else's; a share started on a device (LL3, §3.4) takes
// that device's reports only, another device or a browser is refused as OTHER_DEVICE, Send from here and Send from this
// device move it, the app's reportClientLocation and stopClientLocation take it, and the device key's renewal keeps it; and
// over XMPP (LL5, §3.6) an XMPP client's position feeds only a share whose owner turned on takeXmppLocation (which raises
// the audience version), and goes to its XMPP contacts alone, never its users, groups, link, latest or trail; each share's
// report reaches those contacts, rounded when approximate, a contact added later only from then on and told, an end and
// a revoke as an empty item. It
// deletes its test memberships and stops its shares in cleanup, so it runs again on --db existing.
// Run: ./moq test framework --spec LocationShares
const S = "org.moqui.maps.LocationServices."
const A = "LOC_SHARE_A"
const B = "LOC_SHARE_B"
const C = "LOC_SHARE_C"
// D: a member of the group from before the share; F: an ended member whose row is reopened; G: an ended member given a
// new row
const D = "LOC_SHARE_D"
const F = "LOC_SHARE_F"
const G = "LOC_SHARE_G"
// H: added after the share with a caller's fromDate and lastUpdatedStamp of a day before; I: a member who blocked A
const H = "LOC_SHARE_H"
const I = "LOC_SHARE_I"
// J: in no group, for the audit feature's revoked entry
const J = "LOC_SHARE_J"
const USERS = [A, B, C, D, F, G, H, I, J]
const GROUP = "LOC_SHARE_GROUP"
const OTHER_GROUP = "LOC_SHARE_OTHER"
// a group of five current members, for the cap checked before a group's snapshot
const BIG_GROUP = "LOC_SHARE_BIG"
const MINUTE = 60000
const HOUR = 3600000
const DAY = 86400000
const shared = {}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => (userId === "EX_JOHN_DOE" ? "john.doe" : userId.toLowerCase().replace(/_/g, "."))
// a call as the user, with authorization on: its results, and its errors as text; a service of LocationServices unless
// another prefix is given
function as(userId, verbNoun, parameters, prefix) {
    ec.user.internalLoginUser(username(userId))
    ec.artifactExecution.enableAuthz()
    let out = {}
    let thrown = ""
    try {
        out =
            ec.service
                .sync()
                .name((prefix || S) + verbNoun)
                .parameters(parameters || {})
                .call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setAll(fields).createOrUpdate())
const rows = (entity, fields) => sys(() => Array.from(ec.entity.find(entity).condition(fields).list()))
const latestOf = shareId => sys(() => ec.entity.find("moqui.maps.LocationLatest").condition("locationShareId", shareId).one())
const trailCount = shareId => sys(() => ec.entity.find("moqui.maps.LocationTrailPoint").condition("locationShareId", shareId).count())
// time moves forward only: each step past the rate limit's interval
const at = millis => ec.user.setEffectiveTime(millis)
const later = millis => {
    shared.now += millis
    at(shared.now)
    return shared.now
}
const toUser = userId => ({audienceTypeEnumId: "LsaUser", userId})
const toGroup = userGroupId => ({audienceTypeEnumId: "LsaUserGroup", userGroupId})
const CELL = 0.01
const report = (shareId, latitude, longitude, extra) =>
    as(A, "report#Position", Object.assign({shareId, latitude, longitude, observedDate: new Date(shared.now)}, extra || {}))
const capture = () => ec.factory.getTool("NotificationCapture")
const pushes = shareId =>
    capture()
        .getMessages("locationShare:" + shareId)
        .map(row =>
            Object.assign(
                {userIds: Array.from(row.userIds || [])},
                typeof row.message === "string" ? JSON.parse(row.message) : row.message
            )
        )
const sharedWith = userId => Array.from(as(userId, "find#SharedWithMe").shareList || [])
// the run with blocker having blocked A in chat (ChatUserBlock), then the block taken off
function blockedBy(blocker, run) {
    make("moqui.chat.ChatUserBlock", {userId: blocker, blockedUserId: A, blockedDate: new Date(shared.now)})
    try {
        return run()
    } finally {
        sys(() => ec.entity.find("moqui.chat.ChatUserBlock").condition({userId: blocker, blockedUserId: A}).deleteAll())
    }
}

spec({
    stepwise: true,
    setupSpec() {
        shared.now = Math.floor(Date.now() / 1000) * 1000
        at(shared.now)
        sys(() => {
            for (const userId of USERS) {
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() === 0)
                    ec.entity
                        .makeValue("moqui.security.UserAccount")
                        .setAll({userId, username: username(userId), userFullName: "Loc " + userId.slice(10), disabled: "N"})
                        .create()
            }
            // B has a time zone this server does not know, stored past the rule that refuses it: they are told all the same
            const wasOff = ec.artifactExecution.disableEntityEca()
            const account = ec.entity.find("moqui.security.UserAccount").condition("userId", B).one()
            account.set("timeZone", "Nowhere/Land")
            account.update()
            if (!wasOff) ec.artifactExecution.enableEntityEca()
        })
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Location shares spec"})
        make("moqui.security.UserGroup", {userGroupId: OTHER_GROUP, description: "Location shares spec, without A"})
        for (const userId of [A, B, D, I])
            make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate: new Date(shared.now - DAY)})
        make("moqui.chat.ChatUserBlock", {userId: I, blockedUserId: A, blockedDate: new Date(shared.now)})
        for (const userId of [F, G])
            make("moqui.security.UserGroupMember", {
                userGroupId: GROUP,
                userId,
                fromDate: new Date(shared.now - 2 * DAY),
                thruDate: new Date(shared.now - DAY)
            })
        make("moqui.security.UserGroupMember", {userGroupId: OTHER_GROUP, userId: C, fromDate: new Date(shared.now - DAY)})
        capture().enable()
        capture().clear()
    },
    cleanupSpec() {
        capture().disable()
        capture().clear()
        // the spec's shares stopped and its test memberships removed, so a run on --db existing starts clean
        for (const share of Array.from(as(A, "find#MyShares").shareList || [])) as(A, "stop#Share", {shareId: share.shareId})
        sys(() =>
            ec.entity
                .find("moqui.security.UserGroupMember")
                .condition("userGroupId", "in", [GROUP, OTHER_GROUP, BIG_GROUP])
                .condition("userId", "in", USERS)
                .deleteAll()
        )
        sys(() =>
            ec.entity.find("moqui.chat.ChatUserBlock").condition("userId", "in", [D, I]).condition("blockedUserId", A).deleteAll()
        )
        ec.user.logoutUser()
    }
})

feature(
    "a share is read by its audience alone and pushed to it alone; another person, an ADMIN too, reads nothing and may not report",
    {
        when() {
            const made = as(A, "create#Share", {
                audienceList: [toUser(B)],
                thruDate: new Date(shared.now + 2 * HOUR),
                label: "Alex"
            })
            shared.first = made.shareId
            const reported = report(made.shareId, "40.745210", "-111.875", {accuracy: "12", heading: "90", speed: "1.5"})
            const byB = as(B, "report#Position", {shareId: made.shareId, latitude: "1", longitude: "2"})
            const told = capture()
                .getMessages("LocationShared")
                .filter(row => (typeof row.message === "string" ? JSON.parse(row.message) : row.message).shareId === made.shareId)
            return {
                made,
                reported,
                byB,
                told,
                pushed: pushes(made.shareId).filter(one => one.event === "position"),
                seen: sharedWith(B).find(row => row.shareId === made.shareId),
                byC: sharedWith(C).filter(row => row.shareId === made.shareId).length,
                getC: as(C, "get#Share", {shareId: made.shareId}).reasonCode,
                getAdmin: as("EX_JOHN_DOE", "get#Share", {shareId: made.shareId}).reasonCode,
                byAdmin: sharedWith("EX_JOHN_DOE").filter(row => row.shareId === made.shareId).length,
                stopAdmin: as("EX_JOHN_DOE", "stop#Share", {shareId: made.shareId}).reasonCode,
                generic: WebUtilities.isRestrictedGenericEntity("moqui.maps.LocationLatest"),
                latest: latestOf(made.shareId),
                refused: {
                    self: as(A, "create#Share", {audienceList: [toUser(A)], thruDate: new Date(shared.now + HOUR)}).reasonCode,
                    nobody: as(A, "create#Share", {
                        audienceList: [toUser("LOC_SHARE_NOBODY")],
                        thruDate: new Date(shared.now + HOUR)
                    }).reasonCode,
                    tooLong: as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + 25 * HOUR)})
                        .reasonCode,
                    blocked: blockedBy(
                        C,
                        () => as(A, "create#Share", {audienceList: [toUser(C)], thruDate: new Date(shared.now + HOUR)}).reasonCode
                    ),
                    tooLarge: withConf(
                        "location@max-audience",
                        1,
                        () =>
                            as(A, "create#Share", {audienceList: [toUser(B), toUser(C)], thruDate: new Date(shared.now + HOUR)})
                                .reasonCode
                    ),
                    tooMany: withConf(
                        "location@max-active-shares",
                        1,
                        () => as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).reasonCode
                    )
                }
            }
        },
        then({made, reported, byB, told, pushed, seen, byC, getC, getAdmin, byAdmin, stopAdmin, generic, latest, refused}) {
            made.errors == ""
            reported.statusCode == 200
            told.length == 1
            told[0].userIds.join() == B
            String(told[0].title).startsWith("Loc A shares their location with you until ")
            pushed.length == 1
            pushed[0].userIds.join() == B
            pushed[0].latitude == 40.74521
            seen.ownerName == "Loc A"
            seen.latest.latitude == 40.74521
            seen.latest.accuracy == 12
            byC == 0
            getC == "SHARE_NOT_FOUND"
            getAdmin == "SHARE_NOT_FOUND"
            byAdmin == 0
            stopAdmin == "SHARE_NOT_FOUND"
            generic == true
            byB.statusCode == 404
            byB.reasonCode == "SHARE_NOT_FOUND"
            latest.latitude == 40.74521
            refused.self == "BAD_AUDIENCE"
            refused.nobody == "USER_NOT_FOUND"
            refused.tooLong == "TOO_LONG"
            refused.blocked == "USER_NOT_FOUND"
            refused.tooLarge == "AUDIENCE_TOO_LARGE"
            refused.tooMany == "TOO_MANY_SHARES"
        }
    }
)

feature(
    "a group's member reads it while in the group and taken out of it reads nothing; a membership added or reopened after the share gets nothing until the owner adds the group again, which names whom it lets in",
    {
        when() {
            const refused = {
                notMine: as(A, "create#Share", {
                    audienceList: [{audienceTypeEnumId: "LsaUserGroup", userGroupId: OTHER_GROUP}],
                    thruDate: new Date(shared.now + HOUR)
                }).reasonCode,
                everyone: as(A, "create#Share", {
                    audienceList: [{audienceTypeEnumId: "LsaUserGroup", userGroupId: "ALL_USERS"}],
                    thruDate: new Date(shared.now + HOUR)
                }).reasonCode
            }
            const shareId = as(A, "create#Share", {
                audienceList: [{audienceTypeEnumId: "LsaUserGroup", userGroupId: GROUP}],
                thruDate: new Date(shared.now + HOUR)
            }).shareId
            later(6000)
            report(shareId, "45.5", "-122.6")
            const before = {
                listed: sharedWith(B).filter(row => row.shareId === shareId).length,
                pushedToB: pushes(shareId).filter(one => one.event === "position" && one.userIds.includes(B)).length
            }
            sys(() =>
                ec.entity
                    .find("moqui.security.UserGroupMember")
                    .condition({userGroupId: GROUP, userId: B})
                    .updateAll({thruDate: new Date(shared.now - 1000)})
            )
            // after A added the group: C added with a start backdated before the share, F's ended row reopened, and G's
            // ended row left with a new current row; none of them is let in
            later(1000)
            make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: C, fromDate: new Date(shared.now - DAY)})
            sys(() =>
                ec.entity
                    .find("moqui.security.UserGroupMember")
                    .condition({userGroupId: GROUP, userId: F})
                    .updateAll({thruDate: null})
            )
            make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: G, fromDate: new Date(shared.now - HOUR)})
            // H with the dates and stamp a System › Access post may give: a start and a lastUpdatedStamp a day before
            // the share
            make("moqui.security.UserGroupMember", {
                userGroupId: GROUP,
                userId: H,
                fromDate: new Date(shared.now - DAY),
                lastUpdatedStamp: new Date(shared.now - DAY)
            })
            // Even a replacement using the exact start and explicit id of B's deleted period needs a new snapshot.
            later(1000)
            const membership = "moqui.security.UserGroupMember"
            const prior = rows(membership, {userGroupId: GROUP, userId: B})[0]
            const userGroupMemberId = prior.userGroupMemberId
            sys(() => ec.entity.find(membership).condition("userGroupMemberId", userGroupMemberId).deleteAll())
            make(membership, {userGroupMemberId, userGroupId: GROUP, userId: B, fromDate: prior.fromDate})
            later(6000)
            const second = report(shareId, "45.6", "-122.6")
            const removed = {
                listed: sharedWith(B).filter(row => row.shareId === shareId).length,
                got: as(B, "get#Share", {shareId}).reasonCode,
                pushed: pushes(shareId).filter(one => one.event === "position" && one.userIds.includes(B)).length
            }
            const late = [C, F, G, H, I].map(userId => ({
                listed: sharedWith(userId).filter(row => row.shareId === shareId).length,
                got: as(userId, "get#Share", {shareId}).reasonCode,
                pushed: pushes(shareId).filter(one => one.userIds.includes(userId)).length
            }))
            // the audience cap holds on an update and on a group added again
            const capped = {
                user: withConf(
                    "location@max-audience",
                    1,
                    () => as(A, "update#Share", {shareId, addAudienceList: [toUser(B)]}).reasonCode
                ),
                group: withConf(
                    "location@max-audience",
                    2,
                    () => as(A, "update#Share", {shareId, addAudienceList: [toGroup(GROUP)]}).reasonCode
                )
            }
            // the owner adds the group again: B, C, F, G and H are let in, named to the owner and told; D, reached
            // until now but blocking A since, is left out and told; I, who blocked A from the start, is never reached
            // D blocks A first: the re-add leaves D out and tells D so
            later(1000)
            make("moqui.chat.ChatUserBlock", {userId: D, blockedUserId: A, blockedDate: new Date(shared.now)})
            const readded = as(A, "update#Share", {shareId, addAudienceList: [toGroup(GROUP)]})
            sys(() => ec.entity.find("moqui.chat.ChatUserBlock").condition({userId: D, blockedUserId: A}).deleteAll())
            later(6000)
            report(shareId, "45.7", "-122.6")
            const told = userId =>
                capture()
                    .getMessages("LocationShared")
                    .filter(
                        row =>
                            row.userIds.includes(userId) &&
                            (typeof row.message === "string" ? JSON.parse(row.message) : row.message).shareId === shareId
                    ).length
            const restamp = sys(() =>
                Array.from(
                    ec.entity
                        .find("moqui.entity.EntityAuditLog")
                        .condition({
                            pkPrimaryValue: shareId,
                            changedEntityName: "moqui.maps.LocationShareAudience",
                            changedFieldName: "fromDate"
                        })
                        .list()
                )
            )
            return {
                refused,
                before,
                second,
                late,
                capped,
                readded,
                addedIds: Array.from(readded.addedUserList || [])
                    .map(row => row.userId)
                    .sort()
                    .join(),
                addedNames: Array.from(readded.addedUserList || [])
                    .map(row => row.userName)
                    .sort()
                    .join(),
                ownerPush: pushes(shareId).filter(one => one.event === "changed" && one.userIds.join() === A && one.addedUserList)
                    .length,
                removed,
                toldNew: [C, F, G, H].map(told),
                toldB: told(B),
                toldD: told(D),
                toldI: told(I),
                readsNew: [B, C, F, G, H].map(userId => sharedWith(userId).filter(row => row.shareId === shareId).length),
                readsI: sharedWith(I).filter(row => row.shareId === shareId).length,
                droppedD: pushes(shareId).filter(one => one.event === "revoked" && one.userIds.join() === D).length,
                readsD: sharedWith(D).filter(row => row.shareId === shareId).length,
                pushedToC: pushes(shareId).filter(one => one.event === "position" && one.userIds.includes(C)).length,
                restamps: restamp.filter(row => row.oldValueText != null).length
            }
        },
        then({
            refused,
            before,
            second,
            late,
            capped,
            readded,
            addedIds,
            addedNames,
            ownerPush,
            removed,
            toldNew,
            toldB,
            toldD,
            toldI,
            readsNew,
            readsI,
            droppedD,
            readsD,
            pushedToC,
            restamps
        }) {
            refused.notMine == "GROUP_NOT_ALLOWED"
            refused.everyone == "GROUP_NOT_ALLOWED"
            before.listed == 1
            before.pushedToB == 1
            second.statusCode == 200
            removed.listed == 0
            removed.got == "SHARE_NOT_FOUND"
            removed.pushed == 1
            late.every(one => one.listed === 0 && one.got === "SHARE_NOT_FOUND" && one.pushed === 0)
            capped.user == "AUDIENCE_TOO_LARGE"
            capped.group == "AUDIENCE_TOO_LARGE"
            readded.errors == ""
            addedIds == [B, C, F, G, H].sort().join()
            addedNames == "Loc B,Loc C,Loc F,Loc G,Loc H"
            ownerPush == 1
            toldNew.every(count => count === 1)
            toldB == 2
            toldD == 1
            toldI == 0
            readsNew.every(count => count === 1)
            readsI == 0
            droppedD == 1
            readsD == 0
            pushedToC == 1
            restamps == 1
        }
    }
)

feature("at most one report a min-interval-seconds; a device clock ahead and a time before the share are told apart", {
    when() {
        const shareId = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
        later(1000)
        const first = report(shareId, "40.7", "-111.8")
        later(1000)
        const soon = report(shareId, "40.7", "-111.8")
        later(5000)
        const after = report(shareId, "40.7", "-111.8")
        later(5000)
        const ahead = report(shareId, "40.7", "-111.8", {observedDate: new Date(shared.now + 2 * MINUTE)})
        const before = report(shareId, "40.7", "-111.8", {observedDate: new Date(shared.now - HOUR)})
        return {first, soon, after, ahead, before}
    },
    then({first, soon, after, ahead, before}) {
        first.statusCode == 200
        soon.statusCode == 429
        soon.reasonCode == "RATE_LIMITED"
        soon.retryAfterSeconds == 4
        after.statusCode == 200
        ahead.statusCode == 409
        ahead.reasonCode == "CLOCK_AHEAD"
        ahead.errors == ""
        before.statusCode == 400
        before.reasonCode == "BEFORE_SHARE"
    }
})

feature(
    "an approximate share is its cell of about 1 km on one fixed grid, kept through jitter at a cell line for the person across their shares, its time to the minute, before it is stored or sent",
    {
        when() {
            const shareId = as(A, "create#Share", {
                audienceList: [toUser(B)],
                thruDate: new Date(shared.now + HOUR),
                precisionEnumId: "LspApproximate"
            }).shareId
            later(1000)
            const observed = shared.now
            const first = report(shareId, "40.745210", "-111.875", {accuracy: "8", heading: "180", speed: "3"})
            const stored = latestOf(shareId)
            const cell = {latitude: Number(String(stored.latitude)), longitude: Number(String(stored.longitude))}
            later(1000)
            const soon = report(shareId, "40.745210", "-111.875")
            // jitter just past the cell's lines on either side keeps the cell; a fix well inside the next one moves it
            const jitter = []
            for (const rows of [0.6, -0.6, 0.6]) {
                later(MINUTE)
                report(shareId, String(cell.latitude + rows * CELL), String(cell.longitude))
                jitter.push(Number(String(latestOf(shareId).latitude)))
            }
            // a second approximate share of A, started while the first holds its cell, reports a fix just past the
            // line: the same cell, the person's and not the share's, and the device's accuracy rounded up to the next
            // 1000
            const otherId = as(A, "create#Share", {
                audienceList: [toUser(B)],
                thruDate: new Date(shared.now + HOUR),
                precisionEnumId: "LspApproximate"
            }).shareId
            later(1000)
            report(otherId, String(cell.latitude + 0.6 * CELL), String(cell.longitude), {accuracy: "1234.57"})
            const other = latestOf(otherId)
            later(MINUTE)
            report(shareId, String(cell.latitude + CELL), String(cell.longitude))
            const moved = Number(String(latestOf(shareId).latitude))
            const pushed = pushes(shareId).filter(one => one.event === "position")
            return {
                other: {
                    latitude: Number(String(other.latitude)),
                    longitude: Number(String(other.longitude)),
                    accuracy: other.accuracy
                },
                first,
                observed,
                stored: {
                    accuracy: stored.accuracy,
                    heading: stored.heading,
                    speed: stored.speed,
                    observedDate: ec.user.timestampMillis(stored.observedDate)
                },
                cell,
                soon,
                jitter,
                moved,
                pushed
            }
        },
        then({other, first, observed, stored, cell, soon, jitter, moved, pushed}) {
            first.statusCode == 200
            Math.abs(cell.latitude - 40.74521) <= CELL
            Math.abs(cell.longitude + 111.875) <= 2 * CELL
            cell.latitude != 40.74521
            stored.accuracy == 1000
            stored.heading == null
            stored.speed == null
            stored.observedDate == Math.floor(observed / MINUTE) * MINUTE
            soon.statusCode == 429
            soon.retryAfterSeconds == 59
            jitter.every(latitude => latitude === cell.latitude)
            Math.abs(moved - cell.latitude - CELL) < 1e-6
            other.latitude === cell.latitude
            other.longitude === cell.longitude
            other.accuracy == 2000
            pushed.length == 5
            pushed.every(
                one =>
                    one.heading == null &&
                    one.speed == null &&
                    one.approximate === true &&
                    Number(one.observedDate) % MINUTE === 0
            )
        }
    }
)

feature("an ended share shows nothing, refuses reports with 410, and the clean deletes its latest position", {
    when() {
        const shareId = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
        later(6000)
        report(shareId, "51.5", "-0.12")
        later(HOUR)
        const kept = latestOf(shareId) != null
        const listed = sharedWith(B).filter(row => row.shareId === shareId).length
        const got = as(B, "get#Share", {shareId}).reasonCode
        const late = report(shareId, "51.5", "-0.12")
        const cleaned = sys(() => call(S + "clean#LocationShares", {}))
        const share = rows("moqui.maps.LocationShare", {locationShareId: shareId})[0]
        return {
            kept,
            listed,
            got,
            late,
            cleaned,
            latest: latestOf(shareId),
            ended: share.endedDate != null,
            pushed: pushes(shareId).filter(one => one.event === "ended")
        }
    },
    then({kept, listed, got, late, cleaned, latest, ended, pushed}) {
        kept == true
        listed == 0
        got == "SHARE_NOT_FOUND"
        late.statusCode == 410
        late.reasonCode == "SHARE_ENDED"
        cleaned.endedCount >= 1
        latest == null
        ended == true
        pushed.length == 1
        pushed[0].userIds.includes(B)
    }
})

feature("a trail is kept only when chosen, deleted by its owner, and purged past its days after the share ends", {
    when() {
        const tooMany = as(A, "create#Share", {
            audienceList: [toUser(B)],
            thruDate: new Date(shared.now + HOUR),
            keepTrail: true,
            trailKeepDays: 31
        }).reasonCode
        const shareId = as(A, "create#Share", {
            audienceList: [toUser(B)],
            thruDate: new Date(shared.now + HOUR),
            keepTrail: true,
            trailKeepDays: 1
        }).shareId
        later(6000)
        report(shareId, "48.85", "2.35")
        later(6000)
        report(shareId, "48.86", "2.35")
        const page = as(B, "get#Share", {shareId, trailPageSize: 1, trailPageIndex: 1})
        const byB = as(B, "delete#Trail", {shareId}).reasonCode
        const deleted = as(A, "delete#Trail", {shareId}).deletedCount
        later(6000)
        report(shareId, "48.87", "2.35")
        const kept = trailCount(shareId)
        const stopped = as(A, "stop#Share", {shareId})
        const latestGone = latestOf(shareId) == null
        later(6000)
        const afterStop = report(shareId, "48.88", "2.35").statusCode
        later(DAY - MINUTE)
        call(S + "clean#LocationShares", {})
        const withinDays = trailCount(shareId)
        later(2 * MINUTE)
        const cleaned = sys(() => call(S + "clean#LocationShares", {}))
        return {
            tooMany,
            noTrail: trailCount(shared.first),
            page,
            byB,
            deleted,
            kept,
            stopped,
            latestGone,
            afterStop,
            withinDays,
            cleaned,
            purged: trailCount(shareId),
            owner: as(A, "get#Share", {shareId})
        }
    },
    then({tooMany, noTrail, page, byB, deleted, kept, stopped, latestGone, afterStop, withinDays, cleaned, purged, owner}) {
        tooMany == "BAD_TRAIL_DAYS"
        noTrail == 0
        page.trailCount == 2
        page.trailPageMaxIndex == 1
        page.trailList.length == 1
        page.trailList[0].latitude == 48.86
        byB == "SHARE_NOT_FOUND"
        deleted == 2
        kept == 1
        stopped.errors == ""
        latestGone == true
        afterStop == 410
        withinDays == 1
        cleaned.trailDeletedCount >= 1
        purged == 0
        owner.latest == null
        owner.share.active == false
    }
})

feature(
    "start, extension, stop and a revoked audience are in the audit log with who and when, and no audit row holds a position",
    {
        when() {
            const shareId = as(A, "create#Share", {
                audienceList: [toUser(J), {audienceTypeEnumId: "LsaUserGroup", userGroupId: GROUP}],
                thruDate: new Date(shared.now + HOUR)
            }).shareId
            later(6000)
            report(shareId, "35.6812", "139.7671")
            const extended = as(A, "update#Share", {shareId, thruDate: new Date(shared.now + 3 * HOUR)})
            const audience = rows("moqui.maps.LocationShareAudience", {locationShareId: shareId})
            const revoked = as(A, "revoke#Audience", {
                shareId,
                audienceSeqId: audience.find(row => row.userId === J).audienceSeqId
            })
            const afterRevoke = as(J, "get#Share", {shareId}).reasonCode
            as(A, "stop#Share", {shareId})
            const audit = sys(() =>
                Array.from(ec.entity.find("moqui.entity.EntityAuditLog").condition("pkPrimaryValue", shareId).list())
            )
            const all = sys(() =>
                Array.from(
                    ec.entity
                        .find("moqui.entity.EntityAuditLog")
                        .condition("changedEntityName", "like", "moqui.maps.Location%")
                        .list()
                )
            )
            const field = (entity, name) =>
                audit.filter(row => row.changedEntityName === "moqui.maps." + entity && row.changedFieldName === name)
            return {
                extended,
                revoked,
                afterRevoke,
                thru: field("LocationShare", "thruDate"),
                stop: field("LocationShare", "revokedDate"),
                userAdded: field("LocationShareAudience", "userId"),
                audienceRevoked: field("LocationShareAudience", "revokedDate"),
                positionEntities: all.filter(row => /Latest|Trail/.test(row.changedEntityName)).length,
                positionFields: all.filter(row => /latitude|longitude|accuracy|heading|speed/i.test(row.changedFieldName)).length,
                positionValues: all.filter(row =>
                    /35\.68|139\.76|40\.74|111\.87/.test(String(row.oldValueText || "") + String(row.newValueText || ""))
                ).length
            }
        },
        then({
            extended,
            revoked,
            afterRevoke,
            thru,
            stop,
            userAdded,
            audienceRevoked,
            positionEntities,
            positionFields,
            positionValues
        }) {
            extended.errors == ""
            revoked.errors == ""
            afterRevoke == "SHARE_NOT_FOUND"
            thru.length == 2
            thru.every(row => row.changedByUserId == A && row.changedDate != null)
            stop.length == 1
            userAdded.length == 1
            userAdded[0].newValueText == J
            audienceRevoked.length == 1
            positionEntities == 0
            positionFields == 0
            positionValues == 0
        }
    }
)

feature("a guest link's token is returned once and only its digest is kept; a share has one link", {
    when() {
        const made = as(A, "create#Share", {
            audienceList: [toUser(B), {audienceTypeEnumId: "LsaLink"}],
            thruDate: new Date(shared.now + HOUR)
        })
        const link = rows("moqui.maps.LocationShareAudience", {locationShareId: made.shareId, audienceTypeEnumId: "LsaLink"})[0]
        const mine = Array.from(as(A, "find#MyShares").shareList || []).find(row => row.shareId === made.shareId)
        const answers = JSON.stringify([
            mine,
            as(A, "get#Share", {shareId: made.shareId}),
            as(B, "get#Share", {shareId: made.shareId})
        ])
        return {
            made,
            link,
            mine,
            leaked: answers.includes(made.linkToken) || answers.includes(link.tokenHash),
            twoLinks: as(A, "create#Share", {
                audienceList: [{audienceTypeEnumId: "LsaLink"}, {audienceTypeEnumId: "LsaLink"}],
                thruDate: new Date(shared.now + HOUR)
            }).reasonCode,
            secondLink: as(A, "update#Share", {shareId: made.shareId, addAudienceList: [{audienceTypeEnumId: "LsaLink"}]})
                .reasonCode
        }
    },
    then({made, link, mine, leaked, twoLinks, secondLink}) {
        made.errors == ""
        // its selector, a dot and its secret (LL6, plans/archive/Location-Sharing.md §3.7): 16 and 32 characters
        made.linkToken.length == 49 && made.linkToken.split(".")[0] == link.tokenSelector
        link.tokenHash == ec.user.singleUseCodeHash(made.linkToken)
        link.tokenHash != made.linkToken
        mine.audienceList.find(row => row.audienceTypeEnumId == "LsaLink").hasLink == true
        leaked == false
        twoLinks == "ONE_LINK"
        secondLink == "ONE_LINK"
    }
})

feature(
    "the owner's lock row is made on first use; a group of more than four times max-audience members is refused before its snapshot",
    {
        when() {
            sys(() => ec.entity.find("moqui.server.NamedLock").condition("lockScope", "LocationOwner").condition("lockKey", A).deleteAll())
            const first = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)})
            const lockRows = rows("moqui.server.NamedLock", {lockScope: "LocationOwner", lockKey: A}).length
            make("moqui.security.UserGroup", {userGroupId: BIG_GROUP, description: "Location shares spec, five members"})
            for (const userId of [A, B, C, I, J])
                make("moqui.security.UserGroupMember", {userGroupId: BIG_GROUP, userId, fromDate: new Date(shared.now - DAY)})
            // five membership rows, but a snapshot of B alone: C and J block A here, and I blocks A from the start, so
            // the cap after the writes passes at a max-audience of 1 and only the check before the snapshot refuses it
            const share = max =>
                withConf("location@max-audience", max, () =>
                    blockedBy(C, () =>
                        blockedBy(J, () =>
                            as(A, "create#Share", {audienceList: [toGroup(BIG_GROUP)], thruDate: new Date(shared.now + HOUR)})
                        )
                    )
                )
            const refused = share(1)
            const allowed = share(2)
            return {
                first,
                lockRows,
                refused,
                allowed,
                snapshot: rows("moqui.maps.LocationShareAudienceMember", {locationShareId: allowed.shareId || "-"}).map(row => row.userId)
            }
        },
        then({first, lockRows, refused, allowed, snapshot}) {
            first.errors == ""
            first.shareId != null
            lockRows == 1
            refused.reasonCode == "AUDIENCE_TOO_LARGE"
            refused.shareId == null
            allowed.errors == ""
            snapshot.join() == B
        }
    }
)

feature(
    "the effective configuration's locationShares: the owner's own with its audience, the audience's with the latest and the trail, nobody else's",
    {
        when() {
            later(6000)
            const shareId = as(A, "create#Share", {
                audienceList: [toUser(B)],
                thruDate: new Date(shared.now + HOUR),
                label: "Alex live",
                keepTrail: true
            }).shareId
            report(shareId, "47.6", "-122.3", {accuracy: "9"})
            later(6000)
            report(shareId, "47.61", "-122.31", {accuracy: "7"})
            // MapConfig.js liveShares as each user, with authorization on (Browse's getConfig and locationShares)
            const live = userId => {
                ec.user.internalLoginUser(username(userId))
                ec.artifactExecution.enableAuthz()
                try {
                    const all = Array.from(
                        ec.resource.script("component://framework/service/org/moqui/maps/MapConfig.js").execute("liveShares", {})
                            .locationShares || []
                    )
                    return all.find(row => row.shareId === shareId) || null
                } finally {
                    ec.message.clearErrors()
                }
            }
            const config = asked =>
                sys(() => {
                    ec.user.internalLoginUser(username(B))
                    return ec.service
                        .sync()
                        .name("org.moqui.maps.MapServices.get#EffectiveConfig")
                        .parameters({locationShares: asked})
                        .call().config
                })
            const out = {owner: live(A), viewer: live(B), other: live(C), admin: live("EX_JOHN_DOE")}
            out.carried = (config(true).locationShares || []).some(row => row.shareId === shareId)
            out.notAsked = config(false).locationShares === undefined
            // the app bar's chip (get#ShellIndicator, the framework's live-location shell-indicator provider): the owner's, the count of their own
            // shares; none for a viewer who shares nothing, who is still told which pushes to read it again on
            out.indicator = as(A, "get#ShellIndicator")
            out.noIndicator = as(J, "get#ShellIndicator")
            as(A, "stop#Share", {shareId})
            out.afterStop = live(B)
            return out
        },
        then({owner, viewer, other, admin, carried, notAsked, afterStop, indicator, noIndicator}) {
            indicator.indicators.length == 1
            indicator.indicators[0].key == "locationSharing"
            indicator.indicators[0].label.startsWith("Sharing location")
            indicator.indicators[0].url == "/qapps/maps/MyShares"
            indicator.indicators[0].refreshInSeconds > 0
            indicator.refreshOn[0].topicPrefix == "locationShare:"
            noIndicator.indicators.length == 0
            noIndicator.refreshOn.length == 1
            owner.role == "owner"
            owner.label == "Alex live"
            owner.audience.map(entry => entry.name).join() == "Loc B"
            owner.reportIntervalSeconds == 5
            owner.trailCount == 2
            owner.latest.latitude == 47.61
            viewer.role == "viewer"
            viewer.ownerName == "Loc A"
            viewer.latest.latitude == 47.61
            viewer.latest.accuracy == 7
            viewer.audience == null
            JSON.stringify(viewer.trail) ==
                JSON.stringify([
                    [-122.3, 47.6],
                    [-122.31, 47.61]
                ])
            other == null
            admin == null
            carried == true
            notAsked == true
            afterStop == null
        }
    }
)

feature(
    "the app bar's chip reaches every share owner, whatever apps they may open, through call#Providers with authorization on; the grant reaches only get#ShellIndicators",
    {
        when() {
            later(6000)
            // A's earlier shares stopped, so the chip says this one alone and goes with its stop
            for (const share of Array.from(as(A, "find#MyShares").shareList || [])) as(A, "stop#Share", {shareId: share.shareId})
            const shareId = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
            // org.moqui.ui.ShellServices as the user (who has ALL_USERS alone, no Maps), authorization on
            const shell = (userId, verbNoun, parameters) => as(userId, verbNoun, parameters, "org.moqui.ui.ShellServices.")
            const out = {
                owner: shell(A, "get#ShellIndicators"),
                none: shell(J, "get#ShellIndicators"),
                direct: shell(J, "call#Providers", {hook: "shell-indicator"})
            }
            as(A, "stop#Share", {shareId})
            out.stopped = shell(A, "get#ShellIndicators")
            return out
        },
        then({owner, none, direct, stopped}) {
            owner.errors == ""
            owner.indicators.some(
                row =>
                    row.key == "locationSharing" && row.sourceId == "framework.locationSharing" && row.label == "Sharing location"
            )
            owner.indicators[0].url == "/qapps/maps/MyShares"
            none.errors == ""
            none.indicators.length == 0
            none.refreshOn.some(rule => rule.topicPrefix == "locationShare:")
            direct.errors.includes("not authorized")
            Array.from(direct.results || []).length == 0
            stopped.errors == ""
            stopped.indicators.length == 0
        }
    }
)

// A share's device (LL3, plans/archive/Location-Sharing.md §3.4): a device key of A's as the REST login's createLoginKey with
// deviceName makes it, the key and its stored hash
function deviceKey(deviceName) {
    const ids = () =>
        sys(() =>
            Array.from(
                ec.entity
                    .find("moqui.security.UserLoginKey")
                    .condition("userId", A)
                    .list()
            ).map(row => row.loginKey)
        )
    ec.user.internalLoginUser(username(A))
    const before = ids()
    const key = ec.user.getLoginKey()
    const hash = ids().find(found => !before.includes(found))
    sys(() => {
        const row = ec.entity.find("moqui.security.UserLoginKey").condition("loginKey", hash).one()
        row.deviceName = deviceName
        row.update()
    })
    return {key, hash}
}
// a call as A signed in by a device key (none: a browser), with authorization on: its results and errors
function asDevice(device, verbNoun, parameters) {
    ec.user.internalLoginUser(username(A))
    if (device && !ec.user.loginUserKey(device.key)) {
        ec.message.clearErrors()
        return {errors: "the device key did not sign in"}
    }
    const kind = ec.user.loginKeyKind
    ec.artifactExecution.enableAuthz()
    let out = {}
    let thrown = ""
    try {
        out =
            ec.service
                .sync()
                .name(S + verbNoun)
                .parameters(parameters || {})
                .call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors, kind}, out)
}
// the audience version the share is at, as the app confirmed it (a share sent from a device takes reports of it only)
const versionOf = shareId =>
    sys(() => String(ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one().audienceVersion))
const reportFrom = (device, shareId, latitude, version) => {
    later(6000)
    return asDevice(device, "report#Position", {
        shareId,
        latitude,
        longitude: "-111.9",
        observedDate: new Date(shared.now),
        audienceVersion: version === undefined ? versionOf(shareId) : version
    })
}
// a POST to the app's /qapps transition as the app sends it, signed in by the device key (as its login_key header signs
// a request in; the header is given too, which renewClientDevice reads), or by none (this context's login ended alone: a
// logout of the account would end its keys' sign-ins too)
function postApp(transition, parameters, key) {
    ec.user.logoutLocal()
    if (key) {
        ec.user.internalLoginUser(username(A))
        if (!ec.user.loginUserKey(key)) return {status: 401, json: null}
    }
    let test = ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml")
    if (key) test = test.header("login_key", key)
    const str = test.render("qapps/" + transition, parameters || {}, "post")
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(String(str.output || ""))
    } catch (err) {
        json = null
    }
    return {status: str.status, json, text: json ? null : String(str.output || "").slice(0, 300)}
}
const deviceOf = shareId => sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one().userLoginKeyId)

feature(
    "a share started on a device takes that device's reports only; another device or a browser is told so, Send from here and Send from this device move it, and a renewed key keeps it",
    {
        when() {
            const phone = deviceKey("Spec phone")
            const tablet = deviceKey("Spec tablet")
            later(6000)
            const made = asDevice(phone, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)})
            const shareId = made.shareId
            const out = {made, boundTo: deviceOf(shareId), phone, tablet}
            out.fromPhone = reportFrom(phone, shareId, "40.71")
            out.fromBrowser = reportFrom(null, shareId, "40.72")
            out.fromTablet = reportFrom(tablet, shareId, "40.73")
            out.mineOnTablet = Array.from(asDevice(tablet, "find#MyShares").shareList || []).find(row => row.shareId === shareId)
            // the browser's Send from here: no device from now on, and the phone is refused
            out.toBrowser = asDevice(null, "update#Share", {shareId, sendFromHere: true})
            out.browserBound = deviceOf(shareId)
            out.phoneAfter = reportFrom(phone, shareId, "40.74")
            out.browserAfter = reportFrom(null, shareId, "40.75")
            // the tablet's Send from this device, then its report through the app's transition, and none without a user
            out.toTablet = asDevice(tablet, "update#Share", {shareId, sendFromHere: true})
            out.tabletBound = deviceOf(shareId)
            later(6000)
            out.appReport = postApp("reportClientLocation", {shareId, latitude: "40.76", longitude: "-111.9", audienceVersion: versionOf(shareId)}, tablet.key)
            out.noUser = postApp("reportClientLocation", {shareId, latitude: "40.77", longitude: "-111.9"}, null)
            out.mineOnPhone = Array.from(asDevice(phone, "find#MyShares").shareList || []).find(row => row.shareId === shareId)
            // the tablet's key renewed: the share goes with it, and the new key reports
            const renewed = postApp("renewClientDevice", {}, tablet.key)
            const renewedKey = renewed.json && renewed.json.loginKey
            out.renewed = renewed
            out.renewedBound = deviceOf(shareId)
            later(6000)
            out.renewedReport = postApp("reportClientLocation", {shareId, latitude: "40.78", longitude: "-111.9", audienceVersion: versionOf(shareId)}, renewedKey)
            // the key the renewal replaced still signs in for its grace: a report on its way as it was renewed is taken
            out.oldKeyReport = reportFrom(tablet, shareId, "40.785")
            // the app's confirmation reads the share's words from the server; another user's share is not found
            out.appShare = postApp("clientLocationShare", {shareId}, renewedKey)
            out.othersAppShare = sys(() => {
                ec.user.internalLoginUser(username(B))
                const got = ec.service.sync().name(S + "get#AppShare").parameters({shareId}).call() || {}
                const refused = got.reasonCode
                ec.message.clearErrors()
                return refused
            })
            // a takeover by a browser clears the renewal's grace: the replaced key is refused from then on
            later(6000)
            out.takeOver = asDevice(null, "update#Share", {shareId, sendFromHere: true})
            out.graceAfter = sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one().renewedFromKeyId)
            out.oldKeyAfter = reportFrom(tablet, shareId, "40.786")
            // a share started in a browser has no device
            later(6000)
            const browserShare = asDevice(null, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
            out.browserShareBound = deviceOf(browserShare)
            // the app's own stop (its permission gone) leaves a share the browser sends now; sent from that phone it ends it
            out.ownStopOfOther = postApp("stopClientLocation", {shareId, onlySentHere: "true"}, renewedKey)
            out.afterOwnStop = reportFrom(null, shareId, "40.787")
            const phoneShare = asDevice(phone, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
            out.ownStop = postApp("stopClientLocation", {shareId: phoneShare, onlySentHere: "true"}, phone.key)
            out.phoneShareAfter = reportFrom(phone, phoneShare, "40.788")
            out.stopped = postApp("stopClientLocation", {shareId}, renewedKey)
            out.afterStop = reportFrom(phone, shareId, "40.79")
            as(A, "stop#Share", {shareId: browserShare})
            return out
        },
        then(out) {
            out.made.errors == ""
            out.made.kind == "device"
            out.boundTo == out.phone.hash
            out.fromPhone.statusCode == 200
            out.fromBrowser.statusCode == 409
            out.fromBrowser.reasonCode == "OTHER_DEVICE"
            out.fromBrowser.errors.includes("Another device sends")
            out.fromTablet.statusCode == 409
            out.fromTablet.reasonCode == "OTHER_DEVICE"
            out.mineOnTablet.sentFromDevice == true
            out.mineOnTablet.deviceName == "Spec phone"
            out.mineOnTablet.fromThisDevice == false
            JSON.stringify(out.mineOnTablet).includes(out.phone.hash) == false
            out.toBrowser.errors == ""
            out.browserBound == null
            out.phoneAfter.reasonCode == "OTHER_DEVICE"
            out.browserAfter.statusCode == 200
            out.toTablet.errors == ""
            out.tabletBound == out.tablet.hash
            out.appReport.status == 200
            out.appReport.json.statusCode == 200
            out.noUser.json == null || out.noUser.json.statusCode == null
            out.mineOnPhone.deviceName == "Spec tablet"
            out.mineOnPhone.fromThisDevice == false
            out.renewed.status == 200
            out.renewed.json.loginKey != null
            out.renewedBound != null
            out.renewedBound != out.tablet.hash
            out.renewedReport.json.statusCode == 200
            out.oldKeyReport.statusCode == 200
            out.appShare.text == null
            out.appShare.json.found == true
            out.appShare.json.share.fromThisDevice == true
            out.appShare.json.share.intervalSeconds == 5
            out.appShare.json.share.approximate == false
            out.appShare.json.share.audienceText == "Loc B (loc.share.b)"
            out.appShare.json.share.untilText.length > 0
            out.appShare.json.share.audienceVersion == 1
            out.othersAppShare == "SHARE_NOT_FOUND"
            out.takeOver.errors == ""
            out.graceAfter == null
            out.oldKeyAfter.reasonCode == "OTHER_DEVICE"
            out.browserShareBound == null
            out.ownStopOfOther.json.stopped == false
            out.ownStopOfOther.json.reasonCode == "OTHER_DEVICE"
            out.afterOwnStop.statusCode == 200
            out.ownStop.json.stopped == true
            out.phoneShareAfter.statusCode == 410
            out.stopped.json.stopped == true
            out.afterStop.statusCode == 410
        }
    }
)

feature("revoking a device key stops the shares it sends, and its audience is told", {
    when() {
        const phone = deviceKey("Spec revoked phone")
        later(6000)
        const shareId = asDevice(phone, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
        const before = sharedWith(B).some(row => row.shareId === shareId)
        // the device signed out from the device list (revoke#UserDeviceKey, by its stored hash, as qapps
        // revokeClientDevice calls it), the device never told
        ec.user.internalLoginUser(username(A))
        ec.service.sync().name("org.moqui.impl.UserServices.revoke#UserDeviceKey").parameters({loginKey: phone.hash}).disableAuthz().call()
        const errors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        const row = sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one())
        return {
            errors,
            before,
            revoked: row.revokedDate != null,
            ended: row.endedDate != null,
            after: sharedWith(B).some(one => one.shareId === shareId),
            told: pushes(shareId).some(one => one.event === "ended")
        }
    },
    then({errors, before, revoked, ended, after, told}) {
        errors == ""
        before == true
        revoked == true
        ended == true
        after == false
        told == true
    }
})

feature("a revoke goes through when stop#DeviceShares fails on a share that is not the key's user's, and logout's revoke stops a key's shares", {
    when() {
        // the device list's revoke, with a share bound to the key that another user owns (data that does not hold
        // together): that share is refused and left, A's own share is stopped, and the key is revoked all the same
        const phone = deviceKey("Spec tampered phone")
        later(6000)
        const own = asDevice(phone, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
        make("moqui.maps.LocationShare", {locationShareId: "LOC_SPEC_TAMPERED", ownerUserId: B, userLoginKeyId: phone.hash,
            fromDate: new Date(shared.now), thruDate: new Date(shared.now + HOUR), precisionEnumId: "LspExact"})
        ec.user.internalLoginUser(username(A))
        ec.service.sync().name("org.moqui.impl.UserServices.revoke#UserDeviceKey").parameters({loginKey: phone.hash}).disableAuthz().call()
        const revokeErrors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        const row = id => sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", id).one())
        const keyEnded = sys(() => {
            const key = ec.entity.find("moqui.security.UserLoginKey").condition("loginKey", phone.hash).one()
            return key.thruDate != null && ec.user.timestampMillis(key.thruDate) <= Date.now() + 1000
        })
        const signsIn = asDevice(phone, "find#MyShares").errors === ""
        const out = {revokeErrors, keyEnded, signsIn, ownEnded: row(own).endedDate != null, tamperedLeft: row("LOC_SPEC_TAMPERED").endedDate == null}
        sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", "LOC_SPEC_TAMPERED").deleteAll())
        // logout's revoke of the key it signs in with (revoke#UserHeldKey, user::revoke_login_key)
        const laptop = deviceKey("Spec laptop")
        later(6000)
        const heldMade = asDevice(laptop, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)})
        if (!heldMade.shareId) return Object.assign(out, {heldMade})
        const held = heldMade.shareId
        ec.user.internalLoginUser(username(A))
        ec.service.sync().name("org.moqui.impl.UserServices.revoke#UserHeldKey").parameters({loginKey: laptop.key}).disableAuthz().call()
        out.heldErrors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        out.heldEnded = row(held).endedDate != null
        return out
    },
    then(out) {
        out.revokeErrors == ""
        out.keyEnded == true
        out.signsIn == false
        out.ownEnded == true
        out.tamperedLeft == true
        out.heldMade == null
        out.heldErrors == ""
        out.heldEnded == true
    }
})

feature("a share sent from a device takes reports of the audience version its person confirmed: a group added again with a new member, after a revoke, is refused with nothing written or pushed", {
    when() {
        // C joined in the earlier group fixture. End that period before this owner's snapshot.
        sys(() => ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: GROUP, userId: C})
            .condition("thruDate", null).updateAll({thruDate: new Date(shared.now)}))
        const phone = deviceKey("Spec audience phone")
        later(6000)
        const shareId = asDevice(phone, "create#Share", {audienceList: [toUser(J), toGroup(GROUP)], thruDate: new Date(shared.now + HOUR)}).shareId
        const out = {created: versionOf(shareId)}
        out.first = reportFrom(phone, shareId, "41.1", "1")
        // no version from the device: refused (fail closed)
        out.none = reportFrom(phone, shareId, "41.15", "")
        // a person taken out (J) keeps the version: who is left was confirmed
        const jEntry = rows("moqui.maps.LocationShareAudience", {locationShareId: shareId, userId: J})[0]
        as(A, "revoke#Audience", {shareId, audienceSeqId: jEntry.audienceSeqId})
        out.afterRevoke = versionOf(shareId)
        out.stillSent = reportFrom(phone, shareId, "41.2", "1")
        // C joins the group and the group is added again: its snapshot gains C, with no new entry; the version rises
        make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: C, fromDate: new Date(shared.now)})
        out.readd = as(A, "update#Share", {shareId, addAudienceList: [toGroup(GROUP)]})
        out.afterReadd = versionOf(shareId)
        const before = latestOf(shareId)
        const pushedBefore = pushes(shareId).filter(one => one.event === "position").length
        out.refused = reportFrom(phone, shareId, "41.3", "1")
        const batch = {shareId, audienceVersion: "1", positions: JSON.stringify([{latitude: 41.3, longitude: -111.9, observedDate: shared.now}])}
        out.oldAudience = asDevice(phone, "report#Positions", batch)
        out.wrongDevice = as(A, "report#Positions", {...batch, audienceVersion: out.afterReadd})
        out.latestKept = Number(latestOf(shareId).latitude) === Number(before.latitude)
        out.nothingPushed = pushes(shareId).filter(one => one.event === "position").length === pushedBefore
        out.cSees = sharedWith(C).some(row => row.shareId === shareId && row.latest && Number(row.latest.latitude) === 41.3)
        // the version the person confirms again: sent
        out.again = reportFrom(phone, shareId, "41.4", out.afterReadd)
        // a browser's share (no device) sends no version and is not checked
        later(6000)
        const browserShare = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
        out.browser = as(A, "report#Position", {shareId: browserShare, latitude: "41.5", longitude: "-111.9", observedDate: new Date(shared.now)})
        as(A, "stop#Share", {shareId})
        as(A, "stop#Share", {shareId: browserShare})
        sys(() => ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: GROUP, userId: C})
            .condition("thruDate", null).updateAll({thruDate: new Date(shared.now)}))
        return out
    },
    then(out) {
        out.created == "1"
        out.first.statusCode == 200
        out.none.statusCode == 409
        out.none.reasonCode == "AUDIENCE_CHANGED"
        out.afterRevoke == "1"
        out.stillSent.statusCode == 200
        out.readd.errors == ""
        out.afterReadd == "2"
        out.refused.statusCode == 409
        out.refused.reasonCode == "AUDIENCE_CHANGED"
        out.oldAudience.reasonCode == "AUDIENCE_CHANGED"
        out.wrongDevice.reasonCode == "OTHER_DEVICE"
        out.latestKept == true
        out.nothingPushed == true
        out.cSees == false
        out.again.statusCode == 200
        out.browser.statusCode == 200
    }
})

feature("a person added sees no position reported before they were added: no latest and no trail until the next report", {
    when() {
        later(6000)
        const shareId = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR), keepTrail: true}).shareId
        report(shareId, "42.1", "-111.9")
        later(6000)
        report(shareId, "42.2", "-111.9")
        later(6000)
        // C added after those reports, and a person already there given again (nothing new: the version stays)
        const versionBefore = sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one().audienceVersion)
        const sameAgain = as(A, "update#Share", {shareId, addAudienceList: [toUser(B)]})
        const versionSame = sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one().audienceVersion)
        const added = as(A, "update#Share", {shareId, addAudienceList: [toUser(C)]})
        const versionAdded = sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one().audienceVersion)
        const seen = userId => sharedWith(userId).find(row => row.shareId === shareId) || null
        const out = {sameAgain, added, versionBefore, versionSame, versionAdded}
        out.cListed = seen(C)
        out.cGot = as(C, "get#Share", {shareId})
        out.bGot = as(B, "get#Share", {shareId})
        out.ownerGot = as(A, "get#Share", {shareId})
        // the next report reaches C, and C's trail starts there
        later(6000)
        report(shareId, "42.3", "-111.9")
        out.cAfter = as(C, "get#Share", {shareId})
        as(A, "stop#Share", {shareId})
        return out
    },
    then(out) {
        out.sameAgain.errors == ""
        out.versionSame == out.versionBefore
        out.added.errors == ""
        out.versionAdded == out.versionBefore + 1
        out.cListed != null
        out.cListed.latest == null
        out.cGot.latest == null
        out.cGot.trailList.length == 0
        out.cGot.trailCount == 0
        out.bGot.latest.latitude == 42.2
        out.bGot.trailList.length == 2
        out.ownerGot.trailList.length == 2
        out.cAfter.latest.latitude == 42.3
        out.cAfter.trailList.map(point => point.latitude).join() == "42.3"
    }
})

feature("the time the audience reached a viewer is the server's receive time: an approximate share's first position is read, a fast clock before an add is not, and a member out and back by a new row sees nothing from while out", {
    when() {
        const out = {}
        // an approximate share: its stored time is the minute, before the share began, yet its audience reads it (the clock
        // moved off the minute first, so the stored minute is before the share's start in every run)
        later(6000)
        if (shared.now % MINUTE < 2000) later(2000 - (shared.now % MINUTE))
        const rough = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR), precisionEnumId: "LspApproximate"}).shareId
        report(rough, "43.1", "-111.9")
        out.roughSeen = (sharedWith(B).find(row => row.shareId === rough) || {}).latest || null
        as(A, "stop#Share", {shareId: rough})
        // a device clock 50 s fast, a report, then C added a second later: its observed time is after the add, its
        // receive time before it, and C does not see it
        later(6000)
        const fast = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR), keepTrail: true}).shareId
        as(A, "report#Position", {shareId: fast, latitude: "43.2", longitude: "-111.9", observedDate: new Date(shared.now + 50000)})
        later(1000)
        as(A, "update#Share", {shareId: fast, addAudienceList: [toUser(C)]})
        const cFast = as(C, "get#Share", {shareId: fast})
        out.fastLatest = cFast.latest || null
        out.fastTrail = Array.from(cFast.trailList || []).length
        out.bFast = (as(B, "get#Share", {shareId: fast}).latest || {}).latitude
        as(A, "stop#Share", {shareId: fast})
        // B in the group, out by its row's end, back by a new row, and the group added again: nothing reported while out
        later(6000)
        const group = as(A, "create#Share", {audienceList: [toGroup(GROUP)], thruDate: new Date(shared.now + HOUR), keepTrail: true}).shareId
        report(group, "43.3", "-111.9")
        out.bBefore = (as(B, "get#Share", {shareId: group}).latest || {}).latitude
        later(6000)
        sys(() =>
            ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: GROUP, userId: B}).condition("thruDate", null)
                .updateAll({thruDate: new Date(shared.now)})
        )
        later(6000)
        report(group, "43.4", "-111.9")
        out.bOut = as(B, "get#Share", {shareId: group}).reasonCode
        later(6000)
        make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: B, fromDate: new Date(shared.now)})
        later(1000)
        out.readd = as(A, "update#Share", {shareId: group, addAudienceList: [toGroup(GROUP)]})
        const bBack = as(B, "get#Share", {shareId: group})
        out.bBackLatest = bBack.latest || null
        out.bBackTrail = Array.from(bBack.trailList || []).length
        out.bListed = (sharedWith(B).find(row => row.shareId === group) || {}).latest || null
        // D, in the group the whole time, still sees both points
        out.dTrail = Array.from(as(D, "get#Share", {shareId: group}).trailList || []).length
        later(6000)
        report(group, "43.5", "-111.9")
        out.bNext = as(B, "get#Share", {shareId: group})
        as(A, "stop#Share", {shareId: group})
        return out
    },
    then(out) {
        out.roughSeen != null
        out.fastLatest == null
        out.fastTrail == 0
        out.bFast == 43.2
        out.bBefore == 43.3
        out.bOut == "SHARE_NOT_FOUND"
        out.readd.errors == ""
        out.bBackLatest == null
        out.bBackTrail == 0
        out.bListed == null
        out.dTrail == 2
        out.bNext.latest.latitude == 43.5
        out.bNext.trailList.map(point => point.latitude).join() == "43.5"
        out.bNext.latest.receivedDate === undefined
    }
})

feature("over XMPP: a position from the owner's XMPP app feeds only a share they opted in, to its XMPP contacts alone, never its users, groups, link, latest or trail", {
    when() {
        const XMPP = "report#XmppPosition"
        const out = {}
        withConf("xmpp-server@enabled", "true", () => withConf("xmpp-server@domain", "loc.example.test", () => {
            // C is A's contact: a direct room of the two (the XMPP roster)
            ec.user.internalLoginUser(username(A))
            sys(() =>
                ec.service
                    .sync()
                    .name("org.moqui.chat.ChatServices.create#Room")
                    .parameters({roomTypeEnumId: "CrtDirect", memberUserIdList: [C]})
                    .call()
            )
            ec.message.clearErrors()
            const jid = username(C) + "@loc.example.test"
            const contact = {audienceTypeEnumId: "LsaXmpp", jid}
            const xmppPushes = shareId =>
                capture()
                    .getMessages("locationShareXmpp:" + shareId)
                    .map(row =>
                        Object.assign(
                            {userIds: Array.from(row.userIds || [])},
                            typeof row.message === "string" ? JSON.parse(row.message) : row.message
                        )
                    )
            const told = topic =>
                capture()
                    .getMessages(topic)
                    .map(row => Array.from(row.userIds || []).join())
            const versionOf = shareId =>
                sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one().audienceVersion)
            const xmppLatest = shareId => rows("moqui.maps.LocationXmppLatest", {locationShareId: shareId})
            const own = shareId => as(A, "get#Share", {shareId})
            // what a contact's XMPP session is sent when it first asks for user location: each share's last stored position
            const lastOf = (user, id) => Array.from(as(user, "get#XmppLastPositions").positionList || []).filter(row => row.shareId === id)

            // a share with a person, a group, a link and an XMPP contact, a trail kept, and no opt-in
            later(6000)
            capture().clear()
            const made = as(A, "create#Share", {
                audienceList: [toUser(B), toGroup(GROUP), {audienceTypeEnumId: "LsaLink"}, contact],
                thruDate: new Date(shared.now + HOUR),
                keepTrail: true
            })
            const shareId = made.shareId
            out.made = made
            out.contactRow = rows("moqui.maps.LocationShareAudience", {locationShareId: shareId, audienceTypeEnumId: "LsaXmpp"})[0] || null
            out.contactTold = told("LocationSharedXmpp")
            out.ownerContactName = (Array.from(own(shareId).share.audienceList || []).find(row => row.audienceTypeEnumId === "LsaXmpp") || {})
            // no opt-in: the XMPP app's position is refused, nothing written
            out.none = as(A, XMPP, {latitude: "44.1", longitude: "-111.9"})
            // the opt-in: the version raised once, not again for the same
            const v0 = versionOf(shareId)
            out.optIn = as(A, "update#Share", {shareId, takeXmppLocation: "true"})
            const v1 = versionOf(shareId)
            as(A, "update#Share", {shareId, takeXmppLocation: "true"})
            out.versionRaised = [v1 - v0, versionOf(shareId) - v1]
            out.audited = sys(() =>
                ec.entity
                    .find("moqui.entity.EntityAuditLog")
                    .condition({
                        changedEntityName: "moqui.maps.LocationShare",
                        changedFieldName: "takeXmppLocation",
                        pkPrimaryValue: shareId,
                        newValueText: "Y"
                    })
                    .count()
            )
            capture().clear()
            out.taken = as(A, XMPP, {latitude: "44.2", longitude: "-111.9", accuracy: "15", observedMillis: shared.now})
            out.xmpp = xmppPushes(shareId)
            out.web = pushes(shareId)
            out.latest = latestOf(shareId)
            out.trail = trailCount(shareId)
            out.bRead = as(B, "get#Share", {shareId})
            out.dRead = as(D, "get#Share", {shareId})
            out.ownerRead = own(shareId)
            // an exact share's XMPP latest holds its times, no coordinates
            out.exactKept = xmppLatest(shareId).map(row => [row.latitude, row.longitude, row.accuracy].join("|")).join()
            // an exact position from the XMPP app is not stored, so a contact's session that connects now is sent none
            out.lastExact = lastOf(C, shareId)
            // the rate, then a value out of range, then a clock ahead taken as now
            out.soon = as(A, XMPP, {latitude: "44.3", longitude: "-111.9"})
            later(6000)
            out.bad = as(A, XMPP, {latitude: "95", longitude: "-111.9"})
            later(6000)
            capture().clear()
            out.ahead = as(A, XMPP, {latitude: "44.3", longitude: "-111.9", observedMillis: shared.now + 5 * MINUTE})
            out.aheadPush = xmppPushes(shareId).filter(push => push.event === "position")
            out.aheadObserved = sys(() => ec.user.timestampMillis(xmppLatest(shareId)[0].observedDate)) - shared.now
            // an opted-in share of a person and a contact: the person taken out keeps the opt-in, the contact (its last)
            // taken out ends it
            const pair = as(A, "create#Share", {
                audienceList: [toUser(B), contact],
                thruDate: new Date(shared.now + HOUR),
                takeXmppLocation: true
            }).shareId
            const optInOf = id =>
                sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", id).one().takeXmppLocation)
            const entryOf = type => rows("moqui.maps.LocationShareAudience", {locationShareId: pair, audienceTypeEnumId: type})[0]
            as(A, "revoke#Audience", {shareId: pair, audienceSeqId: entryOf("LsaUser").audienceSeqId})
            out.afterUserRevoke = optInOf(pair)
            as(A, "revoke#Audience", {shareId: pair, audienceSeqId: entryOf("LsaXmpp").audienceSeqId})
            out.afterContactRevoke = optInOf(pair)
            as(A, "stop#Share", {shareId: pair})
            // the opt-in with no XMPP contact is refused, on create
            out.noContact = as(A, "create#Share", {
                audienceList: [toUser(D)],
                thruDate: new Date(shared.now + HOUR),
                takeXmppLocation: true
            }).reasonCode
            // a page's report: to everyone, the XMPP contacts too, and the owner's last source is the page
            later(6000)
            capture().clear()
            report(shareId, "44.4", "-111.9")
            out.pageWeb = pushes(shareId).filter(push => push.event === "position").map(push => push.userIds.sort().join())
            out.pageXmpp = xmppPushes(shareId).filter(push => push.event === "position").map(push => push.userIds.join())
            out.pageSource = own(shareId).share.lastSource
            // the page's report is stored: the contact's session is sent it; a person of the share is no XMPP contact
            out.lastPage = lastOf(C, shareId)
            out.lastOfPerson = lastOf(B, shareId)

            // two shares that take it: each gets it, the approximate one as its cell, and each tells the owner once
            later(6000)
            const rough = as(A, "create#Share", {
                audienceList: [contact],
                thruDate: new Date(shared.now + HOUR),
                precisionEnumId: "LspApproximate",
                takeXmppLocation: true
            }).shareId
            capture().clear()
            out.both = as(A, XMPP, {latitude: "44.12345", longitude: "-111.98765", accuracy: "8"})
            out.bothExact = xmppPushes(shareId).filter(push => push.event === "position")
            out.bothRough = xmppPushes(rough).filter(push => push.event === "position")
            out.feeding = xmppPushes(rough).filter(push => push.event === "feeding")
            out.feedingAgain = xmppPushes(shareId).filter(push => push.event === "feeding").length
            // the approximate one keeps only its cell, the base of its next
            out.roughKept = xmppLatest(rough).map(row => Number(row.latitude)).join()
            out.lastRough = lastOf(C, rough)

            // a share the phone sends takes it too once its owner opts in, which raises the version: the phone's report of
            // the old version is refused until its person confirms, and its dialog's words say where the XMPP app's goes
            const phone = deviceKey("Loc XMPP phone")
            later(6000)
            const sent = asDevice(phone, "create#Share", {audienceList: [contact], thruDate: new Date(shared.now + HOUR)}).shareId
            const confirmed = versionOf(sent)
            out.phoneBefore = asDevice(phone, "get#AppShare", {shareId: sent}).share.audienceText
            asDevice(phone, "update#Share", {shareId: sent, takeXmppLocation: "true"})
            out.phoneAfter = asDevice(phone, "get#AppShare", {shareId: sent}).share.audienceText
            out.phoneOld = asDevice(phone, "report#Position", {shareId: sent, latitude: "44.6", longitude: "-111.9", audienceVersion: String(confirmed)}).reasonCode
            out.phoneNew = asDevice(phone, "report#Position", {shareId: sent, latitude: "44.6", longitude: "-111.9", audienceVersion: String(versionOf(sent))}).statusCode
            later(61000)
            capture().clear()
            out.phoneXmpp = as(A, XMPP, {latitude: "44.7", longitude: "-111.9"}).statusCode
            out.phoneTook = xmppPushes(sent).filter(push => push.event === "position").length
            // turned off: the XMPP latest goes, the version stays, and the XMPP app's position no longer reaches it
            const onVersion = versionOf(sent)
            as(A, "update#Share", {shareId: sent, takeXmppLocation: "false"})
            out.offVersion = versionOf(sent) - onVersion
            out.offKept = xmppLatest(sent).length
            later(61000)
            capture().clear()
            as(A, XMPP, {latitude: "44.8", longitude: "-111.9"})
            out.offTook = xmppPushes(sent).filter(push => push.event === "position").length
            as(A, "stop#Share", {shareId: sent})

            // a contact added later: told, the version raised, and the next position from then on; the end carried
            later(6000)
            // (the opt-in needs an XMPP contact: it comes with the contact's add)
            const late = as(A, "create#Share", {audienceList: [toUser(B)], thruDate: new Date(shared.now + HOUR)}).shareId
            out.lateNoContact = as(A, "update#Share", {shareId: late, takeXmppLocation: "true"}).reasonCode
            capture().clear()
            const before = versionOf(late)
            out.lateAdded = as(A, "update#Share", {shareId: late, addAudienceList: [contact], takeXmppLocation: "true"})
            out.lateVersion = versionOf(late) - before
            out.lateTold = told("LocationSharedXmpp")
            out.lateChanged = xmppPushes(late).filter(push => push.event === "changed").map(push => push.thruDate != null)

            // stopped: an empty item to the contact, and the XMPP latest gone; a revoked contact gets one too
            capture().clear()
            as(A, "stop#Share", {shareId})
            out.ended = xmppPushes(shareId).filter(push => push.event === "ended").map(push => push.userIds.join())
            out.xmppLatestAfter = xmppLatest(shareId).length
            const row = rows("moqui.maps.LocationShareAudience", {locationShareId: rough, audienceTypeEnumId: "LsaXmpp"})[0]
            as(A, "revoke#Audience", {shareId: rough, audienceSeqId: row.audienceSeqId})
            out.revoked = xmppPushes(rough).filter(push => push.event === "revoked").map(push => push.userIds.join())
            const roughRow = sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", rough).one())
            out.roughOptIn = roughRow.takeXmppLocation
            out.roughReason = sys(() =>
                Array.from(
                    ec.entity
                        .find("moqui.entity.EntityAuditLog")
                        .condition({changedEntityName: "moqui.maps.LocationShare", changedFieldName: "takeXmppLocation", pkPrimaryValue: rough, newValueText: "N"})
                        .list()
                ).map(audit => audit.changeReason)
            ).join()
            out.roughXmppKept = xmppLatest(rough).length
            as(A, "stop#Share", {shareId: rough})
            out.afterRevoke = xmppPushes(rough).filter(push => push.event === "ended").length
            as(A, "stop#Share", {shareId: late})
        }))
        return out
    },
    then(out) {
        out.made.errors == ""
        out.contactRow.userId == C
        out.contactTold.includes(C)
        out.ownerContactName.userName == null
        out.ownerContactName.jid != null
        out.none.reasonCode == "NO_XMPP_SHARE"
        out.none.errors == ""
        out.optIn.errors == ""
        out.versionRaised.join() == "1,0"
        out.audited == 1
        out.taken.statusCode == 200
        out.xmpp.filter(push => push.event === "position").map(push => push.userIds.join()).join() == C
        out.xmpp.filter(push => push.event === "position")[0].latitude == 44.2
        out.xmpp.filter(push => push.event === "position")[0].accuracy == 15
        out.xmpp.filter(push => push.event === "position")[0].thruDate != null
        out.xmpp.filter(push => push.event === "feeding").map(push => push.userIds.join()).join() == A
        out.xmpp.filter(push => push.event === "feeding")[0].text.includes("loc.share.c@loc.example.test")
        out.web.length == 0
        out.latest == null
        out.trail == 0
        out.bRead.share != null
        out.bRead.latest == null
        out.dRead.share != null
        out.dRead.latest == null
        out.ownerRead.latest == null
        out.ownerRead.share.lastSource == "xmpp"
        out.ownerRead.share.takeXmppLocation == true
        out.ownerRead.share.xmppAgeSeconds == 0
        out.exactKept == "||"
        out.lastExact.length == 0
        out.lastPage.length == 1 && out.lastPage[0].latitude == 44.4 && out.lastPage[0].event == "position"
        out.lastPage[0].ownerUserId == A && out.lastPage[0].thruDate != null && out.lastPage[0].observedDate != null
        out.lastOfPerson.length == 0
        out.lastRough.length == 1 && String(out.lastRough[0].latitude) == out.roughKept
        out.soon.statusCode == 429
        out.bad.statusCode == 400
        out.bad.reasonCode == "BAD_POSITION"
        out.bad.errors == ""
        out.ahead.statusCode == 200
        out.aheadPush.length == 1
        out.aheadObserved == 0
        out.pageWeb.length == 1
        !out.pageWeb[0].split(",").includes(C)
        out.pageXmpp.join() == C
        out.pageSource == "device"
        out.both.statusCode == 200
        out.bothExact.length == 1
        out.bothExact[0].latitude == 44.12345
        out.bothRough.length == 1
        out.bothRough[0].latitude == 44.125
        out.bothRough[0].accuracy == 1000
        // the XMPP push holds the cell and its times, nothing else: no heading, speed or fix
        Object.keys(out.bothRough[0]).sort().join() == "accuracy,event,latitude,longitude,observedDate,ownerUserId,shareId,thruDate,userIds"
        !JSON.stringify(out.bothRough).includes("44.12345")
        out.roughKept == "44.125"
        !out.phoneBefore.includes("XMPP app")
        out.phoneAfter.endsWith(" (your XMPP app's location also goes to your XMPP contacts)")
        out.phoneOld == "AUDIENCE_CHANGED"
        out.phoneNew == 200
        out.phoneXmpp == 200
        out.phoneTook == 1
        out.offVersion == 0
        out.offKept == 0
        out.offTook == 0
        out.feeding.length == 1
        out.feedingAgain == 0
        out.lateAdded.errors == ""
        // the contact added and the opt-in turned on: each raises it
        out.lateVersion == 2
        out.lateNoContact == "XMPP_NO_CONTACT"
        out.lateTold.join() == C
        out.lateChanged.join() == "true"
        out.ended.join() == C
        out.xmppLatestAfter == 0
        out.revoked.join() == C
        out.roughOptIn == "N"
        out.roughReason.includes("last XMPP contact revoked")
        out.afterUserRevoke == "Y"
        out.afterContactRevoke == "N"
        out.noContact == "XMPP_NO_CONTACT"
        out.roughXmppKept == 0
        out.afterRevoke == 0
    }
})
