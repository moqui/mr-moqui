// Internal dispatcher for DocumentSourceServices. A ref resolves on each read under the caller's current rights.
// Forward only a source's own keys. In particular never pass through includeHidden, userId, internal or location.
const MAX = Math.min(16 * 1024 * 1024, Number(ec.factory.getConfValue("resource-facade/document-reader@max-bytes")) || 16 * 1024 * 1024)
const unavailable = {reasonCode: "unavailable"}
const limit = {reasonCode: "limit"}
const resource = "org.moqui.resource."
const wiki = resource + "WikiServices."
const git = "org.moqui.git.GitServices."
const {checkedCall: call, checkedOne: sourceRow} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const id = s => typeof s === "string" && s.length > 0 && s.length <= 255 && !/[\x00-\x1f#\\/]/.test(s)
const pathOk = path => typeof path === "string" && path.length <= 2048 &&
    path.split("/").every(part => id(part) && part !== "." && part !== ".." && part.toLowerCase() !== ".trash")
const permitted = root => ec.artifactExecution.isPermittedOwn(root, "AT_XML_SCREEN", "AUTHZA_VIEW")
const comms = () => permitted("component://basic-comms/screen/BasicComms.xml") ||
    permitted("component://mr-boss/screen/Comms.xml")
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
function driveInfo({driveId, path, versionName}) {
    if (!id(driveId) || !pathOk(path) || (versionName && !id(versionName))) return null
    const access = call(resource + "FileServices.get#DriveAccess", {driveId, path})
    const drive = access.drive
    if (!drive || !(access.level >= 1) || ["RdkRecords", "RdkMirror"].includes(drive.driveKindEnumId) ||
            !["folder", "git-db", "git-local"].includes(drive.storage)) return null
    const info = call(resource + "FileServices.get#ResourceInfo", {driveId, path, versionName, opened: false}).resource
    if (!info || info.isDirectory || !info.location) return null
    if (versionName && !ec.resource.getLocationReference(info.location.split("#")[0]).getVersion(versionName)) return null
    return info
}
function drive(source) {
    const info = driveInfo(source)
    if (!info) return unavailable
    return bytesOf(ec.resource.getLocationReference(info.location), info.name, info.contentType)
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
function mail({store, attachmentId}) {
    if (!["email", "internal"].includes(store) || !id(attachmentId) || !comms()) return unavailable
    const file = call("org.moqui.comms.InboxServices.run#Operation", {
        operation: "get#MessageAttachment", parameters: {store, id: attachmentId}
    }).result
    if (!file?.fileName) return unavailable
    if (file.contentBytes) return {...named(file.fileName, file.contentType), contentBytes: file.contentBytes}
    if (!String(file.location || "").startsWith("dbresource://")) return unavailable
    return bytesOf(ec.resource.getLocationReference(file.location), file.fileName, file.contentType)
}
function page({kind, wikiPageId, versionName, attachment}) {
    if (!id(wikiPageId) || (versionName && !id(versionName))) return unavailable
    const row = sourceRow("moqui.resource.wiki.WikiPage", {wikiPageId})
    if (!row || !call(wiki + "get#WikiPageAccess", {wikiPageId}).canView) return unavailable
    const room = sourceRow("moqui.chat.ChatRoom", {wikiSpaceId: row.wikiSpaceId})
    if (room) {
        const hidden = call("org.moqui.chat.ChatServices.find#AgentHiddenRooms",
            {chatRoomIdList: [room.chatRoomId], forRead: true, forAgent: true})
        if (hidden.hiddenRoomIdList?.length !== 0) return unavailable
    }
    if (kind === "board") {
        const text = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardTools.js").read({wikiPageId})
        return {...named("board.txt", "text/plain"), text}
    }
    if (attachment) {
        // get#WikiPageAttachment resolves only the current attachment, never a historical page's file.
        if (versionName || !id(attachment) || !pathOk(attachment)) return unavailable
        const ref = call(wiki + "get#WikiPageAttachment", {wikiPageId, filename: attachment}).attachmentReference
        return bytesOf(ref, attachment)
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
        const info = driveInfo({driveId: job.driveId, path: job.path})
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
        sheet: [sheet, "documentId", "roomId"]
    }
    if (!source || !Object.prototype.hasOwnProperty.call(readers, source.kind)) return unavailable
    const [reader, ...keys] = readers[source.kind]
    if (!Object.entries(source).every(([key, value]) => (key === "kind" || keys.includes(key)) &&
            typeof value === "string" && value.length && value.length <= 2048 && !/[\x00-\x1f]/.test(value))) return unavailable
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

;({open, findFiles, mailAttachments})
