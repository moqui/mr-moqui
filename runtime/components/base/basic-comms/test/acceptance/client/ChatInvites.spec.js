// A room's invite links and the join page in a browser (plans/archive/Comms-Messaging.md §18.3 phase 17; plans/archive/Comms-Messaging2.md
// §1 Tests): chat.walk.a, the owner of a private room, makes a link that needs approval in the room menu's Invite links (its
// label, its Approval chip and its QR code with the link's address); chat.walk.b opens the link's page, /join/<token>, sees
// the room's name and member count and asks to join with a note; chat.walk.a's room says one person asks to join, Review
// lists the request with its note and Approve lets chat.walk.b in, whose page then opens the room. In a public room the link
// needs no approval: chat.walk.b joins from its page and lands in the room. Signed out, the page asks to sign in and goes to
// the sign-in page; a revoked link's page is not found. The users are ChatWalkFixtures'. An acceptance test (a walk against
// the suite's server):
// ./moq accept basic-comms --spec ChatInvites
const PASSWORD = "Harbor-quartz-42!"
let a = null
let b = null
const rooms = {}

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
// the room's Invite links: a new link, with approval or not, and its address from its QR code's view
function makeLink(page, label, approval) {
    roomMenu(page, "Invite links")
    const dialog = page.locator(".m-chat-invites")
    dialog.getByText("No invite links").waitFor()
    dialog.locator("input[name=inviteLabel]").fill(label)
    const toggle = dialog.getByText("A moderator approves each person").count() > 0
    if (approval) dialog.getByText("A moderator approves each person").click()
    const note = dialog.getByText("Anyone with an account here may join a public room").count() > 0
    dialog.getByRole("button", {name: "Make a link"}).click()
    const row = dialog.locator(".m-chat-invite-link")
    row.waitFor()
    const shown = {
        name: row.locator(".q-item__label").first().text(),
        caption: row.locator(".q-item__label--caption").text(),
        approval: row.getByText("Approval").count() > 0,
        toggle,
        note
    }
    row.getByRole("button", {name: "QR code"}).click()
    const qr = dialog.locator(".m-chat-invite-qr")
    qr.locator("img").waitFor()
    shown.qrImage = qr.locator("img").attribute("src").startsWith("data:image/svg+xml")
    shown.url = qr.locator(".text-caption").text().trim()
    qr.getByRole("button", {name: "Back"}).click()
    row.waitFor()
    page.keyboard.press("Escape")
    dialog.waitFor({state: "hidden"})
    shown.path = shown.url.replace(/^https?:\/\/[^/]+/, "")
    return shown
}

spec({
    timeout: 120,
    setupSpec() {
        a = browser.newPage({user: "chat.walk.a", password: PASSWORD, timeout: 30})
        b = browser.newPage({user: "chat.walk.b", password: PASSWORD, timeout: 30})
        for (const page of [a, b]) {
            page.allowProblems(/userPhoto\?userId=/)
            page.goto("/qapps/BasicComms/Home")
        }
        rooms.b = b.evaluate(() => window.moqui.webrootVue.userId)
        rooms.private = chat(a, "createRoom", {
            roomTypeEnumId: "private",
            roomName: "Walk invites " + Date.now(),
            encrypted: "false"
        }).chatRoomId
        rooms.public = chat(a, "createRoom", {
            roomTypeEnumId: "public",
            roomName: "Walk open room " + Date.now(),
            encrypted: "false"
        }).chatRoomId
    },
    cleanupSpec() {
        // chat.walk.b leaves both rooms; the links are revoked by the walk, and the rooms stay chat.walk.a's
        for (const id of [rooms.private, rooms.public]) if (id) chat(b, "leave", {chatRoomId: id})
    }
})

feature(
    "in Invite links the owner of a private room makes a link that needs approval: listed with its label and Approval, and its QR code has the address",
    {
        when() {
            openRoom(a, rooms.private)
            rooms.link = makeLink(a, "Walk link", true)
            return rooms.link
        },
        then({name, caption, approval, toggle, note, qrImage, url, path}) {
            name.startsWith("Walk link")
            approval
            toggle
            !note
            caption.includes("Ends in 7 days") && caption.includes("0 used") && caption.includes("Chat Walk A")
            qrImage
            url.startsWith("http") && url.split("/").slice(-2)[0] == "join"
            path.startsWith("/join/")
        }
    }
)

feature(
    "chat.walk.b asks to join from the link's page; the owner's room says so, Review lists the note and Approve lets them in; their page then opens the room",
    {
        when() {
            b.goto(rooms.link.path)
            b.locator(".m-chat-join-name").waitFor()
            const page = {name: b.locator(".m-chat-join-name").text().trim(), text: b.text()}
            b.locator("input[name=joinNote]").fill("From the walk")
            b.getByRole("button", {name: "Ask to join"}).click()
            b.locator(".m-chat-join-asked").waitFor()
            page.asked = b.locator(".m-chat-join-asked").text().trim()
            // the owner's room hears the request (a push on the room's topic); a room opened before it reads the count again
            const banner = a.locator(".m-chat-join-banner")
            try {
                banner.waitFor({timeout: 10})
            } catch (err) {
                openRoom(a, rooms.private)
                banner.waitFor()
            }
            const bannerText = banner.text()
            banner.getByRole("button", {name: "Review"}).click()
            const requests = a.locator(".m-chat-join-requests")
            const request = requests.locator(".m-chat-join-request")
            request.waitFor()
            const requestText = request.text()
            const requestUser = request.attribute("data-user")
            request.locator(".m-chat-join-approve").click()
            requests.getByText("Nobody is waiting to join").waitFor()
            a.keyboard.press("Escape")
            requests.waitFor({state: "hidden"})
            banner.waitFor({state: "hidden"})
            const members = chat(a, "roomView", {chatRoomId: rooms.private}, "GET")
            // chat.walk.b's page again: a member now, so Open the room
            b.goto(rooms.link.path)
            b.getByRole("button", {name: "Open the room"}).click()
            b.waitForURL(/chatRoomId=/)
            b.locator(".m-chat-composer").waitFor({timeout: 20})
            return {
                page,
                bannerText,
                requestText,
                requestUser,
                memberIds: (members.memberList || []).map(m => m.userId),
                opened: b.url()
            }
        },
        then({page, bannerText, requestText, requestUser, memberIds, opened}) {
            page.name.startsWith("Walk invites")
            page.text.includes("1 member")
            page.text.includes("Chat Walk A shared this link")
            page.text.includes("A moderator lets you in.")
            page.asked.startsWith("Your request is with the room's moderators")
            bannerText.includes("1 person asks to join")
            requestUser == rooms.b
            requestText.includes("Chat Walk B") &&
                requestText.includes("From the walk") &&
                requestText.includes("By the link Walk link")
            memberIds.includes(rooms.b)
            opened.includes("chatRoomId=" + rooms.private)
        }
    }
)

feature("a public room's link needs no approval: chat.walk.b joins from its page and lands in the room", {
    when() {
        openRoom(a, rooms.public)
        const link = makeLink(a, "Open link", false)
        b.goto(link.path)
        b.locator(".m-chat-join-name").waitFor()
        const noNote = b.locator("input[name=joinNote]").count() == 0
        b.getByRole("button", {name: "Join", exact: true}).click()
        b.waitForURL(/chatRoomId=/)
        b.locator(".m-chat-composer").waitFor({timeout: 20})
        const members = chat(a, "roomView", {chatRoomId: rooms.public}, "GET")
        // the link's line in the room: chat.walk.b joined by an invite link
        b.getByText("Chat Walk B joined by an invite link").waitFor()
        rooms.openLink = link
        return {link, noNote, memberIds: (members.memberList || []).map(m => m.userId), opened: b.url()}
    },
    then({link, noNote, memberIds, opened}) {
        !link.toggle
        link.note
        !link.approval
        noNote
        memberIds.includes(rooms.b)
        opened.includes("chatRoomId=" + rooms.public)
    }
})

feature("signed out, the link's page asks to sign in and goes to the sign-in page; a revoked link's page is not found", {
    when() {
        const anon = browser.newPage()
        anon.goto(rooms.link.path)
        const signIn = anon.getByRole("button", {name: "Sign in to join"})
        signIn.waitFor()
        const text = anon.text()
        signIn.click()
        anon.waitForURL(/\/Login/)
        // the owner revokes both links in Invite links
        const revoked = []
        for (const id of [rooms.private, rooms.public]) {
            openRoom(a, id)
            roomMenu(a, "Invite links")
            const dialog = a.locator(".m-chat-invites")
            dialog.locator(".m-chat-invite-link").waitFor()
            dialog.locator(".m-chat-invite-link").getByRole("button", {name: "Revoke"}).click()
            dialog.getByText("No invite links").waitFor()
            a.keyboard.press("Escape")
            dialog.waitFor({state: "hidden"})
            revoked.push(id)
        }
        const after = session().get(rooms.link.path, {expect: [404, 403, 400, 200]})
        return {text, login: anon.url(), revoked, afterStatus: after.status, afterText: after.text}
    },
    then({text, login, revoked, afterStatus, afterText}) {
        text.includes("You need an account on this server to join")
        login.includes("/Login")
        revoked.length == 2
        afterStatus == 404
        !afterText.includes("Walk invites")
    }
})
