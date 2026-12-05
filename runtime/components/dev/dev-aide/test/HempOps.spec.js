// The HEMP services' operations (plans/Dev-HEMP.md P2, §3.2, §5) on a throw-away root (test/GuidedFixture.js) holding
// two unloaded components' hemp/ sets, hops-site and hops-base, and an implementation file with tags: an activity
// inserted and moved touches only its story; a detailed story that would loop is refused; a story renamed rewrites the
// links and tags that name it in both components, renames its analysis with it and leaves an alias; an activity moved
// to another component's story keeps its id and links and records where it was; a pasted copy has a new id and no
// links; a delete leaves a tombstone with its content and Restore drops the mark; a write given the hash the story was
// read at is refused once the story changed; each activity row carries its derived state (P3, §3.6) and filters by it;
// an overlap described for a run of activities (Existing System, §7.1) changes their state, is edited, refused at a
// stale hash and deleted to its tombstone. The features run in order on the same files. The story editor's feature
// renders it once, in the terminal's mode.
// Run: ./moq test dev-aide --spec HempOps
const fixture = () => ec.resource.script("component://dev-aide/test/GuidedFixture.js")
const ROOT = "dev-aide-hemp-ops"
const S = "org.moqui.devaide.HempServices."
const SITE = "hops-site/hemp/"
const BASE = "hops-base/hemp/"

const XML = '<?xml version="1.0" encoding="UTF-8"?>\n'
// The fixture's tags, built so that the index's scan of this file does not read them as this spec's own.
const TAG = "hemp" + ":"
const FILES = {
    [SITE + "actors.xml"]: `${XML}<actors>
    <actor name="Customer"/>
    <actor name="Packer"><description>packs orders</description></actor>
    <actor name="Carrier" nature="organization"/>
</actors>
`,
    [SITE + "story/Summary.xml"]: `${XML}<process-story title="Summary">
    <activity id="as0mm" actors="Customer" detail="story/Fulfil"><action>buys and receives goods</action></activity>
</process-story>
`,
    [SITE + "story/Fulfil.xml"]: `${XML}<process-story title="Fulfil Order">
    <activity id="a1ord" actors="Customer"><action>places an order</action></activity>
    <activity id="a2pck" actors="Packer"><action>packs the shipment</action></activity>
    <break/>
    <activity id="a3col" actors="Carrier"><action>collects the shipment</action></activity>
</process-story>
`,
    [SITE + "requirements.xml"]: `${XML}<requirements>
    <requirement id="r1chk"><text>Every shipment is checked before it is collected.</text>
        <link type="requires" ref="story/Fulfil#a2pck"/>
        <link type="requires" ref="story/Fulfil#a3col"/>
    </requirement>
</requirements>
`,
    [SITE + "analysis/Fulfil.xml"]: `${XML}<analysis story="story/Fulfil">
    <gap id="n1gap"><text>Nothing packs today.</text><link type="analysed" ref="story/Fulfil#a2pck"/></gap>
</analysis>
`,
    "hops-site/screen/Pack.xml": `${XML}<!-- ${TAG} hops-site:story/Fulfilment -->
<screen>
    <!-- ${TAG} hops-base:story/Returns#a2pck -->
    <form-single name="PackForm"/>
</screen>
`,
    [BASE + "actors.xml"]: `${XML}<actors>
    <actor name="Clerk"/>
</actors>
`,
    [BASE + "story/Returns.xml"]: `${XML}<process-story title="Returns">
    <activity id="a7k2x" actors="Clerk"><action>receives the return</action></activity>
</process-story>
`,
    [BASE + "outline/Refund.xml"]: `${XML}<screen-outline title="Refund">
    <section id="s1ref"><element id="e1ref">
        <link type="designs" ref="hops-site:story/Fulfil#a2pck"/>
        <link type="designs" ref="story/Returns#a7k2x"/>
    </element></section>
</screen-outline>
`
}
// what the operations make, taken away with the fixture
const MADE = [SITE + "story/Fulfilment.xml", SITE + "analysis/Fulfilment.xml"]

const read = path => fixture().read(ROOT, path)
const site = (noun, parameters) => call(S + noun, Object.assign({component: "hops-site", rootId: ROOT}, parameters))
const base = (noun, parameters) => call(S + noun, Object.assign({component: "hops-base", rootId: ROOT}, parameters))
const ids = story => site("get#HempStory", {story}).rows.map(row => row.id || row.kind)
// a refused call: its error, taken off the messages
function refusal(noun, parameters) {
    ec.service
        .sync()
        .name(S + noun)
        .parameters(parameters)
        .call()
    const errors = String(ec.message.getErrors())
    ec.message.clearErrors()
    return errors
}

spec({
    setupSpec() {
        login("john.doe")
        fixture().cleanup(ROOT, Object.keys(FILES).concat(MADE))
        fixture().setup(ROOT, FILES)
    },
    cleanupSpec() {
        fixture().cleanup(ROOT, Object.keys(FILES).concat(MADE))
    }
})

feature("an activity is inserted below a row and moved down, touching only its story", {
    expect() {
        const read0 = site("get#HempStory", {story: "Fulfil"}).hash
        const added = site("add#HempActivity", {
            hash: read0,
            story: "Fulfil",
            after: "a1ord",
            actors: "Customer",
            action: "pays for the order"
        })
        ids("Fulfil") == ["a1ord", added.id, "a2pck", "break", "a3col"]
        added.saved.length == 1
        // the story changed since read0: a write given it is refused, and nothing is written
        const stale = refusal("move#HempRow", {
            component: "hops-site",
            rootId: ROOT,
            hash: read0,
            story: "Fulfil",
            key: added.id,
            direction: "down"
        })
        stale.includes("hops-site:story/Fulfil changed since it was read; reload")
        const read1 = site("get#HempStory", {story: "Fulfil"}).hash
        site("move#HempRow", {hash: read1, story: "Fulfil", key: added.id, direction: "down"}).saved.length == 1
        ids("Fulfil") == ["a1ord", "a2pck", added.id, "break", "a3col"]
        read(SITE + "requirements.xml") == FILES[SITE + "requirements.xml"]
        read(SITE + "story/Summary.xml") == FILES[SITE + "story/Summary.xml"]
    }
})

feature("a detailed story in another component is set, and one that would loop is refused", {
    expect() {
        site("set#HempActivityDetail", {story: "Fulfil", activityId: "a3col", detail: "hops-base:story/Returns"})
        read(SITE + "story/Fulfil.xml").includes('detail="hops-base:story/Returns"')
        // Summary → Fulfil → Returns → Summary
        const refused = refusal("set#HempActivityDetail", {
            component: "hops-base",
            rootId: ROOT,
            story: "Returns",
            activityId: "a7k2x",
            detail: "hops-site:story/Summary"
        })
        refused.includes("would loop: hops-base:story/Returns → hops-site:story/Summary → hops-site:story/Fulfil")
        read(BASE + "story/Returns.xml") == FILES[BASE + "story/Returns.xml"]
    }
})

feature("a story renamed rewrites what names it in both components, renames its analysis and leaves an alias", {
    expect() {
        const out = site("move#HempFile", {path: "story/Fulfil", name: "Fulfilment"})
        out.reference == "hops-site:story/Fulfilment"
        out.rootPath == "hops-site/hemp/story/Fulfilment.xml"
        read(SITE + "story/Fulfil.xml") == null
        read(SITE + "analysis/Fulfil.xml") == null
        read(SITE + "story/Fulfilment.xml").includes('<process-story title="Fulfil Order" was="story/Fulfil">')
        const analysis = read(SITE + "analysis/Fulfilment.xml")
        analysis.includes('story="story/Fulfilment" was="analysis/Fulfil"')
        analysis.includes('ref="story/Fulfilment#a2pck"')
        read(SITE + "story/Summary.xml").includes('detail="story/Fulfilment"')
        read(SITE + "requirements.xml").includes('ref="story/Fulfilment#a3col"')
        read(BASE + "outline/Refund.xml").includes('ref="hops-site:story/Fulfilment#a2pck"')
        read("hops-site/screen/Pack.xml") ==
            FILES["hops-site/screen/Pack.xml"].replace(/hops-site:story\/Fulfil\b/g, "hops-site:story/Fulfilment")
        out.skipped.length == 0
        site("get#HempStoryTree", {})
            .stories.map(story => story.reference)
            .includes("hops-base:story/Returns")
    }
})

feature("an activity moved to another component's story keeps its id and links and records where it was", {
    expect() {
        const out = site("moveTo#HempActivities", {
            story: "Fulfilment",
            activityIds: ["a2pck"],
            toComponent: "hops-base",
            toRootId: ROOT,
            toStory: "Returns"
        })
        out.ids == ["a2pck"]
        !ids("Fulfilment").includes("a2pck")
        const returns = read(BASE + "story/Returns.xml")
        returns.includes('<activity id="a2pck" actors="Packer" was="hops-site:story/Fulfilment#a2pck">')
        read(SITE + "requirements.xml").includes('ref="hops-base:story/Returns#a2pck"')
        read(SITE + "analysis/Fulfilment.xml").includes('ref="hops-base:story/Returns#a2pck"')
        read(BASE + "outline/Refund.xml").includes('ref="story/Returns#a2pck"')
        read("hops-site/screen/Pack.xml").includes(`<!-- ${TAG} hops-base:story/Returns#a2pck -->`)
        // the actor the target lacked, with its definition
        read(BASE + "actors.xml").includes('<actor name="Packer"><description>packs orders</description></actor>')
    }
})

feature("a pasted copy has a new id and no links", {
    expect() {
        site("copy#HempActivities", {story: "Fulfilment", activityIds: ["a3col"]}).count == 1
        const out = base("paste#HempActivities", {story: "Returns", after: "a7k2x"})
        const pasted = out.ids[0]
        pasted != "a3col"
        base("get#HempStory", {story: "Returns"}).rows.map(row => row.id) == ["a7k2x", pasted, "a2pck"]
        const returns = read(BASE + "story/Returns.xml")
        returns.includes(`<activity id="${pasted}" actors="Carrier"><action>collects the shipment</action></activity>`)
        read(SITE + "requirements.xml").includes('ref="story/Fulfilment#a3col"')
        !read(SITE + "requirements.xml").includes(pasted)
        ids("Fulfilment").includes("a3col")
    }
})

feature("a delete leaves a tombstone with its content, and Restore drops the mark, the links to it still there", {
    expect() {
        site("delete#HempRows", {story: "Fulfilment", keys: ["a3col"]})
        read(SITE + "story/Fulfilment.xml").includes(
            '<activity id="a3col" actors="Carrier" detail="hops-base:story/Returns" removed="true"><action>collects the shipment</action></activity>'
        )
        const removed = site("get#HempStory", {story: "Fulfilment"}).removedRows
        removed.map(row => row.id) == ["a3col"]
        removed[0].text == "Carrier collects the shipment."
        read(SITE + "requirements.xml").includes('ref="story/Fulfilment#a3col"')
        site("restore#HempActivity", {story: "Fulfilment", activityId: "a3col"}).saved.length == 1
        const story = read(SITE + "story/Fulfilment.xml")
        story.includes(
            '<activity id="a3col" actors="Carrier" detail="hops-base:story/Returns"><action>collects the shipment</action></activity>'
        )
        !story.includes("removed")
    }
})

// The derived state (plans/Dev-HEMP.md 3.6) on the files as the features above left them: hops-site's activities are
// gaps while no analysis names one of them; a3col details hops-base's Returns, whose least is a7k2x, not analysed since
// hops-base has an analysis (the gap of a2pck, which Refund's outline designs).
const stateOf = (rows, id) => (rows.find(row => row.id == id) || {}).state
feature("a story's rows carry each activity's derived state, and filter by it", {
    expect() {
        const fulfilment = site("get#HempStory", {story: "Fulfilment"}).rows
        stateOf(fulfilment, "a1ord") == "gap"
        stateOf(fulfilment, "a3col") == "not-analysed"
        fulfilment.find(row => row.id == "a1ord").stateText == "gap"
        const returns = base("get#HempStory", {story: "Returns"}).rows
        stateOf(returns, "a2pck") == "designed"
        stateOf(returns, "a7k2x") == "not-analysed"
        base("get#HempStory", {story: "Returns", state: "designed"}).rows.map(row => row.id) == ["a2pck"]
        base("get#HempStory", {story: "Returns", state: "designed, not analysed"}).rows.length == 3
        refusal("get#HempStory", {component: "hops-base", rootId: ROOT, story: "Returns", state: "nearly"}).includes(
            "nearly is no state"
        )
        // the high-level activity of the summary: the least of Fulfilment's
        stateOf(site("get#HempStory", {story: "Summary"}).rows, "as0mm") == "not-analysed"
    }
})

feature("an overlap described for a run of activities is edited, refused at a stale hash, and deleted to its tombstone", {
    expect() {
        const read0 = site("get#HempAnalysis", {story: "Fulfilment"})
        read0.exists == true
        read0.rows.map(row => row.state) == ["gap", "gap", "not-analysed"]
        const added = read0.rows[1].id
        const created = site("create#HempAnalysisItem", {
            hash: read0.hash,
            story: "Fulfilment",
            kind: "overlap",
            text: "Open Orders and place it there.",
            activityIds: ["a1ord", added]
        })
        created.id.startsWith("n")
        const analysis = read(SITE + "analysis/Fulfilment.xml")
        analysis.includes(`<overlap id="${created.id}">`)
        analysis.includes(`<link type="analysed" ref="story/Fulfilment#${added}"/>`)
        // the component has an analysis now: what no description names is not analysed
        const read1 = site("get#HempAnalysis", {story: "Fulfilment"})
        read1.rows.map(row => row.state) == ["overlap", "overlap", "not-analysed"]
        read1.rows[0].itemIds == [created.id]
        read1.items.find(item => item.id == created.id).activityNumbers == "1, 2"
        site("update#HempAnalysisItem", {hash: read1.hash, story: "Fulfilment", itemId: created.id, kind: "partial"})
        stateOf(site("get#HempStory", {story: "Fulfilment"}).rows, "a1ord") == "partial-overlap"
        // read1 is stale now; an activity the story does not have is refused
        refusal("update#HempAnalysisItem", {
            component: "hops-site",
            rootId: ROOT,
            hash: read1.hash,
            story: "Fulfilment",
            itemId: created.id,
            text: "late"
        }).includes("hops-site:analysis/Fulfilment changed since it was read; reload")
        refusal("create#HempAnalysisItem", {
            component: "hops-site",
            rootId: ROOT,
            story: "Fulfilment",
            kind: "gap",
            activityIds: ["azzzz"]
        }).includes("no activity azzzz in story/Fulfilment")
        const read2 = site("get#HempAnalysis", {story: "Fulfilment"})
        site("delete#HempItem", {hash: read2.hash, reference: "analysis/Fulfilment#" + created.id}).saved.length == 1
        read(SITE + "analysis/Fulfilment.xml").includes(`<overlap id="${created.id}" extent="partial" removed="true">`)
        const read3 = site("get#HempAnalysis", {story: "Fulfilment"})
        read3.rows.map(row => row.state) == ["gap", "gap", "not-analysed"]
        read3.items.find(item => item.id == created.id).removed == true
    }
})

// The story editor (Requirements/Stories/Edit.xml), rendered once, in the terminal's mode, which has its row-selection:
// its head (the help link, the file with Text), each activity edited in its row, a detailed story in another component
// linked, the new row, the selection's actions, every write given the hash the story was read at, and a deleted activity
// with Restore. Its operations are the features above.
feature("the story editor shows the rows to edit, the selection, the deleted activities and the hash it read", {
    expect() {
        site("delete#HempRows", {story: "Fulfilment", keys: ["a1ord"]}).saved.length == 1
        const hash = site("get#HempStory", {story: "Fulfilment"}).hash
        const page = ec.screen
            .makeTest()
            .rootScreen("component://dev-aide/screen/DevAide.xml")
            .renderMode("tui")
            .render("Requirements/Stories/Edit", {component: "hops-site", rootId: ROOT, story: "Fulfilment"}, null)
        const out = String(page.output)
        page.status == 200 && page.errorMessages.length == 0
        !out.includes("Error rendering") && !out.includes("Exception in render")
        out.includes('"button":"About Process Stories"')
        out.includes("hops-site/hemp/story/Fulfilment.xml")
        out.includes('"name":"actionText"') && out.includes('"value":"collects the shipment"')
        out.includes('"text":"Returns (hops-base)"')
        out.includes('"rowSelection":{"idField":"key","listMode":"true","parameter":"keys"}')
        out.includes('"text":"Add"') && out.includes('"text":"Make detailed story"')
        out.includes("moveRow?component=hops-site&rootId=" + ROOT + "&story=Fulfilment&key=a3col&direction=up&hash=" + hash)
        out.includes("Customer places an order.") && out.includes("restoreActivity?")
        // the derived state's column and filter (P3): the added activity a gap, a3col the least of Returns'
        out.includes('"fields":["stateLabel"],"title":"State"')
        out.includes('"gap"') && out.includes('"not analysed"')
        out.includes('"name":"findState"')
    }
})

// The pickers' choices (template/HempTransitions.xml over HempScreens.js), each asked for a value that is not on its
// first page, as a drop-down asks for the label of its selected value; and Copy to's target in the story's own root.
feature("each picker answers a selected value, and Copy to and Move to stay in the story's root", {
    expect() {
        const lib = ec.resource.script("component://dev-aide/service/org/moqui/devaide/HempScreens.js")
        lib.storyChoices("hops-site", ROOT, "Summary", false).map(choice => choice.value) == ["Summary"]
        lib.storyChoices("hops-base", ROOT, "hops-base:story/Returns", true).map(choice => choice.value) ==
            ["hops-base:story/Returns"]
        lib.activityChoices("hops-site", ROOT, "hops-site:story/Fulfilment#a3col").map(choice => choice.value) ==
            ["hops-site:story/Fulfilment#a3col"]
        const hash = site("get#HempStory", {story: "Fulfilment"}).hash
        lib.rowChoices("hops-site", ROOT, "Fulfilment").some(choice => choice.value == "a3col|" + hash)
        lib.target("hops-site", ROOT, "", "a3col|" + hash) ==
            {toComponent: "hops-site", toRootId: ROOT, after: "a3col", toHash: hash}
        lib.target("hops-site", ROOT, "hops-base", "") == {toComponent: "hops-base", toRootId: "", after: "", toHash: ""}
        lib.target("hops-site", ROOT, "hops-base@" + ROOT, "|" + hash).toRootId == ROOT
    }
})
