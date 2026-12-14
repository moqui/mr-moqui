// A sync or deployment can record several events at the same instant. Each has its own key.
// Run: ./moq test framework --spec EventHistory
const sync = "moqui.entity.sync.EntitySync"
const syncHistory = "moqui.entity.sync.EntitySyncHistory"
const deployment = "moqui.server.DeployedComponentHistory"
const entitySyncId = "SPEC_EVENT_SYNC"
const componentName = "spec-event-deploy"
function create(name, fields) {
    const row = ec.entity.makeValue(name)
    row.setFields(fields, true, null, null)
    row.create()
}

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        create(sync, {entitySyncId})
    },
    cleanupSpec() {
        ec.entity.find(syncHistory).condition({entitySyncId}).deleteAll()
        ec.entity.find(sync).condition({entitySyncId}).deleteAll()
        ec.entity.find(deployment).condition({componentName}).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("events sharing an owner and timestamp can be addressed separately", {
    when() {
        const date = ec.user.nowTimestamp
        for (const name of ["first", "second"]) {
            create(syncHistory, {entitySyncId, startDate: date, errorMessage: name})
            create(deployment, {componentName, historyDate: date, report: name})
        }
        return {
            syncs: ec.entity.find(syncHistory).condition({entitySyncId, startDate: date}).list(),
            deployments: ec.entity.find(deployment).condition({componentName, historyDate: date}).list()
        }
    },
    then({syncs, deployments}) {
        for (const [rows, key] of [[syncs, "entitySyncHistoryId"], [deployments, "deployedComponentHistoryId"]]) {
            assert.equal(rows.length, 2)
            assert(rows.get(0).get(key) && rows.get(1).get(key))
            assert.notEqual(rows.get(0).get(key), rows.get(1).get(key))
        }
    }
})
