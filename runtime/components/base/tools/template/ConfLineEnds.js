// The line ends of a conf file saved from System › Conf › Edit (Conf/Edit.xml, Conf/EditTui.xml): a browser sends the text
// of a form with CRLF line ends and an editor gives LF, whatever the file has, so a save would change every line of it.
({
    // the edited text with the line ends of the file as it is on disk: those of its first line, LF for a file of one line
    keep(text, onDisk) {
        const lines = String(text ?? "").replace(/\r\n?/g, "\n")
        return /^[^\n]*\r\n/.test(String(onDisk ?? "")) ? lines.replaceAll("\n", "\r\n") : lines
    }
})
