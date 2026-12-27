// The last artifacts of the book's diagram (plans/archive/Dev-HEMP.md H38; HempArtifactServices.xml): the example
// component's Graphic Design, Deployment and Migration Plan and documentation page are read with what each links to;
// and on a throw-away root (test/GuidedFixture.js) a graphic design keeps its rules, its mockup and its style sheet's
// tag through a rename; a plan keeps each kind of item in its own list, a step's activity is marked when it is
// reworded, and an actor a step names is not deleted; a design of another repository is changed from its page's dialog;
// and a page made from a story has its steps as headings and goes with its link and tag.
// Each of the three screens is rendered once, in the terminal's mode, on the example set.
// Run: ./moq test dev-aide --spec HempArtifacts
const fixture = () => ec.resource.script("component://dev-aide/test/GuidedFixture.js")
const ROOT = "dev-aide-hemp-artifacts"
const S = "org.moqui.devaide.HempServices."
const A = "org.moqui.devaide.HempArtifactServices."
const SITE = "harts-site/hemp/"
const XML = '<?xml version="1.0" encoding="UTF-8"?>\n'
// The fixture's tags, built so that the index's scan of this file does not read them as this spec's own.
const TAG = "hemp" + ":"
const FILES = {
    [SITE + "actors.xml"]: `${XML}<actors>
    <actor name="Customer"/>
    <actor name="Packer"/>
</actors>
`,
    [SITE + "story/Fulfil.xml"]: `${XML}<process-story title="Fulfil Order">
    <activity id="a1ord" actors="Customer"><action>places an order</action></activity>
    <activity id="a2pck" actors="Customer"><action>gets the shipment</action></activity>
</process-story>
`,
    [SITE + "outline/Pack.xml"]: `${XML}<screen-outline title="Pack a shipment">
    <link type="documents" file="docs/Gone.md"/>
    <link type="documents" file="component://example/docs/Group-Tasks.md"/>
</screen-outline>
`,
    "harts-site/screen/site.css": ".late { color: red; }\n"
}
const MADE = [
    SITE + "graphic-design/Look.xml",
    SITE + "graphic-design/Look.png",
    SITE + "graphic-design/Style.xml",
    SITE + "graphic-design/Style.png",
    SITE + "deployment/GoLive.xml",
    "harts-site/docs/Fulfil.md"
]

const read = path => fixture().read(ROOT, path)
const site = (service, parameters) => call(service, Object.assign({component: "harts-site", rootId: ROOT}, parameters))
// a refused call: its error, taken off the messages
function refusal(service, parameters) {
    ec.service
        .sync()
        .name(service)
        .parameters(Object.assign({component: "harts-site", rootId: ROOT}, parameters))
        .call()
    const errors = String(ec.message.getErrors())
    ec.message.clearErrors()
    return errors
}
const render = (path, parameters) =>
    ec.screen
        .makeTest()
        .rootScreen("component://dev-aide/screen/DevAide.xml")
        .renderMode("tui")
        .render(path, parameters, null)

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

feature("the example set's graphic design, deployment plan and page are read and shown with what they link to", {
    when() {
        designs = call(A + "get#HempGraphicDesigns", {component: "example", design: "GroupTasks"})
        plans = call(A + "get#HempDeploymentPlans", {component: "example", plan: "GoLive"})
        pages = call(A + "get#HempDocumentation", {component: "example"})
        cards = call("org.moqui.devaide.OverviewServices.get#HempOverview", {component: "example"}).cards
        const pageOf = (path, parameters) => {
            const page = render(path, parameters)
            return {problems: page.errorMessages.length, text: String(page.output)}
        }
        designPage = pageOf("UiDesign/GraphicDesign", {component: "example", design: "GroupTasks"})
        planPage = pageOf("Implementation/Deployment", {component: "example", plan: "GoLive"})
        documentPage = pageOf("Implementation/Documentation", {component: "example"})
    },
    then() {
        const countOf = name => cards.find(card => card.name == name)
        designs.file.images == ["GroupTasks.svg"]
        designs.file.outlines == ["example:outline/GroupTasksByMilestone"]
        designs.withoutDesign.length == 0
        designs.rules.map(rule => rule.title) == ["Color", "Type", "Spacing"]
        countOf("Graphic Design").countText == "1 design, 3 style rules"
        countOf("Graphic Design").coverageText == "1 of 1 outlines with one"
        plans.environments.length == 2 && plans.migrations.length == 2 && plans.steps.length == 4
        plans.file.migrationMade == 1
        plans.steps[2].actorNames == "Group Manager" && plans.steps[2].links[0].type == "serves"
        countOf("Deployment and Migration Plan").coverageText == "1 of 2 migration items with a service or data file"
        pages.pages.map(page => page.file) == ["docs/Group-Tasks.md"]
        pages.pages[0].title == "Planning the group's tasks"
        pages.pages[0].documents.every(row => row.linked && row.tagged) && pages.pages[0].documentsCount == 2
        pages.without.map(row => row.name) == ["WorkPlanningAndManagement"]
        countOf("End User Documentation").countText == "1 page linked"
        designPage.problems == 0 && designPage.text.includes("The three columns have the same width")
        planPage.problems == 0 && planPage.text.includes("closes the spreadsheet for changes and exports it")
        documentPage.problems == 0 && documentPage.text.includes("1 of 2 stories and 1 of 1 outlines have a page.")
    }
})

feature("a graphic design is renamed with its mockup, and its style sheet's tag follows it", {
    expect() {
        site(A + "create#HempGraphicDesign", {title: "Look", description: "The packing screens"}).design == "Look"
        const design = () => site(A + "get#HempGraphicDesigns", {design: "Look"})
        const rule = site(A + "create#HempStyleRule", {design: "Look", title: "Color", text: "Late is red."}).id
        site(A + "update#HempStyleRule", {design: "Look", ruleId: rule, reason: "Seen from afar."}).saved.length == 1
        design().rules[0].text == "Late is red." && design().rules[0].reason == "Seen from afar."
        site(S + "add#HempLink", {reference: "graphic-design/Look", type: "styles", ref: "outline/Pack"}).saved.length == 1
        const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13])
        site(A + "upload#HempMockup", {design: "Look", file: png, fileName: "drawn.png"}).name == "Look.png"
        site(S + "link#HempBuilt", {
            reference: "graphic-design/Look#" + rule,
            type: "code",
            file: "screen/site.css"
        }).saved.length == 2
        read("harts-site/screen/site.css").startsWith(`/* ${TAG} harts-site:graphic-design/Look#${rule} */\n`)
        site(S + "move#HempFile", {path: "graphic-design/Look", name: "Style"}).reference == "harts-site:graphic-design/Style"
        const renamed = site(A + "get#HempGraphicDesigns", {design: "Style"})
        renamed.file.images == ["Style.png"] && renamed.files.length == 1
        renamed.file.outlines == ["harts-site:outline/Pack"]
        site(A + "get#HempMockup", {design: "Style", name: "Style.png"}).contentType == "image/png"
        read("harts-site/screen/site.css").startsWith(`/* ${TAG} harts-site:graphic-design/Style#${rule} */\n`)
        // a name that an image of another design could have
        refusal(S + "move#HempFile", {path: "graphic-design/Style", name: "Style-2"}).includes("no graphic design name")
        site(A + "remove#HempMockup", {design: "Style", name: "Style.png"}).name == "Style.png"
    }
})

feature("a plan keeps each kind of item in its list, marks a reworded activity, and keeps the actor its step names", {
    expect() {
        site(A + "create#HempDeploymentPlan", {title: "Go live"}).plan == "GoLive"
        const plan = () => site(A + "get#HempDeploymentPlans", {plan: "GoLive"})
        const step = site(A + "create#HempCutoverStep", {plan: "GoLive", text: "packs the first order", actors: "Packer"}).id
        site(A + "create#HempMigrationItem", {plan: "GoLive", title: "Open orders", check: "their number"}).saved.length == 1
        site(A + "create#HempEnvironment", {plan: "GoLive", title: "Production"}).saved.length == 1
        read(SITE + "deployment/GoLive.xml").match(/<(environment|migration|step) /g) == ["<environment ", "<migration ", "<step "]
        // the activity a step serves keeps the pin of what it says
        site(S + "add#HempLink", {reference: "deployment/GoLive#" + step, type: "serves", ref: "story/Fulfil#a1ord"}).saved.length == 1
        plan().file.changed == 0
        site(S + "update#HempActivity", {story: "Fulfil", activityId: "a1ord", action: "places an order by phone"}).saved.length == 1
        plan().file.changed == 1 && plan().steps[0].changed == 1
        refusal(S + "delete#HempItem", {reference: "actors#Packer"}).includes("step of a deployment")
        refusal(A + "update#HempCutoverStep", {plan: "GoLive", hash: "stale", stepId: step, text: "x"}).includes("changed since it was read")
    }
})

// The example's page has no tag for the outline, so its Remove writes in the throw-away root alone.
feature("the page's dialog changes a design of another repository, and a page that is not there documents nothing", {
    expect() {
        const lib = ec.resource.script("component://dev-aide/service/org/moqui/devaide/HempScreens.js")
        const page = {component: "example", rootId: call(A + "get#HempDocumentation", {component: "example"}).rootId, file: "docs/Group-Tasks.md"}
        page.rootId != ROOT && site(A + "get#HempDocumentation", {}).outlineDocumented == 1
        lib.writeDocument("unlink#HempBuilt", Object.assign({reference: "harts-site:outline/Pack"}, page)).saved.length == 1
        !read(SITE + "outline/Pack.xml").includes("component://example")
        const pages = site(A + "get#HempDocumentation", {})
        pages.pages.find(row => row.file == "docs/Gone.md").missing
        pages.outlineDocumented == 0 && pages.without.some(row => row.name == "Pack")
        // a root that is not the loaded one, as a worktree's: its link would be in one tree and the tag in the other
        const other = {component: "harts-site", rootId: ROOT, file: "docs/Fulfil.md", reference: "example:outline/GroupTasksByMilestone"}
        const kept = lib.writeDocument("link#HempBuilt", other)
        const refused = String(ec.message.getErrors())
        const cleared = ec.message.clearErrors()
        !kept.saved && !cleared && refused.includes("only with the designs of its own repository")
    }
})

feature("a page made from a story has its steps as headings, and its link and tag go together", {
    expect() {
        const made = site(A + "create#HempPage", {reference: "story/Fulfil"})
        made.file == "docs/Fulfil.md" && made.saved.length == 2
        read("harts-site/docs/Fulfil.md") ==
            `# Fulfil Order\n<!-- ${TAG} harts-site:story/Fulfil -->\n\n## Customer places an order by phone\n\n## Customer gets the shipment\n`
        read(SITE + "story/Fulfil.xml").includes('<link type="documents" file="docs/Fulfil.md"/>')
        const pages = site(A + "get#HempDocumentation", {})
        pages.storyDocumented == 1 && pages.without.map(row => row.name) == ["Pack"]
        refusal(A + "create#HempPage", {reference: "story/Fulfil"}).includes("is there already")
        site(S + "unlink#HempBuilt", {reference: "story/Fulfil", type: "documents", file: "docs/Fulfil.md"}).saved.length == 2
        !read("harts-site/docs/Fulfil.md").includes(TAG) && !read(SITE + "story/Fulfil.xml").includes("documents")
    }
})
