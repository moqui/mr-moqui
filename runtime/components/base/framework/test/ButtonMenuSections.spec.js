// A section, section-iterate or section-include in a button-menu stands for the widgets it writes: each is an item of the menu,
// one that writes nothing leaves no item, and what a dialog's body holds is no item (mr-xml-screen.xsd button-menu). The
// terminal's items are crates/moqui-tui tests/keys.rs.
// Run: ./moq test framework --spec ButtonMenuSections
const ROOT = "component://framework/test/screen/ButtonMenuSections.xml"

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
    }
})

feature("each widget a section of a menu writes is an item of the menu", {
    where: [
        {mode: "html", open: "<li>"},
        {mode: "qvt", open: '<q-item class="m-button-menu-item">'}
    ],
    when({mode, open}) {
        const out = ec.screen.makeTest().rootScreen(ROOT).renderMode(mode).render("", {}, null)
        const text = String(out.output || "")
        return {text, items: text.split(open).slice(1)}
    },
    then({text, items}) {
        items.length == 4
        items[0].includes("Copy it")
        items[1].includes("Hold it") && items[1].includes("Inside Hold")
        items[2].includes("Void it") && !items[2].includes("Hold")
        items[3].includes("From the include")
        !text.includes("Never")
    }
})
