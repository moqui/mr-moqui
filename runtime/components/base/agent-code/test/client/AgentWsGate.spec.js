// The P0 gate of Agent Code (plans/agent-code/16-Phases.md, P0 Base): a client opens /agentws with its session and gets
// the hello frame first, then an empty shell stream: orchestration.subscribeShell answers a snapshot with no threads
// and no change after it, and a cancel ends the stream. A user with no AgentCodeUse gets no hello; a client of another
// protocol or with no sign-in is refused at the handshake. The desktop client mode and Android open the same path
// through moqui-client (socket::PATHS), so this check stands for them on the server side.
// Run: moqui test-client agent-code --serve --spec AgentWsGate
const PASSWORD = "AgentCodeClient1!!"
const PROTOCOL = 1

function frame(socket) {
    const text = socket.receive({ timeout: 5 })
    return text == null ? null : JSON.parse(text)
}

feature("a signed-in user gets the hello frame and an empty shell stream", {
    given() {
        if (profile != "fixtures") skip("needs the AgentCodeClientFixtures user (--serve)")
    },
    when() {
        const s = session({ user: "agent.code.client", password: PASSWORD })
        const socket = ws.connect("/agentws?protocol=" + PROTOCOL, { session: s })
        const opened = socket.open
        const hello = opened ? frame(socket) : null
        if (socket.open) socket.send(JSON.stringify({ id: 1, m: "orchestration.subscribeShell", p: {}, s: true }))
        const first = socket.open ? frame(socket) : null
        if (socket.open) socket.send(JSON.stringify({ ping: 9 }))
        const afterSnapshot = socket.open ? frame(socket) : null
        if (socket.open) socket.send(JSON.stringify({ id: 1, cancel: true }))
        const end = socket.open ? frame(socket) : null
        socket.close()
        return { status: socket.status, open: opened, hello, first, afterSnapshot, end }
    },
    then({ status, open, hello, first, afterSnapshot, end }) {
        open
        hello.hello.protocol == PROTOCOL
        hello.hello.user.userId != null
        hello.hello.environmentId != null
        first.id == 1
        first.i.kind == "snapshot"
        first.i.snapshot.threads.length == 0
        // the pong comes next: no change item waited after the snapshot
        afterSnapshot.pong == 9
        end.id == 1
        end.end == true
    }
})

feature("a user with no AgentCodeUse gets no hello, and another protocol or no sign-in is refused", {
    given() {
        if (profile != "fixtures") skip("needs the AgentCodeClientFixtures users (--serve)")
    },
    when() {
        // the permission is checked in the socket's first call: the socket opens and closes before any frame
        const stranger = ws.connect("/agentws?protocol=" + PROTOCOL, { session: session({ user: "agent.code.stranger", password: PASSWORD }) })
        const strangerFrame = stranger.open ? stranger.receive({ timeout: 5 }) : null
        if (stranger.open) stranger.close()
        const newer = ws.connect("/agentws?protocol=" + (PROTOCOL + 1), { session: session({ user: "agent.code.client", password: PASSWORD }) })
        if (newer.open) newer.close()
        const anonymous = ws.connect("/agentws?protocol=" + PROTOCOL, { session: session() })
        if (anonymous.open) anonymous.close()
        return { strangerFrame, newer: [newer.open, newer.status], anonymous: [anonymous.open, anonymous.status] }
    },
    then({ strangerFrame, newer, anonymous }) {
        strangerFrame == null
        newer[0] == false
        newer[1] == 426
        anonymous[0] == false
        anonymous[1] == 401
    }
})
