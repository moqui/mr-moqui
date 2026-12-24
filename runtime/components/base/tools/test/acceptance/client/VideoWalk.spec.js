// A video asked for on System › LLM and Agents › Models › Videos, made by the fake engine and the real media helper, played in
// Chromium from the user's Files, and one canceled (docs/ai/Built-In-Models.md, "Making videos"). The fake's frames are of one
// color each, whose red grows by 8 a frame, so a frame of the file tells which it is.
// Needs the media helper (moqui-gpl-helper with media; point moqui_conf__media__helper_command at it) and Chromium.
// Run: ./moq accept tools --spec VideoWalk
const MODELS = "/apps/system/Llm/Models/ModelList/"
const MODEL = "video-walk-fake"
const SLOW = "video-walk-slow"
let page

const post = (name, form) => http.post(MODELS + name, { form, csrf: true })
const bind = (modelId) => post("storeBinding", { featureId: "video", modelId, reasoningLevel: "none" })
const open = () => {
    page.goto("/qapps/system/Llm/Models/Videos")
    page.waitFor(() => document.querySelector(".m-videos textarea") && !document.querySelector("#VideosNotReady")
        && /832/.test(document.querySelector(".m-videos").innerText))
}

spec({
    setupSpec() {
        login("john.doe", "moqui")
        post("createModel", { modelId: MODEL, llmEndpointId: "local", providerModel: "fake:video" })
        post("createModel", { modelId: SLOW, llmEndpointId: "local", providerModel: "fake:video", apiConfigJson: '{"step_ms": 1500}' })
        page = browser.newPage({ user: "john.doe", password: "moqui", viewport: { width: 1280, height: 900 }, reducedMotion: "reduce", timeout: 60 })
        page.allowProblems(/userPhoto\?userId=/)
    },
    cleanupSpec() { post("deleteBinding", { featureId: "video" }) },
})

feature("a video is made, saved to Files and played", {
    when() {
        bind(MODEL)
        open()
        page.fill(".m-videos textarea", "A red fox / in snow")
        page.fill(".m-videos input[name=seed]", "9")
        page.click("#VideosMake")
        page.waitFor(() => document.querySelector(".m-video[data-state=done] video, .m-video[data-state=failed]"))
        return page.evaluate(async () => {
            const card = document.querySelector(".m-video")
            const video = card.querySelector("video")
            if (!video) return { text: card.innerText }
            await new Promise((ok, fail) => {
                if (video.readyState >= 2) return ok()
                video.onloadeddata = ok
                video.onerror = () => fail(new Error("the video does not load"))
                video.preload = "auto"
                video.load()
            })
            const canvas = Object.assign(document.createElement("canvas"), { width: 1, height: 1 })
            const red = async (at) => {
                await new Promise((ok) => { video.onseeked = ok; video.currentTime = at })
                const context = canvas.getContext("2d")
                context.drawImage(video, 0, 0, 1, 1)
                return Array.from(context.getImageData(0, 0, 1, 1).data).slice(0, 3)
            }
            const bytes = new Uint8Array(await (await fetch(video.src, { credentials: "same-origin" })).arrayBuffer())
            return { text: card.innerText, width: video.videoWidth, height: video.videoHeight, duration: video.duration,
                early: await red(0.02), late: await red(20 / 24 + 0.02), says: new TextDecoder("latin1").decode(bytes) }
        })
    },
    then({ text, width, height, duration, early, late, says }) {
        /Videos\/A red fox in snow\.webm/.test(text)
        /seed\s+9/.test(text)
        width == 832
        height == 480
        Math.abs(duration - 121 / 24) < 0.1
        // frame 0 and frame 20, of red 0 and 160
        early[0] < 25
        Math.abs(late[0] - 160) < 25
        Math.abs(late[1] - 128) < 25
        says.includes("trainedAlgorithmicMedia")
        says.includes("fake:video")
        !says.includes("snow")
    }
})

feature("one being made is canceled, and both leave the list", {
    when() {
        bind(SLOW)
        open()
        page.fill(".m-videos textarea", "A slow snail")
        page.click("#VideosMake")
        page.locator(".m-video[data-state=making]").waitFor()
        page.click(".m-video[data-state=making] .m-video-cancel")
        page.locator(".m-video[data-state=canceled]").waitFor()
        page.click(".m-video[data-state=canceled] .m-video-remove")
        page.waitFor(() => !document.querySelector(".m-video[data-state=canceled]"))
        page.click(".m-video[data-state=done] .m-video-remove")
        page.locator("#VideosNone").waitFor()
        return { left: page.evaluate(() => document.querySelectorAll(".m-video").length) }
    },
    then({ left }) {
        left == 0
    }
})
