// The order the client specs run in (crates/moqui-host/tests/it/test_client.rs), and the server they run against with
// --serve: this component's Basics spec makes the fixtures (crates/moqui/tests/cli/test_client.rs). The served server
// keeps SSH closed unless its switch is named, so the Ssh spec's server.ssh is there (plans/archive/Runtime-Config.md §3.9).
suite(["Http", "Sessions", "WebSocket", "Ssh", "Load", "Skipped", "Served"], {
    server: {
        components: ["moqui-test-fixture"],
        specs: ["Basics"],
        properties: { moqui_conf__ssh_server__enabled: "true" },
    },
})
