// Invite-only chat rooms (ChatInviteOnly.eecas.xml, ChatInvites.js invitePerson, acceptInvite, checkMemberEntry): a room
// whose ChatRoomType value has optionValue invite-only takes its maker's first row, and then a person only by an invite
// of a member that they accepted, once; every other write that makes someone a member is refused, one case each: a
// bridge's external member, an administrator's generic write, an import (also with entity ECA rules off), and another
// chat service (add#Member); a room at location@max-audience members takes no more, by invite or by accept.
// The room type and the people are test/data/LocationRoomAudienceTestData.xml; the room is the spec's own.
// Run: ./moq test framework --spec ChatInviteOnly
const CHAT = "org.moqui.chat.ChatServices."
const INVITES = "org.moqui.chat.ChatInviteServices."
const ROOM = "LRA_IO_SPEC"
const SAM = "LRA_SAM"
const TOM = "LRA_TOM"
const JUNE = "LRA_JUNE"
const OMAR = "LRA_OMAR"
const USERS = [SAM, TOM, JUNE, OMAR]
const GROUP = "LRA_SPEC_CHAT"
const MEMBER = "moqui.chat.ChatRoomMember"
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
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
    ec.artifactExecution.enableAuthz()
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(name).parameters(parameters || {}).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const make = (entity, fields) => sys(() => {
    const row = ec.entity.makeValue(entity).setAll(fields)
    if (fields.createdByUserId) row.set("createdByUserId", fields.createdByUserId)
    row.createOrUpdate()
})
// a write in a transaction of its own, as the writer's own would be: its error as text, empty when it went through
function tried(run) {
    let error = ""
    try {
        ec.transaction.runRequireNew(30, "spec write", () => sys(run))
    } catch (err) {
        error = String(err.message || err)
    }
    if (ec.message.hasError()) error += ec.message.errorsString
    ec.message.clearErrors()
    return error
}
const current = userId => sys(() => ec.entity.find(MEMBER).condition({chatRoomId: ROOM, userId}).condition("leftDate", null).count())
const memberRow = userId => ({chatRoomId: ROOM, chatActorId: userId, userId, roleEnumId: "CmrMember", joinedDate: new Date(), lastReadEventSeq: 0})

spec({
    stepwise: true,
    setupSpec() {
        sys(() => ec.entity.makeDataLoader().location("component://framework/test/data/LocationRoomAudienceTestData.xml").load())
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
        make("moqui.chat.ChatRoom", {chatRoomId: ROOM, roomTypeEnumId: "LRA_INVITE_ONLY", roomName: "Invite-only spec", visibilityEnumId: "CrvMembers",
            createdByUserId: SAM, createdDate: new Date(), lastEventSeq: 0})
    },
    cleanupSpec() {
        for (const userId of [TOM, OMAR]) as(userId, CHAT + "remove#Member", {chatRoomId: ROOM})
        ec.user.logoutUser()
    }
})

feature("an invite-only room takes its maker's first row, and a person by an invite they accept, once", {
    when() {
        shared.maker = tried(() => ec.entity.makeValue(MEMBER).setAll(Object.assign(memberRow(SAM), {roleEnumId: "CmrOwner"})).create())
        shared.invite = as(SAM, INVITES + "invite#Person", {chatRoomId: ROOM, userId: TOM})
        shared.again = as(SAM, INVITES + "invite#Person", {chatRoomId: ROOM, userId: TOM})
        shared.mine = as(TOM, INVITES + "find#MyRoomInvites").inviteList || []
        shared.notTheirs = as(JUNE, INVITES + "accept#RoomInvite", {chatRoomInviteId: shared.invite.chatRoomInviteId})
        shared.accept = as(TOM, INVITES + "accept#RoomInvite", {chatRoomInviteId: shared.invite.chatRoomInviteId})
        shared.acceptAgain = as(TOM, INVITES + "accept#RoomInvite", {chatRoomInviteId: shared.invite.chatRoomInviteId})
        shared.inviteRow = sys(() => ec.entity.find("moqui.chat.ChatRoomInvite").condition("chatRoomInviteId", shared.invite.chatRoomInviteId).one())
        // the used invite does not let him back once he left
        as(TOM, CHAT + "remove#Member", {chatRoomId: ROOM})
        shared.backWithout = tried(() => {
            const row = ec.entity.find(MEMBER).condition({chatRoomId: ROOM, userId: TOM}).one()
            row.leftDate = null
            row.update()
        })
        shared.reinvite = as(SAM, INVITES + "invite#Person", {chatRoomId: ROOM, userId: TOM})
        shared.back = as(TOM, INVITES + "accept#RoomInvite", {chatRoomInviteId: shared.reinvite.chatRoomInviteId})
    },
    then() {
        shared.maker == ""
        shared.invite.errors == ""
        shared.again.repeated === true
        shared.again.chatRoomInviteId == shared.invite.chatRoomInviteId
        shared.mine.some(row => row.chatRoomInviteId == shared.invite.chatRoomInviteId && row.roomName == "Invite-only spec")
        shared.notTheirs.reasonCode == "notFound"
        shared.accept.errors == ""
        shared.acceptAgain.reasonCode == "notFound"
        shared.inviteRow.statusId == "CriAccepted"
        shared.inviteRow.joinedDate != null
        shared.backWithout.includes("accepting an invite")
        shared.back.errors == ""
        current(TOM) == 1
        sys(() => ec.entity.find(MEMBER).condition({chatRoomId: ROOM, userId: TOM}).count()) == 1
    }
})

feature("a room takes no type but the four, or one registered as invite-only", {
    when() {
        const create = roomTypeEnumId => as(SAM, CHAT + "create#Room", {roomName: "Typed", roomTypeEnumId})
        // another network's rooms are its bridge's to make, and an enumeration of another type is no room type
        return {external: create("CrtExternal"), other: create("CmrOwner"), inviteOnly: create("LRA_INVITE_ONLY")}
    },
    then({external, other, inviteOnly}) {
        !external.chatRoomId && external.errors.includes("Unknown chat room type CrtExternal")
        !other.chatRoomId && other.errors.includes("Unknown chat room type CmrOwner")
        !!inviteOnly.chatRoomId
    }
})

feature("every other write that makes someone a member is refused: a bridge, an administrator's generic write, an import, another chat service", {
    when() {
        // a bridge's inbound item: an external actor's member row, as process#InboundItem writes it
        shared.bridge = tried(() => {
            const actor = ec.entity.makeValue("moqui.chat.ChatActor")
            actor.setSequencedIdPrimary()
            actor.setAll({kindEnumId: "CakExternal", createdDate: new Date()})
            actor.create()
            shared.externalActorId = actor.chatActorId
            ec.entity.makeValue(MEMBER).setAll({chatRoomId: ROOM, chatActorId: actor.chatActorId, userId: null, roleEnumId: "CmrMember",
                joinedDate: new Date(), lastReadEventSeq: 0, notificationLevelEnumId: "CnlNone"}).create()
        })
        // an administrator's generic write (the entity tools' entity-auto store), authorization off
        shared.admin = tried(() => ec.service.sync().name("store#moqui.chat.ChatRoomMember").parameters(memberRow(JUNE)).call())
        // an import of the member's row as data text, and again with entity ECA rules off (Tools' Data Load default)
        const xml = `<entity-facade-xml><moqui.chat.ChatRoomMember chatRoomId="${ROOM}" chatActorId="${JUNE}" userId="${JUNE}" roleEnumId="CmrMember" lastReadEventSeq="0"/></entity-facade-xml>`
        shared.importText = tried(() => ec.entity.makeDataLoader().xmlText(xml).load())
        shared.importNoEca = tried(() => ec.entity.makeDataLoader().xmlText(xml).disableEntityEca(true).load())
        // another chat service: a member adds a person
        shared.service = as(SAM, CHAT + "add#Member", {chatRoomId: ROOM, userId: JUNE})
        shared.externalRows = sys(() => ec.entity.find(MEMBER).condition({chatRoomId: ROOM, userId: null}).count())
    },
    then() {
        shared.bridge.includes("accepting an invite")
        shared.admin.includes("accepting an invite")
        shared.importText.includes("accepting an invite")
        shared.importNoEca.includes("accepting an invite")
        shared.service.errors.includes("accepting an invite")
        current(JUNE) == 0
        shared.externalRows == 0
    }
})

feature("a room at location@max-audience members takes no more, by invite or by accept", {
    when() {
        // Sam and Tom are in it: two members
        shared.count = sys(() => ec.entity.find(MEMBER).condition("chatRoomId", ROOM).condition("leftDate", null).condition("userId", "not-equals", null).count())
        shared.fullInvite = withConf("location@max-audience", "2", () => as(SAM, INVITES + "invite#Person", {chatRoomId: ROOM, userId: OMAR}))
        shared.invite = withConf("location@max-audience", "3", () => as(SAM, INVITES + "invite#Person", {chatRoomId: ROOM, userId: OMAR}))
        shared.fullAccept = withConf("location@max-audience", "2", () =>
            as(OMAR, INVITES + "accept#RoomInvite", {chatRoomInviteId: shared.invite.chatRoomInviteId}))
        shared.accept = withConf("location@max-audience", "3", () =>
            as(OMAR, INVITES + "accept#RoomInvite", {chatRoomInviteId: shared.invite.chatRoomInviteId}))
    },
    then() {
        shared.count == 2
        shared.fullInvite.reasonCode == "roomFull"
        shared.invite.errors == ""
        shared.fullAccept.reasonCode == "roomFull"
        shared.accept.errors == ""
        current(OMAR) == 1
    }
})
