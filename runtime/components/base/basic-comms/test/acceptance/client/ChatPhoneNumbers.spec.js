// Phone numbers in Chat in a browser (plans/archive/Comms-Messaging.md §18.3 phase 18 and §9; plans/archive/Comms-Messaging2.md §1 Tests):
// chat.walk.a, the owner of a plain private room, adds an outside number in the members pane's Add by phone number, with
// the person's name and their consent (Add waits for it), on chat.walk.a's number for room texts; the member is listed by
// name, number and the number they get texts from, with the welcome text not sent (the walk's SMS bridge is disabled), the
// composer says each message also goes as a text, and the room's line of the add names them as the room does, both as it
// comes and when the room is opened again. Take out of the room removes them.
// Then a new direct message to a phone number: the picker offers to text the typed number, Start opens that number's text
// room, with the SMS banner and Text message in its composer. The user and the number are ChatWalkFixtures'. An acceptance
// test (a walk against the suite's server):
// ./moq accept basic-comms --spec ChatPhoneNumbers
const PASSWORD = "Harbor-quartz-42!"
const OURS = "+15550007000"
const MEMBER = "+15552227100"
const TEXTED = "+15552227200"
let a = null
const room = {}

// a Chat transition from a page of the user
function chat(page, name, params, method) {
    return page.evaluate(
        ([name, params, method]) =>
            window.moqui.request("/apps/BasicComms/Chat/" + name, {method, params}).then(result => result.json || {}),
        [name, params || {}, method || "POST"]
    )
}
function openRoom(page, chatRoomId) {
    page.goto("/qapps/BasicComms/Chat?chatRoomId=" + chatRoomId)
    page.locator(".m-chat-composer").waitFor({timeout: 20})
}
// an item of the room's menu (the header's Room button)
function roomMenu(page, item) {
    page.getByRole("button", {name: "Room", exact: true}).click()
    page.locator(".q-menu").getByText(item, {exact: true}).click()
}

spec({
    timeout: 120,
    setupSpec() {
        a = browser.newPage({user: "chat.walk.a", password: PASSWORD, timeout: 30})
        a.allowProblems(/userPhoto\?userId=/)
        a.goto("/qapps/BasicComms/Home")
        room.name = "Walk texts " + Date.now()
        room.id = chat(a, "createRoom", {roomTypeEnumId: "private", roomName: room.name, encrypted: "false"}).chatRoomId
    },
    cleanupSpec() {
        // a text member a failed walk left is taken out (the rooms stay chat.walk.a's)
        if (!a || !room.id) return
        const members = chat(a, "textMembers", {chatRoomId: room.id}, "GET").memberList || []
        for (const member of members) chat(a, "removeMember", {chatRoomId: room.id, chatActorId: member.chatActorId})
    }
})

feature(
    "Add by phone number in the members pane: the number, a name and the consent add a text member on our number; Take out removes them",
    {
        when() {
            openRoom(a, room.id)
            roomMenu(a, "Members")
            const pane = a.locator("[data-pane='members']")
            pane.getByRole("button", {name: "Add by phone number"}).click()
            const dialog = a.locator(".q-dialog").last()
            dialog.locator("input[name=textMemberNumber]").fill(MEMBER)
            // the name field takes the focus, so the number is checked (the numbers of ours it can go on)
            dialog.locator("input[name=textMemberName]").fill("Pat Walker")
            const before = {addEnabled: dialog.locator(".m-chat-text-submit").isEnabled(), cost: dialog.text()}
            dialog.getByText("This person agreed to get the room's texts").click()
            a.waitFor(() => {
                const el = document.querySelector(".q-dialog .m-chat-text-submit")
                return el && !el.disabled && !el.classList.contains("disabled")
            })
            dialog.locator(".m-chat-text-submit").click()
            dialog.waitFor({state: "hidden"})
            const member = pane.locator(".m-chat-text-member")
            member.waitFor()
            const memberText = member.text().replace(/\s+/g, " ").trim()
            // the composer's line and the room's line of the add
            const costLine = a.getByText("Also sent as a text to 1 number")
            costLine.waitFor()
            // the timeline's line (its icon's ligature and its time left out)
            const addLine = () =>
                a.waitFor(() => {
                    const line = Array.from(document.querySelectorAll(".m-chat-root div.text-caption")).find(el =>
                        / added .* by text/.test(el.textContent)
                    )
                    if (!line) return null
                    const icon = line.querySelector(".q-icon")
                    return line.textContent
                        .replace(icon ? icon.textContent : "", "")
                        .replace(/ · [^·]*$/, "")
                        .replace(/\s+/g, " ")
                        .trim()
                })
            const lineLive = addLine()
            // the same line when the room is opened again
            openRoom(a, room.id)
            const lineOpened = addLine()
            roomMenu(a, "Members")
            member.waitFor()
            // Take out of the room, from the member's menu
            member.getByRole("button", {name: "Member"}).click()
            a.locator(".q-menu").getByText("Take out of the room").click()
            member.waitFor({state: "detached"})
            const after = chat(a, "textMembers", {chatRoomId: room.id}, "GET")
            return {before, memberText, lineLive, lineOpened, left: (after.memberList || []).length}
        },
        then({before, memberText, lineLive, lineOpened, left}) {
            lineLive == "Chat Walk A added Pat Walker by text"
            lineOpened == "Chat Walk A added Pat Walker by text"
            !before.addEnabled
            before.cost.includes("With 1 text members, one message is 1 texts")
            memberText.includes("Pat Walker")
            memberText.includes(MEMBER) && memberText.includes("by text from " + OURS)
            memberText.includes("The welcome text was not sent")
            left == 0
        }
    }
)

feature(
    "a new direct message to a phone number offers to text it, and Start opens that number's text room, with the SMS banner and Text message",
    {
        when() {
            a.goto("/qapps/BasicComms/Chat")
            a.locator(".m-chat-root").waitFor({timeout: 20})
            a.getByRole("button", {name: "New message or room"}).click()
            a.locator(".q-menu").getByText("New direct message", {exact: true}).click()
            const dialog = a.locator(".q-dialog").last()
            // the label says a number may be typed once the user's numbers that text are read
            dialog.getByText("To: people or a phone number").waitFor()
            dialog.locator("input.q-field__input").fill(TEXTED)
            const option = a.locator(".q-menu .q-item").getByText("Text " + TEXTED)
            option.waitFor()
            option.click()
            const hint = dialog.getByText("A text from your number").text().trim()
            dialog.getByRole("button", {name: "Start", exact: true}).click()
            a.waitForURL(/chatRoomId=/)
            a.locator(".m-chat-composer").waitFor({timeout: 20})
            const roomId = decodeURIComponent((/[?&]chatRoomId=([^&#]*)/.exec(a.url()) || [])[1] || "")
            const placeholder = a.waitFor(() => {
                const el = document.querySelector(".m-chat-composer [data-placeholder]")
                return el && el.getAttribute("data-placeholder")
            })
            const banner = a.getByText("Texts go through the phone network and the SMS provider").count() > 0
            const view = chat(a, "roomView", {chatRoomId: roomId}, "GET")
            return {hint, roomId, placeholder, banner, type: view.room ? view.room.roomTypeEnumId : null}
        },
        then({hint, roomId, placeholder, banner, type}) {
            hint.startsWith("A text from your number: the conversation with this number opens.")
            roomId.length > 0
            type == "CrtExternal"
            placeholder == "Text message"
            banner
        }
    }
)
