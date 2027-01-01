// A file or document named by typed keys, resolved again on each use under the caller's current rights.
// - open(source) is the dispatcher of DocumentSourceServices, for Assist: its rules (eligible, assistDrive, assistPage) are
//   beside the checks a download makes, and every one of them stays there.
// - fileFor(source) is for the screens that open or import a user's file: the checks of a download alone, and for an agent all
//   of open's rules too, as one reaches those screens with its screen tool, or a program with agent-apps over SSH.
// Forward only a source's own keys. In particular never pass through includeHidden, userId, internal or location.
const MAX = Math.min(16 * 1024 * 1024, Number(ec.factory.getConfValue("resource-facade/document-reader@max-bytes")) || 16 * 1024 * 1024)
const unavailable = {reasonCode: "unavailable"}
const limit = {reasonCode: "limit"}
const resource = "org.moqui.resource."
const wiki = resource + "WikiServices."
const git = "org.moqui.git.GitServices."
const {checkedCall: call, checkedOne: sourceRow, bytesText} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const id = s => typeof s === "string" && s.length > 0 && s.length <= 255 && !/[\x00-\x1f#\\/]/.test(s)
const pathOk = path => typeof path === "string" && path.length <= 2048 &&
    path.split("/").every(part => id(part) && part !== "." && part !== ".." && part.toLowerCase() !== ".trash")
// whether the caller may open a Comms app, whichever
const comms = () => ec.resource.script("component://framework/service/org/moqui/ui/CommsLinks.js").appRoots().length > 0
const named = (fileName, contentType) => ({fileName, contentType: contentType || ec.resource.contentTypeOf(fileName) || "application/octet-stream"})

function bytesOf(ref, fileName, contentType, asText = false, max = MAX) {
    const stream = ref?.openStream()
    if (!stream) return unavailable
    try {
        const size = Number(stream.size)
        if (stream.size == null || !Number.isSafeInteger(size) || size < 0 || size > max) return limit
        const info = named(fileName, contentType)
        if (asText) return {...info, text: stream.getText("UTF-8")}
        // A resource stream reports its source's length. Each host read is bounded to 8 MiB.
        const first = stream.read(0, Math.min(size, 8 * 1024 * 1024))
        if (first.length === size) return {...info, contentBytes: first}
        const last = stream.read(first.length, size - first.length)
        if (first.length + last.length !== size) return unavailable
        const contentBytes = new Uint8Array(size)
        contentBytes.set(first)
        contentBytes.set(last, first.length)
        return {...info, contentBytes}
    } finally {
        stream.close()
    }
}
const driveKeysOk = ({driveId, path, versionName}) => id(driveId) && pathOk(path) && (!versionName || id(versionName))
// Assist reads no records drive, no mirror or remote repository and no folder of the server.
function assistDrive({driveId, path}) {
    const {drive, level} = call(resource + "FileServices.get#DriveAccess", {driveId, path})
    return !!drive && level >= 1 && !["RdkRecords", "RdkMirror"].includes(drive.driveKindEnumId) &&
        ["folder", "git-db", "git-local"].includes(drive.storage)
}
// What a download of a drive's file asks: get#ResourceInfo, which asks get#DriveAccess (members, shares, records, trash).
function driveFile({driveId, path, versionName}, ask = call) {
    const info = ask(resource + "FileServices.get#ResourceInfo", {driveId, path, versionName, opened: false}).resource
    if (!info || info.isDirectory || !info.location) return null
    if (versionName && !ec.resource.getLocationReference(info.location.split("#")[0]).getVersion(versionName)) return null
    return info
}
const driveInfo = source => (driveKeysOk(source) && assistDrive(source) ? driveFile(source) : null)
function drive(source) {
    const info = driveInfo(source)
    if (!info) return unavailable
    if (isFilm(info)) return filmOf(info)
    return bytesOf(ec.resource.getLocationReference(info.location), info.name, info.contentType)
}

// A film: what an agent is told of it is frames of it, each with its time, and its words where there are any. None is made here:
// a transcript is the user's own Transcribe, subtitles are the film's or a file's beside it.
const isFilm = info => /^video\//.test(info.contentType || "")
// of any size, as its frames and words alone are read
function filmOf(info) {
    const {tag, size} = ec.resource.getContentAddress(info.location) || {}
    return tag ? {...named(info.name, info.contentType), filmBytes: Number(size || info.size || 0), version: tag} : unavailable
}
// A video of Media, which Mantle answers for the user's own libraries and their household's, and never through a share
function mediaInfo({mediaItemId}) {
    if (!id(mediaItemId)) return null
    const {location, fileName, contentType, subtitleLocation} = call("mantle.media.MediaVideoServices.get#VideoForAssist", {mediaItemId})
    return location ? {location, name: fileName, contentType: named(fileName, contentType).contentType, subtitleLocation} : null
}
function mediaVideo(source) {
    const info = mediaInfo(source)
    return info && isFilm(info) ? filmOf(info) : unavailable
}
const FILMS = {drive: {keys: ["driveId", "path", "versionName"], info: driveInfo}, media: {keys: ["mediaItemId"], info: mediaInfo}}
const media = (name, parameters) =>
    ec.service
        .sync()
        .name("org.moqui.media.MediaServices." + name)
        .parameters({queueWaitSeconds: 10, ...parameters})
        .disableAuthz()
        .call() || {}
const plain = text => text.replace(/<[^>]*>/g, "").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&nbsp;/g, " ")
    .replace(/&amp;/g, "&").trim()
const clockMs = clock => Math.round(clock.split(":").reduce((sum, part) => sum * 60 + Number(part), 0) * 1000)
function vttLines(vttText) {
    return String(vttText || "").split("\n\n").flatMap(cue => {
        const [times, ...text] = cue.trim().split("\n")
        const [, start, end] = /^([\d:.]+) --> ([\d:.]+)/.exec(times) || []
        return end ? [{startMs: clockMs(start), endMs: clockMs(end), text: plain(text.join(" "))}] : []
    })
}
// save#Transcript's document: each turn a line, 00:01:02 Speaker: what was said
function turnLines(document, durationMs) {
    const turns = String(document || "").split("\n").flatMap(line => {
        const [, start, text] = /^(\d+:\d\d:\d\d) (.*)$/.exec(line) || []
        return start ? [{startMs: clockMs(start), text}] : []
    })
    return turns.map((turn, i) => ({...turn, endMs: Math.max(turn.startMs + 1, turns[i + 1]?.startMs ?? (durationMs || 0))}))
}
// The file beside a film, or null for who may open the film alone
function besideInfo(source) {
    ec.message.pushErrors()
    try {
        const info = driveInfo(source)
        return ec.message.hasError() ? null : info
    } catch (e) {
        return null
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
function filmWords(source, info, streams, durationMs, isStart = false) {
    const isFile = source.kind === "drive" && !source.versionName
    const tag = ec.resource.getContentAddress(info.location)?.tag
    const of = isFile ? {driveId: source.driveId, path: info.path} : source.kind === "media" ? {mediaItemId: source.mediaItemId} : null
    const job = !of || !tag ? null : ec.entity.find("moqui.call.CallFileTranscript")
        .condition({userId: ec.user.userId, ...of, statusId: "CrxDone", sourceTag: tag})
        .condition("expireDate", "greater-than", ec.user.nowTimestamp).orderBy("-endedDate").disableAuthz().list()[0]
    if (job) return {wordsKind: "transcript", lineList: turnLines(job.document, durationMs)}
    // a file of the film's name beside it, under its own rights
    const stem = text => text.replace(/\.[^./]*$/, "") + "."
    const extension = isFile && ["srt", "vtt"].find(one => ec.resource.getLocationReference(stem(info.location) + one).exists)
    const beside = extension && besideInfo({driveId: source.driveId, path: stem(source.path) + extension})
    const read = beside ? media("read#Subtitles", {location: beside.location}) : {}
    if (read.vttText) return {wordsKind: "subtitles", lineList: vttLines(read.vttText)}
    const own = info.subtitleLocation ? media("read#Subtitles", {location: info.subtitleLocation}) : {}
    if (own.vttText) return {wordsKind: "subtitles", lineList: vttLines(own.vttText)}
    const inside = streams.filter(stream => stream.kind === "subtitle" &&
        ["subrip", "srt", "text", "webvtt", "mov_text", "ass", "ssa"].includes(stream.codec))
    const track = inside.find(stream => stream.isDefault) || inside.find(stream => !stream.isForced) || inside[0]
    if (!track) return {}
    // begun as the user sent the film (prepare#Film), or watched it: a read starts nothing
    const taken = media("prepare#Subtitles", {location: info.location, start: isStart})
    if (!taken.subtitlesLocation) return ["preparing", "busy", "notReady"].includes(taken.reasonCode) ? {wordsKind: "preparing"} : {}
    const said = media("read#Subtitles", {location: taken.subtitlesLocation, streamIndex: track.index})
    return said.vttText ? {wordsKind: "subtitles", lineList: vttLines(said.vttText)} : {}
}
const FILM_LINES = 20000
// what get#SoundPart gives at once
const SOUND_MOST_MS = 300000
// The reading of a film that open() answered filmBytes for: its rights are asked again. count: how many frames of the part from
// startMs to endMs, none for its words alone.
function film(source, {count = 0, startMs = 0, endMs = null, withWords = true, sound = null} = {}) {
    const kind = source && Object.prototype.hasOwnProperty.call(FILMS, source.kind) ? FILMS[source.kind] : null
    if (!eligible() || !kind || !keysOk(source, kind.keys)) return unavailable
    ec.message.pushErrors()
    try {
        const info = kind.info(source)
        const version = info && isFilm(info) && !ec.message.hasError() && ec.resource.getContentAddress(info.location)?.tag
        if (!version) return unavailable
        const {location} = info
        const reasons = {notAvailable: "featureOff", busy: "busy", timeout: "timeout", badInput: "malformed", unsupported: "unsupportedFormat"}
        const refused = answer => ({reasonCode: reasons[answer.reasonCode] || "unavailable"})
        const probed = media("probe#Media", {location})
        // without a media helper there are no frames, and words that are in a file of their own are told all the same
        const isBlind = probed.reasonCode === "notAvailable"
        if (probed.reasonCode && !isBlind) return refused(probed)
        const {info: {streams = [], chapters = [], tags = {}} = {}, durationMs, hasVideo, hasAudio, width, height} = probed
        const end = Math.min(endMs ?? Infinity, durationMs || Infinity)
        if (startMs >= end) return {reasonCode: "invalidRange"}
        const out = {version, durationMs, hasVideo, hasAudio, width, height, title: tags.title || null,
            chapterList: chapters.map(({startMs, endMs, title}) => ({startMs, endMs, title: title || null}))}
        if (count && hasVideo) {
            const part = Number.isFinite(end) ? {count, startMs, endMs: end} : {timesMs: [startMs]}
            const made = media("get#VideoFrames", {location, ...part})
            if (made.reasonCode) return refused(made)
            out.frameList = made.frameList
        }
        if (withWords) {
            const {wordsKind = null, lineList = []} = filmWords(source, info, streams, durationMs)
            const within = lineList.filter(line => line.text && line.endMs > startMs && line.startMs < end)
            Object.assign(out, {wordsKind, lineList: within.slice(0, FILM_LINES)})
        }
        if (isBlind && !out.wordsKind) return refused(probed)
        // for a model that hears: asked for, or where what is said is not in writing
        if (hasAudio && end - startMs <= SOUND_MOST_MS && (sound === "always" || (sound === "wordless" && !out.wordsKind))) {
            const made = media("get#SoundPart", {location, startMs, endMs: end})
            if (made.reasonCode && sound === "always") return refused(made)
            out.soundList = made.soundList
        }
        if (ec.resource.getContentAddress(location)?.tag !== version) return {reasonCode: "changed"}
        return out
    } catch (e) {
        ec.logger.warn("Could not read a film for Assist")
        return unavailable
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
// As the user sends a film to an agent, which may then only read: its probe is kept, and the subtitles inside it are taken out,
// where nothing else says what is said
function prepareFilm(source) {
    const kind = source && Object.prototype.hasOwnProperty.call(FILMS, source.kind) ? FILMS[source.kind] : null
    if (!eligible() || !kind || !keysOk(source, kind.keys)) return
    ec.message.pushErrors()
    try {
        const info = kind.info(source)
        if (!info || !isFilm(info) || ec.message.hasError()) return
        const {info: {streams = []} = {}, durationMs} = media("probe#Media", {location: info.location})
        filmWords(source, info, streams, durationMs, true)
    } catch (e) {
        ec.logger.warn("Could not prepare a film for Assist")
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
// Only attachment metadata from the mounted Inbox provider. The drawer still needs an explicit selection.
function mailAttachments(key) {
    const match = typeof key === "string" && /^(email|internal):([^\x00-\x1f]{1,199})$/.exec(key)
    if (!match || !eligible() || !comms()) return {attachments: []}
    const [, store, threadId] = match
    const result = call("org.moqui.comms.InboxServices.run#Operation", {
        operation: "get#ThreadView", parameters: {store, threadId}
    }).result
    const attachments = []
    for (const message of result?.thread?.messageList || []) {
        if (message.store !== store || message.isDraft) continue
        for (const file of message.attachmentList || []) {
            if (attachments.length === 20) return {attachments, truncated: true}
            attachments.push({store, message: message.key, date: message.date, name: String(file.name || "").slice(0, 255),
                size: file.size ?? null})
        }
    }
    return {attachments, truncated: false}
}
// What a download of a message's file asks: the Inbox itself, then its provider, which asks for the message.
function mailFile({store, attachmentId}, ask = call) {
    if (!["email", "internal"].includes(store) || !id(attachmentId) || !comms()) return null
    const file = ask("org.moqui.comms.InboxServices.run#Operation", {
        operation: "get#MessageAttachment", parameters: {store, id: attachmentId}
    }).result
    return file?.fileName ? file : null
}
function mail(source) {
    const file = mailFile(source)
    if (!file) return unavailable
    if (file.contentBytes) return {...named(file.fileName, file.contentType), contentBytes: file.contentBytes}
    if (!String(file.location || "").startsWith("dbresource://")) return unavailable
    return bytesOf(ec.resource.getLocationReference(file.location), file.fileName, file.contentType)
}
// A page the user may view, and none of a chat room that is hidden from agents.
function assistPage(wikiPageId) {
    const row = sourceRow("moqui.resource.wiki.WikiPage", {wikiPageId})
    if (!row || !call(wiki + "get#WikiPageAccess", {wikiPageId}).canView) return false
    const room = sourceRow("moqui.chat.ChatRoom", {wikiSpaceId: row.wikiSpaceId})
    if (!room) return true
    const hidden = call("org.moqui.chat.ChatServices.find#AgentHiddenRooms",
        {chatRoomIdList: [room.chatRoomId], forRead: true, forAgent: true})
    return hidden.hiddenRoomIdList?.length === 0
}
// get#WikiPageAttachment resolves only the current attachment, never a historical page's file.
const attachmentOf = ({wikiPageId, attachment}, ask = call) =>
    id(attachment) && pathOk(attachment) ? ask(wiki + "get#WikiPageAttachment", {wikiPageId, filename: attachment}).attachmentReference : null
function page({kind, wikiPageId, versionName, attachment}) {
    if (!id(wikiPageId) || (versionName && !id(versionName)) || !assistPage(wikiPageId)) return unavailable
    if (kind === "board") {
        const text = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardTools.js").read({wikiPageId})
        return {...named("board.txt", "text/plain"), text}
    }
    if (attachment) {
        if (versionName) return unavailable
        return bytesOf(attachmentOf({wikiPageId, attachment}), attachment)
    }
    const out = call(wiki + "render#WikiPage", {wikiPageId, versionName, textOnly: true})
    if (!out.exists || out.pageText == null) return unavailable
    if (out.wikiType === "excalidraw") {
        // A historical wiki version is a saved scene. Describe its visible shapes as board_read
        // does, without returning deleted elements, editor state or a newer live scene.
        const scene = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardScene.js").parseScene(out.pageText)
        const text = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardDraw.js").board(scene).describe()
        return {...named("board.txt", "text/plain"), text}
    }
    const ext = ["md", "markdown", "html"].includes(out.wikiType) ? out.wikiType : "txt"
    return {...named("page." + ext), text: out.pageText}
}
// GitProvider accepts git:repo, git://repo and extra separators, including a directory root with
// no trailing slash. A configured folder drive need not have repositoryId. Narrow by literal text
// in the database, stream just the root field, then compare the exact first path component.
function ownsRepository(entity, field, repositoryId) {
    const cf = ec.entity.conditionFactory
    const match = cf.makeCondition(cf.makeCondition(field, "begins", "git:"),
        "and", cf.makeCondition(field, "contains", repositoryId))
    const drive = entity === "moqui.resource.ResourceDrive"
    const query = ec.entity.find(entity).selectField(field)
    if (drive) query.selectField("repositoryId").condition(cf.makeCondition(
        cf.makeCondition("repositoryId", "equals", repositoryId), "or", match))
    else query.condition(match)
    const roots = query.iterator()
    try {
        for (const row of roots) {
            if (drive && row.repositoryId === repositoryId) return true
            if (row[field]?.slice(4).split("/").find(Boolean) === repositoryId) return true
        }
        return false
    } finally {
        roots.close()
    }
}
function repository({repositoryId, revision, path}) {
    if (!id(repositoryId) || !pathOk(path) || (revision && (typeof revision !== "string" || revision.length > 255))) return unavailable
    if (!call(git + "get#GitRepositoryAccess", {repositoryId}).canView) return unavailable
    // Repositories used for drives or wikis also have a second, narrower path access rule. Use their own adapter.
    const repo = sourceRow("moqui.resource.GitRepository", {repositoryId})
    if (!repo || repo.repositoryKind === "remote" ||
        ownsRepository("moqui.resource.ResourceDrive", "rootLocation", repositoryId) ||
        ownsRepository("moqui.resource.wiki.WikiSpace", "rootPageLocation", repositoryId)) return unavailable
    const tree = call(git + "get#GitTree", {repositoryId, revision, path, withLastCommit: false})
    if (!tree.isFile || !tree.commitId) return unavailable
    const blob = call(git + "get#GitBlob", {repositoryId, revision: tree.commitId, path})
    if (blob.tooLarge || blob.size > MAX) return limit
    if (blob.text == null && blob.bytes == null) return unavailable
    return {...named(path.split("/").pop()), text: blob.text, contentBytes: blob.bytes, version: tree.commitId}
}
function transcript({callSessionId, callRecordingId, fileTranscriptId}) {
    const selected = [callSessionId, callRecordingId, fileTranscriptId].filter(value => value != null)
    if (selected.length !== 1 || !id(selected[0])) return unavailable
    if (fileTranscriptId) {
        const job = sourceRow("moqui.call.CallFileTranscript", {fileTranscriptId})
        if (!job || job.userId !== ec.user.userId || job.statusId !== "CrxDone" || !job.sourceTag ||
                !(ec.user.timestampMillis(job.expireDate) > ec.user.timestampMillis(ec.user.nowTimestamp))) return unavailable
        const info = job.mediaItemId ? mediaInfo(job) : driveInfo({driveId: job.driveId, path: job.path})
        if (!info || ec.resource.getContentAddress(info.location)?.tag !== job.sourceTag) return unavailable
        return {...named("transcript.md"), text: job.document}
    }
    if (!comms()) return unavailable
    const result = call("org.moqui.call.CallTranscriptServices.get#TranscriptDocument",
        {callSessionId, callRecordingId, summary: false, requireCompleted: true})
    if (["notTranscribed", "notKept"].includes(result.reasonCode)) return {reasonCode: "needsTranscript"}
    return result.document ? {...named("transcript.md"), text: result.document} : unavailable
}
function sheet({documentId, roomId}) {
    if ((documentId != null) === (roomId != null) || !id(roomId ?? documentId)) return unavailable
    const selected = ec.resource.script("component://tools/template/CalcTools.js").read({documentId, roomId})
    // A sheet_read without a range is a preview. Keep the sequence but omit the server-local room id.
    delete selected.roomId
    return {...named("sheet-preview.json", "application/json"), text: JSON.stringify(selected, null, 2)}
}
function record({providerId, recordId, recordContentId}) {
    if (providerId !== "invoice" || !id(recordId) || !id(recordContentId)) return unavailable
    const out = call("mantle.account.InvoiceServices.get#InvoiceDocumentFile", {invoiceId: recordId, invoiceContentId: recordContentId})
    return out.contentBytes ? {...named(out.fileName, out.contentType), contentBytes: out.contentBytes} : unavailable
}
function statement(source) {
    const {paymentMethodId, formatEnumId} = source
    if (!id(paymentMethodId) || !["SifOfx", "SifBai2", "NachaReturn"].includes(formatEnumId)) return unavailable
    const info = driveInfo(source)
    if (!info) return unavailable
    const version = ec.resource.getContentAddress(info.location)?.tag
    if (!version) return unavailable
    const file = bytesOf(ec.resource.getLocationReference(info.location), info.name, info.contentType, true, Math.min(MAX, 10485760))
    if (file.reasonCode) return file
    if (ec.resource.getContentAddress(info.location)?.tag !== version) return unavailable
    const result = call("mantle.account.ReconciliationServices.read#StatementDocument", {paymentMethodId, formatEnumId, statementText: file.text})
    return result.text ? {...named("statement.tsv", "text/tab-separated-values"), text: result.text, version} : unavailable
}

function eligible() {
    if (!ec.user.userId || !ec.user.hasPermission("AgentUse") || ec.user.hasPermission("EXTERNAL_USER")
            || ec.user.hasPermission("GUARDED_ACCOUNT")) return false
    // A remote chat member can have AgentUse through AGENT_MCP_USERS. Its reads stay in the
    // existing MCP and chat adapters, even when its remote endpoint is no longer active.
    if (!ec.factory.hasFeature("llm")) return true
    ec.message.pushErrors()
    try {
        return call("org.moqui.agent.RemoteAgentServices.get#TurnRooms").remoteMember === false
    } catch (e) {
        ec.logger.warn("Could not check remote membership for Assist documents")
        return false
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
function findFiles(text) {
    if (!eligible()) return []
    const files = []
    // The lexical index splits the extension from the name. Search by stem first and check the
    // full filename here, including when the source walked the folders instead of using its index.
    const needle = String(text || "").trim().slice(0, 255)
    if (!needle) return []
    const stem = needle.replace(/\.[a-z0-9]{1,12}$/i, "") || needle
    const matches = call(resource + "FileServices.find#Resources", {text: stem, limit: 50, skipPersonalCreation: true})
    for (const row of matches.resultList || []) {
        if (row.isDirectory || !String(row.name).toLowerCase().includes(needle.toLowerCase())) continue
        const {driveId, path, name, driveName} = row
        ec.message.pushErrors()
        try {
            if (driveInfo({driveId, path}) && !ec.message.hasError()) files.push({driveId, path, name, driveName})
        } catch (e) {
            ec.logger.warn("A drive search result is no longer available for Assist")
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
        if (files.length === 20) break
    }
    return files
}
// Whether a source has its kind and only that kind's own keys, each a text.
const keysOk = (source, keys) => Object.entries(source).every(([key, value]) => (key === "kind" || keys.includes(key)) &&
    typeof value === "string" && value.length && value.length <= 2048 && !/[\x00-\x1f]/.test(value))
function open(source) {
    if (!eligible()) return unavailable
    const readers = {
        drive: [drive, "driveId", "path", "versionName"],
        mail: [mail, "store", "attachmentId"],
        wiki: [page, "wikiPageId", "versionName", "attachment"],
        board: [page, "wikiPageId"],
        git: [repository, "repositoryId", "path", "revision"],
        record: [record, "providerId", "recordId", "recordContentId"],
        statement: [statement, "driveId", "path", "formatEnumId", "paymentMethodId"],
        transcript: [transcript, "callSessionId", "callRecordingId", "fileTranscriptId"],
        sheet: [sheet, "documentId", "roomId"],
        media: [mediaVideo, "mediaItemId"]
    }
    if (!source || !Object.prototype.hasOwnProperty.call(readers, source.kind)) return unavailable
    const [reader, ...keys] = readers[source.kind]
    if (!keysOk(source, keys)) return unavailable
    ec.message.pushErrors()
    try {
        const file = reader(source)
        if (ec.message.hasError()) return unavailable
        if (file.contentBytes?.length > MAX || file.text?.length > MAX) return limit
        return file
    } catch (e) {
        ec.logger.warn("Could not open a " + source.kind + " document for Assist")
        return unavailable
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

// A read for fileFor: in a transaction of its own, so that a refusal does not make the caller's one roll back.
const askApart = (name, parameters) =>
    ec.service.sync().name(name).parameters(parameters).requireNewTransaction(true).call() || {}
// The size of what is there, as openStream tells it; null for what is not a file, or cannot tell.
function sizeOf(location) {
    const stream = ec.resource.getLocationReference(location).openStream()
    if (!stream) return null
    try { return stream.size == null ? null : Number(stream.size) } finally { stream.close() }
}
// The kinds a person opens a file from. Each answers {file: {fileName, contentType, ...}, location} or {file, bytes}, or null.
const fileKinds = {
    drive: {
        keys: ["driveId", "path", "versionName"],
        find(source, agent) {
            if (!driveKeysOk(source) || (agent && !assistDrive(source))) return null
            const info = driveFile(source, askApart)
            return info && {location: info.location, file: {...named(info.name, info.contentType),
                versionName: source.versionName || info.versionName || null, driveId: source.driveId, path: info.path,
                canWrite: !!info.canWrite}}
        }
    },
    mail: {
        keys: ["store", "attachmentId"],
        find(source, agent) {
            const found = mailFile(source, askApart)
            // a name, never a path: the sender chose it
            const fileName = String(found?.fileName || "").split(/[\\/]/).pop().replace(/[\x00-\x1f]/g, "").trim()
            if (!fileName) return null
            const file = {...named(fileName, found.contentType), versionName: null}
            if (found.contentBytes) return {file, bytes: found.contentBytes}
            const location = String(found.location || "")
            if (!location || (agent && !location.startsWith("dbresource://"))) return null
            return {file, location}
        }
    },
    wiki: {
        keys: ["wikiPageId", "attachment"],
        find(source, agent) {
            if (!id(source.wikiPageId) || !(agent ? assistPage(source.wikiPageId) :
                askApart(wiki + "get#WikiPageAccess", {wikiPageId: source.wikiPageId}).canView)) return null
            const ref = attachmentOf(source, askApart)
            return ref?.exists && ref.file ? {location: ref.location, file: {...named(source.attachment), versionName: null}} : null
        }
    }
}
// The bytes of a message that keeps them itself, as a file only this answer names. clean#DriveTempFiles removes it a day later.
function keepBytes(fileName, bytes) {
    const name = fileName.replace(/[^A-Za-z0-9._-]/g, "_").slice(-100).replace(/^\.+/, "") || "file"
    const ref = ec.resource.getLocationReference(`runtime://tmp/drive-source/${ec.user.randomString(16)}/${name}`)
    ref.putBytes(bytes)
    return ref.location
}
// Where the file of a source (a map, or a screen's fileSource parameter as it came) is, for server script alone: never send
// the location to a client. A file that is not there and one the user may not have give the same answer. The caller has
// authorization on, and what it does with the file is its own to check. Call it in the screen's own request, never in async work
// or a job, which does not know that agent-apps asked.
// With assistRules a person is asked as an agent is, to learn whether Assist may have the file they open: a reasonCode of
// "unavailable" says that it may not, and one of "limit" only that the file is too large for the document reader.
function fileFor(source, {maxBytes = MAX, infoOnly = false, assistRules = false} = {}) {
    const refused = {...unavailable, message: ec.l10n.localize("This file is not there, or you may not open it.")}
    if (typeof source === "string") {
        try { source = source.length <= 8192 ? JSON.parse(source) : null } catch (e) { return refused }
    }
    // with no user the access services answer as for the system's own work
    if (!ec.user.userId || !source || typeof source !== "object" || !Object.prototype.hasOwnProperty.call(fileKinds, source.kind) ||
            !keysOk(source, fileKinds[source.kind].keys)) return refused
    ec.message.pushErrors()
    try {
        // an agent's run or a session narrowed for one that is not named, and a screen an agent has open: agent-apps has no run
        const agent = assistRules || !!ec.user.agentAtWork || ec.screen.isAgentRender() || (ec.factory.hasFeature("llm") && ec.llm.inAgentRun())
        if (agent && !eligible()) return refused
        const found = fileKinds[source.kind].find(source, agent)
        if (!found || ec.message.hasError()) return refused
        const size = found.bytes ? found.bytes.length : sizeOf(found.location)
        if (size == null) return refused
        const most = agent ? Math.min(maxBytes, MAX) : maxBytes
        if (!Number.isSafeInteger(size) || size < 0 || size > most)
            return {...limit, message: ec.resource.expand("This file is too large to open here. The most is ${most}.", null, {most: bytesText(most)})}
        const file = {...found.file, size}
        return infoOnly ? file : {...file, location: found.bytes ? keepBytes(file.fileName, found.bytes) : found.location}
    } catch (e) {
        ec.logger.warn("Could not open a file of the kind " + source.kind)
        return refused
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

;({open, film, prepareFilm, fileFor, findFiles, mailAttachments})
