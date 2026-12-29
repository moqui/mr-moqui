// Something read on the web kept in a page (org.moqui.resource.WikiServices capture#WikiPage, plans/archive/Autofill-Tools.md
// §3.10): with no page named it goes to today's note in the user's notes space, made on first use, and a second
// capture follows the first; a page named takes it as a new version, and a new page is made under its parent; the
// source's title is one line of text, its link kept only for http or https; another user's notes are not changed. A
// page open in the co-editor takes it through its document: moqui-collab's
// a_capture_appended_to_an_open_page_reaches_its_editors_and_the_next_save. The page's images become its files; the
// pages the user changed last are offered as places; a screenshot or a PDF is kept in the user's Files
// (FileServices capture#File). An account from outside keeps neither. A document is made a page, and a book one for each chapter.
// Run: ./moq test framework --spec WikiCapture
const W = "org.moqui.resource.WikiServices."
function invoke(verb, parameters) {
    try {
        const result =
            ec.service
                .sync()
                .name(verb.includes(".") ? verb : W + verb)
                .parameters(parameters)
                .call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}
const pageText = (wikiPageId) => {
    const info = invoke("get#WikiPageInfo", {wikiPageId})
    return info.pageReference ? String(info.pageReference.getText() ?? "") : null
}
const OTHER = "SPCAPOTHER"

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        invoke("create#WikiSpace", {wikiSpaceId: "SPWKCAP", description: "Spec captures"})
        invoke("update#WikiPage", {wikiSpaceId: "SPWKCAP", pageName: "Reading", pageText: "# Reading\n\nMy notes.\n"})
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", OTHER).disableAuthz().one() == null) {
            const other = ec.entity.makeValue("moqui.security.UserAccount")
            other.setFields({userId: OTHER, username: "spec.capture.other", userFullName: "Capture Other"}, true, null, null)
            other.create()
        }
        // for calls on other threads, where authorization is on
        const make = (entityName, fields) => ec.entity.makeValue("moqui.security." + entityName).setFields(fields, true, null, null).create()
        // of the organization: an account in no group is one from outside (WikiOutsideAccounts)
        make("UserGroup", {userGroupId: "SPEC_WKCAP", description: "Spec staff"})
        make("UserGroupMember", {userGroupId: "SPEC_WKCAP", userId: OTHER, fromDate: 0})
        make("ArtifactGroup", {artifactGroupId: "SPEC_WKCAP", description: "Spec import"})
        make("ArtifactGroupMember", {artifactGroupId: "SPEC_WKCAP", artifactName: W + "keep#ImportedPage", artifactTypeEnumId: "AT_SERVICE", inheritAuthz: "Y"})
        make("ArtifactAuthz", {artifactAuthzId: "SPEC_WKCAP", userGroupId: "ADMIN", artifactGroupId: "SPEC_WKCAP",
            authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
    },
    setup() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
})

feature("with no page named a capture goes to today's note, made on first use, and the next one follows it", {
    when() {
        const today = ec.l10n.format(ec.user.nowTimestamp, "yyyy-MM-dd")
        const first = invoke("capture#WikiPage", {markdown: "The **first** point.", sourceUrl: "https://example.com/a",
            sourceTitle: "An article"})
        const second = invoke("capture#WikiPage", {markdown: "A second one.", sourceUrl: "https://example.com/b",
            sourceTitle: "Another"})
        return {today, first, second, text: pageText(second.wikiPageId)}
    },
    then({today, first, second, text}) {
        first.error == "" && first.wikiSpaceId == "NOTES_EX_JOHN_DOE" && first.pagePath == today && first.createdRecord
        second.error == "" && second.wikiPageId == first.wikiPageId && !second.createdRecord && second.versionName
        text.startsWith("# " + today + "\n")
        text.includes("### An article\n\n[https://example.com/a](https://example.com/a) · ")
        text.includes("The **first** point.")
        text.indexOf("An article") < text.indexOf("### Another")
        text.includes("A second one.")
    }
})

feature("a page named takes the capture as a new version after its text, and a new page is made under its parent", {
    when() {
        const appended = invoke("capture#WikiPage", {wikiSpaceId: "SPWKCAP", pagePath: "Reading", markdown: "- one\n- two",
            sourceUrl: "https://example.com/list", sourceTitle: "A list"})
        const made = invoke("capture#WikiPage", {wikiSpaceId: "SPWKCAP", parentPath: "Reading", pageName: "Kept",
            markdown: "Kept text.", sourceTitle: "Kept"})
        return {appended, made, readingText: pageText(appended.wikiPageId), madeText: pageText(made.wikiPageId)}
    },
    then({appended, made, readingText, madeText}) {
        appended.error == "" && appended.pagePath == "Reading" && appended.versionName && !appended.coEdited
        readingText.startsWith("# Reading\n\nMy notes.\n\n### A list\n")
        readingText.includes("- one\n- two")
        made.error == "" && made.pagePath == "Reading/Kept" && made.createdRecord
        madeText.startsWith("# Kept\n\n### Kept\n\n")
        madeText.includes("Kept text.")
    }
})

// a space of any HTML does not clean its pages: what is captured is read as it was cleaned wherever it is put, and a board's link
// makes no HTML of what is text in the page
feature("in a space that allows any HTML a capture and a board's link bring none that runs", {
    when() {
        const page = {wikiSpaceId: "SPWKANY"}
        const capture = (pagePath, markdown) => invoke("capture#WikiPage", {...page, pagePath, markdown, sourceTitle: "T"})
        const shown = pagePath => invoke("render#WikiPage", {...page, pagePath}).pageHtml
        const CODE = "```\n<img src=x onerror=x()>\n```"
        invoke("create#WikiSpace", {...page, description: "Spec any HTML", allowAnyHtml: "Y"})
        for (const [pageName, wikiType, pageText] of [["Kept", "md", "# Kept"], ["Html", "html", "<h1>Html</h1>"], ["Script", "fancy", "text"],
            ["Plan", "excalidraw", JSON.stringify({type: "excalidraw", version: 2, elements: [], appState: {}, files: {}})]])
            invoke("update#WikiPage", {...page, pageName, wikiType, pageText})
        capture("Kept", "One <b>b</b>\n\n```\ncode")
        const closed = shown("Kept")
        capture("Kept", CODE)
        const kept = shown("Kept")
        // an indented block of code, and a definition that makes HTML of what was a link's address in the capture before it
        const refs = ["    <img src=x onerror=x()>", "[b][a](<img src=x onerror=x()>)", "[a]: /x"].map(text => (capture("Kept", text), shown("Kept")))
        capture("Html", CODE)
        const script = capture("Script", "${1 + 1}").error
        const [plain, quoted] = ["See [[Plan]].", 'See <b title="[[Plan]]<img src=x onerror=x()>">[[Plan]]</b>'].map((text, index) => {
            invoke("import#WikiPage", {...page, pageName: "Notes " + index, file: uploadedFile("Notes.md", text)})
            return shown("Notes " + index)
        })
        return {closed, kept, refs, html: shown("Html"), script, plain, quoted}
    },
    then({closed, kept, refs, html, script, plain, quoted}) {
        closed.includes("One <b>b</b>")
        kept.split("<h3>T</h3>").length == 3 && kept.includes("<code>&lt;img src=x onerror=x()&gt;") && !kept.includes("<img")
        refs[0].endsWith("<pre><code>&lt;img src=x onerror=x()&gt;\n</code></pre>\n") && refs[1].includes(">b") && !refs[2].includes("<img")
        html.includes("<h3>T</h3>") && html.includes("&lt;img src=x") && !html.includes("<img")
        script == "No such page to keep it in"
        plain.includes("/Boards/Board?wikiPageId=")
        quoted.includes('<b title="[[Plan]]<img src=x onerror=x()>">[[Plan]]</b>')
    }
})

feature("the source's title is one line of text, and its link is kept only for http or https", {
    when() {
        const odd = invoke("capture#WikiPage", {wikiSpaceId: "SPWKCAP", pagePath: "Reading", markdown: "Body.",
            sourceUrl: "javascript:alert(1)", sourceTitle: "Line one\n# [Click](javascript:x) <b>"})
        return {odd, text: pageText(odd.wikiPageId)}
    },
    then({odd, text}) {
        odd.error == ""
        // the title's brackets and marks escaped, so it makes no link, no heading and no tag; the source made no link
        text.includes("### Line one \\# \\[Click\\](javascript:x) \\<b\\>\n\n")
        !/[^\\]\]\(javascript/.test(text)
        !text.includes("(javascript:alert(1))")
    }
})

feature("nothing is kept for an empty capture, nor in another user's notes", {
    when() {
        const empty = invoke("capture#WikiPage", {markdown: "  "})
        const mine = invoke("capture#WikiPage", {markdown: "Mine."})
        ec.user.internalLoginUser("spec.capture.other")
        ec.artifactExecution.enableAuthz()
        const theirs = invoke("capture#WikiPage", {wikiPageId: mine.wikiPageId, markdown: "Not yours."})
        ec.artifactExecution.disableAuthz()
        ec.user.internalLoginUser("john.doe")
        return {empty, mine, theirs, text: pageText(mine.wikiPageId)}
    },
    then({empty, mine, theirs, text}) {
        empty.error.includes("Nothing to keep")
        mine.error == ""
        theirs.error != ""
        !text.includes("Not yours.")
    }
})

// The EICAR test string, in two halves so that no scanner takes the repository for infected
const EICAR = ["X5O!P%@AP[4\\PZX54(P^)7CC)7}$EICAR", "-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*"].join("")

// a 1×1 PNG
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="

feature("an image the page loaded is kept as the page's file, and the markdown points at it; others stay links", {
    when() {
        const kept = invoke("capture#WikiPage", {wikiSpaceId: "SPWKCAP", pagePath: "Reading", sourceTitle: "Pictures",
            markdown: "![a dot](https://example.com/dot.png) and ![a script](https://example.com/x.svg) and ![gone](https://example.com/gone.png) and ![second](https://example.com/dot%282%29.png)",
            images: [
                {url: "https://example.com/dot.png", contentType: "image/png", data: PNG},
                {url: "https://example.com/x.svg", contentType: "image/svg+xml", data: StringUtilities.base64Encode("<svg/>")},
                {url: "https://example.com/elsewhere.png", contentType: "image/png", data: PNG},
                // the page's own address, which the markdown has percent-encoded
                {url: "https://example.com/dot(2).png", contentType: "image/png", data: PNG}
            ]})
        const text = pageText(kept.wikiPageId)
        const name = (/_attachments\/(capture-[0-9a-f]+\.png)/.exec(text) || [])[1]
        const file = name ? invoke("get#WikiPageAttachment", {wikiPageId: kept.wikiPageId, filename: name}) : {}
        return {kept, text, name, exists: !!(file.attachmentReference && file.attachmentReference.exists)}
    },
    then({kept, text, name, exists}) {
        kept.error == ""
        kept.imagesKept == 2
        name != null
        exists
        text.includes("![a dot](_attachments/" + name + ")")
        text.includes("![a script](https://example.com/x.svg)")
        text.includes("![gone](https://example.com/gone.png)")
        /!\[second\]\(_attachments\/capture-[0-9a-f]+\.png\)/.test(text)
    }
})

feature("the pages the user changed last are offered as places to keep, each once, newest first", {
    when() {
        const recent = Array.from(invoke("find#RecentWikiPages", {limit: 5}).pageList || [])
        return {paths: recent.map((page) => page.wikiSpaceId + "/" + page.pagePath)}
    },
    then({paths}) {
        paths[0] == "SPWKCAP/Reading"
        paths.filter((path) => path == "SPWKCAP/Reading").length == 1
        paths.length <= 5
    }
})

// a document made a page (import#WikiPage, service/org/moqui/resource/WikiImport.js): the import of one the user has here is
// PagesTui's in mr-boss
const importPage = (name, text, parameters, isBinary) =>
    invoke("import#WikiPage", {wikiSpaceId: "SPWKCAP", file: uploadedFile(name, text, "", isBinary), ...parameters})
const filesOf = wikiPageId =>
    Array.from(invoke("get#WikiPageInfo", {wikiPageId}).attachmentList || []).map(file => String(file.filename)).sort()

feature("a document becomes a page with its pictures as files, cleaned, under a name of its own; who may not add it is told before it is read", {
    when() {
        const PLAN = `# The plan\n\n![a dot](data:image/png;base64,${PNG}) and <img src=x onerror=alert(1)>\n\n` +
            "<script>alert(2)</script>[go](javascript:alert(3)) [on](https://example.com/)\n\n" +
            "<div>\n<mtext onclick=alert(4)>a</mtext>\n<a href=\"javascript&#58alert(5)\">b</a>\n</div>\n"
        const first = importPage("a/../Plan.md", PLAN, {parentPath: "Reading", keepOriginal: true})
        const second = importPage("Plan.md", PLAN, {parentPath: "Reading"})
        // the name of a file that means harm, and one that is the space's home page to update#WikiPage
        const odd = importPage("..\u202e#x/..\\.. <b>.html", "<title>_attachments</title><p onclick='x()'>Hi<script>alert(4)</script></p>", {})
        const home = importPage("SPWKCAP.txt", "Not the *home* page", {})
        const long = importPage("x.txt", "Text", {pageName: "é/".repeat(3000)})
        const kinds = ["Old.doc", "run.exe", "none"].map(name => importPage(name, "x", {}).error)
        const atOnce = ["one", "two", "three", "four"].map(pageText => ec.service.async().name(W + "keep#ImportedPage")
            .parameters({wikiSpaceId: "SPWKCAP", pageName: "At once", pageText}).callFuture()).map(future => future.get())
        const counted = () => ec.entity.find("moqui.resource.wiki.WikiPage").condition("wikiSpaceId", "SPWKCAP").count()
        const before = counted()
        const broken = importPage("Broken.docx", "not a zip", {}).error
        const missing = importPage("Plan.md", PLAN, {parentPath: "Nowhere"}).error
        // the space first, whatever the file is
        invoke("create#WikiSpace", {wikiSpaceId: "SPWKSHUT", description: "Spec shut", restrictView: "Y"})
        invoke("create#WikiSpace", {wikiSpaceId: "SPWKREAD", description: "Spec to read", restrictUpdate: "Y"})
        ec.entity.find("moqui.resource.wiki.WikiPage").condition("wikiPageId", first.wikiPageId).one().set("restrictView", "Y").update()
        ec.user.internalLoginUser("spec.capture.other")
        const refused = [{wikiSpaceId: "SPWKSHUT"}, {wikiSpaceId: "SPWKREAD"}, {parentPath: "Reading/The plan"}, {parentPath: "Nowhere"}]
            .map(place => importPage("run.exe", "x", place).error)
        const mine = importPage("Mine.txt", "Mine", {wikiSpaceId: null})
        ec.user.internalLoginUser("john.doe")
        const text = page => pageText(page.wikiPageId)
        const snippet = Array.from(invoke("get#WikiSpacePages", {wikiSpaceId: "SPWKCAP", includeDetail: true}).allChildFileFlatList)
            .find(item => item.path === "Reading/The plan (2)").snippet
        return {snippet, atOnce: atOnce.map(page => [page.pagePath, text(page)]), first, second, odd, home, long, kinds, broken, missing, refused, mine, made: counted() - before,
            texts: [first, second, odd, home].map(text), files: [first, second, odd, home].map(page => filesOf(page.wikiPageId)),
            rootText: pageText(invoke("get#WikiPageInfo", {wikiSpaceId: "SPWKCAP"}).wikiPageId)}
    },
    then({snippet, atOnce, first, second, odd, home, long, kinds, broken, missing, refused, mine, made, texts, files, rootText}) {
        first.error == "" && first.pagePath == "Reading/The plan" && first.imagesKept == 1 && first.pageCount == 1
        second.error == "" && second.pagePath == "Reading/The plan (2)" && second.wikiPageId != first.wikiPageId
        // one heading, the picture a file, and no script of any kind
        texts[0].startsWith("# The plan\n\n![a dot](_attachments/picture.png) and ")
        texts[0].match(/^# /gm).length == 1
        texts[0].includes("go [on](https://example.com/)")
        texts.slice(0, 3).every(text => !/script|alert|onerror|onclick|data:/i.test(text))
        // four at once are four pages, each with its own text
        atOnce.map(([path]) => path).sort() == ["At once", "At once (2)", "At once (3)", "At once (4)"]
        atOnce.map(([, text]) => text) == ["one", "two", "three", "four"]
        snippet.startsWith("a dot and ") && !snippet.includes("_attachments")
        // the original is kept when it is asked for, and else but for Markdown and text
        files[0] == ["Plan.md", "picture.png"]
        files[1] == ["picture.png"]
        odd.error == "" && odd.pagePath == "attachments"
        files[2] == ["b.html"]
        home.error == "" && home.pagePath == "SPWKCAP (2)" && files[3] == []
        !rootText || !rootText.includes("home* page")
        long.error == "" && long.pagePath.length <= 80
        kinds[0].includes("Save it as DOCX")
        kinds[1] == "A file of this kind cannot be made a page." && kinds[2] == kinds[1]
        broken != "" && missing.includes("Parent page not found")
        made == 0
        refused[0].includes("Space not found")
        refused[1].includes("You may not add pages to this space")
        refused[2].includes("Parent page not found") && refused[3] == refused[2]
        mine.error == "" && mine.wikiSpaceId.startsWith("NOTES_") && mine.pagePath == "Mine"
    }
})

feature("a book becomes a page for each chapter, in its order, and a chapter that fails leaves the others", {
    when() {
        const dir = "runtime://tmp/spec-book"
        const chapter = body => `<html><body>${body}</body></html>`
        const parts = {
            "META-INF/container.xml": '<container><rootfiles><rootfile full-path="m.opf"/></rootfiles></container>',
            "m.opf": `<package><metadata><dc:title>A book</dc:title></metadata><manifest>${["n", "a", "b", "c"].map(id =>
                `<item id="${id}" href="${id}.xhtml" media-type="application/xhtml+xml" properties="${id === "n" ? "nav" : ""}"/>`).join("")}</manifest>
                <spine>${["a", "b", "c"].map(id => `<itemref idref="${id}"/>`).join("")}</spine></package>`,
            "n.xhtml": chapter('<nav epub:type="toc"><ol><li><a href="a.xhtml">Same</a></li><li><a href="b.xhtml">Same</a></li><li><a href="c.xhtml">Zero [z]</a></li></ol></nav>'),
            "a.xhtml": chapter(`<h2>Same</h2><p>One</p><img alt="P" src="data:image/png;base64,${PNG}"/>`),
            "b.xhtml": chapter("<p>Two</p>"),
            "c.xhtml": chapter("<p>Three</p>")
        }
        const entries = Object.entries(parts).map(([path, text], index) => {
            const location = `${dir}/${index}`
            ec.resource.getLocationReference(location).putText(text)
            return {path, location}
        })
        ec.resource.writeZip(`${dir}/Book.epub`, entries)
        const bytes = ec.resource.getLocationReference(`${dir}/Book.epub`).openStream().readAllBytes()
        ec.resource.makeChangeSet("runtime://tmp").delete("spec-book").commit(null)
        const text = Array.from(bytes, byte => String.fromCharCode(byte)).join("")
        const book = importPage("Book.epub", text, {split: true}, true)
        const whole = importPage("Book.epub", text, {keepOriginal: false}, true)
        // the same with the second chapter's page refused
        const refusing = () => {
            const asked = ec.service.sync()
            let name = "", given = {}
            const stub = {
                name(value) { asked.name(name = value); return stub },
                parameters(values) { asked.parameters(given = values); return stub },
                optional(flag) { asked.optional(flag); return stub },
                disableAuthz() { asked.disableAuthz(); return stub },
                call: () => {
                    if (name.endsWith("keep#ImportedPage") && given.pageName === "Same (2)") return {out: null, failure: {reason: "No room"}}
                    // a text that was cleaned, read again
                    if (name.endsWith("convert#Document") && given.fileName === "page.md") return {reasonCode: "limit", message: "Too much text"}
                    return asked.call()
                }
            }
            return stub
        }
        const stubbed = {service: {sync: refusing}}
        for (const name of ["resource", "entity", "user", "message", "logger", "l10n"]) stubbed[name] = ec[name]
        const stubbedImport = runInContext(ec.resource.getLocationText("component://framework/service/org/moqui/resource/WikiImport.js"), {ec: stubbed}).importPage
        const less = stubbedImport({wikiSpaceId: "SPWKCAP", file: uploadedFile("Book.epub", text, "", true), split: true})
        stubbedImport({wikiSpaceId: "SPWKCAP", file: uploadedFile("Long.md", "a <script>b</script>", "")})
        const tooLong = ec.message.getErrorsString()
        ec.message.clearErrors()
        const chapters = Array.from(ec.entity.find("moqui.resource.wiki.WikiPage").condition("parentWikiPageId", book.wikiPageId).orderBy("sequenceNum").list())
        const links = Array.from(invoke("get#WikiPageLinks", {wikiPageId: book.wikiPageId}).linkList || [])
        return {less, tooLong, lessText: pageText(less.wikiPageId), book, whole, text: pageText(book.wikiPageId), files: filesOf(book.wikiPageId), wholeText: pageText(whole.wikiPageId),
            paths: chapters.map(page => page.pagePath), first: pageText(chapters[0].wikiPageId), firstFiles: filesOf(chapters[0].wikiPageId),
            found: links.map(link => !!link.found)}
    },
    then({less, tooLong, lessText, book, whole, text, files, wholeText, paths, first, firstFiles, found}) {
        book.error == "" && book.pagePath == "A book" && book.pageCount == 4 && book.imagesKept == 1 && book.failedPaths.length == 0
        paths == ["A book/Same", "A book/Same (2)", "A book/Zero z"]
        text == "# A book\n\n- [Same](A%20book/Same)\n- [Same](A%20book/Same%20%282%29)\n- [Zero (z)](A%20book/Zero%20z)\n"
        found == [true, true, true]
        files == ["Book.epub"]
        first.startsWith("# Same\n\nOne\n") && firstFiles == ["picture.png"]
        less.pagePath == "A book (3)" && less.pageCount == 3 && less.failedPaths == ["A book (3)/Same (2)"]
        // why a cleaned text was not read again is told as it is
        tooLong == "Too much text"
        less.warningList.at(-1) == "Chapters that could not be made pages: Same (2)"
        lessText == "# A book\n\n- [Same](A%20book%20%283%29/Same)\n- Same\n- [Zero (z)](A%20book%20%283%29/Zero%20z)\n"
        whole.error == "" && whole.pagePath == "A book (2)" && whole.pageCount == 1
        ["One", "Two", "Three"].every(word => wholeText.includes(word))
    }
})

feature("a screenshot or a PDF is kept in the user's Files, and nothing else is", {
    when() {
        const F = "org.moqui.resource.FileServices."
        const call = (parameters) => {
            try {
                const out = ec.service.sync().name(F + "capture#File").parameters(parameters).call() || {}
                const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
                ec.message.clearErrors()
                return Object.assign({}, out, {error})
            } catch (e) {
                ec.message.clearErrors()
                return {error: String(e.message || e)}
            }
        }
        const shot = call({contentType: "image/png", data: PNG, title: "A page / with: odd #chars", sourceUrl: "https://example.com/p"})
        const liar = call({contentType: "application/pdf", data: PNG, title: "Not a PDF"})
        const other = call({contentType: "text/html", data: StringUtilities.base64Encode("<html>"), title: "HTML"})
        const drive = ec.service.sync().name(F + "ensure#PersonalDrive").call()
        const root = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", drive.driveId).one().rootLocation
        const written = shot.path ? ec.resource.getLocationReference(root + "/" + shot.path) : null
        return {shot, liar, other, size: written && written.exists ? Number(written.getSize()) : 0}
    },
    then({shot, liar, other, size}) {
        shot.error == ""
        shot.path.startsWith("Captures/A page with odd chars ")
        shot.path.endsWith(".png")
        size == 70
        liar.error.includes("not the file it says")
        other.error.includes("PNG or a PDF")
    }
})

// a file another app shared to the phone's app (plans/archive/Autofill-Tools.md §3.12, moqui-mobile share.rs), sent as a
// multipart upload (file) or in base64 (data)
feature("a shared file is kept in Shared by its own name, of a type on the list whose first bytes say it is one", {
    when() {
        const F = "org.moqui.resource.FileServices."
        const call = (parameters) => {
            try {
                const out = ec.service.sync().name(F + "capture#File").parameters(parameters).call() || {}
                const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
                ec.message.clearErrors()
                return Object.assign({}, out, {error})
            } catch (e) {
                ec.message.clearErrors()
                return {error: String(e.message || e)}
            }
        }
        const JPEG = "ÿØÿà" + "\u0000".repeat(12)
        const photo = call({contentType: "image/jpeg", fileName: "../Beach #1.JPEG",
            file: uploadedFile("Beach #1.JPEG", JPEG, "image/jpeg", true)})
        const again = call({contentType: "image/jpeg", fileName: "Beach #1.jpeg",
            file: uploadedFile("Beach #1.jpeg", JPEG, "image/jpeg", true)})
        const note = call({contentType: "text/plain", fileName: "notes.exe", file: uploadedFile("notes.exe", "Plain words.\n")})
        const docx = call({contentType: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            fileName: "Report.docx", data: StringUtilities.base64Encode("PK\u0003\u0004rest")})
        const liar = call({contentType: "image/jpeg", fileName: "fake.jpg", file: uploadedFile("fake.jpg", "MZ not a picture")})
        const binary = call({contentType: "text/plain", fileName: "bin.txt", file: uploadedFile("bin.txt", "a\u0000b", "text/plain", true)})
        const html = call({contentType: "text/html", fileName: "page.html", data: StringUtilities.base64Encode("<html>")})
        const program = call({contentType: "application/x-msdownload", fileName: "setup.exe", data: StringUtilities.base64Encode("MZ")})
        // a capture (no fileName) is still a PNG or a PDF only
        const capture = call({contentType: "image/jpeg", file: uploadedFile("x.jpg", JPEG, "image/jpeg", true), title: "A page"})
        const drive = ec.service.sync().name(F + "ensure#PersonalDrive").call()
        const root = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", drive.driveId).one().rootLocation
        const size = (path) => {
            const ref = path ? ec.resource.getLocationReference(root + "/" + path) : null
            return ref && ref.exists ? Number(ref.getSize()) : 0
        }
        return {photo, again, note, docx, liar, binary, html, program, capture, photoSize: size(photo.path), noteSize: size(note.path)}
    },
    then({photo, again, note, docx, liar, binary, html, program, capture, photoSize, noteSize}) {
        // by its own name (an earlier run's file there, with the time), its extension its type's
        photo.error == ""
        photo.path.startsWith("Shared/Beach 1")
        photo.path.endsWith(".jpg")
        photoSize == 16
        // never over a file of the same name
        again.error == ""
        again.path.startsWith("Shared/Beach 1 ")
        again.path != photo.path
        note.path.startsWith("Shared/notes")
        note.path.endsWith(".txt")
        noteSize == 13
        docx.path.startsWith("Shared/Report")
        docx.path.endsWith(".docx")
        liar.error.includes("The shared file is not the file it says")
        binary.error.includes("not the file it says")
        html.error.includes("not kept in Files")
        program.error.includes("not kept in Files")
        capture.error.includes("PNG or a PDF")
    }
})

// the desktop keeps a page through /rest/s1/moqui/wiki/capture with the user's key: open to every signed-in user but an
// account from outside (MOQUI_API_WIKI_CAPTURE, and the service), while the wiki's other REST stays MOQUI_API's, the ADMIN group's
function rest(path, body, method) {
    const out = screenTest("rest").render(path, body, method)
    const text = String(out.output || "")
    ec.message.clearAll()
    let json = null
    try {
        json = JSON.parse(text)
    } catch (e) {
        json = null
    }
    return {status: out.status, json: json || {}, text}
}

feature("a user outside ADMIN keeps a page, finds its recent places and keeps a screenshot, and reaches none of the wiki's other REST", {
    when() {
        ec.user.internalLoginUser("spec.capture.other")
        ec.artifactExecution.enableAuthz()
        try {
            const kept = rest("s1/moqui/wiki/capture", {markdown: "Kept by another user.", sourceTitle: "Over REST"}, "post")
            const read = rest("s1/moqui/wiki/pages/SPWKCAP/Reading", {}, "get")
            const recent = rest("s1/moqui/wiki/capture/recent", {}, "get")
            const shot = rest("s1/moqui/files/capture", {contentType: "image/png", data: PNG, title: "Over REST"}, "post")
            return {kept, read, recent, shot}
        } finally {
            ec.artifactExecution.disableAuthz()
            ec.user.internalLoginUser("john.doe")
        }
    },
    then({kept, read, recent, shot}) {
        kept.status == 200
        kept.json.wikiPageId != null
        String(kept.json.wikiSpaceId || "").startsWith("NOTES_")
        read.status == 403
        recent.status == 200
        Array.from(recent.json.pageList || []).some((page) => page.wikiPageId == kept.json.wikiPageId)
        shot.status == 200
        String(shot.json.path || "").startsWith("Captures/Over REST ")
    }
})

/** Writes rows of a fixture without entity rules: Mantle, where it is installed, gives a group for people from outside to customers' accounts alone. */
const unruled = (run) => {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try { return run() } finally { if (!wasOff) ec.artifactExecution.enableEntityEca() }
}
// One could fill the disk, as a drive has no quota as shipped and a notes space none at all. The framework's one rule says who is
// from outside (ec.user.isOutsideAccount): a customer in no group, and who holds EXTERNAL_USER beside a group. The person who is of
// a household and no staff is in its group, so is not.
feature("an account from outside keeps no page and no file, told so before anything is read, and one of a household still may", {
    when() {
        const make = (entityName, fields) => ec.entity.makeValue("moqui.security." + entityName).setAll(fields).createOrUpdate()
        const accounts = ["SPCAP_CUSTOMER", "SPCAP_GUEST", "SPCAP_HOME"]
        for (const userId of accounts) make("UserAccount", {userId, username: userId, userFullName: userId})
        for (const [userGroupId, userId] of [["SPCAP_GUESTS", "SPCAP_GUEST"], ["SPCAP_HOUSEHOLD", "SPCAP_HOME"]]) {
            make("UserGroup", {userGroupId, description: userGroupId})
            make("UserGroupMember", {userGroupId, userId, fromDate: 0})
        }
        unruled(() => make("UserGroupPermission", {userGroupId: "SPCAP_GUESTS", userPermissionId: "EXTERNAL_USER", fromDate: 0}))
        const count = (entityName, field, value) => ec.entity.find(entityName).condition(field, value).disableAuthz().count()
        const [customer, guest, home] = accounts.map((userId) => {
            ec.user.internalLoginUser(userId)
            ec.artifactExecution.enableAuthz()
            let note, file, broken
            try {
                note = rest("s1/moqui/wiki/capture", {markdown: "Kept from outside.", sourceTitle: "Over REST"}, "post")
                file = rest("s1/moqui/files/capture", {contentType: "image/png", data: PNG, title: "Over REST"}, "post")
                // a file that is none is not looked at: the answer is the same
                broken = rest("s1/moqui/files/capture", {contentType: "text/html", data: "%", title: "Over REST"}, "post")
            } finally {
                ec.artifactExecution.disableAuthz()
                ec.user.internalLoginUser("john.doe")
            }
            return {
                status: [note.status, file.status, broken.status],
                said: [note, file, broken].map(({json}) => String(json.errors || "")),
                stored: [count("moqui.resource.ResourceDrive", "ownerUserId", userId), count("moqui.resource.wiki.WikiSpace", "wikiSpaceId", "NOTES_" + userId)],
            }
        })
        const no = (what) => `Your account cannot keep ${what} on this server. Ask the people who run it.`
        return {customer, guest, home, refused: {status: [403, 403, 403], said: [no("notes"), no("files"), no("files")], stored: [0, 0]}}
    },
    then({customer, guest, home, refused}) {
        customer == refused
        guest == refused
        home.status == [200, 200, 400]
        home.stored == [1, 1]
    }
})

// Images and captures come as Base64 in a request, which the scan of uploaded files does not see
// (docs/security/Attack-Surface-Files.md, "The malware scan").
feature("with a malware scanner set, an image it refuses stays a link, or the words of one in a document, and a file it refuses is not kept", {
    when() {
        const scanner = ec.factory.getTool("MalwareScanner")
        const withTail = tail =>
            StringUtilities.base64Encode(
                Uint8Array.from([...StringUtilities.base64Decode(PNG), ...Array.from(tail, c => c.charCodeAt(0))])
            )
        const captures = (page, tail) => {
            const data = withTail(tail)
            const kept = invoke("capture#WikiPage", {wikiSpaceId: "SPWKCAP", pagePath: "Reading", sourceTitle: page,
                markdown: `![${page}](https://example.com/${page}.png)`,
                images: [{url: `https://example.com/${page}.png`, contentType: "image/png", data}]})
            const file = invoke("org.moqui.resource.FileServices.capture#File", {contentType: "image/png", data, title: page})
            return {kept, text: pageText(kept.wikiPageId), path: file.path, error: file.error}
        }
        const scanned = withConf("resource-facade/malware-scan@address", scanner.start(), () => {
            const good = captures("scan-good", "1")
            const bad = captures("scan-bad", EICAR)
            const imported = importPage("Scan.md",
                `# Scan\n\n![fine](data:image/png;base64,${withTail("9")}) and ![evil](data:image/png;base64,${withTail(EICAR)})\n`, {})
            // one the user has here came before the scanner was set, perhaps
            const wikiPageId = imported.wikiPageId
            invoke("get#WikiPageReference", {wikiPageId}).pageReference.findChildFile("_attachments/early.txt").putText(EICAR)
            const early = invoke("import#WikiPage", {wikiSpaceId: "SPWKCAP", fileSource: {kind: "wiki", wikiPageId, attachment: "early.txt"}})
            const document = {text: pageText(wikiPageId), files: filesOf(wikiPageId), warnings: Array.from(imported.warningList || []), early}
            scanner.stop()
            const down = captures("scan-down", "2")
            // of several images one is sent, and the rest stay links too
            const at = scanner.connections()
            const url = index => `https://example.com/scan-several-${index}.png`
            const several = invoke("capture#WikiPage", {wikiSpaceId: "SPWKCAP", pagePath: "Reading", sourceTitle: "scan-several",
                markdown: [3, 4, 5].map(index => `![several](${url(index)})`).join("\n"),
                images: [3, 4, 5].map(index => ({url: url(index), contentType: "image/png", data: withTail(String(index))}))})
            const asked = scanner.connections() - at
            scanner.start()
            // the time they take together is not the transaction's that keeps the section
            scanner.slow(400)
            const slow = ec.service.sync().name(W + "capture#WikiPage").transactionTimeout(1).parameters({
                wikiSpaceId: "SPWKCAP", pagePath: "Reading", sourceTitle: "scan-slow",
                markdown: [6, 7].map(index => `![slow](${url(index)})`).join("\n"),
                images: [6, 7].map(index => ({url: url(index), contentType: "image/png", data: withTail(String(index))}))}).call()
            const slowError = ec.message.hasError() ? ec.message.getErrorsString() : ""
            ec.message.clearErrors()
            scanner.slow(0)
            return {good, bad, document, down, several, asked, slow: Object.assign({}, slow, {error: slowError})}
        })
        const before = scanner.connections()
        const off = captures("scan-off", EICAR)
        return Object.assign(scanned, {off, contacted: scanner.connections() - before})
    },
    then({good, bad, document, down, several, asked, slow, off, contacted}) {
        /!\[scan-good\]\([^)]*_attachments\/capture-/.test(good.text)
        good.error == "" && good.path
        bad.kept.error == "" && bad.text.includes("![scan-bad](https://example.com/scan-bad.png)")
        bad.error.includes("the check for malware found something in it") && !bad.path
        document.text == "# Scan\n\n![fine](_attachments/picture.png) and evil\n"
        document.files == ["early.txt", "picture.png"]
        document.warnings == ["Pictures left out, as they did not pass the check of files: 1"]
        document.early.error.includes("the check for malware found something in it") && !document.early.wikiPageId
        down.text.includes("![scan-down](https://example.com/scan-down.png)")
        down.error.includes("could not be checked for malware just now") && !down.path
        several.error == "" && several.imagesKept == 0
        asked == 1
        slow.error == "" && slow.imagesKept == 2
        // with no scanner set none is contacted and the same file is kept: the scan is what refused it
        contacted == 0
        off.error == "" && off.path
    }
})
