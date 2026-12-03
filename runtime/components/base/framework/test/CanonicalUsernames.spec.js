// The UserAccountCanonicalUsername rule (Security.eecas.xml; plans/archive/Sealed-Secrets.md §3.6, S7b) as the server runs it:
// a seed load keeps two names of one form with no form on either, an update of such an account's other fields works,
// and a new name of that form is refused.
// Run: ./moq test framework --spec CanonicalUsernames
const ACCOUNT = "moqui.security.UserAccount"
const ids = ["SPEC_CANON_1", "SPEC_CANON_2"]
const one = userId => ec.entity.find(ACCOUNT).condition("userId", userId).useCache(false).disableAuthz().one()
const update = (userId, fields) => {
    const value = ec.entity.makeValue(ACCOUNT)
    value.setFields({userId, ...fields}, true, null, null)
    value.update()
}
const cleanUp = () => ec.entity.find(ACCOUNT).condition("userId", "in", ids).disableAuthz().deleteAll()

feature("two accounts a seed load gives one form keep none, and their other fields and their own names still write", {
    when() {
        ec.artifactExecution.disableAuthz()
        cleanUp()
        const location = "file:" + ec.factory.getRuntimePath() + "/tmp/SpecCanonicalSeed.xml"
        const file = ec.resource.getLocationReference(location)
        file.putText(`<entity-facade-xml type="seed">
            <moqui.security.UserAccount userId="SPEC_CANON_1" username="spec.canon.twin" userFullName="Twin one"/>
            <moqui.security.UserAccount userId="SPEC_CANON_2" username="Spec.Canon.Twin" userFullName="Twin two"/>
        </entity-facade-xml>`)
        ec.entity.makeDataLoader().location(location).load()
        file.delete()
        const out = {forms: ids.map(id => one(id).canonicalUsername)}
        const errors = []
        const attempt = (label, action) => {
            try {
                action()
            } catch (err) {
                errors.push(label + ": " + (err.message || err))
            }
            if (ec.message.hasError()) {
                errors.push(label + ": " + ec.message.errorsString)
                ec.message.clearErrors()
            }
        }
        // what a sign-in, a lock and an administrator write on such an account
        attempt("failed count", () => update("SPEC_CANON_1", {successiveFailedLogins: 0, hasLoggedOut: "N"}))
        attempt("disable", () => update("SPEC_CANON_2", {disabled: "Y"}))
        attempt("own name again", () => update("SPEC_CANON_1", {username: "spec.canon.twin", userFullName: "Twin 1"}))
        let refused = ""
        try {
            const value = ec.entity.makeValue(ACCOUNT)
            value.setFields({userId: "SPEC_CANON_3", username: "SPEC.CANON.TWIN"}, true, null, null)
            value.create()
        } catch (err) {
            refused = String(err.message || err)
        }
        if (ec.message.hasError()) {
            refused += ec.message.errorsString
            ec.message.clearErrors()
        }
        out.errors = errors
        out.refused = refused
        out.third = ec.entity.find(ACCOUNT).condition("userId", "SPEC_CANON_3").disableAuthz().count()
        out.after = ids.map(id => one(id).canonicalUsername)
        out.disabled = one("SPEC_CANON_2").disabled
        out.fullName = one("SPEC_CANON_1").userFullName
        cleanUp()
        return out
    },
    then({forms, errors, refused, third, after, disabled, fullName}) {
        forms[0] == null && forms[1] == null
        errors.length == 0
        after[0] == null && after[1] == null
        disabled == "Y"
        fullName == "Twin 1"
        refused.includes("taken")
        third == 0
    }
})

feature("no write sets an account's canonical form to another name's, so a sign-in by that name never finds it", {
    when() {
        ec.artifactExecution.disableAuthz()
        cleanUp()
        const value = ec.entity.makeValue(ACCOUNT)
        value.setFields({userId: "SPEC_CANON_1", username: "spec.canon.mine"}, true, null, null)
        value.create()
        const take = action => {
            let refused = ""
            try {
                action()
            } catch (err) {
                refused = String(err.message || err)
            }
            if (ec.message.hasError()) {
                refused += ec.message.errorsString
                ec.message.clearErrors()
            }
            return refused
        }
        const out = {}
        // the entity's update service, as a screen or script calls it
        out.generic = take(() => ec.service.sync().name("update#" + ACCOUNT)
            .parameters({userId: "SPEC_CANON_1", canonicalUsername: "spec.canon.admin"}).call())
        // a direct write of the form alone
        out.direct = take(() => update("SPEC_CANON_1", {canonicalUsername: "spec.canon.admin"}))
        out.form = one("SPEC_CANON_1").canonicalUsername
        out.holders = ec.entity.find(ACCOUNT).condition("canonicalUsername", "spec.canon.admin").disableAuthz().count()
        // the form of the account's own username, and none, still write (the framework's fill and clear)
        out.own = take(() => update("SPEC_CANON_1", {canonicalUsername: "spec.canon.mine"}))
        out.cleared = take(() => update("SPEC_CANON_1", {canonicalUsername: null}))
        cleanUp()
        return out
    },
    then({generic, direct, form, holders, own, cleared}) {
        generic.includes("canonicalUsername")
        direct.includes("canonicalUsername")
        form == "spec.canon.mine"
        holders == 0
        own == ""
        cleared == ""
    }
})
