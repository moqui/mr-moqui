// Spam & blocked in Chat's rail and rooms in a browser (plans/archive/Comms-Messaging.md §18.3 phase 11; plans/archive/Comms-Messaging2.md
// §1 Tests): chat.walk.a has a text room the spam filter put out of sight (ChatWalkFixtures). The rail's Spam & blocked chip
// counts it, and lists it with its Spam chip; the room has the spam banner, with Not spam and Report spam in place of the
// composer, and its menu Block this number and Report spam. Not spam brings it back to the rail, with its composer. Report
// spam from the room's menu, once confirmed, blocks the number: the room is in Spam & blocked again with the Blocked chip and
// the banner's Unblock, which brings it back. A direct chat's menu blocks the person (Block Chat Walk B), with its own banner
// and Unblock. An acceptance test (a walk against the suite's server):
// ./moq accept basic-comms --spec ChatSpam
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
    page.locator(".m-chat-room-header, .m-chat-composer, .m-chat-filtered").first().waitFor({timeout: 20})
}
// the room menu (the header's Room button): its items' texts, then closed
function roomMenuItems(page) {
    page.getByRole("button", {name: "Room", exact: true}).click()
    page.locator(".q-menu").waitFor()
    // each item's words, its icon's ligature left out
    const items = page.evaluate(() =>
        Array.from(document.querySelectorAll(".q-menu .q-item")).map(el =>
            Array.from(el.querySelectorAll(".q-item__section:not(.q-item__section--avatar)"))
                .map(section => section.textContent)
                .join(" ")
                .replace(/\s+/g, " ")
                .trim()
        )
    )
    page.keyboard.press("Escape")
    page.locator(".q-menu").waitFor({state: "detached"})
    return items
}
function roomMenu(page, item) {
    page.getByRole("button", {name: "Room", exact: true}).click()
    page.locator(".q-menu").getByText(item, {exact: true}).click()
}
// a confirmation's button (Quasar's dialog over the page)
function confirm(page, label) {
    const dialog = page.locator(".q-dialog").last()
    dialog.getByRole("button", {name: label, exact: true}).click()
    dialog.waitFor({state: "detached"})
}
// the rail's Spam & blocked chip: its count, or null when there is no chip
const spamCount = page =>
    page.evaluate(() => {
        const chip = document.querySelector(".m-chat-root .q-chip[data-filter='spam']")
        if (!chip) return null
        const count = chip.querySelector(".text-weight-bold")
        return count ? Number(count.textContent.trim()) : 0
    })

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
        rooms.spam = (
            (chat(a, "rooms", {filter: "spam"}, "GET").roomList || []).find(room => room.roomTypeEnumId === "CrtExternal") || {}
        ).chatRoomId
        rooms.direct = chat(a, "createDirect", {userIds: rooms.b, encrypted: "false"}).chatRoomId
    },
    cleanupSpec() {
        // what a failed walk left blocked is unblocked (Unblock takes the report back)
        if (!a) return
        for (const id of [rooms.spam, rooms.direct]) if (id) chat(a, "unblockRoom", {chatRoomId: id})
    }
})

feature(
    "the rail's Spam & blocked chip counts the spam room and lists it with its Spam chip; its banner has Not spam and Report spam for a composer, and Not spam brings it back",
    {
        when() {
            a.goto("/qapps/BasicComms/Chat")
            const chip = a.locator(".m-chat-root .q-chip[data-filter='spam']")
            chip.waitFor({timeout: 20})
            const countBefore = spamCount(a)
            const allRow = a.locator(".m-chat-root .q-item[data-room='" + rooms.spam + "']").count()
            chip.click()
            const row = a.locator(".m-chat-root .q-item[data-room='" + rooms.spam + "']")
            row.waitFor()
            const rowChip = row.locator(".m-chat-filtered-chip")
            const listed = {chip: rowChip.text().trim(), filtered: rowChip.attribute("data-filtered")}
            row.click()
            const banner = a.locator(".m-chat-filtered")
            banner.waitFor()
            const shown = {
                filtered: banner.attribute("data-filtered"),
                text: banner.text().replace(/\s+/g, " ").trim(),
                composer: a.locator(".m-chat-composer").count()
            }
            const menu = roomMenuItems(a)
            banner.getByRole("button", {name: "Not spam"}).click()
            banner.waitFor({state: "detached"})
            a.locator(".m-chat-composer").waitFor()
            a.waitFor(() => {
                const chip = document.querySelector(".m-chat-root .q-chip[data-filter='spam']")
                return !chip || !chip.querySelector(".text-weight-bold")
            })
            // All lists it again, with no chip
            a.locator(".m-chat-root .q-chip[data-filter='all']").click()
            row.waitFor()
            return {
                countBefore,
                allRow,
                listed,
                shown,
                menu,
                chipAfter: row.locator(".m-chat-filtered-chip").count(),
                countAfter: spamCount(a)
            }
        },
        then({countBefore, allRow, listed, shown, menu, chipAfter, countAfter}) {
            countBefore == 1
            allRow == 0
            listed.chip == "Spam" && listed.filtered == "spam"
            shown.filtered == "spam"
            shown.text.includes("This conversation looks like spam. It does not notify you, and its links do not open.")
            shown.text.includes("Not spam") && shown.text.includes("Report spam")
            shown.composer == 0
            menu.includes("Block this number") && menu.includes("Report spam")
            chipAfter == 0
            !countAfter
        }
    }
)

feature(
    "Report spam from the room's menu, confirmed, blocks the number: the room is in Spam & blocked with the Blocked chip and the banner's Unblock, which brings it back",
    {
        when() {
            openRoom(a, rooms.spam)
            a.locator(".m-chat-composer").waitFor()
            roomMenu(a, "Report spam")
            const asked = a.locator(".q-dialog").last().text()
            confirm(a, "Report spam")
            const banner = a.locator(".m-chat-filtered")
            banner.waitFor()
            const shown = {filtered: banner.attribute("data-filtered"), text: banner.text().replace(/\s+/g, " ").trim()}
            const count = a.waitFor(() => {
                const chip = document.querySelector(".m-chat-root .q-chip[data-filter='spam'] .text-weight-bold")
                return chip ? Number(chip.textContent.trim()) : null
            })
            a.locator(".m-chat-root .q-chip[data-filter='spam']").click()
            const row = a.locator(".m-chat-root .q-item[data-room='" + rooms.spam + "']")
            row.waitFor()
            const rowChip = row.locator(".m-chat-filtered-chip").text().trim()
            const menu = roomMenuItems(a)
            banner.getByRole("button", {name: "Unblock"}).click()
            banner.waitFor({state: "detached"})
            a.locator(".m-chat-composer").waitFor()
            a.waitFor(() => {
                const chip = document.querySelector(".m-chat-root .q-chip[data-filter='spam']")
                return !chip || !chip.querySelector(".text-weight-bold")
            })
            return {asked, shown, count, rowChip, menu}
        },
        then({asked, shown, count, rowChip, menu}) {
            asked.includes("The number is blocked for you")
            shown.filtered == "blocked"
            shown.text.includes("You blocked this number: its texts do not notify you and its calls are refused.")
            shown.text.includes("Unblock")
            count == 1
            rowChip == "Blocked"
            menu.includes("Unblock")
            !menu.includes("Report spam")
        }
    }
)

feature(
    "a direct chat's menu blocks the person: the banner says so with Unblock, the room is in Spam & blocked, and Unblock brings it back",
    {
        when() {
            openRoom(a, rooms.direct)
            a.locator(".m-chat-composer").waitFor()
            const menu = roomMenuItems(a)
            roomMenu(a, "Block Chat Walk B")
            const asked = a.locator(".q-dialog").last().text()
            confirm(a, "Block")
            const banner = a.locator(".m-chat-filtered")
            banner.waitFor()
            const shown = {filtered: banner.attribute("data-filtered"), text: banner.text().replace(/\s+/g, " ").trim()}
            a.locator(".m-chat-root .q-chip[data-filter='spam']").click()
            const row = a.locator(".m-chat-root .q-item[data-room='" + rooms.direct + "']")
            row.waitFor()
            const rowChip = row.locator(".m-chat-filtered-chip").text().trim()
            banner.getByRole("button", {name: "Unblock"}).click()
            banner.waitFor({state: "detached"})
            a.locator(".m-chat-composer").waitFor()
            return {menu, asked, shown, rowChip}
        },
        then({menu, asked, shown, rowChip}) {
            menu.includes("Block Chat Walk B")
            !menu.includes("Report spam")
            asked.includes("Their messages are hidden from you and do not notify you")
            shown.filtered == "blocked"
            shown.text.includes("You blocked Chat Walk B. Their messages do not notify you; unblock them to write here.")
            rowChip == "Blocked"
        }
    }
)
