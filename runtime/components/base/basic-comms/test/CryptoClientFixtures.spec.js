// Private rooms for the browser fixtures. Each pair can reach the other's devices through ChatKeyServices.
// moqui test-client basic-comms --serve runs this spec on its server's scratch database; for another server:
//     moqui test basic-comms --spec CallClientFixtures,CryptoClientFixtures --db existing
// Each room is made only when missing. Not demo data.

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

spec({ dependsOn: ["CallClientFixtures"] })

feature("#username and calls.client.b share a private room", {
    where: [
        // Keep the room used by the call fixtures. CryptoFlow only needs two ordinary Comms users.
        {username: "john.doe", roomName: "Crypto client spec"},
        {username: "calls.client.c", roomName: "CryptoFlow devices"}
    ],
    when({username, roomName}) {
        const userOf = username => sys(() => ec.entity.find("moqui.security.UserAccount").condition("username", username).one())
        const sender = userOf(username)
        const other = userOf("calls.client.b")
        const existing = sys(() => ec.entity.find("moqui.chat.ChatRoom").condition("roomName", roomName).one())
        let chatRoomId = existing ? existing.chatRoomId : null
        if (!chatRoomId && sender && other) {
            ec.user.internalLoginUser(username)
            chatRoomId = sys(() =>
                call("org.moqui.chat.ChatServices.create#Room", {
                    roomTypeEnumId: "CrtPrivate",
                    roomName,
                    memberUserIdList: [other.userId]
                })
            ).chatRoomId
        }
        return {sender, other, chatRoomId}
    },
    then({sender, other, chatRoomId}) {
        sender != null
        other != null
        chatRoomId != null
    }
})
