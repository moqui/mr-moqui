// The Artifact Browser in the terminal (plans/archive/design-dev-aide.md 7.3, D14): the BrowseTui twin with the
// artifact-browser component and the find below it, and the browse transition's answer, the references grouped and
// filtered on the server (get#ArtifactBrowse), by the links' flow for a HEMP item with Designed by for any other, and
// the Trace list (get#ArtifactTrace, plans/archive/Dev-HEMP.md H9, P6). The component's keys are the moqui-tui crate's
// tests (src/components/artifact_browser_tests.rs, tests/artifact_browser.rs); the grouping's cases are the dev-aide
// crate's (src/browser_tests.rs).
// Run: ./moq test dev-aide --spec ArtifactBrowser
const dev = () => ec.screen.makeTest().rootScreen("component://dev-aide/screen/DevAide.xml")
const nodeById = (node, id) => {
    if (!node || typeof node !== "object") return null
    if (node.id === id) return node
    for (const value of Object.values(node)) {
        const found = nodeById(value, id)
        if (found) return found
    }
    return null
}
const browse = (params) => JSON.parse(String(dev().render("Artifacts/BrowseTui/browse", params, null).output))

spec({
    setupSpec() {
        login("john.doe")
    }
})

feature("the terminal twin is the browser component on the artifact, with a find whose results open in the browser", {
    expect() {
        const terminal = dev().renderMode("tui")
            .render("Artifacts/BrowseTui", {artifactId: "entity:moqui.example.Example", text: "Example"}, null)
        const out = String(terminal.output)
        terminal.status == 200
        terminal.errorMessages.length == 0
        out.includes('"name":"artifact-browser"')
        out.includes('"DevArtifactBrowser"')
        out.includes('"artifactId":"entity:moqui.example.Example"')
        out.includes('"BrowseFind"')
        // the find goes to the screen, not a transition: the terminal opens it with the fields, no post
        nodeById(JSON.parse(out), "BrowseFind").method == "get"
        out.includes('"BrowseResults"')
        out.includes("Browse?artifactId=entity%3Amoqui.example.Example")
    }
})

feature("browse answers the center with its links and both sides in sections by kind, filtered", {
    expect() {
        const answer = browse({artifactId: "entity:moqui.example.Example"})
        const sides = answer.usedBy.concat(answer.uses)
        const keys = answer.center.links.map((link) => link.key).join(",")
        answer.center.id == "entity:moqui.example.Example"
        answer.center.lines[0] == "moqui.example.Example"
        // Trace too: the example's deployment plan maps this entity
        keys == "t,d,r,D,T"
        answer.center.links[0].url.startsWith("/qapps/dev/Workspace?rootId=")
        answer.usedBy.some((section) => section.kind == "screen")
        sides.every((section) => section.count == section.rows.length && section.rows.every((row) => row.kind == section.kind))
        answer.kinds.includes("screen")
        // not a framework artifact: the framework's own users are hidden until asked for
        answer.filter.hideFramework == true
        // one kind, the framework shown
        const screens = browse({artifactId: "entity:moqui.example.Example", kinds: "screen", hideFramework: "N"})
        screens.usedBy.length == 1 && screens.usedBy[0].kind == "screen"
        screens.uses.length == 0
        screens.filter.hideFramework == false
        // with the framework shown the entity uses its enumerations
        browse({artifactId: "entity:moqui.example.Example", hideFramework: "N"}).uses.length > 0
        // an artifact not in the index
        const missing = browse({artifactId: "entity:no.such.Entity"})
        missing.center == null
        missing.message.includes("No artifact entity:no.such.Entity")
    }
})

// The trace in the Browser (plans/archive/Dev-HEMP.md H9, §6, P6) on the example component's HEMP set: an activity's
// sides by the links' flow, the prototype screen's Designed by group, an element's boards, the HEMP kinds in the
// filter, and the whole trace both ways as a list by step (Artifacts/Trace, rendered once).
const ACTIVITY = "activity:example:story/GroupManagerReviewsGroupTasks#a3wcn"
const SCREEN = "screen:component://example/screen/Gallery/GroupTasksByMilestone.xml"
const OUTLINE = "outline:example:outline/GroupTasksByMilestone"
const ELEMENT = "outline-element:example:outline/GroupTasksByMilestone#e0go7"
const kindsOf = (sections) => sections.map((section) => section.title || section.kind)
const rowIds = (sections) => sections.flatMap((section) => section.rows.map((row) => row.id))
const hasAll = (list, wanted) => wanted.every((item) => list.includes(item))

feature("an activity's sides are by flow: what it came from toward requirements, what it led to toward implementation", {
    expect() {
        const answer = browse({artifactId: ACTIVITY})
        answer.hemp == true
        answer.usedByTitle == "Toward requirements"
        answer.usesTitle == "Toward implementation"
        // its story, the experience paragraph and its actors
        hasAll(kindsOf(answer.usedBy), ["story", "paragraph", "actor"])
        rowIds(answer.usedBy).includes("story:example:story/GroupManagerReviewsGroupTasks")
        // the elements and data statements that design it, and through the outline the screen and the form built
        hasAll(kindsOf(answer.uses), ["outline-element", "data-statement", "outline", "screen", "form"])
        rowIds(answer.uses).includes(SCREEN)
        !rowIds(answer.uses).includes("story:example:story/GroupManagerReviewsGroupTasks")
        // an item's row is its id and sentence; the HEMP kinds are in the filter, and Trace is a center link
        answer.usedBy.find((section) => section.kind == "story").rows[0].shortName == "GroupManagerReviewsGroupTasks"
        answer.uses.find((section) => section.kind == "outline-element").rows.every((row) => /^e[a-z0-9]{4} /.test(row.shortName))
        hasAll(answer.kinds, ["activity", "story", "outline-element", "board"])
        answer.center.links.some((link) => link.key == "T" && link.url.startsWith("/qapps/dev/Artifacts/Trace?artifactId=activity%3Aexample%3Astory"))
        // an element drawn on the outline's layout sketch has the board in a group of its own
        const element = browse({artifactId: ELEMENT})
        element.uses.some((section) => section.title == "drawn on · board" && section.rows.length == 1)
        rowIds(element.usedBy).includes(ACTIVITY)
        rowIds(element.usedBy).includes(OUTLINE)
    }
})

feature("a screen keeps what uses it and what it uses, with the design items naming it in a Designed by group", {
    expect() {
        const answer = browse({artifactId: SCREEN})
        answer.hemp == false
        answer.usedByTitle == "Used by"
        const designed = answer.usedBy.filter((section) => String(section.title).startsWith("designed by"))
        rowIds(designed).includes(OUTLINE)
        designed.find((section) => section.kind == "outline").rows[0].how.split(", ").includes("prototype")
        // the HEMP references are the group's, not the direction's
        !answer.usedBy.some((section) => !section.title && section.kind == "outline")
        !answer.uses.some((section) => section.kind == "outline")
        answer.kinds.includes("outline-element")
        answer.center.links.some((link) => link.key == "T")
    }
})

feature("Trace lists the whole trace both ways by step, the farthest requirement first", {
    expect() {
        const traced = ec.service.sync().name("org.moqui.devaide.ArtifactServices.get#ArtifactTrace").parameters({artifactId: ACTIVITY}).call()
        const steps = traced.rows.map((row) => row.step)
        traced.center.id == ACTIVITY
        steps.every((step, at) => at == 0 || steps[at - 1] <= step)
        steps[0] < 0 && steps[steps.length - 1] > 0
        traced.rows.find((row) => row.id == ACTIVITY).stepText == "the artifact"
        traced.rows.find((row) => row.id == SCREEN).stepText.startsWith("implementation · ")
        traced.links.every((link) => ["broken", "not verifiable", "file with no tag"].includes(link.state))
        // a name that is no id is never traced as its nearest match: candidates to offer
        const named = ec.service.sync().name("org.moqui.devaide.ArtifactServices.get#ArtifactTrace").parameters({artifactId: "GroupTasksByMilestone"}).call()
        named.center == null
        named.candidates.some((candidate) => candidate.id == SCREEN)
        const page = dev().renderMode("tui").render("Artifacts/Trace", {artifactId: ACTIVITY}, null)
        const out = String(page.output)
        page.status == 200
        page.errorMessages.length == 0
        out.includes('"TraceSteps"')
        out.includes("requirements · 1")
        out.includes("Browse?artifactId=" + encodeURIComponent(SCREEN))
    }
})
