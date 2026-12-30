// Calc mode of the data grid (screen/Tools/Data/Grid.xml, plans/archive/IronCalc-DB.md Phase 2), over
// org.moqui.calc.CalcServices: an entity's rows as the data sheet of a workbook in a room of the user's, read a
// rectangle at a time; the document saved as a report definition with no row of the data in it, opened again and
// deleted; another user finds no such room. And CalcGrid in the Dashboards app (screen/Dashboards/CalcGrid.xml,
// template/CalcGrid.js, Phase 2b): how the viewer may use it, a new document over an entity, and a profile the viewer
// does not hold. The access profiles' own rules (the entities offered, the rows of the viewer's organizations) are held
// where a profile is, by mr-mantle's CalcGridSales spec. The engine's work (the fill, the stored form, the rooms) is
// tested in crates/moqui-calc. Run: ./moq test tools --spec CalcGrid
const tools = () => ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml")
const call = (transition, parameters, method) => {
    const result = tools().render("Data/Grid/" + transition, parameters, method || null)
    const text = String(result.output || "")
    let json = null
    try { json = JSON.parse(text) } catch (e) { json = null }
    return {status: result.status, text, json: json || {}}
}
const source = {type: "entity", entityName: "moqui.basic.Enumeration", conditions: {enumTypeId: "ArtifactType"}}
const dashboardsCall = (transition, parameters, method) => {
    const result = ec.screen.makeTest().rootScreen("component://tools/screen/Dashboards.xml").render("CalcGrid/" + transition, parameters, method || null)
    let json = {}
    try { json = JSON.parse(String(result.output || "")) } catch (e) { json = {} }
    return {status: result.status, json}
}

const OUTSIDER = "spec.calcgrid.outsider"
const OUTSIDER_ID = "SPEC_CALCGRID_OUTSIDER"
// a second Tools user, and a group of john.doe's and theirs that a document is shared with
const PEER = "spec.calcgrid.peer"
const PEER_ID = "SPEC_CALCGRID_PEER"
const SHARE_GROUP = "SPEC_CALCGRID_SHARE"
const REPORT = "org.moqui.report.ReportServices."
// an access profile john.doe and the peer hold through the share group, offering Enumeration with no filter
// (crates/moqui-calc/src/profile.rs); made in setupSpec, since an authorization row is seen once its transaction commits
const PROFILE = "specgrid"
const PROFILE_GROUP = "SPEC_CALCGRID_PROFILE"
// a group that reads under that profile, and authors under another that offers nothing; the outsider is of it, and
// john.doe, who shares a document with it
const READERS = "SPEC_CALCGRID_READERS"
const FILES = "specfiles"
const FILES_GROUP = "SPEC_CALCGRID_FILES"

spec({
    setupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        const row = ec.entity.makeValue("moqui.security.UserAccount")
        row.setFields({userId: OUTSIDER_ID, username: OUTSIDER, userFullName: "Spec CalcGrid Outsider"}, true, null, null)
        row.create()
        ec.entity.makeValue("moqui.security.UserAccount").setAll({userId: PEER_ID, username: PEER, userFullName: "Spec CalcGrid Peer"}).create()
        ec.entity.makeValue("moqui.security.UserGroup").setAll({userGroupId: SHARE_GROUP, description: "Spec CalcGrid share"}).create()
        ec.entity.makeValue("moqui.security.UserGroup").setAll({userGroupId: READERS, description: "Spec CalcGrid readers"}).create()
        for (const [userGroupId, userId] of [["ADMIN", PEER_ID], [SHARE_GROUP, PEER_ID], [SHARE_GROUP, "EX_JOHN_DOE"], [READERS, "EX_JOHN_DOE"], [READERS, OUTSIDER_ID]])
            ec.entity.makeValue("moqui.security.UserGroupMember").setAll({userGroupId, userId, fromDate: ec.user.nowTimestamp}).create()
        ec.entity.makeValue("moqui.security.ArtifactGroup").setAll({artifactGroupId: PROFILE_GROUP, description: "Spec CalcGrid profile"}).create()
        for (const [artifactName, inheritAuthz] of [["org.moqui.calc.profile." + PROFILE, "Y"], ["org.moqui.calc.entity.moqui.basic.Enumeration", "N"]])
            ec.entity.makeValue("moqui.security.ArtifactGroupMember").setAll({artifactGroupId: PROFILE_GROUP, artifactName, nameIsPattern: "N",
                artifactTypeEnumId: "AT_SERVICE", inheritAuthz}).create()
        ec.entity.makeValue("moqui.security.ArtifactGroup").setAll({artifactGroupId: FILES_GROUP, description: "Spec CalcGrid files"}).create()
        ec.entity.makeValue("moqui.security.ArtifactGroupMember").setAll({artifactGroupId: FILES_GROUP, artifactName: "org.moqui.calc.profile." + FILES,
            nameIsPattern: "N", artifactTypeEnumId: "AT_SERVICE", inheritAuthz: "Y"}).create()
        for (const [artifactAuthzId, userGroupId, artifactGroupId, authzActionEnumId] of [[PROFILE_GROUP, SHARE_GROUP, PROFILE_GROUP, "AUTHZA_VIEW"],
            [READERS, READERS, PROFILE_GROUP, "AUTHZA_VIEW"], [FILES_GROUP, READERS, FILES_GROUP, "AUTHZA_ALL"], [READERS + "_APP", READERS, "CALC_GRID", "AUTHZA_ALL"]])
            ec.entity.makeValue("moqui.security.ArtifactAuthz").setAll({artifactAuthzId, userGroupId, artifactGroupId, authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId}).create()
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        // a document a failed feature left shared with the group goes first
        // each on its own: one already gone adds an error, which would stop the next delete
        const left = ["spec-calcgrid-revoke", "spec-calcgrid-revoke-board", "spec-calcgrid-params-board", "spec-calcgrid-ds", "spec-calcgrid-params",
            "spec-calcgrid-charts-board", "spec-calcgrid-charts", "spec-calcgrid-upload", "spec-calcgrid-alone", "spec-calcgrid-planted", "spec-calcgrid-many"]
        left.push("spec-calcgrid-shared")
        for (let at = 0; at < 9; at++) left.push("spec-calcgrid-ds-" + at)
        for (const definitionId of left) {
            ec.service.sync().name("org.moqui.report.ReportServices.delete#Definition").parameters({definitionId}).disableAuthz().call()
            ec.message.clearErrors()
        }
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.ArtifactAuthz").condition("artifactAuthzId", "in", [PROFILE_GROUP, READERS, READERS + "_APP", FILES_GROUP]).deleteAll()
        for (const artifactGroupId of [PROFILE_GROUP, FILES_GROUP]) {
            ec.entity.find("moqui.security.ArtifactGroupMember").condition("artifactGroupId", artifactGroupId).deleteAll()
            ec.entity.find("moqui.security.ArtifactGroup").condition("artifactGroupId", artifactGroupId).deleteAll()
        }
        ec.entity.find("moqui.security.UserGroupMember").condition("userId", PEER_ID).deleteAll()
        for (const userGroupId of [SHARE_GROUP, READERS]) {
            ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", userGroupId).deleteAll()
            ec.entity.find("moqui.security.UserGroup").condition("userGroupId", userGroupId).deleteAll()
        }
        ec.entity.find("moqui.security.UserAccount").condition("userId", "in", [OUTSIDER_ID, PEER_ID]).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("an entity opens as the data sheet of a workbook, read a rectangle at a time, exported, and closed", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "description", "enumTypeId"]),
            sortJson: JSON.stringify([{field: "enumId", dir: "asc"}])}, "post")
        const roomId = opened.json.roomId
        const preview = ec.service.sync().name("org.moqui.resource.DocumentServices.read#Document")
            .parameter("source", {kind: "sheet", roomId}).call()
        const sheet = (opened.json.sheets || [])[0] || {}
        const cells = call("calcCells", {roomId, sheet: 0, row: 1, column: 1, width: 3, height: 3})
        const texts = (cells.json.texts || []).map(text => text.row + ":" + text.column + "=" + text.text)
        const tooMany = call("calcCells", {roomId, sheet: 0, row: 1, column: 1, width: 300, height: 300})
        const exported = tools().render("Data/Grid/calcExport", {roomId}, null)
        // the room is its user's: another user's call finds none, even with authorization off
        ec.user.internalLoginUser(OUTSIDER)
        const outsider = ec.service.sync().name("org.moqui.calc.CalcServices.get#CalcCells").parameters({roomId, sheet: 0, row: 1, column: 1, width: 3, height: 3}).disableAuthz().call() || {}
        const others = {blockJson: outsider.blockJson, errors: ec.message.getErrorsString()}
        ec.message.clearErrors()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        signedInAgo()
        call("calcClose", {roomId}, "post")
        const closed = call("calcCells", {roomId, sheet: 0, row: 1, column: 1, width: 3, height: 3})
        return {opened, sheet, cells, texts, tooMany, exported, others, closed, preview}
    },
    then({opened, sheet, cells, texts, tooMany, exported, others, closed, preview}) {
        opened.status == 200
        !opened.json.errors
        !!opened.json.roomId
        preview.result.parts.some(p => p.text.includes("Enumeration"))
        !preview.result.parts.some(p => p.text.includes(opened.json.roomId))
        sheet.name == "Enumeration"
        sheet.data === true
        sheet.columns == 3
        sheet.dataRows >= 5
        sheet.rows == sheet.dataRows + 1
        sheet.frozenRows == 1
        cells.status == 200
        texts.includes("1:1=enumId")
        texts.includes("1:2=description")
        texts.includes("2:1=AT_ENTITY")
        texts.includes("2:3=ArtifactType")
        cells.json.style_indices.length == 9
        String(tooMany.json.errors).includes("at most 20000 cells")
        exported.status == 200
        !others.blockJson
        others.errors.includes("ROOM_GONE")
        closed.json.reasonCodes.includes("ROOM_GONE")
    },
})

feature("a document is saved with its source and no row of the data, opened again with the data read again, and deleted", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source)}, "post")
        const saved = call("calcSave", {roomId: opened.json.roomId, title: "Artifact types"}, "post")
        const definitionId = saved.json.definitionId
        const stored = (ec.service.sync().name("org.moqui.report.ReportServices.get#Definition").parameters({definitionId}).call() || {}).definition || {}
        const body = stored.body || {}
        const listed = call("calcDocuments", {})
        const listedDoc = Array.from(listed.json.documents || []).find(doc => doc.definitionId == definitionId) || {}
        const again = call("calcOpen", {definitionId}, "post")
        const cells = call("calcCells", {roomId: again.json.roomId, sheet: 0, row: 1, column: 1, width: 12, height: 3})
        const cellTexts = Array.from(cells.json.texts || []).map(text => text.text)
        const refreshed = call("calcRefresh", {roomId: again.json.roomId}, "post")
        const deleted = call("calcDelete", {definitionId}, "post")
        const gone = call("calcOpen", {definitionId}, "post")
        call("calcClose", {roomId: opened.json.roomId}, "post")
        call("calcClose", {roomId: again.json.roomId}, "post")
        ec.message.clearErrors()
        return {saved, stored, body, listed, listedDoc, again, cellTexts, refreshed, deleted, gone, definitionId}
    },
    then({saved, stored, body, listed, listedDoc, again, cellTexts, refreshed, deleted, gone, definitionId}) {
        !saved.json.errors
        String(definitionId).startsWith("calc-artifact-types-")
        stored.type == "calcgrid"
        stored.title == "Artifact types"
        body.dataSheets.length == 1
        body.dataSheets[0].name == "Enumeration"
        body.dataSheets[0].source.entityName == "moqui.basic.Enumeration"
        // the workbook is stored without the data: the header's names are in it, a record's text is not
        String(body.overlay).length > 100
        !JSON.stringify(stored).includes("AT_ENTITY")
        listedDoc.title == "Artifact types"
        listedDoc.ownerId == "EX_JOHN_DOE"
        !listed.text.includes("overlay")
        !again.json.errors
        again.json.definitionId == definitionId
        again.json.title == "Artifact types"
        again.json.sheets[0].dataRows >= 5
        cellTexts.includes("AT_ENTITY")
        !refreshed.json.errors
        refreshed.json.sheets[0].dataRows == again.json.sheets[0].dataRows
        !deleted.json.errors
        !!gone.json.errors
    },
})

feature("a spreadsheet file opens as a workbook, every sheet with its cells, from a place the user may read", {
    when() {
        const location = "dbresource://moqui/database/export/" + ec.user.userId + "/spec-calcgrid.xlsx"
        const exported = call("gridExport", {sourceJson: JSON.stringify(source), format: "xlsx", location}, "post")
        const opened = call("calcOpen", {workbookLocation: location}, "post")
        const sheet = (opened.json.sheets || [])[0] || {}
        const cells = call("calcCells", {roomId: opened.json.roomId, sheet: 0, row: 1, column: 1, width: 4, height: 2})
        const cellTexts = Array.from(cells.json.texts || []).map(text => text.text)
        call("calcClose", {roomId: opened.json.roomId}, "post")
        const elsewhere = call("calcOpen", {workbookLocation: "runtime://conf/MoquiDevConf.xml"}, "post")
        ec.artifactExecution.disableAuthz()
        ec.resource.getLocationReference(location).delete()
        ec.artifactExecution.enableAuthz()
        ec.message.clearErrors()
        return {exported, opened, sheet, cellTexts, elsewhere}
    },
    then({exported, opened, sheet, cellTexts, elsewhere}) {
        !exported.json.errors
        !opened.json.errors
        opened.json.title == "spec-calcgrid.xlsx"
        sheet.data === false
        sheet.rows >= 6
        sheet.frozenRows == 1
        cellTexts.includes("AT_ENTITY")
        String(elsewhere.json.errors).includes("Not available")
        !elsewhere.json.roomId
    },
})

feature("CalcGrid in Dashboards: an administrator has the Tools app's own access and authors, and a profile not held is refused", {
    when() {
        const dashboards = (transition, parameters, method) => {
            const result = ec.screen.makeTest().rootScreen("component://tools/screen/Dashboards.xml").render("CalcGrid/" + transition, parameters, method || null)
            const text = String(result.output || "")
            let json = {}
            try { json = JSON.parse(text) } catch (e) { json = {} }
            return {status: result.status, text, json}
        }
        const access = dashboards("calcAccess", {})
        const entities = dashboards("calcEntities", {term: "basic.Enumeration"})
        const entityNames = Array.from(entities.json.entityNames || [])
        const opened = dashboards("calcOpen", {entityName: "moqui.basic.Enumeration", conditionsJson: JSON.stringify({enumTypeId: "ArtifactType"}), title: "Artifact types"}, "post")
        const cells = dashboards("calcCells", {roomId: opened.json.roomId, sheet: 0, row: 1, column: 1, width: 3, height: 3})
        const cellTexts = Array.from(cells.json.texts || []).map(text => text.text)
        // the room was opened with no profile: it is not read under one
        const underProfile = dashboards("calcCells", {roomId: opened.json.roomId, profileId: "nosuch", sheet: 0, row: 1, column: 1, width: 3, height: 3})
        const notHeld = dashboards("calcOpen", {profileId: "nosuch", entityName: "moqui.basic.Enumeration"}, "post")
        // the slow-calculation limit the room's state carries is the conf's (calc@slow-ms), read at each answer
        const slowAt = withConf("calc@slow-ms", "40", () => dashboards("calcState", {roomId: opened.json.roomId}).json.slowMs)
        dashboards("calcClose", {roomId: opened.json.roomId}, "post")
        // a saved document is scheduled on Tools' schedules screen, a link from the request's root (webroot's apps); one who
        // may not schedule for themselves is offered no Schedule
        let scheduling = {}
        try { scheduling = JSON.parse(String(ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml").render("apps/dashboards/CalcGrid/calcAccess", {}, null).output || "")) } catch (e) { scheduling = {} }
        ec.user.internalLoginUser(OUTSIDER)
        const outsider = ec.resource.script("component://tools/template/CalcGrid.js").access()
        // CalcGrid's own grant, with none of the report engine's, saves a document as well
        const granted = JSON.parse(String(ec.screen.makeTest().rootScreen("component://tools/screen/Dashboards/CalcGrid.xml").render("calcAccess", {}, null).output || "{}"))
        assert.ok(ec.user.internalLoginUser("john.doe"))
        signedInAgo()
        // the screen's terminal render, its list and a sheet, is crates/moqui-host's monitor_tui test's
        ec.message.clearErrors()
        return {access, entityNames, opened, cellTexts, underProfile, notHeld, slowAt, scheduling, outsider, granted}
    },
    then({access, entityNames, opened, cellTexts, underProfile, notHeld, slowAt, scheduling, outsider, granted}) {
        access.status == 200
        access.json.tools === true
        access.json.canAuthor === true
        access.json.canShare === true
        access.json.canSave === true
        scheduling.canSchedule === true
        scheduling.schedulesPath == "/apps/dashboards/Schedules"
        outsider.canSchedule === false
        granted.canSchedule === false
        granted.canSave === true
        outsider.schedulesPath == null
        opened.json.slowMs == 250
        slowAt == 40
        access.json.fixedProfile == null
        entityNames.includes("moqui.basic.Enumeration")
        !opened.json.errors
        opened.json.title == "Artifact types"
        opened.json.sheets[0].data === true
        cellTexts.includes("enumId")
        cellTexts.includes("AT_ENTITY")
        String(underProfile.json.errors).includes("Not available")
        String(notHeld.json.errors).includes("Not available")
        !notHeld.json.roomId
    },
})

feature("a range of a saved document is a report dataset: a panel query answers its columns and rows as the viewer reads them", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "description", "enumTypeId"]),
            sortJson: JSON.stringify([{field: "enumId", dir: "asc"}])}, "post")
        // a sheet beside the data with a number in a percent format, which a panel shows as the cell does (CG7.2)
        call("calcEdit", {roomId: opened.json.roomId, opsJson: JSON.stringify([{op: "addSheet"}, {op: "renameSheet", sheet: 1, name: "Shares"},
            {op: "paste", sheet: 1, row: 1, column: 1, rows: [["share"], ["0.5"]]},
            {op: "style", sheet: 1, row: 2, column: 1, width: 1, height: 1, path: "num_fmt", value: "0%"}])}, "post")
        const saved = call("calcSave", {roomId: opened.json.roomId, title: "Frame types", definitionId: "spec-calcgrid-frame"}, "post")
        call("calcClose", {roomId: opened.json.roomId}, "post")
        const run = (parameters) => {
            const out = ec.service.sync().name("org.moqui.report.ReportServices.run#Query").parameters({query: {datasetId: "calcgrid", parameters}}).call() || {}
            const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {frame: Array.from(out.frames || [])[0] || {fields: []}, errors}
        }
        const answered = run({definitionId: "spec-calcgrid-frame", range: "Enumeration!A1:C3"})
        const fields = Array.from(answered.frame.fields || [])
        const again = run({definitionId: "spec-calcgrid-frame", range: "Enumeration!A1:A2"})
        const shares = Array.from(run({definitionId: "spec-calcgrid-frame", range: "Shares!A1:A2"}).frame.fields || [])[0] || {}
        const badRange = run({definitionId: "spec-calcgrid-frame", range: "Nowhere!A1:B2"})
        const missing = run({definitionId: "spec-calcgrid-none", range: "A1:B2"})
        // the access chosen is kept only when it is one the user has
        const chosen = dashboardsCall("calcProfile", {profileId: ""}, "post")
        const refusedChoice = dashboardsCall("calcProfile", {profileId: "nosuch"}, "post")
        const kept = ec.user.getPreference("calc.profile")
        call("calcDelete", {definitionId: "spec-calcgrid-frame"}, "post")
        ec.user.setPreference("calc.profile", "")
        return {saved, answered, names: fields.map(field => field.name), types: fields.map(field => field.type),
            first: fields.map(field => Array.from(field.values || [])[0]), rows: fields.length ? Array.from(fields[0].values || []).length : 0,
            againNames: Array.from(again.frame.fields || []).map(field => field.name), badRange, missing, chosen, refusedChoice, kept,
            share: {type: shares.type, values: Array.from(shares.values || []), texts: Array.from((shares.config || {}).texts || []),
                decimals: (shares.config || {}).decimals, unit: (shares.config || {}).unit}}
    },
    then({saved, answered, names, types, first, rows, againNames, badRange, missing, chosen, refusedChoice, kept, share}) {
        !saved.json.errors
        answered.errors == ""
        names.join(",") == "enumId,description,enumTypeId"
        types.join(",") == "string,string,string"
        first[0] == "AT_ENTITY"
        first[2] == "ArtifactType"
        rows == 2
        againNames.join(",") == "enumId"
        // the value as the cell holds it, with the text its format shows and the format's decimals and unit
        share.type == "number"
        share.values.join(",") == "0.5"
        share.texts.join(",") == "50%"
        share.decimals == 0
        share.unit == "percentunit"
        badRange.errors.includes("no sheet named Nowhere")
        !!missing.errors
        !chosen.json.errors
        String(refusedChoice.json.errors).includes("Not available")
        kept == "tools"
    },
})

feature("the workbook is edited beside its data sheet: a formula over the data, a style, an undo; a data sheet's cells are not edited", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "sequenceNum"]),
            sortJson: JSON.stringify([{field: "enumId", dir: "asc"}])}, "post")
        const roomId = opened.json.roomId
        const edit = (ops) => call("calcEdit", {roomId, opsJson: JSON.stringify(ops)}, "post")
        // a new document has a sheet to type in beside its data sheet
        const edited = edit([{op: "renameSheet", sheet: 1, name: "Summary"},
            {op: "input", sheet: 1, row: 1, column: 1, value: "=COUNTA(Enumeration[enumId])"},
            {op: "input", sheet: 1, row: 2, column: 1, value: "Artifact types"},
            {op: "style", sheet: 1, row: 2, column: 1, width: 1, height: 1, path: "font.b", value: "true"}])
        const names = Array.from(edited.json.sheets || []).map(sheet => sheet.name)
        const cells = call("calcCells", {roomId, sheet: 1, row: 1, column: 1, width: 2, height: 2})
        const texts = Array.from(cells.json.texts || []).map(text => text.row + ":" + text.column + "=" + text.text)
        const content = call("calcContent", {roomId, sheet: 1, row: 1, column: 1})
        const dataEdit = edit([{op: "input", sheet: 0, row: 2, column: 1, value: "CHANGED"}])
        const undone = edit([{op: "undo"}])
        const afterUndo = call("calcCells", {roomId, sheet: 1, row: 1, column: 1, width: 2, height: 2})
        const bold = Array.from(afterUndo.json.styles || []).some(style => style.style && style.style.font && style.style.font.b === true)
        // values typed on a sheet of their own: the answer names the cells it changed, the formula over them included
        const added = edit([{op: "addSheet"}])
        const sheet = (added.json.sheets || []).length - 1
        const typed = edit([{op: "input", sheet, row: 3, column: 1, value: "7"}, {op: "input", sheet, row: 4, column: 1, value: "=A3*2"}])
        const retyped = edit([{op: "input", sheet, row: 3, column: 1, value: "8"}])
        const notJson = call("calcEdit", {roomId, opsJson: "{"}, "post")
        const byGet = tools().render("Data/Grid/calcEdit", {roomId, opsJson: "[]"}, "get")
        call("calcClose", {roomId}, "post")
        const changed = Array.from(retyped.json.changed || []).map(area => (area.sheet - sheet) + ":" + area.row + ":" + area.column)
        return {opened, edited, names, texts, content, added, typed, changed, dataEdit, undone, bold, notJson, byGet, dataRows: opened.json.sheets[0].dataRows}
    },
    then({opened, edited, names, texts, content, added, typed, changed, dataEdit, undone, bold, notJson, byGet, dataRows}) {
        !opened.json.errors
        !edited.json.errors
        // a sheet added and a style: anything may have changed; values typed: what changed, and the workbook's memory
        edited.json.changed == null
        added.json.changed == null
        Array.isArray(typed.json.changed)
        changed.join(",") == "0:3:1,0:4:1"
        opened.json.memoryBytes > 0
        names.join(",") == "Enumeration,Summary"
        edited.json.canUndo === true
        texts.includes("1:1=" + dataRows)
        texts.includes("2:1=Artifact types")
        // the bar shows the table's column, though the engine keeps the cells of this room's rows
        content.json.content == "=COUNTA(Enumeration[enumId])"
        String(dataEdit.json.errors).includes("is a data sheet")
        // a refused edit still answers the room's state
        dataEdit.json.sheets.length == 2
        !undone.json.errors
        undone.json.canRedo === true
        bold === false
        String(notJson.json.errors).includes("opsJson is not JSON")
        byGet.status == 405
    },
})

feature("a new document has a sheet to type in, over data or blank, and a blank one is saved and opened again", {
    when() {
        const ask = (name, parameters) => ec.service.sync().name("org.moqui.calc.CalcServices." + name).parameters(parameters).call() || {}
        const over = ask("open#CalcDocument", {source})
        ask("close#CalcDocument", {roomId: over.roomId})
        const blank = ask("open#CalcDocument", {blank: true, title: "Blank"})
        ask("edit#CalcDocument", {roomId: blank.roomId, ops: [{op: "input", sheet: 0, row: 1, column: 1, value: "=2*21"}]})
        const saved = ask("save#CalcDocument", {roomId: blank.roomId, definitionId: "spec-calcgrid-blank", title: "Blank"})
        ask("close#CalcDocument", {roomId: saved.roomId})
        const again = ask("open#CalcDocument", {definitionId: "spec-calcgrid-blank"})
        const block = JSON.parse(String(ask("get#CalcCells", {roomId: again.roomId, sheet: 0, row: 1, column: 1, width: 1, height: 1}).blockJson))
        ask("close#CalcDocument", {roomId: again.roomId})
        ec.service.sync().name("org.moqui.report.ReportServices.delete#Definition").parameters({definitionId: "spec-calcgrid-blank"}).call()
        const named = opened => Array.from(opened.sheets || []).map(sheet => sheet.name + (sheet.data ? "*" : "")).join(",")
        return {over: named(over), blank: named(blank), again: named(again), text: ((block.texts || [])[0] || {}).text, errors: ec.message.errorsString || ""}
    },
    then({over, blank, again, text, errors}) {
        errors == ""
        over == "Enumeration*,Sheet1"
        blank == "Sheet1"
        again == "Sheet1"
        text == "42"
    },
})

feature("one who may change a document is told what was past the limits when it opened, until it is saved", {
    when() {
        const definitionId = "spec-calcgrid-many"
        const ask = (name, parameters) => ec.service.sync().name("org.moqui.calc.CalcServices." + name).parameters(parameters).call() || {}
        const open = () => {
            ec.message.clearAll()
            const out = ask("open#CalcDocument", {definitionId})
            const told = Array.from(ec.message.messages).join(" ")
            ec.message.clearAll()
            return {roomId: out.roomId, charts: Array.from(out.charts || []).length, told}
        }
        const blank = ask("open#CalcDocument", {blank: true, title: "Many"})
        const saved = ask("save#CalcDocument", {roomId: blank.roomId, definitionId, title: "Many"})
        ask("close#CalcDocument", {roomId: saved.roomId})
        const REPORT = "org.moqui.report.ReportServices."
        const definition = (ec.service.sync().name(REPORT + "get#Definition").parameters({definitionId}).call() || {}).definition
        definition.body.charts = Array.from({length: 101}, (_, at) => ({id: "c" + at, title: "Chart " + at, type: "bar", series: []}))
        ec.service.sync().name(REPORT + "save#Definition").parameters({definition, note: "more charts than are kept"}).call()
        const errors = ec.message.errorsString || ""
        const first = open()
        ask("save#CalcDocument", {roomId: first.roomId, title: "Many"})
        const again = open()
        ask("close#CalcDocument", {roomId: again.roomId})
        ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId}).call()
        ec.message.clearAll()
        return {errors, first, again}
    },
    then({errors, first, again}) {
        errors == ""
        first.charts == 100
        first.told.includes("the charts after the first 100")
        again.charts == 100
        again.told == ""
    },
})

feature("a saved document is edited together: one room, edits in its log as typed, each person's own undo, the others' places, discarded edits", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "description"])}, "post")
        call("calcEdit", {roomId: opened.json.roomId, opsJson: JSON.stringify([{op: "renameSheet", sheet: 1, name: "Notes"}])}, "post")
        // saved, the scratch room is the document's room, under a new id
        const saved = call("calcSave", {roomId: opened.json.roomId, title: "Together", definitionId: "spec-calcgrid-together"}, "post")
        const roomId = saved.json.roomId
        const edit = (ops) => call("calcEdit", {roomId, opsJson: JSON.stringify(ops)}, "post")
        const edited = edit([{op: "input", sheet: 1, row: 1, column: 1, value: "=COUNTA(Enumeration[enumId])"}, {op: "input", sheet: 1, row: 2, column: 1, value: "first"}])
        const second = edit([{op: "input", sheet: 1, row: 2, column: 1, value: "second"}])
        // opened again, it is the same room, with the edits
        const again = call("calcOpen", {definitionId: "spec-calcgrid-together"}, "post")
        const text = (cells, row) => (Array.from(cells.json.texts || []).find(cell => cell.row === row && cell.column === 1) || {}).text || ""
        const read = (extra) => call("calcCells", Object.assign({roomId, sheet: 1, row: 1, column: 1, width: 2, height: 3}, extra || {}))
        const afterEdits = read()
        ec.artifactExecution.disableAuthz()
        const rows = Array.from(ec.entity.find("moqui.calc.CalcDocumentEdit").condition("definitionId", "spec-calcgrid-together").orderBy("editSeq").list())
            .map(row => ({seq: row.editSeq, kind: row.kind, ops: String(row.opsJson)}))
        ec.artifactExecution.enableAuthz()
        // a view that polls is told nothing changed; two views of the document see each other's place
        const unchanged = read({since: String(afterEdits.json.seq)})
        // a place is four numbers: what else the view sends is not kept for the others (SEC-TLS-113)
        read({client: "spec-view-1", selectionJson: JSON.stringify({row: 2, column: 1, width: 1, height: 1, label: "<img src=x>"})})
        const seen = read({client: "spec-view-2"})
        // undo takes back the caller's own last edit, then the one before; redo applies it again
        const undone = edit([{op: "undo"}])
        const afterUndo = read()
        const redone = edit([{op: "redo"}])
        const afterRedo = read()
        // discarded, the document is its saved version again, with nothing unsaved
        const reverted = call("calcRevert", {roomId}, "post")
        const afterRevert = call("calcCells", {roomId: reverted.json.roomId, sheet: 1, row: 1, column: 1, width: 2, height: 3})
        call("calcDelete", {definitionId: "spec-calcgrid-together"}, "post")
        ec.artifactExecution.disableAuthz()
        const left = ec.entity.find("moqui.calc.CalcDocumentEdit").condition("definitionId", "spec-calcgrid-together").count()
        ec.artifactExecution.enableAuthz()
        ec.message.clearErrors()
        return {opened, saved, roomId, edited, second, again, afterEdits: text(afterEdits, 2), count: text(afterEdits, 1), rows, unchanged, seen,
            undone, afterUndo: text(afterUndo, 2), redone, afterRedo: text(afterRedo, 2), reverted, afterRevert: text(afterRevert, 2), left,
            dataRows: opened.json.sheets[0].dataRows}
    },
    then({opened, saved, roomId, edited, second, again, afterEdits, count, rows, unchanged, seen, undone, afterUndo, redone, afterRedo, reverted, afterRevert, left, dataRows}) {
        !saved.json.errors
        String(roomId).startsWith("d")
        roomId != opened.json.roomId
        // the document's log begins on its own, and the view that saved is told where: it had edit 1 of its scratch room
        saved.json.seq === 0
        !edited.json.errors
        edited.json.shared === true
        edited.json.seq == 1
        second.json.seq == 2
        second.json.unsaved == 2
        second.json.canUndo === true
        again.json.roomId == roomId
        afterEdits == "second"
        count == String(dataRows)
        // the log holds the edits as typed: the table's name, and none of its rows
        rows.length == 2
        rows[0].kind == "edit"
        rows[0].ops.includes("Enumeration[enumId]")
        !rows[0].ops.includes("AT_ENTITY")
        unchanged.json.unchanged === true
        unchanged.json.seq == 2
        seen.json.peers.length == 1
        seen.json.peers[0].client == "spec-view-1"
        seen.json.peers[0].area.row == 2
        Object.keys(seen.json.peers[0].area).sort().join(",") == "column,height,row,width"
        !undone.json.errors
        undone.json.canRedo === true
        afterUndo == "first"
        !redone.json.errors
        afterRedo == "second"
        !reverted.json.errors
        reverted.json.unsaved == 0
        afterRevert == ""
        left == 0
    },
})

feature("a saved document is scheduled as its workbook: an Excel file with its data and calculated values, in no other format", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "sequenceNum"])}, "post")
        const roomId = opened.json.roomId
        call("calcEdit", {roomId, opsJson: JSON.stringify([{op: "addSheet"}, {op: "renameSheet", sheet: 1, name: "Summary"},
            {op: "input", sheet: 1, row: 1, column: 1, value: "=COUNTA(Enumeration[enumId])"}])}, "post")
        call("calcSave", {roomId, title: "Scheduled types", definitionId: "spec-calcgrid-scheduled"}, "post")
        call("calcClose", {roomId}, "post")
        const R = "org.moqui.report.ReportServices."
        const location = "runtime://tmp/spec-calcgrid-scheduled.xlsx"
        // a report file is saved only under the report save-roots (SEC-TLS-06)
        setConf("report@save-roots", "runtime://tmp/")
        const schedule = (renderMode) => {
            const out = ec.service.sync().name(R + "create#Schedule").parameters({definitionId: "spec-calcgrid-scheduled", cronExpression: "0 0 7 * * ?",
                renderMode, saveToLocation: location}).call() || {}
            const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {id: out.screenScheduledId, errors}
        }
        const asPdf = schedule("pdf")
        const asDefault = schedule(null)
        const sent = ec.service.sync().name(R + "send#Report").parameters({screenScheduledId: asDefault.id}).call() || {}
        const sentErrors = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        const read = ec.service.sync().name("org.moqui.resource.SpreadsheetServices.calculate#Spreadsheet")
            .parameters({location, readCells: ["Summary!A1", "Enumeration!A1"]}).disableAuthz().call() || {}
        const preview = ec.service.sync().name(R + "preview#Report").parameters({definitionId: "spec-calcgrid-scheduled", renderMode: "xlsx"}).call() || {}
        ec.artifactExecution.disableAuthz()
        for (const occurrence of ec.entity.find("moqui.report.ReportOccurrence").condition("screenScheduledId", asDefault.id).list())
            ec.entity.find("moqui.report.ReportRecipientDelivery").condition("reportOccurrenceId", occurrence.reportOccurrenceId).deleteAll()
        for (const entity of ["moqui.report.ReportOccurrence", "moqui.screen.ScreenScheduledLock", "moqui.report.ReportSchedule", "moqui.screen.ScreenScheduled"])
            ec.entity.find(entity).condition("screenScheduledId", asDefault.id).deleteAll()
        ec.resource.getLocationReference(location).delete()
        ec.artifactExecution.enableAuthz()
        call("calcDelete", {definitionId: "spec-calcgrid-scheduled"}, "post")
        ec.message.clearErrors()
        return {asPdf, asDefault, sent, sentErrors, values: read.valueMap || {}, preview, dataRows: opened.json.sheets[0].dataRows}
    },
    then({asPdf, asDefault, sent, sentErrors, values, preview, dataRows}) {
        asPdf.errors.includes("sent as xlsx")
        !asPdf.id
        asDefault.errors == ""
        !!asDefault.id
        sentErrors == ""
        sent.sent === true
        // the file holds the data and the formula's value over it, calculated as the owner reads the data now
        values["Enumeration!A1"] == "enumId"
        values["Summary!A1"] == dataRows
        preview.contentType == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        String(preview.filename).endsWith(".xlsx")
    },
})

feature("a workbook over SQL goes out on its schedule with nobody to ask, and who keeps its SQL or sends it now signed in a moment ago", {
    when() {
        const id = "spec-calcgrid-sql", location = "runtime://tmp/spec-calcgrid-sql.xlsx"
        const S = "org.moqui.report.ReportServices."
        setConf("report@save-roots", "runtime://tmp/")
        const tell = (name, parameters) => {
            const out = ec.service.sync().name(S + name).parameters(parameters).call() || {}
            const told = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {out, told}
        }
        const sys = (work) => {
            const was = ec.artifactExecution.disableAuthz()
            try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
        }
        const sql = (text) => ({type: "sql", db: "", sql: text})
        signedInAgo(0)
        const opened = call("calcOpen", {sourceJson: JSON.stringify(sql("SELECT ENUM_ID FROM ENUMERATION WHERE ENUM_TYPE_ID = 'ArtifactType'"))}, "post")
        const saved = call("calcSave", {roomId: opened.json.roomId, title: "Spec SQL", definitionId: id}, "post")
        call("calcClose", {roomId: opened.json.roomId}, "post")
        const stored = (tell("get#Definition", {definitionId: id}).out || {}).definition
        const schedule = tell("create#Schedule", {definitionId: id, cronExpression: "0 * * * * ?", saveToLocation: location})
        const screenScheduledId = schedule.out.screenScheduledId
        const file = () => {
            const reference = ec.resource.getLocationReference(location), there = reference.exists
            if (there) reference.delete()
            return there
        }
        // another session, whose sign-in is an hour old and which opened no SQL Runner
        ec.user.logoutUser()
        login("john.doe")
        signedInAgo(60)
        const body = (text) => Object.assign({}, stored.body, {dataSheets: Array.from(stored.body.dataSheets).map(sheet => Object.assign({}, sheet, {source: sql(text)}))})
        const old = {
            scheduled: sys(() => tell("run#ScheduledReport", {screenScheduledId})), file: file(),
            sent: tell("send#Report", {screenScheduledId}), noFile: !file(),
            written: tell("save#Definition", {definition: Object.assign({}, stored, {body: body("SELECT USERNAME FROM USER_ACCOUNT")})}),
            copied: tell("copy#Definition", {definitionId: id, newDefinitionId: id + "-copy"}),
            // the SQL it has is kept with no question
            titled: tell("save#Definition", {definition: Object.assign({}, stored, {title: "Spec SQL, renamed"})})
        }
        signedInAgo(1)
        const recent = {sent: tell("send#Report", {screenScheduledId}), file: file()}
        sys(() => {
            for (const occurrence of ec.entity.find("moqui.report.ReportOccurrence").condition("screenScheduledId", screenScheduledId).list())
                ec.entity.find("moqui.report.ReportRecipientDelivery").condition("reportOccurrenceId", occurrence.reportOccurrenceId).deleteAll()
            for (const entity of ["moqui.report.ReportOccurrence", "moqui.screen.ScreenScheduledLock", "moqui.report.ReportSchedule", "moqui.screen.ScreenScheduled"])
                ec.entity.find(entity).condition("screenScheduledId", screenScheduledId).deleteAll()
        })
        call("calcDelete", {definitionId: id}, "post")
        ec.message.clearErrors()
        return {saved, schedule, old, recent}
    },
    then({saved, schedule, old, recent}) {
        const asked = (result) => result.told.includes("sign in again")
        !saved.json.errors
        schedule.told == ""
        old.scheduled.told == "" && old.scheduled.out.sent === true
        old.file
        asked(old.sent) && old.noFile
        asked(old.written) && asked(old.copied)
        old.titled.told == ""
        recent.sent.told == "" && recent.sent.out.sent === true
        recent.file
    },
})

feature("a range of a saved document is added to a dashboard of the viewer's own as a panel that reads it", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "sequenceNum"])}, "post")
        call("calcSave", {roomId: opened.json.roomId, title: "Panel types", definitionId: "spec-calcgrid-panel"}, "post")
        call("calcClose", {roomId: opened.json.roomId}, "post")
        ec.service.sync().name("org.moqui.report.ReportServices.save#Definition").parameters({definition: {id: "spec-calcgrid-board", type: "dashboard", title: "Spec CalcGrid board", body: {panels: {}}}}).call()
        const listed = Array.from(dashboardsCall("calcDashboards", {}).json.dashboards || []).map(option => option.value)
        const added = dashboardsCall("calcAddPanel", {definitionId: "spec-calcgrid-panel", dashboardId: "spec-calcgrid-board", range: "Enumeration!A1:B5", panelTitle: "Types", visualization: "table"}, "post")
        const again = dashboardsCall("calcAddPanel", {definitionId: "spec-calcgrid-panel", dashboardId: "spec-calcgrid-board", range: "Enumeration!A1:A3", visualization: "bar"}, "post")
        const board = (ec.service.sync().name("org.moqui.report.ReportServices.get#Definition").parameters({definitionId: "spec-calcgrid-board"}).call() || {}).definition || {}
        const panels = board.body.panels || {}
        const panel = panels[added.json.panelId] || {}
        // the panel's query answers the range
        const frames = (ec.service.sync().name("org.moqui.report.ReportServices.run#Query").parameters({query: panel.queries[0]}).call() || {}).frames
        const names = Array.from((Array.from(frames || [])[0] || {}).fields || []).map(field => field.name)
        const notSaved = dashboardsCall("calcAddPanel", {dashboardId: "spec-calcgrid-board", range: "A1:B2"}, "post")
        const notDashboard = dashboardsCall("calcAddPanel", {definitionId: "spec-calcgrid-panel", dashboardId: "spec-calcgrid-panel", range: "A1:B2"}, "post")
        const badKind = dashboardsCall("calcAddPanel", {definitionId: "spec-calcgrid-panel", dashboardId: "spec-calcgrid-board", range: "A1:B2", visualization: "logs"}, "post")
        for (const definitionId of ["spec-calcgrid-board", "spec-calcgrid-panel"]) ec.service.sync().name("org.moqui.report.ReportServices.delete#Definition").parameters({definitionId}).call()
        ec.message.clearErrors()
        return {listed, added, again, panelCount: Object.keys(panels).length, panel, names, notSaved, notDashboard, badKind}
    },
    then({listed, added, again, panelCount, panel, names, notSaved, notDashboard, badKind}) {
        listed.includes("spec-calcgrid-board")
        !added.json.errors
        added.json.panelId == "calc-spec-calcgrid-panel"
        !again.json.errors
        again.json.panelId == "calc-spec-calcgrid-panel-2"
        panelCount == 2
        panel.title == "Types"
        panel.visualization == "table"
        panel.queries[0].datasetId == "calcgrid"
        panel.queries[0].parameters.definitionId == "spec-calcgrid-panel"
        panel.queries[0].parameters.range == "Enumeration!A1:B5"
        names.join(",") == "enumId,sequenceNum"
        String(notSaved.json.errors).includes("Save the document first")
        String(notDashboard.json.errors).includes("Choose a dashboard")
        String(badKind.json.errors).includes("A panel of a range is")
    },
})

// The dataset calcgrid declares its parameters (tools/report/calcgrid.json; docs/tools/Monitoring.md, A dataset's
// parameters): list#Datasets lists them, with their choices as the viewer reads them when asked (what the panel editors
// show), and get#Dataset always; a saved dataset names only a choices service a shipped one names. Add to dashboard writes
// the profile chosen, only one the author holds, and the panel then reads under it.
feature("the calcgrid dataset's parameters are listed with their choices for the panel editors, and a panel reads under the profile chosen", {
    when() {
        {
            const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "sequenceNum"])}, "post")
            call("calcSave", {roomId: opened.json.roomId, title: "Parameter types", definitionId: "spec-calcgrid-params"}, "post")
            call("calcClose", {roomId: opened.json.roomId}, "post")
            const listed = parameters => Array.from(ec.service.sync().name(REPORT + "list#Datasets").parameters(parameters).call().datasets || [])
            const find = (list, id) => list.find(dataset => dataset.id === id) || {}
            const plain = listed({}), chosen = listed({parameterChoices: true})
            const got = (ec.service.sync().name(REPORT + "get#Dataset").parameters({datasetId: "calcgrid"}).call() || {}).dataset || {}
            const byName = (dataset, name) => Array.from(dataset.parameters || []).find(parameter => parameter.name === name) || {}
            const values = parameter => Array.from(parameter.choices || []).map(choice => choice.value)
            const save = (id, parameters) => {
                ec.service.sync().name(REPORT + "save#Definition").parameters({definition: {id, type: "dataset", title: id,
                    body: {serviceName: "org.moqui.calc.CalcServices.get#CalcFrame", parameters}}}).call()
                const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
                ec.message.clearErrors()
                return errors
            }
            const documents = {service: REPORT + "list#Definitions", parameters: {definitionType: "calcgrid"}, list: "definitions", value: "id", label: "title"}
            const savedOwn = save("spec-calcgrid-ds", [{name: "definitionId", label: "Sheet", choices: documents}])
            const savedListed = byName(find(listed({parameterChoices: true}), "spec-calcgrid-ds"), "definitionId")
            const otherService = save("spec-calcgrid-ds-other", [{name: "x", choices: Object.assign({}, documents, {service: "org.moqui.calc.CalcServices.find#CalcEntities"})}])
            const malformed = save("spec-calcgrid-ds-other", [{name: "x y"}])
            // the shipped service with other parameters is another source of choices
            const otherParameters = save("spec-calcgrid-ds-other", [{name: "x", choices: Object.assign({}, documents, {parameters: {definitionType: "dashboard"}})}])
            // a listing gives every dataset its choices, each choices service called once for its parameters
            for (let at = 0; at < 9; at++) save("spec-calcgrid-ds-" + at, [{name: "definitionId", choices: documents}])
            const withChoices = listed({parameterChoices: true}).filter(dataset => /^spec-calcgrid-ds-\d$|^calcgrid$|^spec-calcgrid-ds$/.test(dataset.id))
                .filter(dataset => Array.from(dataset.parameters || []).some(parameter => Array.isArray(parameter.choices))).length
            for (let at = 0; at < 9; at++) {
                ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId: "spec-calcgrid-ds-" + at}).call()
                ec.message.clearErrors()
            }
            // Add to dashboard under the profile, and under one not held
            const board = "spec-calcgrid-params-board"
            ec.service.sync().name(REPORT + "save#Definition").parameters({definition: {id: board, type: "dashboard", title: "Spec parameters board", body: {panels: {}}}}).call()
            const added = dashboardsCall("calcAddPanel", {definitionId: "spec-calcgrid-params", dashboardId: board, range: "Enumeration!A1:B3", panelProfileId: PROFILE}, "post")
            const notHeld = dashboardsCall("calcAddPanel", {definitionId: "spec-calcgrid-params", dashboardId: board, range: "Enumeration!A1:B3", panelProfileId: "nosuch"}, "post")
            const panel = (((ec.service.sync().name(REPORT + "get#Definition").parameters({definitionId: board}).call() || {}).definition || {}).body || {}).panels || {}
            const query = ((panel[added.json.panelId] || {}).queries || [])[0] || {}
            const frames = (ec.service.sync().name(REPORT + "run#Query").parameters({query}).call() || {}).frames
            const names = Array.from((Array.from(frames || [])[0] || {}).fields || []).map(field => field.name)
            const queryErrors = ec.message.getErrorsString()
            for (const definitionId of [board, "spec-calcgrid-ds", "spec-calcgrid-params"])
                ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId}).call()
            ec.message.clearErrors()
            return {plain: find(plain, "calcgrid"), chosen: find(chosen, "calcgrid"), got, logs: find(plain, "otel_logs"), byName, values, savedOwn, savedListed,
                otherService, malformed, otherParameters, withChoices, added, notHeld, query, names, queryErrors}
        }
    },
    then({plain, chosen, got, logs, byName, values, savedOwn, savedListed, otherService, malformed, otherParameters, withChoices, added, notHeld, query, names, queryErrors}) {
        Array.from(plain.parameters || []).map(parameter => parameter.name).join(",") == "definitionId,range,chart,profileId"
        byName(plain, "definitionId").label == "Document"
        byName(plain, "profileId").optional === true
        byName(plain, "range").optional === true
        byName(plain, "definitionId").choices === undefined
        values(byName(chosen, "definitionId")).includes("spec-calcgrid-params")
        Array.from(byName(chosen, "definitionId").choices || []).some(choice => choice.label == "Parameter types")
        values(byName(chosen, "profileId")).includes(PROFILE)
        byName(chosen, "range").choices === undefined
        values(byName(got, "definitionId")).includes("spec-calcgrid-params")
        logs.parameters === undefined
        savedOwn == ""
        values(savedListed).includes("spec-calcgrid-params")
        otherService.includes("choices service is one a shipped dataset's parameter names")
        malformed.includes("starting with a letter")
        otherParameters.includes("with its parameters")
        withChoices == 11
        !added.json.errors
        query.parameters.profileId == PROFILE
        query.parameters.definitionId == "spec-calcgrid-params"
        names.join(",") == "enumId,sequenceNum"
        queryErrors == ""
        String(notHeld.json.errors).includes("Choose an access profile you hold")
    },
})

// A document's chart as a panel (plans/archive/IronCalc-DB2.md CG4.2): the server gives each chart of a charts edit an
// id and keeps the ones the view sends back; get#CalcFrame with chart answers it as a table (a label column and a
// column for each series) with its type and title, and Add to dashboard draws it as the chart is (a bar chart's bars
// across). A document saved before charts had ids gives them by place when opened, and a chart is also found by its
// index.
feature("a document's chart is a dashboard panel by its stable id: its labels and a column for each series, drawn as the chart is", {
    when() {
        const definitionId = "spec-calcgrid-charts", board = "spec-calcgrid-charts-board"
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId", "sequenceNum"]),
            sortJson: JSON.stringify([{field: "enumId", dir: "asc"}])}, "post")
        const roomId = opened.json.roomId
        const chart = (title, type) => ({title, type, categories: "Enumeration!A2:A4", series: [{name: "Sequence", values: "Enumeration!B2:B4"}]})
        const edit = charts => call("calcEdit", {roomId, opsJson: JSON.stringify([{op: "charts", charts}])}, "post").json
        const first = edit([chart("Across", "bar"), chart("Upright", "column")])
        const ids = Array.from(first.charts || []).map(one => one.id)
        // sent back as the view read them, with a new one: the ids stay, and the new one has its own
        const read = Array.from(first.charts || []).map(one => ({id: one.id, title: one.title, type: one.type, categories: one.categories,
            series: Array.from(one.series || []).map(series => ({name: series.name, values: series.values}))}))
        const again = Array.from(edit(read.concat([chart("Trend", "line")])).charts || []).map(one => one.id)
        call("calcSave", {roomId, title: "Chart types", definitionId}, "post")
        call("calcClose", {roomId}, "post")
        const frame = chart => {
            const out = ec.service.sync().name("org.moqui.calc.CalcServices.get#CalcFrame").parameters({definitionId, chart}).call() || {}
            const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {out, errors, fields: Array.from((out.frame || {}).fields || [])}
        }
        const across = frame(ids[0])
        const missing = frame("nosuch")
        // a panel of it on a dashboard of the viewer's own, and the panel's query
        ec.service.sync().name(REPORT + "save#Definition").parameters({definition: {id: board, type: "dashboard", title: "Spec chart board", body: {panels: {}}}}).call()
        const added = dashboardsCall("calcAddPanel", {definitionId, dashboardId: board, chart: ids[0]}, "post")
        const panels = (((ec.service.sync().name(REPORT + "get#Definition").parameters({definitionId: board}).call() || {}).definition || {}).body || {}).panels || {}
        const panel = panels[added.json.panelId] || {}
        const queried = Array.from((Array.from((ec.service.sync().name(REPORT + "run#Query").parameters({query: (panel.queries || [])[0]}).call() || {}).frames || [])[0] || {}).fields || [])
        const noChart = dashboardsCall("calcAddPanel", {definitionId, dashboardId: board, chart: "nosuch"}, "post")
        // the saved document's charts lose their ids, as one saved before they had them: opened again, each is found by place
        ec.service.sync().name("org.moqui.calc.CalcServices.close#CalcDocument").parameters({roomId: (across.out.live || {}).room}).call()
        const saved = (ec.service.sync().name(REPORT + "get#Definition").parameters({definitionId}).call() || {}).definition
        const savedIds = Array.from(saved.body.charts || []).map(one => one.id)
        for (const one of saved.body.charts) delete one.id
        ec.service.sync().name(REPORT + "save#Definition").parameters({definition: saved, note: "charts without ids"}).call()
        const byPlace = frame("chart2"), byIndex = frame("1")
        ec.service.sync().name("org.moqui.calc.CalcServices.close#CalcDocument").parameters({roomId: (byPlace.out.live || {}).room}).call()
        for (const id of [board, definitionId]) ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId: id}).call()
        ec.message.clearErrors()
        return {ids, again, savedIds, across, missing, added, panel, queried, noChart, byPlace, byIndex}
    },
    then({ids, again, savedIds, across, missing, added, panel, queried, noChart, byPlace, byIndex}) {
        ids.length == 2
        ids.every(id => /^c[0-9a-f]+$/.test(id))
        ids[0] != ids[1]
        again.length == 3
        again[0] == ids[0]
        again[1] == ids[1]
        again[2] != ids[0] && again[2] != ids[1]
        savedIds.join(",") == again.join(",")
        across.errors == ""
        across.out.chartType == "bar"
        across.out.chartTitle == "Across"
        across.fields.map(field => field.name).join(",") == "Label,Sequence"
        across.fields.map(field => field.type).join(",") == "string,number"
        Array.from(across.fields[0].values).length == 3
        across.fields[0].values[0] == "AT_ENTITY"
        across.out.live.kind == "calc"
        missing.errors.includes("no chart nosuch")
        !added.json.errors
        panel.visualization == "bar"
        panel.horizontal === true
        panel.title == "Across"
        panel.queries[0].parameters.chart == ids[0]
        panel.queries[0].parameters.range === undefined
        queried.map(field => field.name).join(",") == "Label,Sequence"
        String(noChart.json.errors).includes("no chart nosuch")
        byPlace.errors == ""
        byPlace.out.chartTitle == "Upright"
        byPlace.out.chartType == "column"
        byIndex.out.chartTitle == "Upright"
    },
})

// A workbook uploaded under a profile (plans/archive/IronCalc-DB2.md CG4.4): the workbook its sheets and formulas, an
// entity the profile offers its data sheet, filled as the author reads it; its formulas over the data (a table it did
// not have, a sheet it did not have) read those rows, and so does the saved document opened again. A workbook with a
// sheet of the data sheet's name is refused (its rows would stand below the data). A workbook alone opens for an author
// under the profile and is saved: one who authors under every profile (john.doe), and one who does under a profile of their
// own and only reads under this one, for whom that right counts there alone.
feature("a workbook uploaded under a profile is an author's document, over an offered entity or alone; an author under another profile is a reader here", {
    when() {
        const CALC = "org.moqui.calc.CalcServices."
        const ask = (verbNoun, parameters) => {
            const out = ec.service.sync().name(CALC + verbNoun).parameters(parameters).call() || {}
            const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {out, errors}
        }
        // an author's workbook made elsewhere: a Summary sheet whose formulas name the Enumeration data before it is there,
        // beside a sheet of other data, written as an xlsx
        const workbook = (entityName, formulas) => {
            const room = ask("open#CalcDocument", {source: {type: "entity", entityName}}).out.roomId
            ask("edit#CalcDocument", {roomId: room, ops: [{op: "renameSheet", sheet: 1, name: "Summary"}]
                .concat(formulas.map((value, at) => ({op: "input", sheet: 1, row: at + 1, column: 1, value})))})
            const bytes = ask("export#CalcDocument", {roomId: room}).out.contentBytes
            ask("close#CalcDocument", {roomId: room})
            return bytes
        }
        const own = workbook("moqui.basic.EnumerationType", ["=COUNTA(Enumeration[enumId])", "=COUNTA(Enumeration!A:A)-1"])
        const source = {type: "entity", entityName: "moqui.basic.Enumeration", conditions: {enumTypeId: "ArtifactType"}}
        const expected = ask("open#CalcDocument", {source})
        ask("close#CalcDocument", {roomId: expected.out.roomId})
        // through the screen's template, as calcUpload calls it: the file, the entity and the profile
        let binary = ""
        for (const byte of own) binary += String.fromCharCode(byte)
        const template = ec.resource.script("component://tools/template/CalcGrid.js")
        for (const [name, value] of [["file", uploadedFile("Summary book.xlsx", binary, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", true)],
            ["entityName", "moqui.basic.Enumeration"], ["conditionsJson", JSON.stringify({enumTypeId: "ArtifactType"})], ["profileId", PROFILE]])
            ec.context.put(name, value)
        const uploaded = template.upload()
        for (const name of ["file", "entityName", "conditionsJson", "profileId"]) ec.context.remove(name)
        const summary = room => {
            const sheet = Array.from(room.sheets || []).find(one => one.name == "Summary") || {index: -1}
            const block = ask("get#CalcCells", {roomId: room.roomId, profileId: PROFILE, sheet: sheet.index, row: 1, column: 1, width: 1, height: 2})
            const texts = block.errors ? [] : Array.from(JSON.parse(String(block.out.blockJson)).texts || [])
            return [1, 2].map(row => (texts.find(text => text.row === row) || {}).text || "")
        }
        const sheetNames = Array.from(uploaded.sheets || []).map(sheet => sheet.name + (sheet.data ? "*" : ""))
        const read = summary(uploaded)
        // saved, closed and opened again under the profile: the formulas still read the data
        const saved = ask("save#CalcDocument", {roomId: uploaded.roomId, profileId: PROFILE, definitionId: "spec-calcgrid-upload", title: "Uploaded summary", userGroupId: READERS})
        ask("close#CalcDocument", {roomId: saved.out.roomId})
        const again = ask("open#CalcDocument", {definitionId: "spec-calcgrid-upload", profileId: PROFILE})
        const readAgain = summary(again.out)
        ask("close#CalcDocument", {roomId: again.out.roomId})
        // and one over no data, shared the same way
        const typed = ask("open#CalcDocument", {blank: true}).out.roomId
        const input = value => [{op: "input", sheet: 0, row: 1, column: 1, value}]
        ask("edit#CalcDocument", {roomId: typed, ops: input("1000")})
        const shared = ask("save#CalcDocument", {roomId: typed, definitionId: "spec-calcgrid-shared", title: "Typed", userGroupId: READERS}).out
        // refused: a sheet of the data sheet's name, no source under a profile, a file that is not a workbook
        const named = ask("open#CalcDocument", {profileId: PROFILE, source, workbookBytes: workbook("moqui.basic.Enumeration", ["=1"]), workbookName: "named.xlsx"})
        const alone = ask("open#CalcDocument", {profileId: PROFILE, workbookBytes: own, workbookName: "alone.xlsx"})
        ask("close#CalcDocument", {roomId: alone.out.roomId})
        const garbage = ask("open#CalcDocument", {profileId: PROFILE, source, workbookBytes: new Uint8Array([80, 75, 3, 4, 1, 2, 3]), workbookName: "bad.xlsx"})
        ec.context.put("file", uploadedFile("none.xlsx", ""))
        const empty = template.upload()
        ec.context.remove("file")
        ec.message.clearErrors()
        // a reader under this profile who authors under their own, whatever artifact authorization is asked of the services
        const theirs = (verbNoun, parameters) => {
            const out = ec.service.sync().name(CALC + verbNoun).parameters(parameters).disableAuthz().call() || {}
            const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {out, errors}
        }
        ec.user.internalLoginUser(OUTSIDER)
        const reader = {held: theirs("get#CalcProfiles", {}).out}
        reader.refused = [
            theirs("open#CalcDocument", {profileId: PROFILE, workbookBytes: own, workbookName: "alone.xlsx"}),
            theirs("open#CalcDocument", {profileId: PROFILE, blank: true}),
            theirs("open#CalcDocument", {profileId: FILES, workbookLocation: "runtime://conf/MoquiDevConf.xml"})
        ].map(one => one.errors + (one.out.roomId || ""))
        const mine = theirs("open#CalcDocument", {profileId: FILES, workbookBytes: own, workbookName: "alone.xlsx"})
        reader.kept = theirs("save#CalcDocument", {roomId: mine.out.roomId, profileId: FILES, definitionId: "spec-calcgrid-alone", title: "Alone"})
        theirs("close#CalcDocument", {roomId: reader.kept.out.roomId})
        const back = theirs("open#CalcDocument", {definitionId: "spec-calcgrid-alone", profileId: FILES})
        reader.mayChange = [mine.out.canChange, back.out.canChange]
        reader.back = Array.from(back.out.sheets || []).map(sheet => sheet.name).join(",")
        reader.ownChange = theirs("edit#CalcDocument", {roomId: back.out.roomId, profileId: FILES, ops: input("mine")}).errors
        theirs("close#CalcDocument", {roomId: back.out.roomId})
        ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId: "spec-calcgrid-alone"}).disableAuthz().call()
        ec.message.clearErrors()
        reader.opened = {asValues: mine.out.asValues, lost: Array.from(mine.out.lost || []), leftOut: Array.from(mine.out.leftOut || [])}
        // a CSV is a workbook of one sheet, read in the process a stranger's file is
        const csv = theirs("open#CalcDocument", {profileId: FILES, workbookBytes: new Uint8Array(Array.from("id;cost\n007;1.50").map(char => char.charCodeAt(0))),
            workbookName: "ids.csv"}).out
        reader.csv = JSON.parse(theirs("get#CalcCells", {roomId: csv.roomId, profileId: FILES, sheet: 0, row: 2, column: 1, width: 2, height: 1}).out.blockJson).texts
            .map(cell => cell.text).concat(csv.sheets[0].name).join()
        theirs("close#CalcDocument", {roomId: csv.roomId})
        // the documents shared with them open under either profile, and they change them under neither: not the one over data
        // that their own profile does not offer, nor the one over no data, which is another's
        reader.changes = [["upload", PROFILE], ["upload", FILES], ["shared", FILES]].map(([name, profileId]) => {
            const {roomId, canChange, whyReadOnly} = theirs("open#CalcDocument", {definitionId: "spec-calcgrid-" + name, profileId}).out
            const answers = [`${!!roomId} ${canChange} ${whyReadOnly || ""}`].concat([["edit", {ops: input("theirs")}], ["revert", {}], ["save", {title: "Theirs"}]]
                .map(([verb, more]) => theirs(verb + "#CalcDocument", {roomId, profileId, ...more}).errors))
            theirs("close#CalcDocument", {roomId})
            return answers.join("; ")
        })
        assert.ok(ec.user.internalLoginUser("john.doe"))
        signedInAgo()
        reader.left = JSON.parse(ask("get#CalcCells", {roomId: shared.roomId, sheet: 0, row: 1, column: 1, width: 1, height: 1}).out.blockJson).texts[0].text
        ask("close#CalcDocument", {roomId: shared.roomId})
        for (const name of ["upload", "shared"]) ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId: "spec-calcgrid-" + name}).call()
        ec.message.clearErrors()
        return {expectedRows: (expected.out.sheets || [])[0].dataRows, uploaded, sheetNames, read, saved, again, readAgain, named, alone, garbage, empty, reader}
    },
    then({expectedRows, uploaded, sheetNames, read, saved, again, readAgain, named, alone, garbage, empty, reader}) {
        !uploaded.errors
        uploaded.title == "Summary book"
        sheetNames.join(",") == "EnumerationType,Summary,Enumeration*"
        expectedRows > 1
        read[0] == String(expectedRows)
        read[1] == String(expectedRows)
        saved.errors == ""
        readAgain[0] == String(expectedRows)
        named.errors.includes("sheet named Enumeration")
        !named.out.roomId
        alone.errors == ""
        !!alone.out.roomId
        reader.held.canAuthor === false
        // the one that offers nothing is last, whatever its id: with none chosen they read under the first
        Array.from(reader.held.profiles).map(held => held.profileId + " " + held.canAuthor).join() == PROFILE + " false," + FILES + " true"
        reader.refused.join("|") == "Not available|Not available|Not available"
        reader.kept.errors == ""
        reader.back == "EnumerationType,Summary"
        reader.csv == "007,1.50,ids"
        reader.opened.asValues === false
        reader.opened.lost.length + reader.opened.leftOut.length == 0
        reader.ownChange == ""
        // the room says so as it opens, and why to one who authors under that access
        reader.changes[0] == "true false ; Not available; Not available; Not available"
        reader.changes[1].startsWith("true false ") && reader.changes[1].split("only its authors change it").length == 5
        reader.changes[2].startsWith("true false ") && reader.changes[2].split("belongs to someone else").length == 5
        reader.mayChange.join() == "true,true" && again.out.canChange === true && !again.out.whyReadOnly
        reader.left == "1,000" || reader.left == "1000"
        !!garbage.errors
        !garbage.out.roomId
        !!empty.errors
    },
})

// A person opens a file that Assist may not open itself, one of a records drive here. No tool, transition or service of an
// agent reads or changes the sheet, whatever a request says of it, while the person works on. Saved as a document it is
// under that document's readers, as a file written from it is under the drive's.
feature("a sheet opened from a file that Assist may not open is refused to an agent, until its person saves it as a document", {
    when() {
        const page = "/apps/dashboards/CalcGrid", definitionId = "spec-calcgrid-records"
        const drives = {open: "SPEC_CALCGRID_OPEN", kept: "SPEC_CALCGRID_REC"}
        const admin = work => { const was = ec.artifactExecution.disableAuthz(); try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() } }
        const file = driveId => ec.resource.getLocationReference("dbresource://drive/spec/" + driveId + "/pay.csv")
        admin(() => {
            for (const [name, driveKindEnumId] of [["open", "RdkShared"], ["kept", "RdkRecords"]]) {
                ec.entity.makeValue("moqui.resource.ResourceDrive").setAll({driveId: drives[name], driveName: "Spec " + name, driveKindEnumId,
                    rootLocation: "dbresource://drive/spec/" + drives[name], ownerUserId: ec.user.userId, createdDate: ec.user.nowTimestamp}).create()
                file(drives[name]).putText("name,pay\nAna,4321\n")
            }
        })
        const openFile = (name, more) => dashboardsCall("calcOpenFile", {fileSource: JSON.stringify({kind: "drive", driveId: drives[name], path: "pay.csv"}), ...more}, "post").json
        const tool = (name, parameters, options) => { try { return JSON.stringify(agentTool(page, name, parameters, options)) } catch (e) { return String(e.message) } }
        const program = (transition, parameters) =>
            String(ec.screen.makeTest().agent().rootScreen("component://tools/screen/Dashboards.xml").render("CalcGrid/" + transition, parameters, null).output || "")
        // an agent's ways to a room: its tools, a document it is given, a screen it has open; one post of its own waits for the user
        // here, and is refused by the same look at the room (crates/moqui-calc/src/service_tests.rs)
        const asAgent = roomId => {
            const document = ec.service.sync().name("org.moqui.resource.DocumentServices.read#Document").parameters({source: {kind: "sheet", roomId}}).call()
            const cell = {roomId, sheet: 0, row: 2, column: 2, width: 1, height: 1, keptFromAgents: "false"}
            const told = [tool("sheet_read", {roomId}), tool("sheet_edit", {roomId, seq: 0, cells: [{range: "pay!C1", rows: [["x"]]}]}, {preview: true}),
                program("calcState", cell), program("calcCells", cell), program("calcContent", cell)]
            ec.message.clearErrors()
            return {document, told}
        }
        try {
            const open = openFile("open"), kept = openFile("kept", {keptFromAgents: "false"})
            // only too large for the document reader is no such file
            const large = withConf("resource-facade/document-reader@max-bytes", "4", () => openFile("open"))
            const seen = asAgent(open.roomId), refused = asAgent(kept.roomId), roomId = kept.roomId
            const opsJson = JSON.stringify([{op: "input", sheet: 0, row: 3, column: 1, value: "Bo"}])
            refused.told.push(tool("sheet_save", {roomId}, {preview: true}), program("calcExport", {roomId, json: "true"}))
            // the person's own work goes on
            const edited = dashboardsCall("calcEdit", {roomId, opsJson}, "post").json
            const own = Array.from(dashboardsCall("calcCells", {roomId, sheet: 0, row: 1, column: 1, width: 2, height: 3}).json.texts || []).map(text => text.text).join()
            const saved = ec.service.sync().name("org.moqui.calc.CalcServices.save#CalcDocument").parameters({roomId, definitionId, title: "Pay"}).call()
            const after = {state: dashboardsCall("calcState", {roomId: saved.roomId}).json, read: tool("sheet_read", {roomId: saved.roomId})}
            for (const one of [open.roomId, large.roomId, saved.roomId]) dashboardsCall("calcClose", {roomId: one}, "post")
            return {open, kept, large, seen, refused, edited, own, after}
        } finally {
            ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId}).disableAuthz().call()
            ec.message.clearErrors()
            admin(() => { for (const driveId of Object.values(drives)) { file(driveId).delete(); ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).deleteAll() } })
        }
    },
    then({open, kept, large, seen, refused, edited, own, after}) {
        open.keptFromAgents === false && large.keptFromAgents === false
        seen.told.filter(text => text.includes("not shared with AI")).length == 0 && seen.told[0].includes("4321") && !seen.document.reasonCode
        // the page is told, so that it tells Assist nothing of the sheet
        kept.keptFromAgents === true && edited.keptFromAgents === true
        refused.told.length == 7
        refused.told.filter(text => !text.includes("This sheet is not shared with AI")) == []
        refused.told.filter(text => /4321|Ana|pay.csv/.test(text)) == []
        refused.document.reasonCode == "unavailable" && !refused.document.result
        !edited.errors
        own == "name,pay,Ana,4321,Bo"
        after.state.keptFromAgents === false && after.read.includes("4321")
    },
})

// A saved document's overlay is held to what a data sheet may be when it opens, whatever wrote the definition: here one
// saved through save#Definition directly, its overlay holding a sheet of the data sheet's name with every Enumeration row
// while its data sheet reads only ArtifactType's. The planted rows are taken out, so the formulas over the data read the
// reader's rows alone (crates/moqui-calc/src/upload.rs saved_overlay). And a workbook uploaded alone under the Tools access
// opens as a workbook file does, not held to the 8 MB a document over a source stores.
feature("a saved overlay written without CalcGrid brings no row into a data sheet; a workbook alone is not held to a document's size", {
    when() {
        const CALC = "org.moqui.calc.CalcServices."
        const ask = (verbNoun, parameters) => {
            const out = ec.service.sync().name(CALC + verbNoun).parameters(parameters).call() || {}
            const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {out, errors}
        }
        // every Enumeration row, and a Summary over the sheet of that name, as a workbook file, then as a saved document
        // of plain sheets
        const all = ask("open#CalcDocument", {source: {type: "entity", entityName: "moqui.basic.Enumeration", columns: ["enumId", "enumTypeId"]}}).out
        ask("edit#CalcDocument", {roomId: all.roomId, ops: [{op: "addSheet"}, {op: "renameSheet", sheet: 1, name: "Summary"},
            {op: "input", sheet: 1, row: 1, column: 1, value: "=COUNTA(Enumeration!A:A)-1"}]})
        const bytes = ask("export#CalcDocument", {roomId: all.roomId}).out.contentBytes
        ask("close#CalcDocument", {roomId: all.roomId})
        const plain = ask("open#CalcDocument", {workbookBytes: bytes, workbookName: "all.xlsx"}).out
        const plantedRows = Array.from(plain.sheets || []).find(sheet => sheet.name == "Enumeration").rows
        // and a tab that only looks like it (a zero-width space), which no room of a document over the data would take
        ask("edit#CalcDocument", {roomId: plain.roomId, ops: [{op: "addSheet"}, {op: "renameSheet", sheet: 2, name: "Enumeration\u200b"}]})
        const definitionId = "spec-calcgrid-planted"
        ask("save#CalcDocument", {roomId: plain.roomId, definitionId, title: "Planted"})
        ask("close#CalcDocument", {roomId: plain.roomId})
        // the body made to say that sheet is the data sheet of ArtifactType's rows, saved as any definition is
        const definition = (ec.service.sync().name(REPORT + "get#Definition").parameters({definitionId}).call() || {}).definition
        definition.body.dataSheets = [{name: "Enumeration", source: {type: "entity", entityName: "moqui.basic.Enumeration", conditions: {enumTypeId: "ArtifactType"}},
            columns: ["enumId", "enumTypeId"]}]
        ec.service.sync().name(REPORT + "save#Definition").parameters({definition, note: "a data sheet over the planted sheet"}).call()
        const resaved = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        const opened = ask("open#CalcDocument", {definitionId})
        const sheets = Array.from(opened.out.sheets || [])
        const sheetNames = sheets.map(sheet => sheet.name)
        // in the room of that document, no sheet is renamed like the data sheet
        const lookalikeRename = ask("edit#CalcDocument", {roomId: opened.out.roomId, ops: [{op: "renameSheet", sheet: sheetNames.indexOf("Summary"), name: "enumeration "}]})
        // nor is a data sheet's column made too narrow to see
        const dataIndex = (sheets.find(sheet => sheet.data) || {}).index
        const narrowed = ask("edit#CalcDocument", {roomId: opened.out.roomId, ops: [{op: "width", sheet: dataIndex, column: 1, width: 0}]})
        const narrowest = (Array.from(narrowed.out.sheets || []).find(sheet => sheet.data) || {widths: [0]}).widths[0]
        const summary = sheets.find(sheet => sheet.name == "Summary") || {index: -1}, data = sheets.find(sheet => sheet.data) || {}
        const block = ask("get#CalcCells", {roomId: opened.out.roomId, sheet: summary.index, row: 1, column: 1, width: 1, height: 1})
        const counted = (Array.from(block.errors ? [] : JSON.parse(String(block.out.blockJson)).texts || [])[0] || {}).text
        ask("close#CalcDocument", {roomId: opened.out.roomId})
        ec.service.sync().name(REPORT + "delete#Definition").parameters({definitionId}).call()
        ec.message.clearErrors()
        // a workbook of over 8 MB without its data (2,000 distinct texts of 4,500 characters): alone it opens, over a source
        // it is refused as a document would be at its save
        const filler = "x".repeat(4500)
        const big = ask("open#CalcDocument", {source: {type: "entity", entityName: "moqui.basic.EnumerationType"}}).out
        const ops = [{op: "addSheet"}, {op: "renameSheet", sheet: 1, name: "Texts"}]
        for (let at = 0; at < 1998; at++) ops.push({op: "input", sheet: 1, row: at + 1, column: 1, value: at + filler})
        const filled = ask("edit#CalcDocument", {roomId: big.roomId, ops})
        const bigBytes = ask("export#CalcDocument", {roomId: big.roomId}).out.contentBytes
        ask("close#CalcDocument", {roomId: big.roomId})
        const alone = ask("open#CalcDocument", {workbookBytes: bigBytes, workbookName: "big.xlsx"})
        if (alone.out.roomId) ask("close#CalcDocument", {roomId: alone.out.roomId})
        const over = ask("open#CalcDocument", {workbookBytes: bigBytes, workbookName: "big.xlsx", source: {type: "entity", entityName: "moqui.basic.Enumeration"}})
        if (over.out.roomId) ask("close#CalcDocument", {roomId: over.out.roomId})
        return {plantedRows, resaved, opened: opened.errors, sheetNames, lookalikeRename: lookalikeRename.errors, narrowed: narrowed.errors, narrowest,
            dataRows: data.dataRows, dataName: data.name,
            counted, filled: filled.errors, alone, over}
    },
    then({plantedRows, resaved, opened, sheetNames, lookalikeRename, narrowed, narrowest, dataRows, dataName, counted, filled, alone, over}) {
        resaved == ""
        opened == ""
        dataName == "Enumeration"
        plantedRows > dataRows + 1
        counted == String(dataRows)
        sheetNames.includes("Enumeration (renamed)")
        !sheetNames.some(name => name == "Enumeration\u200b")
        lookalikeRename.includes("is a data sheet's name")
        narrowed == ""
        narrowest >= 20
        filled == ""
        alone.errors == ""
        !!alone.out.roomId
        over.errors.includes("a document stores at most 8 MB")
    },
})

// The room of a saved document is the room of one scope: a member whose scope changed (here the time zone, part of the
// scope's fingerprint) reads no rows of theirs into it and leaves it, so the view opens the document again in the room
// of their scope. A viewport read checks it (cached a minute, and read again after the room's rows were), a refresh
// always, and a report's frame leaves it and reads the document in theirs (SEC-TLS-94).
feature("a member whose scope changed leaves a saved document's room: on a viewport read, a refresh and a frame", {
    when() {
        const zone = ec.user.timeZone
        const other = zone === "Pacific/Auckland" ? "America/Denver" : "Pacific/Auckland"
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source)}, "post")
        const saved = call("calcSave", {roomId: opened.json.roomId, title: "Scoped", definitionId: "spec-calcgrid-scope"}, "post")
        const first = saved.json.roomId
        const cells = roomId => call("calcCells", {roomId, sheet: 0, row: 1, column: 1, width: 1, height: 1})
        const open = () => call("calcOpen", {definitionId: "spec-calcgrid-scope"}, "post")
        const out = {saved, first}
        try {
            // the saved room's rows were read again at the save: the next read checks the reader's scope
            ec.user.setTimeZone(other)
            out.polled = cells(first)
            out.reopened = open()
            out.inScope = cells(out.reopened.json.roomId)
            // a refresh checks it whatever the viewport's check found
            ec.user.setTimeZone(zone)
            out.refreshed = call("calcRefresh", {roomId: out.reopened.json.roomId}, "post")
            ec.user.setTimeZone(other)
            const again = open()
            cells(again.json.roomId)
            ec.user.setTimeZone(zone)
            const framed = ec.service.sync().name("org.moqui.calc.CalcServices.get#CalcFrame")
                .parameters({definitionId: "spec-calcgrid-scope", range: "Enumeration!A1:A2"}).call() || {}
            ec.message.clearErrors()
            out.framed = JSON.stringify(framed.frame || {})
            ec.user.setTimeZone(other)
            out.afterFrame = cells(again.json.roomId)
        } finally {
            ec.user.setTimeZone(zone)
        }
        call("calcDelete", {definitionId: "spec-calcgrid-scope"}, "post")
        ec.message.clearErrors()
        return out
    },
    then({saved, first, polled, reopened, inScope, refreshed, framed, afterFrame}) {
        !saved.json.errors
        String(first).startsWith("d")
        polled.json.reasonCodes.includes("ROOM_GONE")
        !reopened.json.errors
        reopened.json.roomId != first
        !inScope.json.errors
        refreshed.json.reasonCodes.includes("ROOM_GONE")
        framed.includes('"name":"enumId"')
        // back in the scope of the room it left: the frame's leaving is why it is gone
        afterFrame.json.reasonCodes.includes("ROOM_GONE")
    },
})

// A document is opened only by one who may read it, and what they opened follows the share as it is now: when the owner
// takes the share away, or a member leaves the group it is shared with, the other person's open room answers their next
// edit, read and frame by sending them to open it again, which is refused; their edit is not made, and the owner's room
// and cells are as they were (DASH-UI-008).
feature("a share taken away ends the other person's open editing and frames at once, and the owner's cells stay", {
    when() {
        const opened = call("calcOpen", {sourceJson: JSON.stringify(source), columnsJson: JSON.stringify(["enumId"])}, "post")
        call("calcEdit", {roomId: opened.json.roomId, opsJson: JSON.stringify([{op: "addSheet"}, {op: "renameSheet", sheet: 1, name: "Notes"},
            {op: "input", sheet: 1, row: 1, column: 1, value: "Shared range"}, {op: "input", sheet: 1, row: 2, column: 1, value: "saved value"}])}, "post")
        const definitionId = "spec-calcgrid-revoke"
        const share = (roomId, userGroupId) => call("calcSave", {roomId, userGroupId, definitionId, title: "Revoked"}, "post")
        const saved = share(opened.json.roomId, SHARE_GROUP)
        const owner = saved.json.roomId
        const text = (cells, row) => (Array.from(cells.json.texts || []).find(cell => cell.row === row && cell.column === 1) || {}).text || ""
        const cells = roomId => call("calcCells", {roomId, sheet: 1, row: 1, column: 1, width: 1, height: 3})
        const frame = () => {
            const out = ec.service.sync().name("org.moqui.calc.CalcServices.get#CalcFrame").parameters({definitionId, range: "Notes!A1:A2"}).call() || {}
            const read = {frame: JSON.stringify(out.frame || null), errors: ec.message.getErrorsString()}
            ec.message.clearErrors()
            return read
        }
        const asPeer = body => {
            ec.user.internalLoginUser(PEER)
            try {
                return body()
            } finally {
                ec.message.clearErrors()
                assert.ok(ec.user.internalLoginUser("john.doe"))
            }
        }
        const out = {saved, owner}
        // a dashboard of the other person's with the range on it: rendered, its range panel's refusal is that panel's
        const board = "spec-calcgrid-revoke-board"
        const render = () => {
            const out = ec.service.sync().name("org.moqui.report.ReportServices.render#Dashboard").parameters({definitionId: board}).call() || {}
            const panel = ((out.dashboard || {}).panels || {})["calc-" + definitionId] || {}
            const read = {rendered: !!out.dashboard, panel: JSON.stringify(panel), errors: ec.message.getErrorsString()}
            ec.message.clearErrors()
            return read
        }
        // shared: the other person opens it, reads the range and edits it
        out.before = asPeer(() => {
            const room = call("calcOpen", {definitionId}, "post")
            ec.service.sync().name("org.moqui.report.ReportServices.save#Definition").parameters({definition: {id: board, type: "dashboard", title: "Revoked board", body: {panels: {}}}}).call()
            const panel = dashboardsCall("calcAddPanel", {definitionId, dashboardId: board, range: "Notes!A1:A2", visualization: "table"}, "post")
            return {room, frame: frame(), panel, board: render(),
                edit: call("calcEdit", {roomId: room.json.roomId, opsJson: JSON.stringify([{op: "input", sheet: 1, row: 3, column: 1, value: "second editor"}])}, "post")}
        })
        // the owner takes the share away: the open room's next edit is refused, and so are an open and a frame
        out.unshared = share(owner, "")
        out.after = asPeer(() => ({
            edit: call("calcEdit", {roomId: out.before.room.json.roomId, opsJson: JSON.stringify([{op: "input", sheet: 1, row: 2, column: 1, value: "stale write"}])}, "post"),
            open: call("calcOpen", {definitionId}, "post"), frame: frame(), board: render()}))
        // shared again and opened, then the person leaves the group: a mounted range's next read is refused, and the room left
        share(owner, SHARE_GROUP)
        out.reopened = asPeer(() => call("calcOpen", {definitionId}, "post"))
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", SHARE_GROUP).condition("userId", PEER_ID).deleteAll()
        ec.artifactExecution.enableAuthz()
        out.left = asPeer(() => ({frame: frame(), cells: cells(out.reopened.json.roomId)}))
        // the owner's room answers, with the saved cell and the edit made while it was shared
        const mine = cells(owner)
        out.mine = {errors: mine.json.errors, saved: text(mine, 2), second: text(mine, 3)}
        call("calcDelete", {definitionId}, "post")
        asPeer(() => ec.service.sync().name("org.moqui.report.ReportServices.delete#Definition").parameters({definitionId: board}).call())
        ec.message.clearErrors()
        return out
    },
    then({saved, owner, before, unshared, after, reopened, left, mine}) {
        !before.panel.json.errors
        before.board.rendered
        before.board.panel.includes("saved value")
        // the panel names the room its view follows to read it again when the document changes
        JSON.parse(before.board.panel).live[0].kind == "calc"
        String(JSON.parse(before.board.panel).live[0].room).startsWith("d")
        // the board is drawn; its range panel says it may not be read, and the page has no error of it
        after.board.rendered
        !after.board.panel.includes("saved value")
        after.board.panel.includes("may not read definition")
        JSON.parse(after.board.panel).live.length == 0
        after.board.errors == ""
        !saved.json.errors
        String(owner).startsWith("d")
        !before.room.json.errors
        before.frame.frame.includes("saved value")
        !before.edit.json.errors
        !unshared.json.errors
        after.edit.json.reasonCodes.includes("ROOM_GONE")
        String(after.open.json.errors).includes("may not read definition")
        after.frame.frame == "null"
        after.frame.errors.includes("may not read definition")
        !reopened.json.errors
        left.frame.frame == "null"
        left.frame.errors.includes("may not read definition")
        left.cells.json.reasonCodes.includes("ROOM_GONE")
        !mine.errors
        mine.saved == "saved value"
        mine.second == "second editor"
    },
})
