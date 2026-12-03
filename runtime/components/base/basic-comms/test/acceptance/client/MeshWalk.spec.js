// Mesh's screens in a browser (plans/archive/Chat-Mesh.md §5, Acceptance; docs/interfaces/Chat-Mesh.md), as john.doe, an
// administrator with MESH_ADMIN and MESH_ADMIN_TRUST, on the radio, address and follow of test/acceptance/MeshWalkFixtures.
// Settings, Chat, Mesh: Get a code shows a code in force, the linked radio is listed, and the room it follows with tag 1,
// whose Send is set to Mentions of me and shows so after a reload. Admin commands from your radios: Turn on for a radio
// asks who you are (the strong sign-in of §4.6), and cancelled leaves admin Off; Lock all, confirmed, says it locked.
// System, Chat Bridges, Mesh radios: the radio with what it hears (a repeater, a channel message), a test send waiting
// for the radio (its bridge is disabled, so no node opens it), and Add a radio refusing a public TCP host. System, Mesh
// Admin: marking oneself trusted is refused. The radio itself (linking by a code from a radio, lines, delivery, admin
// over the mesh, a room relayed between two bridges) is crates/moqui-channels/src/mesh/tests.rs against fake radios,
// and the app's outbox over its radio crates/moqui-host/tests/it/mesh_outbox.rs. An acceptance test (a walk against the
// suite's server):
// ./moq accept basic-comms --spec MeshWalk
let page = null

// a notification's text, once one with `words` shows
function notified(page, words) {
    return page.waitFor(
        words =>
            Array.from(document.querySelectorAll(".q-notification"))
                .map(el => el.textContent)
                .find(text => text.includes(words)) || null,
        {arg: words}
    )
}
// the last dialog's button
function dialogButton(page, label) {
    return page.locator(".q-dialog").last().getByRole("button", {name: label, exact: true})
}
// a refusal the walk asks for: its error response and warning are taken, so they do not fail the feature
function refusedAsExpected(page, url) {
    const taken = page.takeProblems()
    const unexpected = taken.filter(problem => !String(problem).includes(url) && !/^notification: warning/.test(String(problem)))
    if (unexpected.length) throw new Error("unexpected problems: " + unexpected.join("; "))
}

spec({
    timeout: 120,
    setupSpec() {
        page = browser.newPage({user: "john.doe", timeout: 30})
        page.allowProblems(/userPhoto\?userId=/)
    }
})

feature("Settings, Chat, Mesh: a code, the linked radio, and what goes to the room it follows", {
    when() {
        page.goto("/qapps/BasicComms/Settings/Chat")
        page.getByText("Walk handheld").first().waitFor()
        page.getByRole("button", {name: "Get a code"}).click()
        page.getByText("A code is in force until").first().waitFor()
        const rooms = page.locator("form, .q-table, .q-list").getByText("Mesh walk room").count()
        // the follow's Send: Mentions of me, saved
        page.getByLabel("Send", {exact: true}).first().click()
        page.locator(".q-menu").getByText("Mentions of me", {exact: true}).click()
        page.locator(".q-menu").waitFor({state: "detached"})
        // the Save of that form (the page has a Save in each of its forms)
        const marked = page.evaluate(() => {
            const field = Array.from(document.querySelectorAll(".q-field")).find(el =>
                (el.querySelector(".q-field__label") || {}).textContent === "Send")
            const form = field && field.closest("form")
            const save = form && Array.from(form.querySelectorAll("button")).find(el => el.textContent.trim() === "Save")
            if (save) save.setAttribute("data-walk", "policy-save")
            return !!save
        })
        page.locator("[data-walk='policy-save']").click()
        page.settle()
        page.goto("/qapps/BasicComms/Settings/Chat")
        page.getByText("Rooms on your radio").first().waitFor()
        const text = page.text()
        // the follows and their Send, past the page's other settings (which say "Mentions only" too)
        return {text, follows: text.slice(text.indexOf("Rooms on your radio")), rooms, marked}
    },
    then({text, follows, rooms, marked}) {
        rooms >= 1
        marked === true
        text.includes("Walk handheld")
        follows.includes("Mesh walk room")
        follows.includes("Mentions")
    }
})

feature("Admin commands from your radios: turning one on asks who you are, and Lock all locks", {
    when() {
        page.getByText("Admin commands from your radios").first().waitFor()
        page.getByRole("button", {name: "Turn on for a radio"}).click()
        page.locator(".q-dialog").getByText("Admin commands from a radio").first().waitFor()
        page.locator(".q-dialog").last().getByRole("button", {name: "Turn on", exact: true}).click()
        // no strong sign-in in the last hour: the form asks the user to confirm who they are
        const asked = page.locator(".q-dialog").getByText("Confirm it is you").first().waitFor()
        dialogButton(page, "Cancel").click()
        page.settle()
        refusedAsExpected(page, "/enableMeshAdmin")
        page.goto("/qapps/BasicComms/Settings/Chat")
        page.getByText("Admin commands from your radios").first().waitFor()
        const adminText = page.text()
        page.getByRole("button", {name: "Lock all"}).click()
        dialogButton(page, "Confirm").click()
        const locked = notified(page, "Locked")
        return {asked, adminText, locked}
    },
    then({asked, adminText, locked}) {
        asked === true
        // still off: nothing was turned on without the sign-in
        adminText.includes("Off")
        !adminText.includes("On, unlocked")
        locked.includes("admin commands are off for all your radios")
    }
})

feature("System, Chat Bridges: the radio, what it hears, a test send, and a public TCP host refused", {
    when() {
        page.goto("/qapps/system/ChatBridges")
        page.getByText("What it hears").first().waitFor()
        const heard = page.text()
        page.getByLabel("Text").first().fill("Walk test")
        page.getByRole("button", {name: "Send a test", exact: true}).first().click()
        const sent = notified(page, "The radio sends it")
        page.goto("/qapps/system/ChatBridges")
        page.getByText("Walk radio").first().waitFor()
        const waiting = page.text()
        page.getByRole("button", {name: "Add a radio"}).click()
        const dialog = page.locator(".q-dialog").last()
        dialog.getByLabel("Name").fill("Walk radio far away")
        dialog.getByText("TCP on the local network", {exact: true}).click()
        dialog.getByLabel("Host").fill("8.8.8.8")
        dialog.getByRole("button", {name: "Add", exact: true}).click()
        const refused = notified(page, "loopback or private")
        refusedAsExpected(page, "/storeRadio")
        return {heard, sent, waiting, refused}
    },
    then({heard, sent, waiting, refused}) {
        heard.includes("Walk radio")
        heard.includes("Ridge")
        heard.includes("Walk check on the public channel")
        sent.includes("The radio sends it")
        waiting.includes("Waiting for the radio")
        refused.includes("loopback or private")
    }
})

feature("System, Mesh Admin: an administrator cannot mark themselves trusted", {
    when() {
        page.goto("/qapps/system/MeshAdmin")
        page.getByRole("button", {name: "Mark a user trusted"}).click()
        const dialog = page.locator(".q-dialog").last()
        dialog.getByLabel("Username").fill("john.doe")
        dialog.getByLabel("Why").fill("Mesh walk")
        dialog.getByRole("button", {name: "Mark trusted", exact: true}).click()
        const refused = notified(page, "never you")
        refusedAsExpected(page, "/grantTrust")
        page.goto("/qapps/system/MeshAdmin")
        page.getByRole("button", {name: "Mark a user trusted"}).waitFor()
        return {refused, text: page.text()}
    },
    then({refused, text}) {
        refused.includes("Another administrator marks you trusted")
        !text.includes("Mesh walk")
    }
})
