// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The answers of the uploadPart, uploadState, uploadFinish, uploadGroupFinish, uploadCancel and uploadList transitions of qapps.xml to
// moqui.uploads (WebrootUploads.js), on the current user's own uploads (org.moqui.resource.UploadServices).
const call = (name, parameters) =>
    ec.service
        .sync()
        .name("org.moqui.resource.UploadServices." + name)
        .parameters(parameters)
        .call() || {}

/** Finish an upload: what stands against it is in message, so the page tells a refusal from what may be tried again. */
function finish(uploadId) {
    const out = call("finish#Upload", {uploadId})
    if (!ec.message.hasError()) return out
    const message = ec.message.errorsString
    ec.message.clearErrors()
    return {found: true, status: "open", ...out, message}
}

function part({uploadId, offset, part, isLast}) {
    const kept = call("send#UploadPart", {uploadId, offset, part})
    if (ec.message.hasError() || !kept.found) return kept
    return isLast && kept.isWhole ? {...kept, ...finish(uploadId)} : {status: "open", ...kept}
}

/** Send what work answers as JSON, its errors with a 400; 401 with no user. */
function answer(work) {
    if (!ec.user.userId) return ec.web.sendJsonError(401, ec.l10n.localize("Authentication required"))
    const out = work()
    ec.web.sendJsonResponse(ec.message.hasError() ? {} : out)
}
;({call, finish, part, answer})
