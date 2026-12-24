// Compose left by browser Back to another document (COM-UI-041, plans/ui-review-basic-comms.md, December 5): a draft written
// on the Compose page, and one in a Compose dock of the Inbox, each opened as a page of its own after another page, is left by
// the browser's Back within the timed save's wait (3 s). The page is not unmounted, so the save it does on leaving inside the
// app never ran and the draft was lost; it is now posted as the page goes (pagehide, with keepalive). Each draft is found in
// Drafts by its subject, with the bold word as it was typed. The user is ChatWalkFixtures' chat.walk.a, whose mail account
// is never reached (a draft only). An acceptance test (a walk against the suite's server):
// ./moq accept basic-comms --spec ComposeBack
const PASSWORD = "Harbor-quartz-42!"
let a = null

// the draft of this subject: its body as composeData answers it, or null while Drafts has none
function draftBody(page, subject) {
    return page.evaluate(
        subject =>
            window.moqui
                .request("/apps/BasicComms/Inbox/Mail/threads", {params: {view: "drafts"}})
                .then(result => ((result.json || {}).threadList || []).find(row => String(row.subject || "") === subject))
                .then(row =>
                    !row
                        ? null
                        : window.moqui
                              .request("/apps/BasicComms/Inbox/Compose/composeData", {params: {emailMessageId: row.emailMessageId}})
                              .then(result => String(((result.json || {}).compose || {}).body || ""))
                ),
        subject
    )
}
// the draft's body once Drafts has it (the save posted as the page went may still be on its way)
function savedBody(page, subject) {
    const end = Date.now() + 15000
    let body = draftBody(page, subject)
    while (body == null && Date.now() < end) {
        page.evaluate(() => new Promise(resolve => setTimeout(resolve, 250)))
        body = draftBody(page, subject)
    }
    return body
}
// a subject and a body with a bold word, typed in the composer at once: well within the timed save's wait
function write(page, subject) {
    page.locator(".m-compose input[name=subject]").click()
    page.keyboard.type(subject)
    page.locator(".m-compose [contenteditable=true]").click()
    // the editor's bold key is Command's on a Mac
    const bold = page.evaluate(() => (/Mac/.test(navigator.platform) ? "Meta+b" : "Control+b"))
    page.keyboard.type("Keep ")
    page.keyboard.press(bold)
    page.keyboard.type("bold")
    page.keyboard.press(bold)
    page.keyboard.type(" here.")
}
function back(page) {
    page.evaluate(() => history.back())
    page.waitForURL(/\/BasicComms\/Home/, {timeout: 20})
}

spec({
    timeout: 120,
    setupSpec() {
        a = browser.newPage({user: "chat.walk.a", password: PASSWORD, timeout: 30})
        a.allowProblems(/userPhoto\?userId=/)
    }
})

feature("a draft on the Compose page, opened as a page of its own, is saved when Back leaves it before its timed save", {
    when() {
        const subject = "Back from the page " + Date.now()
        a.goto("/qapps/BasicComms/Home")
        a.goto("/qapps/BasicComms/Inbox/Compose")
        a.locator(".m-compose [contenteditable=true]").waitFor({timeout: 20})
        write(a, subject)
        back(a)
        return {body: savedBody(a, subject)}
    },
    then({body}) {
        body != null
        body.includes("<strong>bold</strong>")
        body.includes("Keep ")
    }
})

feature("a draft in a Compose dock of the Inbox, opened as a page of its own, is saved when Back leaves it", {
    when() {
        const subject = "Back from the dock " + Date.now()
        a.goto("/qapps/BasicComms/Home")
        a.goto("/qapps/BasicComms/Inbox/Mail")
        a.locator(".m-inbox").waitFor({timeout: 20})
        a.evaluate(() => {
            // its label (its icon's text is in the button too)
            const button = Array.from(document.querySelectorAll("button")).find(
                el => Array.from(el.querySelectorAll(".block")).some(label => label.textContent.trim() === "Compose")
            )
            if (button) button.click()
            return !!button
        })
        a.locator(".m-compose [contenteditable=true]").waitFor({timeout: 20})
        write(a, subject)
        back(a)
        return {body: savedBody(a, subject)}
    },
    then({body}) {
        body != null
        body.includes("<strong>bold</strong>")
    }
})

feature("a draft left by Back just after its first save keeps what was typed after that save", {
    when() {
        const subject = "Back after a save " + Date.now()
        a.goto("/qapps/BasicComms/Home")
        a.goto("/qapps/BasicComms/Inbox/Compose")
        a.locator(".m-compose [contenteditable=true]").waitFor({timeout: 20})
        write(a, subject)
        // the timed save (3 s) has the first text; more is typed, and Back comes before the next save
        a.waitFor(() => !!document.querySelector(".m-compose") && document.querySelector(".m-compose").textContent.includes("Saved"), {
            timeout: 10
        })
        a.locator(".m-compose [contenteditable=true]").click()
        a.keyboard.press("End")
        a.keyboard.type(" And more after the save.")
        back(a)
        return {body: savedBody(a, subject)}
    },
    then({body}) {
        body != null
        body.includes("<strong>bold</strong>")
        body.includes("And more after the save.")
    }
})
