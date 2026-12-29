// A search dataset's query as a CalcGrid data sheet (plans/archive/IronCalc-DB2.md CG5.5; docs/tools/Database.md,
// CalcGrid and access profiles; crates/moqui-calc/src/dataset.rs), through org.moqui.calc.CalcServices as a screen
// would call them, with authorization on: a profile that offers a dataset reads its documents as the reader, under the
// dataset's own row filter (the framework's ReportUserGroups policy: the documents whose enumCode is one of the
// reader's groups), so two readers of other groups read other rows and are of other scopes and rooms of one document; a
// new document keeps its sheet's columns (the dataset's declared fields), and a window with no document is a sheet of
// its header; a dataset made by a service, one the profile does not offer, and under a scoped profile one whose policy
// filters no row are refused; the New dialog's listing offers the dataset. Run: ./moq test tools --spec CalcGridDataset
const CALC = "org.moqui.calc.CalcServices."
const R = "org.moqui.report.ReportServices."
const PROFILE = "cgds"
const range = {from: "now-1d", thru: "now+1d"}
const users = {ann: {userId: "CGDS_ANN", username: "cgds.ann", groups: ["CGDS_READERS", "CGDS_A"]},
    otto: {userId: "CGDS_OTTO", username: "cgds.otto", groups: ["CGDS_READERS", "CGDS_B"]}}

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!wasDisabled) ec.artifactExecution.enableAuthz() }
}
function make(entityName, fields) {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
// a CalcServices call as a reader with authorization on: its out-parameters and its error text
function as(user, verbNoun, parameters) {
    ec.user.internalLoginUser(users[user].username)
    ec.artifactExecution.enableAuthz()
    try {
        const out = ec.service.sync().name(CALC + verbNoun).parameters(Object.assign({profileId: PROFILE}, parameters)).call() || {}
        const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return {out, errors}
    } finally {
        assert.ok(ec.user.internalLoginUser("john.doe"))
    }
}
const source = (datasetId) => ({type: "dataset", datasetId, query: range})
// the texts of a room's data sheet, from the cells the service answers
function texts(user, roomId) {
    const cells = as(user, "get#CalcCells", {roomId, sheet: 0, row: 1, column: 1, width: 10, height: 10})
    return cells.errors ? [] : Array.from(JSON.parse(String(cells.out.blockJson)).texts || []).map((text) => String(text.text))
}

spec({
    stepwise: true,
    setupSpec() { login("john.doe") },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.artifactExecution.enableAuthz()
    }
})

feature("three documents of two groups, two readers of a group each, a profile offering a dataset over them", {
    when() {
        sys(() => {
            const from = new Date(Date.now() - 60000)
            make("moqui.basic.EnumerationType", {enumTypeId: "CgdsFixture", description: "CalcGrid dataset spec"})
            make("moqui.entity.document.DataDocument", {dataDocumentId: "CgdsFixture", indexName: "cgds_fixture", documentName: "CgdsFixture",
                primaryEntityName: "moqui.basic.Enumeration"})
            for (const [fieldSeqId, fieldPath] of [["01", "enumId"], ["02", "enumCode"], ["03", "description"]])
                make("moqui.entity.document.DataDocumentField", {dataDocumentId: "CgdsFixture", fieldSeqId, fieldPath})
            for (const userGroupId of ["CGDS_READERS", "CGDS_A", "CGDS_B"])
                make("moqui.security.UserGroup", {userGroupId, description: "CalcGrid dataset spec " + userGroupId})
            make("moqui.entity.document.DataDocumentUserGroup", {dataDocumentId: "CgdsFixture", userGroupId: "CGDS_READERS"})
            for (const user of Object.values(users)) {
                make("moqui.security.UserAccount", {userId: user.userId, username: user.username, userFullName: user.username, disabled: "N"})
                for (const userGroupId of user.groups) make("moqui.security.UserGroupMember", {userGroupId, userId: user.userId, fromDate: from})
            }
            const grant = (artifactGroupId, names, authzTypeEnumId, authzActionEnumId, inheritAuthz) => {
                make("moqui.security.ArtifactGroup", {artifactGroupId, description: "CalcGrid dataset spec"})
                for (const artifactName of names)
                    make("moqui.security.ArtifactGroupMember", {artifactGroupId, artifactName, artifactTypeEnumId: "AT_SERVICE", nameIsPattern: "N",
                        inheritAuthz: inheritAuthz && artifactName.startsWith("org.moqui.calc.profile.") ? "Y" : "N"})
                make("moqui.security.ArtifactAuthz", {artifactAuthzId: artifactGroupId, artifactGroupId, userGroupId: "CGDS_READERS",
                    authzTypeEnumId, authzActionEnumId})
            }
            // CalcGrid, authoring, the report operations a dataset sheet calls as its reader, the datasets' own grants
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: "CGDS_GRID", artifactGroupId: "CALC_GRID", userGroupId: "CGDS_READERS",
                authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: "CGDS_AUTHOR", artifactGroupId: "CALC_GRID_AUTHOR", userGroupId: "CGDS_READERS",
                authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL"})
            grant("CGDS_REPORT", ["run#Query", "get#DatasetScope", "list#Datasets", "get#Dataset", "get#Definition", "check#DefinitionRead",
                "save#Definition", "delete#Definition"].map((name) => R + name), "AUTHZT_ALLOW", "AUTHZA_ALL")
            grant("CGDS_DATASETS", ["cgds-rows", "cgds-other", "cgds-open", "calcgrid"].map((id) => "org.moqui.report.dataset." + id), "AUTHZT_ALLOW", "AUTHZA_VIEW")
            // the profile: unscoped (no filter set), offering the dataset and the service dataset calcgrid, not cgds-other
            grant("CGDS_PROFILE", ["org.moqui.calc.profile." + PROFILE, "org.moqui.calc.dataset.cgds-rows", "org.moqui.calc.dataset.calcgrid"],
                "AUTHZT_ALWAYS", "AUTHZA_VIEW", true)
            // a scoped profile (its grant has a filter set) offering the dataset and one whose policy filters no row
            make("moqui.security.EntityFilterSet", {entityFilterSetId: "CGDS_SET", description: "CalcGrid dataset spec"})
            make("moqui.security.EntityFilter", {entityFilterId: "CGDS_SET_1", entityFilterSetId: "CGDS_SET", entityName: "moqui.basic.Enumeration",
                filterMap: "({enumTypeId: 'CgdsFixture'})"})
            grant("CGDS_SCOPED", ["org.moqui.calc.profile.cgdsscoped", "org.moqui.calc.dataset.cgds-rows", "org.moqui.calc.dataset.cgds-open"],
                "AUTHZT_ALWAYS", "AUTHZA_VIEW", true)
            make("moqui.security.ArtifactAuthzFilter", {artifactAuthzId: "CGDS_SCOPED", entityFilterSetId: "CGDS_SET"})
            for (const [enumId, enumCode] of [["CGDS_1", "CGDS_A"], ["CGDS_2", "CGDS_A"], ["CGDS_3", "CGDS_B"]])
                make("moqui.basic.Enumeration", {enumId, enumTypeId: "CgdsFixture", enumCode, description: "Document " + enumId})
        })
        const policy = {documentType: "CgdsFixture", timeField: "_timestamp", rowFilterService: R + "get#UserGroupRowFilter",
            rowFilterParameters: {groupField: "enumCode"}}
        for (const id of ["cgds-rows", "cgds-other"])
            call(R + "save#Definition", {definition: {id, type: "dataset", title: id, userGroupId: "CGDS_READERS", body: policy}})
        call(R + "save#Definition", {definition: {id: "cgds-open", type: "dataset", title: "cgds-open", userGroupId: "CGDS_READERS",
            body: {documentType: "CgdsFixture", timeField: "_timestamp"}}})
        const indexed = sys(() => ec.search.indexDocuments(["CGDS_1", "CGDS_2", "CGDS_3"].map((enumId) => ({_type: "CgdsFixture", _id: enumId, enumId,
            enumCode: enumId === "CGDS_3" ? "CGDS_B" : "CGDS_A", description: "Document " + enumId}))))
        return {indexed}
    },
    then({indexed}) {
        indexed == 3
    },
})

feature("each reader's data sheet holds the documents of their groups; their scopes and rooms of one document differ", {
    when() {
        const ann = as("ann", "open#CalcDocument", {source: source("cgds-rows")})
        const annTexts = texts("ann", ann.out.roomId)
        const saved = as("ann", "save#CalcDocument", {roomId: ann.out.roomId, definitionId: "cgds-doc", title: "Dataset rows", userGroupId: "CGDS_READERS"})
        // the columns its first read found are the saved document's
        ec.user.internalLoginUser(users.ann.username)
        let stored = []
        try {
            stored = Array.from(call(R + "get#Definition", {definitionId: "cgds-doc"}).definition.body.dataSheets[0].columns || [])
        } finally { assert.ok(ec.user.internalLoginUser("john.doe")) }
        as("ann", "close#CalcDocument", {roomId: ann.out.roomId})
        const annDoc = as("ann", "open#CalcDocument", {definitionId: "cgds-doc"})
        const ottoDoc = as("otto", "open#CalcDocument", {definitionId: "cgds-doc"})
        const ottoTexts = texts("otto", ottoDoc.out.roomId)
        const scope = (user) => as(user, "get#CalcScope", {definitionId: "cgds-doc"}).out.scope
        const scopes = {ann: scope("ann"), otto: scope("otto")}
        for (const [user, opened] of [["ann", annDoc], ["otto", ottoDoc]]) as(user, "close#CalcDocument", {roomId: opened.out.roomId})
        // the document is its author's to delete
        ec.user.internalLoginUser(users.ann.username)
        try {
            call(R + "delete#Definition", {definitionId: "cgds-doc"})
        } finally {
            assert.ok(ec.user.internalLoginUser("john.doe"))
        }
        const sheet = (ann.out.sheets || [])[0] || {}
        return {ann, annTexts, saved, stored, annDoc, ottoDoc, ottoTexts, scopes, sheet}
    },
    then({ann, annTexts, saved, stored, annDoc, ottoDoc, ottoTexts, scopes, sheet}) {
        ann.errors == ""
        sheet.name == "cgds-rows"
        sheet.dataRows == 2
        annTexts.includes("CGDS_1")
        annTexts.includes("CGDS_2")
        !annTexts.includes("CGDS_3")
        annTexts.includes("enumCode")
        !annTexts.includes("_id")
        saved.errors == ""
        stored.join(",") == "description,enumCode,enumId"
        annDoc.errors == ""
        ottoDoc.errors == ""
        ottoTexts.includes("CGDS_3")
        !ottoTexts.includes("CGDS_1")
        !!scopes.ann
        scopes.ann != scopes.otto
        annDoc.out.roomId != ottoDoc.out.roomId
    },
})

feature("a window with no document is a sheet of its header", {
    when() {
        const empty = as("ann", "open#CalcDocument", {source: {type: "dataset", datasetId: "cgds-rows", query: {from: "now-3y", thru: "now-2y"}}})
        const header = empty.out.roomId ? texts("ann", empty.out.roomId) : []
        if (empty.out.roomId) as("ann", "close#CalcDocument", {roomId: empty.out.roomId})
        return {empty, header, sheet: (empty.out.sheets || [])[0] || {}}
    },
    then({empty, header, sheet}) {
        empty.errors == ""
        sheet.dataRows == 0
        header.join(",") == "description,enumCode,enumId"
    },
})

feature("a dataset made by a service, one the profile does not offer and under a scoped profile one that filters no row are refused; the listing offers the dataset", {
    when() {
        const service = as("ann", "open#CalcDocument", {source: source("calcgrid")})
        const other = as("ann", "open#CalcDocument", {source: source("cgds-other")})
        const open = as("ann", "open#CalcDocument", {profileId: "cgdsscoped", source: source("cgds-open")})
        const scoped = as("ann", "open#CalcDocument", {profileId: "cgdsscoped", source: source("cgds-rows")})
        if (scoped.out.roomId) as("ann", "close#CalcDocument", {profileId: "cgdsscoped", roomId: scoped.out.roomId})
        const listed = as("ann", "find#CalcEntities", {term: "cgds"})
        return {service, other, open, scoped, datasetIds: Array.from(listed.out.datasets || []).map((found) => found.datasetId)}
    },
    then({service, other, open, scoped, datasetIds}) {
        service.errors.includes("a dataset made by a service is not a data sheet's source")
        !service.out.roomId
        other.errors.includes("Not available")
        !other.out.roomId
        open.errors.includes("Not available")
        !open.out.roomId
        scoped.errors == ""
        !!scoped.out.roomId
        datasetIds.join(",") == "cgds-rows"
    },
})
