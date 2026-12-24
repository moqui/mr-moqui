// ASVS 15.4.2: the entity-auto update reads the status it checks under a row lock it holds until it writes
// (crates/moqui-core/src/service/status_check.rs), so of two changes at once the second is checked against the status the
// first left. The entity is one with a status flow in the framework's own data. The same rule for an entity that names
// its flow, one thread at a time, is in crates/moqui-core/src/service/call_tests.rs.
// Run: ./moq test framework --spec StatusChangeOnce
const ID = "STATUS_ONCE_SPEC"
const ENTITY = "moqui.service.message.SystemMessage"

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue(ENTITY).setAll({systemMessageId: ID, statusId: "SmsgProduced", isOutgoing: "Y"}).createOrUpdate()
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.entity.find(ENTITY).condition("systemMessageId", ID).deleteAll()
    }
})

feature("of two status changes at once from one status, the second is checked against the first's", {
    when() {
        const said = parallel(2, (n, args) => {
            ec.artifactExecution.disableAuthz()
            // the first keeps its change open while the second comes; a cancelled message is not sent
            sleep(n * 100)
            let refused = ""
            try {
                // the second in a transaction of its own, which its refusal rolls back
                ec.service.sync().name("update#" + args.entity).requireNewTransaction(n === 1)
                    .parameters({systemMessageId: args.id, statusId: ["SmsgCancelled", "SmsgSent"][n]}).call()
                refused = ec.message.getErrorsString() || ""
            } catch (error) {
                refused = String(error.message || error)
            }
            ec.message.clearAll()
            if (n === 0) sleep(300)
            return refused
        }, {id: ID, entity: ENTITY})
        ec.artifactExecution.disableAuthz()
        return {said, statusId: ec.entity.find(ENTITY).condition("systemMessageId", ID).one().statusId}
    },
    then({said, statusId}) {
        said[0] == ""
        said[1].includes("not allowed")
        statusId == "SmsgCancelled"
    }
})
