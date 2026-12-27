/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What the Requirements screens (plans/archive/Dev-HEMP.md §4, §5: screen/DevAide/Requirements/**) make of the HEMP
// services' answers (HempServices.xml, src/hemp/): the component picker and the head every screen shows (the file it
// edits with its Text link, read only and why, the help link), the story editor's rows, a story as prose and as a
// numbered outline with its detailed stories, the read views of the actors, the business case and an experience story,
// and the choices of the pickers. A write goes through write(), which shows a save's problems as a warning; the
// services check the tier and refuse what they refuse. It holds no state.

const S = "org.moqui.devaide.HempServices."
const DEV = "/qapps/dev/"
const STORIES = DEV + "Requirements/Stories/"
const MAX_DEPTH = 12
const MAX_CHOICES = 30

const hemp = () => ec.resource.script("component://dev-aide/service/org/moqui/devaide/Hemp.js")

// noun is a service of HempServices (get#HempStory), or one of another file by its whole name (HempArtifactServices').
function call(noun, parameters) {
    return (
        ec.service
            .sync()
            .name(noun.includes(".") ? noun : S + noun)
            .parameters(parameters || {})
            .call() || {}
    )
}

// A read whose refusal (a story not there, no site component) is shown on the screen, not raised: its answer with error,
// the refusal's text or "".
function read(noun, parameters) {
    ec.message.pushErrors()
    const out = call(noun, parameters)
    const error = ec.message.hasError() ? String(ec.message.getErrorsString() || "").trim() : ""
    ec.message.clearErrors()
    ec.message.popErrors()
    return Object.assign({}, out, {error})
}

// The commits that name each activity of a story (H21: VcsServices.get#ActivityCommits, every root's history read by
// whole Activity: lines), by activity reference; none when they cannot be read. A list for the rows: it changes no state.
function commitsOf(story) {
    if (!story) return {commits: {}, truncated: false}
    ec.message.pushErrors()
    const out = ec.service.sync().name("org.moqui.devaide.VcsServices.get#ActivityCommits").parameters({story}).call() || {}
    ec.message.clearErrors()
    ec.message.popErrors()
    return {commits: out.commits || {}, truncated: !!out.truncated}
}

// A problem of a save as a line: its file and line, and its message.
function problemText(problem) {
    // the file its line is in: for a link that a change broke, that is another file than the one changed (problem.file)
    const file = String(problem.path || problem.file || "").replace(/^.*\/components\/[^/]+\//, "")
    const where = file ? file + (problem.line ? ":" + problem.line : "") : ""
    return (where ? where + ": " : "") + (problem.message || problem.rule || "")
}

// A write: the service's answer, with its problems (the first three, and how many more) and a restart it waits for shown
// as warnings. A link that is changed since is no problem of the save: the screens mark it. A refusal is the service's
// error, which the transition's error response shows.
function write(noun, parameters) {
    const out = call(noun, parameters)
    if (ec.message.hasError()) {
        // a write given the hash a screen read, which may show the file as it was still
        if (String(ec.message.getErrorsString() || "").includes("changed since it was read"))
            ec.message.addMessage(
                "Someone saved a change to it first: load the page again if it does not show it, then make your change again",
                "warning"
            )
        return out
    }
    const problems = (out.problems || []).filter(problem => problem.rule !== "hemp.changed")
    if (problems.length) {
        const lines = problems.slice(0, 3).map(problemText)
        if (problems.length > 3) lines.push("and " + (problems.length - 3) + " more (Problems in the Workspace)")
        ec.message.addMessage("Saved, with problems: " + lines.join("; "), "warning")
    }
    if (out.restart) ec.message.addMessage("The change takes effect when the server restarts (Overview)", "warning")
    return out
}

// What a drag in an ordered list posts, written (place#HempItem): the item put in the file name of the directory dir. A
// tree says what the item goes under (parentId); a story's lanes say its actor, and leave the rest to the row before.
function place(dir, name, {component, rootId, hash, itemId, parentId, previousSiblingId, actor}) {
    const file = String(name || "")
    const values = {
        component,
        rootId,
        path: file.startsWith(dir + "/") ? file : dir + "/" + file,
        hash: hash || "",
        itemId: itemId || "",
        previousSiblingId: previousSiblingId || ""
    }
    if (parentId !== undefined) values.parentId = parentId || ""
    if (actor !== undefined) values.actor = actor || ""
    return write("place#HempItem", values)
}

// A text cut to its first words, for a confirmation that names its record.
function brief(text) {
    const plain = String(text || "")
        .trim()
        .replace(/\s+/g, " ")
    return plain.length > 60 ? plain.slice(0, 57).replace(/\s+\S*$/, "") + "..." : plain
}

// Ids posted as a list, or as text separated by commas or spaces; empty ones and a new row's left out.
function ids(value) {
    if (value == null) return []
    const list = Array.isArray(value)
        ? value
        : String(value)
              .replace(/^\[|\]$/g, "")
              .split(/[\s,]+/)
    return list.map(item => String(item == null ? "" : item).trim()).filter(item => item && item !== "null")
}

// The activities of ids: a break's or a period's key (@b2, @4) is no activity.
function activityIds(value) {
    return ids(value).filter(id => !id.startsWith("@"))
}

// The actors posted by the actor drop-down, as the services take them: ids separated by spaces.
function actorsText(value) {
    return ids(value).join(" ")
}

function workspaceUrl(rootId, path) {
    return rootId && path ? DEV + "Workspace?rootId=" + encodeURIComponent(rootId) + "&path=" + encodeURIComponent(path) : ""
}

// A step's result by the last runs of the specs (src/hemp/results.rs) for a row: the outcome in words with its color and
// icon (never the color alone), when it ran with whose run it was and what differs ("older than the spec", "an agent's
// copy"), the first line of a failure or why it did not run, and the link to the feature in its spec.
const OUTCOMES = {
    passed: {color: "positive", icon: "sym_o_check_circle"},
    failed: {color: "negative", icon: "sym_o_cancel"},
    ignored: {color: "grey-7", icon: "sym_o_block"},
    notRun: {color: "grey-7", icon: "sym_o_schedule"}
}
// A date and time of a HEMP file (UTC) as the user reads it, in their time zone; a text that is no date stays as it is.
function dateText(date) {
    const at = date ? new Date(date) : null
    return at && !isNaN(at.getTime()) ? ec.l10n.format(at, "yyyy-MM-dd HH:mm") : date || ""
}
function stepResult(result, rootId, specPath) {
    const found = result || {}
    const shown = OUTCOMES[found.outcome] || {}
    const url = specPath ? workspaceUrl(rootId, specPath) : ""
    return {
        resultText: shown.color ? found.outcomeText : "",
        resultColor: shown.color || "grey-7",
        resultIcon: shown.icon || "",
        // what tells an agent's run from its copy first: the terminal cuts the line to its column
        resultWhen: [found.note || "", dateText(found.date)].filter(Boolean).join(", "),
        resultLine: found.line || "",
        resultBy: found.moqui ? "Ran by moqui " + found.moqui : "",
        featureName: found.feature || "",
        featureUrl: url && found.specLine ? url + "&line=" + found.specLine : url
    }
}

// The commands that run the specs of a scenario, one for those that the same command runs.
function specCommands(specs) {
    const names = {}
    for (const spec of specs || []) {
        const [how, name] = String(spec.command || "").split(" --spec ")
        if (name) (names[how] = names[how] || []).push(name)
    }
    return Object.keys(names).map(how => how + " --spec " + names[how].join(","))
}

// The component picker (§4, D18): a choice for each set, the components with a hemp/ set and the site components, a
// set in a root that is not indexed (a worktree) as its own choice; and the set shown, the one asked for, else the site
// component, else the first. The rule for the root everywhere: the choice of a worktree's set is its component and root
// id (component@rootId, which this takes apart), a link to a story carries the root id of the set it is in, and an
// empty root id is the component's indexed set, as the services read it.
function picker(component, rootId) {
    const found = read("get#HempComponents", {})
    const components = found.components || []
    let asked = String(component || "")
    let root = String(rootId || "")
    const at = asked.indexOf("@")
    if (at > 0) {
        root = asked.slice(at + 1)
        asked = asked.slice(0, at)
    }
    const shown = asked || found.siteComponent || (components[0] ? components[0].component : "")
    const valueOf = entry => (entry.indexed ? entry.component : entry.component + "@" + entry.rootId)
    const options = []
    for (const entry of components) {
        const value = valueOf(entry)
        if (options.some(option => option.value === value)) continue
        const notes = [entry.site ? "site" : "", entry.readOnly ? "read only" : ""].filter(note => note)
        options.push({value, label: entry.label + (notes.length ? " (" + notes.join(", ") + ")" : "")})
    }
    const current = components.find(entry => entry.component === shown && root && entry.rootId === root)
    const value = current ? valueOf(current) : shown
    if (value && !options.some(option => option.value === value)) options.unshift({value, label: shown})
    return {components, options, component: shown, rootId: root, value, error: found.error}
}

// The head of a screen: the component picker, the file it edits (answer.path, else file under the set's hemp/) with its
// Text link to the Workspace, whether it is read only and why, and the help link of its artifact.
function head(pick, answer, file, artifact) {
    const found = answer || {}
    const component = found.component || pick.component
    const rootId = found.rootId || pick.rootId
    const entry =
        pick.components.find(item => item.component === component && item.rootId === rootId) ||
        pick.components.find(item => item.component === component) ||
        {}
    const path = found.path || (file && entry.path ? entry.path + "/" + file : "")
    const actualRoot = rootId || entry.rootId || ""
    // a directory (story/) is shown, not opened
    const isFile = !!path && !path.endsWith("/")
    return {
        component,
        rootId: actualRoot,
        options: pick.options,
        value: pick.value,
        readOnly: !!found.readOnly,
        readOnlyReason: found.readOnlyReason || "",
        path,
        fileUrl: isFile ? workspaceUrl(actualRoot, path) : "",
        error: found.error || pick.error || "",
        help: hemp().help(artifact) || {title: "", url: "", text: ""}
    }
}

// Stories › Find's rows from get#HempStoryTree (H18): each story indented by its depth under the high-level activity
// that reached it, with its Edit, View and Text links (Text to its file in the Workspace), and a note for one that is
// upstream, not there, in a component not loaded, shown above already, or a loop.
function treeRows(tree, pick) {
    return (tree.stories || []).map(story => {
        const entry =
            pick.components.find(item => item.component === story.component && item.rootId === story.rootId) ||
            pick.components.find(item => item.component === story.component) ||
            {}
        const open = !story.missing && !story.notLoaded
        const notes = []
        if (story.upstream) notes.push("upstream")
        if (story.missing) notes.push("not there")
        if (story.notLoaded) notes.push("its component is not loaded")
        if (story.repeated) notes.push("shown above")
        if (story.loop) notes.push("a loop: it leads back to a story above it")
        return Object.assign({}, story, {
            titleText: (story.depth ? " ".repeat(story.depth) + "↳ " : "") + (story.title || story.name),
            reachedText: story.activity || "",
            kindText: story.kind === "time-flow" ? "Time flow" : "Story",
            noteText: notes.join(", "),
            editUrl: open ? storyUrl(story.reference, story.component, "Edit", story.rootId) : "",
            viewUrl: open ? storyUrl(story.reference, story.component, "View", story.rootId) : "",
            textUrl: open && entry.path ? workspaceUrl(story.rootId || entry.rootId, entry.path + "/" + story.path + ".xml") : ""
        })
    })
}

// A story reference (my-site:story/Name, story/Name or Name) as its component and name.
function storyOf(reference, component) {
    const text = String(reference || "").replace(/#.*$/, "")
    const colon = text.indexOf(":")
    const owner = colon > 0 ? text.slice(0, colon) : component
    const path = colon > 0 ? text.slice(colon + 1) : text
    return {component: owner || "", story: path.replace(/^story\//, "")}
}

// The set a picker's choice names (picker): component@rootId, else a component, read in the root of the set shown
// (component, rootId) when it is that component, else in its indexed set; none chosen is the set shown.
function setOf(choice, component, rootId) {
    const text = String(choice || "")
    const at = text.indexOf("@")
    if (at > 0) return {component: text.slice(0, at), rootId: text.slice(at + 1)}
    const owner = text || String(component || "")
    return {component: owner, rootId: owner === String(component || "") ? String(rootId || "") : ""}
}

// The url of a story's Edit or View: rootId is the root of the set of component, the one the reference is read in; a
// story of another component carries none, its indexed set. An activity's reference (story/Name#id) opens the editor at
// that activity (its onlyActivity parameter: the row and its alternate flows, with Show every row).
function storyUrl(reference, component, screen, rootId) {
    const target = storyOf(reference, component)
    const root = target.component === component && rootId ? "&rootId=" + encodeURIComponent(rootId) : ""
    const hash = String(reference || "").indexOf("#")
    const activity = hash >= 0 ? String(reference).slice(hash + 1) : ""
    return (
        STORIES +
        (screen || "Edit") +
        "?component=" +
        encodeURIComponent(target.component) +
        root +
        "&story=" +
        encodeURIComponent(target.story) +
        (activity ? "&onlyActivity=" + encodeURIComponent(activity) : "")
    )
}

// The rows of the story editor (editorRows) narrowed to one activity, `activity` its id, and its alternate flows below
// it, each keeping its number: {rows, text}, text saying which (or that the story has no such activity).
function activityRows(rows, activity) {
    const at = rows.findIndex(row => row.rowKind === "activity" && row.id === activity)
    if (at < 0) return {rows: [], text: "The story has no activity " + activity + "."}
    const depth = rows[at].depth || 0
    const kept = [rows[at]]
    for (const row of rows.slice(at + 1)) {
        if (row.rowKind !== "activity" || (row.depth || 0) <= depth) break
        kept.push(row)
    }
    return {
        rows: kept,
        text: "Only activity " + rows[at].number + (kept.length > 1 ? " and its alternate flows" : "") + ": rows are added, pasted and dragged with no filter."
    }
}

// An actor's id as a story of component writes it: without the component when it is its own.
function ownId(id, component) {
    return id.startsWith(component + ":") ? id.slice(component.length + 1) : id
}

// "A, B and C"
function joined(names) {
    return names.length > 1 ? names.slice(0, -1).join(", ") + " and " + names[names.length - 1] : names.join("")
}

// What a story's row that is no activity says: in the lanes a line across them.
function lineText(row) {
    if (row.kind === "break") return ec.l10n.localize("(paragraph break)")
    if (row.kind === "period") return ec.resource.expand("Period: ${period}", null, {period: row.period})
    return row.kind === "supporting" ? ec.resource.expand("Supporting document: ${text}", null, {text: row.text}) : ""
}

// The pages that document a design of component (its documents links: docs/Packing.md, or component://my-app/docs/Packing.md
// for another's), as {name, url}: a page of its own opens in the Workspace, another's in the Artifact Browser.
function pageLinks(pages, component, rootId) {
    const own = "component://" + component + "/"
    const path = (pages || []).length ? componentPath(component, rootId) : ""
    return (pages || []).map(page => {
        const file = String(page).startsWith(own) ? String(page).slice(own.length) : String(page)
        return {name: file.replace(/^component:\/\//, ""), url: builtUrl("file", file, rootId, path)}
    })
}

// The numbers of a story's activities by row key (or id): 1, 2 in the primary flow, 1a, 1b in the alternate flow after 1.
function rowNumbers(rows) {
    const numbers = new Map()
    let number = 0
    let alternate = 0
    for (const row of rows || []) {
        if (row.kind && row.kind !== "activity") continue
        if (row.depth) alternate++
        else {
            number++
            alternate = 0
        }
        numbers.set(row.key || row.id, row.depth ? number + String.fromCharCode(96 + Math.min(alternate, 26)) : String(number))
    }
    return numbers
}

// The story editor's rows (§5, H34) from get#HempStory: each row as the service gives it with its number in the primary
// flow (of the whole story, which is whole when answer is filtered), the alternate flow it is in, its detailed story's
// link, its derived state when the answer has one (state, stateText), and whether it is edited in the row; then, unless
// read only or filtered, the new row in which an activity is added at the end (of the last period of a time flow).
function editorRows(answer, editable, filtered, commits, whole) {
    const rows = []
    const numbers = rowNumbers((whole || answer).rows)
    let lastPeriod = ""
    let periodKey = ""
    const names = new Map((answer.actors || []).map(actor => [actor.id, actor.name]))
    const primary = new Set((answer.rows || []).filter(row => row.kind === "activity" && !row.depth).map(row => row.id))
    for (const row of answer.rows || []) {
        const out = Object.assign({}, row)
        out.rowKind = row.kind
        if (row.kind === "period") {
            lastPeriod = row.period
            periodKey = row.key
        }
        // the row it is under as a tree: a period, or the activity its alternate flow follows
        out.parentKey = row.kind === "period" ? "" : row.depth && primary.has(row.after) ? row.after : periodKey
        out.number = numbers.get(row.key) || ""
        out.flowText = row.depth ? "alternate flow" : ""
        out.editable = !!editable && row.kind === "activity" && !row.removed
        out.primary = row.kind === "activity" && !row.depth && !row.removed
        // a multiple drop-down's value: the ids separated by commas
        out.actorIds = ids(row.actors).join(",")
        const detail = row.detailReference ? storyOf(row.detailReference, answer.component) : null
        out.detailUrl = detail ? storyUrl(row.detailReference, answer.component, "Edit", answer.rootId) : ""
        out.detailText = detail ? detail.story + (detail.component !== answer.component ? " (" + detail.component + ")" : "") : ""
        out.stateLabel = row.stateText || row.state || ""
        out.activityReference = row.kind === "activity" && row.id ? answer.reference + "#" + row.id : ""
        // Trace: the Artifact Browser on the activity, its sides by flow (plans/archive/Dev-HEMP.md §6)
        out.traceUrl = out.activityReference
            ? DEV + "Artifacts/Browse?artifactId=" + encodeURIComponent("activity:" + out.activityReference)
            : ""
        // the commits naming it (H21): a count, their list in a dialog
        const named = (out.activityReference && commits && commits[out.activityReference]) || []
        out.commitCount = named.length
        out.commitsText = named.length ? named.length + (named.length === 1 ? " commit" : " commits") : ""
        out.briefText = brief(row.text)
        // the row's key as a dialog id may hold it (@b2 is a break's)
        out.domKey = String(row.key || "").replace(/[^A-Za-z0-9]/g, "_")
        // as a step of the story's lanes: its first actor is its lane, and any other row is a line across them
        const actors = ids(row.actors).map(id => ownId(id, answer.component))
        const nameOf = id => names.get(id) || names.get(answer.component + ":" + id) || id
        out.laneActor = actors[0] || ""
        out.laneName = actors.length ? nameOf(actors[0]) : ""
        out.withActors = joined(actors.slice(1).map(nameOf))
        const when = String(row.condition || "").replace(/[\s,]+$/, "")
        out.stepText = row.kind === "activity" ? (when ? when + ", " : "") + (row.action || "") : ""
        out.lineText = lineText(row)
        out.changedText = row.changed ? ec.resource.expand("Changed since (${changed})", null, {changed: row.changed}) : ""
        out.next = (row.leads || []).map(lead => ({id: lead.key, style: lead.alternate ? "dotted" : ""}))
        out.pageLinks = pageLinks(row.pages, answer.component, answer.rootId)
        rows.push(out)
    }
    const children = new Map()
    rows.forEach(row => children.set(row.parentKey, (children.get(row.parentKey) || 0) + 1))
    rows.forEach(row => (row.childCount = (row.key && children.get(row.key)) || 0))
    if (editable && !filtered)
        rows.push({key: "", domKey: "new", kind: "new", rowKind: "new", period: lastPeriod, editable: true, actorIds: ""})
    return rows
}

// The states the rows show, for the state filter: each state once with its text, the one asked for kept.
function stateOptions(rows, asked) {
    const options = []
    for (const row of rows) {
        if (!row.state || options.some(option => option.value === row.state)) continue
        options.push({value: row.state, label: row.stateText || row.state})
    }
    if (asked && !options.some(option => option.value === asked)) options.unshift({value: asked, label: asked})
    return options
}

// ---------------------------------------------------------------------------------------------------------------------
// A story as prose and as a numbered outline (Stories › View).

// Text for a markdown link's label.
function label(text) {
    return String(text || "").replace(/[[\]]/g, m => (m === "[" ? "(" : ")"))
}

// The detailed stories under a story to any depth, depth first in the order their high-level activities come, each once:
// [{reference, depth, answer}] (an answer with error for one not there or not loaded).
function detailedStories(main) {
    const out = []
    const visited = new Set([main.reference])
    const walk = (answer, depth) => {
        if (depth > MAX_DEPTH) return
        for (const row of answer.rows || []) {
            if (row.kind !== "activity" || row.removed || !row.detailReference) continue
            const reference = String(row.detailReference).replace(/#.*$/, "")
            if (visited.has(reference)) continue
            visited.add(reference)
            const target = storyOf(reference, answer.component)
            const rootId = target.component === answer.component ? answer.rootId : ""
            const detail = read("get#HempStory", {component: target.component, rootId, story: target.story})
            out.push({reference, depth, answer: detail})
            if (!detail.error) walk(detail, depth + 1)
        }
    }
    walk(main, 1)
    return out
}

// A story's prose: its paragraphs (a break or a period starts one, and an alternate flow is a paragraph of its own, as
// the book keeps it next to the primary flow), each sentence as markdown, a high-level activity in bold linking its
// detailed story (on this page when shown, else its own View); and the same as print blocks.
function prose(answer, linkOf) {
    const blocks = []
    let parts = []
    let depth = 0
    const flush = () => {
        if (parts.length) blocks.push({kind: "paragraph", parts})
        parts = []
    }
    for (const row of answer.rows || []) {
        if (row.kind === "activity" && (row.depth || 0) !== depth) {
            flush()
            depth = row.depth || 0
        }
        if (row.kind === "break") flush()
        else if (row.kind === "period") {
            flush()
            blocks.push({kind: "heading", text: row.period})
        } else if (row.kind === "activity" && !row.removed && row.text) {
            const high = !!row.detailReference
            parts.push({
                text: row.text,
                strong: high,
                markdown: high ? "**[" + label(row.text) + "](" + linkOf(row.detailReference, answer) + ")**" : row.sentence
            })
        }
    }
    flush()
    const markdown = blocks.map(block =>
        block.kind === "heading" ? "#### " + block.text : block.parts.map(part => part.markdown).join(" ")
    )
    return {blocks, markdown: markdown.join("\n\n")}
}

// A story's numbered outline: an activity of the primary flow numbered in order (1, 2), an alternate flow's after it
// (2a), a period as a heading; with shown, a high-level activity's detailed story numbered under it (2.1, 2.1.3).
function outline(answer, prefix, shown, lines, visited) {
    let number = 0
    let alternate = 0
    for (const row of answer.rows || []) {
        if (row.kind === "period") lines.push({kind: "heading", number: "", text: row.period, level: prefix.split(".").length})
        if (row.kind !== "activity" || row.removed || !row.text) continue
        if (row.depth) alternate++
        else {
            number++
            alternate = 0
        }
        const numbered = prefix + number + (row.depth ? String.fromCharCode(96 + Math.min(alternate, 26)) : "")
        lines.push({kind: "line", number: numbered, text: row.text, markdown: row.sentence, level: prefix.split(".").length})
        const reference = row.detailReference ? String(row.detailReference).replace(/#.*$/, "") : ""
        const detail = reference && shown[reference]
        if (detail && !detail.error && !visited.has(reference) && prefix.split(".").length <= MAX_DEPTH) {
            visited.add(reference)
            outline(detail, numbered + ".", shown, lines, visited)
            visited.delete(reference)
        }
    }
    return lines
}

// Stories › View of the story: its title, the prose and the outline as markdown for the page and as blocks for the print,
// and its detailed stories (when shown), each under a heading with its own prose, which a high-level activity's link goes
// to (the id m-markdown gives the heading, Book.js's slug of its words).
function storyView(component, rootId, story, showDetails) {
    const main = read("get#HempStory", {component, rootId, story})
    if (main.error) return {error: main.error, answer: main}
    const book = ec.resource.script("component://dev-aide/service/org/moqui/devaide/Book.js")
    const details = showDetails ? detailedStories(main) : []
    const shownBy = {}
    const anchorOf = {}
    const used = new Set()
    const headed = details.map(detail => {
        const target = storyOf(detail.reference, component)
        const title = detail.answer.error ? target.story : detail.answer.title || target.story
        const heading = title + (target.component !== component ? " (" + target.component + ")" : "")
        let id = book.HEADING_PREFIX + book.slug(heading)
        while (used.has(id)) id += "-1"
        used.add(id)
        shownBy[detail.reference] = detail.answer
        anchorOf[detail.reference] = id
        return {detail, title, heading}
    })
    const linkOf = (reference, owner) => {
        const plain = String(reference).replace(/#.*$/, "")
        return anchorOf[plain] && !shownBy[plain].error
            ? "#" + anchorOf[plain]
            : storyUrl(plain, owner.component, "View", owner.rootId)
    }
    const mainProse = prose(main, linkOf)
    const detailBlocks = headed.map(({detail, title, heading}) => {
        const written = detail.answer.error ? null : prose(detail.answer, linkOf)
        const text = written ? written.markdown || "No activities yet." : "Not available: " + detail.answer.error
        return {
            title,
            heading,
            markdown: text,
            blocks: written ? written.blocks : [{kind: "paragraph", parts: [{text, strong: false}]}]
        }
    })
    const proseMarkdown = [mainProse.markdown || "No activities yet."]
        .concat(detailBlocks.length ? ["---", "## Detailed stories"] : [])
        .concat(detailBlocks.map(block => "### " + block.heading + "\n\n" + block.markdown))
        .join("\n\n")
    const lines = outline(main, "", shownBy, [], new Set([main.reference]))
    const outlineMarkdown = lines.length
        ? lines
              .map(line => (line.kind === "heading" ? "#### " + line.text : "**" + line.number + ".** " + line.markdown))
              .join("\n\n")
        : "No activities yet."
    const printProse = mainProse.blocks.slice()
    for (const block of detailBlocks) printProse.push({kind: "heading", text: block.heading}, ...block.blocks)
    return {
        answer: main,
        title: main.title || main.story,
        hasDetails: (main.rows || []).some(row => row.kind === "activity" && !row.removed && row.detailReference),
        proseMarkdown,
        outlineMarkdown,
        printProse,
        printOutline: lines.map(line => ({
            kind: line.kind,
            text: line.kind === "heading" ? line.text : line.number + ". " + line.text
        }))
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Read views.

// The actors as the glossary, then each actor's activities, each linking its story (§5, Coarchy's ViewActors); rootId is
// the root of component's set.
function actorsMarkdown(actors, component, rootId) {
    const live = actors.filter(actor => !actor.removed)
    if (!live.length) return "No Actor Definitions yet."
    const glossary = live.map(
        actor => "- **" + actor.name + "** (" + actor.nature + ")" + (actor.description ? ": " + actor.description : "")
    )
    const sections = live.map(actor => {
        const lines = (actor.activities || []).map(
            activity =>
                "- " +
                activity.sentence +
                " ([" +
                label(activity.storyTitle) +
                "](" +
                storyUrl(activity.component + ":" + activity.story, component, "Edit", rootId) +
                "))"
        )
        return "### " + actor.name + "\n\n" + (lines.length ? lines.join("\n") : "No activity names this actor.")
    })
    return ["## Glossary", glossary.join("\n"), "## Activities by actor"].concat(sections).join("\n\n")
}

// Texts as one line: a sentence that ends in its own stop is followed by a space, any other text by "; ".
function joinSentences(texts) {
    const parts = (texts || []).map(text => String(text == null ? "" : text).trim()).filter(text => text)
    return parts.map((text, index) => (index < parts.length - 1 && !/[.!?]$/.test(text) ? text + ";" : text)).join(" ")
}

// The linked activities of an item as one line of their sentences.
function linksText(links, type) {
    return joinSentences(
        (links || []).filter(link => !type || link.type === type).map(link => link.summary || link.reference || link.target)
    )
}

// The business case: its title and description, its narratives, and its objectives, general ones with the detailed under
// them, each with its priority and the activities it is served by (§5, Coarchy's Vision and ViewValueStatements).
function businessCaseMarkdown(answer) {
    if (!answer.exists) return "No Business Case yet."
    const out = []
    if (answer.title) out.push("## " + answer.title)
    if (answer.description) out.push(answer.description)
    for (const narrative of answer.narratives || []) out.push("### " + narrative.title + "\n\n" + (narrative.text || "").trim())
    const objectives = (answer.objectives || []).filter(objective => !objective.removed)
    if (objectives.length) {
        out.push("### Objectives")
        out.push(
            objectives
                .map(objective => {
                    const indent = "  ".repeat(objective.depth || 0)
                    const served = linksText(objective.links, "objective")
                    return (
                        indent +
                        "- " +
                        objective.text +
                        (objective.priority ? " (priority " + objective.priority + ")" : "") +
                        (served ? "\n" + indent + "  *Served by:* " + served : "")
                    )
                })
                .join("\n")
        )
    }
    return out.join("\n\n")
}

// An experience story's paragraphs, each with the activities it names.
function experienceMarkdown(answer) {
    const paragraphs = (answer.paragraphs || []).filter(paragraph => !paragraph.removed)
    if (!paragraphs.length) return "No paragraphs yet."
    return paragraphs
        .map(paragraph => {
            const linked = linksText(paragraph.links, "experience")
            return paragraph.text + (linked ? "\n\n> *Activities:* " + linked : "")
        })
        .join("\n\n")
}

// ---------------------------------------------------------------------------------------------------------------------
// The pickers' choices (template/HempTransitions.xml).

// The stories of a component's tree, each once, that are there to read.
function readableStories(component, rootId) {
    const tree = read("get#HempStoryTree", {component, rootId})
    const seen = new Set()
    return (tree.stories || []).filter(story => {
        if (story.missing || story.notLoaded || story.loop || seen.has(story.reference)) return false
        seen.add(story.reference)
        return true
    })
}

// The activities a link from a component may name, as {value: their reference with its component, label: the story's
// title and the sentence}, those whose label has the term, or the one whose reference it is: get#HempActivities, one
// bounded read (the artifact index for the indexed sets), never a walk of every story per keystroke.
function activityChoices(component, rootId, term) {
    const text = String(term || "").trim()
    const exact = /^[^\s:]+:[^\s#]+#[a-z0-9]+$/.test(text) || /^[^\s:#]+\/[^\s#]+#[a-z0-9]+$/.test(text)
    const found = read(
        "get#HempActivities",
        exact ? {component, rootId, reference: text} : {component, rootId, term: text, limit: MAX_CHOICES}
    )
    return (found.activities || []).map(activity => ({value: activity.value, label: activity.label}))
}

// The screen outlines a link from a component may name, as {value: the reference with its component, label}: those of the
// component by their titles, then, for a term of two letters or more, those of the other loaded ones the artifact index
// finds.
function outlineChoices(component, rootId, term) {
    const text = String(term || "").trim()
    const needle = text.toLowerCase()
    const out = []
    for (const row of read("get#HempOutlines", {component, rootId}).outlines || []) {
        const value = component + ":outline/" + row.name
        const label = (row.title || row.name) + (row.title && row.title !== row.name ? " (" + row.name + ")" : "")
        if (needle && value.toLowerCase() !== needle && !label.toLowerCase().includes(needle)) continue
        out.push({value, label})
    }
    if (text.length > 1) {
        const found = read("org.moqui.devaide.ArtifactServices.search#Artifacts", {text, kinds: "outline", limit: MAX_CHOICES})
        for (const row of found.artifacts || []) {
            const value = String(row.id).replace(/^outline:/, "")
            if (!value.startsWith(component + ":")) out.push({value, label: value.replace(":outline/", ": ")})
        }
    }
    return out.slice(0, MAX_CHOICES)
}

// What a page of a component may document (link#HempBuilt of the type documents): its stories, then its outlines,
// then the activities whose sentence has the term.
function documentChoices(component, rootId, term) {
    const named = (kind, choices) => choices.map(({value, label}) => ({value, label: kind + ": " + label}))
    return named("Story", storyChoices(component, rootId, term, true))
        .concat(named("Outline", outlineChoices(component, rootId, term)))
        .concat(named("Activity", activityChoices(component, rootId, term)))
        .slice(0, 2 * MAX_CHOICES)
}

// A documents link between a page (file, its path in component, whose root is rootId) and the design reference written or
// taken out with the page's tag (noun link#HempBuilt or unlink#HempBuilt). A design of the page's repository is the one in
// that root, a worktree's too, and one of another repository is in its own indexed set. Refused from a worktree for the
// second: the link would be in one tree and the tag in the other.
function writeDocument(noun, {component, rootId, reference, file}) {
    const owner = storyOf(reference, component).component
    const here = (read("get#HempComponents", {}).components || []).filter(item => item.rootId === rootId)
    const inRoot = !rootId || owner === component || here.some(item => item.component === owner)
    if (!inRoot && here.some(item => item.component === component && !item.indexed)) {
        ec.message.addError(owner + " is in another repository: a worktree's page is linked only with the designs of its own repository")
        return {}
    }
    const root = inRoot ? rootId : ""
    return write(noun, {component, rootId: root, reference, type: "documents", file: "component://" + component + "/" + file})
}

// The pages of a component's documentation as {value: its path in the component, label}, those with the term.
function pageChoices(component, rootId, term) {
    const needle = String(term || "")
        .trim()
        .toLowerCase()
    return (read("org.moqui.devaide.HempArtifactServices.get#HempDocumentation", {component, rootId}).pages || [])
        .filter(page => !page.missing && (!needle || (page.title + " " + page.file).toLowerCase().includes(needle)))
        .slice(0, MAX_CHOICES)
        .map(page => ({value: page.file, label: page.title + " (" + page.file + ")"}))
}

// The directory of a component's set in its root (the set's hemp/ path without hemp), "" when it has no set here.
function componentPath(component, rootId) {
    const found = read("get#HempComponents", {})
    const entry =
        (found.components || []).find(item => item.component === component && rootId && item.rootId === rootId) ||
        (found.components || []).find(item => item.component === component && item.indexed) ||
        (found.components || []).find(item => item.component === component)
    return entry ? String(entry.path || "").replace(/\/?hemp$/, "") : ""
}

// Where a built-for link's target opens (template/HempTechnical.xml): an entity, a field, a relationship or an
// extend-entity in the entity modeler on its entity, a service in the service writer, another artifact in the Artifact
// Browser; a code file in the Workspace at its path in the component (componentPath, the component's directory in
// rootId), "" when that is not known, and one of the framework's crates, or a page of another component, in the Artifact
// Browser.
function builtUrl(attribute, target, rootId, componentPath) {
    const value = String(target || "")
    if (attribute === "file" && value.includes("://")) return DEV + "Artifacts/Browse?artifactId=" + encodeURIComponent("file:" + value)
    if (attribute === "file") return componentPath ? workspaceUrl(rootId, componentPath + "/" + value) : ""
    const cut = value.indexOf(":")
    const kind = cut > 0 ? value.slice(0, cut) : ""
    const rest = cut > 0 ? value.slice(cut + 1) : value
    let entity = ""
    if (kind === "entity") entity = rest
    else if (kind === "field") entity = rest.slice(0, rest.lastIndexOf("."))
    else if (kind === "relationship") entity = rest.split("@")[0]
    else if (kind === "extend-entity") entity = rest.slice(rest.lastIndexOf("#") + 1)
    if (entity) return DEV + "TechnicalDesign/DataModel/Edit?artifact=" + encodeURIComponent("entity:" + entity)
    if (kind === "service") return DEV + "Implementation/Services/Edit?artifact=" + encodeURIComponent(value)
    return value ? DEV + "Artifacts/Browse?artifactId=" + encodeURIComponent(value) : ""
}

// The screen a HEMP file opens on (HempParts.xml HempChanged), by the directory it is in, with its own parameter for the
// file's name.
const ITEM_SCREENS = {
    outline: ["UiDesign/Outlines", "outline"],
    process: ["TechnicalDesign/ProcessOutlines", "outline"],
    interface: ["TechnicalDesign/SystemInterfaces", "interface"],
    "data-statement": ["TechnicalDesign/DataStatements", "view=concept&concept"],
    "graphic-design": ["UiDesign/GraphicDesign", "design"],
    deployment: ["Implementation/Deployment", "plan"],
    analysis: ["ExistingSystem/Analysis", "story"],
    review: ["Review/Implementation", "story"],
    scenario: ["Review/TestScenarios", "scenario"]
}

// Where a design, an analysis, a scenario or a review opens, or an item of one: its file's screen; rootId is the root of
// the set of component, as storyUrl takes it. "" for one with no screen of its own.
function itemUrl(reference, component, rootId) {
    const text = String(reference || "").replace(/#.*$/, "")
    const colon = text.indexOf(":")
    const owner = colon > 0 ? text.slice(0, colon) : String(component || "")
    const [directory, name] = text.slice(colon + 1).split("/")
    const screen = ITEM_SCREENS[directory]
    if (!screen || !name) return ""
    const root = owner === component && rootId ? "&rootId=" + encodeURIComponent(rootId) : ""
    return DEV + screen[0] + "?component=" + encodeURIComponent(owner) + root + "&" + screen[1] + "=" + encodeURIComponent(name)
}

// Where a reference opens, a story's or an activity's in the story editor (storyUrl), another file's or item's on its
// screen (itemUrl).
function referenceUrl(reference, component, rootId) {
    const story = /(^|:)story\//.test(String(reference || ""))
    return story ? storyUrl(reference, component, "Edit", rootId) : itemUrl(reference, component, rootId)
}

// The changed links of an activity, or of an item or file made from activities (get#HempChangedLinks), as the dialog
// shows them (template/HempParts.xml HempChanged): {error, summary, groups, all}. A group is the links to one activity
// that keep the same sentence: activity and activityUrl (its place in its story; none in the activity's own dialog),
// wasDay (the day of the version that says the old sentence), and the two sentences in runs of words (nowParts,
// wasParts, the spaces with what does not differ) and as a text with what differs in square brackets (nowText,
// wasText), for a render without styles. Each of its links has its name (what was made from the activity), note, and in
// the activity's dialog openUrl. all is the links the user may confirm as JSON (confirm#HempLinks), "" for fewer than
// two.
function changedLinks(component, rootId, reference) {
    const found = read("get#HempChangedLinks", {component, rootId, reference})
    const ofActivity = /(^|:)story\//.test(String(reference || ""))
    const marked = parts => parts.map(part => (part.changed ? "[" + part.text + "]" : part.text)).join(" ")
    const spaced = parts =>
        parts.map((part, at) => ({
            changed: part.changed,
            text: part.changed ? part.text : (at ? " " : "") + part.text + (at + 1 < parts.length ? " " : "")
        }))
    const groups = []
    for (const link of found.links || []) {
        let group = groups.find(known => known.activity === link.to && known.was === link.was)
        if (!group) {
            group = {
                activity: link.to,
                activityUrl: ofActivity ? "" : storyUrl(link.to, component, "Edit", rootId),
                was: link.was,
                wasDay: String(link.wasDate || "").slice(0, 10),
                wasParts: spaced(link.wasParts || []),
                wasText: marked(link.wasParts || []),
                nowParts: spaced(link.nowParts || []),
                nowText: marked(link.nowParts || []),
                links: []
            }
            groups.push(group)
        }
        group.links.push(
            Object.assign({}, link, {
                name: link.fromText || link.fileTitle || link.from,
                note: link.fromKindText + (link.fromText ? " · " + link.fileTitle : ""),
                openUrl: ofActivity ? itemUrl(link.from, component, rootId) : ""
            })
        )
    }
    const mine = (found.links || []).filter(link => !link.readOnly)
    return {
        error: found.error,
        summary: found.summary || String(reference || ""),
        groups,
        all: mine.length > 1 ? JSON.stringify(mine.map(({from, type, to, seen}) => ({from, type, to, seen}))) : ""
    }
}

// The stories of a component, as {value, label}: the value the story's name, or with qualified its reference with
// its component (another component's story as a detailed story).
function storyChoices(component, rootId, term, qualified) {
    const needle = String(term || "")
        .trim()
        .toLowerCase()
    const out = []
    for (const story of readableStories(component, rootId)) {
        if (story.component !== component) continue
        const value = qualified ? story.component + ":" + story.path : story.name
        const text = story.title + (story.title !== story.name ? " (" + story.name + ")" : "")
        if (needle && value.toLowerCase() !== needle && !text.toLowerCase().includes(needle)) continue
        out.push({value, label: text})
        if (out.length >= MAX_CHOICES) break
    }
    return out
}

// The rows of a story an operation may put activities after (Copy to, Move to): first its end, then its activities,
// breaks and periods in order; each value is the row's key and the story's hash as read now, when the target is chosen
// (key|hash, the end's with no key), so the write is refused when the story changed since. after() takes them apart.
function rowChoices(component, rootId, story) {
    if (!story) return []
    const answer = read("get#HempStory", {component, rootId, story})
    if (answer.error) return []
    const hash = answer.hash || ""
    return [{value: "|" + hash, label: "(at the end)"}].concat(
        (answer.rows || [])
            .filter(row => row.kind === "activity" || row.kind === "break" || row.kind === "period")
            .map(row => ({
                value: row.key + "|" + hash,
                label: lineText(row) || row.text
            }))
    )
}

// Where Copy to and Move to put the activities: the target component and its root (this set's root for a story of this
// component, so a story opened in a worktree is copied within it; else the target's indexed set), the row after and the
// target story's hash as the dialog read it.
function target(component, rootId, toComponent, choice) {
    const owner = setOf(toComponent, component, rootId)
    const row = after(choice)
    return {toComponent: owner.component, toRootId: owner.rootId, after: row.after, toHash: row.hash}
}

// A row choice of rowChoices as {after, hash}; a plain key (or none) has no hash.
function after(value) {
    const text = String(value || "")
    const cut = text.lastIndexOf("|")
    return cut < 0 ? {after: text, hash: ""} : {after: text.slice(0, cut), hash: text.slice(cut + 1)}
}

;({
    picker,
    head,
    read,
    write,
    place,
    pageLinks,
    writeDocument,
    ids,
    brief,
    activityIds,
    actorsText,
    workspaceUrl,
    dateText,
    stepResult,
    specCommands,
    storyOf,
    setOf,
    storyUrl,
    treeRows,
    editorRows,
    rowNumbers,
    activityRows,
    commitsOf,
    stateOptions,
    storyView,
    actorsMarkdown,
    linksText,
    joinSentences,
    businessCaseMarkdown,
    experienceMarkdown,
    activityChoices,
    outlineChoices,
    documentChoices,
    pageChoices,
    referenceUrl,
    builtUrl,
    itemUrl,
    changedLinks,
    componentPath,
    storyChoices,
    rowChoices,
    after,
    target
})
