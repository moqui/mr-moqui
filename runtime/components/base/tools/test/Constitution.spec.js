// The instance's Constitution (docs/ai/Constitution.md; org.moqui.admin.ConstitutionServices): a store needs the hash the
// document was read at and the sealed ADMIN_CONSTITUTION_GLOBAL permission, and leaves the file as it was when refused;
// customize, edit and reset move the global document between the shipped default and the instance's own; the trusted
// reference origins are exact https origins; a rule's group and level, its notes and the groups are edits refused by
// rule; System › Constitution › Rules renders once in qvt and once in tui (it has a template of each), Edit once in
// qvt. Organization documents are Mantle's (mr-mantle test/party/Constitution.spec.js).
// Run: ./moq test tools --spec Constitution
const ADMIN = "org.moqui.admin.ConstitutionServices"
// a user in no group, the spec's own: the framework ships no such user (john.doe is in ADMIN)
const OUTSIDER = "spec.constitution.outsider"
const OUTSIDER_ID = "SPEC_CONSTITUTION_OUTSIDER"
const systemRoot = "component://tools/screen/System.xml"

function call(name, params) {
    const out = ec.service.sync().name(name).parameters(params || {}).call() || {}
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    return Object.assign({}, out, {errors})
}
function render(path, mode, params) {
    let test = ec.screen.makeTest().rootScreen(systemRoot).renderMode(mode)
    if (mode === "qvt") test = test.withStaticData()
    const str = test.render(path, Object.assign({lastStandalone: "-2"}, params || {}), null)
    const output = String(str.output || "")
    ec.message.clearErrors()
    return {errors: str.errorMessages.join(" | "), output}
}
const global = () => call(`${ADMIN}.get#Constitution`, {scope: "global", includeDocument: true, locale: "en"})

spec({
    stepwise: true,
    setupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        const row = ec.entity.makeValue("moqui.security.UserAccount")
        row.setFields({userId: OUTSIDER_ID, username: OUTSIDER, userFullName: "Spec Constitution Outsider"}, true, null, null)
        row.create()
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.UserAccount").condition("userId", OUTSIDER_ID).deleteAll()
        ec.artifactExecution.enableAuthz()
    },
    cleanup() { assert.ok(ec.user.internalLoginUser("john.doe")) },
})

feature("a store refuses a stale hash and a user without the sealed permission; the shipped document stays", {
    when() {
        const before = global()
        const retitled = call(`${ADMIN}.edit#ConstitutionDocument`, {documentText: before.documentText, operation: "setDocumentText",
            locale: "en", title: "Stale Rules"}).documentText
        const stale = call(`${ADMIN}.store#Constitution`, {documentText: retitled, expectedHash: "0".repeat(64)})
        ec.user.internalLoginUser(OUTSIDER)
        const outsider = call(`${ADMIN}.store#Constitution`, {documentText: retitled, expectedHash: before.globalHash})
        const outsiderReset = call(`${ADMIN}.create#ConstitutionCustomization`, {})
        logout()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        return {before, stale, outsider, outsiderReset, after: global()}
    },
    then({before, stale, outsider, outsiderReset, after}) {
        before.source == "shipped" && before.customized == "N" && before.canEdit == "Y"
        before.ruleCount == 13 && before.title == "Constitution"
        stale.errors.includes("changed since it was read")
        outsider.errors.includes("ADMIN_CONSTITUTION_GLOBAL")
        outsiderReset.errors.includes("ADMIN_CONSTITUTION_GLOBAL")
        after.source == "shipped" && after.customized == "N" && after.contentHash == before.contentHash
    }
})

feature("an account in no group reads nothing of the Constitution, not a reference of it either", {
    when() {
        const reads = {get: ["get#Constitution", {}], references: ["get#ConstitutionReferences", {}], snapshot: ["get#ConstitutionSnapshot", {runId: "NO_RUN"}],
            resolve: ["resolve#ConstitutionReference", {referenceId: "C01-R01"}], preview: ["preview#ConstitutionPrompt", {scope: "global"}]}
        const all = () => Object.fromEntries(Object.entries(reads).map(([key, [verb, params]]) => [key, call(`${ADMIN}.${verb}`, params)]))
        const inside = all()
        ec.user.internalLoginUser(OUTSIDER)
        const outside = all(), isOutside = ec.user.isOutsideAccount()
        logout()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        return {inside, outside, isOutside, isInside: !ec.user.isOutsideAccount()}
    },
    then({inside, outside, isOutside, isInside}) {
        isOutside && isInside
        inside.get.ruleCount == 13 && inside.references.ruleList.length == 13 && inside.preview.characters > 0
        inside.snapshot.errors.includes("NO_RUN") && !inside.resolve.errors
        Object.values(outside).every((out) => out.errors.includes("for the people of this organization"))
        !outside.get.ruleList && !outside.get.globalHash && !outside.references.ruleList && !outside.preview.promptText && !outside.resolve.allowed
    }
})

feature("customize, edit and reset move the global document between the instance's own and the shipped one", {
    when() {
        const customized = call(`${ADMIN}.create#ConstitutionCustomization`, {})
        const current = global()
        const added = call(`${ADMIN}.edit#ConstitutionDocument`, {documentText: current.documentText, operation: "addRule",
            title: "Leave the place better", description: "Clean up after yourself.", instructions: "Tidy what you touch."})
        const stored = call(`${ADMIN}.store#Constitution`, {documentText: added.documentText, expectedHash: current.globalHash})
        const edited = global()
        const badUrl = call(`${ADMIN}.edit#ConstitutionDocument`, {documentText: edited.documentText, operation: "addReference",
            ruleId: "C14", title: "Elsewhere", url: "https://untrusted.example/page"})
        const refused = call(`${ADMIN}.store#Constitution`, {documentText: badUrl.documentText, expectedHash: edited.globalHash})
        const preview = call(`${ADMIN}.preview#ConstitutionPrompt`, {scope: "global", locale: "es_MX"})
        // the section of an agent whose constitutionDomains is dev: the dev application notes and no other domain's
        const devPreview = call(`${ADMIN}.preview#ConstitutionPrompt`, {scope: "shipped", locale: "en", domains: "dev"})
        const reset = call(`${ADMIN}.reset#Constitution`, {expectedHash: global().globalHash})
        return {customized, added, stored, edited, refused, preview, devPreview, reset, after: global()}
    },
    then({customized, added, stored, edited, refused, preview, devPreview, reset, after}) {
        customized.errors == "" && added.newId == "C14" && stored.errors == ""
        edited.source == "instance" && edited.customized == "Y" && edited.ruleCount == 14
        edited.ruleList[13].ruleId == "C14" && edited.ruleList[13].title == "Leave the place better"
        refused.errors.includes("untrusted.example is not a trusted reference origin")
        preview.locale == "es_MX" && preview.promptText.includes("C14 — Leave the place better") && preview.fallbackList.length == 2
        preview.promptText.startsWith("## Constitución")
        preview.promptText.includes("\n### Igualdad y libre elección\n") && !preview.promptText.includes("\ndev: ")
        devPreview.promptText.includes("C02 — Protect free and informed choice. [hold]\n")
        devPreview.promptText.includes("\ndev: Run the build and tests before saying a change works.\n")
        !devPreview.promptText.includes("\nsales: ")
        reset.errors == ""
        after.source == "shipped" && after.customized == "N" && after.ruleCount == 13
    }
})

feature("a rule's group and level, its application notes and the groups are edits of the document, refused by rule", {
    when() {
        const doc = global().documentText
        const edit = (documentText, operation, params) => call(`${ADMIN}.edit#ConstitutionDocument`, Object.assign({documentText, operation}, params))
        const group = edit(doc, "addGroup", {locale: "en", title: "Agents' own"})
        const options = edit(group.documentText, "setRuleOptions", {ruleId: "C04", groupId: group.newId, enforcement: "hold"})
        const unknown = edit(options.documentText, "setRuleOptions", {ruleId: "C04", groupId: "G99"})
        const note = edit(options.documentText, "setApplication", {ruleId: "C04", domain: "support", locale: "en", text: "Answer an upset customer calmly."})
        const notDefault = edit(options.documentText, "setApplication", {ruleId: "C04", domain: "support", locale: "es", text: "Responde con calma."})
        const preview = call(`${ADMIN}.preview#ConstitutionPrompt`, {documentText: note.documentText, locale: "en", domains: "support"})
        const removed = edit(note.documentText, "removeGroup", {groupId: group.newId})
        // the Edit screen once, as an editor sees it: its rules with their group and level, the groups and a rule's notes
        const page = render("Constitution/Edit", "qvt", {ruleId: "C05"})
        return {group, options, unknown, note, notDefault, preview, removed, page}
    },
    then({group, options, unknown, note, notDefault, preview, removed, page}) {
        group.errors == "" && group.newId == "G01" && options.errors == "" && options.errorList.length == 0
        unknown.errors.includes("no group G99")
        note.errors == "" && notDefault.errors.includes("default locale")
        // a group the rule names where the rule before it is in another group is a heading again
        preview.promptText.includes("### Agents' own\n\nC04 — Meet distress without passing it on. [hold]\n")
        preview.promptText.includes("\nsupport: Answer an upset customer calmly.\n")
        removed.errors == "" && !JSON.parse(removed.documentText).rules.some((rule) => rule.group == group.newId)
        page.errors == ""
        page.output.includes("Group and level") && page.output.includes("Equal standing and choice")
        page.output.includes("Application notes of C05") && page.output.includes("Reproduce a reported bug")
    }
})

feature("the trusted origins take exact https origins with the revision they were read at", {
    when() {
        const policy = call(`${ADMIN}.get#ReferenceOrigins`, {})
        const wildcard = call(`${ADMIN}.store#ReferenceOrigins`, {origins: ["https://*.example.org"], expectedRevision: policy.revision})
        const added = call(`${ADMIN}.store#ReferenceOrigins`, {origins: policy.originList.concat(["https://Example.org/"]), expectedRevision: policy.revision})
        const stale = call(`${ADMIN}.store#ReferenceOrigins`, {origins: [], expectedRevision: policy.revision})
        const now = call(`${ADMIN}.get#ReferenceOrigins`, {})
        const restored = call(`${ADMIN}.store#ReferenceOrigins`, {origins: policy.originList, expectedRevision: now.revision})
        return {policy, wildcard, added, stale, now, restored}
    },
    then({policy, wildcard, added, stale, now, restored}) {
        policy.originList.length == 1 && policy.originList[0] == "https://grok-the-rock.org"
        wildcard.errors.includes("wildcards are not allowed")
        added.errors == "" && now.originList.includes("https://example.org")
        stale.errors.includes("changed since they were read")
        restored.errors == ""
    }
})

feature("System › Constitution › Rules renders the rules under their groups, with their levels, in qvt and in tui", {
    when() { return {qvt: render("Constitution/Rules", "qvt"), tui: render("Constitution/Rules", "tui")} },
    then({qvt, tui}) {
        qvt.errors == "" && tui.errors == ""
        qvt.output.includes("m-constitution-view") && qvt.output.includes("C13")
        // the view gets the groups and each rule's group and level, never the agent instructions
        qvt.output.includes("&quot;groupId&quot;:&quot;standing&quot;") && qvt.output.includes("&quot;enforcement&quot;:&quot;hold&quot;")
        !qvt.output.includes("&quot;instructions&quot;")
        tui.output.includes("C01 — ") && tui.output.includes("Equal standing and choice")
        tui.output.includes("C02 — Protect free and informed choice. [Hold]") && tui.output.includes("C01 — Meet every person as an equal. [Note]")
        tui.output.includes("Hold: An agent leaves an action that goes against this rule undone")
    }
})
