// OWASP ASVS 3.5.3 and 4.1.4 for the example's screens, which applications are copied from, as the framework's spec of the same
// name checks its own: a transition names the HTTP method it takes, so any other is a 405 before its actions run, and what a GET
// reaches (a transition of method get or any, and a page as it is loaded) names no service of a writing verb, runs no job and
// writes no record. Which method to name is in docs/dev/Practices-App-Dev.md. The component template's transitions are checked
// in a component made from it (crates/moqui/tests/cli/template.rs). What the reader cannot see is in the framework's
// test/TransitionReader.js.
//
// Run: ./moq test example --spec TransitionMethods
const {read, found, review} = ec.resource.script("component://framework/test/TransitionReader.js")
// a scan looked up in a list, a report read, and whether a user has a quick create turned off
const COMPUTES = ["resolve#GalleryScan", "run#Query", "offer#GalleryQuickCreate"]
// a name in the rows the page shows
const SAID = {"example/screen/Gallery/Report.xml": ["update#moqui.basic.Enumeration"]}
feature("v5.0.0-3.5.3 and v5.0.0-4.1.4: each transition of the example declares its method and a GET writes nothing", {
    when() {
        const made = read("x", `<screen><transition name="a"><actions/></transition>
            <transition name="b" method="get"><service-call name="a.BServices.save#File"/></transition></screen>`)
        return {screens: review(["example/screen"], SAID, COMPUTES), made: found(made, [])}
    },
    then({screens, made}) {
        screens.count > 130
        screens.undeclared.join("\n") == ""
        screens.unreviewed.join("\n") == ""
        // the controls
        made.undeclared.join() == "x#a"
        made.writing.join() == "x#b: save#File"
    },
})
