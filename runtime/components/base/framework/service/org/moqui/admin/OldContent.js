// org.moqui.admin.AuditServices.purge#OldContent: voicemail, mail and the files of people's drives past the days each is kept
// (docs/security/Data-Classes.md, "How long each is kept"; OWASP ASVS v5.0.0-14.2.7). AccessRecords.js has the service: whose
// days they are, the time it may take, and the order of the kinds.
//
// What a record names stays, whatever its age: an order's mail, the message a case began with, a file an invoice points to. The
// records are found by their fields, in every entity of the server whatever component defines it: one whose name ends in
// emailMessageId or voicemailId, and for a file one that ends in location and holds the file's own, or one that ends in path
// beside a driveId (a map's overlay, a favorite, a folder of records). A kind of record that keeps its reference another way (a
// link in a text) is not seen. Where the records cannot all be asked, such as an entity whose table
// cannot be read, nothing of that page goes.
const {find, toMillis: ms} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const MESSAGE = "moqui.basic.email.EmailMessage"
const VOICEMAIL = "moqui.call.Voicemail"
const DRIVE = "moqui.resource.ResourceDrive"
const MAIL = "org.moqui.mail.EmailClientServices."
const PAGE = 500

// Every stored field that may name content, [entityName, fieldName]: read once a run, since it goes through every definition.
const NAMING = /(emailMessageId|voicemailId|location)$/i
let naming = null
// Those that name a file or a folder by its path in the drive of their driveId. Not the trash; not a share, whose own dates say
// whether it counts (driveFiles); not what a person opened last, which is no record of theirs.
const NO_RECORD = ["ResourceTrash", "ResourceShare", "ResourceRecent"].map(name => "moqui.resource." + name)
let pathNaming = null
function allNaming() {
    if (naming) return naming
    naming = []
    // an overlay's tiles, whose row has the path and its overlay's the drive
    pathNaming = [["moqui.maps.MapOverlayAndTiles", "tilesPath"]]
    for (const {fullEntityName} of Array.from(ec.entity.getAllEntitiesInfo("fullEntityName", null, false, true))) {
        const names = Array.from(ec.entity.getEntityDefinition(fullEntityName).getAllFieldNames())
        for (const fieldName of names) if (NAMING.test(fieldName)) naming.push([fullEntityName, fieldName])
        if (names.includes("driveId") && !NO_RECORD.includes(fullEntityName))
            for (const fieldName of names) if (/path$/i.test(fieldName)) pathNaming.push([fullEntityName, fieldName])
    }
    return naming
}
// The paths in a drive that a record names; of one with a * for each record's id, the folder above it. It throws when an entity
// cannot be asked.
function pathsNamed(driveId) {
    allNaming()
    const paths = new Set()
    for (const [entityName, fieldName] of pathNaming)
        for (const row of find(entityName, {driveId}).selectField(fieldName).distinct(true).list()) {
            const path = String(row[fieldName] || "").replace(/^\/+|\/+$/g, "")
            // a favorite of the drive itself names no file of it
            if (path) paths.add(path.split("/*")[0])
        }
    return paths
}
// Those whose name ends as `ending` does, without the entities whose names begin with one of `own`, which are the content's own.
const fieldsNamed = (ending, own) =>
    allNaming().filter(([entityName, fieldName]) => ending.test(fieldName) && !own.some(name => entityName.startsWith(name)))
// Which of `values` a record names in one of `fields`; it throws when one cannot be asked.
function named(fields, values) {
    const held = new Set()
    for (const [entityName, fieldName] of fields) {
        const open = values.filter(value => !held.has(value))
        if (!open.length) break
        for (const row of find(entityName, {}).condition(fieldName, "in", open).selectField(fieldName).distinct(true).list())
            held.add(row[fieldName])
    }
    return held
}
// The trash and a drive's own row are no records that name a file.
const locationFields = (...own) => fieldsNamed(/location$/i, ["moqui.resource.ResourceTrash", DRIVE, ...own])

// Each of `ids` by `work` in a transaction of its own; one that fails is kept, and the others go on. How many went.
function each(ids, what, left, work) {
    let removed = 0
    for (const id of ids) {
        if (left() <= 0) break
        ec.message.pushErrors()
        try {
            const done = ec.transaction.runRequireNew(null, "Error removing " + what + " " + id, () => {
                const result = work(id)
                if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
                return result
            })
            if (done !== false) removed++
        } catch (error) {
            ec.logger.warn("Kept " + what + " " + id + ", which could not be removed: " + error.message)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
    return removed
}

// The rows of `query` (a find by age, ordered by `key`), a page at a time: those that `holds` leaves go by `work`.
function pages(query, key, what, left, holds, work) {
    let removed = 0
    let held = 0
    let after = null
    while (left() > 0) {
        const old = query()
        if (after) old.condition(key, "greater", after)
        const page = Array.from(old.orderBy(key).limit(PAGE).list())
        if (!page.length) break
        after = page[page.length - 1][key]
        const kept = holds(page)
        held += kept.size
        const byId = new Map(page.map(row => [row[key], row]))
        removed += each(page.map(row => row[key]).filter(id => !kept.has(id)), what, left, id => work(byId.get(id)))
        if (page.length < PAGE) break
    }
    if (held) ec.logger.info("Kept " + held + " of " + what + " past its days, which a record names")
    return removed
}

// Voicemail by when it came, in the inbox or in the trash, with its audio and transcript.
function voicemail(cutoff, left) {
    const ids = fieldsNamed(/voicemailId$/i, ["moqui.call."])
    const locations = locationFields(VOICEMAIL)
    return pages(
        () => find(VOICEMAIL, {}).condition("receivedDate", "less", cutoff),
        "voicemailId",
        "voicemail",
        left,
        page => {
            const kept = named(ids, page.map(row => row.voicemailId))
            const audio = named(locations, page.map(row => row.audioLocation).filter(Boolean))
            for (const row of page) if (audio.has(row.audioLocation)) kept.add(row.voicemailId)
            return kept
        },
        row =>
            ec.service.sync().name("org.moqui.call.VoicemailServices.purge#VoicemailItem").parameter("voicemailId", row.voicemailId)
                .disableAuthz().call()
    )
}

// Mail by its last date, in whatever folder, of every account and what the server sent itself; not what is still to be sent. On an
// account of an outside server it goes there too, as when a person deletes it for ever. The client lists of the accounts are told
// once, at the end.
function mail(cutoff, left) {
    const ids = fieldsNamed(/emailMessageId$/i, ["moqui.basic.email."])
    const locations = locationFields("moqui.basic.email.EmailMessage")
    const factory = ec.entity.conditionFactory
    const serverOf = new Map()
    const hasServer = accountId => {
        if (!serverOf.has(accountId))
            serverOf.set(accountId, !!find("moqui.basic.email.EmailAccount", {emailAccountId: accountId}).one()?.emailServerId)
        return serverOf.get(accountId)
    }
    const accounts = new Set()
    const DATES = ["messageDate", "receivedDate", "sentDate"]
    const removed = pages(
        () => {
            // not their bodies, which may be large
            const old = find(MESSAGE, {}).selectField("emailMessageId,emailAccountId").condition("statusId", "not-in", ["ES_DRAFT", "ES_SCHEDULED", "ES_READY"])
            // each date it has is past, and it has one
            for (const name of DATES)
                old.condition(factory.makeCondition([factory.makeCondition(name, "less", cutoff), factory.makeCondition(name, "equals", null)], "or"))
            return old.condition(factory.makeCondition(DATES.map(name => factory.makeCondition(name, "less", cutoff)), "or"))
        },
        "emailMessageId",
        "mail",
        left,
        page => {
            const pageIds = page.map(row => row.emailMessageId)
            const kept = named(ids, pageIds)
            const files = Array.from(find("moqui.basic.email.EmailMessageAttachment", {}).condition("emailMessageId", "in", pageIds).list())
            const used = named(locations, files.map(row => row.attachmentLocation).filter(Boolean))
            for (const row of files) if (used.has(row.attachmentLocation)) kept.add(row.emailMessageId)
            return kept
        },
        row => {
            const accountId = row.emailAccountId
            if (accountId && hasServer(accountId))
                ec.service.sync().name(MAIL + "push#RemoteChanges").disableAuthz()
                    .parameters({emailAccountId: accountId, changeType: "delete", emailMessageIdList: [row.emailMessageId]}).call()
            // it refuses a message that a foreign key still names
            ec.service.sync().name(MAIL + "delete#LocalMessages").parameter("emailMessageIdList", [row.emailMessageId]).disableAuthz().call()
            if (accountId) accounts.add(accountId)
        }
    )
    if (accounts.size)
        ec.service.sync().name(MAIL + "publish#AccountCounts").parameter("emailAccountIdList", Array.from(accounts)).disableAuthz().call()
    return removed
}

// The files of people's own and shared drives by their last change, into the drive's trash, from which they can be restored until
// purge#Trash takes them (resource-facade@trash-days). Not a drive on git, whose history keeps every file, nor an archived one or
// one of records. A file that is shared, itself or by a folder above it, stays.
function driveFiles(cutoff, left) {
    const fields = locationFields()
    const {walkFiles} = ec.resource.script("component://framework/service/org/moqui/resource/DrivePaths.js")
    const now = ms(ec.user.nowTimestamp)
    let removed = 0
    const drives = Array.from(
        find(DRIVE, {}).condition("driveKindEnumId", "in", ["RdkPersonal", "RdkShared"]).orderBy("driveId").list()
    ).filter(row => row.archivedDate == null && String(row.rootLocation || "").startsWith("dbresource:"))
    for (const drive of drives) {
        if (left() <= 0) break
        try {
            const root = String(drive.rootLocation).replace(/\/+$/, "")
            const shared = Array.from(find("moqui.resource.ResourceShare", {driveId: drive.driveId}).list())
                .filter(row => row.revokedDate == null && row.declinedDate == null && (ms(row.expireDate) ?? Infinity) > now)
                .map(row => String(row.path || ""))
            const isShared = path => shared.some(item => item === "" || item === path || path.startsWith(item + "/"))
            const paths = pathsNamed(drive.driveId)
            // itself, or a folder it is in
            const isNamed = path => path.split("/").some((part, index, parts) => paths.has(parts.slice(0, index + 1).join("/")))
            let waiting = []
            let held = 0
            const take = () => {
                const names = named(fields, waiting.map(path => root + "/" + path))
                const going = waiting.filter(path => !names.has(root + "/" + path))
                held += waiting.length - going.length
                waiting = []
                removed += each(going, "file of drive " + drive.driveId, left, path =>
                    ec.service.sync().name("org.moqui.resource.TrashServices.trash#Location").disableAuthz()
                        .parameters({location: root + "/" + path, requiredDriveKindEnumId: drive.driveKindEnumId}).call()
                )
            }
            const old = []
            walkFiles({
                children: path =>
                    Array.from(ec.resource.getChildChanges(path ? root + "/" + path : root) || []).filter(
                        child => path || String(child.name).toLowerCase() !== ".trash"
                    ),
                onFile(child, path) {
                    if (child.date != null && ms(child.date) < cutoff.getTime()) {
                        if (isShared(path) || isNamed(path)) held++
                        else old.push(path)
                    }
                    return left() > 0
                }
            })
            // moved only once the drive was walked, so the walk sees no folder change under it
            for (let start = 0; start < old.length && left() > 0; start += PAGE) {
                waiting = old.slice(start, start + PAGE)
                take()
            }
            if (held) ec.logger.info("Kept " + held + " files of drive " + drive.driveId + " past their days, which are shared or a record names")
        } catch (error) {
            ec.logger.error("Could not remove the old files of drive " + drive.driveId + ": " + error.message)
        }
    }
    return removed
}

;(() => {
    naming = null
    pathNaming = null
    return {
        job: "purge_OldContent_daily",
        title: "voicemail, mail and files",
        tables: [
            {parameter: "voicemailDays", entityName: VOICEMAIL, remove: voicemail},
            {parameter: "mailDays", entityName: MESSAGE, remove: mail},
            {parameter: "driveFileDays", entityName: DRIVE, remove: driveFiles}
        ]
    }
})
