// The HEMP book in Dev AIDE (plans/Dev-HEMP.md §9): every relative link of a chapter opens a chapter, a heading of one
// or a figure of the book; every Dev AIDE screen the book links to exists (one not built yet is named without a link);
// each XML block of the appendix is a part of the example component's hemp/ files; the figures transition sends a
// figure and refuses anything else; and the Book screen shows a chapter with the contents and finds a search's lines, in
// one render; and the menu's phase pages link chapters of the book and screens that exist.
// Run: ./moq test dev-aide --spec Book
const BOOK_JS = "component://dev-aide/service/org/moqui/devaide/Book.js"
const DEV_AIDE = "component://dev-aide/screen/DevAide.xml"
const book = () => ec.resource.script(BOOK_JS)

// The links of a markdown text outside its code blocks and code spans: [text](href) and ![alt](src), each href.
function linksOf(text) {
    const out = []
    let fence = false
    for (const line of String(text || "").split("\n")) {
        if (/^ {0,3}(```|~~~)/.test(line)) fence = !fence
        if (fence) continue
        const prose = line.replace(/`[^`]*`/g, "")
        for (const match of prose.matchAll(/!?\[[^\]]*\]\(([^)\s]+)\)/g)) out.push(match[1])
    }
    return out
}

// The problem of a relative link from the chapter `from`, or "" when it opens a chapter, a heading of one or a figure.
function relativeProblem(from, href) {
    const lib = book()
    const cut = href.indexOf("#")
    const path = cut < 0 ? href : href.slice(0, cut)
    const anchor = cut < 0 ? "" : href.slice(cut + 1)
    if (path.startsWith("figures/")) {
        return lib.figureLocation(path.slice("figures/".length)) && !anchor ? "" : from + ": " + href + " is no figure"
    }
    const target = lib.chapter(path || from)
    if (!target) return from + ": " + href + " is no chapter of the book"
    // as m-markdown's scrollToHash finds it in the page: a heading's id as rendered, or md- and the slug of the words
    const ids = lib.headings(target.text).map(heading => heading.id)
    if (anchor && !ids.includes(anchor) && !ids.includes(lib.HEADING_PREFIX + lib.slug(decodeURIComponent(anchor)))) {
        return from + ": " + href + " is no heading of " + target.file
    }
    return ""
}

// The screen location of a Dev AIDE path (Artifacts/Browse): each name a subscreens-item of the screen above or a file
// in the directory named for it; null when a name is neither.
function screenOf(path) {
    let location = DEV_AIDE
    for (const name of path.split("/").filter(part => part)) {
        const text = ec.resource.getLocationText(location) || ""
        const item = [...text.matchAll(/<subscreens-item\s[^>]*>/g)]
            .map(match => match[0])
            .find(tag => tag.includes('name="' + name + '"'))
        const declared = item && (item.match(/location="([^"]+)"/) || [])[1]
        const inDirectory = location.replace(/\.xml$/, "/") + name + ".xml"
        if (declared) location = declared
        else if (ec.resource.getLocationReference(inDirectory).getExists()) location = inDirectory
        else return null
    }
    return location
}

spec({
    setupSpec() {
        login("john.doe")
    }
})

feature("every relative link of the book opens a chapter, a heading of one or a figure", {
    when() {
        const lib = book()
        problems = []
        linkCount = 0
        for (const entry of lib.CHAPTERS) {
            const chapter = lib.chapter(entry.file)
            if (!chapter.text) problems.push(entry.file + " is empty or missing")
            for (const href of linksOf(chapter.text)) {
                if (/^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith("/")) continue
                linkCount++
                const problem = relativeProblem(entry.file, href)
                if (problem) problems.push(problem)
            }
        }
        readmeLinks = linksOf(lib.chapter("README.md").text)
        unlisted = lib.CHAPTERS.filter(entry => entry.file !== "README.md" && !readmeLinks.includes(entry.file)).map(
            entry => entry.file
        )
    },
    then() {
        problems.join("; ") == ""
        linkCount > 30
        // the contents beside the text and the README's contents name the same chapters
        unlisted.join(", ") == ""
    }
})

// The dev agent's skills (skill/, plans/Dev-HEMP.md §10) name the book's sections they work from as
// `book/<chapter>#<heading>`, which the agent reads with its source tool
feature("every section of the book a skill of the dev agent names is there", {
    when() {
        problems = []
        named = 0
        const walk = location =>
            (ec.resource.getLocationReference(location).getDirectoryEntries() || []).forEach(entry => {
                const at = location + "/" + entry.getFileName()
                if (entry.isDirectory()) return walk(at)
                if (!at.endsWith(".md")) return
                for (const match of (ec.resource.getLocationText(at) || "").matchAll(/`book\/([^`\s]+)`/g)) {
                    named++
                    const problem = relativeProblem("README.md", match[1])
                    if (problem) problems.push(at + ": " + problem)
                }
            })
        walk("component://dev-aide/skill")
    },
    then() {
        problems.join("; ") == ""
        named > 10
    }
})

feature("every Dev AIDE screen the book links to exists", {
    when() {
        const lib = book()
        missing = []
        checked = 0
        for (const entry of lib.CHAPTERS) {
            for (const href of linksOf(lib.chapter(entry.file).text)) {
                if (!href.startsWith("/qapps/dev")) continue
                const path = href.slice("/qapps/dev".length).split(/[?#]/)[0]
                checked++
                if (!screenOf(path)) missing.push(entry.file + ": " + href)
            }
        }
        bookScreen = screenOf("Book")
        noScreen = screenOf("No/Such/Screen")
    },
    then() {
        missing.join("; ") == ""
        checked > 10
        bookScreen == "component://dev-aide/screen/DevAide/Book.xml"
        noScreen == null
    }
})

// The menu's phase pages and the Overview (service/org/moqui/devaide/Hemp.js): each About, a phase's or an artifact's, opens
// a chapter or a heading of one, each artifact's link is a Dev AIDE screen, and one with no screen says so
feature("each About opens the book, each artifact linked is a screen, and one with none says so", {
    when() {
        const hemp = ec.resource.script("component://dev-aide/service/org/moqui/devaide/Hemp.js")
        const groups = hemp.groups()
        const phases = hemp.PHASES.map(phase => hemp.phase(phase.key))
        // each group's and each artifact's About, the phases' artifacts included (the Overview leaves some off)
        const abouts = groups.concat(phases).flatMap(group => [group.bookUrl].concat(group.artifacts.map(row => row.bookUrl)))
        bookProblems = abouts
            .map(url => relativeProblem("Hemp.js", url.slice("/qapps/dev/Book/".length)))
            .filter(problem => problem)
        noScreenNotes = phases
            .concat(groups)
            .flatMap(group => group.artifacts)
            .filter(row => !row.url != !!row.screenNote)
            .map(row => row.name)
        const urls = phases.concat(groups).flatMap(group => [group.url].concat(group.artifacts.map(row => row.url)))
        missingScreens = urls.filter(url => url && !screenOf(url.slice("/qapps/dev".length).split(/[?#]/)[0]))
        linked = urls.filter(url => url).length
        unknown = hemp.phase("NoSuchPhase")
    },
    then() {
        bookProblems.join("; ") == ""
        noScreenNotes.join(", ") == ""
        missingScreens.join("; ") == ""
        linked > 10
        unknown == null
    }
})

feature("a figure is found by its file name only, and Search finds the chapters' lines", {
    when() {
        const lib = book()
        figure = lib.figureLocation("GroupMilestoneWireframe1.svg")
        outside = lib.figureLocation("../README.md")
        notImage = lib.figureLocation("README.md")
        found = lib.search("idea to incorporate", 50)
        none = lib.search("no line of the book says this", 50)
        anchors = lib.headings(lib.chapter("Gathering-Requirements.md").text).map(heading => heading.id)
    },
    then() {
        figure == "component://dev-aide/book/figures/GroupMilestoneWireframe1.svg"
        outside == null
        notImage == null
        found.length > 3
        found.every(line => line.line.toLowerCase().includes("idea to incorporate"))
        found.some(
            line => line.file == "Gathering-Requirements.md" && line.heading == "Requirement statement and idea to incorporate"
        )
        none.length == 0
        anchors.includes("md-business-case")
        anchors.includes("md-writing-and-reviewing-the-how")
    }
})

feature("each XML block of the appendix is a part of one of the example component's hemp/ files", {
    when() {
        // the files as their lines without indentation, since a block shows an excerpt at the margin
        const flat = text =>
            String(text || "")
                .split("\n")
                .map(line => line.trim())
                .join("\n")
        const files = [
            "actors.xml",
            "story/WorkPlanningAndManagement.xml",
            "story/GroupManagerReviewsGroupTasks.xml",
            "experience/GroupManager.xml",
            "data-statement/ContributorGroup.xml",
            "data-statement/Task.xml",
            "data-statement/Project.xml",
            "outline/GroupTasksByMilestone.xml"
        ].map(name => flat(ec.resource.getLocationText("component://example/hemp/" + name)))
        const examples = book().chapter("Examples.md").text
        blocks = [...examples.matchAll(/```xml\n([\s\S]*?)\n```/g)].map(match => flat(match[1]))
        unmatched = blocks.filter(block => !files.some(file => file.includes(block))).map(block => block.split("\n")[0])
    },
    then() {
        blocks.length >= 7
        unmatched.join("; ") == ""
    }
})

feature("the figures transition sends a figure of the book and nothing else", {
    expect() {
        const test = ec.screen.makeTest().rootScreen(DEV_AIDE)
        const figure = test.render("Book/figures/HempArtifactDiagram.svg", null, null)
        const traversal = test.render("Book/figures/..%2FREADME.md", null, null)
        figure.status == 200
        String(figure.header("Content-Type")).startsWith("image/svg+xml")
        String(figure.header("Content-Security-Policy")).includes("sandbox")
        traversal.status == 404
    }
})

feature("the Book shows a chapter with the contents, the release and a search's lines", {
    expect() {
        const page = ec.screen
            .makeTest()
            .rootScreen(DEV_AIDE)
            .render("Book/Gathering-Requirements.md", {query: "idea to incorporate"}, null)
        page.status == 200 && page.errorMessages.length == 0
        !page.output.includes("Error rendering") && !page.output.includes("Exception in render")
        page.output.includes("BookText")
        page.output.includes("Requirement statement and idea to incorporate")
        page.output.includes("Appendix: Examples")
        page.output.includes("Released with MR Moqui " + ec.factory.moquiVersion)
        page.output.includes("lines with idea to incorporate")
    }
})
