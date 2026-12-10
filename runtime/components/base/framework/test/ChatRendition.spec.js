// The JPEG rendition of a HEIC chat file (org.moqui.chat.ChatServices make#AttachmentRendition, plans/archive/Media.md §2.1):
// kept beside the file as (file name).jpg, upright, and given by get#Attachment for the room to show; none in an
// encrypted room, none for a file that is not a HEIC, none for one that does not decode (logged, no error), and it goes
// with the file (remove#AttachmentFile); upload#Attachment makes it, and the room's attachment transition shows it as a
// JPEG while a download gets the original. The file is zune-image's transforms-odd.heic (irot and imir: 33x17 coded, 17x33
// shown; its source and licence in crates/moqui-core/src/service/testdata/heic/NOTICE).
// Run: ./moq test framework --spec ChatRendition
const A = "CHAT_RENDITION_SPEC_A"
const MAKE = "org.moqui.chat.ChatServices.make#AttachmentRendition"
const ATTACHMENT = "moqui.chat.ChatAttachment"
const HEIC =
    "AAAAGGZ0eXBoZWljAAAAAG1pZjFoZWljAAABfW1ldGEAAAAAAAAAIWhkbHIAAAAAAAAAAHBpY3QAAAAAAAAAAAAAAAAAAAAADnBpdG0AAAAAAAEAAAAiaWxv" +
    "YwAAAABEQAABAAEAAAAAAZ0AAQAAAAAAAANPAAAAI2lpbmYAAAAAAAEAAAAVaW5mZQIAAAAAAQAAaHZjMQAAAAD9aXBycAAAANxpcGNvAAAAdmh2Y0MBA3AA" +
    "AAAAAAAAAAAe8AD8/fj4AAAPAyAAAQAYQAEMAf//A3AAAAMAkAAAAwAAAwAeugJAIQABACpCAQEDcAAAAwCQAAADAAADAB6gIIEFluqumubgIaDAgAAAAwCA" +
    "AAADAIQiAAEABkQBwXPBiQAAABRpc3BlAAAAAAAAAEAAAABAAAAAKGNsYXAAAAAhAAAAAQAAABEAAAAB////4QAAAAL////RAAAAAgAAAAlpcm90AwAAAAlp" +
    "bWlyAAAAABBwaXhpAAAAAAMICAgAAAAZaXBtYQAAAAAAAAABAAEGgQKDBAUGAAADV21kYXQAAANLKAGvBjIKoMcwmokAID/3XGY5fqoqPl1irIFOq1DrfmFm" +
    "DxxyQGiyDPmeK/mkPl84+fxsYIOUjchlamFoWknhqrZ61b7C/wLs3LowvAyMM9QLh69JXQ6wndrXwWGgf97wWB6iKRXMr8U9ap+H+8ijvgCBt2Vr4lKIea4+" +
    "hbZCeHgT4i1gfhkQc5WGNGpgtarjKsLK1IgzDxUmmgrypu3JBXBNVr8CdfDY/9SvW/yf3x/TfDLJ723rb5OBCx4EPhLs+gEfjEVI5SPF5vqGlFoTMuyR2Nz2" +
    "3VK3jljnpmz68CAVJEgiNp5hr625YxaLrY6M14MbQAAHd/6PM+voBsG7LDre1GcK7DPgk+sPSsYhjChE31WNE5JDvqAxrAhjuCdrDFSO4S7PH641Rgu5wgbN" +
    "+/d9qX7ttvs4S12q4GzZ0oR0SRnK7vzkBY7mN8WLbYCaC95umDqb6uqVvIB/zwiCAYmgz9jFoHqbJFkz6+/BNHrztLc8/itDfM3l1ZjAFk+s42lIxk/y/CO6" +
    "USqJh9oUICqk7hb2BxXWQXASCMMNV/ibhDkz/VmiGs563m/KCdyBvBJuu+is1Zj8NxIvyL+UbIMw61jk3kq1TZtdEp1XLB2EH+7BMvcplbCA+WgKtBPP1JFN" +
    "slS8ga0X0m+7ye3I9MHd/c0tdeUf9nd95HBLvAqseRHt3rb5fCw9Ra6Er1lcml2IaZovQ7CjJkrk3koNzOEqnlo1OsN/9WMDTt8/xudN375x5c9t+vJiAeUY" +
    "W+fzIhbAl3ZJuvmKKD7/AvTAlgCy/JKQhkCLjKveL9DR2hQeFHZoPfEYldT/tGhQInJtJu/U0nNiNCEZu0LxpbE+BELD+TcxrhnddXr5f/6AcvCLCtshHWiw" +
    "f9uQJ8qIwPkeY2xcB/YGGZ4poeBN2H+Cn0oNzXl7lT+27zLo9xiPYWd3hvf8HspwNQ65rtYJYITe99ClrmA+2F16Ut934Hb37XWj8vt5ULXm39oS/UpAbGds" +
    "duU0SSs3sP7TxH/34zw0l/2k0R6uwg3nYgQqdJ6lVa48/ld/nQDR6f+sf606XbCGqZHy9uK5ZfTiaFy0/5PjwL23BR33dHwiKTuN3jG45QJ1iGPvE/ijsbfg"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function call(name, parameters) {
    const out = sys(() => ec.service.sync().name(name).parameters(parameters).call()) || {}
    const errors = ec.message.hasError() ? ec.message.errorsString : ""
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
// a sent file of the room, its bytes where upload#Attachment keeps them
function attachment(room, fileName, contentType, bytes) {
    return sys(() => {
        const value = ec.entity.makeValue(ATTACHMENT)
        value.setSequencedIdPrimary()
        const location = `dbresource://chat/${room}/${value.chatAttachmentId}/${fileName}`
        ec.resource.getLocationReference(location).putBytes(bytes)
        value
            .setAll({
                chatRoomId: room,
                eventSeq: 1,
                attachmentSeq: 1,
                location,
                fileName,
                contentType,
                fileSize: bytes.length,
                uploadedByUserId: A,
                uploadedDate: ec.user.nowTimestamp
            })
            .create()
        return value.chatAttachmentId
    })
}
const row = id => sys(() => ec.entity.find(ATTACHMENT).condition("chatAttachmentId", id).one())
const THUMBNAIL = "runtime://tmp/chat-rendition-spec.png"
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
                {userId: A, username: "chat.rendition.spec.a", userFullName: "Rendition A", disabled: "N"},
                true,
                null,
                null
            )
            account.create()
        })
        ec.user.internalLoginUser("chat.rendition.spec.a")
        const make = name =>
            sys(() =>
                ec.service
                    .sync()
                    .name("org.moqui.chat.ChatServices.create#Room")
                    .parameters({roomTypeEnumId: "CrtPrivate", roomName: name})
                    .call()
            ).chatRoomId
        room = make("Rendition spec")
        sealed = make("Rendition spec sealed")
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
                    for (const location of [file.location, file.renditionLocation]) {
                        const ref = location ? ec.resource.getLocationReference(location) : null
                        if (ref && ref.exists) ref.delete()
                    }
                }
                ec.entity.find(ATTACHMENT).condition("chatRoomId", id).deleteAll()
            }
            const thumbnail = ec.resource.getLocationReference(THUMBNAIL)
            if (thumbnail.exists) thumbnail.delete()
        })
    }
})

feature("a HEIC gets an upright JPEG beside it, which get#Attachment gives for the room to show", {
    when() {
        const id = attachment(room, "IMG_0001.HEIC", "image/heic", StringUtilities.base64Decode(HEIC))
        const made = call(MAKE, {chatAttachmentId: id})
        const file = call("org.moqui.chat.ChatServices.get#Attachment", {chatAttachmentId: id})
        const shown = made.renditionLocation
            ? sys(() => ec.resource.makeThumbnail(made.renditionLocation, THUMBNAIL, 256)) || {}
            : {}
        const again = call(MAKE, {chatAttachmentId: id})
        return {id, made, file, shown, again, stored: row(id).renditionLocation}
    },
    then({id, made, file, shown, again, stored}) {
        made.errors == ""
        made.renditionLocation == `dbresource://chat/${room}/${id}/IMG_0001.HEIC.jpg`
        stored == made.renditionLocation
        file.renditionLocation == made.renditionLocation
        file.location.endsWith("/IMG_0001.HEIC")
        ec.resource.contentTypeOf(made.renditionLocation) == "image/jpeg"
        shown.width == 17
        shown.height == 33
        again.renditionLocation == null
    }
})

feature(
    "none in an encrypted room, none for a file that is not a HEIC, none past the uploader's bytes of the day, and a broken one is no error",
    {
        when() {
            const bytes = StringUtilities.base64Decode(HEIC)
            const inSealed = call(MAKE, {chatAttachmentId: attachment(sealed, "photo.heic", "image/heic", bytes)})
            const text = call(MAKE, {chatAttachmentId: attachment(room, "notes.txt", "text/plain", bytes)})
            const broken = attachment(room, "broken.heic", "image/heic", bytes.slice(0, 200))
            const brokenOut = call(MAKE, {chatAttachmentId: broken})
            const overDay = withConf("chat@attachment-daily-bytes", "1", () =>
                call(MAKE, {chatAttachmentId: attachment(room, "late.heic", "image/heic", bytes)})
            )
            return {inSealed, text, brokenOut, brokenRow: row(broken).renditionLocation, overDay}
        },
        then({inSealed, text, brokenOut, brokenRow, overDay}) {
            overDay.errors == ""
            overDay.renditionLocation == null
            inSealed.errors == ""
            inSealed.renditionLocation == null
            text.renditionLocation == null
            brokenOut.errors == ""
            brokenOut.renditionLocation == null
            brokenRow == null
        }
    }
)

feature("the rendition goes with its file", {
    when() {
        const id = attachment(room, "gone.heic", "image/heif", StringUtilities.base64Decode(HEIC))
        const rendition = call(MAKE, {chatAttachmentId: id}).renditionLocation
        const before = exists(rendition)
        call("org.moqui.chat.ChatServices.remove#AttachmentFile", {chatAttachmentId: id})
        return {before, after: exists(rendition)}
    },
    then({before, after}) {
        before == true
        after == false
    }
})

feature("upload#Attachment makes the rendition, which the attachment transition shows while a download gets the original", {
    when() {
        const file = uploadedFile("IMG_0002.HEIC", atob(HEIC), "image/heic", true)
        const up = call("org.moqui.chat.ChatServices.upload#Attachment", {chatRoomId: room, file})
        const stored = row(up.chatAttachmentId) || {}
        const render = inline =>
            sys(() =>
                ec.screen
                    .makeTest()
                    .rootScreen("component://basic-comms/screen/BasicComms.xml")
                    .render("Chat/attachment", {chatAttachmentId: up.chatAttachmentId, inline}, null)
            )
        const shown = render("true")
        const saved = render("false")
        ec.message.clearErrors()
        return {
            up,
            stored,
            shown: {type: shown.header("Content-Type") || "", disposition: shown.header("Content-Disposition") || ""},
            saved: {type: saved.header("Content-Type") || "", disposition: saved.header("Content-Disposition") || ""}
        }
    },
    then({up, stored, shown, saved}) {
        up.errors == ""
        stored.renditionLocation == `${stored.location}.jpg`
        Number(stored.renditionSize) > 0
        shown.type.startsWith("image/jpeg")
        !shown.disposition.startsWith("attachment")
        saved.type.startsWith("image/heic")
        saved.disposition.startsWith("attachment")
    }
})
