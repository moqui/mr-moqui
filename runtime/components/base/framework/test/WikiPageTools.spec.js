// What agents do on a wiki page others edit (page_read and page_edit: CollabServices read#Page and change#Page, WikiPageTools.js):
// a page by its id or its path, a change made or refused whole with what is there now, whom the page names at work on it, what
// the approval card says, and no page the user may not read. How changes merge is the Rust tests' (crates/moqui-collab).
// Run: ./moq test framework --spec WikiPageTools
const COLLAB = "org.moqui.resource.CollabServices."
const ANA = "WPT_ANA"
const BEN = "WPT_BEN"
const CID = "WPT_CID"
const SPACE = "SPWPT"
const TEXT = "# Plan\n\nIntro.\n\n## Tasks\n\n- one\n- two\n\n## Notes\n\nNone.\n"
const shared = {}
const make = (entity, fields) => ec.entity.makeValue(entity).setAll(fields).createOrUpdate()
function as(userId, run) {
    ec.user.internalLoginUser(userId)
    ec.artifactExecution.disableAuthz()
    let out = {}
    try { out = run() || {} } catch (err) { out = {errors: String(err.message || err)} }
    if (ec.message.hasError()) out = {errors: ec.message.getErrorsString()}
    ec.message.clearAll()
    return out
}
const service = (userId, name, parameters) => as(userId, () => {
    const out = ec.service.sync().name(COLLAB + name).parameters(parameters).call() || {}
    return out.result || out
})
const read = (userId, page, sections, from) => service(userId, "read#Page", {page, sections, from})
const change = (userId, page, changes, more) => service(userId, "change#Page", Object.assign({page, changes}, more))
const tools = () => ec.resource.script("component://framework/service/org/moqui/resource/WikiPageTools.js")

spec({
    stepwise: true,
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of [ANA, BEN, CID]) make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
        as(ANA, () => ec.service.sync().name("org.moqui.resource.WikiServices.create#WikiSpace").parameters({wikiSpaceId: SPACE, description: "Spec page tools", restrictView: "Y"}).call())
        const page = as(ANA, () => ec.service.sync().name("org.moqui.resource.WikiServices.update#WikiPage")
            .parameters({wikiSpaceId: SPACE, pageName: "Plan", pageText: TEXT}).call())
        shared.page = page.wikiPageId
        // an agent of another conversation that said what it works on
        make("moqui.resource.CollabDocumentAgent", {documentKey: "WikiPage:" + page.wikiPageId, agentKey: "wptagent", userId: BEN, agentName: "Dev", sectionHeading: "Notes",
            takenMinutes: 15, thruDate: new Date(Date.now() + 600000)})
    }
})

feature("a page is read by its id or its path with the revisions of its sections and who works on it, and by its sections alone", {
    when() {
        const page = read(ANA, SPACE + "/Plan")
        const some = read(ANA, shared.page, ["## Tasks", "Ideas"])
        shared.read = page
        return {page, some}
    },
    then({page, some}) {
        page.page == shared.page
        page.text == TEXT
        page.may_edit === true
        Object.keys(page.revisions) == ["Plan", "Tasks", "Notes"]
        page.agents.length == 1
        page.agents[0].agent.startsWith("Dev for ")
        page.agents[0].section == "Notes"
        !!page.agents[0].works_on_it_until
        some.text.trim() == "## Tasks\n\n- one\n- two"
        some.not_there == ["Ideas"]
    }
})

feature("a page the user may not read is told as one that is not there, and is not changed", {
    when: () => ({hidden: read(BEN, shared.page), changed: change(BEN, shared.page, [{insert: "x"}]), none: read(BEN, "NO_SUCH/Page")}),
    then({hidden, changed, none}) {
        hidden.errors.includes("There is no such page")
        none.errors == hidden.errors
        changed.errors == hidden.errors
    }
})

feature("the changes of a call are all made, with a word on a section another works on, or none is, with what is there now", {
    when() {
        const revision = shared.read.revisions.Tasks
        const done = change(ANA, shared.page, [{find: "- two", replace: "- two, done"}, {insert: "One.", section: "Notes"}])
        const moved = change(ANA, shared.page, [{insert: "Not this."}, {section: "Tasks", text: "- none", revision}])
        const after = read(ANA, shared.page)
        const anew = change(ANA, shared.page, [{section: "Tasks", text: "- none", revision: moved.now[0].revision}])
        return {done, moved, after, anew, last: read(ANA, shared.page).text, wrong: change(ANA, shared.page, [{find: "- none"}]), nothing: change(ANA, shared.page, [])}
    },
    then({done, moved, after, anew, last, wrong, nothing}) {
        done.written === true
        done.changed == ["Tasks", "Notes"]
        /Dev for .* on "Notes"/.test(done.warning)
        moved.written === false
        moved.why.length == 1
        moved.now.length == 1
        moved.now[0].text.includes("two, done")
        !after.text.includes("Not this.")
        anew.written === true
        last.includes("## Tasks\n\n- none\n")
        wrong.errors.includes("replace")
        nothing.errors.includes("Give changes")
    }
})

feature("the card of a screen's tool says the changes in words, which are not made yet, and a change is taken back but for what is another since", {
    when() {
        const p = {wikiPageId: shared.page, changes: [{find: "Intro.", replace: "A better intro."}, {insert: "Two.", section: "Notes"}]}
        const card = as(ANA, () => tools().preview(p))
        const before = read(ANA, shared.page).text
        const made = as(ANA, () => tools().edit(p))
        change(ANA, shared.page, [{insert: "Later.", section: "Tasks"}])
        const back = as(ANA, () => tools().takeBack(shared.page, made.inverse))
        const wrong = as(ANA, () => tools().preview({wikiPageId: shared.page, changes: [{find: "not there", replace: ""}]}))
        return {card, before, made, back, wrong, after: read(ANA, shared.page).text}
    },
    then({card, before, made, back, wrong, after}) {
        card.words.includes('Replaces: "Intro."\nwith: "A better intro."')
        card.words.includes('Adds at the end of "Notes": "Two."')
        card.tells.includes("changes")
        !before.includes("better")
        made.written === true
        back.undone == 2
        after.includes("Intro.")
        !after.includes("Two.")
        after.includes("Later.")
        // told before anyone is asked
        !!wrong.errors
    }
})

// a number in a heading is not the mark of a second one of that name
feature("a section read by its name has its heading as the page has it", {
    when() {
        const saved = as(ANA, () => ec.service.sync().name("org.moqui.resource.WikiServices.update#WikiPage")
            .parameters({wikiSpaceId: SPACE, pageName: "Costs", pageText: "# Costs\n\n## Budget (2026)\n\n- one\n"}).call())
        const part = read(ANA, saved.wikiPageId, ["Budget (2026)"])
        const done = change(ANA, saved.wikiPageId, [{section: "Budget (2026)", revision: part.revisions["Budget (2026)"], text: part.text + "- two\n"}])
        return {part, done, after: read(ANA, saved.wikiPageId)}
    },
    then({part, done, after}) {
        part.text == "## Budget (2026)\n\n- one\n"
        done.written === true
        after.text == "# Costs\n\n## Budget (2026)\n\n- one\n- two\n"
    }
})

feature("a page is found by its address among the resources, and the text of a long one is read on from where the last answer ended", {
    when() {
        const long = "word ".repeat(13000).trim()
        const text = `# Costs\n\nAll of them.\n\n## Budget (2026)\n\n- one\n\n## Log\n\n${long}\n`
        const save = (pageName, pageText) => as(ANA, () => ec.service.sync().name("org.moqui.resource.WikiServices.update#WikiPage")
            .parameters({wikiSpaceId: SPACE, pageName, pageText}).call())
        const {wikiPageId} = save("Costs of 2026, all", text)
        save(SPACE, "The first page.\n")
        const address = `moqui://wiki/${SPACE}/Costs%20of%202026%2C%20all`
        const cut = read(ANA, wikiPageId, ["Log"])
        return {
            wikiPageId,
            all: read(ANA, address + "?version=1"),
            root: read(ANA, "moqui://wiki/" + SPACE),
            bad: read(ANA, address + "%"),
            cut,
            rest: read(ANA, wikiPageId, ["Log"], 60000),
            long: `## Log\n\n${long}\n`
        }
    },
    then({wikiPageId, all, root, bad, cut, rest, long}) {
        all.page == wikiPageId
        all.text === undefined
        all.sections.map(one => one.section) == ["Costs", "Budget (2026)", "Log"]
        root.text == "The first page.\n"
        bad.errors.includes("There is no such page")
        cut.text.length == 60000
        !!cut.revisions.Log
        cut.note.includes("from 60000")
        rest.note === undefined
        cut.text + rest.text == long
    }
})

feature("those who edit a page are told as people for what they wrote themselves, and what an edit takes out is told with a word on who works there", {
    when() {
        const documentKey = "WikiPage:" + shared.page
        as(ANA, () => {
            for (const [userId, byAssist] of [[BEN, "Y"], [CID, "N"]]) make("moqui.resource.CollabDocumentEditor", {documentKey, userId, byAssist})
        })
        const now = read(ANA, shared.page)
        const done = change(ANA, shared.page, [{section: "Notes", delete: true, revision: now.revisions.Notes}])
        return {now, done, after: read(ANA, shared.page)}
    },
    then({now, done, after}) {
        now.people_editing == [CID.toLowerCase()]
        done.written === true
        done.changed == []
        done.removed == ["Notes"]
        /Dev for .* on "Notes"/.test(done.warning)
        !after.text.includes("## Notes")
    }
})

feature("a card says which part of the page is meant, and what its call could not do is told before it", {
    when() {
        const preview = more => as(ANA, () => tools().preview(Object.assign({wikiPageId: shared.page}, more)))
        const root = read(ANA, "moqui://wiki/" + SPACE)
        return {
            blank: preview({changes: [{insert: "The end.", section: ""}]}),
            whole: preview({wikiPageId: root.page, changes: [{section: "", text: "Another.", revision: root.revisions[""]}]}),
            path: preview({wikiPageId: SPACE + "/Plan", changes: [{insert: "x"}]}),
            nowhere: preview({changes: [{insert: "x"}], working_on: "Next steps"}),
            there: preview({working_on: "Tasks"})
        }
    },
    then({blank, whole, path, nowhere, there}) {
        blank.words == 'Adds at the end of the page: "The end."'
        whole.words == 'Replaces what is before the first heading with: "Another."'
        path.errors.includes(shared.page)
        nowhere.errors.includes("Next steps")
        there.words.includes('"Tasks"')
    }
})
