// The order Agent Code's client specs run in (moqui test-client agent-code), and the server they run against with
// --serve: agent-code with the users of AgentCodeClientFixtures.
suite(["AgentWsGate"], {
    server: { components: ["agent-code"], specs: ["AgentCodeClientFixtures"] },
})
