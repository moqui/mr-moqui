// A chat room as a location share's live audience (LsaChatRoom; LocationShares.js, ChatInvites.js,
// ChatInviteOnly.eecas.xml): only an invite-only room the owner is in is taken; its readers are the room's current members
// at each read and push, never a non-member, one who left or one who blocked the room; a person who joins by an accepted
// invite reads the share at the next read with no audience row written, the share does not pause (the audience version
// stays) and each sharer is told once; a member who leaves, is taken out or blocks the room reads nothing at the next
// read, gets no push, and their own share with the room ends; a sharer's block hides that sharer's share from the person.
// The room and its people are test/data/LocationRoomAudienceTestData.xml (the Rivera family, invite-only; the book club,
// a private room). Its shares are stopped in cleanup.
// Run: ./moq test framework --spec LocationRoomAudience
const S = "org.moqui.maps.LocationServices."
const CHAT = "org.moqui.chat.ChatServices."
const INVITES = "org.moqui.chat.ChatInviteServices."
const FAMILY = "LRA_FAMILY"
const CLUB = "LRA_CLUB"
const SAM = "LRA_SAM"
const ANA = "LRA_ANA"
const LUIS = "LRA_LUIS"
const MAYA = "LRA_MAYA"
const TOM = "LRA_TOM"
const JUNE = "LRA_JUNE"
const OMAR = "LRA_OMAR"
const USERS = [SAM, ANA, LUIS, MAYA, TOM, JUNE, OMAR]
const GROUP = "LRA_SPEC_CHAT"
const shared = {}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace("_", ".")
// a call as the user, with authorization on: its results, and its errors as text
function as(userId, name, parameters, key) {
    ec.user.internalLoginUser(username(userId))
    if (key) ec.user.loginUserKey(key)
    ec.artifactExecution.enableAuthz()
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(name.includes(".") ? name : S + name).parameters(parameters || {}).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setAll(fields).createOrUpdate())
const at = millis => ec.user.setEffectiveTime(millis)
const later = millis => {
    shared.now += millis
    at(shared.now)
    return shared.now
}
const toRoom = chatRoomId => ({audienceTypeEnumId: "LsaChatRoom", chatRoomId})
const shareRow = shareId => sys(() => ec.entity.find("moqui.maps.LocationShare").condition("locationShareId", shareId).one())
const audienceCount = shareId => sys(() => ec.entity.find("moqui.maps.LocationShareAudience").condition("locationShareId", shareId).count())
const reads = (userId, shareId) => as(userId, "get#Share", {shareId})
const listed = (userId, shareId) => Array.from(as(userId, "find#SharedWithMe").shareList || []).some(row => row.shareId === shareId)
const capture = () => ec.factory.getTool("NotificationCapture")
const messagesOf = topic =>
    capture()
        .getMessages(topic)
        .map(row => Object.assign({userIds: Array.from(row.userIds || [])}, typeof row.message === "string" ? JSON.parse(row.message) : row.message))
const pushedTo = shareId =>
    Array.from(new Set(messagesOf("locationShare:" + shareId).filter(row => row.event === "position").flatMap(row => row.userIds)))
// Sam's share, sent from his phone (a device key), so its reports carry the audience version the phone confirmed
function samReport(latitude) {
    later(6000)
    return as(SAM, "report#Position", {shareId: shared.shareId, latitude, longitude: "-111.9", observedDate: new Date(shared.now),
        audienceVersion: shared.version}, shared.samKey)
}

spec({
    stepwise: true,
    setupSpec() {
        sys(() => ec.entity.makeDataLoader().location("component://framework/test/data/LocationRoomAudienceTestData.xml").load())
        // the chat services for the spec's people, as Comms grants them
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Location room audience spec"})
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            make("moqui.security.ArtifactGroup", {artifactGroupId: GROUP, description: "Location room audience spec"})
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: GROUP, artifactName: "org\\.moqui\\.chat\\..*", artifactTypeEnumId: "AT_SERVICE",
                nameIsPattern: "Y", inheritAuthz: "Y"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP, userGroupId: GROUP, artifactGroupId: GROUP, authzTypeEnumId: "AUTHZT_ALWAYS",
                authzActionEnumId: "AUTHZA_ALL"})
        })
        // Both room specs share this group and its grant periods on a single worker.
        for (const userId of USERS) make("moqui.security.UserGroupMember", {
            userGroupMemberId: GROUP + "_" + userId, userGroupId: GROUP, userId, fromDate: new Date(0)
        })
        shared.now = Math.floor(Date.now() / 1000) * 1000
        at(shared.now)
        // a device key of Sam's, as the app's sign-in makes one (named)
        const keys = () => sys(() => Array.from(ec.entity.find("moqui.security.UserLoginKey").condition("userId", SAM).list()).map(row => row.loginKey))
        ec.user.internalLoginUser(username(SAM))
        const before = keys()
        shared.samKey = ec.user.getLoginKey()
        const hash = keys().find(found => !before.includes(found))
        sys(() => {
            const row = ec.entity.find("moqui.security.UserLoginKey").condition("loginKey", hash).one()
            row.deviceName = "Sam phone"
            row.update()
        })
        capture().enable()
        capture().clear()
    },
    cleanupSpec() {
        capture().disable()
        capture().clear()
        for (const userId of USERS)
            for (const share of Array.from(as(userId, "find#MyShares").shareList || [])) as(userId, "stop#Share", {shareId: share.shareId})
        as(OMAR, CHAT + "remove#Member", {chatRoomId: FAMILY})
        sys(() => ec.entity.find("moqui.chat.ChatUserBlock").condition("userId", SAM).condition("blockedUserId", "in", USERS).deleteAll())
        ec.user.logoutUser()
    }
})

feature("a share with an invite-only room is read by its current members alone; a room of another type is refused", {
    when() {
        shared.club = as(OMAR, "create#Share", {audienceList: [toRoom(CLUB)], thruDate: new Date(shared.now + 3600000)})
        shared.notMine = as(OMAR, "create#Share", {audienceList: [toRoom(FAMILY)], thruDate: new Date(shared.now + 3600000)})
        shared.made = as(SAM, "create#Share", {audienceList: [toRoom(FAMILY)], thruDate: new Date(shared.now + 3600000), label: "Sam"},
            shared.samKey)
        shared.shareId = shared.made.shareId
        shared.version = String(shareRow(shared.shareId).audienceVersion)
        shared.rows = audienceCount(shared.shareId)
        capture().clear()
        shared.sent = samReport("40.1")
        shared.pushed = pushedTo(shared.shareId)
        shared.read = {}
        for (const userId of [ANA, LUIS, MAYA, TOM, JUNE, OMAR]) shared.read[userId] = reads(userId, shared.shareId)
        shared.anaLists = listed(ANA, shared.shareId)
        shared.omarLists = listed(OMAR, shared.shareId)
    },
    then() {
        shared.club.reasonCode == "ROOM_NOT_ALLOWED"
        shared.notMine.reasonCode == "ROOM_NOT_ALLOWED"
        shared.made.errors == ""
        shared.sent.statusCode == 200
        shared.pushed.slice().sort().join(",") == [ANA, LUIS, MAYA].sort().join(",")
        shared.read[ANA].errors == ""
        shared.read[ANA].latest != null
        shared.read[LUIS].latest != null
        shared.read[MAYA].latest != null
        shared.read[TOM].reasonCode == "SHARE_NOT_FOUND"
        shared.read[JUNE].reasonCode == "SHARE_NOT_FOUND"
        shared.read[OMAR].reasonCode == "SHARE_NOT_FOUND"
        shared.read[OMAR].latest == null
        shared.anaLists
        !shared.omarLists
    }
})

feature("a person who joins by an accepted invite reads the share at the next read, with no audience row and no pause; the sharer is told once", {
    when() {
        capture().clear()
        later(1000)
        shared.invite = as(ANA, INVITES + "invite#Person", {chatRoomId: FAMILY, userId: OMAR})
        shared.accepted = as(OMAR, INVITES + "accept#RoomInvite", {chatRoomInviteId: shared.invite.chatRoomInviteId})
        shared.joinNotices = messagesOf("LocationAudienceJoined")
        shared.readAtJoin = reads(OMAR, shared.shareId)
        // the phone's report with the audience version it confirmed before the join
        shared.afterJoin = samReport("40.2")
        shared.readAfter = reads(OMAR, shared.shareId)
        shared.omarLists = listed(OMAR, shared.shareId)
    },
    then() {
        shared.invite.errors == ""
        shared.accepted.errors == ""
        shared.accepted.chatRoomId == FAMILY
        shared.readAtJoin.errors == ""
        shared.readAtJoin.latest == null
        shared.afterJoin.statusCode == 200
        String(shareRow(shared.shareId).audienceVersion) == shared.version
        audienceCount(shared.shareId) == shared.rows
        shared.readAfter.latest != null
        shared.omarLists
        shared.joinNotices.length == 1
        shared.joinNotices[0].userIds.join(",") == SAM
        shared.joinNotices[0].userName == "Omar Haddad"
        shared.joinNotices[0].roomName == "Rivera family"
        shared.joinNotices[0].shareId == shared.shareId
    }
})

feature("a member who leaves, is taken out or blocks the room reads nothing at the next read, gets no push, and their own share with the room ends", {
    when() {
        const own = {}
        for (const userId of [ANA, LUIS, MAYA])
            own[userId] = as(userId, "create#Share", {audienceList: [toRoom(FAMILY)], thruDate: new Date(shared.now + 3600000)}).shareId
        shared.own = own
        shared.left = as(ANA, CHAT + "remove#Member", {chatRoomId: FAMILY})
        shared.removed = as(SAM, CHAT + "remove#Member", {chatRoomId: FAMILY, userId: LUIS})
        shared.blocked = sys(() => ec.service.sync().name("org.moqui.chat.ChatBlockServices.set#MemberFilters")
            .parameters({userId: MAYA, chatRoomIdList: [FAMILY], filterEnumId: "CmfBlocked", replace: true}).requireNewTransaction(true).call() || {})
        ec.message.clearErrors()
        capture().clear()
        shared.sent = samReport("40.3")
        shared.pushed = pushedTo(shared.shareId)
        shared.read = {}
        for (const userId of [ANA, LUIS, MAYA]) shared.read[userId] = reads(userId, shared.shareId)
    },
    then() {
        shared.left.errors == ""
        shared.removed.errors == ""
        shared.sent.statusCode == 200
        shared.pushed.join(",") == OMAR
        shared.read[ANA].reasonCode == "SHARE_NOT_FOUND"
        shared.read[LUIS].reasonCode == "SHARE_NOT_FOUND"
        shared.read[MAYA].reasonCode == "SHARE_NOT_FOUND"
        shareRow(shared.own[ANA]).endedDate != null
        shareRow(shared.own[LUIS]).endedDate != null
        shareRow(shared.own[MAYA]).endedDate != null
        shareRow(shared.shareId).endedDate == null
    }
})

feature("a share with a room that is archived reaches nobody while it is, and its members again after", {
    when() {
        const archive = (archived) => sys(() => {
            const room = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", FAMILY).one()
            room.archivedDate = archived ? ec.user.nowTimestamp : null
            room.update()
        })
        archive(true)
        const during = {read: reads(OMAR, shared.shareId), lists: listed(OMAR, shared.shareId)}
        archive(false)
        return {during, after: reads(OMAR, shared.shareId)}
    },
    then({during, after}) {
        during.read.reasonCode == "SHARE_NOT_FOUND"
        !during.lists
        after.latest != null
    }
})

feature("a sharer's block hides that sharer's share from the person, who stays in the room", {
    when() {
        shared.block = as(SAM, "org.moqui.chat.ChatBlockServices.block#ChatUser", {blockedUserId: OMAR})
        capture().clear()
        shared.sent = samReport("40.4")
        shared.pushed = pushedTo(shared.shareId)
        shared.read = reads(OMAR, shared.shareId)
        shared.lists = listed(OMAR, shared.shareId)
        shared.stillMember = sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: FAMILY, userId: OMAR}).one().leftDate == null)
    },
    then() {
        shared.block.errors == ""
        shared.sent.statusCode == 200
        !shared.pushed.includes(OMAR)
        shared.read.reasonCode == "SHARE_NOT_FOUND"
        !shared.lists
        shared.stillMember
    }
})
