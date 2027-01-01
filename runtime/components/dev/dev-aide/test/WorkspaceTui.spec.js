// The Workspace's terminal form (screen/DevAide/WorkspaceTui.xml, its own tui template) on a throw-away root: a
// directory in the run's scratch runtime, added as a root and made a git repository, never the real files. The file tree's
// transition (a directory's entries with their git letters, the open path's directories with theirs), Save, a save over a
// file changed on disk (the conflict kept for the compare) and Save mine over it; one tui render of the Workspace (its
// dynamic container at a palette link's file and line) and one of the twin, with its header, tabs, tree, editor and that
// conflict's diff (and no References for a file that defines no artifact), and a kept problem about another file named
// with its file and its line opening that file (HEMP-UI-006), with the artifacts of a file the index has, which the File
// menu's References takes; check#File's HEMP checks of a story's text, as its save finds them (HEMP-UI-007); Repositories' rows of the root opening the Workspace at it with no path, with
// its Create dialogs; and the Overview's one render in each mode with its list twin's, the HEMP artifacts by group with
// their counts and Publish for a root with site changes only; Publish's dialog in the terminal, its one render; and
// Existing System's Overlaps and Gaps, its one render.
// The directory goes with the scratch runtime.
// Run: ./moq test dev-aide --spec WorkspaceTui
const WS = "org.moqui.devaide.WorkspaceServices."
const ws = (name, params) =>
    ec.service
        .sync()
        .name(WS + name)
        .parameters(params || {})
        .call() || {}
const devAide = () => ec.screen.makeTest().rootScreen("component://dev-aide/screen/DevAide.xml")
const fixture = () => ec.factory.getRuntimePath() + "/devaide-workspace-spec"
const plain = ec.factory.getRuntimePath() + "/devaide-plain-spec"
const fileRef = relative => ec.resource.getLocationReference("file://" + fixture() + "/" + relative)
const rootOf = () => Array.from(ws("get#Roots").roots || []).find(root => root.label == "Workspace spec")
const diskText = relative => String(fileRef(relative).getText() || "")
const conflictKept = () => JSON.parse(ec.web.sessionAttributes["DevAideTui.conflict"] || "null")

spec({
    setupSpec() {
        login("john.doe")
        fileRef("a.txt").putText("one\ntwo\n")
        fileRef("sub/b.xml").putText("<screen/>\n")
        ws("store#Root", {location: fixture(), label: "Workspace spec"})
        // a plain directory is no site component: writing in it takes the full tier's upstream edits, off again at the end
        ws("set#UpstreamEdits", {enabled: true})
        ec.service.sync().name("org.moqui.devaide.VcsServices.init#Repository").parameters({rootId: rootOf().id}).call()
    },
    cleanupSpec() {
        ws("set#UpstreamEdits", {enabled: false})
        ws("delete#Root", {location: fixture()})
        ws("delete#Root", {location: plain})
        ec.web.sessionAttributes.remove("DevAideTui.conflict")
        ec.web.sessionAttributes.remove("DevAideTui.problems")
    }
})

feature("the file tree answers a directory's entries with their git letters, and the open path's directories with theirs", {
    when() {
        const rootId = rootOf().id
        const top = devAide().render("WorkspaceTui/fileTree", {rootId, treeNodeId: "#", treeOpenPath: "sub/b.xml"}, "post")
        const below = devAide().render("WorkspaceTui/fileTree", {rootId, treeNodeId: "sub"}, "post")
        return {
            rootId,
            top: top.jsonObject,
            below: below.jsonObject,
            errors: top.errorMessages.length + below.errorMessages.length
        }
    },
    then({rootId, top, below, errors}) {
        errors == 0
        rootOf().kind == "git"
        top.map(node => node.id).join(",") == "sub,a.txt"
        top[0].text == "? sub/"
        top[0].children.length == 1
        top[0].children[0].id == "sub/b.xml"
        top[1].text == "? a.txt"
        top[1].children === false
        top[1].a_attr.urlText.endsWith("/Workspace?rootId=" + encodeURIComponent(rootId) + "&path=a.txt")
        below.length == 1
        below[0].text == "? b.xml"
        below[0].a_attr.urlText.includes("path=sub%2Fb.xml")
    }
})

feature("a save writes the file read at its hash; a save over a file changed on disk keeps both texts and writes nothing", {
    when() {
        const rootId = rootOf().id
        const read = ws("get#File", {rootId, path: "a.txt"})
        const saved = devAide().render(
            "WorkspaceTui/saveFile",
            {rootId, path: "a.txt", baseHash: read.hash, fileText: "one\ntwo\nthree\n"},
            "post"
        )
        const afterSave = diskText("a.txt")
        // someone else writes it: the next save, still at the first hash, is a conflict
        fileRef("a.txt").putText("disk\n")
        const refused = devAide().render(
            "WorkspaceTui/saveFile",
            {rootId, path: "a.txt", baseHash: read.hash, fileText: "mine\n"},
            "post"
        )
        return {saved, afterSave, refused, afterConflict: diskText("a.txt"), kept: conflictKept()}
    },
    then({saved, afterSave, refused, afterConflict, kept}) {
        saved.errorMessages.length == 0
        afterSave == "one\ntwo\nthree\n"
        refused.errorMessages.length == 0
        afterConflict == "disk\n"
        kept.path == "a.txt"
        kept.text == "mine\n"
        kept.diskText == "disk\n"
    }
})

feature(
    "the Workspace in the terminal opens its terminal form at a palette link's file and line: the header, tabs, tree, editor and the conflict's diff",
    {
        when() {
            const rootId = rootOf().id
            // a save's problems kept for the file: one of its own, and one about another file (a HEMP link elsewhere the
            // save broke), which is named and whose line opens that file
            ec.web.sessionAttributes["DevAideTui.problems"] = JSON.stringify({
                rootId,
                path: "a.txt",
                hash: ws("get#File", {rootId, path: "a.txt"}).hash,
                problems: [
                    {path: rootOf().path + "/a.txt", line: 1, column: 1, severity: "warning", message: "a problem of its own"},
                    {path: rootOf().path + "/sub/b.xml", line: 3, column: 5, severity: "warning", message: "a link elsewhere"}
                ]
            })
            // a palette row's link (artifacts.rs workspace_url): the Workspace with rootId, path and line
            const workspace = devAide().renderMode("tui").render("Workspace", {rootId, path: "a.txt", line: "2"}, null)
            const page = devAide().renderMode("tui").render("WorkspaceTui", {rootId, path: "a.txt", line: "2"}, null)
            const find = nodes =>
                Array.from(nodes || [])
                    .map(node => (node.t == "dynamicContainer" ? node : find(node.c)))
                    .find(node => node)
            // the artifacts of a file the index has, which a File menu's References takes: this component's services
            const base = Array.from(ws("get#Roots").roots || []).find(one =>
                Array.from(one.components || []).some(component => component.name == "dev-aide")
            )
            const component = base.components.find(one => one.name == "dev-aide")
            const inFile = ec.service
                .sync()
                .name("org.moqui.devaide.ArtifactServices.get#ArtifactsInFile")
                .parameters({
                    rootId: base.id,
                    path: (component.path ? component.path + "/" : "") + "service/org/moqui/devaide/ArtifactServices.xml"
                })
                .call()
            return {
                rootId,
                container: find(workspace.jsonObject.c) || {},
                page,
                out: String(page.output),
                inFile: Array.from(inFile.artifacts || [])
            }
        },
        then({rootId, container, page, out, inFile}) {
            container.t == "dynamicContainer"
            container.url.includes("/WorkspaceTui?")
            container.url.includes("rootId=" + rootId)
            container.url.includes("path=a.txt")
            container.url.includes("line=2")
            page.status == 200
            page.errorMessages.length == 0
            !/Error rendering|Exception in render/.test(out)
            out.includes('"WorkspaceRoot"')
            out.includes('"WorkspaceTabs"')
            out.includes('"title":"Changes"')
            out.includes('"WorkspaceFileTree"')
            out.includes('"name":"code"')
            out.includes('"form":"WorkspaceFile"')
            out.includes('"cursorLine":2')
            out.includes("a.txt changed on disk since it was opened")
            out.includes("-disk")
            out.includes("+mine")
            out.includes("Save mine over it")
            out.includes("Take the disk's")
            out.includes("a problem of its own")
            out.includes('"sub/b.xml"')
            out.includes("Workspace?line=3&path=sub%2Fb.xml&rootId=" + encodeURIComponent(rootId))
            // a.txt defines no artifact: the File menu has no References or Browse
            !out.includes("References")
            !out.includes('"text":"Browse"')
            inFile.some(
                artifact =>
                    artifact.id == "service:org.moqui.devaide.ArtifactServices.get#ArtifactsInFile" &&
                    artifact.shortName == "get#ArtifactsInFile" &&
                    artifact.relativePath.endsWith("/ArtifactServices.xml")
            )
        }
    }
)

// check#File (the browser editor's check, the terminal's Check and its live check) finds what a save of the text finds in
// a story of a HEMP set (plans/archive/Dev-HEMP.md §8): a row with no actor and a system-specific verb, and a duplicate
// id. The text is given, not written: a file of the loaded dev-aide component's set that is not there.
feature("check#File finds a story's HEMP problems in the text, as its save would", {
    when() {
        const base = Array.from(ws("get#Roots").roots || []).find(one =>
            Array.from(one.components || []).some(component => component.name == "dev-aide")
        )
        const component = base.components.find(one => one.name == "dev-aide")
        const path = (component.path ? component.path + "/" : "") + "hemp/story/CheckWarnings.xml"
        const check = text => Array.from(ws("check#File", {rootId: base.id, path, text}).problems || [])
        return {
            warned: check(
                '<process-story title="Check Warnings">\n    <activity id="a1chk"><action>submits the order</action></activity>\n</process-story>\n'
            ),
            duplicate: check(
                '<process-story title="Check Warnings">\n    <activity id="a1chk" actors="Clerk"><action>takes the order</action></activity>\n' +
                    '    <activity id="a1chk" actors="Clerk"><action>packs the order</action></activity>\n</process-story>\n'
            )
        }
    },
    then({warned, duplicate}) {
        warned.some(problem => problem.rule == "hemp.story.no-actor" && problem.line == 2)
        warned.some(problem => problem.rule == "hemp.story.verb" && problem.line == 2)
        duplicate.some(problem => problem.rule == "hemp.duplicate-id")
    }
})

// Repositories' one render: a root's row opens the Workspace at the root, with no path, where the row's own absolute directory
// once filled Workspace's path ("... is absolute; paths are relative to their root"); and a row's upstream is the root's
// ownership, as get#Roots has it, never the branch it tracks (DEVW-UI-005: the spec's git root, upstream and tracking no
// branch, was marked "(site)"), read from the mark each root's row has
feature("Repositories' row of a root opens the Workspace at that root with no path", {
    when() {
        const rootId = rootOf().id
        // not developed here, so upstream: no site component is in it
        ws("store#Root", {location: fixture(), developed: false})
        // Add a directory, here of one that is no git repository, and of one that is not there
        const post = (path, parameters) => devAide().render("Repositories/" + path, parameters, "post").errorMessages.join()
        ec.resource.getLocationReference("file://" + plain + "/note.txt").putText("mine")
        const added = post("addRoot", {location: plain, label: "Spec plain"})
        const missing = post("addRoot", {location: plain + "/none", label: "Spec none"})
        ec.message.clearErrors()
        const rows = Array.from(ec.service.sync().name("org.moqui.devaide.VcsServices.list#Repositories").call().repositories || [])
        const page = devAide().render("Repositories", {}, null)
        const removed = post("removeRoot", {location: plain})
        const roots = Array.from(ws("get#Roots").roots || [])
        ws("store#Root", {location: fixture(), developed: true})
        const left = {root: roots.some(root => root.path == plain), file: ec.resource.getLocationReference("file://" + plain + "/note.txt").getText()}
        const out = String(page.output)
        const anchor = out.match(new RegExp('<a href="([^"]*)"[^>]*>(Workspace spec[^<]*)</a>')) || []
        const link = anchor[1] || ""
        const label = anchor[2] || ""
        return {rootId, page, out, link, label, roots, added, missing, rows, removed, left}
    },
    then({rootId, page, out, link, label, roots, added, missing, rows, removed, left}) {
        added == "" && missing.includes(plain + "/none: ")
        rows.find(row => row.path == plain).kind == "plain" && rows.find(row => row.path == plain).removable
        // what the instance found itself is not to be removed
        rows.find(row => row.rootId == rootId).removable && !rows.some(row => row.components && row.removable)
        out.includes("DevAddRootBox") && out.includes("Spec plain") && out.includes("Take Spec plain out of the Workspace?")
        removed == "" && !left.root && left.file == "mine"
        label == "Workspace spec"
        roots.find(root => root.id == rootId).upstream === true
        roots.length > 1
        roots.every(root => out.includes(`>${root.label}${root.developed ? " (developed here)" : root.upstream ? "" : " (site)"}</a>`))
        !out.includes("→ true")
        page.status == 200
        page.errorMessages.length == 0
        link.includes("Workspace?")
        link.includes("rootId=" + rootId)
        !link.includes("path=")
        // the Create dialogs Home had
        out.includes("DevAideCreateComponent")
        out.includes("Create something new")
        // a new component is loaded at once unless that is unticked (issue #328)
        out.includes("Load it now")
    }
})

// The Overview (plans/archive/Dev-HEMP.md 6): its one render in each mode, the map's page (Overview.qvue) in qvue and
// its terminal form in tui, the list twin (OverviewList.xml) in its dynamic container; and the list's one render, for
// the example component's HEMP set: a heading per group linking its page, a row per artifact type with its count and
// coverage line, linking its screen, each with About; no Publish, since the spec's root is no site's and has no git.
// The map's data, the overview transition, counts the same set. And one phase page's render (template/HempParts.xml),
// Requirements': the activity quoted, who, its artifacts and About for its chapter.
feature("the Overview maps and lists the HEMP artifacts by group with their counts, and a phase's page quotes its activity", {
    when() {
        const qvue = devAide().renderMode("qvue").render("Overview", {}, null)
        const tui = devAide().renderMode("tui").render("Overview", {component: "example"}, null)
        const data = devAide()
            .renderMode("qvt")
            .header("Accept", "application/json")
            .render("Overview/overview", {component: "example"}, null)
        const page = devAide().render("OverviewList", {component: "example"}, null)
        const out = String(page.output)
        const phases = ["Requirements", "ExistingSystem", "UiDesign", "TechnicalDesign", "Implementation", "Review"]
        const phasePage = devAide().render("Requirements", {component: "example"}, null)
        return {
            qvue,
            qvueOut: String(qvue.output),
            tui,
            tuiOut: String(tui.output),
            answer: JSON.parse(String(data.output)),
            page,
            out,
            phasesLinked: phases.every(phase => out.includes('href="/qapps/dev/' + phase + '"')),
            phasePage,
            phaseOut: String(phasePage.output)
        }
    },
    then({qvue, qvueOut, tui, tuiOut, answer, page, out, phasesLinked, phasePage, phaseOut}) {
        // the map's page, and the terminal's list in a dynamic container with the component asked for
        qvue.status == 200
        qvueOut.includes("m-pan-zoom")
        qvueOut.includes("hempCards")
        qvueOut.includes('id="OverviewPhases"') && qvueOut.includes('id="OverviewRelationships"')
        qvueOut.includes('id="OverviewCoverage"')
        tui.status == 200
        tui.errorMessages.length == 0
        tuiOut.includes('"dynamicContainer"')
        tuiOut.includes("OverviewList?component=example")
        // the map's data: the example set's counts by card, and the rows' links
        answer.hemp.component == "example"
        answer.hemp.stories == 2
        answer.hemp.cards.find(card => card.name == "Process Story").countText == "2 stories, 11 activities"
        answer.hemp.cards.find(card => card.name == "Gap Description").count == 11
        answer.hemp.components.some(item => item.value == "example")
        answer.groups[0].artifacts.find(row => row.name == "Process Story").countText == "2 stories, 11 activities"
        answer.groups[0].artifacts.find(row => row.name == "Process Story").url ==
            "/qapps/dev/Requirements/Stories?component=example"
        answer.phases.map(phase => phase.key).join(",") == "Requirements,ExistingSystem,UiDesign,TechnicalDesign,Implementation,Review"
        answer.phases[5].artifacts.some(row => row.name == "Implementation Review" && row.url == "/qapps/dev/Review/Implementation?component=example")
        // a phase's roles for its badges, the ideas' line on their row, and the states' colours the Analysis chips
        // share
        answer.phases[0].roles.join(",") == "Business Analyst,Expert User"
        answer.phases[0].artifacts.find(row => row.name == "Idea to Incorporate").countText ==
            answer.hemp.cards.find(card => card.name == "Requirement Statement").coverageText
        answer.stateColors.gap == "warning" && answer.stateColors.accepted == "positive"
        typeof answer.restart.needed == "boolean"
        // a full-tier user may publish; a reader of the view tier may not (WorkspaceReader.spec.js)
        answer.canPublish === true
        // the list
        page.status == 200
        page.errorMessages.length == 0
        !out.includes("Error rendering")
        phasesLinked
        // each artifact's screen opens on the component counted
        out.includes('href="/qapps/dev/TechnicalDesign/DataModel?component=example"')
        out.includes('href="/qapps/dev/Implementation/Services?component=example"')
        out.includes("Business Implementation")
        // each artifact links its screen
        out.includes('href="/qapps/dev/Requirements/Stories?component=example"')
        out.includes('href="/qapps/dev/UiDesign/Outlines?component=example"')
        out.includes('href="/qapps/dev/UiDesign/GraphicDesign?component=example"')
        out.includes('href="/qapps/dev/Implementation/Documentation?component=example"')
        out.includes('href="/qapps/dev/Implementation/Deployment?component=example"')
        out.includes('href="/qapps/dev/Book/The-Story-of-HEMP.md"')
        out.includes('href="/qapps/dev/Book/Gathering-Requirements.md#business-process-story"')
        // its counts and coverage, and the picker
        out.includes("2 stories, 11 activities")
        out.includes("0 activities without an actor definition")
        out.includes("23 statements")
        out.includes("OverviewComponent")
        !out.includes(">Publish ")
        // the phase's page
        phasePage.status == 200
        phasePage.errorMessages.length == 0
        phaseOut.includes("Business Analyst and Expert User gather and document requirements.")
        phaseOut.includes("HempPhaseWho")
        phaseOut.includes('href="/qapps/dev/Requirements/BusinessCase?component=example"')
        phaseOut.includes('href="/qapps/dev/Book/Gathering-Requirements.md"')
        phaseOut.includes("About Requirements")
        // its artifacts with counts, the Overview's for the component picked
        phaseOut.includes("HempPhaseComponent")
        phaseOut.includes("Artifacts of example")
        phaseOut.includes("2 stories, 11 activities")
        phaseOut.includes("0 activities without an actor definition")
    }
})

// The Overview list's Publish dialog (OverviewList/Publish.xml, plans/archive/Dev-HEMP.md H21), its one render, in the
// terminal: the spec's root holds no site component, so get#PublishActivities refuses it, and the dialog says the
// activities could not be offered and still has its summary and Publish. The offer itself is the crate's
// (src/activity/offer_tests.rs).
feature("Publish's dialog in the terminal goes on with no activity when they cannot be offered", {
    when() {
        const page = devAide().renderMode("tui").render("OverviewList/Publish", {rootId: rootOf().id}, null)
        return {page, out: String(page.output)}
    },
    then({page, out}) {
        page.status == 200
        page.errorMessages.length == 0
        out.includes("The activities could not be offered")
        out.includes("holds no site component")
        out.includes("PublishSite")
        out.includes("Summary")
    }
})

// Existing System's Overlaps and Gaps (plans/archive/Dev-HEMP.md 7.1), its one render: the example component's first
// story, which has no analysis, its activities in order each a gap by the derived state, the file the first description
// makes, the row selection's Describe the selected (upstream edits are on for the spec), and the help link to chapter
// 4. The operations and the states over an analysis are HempOps' and the crate's.
feature("Existing System lists a story's activities with their state and describes the selected", {
    when() {
        const page = devAide().render("ExistingSystem/Analysis", {component: "example"}, null)
        const out = String(page.output)
        // the State column's cells: its status-chip's span alone in a cell, between the template's comments
        const stateCells = [
            ...out.matchAll(/<td><div>(?:<!--[^>]*-->)?<span class="status-chip"[^>]*>([a-z ,]+)<\/span>\s*(?:<!--[^>]*-->)?<\/div><\/td>/g)
        ].map(match => match[1])
        return {page, out, stateCells}
    },
    then({page, out, stateCells}) {
        page.status == 200
        page.errorMessages.length == 0
        !out.includes("Error rendering")
        out.includes("Group Manager reviews group tasks")
        out.includes("reviews tasks assigned to all members of their group")
        // each row's state in its cell (this mode's text of the chip): gaps, the example component having no analysis,
        // and designed where its outline's element names the activity
        stateCells.includes("gap")
        stateCells.includes("designed")
        out.includes("hemp/analysis/GroupManagerReviewsGroupTasks.xml is made when the first description is saved.")
        out.includes("Describe the selected")
        out.includes("About Overlap and Gap Descriptions")
        out.includes('href="/qapps/dev/Book/Building-on-Existing-Systems.md"')
    }
})

feature("Save mine over it writes the text the conflict kept over the disk's", {
    when() {
        const rootId = rootOf().id
        const over = devAide().render("WorkspaceTui/saveFile", {rootId, path: "a.txt", overDisk: "true"}, "post")
        return {over, after: diskText("a.txt"), kept: conflictKept()}
    },
    then({over, after, kept}) {
        over.errorMessages.length == 0
        after == "mine\n"
        kept == null
    }
})

feature("a person who writes conf signed in a moment ago, whatever writes it; the terminal takes the password with the save", {
    when() {
        const rootId = rootOf().id
        const conf = "shop/MoquiConf.xml", SCREENS = "org.moqui.devaide.ScreenServices."
        const tell = (name, params, services = WS) => {
            const out = ec.service.sync().name(services + name).parameters({rootId, ...params}).call() || {}
            const told = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            return {out, told}
        }
        const save = (text, path = conf) => {
            const baseHash = ws("get#File", {rootId, path}).hash
            return tell("save#File", {path, text, baseHash})
        }
        fileRef(conf).putText("<moqui-conf/>\n")
        fileRef("shop/notes.txt").putText("one\n")
        fileRef("shop/notes.xml").putText("<moqui-conf/>\n")
        signedInAgo(60)
        const old = {
            save: save("<moqui-conf><!-- old --></moqui-conf>\n"),
            create: tell("create#File", {path: "store/MoquiConf.xml", text: "<moqui-conf/>\n"}),
            rename: tell("rename#Path", {path: conf, to: "shop/kept.xml"}),
            remove: tell("delete#Path", {path: "shop"}),
            // as a screen, which no rule says the file is
            moveScreen: tell("move#Screen", {path: "shop/notes.xml", to: "store/MoquiConf.xml"}, SCREENS),
            removeScreen: tell("remove#Screen", {path: conf, confirm: "true"}, SCREENS),
            replace: tell("replace#Files", {query: "moqui-conf", replacement: "other",
                files: JSON.stringify([{path: conf, hash: ws("get#File", {rootId, path: conf}).hash, matches: [0]}])})
        }
        const kept = diskText(conf)
        const other = save("two\n", "shop/notes.txt")
        const asks = [conf, "shop/notes.txt"].map(path => ws("get#File", {rootId, path}).asksRecentAuth)
        const page = String(devAide().renderMode("tui").render("WorkspaceTui", {rootId, path: conf}, null).output)
        const typed = devAide().render("WorkspaceTui/saveFile", {rootId, path: conf, baseHash: ws("get#File", {rootId, path: conf}).hash,
            fileText: "<moqui-conf><!-- typed --></moqui-conf>\n", password: "moqui"}, "post")
        const afterTyped = diskText(conf)
        const recent = save("<moqui-conf><!-- recent --></moqui-conf>\n")
        const afterRecent = diskText(conf)
        ws("delete#Path", {rootId, path: "shop"})
        return {old, kept, other, asks, page, typed, afterTyped, recent, afterRecent}
    },
    then({old, kept, other, asks, page, typed, afterTyped, recent, afterRecent}) {
        const unasked = Object.keys(old).filter(name => !old[name].told.includes("sign in again")).join()
        assert(unasked === "", unasked + " " + JSON.stringify(old))
        kept == "<moqui-conf/>\n"
        other.told == ""
        asks[0] === true && asks[1] === false
        page.includes("WorkspaceFile.password") && page.includes("ConfirmSignInDialog")
        typed.errorMessages.length == 0
        afterTyped.includes("typed")
        recent.told == "" && afterRecent.includes("recent")
    }
})
