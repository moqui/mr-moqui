// OWASP ASVS 5.0.0 V17 WebRTC: the framework's proofs, each feature filed under the requirement its name starts with
// (docs/security/proofs/V17-WebRTC.md).

// The account a proof signs in with: the run's (--param user=NAME, its password in MOQUI_TEST_PASSWORD), else in the
// fixtures profile the demo data's john.doe.
const account = () => {
    if (params.user) return { username: params.user, password: params.password ?? "" }
    needsFixtures("an account to sign in with (or --param user=NAME and MOQUI_TEST_PASSWORD)")
    return { username: "john.doe", password: "moqui" }
}

// A member's call frames come over /notws, a guest's over /callws, whose first frame must be the guest's credential. After
// each malformed frame the same socket answers a well-formed one (it names a call this socket has not joined), and after
// a guest's socket was closed for one the member's goes on.
// Does not prove: a malformed SDP or media packet of a joined call, a SIP message or an XMPP stanza; those are Rust tests
// (the requirement's row names them).
feature("v5.0.0-17.3.2: malformed call frames are refused and the signaling goes on", {
    when() {
        const { username, password } = account()
        const socket = ws.connect("/notws", { session: session({ user: username, password }) })
        const names = { callSessionId: "PROOF_NO_CALL", callLegId: "PROOF_NO_LEG" }
        // the next answer about a call; the socket may bring notifications between
        const answer = (from) => {
            for (let i = 0; i < 20; i++) {
                const text = from.receive({ timeout: 5 })
                if (text == null) return null
                const frame = JSON.parse(text)
                if (frame.rtc) return frame
            }
            return null
        }
        const wellFormed = (id) => {
            socket.send(JSON.stringify({ rtc: "offer", ...names, id }))
            const frame = answer(socket)
            return frame ? frame.code + " " + frame.id : null
        }
        const first = wellFormed("first")
        // not JSON, not an object, an operation that is no text: no answer
        const silent = ['{"rtc":"join","callSessionId":', '["rtc"]', '{"rtc":{"rtc":7}}', '{"rtc":"\\ud800"}'].map((text, i) => {
            socket.send(text)
            return wellFormed("silent" + i)
        })
        const refused = [{ rtc: "join" }, { rtc: "join", callSessionId: 7, callLegId: [] },
            { rtc: "offer", ...names, callLegId: "x".repeat(65) }, { rtc: "offer", ...names, sdp: "x".repeat(130 * 1024) }].map((frame) => {
            socket.send(JSON.stringify(frame))
            return answer(socket)?.code
        })
        const guest = ws.connect("/callws", { session: session() })
        if (guest.open) guest.send('{"rtc":"guestAuth","credential":')
        const guestAnswer = guest.open ? answer(guest) : null
        const last = wellFormed("last")
        socket.close()
        guest.close()
        return { first, silent, refused, guestAnswer, last }
    },
    then({ first, silent, refused, guestAnswer, last }) {
        first == "notJoined first"
        silent.join() == "notJoined silent0,notJoined silent1,notJoined silent2,notJoined silent3"
        refused.join() == "badRequest,badRequest,badRequest,tooLarge"
        guestAnswer?.code == "badRequest"
        last == "notJoined last"
    },
})
