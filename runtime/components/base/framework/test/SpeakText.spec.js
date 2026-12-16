// Text to speech for server code (org.moqui.call.SpeechServices speak#Text and get#TextPrompt; plans/archive/Machine-Learning.md
// §2.6) through the facade: a fake model on the built-in engine's local endpoint bound to speak by rows, the service's
// parameters as a caller gives them (format, rate, speed), the prompt cache and the text's limit. The routing, the
// encoders, an endpoint model and the refusals are crates/moqui-llm speak_tests.rs.
// Run: ./moq test framework --spec SpeakText
const MODEL = "speak-spec-tts"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const speech = (verb, parameters) => sys(() => ec.service.sync().name("org.moqui.call.SpeechServices." + verb)
    .parameters(parameters).call()) || {}

feature("speak#Text speaks through the speak binding, and a prompt from text is spoken once", {
    requires: ["llm"],
    when() {
        const remove = () => sys(() => {
            ec.entity.find("moqui.llm.LlmFeatureBinding").condition({featureId: "speak", modelId: MODEL}).deleteAll()
            ec.entity.find("moqui.llm.LlmModel").condition("modelId", MODEL).deleteAll()
        })
        remove()
        sys(() => {
            for (const [entity, fields] of [
                ["moqui.llm.LlmModel", {modelId: MODEL, llmEndpointId: "local", providerModel: "fake:tts"}],
                ["moqui.llm.LlmFeatureBinding", {featureId: "speak", modelId: MODEL, reasoningLevel: "none"}],
            ]) {
                const row = ec.entity.makeValue(entity)
                row.setFields(fields, true, null, null)
                row.create()
            }
        })
        try {
            const provider = speech("get#SpeechProvider", {feature: "speak"})
            // 20 characters at the fake's 60 ms each, twice as fast: 0.6 s, in whole 80 ms frames (0.64 s)
            const wav = speech("speak#Text", {text: "Thank you, goodbye!!", format: "wav", rate: 16000, speed: 2,
                purpose: "speak:spec"})
            const ogg = speech("speak#Text", {text: "Thank you, goodbye!!"})
            const long = speech("speak#Text", {text: "a".repeat(4001)})
            const text = "Speak spec prompt " + Date.now()
            const first = speech("get#TextPrompt", {text})
            const again = speech("get#TextPrompt", {text})
            // the prompt file this made
            if (first.promptLocation) sys(() => ec.resource.getLocationReference(first.promptLocation).delete())
            return {provider, wav, ogg, long, first, again}
        } finally {
            remove()
        }
    },
    then({provider, wav, ogg, long, first, again}) {
        provider.available == true
        provider.providerLabel == "local (fake:tts)"
        wav.mediaType == "audio/wav"
        wav.durationMs == 640
        // a 44-byte header and 16-bit samples at 16 kHz
        wav.audio.length == 44 + 10240 * 2
        ogg.mediaType == "audio/ogg"
        ogg.rate == 48000
        ogg.durationMs == 1200
        long.reasonCode == "invalid"
        long.errorText.includes("4000")
        first.made == true
        first.promptLocation.startsWith("runtime://tmp/speech-prompts/")
        again.made == false
        again.promptLocation == first.promptLocation
    }
})
