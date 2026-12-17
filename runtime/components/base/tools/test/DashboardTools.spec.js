// What Assist's tools on a dashboard do (template/DashboardTools.js, the agent-tools of Dashboards/Dashboard.xml) and how
// panels are placed (framework ReportServices.change#DashboardPanels, DashboardPanels.js), which the screen's own panel
// menu uses too: a change is the owner's, told before it is made, saved as one version and taken back but for what was
// changed since. Run: ./moq test tools --spec DashboardTools
const REPORT = "org.moqui.report.ReportServices."
const BOARD = "spec-dashboard-tools", LIBRARY = "spec-dashboard-tools-panel"
const page = "/apps/dashboards/Dashboard?definitionId=" + BOARD + "&var-level=ERROR"
const {change, places, setBack, same} = ec.resource.script("component://framework/service/org/moqui/report/DashboardPanels.js")
const call = (name, parameters) => {
    const out = ec.service.sync().name(REPORT + name).parameters(parameters).call() || {}
    const error = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return {...out, error}
}
const tool = (name, parameters, options) => { try { return agentTool(page, name, parameters, options) } catch (e) { return {refused: String(e.message)} } }
const refusal = work => { try { work(); return "made" } catch (e) { return String(e.message) } }
const stored = () => call("get#Definition", {definitionId: BOARD}).definition

spec({
    setupSpec() {
        login("john.doe")
        call("save#Definition", {definition: {id: LIBRARY, type: "panel", title: "Spec library panel", body: {title: "Spec library panel", visualization: "text", text: "From the library"}}})
        call("save#Definition", {definition: {id: BOARD, type: "dashboard", title: "Spec board", body: {
            variables: [{name: "level", label: "Level", kind: "custom", options: ["INFO", "ERROR"], includeAll: true}, {name: "shop", kind: "custom", field: "shopId", options: ["A"], default: "A"}],
            panels: {notes: {title: "Notes", visualization: "text", text: "Level ${level}"}, more: {title: "More", visualization: "text", text: "More"}},
            layout: {type: "rows", items: [{title: "Top", layout: {type: "autoGrid", items: [{panelId: "notes"}, "more"]}}, {title: "Grid", layout: {type: "grid", items: []}}]}}}})
    },
    cleanupSpec() {
        login("john.doe")
        for (const definitionId of [BOARD, LIBRARY]) call("delete#Definition", {definitionId})
    }
})

feature("panels are placed beside another, in a row and in a grid, where what stands there goes below", {
    expect() {
        const body = {panels: {a: {title: "A"}, b: {title: "B"}, c: {title: "C"}}, layout: {type: "grid", items: [{panelId: "a", x: 0, y: 0, w: 12, h: 1}, {panelId: "b", x: 12, y: 0, w: 12, h: 2}, {panelId: "c", x: 0, y: 1, w: 12, h: 1}]}}
        const moved = change(body, [{do: "place", id: "c", before: "a"}])
        Object.entries(places(moved.body)).sort().join() === "a,x 0 y 1 w 12 h 1,b,x 12 y 0 w 12 h 2,c,x 0 y 0 w 12 h 1"
        body.layout.items[2].y === 1
        places(change(body, [{do: "add", panel: {title: "New one"}, w: 24}]).body)["new-one"] === "x 0 y 2 w 24 h 1"
        places(change(body, [{do: "place", id: "a", x: 12, y: 1}]).body).b === "x 12 y 2 w 12 h 2"
        places(change({panels: {a: {}, b: {}, c: {}}}, [{do: "place", id: "c", after: "a"}]).body).c === "number 2"
        change(body, [{do: "copy", id: "a"}]).done[0].id === "a-copy"
        refusal(() => change(body, [{do: "place", id: "a", x: 20, w: 12}])).includes("24 columns")
        refusal(() => change(body, [{do: "add", id: "a", panel: {}}])).includes("already") && refusal(() => change(body, [{do: "remove", id: "z"}])).includes('no panel "z"')
        refusal(() => change({panels: {a: {}}}, [{do: "place", id: "a", x: 1}])).includes("places in a grid")
        // set back: a panel changed since stays, one taken out comes back where it was
        const after = change(body, [{do: "add", id: "n", panel: {title: "N"}}, {do: "remove", id: "a"}]).body
        same(setBack(after, body, after).body, body)
        const theirs = {...after, panels: {...after.panels, n: {title: "Theirs"}}}
        setBack(theirs, body, after).left.join() === "n" && setBack(theirs, body, after).body.panels.a.title === "A" && places(setBack(theirs, body, after).body).a === "x 0 y 0 w 12 h 1"
    }
})

feature("a panel that stands in tabs or rows by itself is copied beside itself, placed and taken out", {
    when() {
        const on = type => ({panels: {a: {title: "A"}, b: {title: "B"}, c: {title: "C"}}, layout: {type, items: [{title: "First", panelId: "a"}, "b", {title: "More", layout: {type: "autoGrid", items: ["c"]}}]}})
        return Object.fromEntries(["tabs", "rows"].map(type => [type, {
            copied: change(on(type), [{do: "copy", id: "a", newId: "a2"}]).body, copiedText: change(on(type), [{do: "copy", id: "b", newId: "b2"}]).body.layout.items.length,
            removed: change(on(type), [{do: "remove", id: "a"}, {do: "remove", id: "b"}]).body, placed: change(on(type), [{do: "place", id: "c", before: "b"}]).body.layout.items, where: places(on(type)).b}]))
    },
    then(r) {
        ["tabs", "rows"].every(type => {
            const {copied, copiedText, removed, placed, where} = r[type]
            return JSON.stringify(copied.layout.items.slice(0, 3)) === '[{"title":"First","panelId":"a"},{"title":"First (copy)","panelId":"a2"},"b"]' && copied.panels.a2.title === "A (copy)" && copiedText === 4
                && Object.keys(removed.panels).join() === "c" && removed.layout.items.length === 1 && removed.layout.items[0].title === "More"
                && placed[1].panelId === "c" && placed[2] === "b" && placed[3].layout.items.length === 0 && where === "number 2"
        })
    }
})

feature("a dashboard's tools read what the page shows, change its panels as one version and take that back", {
    when() {
        const offered = agentTools(page)
        const read = tool("dashboard_read", {})
        const changes = [{do: "add", section: "Grid", panel: {library: LIBRARY}}, {do: "copy", id: "notes"}, {do: "place", id: "more", before: "notes"}]
        const told = tool("dashboard_change", {changes}, {preview: true}), version = stored().version
        const made = tool("dashboard_change", {changes}, {inverse: true})
        const after = stored()
        // the owner gives the copy another title before it is taken back
        const body = JSON.parse(JSON.stringify(after.body))
        body.panels["notes-copy"].title = "Mine now"
        call("save#Definition", {definition: {...after, body}})
        const back = tool("dashboard_change", {changes}, {takeBack: made.inverse}), last = stored()
        const errors = {title: "Errors by service", show: "bar", dataset: "otel_logs", groupBy: ["service.name"], filters: [{field: "severity_text", op: "=", value: "ERROR"}, {field: "timestamp", op: "<", value: "now-1h"}]}
        const query = tool("dashboard_change", {changes: [{do: "add", before: "notes", panel: errors}, {do: "add", panel: {title: "Newest", dataset: "otel_logs", columns: ["severity_text", "body"]}}]}, {preview: true})
        const long = {...errors, filters: [{field: "body", op: "=", value: "Long ".repeat(20)}]}
        const more = [changes, [{do: "add", before: "notes", panel: errors}], [{do: "add", panel: long}], [{do: "add", panel: {...errors, columns: ["severity_text"], show: "table"}}]].map(changes => tool("dashboard_change", {changes}, {untold: true}).join())
        const fields = tool("dashboard_read", {dataset: "otel_logs"}).fields
        const filtered = tool("dashboard_filter", {values: {level: "INFO"}, since: "now-1d"})
        const bad = {
            panel: {changes: [{do: "remove", id: "none"}]}, dataset: {changes: [{do: "add", panel: {title: "x", dataset: "nowhere"}}]}, title: {changes: [{do: "add", panel: {dataset: "otel_logs"}}]}, none: {changes: []}}
        const refused = Object.fromEntries(Object.entries(bad).map(([name, p]) => [name, tool("dashboard_change", p, {preview: true}).refused || "told"]))
        refused.option = tool("dashboard_filter", {values: {level: "LOUD"}}).refused
        refused.variable = tool("dashboard_filter", {values: {none: "x"}}).refused
        const shipped = (() => { try { agentTool("/apps/dashboards/Dashboard?definitionId=monitor-overview", "dashboard_change", {changes: [{do: "copy", id: "errors"}]}, {preview: true}) } catch (e) { return String(e.message) } })()
        const readers = ec.service.sync().name(REPORT + "get#DefinitionReaders").parameters({documentId: BOARD}).disableAuthz().call()
        const other = parallel(1, (n, a) => {
            ec.user.internalLoginUser("joe@public.com")
            try {
                const out = ec.service.sync().name("org.moqui.report.ReportServices.get#DefinitionReaders").parameters({documentId: a}).disableAuthz().call() || {}
                const error = ec.message.hasError()
                ec.message.clearErrors()
                return {title: out.title || null, error}
            } catch (e) { ec.message.clearErrors(); return {title: null, error: true} }
        }, BOARD, {transaction: false})[0]
        return {more, offered, read, told, version, made, after, back, last, query, fields, filtered, refused, shipped, readers, other}
    },
    then(r) {
        r.offered.tools.map(t => t.name).join() === "dashboard_read,dashboard_change,dashboard_filter" && r.offered.size <= 4000
        r.read.panels.map(p => p.id).sort().join() === "more,notes" && r.read.panels.find(p => p.id === "more").place === 'in "Top", number 2'
        r.read.variables[0].value === "ERROR" && r.read.variables[0].options.join() === "$__all,INFO,ERROR" && r.read.datasets.some(one => one.startsWith("otel_logs:"))
        r.told === 'Adds the library panel "Spec library panel". It goes in "Grid".\nCopies the panel "Notes" (notes).\nPlaces the panel "More" (more) before "notes".\nIt is saved as a new version of the dashboard.'
        // an ordinary change is told whole; a value that is cut, and one that the panel does not go by, are not
        r.more.join(" | ") === " |  | changes | changes"
        r.version === 1 && r.made.value.version === 2 && r.after.version === 2
        r.made.value.done[0].id === "spec-dashboard-tools-panel" && r.made.value.done[0].place === 'in "Grid", x 0 y 0 w 12 h 1'
        r.after.body.layout.items[0].layout.items.map(item => item.panelId || item).join() === "more,notes,notes-copy"
        r.back.left === 1 && Object.keys(r.last.body.panels).sort().join() === "more,notes,notes-copy" && r.last.body.panels["notes-copy"].title === "Mine now"
        String(r.query.refused || r.query).startsWith('Adds "Errors by service" (bar): the count of otel_logs by service.name, where severity_text = ERROR and timestamp < now-1h. Not narrowed by the dashboard\'s shop, which its records do not have. It goes before "notes".\nAdds "Newest" (table): the records of otel_logs, with severity_text, body.')
        r.fields.some(field => field.startsWith("service.name: "))
        r.filtered.screen === "/apps/dashboards/Dashboard?definitionId=spec-dashboard-tools&from=now-1d&thru=now&var-level=INFO&var-shop=A"
        r.refused.panel.includes('no panel "none"') && r.refused.dataset.includes("dataset") && r.refused.title.includes("no title") && r.refused.none.includes("cannot be empty")
        r.refused.option.includes('no value "LOUD"') && r.refused.variable.includes('no variable "none"')
        r.shipped.includes("comes with the application")
        r.readers.readers === "only you" && r.readers.title === "Spec board"
        r.other.title === null && r.other.error === true
    }
})
