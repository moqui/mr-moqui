// The HEMP trace on the example component's set (plans/Dev-HEMP.md §3.5, §11 P0's check), through get#HempTrace: from
// the prototype screen to its activity and from the activity to the screen, over the server's rows and over a memory
// index of the example component's files (what moqui refs --hemp reads); a name that is no id answers candidates, never
// a trace; and on a throw-away component in the fixture root (test/GuidedFixture.js's runtime://dev-aide-fixtures), a
// link through an item's earlier reference (its was) resolves and says so. No screen is rendered.
// Run: ./moq test dev-aide --spec HempIndex
const TRACE = "org.moqui.dev.DevToolsServices.get#HempTrace"
const SCREEN = "screen:component://example/screen/Gallery/GroupTasksByMilestone.xml"
const FORM = "form:component://example/screen/Gallery/GroupTasksByMilestone.xml#MilestoneTasks"
const OUTLINE = "outline:example:outline/GroupTasksByMilestone"
const ELEMENT = "outline-element:example:outline/GroupTasksByMilestone#e0go7"
const ACTIVITY = "activity:example:story/GroupManagerReviewsGroupTasks#a3wcn"
const STORY = "story:example:story/GroupManagerReviewsGroupTasks"
const FIXTURE = "hemp-alias"
const FIXTURE_FILES = {
    "hemp/story/Moved.xml":
        '<process-story title="Moved"><activity id="a2bq" was="story/Old#a2bq"><action>does the moved thing</action></activity></process-story>',
    "hemp/outline/Thing.xml":
        '<screen-outline title="Thing"><section id="s1ab" title="Top"><element id="e1ab" label="Thing">' +
        '<link type="designs" ref="story/Old#a2bq"/></element></section></screen-outline>'
}

// a parameter left null is left out
const trace = parameters =>
    ec.service
        .sync()
        .name(TRACE)
        .parameters(Object.fromEntries(Object.entries(parameters).filter(([, value]) => value != null)))
        .call() || {}
const ids = found => found.nodes.map(node => node.id)
const hasEdge = (found, from, refType, to) =>
    found.edges.some(edge => edge.from == from && edge.refType == refType && edge.to == to)

spec({
    setupSpec() {
        login("john.doe")
        // the rows are built at their first use; here, so no feature pays for it
        trace({name: SCREEN, limit: 1})
        for (const [path, text] of Object.entries(FIXTURE_FILES))
            ec.resource.getLocationReference("runtime://dev-aide-fixtures/" + FIXTURE + "/" + path).putText(text)
    },
    cleanupSpec() {
        for (const path of Object.keys(FIXTURE_FILES))
            ec.resource.getLocationReference("runtime://dev-aide-fixtures/" + FIXTURE + "/" + path).delete()
    }
})

feature("from the prototype screen to its activity and back, over the #source", {
    where: [
        {source: "rows", components: null},
        {source: "memory index", components: "example"}
    ],
    expect({components}) {
        const up = trace({name: SCREEN, components}).trace
        up.toward == "requirements"
        up.start == SCREEN
        ids(up).includes(ACTIVITY)
        ids(up).includes(STORY)
        hasEdge(up, SCREEN, "hemp-tag", OUTLINE)
        hasEdge(up, OUTLINE, "hemp-prototype", SCREEN)
        hasEdge(up, FORM, "hemp-tag", ELEMENT)
        hasEdge(up, ELEMENT, "hemp-implements", FORM)
        hasEdge(up, ELEMENT, "hemp-designs", ACTIVITY)
        up.broken.length == 0
        const down = trace({name: "example:story/GroupManagerReviewsGroupTasks#a3wcn", components}).trace
        down.toward == "implementation"
        down.start == ACTIVITY
        ids(down).includes(SCREEN)
        ids(down).includes(FORM)
        hasEdge(down, OUTLINE, "hemp-prototype", SCREEN)
        !ids(down).includes(STORY)
        // the screen's file starts from what it defines, as its location
        const byFile = trace({name: "component://example/screen/Gallery/GroupTasksByMilestone.xml", components}).trace
        byFile.start == SCREEN
        ids(byFile).includes(ACTIVITY)
    }
})

feature("a name that is no artifact's id answers candidates, not a trace", {
    expect() {
        const out = trace({name: "GroupTasksByMilestone", components: "example"})
        out.trace == null
        out.candidates.length > 0
    }
})

feature("a link through an item's earlier reference resolves, with its was", {
    expect() {
        const directory = ec.factory.getRuntimePath() + "/dev-aide-fixtures/" + FIXTURE
        const found = trace({name: FIXTURE + ":outline/Thing#e1ab", componentDirs: directory, toward: "requirements"}).trace
        const edge = found.edges.find(edge => edge.refType == "hemp-designs")
        edge.to == "activity:" + FIXTURE + ":story/Moved#a2bq"
        edge.was == FIXTURE + ":story/Old#a2bq"
        found.broken.length == 0
    }
})
