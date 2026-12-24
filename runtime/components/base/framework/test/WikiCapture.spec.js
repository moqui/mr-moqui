// Something read on the web kept in a page (org.moqui.resource.WikiServices capture#WikiPage, plans/archive/Autofill-Tools.md
// §3.10): with no page named it goes to today's note in the user's notes space, made on first use, and a second
// capture follows the first; a page named takes it as a new version, and a new page is made under its parent; the
// source's title is one line of text, its link kept only for http or https; another user's notes are not changed. A
// page open in the co-editor takes it through its document: moqui-collab's
// a_capture_appended_to_an_open_page_reaches_its_editors_and_the_next_save. The page's images become its files; the
// pages the user changed last are offered as places; a screenshot or a PDF is kept in the user's Files
// (FileServices capture#File).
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

// the desktop keeps a page through /rest/s1/moqui/wiki/capture with the user's key: open to every signed-in user
// (MOQUI_API_WIKI_CAPTURE), while the wiki's other REST stays MOQUI_API's, the ADMIN group's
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

// Images and captures come as Base64 in a request, which the scan of uploaded files does not see
// (docs/security/Attack-Surface-Files.md, "The malware scan").
feature("with a malware scanner set, an image it refuses stays a link and a file it refuses is not kept", {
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
            return {good, bad, down, several, asked, slow: Object.assign({}, slow, {error: slowError})}
        })
        const before = scanner.connections()
        const off = captures("scan-off", EICAR)
        return Object.assign(scanned, {off, contacted: scanner.connections() - before})
    },
    then({good, bad, down, several, asked, slow, off, contacted}) {
        /!\[scan-good\]\([^)]*_attachments\/capture-/.test(good.text)
        good.error == "" && good.path
        bad.kept.error == "" && bad.text.includes("![scan-bad](https://example.com/scan-bad.png)")
        bad.error.includes("the check for malware found something in it") && !bad.path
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
