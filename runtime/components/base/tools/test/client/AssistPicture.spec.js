// Pictures of the user's page taken in their own browser (webroot js/WebrootAssistPicture.js, docs/ai/Assist.md "Pictures of the
// user's page"): what is kept from AI is covered while a picture is taken and only then, the Desktop app's capture answers the
// agent with an image kept with the conversation, and a tab the user shares is shown to them before it is attached.
// Run: moqui test-client tools --serve --spec AssistPicture
let page

// each part says with data-c whether it is to be covered
const ADDED = `<p data-c="no" id="ac-plain">Seen</p>
    <div data-ai-opt-out="section" style="display:contents"><p data-c="yes">Kept</p><p data-c="yes" style="visibility:visible">Kept too</p></div>
    <label class="q-field" data-c="yes"><input type="password" value="x"></label>
    <label class="q-field" data-c="no"><input name="street" value="Main 1"></label>
    <div data-assist-self="terminal" data-c="yes">A terminal</div>
    <p data-c="yes">New token: abc123def</p>
    <label class="q-field" data-c="yes"><input name="notes" value="password: hunter2"></label>
    <iframe title="A print view" srcdoc="x" data-c="yes"></iframe>`

spec({
    setupSpec() {
        login("john.doe", "moqui")
        page = browser.newPage({ user: "john.doe", password: "moqui", viewport: { width: 1280, height: 800 }, reducedMotion: "reduce", timeout: 30 })
        page.allowProblems(/userPhoto\?userId=/)
        page.goto("/qapps/gallery/List")
        page.waitFor(() => !!(window.moqui && moqui.assist && moqui.assist.vm && moqui.assist.state.bootstrap) && document.querySelectorAll("#m-canvas .tbody .tr").length > 5)
        page.settle()
        page.evaluate((html) => {
            const box = document.createElement("div")
            box.innerHTML = html
            document.getElementById("m-canvas").prepend(box)
            const canvas = document.createElement("canvas")
            canvas.width = 40
            canvas.height = 30
            canvas.getContext("2d").fillRect(0, 0, 40, 30)
            window.drawn = canvas
            // what is wrong with the covers now: [] while each part is as it says
            window.wrong = (taking) => Array.from(document.querySelectorAll("[data-c]")).filter((el) => {
                const css = getComputedStyle(el)
                return (css.visibility === "hidden" && css.opacity === "0") !== (taking && el.dataset.c === "yes")
            }).map((el) => el.textContent || el.innerHTML)
            window.seen = (selector) => getComputedStyle(document.querySelector(selector)).visibility === "visible"
            return true
        }, ADDED)
    },
})

feature("the Desktop app's picture covers what is kept from AI, and the agent gets the name of the image", {
    expect() {
        const found = page.evaluate(() => {
            const assist = moqui.assist, sent = [], upload = assist.upload
            const before = assist.state.convo.conversationId
            assist.upload = (name, form) => { sent.push([name, form.get("file").type, form.get("conversationId")].join(" ")); return Promise.resolve({ ref: "F12", attachmentId: "12" }) }
            const none = assist.page.picture({})
            window.moquiDesktop = { capturePage: (clip) => { sent.push({ wrong: wrong(true), clip, header: seen(".q-header .q-toolbar") }); return Promise.resolve({ type: "image/png", data: drawn.toDataURL().split(",")[1] }) } }
            assist.state.convo.conversationId = "C1"
            const ref = assist.page.outline({ maxChars: 60000 }).text.split("\n").find((line) => line.includes('"street"')).replace(/^.*\[(e\d+)\].*$/, "$1")
            return none.then((none) => assist.page.act({ action: "screenshot" }).then((whole) => assist.page.act({ action: "screenshot", ref }).then((part) => {
                // an app that refuses (its window is kept out of pictures) leaves it to the server
                window.moquiDesktop = { capturePage: () => Promise.reject(new Error("protected")) }
                return assist.page.picture({}).then((refused) => new Promise((resolve) => setTimeout(() => resolve(refused), 100))).then((refused) => {
                    delete window.moquiDesktop
                    assist.state.convo.conversationId = before
                    assist.upload = upload
                    return { none, whole, part, refused, sent, left: wrong(false) }
                })
            })))
        })
        found.none == { ok: false, problem: "failed" }
        found.whole.image == "F12"
        found.whole.ok
        found.part.image == "F12"
        found.refused.problem == "failed"
        found.sent.filter((one) => typeof one === "string") == ["attachments image/png C1", "attachments image/png C1"]
        found.sent.filter((one) => one.wrong).every((one) => one.wrong.length === 0)
        // the page without the shell's header, then the one field with what is next to it
        !found.sent[0].header
        found.sent[2].clip.height < 100 && found.sent[2].clip.height < found.sent[0].clip.height
        found.left == []
    },
})

feature("a tab is shared by the user's own click, shown to them first, and attached only when they say so", {
    expect() {
        page.evaluate(() => {
            window.asked = []
            navigator.mediaDevices.getDisplayMedia = (options) => { asked.push(options); window.stream = drawn.captureStream(10); const track = stream.getTracks()[0], stop = track.stop; track.stop = () => { stop.call(track); if (window.ended) window.ended() }; const tick = setInterval(() => drawn.getContext("2d").fillRect(0, 0, 40, 30), 40); setTimeout(() => clearInterval(tick), 4000); return Promise.resolve(stream) }
            const draw = CanvasRenderingContext2D.prototype.drawImage
            CanvasRenderingContext2D.prototype.drawImage = function (...args) { window.covers = wrong(true); window.framed = seen(".q-header .q-toolbar"); return draw.apply(this, args) }
            window.added = []
            moqui.assist.addFiles = (files) => { added.push(...files) }
            moqui.assist.openDrawer(true)
            return true
        })
        page.waitFor(() => !!document.getElementById("m-assist-attach"))
        page.locator("#m-assist-attach").click()
        page.locator('[data-assist-action="share-tab"]').click()
        page.waitFor(() => { const image = document.querySelector("[data-assist-share] img"); return !!image && image.naturalWidth === 40 })
        page.evaluate(() => [asked.length, asked[0].audio, covers, framed, stream.getTracks().every((track) => track.readyState === "ended"), added.length]) == [1, false, [], true, true, 0]
        // seen again: at the next frame, as the covers fade by the page's own (reduced) transitions
        page.waitFor(() => wrong(false).length === 0)
        page.locator('[data-assist-action="share-cancel"]').click()
        page.waitFor(() => !document.querySelector("[data-assist-share]"))
        page.evaluate(() => added.length) == 0
        // a tab out of sight draws no frames: the picture is taken and the share ends all the same
        page.evaluate(() => {
            const frame = window.requestAnimationFrame
            window.requestAnimationFrame = () => 1
            window.ended = () => { window.requestAnimationFrame = frame }
            return moqui.assist.share.start().then((done) => done && window.requestAnimationFrame === frame)
        })
        page.locator('[data-assist-action="share-attach"]').click()
        page.evaluate(() => added.map((file) => file.name + " " + file.type)) == ["shared-tab.png image/png"]
        // a browser that cannot says so, and the item does nothing
        page.evaluate(() => { navigator.mediaDevices.getDisplayMedia = undefined; return moqui.assist.share.available() || moqui.assist.share.start().then((done) => done) }) === false
    },
})
