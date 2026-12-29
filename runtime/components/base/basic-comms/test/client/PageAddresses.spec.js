// What the browser fetches itself, a picture, a sound or a download, has no header that says what the page is of, so its address does
// (moqui.withPageParameters, docs/ui/Qvt-Client.md, "Page parameters"): the .qvue screens of Comms, which an app mounts for one of the
// things a person has, such as one household of two. Each screen's own methods, with nothing drawn. The same of the screens of Commons:
// mr-boss, test/client/Commons/BrowserAddresses.spec.js.
// And what Mail and the dialer say where the app has no messages of its own, and the person no phone number.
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

feature("where the app that mounts Chat leaves public rooms out, neither a new room nor a room's settings offer one", {
    when() {
        return page.evaluate(async () => {
            const room = (hide, visibilityEnumId) =>
                screenOf("Chat.qvue", {hide, room: {roomTypeEnumId: "CrtPrivate", visibilityEnumId}}, "chat-room")
            const values = async (hide, visibility) =>
                (await room(hide, visibility)).visibilityOptions.map(one => one.value).join()
            // the screen's own dialog of a new room, and the choice in it
            const text = await (await fetch("/files/component/basic-comms/screen/BasicComms/Chat.qvue")).text()
            const choice = /<q-btn-toggle v-if="([^"]*)" v-model="newRoom.type"/.exec(text)[1]
            const field = /<m-drop-down v-if="([^"]*)" v-model="settings.visibility"/.exec(text)?.[1] || "true"
            const says = (expression, scope) =>
                !!new Function("scope", "with (scope) { return " + expression.replace("&amp;&amp;", "&&") + " }")(scope)
            const offers = (loaded, hide) => says(choice, {loaded, mount: {hide}})
            const asks = async (hide, visibility) =>
                says(field, {visibilityOptions: (await room(hide, visibility)).visibilityOptions})
            return {
                home: await values({publicRooms: true}, "CrvMembers"),
                work: await values({}, "CrvMembers"),
                // one that is public already says so
                open: await values({publicRooms: true}, "CrvUsers"),
                newRoom: [offers(true, {publicRooms: true}), offers(false, {}), offers(true, {})].join(),
                settings: [
                    await asks({publicRooms: true}, "CrvMembers"),
                    await asks({}, "CrvMembers"),
                    await asks({publicRooms: true}, "CrvUsers")
                ].join()
            }
        })
    },
    then({home, work, open, newRoom, settings}) {
        home == "CrvMembers"
        work == "CrvMembers,CrvUsers"
        open == "CrvMembers,CrvUsers"
        newRoom == "false,false,true"
        settings == "false,true,true"
    }
})

feature(
    "no link of a message in Spam opens or is asked about, whoever presses it; out of Spam a child is asked and a grown-up goes",
    {
        when() {
            return page.evaluate(async () => {
                const OUT = "https://school.example/lessons"
                const text = await (await fetch("/files/component/basic-comms/screen/BasicComms/Chat.qvue")).text()
                const module = {}
                new Function("module", text.slice(text.indexOf("<script>") + 8, text.lastIndexOf("</script>")))(module)
                const chatRoom = module.exports.components["chat-room"]
                // a room as far as a message asks it: its Spam mark, what it does with a press, and nothing for the rest
                const known = {
                    filtered: null,
                    state: "ready",
                    t: text => text,
                    $root: {setUrl() {}},
                    isEditing: () => false,
                    canTap: () => true
                }
                const room = new Proxy(known, {
                    get: (at, name) => (name in at || typeof name !== "string" || name.startsWith("__v") ? at[name] : () => "")
                })
                for (const name of ["bodyClick", "tapSuggestion", "openPlace"]) known[name] = chatRoom.methods[name].bind(room)
                moqui.chat = {place: {osmUrl: () => OUT, coordinatesText: () => "1, 2"}}
                moqui.l10n = {localize: text => text, formatZoned: () => "1", formatTimestamp: () => "1"}
                const message = (event, more) => ({
                    eventSeq: 1,
                    senderName: "Lee",
                    event,
                    linkPreviews: [],
                    attachments: [],
                    reactions: [],
                    readers: [],
                    records: [],
                    ...more
                })
                const link = `<p><a href="${OUT}">Lessons</a></p>`
                const items = {
                    text: [message({}, {bodyHtml: link}), ".m-rich-text-content a"],
                    forwarded: [message({}, {forwardOf: {body: link}}), ".m-chat-forward a"],
                    preview: [message({}, {linkPreviews: [{url: OUT, title: "Lessons"}]}), ".m-chat-link-preview a"],
                    button: [
                        message({rich: {kind: "text", text: "", suggestions: [{type: "url", url: OUT, text: "Go"}]}}),
                        ".m-chat-chip"
                    ],
                    call: [
                        message({
                            rich: {kind: "text", text: "", suggestions: [{type: "dial", phone: "+15550123456", text: "Call"}]}
                        }),
                        ".m-chat-chip"
                    ],
                    event: [message({calEvent: {title: "Fair", place: "School", start: 0}}), ".m-chat-cal-place a"],
                    place: [message({location: {latitude: 1, longitude: 2}}), ".m-chat-location-open"]
                }
                // the list of links beside the room, as the room's own template has it
                const list = /<q-list dense separator :data-links-off[\s\S]*?<\/q-list>/.exec(chatRoom.template)[0]
                const links = {
                    template: list,
                    data: () => ({filtered: known.filtered, tabs: {links: {list: [{eventSeq: 1, url: OUT}]}}}),
                    methods: {t: text => text, hostOf: () => "", nameOf: () => "", shortWhen: () => "", showFileInChat() {}}
                }
                const at = document.body.appendChild(document.createElement("div"))
                const press = async (filtered, item, selector, type) => {
                    known.filtered = filtered
                    const app = Vue.createApp({
                        render: () => (item ? Vue.h(chatRoom.components["chat-message"], {item, room}) : Vue.h(links))
                    })
                    app.use(Quasar)
                    Object.entries(moqui.qvt.components).forEach(([name, component]) => app.component(name, component))
                    app.config.warnHandler = () => {}
                    app.mount(at)
                    await Vue.nextTick()
                    asked = []
                    const event = new MouseEvent(type, {bubbles: true, cancelable: true, button: type === "click" ? 0 : 1})
                    // so that the last listener sees also what a card keeps from the message around it
                    event.stopPropagation = () => {}
                    at.querySelector(selector).dispatchEvent(event)
                    app.unmount()
                    return asked.length > 0
                }
                moqui.webrootVue = null
                window.confirm = () => (asked.push("asked"), false)
                moqui.qvt.watchOutside(document)
                const last = event => {
                    if (!event.defaultPrevented && event.target.closest("a")) asked.push("followed")
                    event.preventDefault()
                }
                const ways = ["click", "auxclick", "contextmenu", "dragstart"]
                for (const type of ways) window.addEventListener(type, last)
                const all = {...items, list: [null, ".m-chat-link a"]}
                // the names of what did something when it was pressed
                const pressed = async (filtered, type) => {
                    const out = []
                    for (const [name, [item, selector]] of Object.entries(all))
                        if (await press(filtered, item, selector, type)) out.push(name)
                    return out.join()
                }
                const told = {}
                for (const [who, guardedAccount] of [
                    ["child", {allowOutsideSites: true}],
                    ["grownUp", null]
                ]) {
                    moqui.config = {guardedAccount}
                    const spam = []
                    for (const type of ways) spam.push(await pressed("spam", type))
                    told[who] = {spam: spam.join(""), other: await pressed(null, "click")}
                }
                return told
            })
        },
        then({child, grownUp}) {
            child.spam == ""
            grownUp.spam == ""
            child.other == "text,forwarded,preview,button,call,event,place,list"
            grownUp.other == "text,forwarded,preview,button,call,event,place,list"
        }
    }
)

feature(
    "Mail names internal messages only where an app keeps them, and the dialer has its keys unless the app leaves them out for who has no number",
    {
        when() {
            return page.evaluate(async () => {
                const mail = async recordsAvailable => {
                    const screen = await screenOf("Inbox/Mail.qvue", {data: {recordsAvailable}, viewItems: [], accountItems: []})
                    return [screen.hasInternal, screen.internalItems.length > 0]
                }
                const dialer = async (hide, phoneActive, callerIdList) =>
                    (
                        await screenOf("Calls/Dialer.qvue", {
                            loaded: true,
                            phone: null,
                            data: {phoneActive, callerIdList, mount: {hide, words: {}}}
                        })
                    ).formsOff
                const left = {phoneForms: true}
                return {
                    mail: [await mail(true), await mail(false)],
                    off: [
                        await dialer(left, false, []),
                        await dialer(left, true, []),
                        await dialer(left, true, [{number: "1"}]),
                        await dialer({}, false, [])
                    ]
                }
            })
        },
        then({mail, off}) {
            mail ==
                [
                    [true, true],
                    [false, false]
                ]
            off == [true, true, false, false]
        }
    }
)
