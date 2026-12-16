// The script host binds the bytes to one action, even when a second action uses identical content.
spec({
    setup() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
})

feature("the original survives replacement and trash cleanup, with independent uses and retention", {
    when() {
        const location = "dbresource://spec/protected/original.bin"
        const file = ec.resource.getLocationReference(location)
        const original = new Uint8Array([0, 255, 128, 1])
        file.putBytes(original)
        // A read finds the relying record, so both records are there.
        for (const testId of ["PC_CLAIM", "PC_INVOICE"]) {
            ec.entity.makeValue("moqui.test.TestEntity").setAll({testId}).createOrUpdate()
        }
        const first = {recordEntityName: "moqui.test.TestEntity", recordId: "PC_CLAIM", purpose: "claim",
            audience: "reviewer", retainUntilDate: new Date(1000)}
        const second = {...first, recordId: "PC_INVOICE", purpose: "issue", audience: "customer"}
        const a = ec.resource.protectContent(file.openStream().readAllBytes(), first)
        const b = ec.resource.protectContent(original, second)
        file.putText("replacement")
        file.delete()
        const rejected = action => {
            try { action() } catch (e) { return true }
            return false
        }
        const read = (v, use) => ec.resource.digestBytes(ec.resource.readProtectedContent(v.contentUseId, use))
        const denied = ["recordEntityName", "recordId", "purpose", "audience"].every(k => rejected(() => read(a, {...first, [k]: "another"})))
        const saved = read(a, first)
        ec.resource.releaseProtectedContent(a.contentUseId, first)
        const gone = rejected(() => read(a, first))
        const kept = read(b, second)
        ec.resource.releaseProtectedContent(b.contentUseId, second)
        const retained = ec.resource.protectContent(original, {...first, retainUntilDate: new Date(Date.now() + 86400000)})
        const refused = rejected(() => ec.resource.releaseProtectedContent(retained.contentUseId, first))
        return {a, b, denied, saved, gone, kept, refused, hash: ec.resource.digestBytes(original)}
    },
    then({a, b, denied, saved, gone, kept, refused, hash}) {
        a.contentUseId != b.contentUseId && a.contentHash == hash && b.contentHash == hash
        denied && gone && refused
        saved == hash && kept == hash
    }
})
