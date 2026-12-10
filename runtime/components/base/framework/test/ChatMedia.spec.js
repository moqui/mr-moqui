// The media of chat files without a media helper (org.moqui.chat.ChatServices make#AttachmentMedia, plans/archive/Media.md §2.5
// "Chat"): a WAV voice note keeps its file and gets its length and waveform from the server itself; a video and an AMR
// file get no poster or variant and stay as they came, while get#Attachment names the variant a player may ask for;
// nothing in an encrypted room; the poster and variant go with their file. With a helper (posters, variants, Safari's
// voice notes) the steps are tested in Rust on a fake (crates/moqui-host/src/chat_media/tests.rs).
// Run: ./moq test framework --spec ChatMedia
const A = "CHAT_MEDIA_SPEC_A"
const MAKE = "org.moqui.chat.ChatServices.make#AttachmentMedia"
const ATTACHMENT = "moqui.chat.ChatAttachment"
const NO_HELPER = "/nonexistent/chat-media-spec/moqui-gpl-helper"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function call(name, parameters) {
    const out =
        withConf("media@helper-command", NO_HELPER, () =>
            sys(() => ec.service.sync().name(name).parameters(parameters).call())
        ) || {}
    const errors = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
// a WAV of a second of a tone at 8 kHz, 16-bit mono, each character a byte
function wav() {
    const u16 = value => String.fromCharCode(value & 255, (value >> 8) & 255)
    const u32 = value => u16(value & 0xffff) + u16((value >>> 16) & 0xffff)
    let data = ""
    for (let i = 0; i < 8000; i++) data += u16(Math.round(Math.sin(i * 0.3456) * 12000) & 0xffff)
    const format = u16(1) + u16(1) + u32(8000) + u32(16000) + u16(2) + u16(16)
    return "RIFF" + u32(36 + data.length) + "WAVEfmt " + u32(16) + format + "data" + u32(data.length) + data
}
// a sent file of a room
function attachment(room, fileName, contentType, text) {
    return sys(() => {
        const value = ec.entity.makeValue(ATTACHMENT)
        value.setSequencedIdPrimary()
        const location = `dbresource://chat/${room}/${value.chatAttachmentId}/${fileName}`
        ec.resource.getLocationReference(location).putText(text)
        value
            .setAll({
                chatRoomId: room,
                eventSeq: 1,
                attachmentSeq: 1,
                location,
                fileName,
                contentType,
                fileSize: text.length,
                uploadedByUserId: A,
                uploadedDate: ec.user.nowTimestamp
            })
            .create()
        return value.chatAttachmentId
    })
}
const row = id => sys(() => ec.entity.find(ATTACHMENT).condition("chatAttachmentId", id).one())
const exists = location => sys(() => ec.resource.getLocationReference(location).exists)

let room = null
let sealed = null

spec({
    stepwise: true,
    setupSpec() {
        sys(() => {
            if (ec.entity.find("moqui.security.UserAccount").condition("userId", A).count() > 0) return
            const account = ec.entity.makeValue("moqui.security.UserAccount")
            account.setFields(
                {userId: A, username: "chat.media.spec.a", userFullName: "Media A", disabled: "N"},
                true,
                null,
                null
            )
            account.create()
        })
        ec.user.internalLoginUser("chat.media.spec.a")
        const make = name =>
            sys(() =>
                ec.service
                    .sync()
                    .name("org.moqui.chat.ChatServices.create#Room")
                    .parameters({roomTypeEnumId: "CrtPrivate", roomName: name})
                    .call()
            ).chatRoomId
        room = make("Media spec")
        sealed = make("Media spec sealed")
        sys(() => {
            const value = ec.entity.find("moqui.chat.ChatRoom").condition("chatRoomId", sealed).one()
            value.encrypted = "Y"
            value.update()
        })
        ec.message.clearErrors()
    },
    cleanupSpec() {
        sys(() => {
            for (const id of [room, sealed]) {
                for (const file of Array.from(ec.entity.find(ATTACHMENT).condition("chatRoomId", id).list())) {
                    for (const location of [file.location, file.posterLocation, file.variantLocation]) {
                        const ref = location ? ec.resource.getLocationReference(location) : null
                        if (ref && ref.exists) ref.delete()
                    }
                }
                ec.entity.find(ATTACHMENT).condition("chatRoomId", id).deleteAll()
            }
        })
    }
})

feature("a WAV voice note keeps its file with no helper, and gets its length and waveform from the server itself", {
    when() {
        const file = uploadedFile("Voice note 1.wav", wav(), "audio/wav", true)
        const up = call("org.moqui.chat.ChatServices.upload#Attachment", {chatRoomId: room, file, voiceNote: true})
        const stored = row(up.chatAttachmentId) || {}
        const again = call(MAKE, {chatAttachmentId: up.chatAttachmentId})
        return {up, stored, again}
    },
    then({up, stored, again}) {
        up.errors == ""
        up.contentType == "audio/wav"
        up.fileName == "Voice note 1.wav"
        Math.abs(Number(up.durationMs) - 1000) <= 20
        String(up.peaks).length == 88
        Number(stored.durationMs) == Number(up.durationMs)
        stored.peaks == up.peaks
        stored.posterLocation == null
        // made once: asked again it answers what it has
        again.peaks == up.peaks
    }
})

feature(
    "a video and an AMR file get no poster or variant with no helper and stay as they came; get#Attachment names the preset",
    {
        when() {
            const video = attachment(room, "clip.mp4", "video/mp4", "not really a video")
            const amr = attachment(room, "voice.amr", "audio/amr", "#!AMR\n not really")
            const madeVideo = call(MAKE, {chatAttachmentId: video})
            const madeAmr = call(MAKE, {chatAttachmentId: amr})
            const getVideo = call("org.moqui.chat.ChatServices.get#Attachment", {chatAttachmentId: video})
            const getAmr = call("org.moqui.chat.ChatServices.get#Attachment", {chatAttachmentId: amr})
            return {madeVideo, madeAmr, getVideo, getAmr, videoRow: row(video), amrRow: row(amr)}
        },
        then({madeVideo, madeAmr, getVideo, getAmr, videoRow, amrRow}) {
            madeVideo.errors == ""
            madeVideo.poster == false
            madeVideo.durationMs == null
            madeAmr.errors == ""
            madeAmr.variant == false
            videoRow.posterLocation == null && videoRow.mediaSize == null
            amrRow.variantLocation == null && amrRow.location.endsWith("/voice.amr")
            getAmr.variantPreset == "web-audio"
            getVideo.variantPreset == null
            getVideo.posterLocation == null
        }
    }
)

feature("nothing in an encrypted room, and a poster and a variant go with their file", {
    when() {
        const inSealed = call(MAKE, {chatAttachmentId: attachment(sealed, "note.wav", "audio/wav", wav()), voiceNote: true})
        const id = attachment(room, "gone.mp4", "video/mp4", "video")
        const derived = sys(() => {
            const value = ec.entity.find(ATTACHMENT).condition("chatAttachmentId", id).one()
            value.posterLocation = `${value.location}.poster.jpg`
            value.variantLocation = `${value.location}.play.webm`
            for (const location of [value.posterLocation, value.variantLocation])
                ec.resource.getLocationReference(location).putText("made")
            value.update()
            return [value.posterLocation, value.variantLocation]
        })
        const before = derived.map(exists)
        call("org.moqui.chat.ChatServices.remove#AttachmentFile", {chatAttachmentId: id})
        return {inSealed, before, after: derived.map(exists)}
    },
    then({inSealed, before, after}) {
        inSealed.errors == ""
        inSealed.peaks == null
        before.every(made => made)
        after.every(made => !made)
    }
})
