// Phone audio uploads without a media helper (plans/archive/Media.md §2.5 "Phone audio"; Voicemail.js storeGreeting and anyAudio,
// Ivr.js storePromptFile, which a queue's hold music and position prompt go through too, and convert#GreetingAudio):
// the rule stays WAV or Ogg Opus and get#AudioUploadRule says so for the screens' help; an MP3 greeting or prompt and a
// mu-law WAV are refused, a WAV one kept as Ogg Opus (converted in the upload's transaction, which holds the file);
// convert#GreetingAudio answers notAvailable for audio it does not read itself. With a helper
// any audio file is converted through it (voice-ogg, its loudness made even): crates/moqui-host/src/sip/audio_tests.rs.
// Run: ./moq test framework --spec PhoneAudioUploads
const A = "PHONE_AUDIO_SPEC_A"
const NO_HELPER = "/nonexistent/phone-audio-spec/moqui-gpl-helper"
const IVR = "component://framework/service/org/moqui/call/Ivr.js"
const MP3 = "ID3\u0004\u0000\u0000\u0000\u0000\u0000\u0000ÿû\u0090D not really an mp3"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// a call as user A with no media helper: its answer, and its errors as text
function noHelper(run) {
    let out = {}
    let thrown = ""
    try {
        out = withConf("media@helper-command", NO_HELPER, () => sys(run)) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const voicemail = (verb, parameters) =>
    noHelper(() =>
        ec.service
            .sync()
            .name("org.moqui.call.VoicemailServices." + verb)
            .parameters(parameters || {})
            .call()
    )
// a mu-law WAV (format 7, 8-bit, silence), which the server does not read itself; every byte under 128, so it is stored
// as text unchanged
function muLawWav() {
    const u16 = value => String.fromCharCode(value & 255, (value >> 8) & 255)
    const u32 = value => u16(value & 0xffff) + u16((value >>> 16) & 0xffff)
    const data = "\u0000".repeat(64)
    const format = u16(7) + u16(1) + u32(8000) + u32(8000) + u16(1) + u16(8)
    return "RIFF" + u32(36 + data.length) + "WAVEfmt " + u32(16) + format + "data" + u32(data.length) + data
}
// a WAV of a fifth of a second of a tone at 8 kHz, 16-bit mono, each character a byte
function wav() {
    const u16 = value => String.fromCharCode(value & 255, (value >> 8) & 255)
    const u32 = value => u16(value & 0xffff) + u16((value >>> 16) & 0xffff)
    let data = ""
    for (let i = 0; i < 1600; i++) data += u16(Math.round(Math.sin(i * 0.3456) * 12000) & 0xffff)
    const format = u16(1) + u16(1) + u32(8000) + u32(16000) + u16(2) + u16(16)
    return "RIFF" + u32(36 + data.length) + "WAVEfmt " + u32(16) + format + "data" + u32(data.length) + data
}

spec({
    stepwise: true,
    setupSpec() {
        sys(() => {
            if (ec.entity.find("moqui.security.UserAccount").condition("userId", A).count() > 0) return
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields(
                {userId: A, username: "phone.audio.spec.a", userFullName: "Phone audio A", disabled: "N"},
                true,
                null,
                null
            )
            account.create()
        })
        ec.user.internalLoginUser("phone.audio.spec.a")
    },
    cleanupSpec() {
        voicemail("delete#VoicemailGreeting")
        sys(() => {
            const prompts = ec.resource.getLocationReference("dbresource://moqui/call/prompt/spec-phone-audio")
            if (prompts.exists) prompts.delete()
            for (const name of ["upload.mp3", "upload.wav"]) {
                const source = ec.resource.getLocationReference(
                    "dbresource://moqui/call/voicemail/greeting/spec-phone-audio/" + name
                )
                if (source.exists) source.delete()
            }
            ec.entity.find("moqui.call.VoicemailBox").condition("userId", A).deleteAll()
        })
    }
})

feature(
    "with no media helper an upload is WAV or Ogg Opus: an MP3 greeting or prompt and a mu-law WAV are refused, a WAV one kept as Ogg Opus",
    {
        when() {
            return {
                rule: voicemail("get#AudioUploadRule"),
                settings: voicemail("get#VoicemailSettings"),
                mp3: voicemail("store#VoicemailGreeting", {file: uploadedFile("greeting.mp3", MP3, "audio/mpeg", true)}),
                prompt: noHelper(() =>
                    ec.resource.script(IVR).execute("storePromptFile", {
                        file: uploadedFile("prompt.mp3", MP3, "audio/mpeg", true),
                        folder: "spec-phone-audio"
                    })
                ),
                // converted in the upload's transaction, which holds the file: a mu-law WAV is refused for what it is
                muLaw: voicemail("store#VoicemailGreeting", {file: uploadedFile("greeting.wav", muLawWav(), "audio/wav", true)}),
                taken: voicemail("store#VoicemailGreeting", {file: uploadedFile("greeting.wav", wav(), "audio/wav", true)}),
                greeting: voicemail("get#VoicemailGreeting")
            }
        },
        then({rule, settings, mp3, prompt, muLaw, taken, greeting}) {
            rule.anyAudio == false
            settings.anyAudio == false
            mp3.reasonCode == "badAudio"
            mp3.errors.includes("WAV or Ogg Opus")
            prompt.reasonCode == "badAudio"
            prompt.errors.includes("WAV or Ogg Opus")
            muLaw.reasonCode == "badAudio"
            muLaw.errors.includes("16-bit PCM")
            taken.errors == ""
            taken.box.hasGreeting == true
            // a build with phone calls keeps it as Ogg Opus, which the engine plays
            taken.converted == ec.factory.hasFeature("sip")
            !taken.converted || (greeting.contentType == "audio/ogg" && greeting.location.endsWith(".ogg"))
        }
    }
)

feature(
    "with no media helper convert#GreetingAudio answers notAvailable for other audio, and badAudio for a WAV it does not read",
    {
        when() {
            const root = "dbresource://moqui/call/voicemail/greeting/spec-phone-audio"
            sys(() => ec.resource.getLocationReference(root + "/upload.mp3").putText(MP3))
            sys(() => ec.resource.getLocationReference(root + "/upload.wav").putText(muLawWav()))
            return {
                mp3: voicemail("convert#GreetingAudio", {
                    sourceLocation: root + "/upload.mp3",
                    targetLocation: root + "/greeting.ogg"
                }),
                // a mu-law WAV goes to the helper as any other audio; with none it is refused for what it is
                muLaw: voicemail("convert#GreetingAudio", {
                    sourceLocation: root + "/upload.wav",
                    targetLocation: root + "/greeting.ogg"
                })
            }
        },
        then({mp3, muLaw}) {
            mp3.errors == ""
            mp3.reasonCode == "notAvailable"
            // a fixed text: nothing of the server's paths or the helper's words
            !mp3.errorText.includes("/")
            muLaw.errors == ""
            muLaw.reasonCode == "badAudio"
            muLaw.errorText.includes("16-bit PCM")
        }
    }
)
