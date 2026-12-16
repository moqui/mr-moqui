// The ETL screens (screen/Tools/Etl.xml and Etl/): the JSON transitions Mapping.qvue and the grid's "Load into…" use
// (match, sample, save, read back, a write by GET refused), the Mappings, Run and terminal Mapping renders, and the
// Database › Connections and Settings screens. The services themselves are in framework/test (EtlServices) and
// crates/moqui-tools.
// Run: ./moq test tools --spec Etl
const tools = () => ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml")
const json = (r) => JSON.parse(String(r.output || "{}"))
// the spec's own file in dbresource://, written and removed with authorization set aside
const asSystem = (fn) => { const was = ec.artifactExecution.disableAuthz(); try { return fn() } finally { if (!was) ec.artifactExecution.enableAuthz() } }

spec({ setupSpec() { login("john.doe") } })

feature("a file mapping is matched, sampled with its errors, saved, listed and read back", {
    expect() {
        const steps = () => {
            const location = "dbresource://moqui/etl/spec-" + Date.now().toString(36) + ".csv"
            asSystem(() => ec.resource.getLocationReference(location).putText("Test Id,Test Number Integer\nETLSPEC1,12\nETLSPEC2,twelve\n"))
            const matched = json(tools().render("Etl/etlMatch", { columnsJson: JSON.stringify(["Test Id", "Test Number Integer"]),
                targetTypeEnumId: "EtltEntity", targetName: "moqui.test.TestEntity" }, "post"))
            const mapping = { description: "Etl spec", sourceTypeEnumId: "EtlsFile", sourceLocation: location, targetTypeEnumId: "EtltEntity",
                targetName: "moqui.test.TestEntity", loadModeEnumId: "EtllCreate",
                fields: (matched.matches || []).map((match) => ({ targetField: match.targetField, sourceColumn: match.column })) }
            const sample = json(tools().render("Etl/etlCheck", { mappingJson: JSON.stringify(mapping), maxRows: 200 }, "post"))
            const stored = json(tools().render("Etl/etlStore", { mappingJson: JSON.stringify(mapping) }, "post"))
            const readBack = json(tools().render("Etl/etlMapping", { mappingId: stored.mappingId }, "get"))
            const list = tools().render("Etl/Mappings", { term: "Etl spec" }, null)
            const tui = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").renderMode("tui").render("Etl/Mapping", { mappingId: stored.mappingId }, null)
            const badCron = json(tools().render("Etl/etlSchedule", { mappingId: stored.mappingId, cronExpression: "every day" }, "post"))
            const badJobs = asSystem(() => ec.entity.find("moqui.service.job.ServiceJobParameter").condition("parameterName", "mappingId").condition("parameterValue", stored.mappingId).count())
            const scheduled = json(tools().render("Etl/etlSchedule", { mappingId: stored.mappingId, cronExpression: "0 0 3 * * ?" }, "post"))
            const jobUsers = asSystem(() => scheduled.jobName ? ec.entity.find("moqui.service.job.ServiceJobUser").condition("jobName", scheduled.jobName).list().map((row) => row.userId) : [])
            const job = asSystem(() => scheduled.jobName ? ec.entity.find("moqui.service.job.ServiceJob").condition("jobName", scheduled.jobName).one() : null)
            if (scheduled.jobName) asSystem(() => { for (const name of ["ServiceJobUser", "ServiceJobParameter", "ServiceJob"]) ec.entity.find("moqui.service.job." + name).condition("jobName", scheduled.jobName).deleteAll() })
            const getStore = tools().render("Etl/etlStore", { mappingJson: JSON.stringify(mapping) }, "get").status
            const deleted = tools().render("Etl/Mappings/deleteMapping", { mappingId: stored.mappingId }, "post").status
            asSystem(() => ec.resource.getLocationReference(location).delete())
            return { matched, sample, stored, readBack, list, tui, getStore, deleted, scheduled, jobUsers, badCron, badJobs, job }
        }
        const out = steps()
        out.matched.errors == null
        out.matched.matches.map((match) => match.targetField).join(",") == "testId,testNumberInteger"
        out.sample.errors == null
        out.sample.rows.length == 2
        out.sample.rows[0].values.testNumberInteger == 12
        Object.keys(out.sample.rows[1].errors).length > 0
        out.stored.errors == null && !!out.stored.mappingId
        out.readBack.mapping.fields.length == 2
        out.list.status == 200 && String(out.list.output).includes("Etl spec")
        out.tui.status == 200 && String(out.tui.output).includes('"MappingFields"')
        out.getStore == 405
        out.deleted < 400
        out.scheduled.errors == null && !!out.scheduled.jobName
        out.jobUsers.join(",") == ec.user.userId
        out.job != null && out.job.paused == "N" && out.job.serviceName == "org.moqui.dev.EtlServices.run#EtlMapping"
        !!out.badCron.errors && out.badJobs == 0
    },
})

feature("a saved mapping's run done with no errors offers no rerun", {
    expect() {
        const steps = () => {
            const location = "dbresource://moqui/etl/spec-done-" + Date.now().toString(36) + ".csv"
            let mappingId = null, runId = null
            try {
                asSystem(() => ec.resource.getLocationReference(location).putText("Test Id\nETLSPECD" + Date.now().toString(36) + "\n"))
                const mapping = { description: "Etl spec done run", sourceTypeEnumId: "EtlsFile", sourceLocation: location, targetTypeEnumId: "EtltEntity",
                    targetName: "moqui.test.TestEntity", loadModeEnumId: "EtllCreate", fields: [{ targetField: "testId", sourceColumn: "Test Id" }] }
                mappingId = json(tools().render("Etl/etlStore", { mappingJson: JSON.stringify(mapping) }, "post")).mappingId
                let out = {}
                ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => {
                    out = ec.service.sync().name("org.moqui.dev.EtlServices.run#EtlMapping").parameters({ mappingId, wait: true }).call() || {}
                })
                ec.message.clearErrors()
                runId = out.runId
                const page = tools().render("Etl/Run", { runId }, null)
                return { out, status: page.status, text: String(page.output) }
            } finally {
                if (mappingId) tools().render("Etl/Mappings/deleteMapping", { mappingId }, "post")
                asSystem(() => {
                    if (runId) for (const name of ["EtlRunError", "EtlRun"]) ec.entity.find("moqui.etl." + name).condition("etlRunId", runId).deleteAll()
                    ec.entity.find("moqui.test.TestEntity").condition("testId", "like", "ETLSPECD%").deleteAll()
                    ec.resource.getLocationReference(location).delete()
                })
            }
        }
        const r = steps()
        r.out.statusId == "EtlrDone" && r.out.errorCount == 0
        r.status == 200
        r.text.includes("Done")
        !r.text.includes("Run again")
    },
})

feature("Database › Settings lists the database's settings, filtered by name", {
    expect() {
        const r = tools().render("Database/Settings", { nameFilter: "work_mem" }, null)
        r.status == 200
        r.errorMessages.length == 0
        String(r.output).includes("work_mem")
    },
})

feature("Database › Connections lists the connections, or reads Not available where it is not offered", {
    expect() {
        const r = tools().render("Database/Connections", {}, null)
        const out = String(r.output)
        r.status == 200
        r.errorMessages.length == 0
        // the server's gate decides which; exactly one of the two
        out.includes("External databases") != out.includes("Not available")
    },
})

feature("the mapping form is its qvue component", {
    expect() {
        const r = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").renderMode("qvue").render("Etl/Mapping", {}, null)
        r.status == 200
        r.errorMessages.length == 0
        String(r.output).includes("Test against another file")
    },
})

// SEC-TLS-103: another user's mapping is scheduled only by a holder of ADMIN_LOGIN_AS, as its owner's job and without
// making it the scheduler's; a job user row keeps who made it whatever an update passes
feature("another user's mapping is scheduled only with ADMIN_LOGIN_AS, and a job user's maker is kept on update", {
    when() {
        const from = new Date(Date.now() - 60000)
        asSystem(() => {
            const make = (entityName, fields) => { const row = ec.entity.makeValue(entityName); row.setFields(fields, true, null, null); row.create() }
            make("moqui.security.UserAccount", { userId: "ETLS_SCHEDULER", username: "etl.scheduler", userFullName: "ETL scheduler", disabled: "N" })
            make("moqui.security.UserGroup", { userGroupId: "ETLS_DBA", description: "ETL spec database admins" })
            make("moqui.security.UserGroupPermission", { userGroupId: "ETLS_DBA", userPermissionId: "DATABASE_ADMIN", fromDate: from })
            for (const userGroupId of ["ADMIN", "ETLS_DBA"]) make("moqui.security.UserGroupMember", { userGroupId, userId: "ETLS_SCHEDULER", fromDate: from })
        })
        const mapping = (description) => JSON.stringify({ description, sourceTypeEnumId: "EtlsFile", sourceLocation: "dbresource://moqui/etl/none.csv",
            targetTypeEnumId: "EtltEntity", targetName: "moqui.test.TestEntity", loadModeEnumId: "EtllCreate", fields: [{ targetField: "testId", sourceColumn: "Test Id" }] })
        const schedule = (mappingId) => json(tools().render("Etl/etlSchedule", { mappingId, cronExpression: "0 0 3 * * ?" }, "post"))
        const owners = (mappingId) => asSystem(() => String(ec.entity.find("moqui.etl.EtlMapping").condition("mappingId", mappingId).one().ownerUserId))
        const jobUsers = (jobName) => asSystem(() => jobName ? ec.entity.find("moqui.service.job.ServiceJobUser").condition("jobName", jobName).list().map((row) => row.userId + ":" + row.addedByUserId) : [])
        const drop = (jobName) => { if (jobName) asSystem(() => { for (const name of ["ServiceJobUser", "ServiceJobParameter", "ServiceJob"]) ec.entity.find("moqui.service.job." + name).condition("jobName", jobName).deleteAll() }) }
        // john.doe's mapping, which etl.scheduler (DATABASE_ADMIN, no ADMIN_LOGIN_AS) may not schedule
        const johns = json(tools().render("Etl/etlStore", { mappingJson: mapping("Etl spec johns") }, "post")).mappingId
        ec.user.internalLoginUser("etl.scheduler")
        const refused = schedule(johns)
        // etl.scheduler's mapping, which john.doe (ADMIN_LOGIN_AS) schedules as etl.scheduler's job
        const theirs = json(tools().render("Etl/etlStore", { mappingJson: mapping("Etl spec theirs") }, "post")).mappingId
        login("john.doe")
        const scheduled = schedule(theirs)
        const users = jobUsers(scheduled.jobName)
        // an update of the row that names another maker keeps the one it was made with
        if (scheduled.jobName) asSystem(() => ec.service.sync().name("update#moqui.service.job.ServiceJobUser").parameters({ jobName: scheduled.jobName,
            userId: "ETLS_SCHEDULER", addedByUserId: "ETLS_SCHEDULER", receiveNotifications: "N" }).call())
        ec.message.clearErrors()
        const updated = jobUsers(scheduled.jobName)
        const theirOwner = owners(theirs)
        drop(scheduled.jobName)
        return { refused, scheduled, users, updated, theirOwner }
    },
    then({ refused, scheduled, users, updated, theirOwner }) {
        String(refused.errors).includes("ADMIN_LOGIN_AS")
        refused.jobName == null
        scheduled.errors == null
        !!scheduled.jobName
        users.join(",") == "ETLS_SCHEDULER:EX_JOHN_DOE"
        theirOwner == "ETLS_SCHEDULER"
        updated.join(",") == "ETLS_SCHEDULER:EX_JOHN_DOE"
    },
})
