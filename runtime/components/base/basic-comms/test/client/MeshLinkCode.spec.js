// An app makes the code that links its mesh radio (POST /qapps/meshLinkCode, crates/moqui-client/src/mesh/link.rs): an
// ordinary user, signed in a moment ago, is given one and its end over the app's own request, where no screen's grant is
// passed on. What a code links and the rest of the rules are the server spec BasicCommsMesh's.
// Run: ./moq test-client basic-comms --serve --spec MeshLinkCode
const password = "Meadow-quartz-43!"

feature("an app's user who just signed in is given a code to link a radio", {
    when() {
        needsFixtures("the ordinary chat users of CallClientFixtures")
        const app = session({user: "calls.client.b", password})
        app.get("/qapps")
        const before = Date.now()
        const res = app.post("/qapps/meshLinkCode", {accept: "json"})
        return {before, status: res.status, body: res.json()}
    },
    then({before, status, body}) {
        status == 200
        body.reasonCode == null
        /^\d{6,}$/.test(body.linkCode)
        Number(body.codeExpireDate) > before
    }
})
