// The framework's compare specs (moqui test-client framework --compare --param java=URL): each step on a Moqui Java
// server and on MR Moqui, compared (docs/dev/JS-Test-Client.md#comparing-with-moqui-java). With --serve, the MR Moqui
// side is the framework with its seed and demo data (john.doe signs in on both).
suite(["Enumeration", "Uom"], {
    server: { components: ["framework"], specs: ["ClientFixtures"] },
})
