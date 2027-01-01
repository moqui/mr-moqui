// A linked document is read under its parent's rights, including a follow-up after a file change.
// No mutable "opened" marker or location is needed by a read.
const DRIVE = "SPEC_DOCUMENT_SOURCE"
const ROOT = "dbresource://drive/spec/" + DRIVE
const key = {kind: "drive", driveId: DRIVE, path: "quote.txt"}
const service = "org.moqui.resource.DocumentSourceServices.open#DocumentSource"
const read = source => ec.service.sync().name(service).parameters({source}).call()
const info = source => call("org.moqui.resource.DocumentServices.get#DocumentInfo", {source})
// fileFor's answers to sources (each with its options when it has some) in a screen of the user's: asked by the person, by an
// agent in its run, or in a screen an agent has open with no run, as agent-apps over SSH has
const FILE_FOR = "component://framework/test/screen/FileFor.xml"
const mount = {screenLocation: "component://webroot/screen/webroot.xml", subscreenName: "specFileFor", userGroupId: "ALL_USERS"}
const askedOf = asks => JSON.stringify(asks.map(ask => (Array.isArray(ask) ? ask : [ask])))
const personFiles = (...asks) => screenFiles(ec.screen.makeTest(), asks)
const programFiles = (...asks) => screenFiles(ec.screen.makeTest().agent(), asks)
function screenFiles(test, asks) {
    const out = test.rootScreen(FILE_FOR).render("file", {asked: askedOf(asks)}, "post")
    if (out.errorMessages.length) throw new Error(out.errorMessages.join("; "))
    return out.jsonObject.answers
}
const agentFiles = (...asks) => agentTool("/specFileFor", "file_for", {asked: askedOf(asks)}).answers
const GONE = "This file is not there, or you may not open it."
const refusedAs = (file, reasonCode = "unavailable") =>
    file.reasonCode === reasonCode && !!file.message && Object.keys(file).sort().join() === "message,reasonCode"
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
const ref = () => ec.resource.getLocationReference(ROOT + "/" + key.path)
// the parameters of the page that Assist keeps for its own screen and tells the model, as the drawer or the terminal sends it
const toldPage = (...sources) => admin(() => {
    make("moqui.agent.AgentConversation", {conversationId: DRIVE, userId: ec.user.userId, statusId: "AgcActive"})
    const conversation = () => ec.entity.find("moqui.agent.AgentConversation").condition("conversationId", DRIVE).disableAuthz()
    try {
        return sources.map(fileSource => {
            const state = JSON.stringify({path: "/qapps/specFileFor", parameters: {fresh: "Y", fileSource}})
            const out = ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml")
                .render("assist/context", {conversationId: DRIVE, clientId: "spec", contextVersion: "1", state}, "post")
            // an error left in the request would keep the turn's other services from running
            if (out.errorMessages.length) throw new Error(out.errorMessages.join("; "))
            return JSON.parse(conversation().one().screenStateJson).parameters
        })
    } finally { conversation().deleteAll() }
})
function admin(run) {
    const off = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!off) ec.artifactExecution.enableAuthz() }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        admin(() => {
            const row = ec.entity.makeValue("moqui.resource.ResourceDrive")
            row.setFields({driveId: DRIVE, driveName: "Spec prices", driveKindEnumId: "RdkShared",
                rootLocation: ROOT, ownerUserId: ec.user.userId, createdDate: ec.user.nowTimestamp}, true, null, null)
            row.create()
            ref().putText("Price")
            make("moqui.screen.SubscreensItem", {...mount, subscreenLocation: FILE_FOR, menuInclude: "N"})
            if (ec.search.isAvailable() && ec.search.indexExists({documentType: "MoquiDriveFile"}))
                call("org.moqui.resource.FileServices.index#DriveFiles", {driveId: DRIVE, pathList: [key.path], extractMissing: false})
        })
    },
    setup() { ec.user.internalLoginUser("john.doe"); ec.artifactExecution.enableAuthz() },
    cleanupSpec() {
        admin(() => {
            if (ref().exists) ref().delete()
            ec.entity.find("moqui.screen.SubscreensItem").condition(mount).deleteAll()
            ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", DRIVE).deleteAll()
        })
    }
})

feature("reads exact drive bytes, rejects path overrides and never writes recent files", {
    when() {
        const found = ec.service.sync().name("org.moqui.resource.DocumentSourceServices.find#DocumentFiles").parameter("text", "quote.txt").call()
        const hit = Array.from(found.files).find(row => row.driveId === DRIVE)
        const result = read(key)
        const denied = ["../quote.txt", ".trash/quote.txt", "quote.txt#01", "/quote.txt", "other.txt"]
            .map(path => read({...key, path}).reasonCode)
        denied.push(read({...key, location: ROOT + "/quote.txt"}).reasonCode)
        const unknown = read({kind: "location", location: ROOT + "/quote.txt"})
        const recent = admin(() => ec.entity.find("moqui.resource.ResourceRecent").condition("driveId", DRIVE).count())
        return {result, denied, unknown, recent, hit}
    },
    then({result, denied, unknown, recent, hit}) {
        hit.path == key.path && hit.location == null && hit.name == "quote.txt"
        result.fileName == "quote.txt"
        Array.from(result.contentBytes) == [80, 114, 105, 99, 101]
        result.location == null
        denied.every(reason => reason === "unavailable")
        unknown.reasonCode == "unavailable"
        recent == 0
    }
})

feature("fileFor places a file for the person who may download it, with no Assist rule but for an agent", {
    requires: ["llm"],
    when() {
        const RECORDS = DRIVE + "_REC"
        const PLAIN = DRIVE + "_PLAIN"
        const records = {kind: "drive", driveId: RECORDS, path: "deed.txt"}
        const deed = `dbresource://drive/spec/${RECORDS}/deed.txt`
        admin(() => {
            make("moqui.resource.ResourceDrive", {driveId: RECORDS, driveName: "Spec records", driveKindEnumId: "RdkRecords",
                rootLocation: "dbresource://drive/spec/" + RECORDS, ownerUserId: ec.user.userId, createdDate: ec.user.nowTimestamp})
            ec.resource.getLocationReference(deed).putText("Deed")
            // a user with no AgentUse, who has a share of the one file
            make("moqui.security.UserAccount", {userId: PLAIN, username: PLAIN, userFullName: "Spec plain"})
            call("org.moqui.resource.FileServices.share#Resource", {driveId: DRIVE, path: key.path, sharedWithUserId: PLAIN})
        })
        try {
            const [own, told, small] = personFiles(JSON.stringify(key), [key, {infoOnly: true}], [key, {maxBytes: 4}])
            const [past] = personFiles({...key, versionName: own.versionName})
            const bad = personFiles({...key, path: "../quote.txt"}, {...key, path: ".trash/quote.txt"}, {...key, path: "quote.txt#01"},
                {...key, path: "/quote.txt"}, {...key, path: "other.txt"}, {...key, path: ["quote.txt"]}, {...key, driveId: "NONE"},
                {...key, versionName: "99"}, {...key, location: ROOT + "/quote.txt"}, {...key, userId: ec.user.userId},
                {kind: "location", location: ROOT + "/quote.txt"}, {kind: "constructor"}, {kind: "statement", driveId: DRIVE, path: key.path},
                {kind: "mail", store: "email", attachmentId: "NONE"}, {kind: "wiki", wikiPageId: "NONE", attachment: "a.txt"},
                {kind: "wiki", wikiPageId: "NONE"}, "{", "[]", "null", "", null)
            const rules = personFiles([records, {assistRules: true}], [key, {assistRules: true, infoOnly: true}], [key, {assistRules: true, maxBytes: 4}])
            const pages = toldPage(JSON.stringify(key), JSON.stringify(records), "{", JSON.stringify({...key, path: "a<b.txt"}))
            const mine = {rules, pages, person: personFiles(records), assist: read(records), agent: agentFiles(records, key), program: programFiles(records, key)}
            ec.user.internalLoginUser(PLAIN)
            const plain = {person: personFiles(key, records), assist: read(key), agent: agentFiles(key), program: programFiles(key)}
            ec.user.logoutUser()
            const nobody = personFiles(key)
            ec.user.internalLoginUser("john.doe")
            return {own, past, told, small, bad, mine, plain, nobody, left: ec.message.hasError()}
        } finally {
            ec.user.internalLoginUser("john.doe")
            admin(() => {
                ec.entity.find("moqui.resource.ResourceShare").condition("driveId", DRIVE).deleteAll()
                ec.resource.getLocationReference(deed).delete()
                ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", RECORDS).deleteAll()
                ec.entity.find("moqui.security.UserAccount").condition("userId", PLAIN).deleteAll()
            })
        }
    },
    then({own, past, told, small, bad, mine, plain, nobody, left}) {
        own.location == ROOT + "/quote.txt" && own.fileName == "quote.txt" && own.contentType == "text/plain" && own.size == 5
        own.driveId == DRIVE && own.path == "quote.txt" && own.canWrite && !!own.versionName
        past.location == ROOT + "/quote.txt#" + own.versionName && past.versionName == own.versionName && past.size == 5
        told.size == 5 && !("location" in told)
        refusedAs(small, "limit") && small.message.includes("4 B")
        bad.filter(file => !refusedAs(file) || file.message !== GONE).length == 0
        // a records drive: its owner's, but no agent's
        mine.person[0].fileName == "deed.txt" && !!mine.person[0].location
        mine.assist.reasonCode == "unavailable"
        refusedAs(mine.agent[0]) && mine.agent[0].message == GONE
        mine.agent[1].location == ROOT + "/quote.txt"
        mine.program == mine.agent
        // a person's screen may ask what Assist would be told: refused, had, and only too large
        refusedAs(mine.rules[0]) && mine.rules[1].fileName == "quote.txt" && refusedAs(mine.rules[2], "limit")
        // so the page they are on names the file to Assist only when it may open it
        mine.pages[0] == {fresh: "Y", fileSource: JSON.stringify(key)}
        mine.pages[1] == {fresh: "Y"} && mine.pages[2] == {fresh: "Y"} && mine.pages[3] == {fresh: "Y"}
        // a person without AgentUse has the shared file, which their agent run and Assist have not; the records drive is not theirs
        plain.person[0].fileName == "quote.txt" && !plain.person[0].canWrite
        plain.assist.reasonCode == "unavailable" && refusedAs(plain.agent[0]) && refusedAs(plain.program[0])
        refusedAs(plain.person[1]) && plain.person[1].message == GONE
        refusedAs(nobody[0])
        !left
    }
})

feature("a server screen's openers of a file are links with it, one for a name, the current app's first", {
    when() {
        const opener = (name, url, extensions, sequence) => ({name, label: "Open in " + url, icon: null, url, extensions, dialog: false, sequence})
        const apps = [{name: "Hub", providers: {fileOpeners: [opener("page", "/qapps/Hub/Page", ["docx", "csv"], null), opener("sheet", "/qapps/Hub/Sheet", ["csv"], 5)]}},
            {name: "Insights", providers: {fileOpeners: [opener("sheet", "/qapps/Insights/Sheet?profileId=P", ["csv", "xlsx"], 5)]}}]
        let current = "Insights"
        const sri = {getScreenUrlInfo: () => ({fullPathNameList: ["apps", current, "Records"]}), getShellProviders: kind => (kind === "fileOpeners" ? {apps} : null)}
        const {openersFor} = runInContext(ec.resource.getLocationText("component://framework/service/org/moqui/resource/FileOpeners.js"), {sri})
        const files = [[key, "Rates.CSV"], [JSON.stringify(key), "plan.docx"], [key, "plan.zip"], [key, "docx"], [key, null], [null, "plan.docx"]]
        const urls = files.map(([source, name]) => openersFor(source, name).map(({url}) => url))
        current = "Hub"
        return {urls, other: openersFor(key, "rates.xlsx").map(({url}) => url)}
    },
    then({urls, other}) {
        const source = "fileSource=" + encodeURIComponent(JSON.stringify(key))
        urls == [["/qapps/Hub/Page?" + source, "/qapps/Insights/Sheet?profileId=P&" + source], ["/qapps/Hub/Page?" + source], [], [], [], []]
        // the current app's does not take it, another app's of the same name does
        other == ["/qapps/Insights/Sheet?profileId=P&" + source]
    }
})

feature("a completed transcript is available only for the same source content", {
    when() {
        const source = {kind: "transcript", fileTranscriptId: DRIVE}
        admin(() => {
            const row = ec.entity.makeValue("moqui.call.CallFileTranscript")
            row.setFields({fileTranscriptId: DRIVE, driveId: DRIVE, path: key.path, userId: ec.user.userId,
                statusId: "CrxDone", document: "00:00:00 A: Costs", sourceTag: ec.resource.getContentAddress(ROOT + "/" + key.path).tag,
                expireDate: new Date(Date.now() + 86400000)}, true, null, null)
            row.create()
        })
        try {
            const first = read(source)
            const mixed = read({...source, callRecordingId: "bad/id"})
            admin(() => ref().putText("Change"))
            return {first, mixed, stale: read(source)}
        } finally {
            admin(() => {
                ref().putText("Price")
                ec.entity.find("moqui.call.CallFileTranscript").condition("fileTranscriptId", DRIVE).deleteAll()
            })
        }
    },
    then({first, mixed, stale}) {
        first.text == "00:00:00 A: Costs"
        mixed.reasonCode == "unavailable" && mixed.text == null
        stale.reasonCode == "unavailable" && stale.text == null
    }
})

// With no media helper: no pictures of a film, and what is said is told where that is in a file. The pictures and the parts of
// an answer are tested in crates/moqui-core/src/document/film_tests.rs and crates/moqui-host/src/media/tests.rs
feature("a film is read by its words, of its own transcript or of subtitles beside it", {
    when() {
        const film = {kind: "drive", driveId: DRIVE, path: "pump.mp4"}
        const file = name => ec.resource.getLocationReference(ROOT + "/" + name)
        const ask = (op, more) => withConf("media@enabled", "false", () =>
            call("org.moqui.resource.DocumentServices." + op, {source: film, ...more}))
        const stranger = DRIVE + "_STRANGER"
        try {
            admin(() => {
                file("pump.mp4").putText("no film, and of no matter here")
                make("moqui.security.UserAccount", {userId: stranger, username: stranger, userFullName: "Spec stranger"})
                make("moqui.security.UserGroup", {userGroupId: stranger, description: "Spec strangers"})
                make("moqui.security.UserGroupPermission", {userGroupPermissionId: stranger, userGroupId: stranger, userPermissionId: "AgentUse", fromDate: 0})
                make("moqui.security.UserGroupMember", {userGroupId: stranger, userId: stranger, fromDate: 0})
            })
            const opened = read(film)
            const none = ask("read#Document", {view: "transcript"})
            admin(() => file("pump.srt").putText("1\n00:00:01,000 --> 00:00:02,500\nThe <i>pump</i> is broken & loud.\n\n" +
                "2\n00:01:00,000 --> 00:01:02,000\nIt runs again.\n"))
            const beside = ask("read#Document", {view: "transcript"})
            const part = ask("read#Document", {view: "transcript", range: {timeMs: [30000, 90000]}})
            const found = ask("search#Document", {query: "PUMP"})
            const pictures = ask("read#Document", {view: "image"})
            admin(() => make("moqui.call.CallFileTranscript", {fileTranscriptId: DRIVE, driveId: DRIVE, path: "pump.mp4",
                userId: ec.user.userId, statusId: "CrxDone", document: "# Transcript\n\n00:00:03 Speaker: Call the plumber",
                sourceTag: ec.resource.getContentAddress(ROOT + "/pump.mp4").tag, expireDate: new Date(Date.now() + 86400000)}))
            const own = ask("read#Document", {view: "transcript"})
            admin(() => file("pump.mp4").putText("another film"))
            const changed = ask("read#Document", {view: "transcript", version: own.result.version})
            ec.user.internalLoginUser(stranger)
            const other = ask("read#Document", {view: "transcript"})
            ec.user.internalLoginUser("john.doe")
            admin(() => call("org.moqui.resource.FileServices.share#Resource", {driveId: DRIVE, path: film.path, sharedWithUserId: stranger}))
            ec.user.internalLoginUser(stranger)
            const shared = [read(film).filmBytes, ask("read#Document", {view: "transcript"}).reasonCode]
            return {opened, none, beside, part, found, pictures, own, changed, other, shared}
        } finally {
            ec.user.internalLoginUser("john.doe")
            admin(() => {
                for (const name of ["pump.mp4", "pump.srt"]) if (file(name).exists) file(name).delete()
                ec.entity.find("moqui.call.CallFileTranscript").condition("fileTranscriptId", DRIVE).deleteAll()
                ec.entity.find("moqui.resource.ResourceShare").condition("driveId", DRIVE).deleteAll()
                for (const name of ["UserGroupMember", "UserGroupPermission", "UserGroup"])
                    ec.entity.find("moqui.security." + name).condition("userGroupId", stranger).deleteAll()
                ec.entity.find("moqui.security.UserAccount").condition("userId", stranger).deleteAll()
            })
        }
    },
    then({opened, none, beside, part, found, pictures, own, changed, other, shared}) {
        // no content, and how large it is
        opened.filmBytes == 30 && opened.contentBytes == null && opened.text == null && opened.location == null
        none.reasonCode == "featureOff"
        beside.result.parts.map(it => it.text) == ["0:01 The pump is broken & loud.", "1:00 It runs again."]
        beside.result.format == "video" && beside.result.parts[0].at.timeMs == [1000, 2500]
        part.result.parts.map(it => it.text) == ["1:00 It runs again."]
        found.result.parts[0].at.timeMs == [1000, 2500]
        pictures.reasonCode == "featureOff"
        own.result.parts[0].text == "0:03 Speaker: Call the plumber" && own.result.parts[0].at.timeMs[0] == 3000
        changed.reasonCode == "changed"
        other.reasonCode == "unavailable"
        // who was shared the film alone has it, and not the words that are in a file beside it or in another's transcript
        shared == [12, "featureOff"]
    }
})

feature("the status of an unfinished transcript is visible only to a recording reader", {
    when() {
        const source = {kind: "transcript", callRecordingId: DRIVE}
        const session = {kind: "transcript", callSessionId: DRIVE}
        const recording = () => ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", DRIVE)
        admin(() => {
            make("moqui.call.CallSession", {callSessionId: DRIVE, kindEnumId: "CskGroup", statusId: "CssEnded",
                startedByUserId: ec.user.userId})
            make("moqui.call.CallRecording", {callRecordingId: DRIVE, callSessionId: DRIVE, ownerUserId: ec.user.userId,
                kindEnumId: "CrkPerTrack", statusId: "CrsStopped", transcriptStatusId: "CrxRunning",
                startedDate: new Date(Date.now() - 1000), endedDate: ec.user.nowTimestamp})
        })
        try {
            const pending = info(source)
            const denied = info(session) // the recording owner is not an admitted host
            admin(() => recording().updateAll({transcriptStatusId: "CrxDone"}))
            return {pending, denied, ready: read(source)}
        } finally {
            admin(() => {
                recording().deleteAll()
                ec.entity.find("moqui.call.CallSession").condition("callSessionId", DRIVE).deleteAll()
            })
        }
    },
    then({pending, denied, ready}) {
        pending.reasonCode == "needsTranscript" && pending.result == null
        denied.reasonCode == "unavailable" && denied.result == null
        ready.fileName == "transcript.md" && !!ready.text
    }
})

feature("a room wiki follows agent exclusions even when selected outside an agent run", {
    requires: ["llm"],
    when() {
        const makePage = encrypted => admin(() => {
            const {chatRoomId} = call("org.moqui.chat.ChatServices.create#Room",
                {roomTypeEnumId: "CrtPrivate", roomName: "Room wiki selection", encrypted})
            const {wikiSpaceId} = call("org.moqui.chat.RoomBoardServices.ensure#ChatRoomSpace", {chatRoomId})
            const {wikiPageId} = call("org.moqui.resource.WikiServices.update#WikiPage",
                {wikiSpaceId, pageName: "Notes", pageText: "Room notes"})
            const page = call("org.moqui.resource.WikiServices.get#WikiPageReference", {wikiSpaceId, pagePath: "Notes"}).pageReference
            ec.resource.getLocationReference(page.location.replace(/\.[a-z]+$/, "") + "/_attachments/plan.txt").putText("Plan")
            return {kind: "wiki", wikiPageId}
        })
        const open = makePage(false)
        const control = read(open)
        const source = makePage(true)
        const plan = page => ({...page, attachment: "plan.txt"})
        const files = {agent: agentFiles(plan(open), plan(source)),
            person: personFiles(plan(source), {...source, attachment: "none.txt"}, {...source, attachment: "../plan.txt"})}
        const own = admin(() => call("org.moqui.resource.WikiServices.render#WikiPage",
            {wikiPageId: source.wikiPageId, textOnly: true}))
        return {control, own, files, selected: read(source)}
    },
    then({control, own, files, selected}) {
        // the page's file: in an agent's run only of a room it may see, for the person of both
        files.agent[0].size == 4 && files.person[0].size == 4 && files.person[0].location.endsWith("/_attachments/plan.txt")
        refusedAs(files.agent[1]) && refusedAs(files.person[1]) && refusedAs(files.person[2])
        control.text == "Room notes"
        own.pageText == "Room notes"
        selected.reasonCode == "unavailable" && selected.text == null
    }
})

feature("a saved board describes visible elements at the selected wiki revision", {
    when() {
        const wikiSpaceId = "SPDOCBRD"
        const save = text => call("org.moqui.resource.WikiServices.update#WikiPage", {
            wikiSpaceId, pageName: "Meeting", wikiType: "excalidraw",
            pageText: JSON.stringify({type: "excalidraw", version: 2, files: {}, appState: {name: "editor-only"},
                elements: [{id: "title", type: "text", text, x: 0, y: 0, width: 100, height: 40},
                    {id: "previous", type: "text", text: "erased", isDeleted: true}]})
        })
        const source = admin(() => {
            call("org.moqui.resource.WikiServices.create#WikiSpace", {wikiSpaceId, description: "Board history"})
            const {wikiPageId, versionName} = save("Original")
            save("Replacement")
            return {kind: "wiki", wikiPageId, versionName}
        })
        return {original: read(source), latest: read({kind: "wiki", wikiPageId: source.wikiPageId})}
    },
    then({original, latest}) {
        original.text.includes("Original") && !original.text.includes("Replacement")
        latest.text.includes("Replacement")
        Array.of(original, latest).every(page => page.contentType == "text/plain" && !/erased|editor-only/.test(page.text))
    }
})

feature("an MCP remote member cannot use a person's Files picker or linked document reads", {
    requires: ["llm"],
    when() {
        const mine = read(key)
        admin(() => make("moqui.agent.AgentDefinition", {agentId: DRIVE, agentName: "Documents remote member",
            surfaces: "chat", chatUserId: ec.user.userId, remoteEndpointId: DRIVE}))
        try {
            const files = call("org.moqui.resource.DocumentSourceServices.find#DocumentFiles", {text: "quote.txt"}).files
            return {mine, files, blocked: read(key)}
        } finally {
            admin(() => ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", DRIVE).deleteAll())
        }
    },
    then({mine, files, blocked}) {
        mine.fileName == "quote.txt"
        files.length == 0
        blocked.reasonCode == "unavailable" && blocked.contentBytes == null
    }
})

feature("a Git repository cannot be reopened directly once Files or a wiki manages its content", {
    requires: ["git"],
    when() {
        const source = {kind: "git", repositoryId: DRIVE, path: "quote.txt"}
        const driveId = DRIVE + "_GIT"
        const wikiSpaceId = DRIVE + "_WIKI"
        const drive = () => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId)
        const wiki = () => ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", wikiSpaceId)
        admin(() => {
            make("moqui.resource.GitRepository", {repositoryId: DRIVE, repositoryKind: "db", description: "Git document"})
            source.revision = call("org.moqui.git.GitServices.commit#GitFiles",
                {repositoryId: DRIVE, fileMap: {"quote.txt": "Prices"}, message: "New prices"}).commitId
            // A similar id must not hide this repository.
            make("moqui.resource.wiki.WikiSpace", {wikiSpaceId, rootPageLocation: "git://" + DRIVE + "_OTHER/README.md"})
        })
        try {
            const own = read(source)
            admin(() => wiki().updateAll({rootPageLocation: "git://" + DRIVE}))
            const page = read(source)
            admin(() => {
                wiki().deleteAll()
                make("moqui.resource.ResourceDrive", {driveId, driveName: "Managed file", driveKindEnumId: "RdkShared",
                    rootLocation: "git:" + DRIVE + "/prices", ownerUserId: ec.user.userId, createdDate: ec.user.nowTimestamp})
            })
            return {own, page, file: read(source)}
        } finally {
            admin(() => {
                drive().deleteAll()
                wiki().deleteAll()
                call("org.moqui.git.GitServices.delete#GitRepository", {repositoryId: DRIVE})
            })
        }
    },
    then({own, page, file}) {
        own.text == "Prices" && !!own.version
        page.reasonCode == "unavailable" && page.text == null
        file.reasonCode == "unavailable" && file.text == null
    }
})
