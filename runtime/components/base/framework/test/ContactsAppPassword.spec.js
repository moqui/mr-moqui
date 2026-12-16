// The phone's contacts sync, its server side in /qapps (plans/archive/Comms-Messaging2.md §4, docs/interfaces/Sync.md): the
// client config's contacts flag (only on a server with contact books), and contactsAppPassword and
// revokeContactsAppPassword, a device key's alone: refused without a recent sign-in (reauthRequired), else a carddav
// app password bound to the request's device key (deviceLoginKey), the kept one replaced; revoked by the app; neither
// transition revokes another of the user's passwords.
// Run: ./moq test framework --spec ContactsAppPassword
const WEBROOT = "component://webroot/screen/webroot.xml"
const LOGIN_KEY = "moqui.security.UserLoginKey"
const APP_PASSWORD = "moqui.security.UserAppPassword"
// john.doe's userId
const JOHN = "EX_JOHN_DOE"
// a contact-services name: only whether it is set matters to the framework (mr-mantle's adapter answers the books)
const CONTACT_SERVICES = "mantle.party.ContactDavServices"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const keyHashes = () => sys(() => ec.entity.find(LOGIN_KEY).condition("userId", JOHN).list().map(row => row.loginKey))
// A key of john's as the REST login's createLoginKey with deviceName makes it: the key, and the hash that is stored.
function deviceKey(deviceName) {
    const before = keyHashes()
    const key = ec.user.getLoginKey()
    const hash = keyHashes().find(found => !before.includes(found))
    sys(() => {
        const row = ec.entity.find(LOGIN_KEY).condition("loginKey", hash).one()
        row.deviceName = deviceName
        row.update()
    })
    return {key, hash}
}
// A request to a /qapps transition as the app sends it, signed in by the device's key (as its login_key header signs a
// request in; the header is given too), or by john's internal login alone (no recent sign-in): the JSON answer.
function post(transition, parameters, key, method) {
    ec.user.logoutLocal()
    ec.user.internalLoginUser("john.doe")
    if (key && !ec.user.loginUserKey(key)) return {status: 401, json: null, text: ""}
    let test = ec.screen.makeTest().rootScreen(WEBROOT)
    if (key) test = test.header("login_key", key)
    const str = test.render("qapps/" + transition, parameters || {}, method === undefined ? "post" : method)
    ec.message.clearErrors()
    let json = null
    try {
        json = JSON.parse(String(str.output || ""))
    } catch (err) {
        json = null
    }
    return {status: str.status, json, text: String(str.output || "")}
}
const password = id => sys(() => ec.entity.find(APP_PASSWORD).condition("appPasswordId", id).one())
// a re-authentication made in a request the key signed, which the key's use keeps for its next requests (D4)
const reauthenticated = hash =>
    sys(() => {
        const row = ec.entity.makeValue("moqui.security.UserLoginKeyUse")
        row.loginKey = hash
        row.lastAuthDate = ec.user.nowTimestamp
        row.createOrUpdate()
    })

// an ssh password of john's, which the contacts transitions never revoke
const SSH_PASSWORD = "CONTACTS_SPEC_SSH"

spec({
    setupSpec() {
        sys(() => {
            ec.entity.find(APP_PASSWORD).condition("appPasswordId", SSH_PASSWORD).deleteAll()
            const row = ec.entity.makeValue(APP_PASSWORD)
            row.setFields({appPasswordId: SSH_PASSWORD, userId: JOHN, name: "Contacts spec laptop", scope: "ssh",
                passwordHash: "contacts-spec-ssh-not-a-real-hash"}, true, null, null)
            row.create()
        })
    },
    setup() {
        // an internal login is no recent sign-in
        ec.user.internalLoginUser("john.doe")
    },
    cleanupSpec() {
        sys(() => {
            ec.entity.find(APP_PASSWORD).condition("userId", JOHN).condition("scope", "carddav").deleteAll()
            ec.entity.find(APP_PASSWORD).condition("appPasswordId", SSH_PASSWORD).deleteAll()
        })
    }
})

feature("the client config names the address books only on a server with contact books", {
    when() {
        const phone = deviceKey("Contacts spec config")
        const without = withConf("dav-server@contact-services", "", () => post("clientConfig", {}, phone.key, null))
        const withBooks = withConf("dav-server@contact-services", CONTACT_SERVICES, () => post("clientConfig", {}, phone.key, null))
        return {without: without.json.server.features, withBooks: withBooks.json.server.features}
    },
    then({without, withBooks}) {
        without.contacts === undefined
        withBooks.contacts.addressBooksUrl.endsWith("/dav/addressbooks/john.doe/")
    }
})

feature("the contacts password is a device key's alone, and needs a recent sign-in", {
    when() {
        const browser = post("contactsAppPassword", {})
        const revokeByBrowser = post("revokeContactsAppPassword", {appPasswordId: "none"})
        const phone = deviceKey("Contacts spec stale")
        const stale = withConf("dav-server@contact-services", CONTACT_SERVICES, () => post("contactsAppPassword", {}, phone.key))
        reauthenticated(phone.hash)
        const noBooks = withConf("dav-server@contact-services", "", () => post("contactsAppPassword", {}, phone.key))
        const made = sys(() => ec.entity.find(APP_PASSWORD).condition("userId", JOHN).condition("scope", "carddav").count())
        return {browser, revokeByBrowser, stale, noBooks, made}
    },
    then({browser, revokeByBrowser, stale, noBooks, made}) {
        browser.status == 403
        revokeByBrowser.status == 403
        stale.status == 200
        stale.json.reasonCode == "reauthRequired"
        stale.json.password === undefined
        noBooks.json.reasonCode == "unavailable"
        made == 0
    }
})

feature("after a re-authentication the app gets a carddav password bound to its key, replaces it, and revokes it", {
    when() {
        const phone = deviceKey("Contacts spec phone")
        reauthenticated(phone.hash)
        return withConf("dav-server@contact-services", CONTACT_SERVICES, () => {
            const first = post("contactsAppPassword", {}, phone.key)
            const again = post("contactsAppPassword", {replaceAppPasswordId: first.json.appPasswordId}, phone.key)
            // another of the user's passwords (an ssh one) named by the app is passed over, by either transition
            const third = post("contactsAppPassword", {replaceAppPasswordId: SSH_PASSWORD}, phone.key)
            const sshRevoke = post("revokeContactsAppPassword", {appPasswordId: SSH_PASSWORD}, phone.key)
            const revoked = post("revokeContactsAppPassword", {appPasswordId: again.json.appPasswordId}, phone.key)
            return {phone, first, again, third, sshRevoke, revoked, firstRow: password(first.json.appPasswordId),
                againRow: password(again.json.appPasswordId), sshRow: password(SSH_PASSWORD)}
        })
    },
    then({phone, first, again, third, sshRevoke, revoked, firstRow, againRow, sshRow}) {
        first.status == 200
        first.json.password.length == 24
        first.json.username == "john.doe"
        first.json.addressBooksUrl.endsWith("/dav/addressbooks/john.doe/")
        firstRow.scope == "carddav"
        firstRow.deviceLoginKey == phone.hash
        firstRow.name == "Contacts spec phone · Phone contacts"
        // the kept one is revoked when the sync is turned on again
        firstRow.revokedDate != null
        again.json.appPasswordId != first.json.appPasswordId
        revoked.json.revoked == true
        againRow.revokedDate != null
        third.status == 200 && third.json.password.length == 24
        sshRevoke.json.revoked == false
        sshRow.revokedDate == null
    }
})
