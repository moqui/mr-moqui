// The framework's security proofs (moqui test-client framework --proofs --serve), filed by OWASP ASVS 5.0.0 requirement:
// docs/security/proofs/README.md. With --serve they run against the server test/client runs against, the framework
// alone under the load test conf (the production conf with the tarpits off) with the users of test/ClientFixtures.spec.js
// and the MCP server with its OAuth on (as test/client's suite has it, so the two share one server), and a stand-in for a
// malware scanner, which finds the EICAR test string (V5FileHandling);
// against any other server in the deployment profile. matrix is the responsibility matrix the run's summary
// (proofs.json, proofs.md) joins its results to, relative to this component's directory.
suite(["V1Encoding", "V2Validation", "V3WebFrontend", "V4ApiWebService", "V5FileHandling", "V6Authentication", "V7SessionManagement",
    "V8Authorization", "V9SelfContainedTokens", "V10OAuth", "V12SecureCommunication", "V13Configuration", "V14DataProtection", "V15SecureCoding",
    "V16Logging", "V17WebRTC"], {
    server: { components: ["framework"], specs: ["ClientFixtures"], conf: "conf/MoquiLoadTestConf.xml",
        properties: { moqui_conf__llm_facade__mcp__server_enabled: "true", moqui_conf__llm_facade__mcp__oauth_enabled: "true" }, scanner: true },
    matrix: "../../../../docs/security/proofs",
})
