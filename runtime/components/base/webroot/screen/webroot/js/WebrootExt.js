/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Declared actions and panels (plans/archive/Comms-Framework.md §3.3; crates/moqui-core/src/screen/ext.rs): what another app adds to a
 * .qvue screen it does not own, through ext-action and ext-panel in a screen-extend.
 *
 * - moqui.ext.items(path): {actions, panels} of the screen at path (/extItems), fetched once per path and page. The server
 *   has left out the targets the user may not view.
 * - <m-ext-actions slot="message-actions" :item="message" @done="reload">: the actions of a slot whose condition the item
 *   meets, as menu items (as="items", for a q-list in a q-menu) or buttons (as="buttons"). A screen action opens in the shell
 *   dialog or as the page; a transition action posts the mapped parameters and emits done.
 * - <m-ext-panel slot="room-panel" :item="room">: each panel of the slot, its screen loaded with the mapped parameters in a
 *   container of its own; one that fails shows the not-found state, the others still render.
 * - moqui.ext.offer(name, test): the script of the app that adds an action or a panel says for which items it leads somewhere, where
 *   the item's fields do not tell: test(item) is true or false, in a computed value, so what it reads of a reactive object counts.
 *   One that no script speaks for is offered by its condition alone. It is a display test, as a condition is.
 * - moqui.files and <m-file-openers :source="{kind: 'drive', driveId, path}" :name="file.name">: the screens of the user's
 *   apps that open or import a file (file-opener in their shell-providers), for a file named by its typed keys.
 *
 * Only the mapped fields of the item go to a target, never the whole item. A condition is a field test, not code.
 *
 * Loaded after MoquiLib.js and before WebrootVue.qvt.js (qapps.xml): its components are in moqui.qvtComponents.
 */
;(function (root) {
    "use strict"

    const moqui = root.moqui
    const cache = new Map()

    function vm() {
        return moqui.webrootVue || {}
    }

    // the request path of a screen path: /extItems before it, after the app root path when there is one, as /menuData
    function itemsUrl(path) {
        const appRoot = vm().appRootPath || ""
        if (appRoot && path.indexOf(appRoot) === 0) return appRoot + "/extItems" + path.slice(appRoot.length)
        return "/extItems" + path
    }

    function fieldOf(item, field) {
        if (!item) return undefined
        return field.split(".").reduce((value, key) => (value == null ? undefined : value[key]), item)
    }

    // the tests of apps' own scripts, by the name of what they add (offer)
    const offers = root.Vue && root.Vue.reactive ? root.Vue.reactive({}) : {}

    const ext = {
        offer(name, test) {
            offers[name] = test
        },
        items(path) {
            const clean = String(path || "").split("?")[0]
            if (!clean) return Promise.resolve({actions: [], panels: []})
            if (!cache.has(clean)) {
                cache.set(
                    clean,
                    moqui
                        .request(itemsUrl(clean))
                        .then(result => result.json || {actions: [], panels: []})
                        .catch(() => ({actions: [], panels: []}))
                )
            }
            return cache.get(clean)
        },

        // the item meets the declared condition
        matches(declared, item) {
            const offered = offers[declared.name]
            if (offered && !offered(item || {})) return false
            const test = declared.condition
            if (!test) return true
            const value = fieldOf(item, test.field)
            const text = value == null ? "" : String(value)
            if (test.op === "truthy") return !!value && text !== "false" && text !== "N"
            if (test.op === "falsy") return !value || text === "false" || text === "N"
            if (test.op === "equals") return text === test.value
            if (test.op === "not-equals") return text !== test.value
            return false
        },

        // the target's parameters: only the mapped fields of the item
        params(declared, item) {
            const out = {}
            for (const parameter of declared.parameters || []) {
                if (parameter.value != null) {
                    out[parameter.name] = parameter.value
                    continue
                }
                const value = fieldOf(item, parameter.from)
                if (value != null && value !== "") out[parameter.name] = value
            }
            return out
        },

        withQuery(url, params) {
            const search = moqui.objToSearch(params)
            return search ? url + (url.indexOf("?") > 0 ? "&" : "?") + search : url
        },

        // run an action for an item; resolves true when it did something
        run(declared, item) {
            const params = ext.params(declared, item)
            if (declared.confirm) {
                // the shell's in-app confirmation where there is one, else the browser's
                const asked = moqui.confirmAction ? moqui.confirmAction(declared.confirm) : Promise.resolve(!root.confirm || root.confirm(declared.confirm))
                return asked.then(confirmed => confirmed ? ext.run(Object.assign({}, declared, {confirm: null}), item) : false)
            }
            const shell = vm()
            if (declared.kind === "transition") {
                return moqui
                    .request(declared.url, {method: "POST", params})
                    .then(result => {
                        if (result.json && moqui.notifyMessages)
                            moqui.notifyMessages(result.json.messageInfos || result.json.messages, result.json.errors)
                        return true
                    })
                    .catch(result => {
                        if (moqui.handleAjaxError) moqui.handleAjaxError(result)
                        return false
                    })
            }
            const url = ext.withQuery(declared.url, params)
            if (declared.target === "page" && shell.setUrl) {
                const base = shell.basePath || "/apps"
                const link = shell.linkBasePath || "/qapps"
                shell.setUrl(url.indexOf(base + "/") === 0 ? link + url.slice(base.length) : url)
                return Promise.resolve(true)
            }
            shell.quickCreateTitle = declared.label || ""
            shell.quickCreateUrl = url
            shell.quickCreateShow = true
            return Promise.resolve(true)
        }
    }
    moqui.ext = ext

    const extensionOf = name => {
        const found = /\.([^./\\]+)$/.exec(String(name || ""))
        return found ? found[1].toLowerCase() : ""
    }

    // The screens that open or import a file the user has (docs/ui/Qvt-Client.md "Openers of a file"). A source is the
    // file's typed keys, which the server resolves as the user in the screen that gets them (DocumentSources.js fileFor):
    // an opener offered here grants nothing.
    const files = {
        // of the apps the user may open that are for the page (of its suite or of none), one for a name, the current app's
        // first, in sequence order. With an extension, of those that take it: an app whose opener does not take the file
        // hides no other's of the same name.
        all(extension) {
            const shell = vm()
            const apps = shell.suiteApps || (shell.shellData && shell.shellData.apps) || []
            const isCurrent = app => app.name === shell.currentAppName
            const found = new Map()
            for (const app of [...apps.filter(isCurrent), ...apps.filter(app => !isCurrent(app))])
                for (const opener of (app.providers && app.providers.fileOpeners) || [])
                    if (!found.has(opener.name) && (!extension || (opener.extensions || []).includes(extension)))
                        found.set(opener.name, opener)
            return [...found.values()].sort((a, b) => (a.sequence || 0) - (b.sequence || 0))
        },
        // those for a file of this name; none without a source
        openers(source, fileName) {
            const extension = extensionOf(fileName)
            return source && extension ? files.all(extension) : []
        },
        // one by its name whatever it takes, to open with no file; for a file it is one of openers
        opener(name) {
            return files.all().find(opener => opener.name === name) || null
        },
        // Open the screen for the file, or for none where it asks for one itself: as the page, or in the shell's dialog, which
        // takes no second one over it, so a host closes its own first. params: more parameters of the screen.
        open(opener, source, params) {
            const shell = vm()
            const given = Object.assign({}, params, source ? {fileSource: JSON.stringify(source)} : null)
            return ext.run({
                kind: "screen",
                label: opener.label,
                target: opener.dialog ? "dialog" : "page",
                url: opener.dialog && shell.shellLoadPath ? shell.shellLoadPath(opener.url) : opener.url,
                parameters: Object.keys(given).map(name => ({name, value: given[name]}))
            })
        }
    }
    moqui.files = files

    const components = (moqui.qvtComponents = moqui.qvtComponents || {})

    // the declared items of the host screen: its path from mScreen unless one is given
    const itemsMixin = {
        inject: {mScreen: {default: null}},
        props: {slot: {type: String, required: true}, item: {type: Object, default: null}, path: String},
        data() {
            return {declared: {actions: [], panels: []}}
        },
        computed: {
            screenPath() {
                return this.path || (this.mScreen && this.mScreen.path) || ""
            }
        },
        watch: {
            screenPath: {
                immediate: true,
                handler(path) {
                    ext.items(path).then(found => {
                        this.declared = found
                    })
                }
            }
        }
    }

    components["m-ext-actions"] = {
        name: "mExtActions",
        mixins: [itemsMixin],
        props: {as: {type: String, default: "items"}},
        emits: ["done"],
        computed: {
            visible() {
                return (this.declared.actions || []).filter(action => action.slot === this.slot && ext.matches(action, this.item))
            }
        },
        methods: {
            run(action) {
                ext.run(action, this.item).then(done => {
                    if (done) this.$emit("done", action)
                })
            }
        },
        template:
            "<template v-if=\"as === 'buttons'\">" +
            '<q-btn v-for="action in visible" :key="action.name" :data-ext-action="action.name" dense flat no-caps' +
            ' :icon="action.icon || undefined" :label="action.label" @click="run(action)"></q-btn>' +
            "</template>" +
            '<template v-else><q-item v-for="action in visible" :key="action.name" :data-ext-action="action.name"' +
            ' clickable v-close-popup @click="run(action)">' +
            '<q-item-section v-if="action.icon" avatar><q-icon :name="action.icon"></q-icon></q-item-section>' +
            "<q-item-section>{{action.label}}</q-item-section></q-item></template>"
    }

    // The openers of a file: a button with a menu of them (attributes of the host's go to the button, as its label), or with
    // as="items" the menu items alone, for a q-list. Nothing when there is none. open is emitted before the screen opens and
    // the host's own dialog has its turn to close.
    components["m-file-openers"] = {
        name: "mFileOpeners",
        inheritAttrs: false,
        props: {source: {type: Object, default: null}, name: {type: String, default: ""}, as: {type: String, default: "button"}},
        emits: ["open"],
        computed: {
            openers() {
                return files.openers(this.source, this.name)
            },
            openWith() {
                return moqui.t("Open with")
            }
        },
        methods: {
            open(opener) {
                const source = this.source
                this.$emit("open", opener)
                this.$nextTick(() => files.open(opener, source))
            }
        },
        template:
            '<template v-if="as === \'items\'"><q-item v-for="opener in openers" :key="opener.name" :data-file-opener="opener.name"' +
            ' clickable v-close-popup @click="open(opener)">' +
            '<q-item-section v-if="opener.icon" avatar><q-icon :name="opener.icon"></q-icon></q-item-section>' +
            "<q-item-section>{{opener.label}}</q-item-section></q-item></template>" +
            '<q-btn v-else-if="openers.length" flat dense no-caps icon="sym_o_file_open" :aria-label="openWith + \' \' + name" v-bind="$attrs">' +
            "<q-tooltip>{{openWith}} · {{name}}</q-tooltip>" +
            '<q-menu><q-list dense style="min-width:210px"><m-file-openers as="items" :source="source" :name="name"' +
            ' @open="$emit(\'open\', $event)"></m-file-openers></q-list></q-menu></q-btn>'
    }

    // Each panel is its own m-dynamic-container, which gives the panel's screen its own mScreen (path and parameters). A panel
    // screen that fails to load shows the shell's not-found state in its place; the others still render.
    components["m-ext-panel"] = {
        name: "mExtPanel",
        mixins: [itemsMixin],
        computed: {
            visible() {
                return (this.declared.panels || [])
                    .filter(panel => panel.slot === this.slot && ext.matches(panel, this.item))
                    .map(panel => ({panel, url: ext.withQuery(panel.url, ext.params(panel, this.item))}))
            }
        },
        template:
            '<div v-for="entry in visible" :key="entry.panel.name + entry.url" class="m-ext-panel" :data-ext-panel="entry.panel.name">' +
            '<m-dynamic-container :id="\'m-ext-panel-\' + entry.panel.name" :url="entry.url"></m-dynamic-container>' +
            "</div>"
    }
})(globalThis)
