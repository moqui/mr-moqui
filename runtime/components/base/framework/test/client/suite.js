// The order the framework's client specs run in (moqui test-client framework), and the server they run against with
// --serve: the framework alone under the load test conf, which is the production conf (no foreign origin allowed) with
// the tarpits off, with the users test/ClientFixtures.spec.js makes (plans/archive/ClientTestHarness.md 6, 7, 8) and the
// MCP server with its OAuth on (for the proofs of test/proofs/V10OAuth, whose suite has the same server). The
// load run and the tarpit case are acceptance tests (test/acceptance/client). Sign-in codes are off, as the framework ships
// them: the server loads the add-on components of the checkout too, and one of them may turn the codes on.
suite(["SecurityAccess", "SecurityHeaders", "SecurityAuthn", "SecurityScreens", "SecurityRest", "SecurityDevice", "PageParametersPage"], {
    server: { components: ["framework"], specs: ["ClientFixtures"], conf: "conf/MoquiLoadTestConf.xml",
        properties: { moqui_conf__llm_facade__mcp__server_enabled: "true", moqui_conf__llm_facade__mcp__oauth_enabled: "true",
            moqui_conf__user_facade__password__sign_in_codes: "false" } },
})
