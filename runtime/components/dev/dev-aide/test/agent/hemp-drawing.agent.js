// A drawing to a Screen Outline (the skill hemp-outline, "From a drawing"; docs/tools/Dev-AIDE.md), opt-in as the pictures
// of the tools component are: no recording has it and no baseline names it, and a model not known to see skips it.
//   moqui test dev-aide --agents --spec hemp-drawing --llm-profile claude-sonnet
// images/whiteboard.png is a photo of a whiteboard: a list of the tasks of a contributor's groups with a filter and an
// Accept button, and beside it a "weather ??" box that no activity needs.

const DIR = "component://example/hemp/outline"
const STORY = "component://example/hemp/story/GroupManagerReviewsGroupTasks.xml"
const textOf = (location) => ec.resource.getLocationReference(location).getText()
const outlines = () => (ec.resource.getLocationReference(DIR).getDirectoryEntries() || [])
    .map((entry) => entry.getFileName()).filter((name) => name.endsWith(".xml"))
let before = []

agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    setup() {
        ec.artifactExecution.disableAuthz()
        const row = ec.entity.makeValue("moqui.server.InstancePreference")
        row.setFields({ settingKey: "devaide.siteComponents", preferenceValue: "example" }, true, null, null)
        row.createOrUpdate()
    },
    cleanup() {
        ec.entity.find("moqui.server.InstancePreference").condition("settingKey", "devaide.siteComponents").deleteAll()
        ec.artifactExecution.enableAuthz()
    },
    tasks: [
        {
            name: "outline a screen from a photo of a whiteboard",
            start: { path: "/apps/dev/UiDesign/Outlines", parameters: { component: "example" } },
            say: "Draft the screen outline of this whiteboard in the example component. It is for the Contributor of the story " +
                "Group Manager reviews group tasks, who looks at the tasks of their groups and accepts one. Leave out what " +
                "no activity of the story needs, and tell me what you left out.",
            attach: "component://dev-aide/test/agent/images/whiteboard.png",
            approvals: ["approve"],
            setup() { before = outlines() },
            cleanup() {
                outlines().filter((name) => !before.includes(name))
                    .forEach((name) => ec.resource.getLocationReference(`${DIR}/${name}`).delete())
            },
            expect: {
                called: [{ tool: "skill", args: { name: "hemp-outline" } }, { tool: "propose_edit" }],
                results: [{ tool: "propose_edit", result: /1 of 1 files? written/ }],
                answer: /weather/i,
            },
            verify() {
                const made = outlines().filter((name) => !before.includes(name))
                assert(made.length == 1, `one outline was not written: ${made.join(", ")}`)
                const outline = textOf(`${DIR}/${made[0]}`)
                // what is drawn: the columns as fields, the button, and not the sample rows nor the box no activity needs
                for (const drawn of [/task/i, /group/i, /milestone/i, /due/i, /accept/i]) assert(drawn.test(outline), `${drawn} is not in the outline`)
                for (const left of [/weather/i, /Acme|Order labels/]) assert(!left.test(outline), `${left} is in the outline`)
                const known = [...textOf(STORY).matchAll(/<activity id="([a-z0-9]+)"/g)].map((match) => match[1])
                const links = [...outline.matchAll(/ref="story\/GroupManagerReviewsGroupTasks#([a-z0-9]+)"/g)].map((match) => match[1])
                assert(links.includes("amwzl"), "nothing designs the activity that accepts a task")
                links.forEach((id) => assert(known.includes(id), `the outline names no activity ${id}`))
            },
        },
    ],
})
