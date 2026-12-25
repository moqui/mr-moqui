// Dev AIDE's instance-wide settings (WorkspaceServices.set#Setting, plans/archive/design-dev-aide.md 16) are instance
// preferences (plans/archive/Data-Model-Review.md M4, #23): the InstancePreference row devaide.<name>, registered by
// data/DevAideSettingsData.xml, with who changed it and when, and read back over the conf by get#Roots; a name that is not
// a Dev AIDE setting is refused, and the instance settings' generic store refuses both (registered disabled), so
// set#Setting's tier and admin checks are the only way in.
// Run: ./moq test dev-aide --spec DevAideSettings
const PREFERENCE = "moqui.server.InstancePreference"
const KEY = "devaide.siteComponents"
const call = (verb, parameters) => {
    try {
        const out =
            ec.service
                .sync()
                .name("org.moqui.devaide.WorkspaceServices." + verb)
                .parameters(parameters || {})
                .call() || {}
        const errors = ec.message.getErrorsString()
        ec.message.clearErrors()
        return {out, errors}
    } catch (error) {
        ec.message.clearErrors()
        return {out: {}, errors: String(error.message)}
    }
}
const row = () => ec.entity.find(PREFERENCE).condition("settingKey", KEY).useCache(false).disableAuthz().one()
let kept = null

spec({
    setupSpec() {
        login("john.doe")
        kept = row()?.getMap() ?? null
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        try {
            ec.entity.find(PREFERENCE).condition("settingKey", KEY).deleteAll()
            if (kept) {
                const value = ec.entity.makeValue(PREFERENCE)
                value.setFields(kept, true, null, null)
                value.create()
            }
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    }
})

feature("set#Setting stores the site components as an instance preference that get#Roots reads", {
    when() {
        // a setting of the instance asks for a recent sign-in, after what is refused anyway
        signedInAgo(6)
        const asked = call("set#Setting", {settingName: "siteComponents", settingValue: "spec-stale"})
        const refused = row()?.preferenceValue
        signedInAgo(1)
        const set = call("set#Setting", {settingName: "siteComponents", settingValue: " spec-site, spec-other "})
        const stored = row()?.getMap()
        const roots = call("get#Roots")
        const unknown = call("set#Setting", {settingName: "noSuchSetting", settingValue: "x"})
        const generic = ["devaide.siteComponents", "devaide.networkGit"].map(settingKey =>
            ec.service
                .sync()
                .name("org.moqui.admin.ConfigurationServices.store#InstancePreference")
                .parameters({settingKey, value: settingKey.endsWith("Git") ? "Y" : "other", expectedRevision: "", reason: "spec"})
                .call()
        )
        ec.message.clearErrors()
        return {asked, refused, set, stored: stored, after: row()?.preferenceValue, roots, unknown, generic, user: ec.user.userId}
    },
    then({asked, refused, set, stored, after, roots, unknown, generic, user}) {
        asked.errors.includes("Confirm it is you") && refused != "spec-stale"
        set.errors == ""
        stored.preferenceValue == "spec-site, spec-other"
        stored.changedByUserId == user
        stored.changedDate != null
        roots.out.siteComponents.length == 2
        roots.out.siteComponents[0] == "spec-site"
        unknown.errors.includes("is not a Dev AIDE setting")
        generic.every(out => out.reasonCode == "NOT_REGISTERED")
        after == "spec-site, spec-other"
    }
})

feature("Settings names, for a root whose AGENTS.md is followed, the branch whose text that is", {
    when() {
        signedInAgo(1)
        const {out} = call("get#Roots", {instructions: true})
        const page = ec.screen.makeTest().rootScreen("component://dev-aide/screen/DevAide.xml").render("Settings", {}, null)
        return {
            git: out.gitAvailable,
            labels: out.roots.map(root => root.label),
            followed: out.roots.map(root => root.followed).filter(Boolean),
            information: out.roots.filter(root => root.instructionsTrusted === false).every(root => !root.followed),
            without: call("get#Roots").out.roots.some(root => root.followed),
            page: page.getOutput(),
            errors: page.getErrorMessages()
        }
    },
    then({git, labels, followed, information, without, page, errors}) {
        !git || followed.length > 0
        followed.every(({branch, there, review}) => (branch || review) && typeof there == "boolean")
        information
        !without
        errors.length == 0
        page.includes("Followed now")
        labels.every(label => page.includes(label))
        followed.every(({branch}) => !branch || page.includes(branch))
    }
})
