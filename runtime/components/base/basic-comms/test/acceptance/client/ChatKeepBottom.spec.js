// The end of a long room in a browser, at a phone's size (pull requests 271 and 276): chat.walk.a reads a room of 600 messages,
// all of them loaded, at its end. The newest message stays in view when the list gets shorter (the window as the on-screen
// keyboard leaves it, the composer grown by lines) and when the message itself grows (a run of edits, as a bot streams its
// answer, and a reaction). Scrolled up to read, the list stays where it is through both. Opened at an older message and
// read down to the end, each page that loads leaves the reader where they were. The user is ChatWalkFixtures'. An
// acceptance test (600 messages, a walk against the suite's server): ./moq accept basic-comms --spec ChatKeepBottom
const PASSWORD = "Harbor-quartz-42!"
const COUNT = 600
const PHONE = {width: 412, height: 915}
const KEYBOARD = {width: 412, height: 560}
let a = null
const room = {}

// a Chat transition from a page of the user
function chat(page, name, params) {
    return page.evaluate(
        ([name, params]) =>
            window.moqui.request("/apps/BasicComms/Chat/" + name, {method: "POST", params}).then(result => result.json || {}),
        [name, params || {}]
    )
}
// the list as the reader has it: how far its end is below what shows, where it is, its height, how many messages
const LIST = `(() => {
    const rows = document.querySelectorAll(".m-chat-msg[data-seq]")
    const el = rows.length ? rows[0].closest(".scroll") : null
    return el ? {
        below: Math.round(el.scrollHeight - el.scrollTop - el.clientHeight), top: Math.round(el.scrollTop),
        height: el.clientHeight, count: rows.length, last: Number(rows[rows.length - 1].getAttribute("data-seq")),
        text: rows[rows.length - 1].textContent } : null })()`
const list = page => page.evaluate(LIST)
// the list once check (an expression of it) is true and a few frames passed; a check that stays false answers what it is
function settled(page, check) {
    try {
        page.waitFor(`(() => { const l = ${LIST}; return !!(l && (${check})) })()`, {timeout: 8})
    } catch (err) {
        return Object.assign(list(page), {failed: check})
    }
    page.evaluate(() => new Promise(done => setTimeout(done, 250)).then(() => true))
    return list(page)
}
// the reader's scroll: a wheel event first, as a person's scroll ends the hold on the message a room opened at
function scrollTo(page, where) {
    page.evaluate(where => {
        const el = document.querySelector(".m-chat-msg[data-seq]").closest(".scroll")
        el.dispatchEvent(new WheelEvent("wheel", {bubbles: true}))
        el.scrollTop = where === "end" ? el.scrollHeight : where === "top" ? 0 : el.scrollTop + where
        return true
    }, where)
}
function openRoom(page, more) {
    page.goto("/qapps/BasicComms/Chat?chatRoomId=" + room.id + (more || ""))
    page.locator(".m-chat-composer").waitFor({timeout: 20})
    page.locator(".m-chat-msg[data-seq]").first().waitFor({timeout: 20})
}
// the message grown a line at a time, as a streamed answer is
function stream(page, from, to) {
    let body = ""
    for (let line = 1; line <= to; line++) {
        body += "Line " + line + " of the streamed answer\n\n"
        if (line >= from) chat(page, "edit", {chatRoomId: room.id, eventSeq: room.last, body})
    }
}

spec({
    stepwise: true,
    timeout: 240,
    setupSpec() {
        a = browser.newPage({user: "chat.walk.a", password: PASSWORD, viewport: PHONE, timeout: 60})
        a.allowProblems(/userPhoto\?userId=/)
        a.goto("/qapps/BasicComms/Home")
        room.id = chat(a, "createRoom", {roomTypeEnumId: "private", roomName: "Walk long " + Date.now(), encrypted: "false"}).chatRoomId
        // ten at a time: their order does not matter
        a.evaluate(
            ([chatRoomId, count]) => {
                let next = 0
                const one = () =>
                    next >= count
                        ? true
                        : window.moqui
                              .request("/apps/BasicComms/Chat/send", {
                                  method: "POST",
                                  params: {chatRoomId, body: "Message " + ++next + " of the long room"}
                              })
                              .then(one)
                return Promise.all(Array.from({length: 10}, one)).then(() => true)
            },
            [room.id, COUNT - 1]
        )
        room.last = Number(chat(a, "send", {chatRoomId: room.id, body: "The last one"}).eventSeq)
    }
})

feature("At the end of a long room the newest message stays in view: the keyboard, a taller composer, a streamed answer, a reaction", {
    when() {
        openRoom(a)
        // every older page, as a person reads up, then back to the end
        for (let page = 0; page < 20; page++) {
            const before = list(a).count
            if (before >= COUNT) break
            scrollTo(a, "top")
            settled(a, "l.count > " + before)
        }
        scrollTo(a, "end")
        const open = settled(a, "l.below <= 2")
        a.setViewport(KEYBOARD.width, KEYBOARD.height)
        const keyboard = settled(a, "l.height < " + (open.height - 200) + " && l.below <= 2")
        a.locator(".m-chat-composer [role=textbox]").first().click()
        for (let line = 0; line < 4; line++) {
            a.keyboard.type("line")
            a.keyboard.press("Shift+Enter")
        }
        const composer = settled(a, "l.height < " + (keyboard.height - 20) + " && l.below <= 2")
        stream(a, 1, 12)
        const streamed = settled(a, "l.text.includes('Line 12 of') && l.below <= 2")
        chat(a, "react", {chatRoomId: room.id, eventSeq: room.last, key: "👍"})
        const reacted = settled(a, "l.text.includes('👍') && l.below <= 2")
        return {open, keyboard, composer, streamed, reacted}
    },
    then({open, keyboard, composer, streamed, reacted}) {
        open.count >= COUNT
        open.last == room.last
        keyboard.failed == null
        composer.failed == null
        streamed.failed == null
        reacted.failed == null
    }
})

feature("Scrolled up to read, the list stays where it is when the keyboard closes and opens and the newest message grows", {
    when() {
        scrollTo(a, -900)
        const up = settled(a, "l.below > 600")
        a.setViewport(PHONE.width, PHONE.height)
        settled(a, "l.height > " + (up.height + 200))
        a.setViewport(KEYBOARD.width, KEYBOARD.height)
        const back = settled(a, "l.height === " + up.height)
        stream(a, 13, 16)
        const grown = settled(a, "l.text.includes('Line 16 of')")
        return {up, back, grown, jump: a.getByRole("button", {name: "Jump to the latest"}).count()}
    },
    then({up, back, grown, jump}) {
        back.top == up.top
        grown.failed == null
        grown.top == up.top
        grown.below > up.below
        jump == 1
    }
})

feature("Opened at an older message and read down, each page that loads leaves the reader where they were, the last one too", {
    when() {
        openRoom(a, "&eventSeq=" + (room.last - 90))
        settled(a, "l.count > 10")
        const pages = []
        for (let page = 0; page < 8; page++) {
            const before = list(a)
            if (before.last >= room.last) break
            scrollTo(a, "end")
            const after = settled(a, "l.count > " + before.count)
            pages.push({below: after.below, last: after.last, failed: after.failed || null})
        }
        return {pages}
    },
    then({pages}) {
        pages.length > 0
        pages.every(page => page.failed == null)
        pages.every(page => page.below > 300)
        pages[pages.length - 1].last == room.last
    }
})
