// The report model's keys and extensions (plans/archive/data-model-review/Framework-Content.md 2.5, 2.7, 6.5): a definition's
// owner and a version's author under their model names, a report schedule's facts in its moqui.report.ReportSchedule
// (not on the legacy ScreenScheduled), a recipient row naming a user or a group, and one notification row for a rule,
// contact and group, a second refused by the unique index.
// Run: ./moq test framework --spec ReportKeys
const R = "org.moqui.report.ReportServices."
const ID = "report-keys-board"
let scheduleId = null

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const one = (entityName, fields) => sys(() => ec.entity.find(entityName).condition(fields).useCache(false).one())
function make(entityName, fields) {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
function removeData() {
    sys(() => {
        const schedules = Array.from(
            ec.entity.find("moqui.report.ReportSchedule").condition("reportDefinitionId", ID).useCache(false).list()
        ).map(row => row.screenScheduledId)
        for (const screenScheduledId of schedules)
            for (const entityName of [
                "moqui.report.ReportScheduleRecipient",
                "moqui.screen.ScreenScheduledLock",
                "moqui.report.ReportSchedule",
                "moqui.screen.ScreenScheduled"
            ])
                ec.entity.find(entityName).condition({screenScheduledId}).deleteAll()
        for (const entityName of [
            "moqui.report.AlertNotification",
            "moqui.report.ReportDefinitionReference",
            "moqui.report.ReportDefinitionVersion",
            "moqui.report.ReportDefinition"
        ])
            ec.entity
                .find(entityName)
                .condition("definitionId", "in", [ID, ID + "-rule"])
                .deleteAll()
    })
}

spec({
    stepwise: true,
    setupSpec() {
        login("john.doe")
        removeData()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        removeData()
    }
})

feature("a saved definition names its owner, and each version its author, as user ids", {
    when() {
        const saved = call(R + "save#Definition", {
            definition: {id: ID, type: "dashboard", title: "Report keys board", body: {panels: {}}}
        })
        return {
            saved,
            row: one("moqui.report.ReportDefinition", {definitionId: ID}),
            version: one("moqui.report.ReportDefinitionVersion", {definitionId: ID, versionNumber: 1}),
            answered: call(R + "versions#Definition", {definitionId: ID}).versions || []
        }
    },
    then({saved, row, version, answered}) {
        saved.error === undefined
        row.ownerUserId == ec.user.userId
        version.createdByUserId == ec.user.userId
        version.createdDate != null
        // the versions service keeps its answer's names
        answered[0].changedBy == ec.user.userId
    }
})

feature("a report schedule keeps its report facts on its ReportSchedule, and a pause on its ScreenScheduled", {
    when() {
        const created = call(R + "create#Schedule", {
            definitionId: ID,
            cronExpression: "0 0 6 ? * MON",
            renderMode: "csv",
            emailTemplateId: "DASHBOARD_REPORT"
        })
        scheduleId = String(created.screenScheduledId || "_NA_")
        const screen = one("moqui.screen.ScreenScheduled", {screenScheduledId: scheduleId})
        const report = one("moqui.report.ReportSchedule", {screenScheduledId: scheduleId})
        const listed = Array.from(call(R + "list#Schedules", {screenScheduledId: scheduleId}).schedules || [])
        call(R + "pause#Schedule", {screenScheduledId: scheduleId, paused: true})
        return {
            screen: screen?.getMap() || {},
            report: report?.getMap() || {},
            listed,
            paused: one("moqui.screen.ScreenScheduled", {screenScheduledId: scheduleId})?.paused,
            revision: one("moqui.report.ReportSchedule", {screenScheduledId: scheduleId})?.versionNumber
        }
    },
    then({screen, report, listed, paused, revision}) {
        screen.cronExpression == "0 0 6 ? * MON"
        !("reportDefinitionId" in screen) && !("reportOwnerUserId" in screen) && !("versionNumber" in screen)
        report.reportDefinitionId == ID
        report.reportOwnerUserId == ec.user.userId
        listed.length == 1 && listed[0].definitionId == ID
        paused == "Y"
        Number(revision) == 1
    }
})

feature("a schedule's recipient rows name a user or a group under a sequenced id", {
    when() {
        sys(() => {
            for (const fields of [{userId: "EX_JOHN_DOE"}, {userGroupId: "ADMIN"}])
                make(
                    "moqui.report.ReportScheduleRecipient",
                    Object.assign(
                        {
                            reportScheduleRecipientId: ec.entity.sequencedIdPrimary("moqui.report.ReportScheduleRecipient"),
                            screenScheduledId: scheduleId
                        },
                        fields
                    )
                )
        })
        const listed = Array.from(call(R + "list#Schedules", {screenScheduledId: scheduleId}).schedules || [])[0] || {}
        return {
            users: Array.from(listed.recipientUserIds || []),
            groups: Array.from(listed.recipientGroupIds || []),
            rows: sys(() =>
                ec.entity.find("moqui.report.ReportScheduleRecipient").condition("screenScheduledId", scheduleId).count()
            )
        }
    },
    then({users, groups, rows}) {
        rows == 2
        users.includes("EX_JOHN_DOE")
        groups.includes("ADMIN")
    }
})

feature("an alert rule has one notification row for a contact and group: a second is refused", {
    when() {
        let second = ""
        sys(() => {
            make("moqui.report.ReportDefinition", {
                definitionId: ID + "-rule",
                definitionType: "alert",
                title: "Report keys rule",
                bodyJson: "{}",
                ownerUserId: ec.user.userId,
                versionNumber: 1
            })
            const fields = {definitionId: ID + "-rule", contactId: "c", groupId: "g"}
            make("moqui.report.AlertNotification", Object.assign({alertNotificationId: "RK_NOTIFY_1"}, fields))
            try {
                ec.transaction.runRequireNew(10, "spec twin notification", () =>
                    make("moqui.report.AlertNotification", Object.assign({alertNotificationId: "RK_NOTIFY_2"}, fields))
                )
            } catch (error) {
                second = String(error.message)
            }
        })
        ec.message.clearErrors()
        return {
            second,
            rows: sys(() =>
                ec.entity
                    .find("moqui.report.AlertNotification")
                    .condition("definitionId", ID + "-rule")
                    .count()
            )
        }
    },
    then({second, rows}) {
        second != ""
        rows == 1
    }
})
