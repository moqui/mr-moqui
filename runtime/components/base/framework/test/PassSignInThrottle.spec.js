// PASS sign-in (start#Session, complete#Session of public/Account.js) is counted per requester and per user name, as
// registration, verification and recovery are (plans/archive/Security-Review-Medium.md SEC-PSA-01): past the user name's limit
// a sign-in is refused before any password is checked, and another user name is not held by it.
// Run: ./moq test framework --spec PassSignInThrottle
const ACCOUNT = "org.moqui.public.AccountServices."
const HELD = "pass.throttle.spec.held"
const FREE = "pass.throttle.spec.free"

function signIn(username) {
    try {
        ec.service.sync().name(ACCOUNT + "start#Session").parameters({input: {username, password: "Not-the-password-1"}}).call()
        return {said: ec.message.errorsString}
    } catch (err) {
        return {said: String(err.message || err)}
    } finally {
        ec.message.clearAll()
    }
}

feature("past ten sign-ins of one user name in ten minutes the next is refused, and another name is not", {
    when() {
        ec.user.logoutUser()
        // the user name's ten attempts of this window, counted as the throttle counts them
        for (let i = 0; i < 10; i++)
            ec.service.sync().name(ACCOUNT + "record#Attempt").parameters({input: {key: "session:address:" + HELD, limit: 10,
                windowMillis: 600000}}).requireNewTransaction(true).call()
        return {held: signIn(HELD), free: signIn(FREE)}
    },
    then({held, free}) {
        held.said.includes("Wait before signing in again")
        !free.said.includes("Wait before signing in again")
    }
})

feature("an IPv6 client is counted by its network, as web protection counts it, and an IPv4 client by its address", {
    when() {
        const {clientNetwork} = ec.resource.script("component://framework/service/org/moqui/public/Account.js")
        const webProtection = "webapp-list/webapp[webroot]/web-protection@client-ipv6-prefix"
        const count = () => ["2001:db8:1:2::5", "2001:db8:1:2:a:b:c:d", "2001:db8:1:3::5"].map(clientNetwork)
        const standard = count()
        const wider = withConf(webProtection, "48", count)
        return {standard, wider, four: clientNetwork("203.0.113.9"), local: clientNetwork("::1"), none: clientNetwork(null)}
    },
    then({standard, wider, four, local, none}) {
        standard[0] == "2001:db8:1:2:0:0:0:0"
        standard[1] == standard[0]
        standard[2] != standard[0]
        wider[1] == "2001:db8:1:0:0:0:0:0"
        wider[2] == wider[0]
        four == "203.0.113.9"
        local == "0:0:0:0:0:0:0:0"
        none == ""
    }
})
