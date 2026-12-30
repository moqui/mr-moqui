// System › Conf's Settings and Edit tabs (docs/tools/Component-Deploy.md, "Viewing and editing the conf"): the merged
// conf names the file and line of each value, its class, and the default conf's comments, with secrets masked; a check
// of an edited conf file previews each change with its class; the file services need CONF_EDIT (an ADMIN without it is
// refused where john.doe, in ADMIN_ADV, is not), and a save is refused for the default conf and for a file changed since
// it was read; a file keeps its line ends when it is saved. No file of the checkout is written here, only the run's own
// runtime conf: the write and the reload of a save, and its question for a recent sign-in, are in
// crates/moqui-devkit/src/deploy/conf_edit_tests.rs and crates/moqui-core/src/context/conf_reload/view_tests.rs.
// The screens render once in each of their modes: View.qvue and View's tui tree, Edit.qvue and EditTui.
// Run: ./moq test tools --spec ConfView
const systemRoot = "component://tools/screen/System.xml"
const adminId = "SPEC_CONF_ADMIN"

function call(name, parameters) {
    const out =
        ec.service
            .sync()
            .name("org.moqui.dev.ComponentServices." + name)
            .parameters(parameters || {})
            .disableAuthz()
            .call() || {}
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    return {out, errors}
}

function render(path, mode) {
    const str = ec.screen.makeTest().rootScreen(systemRoot).renderMode(mode).render(path, {lastStandalone: "-2"}, null)
    const output = String(str.output || "")
    ec.message.clearErrors()
    const failed = output.includes("Error rendering") || output.includes("Exception in render")
    return {status: str.status, errors: str.errorMessages.join(" | ") + (failed ? " | render error in output" : ""), output}
}

const child = (node, name, key) => (node?.children || []).find(found => found.name == name && (key == null || found.key == key))
const attr = (node, name) => (node?.attrs || []).find(found => found.name == name)

// the runtime conf when the run has one, else the tools component's conf: a file a save could write
function editableFile(view) {
    return view.files.find(file => file.role == "runtime") || view.files.find(file => file.component == "tools")
}

spec({
    setupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        const make = (entityName, fields) => {
            const row = ec.entity.makeValue(entityName)
            row.setFields(fields, true, null, null)
            row.create()
        }
        // an ADMIN who is not in ADMIN_ADV, so without CONF_EDIT
        make("moqui.security.UserAccount", {userId: adminId, username: "spec.conf.admin", userFullName: "Spec Conf Admin"})
        make("moqui.security.UserGroupMember", {userGroupId: "ADMIN", userId: adminId, fromDate: ec.user.nowTimestamp})
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.UserGroupMember").condition("userId", adminId).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", adminId).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("the merged conf names each value's file and class, with the default conf's comments and secrets masked", {
    when() {
        const {out, errors} = call("get#ConfView")
        const view = out.view || {files: [], root: {}}
        const purpose = child(view.root, "instance")
        const webapp = child(child(view.root, "webapp-list"), "webapp", "webroot")
        const apps = child(child(view.root, "screen-facade"), "screen", "component://webroot/screen/webroot/apps.xml")
        const system = child(apps, "subscreens-item", "system")
        const ssh = child(view.root, "ssh-server")
        return {
            errors,
            canEdit: out.canEdit,
            firstRole: view.files[0]?.role,
            purposePath: purpose?.path,
            purposeFrom: view.files[purpose?.sources?.[0]?.file]?.role,
            purposeComments: (purpose?.comments || []).join(" "),
            portClass: attr(webapp, "http-port")?.class,
            webappClass: webapp?.class,
            systemFrom: view.files[system?.sources?.[0]?.file]?.component,
            hostKey: attr(ssh, "host-key")?.value
        }
    },
    then(found) {
        found.errors == ""
        found.canEdit == true
        found.firstRole == "default"
        found.purposePath == "instance"
        found.purposeFrom == "default"
        found.purposeComments.includes("purpose: production, dev or test")
        found.portClass == "restart"
        found.webappClass == "live"
        // the System mount is the tools component's, appended whole
        found.systemFrom == "tools"
        found.hostKey == "••••••"
    }
})

feature("a check of an edited conf file previews each change with its class and the lines of the file", {
    when() {
        const view = call("get#ConfView").out.view
        const file = editableFile(view)
        const read = call("get#ConfFile", {fileIndex: file.index})
        const text = String(read.out.text || "")
        // the port and a session-config on the file's webroot webapp, or the whole element where the file has none
        // (the dev conf has one, for its allow-origins)
        const own = /<webapp name="webroot"([^>]*?)(\/?)>/.exec(text)
        const edited = own
            ? text.replace(own[0], '<webapp name="webroot"' + own[1] + ' http-port="18080"><session-config timeout="61"/>'
                + (own[2] ? '</webapp>' : ''))
            : text.replace("</moqui-conf>",
                '    <webapp-list><webapp name="webroot" http-port="18080"><session-config timeout="61"/></webapp></webapp-list>\n'
                + "</moqui-conf>")
        const addedLine = edited.slice(0, edited.indexOf('<webapp name="webroot"')).split("\n").length
        const {out, errors} = call("check#ConfFile", {fileIndex: file.index, text: edited})
        const changes = (out.report?.changes || []).map(
            change => `${change.unit}@${change.attribute} ${change.class} ${change.outcome}`
        )
        const line = (out.lines || []).find(info => info.line == addedLine && info.path == "webapp-list/webapp[webroot]")
        return {
            readErrors: read.errors,
            errors,
            savable: out.savable,
            changes,
            lineClass: line?.class,
            lineAttrs: JSON.stringify(line?.attrs || [])
        }
    },
    then(found) {
        found.readErrors == ""
        found.errors == ""
        found.savable == true
        found.changes.includes("webapp-list/webapp[webroot]@http-port restart pending-restart")
        found.changes.includes("webapp-list/webapp[webroot]/session-config@timeout live would-apply")
        found.lineClass == "live"
        found.lineAttrs.includes("http-port")
    }
})

feature("the conf file services need CONF_EDIT, which john.doe has through ADMIN_ADV", {
    when() {
        const file = editableFile(call("get#ConfView").out.view)
        const allowed = call("get#ConfFile", {fileIndex: file.index})
        ec.user.internalLoginUser("spec.conf.admin")
        const view = call("get#ConfView")
        const read = call("get#ConfFile", {fileIndex: file.index})
        const save = call("save#ConfFile", {
            fileIndex: file.index,
            text: String(allowed.out.text || ""),
            expectedHash: allowed.out.textHash
        })
        logout()
        login("john.doe")
        return {
            allowed: allowed.errors,
            allowedText: String(allowed.out.text || "").includes("<moqui-conf"),
            viewErrors: view.errors,
            canEdit: view.out.canEdit,
            read: read.errors,
            save: save.errors
        }
    },
    then(found) {
        found.allowed == ""
        found.allowedText == true
        // viewing needs only the ADMIN group
        found.viewErrors == ""
        found.canEdit == false
        found.read.includes("needs the CONF_EDIT permission")
        found.save.includes("needs the CONF_EDIT permission")
    }
})

feature("a save is refused for the default conf and for a file changed since it was read; the terminal's form takes the password", {
    when() {
        const view = call("get#ConfView").out.view
        const file = editableFile(view)
        const text = String(call("get#ConfFile", {fileIndex: file.index}).out.text || "")
        // the terminal's form, whose password makes an old sign-in recent before the save
        const form = password => {
            const parameters = {fileIndex: String(file.index), fileText: text, expectedHash: "not-the-hash", password}
            const out = ec.screen.makeTest().rootScreen(systemRoot).render("Conf/EditTui/saveFile", parameters, "post")
            ec.message.clearErrors()
            return out.errorMessages.join(" | ")
        }
        signedInAgo(10)
        const wrongPassword = form("not-it")
        const recentAfter = () => ec.service.sync().name("org.moqui.sso.RecentAuthServices.check#RecentAuth").call().recent
        const recentAfterWrong = recentAfter()
        const rightPassword = form("moqui")
        return {
            wrongPassword,
            recentAfterWrong,
            rightPassword,
            recentAfterRight: recentAfter(),
            defaultConf: call("save#ConfFile", {fileIndex: 0, text, expectedHash: "x"}).errors,
            stale: call("save#ConfFile", {fileIndex: file.index, text, expectedHash: "not-the-hash"}).errors
        }
    },
    then(found) {
        found.wrongPassword.includes("not valid") && found.recentAfterWrong === false
        found.rightPassword.includes("changed since it was read") && found.recentAfterRight === true
        found.defaultConf.includes("The default conf is not saved here")
        found.stale.includes("changed since it was read")
    }
})

// The only write here, and only to the run's own copy of the runtime conf (runtime/tmp/mt-...), which goes with the run: a
// comment added at its end, so the reload that follows finds no change.
feature("a conf file keeps its line ends when it is saved, whichever the browser or the editor sends", {
    when() {
        const file = editableFile(call("get#ConfView").out.view)
        const fileIndex = String(file.index)
        const scratch = file.role == "runtime" && /\/runtime\/tmp\/mt-\d+-[^/]+\/conf\//.test(file.path)
        if (!scratch) return {scratch}
        signedInAgo(0)
        const read = () => call("get#ConfFile", {fileIndex}).out
        const original = String(read().text)
        const unix = original.replace(/\r\n?/g, "\n").trimEnd() + "\n<!-- line ends -->\n"
        const windows = unix.replaceAll("\n", "\r\n")
        // the file is given its line ends by the service, which writes the text as it is; then the page saves it
        const saved = (onDisk, transition, sent) => {
            const errors = [call("save#ConfFile", {fileIndex, text: onDisk, expectedHash: read().textHash}).errors]
            const test = ec.screen.makeTest().rootScreen(systemRoot)
            const answer = test.render("Conf/" + transition, {fileIndex, fileText: sent, expectedHash: read().textHash}, "post")
            errors.push(answer.errorMessages.join(" | "), JSON.parse(transition == "Edit/save" ? answer.output : "{}").errors || "")
            ec.message.clearErrors()
            return {errors: errors.filter(text => text).join(" | "), text: read().text}
        }
        const out = {
            scratch,
            unix,
            windows,
            unixForm: saved(unix, "EditTui/saveFile", windows),
            windowsForm: saved(windows, "EditTui/saveFile", windows),
            windowsEditor: saved(windows, "Edit/save", unix)
        }
        out.putBack = call("save#ConfFile", {fileIndex, text: original, expectedHash: read().textHash}).errors
        return out
    },
    then({scratch, unix, windows, unixForm, windowsForm, windowsEditor, putBack}) {
        scratch
        unixForm.errors == "" && unixForm.text == unix
        windowsForm.errors == "" && windowsForm.text == windows
        windowsEditor.errors == "" && windowsEditor.text == windows
        putBack == ""
    }
})

feature("the Settings and Edit tabs render in their modes", {
    when() {
        const editTui = render("Conf/EditTui", "tui")
        // the first node of the tree that matches, at any depth
        const find = (node, match) => {
            if (!node || typeof node != "object") return null
            if (!Array.isArray(node) && match(node)) return node
            for (const value of Object.values(node)) {
                const found = find(value, match)
                if (found) return found
            }
            return null
        }
        const tree = JSON.parse(editTui.output || "null")
        const editor = find(tree, node => node.t == "component" && node.id == "ConfSourceText") || {}
        // the editor's check as the typing stops: a text that does not parse has an error
        const checked = ec.screen
            .makeTest()
            .rootScreen(systemRoot)
            .render(
                "Conf/EditTui/checkText",
                {fileIndex: editor.props?.parameters?.fileIndex, text: "<moqui-conf><webapp-list>", language: "xml"},
                "post"
            )
        ec.message.clearErrors()
        return {
            view: render("Conf/View", "qvue"),
            viewTui: render("Conf/View", "tui"),
            edit: render("Conf/Edit", "qvue"),
            editTui,
            editor,
            textField: find(tree, node => node.t == "field" && node.name == "fileText") || {},
            passwordField: find(tree, node => node.t == "field" && node.name == "password") || {},
            checkProblems: Array.from(JSON.parse(String(checked.output || "{}")).problems || [])
        }
    },
    then({view, viewTui, edit, editTui, editor, textField, passwordField, checkProblems}) {
        view.errors == ""
        view.output.includes("Merged in this order")
        viewTui.errors == ""
        viewTui.output.includes("Merged from")
        viewTui.output.includes("webapp[webroot]")
        edit.errors == ""
        edit.output.includes("Review and save")
        editTui.errors == ""
        editTui.output.includes("Save and reload")
        // the text is the code component, bound to the save form's hidden field and checked by checkText
        editor.name == "code"
        editor.props.language == "xml"
        editor.props.form == "ConfSource"
        editor.props.field == "fileText"
        editor.props.check == "checkText"
        editor.props.text.includes("moqui-conf")
        textField.w.kind == "hidden"
        // an edit may take longer than a sign-in is recent, so the form has the password to save with
        passwordField.w.kind == "password"
        checkProblems.some(problem => problem.severity == "error" && problem.line > 0)
    }
})
