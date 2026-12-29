// What the browser fetches itself, a picture, a sound or a download, has no header that says what the page is of, so its address does
// (moqui.withPageParameters, docs/ui/Qvt-Client.md, "Page parameters"): the .qvue screens of Comms, which an app mounts for one of the
// things a person has, such as one household of two. Each screen's own methods, with nothing drawn. The same of the screens of Commons:
// mr-boss, test/client/Commons/BrowserAddresses.spec.js.
// Run: ./moq test-client basic-comms --offline --spec PageAddresses
let page
spec({
    server: false,
    timeout: 15,
    setupSpec() {
        page = browser.newPage({viewport: {width: 800, height: 600}, settleAfterAction: false})
        page.setContent('<!doctype html><html><body><div id="app"></div></body></html>')
        for (const src of [
            "/libs/vue/vue.global.prod.js",
            "/libs/quasar/quasar.umd.prod.js",
            "/js/MoquiLib.js",
            "/js/WebrootVue.qvt.js"
        ])
            page.addScript(src)
        page.evaluate(() => {
            moqui.pageParameterNames = {HomeComms: ["householdPartyId"]}
            moqui.pageParameters = {householdPartyId: "H1"}
            moqui.request = async () => ({json: {}})
            moqui.call = {base: () => "/apps/HomeComms/Calls", appRoot: () => "/qapps/HomeComms"}
            // the addresses a screen gives to a link it clicks or a window it opens
            window.asked = []
            HTMLAnchorElement.prototype.click = function () {
                asked.push(this.getAttribute("href"))
            }
            window.open = url => {
                asked.push(url)
            }
            // The methods and computed values of a component over data, as far as an address needs them: no lifecycle, nothing drawn.
            window.valuesOf = (options, path, data) => {
                const out = Object.assign(
                    {$root: {basePath: "/apps", linkBasePath: "/qapps", currentPathList: path, currentParameters: {}}},
                    data
                )
                Object.entries(options.methods || {}).forEach(([name, method]) => {
                    out[name] = method.bind(out)
                })
                Object.entries(options.computed || {}).forEach(([name, get]) => {
                    if (!(name in out)) Object.defineProperty(out, name, {get: () => (get.get || get).call(out)})
                })
                return out
            }
            // the screen of a file under basic-comms; or, with a name, a component that it has
            window.screenOf = async (file, data, component) => {
                const text = await (await fetch("/files/component/basic-comms/screen/BasicComms/" + file)).text()
                const module = {}
                new Function("module", text.slice(text.indexOf("<script>") + 8, text.lastIndexOf("</script>")))(module)
                const path = ["HomeComms", ...file.replace(".qvue", "").split("/")]
                return valuesOf(component ? module.exports.components[component] : module.exports, path, data)
            }
            // of each address its last part and the household it names
            window.told = urls =>
                urls
                    .map(url => {
                        const at = new URL(url, location.href)
                        return at.pathname.split("/").pop() + ":" + at.searchParams.get("householdPartyId")
                    })
                    .join()
            return true
        })
    }
})

feature(
    "Chat: the files of a message, a film's poster, a sticker, an event's calendar file, a board's picture, and what is opened for them",
    {
        when() {
            const addresses = page.evaluate(async () => {
                const room = await screenOf("Chat.qvue", {base: "/apps/HomeComms/Chat", roomId: "R1"}, "chat-room")
                const file = {chatAttachmentId: "A1", fileName: "a.png"}
                asked = []
                room.download(file)
                room.downloadCalEvent({eventSeq: 4})
                return told([
                    room.fileUrl(file, true),
                    room.mediaUrl(file),
                    room.posterUrl(file),
                    room.stickerUrl("S1", true),
                    room.boardPreview("W1"),
                    room.stickerManageUrl,
                    ...asked
                ])
            })
            return {addresses}
        },
        then({addresses}) {
            addresses ==
                "attachment:H1,attachment:H1,attachment:H1,stickerImage:H1,image:H1,Stickers:H1,attachment:H1,calEventIcs:H1"
        }
    }
)

feature("Mail: attachments, opened and downloaded, and the pictures in a message", {
    when() {
        const addresses = page.evaluate(async () => {
            const mail = await screenOf("Inbox/Mail.qvue", {})
            asked = []
            mail.openAttachment({store: "mail"}, {id: "F1", name: "a.pdf"})
            mail.openAttachment({store: "mail"}, {id: "F2", name: "a.zip"})
            return told([mail.cidMap({cidMap: {logo: "attachment?id=F3"}}).logo, ...asked])
        })
        return {addresses}
    },
    then({addresses}) {
        addresses == "attachment:H1,attachment:H1,attachment:H1"
    }
})

feature("Recordings, a voicemail, one's greeting and a board: sounds, films, pictures and downloads", {
    when() {
        const addresses = page.evaluate(async () => {
            const recordings = await screenOf("Calls/Recordings.qvue", {plays: {audio: true, video: false}})
            const voicemail = await screenOf("Calls/Voicemail.qvue", {})
            const phone = await screenOf("Settings/Phone.qvue", {stamp: 1})
            const board = await screenOf("Boards/Board.qvue", {
                mScreen: {path: "/apps/HomeComms/Boards/Board", parameters: {wikiPageId: "W1"}},
                board: {previewName: "_board.svg"}
            })
            const segment = {callRecordingSegmentId: "S1"}
            return told([
                recordings.exportUrl({callRecordingExportId: "X1"}),
                recordings.fileUrl(segment, false),
                recordings.mediaUrl({kind: "audio"}, segment),
                recordings.mediaUrl({kind: "video"}, segment),
                voicemail.audioUrl(true),
                phone.greetingUrl,
                board.preview
            ])
        })
        return {addresses}
    },
    then({addresses}) {
        addresses == "exportFile:H1,recordingFile:H1,recordingFile:H1,recordingVariant:H1,audio:H1,greeting:H1,image:H1"
    }
})
