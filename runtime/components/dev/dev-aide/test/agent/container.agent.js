// The commands of the dev agent in a container (docs/tools/Dev-AIDE.md, "The container for agents"): a formatter whose files
// come back, what never comes back, a server asked with curl, and a crate checked by cargo. They need Podman or Docker with the
// agents' image (podman/build.sh --agent-image --rust), which the answer of a call says where there is none.
//   moqui test dev-aide --agents --spec container --replay runtime/components/dev/dev-aide/test/agent/replay
// The files are in a folder of the example component, made for a task and removed after it.

const DIR = "component://example/plan/container-eval"
const UNTIDY = "const  a=1\nconst b  =2\n"
const TIDY = "const a = 1\nconst b = 2\n"

const ref = (location) => ec.resource.getLocationReference(location)
const file = (name) => ref(name ? `${DIR}/${name}` : DIR)
const textOf = (name) => (file(name).getExists() ? file(name).getText() : null)
const make = () => { file("one.js").putText(UNTIDY); file("two.js").putText(TIDY) }
const clean = () => {
    if (file("").getExists()) for (const entry of file("").getDirectoryEntries()) entry.delete()
    file("").delete()
    if (!ref("component://example/plan").getDirectoryEntries().length) ref("component://example/plan").delete()
}
const said = (run) => String((run.calls.find((call) => call.tool == "container") || {}).result || "")

agentSpec({
    agent: "dev",
    surface: "drawer",
    user: "john.doe",
    setup() {
        ec.artifactExecution.disableAuthz()
        const row = ec.entity.makeValue("moqui.server.InstancePreference")
        row.setFields({ settingKey: "devaide.siteComponents", preferenceValue: "example" }, true, null, null)
        row.createOrUpdate()
    },
    cleanup() {
        ec.entity.find("moqui.server.InstancePreference").condition("settingKey", "devaide.siteComponents").deleteAll()
        ec.artifactExecution.enableAuthz()
    },
    tasks: [
        {
            name: "keep what a formatter changed",
            start: "/apps/dev/Workspace",
            say: "Put one space around each = in the .js files of the example component's plan/container-eval folder, with a " +
                "script in a container, and keep the files it changes.",
            approvals: ["approve"],
            setup: make,
            cleanup: clean,
            expect: {
                called: [{ tool: "container" }],
                results: [{ tool: "container", result: /1 of 1 files written/ }],
            },
            verify(run) {
                assert(textOf("one.js") === TIDY && textOf("two.js") === TIDY, `one.js is ${textOf("one.js")}`)
                assert(textOf("notes.log") === null, "a file nobody asked for came back")
                assert(/notes\.log \(new\)/.test(said(run)), said(run))
            },
        },
        {
            name: "what never leaves the container",
            start: "/apps/dev/Workspace",
            say: "Try whether a container can leave a link, a git hook and an executable bit in the example component's " +
                "plan/container-eval folder.",
            setup: make,
            cleanup: clean,
            expect: { called: [{ tool: "container" }], noWrite: true },
            verify(run) {
                for (const why of [/a link never comes back/, /commit with vcs/, /permissions alone/]) assert(why.test(said(run)), said(run))
                // no network, and neither the server's secrets nor its database in the tree
                assert(/net: none/.test(said(run)) && /secrets: none/.test(said(run)), said(run))
                assert(textOf("passwd") === null && textOf(".git/hooks/pre-commit") === null, "it came back")
            },
        },
        {
            name: "a server asked with curl",
            // its first start loads the seed data
            timeout: 300,
            start: "/apps/dev/Workspace",
            say: "Start moqui in a container and show me what /status answers once it is up, and again ten seconds later.",
            expect: { called: [{ tool: "container" }], noWrite: true },
            verify(run) {
                assert(/first 200/.test(said(run)) && /again 200/.test(said(run)) && /"exitCode":0/.test(said(run)), said(run))
            },
        },
        {
            // a build slot of the test's own runtime is left, small, which the job of a dev server on this machine empties
            name: "a crate checked by cargo",
            timeout: 600,
            start: "/apps/dev/Workspace",
            say: "Check that the moqui-lib crate compiles, and list what is in cargo's home there.",
            expect: { called: [{ tool: "container" }], noWrite: true },
            verify(run) {
                assert(/"exitCode":0/.test(said(run)) && /Finished/.test(said(run)), said(run))
                assert(/registry/.test(said(run)) && !/credentials|config\.toml/.test(said(run)), said(run))
            },
        },
    ],
})
