// Images for server code (org.moqui.agent.ImageServices, ec.llm.generateImage; docs/ai/Built-In-Models.md "Making images")
// through the facade: a fake model on the built-in engine's local endpoint bound to image by rows, the service's
// outputs, the permission, and a script's onStep. The endpoint models, the quota and the refusals by code are
// crates/moqui-llm imagine_tests.rs, and the page is tools ImagesPage. Run: ./moq test framework --spec MakeImage
const MODEL = "image-spec-model"
const EDITOR = "image-spec-editor"
const USER_ID = "SPEC_IMAGE_NOBODY", USERNAME = "spec.image.nobody"

const sys = (run) => {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const images = (verb, parameters) => sys(() => ec.service.sync().name("org.moqui.agent.ImageServices." + verb)
    .parameters(parameters || {}).call()) || {}
const removeAll = () => sys(() => {
    for (const [featureId, modelId] of [["image", MODEL], ["image-edit", EDITOR]]) {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition({featureId, modelId}).deleteAll()
        ec.entity.find("moqui.llm.LlmModel").condition("modelId", modelId).deleteAll()
    }
    ec.entity.find("moqui.llm.LlmCall").condition("clientId", "image:spec").deleteAll()
    ec.entity.find("moqui.security.UserAccount").condition("userId", USER_ID).deleteAll()
})

spec({
    requires: ["llm"],
    setupSpec() {
        login("john.doe")
        removeAll()
        sys(() => {
            for (const [entity, fields] of [
                ["moqui.llm.LlmModel", {modelId: MODEL, llmEndpointId: "local", providerModel: "fake:image"}],
                ["moqui.llm.LlmFeatureBinding", {featureId: "image", modelId: MODEL, reasoningLevel: "none"}],
                ["moqui.security.UserAccount", {userId: USER_ID, username: USERNAME, userFullName: "Spec Image Nobody"}],
            ]) {
                const row = ec.entity.makeValue(entity)
                row.setFields(fields, true, null, null)
                row.create()
            }
        })
    },
    cleanupSpec() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        removeAll()
    },
})

feature("generate#Image makes a marked PNG of the size and seed asked, and refuses a user without the permission", {
    when() {
        const provider = images("get#ImageProvider")
        const made = images("generate#Image", {prompt: "A fox", width: 512, height: 256, seed: 7, purpose: "image:spec"})
        const small = images("generate#Image", {prompt: "A fox", width: 100, height: 256})
        ec.user.internalLoginUser(USERNAME)
        let refused
        try {
            refused = images("generate#Image", {prompt: "A fox"})
        } finally {
            logout()
            assert.ok(ec.user.internalLoginUser("john.doe"))
        }
        const text = String.fromCharCode(...Array.from(made.image || []).slice(0, 1200))
        const calls = sys(() => ec.entity.find("moqui.llm.LlmCall").condition("clientId", "image:spec").list())
        return {provider, made, small, refused, text, calls}
    },
    then({provider, made, small, refused, text, calls}) {
        provider.available == true
        provider.providerLabel == "local (fake:image)"
        made.mediaType == "image/png"
        text.slice(1, 4) == "PNG"
        text.includes("trainedAlgorithmicMedia")
        !text.includes("A fox")
        made.width == 512
        made.height == 256
        made.seed == 7
        calls.length == 1
        calls[0].outputTokens == 512
        small.reasonCode == "invalid"
        refused.reasonCode == "refused"
        !refused.image
    }
})

feature("images to change are taken as files' bytes, and one that is no image is refused", {
    when() {
        const first = images("generate#Image", {prompt: "A fox", width: 256, height: 256, purpose: "image:spec"})
        const parameters = {prompt: "In snow", width: 256, height: 256, purpose: "image:spec"}
        const changed = images("generate#Image", Object.assign({imageList: [first.image]}, parameters))
        const other = ec.llm.generateImage(Object.assign({images: [first.image, first.image]}, parameters))
        const broken = images("generate#Image", Object.assign({imageList: [new Uint8Array([1, 2, 3])]}, parameters))
        const many = images("generate#Image", Object.assign({imageList: Array(5).fill(first.image)}, parameters))
        const text = images("generate#Image", Object.assign({imageList: ["a.png"]}, parameters))
        return {provider: images("get#ImageProvider"), first, changed, other, broken, many, text}
    },
    then({provider, first, changed, other, broken, many, text}) {
        provider.maxImages == 4
        changed.width == 256
        changed.image.length != first.image.length
        other.image.length > 100
        broken.reasonCode == "invalid"
        many.reasonCode == "invalid"
        text.reasonCode == "invalid"
    }
})

feature("ec.llm.generateImage tells its steps, and onStep returning false stops it", {
    when() {
        const steps = []
        const made = ec.llm.generateImage({prompt: "A fox", purpose: "image:spec"}, (step, count) => { steps.push([step, count]) })
        const stopped = ec.llm.generateImage({prompt: "A fox", purpose: "image:spec"}, () => false)
        return {steps, made, stopped}
    },
    then({steps, made, stopped}) {
        steps.length > 0
        steps.every(([step, count]) => step <= count)
        made.image.length > 100
        made.local == true
        stopped == null
    }
})

feature("images to change go to the model bound to image-edit, and new ones still to image's", {
    when() {
        sys(() => {
            for (const [entity, fields] of [
                ["moqui.llm.LlmModel", {modelId: EDITOR, llmEndpointId: "local", providerModel: "fake:image"}],
                ["moqui.llm.LlmFeatureBinding", {featureId: "image-edit", modelId: EDITOR, reasoningLevel: "none"}],
            ]) {
                const row = ec.entity.makeValue(entity)
                row.setFields(fields, true, null, null)
                row.create()
            }
            ec.entity.find("moqui.llm.LlmCall").condition("clientId", "image:spec").deleteAll()
        })
        const parameters = {prompt: "A fox", width: 256, height: 256, purpose: "image:spec"}
        const first = images("generate#Image", parameters)
        images("generate#Image", Object.assign({imageList: [first.image]}, parameters))
        const models = sys(() => Array.from(ec.entity.find("moqui.llm.LlmCall").condition("clientId", "image:spec").list(), call => call.modelId))
        return {provider: images("get#ImageProvider"), models}
    },
    then({provider, models}) {
        models.length == 2
        models.includes(MODEL)
        models.includes(EDITOR)
        provider.maxImages == 4
        !!provider.editProviderLabel
    }
})
