// CalcGrid in the Dashboards app (screen/Dashboards/CalcGrid.xml; docs/tools/Database.md, CalcGrid and access profiles;
// plans/archive/IronCalc-DB.md Phase 2b): what the screen's transitions answer, over org.moqui.calc.CalcServices and,
// for a document's list, group and deletion, the report engine's definition services, each called as the viewer.
// Presentation only: a service decides every access. No entity is read here.
//
// The access profile a call is made under is the mount's (template/ReportMount.js, policy.calcProfile) when the mount
// names one, else the request's profileId, else none, which is the Tools app's own access. Naming a profile gives no
// right: the engine checks that the viewer holds it and reads only what it offers, with its entity filters.
const mountLib = ec.resource.script("component://tools/template/ReportMount.js")
// what the viewer's own grant of a report engine operation offers, as the delivery screens read it
const {offered} = ec.resource.script("component://tools/template/ReportDelivery.js")
const CALC = "org.moqui.calc.CalcServices"
const REPORT = "org.moqui.report.ReportServices"
const FILES = "org.moqui.resource.FileServices."
const TYPE = "calcgrid"

const text = value => (value === null || value === undefined ? "" : String(value).trim())
function profileId() {
    const fixed = mountLib.state().policy.calcProfile
    return fixed || text(ec.context.get("profileId")) || null
}
// A service call as the viewer: its out-parameters with errors, the call's error text or null.
function ask(name, parameters) {
    let out = {}
    let errors = null
    try {
        out = ec.service.sync().name(name).parameters(parameters).call() || {}
    } catch (error) {
        errors = String(error.message || error)
    }
    if (ec.message.hasError()) errors = ec.message.errorsString
    ec.message.clearErrors()
    return Object.assign({}, out, {errors})
}
function parse(name, fallback) {
    const value = ec.context.get(name)
    if (value === null || value === undefined || value === "") return fallback
    try {
        return JSON.parse(String(value))
    } catch (error) {
        return fallback
    }
}

// The schedules screen a saved document is scheduled from (Tools' Schedules, or the mount's: the report link schedules,
// to which ?definitionId= preselects the document), when the viewer may schedule for themselves there (list#Schedules
// and store#Schedule, as the delivery screens offer it), else null. A link and not a dialog here, so that what the
// mount's schedules area adds to its policy (Insights' recipient cap) holds (plans/archive/IronCalc-DB2.md CG1.2).
function schedulesPath(mount) {
    if (!mount.links.schedules || !(offered("list#Schedules") && offered("store#Schedule"))) return null
    // a screen the request's root does not reach is no link
    const path = String(sri.buildUrl(mount.links.schedules).path || "")
    return path && path !== "#" ? path : null
}

// How the viewer may use CalcGrid here: the profiles to choose from (none when the mount names one), the Tools app's own
// access where there is no mount, whether they author under each, whether they may save a document (the report engine's
// save#Definition as save#CalcDocument calls it, under this screen's grant: an app that denies it to its readers refuses the
// save of one who authors over their own files alone), whether and where they schedule one, and the profile in use.
function access() {
    const mount = mountLib.state()
    const schedules = schedulesPath(mount)
    return Object.assign(offers(mount), {
        canShare: mount.policy.features.share === true,
        documents: mount.policy.calcDocuments,
        canSave: mount.policy.calcDocuments && ec.artifactExecution.isPermitted(REPORT + ".save#Definition", "AT_SERVICE", "all") === true,
        canSchedule: !!schedules,
        schedulesPath: schedules
    })
}
// The part of it that no screen is needed for: the accesses, each profile with whether they author under it (canAuthor),
// the current one, whether they author under that, and the one a file opens under (fileAccess: the current one where they
// author under it, else the first they author under; null for none).
function offers(mount = mountLib.state()) {
    const found = ask(CALC + ".get#CalcProfiles", {})
    const fixed = mount.policy.calcProfile
    const profiles = Array.from(found.profiles || []).filter(profile => !fixed || profile.profileId === fixed)
    const tools = !mount.mounted && found.tools === true
    // the access the viewer chose before (the user preference the engine reads for a panel that names none), while it
    // is still offered here: a profile's id, or "" for the Tools app's own
    const kept = text(ec.user.getPreference("calc.profile"))
    const current = fixed
        ? fixed
        : kept === "tools" && tools
          ? ""
          : profiles.some(profile => profile.profileId === kept)
            ? kept
            : tools
              ? ""
              : profiles.length
                ? profiles[0].profileId
                : null
    const canAuthor = current === "" ? tools : (profiles.find(profile => profile.profileId === current) || {}).canAuthor === true
    return {
        errors: found.errors,
        userId: ec.user.userId,
        fixedProfile: fixed,
        tools,
        current,
        profiles,
        canAuthor,
        fileAccess: canAuthor ? current : tools ? "" : (profiles.find(profile => profile.canAuthor === true)?.profileId ?? null)
    }
}
// Keep the access the viewer chose (a profile, or the Tools app's own) as their current one: what a dashboard panel and
// a scheduled report over a CalcGrid document read under.
const choose = () => ask(CALC + ".set#CalcProfile", {profileId: text(ec.context.get("profileId")) || "tools"})
// The entities and views a new document may be over, by a term, and the search datasets (datasets: id and title).
const entities = () => ask(CALC + ".find#CalcEntities", {profileId: profileId(), term: text(ec.context.get("term"))})
// Where the mount keeps no documents (calcDocuments) none is listed, opened, saved, shared, deleted or put on a dashboard:
// the answer that says so, else null.
const noDocuments = () =>
    mountLib.state().policy.calcDocuments ? null : {errors: ec.l10n.localize("Spreadsheets are kept in Files here: use Save to Files")}
// The documents the viewer reads: id, title, owner, group and version, never a body.
function documents() {
    if (noDocuments()) return {errors: null, documents: []}
    const found = ask(REPORT + ".list#Definitions", {definitionType: TYPE})
    return {
        errors: found.errors,
        documents: Array.from(found.definitions || []).map(definition => ({
            definitionId: definition.id,
            title: definition.title || definition.id,
            ownerId: definition.ownerId,
            userGroupId: definition.userGroupId || null,
            version: definition.version
        }))
    }
}
// The source of a new document: an entity the viewer chose (entityName), or a search dataset's documents of a time
// range (datasetId, from: as a report query's, the last 30 days when none), read as the viewer under the dataset's own
// policy (plans/archive/IronCalc-DB2.md CG5.5).
function newSource() {
    const entityName = text(ec.context.get("entityName"))
    if (entityName) return {type: "entity", entityName, conditions: parse("conditionsJson", {})}
    const datasetId = text(ec.context.get("datasetId"))
    if (datasetId) return {type: "dataset", datasetId, query: {from: text(ec.context.get("from")) || "now-30d", thru: "now"}}
    return null
}
// Open a saved document (definitionId) or a new one over a source the viewer chose (newSource).
function open() {
    const none = text(ec.context.get("definitionId")) ? noDocuments() : null
    if (none) return none
    return ask(CALC + ".open#CalcDocument", {
        profileId: profileId(),
        definitionId: text(ec.context.get("definitionId")) || null,
        source: newSource(),
        blank: text(ec.context.get("blank")) === "true",
        title: text(ec.context.get("title")) || null
    })
}
// A saved document is open: the viewer, who may read it, is one of those at it.
function opened() {
    const definitionId = text(ec.context.get("definitionId"))
    const found = ask(REPORT + ".check#DefinitionRead", {definitionId})
    if (!found.errors && found.readable === true) ec.entity.watchRecord("moqui.report.ReportDefinition", definitionId, {focus: true})
    return {errors: found.errors}
}
// A new document from an uploaded workbook (the request's file), alone or over an entity the viewer chose: the workbook
// its sheets and formulas, the entity its data sheet (plans/archive/IronCalc-DB2.md CG4.4). The file is held to 32 MB
// before it is read; the engine checks the rest (an author only under a profile, the inflated size, the data sheet's
// names, the stored size).
const MAX_UPLOAD_BYTES = 32 * 1024 * 1024
function upload() {
    const file = ec.context.get("file")
    if (!file || typeof file.getSize !== "function") return {errors: ec.l10n.localize("Choose a workbook file")}
    if (Number(file.getSize()) > MAX_UPLOAD_BYTES) return {errors: ec.l10n.localize("A workbook to open has at most 32 MB")}
    return ask(CALC + ".open#CalcDocument", {
        profileId: profileId(),
        workbookBytes: file.getInputStream().readAllBytes(),
        workbookName: String(file.getName() || ""),
        source: newSource(),
        title: text(ec.context.get("title")) || null
    })
}
// ----- files -----
const fileFor = (source, options) => ec.resource.script("component://framework/service/org/moqui/resource/DocumentSources.js").fileFor(source, options)
// What the viewer may do at a path of a drive, or null.
function driveAccess(driveId, path) {
    const access = ask(FILES + "get#DriveAccess", {driveId, path})
    return access.errors || !access.drive ? null : access
}
// The typed keys of the file a request names (fileSource), after fileFor resolved it.
const sourceOf = (given, file) => (file.driveId ? Object.assign(JSON.parse(given), {path: file.path}) : JSON.parse(given))
// Whether a file may get a new version from here: an xlsx as it is now, on a drive that keeps versions, where the viewer may
// write the file itself (which may be shared without its folder).
function replaceable(source) {
    if (source?.kind !== "drive" || source.versionName || !/\.xlsx$/i.test(source.path)) return false
    const access = driveAccess(source.driveId, source.path)
    return access?.canWrite === true && access.drive.isVersioned === true
}
// Where a copy is saved: beside the file, where the viewer may write there, else their own files (driveId null: the drive is
// made when something is saved to it).
function placeOf(source) {
    if (source?.kind === "drive") {
        const folder = source.path.split("/").slice(0, -1).join("/")
        const access = driveAccess(source.driveId, folder)
        if (access?.canWrite)
            return {driveId: source.driveId, path: folder, label: [access.drive.driveName, ...folder.split("/")].filter(Boolean).join(" / ")}
    }
    return {driveId: null, path: "", label: ec.l10n.localize("My files")}
}
// A new document from a file the viewer has in a drive, a mail message or a page (fileSource, as DocumentSources.js names
// one), resolved as them; nothing is written. With the room, file: its name, its digest as it was read, what the sheet does
// not have of it, whether it may get a new version, and where a copy goes.
function openFile() {
    const given = text(ec.context.get("fileSource"))
    const file = fileFor(given, {maxBytes: MAX_UPLOAD_BYTES})
    if (file.reasonCode) return {errors: file.message}
    const source = sourceOf(given, file)
    const bytes = ec.resource.getLocationReference(file.location).openStream().readAllBytes()
    // no agent is given the sheet of a file that Assist may not open itself (one of a records drive, a mirror, a hidden room)
    const keptFromAgents = fileFor(given, {infoOnly: true, assistRules: true}).reasonCode === "unavailable"
    const room = ask(CALC + ".open#CalcDocument", {profileId: profileId(), workbookBytes: bytes, workbookName: file.fileName, keptFromAgents})
    if (room.errors || !room.roomId) return room
    const leftOut = Array.from(room.leftOut || [])
    return Object.assign(room, {
        file: {
            fileSource: JSON.stringify(source),
            name: file.fileName,
            digest: ec.resource.digestBytes(bytes),
            asValues: room.asValues === true,
            leftOut,
            lost: Array.from(room.lost || []),
            canReplace: room.asValues !== true && !leftOut.length && replaceable(source),
            folder: placeOf(source).label
        }
    })
}
// A name for a file written here: no path in it, nothing a location or a file system reads as more, and .xlsx.
function fileName(given) {
    const plain = text(given).replace(/[\x00-\x1f\x7f\\/#:*?"<>|]/g, "_").replace(/\.(xlsx|xlsm|xlsb|ods|csv|tsv)$/i, "")
    // a storage's names have 255 bytes, and a character up to four
    return (Array.from(plain).slice(0, 60).join("").replace(/^[.\s]+|[.\s]+$/g, "") || "Spreadsheet") + ".xlsx"
}
// Save the room as an xlsx in Files: a copy (beside the file it was opened from, or in the viewer's own files), or a new
// version of that file (mode replace), when it is still as expectedDigest says. Answers what the file is now, as openFile's
// file, or conflict with gone and currentDigest, and then nothing is written.
function saveFile() {
    const given = text(ec.context.get("fileSource"))
    const file = given ? fileFor(given, {maxBytes: Number.MAX_SAFE_INTEGER, infoOnly: true}) : null
    const source = file && !file.reasonCode ? sourceOf(given, file) : null
    const replace = text(ec.context.get("mode")) === "replace"
    const expectedDigest = text(ec.context.get("expectedDigest"))
    let place = null
    if (replace) {
        if (!expectedDigest) return {errors: ec.l10n.localize("Open the file again before you save a new version of it")}
        if (!source) return {errors: null, conflict: true, gone: true, currentDigest: null}
        if (!replaceable(source)) return {errors: ec.l10n.localize("This file takes no new version from here: save a copy")}
        place = {driveId: source.driveId, path: source.path.split("/").slice(0, -1).join("/")}
    } else place = placeOf(source)
    // refused before a script holds it when it is larger than one can (and than opens here again)
    const made = ask(CALC + ".export#CalcDocument", {profileId: profileId(), roomId: ec.context.get("roomId"), maxBytes: MAX_UPLOAD_BYTES})
    if (made.errors || !made.contentBytes) return {errors: made.errors || ec.l10n.localize("Export not found")}
    if (!place.driveId) {
        const own = ask(FILES + "ensure#PersonalDrive", {})
        if (own.errors) return {errors: own.errors}
        place.driveId = own.driveId
    }
    // A save sent again, whose answer was lost, is told as a conflict: the workbook says when it was written, so its bytes are
    // others each second. Nothing is written then, and the user may save over it.
    const saved = ask(FILES + "upload#Resource", {
        driveId: place.driveId,
        path: place.path,
        fileList: [made.contentBytes],
        relativePathList: [replace ? source.path.split("/").pop() : fileName(ec.context.get("name") || made.filename)],
        conflictPolicy: replace ? "replace" : "keepBoth",
        expectedDigest: replace ? expectedDigest : null
    })
    if (saved.errors) return {errors: saved.errors}
    if (saved.conflict) return {errors: null, conflict: true, gone: saved.gone === true, currentDigest: saved.currentDigest || null}
    const row = Array.from(saved.uploadedList || [])[0]
    if (!row || row.outcome === "failed") return {errors: ec.l10n.localize(row?.error || "The file was not saved")}
    const now = {kind: "drive", driveId: place.driveId, path: row.path}
    return {
        errors: null,
        name: row.name,
        path: row.path,
        driveId: place.driveId,
        fileSource: JSON.stringify(now),
        // of what was sent: another write since is a conflict of the next save
        digest: ec.resource.digestBytes(made.contentBytes),
        canReplace: replaceable(now),
        folder: placeOf(now).label
    }
}
const cells = () =>
    ask(CALC + ".get#CalcCells", {
        profileId: profileId(),
        roomId: ec.context.get("roomId"),
        sheet: ec.context.get("sheet"),
        row: ec.context.get("row"),
        column: ec.context.get("column"),
        width: ec.context.get("width"),
        height: ec.context.get("height"),
        since: text(ec.context.get("since")) || null,
        client: text(ec.context.get("client")) || null,
        selection: parse("selectionJson", null)
    })
// Edits to the room's workbook (opsJson: a list of edits, as edit#CalcDocument takes them): the room's new state, with an
// edit's refusal as errors beside it.
function edit() {
    const ops = parse("opsJson", null)
    if (!Array.isArray(ops)) return {errors: "opsJson is not a list of edits"}
    return ask(CALC + ".edit#CalcDocument", {profileId: profileId(), roomId: ec.context.get("roomId"), ops})
}
// What was typed into a cell, for the formula bar and a cell's editor.
function content() {
    const found = ask(CALC + ".get#CalcCellContent", {
        profileId: profileId(),
        roomId: ec.context.get("roomId"),
        sheet: ec.context.get("sheet"),
        row: ec.context.get("row"),
        column: ec.context.get("column")
    })
    return {content: found.content || "", errors: found.errors}
}
const refresh = () => ask(CALC + ".refresh#CalcDocument", {profileId: profileId(), roomId: ec.context.get("roomId")})
// The room's state again, when the notification socket tells of another's edit.
const state = () => ask(CALC + ".get#CalcState", {profileId: profileId(), roomId: ec.context.get("roomId")})
// Discard everyone's edits since the document was saved (an author's): the room again, as open answers it.
const revert = () => ask(CALC + ".revert#CalcDocument", {profileId: profileId(), roomId: ec.context.get("roomId")})
// Save the room's document; a group is named only where the mount's policy lets the viewer share. With no userGroupId sent
// it is shared as it is; with an empty one, with no one.
function save() {
    const none = noDocuments()
    if (none) return none
    const sent = ec.context.get("userGroupId"), group = text(sent)
    if (group && mountLib.state().policy.features.share !== true) return {errors: ec.l10n.localize("Sharing is not offered to you here")}
    return ask(CALC + ".save#CalcDocument", {
        profileId: profileId(),
        roomId: ec.context.get("roomId"),
        title: text(ec.context.get("title")) || null,
        userGroupId: group || null,
        makePrivate: sent !== null && sent !== undefined && !group
    })
}
const exported = () => ask(CALC + ".export#CalcDocument", {profileId: profileId(), roomId: ec.context.get("roomId")})
const close = () => ask(CALC + ".close#CalcDocument", {roomId: ec.context.get("roomId")})
// Delete a document: only a CalcGrid one, and the engine holds it to its owner.
function remove() {
    const none = noDocuments()
    if (none) return none
    const definitionId = text(ec.context.get("definitionId"))
    const found = ask(REPORT + ".get#Definition", {definitionId})
    if (found.errors) return {errors: found.errors}
    if (!found.definition || found.definition.type !== TYPE) return {errors: "Not a CalcGrid document"}
    return {errors: ask(REPORT + ".delete#Definition", {definitionId}).errors}
}
// The dashboards a range may be added to: the viewer's own, by title.
function dashboards() {
    const found = ask(REPORT + ".list#Definitions", {definitionType: "dashboard"})
    return {
        errors: found.errors,
        dashboards: Array.from(found.definitions || [])
            .filter(definition => definition.ownerId === ec.user.userId && definition.readOnly !== true)
            .map(definition => ({value: definition.id, label: definition.title || definition.id}))
    }
}
// Add a range of a saved document to a dashboard of the viewer's own as a panel over the dataset calcgrid: the report
// engine's table, bar or pie panel of the range, read by each viewer of the dashboard under their own current access,
// or under the access profile chosen (panelProfileId, one the viewer holds), which the panel's query then names. The
// engine's save holds the dashboard to its owner. With a chart (its id) in place of a range, the document's chart as a
// panel drawn as the chart is (CHART_PANELS: a bar chart's bars across), read the same way
// (plans/archive/IronCalc-DB2.md CG4.2).
const VISUALIZATIONS = ["table", "bar", "pie", "stat"]
const CHART_PANELS = {column: {visualization: "bar"}, bar: {visualization: "bar", horizontal: true}, line: {visualization: "line"},
    area: {visualization: "area"}, pie: {visualization: "pie"}}
function addPanel() {
    const none = noDocuments()
    if (none) return none
    const definitionId = text(ec.context.get("definitionId"))
    const dashboardId = text(ec.context.get("dashboardId"))
    const range = text(ec.context.get("range"))
    const chart = text(ec.context.get("chart"))
    const visualization = text(ec.context.get("visualization")) || "table"
    if (!definitionId) return {errors: ec.l10n.localize("Save the document first: a panel reads a saved document")}
    if (!dashboardId || (!range && !chart)) return {errors: ec.l10n.localize("Choose a dashboard and a range or a chart")}
    if (!chart && !VISUALIZATIONS.includes(visualization)) return {errors: ec.l10n.localize("A panel of a range is a table, a bar chart, a pie chart or a number")}
    // a profile the panel reads under is one the viewer holds; each viewer of the dashboard must hold it too
    const panelProfile = text(ec.context.get("panelProfileId"))
    if (panelProfile && !Array.from(ask(CALC + ".get#CalcProfiles", {}).profiles || []).some(profile => profile.profileId === panelProfile))
        return {errors: ec.l10n.localize("Choose an access profile you hold")}
    const document = ask(REPORT + ".get#Definition", {definitionId})
    if (document.errors || !document.definition || document.definition.type !== TYPE) return {errors: document.errors || "Not a CalcGrid document"}
    // the chart as the panel reads it, as the author: it is there, and its type and title
    const read = chart ? ask(CALC + ".get#CalcFrame", {definitionId, chart, profileId: panelProfile || null}) : null
    if (read && (read.errors || !read.frame)) return {errors: read.errors || ec.l10n.localize("The document has no such chart")}
    const found = ask(REPORT + ".get#Definition", {definitionId: dashboardId})
    if (found.errors || !found.definition || found.definition.type !== "dashboard") return {errors: found.errors || "Choose a dashboard"}
    const panels = found.definition.body?.panels || {}
    let panelId = "calc-" + definitionId.replace(/[^a-zA-Z0-9_.:-]/g, "-").slice(0, 60)
    for (let n = 2; panels[panelId]; n++) panelId = panelId.replace(/(-\d+)?$/, "-" + n)
    const source = chart ? {definitionId, chart} : {definitionId, range}
    const panel = Object.assign(
        {title: text(ec.context.get("panelTitle")) || (read && text(read.chartTitle)) || document.definition.title || "CalcGrid"},
        read ? CHART_PANELS[text(read.chartType)] || CHART_PANELS.column : {visualization},
        {queries: [{datasetId: "calcgrid", parameters: Object.assign(source, panelProfile ? {profileId: panelProfile} : {})}]}
    )
    const saved = ask(REPORT + ".change#DashboardPanels", {definitionId: dashboardId, expectedVersion: found.definition.version, changes: [{do: "add", id: panelId, panel}],
        note: chart ? "Added a CalcGrid chart" : "Added a CalcGrid range"})
    return {errors: saved.errors, dashboardId, panelId, link: mountLib.state().links.dashboard}
}
// The groups the viewer may share a document with: their own.
function shareGroups() {
    if (mountLib.state().policy.features.share !== true) return {errors: null, groups: []}
    const found = ask(REPORT + ".find#ShareGroups", {groupIds: []})
    return {
        errors: found.errors,
        groups: Array.from(found.groups || [])
            .filter(group => group.own)
            .map(group => ({value: group.userGroupId, label: group.description || group.userGroupId}))
    }
}

;({access, offers, choose, entities, documents, noDocuments, dashboards, addPanel, open, opened, upload, openFile, saveFile, cells, edit, content, refresh, revert, state, save, exported, close, remove, shareGroups, profileId})
