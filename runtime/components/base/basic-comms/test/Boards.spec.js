// Board creation must preserve an existing wiki page at the requested name, including another page type.
const boardCall = (service, parameters) => {
    const result = ec.service.sync().name(service).parameters(parameters).disableAuthz().call() || {}
    const error = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return {...result, error}
}

feature("a new personal board opens as editable and creating the same name preserves the scene", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const service = "org.moqui.comms.BoardServices."
        const title = "Planning sketch"
        const created = boardCall(service + "create#Board", {pageName: title})
        const duplicate = boardCall(service + "create#Board", {pageName: title})
        const board = boardCall(service + "get#Board", {wikiPageId: created.wikiPageId})
        return {created, duplicate, board}
    },
    then({created, duplicate, board}) {
        created.error === ""
        duplicate.error.includes("already exists")
        board.error === ""
        board.canEdit === true
        board.title === "Planning sketch"
        JSON.parse(board.scene).type === "excalidraw"
    }
})

feature("room boards follow current membership and survive room archival", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const service = "org.moqui.chat.RoomBoardServices."
        const created = boardCall("org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId:"CrtPrivate",roomName:"Sketch room"})
        const chatRoomId = created.chatRoomId
        const board = boardCall(service+"create#RoomBoard", {chatRoomId,pageName:"Room sketch"})
        if (board.error) throw Error(board.error)
        const room = ec.entity.find("moqui.chat.ChatRoom").condition({chatRoomId}).disableAuthz().one()
        const wikiSpaceId = room.wikiSpaceId
        const list = boardCall(service+"find#RoomBoards",{chatRoomId})
        const grants = ec.entity.find("moqui.resource.wiki.WikiSpaceUser").condition({wikiSpaceId}).disableAuthz().count()
        const timeline = ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId,eventTypeEnumId:"CetBoard"}).disableAuthz().count()
        const wiki="org.moqui.resource.WikiServices."
        const access=()=>boardCall(wiki+"get#WikiPageAccess",{wikiPageId:board.wikiPageId})
        // a board of the room that the user made is one they changed lately, while they may still change it
        const changed=()=>boardCall("org.moqui.comms.BoardServices.find#ChangedBoards",{}).boardList.some(b=>b.wikiPageId===board.wikiPageId && b.title==="Room sketch")
        const changedFirst=changed()
        // a room open to every user: its readers see its boards, and only its members change them
        boardCall("update#moqui.chat.ChatRoom",{chatRoomId,visibilityEnumId:"CrvUsers"})
        ec.artifactExecution.disableAuthz()
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", "BOARD_READER").count() == 0) {
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields({userId:"BOARD_READER", username:"basic.comms.board.reader", userFullName:"Board reader", disabled:"N"}, true, null, null)
            account.create()
        }
        ec.artifactExecution.enableAuthz()
        ec.user.internalLoginUser("basic.comms.board.reader")
        const reader=access()
        const readerList=boardCall(service+"find#RoomBoards",{chatRoomId})
        ec.user.internalLoginUser("john.doe")
        boardCall("update#moqui.chat.ChatRoom",{chatRoomId,visibilityEnumId:"CrvMembers",archivedDate:ec.user.nowTimestamp})
        const archived=access()
        const member=ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId,userId:ec.user.userId}).disableAuthz().one()
        boardCall("update#moqui.chat.ChatRoomMember",{chatRoomId,chatActorId:member.chatActorId,leftDate:ec.user.nowTimestamp})
        const departed=access(), changedLast=changed()
        const scope=boardCall(wiki+"get#WikiViewScope",{})
        return {list, archived, departed, scope, wikiSpaceId, grants, timeline, reader, readerList, changedFirst, changedLast}
    },
    then(r) {
        r.list.boards[0].title === "Room sketch"
        r.grants === 0 && r.timeline === 1
        r.reader.canView && !r.reader.canUpdate && r.readerList.boards.length === 1 && !r.readerList.canCreate
        r.archived.canView && !r.archived.canUpdate
        r.changedFirst && !r.changedLast
        !r.departed.canView && !r.scope.viewSpaceIdList.includes(r.wikiSpaceId)
    }
})

feature("markup saves a reply attachment beside the original image", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const chat = "org.moqui.chat.ChatServices."
        const {chatRoomId} = boardCall(chat+"create#Room",{roomTypeEnumId:"CrtPrivate",roomName:"Image markup"})
        const image = uploadedFile("map.png","original pixels","image/png")
        const original = boardCall(chat+"upload#Attachment",{chatRoomId,file:image})
        const sent = boardCall(chat+"send#Message",{chatRoomId,chatAttachmentIdList:[original.chatAttachmentId]})
        const copy = boardCall("org.moqui.comms.AnnotationServices.markup#ChatImage",{chatRoomId,chatAttachmentId:original.chatAttachmentId,
            file:uploadedFile("map-marked.png","annotated pixels","image/png")})
        const get = id => boardCall(chat+"get#Attachment",{chatAttachmentId:id})
        const first = get(original.chatAttachmentId), second = get(copy.chatAttachmentId)
        const reply = ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId,eventSeq:copy.eventSeq}).disableAuthz().one()
        return {copy,original,sent,first,second,reply}
    },
    then(r) {
        r.copy.error === "" && r.copy.chatAttachmentId !== r.original.chatAttachmentId
        r.first.fileName === "map.png" && r.second.fileName === "map-marked.png"
        r.first.location !== r.second.location
        Number(r.reply.replyToEventSeq) === Number(r.sent.eventSeq)
    }
})

feature("a snapshot stores its locked frame as an attachment and its annotations as editable shapes", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const call = "org.moqui.call.CallServices."
        boardCall(call+"register#MediaNode",{instanceId:"board-snapshot-spec",mediaAddress:"127.0.0.1:20101"})
        const {chatRoomId} = boardCall("org.moqui.chat.ChatServices.create#Room",{roomName:"Snapshot review",roomTypeEnumId:"CrtPrivate"})
        const {callSessionId} = boardCall(call+"start#Call",{chatRoomId})
        const scene = {type:"excalidraw",version:2,files:{},elements:[
            {id:"frame",type:"image",fileId:"capture",locked:true,x:0,y:0,width:10,height:10},
            {id:"stroke",type:"line",x:0,y:0,width:5,height:5,points:[[0,0],[5,5]]}]}
        const snapshot = () => boardCall("org.moqui.comms.AnnotationServices.snapshot#Board",{callSessionId,pageName:"Snapshot specimen",
            frameFile:uploadedFile("capture.png","pixels","image/png"),scene:JSON.stringify(scene)})
        const result = snapshot(), second = snapshot()
        if (result.error || second.error) throw Error(result.error || second.error)
        const read = boardCall("org.moqui.comms.BoardServices.get#Board",{wikiPageId:result.wikiPageId})
        const info = boardCall("org.moqui.resource.WikiServices.get#WikiPageInfo",{wikiPageId:result.wikiPageId})
        boardCall(call+"end#Call",{callSessionId})
        return {scene:JSON.parse(read.scene), info,second:boardCall("org.moqui.comms.BoardServices.get#Board",{wikiPageId:second.wikiPageId})}
    },
    then(r) {
        r.second.title === "Snapshot specimen (2)"
        r.scene.elements[0].locked === true && !r.scene.elements[1].locked
        r.scene.files.capture.attachmentName === "capture.png"
        r.info.attachmentList.some(file=>file.filename === "capture.png")
    }
})

feature("a saved board version takes its preview, links from markdown and leaves out files its scene dropped", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const wiki = "org.moqui.resource.WikiServices."
        const created = boardCall("org.moqui.comms.BoardServices.create#Board", {pageName:"Pruned sketch"})
        const wikiPageId = created.wikiPageId
        const info = boardCall(wiki + "get#WikiPageInfo", {wikiPageId})
        const upload = name => boardCall(wiki + "upload#WikiPageAttachment",
            {wikiPageId, attachmentFile:uploadedFile(name, "pixels", "image/png")})
        const uploads = [upload("used.png"), upload("stale.png")].map(u => u.error)
        const images = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoard.js")
        const scene = {type:"excalidraw", version:2, elements:[{id:"photo", type:"image", fileId:"f1", x:0, y:0, width:4, height:4,
            version:1, versionNonce:1, index:"a0"}], appState:{}, files:{f1:{id:"f1", attachmentName:"used.png", mimeType:"image/png"}}}
        const page = boardCall(wiki + "update#WikiPage", {wikiPageId, wikiSpaceId:info.wikiSpaceId, pagePath:info.pagePath,
            pageName:info.pageName, pageText:JSON.stringify(scene)})
        const preview = '<svg xmlns="http://www.w3.org/2000/svg"><text>Client preview</text></svg>'
        const saved = boardCall("org.moqui.comms.BoardServices.save#Board", {wikiPageId, note:"Checked", preview, scene:JSON.stringify(scene)})
        // the files themselves, as the board's services read them
        ec.artifactExecution.disableAuthz()
        const shown = boardCall(wiki + "get#WikiPageAttachment", {wikiPageId, filename:"_board.svg"}).attachmentReference.getText()
        const removed = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoard.js")
            .pruneFiles(wikiPageId, saved.versionName || page.versionName, 0)
        const after = boardCall(wiki + "get#WikiPageInfo", {wikiPageId}).attachmentList.map(file => file.filename)
        // what is uploaded and not put on the board goes again, asked by who may change it; what the board shows stays
        const [unused, seen] = [upload("unused.png").error, upload("another.png").error]
        ec.artifactExecution.enableAuthz()
        const room = withConf("board@max-images", "4", () => images.imageRoom(wikiPageId))
        ec.user.internalLoginUser("basic.comms.board.reader")
        const refused = Array.from(images.removeUnused(wikiPageId, ["unused.png"]))
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        const taken = Array.from(images.removeUnused(wikiPageId, ["unused.png", "used.png", "_board.svg", "gone.png"]))
        const left = boardCall(wiki + "get#WikiPageInfo", {wikiPageId}).attachmentList.map(file => file.filename)
        ec.artifactExecution.disableAuthz()
        // the previews saved with each version are not images: they leave the total for images
        const fresh = withConf("board@max-total-image-bytes", "20", () => upload("fresh.png").error)
        const notes = boardCall(wiki + "update#WikiPage", {wikiSpaceId:info.wikiSpaceId, pageName:"Sketch notes",
            pageText:"See [[" + info.pagePath + "]]"})
        const html = boardCall(wiki + "render#WikiPage", {wikiPageId:notes.wikiPageId}).pageHtml
        const appRoot = ec.resource.script("component://framework/service/org/moqui/ui/CommsLinks.js").appRoot()
        ec.artifactExecution.enableAuthz()
        return {drop: {unused, seen, images: room.images, more: room.bytes < 209715200 && room.imageBytes === 10485760, refused, taken, left: Array.from(left)},
            uploads, page, saved, shown, removed:Array.from(removed), after, html, appRoot, wikiPageId, fresh}
    },
    then(r) {
        JSON.stringify(r.uploads) === "[\"\",\"\"]" && r.page.error === "" && r.saved.error === ""
        r.fresh === ""
        r.drop.unused === "" && r.drop.seen === "" && r.drop.images === 1 && r.drop.more
        r.drop.refused.length === 0 && r.drop.taken.join() === "unused.png"
        ["used.png", "another.png", "_board.svg"].every(name => r.drop.left.includes(name)) && !r.drop.left.includes("unused.png")
        r.shown.includes("Client preview")
        JSON.stringify(r.removed) === '["stale.png"]'
        r.after.includes("used.png") && !r.after.includes("stale.png") && r.after.includes("_board.svg")
        r.html.includes('href="' + r.appRoot + '/Boards/Board?wikiPageId=' + r.wikiPageId)
    }
})

// "Add to a board" of the menus of files: the page reads the file with boardFile, which answers it as a board takes it and changes nothing.
feature("a file of one's own is read for a board as a picture or a text, and one of another's as one that is not there", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const {driveId} = boardCall("org.moqui.resource.FileServices.ensure#PersonalDrive", {})
        const folder = ec.entity.find("moqui.resource.ResourceDrive").condition({driveId}).disableAuthz().one().rootLocation.replace(/\/+$/, "")
        const files = {
            // two pixels, which no browser's board takes as they are
            "dot.bmp": new Uint8Array([66, 77, 62, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0,
                ...Array(24).fill(0), 0, 0, 200, 0, 200, 0, 0, 0]),
            // a picture by its name alone, and one of another type than its name says
            "page.png": "<html>", "real.png": "GIF89a" + "x".repeat(20), "flow.mmd": "\uFEFFflowchart LR; A-->B", "long.mmd": "a".repeat(50001),
            "sketch.excalidraw": '{"type":"excalidraw","elements":[]}', "notes.txt": "words"}
        const at = name => ec.resource.getLocationReference(folder + "/board files/" + name)
        ec.artifactExecution.disableAuthz()
        for (const [name, content] of Object.entries(files)) typeof content === "string" ? at(name).putText(content) : at(name).putBytes(content)
        ec.artifactExecution.enableAuthz()
        const source = name => JSON.stringify({kind: "drive", driveId, path: "board files/" + name})
        const screen = () => ec.screen.makeTest().rootScreen("component://basic-comms/screen/BasicComms.xml")
        const read = (name, more = {}) => JSON.parse(String(screen().render("Boards/Board/boardFile", {fileSource: source(name), ...more}, "get").output))
        const mine = Object.fromEntries(Object.keys(files).map(name => [name, read(name)]))
        const info = read("dot.bmp", {info: "true"}), gone = read("none.png")
        const tui = String(screen().renderMode("tui").render("Boards/Board", {fileSource: source("dot.bmp"), lastStandalone: "-2"}, null).output)
        ec.user.internalLoginUser("basic.comms.board.reader")
        // the reader has no grant of the app: what the transition calls, as them
        const others = ec.resource.script("component://basic-comms/service/org/moqui/comms/BoardFile.js").read({fileSource: source("dot.bmp")})
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const name of Object.keys(files)) at(name).delete()
        ec.artifactExecution.enableAuthz()
        ec.message.clearErrors()
        return {mine, info, gone, others, tui}
    },
    then({mine, info, gone, others, tui}) {
        mine["dot.bmp"].mimeType === "image/png" && mine["dot.bmp"].base64.startsWith("iVBORw0KGgo") && mine["dot.bmp"].width === 2 && mine["dot.bmp"].height === 1
        mine["real.png"].mimeType === "image/gif" && mine["page.png"].message === "This picture could not be read" && !mine["page.png"].base64
        mine["flow.mmd"].text === "flowchart LR; A-->B" && mine["long.mmd"].message === "This diagram is too long to add to a board"
        mine["sketch.excalidraw"].text.startsWith('{"type"') && mine["notes.txt"].message.startsWith("A board takes pictures") && !mine["notes.txt"].text
        JSON.stringify(info) === '{"name":"dot.bmp","kind":"picture"}'
        gone.message === "This file is not there, or you may not open it." && JSON.stringify(others) === JSON.stringify(gone)
        tui.includes("A file is added to a board in the browser")
    }
})

// The tools Assist has on a board (Board.xml), run as a user runs them.
feature("a board's tools draw on it, tell it in words and take a call back, under the board's own access", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const wikiPageId = boardCall("org.moqui.comms.BoardServices.create#Board", {pageName: "Tool sketch"}).wikiPageId
        const page = "/apps/BasicComms/Boards/Board?wikiPageId=" + wikiPageId
        const flow = {frame: "Returns", items: [{id: "ask", text: "Customer asks"}, {id: "ok", shape: "diamond", text: "In time?"}], links: [{from: "ask", to: "ok"}]}
        const offered = agentTools(page)
        const preview = agentTool(page, "board_draw", flow, {preview: true})
        const linked = agentTool(page, "board_draw", {items: [{text: "Help", link: "https://example.com/help"}]}, {preview: true})
        // what the card says is more than its words: nothing of an ordinary call; a text that is cut, and Mermaid's source
        const untold = (name, p) => agentTool(page, name, p, {untold: true}).join()
        const styled = {items: [{id: "a", text: "Ship", shape: "ellipse", color: "green", x: 10, y: 20, width: 120, height: 60}], links: [{from: "a", to: "a", text: "again", dashed: true}], direction: "down"}
        const more = [untold("board_draw", flow), untold("board_draw", styled), untold("board_create", {pageName: "Second sketch"}),
            untold("board_draw", {items: [{text: "Long ".repeat(20)}]}), untold("board_draw", {frame: "Flow", mermaid: {source: "flowchart LR; A-->B", shapes: [{type: "rectangle", id: "A", x: 0, y: 0, width: 100, height: 40}]}})]
        const before = agentTool(page, "board_read", {})
        const drawn = agentTool(page, "board_draw", flow, {inverse: true})
        more.push(untold("board_change", {changes: [{id: "ok", delete: true}, {id: "ask", text: "They ask", dx: 10, width: 200, color: "red"}]}), untold("board_change", {changes: [{id: "ask", text: "Long ".repeat(20)}]}))
        const changed = agentTool(page, "board_change", {changes: [{id: "ok", delete: true}, {id: "ask", text: "They ask"}]}, {inverse: true})
        const after = agentTool(page, "board_read", {frame: "Returns"})
        const back = agentTool(page, "board_change", {changes: [{id: "ok", delete: true}, {id: "ask", text: "They ask"}]}, {takeBack: changed.inverse})
        const again = agentTool(page, "board_read", {})
        const bad = [{items: [{text: "x", link: "javascript:alert(1)"}]}, {items: [{text: "x"}], links: [{from: "x", to: "gone"}]}, {mermaid: "flowchart LR; A-->B"}].map(p => {
            try { agentTool(page, "board_draw", p); return "drawn" } catch (e) { return String(e.message) }
        })
        const told = boardCall("org.moqui.resource.WikiServices.get#WikiPageReaders", {documentId: wikiPageId})
        const made = agentTool(page, "board_create", {pageName: "Second sketch"})
        ec.user.internalLoginUser("basic.comms.board.reader")
        const other = boardCall("org.moqui.resource.CollabServices.get#CollabBoard", {documentKey: "WikiPage:" + wikiPageId}).error
        const otherReaders = boardCall("org.moqui.resource.WikiServices.get#WikiPageReaders", {documentId: wikiPageId}).error
        ec.user.internalLoginUser("john.doe")
        return {more, offered, preview, linked, before, drawn, changed, after, back, again, bad, told, made, other, otherReaders}
    },
    then(r) {
        r.offered.tools.map(t => t.name).join() === "board_read,board_draw,board_change,board_create" && r.offered.size <= 4000
        r.preview === 'Draws 2 shapes: "Customer asks", "In time?" (diamond).\nDraws 1 arrow: "Customer asks" to "In time?".\nIn the new frame "Returns".'
        r.linked.startsWith('Draws 1 shape: "Help" (with a link to https://example.com/help).')
        r.more.join(" | ") === " |  |  | items | mermaid |  | changes"
        r.before === "The board is empty."
        r.drawn.value.shapes.join() === "ask,ok" && r.drawn.value.frame === "returns" && !r.drawn.value.overlaps
        r.changed.value.alsoDeleted.join() === "ask-to-ok"
        r.after.includes('ask rectangle "They ask"') && !r.after.includes("diamond")
        r.back.undone > 0 && r.again.includes('"Customer asks"') && r.again.includes("ask-to-ok arrow: ask -> ok")
        r.bad[0].includes("is no link a board may have") && r.bad[1].includes('no "gone" on the board') && r.bad[2].includes("give items and links instead")
        r.told.title === "Tool sketch" && r.told.readers.startsWith("only you") && !r.told.outsideList?.length
        r.made.screen.endsWith("/Boards/Board?wikiPageId=" + r.made.wikiPageId)
        r.other.includes("board not found") && r.otherReaders.includes("Page not found")
    }
})
