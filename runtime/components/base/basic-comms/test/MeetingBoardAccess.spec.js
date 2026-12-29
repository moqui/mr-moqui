// A meeting's grant to its open board (MeetingBoardAccess.js), which the collab socket asks at a join and again when the
// call changes: refused for another page, a closed board, a leg that left, a member who left the room, a wrong guest
// credential or link token, and a call that ended.
const grantCall = (service, parameters) => {
    const result = ec.service.sync().name(service).parameters(parameters).disableAuthz().call() || {}
    const error = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return {...result, error}
}
const find = (entity, keys) => ec.entity.find(entity).condition(keys).disableAuthz()

feature("a meeting board grant follows the board, the leg, the room membership and the call", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const call = "org.moqui.call.CallServices."
        grantCall(call + "register#MediaNode", {instanceId:"board-grant-spec", mediaAddress:"127.0.0.1:20102"})
        const {chatRoomId} = grantCall("org.moqui.chat.ChatServices.create#Room", {roomName:"Grant review", roomTypeEnumId:"CrtPrivate"})
        const started = grantCall(call + "start#Call", {chatRoomId})
        if (started.error) throw Error(started.error)
        const {callSessionId, callLegId} = started
        const board = grantCall(call + "create#MeetingBoard", {callSessionId, pageName:"Grant board"})
        const other = grantCall(call + "create#MeetingBoard", {callSessionId, pageName:"Grant other"})
        if (board.error || other.error) throw Error(board.error || other.error)
        const wikiPageId = board.wikiPageId
        // the call's rows as the call engine writes them
        ec.artifactExecution.disableAuthz()
        const row = ec.entity.makeValue("moqui.call.CallBoard")
        row.setFields({callSessionId, wikiPageId, openedByUserId:ec.user.userId, openedDate:ec.user.nowTimestamp,
            memberCanEdit:"Y", guestCanEdit:"Y"}, true, null, null)
        row.create()
        const grant = (extra) => grantCall("org.moqui.call.MeetingBoardServices.get#MeetingBoardGrant",
            {wikiPageId, callSessionId, callLegId, userId:ec.user.userId, ...extra})
        const asked = {}
        asked.open = grant({})
        asked.otherPage = grant({wikiPageId:other.wikiPageId})
        asked.wrongCredential = grant({credential:"x".repeat(40)})
        asked.image = grantCall("org.moqui.call.MeetingBoardServices.access#MeetingBoardImage",
            {wikiPageId, filename:"photo.png", token:"not-a-link-token", credential:"y".repeat(40)})

        const board_ = find("moqui.call.CallBoard", {callSessionId, wikiPageId}).one()
        board_.set("closedDate", ec.user.nowTimestamp); board_.update()
        asked.closed = grant({})
        board_.set("closedDate", null); board_.update()

        const leg = find("moqui.call.CallLeg", {callLegId}).one()
        leg.set("statusId", "ClsLeft"); leg.update()
        asked.legLeft = grant({})
        leg.set("statusId", "ClsAnswered"); leg.update()

        const member = find("moqui.chat.ChatRoomMember", {chatRoomId, userId:ec.user.userId}).one()
        member.set("leftDate", ec.user.nowTimestamp); member.update()
        asked.leftRoom = grant({})
        member.set("leftDate", null); member.update()

        asked.again = grant({})
        grantCall(call + "end#Call", {callSessionId})
        asked.ended = grant({})
        ec.artifactExecution.enableAuthz()
        return asked
    },
    then(r) {
        r.open.error === "" && r.open.canView === true && r.open.canEdit === true
        r.open.writerUserId === "EX_JOHN_DOE"
        !r.otherPage.canView
        !r.wrongCredential.canView
        r.image.denied === true
        !r.closed.canView
        !r.legLeft.canView
        !r.leftRoom.canView
        r.again.canView === true
        !r.ended.canView
    }
})

feature("a room member with no grant of the chat services opens the room's board in its meeting; one who left the room does not", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const calls = "org.moqui.call.CallServices."
        const service = (name, params) => {
            const result = grantCall(name, params)
            if (result.error) throw Error(name + ": " + result.error)
            return result
        }
        const member = "BOARD_ROOM_MEMBER"
        service("create#moqui.security.UserAccount", {userId: member, username: "board.room.member", userFullName: "Room member"})
        service(calls + "register#MediaNode", {instanceId:"board-room-spec", mediaAddress:"127.0.0.1:20104"})
        const {chatRoomId} = service("org.moqui.chat.ChatServices.create#Room", {roomName:"Room drawing", roomTypeEnumId:"CrtPrivate",
            memberUserIdList:[member]})
        // the calls' screen alone, with nothing for what it calls
        const screen = "component://basic-comms/screen/BasicComms/Calls.xml"
        const group = "BOARD_ROOM_SCREEN"
        service("create#moqui.security.UserGroup", {userGroupId:group, description:"Board room members"})
        service("create#moqui.security.UserGroupMember", {userGroupId:group, userId:member, fromDate:0})
        service("create#moqui.security.ArtifactGroup", {artifactGroupId:group, description:"The calls' screen"})
        service("create#moqui.security.ArtifactGroupMember", {artifactGroupId:group, artifactName:screen, artifactTypeEnumId:"AT_XML_SCREEN",
            nameIsPattern:"N", inheritAuthz:"N"})
        service("create#moqui.security.ArtifactAuthz", {artifactAuthzId:group, userGroupId:group, artifactGroupId:group,
            authzTypeEnumId:"AUTHZT_ALLOW", authzActionEnumId:"AUTHZA_ALL"})
        ec.user.internalLoginUser("board.room.member")
        try {
            const {callSessionId, callLegId} = service(calls + "start#Call", {chatRoomId})
            const {wikiPageId} = service(calls + "create#MeetingBoard", {callSessionId, pageName:"Member's board"})
            const {generation} = service(calls + "bind#Connection", {callSessionId, callLegId})
            // as the browser puts a board on the meeting's stage: a call of the spec's own would lend its nested calls the
            // spec's authorization, which a request's have not, so it is made in a frame of the user's
            const stage = action => ec.artifactExecution.runAsUser(screen,
                () => grantCall("org.moqui.call.StageServices.change#CallStage",
                    {callSessionId, callLegId, generation, action, kind:"board", wikiPageId}))
            const opened = stage("ask")
            const grant = service("org.moqui.call.MeetingBoardServices.get#MeetingBoardGrant",
                {wikiPageId, callSessionId, callLegId, userId:member})
            let refused = ""
            try {
                ec.service.sync().name("org.moqui.chat.ChatServices.get#RoomAccess").parameters({chatRoomId}).call()
            } catch (e) { refused = String(e.message) }
            ec.message.clearErrors()
            stage("stop")
            const was = ec.artifactExecution.disableAuthz()
            try {
                const row = find("moqui.chat.ChatRoomMember", {chatRoomId, userId:member}).one()
                row.set("leftDate", ec.user.nowTimestamp)
                row.update()
            } finally { if (!was) ec.artifactExecution.enableAuthz() }
            return {opened, grant, refused, afterLeaving:stage("ask")}
        } finally { ec.message.clearErrors(); ec.user.internalLoginUser("john.doe") }
    },
    then({opened, grant, refused, afterLeaving}) {
        opened.error === "" && opened.stage?.kind === "board"
        grant.canView === true && grant.canEdit === true
        // the user has no grant of the service itself, which the wiki's check asks for them
        refused.includes("not authorized")
        afterLeaving.stage?.kind !== "board"
    }
})

feature("the owner opens a recurring board after early arrivals and revocation ends guest image access", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const calls = "org.moqui.call.CallServices."
        const wiki = "org.moqui.resource.WikiServices."
        const service = (name, params) => {
            const result = grantCall(name, params)
            if (result.error) throw Error(name + ": " + result.error)
            return result
        }
        const reader = "BOARD_EARLY_READER"
        service("create#moqui.security.UserAccount", {userId: reader, username: "board.early.reader", userFullName: "Early reader"})
        service(calls + "register#MediaNode", {instanceId:"board-recurring-spec", mediaAddress:"127.0.0.1:20103"})
        const {chatRoomId} = service("org.moqui.chat.ChatServices.create#Room", {roomName:"Recurring meeting", memberUserIdList:[reader]})
        const {wikiSpaceId} = service(wiki + "create#WikiSpace", {wikiSpaceId:"EARLY", restrictUpdate:"Y", description:"Recurring boards",
            memberList:[{userId:reader, allowView:"Y", allowUpdate:"N"}]})
        const {wikiPageId} = service(wiki + "create#WikiBoard", {wikiSpaceId, pageName:"Recurring drawing"})
        const {callLinkId, token} = service(calls + "create#CallLink", {name:"Weekly sketch", wikiPageId, chatRoomId, policy:"link"})
        const guest = service(calls + "join#AsGuest", {token, displayName:"Early visitor"})
        const callSessionId = guest.callSessionId
        const boardRows = () => find("moqui.call.CallBoard", {callSessionId, wikiPageId}).count()
        const afterGuest = boardRows()
        ec.user.internalLoginUser("board.early.reader")
        const rights = service(wiki + "get#WikiPageAccess", {wikiPageId})
        const member = service(calls + "join#Call", {callSessionId})
        const afterMember = boardRows()
        ec.user.internalLoginUser("john.doe")
        const opened = service(calls + "open#CallLink", {callLinkId})
        const keys = {callSessionId, wikiPageId, callLegId:guest.callLegId, credential:guest.credential}
        const image = params => service("org.moqui.call.MeetingBoardServices.access#MeetingBoardImage",
            {...keys, token, ...params})
        const file = () => uploadedFile("sketch.png", "pixels", "image/png")
        const uploaded = image({attachmentFile:file()})
        const read = image({filename:"sketch.png"})
        const grant = () => service("org.moqui.call.MeetingBoardServices.get#MeetingBoardGrant", keys)
        const before = grant()
        // Assist's tools draw on it for a member of the call who may only view its page, and for nobody once the call ended
        const asMember = () => {
            ec.user.internalLoginUser("board.early.reader")
            try {
                return ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardTools.js").previewDraw({wikiPageId, items:[{text:"From the call"}]}).words
            } catch (e) { return String(e.message) } finally { ec.user.internalLoginUser("john.doe") }
        }
        const toolInCall = asMember()
        // the card of one whom only the call lets see the board names nobody of its space
        const page = find("moqui.resource.wiki.WikiSpaceUser", {wikiSpaceId, userId:reader}).one()
        const space = find("moqui.resource.wiki.WikiSpace", {wikiSpaceId}).one()
        const readersAs = user => { ec.user.internalLoginUser(user); const out = service(wiki + "get#WikiPageReaders", {documentId:wikiPageId}); ec.user.internalLoginUser("john.doe"); return out.readers }
        const readersBefore = readersAs("board.early.reader")
        ec.artifactExecution.disableAuthz()
        page.set("allowView", "N"); page.update(); space.set("restrictView", "Y"); space.update()
        const readersInCall = readersAs("board.early.reader")
        page.set("allowView", "Y"); page.update(); space.set("restrictView", null); space.update()
        ec.artifactExecution.enableAuthz()
        const bound = service(calls + "bind#Connection", {callSessionId, callLegId:opened.callLegId})
        service("org.moqui.call.StageServices.change#CallStage", {callSessionId, callLegId:opened.callLegId,
            generation:bound.generation, action:"take", kind:"screen"})
        const reopened = service(calls + "open#CallLink", {callLinkId})
        service("org.moqui.call.StageServices.change#CallStage", {callSessionId, callLegId:opened.callLegId,
            generation:bound.generation, action:"take", kind:"board", wikiPageId})
        const restored = grant()
        service(calls + "revoke#CallLink", {callLinkId})
        const refusedRead = image({filename:"sketch.png"}), refusedWrite = image({attachmentFile:file()}), revoked = grant()
        const replacement = service(calls + "create#CallLink", {name:"Weekly sketch", wikiPageId, chatRoomId, policy:"link"})
        const checks = token => service(calls + "check#CallLinkToken", {token}).valid
        const reissued = replacement.token !== token && checks(replacement.token) && !checks(token)
        // A clean board already shown in the call has no new revision when the host ends it.
        const history = () => find("moqui.resource.wiki.WikiPageHistory", {wikiPageId}).count()
        const revisions = history()
        service(calls + "end#Call", {callSessionId})
        return {readersBefore, readersInCall, toolInCall, toolAfter:asMember(), afterGuest, afterMember, member, rights, opened, reopened, wikiPageId, uploaded, read, before, restored, revoked,
            refusedRead, refusedWrite, reissued, rows:boardRows(), clean:history() === revisions}
    },
    then(r) {
        r.afterGuest === 0 && r.afterMember === 0 && !!r.member.callLegId
        r.rights.canView && !r.rights.canUpdate
        r.readersBefore.startsWith("every user") && r.readersInCall === "those in the call that shows it"
        r.toolInCall.startsWith("Draws 1 shape") && r.toolAfter.includes("not change it")
        r.opened.call.stage.wikiPageId === r.wikiPageId && r.rows === 1
        r.reopened.call.stage.kind === "screen" && r.reopened.call.stage.callLegId === r.opened.callLegId
        r.uploaded.filename === "sketch.png" && r.read.base64 === "cGl4ZWxz"
        r.before.canEdit && r.restored.canEdit && r.before.canView && !r.revoked.canEdit && !r.revoked.canView
        r.refusedRead.denied && r.refusedWrite.denied
        r.reissued && r.clean
    }
})

feature("a leg of a call of one's own opens no board of another call: not its grant, its image, nor an upload", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const calls = "org.moqui.call.CallServices."
        const wiki = "org.moqui.resource.WikiServices."
        const boards = "org.moqui.call.MeetingBoardServices."
        const service = (name, params) => {
            const result = grantCall(name, params)
            if (result.error) throw Error(name + ": " + result.error)
            return result
        }
        const outsider = "BOARD_OUTSIDER"
        service("create#moqui.security.UserAccount", {userId: outsider, username: "board.outsider", userFullName: "Board outsider"})
        service(calls + "register#MediaNode", {instanceId:"board-other-spec", mediaAddress:"127.0.0.1:20104"})
        // a link's meeting has no chat room, whose members alone would otherwise see its boards
        const {callLinkId} = service(calls + "create#CallLink", {name:"Closed meeting", policy:"link"})
        const theirs = service(calls + "open#CallLink", {callLinkId})
        const {wikiPageId} = service(calls + "create#MeetingBoard", {callSessionId:theirs.callSessionId, pageName:"Closed doors"})
        ec.artifactExecution.disableAuthz()
        const row = ec.entity.makeValue("moqui.call.CallBoard")
        row.setFields({callSessionId:theirs.callSessionId, wikiPageId, openedByUserId:ec.user.userId, openedDate:ec.user.nowTimestamp,
            memberCanEdit:"Y", guestCanEdit:"Y"}, true, null, null)
        row.create()
        const file = name => uploadedFile(name, "pixels", "image/png")
        const image = (keys, params) => grantCall(boards + "access#MeetingBoardImage", {wikiPageId, ...keys, ...params})
        const own = {callSessionId:theirs.callSessionId, callLegId:theirs.callLegId}
        const member = {upload: image(own, {attachmentFile:file("plan.png")}), read: image(own, {filename:"plan.png"})}

        ec.user.internalLoginUser("board.outsider")
        const {chatRoomId} = service("org.moqui.chat.ChatServices.create#Room", {roomName:"My own", roomTypeEnumId:"CrtPrivate"})
        const mine = service(calls + "start#Call", {chatRoomId})
        // the other call, with the leg the outsider has in their own
        const mixed = {callSessionId:theirs.callSessionId, callLegId:mine.callLegId}
        const asked = {
            grant: grantCall(boards + "get#MeetingBoardGrant", {wikiPageId, ...mixed, userId:outsider}),
            read: image(mixed, {filename:"plan.png"}),
            location: image(mixed, {filename:"plan.png", locationOnly:true}),
            upload: image(mixed, {attachmentFile:file("planted.png")}),
            // and the other call's own leg, which is someone else's
            theirLeg: grantCall(boards + "get#MeetingBoardGrant", {wikiPageId, ...own, userId:outsider})
        }
        ec.user.internalLoginUser("john.doe")
        const planted = image(own, {filename:"planted.png"})
        for (const callSessionId of [theirs.callSessionId, mine.callSessionId]) grantCall(calls + "end#Call", {callSessionId})
        ec.artifactExecution.enableAuthz()
        return {member, asked, planted}
    },
    then(r) {
        r.member.upload.filename === "plan.png" && r.member.read.base64 === "cGl4ZWxz"
        !r.asked.grant.canView && !r.asked.grant.canEdit
        r.asked.read.denied === true && !r.asked.read.base64
        r.asked.location.denied === true && !r.asked.location.imageLocation
        r.asked.upload.denied === true && r.planted.denied === true
        !r.asked.theirLeg.canView
    }
})
