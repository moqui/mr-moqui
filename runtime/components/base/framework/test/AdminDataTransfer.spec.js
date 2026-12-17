// Business data transfer, org.moqui.admin.DataTransferServices (mr-boss plan/impl-admin.md P15; design-admin §11.1, §14
// "Import/export target", §15.3 "Import preview/retry" and "Independent failure"): an import is dispatched only by a
// registration (a request names a target's id, and no service, entity or field the registration does not name; a
// registration without its contract is left out; an owner's service runs as the caller); a file that is not text, or has a
// column named like a secret, is refused whole; a batch is read by who staged it and those its target admits; a stale
// preview is refused; an identical retry answers the first result and changed content under its key is refused; each row is
// on its own, and only failed rows are retried: an applied row is never applied again; and what the administration screens
// read of an import (find#ImportRuns, get#ImportDetail; plans/archive/Admin-Screens-Down.md A5) is the same answers put together:
// the run with its counts as text and its owner's key, the import's rows as text, a retry there only with
// ADMIN_TRANSFER_RUN. The target is the framework's own, message translations, whose rows are saved by
// store#LocalizedMessage's rules. A column naming a permission is shown only to a holder and cleared from a row's staged values
// once it is applied (IronStone People P25 review: an employee import's salary), here on a spec-local copy of that target.
// Run: ./moq test framework --spec AdminDataTransfer
const T = "org.moqui.admin.DataTransferServices."
const TARGET = "messageTranslations"
const MESSAGE = "moqui.basic.LocalizedMessage"
const NOOP = "org.moqui.impl.BasicServices.noop"
const users = {
    run: "SPEC_DT_RUN",
    other: "SPEC_DT_OTHER",
    view: "SPEC_DT_VIEW",
    settings: "SPEC_DT_SETTINGS",
    none: "SPEC_DT_NONE"
}
const groups = {run: "SPEC_DT_RUNNERS", view: "SPEC_DT_VIEWERS", settings: "SPEC_DT_SETTERS"}

const find = (entityName, conditions = {}) => ec.entity.find(entityName).condition(conditions).disableAuthz()
const one = (entityName, conditions) => find(entityName, conditions).one()
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
function as(userId, action) {
    ec.user.internalLoginUser(userId.toLowerCase().replace(/_/g, "."))
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
}
function invoke(name, parameters = {}) {
    try {
        const result = ec.service.sync().name(name).parameters(parameters).call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}
const has = (value, pattern) => pattern.test(String(value ?? ""))
const step = (verb, parameters) => invoke(T + verb, Object.assign({targetId: TARGET}, parameters))
const translation = (original, locale) => one(MESSAGE, {original, locale})?.localized ?? null
const audits = original =>
    Number(
        find("moqui.entity.EntityAuditLog", {
            changedEntityName: MESSAGE,
            changedFieldName: "localized",
            pkPrimaryValue: original
        }).count()
    )
const rowOf = (out, itemSeqId) => Array.from(out.importRows || []).find(row => Number(row.itemSeqId) === itemSeqId)
const resultOf = (out, itemSeqId) => Array.from(out.resultList || []).find(row => Number(row.itemSeqId) === itemSeqId)

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const [key, userId] of Object.entries(users))
            make("moqui.security.UserAccount", {
                userId,
                username: userId.toLowerCase().replace(/_/g, "."),
                userFullName: "Spec transfer " + key
            })
        for (const [key, userGroupId] of Object.entries(groups))
            make("moqui.security.UserGroup", {userGroupId, description: "Spec transfer " + key})
        const grant = (userGroupId, permissions) =>
            permissions.forEach(userPermissionId =>
                make("moqui.security.UserGroupPermission", {userGroupId, userPermissionId, fromDate: 0})
            )
        grant(groups.run, ["ADMIN_TRANSFER_VIEW", "ADMIN_TRANSFER_RUN", "ADMIN_SETTINGS_VIEW", "ADMIN_SETTINGS_MANAGE"])
        grant(groups.view, ["ADMIN_TRANSFER_VIEW", "ADMIN_SETTINGS_VIEW"])
        // the owner's permission without the transfer permission the registration asks for besides
        grant(groups.settings, ["ADMIN_SETTINGS_VIEW", "ADMIN_SETTINGS_MANAGE"])
        for (const key of Object.keys(groups))
            make("moqui.security.UserGroupMember", {userGroupId: groups[key], userId: users[key], fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: groups.run, userId: users.other, fromDate: 0})
        // a registration naming services without the row contract is left out: nothing is ever called for it
        make("moqui.server.TransferTarget", {
            transferTargetId: "specDtNoContract",
            direction: "import",
            targetMode: "rows",
            title: "Spec target without a contract",
            columnsJson: '[{"name":"original","label":"Original"}]',
            validateRowService: NOOP,
            applyRowService: NOOP
        })
        make(MESSAGE, {original: "Spec transfer greeting", locale: "es", localized: "Saludo antiguo"})
        // the translation target with its translation restricted to a holder of ADMIN_SETTINGS_MANAGE
        make("moqui.server.TransferTarget", {
            transferTargetId: "specDtRestricted",
            direction: "import",
            targetMode: "rows",
            title: "Spec restricted translations",
            columnsJson:
                '[{"name":"original","label":"Original","required":true},{"name":"locale","label":"Locale","required":true},' +
                '{"name":"localized","label":"Translation","required":true,"permission":"ADMIN_SETTINGS_MANAGE"}]',
            keyFields: "original,locale",
            validateRowService: "org.moqui.admin.ConfigurationServices.validate#MessageTranslationRow",
            applyRowService: "org.moqui.admin.ConfigurationServices.apply#MessageTranslationRow",
            importPermission: "ADMIN_TRANSFER_RUN,ADMIN_SETTINGS_MANAGE",
            viewPermission: "ADMIN_TRANSFER_VIEW,ADMIN_SETTINGS_VIEW"
        })
    },
    cleanupSpec() {
        ec.message.clearErrors()
        ec.artifactExecution.disableAuthz()
    }
})

feature("an import is dispatched only by a registration, as the caller, and a file that may not be read is refused whole", {
    when() {
        const out = (context.out = {})
        const good = "original,locale,localized\nSpec transfer hello,es,Hola\n"
        out.run = as(users.run, () => ({
            targets: invoke(T + "find#ImportTargets"),
            target: invoke(T + "get#ImportTarget", {targetId: TARGET}),
            unknown: invoke(T + "stage#Import", {targetId: "constructor", sourceText: good}),
            noContract: invoke(T + "stage#Import", {targetId: "specDtNoContract", sourceText: good}),
            direct: invoke(T + "call#TargetService", {
                targetId: TARGET,
                step: "applyRow",
                serviceName: NOOP,
                stepParameters: {
                    targetId: TARGET,
                    rowValues: {original: "Spec transfer direct", locale: "es"},
                    operationKey: "spec-dt-direct"
                }
            }),
            unknownStep: invoke(T + "call#TargetService", {targetId: TARGET, step: "constructor", stepParameters: {}}),
            secret: step("stage#Import", {sourceText: "original,locale,localized,User Password\nA,es,B,hunter2\n"}),
            token: step("stage#Import", {sourceText: "original,locale,localized,apiToken\nA,es,B,t-1\n"}),
            binary: step("stage#Import", {sourceText: "original,locale\n\u0000PK,es\n"}),
            headerOnly: step("stage#Import", {sourceText: "original,locale,localized\n"}),
            scoped: step("stage#Import", {sourceText: good, organizationPartyId: "SPEC_DT_ORG"}),
            staged: step("stage#Import", {
                sourceText: "Original,Locale,Translation,Entity\nSpec transfer hello,es,Hola,moqui.security.UserAccount\n",
                // names a request may carry that are never read: the registration alone says what is called
                serviceName: NOOP,
                applyRowService: NOOP,
                entityName: "moqui.security.UserAccount"
            })
        }))
        out.mapUnregistered = as(users.run, () =>
            step("configure#Import", {
                operationKey: out.run.staged.operationKey,
                mappingRevision: out.run.staged.mappingRevision,
                mapping: {Entity: "userId"}
            })
        )
        out.mapInherited = as(users.run, () =>
            step("configure#Import", {
                operationKey: out.run.staged.operationKey,
                mappingRevision: out.run.staged.mappingRevision,
                defaults: {constructor: "x"}
            })
        )
        // the owner's permission alone, and the transfer permission alone, stage nothing
        out.settings = as(users.settings, () => step("stage#Import", {sourceText: good}))
        out.view = as(users.view, () => ({
            stage: step("stage#Import", {sourceText: good}),
            read: step("get#Transfer", {operationKey: out.run.staged.operationKey}),
            report: step("get#ImportReport", {operationKey: out.run.staged.operationKey}),
            change: step("configure#Import", {
                operationKey: out.run.staged.operationKey,
                mappingRevision: out.run.staged.mappingRevision,
                mapping: {}
            }),
            list: invoke(T + "find#Transfers", {targetId: TARGET}),
            runs: invoke(T + "find#ImportRuns", {targetId: TARGET})
        }))
        // another holder of every permission reads it, and applies nothing of it: each row is its importer's own
        out.other = as(users.other, () => ({
            read: step("get#Transfer", {operationKey: out.run.staged.operationKey}),
            validate: step("validate#Import", {
                operationKey: out.run.staged.operationKey,
                mappingRevision: out.run.staged.mappingRevision
            })
        }))
        out.none = as(users.none, () => ({
            targets: invoke(T + "find#ImportTargets"),
            list: invoke(T + "find#Transfers"),
            read: step("get#Transfer", {operationKey: out.run.staged.operationKey}),
            report: step("get#ImportReport", {operationKey: out.run.staged.operationKey}),
            item: invoke(T + "apply#TransferItem", {
                targetId: TARGET,
                operationKey: out.run.staged.operationKey,
                itemSeqId: 1,
                retry: true
            })
        }))
    },
    then() {
        const {run, view, other, none, settings, mapUnregistered, mapInherited} = context.out
        // the catalog: the framework's own target, never a service name; the malformed registration is left out
        const listed = Array.from(run.targets.targetList).find(target => target.targetId === TARGET)
        listed.targetMode == "rows"
        listed.importAllowed == true
        !Array.from(run.targets.targetList).some(target => target.targetId === "specDtNoContract")
        !JSON.stringify(run.targets.targetList).includes("Services.")
        !JSON.stringify(run.target.target).includes("Services.")
        Array.from(run.target.target.columnList)
            .map(column => column.name)
            .join(",") == "original,locale,localized"
        has(run.unknown.error, /Unknown import target/)
        has(run.noContract.error, /Unknown import target/)
        // a caller names a step of a registration, never a service: the row service ran as itself and refused its empty row
        !run.direct.error
        run.direct.result.applied == false
        has(run.unknownStep.error, /Unknown transfer step/)
        // refused whole, the column named, nothing kept
        run.secret.refused == true
        run.secret.reasonCode == "COLUMN_REFUSED"
        run.secret.reason.includes("User Password")
        !run.secret.operationKey
        run.token.reasonCode == "COLUMN_REFUSED"
        run.binary.reasonCode == "FILE_UNREADABLE"
        run.headerOnly.reasonCode == "FILE_UNREADABLE"
        has(run.scoped.error, /takes no scope/)
        !find("moqui.server.TransferItem")
            .list()
            .some(item => String(item.sourceJson).includes("hunter2"))
        // staged: the headers mapped by name or label, the unregistered column to nothing
        run.staged.state == "staged"
        run.staged.rowCount == 1
        run.staged.mapping.Original == "original"
        run.staged.mapping.Translation == "localized"
        run.staged.mapping.Entity == null
        has(mapUnregistered.error, /field of this import/)
        has(mapInherited.error, /field of this import/)
        has(settings.error, /ADMIN_TRANSFER_RUN is required/)
        has(view.stage.error, /ADMIN_TRANSFER_RUN is required/)
        // a holder of the target's view permissions reads the batch and changes nothing; anyone else learns nothing
        view.read.rowCount == 1
        view.read.canEdit == false
        view.report.reportCsv.includes("Spec transfer hello")
        has(view.change.error, /ADMIN_TRANSFER_RUN is required/)
        other.read.canEdit == false
        has(other.validate.error, /not available/)
        Array.from(view.list.transferList).some(found => found.runId === run.staged.operationKey && found.detail === true)
        // a one-row import's count is "1 row" (SYS-UI-003)
        Array.from(view.runs.transferList).find(found => found.runId === run.staged.operationKey).countText.split(" · ")[0] == "1 row"
        has(none.targets.error, /ADMIN_TRANSFER_VIEW is required/)
        has(none.list.error, /ADMIN_TRANSFER_VIEW is required/)
        has(none.read.error, /not available/)
        has(none.report.error, /not available/)
        none.item.error.length > 0
        translation("Spec transfer hello", "es") == null
    }
})

feature("a stale preview is refused, an identical retry answers the first result and changed content under its key is refused", {
    when() {
        const out = (context.keyed = {})
        const content =
            "original,locale,localized\nSpec transfer one,es,Uno\nSpec transfer two,es,Dos\n=Spec transfer formula,es,Formula\n"
        as(users.run, () => {
            out.staged = step("stage#Import", {
                sourceText: content,
                operationKey: "spec-dt-key-1",
                filename: "../../spec ${evil}.csv"
            })
            out.again = step("stage#Import", {sourceText: content, operationKey: "spec-dt-key-1"})
            out.changed = step("stage#Import", {
                sourceText: content + "Spec transfer three,es,Tres\n",
                operationKey: "spec-dt-key-1"
            })
            out.derived = step("stage#Import", {sourceText: content})
            out.derivedAgain = step("stage#Import", {sourceText: content})
            out.forced = step("stage#Import", {sourceText: content, forceNew: true})
            out.staleMap = step("validate#Import", {operationKey: "spec-dt-key-1", mappingRevision: "old"})
            out.validated = step("validate#Import", {operationKey: "spec-dt-key-1", mappingRevision: out.staged.mappingRevision})
            out.before = translation("Spec transfer one", "es")
            out.noPreview = step("apply#Import", {operationKey: "spec-dt-key-1"})
            // the mapping changes after the review: the preview its caller holds is stale
            out.remapped = step("configure#Import", {
                operationKey: "spec-dt-key-1",
                mappingRevision: out.validated.mappingRevision,
                valueMappings: {localized: {Dos: "Dos!"}}
            })
            out.stale = step("apply#Import", {operationKey: "spec-dt-key-1", inputFingerprint: out.validated.inputFingerprint})
            out.afterStale = translation("Spec transfer one", "es")
            out.revalidated = step("validate#Import", {
                operationKey: "spec-dt-key-1",
                mappingRevision: out.remapped.mappingRevision
            })
            out.applied = step("apply#Import", {
                operationKey: "spec-dt-key-1",
                inputFingerprint: out.revalidated.inputFingerprint
            })
            out.auditsAfter = audits("Spec transfer one")
            out.repeat = step("apply#Import", {operationKey: "spec-dt-key-1", inputFingerprint: out.applied.inputFingerprint})
            out.oldPreview = step("apply#Import", {
                operationKey: "spec-dt-key-1",
                inputFingerprint: out.revalidated.inputFingerprint
            })
            out.report = step("get#ImportReport", {operationKey: "spec-dt-key-1"})
            // the apply that took rows is one row of the audit log beside the batch (impl-admin P17); its repeat took none
            out.importAudit = Array.from(
                find("moqui.entity.EntityAuditLog", {
                    changedEntityName: "moqui.server.TransferBatch",
                    changedFieldName: "import",
                    pkSecondaryValue: TARGET
                }).list()
            ).map(row => String(row.newValueText))
        })
    },
    then() {
        const k = context.keyed
        k.importAudit.length === 1 && /^\d+ of \d+ rows applied of /.test(k.importAudit[0])
        k.staged.operationKey == "spec-dt-key-1"
        // a file's name is its last part, with nothing a template would expand
        k.staged.filename == "spec $_{evil}.csv"
        k.again.repeated == true
        k.again.operationKey == "spec-dt-key-1"
        k.changed.refused == true
        k.changed.reasonCode == "OPERATION_KEY_CONFLICT"
        k.derived.operationKey == k.derivedAgain.operationKey
        k.derivedAgain.repeated == true
        k.forced.operationKey != k.derived.operationKey
        k.staleMap.reasonCode == "STALE_MAPPING"
        k.validated.validCount == 3
        !!k.validated.inputFingerprint
        // a validation writes nothing of the owner's
        k.before == null
        k.noPreview.reasonCode == "STALE_PREVIEW"
        k.stale.refused == true
        k.stale.reasonCode == "STALE_PREVIEW"
        k.afterStale == null
        k.applied.appliedCount == 3
        k.applied.changedRows == 3
        k.applied.state == "complete"
        translation("Spec transfer one", "es") == "Uno"
        translation("Spec transfer two", "es") == "Dos!"
        k.auditsAfter == 1
        // the same apply again answers the import as it stands and writes nothing
        k.repeat.repeated == true
        k.repeat.changedRows == 0
        k.repeat.appliedCount == 3
        k.oldPreview.changedRows == 0
        audits("Spec transfer one") == 1
        // a cell a spreadsheet would read as a formula is written as text
        k.report.reportCsv.includes('"\'=Spec transfer formula"')
        k.report.filename == "messageTranslations-import-results.csv"
    }
})

feature("each row is on its own and only failed rows are retried: an applied row is never applied again", {
    when() {
        const out = (context.rows = {})
        const content = [
            "original,locale,localized",
            "Spec transfer greeting,es,Saludo nuevo",
            "Spec transfer bye,es,Adios",
            "Spec transfer bye,es,Adios otra vez",
            "Spec transfer ${name},es,Hola sin nombre",
            "Spec transfer link,es,https://example.test/x",
            "Spec transfer bad locale,spanish,Hola"
        ].join("\n")
        as(users.run, () => {
            out.staged = step("stage#Import", {sourceText: content})
            out.validated = step("validate#Import", {
                operationKey: out.staged.operationKey,
                mappingRevision: out.staged.mappingRevision
            })
        })
        // the translation one row would replace changes after the preview
        const changed = ec.entity.makeValue(MESSAGE)
        changed.setFields({original: "Spec transfer greeting", locale: "es", localized: "Saludo de otro"}, true, null, null)
        changed.update()
        as(users.run, () => {
            out.applied = step("apply#Import", {
                operationKey: out.staged.operationKey,
                inputFingerprint: out.validated.inputFingerprint
            })
            out.byeAudits = audits("Spec transfer bye")
            out.afterApply = translation("Spec transfer greeting", "es")
            out.failedOnly = step("get#Transfer", {operationKey: out.staged.operationKey, errorsOnly: true})
            // a retry writes no more than the apply would: the row whose source changed is reviewed again first
            out.retryStale = step("retry#ImportItems", {operationKey: out.staged.operationKey, itemSeqIdList: [1]})
            out.afterStale = translation("Spec transfer greeting", "es")
            out.revalidated = step("validate#Import", {
                operationKey: out.staged.operationKey,
                mappingRevision: out.staged.mappingRevision
            })
        })
        // a row whose apply did not end: failed, its source as the preview read it
        const stopped = ec.entity.makeValue("moqui.server.TransferItem")
        stopped.setFields({transferBatchId: out.staged.operationKey, itemSeqId: 1, result: "failed"}, true, null, null)
        stopped.update()
        as(users.run, () => {
            out.retry = step("retry#ImportItems", {
                operationKey: out.staged.operationKey,
                itemSeqIdList: [1, 2, 6, 99],
                retryKey: "spec-dt-retry-1"
            })
            out.retryAgain = step("retry#ImportItems", {
                operationKey: out.staged.operationKey,
                itemSeqIdList: [1, 2, 6, 99],
                retryKey: "spec-dt-retry-1"
            })
            out.none = step("retry#ImportItems", {operationKey: out.staged.operationKey})
            out.after = step("get#Transfer", {operationKey: out.staged.operationKey})
            // what the administration screens read: the run in the list, the import with its rows that need attention
            out.listed = invoke(T + "find#ImportRuns", {targetId: TARGET})
            out.detail = step("get#ImportDetail", {operationKey: out.staged.operationKey, errorsOnly: true})
        })
        out.viewDetail = as(users.view, () => step("get#ImportDetail", {operationKey: out.staged.operationKey}))
        out.settingsRead = as(users.settings, () => ({
            list: invoke(T + "find#ImportRuns"),
            detail: step("get#ImportDetail", {operationKey: out.staged.operationKey})
        }))
        out.clean = invoke(T + "clean#TransferBatches")
        out.view = as(users.view, () => step("retry#ImportItems", {operationKey: out.staged.operationKey, itemSeqIdList: [1]}))
        // who staged it reads it only while they hold the target's permissions
        find("moqui.security.UserGroupMember", {userGroupId: groups.run, userId: users.run}).deleteAll()
        out.former = as(users.run, () => step("get#Transfer", {operationKey: out.staged.operationKey}))
        out.formerReport = as(users.run, () => step("get#ImportReport", {operationKey: out.staged.operationKey}))
    },
    then() {
        const r = context.rows
        // the preview: each row with its own verdict, by the owner's rules
        r.validated.validCount == 2
        rowOf(r.validated, 1).result == "valid"
        rowOf(r.validated, 1).warnings[0] == "Replaces the translation there"
        rowOf(r.validated, 3).result == "invalid"
        has(rowOf(r.validated, 3).errorMessage, /Repeats row 3/)
        rowOf(r.validated, 4).result == "invalid"
        has(rowOf(r.validated, 4).errorMessage, /must keep/)
        has(rowOf(r.validated, 5).errorMessage, /link or a path/)
        has(rowOf(r.validated, 6).errorMessage, /locale/)
        // one row's source changed since the preview: it is not written and is named; the other is applied
        r.applied.state == "partial"
        r.applied.appliedCount == 1
        r.applied.attemptedCount == 2
        r.applied.changedRows == 1
        rowOf(r.applied, 1).result == "failed"
        rowOf(r.applied, 1).reasonCode == "STALE_SOURCE"
        rowOf(r.applied, 2).result == "applied"
        r.afterApply == "Saludo de otro"
        translation("Spec transfer bye", "es") == "Adios"
        r.failedOnly.shownCount == 5
        // a retry of the row whose source changed writes nothing; validated again, it is ready at the source's new revision
        // and the row that repeats an applied row is still a repeat
        r.retryStale.applied == false
        resultOf(r.retryStale, 1).reasonCode == "STALE_SOURCE"
        r.afterStale == "Saludo de otro"
        rowOf(r.revalidated, 1).result == "valid"
        rowOf(r.revalidated, 2).result == "applied"
        rowOf(r.revalidated, 3).result == "invalid"
        has(rowOf(r.revalidated, 3).errorMessage, /Repeats row 3/)
        // the retry: the failed row is validated again and applied; an applied, an invalid and an unknown row are named
        r.retry.applied == true
        r.retry.appliedCount == 1
        resultOf(r.retry, 1).applied == true
        resultOf(r.retry, 2).reasonCode == "NOT_FAILED"
        has(resultOf(r.retry, 2).reason, /not applied again/)
        resultOf(r.retry, 6).reasonCode == "NOT_FAILED"
        resultOf(r.retry, 99).reasonCode == "NOT_FOUND"
        translation("Spec transfer greeting", "es") == "Saludo nuevo"
        audits("Spec transfer bye") == r.byeAudits
        r.retryAgain.repeated == true
        r.retryAgain.appliedCount == 1
        r.none.reasonCode == "NONE_FAILED"
        r.after.appliedCount == 2
        r.after.state == "partial"
        has(r.view.error, /ADMIN_TRANSFER_RUN is required/)
        has(r.former.error, /not available/)
        has(r.formerReport.error, /not available/)
        // retention leaves a batch within its days as it is
        r.clean.removedCount == 0
        r.clean.purgedCount == 0
        // the screens' reads: the run with its counts as one text and its owner's key, never a URL; the import with its
        // target's words and its rows as text; a retry there only with the run permission, and nothing without the view
        const listed = Array.from(r.listed.transferList).find(run => run.runId === r.staged.operationKey)
        listed.countText == "6 rows · 2 applied · 4 need attention"
        listed.ownerRoute == "adminLocalization"
        listed.detail == true
        r.listed.canRun == true
        Array.from(r.listed.targetList).some(target => target.targetId === TARGET && target.wizardHere === true)
        !JSON.stringify(r.listed).includes("Services.")
        r.detail.importTarget.title == "Message translations"
        r.detail.state == "partial"
        r.detail.canEdit == true
        r.detail.shownCount == 4
        has(rowOf(r.detail, 3).sourceText, /original: Spec transfer bye; locale: es; localized: Adios otra vez/)
        r.detail.scopeTitle == null
        !!r.detail.timeZone
        r.viewDetail.state == "partial"
        r.viewDetail.canEdit == false
        has(r.settingsRead.list.error, /ADMIN_TRANSFER_VIEW is required/)
        has(r.settingsRead.detail.error, /ADMIN_TRANSFER_VIEW is required/)
    }
})

feature("a restricted column is shown only to a holder of its permission and cleared from a row's staged values once applied", {
    when() {
        const restricted = (verb, parameters) => invoke(T + verb, Object.assign({targetId: "specDtRestricted"}, parameters))
        const content =
            "original,locale,Translation\nSpec restricted hello,es,Hola secreta\nSpec restricted bad,spanish,Mal secreta"
        // the other runner (the first lost the run group in the feature before)
        const out = as(users.other, () => {
            const staged = restricted("stage#Import", {sourceText: content})
            const validated = restricted("validate#Import", {
                operationKey: staged.operationKey,
                mappingRevision: staged.mappingRevision
            })
            const applied = restricted("apply#Import", {
                operationKey: staged.operationKey,
                inputFingerprint: validated.inputFingerprint
            })
            return {staged, validated, applied, read: restricted("get#Transfer", {operationKey: staged.operationKey})}
        })
        out.viewer = as(users.view, () => ({
            read: restricted("get#Transfer", {operationKey: out.staged.operationKey}),
            report: restricted("get#ImportReport", {operationKey: out.staged.operationKey})
        }))
        out.item = one("moqui.server.TransferItem", {transferBatchId: out.staged.operationKey, itemSeqId: 1})
        return out
    },
    then(out) {
        // the holder reads the staged translation before the apply; the applied row keeps its outcome, not the value
        rowOf(out.validated, 1).values.localized == "Hola secreta"
        out.applied.appliedCount == 1
        translation("Spec restricted hello", "es") == "Hola secreta"
        rowOf(out.read, 1).result == "applied"
        rowOf(out.read, 1).sourceValues.Translation == null
        rowOf(out.read, 1).values.localized == null
        !String(out.item.sourceJson).includes("secreta") && !String(out.item.previewJson).includes("secreta")
        rowOf(out.read, 2).sourceValues.Translation == "Mal secreta"
        // a reader without the permission sees it masked, in the rows and the report
        rowOf(out.viewer.read, 2).sourceValues.Translation == "Restricted"
        rowOf(out.viewer.read, 2).sourceValues.original == "Spec restricted bad"
        Array.from(out.viewer.read.columns).find(column => column.name === "localized").restricted == true
        !out.viewer.report.reportCsv.includes("secreta")
        out.viewer.report.reportCsv.includes("Spec restricted bad")
    }
})

// SEC-ADM-86: a translation with markup is refused by the import's row services as store#LocalizedMessage refuses it,
// though their rowValues map is not looked inside by the parameter check
feature("a translation with markup is refused by the import's row services", {
    when() {
        const rowValues = {original: "Spec transfer markup", locale: "es", localized: "<img src=x onerror=alert(1)>"}
        const prefix = "org.moqui.admin.ConfigurationServices."
        return {
            validated: invoke(prefix + "validate#MessageTranslationRow", {targetId: "messageTranslations", rowValues}),
            applied: invoke(prefix + "apply#MessageTranslationRow", {
                targetId: "messageTranslations", rowValues, operationKey: "spec-markup-1"
            })
        }
    },
    then({validated, applied}) {
        validated.valid == false
        has(Array.from(validated.errors || []).join(" "), /markup/)
        applied.applied == false
        translation("Spec transfer markup", "es") == null
    }
})

// A workbook made of its parts, as a spreadsheet program saves one, for the wizard's upload (Big-Reviews1 6.6, E:A2-02).
const xml = '<?xml version="1.0" encoding="UTF-8"?>'
const inline = (ref, value) => '<c r="' + ref + '" t="inlineStr"><is><t>' + value + "</t></is></c>"
function workbook(name, parts, stored = []) {
    const dir = "runtime://tmp/spec-dt-sheet/" + name + "/"
    const entries = Object.entries(parts).map(([path, text]) => {
        ec.resource.getLocationReference(dir + "parts/" + path).putText(text)
        return {path, location: dir + "parts/" + path, stored: stored.includes(path)}
    })
    const target = dir + name
    ec.resource.writeZip(target, entries)
    const stream = ec.resource.getLocationReference(target).openStream()
    let bytes
    try {
        bytes = stream.readAllBytes()
    } finally {
        stream.close()
    }
    let binary = ""
    for (let index = 0; index < bytes.length; index++) binary += String.fromCharCode(bytes[index] & 255)
    return uploadedFile(name, binary, "application/octet-stream", true)
}
const xlsx = rows =>
    workbook("book.xlsx", {
        "[Content_Types].xml":
            xml +
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' +
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' +
            '<Default Extension="xml" ContentType="application/xml"/>' +
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>' +
            '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' +
            '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>',
        "_rels/.rels":
            xml +
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>',
        "xl/workbook.xml":
            xml +
            '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">' +
            '<sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>',
        "xl/_rels/workbook.xml.rels":
            xml +
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>' +
            '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>',
        "xl/styles.xml":
            xml +
            '<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cellXfs count="2">' +
            '<xf numFmtId="0"/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs></styleSheet>',
        "xl/worksheets/sheet1.xml":
            xml +
            '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>' +
            rows +
            "</sheetData></worksheet>"
    })
const odsCell = value =>
    typeof value === "string"
        ? '<table:table-cell office:value-type="string"><text:p>' + value + "</text:p></table:table-cell>"
        : "<table:table-cell " + value.attributes + "/>"
const odsTable = (name, rows) =>
    '<table:table table:name="' +
    name +
    '">' +
    rows.map(row => "<table:table-row>" + row.map(odsCell).join("") + "</table:table-row>").join("") +
    "</table:table>"
const ods = tables =>
    workbook(
        "book.ods",
        {
            mimetype: "application/vnd.oasis.opendocument.spreadsheet",
            "META-INF/manifest.xml":
                xml +
                '<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2">' +
                '<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>' +
                '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>',
            "content.xml":
                xml +
                '<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" ' +
                'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" ' +
                'office:version="1.2"><office:body><office:spreadsheet>' +
                tables.join("") +
                "</office:spreadsheet></office:body></office:document-content>"
        },
        ["mimetype"]
    )

feature("an xlsx or ods file is staged as a CSV of its sheet, rows named as in it; past a limit, or an xls, refused", {
    when() {
        const header = ["original", "locale", "localized", "count", "day"]
        const first = header.map((name, index) => inline("ABCDE"[index] + "1", name)).join("")
        // a formula whose saved value is not what it would calculate to: the saved value is read
        const second = [inline("A3", "Spec sheet hello"), inline("B3", "es"), inline("C3", "Hola libro")].join("")
        const formulaAndDate = '<c r="D3"><f>1+1</f><v>7</v></c><c r="E3" s="1"><v>45352</v></c>'
        // a blank row 2: the row is named by its row in the sheet, 3, not its line in the text made of it
        const book = xlsx(`<row r="1">${first}</row><row r="3">${second}${formulaAndDate}</row>`)
        const date = {attributes: 'office:value-type="date" office:date-value="2024-03-01"'}
        const sum = {attributes: 'table:formula="of:=1+1" office:value-type="float" office:value="7"'}
        const sheets = ods([
            odsTable("Notes", [["Read me first"]]),
            odsTable("Rows", [header, ["Spec sheet bye", "es", "Adios libro", sum, date]])
        ])
        const wide = ods([odsTable("Wide", [Array.from({length: 51}, (_, index) => "c" + index), Array(51).fill("x")])])
        // the other runner: an earlier feature took the first out of the runners
        return as(users.other, () => {
            const staged = step("stage#Import", {importFile: book})
            const read = step("get#Transfer", {operationKey: staged.operationKey})
            const {operationKey, mappingRevision} = staged
            const validated = step("validate#Import", {operationKey, mappingRevision})
            const applied = step("apply#Import", {operationKey, inputFingerprint: validated.inputFingerprint})
            const second = step("stage#Import", {importFile: sheets, sheetName: "Rows"})
            return {
                staged,
                read,
                applied,
                second,
                secondRead: step("get#Transfer", {operationKey: second.operationKey}),
                firstSheet: step("stage#Import", {importFile: sheets}),
                missing: step("stage#Import", {importFile: sheets, sheetName: "Other"}),
                wide: step("stage#Import", {importFile: wide}),
                // an xls (an OLE compound file) is refused before it is parsed, whatever it holds
                xls: step("stage#Import", {
                    importFile: uploadedFile(
                        "old.xls",
                        "\u00d0\u00cf\u0011\u00e0\u00a1\u00b1\u001a\u00e1" + "\u0000".repeat(504),
                        "application/vnd.ms-excel",
                        true
                    )
                }),
                binary: step("stage#Import", {
                    importFile: uploadedFile("data.bin", "ÿþ\u0001\u0002 not a workbook", "application/octet-stream", true)
                })
            }
        })
    },
    then({staged, read, applied, second, secondRead, firstSheet, missing, wide, xls, binary}) {
        !staged.error
        staged.state == "staged"
        staged.rowCount == 1
        staged.mapping.localized == "localized"
        staged.sheetName == "Data"
        has(staged.sourceNote, /leading zeros/)
        rowOf(read, 1).rowNumber == 3
        rowOf(read, 1).sourceValues.count == "7"
        rowOf(read, 1).sourceValues.day == "2024-03-01"
        !applied.error
        translation("Spec sheet hello", "es") == "Hola libro"
        // the sheet asked for, the other named in the note
        !second.error
        second.sheetName == "Rows"
        has(second.sourceNote, /"Rows" \(2 sheets\)/)
        rowOf(secondRead, 1).sourceValues.original == "Spec sheet bye"
        rowOf(secondRead, 1).sourceValues.count == "7"
        rowOf(secondRead, 1).sourceValues.day == "2024-03-01"
        // the first sheet when none is named: one row is no import
        firstSheet.reasonCode == "FILE_UNREADABLE"
        has(firstSheet.reason, /header line and at least one row/)
        missing.reasonCode == "FILE_UNREADABLE"
        has(missing.reason, /no sheet named Other, it has Notes, Rows/)
        wide.reasonCode == "FILE_UNREADABLE"
        has(wide.reason, /Sheet Wide has more than 50 columns/)
        xls.reasonCode == "FILE_UNREADABLE"
        has(xls.reason, /An xls spreadsheet \(Excel 97-2003\) is not read here: save it as xlsx or ods/)
        binary.reasonCode == "FILE_NOT_TEXT"
        has(binary.reason, /xlsx or ods/)
    }
})
