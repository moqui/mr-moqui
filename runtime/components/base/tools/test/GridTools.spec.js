// What Assist's tools on the data grid do (template/GridTools.js, the agent-tools of Tools/Data/Grid.xml), run as a user
// runs them: rows read with their stamps, a save told before it is made and refused when it is stale or of rows the user
// has changed in their grid and not saved. What an agent may not read is tested in crates/moqui-tools (grid_save_tests.rs).
// Run: ./moq test tools --spec GridTools
const page = "/apps/tools/Data/Grid"
const KIND = "moqui.basic.EnumerationType"
const tool = (name, parameters, options) => { try { return agentTool(page, name, parameters, options) } catch (e) { return {refused: String(e.message)} } }
const lib = () => ec.resource.script("component://tools/template/GridTools.js")
// the script on its own, with what a page of the user's would show
const attempt = work => {
    const was = ec.artifactExecution.disableAuthz()
    try { return work() } catch (e) { return String(e.message) } finally { if (!was) ec.artifactExecution.enableAuthz() }
}

spec({
    setupSpec() { login("john.doe") },
    cleanupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.basic.Enumeration").condition("enumTypeId", "in", ["SpecGridA", "SpecGridB"]).deleteAll()
        ec.entity.find(KIND).condition("enumTypeId", "in", ["SpecGridA", "SpecGridB"]).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("rows are read, and a save of them is told, made, and refused when it is stale or not the agent's to take", {
    when() {
        const offered = agentTools(page)
        const creates = [{fields: {enumTypeId: "SpecGridA", description: "First"}}, {fields: {enumTypeId: "SpecGridB", description: "Second"}}]
        const told = tool("grid_save", {entity: KIND, creates}, {preview: true})
        const made = tool("grid_save", {entity: KIND, creates})
        const filter = [{field: "enumTypeId", type: "starts", value: "SpecGrid"}]
        const read = tool("grid_read", {entity: KIND, filter, sort: [{field: "enumTypeId", dir: "desc"}]})
        const total = tool("grid_count", {entity: KIND, filter})
        const [b, a] = read.rows || []
        const pk = {enumTypeId: "SpecGridA"}
        const updates = [{pk, stamp: a._stamp, fields: {description: "First of all"}}]
        const change = tool("grid_save", {entity: KIND, updates}, {preview: true})
        // the user's grid holds a change of that row, of another one, and of more than its page can say
        const held = (unsavedRows, entity = KIND) => attempt(() => lib().previewSave({entity: KIND, updates}, {entity, unsavedChanges: "2", unsavedRows}).words)
        const unsaved = [held("enumTypeId=SpecGridB enumTypeId=SpecGridA"), held("enumTypeId=SpecGridB"), held("enumTypeId=SpecGridB …"), held("enumTypeId=SpecGridA", "moqui.basic.Enumeration")]
        const saved = tool("grid_save", {entity: KIND, updates})
        const stale = tool("grid_save", {entity: KIND, updates}, {preview: true}).refused
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue("moqui.basic.Enumeration").setAll({enumId: "SpecGridOne", enumTypeId: "SpecGridB"}).create()
        ec.artifactExecution.enableAuthz()
        const remove = {entity: KIND, deletes: [{pk: {enumTypeId: "SpecGridB"}, stamp: b._stamp}]}
        const removal = tool("grid_save", remove, {preview: true})
        const refused = {
            secret: tool("grid_read", {entity: "moqui.security.UserGroupMember"}).refused, filter: tool("grid_read", {entity: KIND, filter: [{field: "enumTypeId", type: "sql", value: "x"}]}).refused,
            none: tool("grid_save", {entity: KIND}, {preview: true}).refused, field: tool("grid_save", {entity: KIND, creates: [{fields: {nope: "x"}}]}, {preview: true}).refused
        }
        // a value is shown as it will be stored, and one that would be stored as another is refused, with a key that is there
        const typed = fields => tool("grid_save", {entity: "moqui.basic.Uom", creates: [{fields: {uomId: "SpecGridU", ...fields}}]}, {preview: true})
        const values = {right: typed({fractionDigits: "2"}), whole: typed({fractionDigits: "1.5"}).refused, number: typed({fractionDigits: "1,5"}).refused}
        const again = tool("grid_save", {entity: KIND, creates: [creates[0]]}, {preview: true}).refused
        // what is lost comes first, and a row whose values have no room is named by its key
        const many = tool("grid_save", {entity: KIND, deletes: remove.deletes, creates: Array.from({length: 45}, (_, i) => ({fields: {enumTypeId: `SpecGridN${i}`, description: "New"}}))}, {preview: true})
        const untold = p => tool("grid_save", {entity: KIND, ...p}, {untold: true}).join()
        const more = [untold({creates: [{fields: {enumTypeId: "SpecGridC", description: "Third"}}]}), untold({updates: [{pk, stamp: tool("grid_read", {entity: KIND, filter}).rows.find(row => row.enumTypeId === "SpecGridA")._stamp, fields: {description: "Again"}}], deletes: remove.deletes}),
            untold({creates: [{fields: {enumTypeId: "SpecGridC", description: "Long ".repeat(20)}}], deletes: remove.deletes}), untold({creates: Array.from({length: 45}, (_, i) => ({fields: {enumTypeId: `SpecGridN${i}`, description: `New kind ${i}`}}))})]
        return {more, many, values, again, offered, told, made, read, total, change, unsaved, saved, stale, removal, refused}
    },
    then(r) {
        r.offered.tools.map(t => t.name).join() === "grid_read,grid_count,grid_save,sheet_read,sheet_edit,sheet_save" && r.offered.size <= 4000
        r.told === `Adds 2 rows of ${KIND}:\n  SpecGridA: description "First"\n  SpecGridB: description "Second"`
        r.made.created === 2
        // an ordinary save is told whole; a value that is cut is not, nor are rows told by their key
        r.more.join(" | ") === " |  | creates | creates"
        r.many.startsWith("Deletes 1 row of ") && r.many.includes('SpecGridB: description "Second"') && r.many.includes("6 more, whose values are not told here: ") && Array.from({length: 45}, (_, i) => `SpecGridN${i}`).every(key => r.many.includes(key))
        r.values.right.includes('fractionDigits "2"') && r.values.whole.includes("not a whole number") && r.values.number.includes("not a number") && r.again.includes("there already")
        r.read.rows.map(row => row.enumTypeId).join() === "SpecGridB,SpecGridA" && r.read.columns[0] === "enumTypeId (text, key)" && r.total.count === 2
        r.change === `Changes 1 row of ${KIND}:\n  SpecGridA: description from "First" to "First of all"`
        r.unsaved[0].includes("2 changes in the grid that they have not saved, also of SpecGridA") && r.unsaved[1] === r.change && r.unsaved[2].includes("perhaps of SpecGridA") && r.unsaved[3] === r.change
        r.saved.updated === 1
        r.stale.includes("changed or removed by someone else")
        r.removal.includes('SpecGridB: description "Second"') && r.removal.includes("Rows that refer to it keep the database from deleting it: 1 row of moqui.basic.Enumeration.")
        r.refused.secret.includes("not available") && r.refused.filter.includes("filter 1") && r.refused.none.includes("Nothing to save") && r.refused.field.includes("nope is not a field")
    }
})
