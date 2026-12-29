// Links to the Comms screens (docs/tools/Comms.md, "Links to Comms"): to the app of the person who follows them, by ShellServices get#CommsRoot and
// get#CommsLinks. A file with no state: what it answers holds for the one who asks now, on the page they are on.
const ask = (name, parameters) => {
    const call = ec.service.sync().name("org.moqui.ui.ShellServices." + name).parameters(parameters)
    return (ec.artifactExecution.authzLocked() ? call : call.disableAuthz()).call() || {}
}
// The Comms app of the current user, or of another one: "/qapps/BasicComms"
const appRoot = userId => ask("get#CommsRoot", {userId: userId || null}).appRoot
// All that the current user may open, the one for this page first, empty for none: [{path, suite}]
const appRoots = () => Array.from(ask("get#CommsRoot", {}).appRootList || [])
// The page `path` ("/Calls/Voicemail?voicemailId=...") for others: link([...]) of a notification and linkList of send#WebPush give each the
// first they may open. chatRoomId is the room it is about, if any
const links = (path, chatRoomId) => Array.from(ask("get#CommsLinks", {path, chatRoomId: chatRoomId || null}).linkList || [])
// One link that each of these users may open, for a text they all read; null where no app is everybody's
const linkForAll = (path, chatRoomId, userIdList) =>
    ask("get#CommsLinks", {path, chatRoomId: chatRoomId || null, userIdList}).linkList?.[0] || null
// What the app that comms@room-suite-service names says of a room: {suite, pageParameters}, both null for a room it does not know. It
// tells the same to anybody, so it is for a choice of what to offer and never for a right
function roomPlace(chatRoomId) {
    const service = ec.factory.getConfValue("comms@room-suite-service")
    if (!service || !chatRoomId) return {suite: null, pageParameters: null}
    ec.message.pushErrors()
    try {
        const {suite, pageParameters} = ec.service.sync().name(service).parameters({chatRoomId}).disableAuthz().call() || {}
        if (ec.message.hasError()) throw new Error(ec.message.getErrorsString())
        return {suite: suite || null, pageParameters: pageParameters || null}
    } catch (error) {
        ec.logger.error(`The suite of a chat room was not found out by ${service}: ${error.message || error}`)
        return {suite: null, pageParameters: null}
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
const roomPath = (chatRoomId, eventSeq) =>
    "/Chat?chatRoomId=" + encodeURIComponent(chatRoomId || "") + (eventSeq != null ? "&eventSeq=" + eventSeq : "")
// A room in the current user's Comms app, and for others
const roomLink = (chatRoomId, eventSeq) => appRoot() + roomPath(chatRoomId, eventSeq)
const roomLinks = (chatRoomId, eventSeq) => links(roomPath(chatRoomId, eventSeq), chatRoomId)

;({appRoot, appRoots, links, linkForAll, roomPlace, roomPath, roomLink, roomLinks})
