// A drag's place in an ordered HEMP list (plans/archive/Dev-HEMP.md H41), over the example component's story and
// outline in a throw-away root (test/GuidedFixture.js): place#HempItem moves the one item and gives the file's bytes
// again when it goes back, an item goes under another row and a step to another actor's lane in one change, and a stale
// hash, a place that means nothing and a move to where it is write nothing; the story editor's transitions for its tree
// and lanes, and a new activity in a lane; and the words of an activity, typed in its row or as a detailed story's
// title. The places themselves are the Rust tests' (src/hemp/place/).
// Run: ./moq test dev-aide --spec HempPlace
const fixture = () => ec.resource.script("component://dev-aide/test/GuidedFixture.js")
const ROOT = "dev-aide-hemp-place"
const SITE = "hplc-site/hemp/"
const STORY = "story/GroupManagerReviewsGroupTasks"
const OUTLINE = "outline/GroupTasksByMilestone"
const FILES = {}

const read = path => fixture().read(ROOT, SITE + path + ".xml")
const service = (name, parameters) => {
    const out =
        ec.service
            .sync()
            .name("org.moqui.devaide.HempServices." + name)
            .parameters(Object.assign({component: "hplc-site", rootId: ROOT}, parameters))
            .call() || {}
    const error = ec.message.hasError() ? String(ec.message.getErrorsString() || "").trim() : ""
    ec.message.clearErrors()
    return Object.assign({}, out, {error})
}
const story = () => service("get#HempStory", {story: STORY})
// the hash a read answers: of the file's bytes
const outlineHash = () => ec.resource.digestText(read(OUTLINE))
const ids = answer => answer.rows.filter(row => row.kind == "activity").map(row => row.id)

spec({
    setupSpec() {
        login("john.doe")
        for (const path of ["actors", STORY, OUTLINE])
            FILES[SITE + path + ".xml"] = String(ec.resource.getLocationReference("component://example/hemp/" + path + ".xml").getText())
        fixture().cleanup(ROOT, Object.keys(FILES))
        fixture().setup(ROOT, FILES)
    },
    cleanupSpec() {
        fixture().cleanup(ROOT, Object.keys(FILES))
    }
})

feature("an activity goes to a place and back with every byte of the story, and a move to where it is writes nothing", {
    expect() {
        const before = read(STORY)
        const first = story()
        const place = parameters => service("place#HempItem", Object.assign({path: STORY, itemId: "a286g"}, parameters))
        const moved = place({hash: first.hash, parentId: "", previousSiblingId: ""})
        !moved.error && moved.saved.length == 1
        const now = story()
        ids(now)[0] == "a286g" && ids(now).length == ids(first).length
        // the lines are those it had, in another order
        const sorted = text => text.split("\n").sort()
        sorted(read(STORY)) == sorted(before)
        place({hash: first.hash, parentId: "", previousSiblingId: ""}).error.includes("changed since it was read; reload")
        place({hash: now.hash, parentId: "", previousSiblingId: ""}).saved.length == 0
        place({hash: "", previousSiblingId: ""}).error != ""
        // back below the paragraph break it was under, whose key is its place
        const breakKey = now.rows.find(row => row.kind == "break").key
        !place({hash: now.hash, previousSiblingId: breakKey}).error
        read(STORY) == before
    }
})

feature("an element goes to another section with its links and fields and back, and a place it cannot have says where it may go", {
    expect() {
        const before = read(OUTLINE)
        const found = service("get#HempOutline", {outline: OUTLINE})
        const [top, main] = found.sections.map(section => section.id)
        const own = found.elements.filter(element => element.sectionId == main).map(element => element.id)
        const place = parameters => service("place#HempItem", Object.assign({path: OUTLINE, itemId: own[1], hash: outlineHash()}, parameters))
        !place({parentId: top, previousSiblingId: ""}).error
        const moved = service("get#HempOutline", {outline: OUTLINE})
        moved.elements[0].id == own[1] && moved.elements[0].sectionId == top
        moved.fields.length == found.fields.length
        !place({parentId: main, previousSiblingId: own[0]}).error
        read(OUTLINE) == before
        place({parentId: "", previousSiblingId: ""}).error.includes("an element goes in a section")
        place({itemId: main, parentId: top}).error.includes("only among the other sections")
        read(OUTLINE) == before
    }
})

// the story editor's own transitions, as its tree and its lanes post them, and what the last one said
let said = ""
const post = (name, parameters) => {
    const out = ec.screen
        .makeTest()
        .rootScreen("component://dev-aide/screen/DevAide.xml")
        .render("Requirements/Stories/Edit" + name, Object.assign({component: "hplc-site", rootId: ROOT, story: STORY.slice(6)}, parameters), "post")
    const errors = out.errorMessages.length ? String(out.errorMessages[0]) : ""
    said = String(ec.message.getMessagesString() || "")
    ec.message.clearAll()
    return errors
}

feature("the story editor's tree makes an alternate flow, and its lanes change the first actor and add an activity in a lane", {
    expect() {
        const first = story()
        post("/placeRow", {hash: first.hash, key: "agxzp", parentKey: "a3wcn", previousSiblingId: ""}) == ""
        const branched = story()
        const row = id => branched.rows.find(row => row.id == id)
        row("agxzp").after == "a3wcn" && row("agxzp").depth == 1
        // its number says the flow it is in, also in the rows that a filter leaves
        const lib = ec.resource.script("component://dev-aide/service/org/moqui/devaide/HempScreens.js")
        const all = lib.rowNumbers(branched.rows)
        all.get("agxzp") == all.get("a3wcn") + "a"
        const found = service("get#HempStory", {story: STORY, text: row("agxzp").action})
        lib.editorRows(found, true, true, null, branched).map(row => row.number) == [all.get("agxzp")]
        // its arrows: into the alternate flow and back to where the story goes on
        row("a3wcn").leads == [
            {key: "afw62", alternate: false},
            {key: "agxzp", alternate: true}
        ]
        row("agxzp").leads == [{key: "afw62", alternate: true}]
        // to another lane and another place in one change; the actor it is given takes the first one's place
        post("/placeStep", {hash: branched.hash, key: "a3wcn", laneActor: "Contributor", previousSiblingId: "afw62"}) == ""
        const now = story()
        const at = ids(now)
        at.slice(at.indexOf("afw62"), at.indexOf("afw62") + 3) == ["afw62", "a3wcn", "agxzp"]
        now.rows.find(row => row.id == "a3wcn").actors == "Contributor"
        // the form's dialog in a lane
        post("/AddActivity/addActivity", {
            hash: now.hash,
            fromLanes: "Y",
            previousSiblingId: "afw62",
            actorIds: "GroupManager",
            actionText: "signs the plan"
        }) == ""
        const added = story()
        const made = added.rows.find(row => row.action == "signs the plan")
        made.actors == "GroupManager" && ids(added)[ids(added).indexOf("afw62") + 1] == made.id
    }
})

feature("a sentence typed as a new activity or as a detailed story's title says who does it and when, and an action typed on two lines is one", {
    expect() {
        const first = story()
        post("/saveActivity", {hash: first.hash, key: "afw62", actorIds: "GroupManager,Contributor", conditionText: "", actionText: "reviews the plan\nwith the group"}) == ""
        const saved = story()
        saved.rows.find(row => row.id == "afw62").action == "reviews the plan with the group"
        read(STORY).includes("<action>reviews the plan with the group</action>")
        post("/saveActivity", {hash: saved.hash, actionText: "If a task is late, Group Manager calls Contributor."}) == ""
        const typed = story()
        said.includes("Who does it was read from the text: Group Manager")
        const called = typed.rows.find(row => row.action == "calls Contributor")
        called.actors == "GroupManager" && called.condition == "If a task is late"
        post("/splitRows", {hash: typed.hash, keys: "afw62", detailTitle: "If a task is late, Contributor and Group Manager review the plan", detailName: "ReviewThePlan"}) == ""
        const split = story()
        const parent = split.rows.find(row => row.detail && String(row.detail).includes("ReviewThePlan"))
        parent.condition == "If a task is late"
        parent.actors == "Contributor GroupManager"
        parent.action == "review the plan"
        // a title that begins with the name of an actor who does none of the activities is no such sentence
        post("/splitRows", {hash: split.hash, keys: called.id, detailTitle: "Contributor Returns", detailName: "ContributorReturns"}) == ""
        const returns = story().rows.find(row => row.action == "Contributor Returns")
        returns.actors == "GroupManager" && returns.detail.includes("ContributorReturns")
    },
    cleanup() {
        fixture().cleanup(ROOT, ["ReviewThePlan", "ContributorReturns"].map(name => SITE + "story/" + name + ".xml"))
    }
})
