// Tools › SQL's terminal form (screen/Tools/SqlTui.xml): in the terminal the statements are the code component over
// the run form's hidden sql, so Run SQL and Ctrl+S post them. The first run opens the runner, which asks for a recent
// sign-in (docs/security/Recent-Auth.md): the page has the form for it, and the refused statement again after it. The run
// itself, read only and with changes confirmed, is crates/moqui-host/tests/it/tools_screens.rs (the plain page over HTTP).
// Run: ./moq test tools --spec SqlTui
const STATEMENT = "select 40 + 2 as answer"

spec({
    setupSpec() {
        login("john.doe")
    }
})

// the first node of the tree that matches, at any depth
function find(node, match) {
    if (!node || typeof node != "object") return null
    if (!Array.isArray(node) && match(node)) return node
    for (const value of Object.values(node)) {
        const found = find(value, match)
        if (found) return found
    }
    return null
}

feature("the terminal edits the statements in the code component, bound to the run form; a refused run asks and keeps them", {
    when() {
        const render = (path, parameters, method) => {
            const out = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").renderMode("tui").render(path, parameters, method)
            ec.message.clearErrors()
            return out
        }
        signedInAgo(10)
        render("SqlTui/run", {db: "group:transactional", sql: STATEMENT}, "post")
        const asked = String(render("SqlTui", {}, null).output || "")
        signedInAgo()
        const page = render("SqlTui", {}, null)
        const output = String(page.output || "")
        const tree = JSON.parse(output || "null")
        return {
            asked,
            page,
            output,
            editor: find(tree, node => node.t == "component" && node.id == "SqlText") || {},
            sqlField: find(tree, node => node.t == "field" && node.name == "sql") || {}
        }
    },
    then({asked, page, output, editor, sqlField}) {
        asked.includes("ConfirmSignInDialog") && asked.includes("Confirm it is you: sign in again")
        !output.includes("ConfirmSignInDialog") && !output.includes("Confirm it is you")
        editor.props.text == STATEMENT
        page.status == 200
        page.errorMessages.length == 0
        !/Error rendering|Exception in render/.test(output)
        editor.name == "code"
        editor.props.language == "sql"
        editor.props.form == "SqlOptions"
        editor.props.field == "sql"
        sqlField.w.kind == "hidden"
        output.includes("Run SQL")
    }
})
