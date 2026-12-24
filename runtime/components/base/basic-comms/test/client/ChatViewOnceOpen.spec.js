// A view-once photo opens as the browser opens it (Chat.qvue openViewOnce): the POST of openViewOnce records the view and
// names the attachment, then a POST of viewOnceFile with the session token serves the file. The client fetched it with a
// GET that was answered 400 ("with URL parameters"), after the view was spent, so the photo was lost (Big-Reviews1
// NEW-4); each download is counted (3 at most), so it is a POST, and a GET another site could start is refused. The
// services are covered by framework's ChatViewOnce spec. Run: ./moq test-client basic-comms --serve --spec ChatViewOnceOpen
const base = "/apps/BasicComms/Chat/"
const password = "Meadow-quartz-43!"
// a 1x1 PNG
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="

feature("a recipient opens a view-once photo and its file is served on the GET the client makes, once", {
    when() {
        needsFixtures("the ordinary chat users of CallClientFixtures")
        const john = session({user: "john.doe"})
        const viewer = session({user: "calls.client.b", password})
        const viewerId = viewer.get(base + "chatData").json().me.userId
        const room = john.post(base + "createRoom", {form: {roomTypeEnumId: "private", roomName: "View once open", encrypted: "false",
            memberUserIds: viewerId}}).json().chatRoomId
        const uploaded = john.post(base + "upload", {multipart: {chatRoomId: room,
            file: {fileName: "once.png", base64: PNG, contentType: "image/png"}}}).json()
        const attachmentId = (uploaded.uploadList || [])[0]?.chatAttachmentId
        const sent = john.post(base + "send", {form: {chatRoomId: room, viewOnce: "true", chatAttachmentIds: attachmentId}}).json()
        const opened = viewer.post(base + "openViewOnce", {form: {chatRoomId: room, eventSeq: sent.eventSeq}}).json()
        const fetch = (who) => who.post(base + "viewOnceFile", {form: {chatAttachmentId: opened.chatAttachmentId || ""}})
        // a GET with the id on the URL (a link, another site's page) spends no download
        const linked = viewer.get(base + "viewOnceFile", {params: {chatAttachmentId: opened.chatAttachmentId || ""}})
        const file = fetch(viewer)
        // the sender is never served it
        const sender = fetch(john)
        return {attachmentId, opened, linked: linked.status, file: {status: file.status, magic: file.magic,
            cache: file.header("Cache-Control")}, sender: sender.status}
    },
    then({attachmentId, opened, linked, file, sender}) {
        linked == 405
        !!attachmentId
        opened.chatAttachmentId == attachmentId
        file.status == 200
        file.magic.toLowerCase().includes("504e47") || file.magic.includes("PNG")
        file.cache.includes("no-store")
        sender == 404
    }
})
