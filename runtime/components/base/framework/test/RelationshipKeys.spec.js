// Regression coverage for lookups used by the entity screens and exports.
feature("the remote and the mapped enumeration have separate lookups", {
    expect() {
        const mapping = ec.entity.getEntityDefinition("moqui.service.message.SystemMessageEnumMap")
        const row = {systemMessageRemoteId: "remoteA", enumId: "codeB"}
        const remote = mapping.getRelationshipInfo("remote")
        const enumeration = mapping.getRelationshipInfo("enumeration")
        assert.equal(remote.relatedEntityName, "moqui.service.message.SystemMessageRemote")
        assert.equal(remote.getTargetParameterMap(row).systemMessageRemoteId, "remoteA")
        assert.equal(enumeration.relatedEntityName, "moqui.basic.Enumeration")
        assert.equal(enumeration.getTargetParameterMap(row).enumId, "codeB")
    }
})

feature("a deployment resolves the repository using its local gitRepositoryId", {
    expect() {
        const deployed = ec.entity.getEntityDefinition("moqui.server.DeployedComponent")
        const repository = deployed.getRelationshipInfo("gitRepository")
        assert.equal(repository.getTargetParameterMap({gitRepositoryId: "repo"}).repositoryId, "repo")
    }
})

feature("retained SQL history can still look up a user or action after the foreign keys are removed", {
    expect() {
        const audit = ec.entity.getEntityDefinition("moqui.database.DatabaseAudit")
        for (const field of ["userId", "actionEnumId"]) {
            const rel = audit.getRelationshipsInfo(false).find(r => r.keyMap[field])
            assert.equal(rel.type, "one-nofk")
        }
    }
})
