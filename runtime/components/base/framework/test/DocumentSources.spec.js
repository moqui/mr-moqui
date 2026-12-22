// A linked document is read under its parent's rights, including a follow-up after a file change.
// No mutable "opened" marker or location is needed by a read.
const DRIVE = "SPEC_DOCUMENT_SOURCE"
const ROOT = "dbresource://drive/spec/" + DRIVE
const key = {kind: "drive", driveId: DRIVE, path: "quote.txt"}
const service = "org.moqui.resource.DocumentSourceServices.open#DocumentSource"
const read = source => ec.service.sync().name(service).parameters({source}).call()
const info = source => call("org.moqui.resource.DocumentServices.get#DocumentInfo", {source})
const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
const ref = () => ec.resource.getLocationReference(ROOT + "/" + key.path)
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
            if (ec.search.isAvailable() && ec.search.indexExists({documentType: "MoquiDriveFile"}))
                call("org.moqui.resource.FileServices.index#DriveFiles", {driveId: DRIVE, pathList: [key.path], extractMissing: false})
        })
    },
    setup() { ec.user.internalLoginUser("john.doe"); ec.artifactExecution.enableAuthz() },
    cleanupSpec() {
        admin(() => {
            if (ref().exists) ref().delete()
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
            return {kind: "wiki", wikiPageId}
        })
        const control = read(makePage(false))
        const source = makePage(true)
        const own = admin(() => call("org.moqui.resource.WikiServices.render#WikiPage",
            {wikiPageId: source.wikiPageId, textOnly: true}))
        return {control, own, selected: read(source)}
    },
    then({control, own, selected}) {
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
