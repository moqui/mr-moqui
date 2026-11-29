// The text of a voice note (org.moqui.chat.ChatServices transcribe#VoiceNote; CallTranscript.chatAttachmentId): only a
// sound file has one, the sender's own words are kept as its text and given back after, another member cannot give
// them, a transcription that cannot run is an answer (a reasonCode, the audio kept), and the text goes with the file
// (remove#AttachmentFile). No speech provider runs here.
// Run: ./moq test framework --spec ChatVoiceNote
const A = "VOICE_NOTE_SPEC_A"
const B = "VOICE_NOTE_SPEC_B"
const TRANSCRIBE = "org.moqui.chat.ChatServices.transcribe#VoiceNote"
const ATTACHMENT = "moqui.chat.ChatAttachment"
const TRANSCRIPT = "moqui.call.CallTranscript"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function as(userId, name, parameters) {
    ec.user.internalLoginUser(userId.toLowerCase().replace(/_/g, "."))
    let out = {}
    let thrown = ""
    try {
        out = sys(() => ec.service.sync().name(name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
function makeUser(userId) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() > 0) return
        const account = ec.entity.makeValue("moqui.security.UserAccount")
        account.setFields({userId, username: userId.toLowerCase().replace(/_/g, "."), userFullName: "Voice note " + userId.slice(-1),
            disabled: "N"}, true, null, null)
        account.create()
    })
}
// a sent file of the room, uploaded by A
function attachment(room, fileName, contentType) {
    return sys(() => {
        const value = ec.entity.makeValue(ATTACHMENT)
        value.setSequencedIdPrimary()
        value.setAll({chatRoomId: room, eventSeq: 1, attachmentSeq: 1, location: "dbresource://chat/voice-note-spec/" + fileName,
            fileName, contentType, fileSize: 4, uploadedByUserId: A, uploadedDate: ec.user.nowTimestamp}).create()
        return value.chatAttachmentId
    })
}
const transcripts = id => sys(() => ec.entity.find(TRANSCRIPT).condition("chatAttachmentId", id).count())

let room = null

spec({
    stepwise: true,
    setupSpec() {
        for (const id of [A, B]) makeUser(id)
        ec.user.internalLoginUser("voice.note.spec.a")
        room = sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.create#Room")
            .parameters({roomTypeEnumId: "CrtPrivate", roomName: "Voice note spec", memberUserIdList: [B]}).call()).chatRoomId
        ec.message.clearErrors()
    },
    cleanupSpec() {
        sys(() => {
            const ids = Array.from(ec.entity.find(ATTACHMENT).condition("chatRoomId", room).list()).map(row => row.chatAttachmentId)
            if (ids.length) ec.entity.find(TRANSCRIPT).condition("chatAttachmentId", "in", ids).deleteAll()
            ec.entity.find(ATTACHMENT).condition("chatRoomId", room).deleteAll()
        })
    }
})

feature("only a sound file has a text, and the sender's own words are kept as it", {
    when() {
        const text = as(A, TRANSCRIBE, {chatAttachmentId: attachment(room, "notes.txt", "text/plain")})
        const note = attachment(room, "note.ogg", "audio/ogg")
        const notSender = as(B, TRANSCRIBE, {chatAttachmentId: note, text: "words I did not say"})
        const given = as(A, TRANSCRIBE, {chatAttachmentId: note, text: " Meet at noon. "})
        const read = as(B, TRANSCRIBE, {chatAttachmentId: note})
        return {text, notSender, given, read}
    },
    then({text, notSender, given, read}) {
        text.reasonCode == "notAudio"
        notSender.errors.includes("Only the sender")
        given.errors == ""
        given.text == "Meet at noon."
        read.errors == ""
        read.text == "Meet at noon."
        read.callTranscriptId == given.callTranscriptId
    }
})

feature("another member's note with no local speech provider is an answer, and the text goes with the file", {
    when() {
        const note = attachment(room, "other.ogg", "audio/ogg")
        const notRun = as(B, TRANSCRIBE, {chatAttachmentId: note})
        const kept = attachment(room, "kept.ogg", "audio/ogg")
        as(A, TRANSCRIBE, {chatAttachmentId: kept, text: "Back soon"})
        const before = transcripts(kept)
        sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.remove#AttachmentFile").parameter("chatAttachmentId", kept).call())
        ec.message.clearErrors()
        return {notRun, before, after: transcripts(kept)}
    },
    then({notRun, before, after}) {
        notRun.errors == ""
        notRun.reasonCode != null
        notRun.text == null
        before == 1
        after == 0
    }
})
