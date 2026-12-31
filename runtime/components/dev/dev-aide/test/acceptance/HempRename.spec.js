// Renames over the HEMP sets of two unloaded components and an implementation file, on a throw-away root
// (test/GuidedFixture.js): a story renamed rewrites the links and tags that name it in both components, renames its analysis
// with it and leaves an alias; an actor renamed is renamed in every activity, and marks no link to one as changed since.
// Each rule has its Rust test (src/hemp/rename_tests.rs, pins_tests.rs), and HempArtifacts.spec.js renames a graphic design
// with its mockup and its tag: here they are together, through the services. Each rename reads the files of every root that
// may be written, about a second.
// Run: ./moq accept dev-aide --spec HempRename
const fixture = () => ec.resource.script("component://dev-aide/test/GuidedFixture.js")
const ROOT = "dev-aide-hemp-rename"
const SITE = "hren-site/hemp/"
const BASE = "hren-base/hemp/"
const XML = '<?xml version="1.0" encoding="UTF-8"?>\n'
// built so that the index's scan of this file does not read the fixture's tags as this spec's own
const TAG = "hemp" + ":"
const SCREEN = "hren-site/screen/Pack.xml"
const FILES = {
    [SITE + "actors.xml"]: `${XML}<actors>
    <actor name="Customer"/>
    <actor name="Packer"/>
</actors>
`,
    [SITE + "story/Summary.xml"]: `${XML}<process-story title="Summary">
    <activity id="as0mm" actors="Customer" detail="story/Fulfil"><action>buys and receives goods</action></activity>
</process-story>
`,
    [SITE + "story/Fulfil.xml"]: `${XML}<process-story title="Fulfil Order">
    <activity id="a1ord" actors="Customer"><action>places an order</action></activity>
    <activity id="a2pck" actors="Packer"><action>packs the shipment</action></activity>
</process-story>
`,
    [SITE + "requirements.xml"]: `${XML}<requirements>
    <requirement id="r1chk"><text>Every shipment is checked.</text><link type="requires" ref="story/Fulfil#a2pck"/></requirement>
</requirements>
`,
    [SITE + "analysis/Fulfil.xml"]: `${XML}<analysis story="story/Fulfil">
    <gap id="n1gap"><text>Nothing packs today.</text><link type="analysed" ref="story/Fulfil#a2pck"/></gap>
</analysis>
`,
    [SCREEN]: `${XML}<!-- ${TAG} hren-site:story/Fulfil -->
<screen>
    <!-- ${TAG} hren-base:story/Returns#a7k2x -->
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
    <section id="s1ref"><element id="e1ref"><link type="designs" ref="hren-site:story/Fulfil#a2pck"/></element></section>
</screen-outline>
`
}
const MADE = [SITE + "story/Fulfilment.xml", SITE + "analysis/Fulfilment.xml", SITE + "scenario/Fulfilment.xml"]
const read = path => fixture().read(ROOT, path)
const site = (noun, parameters) =>
    call("org.moqui.devaide.HempServices." + noun, Object.assign({component: "hren-site", rootId: ROOT}, parameters))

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

feature("a story renamed rewrites what names it in both components, renames its analysis and leaves an alias", {
    expect() {
        const out = site("move#HempFile", {path: "story/Fulfil", name: "Fulfilment"})
        out.reference == "hren-site:story/Fulfilment"
        out.rootPath == "hren-site/hemp/story/Fulfilment.xml"
        read(SITE + "story/Fulfil.xml") == null
        read(SITE + "analysis/Fulfil.xml") == null
        read(SITE + "story/Fulfilment.xml").includes('<process-story title="Fulfil Order" was="story/Fulfil">')
        const analysis = read(SITE + "analysis/Fulfilment.xml")
        analysis.includes('story="story/Fulfilment" was="analysis/Fulfil"')
        analysis.includes('ref="story/Fulfilment#a2pck"')
        read(SITE + "story/Summary.xml").includes('detail="story/Fulfilment"')
        read(SITE + "requirements.xml").includes('ref="story/Fulfilment#a2pck"')
        read(BASE + "outline/Refund.xml").includes('ref="hren-site:story/Fulfilment#a2pck"')
        read(SCREEN) == FILES[SCREEN].replace("hren-site:story/Fulfil ", "hren-site:story/Fulfilment ")
        out.skipped.length == 0
    }
})

feature("an actor renamed is renamed in the activities, renews the pins of the links to them and marks none", {
    expect() {
        site("create#HempScenario", {story: "Fulfilment"}).stepCount == 2
        const pinNow = () =>
            (/<link type="tests" ref="story\/Fulfilment#a2pck" pin="([0-9a-f]{8})"\/>/.exec(read(SITE + "scenario/Fulfilment.xml")) || [])[1]
        const pin = pinNow()
        pin != null
        site("rename#HempActor", {actorId: "Packer", name: "Loader"})
        const row = site("get#HempStory", {story: "Fulfilment"}).rows.find(row => row.id == "a2pck")
        row.sentence.includes("Loader") && row.changed == 0
        pinNow() != null && pinNow() != pin
    }
})
