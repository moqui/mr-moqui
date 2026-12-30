/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

/*
 * The Artifact Browser canvas (plans/archive/design-dev-aide.md 7.3, D9, P9): the current artifact in the center, what uses it
 * in a card to its left and what it uses in a card to its right (above and below in the vertical orientation), each
 * card a section per kind; expanding a row adds a card in the next column out with that row's own users or uses, joined
 * to the row by one connector. Absolutely placed Quasar cards on m-pan-zoom (the wheel zooms at the pointer, a drag pans,
 * its buttons zoom out, to 100%, in and to fit) with one SVG of connectors beneath them; the
 * layout is a pure function (columns by generation, cards in their source rows' order, each at its row's height and
 * pushed past the card above it, in one sweep) over the sizes measured after render. The data is the index's
 * (get#ArtifactDetail and get#Refs, the Workspace's transitions); Refs is the same as lists, for the keyboard and the
 * terminal. A HEMP item or file in the center has its sides by the links' flow instead (plans/archive/Dev-HEMP.md H9, §6): what it
 * came from toward requirements before it, what it led to toward implementation after it, the boards it is drawn on below
 * it; any other artifact has the design items naming it (Designed by) under its users, and its boards (get#ArtifactFlow,
 * pure.flowCards). Trace opens the whole trace both ways as a list (Artifacts/Trace).
 */
// hemp: dev-aide:outline/ArtifactBrowser
(function (root) {
    "use strict";
    const moqui = root.moqui = root.moqui || {};
    const devAide = moqui.devAide = moqui.devAide || {};
    const pure = devAide.pure = devAide.pure || {};

    // ---- pure ----

    // The kinds of the framework's own components, hidden by default when the center is not one of theirs.
    pure.frameworkComponents = ["framework", "webroot", "tools"];
    // The rows a section shows before "+ n more".
    pure.sectionRows = 8;

    // The layout of the cards and their connectors are DevAide.js's (pure.browserLayout, pure.connectorPath), which the
    // entity view's member diagram shares.

    // The references of an artifact as a card's sections: by the other side's kind, each with its rows (the other side's
    // id, short and full name, how it refers, its observed count, whether only observed), filtered as the browser is.
    // A row's name told apart from others of its short name: the last two parts of its full name, or, when the index
    // names it by its short name alone (a form or transition), of its id's location (form:…/Search.xml#ExampleList is
    // Search.xml#ExampleList, a transition's :any left off); null when neither says more (dev-aide src/browser.rs).
    const lastParts = (text) => String(text).split(/[.:/]/).slice(-2).join(".");
    pure.ownerName = (name, id, short) => {
        if (name && name !== short) return lastParts(name);
        const at = String(id || "").indexOf(":");
        const location = at >= 0 ? String(id).slice(at + 1) : "";
        const hash = location.indexOf("#");
        if (hash >= 0) return lastParts(location.slice(0, hash)) + "#" + location.slice(hash + 1).split(":")[0];
        return location && location !== short ? lastParts(location) : null;
    };
    pure.browserSections = (refs, filter) => {
        const f = Object.assign({ hideFramework: false, kinds: null, observed: true, staticLinks: true }, filter || {});
        const sections = {};
        for (const entry of refs || []) {
            const other = entry.other || {};
            const kind = other.kind || entry.toKind || "other";
            if (f.kinds && f.kinds.length && f.kinds.indexOf(kind) < 0) continue;
            if (f.hideFramework && pure.frameworkComponents.indexOf(other.component) >= 0) continue;
            if (entry.observedOnly ? !f.observed : !f.staticLinks) continue;
            const id = other.id || entry.toId || (kind + ":" + entry.toName);
            const section = sections[kind] = sections[kind] || { kind, rows: [] };
            const have = section.rows.find((row) => row.id === id);
            if (have) { have.calls += entry.calls || 0; if (have.how.indexOf(entry.refType) < 0) have.how += ", " + entry.refType; continue; }
            section.rows.push({ id, kind, shortName: other.shortName || entry.toName || id, name: other.name || entry.toName || id,
                component: other.component || "", how: entry.refType || "", calls: entry.calls || 0, observedOnly: !!entry.observedOnly,
                resolved: !!other.id, url: entry.url || other.url || "", summary: other.summary || "", removed: !!other.removed,
                changed: !!other.changed, state: entry.state || "" });
        }
        // rows of one name (orderId of three entities) are told apart by their owner: the full name's last two parts
        for (const section of Object.values(sections)) {
            const counts = {};
            for (const row of section.rows) counts[row.shortName] = (counts[row.shortName] || 0) + 1;
            for (const row of section.rows) if (counts[row.shortName] > 1) {
                const owner = pure.ownerName(row.name, row.id, row.shortName);
                if (owner) row.shortName = owner;
            }
        }
        return Object.keys(sections).sort().map((kind) => sections[kind]);
    };

    // The side cards of a center from get#ArtifactFlow (plans/archive/Dev-HEMP.md H9, dev-aide src/browser/flow.rs): a
    // HEMP item's by the links' flow, toward requirements before it and toward implementation after it; any other
    // artifact's users and uses as get#Refs has them (refs null: the card reads them), with the design items naming it
    // under its users; and the boards it is drawn on below the center (generation 0). Each {key, direction, step,
    // order, label, side, refs, truncated}: truncated when the group was cut at its limit (the answer's truncated by
    // group).
    pure.flowCards = (flow) => {
        const f = flow || {};
        const cut = f.truncated || {};
        const cards = [];
        if (f.hemp) {
            cards.push({ key: "requirements", direction: "in", step: -1, order: 0, label: "toward requirements", side: "requirements", refs: f.requirements || [],
                truncated: !!cut.requirements });
            cards.push({ key: "implementation", direction: "out", step: 1, order: 0, label: "toward implementation", side: "implementation", refs: f.implementation || [],
                truncated: !!cut.implementation });
        } else {
            cards.push({ key: "in", direction: "in", step: -1, order: 0, label: "used by", side: null, refs: null });
            cards.push({ key: "out", direction: "out", step: 1, order: 0, label: "uses", side: null, refs: null });
            if ((f.designedBy || []).length) cards.push({ key: "designed", direction: "in", step: -1, order: 1, label: "designed by", side: "requirements", refs: f.designedBy,
                truncated: !!cut.designedBy });
        }
        if ((f.drawn || []).length) cards.push({ key: "drawn", direction: "drawn", step: 0, order: 1, label: "drawn on", side: "drawn", refs: f.drawn });
        return cards;
    };
    // The card a row of `card` expands into, one column further out: on a side by flow the same flow goes on (a HEMP row
    // reads its own side of get#ArtifactFlow, toward that side only), else the same direction of get#Refs. A board's card
    // does not expand.
    pure.childCard = (card) => card.direction === "drawn" ? null : { key: card.key, direction: card.direction, step: card.direction === "in" ? -1 : 1,
        side: card.side || null, label: ({ requirements: "toward requirements", implementation: "toward implementation" })[card.side] ||
            (card.direction === "in" ? "used by" : "uses") };
    // The kind filter's choices: the kinds of the cards' references, and the HEMP kinds once a card by flow, of design
    // items or of boards shows.
    pure.browserKinds = (cards, hempKinds) => {
        const kinds = new Set();
        let hemp = false;
        for (const card of cards || []) {
            if (card.side) hemp = true;
            for (const entry of card.refs || []) {
                const kind = (entry.other && entry.other.kind) || entry.toKind;
                if (kind) kinds.add(kind);
            }
        }
        if (hemp) for (const kind of hempKinds || []) kinds.add(kind);
        return Array.from(kinds).sort();
    };
    // A center not of HEMP leaves its HEMP references (hemp-designs, hemp-tag) to its Designed by card and its boards.
    pure.withoutHemp = (refs) => (refs || []).filter((entry) => String(entry.refType || "").indexOf("hemp-") !== 0);

    // Whether `id` is on the path from the center to `card` (a cycle, not expanded again).
    pure.onPath = (cards, card, id) => {
        for (let at = card; at; at = at.parentId ? cards.find((other) => other.id === at.parentId) : null) if (at.artifactId === id) return true;
        return false;
    };

    // ---- the component ----

    const kindIcon = { entity: "sym_o_table", "view-entity": "sym_o_view_column", service: "sym_o_settings", screen: "sym_o_web",
        transition: "sym_o_arrow_forward", form: "sym_o_list_alt", seca: "sym_o_bolt", eeca: "sym_o_bolt", rest: "sym_o_api",
        job: "sym_o_schedule", document: "sym_o_description", script: "sym_o_code", field: "sym_o_label",
        relationship: "sym_o_link", index: "sym_o_format_list_numbered", "view-member": "sym_o_join_inner", "form-field": "sym_o_input",
        subscreen: "sym_o_tab", ext: "sym_o_extension", "widget-template": "sym_o_widgets", "agent-tool": "sym_o_smart_toy", record: "sym_o_data_object" };

    const browser = {
        name: "mDevArtifactBrowser",
        props: { base: { type: String, required: true }, artifactId: String },
        data() {
            return {
                cards: [], sizes: {}, trail: [], at: -1, vertical: !!(root.innerWidth && root.innerWidth < 1024), hover: null,
                filter: { hideFramework: true, kinds: [], observed: true, staticLinks: true }, open: {}, error: "", flow: null, hempKinds: []
            };
        },
        computed: {
            center() { return this.cards.find((card) => !card.parentId) || null; },
            places() { return pure.browserLayout(this.cards, this.sizes, { vertical: this.vertical, columnWidth: 280, gap: this.vertical ? 40 : 80 }); },
            allKinds() { return pure.browserKinds(this.cards, this.hempKinds); },
            // a HEMP item, or an artifact a design names or a board draws, has a trace worth listing
            traced() { const f = this.flow || {}; return !!(f.hemp || (f.designedBy || []).length || (f.drawn || []).length); },
            connectors() {
                const out = [];
                for (const card of this.cards) {
                    // the boards' card sits under the center, joined to nothing
                    if (!card.parentId || card.generation === 0) continue;
                    const parent = this.cards.find((other) => other.id === card.parentId);
                    const from = this.places[card.parentId], to = this.places[card.id];
                    if (!parent || !from || !to) continue;
                    const anchor = (parent.anchors || {})[card.rowId] || 24;
                    out.push({ id: card.id, d: pure.connectorPath(from, anchor, to, card.generation < 0, this.vertical), dashed: card.observedOnly });
                }
                return out;
            }
        },
        watch: {
            artifactId(id) { if (id) this.go(id); },
            vertical() { this.$nextTick(() => this.measure()); },
            filter: { deep: true, handler() { this.$nextTick(() => this.measure()); } }
        },
        mounted() {
            this.observer = root.ResizeObserver ? new root.ResizeObserver(() => this.measure()) : null;
            if (this.artifactId) this.go(this.artifactId);
        },
        beforeUnmount() { if (this.observer) this.observer.disconnect(); },
        methods: {
            get(name, params) { return moqui.request(this.base + "/" + name, { params }).then((result) => result.json || {}); },
            icon(kind) { return kindIcon[kind] || "sym_o_category"; },
            // a new center, kept on the trail for Back and Forward
            go(id, fromTrail) {
                if (!fromTrail) { this.trail = this.trail.slice(0, this.at + 1).concat([id]); this.at = this.trail.length - 1; }
                this.error = ""; this.cards = []; this.sizes = {}; this.open = {}; this.flow = null;
                // a later Back, Forward or go wins over an answer still on its way
                const seq = this.seq = (this.seq || 0) + 1;
                this.get("artifactDetail", { artifactId: id }).then((detail) => {
                    if (seq !== this.seq) return;
                    if (!detail.artifact) { this.error = "No artifact " + id + " in the index"; return; }
                    const center = { id: "c", artifactId: detail.artifact.id, artifact: detail.artifact, generation: 0, parentId: null };
                    // the framework's own artifacts show when the center is one of them
                    this.filter.hideFramework = pure.frameworkComponents.indexOf(detail.artifact.component) < 0;
                    this.cards = [center];
                    // the sides by flow for a HEMP item, else by direction with Designed by; by direction when the groups fail
                    const sides = (flow) => {
                        if (seq !== this.seq) return;
                        this.flow = flow || {};
                        this.hempKinds = this.flow.hempKinds || [];
                        for (const spec of pure.flowCards(this.flow)) this.addCard(center, spec);
                        this.$nextTick(() => this.fitSoon());
                    };
                    this.get("artifactFlow", { artifactId: detail.artifact.id }).then(sides, () => sides({}));
                }, (error) => { if (seq === this.seq) this.error = (devAide.pure.errorText || String)(error); });
            },
            back() { if (this.at > 0) { this.at--; this.go(this.trail[this.at], true); } },
            forward() { if (this.at < this.trail.length - 1) { this.at++; this.go(this.trail[this.at], true); } },
            // a card of `parent` as `spec` says (pure.flowCards, pure.childCard), for a row of it (`row`) or for the center: its
            // references given, or read: a HEMP row on a side by flow reads that side of get#ArtifactFlow, any other get#Refs
            addCard(parent, spec, row) {
                const card = { id: parent.id + (row ? "/" + row.id : "") + ":" + spec.key, artifactId: row ? row.id : parent.artifactId,
                    key: spec.key, direction: spec.direction, side: spec.side || null, label: spec.label,
                    generation: parent.generation + spec.step, parentId: parent.id, rowId: row ? row.id : null, order: row ? row.index : (spec.order || 0),
                    anchor: 0, refs: spec.refs || null, loading: !spec.refs, observedOnly: row ? row.observedOnly : false, title: row ? row.shortName : spec.label,
                    truncated: !!spec.truncated };
                this.cards.push(card);
                if (spec.refs) { this.$nextTick(() => this.measure()); return; }
                // the reactive card, whose changes render
                const live = this.cards[this.cards.length - 1];
                const seq = this.seq;
                const flowing = row && card.side && this.hempKinds.indexOf(row.kind) >= 0;
                const toward = card.side === "implementation" ? "implementation" : "requirements";
                const asked = flowing
                    ? this.get("artifactFlow", { artifactId: card.artifactId, toward }).then((answer) => {
                        live.truncated = !!(answer.truncated || {})[toward];
                        return answer[toward] || [];
                    })
                    : this.get("refs", { artifactId: card.artifactId, direction: card.direction }).then((answer) => answer.refs || []);
                asked.then((refs) => {
                    if (seq !== this.seq) return;
                    // the center's own users and uses leave its HEMP references to Designed by and the boards
                    live.refs = !row && this.flow && !this.flow.hemp ? pure.withoutHemp(refs) : refs; live.loading = false;
                    this.$nextTick(() => this.measure());
                }, (error) => { live.loading = false; live.error = (devAide.pure.errorText || String)(error); });
            },
            sections(card) { return pure.browserSections(card.refs, this.filter); },
            shown(card, section) {
                const key = card.id + "|" + section.kind;
                return this.open[key] ? section.rows : section.rows.slice(0, pure.sectionRows);
            },
            more(card, section) { this.open[card.id + "|" + section.kind] = true; this.$nextTick(() => this.measure()); },
            childOf(card, row) { return this.cards.find((other) => other.parentId === card.id && other.rowId === row.id) || null; },
            cycle(card, row) { return pure.onPath(this.cards, card, row.id); },
            // expand a row into the next column out, or collapse what grew from it
            toggle(card, row, index) {
                const child = this.childOf(card, row);
                if (child) { this.removeFrom(child); this.$nextTick(() => this.measure()); return; }
                const spec = pure.childCard(card);
                if (!spec || !row.resolved || this.cycle(card, row)) return;
                this.addCard(card, spec, Object.assign({ index }, row));
            },
            removeFrom(card) {
                for (const child of this.cards.filter((other) => other.parentId === card.id)) this.removeFrom(child);
                const el = this.$refs["card-" + card.id];
                const node = Array.isArray(el) ? el[0] : el;
                const dom = node && (node.$el || node);
                if (this.observer && dom && dom.__mObserved) { this.observer.unobserve(dom); dom.__mObserved = false; }
                this.cards = this.cards.filter((other) => other.id !== card.id);
            },
            // the cards' sizes and their rows' offsets, after render
            measure() {
                const sizes = {};
                for (const card of this.cards) {
                    const el = this.$refs["card-" + card.id];
                    const node = Array.isArray(el) ? el[0] : el;
                    if (!node || !node.$el && !node.getBoundingClientRect) continue;
                    const dom = node.$el || node;
                    if (this.observer && !dom.__mObserved) { this.observer.observe(dom); dom.__mObserved = true; }
                    sizes[card.id] = { width: dom.offsetWidth, height: dom.offsetHeight };
                    const anchors = {};
                    for (const rowEl of dom.querySelectorAll("[data-row]")) {
                        anchors[rowEl.getAttribute("data-row")] = this.vertical ? rowEl.offsetLeft + rowEl.offsetWidth / 2 : rowEl.offsetTop + rowEl.offsetHeight / 2;
                    }
                    card.anchors = anchors;
                    const parent = this.cards.find((other) => other.id === card.parentId);
                    if (parent && card.rowId && parent.anchors) card.anchor = parent.anchors[card.rowId] || 0;
                }
                const changed = Object.keys(sizes).some((id) => !this.sizes[id] || this.sizes[id].width !== sizes[id].width || this.sizes[id].height !== sizes[id].height);
                if (changed) this.sizes = sizes;
            },
            fitSoon() { setTimeout(() => { this.measure(); this.$nextTick(() => this.$refs.layer && this.$refs.layer.fit()); }, 150); },
            fit() { if (this.$refs.layer) this.$refs.layer.fit(); },
            centerView() {
                const place = this.places.c;
                if (place && this.$refs.layer) this.$refs.layer.centerOn({ x: place.x + place.width / 2, y: place.y + place.height / 2 });
            },
            style(card) {
                const place = this.places[card.id];
                return place ? { left: place.x + "px", top: place.y + "px", width: !card.parentId ? "260px" : "280px" }
                    : { left: "0px", top: "0px", width: "280px", visibility: "hidden" };
            },
            centerLinks(artifact) {
                const id = encodeURIComponent(artifact.id);
                const links = [];
                if (artifact.url) links.push({ label: moqui.l10n.localize("Open in Text"), href: artifact.url });
                if (artifact.kind === "service") links.push({ label: "Try", href: "/qapps/dev/Implementation/Services/Edit?artifact=" + id });
                if (artifact.kind === "entity" || artifact.kind === "view-entity") links.push({ label: "Data", href: "/qapps/dev/TechnicalDesign/DataModel/Edit?artifact=" + id });
                if (artifact.kind === "screen" && artifact.rootId) links.push({ label: "Preview", href: "/qapps/dev/Implementation/Screens/Design?rootId=" + encodeURIComponent(artifact.rootId) +
                    "&path=" + encodeURIComponent(artifact.relativePath || "") });
                links.push({ label: "List view", href: "/qapps/dev/Artifacts/Refs?artifactId=" + id });
                links.push({ label: "Doc", href: "/qapps/dev/Artifacts/Doc?artifactId=" + id });
                if (this.traced) links.push({ label: "Trace", href: "/qapps/dev/Artifacts/Trace?artifactId=" + id });
                return links;
            },
            copyName(artifact) { if (root.navigator && root.navigator.clipboard) root.navigator.clipboard.writeText(artifact.name); }
        },
        template: `
<div class="m-dev-artifact-browser column no-wrap" id="DevArtifactBrowser">
  <div class="row items-center no-wrap q-gutter-x-sm q-px-sm q-py-xs">
    <q-btn dense flat round icon="arrow_back" aria-label="Back" :disable="at <= 0" @click="back"><q-tooltip>Back</q-tooltip></q-btn>
    <q-btn dense flat round icon="arrow_forward" aria-label="Forward" :disable="at >= trail.length - 1" @click="forward"><q-tooltip>Forward</q-tooltip></q-btn>
    <span class="text-subtitle2 ellipsis" v-if="center">{{center.artifact.kind}} {{center.artifact.shortName}}</span>
    <q-space></q-space>
    <q-select dense outlined multiple emit-value map-options options-dense v-model="filter.kinds" :options="allKinds" label="Kinds" style="min-width: 9rem"></q-select>
    <q-checkbox dense v-model="filter.hideFramework" label="Hide framework"></q-checkbox>
    <q-checkbox dense v-model="filter.staticLinks" label="Static"></q-checkbox>
    <q-checkbox dense v-model="filter.observed" label="Observed"></q-checkbox>
    <q-btn-toggle dense flat no-caps v-model="vertical" :options="[{ label: 'Across', value: false }, { label: 'Down', value: true }]" id="DevBrowserOrientation"></q-btn-toggle>
    <q-btn dense flat no-caps label="Fit" @click="fit"></q-btn>
    <q-btn dense flat no-caps label="Center" @click="centerView"></q-btn>
  </div>
  <div v-if="error" class="q-pa-md text-negative">{{error}}</div>
  <m-pan-zoom v-else ref="layer" class="col" height="100%" wheel-zoom controls :max-zoom="3">
    <template v-slot:under>
      <svg width="1" height="1"><path v-for="line in connectors" :key="line.id" :d="line.d" fill="none" stroke="currentColor" stroke-opacity=".45"
          stroke-width="1.5" :stroke-dasharray="line.dashed ? '5 4' : null" :data-connector="line.id"></path></svg>
    </template>
    <q-card v-for="card in cards" :key="card.id" :ref="'card-' + card.id" flat bordered class="m-dev-browser-card absolute" :style="style(card)"
        :class="{ 'm-dev-browser-center': !card.parentId }" :data-card="card.id" :data-generation="card.generation">
      <template v-if="!card.parentId">
        <q-card-section class="q-pa-sm">
          <div class="text-caption m-muted"><q-icon :name="icon(card.artifact.kind)" size="xs"></q-icon> {{card.artifact.kind}}</div>
          <div class="text-subtitle2" style="word-break: break-all">{{card.artifact.shortName}}</div>
          <div class="text-caption" style="word-break: break-all">{{card.artifact.name}}</div>
          <div class="text-caption m-muted">{{card.artifact.component}}{{card.artifact.upstream === false ? ' · site' : ''}} · {{(card.artifact.relativePath || card.artifact.path || '').split('/').pop()}}:{{card.artifact.line}}</div>
          <div class="text-caption q-mt-xs" v-if="card.artifact.summary">{{card.artifact.summary}}</div>
        </q-card-section>
        <q-card-actions class="q-pa-xs"><q-btn v-for="link in centerLinks(card.artifact)" :key="link.label" dense flat no-caps size="sm" :label="link.label" :href="link.href" type="a"></q-btn>
          <q-btn dense flat no-caps size="sm" label="Copy name" @click="copyName(card.artifact)"></q-btn></q-card-actions>
      </template>
      <template v-else>
        <div class="text-caption text-weight-medium q-px-sm q-pt-xs ellipsis">{{card.label}}{{card.rowId ? ' · ' + card.title : ''}}<span
            v-if="card.truncated" class="text-warning" :data-truncated="card.id"> · cut at its limit</span></div>
        <q-linear-progress v-if="card.loading" indeterminate></q-linear-progress>
        <div v-else-if="card.error" class="text-caption text-negative q-pa-sm">{{card.error}}</div>
        <div v-else-if="!sections(card).length" class="text-caption m-muted q-pa-sm">Nothing</div>
        <div v-for="section in sections(card)" :key="section.kind" class="q-pb-xs">
          <div class="text-caption m-muted q-px-sm row no-wrap"><span class="text-capitalize">{{section.kind}}</span><q-space></q-space>{{section.rows.length}}</div>
          <div v-for="(row, index) in shown(card, section)" :key="row.id" class="row items-center no-wrap q-px-xs m-dev-browser-row" :data-row="row.id"
              :class="{ 'm-dev-browser-hover': hover === row.id }" @mouseenter="hover = row.id" @mouseleave="hover = null">
            <q-btn v-if="card.direction === 'in'" dense flat round size="xs" :icon="childOf(card, row) ? 'chevron_right' : 'chevron_left'"
                :disable="!row.resolved || cycle(card, row)" @click="toggle(card, row, index)" :data-expand="row.id"><q-tooltip>{{cycle(card, row) ? 'A cycle: on the path already' : 'Expand'}}</q-tooltip></q-btn>
            <q-icon :name="icon(row.kind)" size="xs" class="q-mx-xs"></q-icon>
            <a class="ellipsis col cursor-pointer" :title="row.name + ' · ' + row.how + (row.summary ? ' · ' + row.summary : '')" @click="row.resolved && go(row.id)">{{row.shortName}}</a>
            <span v-if="row.calls" class="text-caption m-muted q-ml-xs">{{row.calls}}</span>
            <span v-if="row.removed || row.state" class="text-caption text-negative q-ml-xs" :data-mark="row.id">{{row.removed ? 'removed' : row.state}}</span>
            <span v-if="row.changed" class="text-caption text-weight-medium q-ml-xs no-wrap" :data-changed="row.id"
                title="The activity was reworded after the link was made or last confirmed"><q-icon name="sym_o_history" size="xs" color="warning"></q-icon> Changed since</span>
            <q-icon v-if="row.observedOnly" name="sym_o_visibility" size="xs" class="q-ml-xs"><q-tooltip>Only observed</q-tooltip></q-icon>
            <q-btn v-if="card.direction === 'out'" dense flat round size="xs" :icon="childOf(card, row) ? 'chevron_left' : 'chevron_right'"
                :disable="!row.resolved || cycle(card, row)" @click="toggle(card, row, index)" :data-expand="row.id"><q-tooltip>{{cycle(card, row) ? 'A cycle: on the path already' : 'Expand'}}</q-tooltip></q-btn>
          </div>
          <div v-if="section.rows.length > shown(card, section).length" class="text-caption q-px-sm cursor-pointer text-primary" @click="more(card, section)">+ {{section.rows.length - shown(card, section).length}} more</div>
        </div>
      </template>
    </q-card>
  </m-pan-zoom>
</div>`
    };

    devAide.browserComponents = { "m-dev-artifact-browser": browser };
    const qvt = moqui.qvt;
    if (qvt && qvt.registerLate) Object.keys(devAide.browserComponents).forEach((name) => qvt.registerLate(name, devAide.browserComponents[name]));
    if (root.document && !root.document.getElementById("m-dev-browser-style")) {
        const style = root.document.createElement("style");
        style.id = "m-dev-browser-style";
        style.textContent = ".m-dev-artifact-browser{height:calc(100vh - 140px - var(--m-foot, 0px));min-height:24rem}.m-dev-browser-card{font-size:12px}" +
            ".m-dev-browser-center{border-width:2px;border-color:var(--q-primary)}.m-dev-browser-row{min-height:22px}" +
            ".m-dev-browser-hover{background:rgba(255,213,79,.25)}";
        root.document.head.appendChild(style);
    }
    devAide.browserRegistered = true;
})(typeof window !== "undefined" ? window : globalThis);
