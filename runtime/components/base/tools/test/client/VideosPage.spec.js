// System › LLM and Agents › Models › Videos (screen/System/Llm/Models/Videos.qvue): the page says why no video can be made, offers
// the sizes and lengths of the bound model, and has no videos yet. The jobs are framework MakeVideo; a video made, played,
// canceled and saved, which needs the real media helper, is test/acceptance/client VideoWalk.
// Run: moqui test-client tools --serve --spec VideosPage
const MODELS = "/apps/system/Llm/Models/ModelList/"
const MODEL = "videos-page-fake"
let page

const post = (name, form) => http.post(MODELS + name, { form, csrf: true })

spec({
    setupSpec() {
        login("john.doe", "moqui")
        page = browser.newPage({ user: "john.doe", password: "moqui", viewport: { width: 1280, height: 800 }, reducedMotion: "reduce", timeout: 30 })
        page.allowProblems(/userPhoto\?userId=/)
    },
    cleanupSpec() { post("deleteBinding", { featureId: "video" }) },
})

feature("the page says why no video can be made", {
    expect() {
        page.goto("/qapps/system/Llm/Models/Videos")
        page.locator("#VideosNotReady").waitFor()
        page.locator("#VideosNotReady").text().includes("video")
        page.locator("#VideosMake").isEnabled() == false
        page.locator("#VideosNone").waitFor()
    }
})

feature("it offers what the bound model makes, and names a media helper that is missing", {
    when() {
        post("createModel", { modelId: MODEL, llmEndpointId: "local", providerModel: "fake:video" })
        post("storeBinding", { featureId: "video", modelId: MODEL, reasoningLevel: "none" })
        page.goto("/qapps/system/Llm/Models/Videos")
        page.waitFor(() => /832/.test(document.querySelector(".m-videos")?.innerText || ""))
        return page.evaluate(() => ({ text: document.querySelector(".m-videos").innerText, why: document.querySelector("#VideosNotReady")?.innerText || null }))
    },
    then({ text, why }) {
        /832 × 480/.test(text)
        /local \(fake:video\)/.test(text)
        why == null || /Media processing|media helper is older/.test(why)
    }
})
