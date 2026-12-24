// System › LLM and Agents › Models › Images (screen/System/Llm/Models/Images.qvue) against a served fake model: the page
// reads the streamed steps and image, shows the seed, and saves the image to the user's Files; an unbound feature says
// why there is none. The service's own rules are framework MakeImage. Run: moqui test-client tools --serve --spec ImagesPage
const MODELS = "/apps/system/Llm/Models/ModelList/"
const MODEL = "images-page-fake"
let page

const post = (name, form) => http.post(MODELS + name, { form, csrf: true })

spec({
    setupSpec() {
        login("john.doe", "moqui")
        page = browser.newPage({ user: "john.doe", password: "moqui", viewport: { width: 1280, height: 800 }, reducedMotion: "reduce", timeout: 30 })
        page.allowProblems(/userPhoto\?userId=/)
    },
    cleanupSpec() { post("deleteBinding", { featureId: "image" }) },
})

feature("the page says why no image can be made", {
    expect() {
        page.goto("/qapps/system/Llm/Models/Images")
        page.locator("#ImagesNotReady").waitFor()
        page.locator("#ImagesNotReady").text().includes("image")
        page.locator("#ImagesMake").isEnabled() == false
    }
})

feature("an image is made from a prompt, shown with its seed, and saved to Files", {
    when() {
        post("createModel", { modelId: MODEL, llmEndpointId: "local", providerModel: "fake:image" })
        post("storeBinding", { featureId: "image", modelId: MODEL, reasoningLevel: "none" })
        page.goto("/qapps/system/Llm/Models/Images")
        page.waitFor(() => !document.querySelector("#ImagesNotReady") && document.querySelector(".m-images textarea"))
        page.fill(".m-images textarea", "A red fox / in snow")
        page.fill(".m-images input[name=seed]", "7")
        page.click("#ImagesMake")
        page.locator("#ImagesMade").waitFor()
        const made = page.evaluate(() => { const image = document.querySelector("#ImagesMade"); return image.decode().then(() => ({ width: image.naturalWidth, alt: image.alt, text: image.parentElement.innerText })) })
        page.click("#ImagesSave")
        page.waitFor(() => /Saved/.test(document.querySelector("#ImagesSave").innerText))
        return { made, error: page.evaluate(() => document.querySelector("#ImagesError")?.innerText || null) }
    },
    then({ made, error }) {
        made.width == 1024
        made.alt == "A red fox / in snow"
        made.text.includes("fake:image")
        /seed\s+7/.test(made.text)
        error == null
    }
})

feature("the image made is changed, in its own shape", {
    when() {
        page.click("#ImagesChange")
        page.waitFor(() => /image-7\.png/.test(document.querySelector("#ImagesSources")?.closest(".q-field")?.innerText || document.querySelector(".m-images").innerText))
        page.fill(".m-images textarea", "At night")
        page.click("#ImagesMake")
        page.waitFor(() => document.querySelector("#ImagesMade")?.alt === "At night")
        return page.evaluate(() => { const image = document.querySelector("#ImagesMade"); return image.decode().then(() => {
            const canvas = Object.assign(document.createElement("canvas"), { width: 2, height: 1 })
            const context = canvas.getContext("2d")
            context.drawImage(image, 0, 0, 2, 1)
            const pixels = Array.from(context.getImageData(0, 0, 2, 1).data)
            return { same: pixels.slice(0, 3).join() === pixels.slice(4, 7).join(), button: document.querySelector("#ImagesMake").innerText,
                error: document.querySelector("#ImagesError")?.innerText || null }
        }) })
    },
    then({ same, button, error }) {
        // the fake's change is the middle of the image given, all over
        same == true
        /Change image/.test(button)
        error == null
    }
})
