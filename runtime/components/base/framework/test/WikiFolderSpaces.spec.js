// A wiki space whose root is a directory (a folder space, docs/data/Revision-Management.md, Folder spaces; the plan spaces
// of the demo data): the root page and each folder no file page names are folder pages, whose text is the README.md in
// the folder and whose children and attachments are the folder's (WikiPageName.js, get#WikiPageFile); the README is no
// page of its own, and only files of a page type are listed. Saving a folder page writes its README.md, and a space whose
// folder is not there makes none. A space whose root is a file lists exactly its files as before. The root here goes
// through a '..', as the demo's runtime://../plans does, so a file page with no folder of its own finds none (not the
// directory a dot before the '..' would cut to, findMatchingDirectory).
// Run: ./moq test framework --spec WikiFolderSpaces
const W = "org.moqui.resource.WikiServices."
const userId = "SPEC_WF_USER"
const DIR = "runtime://tmp/spec-wiki-folder"
const ROOT = "runtime://../" + String(ec.factory.getRuntimePath()).replace(/\/+$/, "").split("/").pop() + "/tmp/spec-wiki-folder"
const SPACE = "SPWFOLD"
const FILES = "SPWFILE"
const GONE = "SPWFGONE"
// a component's folder, as the docs spaces of the seed data are (DOCS_BOSS on mr-boss's docs/)
const INSTALLED = "SPWFCOMP"
// a repository on the server's disk
const DISK = "SPWFDISK"
const DISK_DIR = "runtime://git/SPWFDISK"
function asSystem(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// a call as the user, with the services' own authorization off (the apps' screens give it): the wiki's rules still hold
function invokeAs(verb, parameters, username = "spec.wf.user") {
    ec.user.internalLoginUser(username)
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        const result = ec.service.sync().name(W + verb).parameters(parameters).call() || {}
        return Object.assign({}, result, {error: ec.message.hasError() ? ec.message.getErrorsString() : ""})
    } catch (e) {
        return {error: String(e.message || e)}
    } finally {
        ec.message.clearErrors()
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
        ec.user.logoutUser()
    }
}
const put = (path, text) => asSystem(() => ec.resource.getLocationReference(`${DIR}/${path}`).putText(text))
const textAt = (path) => asSystem(() => {
    const ref = ec.resource.getLocationReference(`${DIR}/${path}`)
    return ref.exists ? ref.getText() : null
})
// a directory by its full path, outside the runtime's own places, with a dot in its name as a git wiki's clone has
const PLACE = "spec-wiki-place"
const PLACED = "SPWFPLC"
const placePath = String(ec.factory.getRuntimePath()).replace(/\/+$/, "") + "/" + PLACE
const placeText = (path) => asSystem(() => {
    const ref = ec.resource.getLocationReference(`file:${placePath}/${path}`)
    return ref.exists ? ref.getText() : null
})
const removePlace = () => asSystem(() => {
    if (ec.resource.getLocationReference("runtime://" + PLACE).exists) ec.resource.makeChangeSet("runtime://").delete(PLACE).commit(null)
})
const removeDir = () => asSystem(() => {
    if (ec.resource.getLocationReference(DIR).exists) ec.resource.makeChangeSet("runtime://tmp").delete("spec-wiki-folder").commit(null)
})
const children = (spaceId, pagePath) => Array.from(invokeAs("get#WikiPageChildren", {wikiSpaceId: spaceId, pagePath})
    .childPageInfoList || []).map((child) => child.pageName).sort()

spec({
    setupSpec() {
        removeDir()
        put("README.md", "# Folder home\n\nSee [the notes](Notes.md) and [the guide](guide/README.md).\n")
        put("Notes.md", "# Notes\n")
        put(".hidden.md", "# Hidden\n")
        put("pic.png", "not really a picture")
        put("archive/Old.md", "# Old\n")
        put("archive/_attachments/n.txt", "zq-archive-file")
        put("guide/README.md", "# Guide\n")
        put("guide/Step.md", "# Step\n")
        put("Foo.md", "# Foo\n")
        put("Foo/README.md", "# Foo readme\n")
        asSystem(() => {
            const make = (entityName, fields) => {
                const row = ec.entity.makeValue(entityName)
                row.setFields(fields, true, null, null)
                row.create()
            }
            make("moqui.security.UserAccount", {userId, username: "spec.wf.user", userFullName: "Spec Wiki Folder"})
            // of the organization: an account in no group is one from outside (WikiOutsideAccounts)
            make("moqui.security.UserGroup", {userGroupId: "SPEC_WF_STAFF", description: "Spec staff"})
            make("moqui.security.UserGroupMember", {userGroupId: "SPEC_WF_STAFF", userId, fromDate: 0})
            make("moqui.resource.wiki.WikiSpace", {wikiSpaceId: SPACE, description: "Spec folder space", rootPageLocation: ROOT})
            make("moqui.resource.wiki.WikiSpace", {wikiSpaceId: GONE, description: "Spec folder not there",
                rootPageLocation: "runtime://tmp/spec-wiki-folder-not-there"})
            make("moqui.resource.wiki.WikiSpace", {wikiSpaceId: INSTALLED, description: "Spec component folder",
                rootPageLocation: "component://framework/docs"})
            make("moqui.resource.GitRepository", {repositoryId: DISK, repositoryKind: "local", branch: "main", localPath: "git/SPWFDISK.git"})
            make("moqui.resource.wiki.WikiSpace", {wikiSpaceId: DISK, description: "Spec disk space", rootPageLocation: `git://${DISK}/${DISK}.md`})
        })
        invokeAs("create#WikiSpace", {wikiSpaceId: FILES, description: "Spec file space"})
        // a folder with no page file of its name, in a space whose root is a file: no page
        asSystem(() => ec.resource.getLocationReference(`dbresource://WikiSpace/${FILES}/Orphan/x.md`).putText("# x\n"))
    },
    cleanupSpec() {
        removeDir()
        removePlace()
        asSystem(() => ec.service.sync().name("org.moqui.git.GitServices.delete#GitRepository").parameters({repositoryId: DISK}).call())
        ec.message.clearErrors()
    }
})

feature("a folder space's root page is its README.md, and its pages are its files of a page type and its folders", {
    when() {
        return {
            info: invokeAs("get#WikiPageInfo", {wikiSpaceId: SPACE, pagePath: ""}),
            rendered: invokeAs("render#WikiPage", {wikiSpaceId: SPACE, pagePath: ""}),
            top: children(SPACE, ""),
            notes: children(SPACE, "Notes")
        }
    },
    then(r) {
        r.info.error == "" && r.info.exists && r.info.folderPage && r.info.wikiType == "md"
        r.info.pageName == "spec-wiki-folder" && r.info.pagePath == ""
        r.rendered.error == "" && r.rendered.pageHtml.includes("Folder home")
        JSON.stringify(r.top) == JSON.stringify(["Foo", "Notes", "archive", "guide"])
        r.notes.length == 0
    }
})

feature("a folder is a page: its README.md its text, or none, its folder's files its pages and attachments; its README no page", {
    when() {
        return {
            archive: invokeAs("get#WikiPageInfo", {wikiSpaceId: SPACE, pagePath: "archive"}),
            archiveText: invokeAs("render#WikiPage", {wikiSpaceId: SPACE, pagePath: "archive"}),
            archiveChildren: children(SPACE, "archive"),
            guide: invokeAs("render#WikiPage", {wikiSpaceId: SPACE, pagePath: "guide"}),
            guideChildren: children(SPACE, "guide"),
            readme: invokeAs("get#WikiPageInfo", {wikiSpaceId: SPACE, pagePath: "guide/README"}),
            fooChildren: children(SPACE, "Foo"),
            attachment: invokeAs("get#WikiPageAttachment", {wikiSpaceId: SPACE, pagePath: "archive", filename: "n.txt"})
        }
    },
    then(r) {
        r.archive.error == "" && r.archive.exists && r.archive.folderPage && r.archive.pageName == "archive"
        r.archiveText.error == "" && r.archiveText.exists && r.archiveText.pageText == ""
        JSON.stringify(r.archiveChildren) == JSON.stringify(["Old"])
        r.guide.pageHtml.includes("Guide") && JSON.stringify(r.guideChildren) == JSON.stringify(["Step"])
        r.readme.error.includes("README.md is its page's text")
        r.fooChildren.includes("README")
        r.attachment.error == "" && r.attachment.attachmentReference?.getText() == "zq-archive-file"
    }
})

feature("saving a folder page writes its README.md, a new page under it goes in its folder, and the space lists it", {
    when() {
        const root = invokeAs("update#WikiPage", {wikiSpaceId: SPACE, pageName: SPACE, pageText: "# Home again\n"})
        const archive = invokeAs("update#WikiPage", {wikiSpaceId: SPACE, pagePath: "archive", pageName: "archive", pageText: "# Archive\n"})
        const created = invokeAs("update#WikiPage", {wikiSpaceId: SPACE, parentPath: "archive", pageName: "New", wikiType: "md",
            pageText: "# New\n"})
        const pages = invokeAs("get#WikiSpacePages", {wikiSpaceId: SPACE})
        return {
            root, archive, created,
            rootText: textAt("README.md"),
            archiveText: textAt("archive/README.md"),
            newText: textAt("archive/New.md"),
            paths: Array.from(pages.allChildFileFlatList || []).map((item) => item.path),
            gone: invokeAs("update#WikiPage", {wikiSpaceId: GONE, pageName: GONE, pageText: "# Nowhere\n"}),
            goneMade: asSystem(() => ec.resource.getLocationReference("runtime://tmp/spec-wiki-folder-not-there").exists)
        }
    },
    then(r) {
        r.root.error == "" && r.archive.error == "" && r.created.error == ""
        r.rootText.includes("Home again") && r.archiveText.includes("Archive") && r.newText.includes("New")
        r.paths.includes("archive/New") && r.paths.includes("guide/Step") && !r.paths.some((path) => /readme$/i.test(path) && !path.startsWith("Foo/"))
        r.gone.error.includes("folder is not there") && !r.goneMade
    }
})

// the transaction does not take back a file on the disk (WikiImport.js removeFiles)
feature("a document made a page goes beside what the folder has, and one that fails leaves no file there", {
    when() {
        const page = {wikiSpaceId: SPACE, parentPath: "archive", pageText: "# Old", fileList: [{filename: "a.txt", content: "A"}]}
        const kept = ["Old", "ReadMe"].map(pageName => invokeAs("keep#ImportedPage", {...page, pageName}))
        // the service that writes the files does, and then fails
        const failing = () => {
            const asked = ec.service.sync()
            let name = ""
            const stub = {
                name(value) { asked.name(name = value); return stub },
                parameters(values) { asked.parameters(values); return stub },
                call() {
                    const out = asked.call()
                    if (name.endsWith("save#PageFiles")) { written = textAt("archive/Lost/_attachments/a.txt"); ec.message.addError("No room") }
                    return out
                }
            }
            return stub
        }
        let written = null
        const stubbed = {service: {sync: failing}}
        for (const name of ["resource", "entity", "user", "message", "logger", "l10n"]) stubbed[name] = ec[name]
        const {keepPage} = runInContext(ec.resource.getLocationText("component://framework/service/org/moqui/resource/WikiImport.js"), {ec: stubbed})
        let error = ""
        try {
            asSystem(() => ec.transaction.runRequireNew(60, "spec", () => {
                keepPage({...page, pageName: "Lost"})
                error = ec.message.getErrorsString()
                ec.message.clearErrors()
                throw new Error("back")
            }))
        } catch (e) { /* taken back */ }
        return {kept, texts: ["Old (2).md", "Old (2)/_attachments/a.txt", "Old.md"].map(path => textAt("archive/" + path)), error, written,
            left: ["Lost.md", "Lost"].filter(path => asSystem(() => ec.resource.getLocationReference(`${DIR}/archive/${path}`).exists)),
            pages: children(SPACE, "archive")}
    },
    then({kept, texts, error, written, left, pages}) {
        kept.map(page => page.error) == ["", ""]
        kept.map(page => page.pagePath) == ["archive/Old (2)", "archive/ReadMe (2)"]
        texts == ["# Old", "A", "# Old\n"]
        written == "A" && error.includes("No room")
        left == [] && !pages.includes("Lost")
    }
})

feature("a space whose root is a file lists its files only: a folder with no page file of its name is no page", {
    when() {
        return {top: children(FILES, "")}
    },
    then(r) {
        !r.top.includes("Orphan")
    }
})

// only the access is asked: a save that was let through would write into the framework's own folder
feature("a component's folder is the installed software's: on a production instance no one may change it", {
    when() {
        const access = () => invokeAs("get#WikiPageAccess", {wikiSpaceId: INSTALLED})
        return {test: access(), production: withConf("instance@purpose", "production", access)}
    },
    then(r) {
        r.test.canView && r.test.canUpdate && r.test.storage == "files"
        r.production.canView && !r.production.canUpdate && !r.production.readOnly
    }
})

feature("a page keeps its record while the disk of its file is away, and is deleted once it is back", {
    when() {
        const move = (from, to) => asSystem(() => ec.resource.getLocationReference(DISK_DIR + from).move(DISK_DIR + to))
        const page = {wikiSpaceId: DISK, pagePath: "Plans"}
        const records = () => asSystem(() => ec.entity.find("moqui.resource.wiki.WikiPage").condition(page).useCache(false).count())
        const saved = [DISK, "Plans"].map(pageName => invokeAs("update#WikiPage", {wikiSpaceId: DISK, pageName, pageText: "# " + pageName}).error)
        const before = records()
        move(".git", ".away")
        let away
        try {
            away = {error: invokeAs("delete#WikiPage", page).error, records: records()}
        } finally {
            move(".away", ".git")
        }
        const back = {error: invokeAs("delete#WikiPage", page).error, records: records()}
        return {saved, before, away, back}
    },
    then({saved, before, away, back}) {
        saved == ["", ""] && before == 1
        away.error != "" && away.records == 1
        back.error == "" && back.records == 0
    }
})

// the full path is the user's, so who may is asked first: a refusal is the same whether the directory is there or not
feature("a space is made on a directory by its full path, by a holder of DATABASE_ADMIN alone, and its files are left as they were", {
    when() {
        const dir = placePath + "/spec.wiki"
        asSystem(() => {
            ec.resource.getLocationReference(`file:${dir}/README.md`).putText("# Their home\n")
            ec.resource.getLocationReference(`file:${dir}/sub/One.md`).putText("# One\n")
        })
        // the administrator holds the permission, and is the space's one member
        const admin = (verb, parameters) => invokeAs(verb, {wikiSpaceId: PLACED, ...parameters}, "john.doe")
        const make = (more) => admin("create#WikiSpace", {description: "Spec place", ...more})
        const refused = [dir, placePath + "/none"].map((directory) => invokeAs("create#WikiSpace", {wikiSpaceId: PLACED, directory}).error)
        const runtime = String(ec.factory.getRuntimePath())
        const bad = {missing: placePath + "/none", file: dir + "/README.md", relative: "docs", conf: runtime + "/conf", around: "/"}
        const problems = Object.fromEntries(Object.entries(bad).map(([key, directory]) => [key, make({directory}).error]))
        const both = make({directory: dir, repositoryKind: "db"}).error
        const rows = asSystem(() => ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", PLACED).useCache(false).count())
        const made = make({directory: dir, restrictView: "Y", restrictUpdate: "Y"})
        const info = admin("get#WikiPageInfo", {pagePath: ""})
        const home = placeText("spec.wiki/README.md")
        const pages = Array.from(admin("get#WikiPageChildren", {pagePath: ""}).childPageInfoList || []).map((child) => child.pageName)
        const saved = [[PLACED, null], ["New", "sub"]].map(([pageName, parentPath]) =>
            admin("update#WikiPage", {pageName, parentPath, wikiType: "md", pageText: "# " + pageName + "\n"}).error)
        const moved = admin("move#WikiPage", {wikiPageId: admin("get#WikiPageInfo", {pagePath: "sub/New"}).wikiPageId,
            toParentPath: "", toPageName: "Newer"}).error
        return {refused, problems, both, rows, made, info, home, pages, saved, moved,
            access: admin("get#WikiPageAccess"),
            texts: ["README.md", "Newer.md", "sub/New.md", "sub/One.md"].map((path) => placeText("spec.wiki/" + path))}
    },
    then(r) {
        r.refused[0].includes("A space on a directory of this server needs") && r.refused[1] == r.refused[0]
        r.problems.missing.includes(placePath + "/none: ")
        r.problems.file.includes("is not a directory")
        r.problems.relative.includes("full path")
        r.problems.conf.includes("server's own") && r.problems.around.includes("server's own files")
        r.both.includes("no repository") && r.rows == 0
        r.made.error == "" && r.made.rootPageLocation == `file:${placePath}/spec.wiki/`
        r.info.error == "" && r.info.folderPage && r.info.pageName == "spec.wiki" && r.info.pagePath == ""
        r.home == "# Their home\n" && r.pages == ["sub"]
        r.access.storage == "files" && r.access.canAdmin && r.access.canUpdate
        r.saved == ["", ""] && r.moved == ""
        r.texts == ["# " + PLACED + "\n", "# New\n", null, "# One\n"]
    }
})
