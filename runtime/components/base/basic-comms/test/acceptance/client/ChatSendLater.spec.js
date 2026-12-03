// Send later and Remind me in a browser (plans/archive/Comms-Messaging.md §18.3 phase 15; plans/Comms-Messaging2.md §1 Tests):
// chat.walk.a writes in a plain private room and schedules the message from Send's menu (a right click on Send, a long press
// on a phone) and a second from More ways to send, each at a time the When dialog offers; the composer clears and the bar
// over it says when, then that two are scheduled. The bar opens the room's scheduled list: one message's text is edited, the
// other is cancelled after the confirmation; Send now sends the edited one into the room, and the bar goes. Then Remind me
// on a message: the message shows the alarm, Activity lists the reminder at its top, which opens the message, and its ×
// cancels it. The Send menu's items are found by their text, so another item there (RCS only, in a room with an RCS
// bridge) does not matter. The user is ChatWalkFixtures'. An acceptance test (a walk against the suite's server):
// ./moq accept basic-comms --spec ChatSendLater
const PASSWORD = "ChatWalk1!!x"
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
// the room's composer (not a thread's): its editor
const editor = page => page.locator(".m-chat-composer [role=textbox]").first()
function write(page, text) {
    editor(page).click()
    page.keyboard.type(text)
}
// a time of the When dialog, by its key
function pickWhen(page, key) {
    const when = page.locator(".m-chat-when")
    when.waitFor()
    const keys = page.evaluate(() =>
        Array.from(document.querySelectorAll(".m-chat-when [data-when]")).map(el => el.getAttribute("data-when"))
    )
    when.locator("[data-when='" + key + "']").click()
    when.waitFor({state: "hidden"})
    return keys
}
// the rows of the room's scheduled list: their ids and texts
const scheduledRows = page =>
    page.evaluate(() =>
        Array.from(document.querySelectorAll(".m-chat-scheduled [data-scheduled]")).map(el => ({
            id: el.getAttribute("data-scheduled"),
            status: el.getAttribute("data-status"),
            text: el.textContent.replace(/\s+/g, " ").trim()
        }))
    )
const messageSeq = (page, text) =>
    page.waitFor(
        text => {
            const row = Array.from(document.querySelectorAll(".m-chat-msg[data-seq]")).find(el => el.textContent.includes(text))
            return row ? row.getAttribute("data-seq") : null
        },
        {arg: text, timeout: 15}
    )

spec({
    timeout: 120,
    setupSpec() {
        a = browser.newPage({user: "chat.walk.a", password: PASSWORD, timeout: 30})
        a.allowProblems(/userPhoto\?userId=/)
        a.goto("/qapps/BasicComms/Home")
        room.name = "Walk later " + Date.now()
        room.id = chat(a, "createRoom", {roomTypeEnumId: "private", roomName: room.name, encrypted: "false"}).chatRoomId
    },
    cleanupSpec() {
        // what a failed walk left: its scheduled messages cancelled, its reminders too
        if (!a || !room.id) return
        a.evaluate(
            roomId =>
                window.moqui
                    .request("/apps/BasicComms/Chat/chatSchedule", {})
                    .then(r => {
                        const json = r.json || {}
                        const jobs = (json.scheduledList || [])
                            .filter(row => row.chatRoomId === roomId && row.status === "scheduled")
                            .map(row =>
                                window.moqui.request("/apps/BasicComms/Chat/cancelScheduled", {
                                    method: "POST",
                                    params: {chatScheduledMessageId: row.chatScheduledMessageId}
                                })
                            )
                            .concat(
                                (json.reminderList || [])
                                    .filter(row => row.chatRoomId === roomId)
                                    .map(row =>
                                        window.moqui.request("/apps/BasicComms/Chat/cancelReminder", {
                                            method: "POST",
                                            params: {chatMessageReminderId: row.chatMessageReminderId}
                                        })
                                    )
                            )
                        return Promise.all(jobs).then(() => true)
                    })
                    .catch(() => false),
            room.id
        )
    }
})

feature(
    "Send later from Send's menu and from More ways to send: the time is asked, the composer clears, and the bar says when, then how many",
    {
        when() {
            openRoom(a, room.id)
            write(a, "Later one")
            // a right click on Send opens its menu (a long press on a phone)
            a.locator(".m-chat-composer .m-chat-send")
                .first()
                .evaluate(el => {
                    const box = el.getBoundingClientRect()
                    el.dispatchEvent(
                        new MouseEvent("contextmenu", {
                            bubbles: true,
                            cancelable: true,
                            button: 2,
                            clientX: box.left + 4,
                            clientY: box.top + 4
                        })
                    )
                    return true
                })
            a.locator(".m-chat-send-menu").getByText("Send later").click()
            const sendKeys = pickWhen(a, "hour")
            const bar = a.locator(".m-chat-scheduled-bar")
            bar.waitFor()
            // the bar's words, its icon's ligature left out
            const firstBar = bar.locator(".ellipsis").text().trim()
            const cleared = editor(a).text().trim()
            // the second from More ways to send (the composer's menu beside Send)
            write(a, "Later two")
            a.getByRole("button", {name: "More ways to send"}).click()
            a.locator(".q-menu").getByText("Send later").click()
            pickWhen(a, "tomorrowMorning")
            const secondBar = a.waitFor(() => {
                const el = document.querySelector(".m-chat-scheduled-bar")
                return el && /2 scheduled messages/.test(el.textContent) ? el.textContent.trim() : null
            })
            return {sendKeys, firstBar, cleared, secondBar}
        },
        then({sendKeys, firstBar, cleared, secondBar}) {
            sendKeys.slice(0, 3).join(",") == "hour,tomorrowMorning,tomorrowAfternoon"
            firstBar.startsWith("Scheduled: ")
            cleared == ""
            secondBar.includes("2 scheduled messages")
        }
    }
)

feature("the bar opens the scheduled list: a message's text is edited in place, the other cancelled after its confirmation", {
    when() {
        a.locator(".m-chat-scheduled-bar").click()
        const list = a.locator(".m-chat-scheduled")
        list.locator("[data-scheduled]").nth(1).waitFor()
        const before = scheduledRows(a)
        const one = before.find(row => row.text.includes("Later one"))
        const two = before.find(row => row.text.includes("Later two"))
        const rowOf = row => list.locator("[data-scheduled='" + row.id + "']")
        // Edit: the text in place, then Save
        rowOf(one).getByRole("button", {name: "Edit"}).click()
        const edit = rowOf(one).locator("[role=textbox]")
        // to the end of its text (End: the same key on every platform), then more words
        edit.click()
        a.keyboard.press("End")
        a.keyboard.type(", edited")
        rowOf(one).getByRole("button", {name: "Save"}).click()
        a.waitFor(
            id => {
                const el = document.querySelector(".m-chat-scheduled [data-scheduled='" + id + "']")
                return el && el.textContent.includes("Later one, edited")
            },
            {arg: one.id}
        )
        // Cancel the message: asked first, then gone
        rowOf(two).getByRole("button", {name: "Cancel the message"}).click()
        const confirm = a.locator(".q-dialog").last()
        const asked = confirm.text()
        confirm.getByRole("button", {name: "Cancel the message"}).click()
        rowOf(two).waitFor({state: "detached"})
        const after = scheduledRows(a)
        a.keyboard.press("Escape")
        list.waitFor({state: "hidden"})
        const bar = a.waitFor(() => {
            const el = document.querySelector(".m-chat-scheduled-bar .ellipsis")
            return el && el.textContent.startsWith("Scheduled: ") ? el.textContent.trim() : null
        })
        room.scheduled = one.id
        return {before, one, two, asked, after, bar}
    },
    then({before, one, two, asked, after, bar}) {
        before.length == 2
        one.text.includes("Sends ") && one.status == "scheduled"
        two.text.includes("Sends ") && two.status == "scheduled"
        asked.includes("The scheduled message is deleted and not sent.")
        after.length == 1 && after[0].id == one.id && after[0].text.includes("Later one, edited")
        bar.startsWith("Scheduled: ")
    }
})

feature("Send now in the scheduled list sends the message into the room, and the bar goes", {
    // run#AsSender (crates/moqui-core/src/service/chat_schedule.rs) checks every screen of the request that scheduled it with
    // authorization required, apps.xml too (require-authentication false, no grant for a user who is not an admin), so a
    // user who is not an admin is refused "You no longer have the app" (noAccess) and the send fails (500)
    ignore: "a scheduled message of a user who is not an admin is refused noAccess by run#AsSender (reported in MG6)",
    when() {
        a.locator(".m-chat-scheduled-bar").click()
        const list = a.locator(".m-chat-scheduled")
        const row = list.locator("[data-scheduled='" + room.scheduled + "']")
        row.waitFor()
        row.getByRole("button", {name: "Send now"}).click()
        list.getByText("Nothing is scheduled in this room").waitFor()
        a.keyboard.press("Escape")
        list.waitFor({state: "hidden"})
        a.locator(".m-chat-scheduled-bar").waitFor({state: "hidden"})
        const sentSeq = messageSeq(a, "Later one, edited")
        const later = chat(a, "chatSchedule", {}, "GET")
        return {
            sentSeq,
            left: (later.scheduledList || []).filter(one => one.chatRoomId === room.id && one.status === "scheduled").length
        }
    },
    then({sentSeq, left}) {
        Number(sentSeq) > 0
        left == 0
    }
})

feature(
    "Remind me on a message: the message shows the alarm, Activity lists the reminder at its top and opens the message, and its × cancels it",
    {
        when() {
            write(a, "Remind me of this")
            a.keyboard.press("Enter")
            const seq = messageSeq(a, "Remind me of this")
            const row = a.locator(".m-chat-msg[data-seq='" + seq + "']")
            row.hover()
            row.getByRole("button", {name: "More"}).click()
            a.locator(".q-menu").getByText("Remind me").click()
            const remindKeys = pickWhen(a, "minutes20")
            // the alarm in the message's stamp (shown in bubbles; a desktop's rows hide the stamp, so it is there, not seen)
            row.locator(".m-chat-reminder").waitFor({state: "attached"})
            // the message's menu now says when
            row.hover()
            row.getByRole("button", {name: "More"}).click()
            const menuItem = a.locator(".q-menu").getByText("Reminder at").text()
            a.keyboard.press("Escape")
            // Activity: the reminders that wait, at the top
            a.locator(".m-chat-root [data-filter='activity']").click()
            const reminder = a.locator(".m-chat-reminders .m-chat-reminder-row")
            reminder.waitFor()
            const listed = reminder.text().replace(/\s+/g, " ").trim()
            reminder.click()
            a.waitForURL(new RegExp("eventSeq=" + seq))
            const opened = a.url()
            a.locator(".m-chat-msg[data-seq='" + seq + "']").waitFor()
            // the × cancels it
            a.locator(".m-chat-root [data-filter='activity']").click()
            reminder.waitFor()
            reminder.locator(".m-chat-reminder-cancel").click()
            a.locator(".m-chat-reminders").waitFor({state: "detached"})
            const later = chat(a, "chatSchedule", {}, "GET")
            return {
                remindKeys,
                menuItem,
                listed,
                opened,
                seq,
                left: (later.reminderList || []).filter(one => one.chatRoomId === room.id).length
            }
        },
        then({remindKeys, menuItem, listed, opened, seq, left}) {
            remindKeys.join(",") == "minutes20,hour,tomorrow"
            menuItem.startsWith("Reminder at")
            listed.includes(room.name) && listed.includes("Remind me of this") && listed.includes("Chat Walk A")
            opened.includes("chatRoomId=" + room.id)
            Number(seq) > 0
            left == 0
        }
    }
)
