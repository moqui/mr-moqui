/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Named layouts. The live arrangement belongs to WebrootFloats and to just this window. Only an explicit save
// sends a projection of it to LayoutServices. The bundled home supplies its own routing and storage.
// hemp: webroot:outline/AppearanceDialog
(function (root) {
    "use strict";
    const moqui = root.moqui;
    const floats = moqui.floats;
    const t = (text) => moqui.t(text);
    const tabs = ["today", "chat", "notifications", "dialer"];
    const id = () => Array.from(root.crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join("");
    const fail = (text) => { throw new Error(t(text)); };

    // Keep ordinary record identifiers. Discard transient search terms, fragments and any other parameters.
    function pathOf(url) {
        const [path, query] = String(url || "").split("#")[0].replace(/^\/qapps\//, "/apps/").split("?");
        if (!/^\/apps(?:\/[a-zA-Z0-9_-]+)+$/.test(path) || /^\/apps\/(Terminal|Vault)(\/|$)/i.test(path)) return "";
        const args = (query || "").split("&").filter((pair) => /^[a-zA-Z][a-zA-Z0-9]*Id=[a-zA-Z0-9_.~-]+$/.test(pair) &&
            !/(token|session|secret|credential|password|download|login|keyId)/i.test(pair.split("=")[0]));
        return path + (args.length ? "?" + args.join("&") : "");
    }
    function capture(shell, includeMain) {
        const snapshot = floats.snapshot();
        const layout = { version: 1, edges: snapshot.edges, floats: [] };
        if (includeMain) {
            layout.main = pathOf(shell.currentLinkUrl);
            if (!layout.main) fail("This screen cannot be saved. Uncheck Include current screen to save just the tools.");
        }
        if ((shell.trayOpen || snapshot.floats.some(f => f.kind === "trayGroup")) && tabs.includes(shell.trayTab)) layout.activeTab = shell.trayTab;
        for (const f of snapshot.floats) {
            const { kind, x, y, w, h, z, hidden, minimized, maximized, collapsed, snap } = f;
            let key = "";
            if (kind === "screen") {
                key = pathOf(f.key);
                if (!key || f.data?.recordPanel) continue;
            } else if (kind === "tray" && tabs.includes(f.key)) key = f.key;
            else if (!["assist", "trayGroup", "terminal", "homeChat"].includes(kind)) continue;
            layout.floats.push({ kind, key, x, y, w, h, z, hidden, minimized, maximized, collapsed, snap: snap || undefined, edgeGap: f.edgeGap });
        }
        return layout;
    }
    const ask = (shell, options) => new Promise((resolve) => shell.$q.dialog(Object.assign({ cancel: true, html: false }, options))
        .onOk((answer) => resolve(answer || true)).onDismiss(() => resolve(false)));

    // Never open a new terminal or attach to another window's terminal. A live session in this window can be
    // reused. Otherwise the user has to choose an idle session, which is checked again after the picker closes.
    async function terminalKey(shell, used) {
        const terminal = moqui.terminal;
        if (!terminal || !shell.terminalUrl) return "";
        const live = floats.state.floats.find(f => f.kind === "terminal" && !used.has(f.key) && terminal.session(f.key)?.attached);
        if (live) return live.key;
        await terminal.refresh();
        const idle = (key) => {
            const info = terminal.state.sessions[key];
            return info && !used.has(key) && !info.attached && info.state !== "ended";
        };
        const items = terminal.state.order.filter(idle).map((key) => ({ value: key, label: terminal.state.sessions[key].title || t("Terminal") }));
        if (!items.length) return "";
        const key = await ask(shell, { title: t("Choose a terminal"), options: { type: "radio", model: items[0].value, items } });
        if (!key) return "";
        await terminal.refresh();
        return idle(key) && terminal.float(key) ? key : "";
    }

    async function resolve(shell, item, used) {
        const { kind, key } = item;
        if (kind === "terminal") {
            const selected = await terminalKey(shell, used);
            if (!selected) return null;
            used.add(selected);
            return { ...item, key: selected };
        }
        if (kind === "screen") {
            if (!key || pathOf(key) !== key) return null;
            if (shell.layoutScreen) {
                const opened = await shell.layoutScreen(key, true);
                return opened === "homeChat" ? { ...item, kind: "homeChat", key: "" } : opened ? item : null;
            }
            const existing = floats.state.floats.find(f => f.kind === "screen" && pathOf(f.key) === key);
            if (existing) return { ...item, key: existing.key };
            return floats.openScreen(key, key.split("?")[0].split("/").pop()) ? item : null;
        }
        if (floats.find(kind, key)) return item;
        if (kind === "assist" && moqui.assist?.state?.available && moqui.assist.undock(false)) return item;
        if (kind === "trayGroup" && shell.undockTrayGroup?.()) return item;
        if (kind === "tray" && shell.undockTrayTab?.(key)) return item;
        if ((kind === "homeChat" || (kind === "tray" && key === "chat")) && shell.floatHomeChat?.())
            return { ...item, kind: "homeChat", key: "" };
        if (kind === "homeChat" && shell.undockTrayTab?.("chat")) return { ...item, kind: "tray", key: "chat" };
        return null;
    }
    async function apply(shell, row) {
        const layout = JSON.parse(row.definition || "null");
        if (layout?.version !== 1 || !Array.isArray(layout.floats) || !layout.edges) fail("Unsupported layout");
        const unavailable = new Set(row.unavailable || []);
        const skipped = [], resolved = [], used = new Set();
        // Move a currently visible home panel before its page is replaced, keeping its draft and scroll position.
        if (!shell.view && shell.floatHomeChat && layout.floats.some(f => f.kind === "homeChat" || (f.kind === "tray" && f.key === "chat")))
            shell.floatHomeChat();
        if (layout.main && layout.main !== pathOf(shell.currentLinkUrl)) {
            if (pathOf(layout.main) !== layout.main || unavailable.has(layout.main)) skipped.push(layout.main);
            else if (await ask(shell, { title: t("Change the main screen?"), message: t("Save any unfinished work before leaving this screen.") + " " + layout.main,
                cancel: t("Keep current screen"), ok: t("Change screen"), focus: "cancel" })) {
                if (shell.layoutScreen) {
                    if (!await shell.layoutScreen(layout.main, false)) skipped.push(layout.main);
                } else shell.setUrl(layout.main);
                await root.Vue.nextTick();
            }
        }
        // Put any detached tabs belonging to the requested group back first. Docking only moves their existing views.
        if (layout.floats.some(f => f.kind === "trayGroup")) {
            for (const f of [...floats.state.floats]) if (f.kind === "tray" && !layout.floats.some(item => item.kind === "tray" && item.key === f.key))
                floats.end(f.id, false);
        }
        for (const f of layout.floats) {
            try {
                const placed = !unavailable.has(f.key) && await resolve(shell, f, used);
                if (placed) { resolved.push(placed); continue; }
            } catch (err) { console.warn("Could not restore " + f.kind, err); }
            skipped.push(f.key || f.kind);
        }
        if (layout.activeTab && shell.trayDockedTabs?.some(tab => tab.key === layout.activeTab)) shell.openTray(layout.activeTab);
        await root.Vue.nextTick();
        floats.applyGeometry({ edges: layout.edges, floats: resolved });
        return skipped;
    }

    const online = {
        async list(layoutId) {
            const result = await moqui.request("/apps/windowLayouts", { params: layoutId ? { layoutId } : {} });
            if (!Array.isArray(result.json?.layouts)) fail("Named layouts are unavailable on this server.");
            return result.json.layouts;
        },
        async write(params) {
            const result = await moqui.request("/apps/saveWindowLayout", { method: "POST", params });
            const receipt = result.json?.receipt;
            if (!receipt || receipt.error) fail(receipt?.error || "The layout could not be saved.");
            return receipt;
        }
    };
    const operation = "window-layout";
    // One durable copy of unsent edits, the account's outbox. Read it over the cached server list even after
    // a restart. When an earlier save forked, its revision identifies the copy on which the next edit belongs.
    function pending(server, queue) {
        const rows = new Map(server.map(row => [row.layoutId, { ...row, status: "Synced" }]));
        const revisions = new Map(server.map(row => [row.revision, row.layoutId]));
        for (const op of queue) {
            if (op.kind !== operation) continue;
            const change = op.payload;
            const layoutId = revisions.get(change.baseRevision) || change.layoutId;
            const previous = rows.get(layoutId);
            const failure = ["failed", "held", "conflict"].includes(op.state);
            const row = { ...previous, layoutId, layoutName: layoutId !== change.layoutId && change.saveAction === "save" ? previous.layoutName : change.layoutName || previous?.layoutName,
                revision: op.id, status: "Pending", deleted: change.saveAction === "delete" };
            if (change.saveAction === "save") { row.definition = change.definition; row.unavailable = []; }
            if (failure && !row.retry) { row.retry = op.id; row.problem = op.error; }
            if (row.retry) row.status = "Save failed";
            revisions.set(op.id, layoutId);
            rows.set(layoutId, row);
        }
        return Array.from(rows.values());
    }
    function storeFor(host) {
        if (!host?.kinds) return online;
        const supported = async () => (await host.kinds()).kinds.includes(operation);
        return {
            async list(layoutId) {
                if (!await supported()) return online.list(layoutId);
                const response = await moqui.request("/apps/windowLayouts?includeDefinitions=true");
                if (!Array.isArray(response.json?.layouts)) fail("Could not read saved layouts.");
                const rows = pending(response.json.layouts, await host.list());
                return layoutId ? rows.filter(row => row.layoutId === layoutId) : rows;
            },
            async write(params) {
                if (!await supported()) return online.write(params);
                await host.add(operation, params);
                return { layoutId: params.layoutId, revision: params.clientRef, pending: true };
            },
            retry: (request) => host.retry(request),
            onChange: (callback) => host.on?.(callback)
        };
    }
    // Prime the cache without moving a single window. A later notification never reapplies a preset.
    function watchAccount(shell) {
        const host = moqui.hostOutbox();
        if (!host?.kinds) return;
        const refresh = () => storeFor(host).list().catch(err => console.info("Layout cache unavailable", err));
        if (shell.config?.server?.features?.windowLayouts) refresh();
        const connection = moqui.onConnection(offline => { if (!offline && shell.config?.server?.features?.windowLayouts) refresh(); });
        const off = host.on?.(event => {
            if (event.kind !== "sent" || event.op !== operation) return;
            const receipt = event.json?.receipt;
            if (receipt?.conflict) shell.$q.notify({ type: "warning", timeout: 8000,
                message: t("Another device changed this layout. Your changes are in a conflict copy.") + " " + (receipt.layoutName || "") });
        });
        return () => { connection?.(); off?.(); };
    }
    moqui.layouts = { capture, apply, online, id, storeFor, watchAccount };
    const components = moqui.qvtComponents = moqui.qvtComponents || {};
    components["m-layout-actions"] = {
        name: "mLayoutActions",
        methods: {
            t,
            open() {
                this.$q.dialog({ component: components["m-layout-dialog"], componentProps: { shell: this.$root } });
            }
        },
        template: '<q-item clickable v-close-popup data-layout-actions @click="open"><q-item-section avatar><q-icon name="sym_o_dashboard_customize"/></q-item-section><q-item-section>{{t("Saved layouts…")}}</q-item-section></q-item>'
    };
    components["m-layout-dialog"] = {
        name: "mLayoutDialog",
        props: { shell: { type: Object, required: true } },
        emits: ["ok", "hide"],
        data() { return { rows: [], busy: false, error: "", selected: null, name: "", includeMain: false }; },
        computed: { store() { return storeFor(moqui.hostOutbox()); } },
        mounted() {
            this.off = this.store.onChange?.((event) => {
                if (event.op === operation || event.kind === "changed") {
                    clearTimeout(this.delay);
                    this.delay = setTimeout(() => { if (this.busy) this.refreshPending = true; else this.refresh(); }, 150);
                }
            });
        },
        beforeUnmount() { clearTimeout(this.delay); this.off?.(); },
        methods: {
            t,
            show() { this.$refs.dialog.show(); this.refresh(); },
            hide() { this.$refs.dialog.hide(); },
            async run(action) {
                this.busy = true;
                this.error = "";
                try { await action(); }
                catch (err) { this.error = err.message || t("Could not reach the layout service."); }
                finally {
                    this.busy = false;
                    if (this.refreshPending) { this.refreshPending = false; this.refresh(); }
                }
            },
            refresh() { return this.run(async () => { this.rows = await this.store.list(); }); },
            retry(row) {
                return this.run(async () => {
                    await this.store.retry(row.retry);
                    this.rows = await this.store.list();
                });
            },
            edit(row) {
                this.selected = row;
                this.name = row?.layoutName || "";
                this.includeMain = false;
            },
            restore(row) {
                return this.run(async () => {
                    const [full] = await this.store.list(row.layoutId);
                    if (!full) fail("Layout unavailable");
                    const skipped = await apply(this.shell, full);
                    if (skipped.length) this.$q.notify({ type: "warning", message: t("Could not restore") + " · " + skipped.join(", "), timeout: 8000 });
                    this.hide();
                });
            },
            write(saveAction) {
                return this.run(async () => {
                    const row = this.selected;
                    if (saveAction === "delete" && !await ask(this.shell, { title: t("Delete layout?"), message: row.layoutName, focus: "cancel" })) return;
                    const clientRef = id();
                    const params = { clientRef, layoutId: row?.layoutId || clientRef, layoutName: this.name.trim(), saveAction };
                    if (row) params.baseRevision = row.revision;
                    if (saveAction === "save") params.definition = JSON.stringify(capture(this.shell, this.includeMain));
                    const receipt = await this.store.write(params);
                    if (receipt.conflict) this.$q.notify({ type: "warning", message: t("Another device changed this layout. Your changes are in a conflict copy.") });
                    this.edit(null);
                    this.rows = await this.store.list();
                });
            }
        },
        template: `
            <q-dialog ref="dialog" @hide="$emit('hide')">
              <q-card style="width:30rem;max-width:95vw" data-layout-dialog>
                <q-card-section class="row items-center">
                  <div class="text-h6">{{t('Saved layouts')}}</div><q-space/>
                  <q-btn flat round dense icon="sym_o_refresh" :disable="busy" :aria-label="t('Refresh')" @click="refresh"/>
                  <q-btn flat round dense icon="sym_o_close" :aria-label="t('Close')" @click="hide"/>
                </q-card-section>
                <q-banner v-if="error" dense class="bg-negative text-white" role="alert">{{error}}</q-banner>
                <q-list separator style="max-height:38vh;overflow:auto">
                  <q-item v-for="row in rows" :key="row.layoutId" :active="selected?.layoutId === row.layoutId">
                    <q-item-section><q-item-label>{{row.layoutName}}</q-item-label>
                      <q-item-label v-if="row.status" caption>{{t(row.status)}} {{row.problem}}</q-item-label></q-item-section>
                    <q-item-section v-if="row.retry" side><q-btn flat dense no-caps :disable="busy" :label="t('Retry')" @click="retry(row)"/></q-item-section>
                    <q-item-section v-if="!row.deleted && row.definition !== null" side><q-btn flat dense no-caps color="primary" :disable="busy" :label="t('Apply')" @click="restore(row)"/></q-item-section>
                    <q-item-section v-if="!row.deleted" side><q-btn flat dense round icon="sym_o_edit" :disable="busy" :aria-label="t('Edit')" @click="edit(row)"/></q-item-section>
                  </q-item>
                </q-list>
                <q-separator/>
                <q-card-section>
                  <q-input outlined dense maxlength="200" v-model="name" :label="t('Layout name')"/>
                  <q-checkbox v-model="includeMain" :label="t('Include current screen')"/>
                  <div v-if="selected" class="row q-mb-sm">
                    <q-btn flat no-caps color="negative" :disable="busy" :label="t('Delete')" @click="write('delete')"/>
                    <q-btn flat no-caps :disable="busy || !name.trim()" :label="t('Rename')" @click="write('rename')"/>
                    <q-space/><q-btn flat no-caps :label="t('New layout')" @click="edit(null)"/>
                  </div>
                  <q-btn unelevated no-caps color="primary" class="full-width" :disable="busy || !name.trim()"
                    :label="selected ? t('Replace with current layout') : t('Save current layout')" @click="write('save')"/>
                </q-card-section>
                <q-inner-loading :showing="busy"/>
              </q-card>
            </q-dialog>`
    };
})(globalThis);
