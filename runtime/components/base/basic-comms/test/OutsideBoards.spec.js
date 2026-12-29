// An account from outside (ec.user.isOutsideAccount) keeps no notes of its own, so it makes no whiteboard there, by the page Boards, the
// service, a call or an agent's tool: nothing limits how many it could make. A board it has from before is read and deleted, and
// takes nothing new. The boards of a chat room it is in go on (WikiServices.xml ensure#UserNotesSpace, get#WikiPageAccess).
// Run: ./moq test basic-comms --spec OutsideBoards
const WIKI = "org.moqui.resource.WikiServices."
const id = name => "SPEC_OBD_" + name
// a guest, whose group has EXTERNAL_USER; staff; and somebody who was staff
const [GUEST, STAFF, LEFT] = ["GUEST", "STAFF", "LEFT"].map(id), USERS = [GUEST, STAFF, LEFT]
const [GUESTS, WORKERS] = ["GUESTS", "WORKERS"].map(id), PEOPLE = {[GUESTS]: [GUEST], [WORKERS]: [STAFF, LEFT]}
const NO = "Your account cannot keep notes on this server. Ask the people who run it."

const make = (entityName, fields) => ec.entity.makeValue(entityName).setFields(fields, true, null, null).create()
const all = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz()
const spaces = userId => all("moqui.resource.wiki.WikiSpace", {wikiSpaceId: "NOTES_" + userId}).count()
const png = name => uploadedFile(name, "pixels", "image/png")

/** What the user does: run(service, parameters) with its error, "" for none, and page(transition, parameters) of the page Boards. */
function as(userId, work) {
    ec.artifactExecution.disableAuthz()
    ec.user.internalLoginUser(userId.toLowerCase())
    const run = (name, parameters = {}) => {
        const out = ec.service.sync().name(name).parameters(parameters).disableAuthz().call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString().trim() : ""
        ec.message.clearErrors()
        return {...out, error}
    }
    const page = (transition, parameters, method) => {
        const {output, errorMessages} = ec.screen.makeTest().rootScreen("component://basic-comms/screen/BasicComms.xml").render("Boards/Board/" + transition, parameters, method)
        ec.message.clearAll()
        let json = {}
        try { json = JSON.parse(output) } catch (e) { /* an error's text */ }
        return {...json, error: Array.from(errorMessages || []).join(" ").trim(), output: String(output || "")}
    }
    try { return work({run, page}) } finally { ec.message.clearAll(); ec.user.internalLoginUser("john.doe") }
}

/** Writes rows of a fixture without entity rules: Mantle, where it is installed, gives a group for people from outside to customers' accounts alone. */
const unruled = (run) => {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try { return run() } finally { if (!wasOff) ec.artifactExecution.enableEntityEca() }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of USERS) make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId, disabled: "N"})
        for (const [userGroupId, members] of Object.entries(PEOPLE)) {
            make("moqui.security.UserGroup", {userGroupId, description: userGroupId})
            for (const userId of members) {
                make("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: 0})
                make("moqui.security.UserGroupMember", {userGroupId: "BASIC_COMMS_USERS", userId, fromDate: 0})
            }
        }
        unruled(() => make("moqui.security.UserGroupPermission", {userGroupId: GUESTS, userPermissionId: "EXTERNAL_USER", fromDate: 0}))
    },
    setup() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.message.clearAll()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        all("moqui.security.UserGroupMember", {}).condition("userId", "in", USERS).deleteAll()
        for (const userGroupId of Object.keys(PEOPLE)) for (const name of ["UserGroupPermission", "UserGroup"]) all("moqui.security." + name, {userGroupId}).deleteAll()
    }
})

feature("a guest makes no board in notes of their own, is offered none, and one of staff does", {
    when() {
        const ask = userId => as(userId, ({run, page}) => {
            const {canCreate, boards} = page("notesBoards", {}, "get")
            const made = page("createBoard", {pageName: "Plan"}, "post")
            return {canCreate, boards, made: !!made.wikiPageId, error: made.error || made.output.slice(0, 200), space: run(WIKI + "ensure#UserNotesSpace").error,
                board: run(WIKI + "create#WikiBoard", {pageName: "Plan 2"}).error, stored: spaces(userId)}
        })
        // for them, by the system
        ec.service.sync().name(WIKI + "ensure#UserNotesSpace").parameters({userId: GUEST}).disableAuthz().call()
        const bySystem = ec.message.getErrorsString().trim()
        ec.message.clearErrors()
        return {guest: ask(GUEST), staff: ask(STAFF), bySystem, after: spaces(GUEST)}
    },
    then({guest, staff, bySystem, after}) {
        guest.canCreate === false && guest.boards.length == 0
        guest.made === false && guest.error.includes(NO)
        guest.space == NO && guest.board == NO && guest.stored == 0
        bySystem == "That account cannot keep notes on this server." && after == 0
        staff.canCreate === true && staff.made === true
        staff.space == "" && staff.board == "" && staff.stored == 1
    }
})

feature("a board of a chat room that a guest is in takes theirs", {
    when() {
        const {chatRoomId} = as(STAFF, ({run}) => run("org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Together", memberUserIdList: [GUEST]}))
        return as(GUEST, ({run, page}) => {
            const board = run("org.moqui.chat.RoomBoardServices.create#RoomBoard", {chatRoomId, pageName: "Ours"})
            const {canUpdate, canDelete} = run(WIKI + "get#WikiPageAccess", {wikiPageId: board.wikiPageId})
            return {board: board.error, canUpdate, canDelete, canEdit: page("board", {wikiPageId: board.wikiPageId}, "get").canEdit,
                image: run(WIKI + "upload#WikiPageAttachment", {wikiPageId: board.wikiPageId, attachmentFile: png("a.png")}).error}
        })
    },
    then({board, canUpdate, canDelete, canEdit, image}) {
        board == "" && image == ""
        canUpdate && canDelete && canEdit
    }
})

feature("a call without a room that a guest started takes no board into their notes", {
    when() {
        const callSessionId = id("CALL")
        make("moqui.call.CallSession", {callSessionId, kindEnumId: "CskGroup", statusId: "CssActive", startedByUserId: GUEST})
        for (const [userId, roleEnumId] of [[GUEST, "CprHost"], [STAFF, "CprMember"]])
            make("moqui.call.CallParticipant", {callParticipantId: id("P_" + userId), callSessionId, userId, roleEnumId, admissionStatusId: "CasAdmitted"})
        const CALLS = "org.moqui.call.CallServices."
        const ask = userId => as(userId, ({run}) => ({canCreate: run(CALLS + "find#MeetingBoards", {callSessionId}).canCreate,
            error: run(CALLS + "create#MeetingBoard", {callSessionId, pageName: "Of the call"}).error}))
        const out = {guest: ask(GUEST), staff: ask(STAFF), stored: spaces(GUEST)}
        all("moqui.call.CallParticipant", {callSessionId}).deleteAll()
        all("moqui.call.CallSession", {callSessionId}).deleteAll()
        return out
    },
    then({guest, staff, stored}) {
        guest.canCreate === false && guest.error == NO
        staff.canCreate === false && staff.error == "That account cannot keep notes on this server."
        stored == 0
    }
})

feature("the notes and boards of somebody who is from outside now are read and deleted, and take nothing new", {
    when() {
        const wikiSpaceId = "NOTES_" + LEFT
        const made = as(LEFT, ({run}) => {
            const {wikiPageId, error} = run(WIKI + "create#WikiBoard", {pageName: "Old"})
            return {wikiPageId, errors: [error, run(WIKI + "upload#WikiPageAttachment", {wikiPageId, attachmentFile: png("old.png")}).error,
                run(WIKI + "update#WikiPage", {wikiSpaceId, pageName: "Note", pageText: "milk"}).error]}
        })
        make("moqui.resource.wiki.WikiSpaceUser", {wikiSpaceId, userId: STAFF, allowView: "Y", allowUpdate: "Y"})
        make("moqui.resource.wiki.WikiSpaceUser", {wikiSpaceId, userId: GUEST, allowView: "Y", allowUpdate: "Y"})
        all("moqui.security.UserGroupMember", {userId: LEFT}).condition("userGroupId", "=", WORKERS).deleteAll()
        unruled(() => make("moqui.security.UserGroupMember", {userGroupId: GUESTS, userId: LEFT, fromDate: 0}))
        const {wikiPageId} = made
        const write = run => ({
            board: run(WIKI + "create#WikiBoard", {pageName: "New", wikiSpaceId}).error,
            image: run(WIKI + "upload#WikiPageAttachment", {wikiPageId, attachmentFile: png("new.png")}).error,
            note: run(WIKI + "update#WikiPage", {wikiSpaceId, pagePath: "Note", pageName: "Note", pageText: "more"}).error,
            page: run(WIKI + "update#WikiPage", {wikiSpaceId, pageName: "Another", pageText: "more"}).error
        })
        const left = as(LEFT, ({run, page}) => {
            const {canView, canUpdate, canDelete} = run(WIKI + "get#WikiPageAccess", {wikiPageId})
            return {may: [canView, canUpdate, canDelete], shown: page("board", {wikiPageId}, "get"), listed: page("notesBoards", {}, "get").boards.length, refused: write(run)}
        })
        const others = {guest: as(GUEST, ({run}) => write(run)), staff: as(STAFF, ({run}) => write(run))}
        const deleted = as(LEFT, ({run}) => [run(WIKI + "delete#WikiPageAttachment", {wikiPageId, filename: "old.png"}).error,
            run(WIKI + "delete#WikiPage", {wikiPageId, deleteAttachments: true}).error, all("moqui.resource.wiki.WikiPage", {wikiPageId}).count()])
        return {made, left, others, deleted}
    },
    then({made, left, others, deleted}) {
        made.errors == ["", "", ""]
        left.may == [true, false, true]
        left.shown.title == "Old" && left.shown.canEdit === false && JSON.parse(left.shown.scene).type == "excalidraw" && left.listed == 1
        const refused = {board: "You may not create a board here", image: "You may not change the files of this page", note: "You may not change this page", page: "You may not add pages to this space"}
        assert.deepEqual(left.refused, refused)
        assert.deepEqual(others, {guest: refused, staff: {board: "", image: "", note: "", page: ""}})
        deleted == ["", "", 0]
    }
})
