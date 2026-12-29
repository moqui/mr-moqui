// What a file is by its name, for the lists, pickers and previews of files: the one rule, so a file is the same kind in each.
// The document index keeps fileType too (index#DriveFiles), so a kind changed here needs the drives indexed again.
//   const {kindOf, adviceFor} = ec.resource.script("component://framework/service/org/moqui/resource/FileKinds.js")
const extensions = {
    pdf: ["pdf"],
    spreadsheet: ["xls", "xlsx", "xlsb", "xlsm", "ods", "csv"],
    presentation: ["ppt", "pptx", "odp"],
    document: ["doc", "docx", "odt", "rtf", "epub"],
    archive: ["zip", "gz", "tgz", "bz2", "xz", "7z", "rar", "tar"],
    text: ["md", "txt", "json", "xml", "yaml", "yml"]
}
const typeByExtension = Object.fromEntries(Object.entries(extensions).flatMap(([type, list]) => list.map(ext => [ext, type])))
const icons = {
    folder: "sym_o_folder",
    image: "sym_o_image",
    video: "sym_o_movie",
    audio: "sym_o_music_note",
    pdf: "sym_o_picture_as_pdf",
    spreadsheet: "sym_o_table_chart",
    presentation: "sym_o_slideshow",
    document: "sym_o_article",
    archive: "sym_o_folder_zip",
    text: "sym_o_description",
    other: "sym_o_draft"
}
// the older formats that are neither read nor imported here, by what to save one as
const advice = {
    doc: "Save it as DOCX or ODT to read or import it here",
    ppt: "Save it as PPTX or ODP to read or import it here",
    xls: "Save it as XLSX or ODS to read or import it here",
    msg: "Save it as EML to read it here"
}

const extensionOf = name => {
    const text = String(name ?? ""),
        dot = text.lastIndexOf(".")
    return dot < 0 ? "" : text.slice(dot + 1).toLowerCase()
}
const typeOf = name => {
    const contentType = ec.resource.contentTypeOf(name) || ""
    const media = ["image", "video", "audio"].find(type => contentType.startsWith(type + "/"))
    return media || typeByExtension[extensionOf(name)] || (contentType.startsWith("text/") ? "text" : "other")
}

/** The kind of a file: fileType (folder, image, video, audio, pdf, spreadsheet, presentation, document, archive, text or
 *  other), which a search filters by, the icon the screens show for it, and whether it may be edited as text (by its name:
 *  source and data formats too, whose fileType is other, and a csv or svg). */
function kindOf(name, isDirectory) {
    const text = String(name ?? "")
    const fileType = isDirectory ? "folder" : typeOf(text)
    return {fileType, icon: icons[fileType], isEditableText: !isDirectory && ec.resource.isEditableTextFilename(text)}
}

/** What to do with a file of a kind that is not read here (doc, ppt, xls, msg), in the user's language; null for any other. */
function adviceFor(name) {
    const text = advice[extensionOf(name)]
    return text ? ec.l10n.localize(text) : null
}

;({kindOf, adviceFor})
