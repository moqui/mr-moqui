// A list of any entity's records (Browse's AutoFind, a data view's ViewDbView) as a file, or with no page limit, is a data
// export: whoever asks for it confirms who they are (docs/security/Recent-Auth.md). For the list screen's pre-actions, which
// run before the render and before the rows of the list alone (<screen>/actions/<list>). A refused page says why in place; a
// refused file is answered as an error, since a file with the reason in it would pass for the export.
// The lists of an application are not such exports: each has its own entity, under the application's own rules.
function ask(sri) {
    const asFile = ["csv", "xlsx"].includes(sri.getRenderMode())
    if (!asFile && String(ec.context.get("pageNoLimit")) !== "true") return
    if (ec.service.sync().name("org.moqui.sso.RecentAuthServices.require#RecentAuth").call()?.recent || !asFile) return
    ec.web.response.setHeader("Content-Disposition", "inline")
    ec.web.sendError(400, ec.message.getErrorsString(), null)
}

;({ask})
