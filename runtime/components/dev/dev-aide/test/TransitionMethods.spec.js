// OWASP ASVS 3.5.3 and 4.1.4 for Dev-AIDE's screens, as the framework's spec of the same name checks its own: a transition
// names the HTTP method it takes, so any other is a 405 before its actions run, and what a GET reaches (a transition of method
// get or any, and a page as it is loaded) names no service of a writing verb, runs no job and writes no record. Which method to
// name is in docs/dev/Practices-App-Dev.md. A service whose verb does not say that it only reads is in COMPUTES; the one that
// writes on a GET is in WRITES_ON_GET with why, and with it two pages that put a name together and call nothing by it.
// The controls: the reader finds an undeclared transition and a GET that writes, and each name below is still such a call. What
// it cannot see is in the framework's test/TransitionReader.js.
//
// Run: ./moq test dev-aide --spec TransitionMethods
const {read, found, review} = ec.resource.script("component://framework/test/TransitionReader.js")
const WRITES_ON_GET = {
    // the redirect back from a group server's sign-in: it writes only for the state startConnect kept for this user, once
    "dev-aide/screen/DevAide/Settings.xml#serverSignedIn": ["finish#Connect"],
    // names shown or compared, called by nothing: the heading of the service that is open, the key of a relationship
    "dev-aide/screen/DevAide/Implementation/Services/EditTui.xml": ["?#"],
    "dev-aide/screen/DevAide/TechnicalDesign/DataModel/EditTui.xml": ["?#"],
}
// a sketch drawn from its text, the DDL a change would run, and records written out as text
const COMPUTES = ["draw#HempSketch", "plan#EntityDdl", "export#Records"]
feature("v5.0.0-3.5.3 and v5.0.0-4.1.4: each Dev-AIDE transition declares its method and a GET writes nothing", {
    when() {
        const made = read("x", `<screen><transition name="a"><actions/></transition>
            <transition name="b" method="get"><service-call name="a.BServices.save#File"/></transition>
            <transition name="c" method="post"><service-call name="a.BServices.save#File"/></transition></screen>`)
        return {screens: review(["dev-aide/screen", "dev-aide/template"], WRITES_ON_GET, COMPUTES), made: found(made, COMPUTES)}
    },
    then({screens, made}) {
        screens.count > 450
        screens.undeclared.join("\n") == ""
        screens.unreviewed.join("\n") == ""
        screens.gone.join("\n") == ""
        // the controls
        made.undeclared.join() == "x#a"
        made.writing.join() == "x#b: save#File"
    },
})
