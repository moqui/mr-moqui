// org.moqui.media.MediaServices read#BookPackage, get#BookMember, search#Book and read#PdfInfo: a book's file by its drive is read only for
// who may view it, a location is taken only from a caller with authorization disabled, and what is no book says so with no
// error. What is read of a book and what is left of a page are tested in crates/moqui-core/src/service/book/tests.rs.
// Run: ./moq test framework --spec BookReading
const P = "SPEC_BOOK_"
const [ownerId, otherId, driveId] = [P + "OWNER", P + "OTHER", P + "DRIVE"]
const root = "dbresource://drive/spec/" + driveId
const M = "org.moqui.media.MediaServices."
const BOOK =
    "UEsDBBQAAAAAAAAAIVxvYassFAAAABQAAAAIAAAAbWltZXR5cGVhcHBsaWNhdGlvbi9lcHViK3ppcFBLAwQUAAAACAAAACFcyRd0PTcA" +
    "AABOAAAAFgAAAE1FVEEtSU5GL2NvbnRhaW5lci54bWyzSc7PK0nMzEstsrMpys8vScvMSS1GMBXSSnNydAsSSzJslZLy87P18gvSlPTt" +
    "bPSR1OojjAAAUEsDBBQAAAAIAAAAIVzDZt2ixgAAAHsBAAAIAAAAYm9vay5vcGaNkDtuwzAQRK9CsA0sBnBLsUkXpMwFFtLYWkf8gFwI" +
    "yu1DShasMt1+Zh5m1yYafugOtSAXjqHX1+5dO+shNJKQs8Iyw31PUF8UYM3e2yGDJGb3QTnO6jMGFGuOoTUvv6fANxRxlgVe8djrQItW" +
    "U8ZtK7t1Ej9r5TEyXeQ3odeU0swDSU1ktvXb2iQpx4QsjLJDzAlaExxQwSqm9v8nn0GPcnCoa/XZvZEftFAZMidpPvM6sCQO2EnVX2Eb" +
    "pQVruufWPD/u/gBQSwMEFAAAAAgAAAAhXJW+9aSEAAAAtgAAAAkAAABuYXYueGh0bWxVzUEOwiAQBdCrEA7AVF0YyHSu4BmopdKEAmlR" +
    "6O0FWbmZxf8vf9CmzbGyOX+M3KYUFUDOWeSbCPsLLlJKKM3wjpSJ7+lPrnNcfvY6DHcI8eCEU5hPQq8/rHGVzmhGnsKzVsERupVQM7ub" +
    "paamJAjeiP6FHt4gaEJoCJqGulNv34Sm6AtQSwMEFAAAAAgAAAAhXJRhc5hRAAAAWgAAAA4AAAB0ZXh0L29uZS54aHRtbCXKSwqAIBAA" +
    "0KuIB3CIVsY0+45hKM7CHzag3T6k9XvIkpOaOZXn1CzSDoAxhhm7qT3CZq2FuY4m5OA8EN7Vv4SNrqKEg4qu+1AQGiH8BOvTB1BLAwQU" +
    "AAAACAAAACFcfarR2wYAAAAEAAAABAAAAGEuanNLz9fQBABQSwECFAAUAAAAAAAAACFcb2GrLBQAAAAUAAAACAAAAAAAAAAAAAAAgAEA" +
    "AAAAbWltZXR5cGVQSwECFAAUAAAACAAAACFcyRd0PTcAAABOAAAAFgAAAAAAAAAAAAAAgAE6AAAATUVUQS1JTkYvY29udGFpbmVyLnht" +
    "bFBLAQIUABQAAAAIAAAAIVzDZt2ixgAAAHsBAAAIAAAAAAAAAAAAAACAAaUAAABib29rLm9wZlBLAQIUABQAAAAIAAAAIVyVvvWkhAAA" +
    "ALYAAAAJAAAAAAAAAAAAAACAAZEBAABuYXYueGh0bWxQSwECFAAUAAAACAAAACFclGFzmFEAAABaAAAADgAAAAAAAAAAAAAAgAE8AgAA" +
    "dGV4dC9vbmUueGh0bWxQSwECFAAUAAAACAAAACFcfarR2wYAAAAEAAAABAAAAAAAAAAAAAAAgAG5AgAAYS5qc1BLBQYAAAAABgAGAFUB" +
    "AADhAgAAAAA="
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
const file = path => ec.resource.getLocationReference(root + "/" + path)
function invoke(name, parameters) {
    const result = ec.service.sync().name(M + name).parameters(parameters).call() || {}
    const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
    ec.message.clearErrors()
    return Object.assign({}, result, {error})
}
// as a user with authorization on, granted the services as a screen that calls them grants them
function as(userId, action) {
    ec.user.internalLoginUser(one("moqui.security.UserAccount", {userId}).username)
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserGroup", {userGroupId: P + "USERS", description: "Spec book callers"})
        for (const userId of [ownerId, otherId]) {
            make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
            make("moqui.security.UserGroupMember", {userGroupId: P + "USERS", userId, fromDate: 0})
        }
        make("moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES", description: "Spec book services"})
        for (const name of ["read#BookPackage", "get#BookMember", "search#Book", "read#PdfInfo"])
            make("moqui.security.ArtifactGroupMember", {
                artifactGroupId: P + "SERVICES",
                artifactName: M + name,
                artifactTypeEnumId: "AT_SERVICE",
                inheritAuthz: "Y"
            })
        make("moqui.security.ArtifactAuthz", {
            artifactAuthzId: P + "SERVICES",
            userGroupId: P + "USERS",
            artifactGroupId: P + "SERVICES",
            authzTypeEnumId: "AUTHZT_ALLOW",
            authzActionEnumId: "AUTHZA_ALL"
        })
        make("moqui.resource.ResourceDrive", {
            driveId,
            driveName: "Spec books",
            driveKindEnumId: "RdkShared",
            rootLocation: root,
            ownerUserId: ownerId,
            createdDate: ec.user.nowTimestamp
        })
        file("lane.epub").putBytes(StringUtilities.base64Decode(BOOK))
        file("notes.txt").putText("no book")
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        for (const name of ["lane.epub", "notes.txt"]) file(name).delete()
        for (const [entityName, conditions] of [
            ["moqui.resource.ResourceDrive", {driveId}],
            ["moqui.security.ArtifactAuthz", {artifactAuthzId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroupMember", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.UserGroupMember", {userGroupId: P + "USERS"}],
            ["moqui.security.UserGroup", {userGroupId: P + "USERS"}]
        ])
            ec.entity.find(entityName).condition(conditions).deleteAll()
        for (const userId of [ownerId, otherId])
            ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a book is read for who may view its file", {
    when() {
        const book = {driveId, path: "lane.epub"}
        const memberPath = "text/one.xhtml"
        return {
            owner: as(ownerId, () => invoke("read#BookPackage", book)),
            page: as(ownerId, () => invoke("get#BookMember", {...book, memberPath})),
            found: as(ownerId, () => invoke("search#Book", {...book, query: "Garden"})),
            others: as(otherId, () => [
                invoke("read#BookPackage", book),
                invoke("get#BookMember", {...book, memberPath}),
                invoke("search#Book", {...book, query: "Garden"}),
                invoke("read#PdfInfo", book)
            ]),
            pdfs: as(ownerId, () => [
                invoke("read#PdfInfo", {location: root + "/lane.epub"}).reasonCode,
                invoke("read#PdfInfo", {driveId, path: "notes.txt"}).reasonCode
            ]),
            location: as(ownerId, () => invoke("read#BookPackage", {location: root + "/lane.epub"})),
            text: as(ownerId, () => invoke("read#BookPackage", {driveId, path: "notes.txt"})),
            script: as(ownerId, () => invoke("get#BookMember", {...book, memberId: "js"})),
            above: as(ownerId, () => invoke("get#BookMember", {...book, memberPath: "../notes.txt"})),
            older: as(ownerId, () => invoke("get#BookMember", {...book, memberPath, structureTag: "another"}))
        }
    },
    then({owner, page, found, others, location, pdfs, text, script, above, older}) {
        owner.error == "" && !owner.reasonCode
        owner.title == "The Lane" && owner.creatorList[0].name == "Carol Jones" && owner.layout == "reflowable"
        owner.spineList.length == 1 && owner.spineList[0].memberId == "one" && owner.spineList[0].cfi == "/6/2"
        owner.contentsList[0].href == "book:text/one.xhtml"
        page.contentType == "application/xhtml+xml;charset=UTF-8" && page.text.includes("In the garden")
        page.structureTag == owner.structureTag && page.contentTag
        found.matchList.length == 1 && found.matchList[0].cfi == "epubcfi(/6/2!/4/2,/1:7,/1:13)" && !found.after
        others.every(other => other.reasonCode == "notFound" && other.error.includes("File not found"))
        others.every(other => !other.title && !other.text && !other.matchList)
        location.reasonCode == "notAllowed" && pdfs[0] == "notAllowed"
        // with or without the program that reads one
        ["unsupported", "notAvailable"].includes(pdfs[1])
        text.reasonCode == "unsupported" && text.error == ""
        script.reasonCode == "unsupported" && !script.text
        above.reasonCode == "noMember"
        older.reasonCode == "changed" && !older.text
    }
})
