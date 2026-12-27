// The Boards of a HEMP set (plans/archive/Dev-HEMP.md §7.6, H23 to H26), service/org/moqui/devaide/Boards.js: Draw
// sketch's skeleton of the example outline as data (a frame per section in order, a shape per element labelled and
// linked to it) and only what a sketch lacks; Open as board's Mermaid of the example story (a lane per actor, each node
// its activity's id and linked to it); and on a throw-away root (test/GuidedFixture.js) with one unloaded component,
// hbrd-site, a board saved through the editor's save transition with its preview in the runtime's cache (never in the
// root), a preview with active content not kept, a Save at a stale hash answered as a conflict and a scene that may not
// be saved (an element type, a link off the allowlist) refused; the list's one render with the preview and the board
// editor's, in the terminal's mode (its own tui template), with the board's texts and links; and Make activity (H35):
// the order and the words of the notes, and the activities, the notes' links and the board written together or not at
// all. Run: ./moq test dev-aide --spec HempBoards
const fixture = () => ec.resource.script("component://dev-aide/test/GuidedFixture.js")
const boards = () => ec.resource.script("component://dev-aide/service/org/moqui/devaide/Boards.js")
const ROOT = "dev-aide-hemp-boards"
const SITE = "hbrd-site/hemp/"
const XML = '<?xml version="1.0" encoding="UTF-8"?>\n'
const OUTLINE = "hemp:example:outline/GroupTasksByMilestone#"
const FILES = {
    [SITE + "actors.xml"]: `${XML}<actors><actor name="Packer"/></actors>
`,
    [SITE + "story/Pack.xml"]: `${XML}<process-story title="Pack">
    <activity id="a1pck" actors="Packer"><action>packs the shipment</action></activity>
</process-story>
`,
    [SITE + "outline/Packing.xml"]: `${XML}<screen-outline title="Packing">
    <section id="s1top" title="Shipment">
        <element id="e1frm" kind="form" label="Packed"><field id="f1qty" label="Quantity"/></element>
        <element id="e2btn" kind="button" label="Pack"/>
    </section>
</screen-outline>
`
}
const MADE = [SITE + "board/Talk.excalidraw", SITE + "board/Notes.excalidraw"]
// the preview's place in the runtime's cache, and its key
const CACHED = "runtime://tmp/dev-aide/board-previews/hbrd-site/" + ROOT + "/board/Talk"
const dropCache = () => [".svg", ".key"].forEach(ext => ec.resource.getLocationReference(CACHED + ext).delete())
const SCENE =
    JSON.stringify({
        type: "excalidraw",
        version: 2,
        elements: [
            {
                id: "t1",
                type: "text",
                text: "Who packs?",
                x: 0,
                y: 0,
                width: 80,
                height: 20,
                version: 1,
                link: "hemp:hbrd-site:story/Pack#a1pck"
            },
            {
                id: "r1",
                type: "rectangle",
                x: 0,
                y: 40,
                width: 80,
                height: 40,
                version: 1,
                link: "artifact:entity:moqui.basic.Enumeration"
            },
            {
                id: "gone",
                type: "rectangle",
                x: 0,
                y: 40,
                width: 80,
                height: 40,
                version: 2,
                isDeleted: true,
                link: "hemp:hbrd-site:story/Gone#a9xxx"
            }
        ],
        appState: {},
        files: {}
    }) + "\n"
const PREVIEW = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>'

const dev = () => ec.screen.makeTest().rootScreen("component://dev-aide/screen/DevAide.xml")
// the whiteboard's Save: the board and the hash it was read at in the extra path, the scene and preview in the body
const save = parameters =>
    JSON.parse(
        String(
            dev().render(
                "Boards/Board/saveBoard/hbrd-site/" + ROOT + "/board/Talk/" + (parameters.baseHash || "-"),
                {scene: parameters.scene, preview: parameters.preview},
                "post"
            ).output
        )
    )

spec({
    setupSpec() {
        login("john.doe")
        fixture().cleanup(ROOT, Object.keys(FILES).concat(MADE))
        dropCache()
        fixture().setup(ROOT, FILES)
    },
    cleanupSpec() {
        fixture().cleanup(ROOT, Object.keys(FILES).concat(MADE))
        dropCache()
    }
})

// A set with no board yet has no board/ directory: the list asks list#Directory with missingOk, which answers no entries
// and missing rather than an error the service call would log (HEMP-UI-008); without it, the error stays.
feature("a set with no board/ directory lists no boards, and no error is raised for it", {
    expect() {
        const ws = parameters => {
            const out = ec.service.sync().name("org.moqui.devaide.WorkspaceServices.list#Directory").parameters(parameters).call() || {}
            const errors = String(ec.message.getErrorsString() || "")
            ec.message.clearErrors()
            return {out, errors}
        }
        const optional = ws({rootId: ROOT, path: SITE + "board", missingOk: true})
        optional.errors == "" && optional.out.missing === true && optional.out.entries.length == 0
        ws({rootId: ROOT, path: SITE + "board"}).errors.includes("board")
        const listed = boards().list("hbrd-site", ROOT)
        !ec.message.hasError()
        listed.rows.every(row => !String(row.path).startsWith("board/"))
    }
})

feature(
    "Draw sketch makes a frame per section and a shape per element of the example outline, and adds only what a sketch lacks",
    {
        expect() {
            const text = String(
                ec.resource.getLocationReference("component://example/hemp/outline/GroupTasksByMilestone.xml").getText()
            )
            const out = boards().sketchSkeleton("example", "GroupTasksByMilestone", text, [])
            const frames = out.skeleton.filter(e => e.type == "frame")
            frames.map(frame => frame.name) == ["Top Section", "Main Section"]
            out.total == 8 && out.elements.length == 8
            out.skeleton.filter(e => e.link).map(e => e.link) ==
                ["e14wi", "e73by", "exi4u", "e3oqe", "edhz6", "e0go7", "erw02", "eujdd"].map(id => OUTLINE + id)
            // each kind's wireframe shape: the button's label on it, the form's and table's titles over them, the field's box
            const byLink = id => out.skeleton.find(e => e.link == OUTLINE + id)
            byLink("e73by").type == "rectangle" && byLink("e73by").label.text == "Select"
            out.skeleton.find(e => e.id == "e14wi-title").text == "Milestone and Group Form"
            out.skeleton.filter(e => e.id.startsWith("e14wi-f")).map(e => e.text) ==
                ["Project drop-down", "Milestone drop-down", "Group drop-down"]
            out.skeleton.find(e => e.id == "e0go7-title").text == "For each task in each column"
            out.skeleton.find(e => e.id == "e0go7-h0").label.text == "Task ID"
            out.skeleton.find(e => e.id == "erw02-label").text == "Assigned to drop-down"
            // every shape in the frame of its section, in the outline's order
            frames[0].children.includes("e14wi") && frames[0].children.includes("e73by") && !frames[0].children.includes("exi4u")
            out.skeleton
                .filter(e => e.type != "frame")
                .every(e => frames.filter(frame => frame.children.includes(e.id)).length == 1)
            // a sketch that shows the top section's elements: only the others, and no frame drawn again
            const more = boards().sketchSkeleton("example", "GroupTasksByMilestone", text, [OUTLINE + "e14wi", OUTLINE + "e73by"])
            more.elements == ["exi4u", "e3oqe", "edhz6", "e0go7", "erw02", "eujdd"]
            !more.skeleton.some(e => e.type == "frame" || e.link == OUTLINE + "e14wi")
            // the service reads the outline of a set through the Workspace
            const served = call("org.moqui.devaide.BoardServices.draw#HempSketch", {
                component: "hbrd-site",
                rootId: ROOT,
                outline: "Packing"
            })
            served.outline == "hbrd-site:outline/Packing" && served.elements == ["e1frm", "e2btn"]
            served.skeleton.filter(e => e.link).map(e => e.link) ==
                ["hemp:hbrd-site:outline/Packing#e1frm", "hemp:hbrd-site:outline/Packing#e2btn"]
        }
    }
)

feature("the list names what a board links to by each item's label, with the references as its title", {
    expect() {
        const long = "Tasks of the selected milestone, each with its estimate, its actual hours and who it is assigned to"
        const links = [
            {reference: "example:outline/GroupTasksByMilestone#e0go7", summary: "For each task in each column"},
            {reference: "example:outline/GroupTasksByMilestone#e73by", summary: long},
            {reference: "entity:moqui.basic.Enumeration", summary: ""}
        ]
        const line = boards().linksLine(links, "example")
        line.text.startsWith("For each task in each column, Tasks of the selected milestone, each with its")
        line.text.includes("…, entity:moqui.basic.Enumeration") && !line.text.includes("assigned to")
        line.title == "outline/GroupTasksByMilestone#e0go7, outline/GroupTasksByMilestone#e73by, entity:moqui.basic.Enumeration"
        const many = boards().linksLine(
            Array.from({length: 8}, (_, n) => ({reference: "example:story/S#a" + n, summary: "Step " + n})),
            "example"
        )
        many.text == "Step 0, Step 1, Step 2, Step 3, Step 4, Step 5 and 2 more"
        many.title.endsWith("story/S#a5 and 2 more")
    }
})

feature("Open as board makes the example story's flow as Mermaid, a lane per actor and each node its activity, linked to it", {
    expect() {
        const answer = call("org.moqui.devaide.HempServices.get#HempStory", {
            component: "example",
            story: "GroupManagerReviewsGroupTasks"
        })
        const flow = boards().storyMermaid(answer)
        const lines = flow.mermaid.split("\n")
        lines[0] == "flowchart LR"
        lines[1] == '    subgraph lane1["Group Manager"]'
        lines.includes('    subgraph lane2["Contributor"]')
        lines.some(line => line.startsWith('        amn0l["1. reviews tasks assigned to a group they manage'))
        lines.some(line => line.startsWith('        a3wcn["5. review outstanding tasks') && line.includes("(with Contributor)"))
        lines.some(line => line.startsWith('        ao6g9["9. When Contributor has no tasks assigned to them'))
        // the primary flow in order, dotted across a paragraph break
        lines.includes("    amn0l --> ax09q") && lines.includes("    ax09q -.-> a286g") && lines.includes("    ag6qc -.-> ao6g9")
        Object.keys(flow.links).length == 10
        flow.links.a3wcn == "hemp:example:story/GroupManagerReviewsGroupTasks#a3wcn"
        flow.labels.amn0l.startsWith("1. reviews tasks")
        boards().storyBoardPath("GroupManagerReviewsGroupTasks") == "board/GroupManagerReviewsGroupTasksFlow.excalidraw"
    }
})

feature(
    "a board is saved through the save transition with its preview, a Save at a stale hash is a conflict, and a script element is refused",
    {
        expect() {
            const first = save({scene: SCENE, preview: PREVIEW, baseHash: ""})
            first.hash && !first.error
            fixture().read(ROOT, SITE + "board/Talk.excalidraw") == SCENE
            // the preview in the runtime's cache with the board's hash, never in the root
            String(ec.resource.getLocationReference(CACHED + ".svg").getText()) == PREVIEW
            JSON.parse(String(ec.resource.getLocationReference(CACHED + ".key").getText())).hash == first.hash
            fixture().read(ROOT, SITE + "board/Talk/preview.svg") == null && !first.previewNote
            // a Save given the hash the board had before (none: it was new) is answered, and nothing is written
            const stale = save({scene: SCENE.replace("Who packs?", "Mine"), baseHash: ""})
            stale.conflict == true && stale.diskHash == first.hash && stale.error.includes("Someone saved this board")
            fixture().read(ROOT, SITE + "board/Talk.excalidraw") == SCENE
            const refused = save({scene: SCENE.replace('"type":"rectangle"', '"type":"embeddable"'), baseHash: first.hash})
            refused.error.includes("A board holds no embeddable")
            const linked = save({
                scene: SCENE.replace("hemp:hbrd-site:story/Pack#a1pck", "javascript:alert(1)"),
                baseHash: first.hash
            })
            linked.error.includes("A board's link is to a HEMP item")
            save({scene: SCENE.replace("hemp:hbrd-site:story/Pack#a1pck", "ftp://host/x"), baseHash: first.hash}).error.includes(
                "link"
            )
            fixture().read(ROOT, SITE + "board/Talk.excalidraw") == SCENE
            // a preview with a script is not kept: the board is saved and the answer says why
            const second = save({
                scene: SCENE,
                preview: PREVIEW.replace("<rect", "<script>x()</script><rect"),
                baseHash: first.hash
            })
            second.hash && second.previewNote.includes("active content")
            String(ec.resource.getLocationReference(CACHED + ".svg").getText()) == PREVIEW
        }
    }
)

// The list (Boards/List.xml, an XML screen) and the board editor (Board.xml, whose tui template is a dynamic container
// of BoardTui.xml), each rendered once in the terminal's mode.
feature(
    "the list shows the board with its links, and the editor in the terminal its name, texts and links with the browser link",
    {
        expect() {
            const list = dev().renderMode("tui").render("Boards/List", {component: "hbrd-site", rootId: ROOT}, null)
            const listed = String(list.output)
            list.status == 200 && list.errorMessages.length == 0 && !listed.includes("Error rendering")
            // a set the index does not read: its links show in the editor; the preview of the last kept Save is gone stale
            listed.includes('"text":"Talk"') &&
                listed.includes("open it to see its links") &&
                !listed.includes("/Boards/Board/preview?")
            listed.includes('"button":"About Boards"') &&
                listed.includes("New board") &&
                listed.includes("Draw sketch") &&
                listed.includes("Open a story as a board")
            !listed.includes("Gone#a9xxx")
            const editor = dev()
                .renderMode("tui")
                .render("Boards/Board", {component: "hbrd-site", rootId: ROOT, path: "board/Talk.excalidraw"}, null)
            const container = String(editor.output)
            container.includes('"t":"dynamicContainer"') &&
                container.includes("/Boards/BoardTui?component=hbrd-site&path=board%2FTalk.excalidraw&rootId=" + ROOT)
            const twin = dev()
                .renderMode("tui")
                .render("Boards/BoardTui", {component: "hbrd-site", rootId: ROOT, path: "board/Talk.excalidraw"}, null)
            const out = String(twin.output)
            twin.status == 200 && twin.errorMessages.length == 0 && !out.includes("Error rendering")
            out.includes('"text":"Talk"') && out.includes("Who packs?")
            out.includes("Packer packs the shipment.") &&
                out.includes("/qapps/dev/Requirements/Stories/Edit?component=hbrd-site&rootId=" + ROOT + "&story=Pack")
            out.includes("entity:moqui.basic.Enumeration")
            out.includes(
                "Draw it in the browser: /qapps/dev/Boards/Board?component=hbrd-site&rootId=" +
                    ROOT +
                    "&path=board%2FTalk.excalidraw"
            )
        }
    }
)

// the whiteboard's upload, in a session
feature("an image put on a board is written into the board's directory", {
    when() {
        const name = "a".repeat(40) + ".png"
        const found = () => boards().imageLocation("hbrd-site", ROOT, "board/Talk.excalidraw", name)
        const before = found().error
        const out = dev().render("Boards/Board/uploadImage/hbrd-site/" + ROOT + "/board/Talk",
            {file: uploadedFile(name, "\x89PNG\r\n\x1a\n" + "0".repeat(20), "image/png", true)}, "post")
        ec.message.clearErrors()
        const after = found()
        if (!after.error) ec.resource.getLocationReference(after.location).delete()
        return {before, status: out.status, output: String(out.output), after}
    },
    then({before, status, output, after}) {
        before == "Image not found"
        status == 200 && output.includes("attachmentName")
        after.error == null && after.contentType == "image/png"
    }
})

// propose_edit's board: an agent gives shapes and links, and the server makes the file's text, which the editor opens and
// Boards.js would save; its links may be to HEMP items, and nothing else it may not hold gets in.
feature("what an agent draws on a board file is made by the server, beside what is there", {
    expect() {
        const make = parameters => {
            const out = ec.service.sync().name("org.moqui.devaide.BoardServices.make#HempBoardText").parameters(parameters).call() || {}
            const error = String(ec.message.getErrorsString() || "")
            ec.message.clearErrors()
            return Object.assign({}, out, {error})
        }
        const items = [{text: "Pack", link: "hemp:hbrd-site:story/Pack#a1pck"}, {text: "Ship"}]
        const drawn = make({text: SCENE, board: {items, links: [{from: "Pack", to: "Ship"}], frame: "Flow"}})
        // each shape by its words and link, as the card says them
        drawn.error == "" && drawn.words.startsWith('Draws 2 shapes: "Pack" (with a link to hemp:hbrd-site:story/Pack#a1pck), "Ship".\nDraws 1 arrow')
        drawn.words.includes('"Flow"')
        boards().sceneProblem(drawn.text) == ""
        const scene = JSON.parse(drawn.text)
        scene.elements.map(e => e.id) == ["t1", "r1", "pack", "pack-text", "ship", "ship-text", "pack-to-ship", "flow"]
        scene.elements.every(e => e.version >= 1) && scene.elements.slice(2).every(e => e.index)
        const changed = make({text: drawn.text, board: {changes: [{id: "ship", delete: true}]}})
        changed.words.startsWith('Deletes the rectangle "Ship"') && !changed.text.includes("pack-to-ship")
        make({text: drawn.text, board: {changes: [{id: "ship", x: 0, y: 40}]}}).words.includes("overlaps")
        make({text: "", board: {items: [{text: "First"}]}}).text.includes('"First"')
        make({text: SCENE, board: {items: [{text: "x", link: "javascript:alert(1)"}]}}).error.includes("a web address, hemp:, artifact:, mailto:")
        make({text: SCENE, board: {items: [{shape: "iframe"}]}}).error.includes("iframe is no shape")
    }
})

feature("a note's words are its condition, the actors it names and what they do", {
    expect() {
        const actors = [
            {id: "Packer", name: "Packer"},
            {id: "PackLead", name: "Packer Lead"},
            {id: "other:Shipper", name: "Shipper"}
        ]
        const words = text => boards().wordsOf(text, actors)
        words("When all items are picked,\n Packer  packs the shipment.") ==
            {condition: "When all items are picked", actors: ["Packer"], action: "packs the shipment"}
        words("packer lead and Shipper: load the truck") ==
            {condition: "", actors: ["PackLead", "other:Shipper"], action: "load the truck"}
        words("Packers meet, then pack") == {condition: "", actors: [], action: "Packers meet, then pack"}
        words("Packer and the driver talk") == {condition: "", actors: ["Packer"], action: "and the driver talk"}
        words("Who packs?") == {condition: "", actors: [], action: "Who packs?"}
        // a name is a whole word, and an arrow after one is no dash
        words("Packer's list is checked") == {condition: "", actors: [], action: "Packer's list is checked"}
        words("Shipper-facing team calls back") == {condition: "", actors: [], action: "Shipper-facing team calls back"}
        words("Packer - weighs it") == {condition: "", actors: ["Packer"], action: "weighs it"}
        words("Packer -> Shipper") == {condition: "", actors: ["Packer"], action: "-> Shipper"}
        // the condition ends where an actor's name follows, else at the first comma
        words("When A, B and C are ready, Packer packs") ==
            {condition: "When A, B and C are ready", actors: ["Packer"], action: "packs"}
        words("If it is late, call, then wait") == {condition: "If it is late", actors: [], action: "call, then wait"}
    }
})

// The editor's Make activity, by its two transitions: what it asks about the notes, and the notes made activities.
feature("notes become activities in the order of the board, each linked to its own, with the board and the story in one change set", {
    expect() {
        const shape = (id, x, y, extra) =>
            Object.assign({id, type: "rectangle", x, y, width: 100, height: 60, version: 1, versionNonce: 1, link: null}, extra)
        const words = (id, of, text) => ({id, type: "text", containerId: of, text, x: 0, y: 0, width: 80, height: 20, version: 1})
        const scene =
            JSON.stringify({
                type: "excalidraw",
                version: 2,
                elements: [
                    shape("n3", 0, 200),
                    words("w3", "n3", "Clerk files the slip"),
                    shape("n2", 300, 10),
                    words("w2", "n2", "If it is late, Packer calls the customer"),
                    shape("n1", 0, 0),
                    words("w1", "n1", "Packer weighs the box"),
                    shape("old", 500, 0, {link: "hemp:hbrd-site:story/Pack#a1pck"}),
                    words("w0", "old", "Packs it")
                ],
                appState: {},
                files: {}
            }) + "\n"
        const post = (name, parameters) => JSON.parse(String(dev().render("Boards/Board/" + name, parameters, "post").output))
        const asked = post("noteActivities", {
            component: "hbrd-site",
            rootId: ROOT,
            story: "Pack",
            scene,
            ids: ["n3", "w2", "n2", "n1", "old"]
        })
        asked.notes.map(note => note.id) == ["n1", "n2", "n3"]
        asked.notes[1].condition == "If it is late" && asked.notes[1].actors == ["Packer"]
        asked.linked.map(note => note.text) == ["Packs it"]
        asked.rows.map(row => row.value) == ["a1pck"]
        const board = () => fixture().read(ROOT, SITE + "board/Notes.excalidraw")
        const story = () => fixture().read(ROOT, SITE + "story/Pack.xml")
        const before = story()
        const make = (hash, extra) =>
            post(
                "makeActivities/hbrd-site/" + ROOT + "/board/Notes/" + (hash || "-"),
                Object.assign(
                    {
                        scene,
                        story: "Pack",
                        storyHash: asked.story.hash,
                        previousSiblingId: "a1pck",
                        notes: asked.notes.concat([{id: "old", text: "Packs it", action: "packs"}])
                    },
                    extra
                )
            )
        // a story that changed since it was read, and a board that did, are left as they are, both of them
        const refused = make("", {storyHash: "0"})
        refused.error.includes("changed since it was read") && refused.storyChanged == true
        make("0").conflict == true && make("", {previousSiblingId: "nosuch"}).storyChanged == false
        story() == before && board() == null
        const made = make("")
        !made.error && made.ids.length == 3 && made.skipped == ["Packs it"]
        made.storyUrl.includes("component=hbrd-site&rootId=" + ROOT + "&story=Pack")
        const rows = call("org.moqui.devaide.HempServices.get#HempStory", {component: "hbrd-site", rootId: ROOT, story: "Pack"}).rows
        rows.map(row => row.id) == ["a1pck"].concat(made.ids)
        rows.map(row => row.action).slice(1) == ["weighs the box", "calls the customer", "Clerk files the slip"]
        const drawn = new Map(JSON.parse(board()).elements.map(e => [e.id, e]))
        ;["n1", "n2", "n3"].map(id => drawn.get(id).link) == made.ids.map(id => "hemp:hbrd-site:story/Pack#" + id)
        drawn.get("old").link == "hemp:hbrd-site:story/Pack#a1pck" && drawn.get("n1").version == 2
        made.elements.length == 3 && made.elements.every(e => drawn.get(e.id).versionNonce == e.versionNonce)
    }
})
