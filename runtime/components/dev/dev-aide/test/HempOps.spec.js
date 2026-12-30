// The HEMP services' operations (plans/archive/Dev-HEMP.md P2, §3.2, §5) on a throw-away root (test/GuidedFixture.js)
// holding two unloaded components' hemp/ sets, hops-site and hops-base, and an implementation file with tags: an
// activity inserted and moved touches only its story; a detailed story that would loop is refused; a story renamed
// rewrites the links and tags that name it in both components, renames its analysis with it and leaves an alias; an
// activity moved to another component's story keeps its id and links and records where it was; a pasted copy has a new
// id and no links; a delete leaves a tombstone with its content and Restore drops the mark; a write given the hash the
// story was read at is refused once the story changed; each activity row carries its derived state (P3, §3.6) and
// filters by it; an overlap described for a run of activities (Existing System, §7.1) changes their state, is edited,
// refused at a stale hash and deleted to its tombstone; a Screen Outline (User Interface Design, §7.2) is built and
// handed to the screen builder: Create screen writes the screen with its tag and the outline's prototype link together,
// Finish makes it the implementation, an element is linked to a form with the form's tag, an image is attached, and the
// Screen Flow has the outline's transition. Technical Design (P4, §7.3, §7.4): data statements by story flow and Add to
// data model (a new entity's field, an upstream entity's extension, an upstream field refused), each writing the link and
// its tag together; a process outline's steps and its built-for link with its tag (an unnamed ECA rule refused), taken
// out with its tag; an interface field's mapping in Data Mapping. And the gaps the P2 screens found: get#HempActivities,
// a story deleted only while nothing links to it, an experience story retitled and deleted, a non-story write refused at
// a stale hash, a narrative renamed keeping its text. Review (P5, §7.5): an Implementation Review's rounds, marks and
// acceptance changing the derived state, and a High Level Test Scenario saved as a spec with its link and tags. The
// features run in order on the same files. The story editor's feature renders it once, and each Technical Design
// screen, the Screen Outline, the Screen Flow Diagram, Implementation's screens of the component, the two Review screens
// and the Changed since dialog are rendered once, in the terminal's mode.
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
    <subscreens>
        <subscreens-item name="Weigh" location="component://hops-site/screen/Weigh.xml"/>
    </subscreens>
    <!-- ${TAG} hops-base:story/Returns#a2pck -->
    <form-single name="PackForm"/>
</screen>
`,
    "hops-site/service/hops/site/PackServices.xml": `${XML}<services>
    <service verb="pack" noun="Shipment">
        <actions/>
    </service>
</services>
`,
    // its extension of the gallery, at the short path
    "hops-site/screen-extend/Gallery.xml": `${XML}<screen-extend>
    <subscreens>
        <subscreens-item name="Weigh" location="component://hops-site/screen/Weigh.xml"/>
    </subscreens>
</screen-extend>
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
const MADE = [
    SITE + "story/Fulfilment.xml",
    SITE + "analysis/Fulfilment.xml",
    SITE + "data-statement/Shipment.xml",
    SITE + "process/ReserveInventory.xml",
    SITE + "interface/ShipNotice.xml",
    SITE + "story/Scratch.xml",
    SITE + "story/ScratchSummary.xml",
    SITE + "experience/Customer.xml",
    SITE + "business-case.xml",
    SITE + "scenario/Scratch.xml",
    SITE + "board/Talk.excalidraw",
    "hops-site/test/Scratch.spec.js",
    "hops-site/entity/HopsSiteEntities.xml",
    SITE + "outline/Pack.xml",
    SITE + "outline/Ship.xml",
    SITE + "outline/Pack.png",
    "hops-site/screen/Pack/PackScreen.xml",
    "hops-site/screen/Pack",
    "hops-site/screen/Gallery/ShipScreen.xml",
    "hops-site/screen/Gallery",
    SITE + "story/Delivery.xml",
    SITE + "review/Delivery.xml",
    SITE + "scenario/Delivery.xml",
    "hops-site/test/acceptance/Delivery.spec.js",
    "hops-site/test/acceptance"
]

const read = path => fixture().read(ROOT, path)
// a link to an activity in text, with the pin of what the activity said when it was made (plans/archive/Dev-HEMP.md
// 3.3): the pin
const pinOf = (text, type, ref) =>
    (new RegExp(`<link type="${type}" ref="${ref}" pin="([0-9a-f]{8})"/>`).exec(text) || [])[1] || ""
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

// The derived state (plans/archive/Dev-HEMP.md 3.6) on the files as the features above left them: hops-site's
// activities are gaps while no analysis names one of them; a3col details hops-base's Returns, whose least is a7k2x, not
// analysed since hops-base has an analysis (the gap of a2pck, which Refund's outline designs).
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
        pinOf(analysis, "analysed", "story/Fulfilment#" + added) != ""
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
        // the list first, then the tree and the lanes of the same rows
        out.includes('"kinds":["list","tree","lanes"]')
        // in the lanes the break says what it is, on a line across them
        out.includes('"divider":"(paragraph break)"')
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
        // sentences join as the services' hemp::join_sentences does: trimmed, blank ones skipped, no ".;"
        lib.joinSentences(["Packer packs it. ", "  ", "Overlap: Orders", " Gap: billing"]) ==
            "Packer packs it. Overlap: Orders; Gap: billing"
    }
})

// Technical Design's screens (TechnicalDesign/*.xml), each rendered once in the terminal's mode with what its features
// left: no error, and what its actions computed.
function renderTui(path, parameters) {
    const page = ec.screen
        .makeTest()
        .rootScreen("component://dev-aide/screen/DevAide.xml")
        .renderMode("tui")
        .render(path, Object.assign({component: "hops-site", rootId: ROOT}, parameters), null)
    const out = String(page.output)
    return {ok: page.status == 200 && page.errorMessages.length == 0 && !out.includes("Error rendering"), out}
}

// Data Statements (§7.3) by story flow, and Add to data model: a new entity's field made in the component's entities
// file, an upstream entity extended there, an upstream entity's own field refused; each link written with its tag.
feature("data statements are written by story flow, and Add to data model writes the model, the link and the tag together", {
    expect() {
        const made = site("create#HempDataConcept", {title: "Shipment"})
        made.concept == "Shipment" && made.reference == "hops-site:data-statement/Shipment"
        const read0 = site("get#HempDataStatements", {concept: "Shipment"})
        // the summary story first, then the story its activity details, in file order
        read0.flow[0].reference == "hops-site:story/Summary#as0mm"
        read0.flow[1].reference.startsWith("hops-site:story/Fulfilment#")
        read0.flow.some(row => row.reference == "hops-site:story/Fulfilment#a3col")
        const statement = site("create#HempDataStatement", {
            hash: read0.conceptInfo.hash,
            concept: "Shipment",
            text: "Shipment has a packed date.",
            activities: ["story/Fulfilment#a3col"]
        })
        statement.id.startsWith("d")
        const read1 = site("get#HempDataStatements", {concept: "Shipment"})
        read1.flow.find(row => row.reference == "hops-site:story/Fulfilment#a3col").statements.map(row => row.id) ==
            [statement.id]
        read1.unplaced.length == 0
        // read0 is stale: the concept changed since
        refusal("update#HempDataStatement", {
            component: "hops-site",
            rootId: ROOT,
            hash: read0.conceptInfo.hash,
            concept: "Shipment",
            statementId: statement.id,
            text: "late"
        }).includes("hops-site:data-statement/Shipment changed since it was read; reload")
        const added = site("add#HempDataModel", {
            hash: read1.conceptInfo.hash,
            concept: "Shipment",
            statementId: statement.id,
            entity: "hops.site.Pack",
            field: "packedDate",
            fieldType: "date-time"
        })
        added.target == "field:hops.site.Pack.packedDate"
        added.url == "/qapps/dev/TechnicalDesign/DataModel/Edit?artifact=entity:hops.site.Pack"
        added.targetPath == "hops-site/entity/HopsSiteEntities.xml"
        added.saved.length == 2
        const entities = read("hops-site/entity/HopsSiteEntities.xml")
        entities.includes(
            `<entity entity-name="Pack" package="hops.site">\n        <!-- ${TAG} hops-site:data-statement/Shipment#${statement.id} -->\n        <field name="packedDate" type="date-time"/>`
        )
        read(SITE + "data-statement/Shipment.xml").includes(
            '<link type="implements" artifact="field:hops.site.Pack.packedDate"/>'
        )
        // an upstream entity: its extension in the same file, linked by the extend-entity; its own field refused
        const read2 = site("get#HempDataStatements", {concept: "Shipment"})
        const other = site("create#HempDataStatement", {
            hash: read2.conceptInfo.hash,
            concept: "Shipment",
            text: "Shipment has a status."
        })
        const read3 = site("get#HempDataStatements", {concept: "Shipment"})
        const extended = site("add#HempDataModel", {
            hash: read3.conceptInfo.hash,
            concept: "Shipment",
            statementId: other.id,
            entity: "moqui.basic.Enumeration"
        })
        extended.target == "extend-entity:component://hops-site/entity/HopsSiteEntities.xml#moqui.basic.Enumeration"
        read("hops-site/entity/HopsSiteEntities.xml").includes('<extend-entity entity-name="Enumeration" package="moqui.basic"/>')
        refusal("add#HempDataModel", {
            component: "hops-site",
            rootId: ROOT,
            concept: "Shipment",
            statementId: other.id,
            entity: "moqui.basic.Enumeration",
            field: "description"
        }).includes("is a field of the upstream entity moqui.basic.Enumeration")
        // the page says how a new entity gets its key: the field made with it is checked as the key, or one is added
        const said = parameters => {
            ec.screen
                .makeTest()
                .rootScreen("component://dev-aide/screen/DevAide.xml")
                .render("TechnicalDesign/DataStatements/Built/addDataModel", Object.assign({component: "hops-site", rootId: ROOT,
                    builtHash: site("get#HempDataStatements", {concept: "Shipment"}).conceptInfo.hash, concept: "Shipment",
                    statementId: other.id}, parameters), "post")
            const messages = String(ec.message.getMessagesString() || "")
            ec.message.clearAll()
            return messages
        }
        said({newEntity: "hops.site.Box", field: "boxId", fieldType: "id"}).includes("Check PK on boxId")
        said({newEntity: "hops.site.Crate", field: "madeDate", fieldType: "date"}).includes("Add field here: crateId")
    }
})

// Process Outlines (§7.4): steps added and moved; the built-for link to a service with its tag in the service file, in
// one change set; an unnamed ECA rule refused; the link taken out with its tag.
feature("a process outline's steps are moved, and its built-for link goes with its tag", {
    expect() {
        const made = site("create#HempProcessOutline", {
            title: "Reserve Inventory",
            trigger: "An order is placed",
            activities: ["story/Fulfilment#a3col"]
        })
        made.outline == "ReserveInventory"
        const first = site("create#HempProcessStep", {outline: "ReserveInventory", text: "find the order's items"})
        const second = site("create#HempProcessStep", {outline: "ReserveInventory", text: "reserve each item"})
        const read0 = site("get#HempProcessOutlines", {outline: "ReserveInventory"})
        read0.items.map(item => item.id) == [first.id, second.id]
        site("move#HempProcessStep", {hash: read0.file.hash, outline: "ReserveInventory", stepId: second.id, direction: "up"})
        site("get#HempProcessOutlines", {outline: "ReserveInventory"}).items.map(item => item.id) == [second.id, first.id]
        read0.file.activities.map(activity => activity.reference) == ["hops-site:story/Fulfilment#a3col"]
        read0.file.trigger == "An order is placed"
        const service = "service:hops.site.PackServices.pack#Shipment"
        const linked = site("link#HempBuilt", {reference: "process/ReserveInventory", type: "implements", artifact: service})
        linked.targetPath == "hops-site/service/hops/site/PackServices.xml"
        read("hops-site/service/hops/site/PackServices.xml").includes(
            `<services>\n    <!-- ${TAG} hops-site:process/ReserveInventory -->\n    <service verb="pack" noun="Shipment">`
        )
        read(SITE + "process/ReserveInventory.xml").includes(`<link type="implements" artifact="${service}"/>`)
        refusal("link#HempBuilt", {
            component: "hops-site",
            rootId: ROOT,
            reference: "process/ReserveInventory",
            type: "implements",
            artifact: "seca:component://hops-site/service/HopsSite.secas.xml#hops.site.PackServices.pack#Shipment:post-service"
        }).includes("an ECA rule with no id")
        refusal("link#HempBuilt", {
            component: "hops-site",
            rootId: ROOT,
            reference: "process/ReserveInventory",
            type: "maps",
            artifact: "field:moqui.basic.Enumeration.description"
        }).includes("may not be written from process-outline")
        site("unlink#HempBuilt", {reference: "process/ReserveInventory", type: "implements", artifact: service})
        read("hops-site/service/hops/site/PackServices.xml") == FILES["hops-site/service/hops/site/PackServices.xml"]
        !read(SITE + "process/ReserveInventory.xml").includes('type="implements"')
        renderTui("TechnicalDesign/ProcessOutlines", {outline: "ReserveInventory"}).out.includes("reserve each item")
    }
})

// System Interfaces (§7.4) and Data Mapping (§7.3): a field mapped to an entity field (usage: no tag) is listed by entity.
feature("an interface field's mapping is listed by entity in Data Mapping", {
    expect() {
        site("create#HempSystemInterface", {title: "Ship Notice", format: "JSON", transport: "REST call from the carrier"})
            .interface == "ShipNotice"
        const field = site("create#HempInterfaceField", {
            interface: "ShipNotice",
            label: "Status",
            description: "the shipment's status"
        })
        field.id.startsWith("f")
        site("add#HempLink", {
            reference: "interface/ShipNotice#" + field.id,
            type: "maps",
            artifact: "field:moqui.basic.Enumeration.enumCode"
        })
        // the component's own first; another loaded set's mappings may follow
        const mapping = site("get#HempDataMapping", {entity: "Enumeration"})
        mapping.mappings.filter(row => row.field == "enumCode").map(row => [row.from, row.kind, row.component]) ==
            [["hops-site:interface/ShipNotice#" + field.id, "interface", "hops-site"]]
        mapping.entities.map(row => row.entity) == ["moqui.basic.Enumeration"]
        site("get#HempDataMapping", {entity: "moqui.basic.StatusItem"}).mappings.every(
            row => row.entity == "moqui.basic.StatusItem"
        )
        site("get#HempSystemInterfaces", {interface: "ShipNotice"}).items[0].maps == ["field:moqui.basic.Enumeration.enumCode"]
        const page = renderTui("TechnicalDesign/DataMapping", {entity: "Enumeration"})
        page.ok && page.out.includes("moqui.basic.Enumeration.enumCode")
        renderTui("TechnicalDesign/SystemInterfaces", {interface: "ShipNotice"}).out.includes("REST call from the carrier")
    }
})

// The activity pickers' one read (get#HempActivities), bounded, by text and by reference.
feature("get#HempActivities finds activities by their sentence and by reference, bounded", {
    expect() {
        const found = site("get#HempActivities", {term: "COLLECTS"})
        found.activities.map(row => row.reference).includes("hops-site:story/Fulfilment#a3col")
        found.activities.find(row => row.reference == "hops-site:story/Fulfilment#a3col").label ==
            "Fulfil Order: Carrier collects the shipment."
        const one = site("get#HempActivities", {limit: 1})
        one.activities.length == 1 && one.truncated == true
        site("get#HempActivities", {reference: "story/Fulfilment#a3col"}).activities.map(row => row.id) == ["a3col"]
        site("get#HempActivities", {reference: "story/Fulfilment#azzzz"}).activities.length == 0
    }
})

// A whole story deleted only while no other file links to it; an experience story retitled and deleted.
feature("a story is deleted only while nothing links to it, and an experience story is retitled and deleted", {
    expect() {
        site("create#HempStory", {title: "Scratch"})
        site("create#HempStory", {title: "Scratch Summary"})
        const added = site("add#HempActivity", {story: "ScratchSummary", actors: "Customer", action: "scratches"})
        site("set#HempActivityDetail", {story: "ScratchSummary", activityId: added.id, detail: "story/Scratch"})
        refusal("delete#HempStory", {component: "hops-site", rootId: ROOT, story: "Scratch"}).includes(
            "hops-site:story/Scratch is not deleted: 1 link names it or what is in it, from hops-site:story/ScratchSummary"
        )
        site("delete#HempStory", {story: "ScratchSummary"}).saved.length == 1
        read(SITE + "story/ScratchSummary.xml") == null
        // the story's scenario goes with it: a board linking the scenario, and a spec's tag naming its step, refuse it
        fixture().setup(ROOT, {
            [SITE + "scenario/Scratch.xml"]: `${XML}<test-scenario story="story/Scratch" title="Scratch">
    <step id="c1aaa"><text>scratch</text></step>
</test-scenario>
`,
            [SITE + "board/Talk.excalidraw"]: `{"elements":[{"id":"x","link":"${TAG}hops-site:scenario/Scratch"}]}`,
            "hops-site/test/Scratch.spec.js": `// ${TAG} hops-site:scenario/Scratch#c1aaa\nfeature("scratch", {expect() {}})\n`
        })
        refusal("delete#HempStory", {component: "hops-site", rootId: ROOT, story: "Scratch"}).includes(
            "2 links name it or what is in it, from "
        )
        refusal("delete#HempStory", {component: "hops-site", rootId: ROOT, story: "Scratch"}).includes("hops-site:board/Talk")
        fixture().setup(ROOT, {[SITE + "board/Talk.excalidraw"]: `{"elements":[]}`})
        refusal("delete#HempStory", {component: "hops-site", rootId: ROOT, story: "Scratch"}).includes("test/Scratch.spec.js:1")
        fixture().setup(ROOT, {"hops-site/test/Scratch.spec.js": `feature("scratch", {expect() {}})\n`})
        site("delete#HempStory", {story: "Scratch"}).saved.length == 2
        read(SITE + "story/Scratch.xml") == null
        read(SITE + "scenario/Scratch.xml") == null
        site("create#HempExperienceStory", {actor: "Customer", title: "Buying"})
        const read0 = site("get#HempExperience", {actor: "Customer"})
        read0.hash.length > 0
        site("update#HempExperienceStory", {hash: read0.hash, actor: "Customer", title: "Buying online"})
        site("get#HempExperience", {actor: "Customer"}).title == "Buying online"
        refusal("delete#HempExperienceStory", {
            component: "hops-site",
            rootId: ROOT,
            hash: read0.hash,
            actor: "Customer"
        }).includes("changed since it was read")
        site("delete#HempExperienceStory", {actor: "Customer"}).saved.length == 1
        read(SITE + "experience/Customer.xml") == null
        // by the screen: the page drawn in place no longer asks for the actor whose story is gone
        site("create#HempExperienceStory", {actor: "Packer", title: "Packing"})
        const gone = ec.screen
            .makeTest()
            .rootScreen("component://dev-aide/screen/DevAide.xml")
            .renderMode("tui")
            .render(
                "Requirements/Experience/deleteStory",
                {component: "hops-site", rootId: ROOT, actor: "Packer", hash: site("get#HempExperience", {actor: "Packer"}).hash},
                "post"
            )
        gone.errorMessages.length == 0
        read(SITE + "experience/Packer.xml") == null
        JSON.parse(gone.output).screenParameters.actor === ""
    }
})

// The hashes of the non-story reads, given back with a write: a file changed since is refused; a narrative renamed with
// no text keeps its text.
feature("a write at a stale hash of actors.xml is refused, and a narrative renamed alone keeps its text", {
    expect() {
        const read0 = site("get#HempActors", {})
        read0.hash.length > 0 && read0.path == "hops-site/hemp/actors.xml"
        site("update#HempActor", {hash: read0.hash, actorId: "Packer", description: "packs the orders"})
        refusal("update#HempActor", {
            component: "hops-site",
            rootId: ROOT,
            hash: read0.hash,
            actorId: "Packer",
            description: "late"
        }).includes("hops-site:actors changed since it was read; reload")
        site("get#HempBusinessCase", {}).hash == ""
        site("set#HempNarrative", {title: "Mission", text: "We ship & pack."})
        const read1 = site("get#HempBusinessCase", {})
        site("set#HempNarrative", {hash: read1.hash, title: "Mission", newTitle: "Our mission"})
        site("get#HempBusinessCase", {}).narratives == [{title: "Our mission", text: "We ship & pack."}]
        site("get#HempActivityObjectives", {activity: "story/Fulfilment#a3col"}).hash == site("get#HempBusinessCase", {}).hash
    }
})

// get#HempActivities over an indexed set (Dev AIDE's own, loaded): from the artifact index when it is built, else its
// files; a story title matches all of its activities, and the component asked for comes first.
feature("get#HempActivities matches a story title, the component asked for first", {
    expect() {
        const found = call(S + "get#HempActivities", {component: "dev-aide", term: "models data and defines", limit: 50})
        const references = found.activities.map(row => row.reference)
        // a5p2b's sentence has none of the words: its story's title has them
        references.includes("dev-aide:story/TechnicalDesign#a5p2b")
        references.every(reference => reference.startsWith("dev-aide:"))
        call(S + "get#HempActivities", {component: "dev-aide", limit: 3}).activities.every(row => row.component == "dev-aide")
    }
})

// A Screen Outline (User Interface Design, plans/archive/Dev-HEMP.md 7.2, H20) built with one operation a submit and
// handed to the screen builder: Create screen makes a subscreen of the fixture's Pack screen with the outline's tag and
// a form for its form element tagged with the element, and the outline's prototype link, in one change set; a second
// Create screen is refused while that screen is there; Finish makes the prototype the implementation; an element linked
// to the form adds itself to the form's tag; an attached image is named for the outline; the Screen Flow has the
// button's target. The Screen Outline and Screen Flow Diagram screens are rendered once each, in the terminal's mode.
const outlineOf = name => site("get#HempOutline", {outline: name})
feature("an outline is built, its screen created, finished and linked, and the screens show it", {
    expect() {
        site("create#HempOutline", {title: "Ship"}).name == "Ship"
        const created = site("create#HempOutline", {title: "Pack"})
        created.reference == "hops-site:outline/Pack"
        const section = site("create#HempOutlineSection", {outline: "Pack", hash: outlineOf("Pack").hash, title: "Shipment"}).id
        const form = site("create#HempOutlineElement", {
            outline: "Pack",
            hash: outlineOf("Pack").hash,
            sectionId: section,
            kind: "form",
            label: "Packed quantities"
        }).id
        site("create#HempOutlineField", {
            outline: "Pack",
            hash: outlineOf("Pack").hash,
            elementId: form,
            label: "Quantity"
        }).id.startsWith("f")
        const button = site("create#HempOutlineElement", {
            outline: "Pack",
            hash: outlineOf("Pack").hash,
            sectionId: section,
            kind: "button",
            label: "Ship it",
            response: "the Ship screen"
        }).id
        site("add#HempLink", {reference: "outline/Pack#" + button, type: "target", ref: "outline/Ship"}).saved.length == 1
        site("add#HempLink", {reference: "outline/Pack#" + form, type: "designs", ref: "story/Fulfilment#a3col"}).saved.length ==
            1
        // a stale hash is refused
        refusal("update#HempOutlineElement", {
            component: "hops-site",
            rootId: ROOT,
            outline: "Pack",
            hash: created.saved[0].hash,
            itemId: form,
            label: "late"
        }).includes("hops-site:outline/Pack changed since it was read; reload")
        const before = outlineOf("Pack")
        before.screen.state == "none"
        before.elements.find(element => element.id == form).designs[0].summary == "Carrier collects the shipment."
        // Create screen: the screen and the outline in one change set
        const made = site("create#HempOutlineScreen", {
            outline: "Pack",
            hash: before.hash,
            parentPath: "screen/Pack.xml",
            name: "PackScreen",
            archetype: ""
        })
        made.saved.length == 2
        made.path == "hops-site/screen/Pack/PackScreen.xml"
        made.builderUrl.startsWith(
            "/qapps/dev/Implementation/Screens/Design?rootId=" + ROOT + "&path=hops-site/screen/Pack/PackScreen.xml"
        )
        const screen = read("hops-site/screen/Pack/PackScreen.xml")
        screen.includes(`<!-- ${TAG} hops-site:outline/Pack -->\n<screen`)
        screen.includes(`<!-- ${TAG} hops-site:outline/Pack#${form} -->`)
        screen.includes('<form-single name="PackedQuantitiesForm">')
        const outline = read(SITE + "outline/Pack.xml")
        outline.includes('<link type="prototype" artifact="screen:component://hops-site/screen/Pack/PackScreen.xml"/>')
        outline.includes(
            '<link type="implements" artifact="form:component://hops-site/screen/Pack/PackScreen.xml#PackedQuantitiesForm"/>'
        )
        site("get#HempOutlines", {}).outlines.find(row => row.name == "Pack").screenState == "prototype"
        refusal("create#HempOutlineScreen", {
            component: "hops-site",
            rootId: ROOT,
            outline: "Pack",
            parentPath: "screen/Pack.xml",
            name: "PackScreen2"
        }).includes("Pack has its screen already")
        // the button linked to the form: the form's tag names both elements
        const linked = outlineOf("Pack")
        linked.screenParts
            .map(part => part.value)
            .includes("form:component://hops-site/screen/Pack/PackScreen.xml#PackedQuantitiesForm")
        site("link#HempOutlineElement", {
            outline: "Pack",
            hash: linked.hash,
            screenHash: linked.screenHash,
            itemId: button,
            artifact: "form:component://hops-site/screen/Pack/PackScreen.xml#PackedQuantitiesForm"
        }).saved.length == 2
        read("hops-site/screen/Pack/PackScreen.xml").includes(
            `<!-- ${TAG} hops-site:outline/Pack#${form} hops-site:outline/Pack#${button} -->`
        )
        // Finish
        site("finish#HempOutlineScreen", {outline: "Pack", hash: outlineOf("Pack").hash}).saved.length == 1
        read(SITE + "outline/Pack.xml").includes(
            '<link type="implements" artifact="screen:component://hops-site/screen/Pack/PackScreen.xml"/>'
        )
        outlineOf("Pack").screen.state == "finished"
        // an attached image, named for the outline, refused when it is not the image its name says
        const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13])
        site("upload#HempOutlineImage", {outline: "Pack", file: png, fileName: "drawn.png"}).name == "Pack.png"
        refusal("upload#HempOutlineImage", {
            component: "hops-site",
            rootId: ROOT,
            outline: "Pack",
            file: new Uint8Array([1, 2, 3]),
            fileName: "x.png"
        }).includes("is not the image its name says")
        outlineOf("Pack").images.map(image => image.name) == ["Pack.png"]
        site("get#HempOutlineImage", {outline: "Pack", name: "Pack.png"}).contentType == "image/png"
        // the Screen Flow
        const flow = site("get#HempScreenFlow", {})
        flow.edges.map(edge => edge.from + ">" + edge.to) == ["Pack>hops-site:outline/Ship"]
        flow.markdown.includes('n_Pack -->|"Ship it"| n_Ship')
        // what a board's frame of it reads (Open as board): each node's outline by its node id
        flow.links.n_Pack == "hemp:hops-site:outline/Pack" && flow.labels.n_Ship == "Ship"
        const boards = ec.resource.script("component://dev-aide/service/org/moqui/devaide/Boards.js")
        boards.frame("hops-site", ROOT, "flow").links.n_Ship == "hemp:hops-site:outline/Ship"
        // the screens, once each in the terminal's mode
        const render = (path, parameters) => {
            const page = ec.screen
                .makeTest()
                .rootScreen("component://dev-aide/screen/DevAide.xml")
                .renderMode("tui")
                .render(path, Object.assign({component: "hops-site", rootId: ROOT}, parameters), null)
            return {status: page.status, errors: page.errorMessages.length, out: String(page.output)}
        }
        const outlines = render("UiDesign/Outlines", {outline: "Pack"})
        outlines.status == 200 && outlines.errors == 0
        !outlines.out.includes("Error rendering") && !outlines.out.includes("Exception in render")
        outlines.out.includes('"button":"About Screen Outlines"')
        outlines.out.includes("hops-site/hemp/outline/Pack.xml")
        outlines.out.includes('"text":"finished"') && outlines.out.includes("Open in screen builder")
        outlines.out.includes("Carrier collects the shipment.") && outlines.out.includes("Pack.png")
        // the Overview's Screen (Implementation/Screens with the component): this component's screens from its outlines,
        // not the global tree (DEVA-UI-004)
        const screens = render("Implementation/Screens", {})
        screens.status == 200 && screens.errors == 0 && !screens.out.includes("Error rendering")
        screens.out.includes("Screens of hops-site's outlines")
        screens.out.includes('"finished","component://hops-site/screen/Pack/PackScreen.xml"')
        screens.out.includes("Implementation/Screens/Design?rootId=" + ROOT + "&path=hops-site/screen/Pack/PackScreen.xml")
        screens.out.includes("UiDesign/Outlines?component=hops-site") && screens.out.includes("All screens")
        !screens.out.includes("/qapps/gallery")
        const diagram = render("UiDesign/Flow", {})
        diagram.status == 200 && diagram.errors == 0
        diagram.out.includes('"button":"About the Screen Flow Diagram"')
        diagram.out.includes("Ship it") && !diagram.out.includes("flowchart LR")
        diagram.out.includes("path=board%2FScreenFlow.excalidraw&frame=flow")
    }
})

// Create screen under a screen of another component: the new one is mounted by the component's screen-extend of the
// parent, the file the framework reads (here the short path, the only one there), and a name that the parent, or that
// file, mounts another screen by is refused with what is there and nothing written, also under the component's own.
feature("a screen made under another component's is mounted by the extension that is read, and a name that is taken is refused", {
    expect() {
        const make = {outline: "Ship", hash: outlineOf("Ship").hash, parentPath: "component://example/screen/Gallery.xml", archetype: ""}
        const extension = "hops-site/screen-extend/Gallery.xml"
        const before = read(extension)
        const refused = name => refusal("create#HempOutlineScreen", Object.assign({component: "hops-site", rootId: ROOT, name}, make))
        refused("ExampleDetail").includes("component://example/screen/Gallery/ExampleDetail.xml")
        refused("Weigh").includes("component://hops-site/screen/Weigh.xml")
        // so is one that a screen of the component's own mounts from another place: the new file would not be shown
        make.parentPath = "screen/Pack.xml"
        refused("Weigh").includes("component://hops-site/screen/Pack.xml has a subscreen Weigh already, component://hops-site/screen/Weigh.xml")
        read("hops-site/screen/Pack/Weigh.xml") == null
        make.parentPath = "component://example/screen/Gallery.xml"
        read("hops-site/screen/Gallery/ExampleDetail.xml") == null && read(extension) == before
        const made = site("create#HempOutlineScreen", Object.assign({name: "ShipScreen"}, make))
        made.path == "hops-site/screen/Gallery/ShipScreen.xml" && made.saved.length == 3
        const after = read(extension)
        after.includes('<subscreens-item name="ShipScreen" location="component://hops-site/screen/Gallery/ShipScreen.xml"')
        after.includes('<subscreens-item name="Weigh" location="component://hops-site/screen/Weigh.xml"/>')
        read("hops-site/screen-extend/example/screen/Gallery.xml") == null
    }
})

// Review (P5, §7.5) on a story of its own, Delivery: a round of the Implementation Review has an item for each activity,
// the Business Analyst's marks and the Expert User's acceptance record who and when and change the activities' derived
// state on the story rows (a stale hash refused, an unmarked item not accepted), and a later round's items are the ones
// marked; a High Level Test Scenario made from the story is saved as a spec whose link and tags are written together,
// and the spec parses; saved again, nothing changes. Each Review screen is rendered once, in the terminal's mode.
feature("a review round's marks change the activities' state, and a scenario saved as a spec writes its link and tags together", {
    expect() {
        site("create#HempStory", {title: "Delivery"})
        const ship = site("add#HempActivity", {story: "Delivery", actors: "Carrier", action: "delivers the shipment"}).id
        const sign = site("add#HempActivity", {story: "Delivery", actors: "Customer", action: "signs for the shipment"}).id
        const started = site("start#HempReviewRound", {story: "Delivery"})
        started.round == 1 && started.itemCount == 2
        const file = read(SITE + "review/Delivery.xml")
        file.includes('<implementation-review story="story/Delivery"') && file.includes('started-by="john.doe"')
        pinOf(file, "reviews", "story/Delivery#" + ship) != ""
        const read0 = site("get#HempReview", {story: "Delivery"})
        read0.items.map(item => item.activityText) == ["Carrier delivers the shipment.", "Customer signs for the shipment."]
        read0.items.map(item => item.state) == ["gap", "gap"]
        const [first, second] = read0.items.map(item => item.id)
        site("mark#HempReviewItem", {
            hash: read0.hash,
            story: "Delivery",
            itemId: first,
            support: "supported",
            note: "as written"
        })
        // the review changed since read0: refused
        refusal("mark#HempReviewItem", {
            component: "hops-site",
            rootId: ROOT,
            hash: read0.hash,
            story: "Delivery",
            itemId: second,
            support: "not-supported"
        }).includes("hops-site:review/Delivery changed since it was read; reload")
        site("mark#HempReviewItem", {story: "Delivery", itemId: second, support: "not-supported"})
        site("accept#HempReviewItem", {story: "Delivery", itemId: first, accepted: "true"})
        refusal("accept#HempReviewItem", {
            component: "hops-site",
            rootId: ROOT,
            story: "Delivery",
            itemId: second,
            accepted: "true"
        }).includes("the Expert User accepts an activity once the Business Analyst marked it")
        const marked = site("get#HempReview", {story: "Delivery"}).items
        marked[0].supportBy == "john.doe" && marked[0].acceptedBy == "john.doe" && marked[0].note == "as written"
        marked[0].supportDate.endsWith("Z")
        const rows = site("get#HempStory", {story: "Delivery"}).rows
        stateOf(rows, ship) == "accepted"
        stateOf(rows, sign) == "not-supported"
        site("get#HempReview", {story: "Delivery", support: "not-supported"}).items.map(item => item.id) == [second]
        // a later round: its items are the ones marked, the earlier round's are below and refused
        site("start#HempReviewRound", {story: "Delivery", hash: site("get#HempReview", {story: "Delivery"}).hash}).round == 2
        const later = site("get#HempReview", {story: "Delivery"})
        later.rounds.length == 2 && later.earlierItems.length == 2 && later.items.every(item => item.support == "")
        stateOf(site("get#HempStory", {story: "Delivery"}).rows, ship) == "gap"
        refusal("mark#HempReviewItem", {
            component: "hops-site",
            rootId: ROOT,
            story: "Delivery",
            itemId: first,
            support: "supported"
        }).includes("of an earlier round")
        site("mark#HempReviewItem", {story: "Delivery", itemId: later.items[0].id, support: "not-applicable"})
        stateOf(site("get#HempStory", {story: "Delivery"}).rows, ship) == "not-applicable"

        // a High Level Test Scenario, and Save as spec
        const made = site("create#HempScenario", {story: "Delivery"})
        made.scenario == "Delivery" && made.stepCount == 2
        const scenario = read(SITE + "scenario/Delivery.xml")
        scenario.includes('<test-scenario story="story/Delivery" title="Delivery"')
        pinOf(scenario, "tests", "story/Delivery#" + sign) != ""
        const steps = site("get#HempScenarios", {scenario: "Delivery"}).steps
        steps.map(step => step.text) == ["Carrier delivers the shipment.", "Customer signs for the shipment."]
        const saved = site("save#HempScenarioSpec", {
            scenario: "Delivery",
            hash: site("get#HempScenarios", {scenario: "Delivery"}).file.hash
        })
        saved.specPath == "hops-site/test/acceptance/Delivery.spec.js" && saved.featureCount == 2 && saved.saved.length == 2
        const spec = read("hops-site/test/acceptance/Delivery.spec.js")
        spec.includes(`// ${TAG} hops-site:scenario/Delivery\nspec({})\n`)
        spec.includes(
            `// ${TAG} hops-site:scenario/Delivery#${steps[1].id}\nfeature("2. Customer signs for the shipment.", {\n    ignore: "not written yet",`
        )
        read(SITE + "scenario/Delivery.xml").includes(
            '<link type="spec" artifact="script:component://hops-site/test/acceptance/Delivery.spec.js"/>'
        )
        // it parses as a script: a spec file's body
        new Function(spec) != null
        // saved again: every step has its feature, nothing is written
        const again = site("save#HempScenarioSpec", {scenario: "Delivery"})
        again.featureCount == 0 && again.saved.length == 0
        const listed = site("get#HempScenarios", {scenario: "Delivery"})
        listed.steps.every(step => step.inSpec)
        const own = listed.specs.find(found => found.path == "test/acceptance/Delivery.spec.js")
        own.suite == "acceptance" && own.scenarios == ["Delivery"]
        listed.stories.every(story => story.name != "Delivery")
    }
})

// A link is changed since when its activity says something else than when it was made or last confirmed
// (plans/archive/Dev-HEMP.md
// 3.3): a mark on the lists, never a state, until Still fits. Of the review, only the last round's link; a rename of the
// actor renews the pins, so it marks nothing. The two Review screens and the Data Statements are rendered here, marked, and the dialog once.
feature("a link whose activity is reworded is marked until Still fits, and a renamed actor marks nothing", {
    expect() {
        const rowOf = parameters =>
            site("get#HempStory", Object.assign({story: "Delivery"}, parameters)).rows.find(row => row.text.includes("delivers"))
        const before = rowOf({})
        const ship = before.id
        before.changed == 0
        const signs = site("get#HempStory", {story: "Delivery"}).rows.find(row => row.text.includes("signs for")).id
        site("create#HempDataStatement", {
            concept: "Shipment",
            text: "Shipment has a delivered date.",
            activities: ["story/Delivery#" + ship, "story/Delivery#" + signs]
        })
        site("update#HempActivity", {
            story: "Delivery",
            activityId: ship,
            actors: "Carrier",
            action: "delivers the shipment to the door"
        })
        const answer = site("get#HempStory", {story: "Delivery", changedOnly: true})
        const marked = answer.rows.find(row => row.text.includes("delivers"))
        marked.changed == 3 && marked.state == before.state
        // a step's badge in the lanes
        ec.resource
            .script("component://dev-aide/service/org/moqui/devaide/HempScreens.js")
            .editorRows(answer, false, true, null)
            .map(row => row.changedText) == ["Changed since (3)"]
        const reference = "hops-site:story/Delivery#" + ship
        const {links} = site("get#HempChangedLinks", {reference})
        links.map(link => link.type).sort() == ["designs", "reviews", "tests"]
        // this root has no git: no old sentence, and all else works
        links.every(link => link.now == "Carrier delivers the shipment to the door." && link.was == "" && !link.readOnly)

        const review = renderTui("Review/Implementation", {story: "Delivery"})
        review.ok && review.out.includes("Round 2, started") && review.out.includes("Customer signs for the shipment.")
        review.out.includes('"button":"About the Implementation Review"') && review.out.includes('"button":"Changed since"')
        const dialog = renderTui("Requirements/Stories/Edit/Changed", {story: "Delivery", reference})
        dialog.ok && dialog.out.includes("Carrier delivers the shipment to the door.")
        dialog.out.includes("What it said then is not in the versions of its story that were read.")
        dialog.out.includes('"All still fit"') && dialog.out.includes('"Still fits"')
        const scenarios = renderTui("Review/TestScenarios", {scenario: "Delivery"})
        scenarios.out.includes('"button":"Changed since"')
        scenarios.ok &&
            scenarios.out.includes("hops-site/hemp/scenario/Delivery.xml") &&
            scenarios.out.includes("test/acceptance/Delivery.spec.js")
        // a step's Tests opens the activity it tests at its row in the story editor (HEMP-UI-004)
        scenarios.out.includes(`Requirements/Stories/Edit?component=hops-site&rootId=${ROOT}&story=Delivery&onlyActivity=${ship}`)

        // by story flow the mark is on the row of the activity reworded, not on the other one of the same statement
        const {flow} = site("get#HempDataStatements", {})
        flow.filter(row => row.changed).map(row => row.reference) == [reference]
        const statements = renderTui("TechnicalDesign/DataStatements", {})
        statements.ok &&
            statements.out.includes("Shipment has a packed date. (Shipment)") &&
            statements.out.includes("Shipment has a delivered date. (Shipment)") &&
            statements.out.includes('"button":"About Data Statements"') &&
            statements.out.includes('"button":"Changed since"')

        // what is confirmed is what was shown: refused when the activity says something else by then
        const shown = {links: links.map(({from, type, to, seen}) => ({from, type, to, seen}))}
        refusal("confirm#HempLinks", {rootId: ROOT, from: links[0].from, type: links[0].type, to: reference, seen: "00000000"}).includes(
            "was changed since it was shown"
        )
        site("confirm#HempLinks", shown).confirmed == 3
        rowOf({}).changed == 0
        const pin = pinOf(read(SITE + "scenario/Delivery.xml"), "tests", "story/Delivery#" + ship)
        pin == links[0].seen
        site("rename#HempActor", {actorId: "Carrier", name: "Courier"})
        const renamed = rowOf({})
        renamed.sentence.includes("Courier") && renamed.changed == 0
        const renewed = pinOf(read(SITE + "scenario/Delivery.xml"), "tests", "story/Delivery#" + ship)
        renewed != "" && renewed != pin
    }
})

// A link to an activity (a scenario step's Tests, an Activities dialog's Open, a board shape) opens the story editor at
// its row: the url carries the id, and the editor's rows narrow to the activity and its alternate flows, each keeping its
// number. No screen is rendered.
feature("a link to an activity opens the story editor at its row and its alternate flows", {
    expect() {
        const lib = ec.resource.script("component://dev-aide/service/org/moqui/devaide/HempScreens.js")
        lib.storyUrl("hops-site:story/Fulfilment#a3col", "hops-site", "Edit", ROOT) ==
            `/qapps/dev/Requirements/Stories/Edit?component=hops-site&rootId=${ROOT}&story=Fulfilment&onlyActivity=a3col`
        lib.storyUrl("hops-site:story/Fulfilment", "hops-site", "View", ROOT).endsWith("&story=Fulfilment")
        const rows = [
            {rowKind: "activity", id: "a1", number: "1"},
            {rowKind: "activity", id: "a2", number: "2"},
            {rowKind: "activity", id: "a2b", number: "2a", depth: 1},
            {rowKind: "break"},
            {rowKind: "activity", id: "a3", number: "3"}
        ]
        const second = lib.activityRows(rows, "a2")
        second.rows.map(row => row.id) == ["a2", "a2b"]
        second.text.startsWith("Only activity 2 and its alternate flows")
        lib.activityRows(rows, "a3").rows.map(row => row.id) == ["a3"]
        lib.activityRows(rows, "a9").rows.length == 0
        lib.activityRows(rows, "a9").text == "The story has no activity a9."
    }
})
