// A record with an encrypted field in a JSON answer (docs/security/Attack-Surface-Data.md, "Where a decrypted value goes"): the
// answer says whether the field is set, for a view's alias of it and in a list too, while the script that answers reads the value.
// A custom field limited to groups, found by its key or a view's alias, is answered to who sees it.
// Service REST and an agent's tools answer by the same rule: crates/moqui-core service/rest_tests.rs, crates/moqui-llm
// tools/lazy_tests.rs.
// Run: ./moq test framework --spec SecretAnswers
const SCREEN = "component://framework/test/screen/SecretAnswers.xml"
const fooId = "SECRET_ANSWER"
const FIELD = {
    customFieldId: fooId,
    entityName: "moqui.test.TestCustom",
    fieldKey: "severity",
    fieldTypeEnumId: "CftText",
    limitToGroups: "Y"
}
// each after what it refers to
const RECORDS = [
    ["moqui.test.Foo", "fooId", {fooId, fooText: "seen"}],
    ["moqui.test.TestSecret", "fooId", {fooId, secretText: "Lantern-5521"}],
    ["moqui.security.UserAccount", "userId", {userId: fooId, username: "secret.answer"}],
    ["moqui.entity.CustomField", "customFieldId", FIELD],
    ["moqui.test.TestCustom", "testId", {testId: fooId, customFields: {severity: "Lantern-high"}}]
]
const clear = () => {
    for (const [name, key] of RECORDS.toReversed()) ec.entity.find(name).condition(key, fooId).useCache(false).one()?.delete()
}
const answered = transition => String(ec.screen.makeTest().rootScreen(SCREEN).render(transition, {}, "get").output)

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        clear()
        for (const [name, , fields] of RECORDS) ec.entity.makeValue(name).setAll(fields).create()
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        clear()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a JSON answer with a whole record says only whether its encrypted field is set", {
    when() {
        const output = answered("records")
        return {output, answer: JSON.parse(output)}
    },
    then({output, answer}) {
        !output.includes("Lantern-5521")
        answer.length == 12
        answer.record.fooId == fooId
        answer.record.secretTextIsSet === true
        answer.viewed.length == 1
        answer.viewed[0].fooText == "seen"
        answer.viewed[0].secretTextIsSet === true
        !("secretText" in answer.record || "secretText" in answer.viewed[0])
    }
})

feature("a custom field limited to groups, by its key or a view's alias, is answered to who sees it alone", {
    when() {
        // john.doe administers the custom fields
        const seen = JSON.parse(answered("customFields"))
        ec.user.internalLoginUser("secret.answer")
        return {seen, unseen: JSON.parse(answered("customFields"))}
    },
    then({seen, unseen}) {
        seen.key == [{testId: fooId, "customFields.severity": "Lantern-high"}]
        seen.viewed == [{testId: fooId, severity: "Lantern-high"}]
        unseen == {key: [{testId: fooId}], viewed: [{testId: fooId}]}
    }
})
